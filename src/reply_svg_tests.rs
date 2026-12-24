//! SVGs drawn in an AI reply (docs/tasks/ai-panel-text.md, part 3): a
//! ```svg block in a finished reply is drawn by the SVG helper, never in
//! the app, with "Show Source" under it. Not saved, not synced.

use super::tests::{guard, open, reply, server, settle};
use crate::agent_panel::ClaudeEvent;
use crate::app::Workspace;
use crate::chat::RunEvent;
use crate::editor::image;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockKind};
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 100"><rect x="10" y="10" width="80" height="80"/></svg>"#;

/// The SVG helper's stand-in: one colour, counted; a file marked
/// `<!--bad-->` is a bad file to it.
#[derive(Default)]
struct Fake {
    drawn: Mutex<u32>,
}

impl SvgPictures for Fake {
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), HelperError> {
        if bytes.windows(10).any(|w| w == b"<!--bad-->") {
            return Err(HelperError::Bad("crashed".into()));
        }
        Ok((300, 100))
    }
    fn render(&self, bytes: &[u8], width: u32) -> Result<::image::RgbaImage, HelperError> {
        self.size(bytes)?;
        *self.drawn.lock().unwrap() += 1;
        Ok(::image::RgbaImage::from_pixel(width.max(1), (width / 3).max(1), ::image::Rgba([10, 200, 30, 255])))
    }
}

fn fake() -> Arc<Fake> {
    let f = Arc::new(Fake::default());
    crate::svg::set_pictures_for_tests(Some(f.clone()));
    f
}

fn done() {
    crate::svg::set_pictures_for_tests(None);
}

fn fence(svg: &str) -> String {
    format!("```svg\n{svg}\n```")
}

/// The drawn picture's file, if `b` is one.
fn drawing(b: &Block) -> Option<std::path::PathBuf> {
    match &b.kind {
        BlockKind::Image { src, .. } => Some(std::path::PathBuf::from(src)).filter(|p| p.starts_with(crate::reply_pictures::reply_svgs_dir())),
        _ => None,
    }
}

fn is_svg_code(b: &Block) -> bool {
    matches!(&b.kind, BlockKind::Code { lang: Some(l) } if l.eq_ignore_ascii_case("svg"))
}

fn last_reply(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Block> {
    ws.read_with(cx, |ws, cx| {
        let i = ws.chat.read(cx).agent_log.len() - 1;
        ws.reply_views.get(&i).expect("the reply is drawn").editor.read(cx).core.doc.blocks.clone()
    })
}

#[gpui::test]
fn a_replys_svg_is_drawn_by_the_helper_with_its_pixels(cx: &mut TestAppContext) {
    let _g = guard("svg-drawn");
    let f = fake();
    let (ws, cx) = open(cx);
    let blocks = reply(&ws, &format!("Here it is:\n\n{}\n\nDone.", fence(SQUARE)), cx);
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    let path = drawing(&blocks[1]).expect("drawn as a picture");
    // Its own file, outside the library's pictures: not saved, not synced.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), SQUARE);
    assert!(image::file_of(&path.file_name().unwrap().to_string_lossy()).is_none(), "not one of the library's pictures");
    settle(cx);
    assert!(*f.drawn.lock().unwrap() >= 1, "drawn by the helper");
    let px = image::ready_bytes_for_tests(&path).expect("drawn");
    assert!(px.chunks(4).all(|p| p == [30, 200, 10, 255]), "the helper's pixels, as they came");
    done();
}

#[gpui::test]
fn a_streaming_reply_shows_its_svg_as_code_until_it_ends(cx: &mut TestAppContext) {
    let _g = guard("svg-stream");
    let f = fake();
    let (ws, cx) = open(cx);
    let md = fence(SQUARE);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Draw it.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    // A whole block, and more coming after it.
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(format!("{md}\n\nAnd then")))).unwrap();
    settle(cx);
    let streaming = last_reply(&ws, cx);
    let code = streaming.iter().find(|b| is_svg_code(b)).expect("still streaming: code");
    assert_eq!(code.text.text, SQUARE, "the whole SVG, as code");
    assert_eq!(*f.drawn.lock().unwrap(), 0);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: md, is_error: false, session: None, resume_failed: false })).unwrap();
    settle(cx);
    let blocks = last_reply(&ws, cx);
    assert!(blocks.iter().any(|b| drawing(b).is_some()), "drawn when it ends: {blocks:?}");
    done();
}

/// Each "not drawn" case stays code, with a short line under it; the rest
/// of the reply is as before.
#[gpui::test]
fn what_isnt_drawn_stays_code_with_a_short_line(cx: &mut TestAppContext) {
    let _g = guard("svg-not");
    let f = fake();
    let (ws, cx) = open(cx);
    let over = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><!--{}--></svg>"#, "x".repeat(2 * 1024 * 1024));
    let not_svg = "<html><body>hello</body></html>";
    let bad = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><!--bad--><rect width="3" height="3"/></svg>"#;
    for (svg, line) in [(over.as_str(), "over 2 MB"), (not_svg, "isn't an SVG"), (bad, "couldn't be drawn")] {
        let blocks = reply(&ws, &format!("Before.\n\n{}\n\nAfter.", fence(svg)), cx);
        settle(cx);
        let blocks = if line == "couldn't be drawn" { last_reply(&ws, cx) } else { blocks };
        let i = blocks.iter().position(is_svg_code).unwrap_or_else(|| panic!("{line}: code: {blocks:?}"));
        assert!(blocks[i + 1].text.text.contains(line), "{line}: {:?}", blocks[i + 1].text.text);
        assert_eq!((blocks[0].text.text.as_str(), blocks.last().unwrap().text.text.as_str()), ("Before.", "After."));
        assert!(!blocks.iter().any(|b| drawing(b).is_some()), "{line}");
    }
    // More than ten in a reply: the first ten are drawn.
    let eleven: Vec<String> = (0..11).map(|i| fence(&SQUARE.replace("x=\"10\"", &format!("x=\"{i}\"")))).collect();
    let blocks = reply(&ws, &eleven.join("\n\n"), cx);
    assert_eq!(blocks.iter().filter(|b| drawing(b).is_some()).count(), 10);
    let i = blocks.iter().position(is_svg_code).expect("the eleventh, as code");
    assert!(blocks[i + 1].text.text.contains("more than 10"), "{:?}", blocks[i + 1].text.text);
    // The bad one isn't drawn again, and a reply after it is drawn.
    let before = *f.drawn.lock().unwrap();
    let blocks = reply(&ws, &fence(SQUARE), cx);
    settle(cx);
    assert!(drawing(&blocks[0]).is_some());
    assert!(*f.drawn.lock().unwrap() >= before);
    done();
}

#[gpui::test]
fn show_source_shows_the_code_and_its_copy(cx: &mut TestAppContext) {
    let _g = guard("svg-source");
    let _f = fake();
    let (ws, cx) = open(cx);
    let blocks = reply(&ws, &fence(SQUARE), cx);
    let id = blocks[0].id;
    assert!(drawing(&blocks[0]).is_some() && blocks.len() == 1);
    settle(cx);
    let click = |cx: &mut VisualTestContext, what: &str| {
        let at = cx.debug_bounds(Box::leak(what.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{what}"));
        cx.simulate_click(at.center(), Modifiers::none());
        settle(cx);
    };
    click(cx, &format!("svg-source-{}", id.0));
    let shown = last_reply(&ws, cx);
    assert!(drawing(&shown[0]).is_some(), "the picture stays");
    assert!(is_svg_code(&shown[1]) && shown[1].text.text == SQUARE, "its code under it: {shown:?}");
    // The code block's Copy.
    click(cx, &format!("code-copy-{}", shown[1].id.0));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(SQUARE));
    click(cx, &format!("svg-source-{}", shown[0].id.0));
    assert_eq!(last_reply(&ws, cx).len(), 1, "hidden again");
    done();
}

/// Nothing outside the SVG is read: a file on this Mac it names and a web
/// address it names (drawn with the in-process stand-in, which uses the
/// helper's own options).
#[gpui::test]
fn an_svg_naming_a_file_or_a_web_address_reads_neither(cx: &mut TestAppContext) {
    let _g = guard("svg-outside");
    let (base, asked) = server();
    let (ws, cx) = open(cx);
    let red = crate::persistence::assets_dir().parent().unwrap().join("red.png");
    ::image::RgbImage::from_pixel(8, 8, ::image::Rgb([255, 0, 0])).save(&red).unwrap();
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 8 8"><image width="8" height="8" xlink:href="{}"/><image width="8" height="8" href="{base}/p.png"/></svg>"#,
        red.display()
    );
    let blocks = reply(&ws, &fence(&svg), cx);
    settle(cx);
    let path = drawing(&blocks[0]).expect("drawn");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "the web address wasn't asked");
    let px = image::ready_bytes_for_tests(&path).expect("drawn");
    assert!(px.chunks(4).all(|p| p[3] == 0), "nothing from the file was drawn");
}

/// Two apps share the temporary folder: each has its own, and only the
/// folders of apps no longer running are removed.
#[::core::prelude::v1::test]
fn only_a_gone_apps_folder_is_removed() {
    let d = std::env::temp_dir().join(format!("lsa-reply-svgs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let me = d.join(format!("robora-reply-svgs-{}", std::process::id()));
    // A process id that isn't running: past the highest macOS gives.
    let gone = d.join("robora-reply-svgs-99999999");
    let other = d.join("unrelated-99999999");
    // Another app that's running: the one that started these tests.
    let live = d.join(format!("robora-reply-svgs-{}", std::os::unix::process::parent_id()));
    for f in [&me, &gone, &other, &live] {
        std::fs::create_dir_all(f).unwrap();
    }
    super::remove_gone(&d);
    assert!(me.is_dir(), "this app's stays");
    assert!(!gone.exists(), "a gone app's goes");
    assert!(other.is_dir(), "nothing else is touched");
    assert!(live.is_dir(), "another running app's stays");
    assert_eq!(super::drawn_hash(&me.join("abc.svg")).as_deref(), Some("abc"));
    assert_eq!(super::drawn_hash(&d.join("robora-reply-svgs-x").join("abc.svg")), None);
    let _ = std::fs::remove_dir_all(&d);
}

/// Every copy of a reply with a drawn SVG gives its ```svg source, never
/// the temporary file's path (it names the user's folder): ⌘C or the
/// menu's Copy over a selection, ⌘C on the picture, Vim's yank (all
/// through `for_copy`), the reply's own Copy and Copy Chat.
#[gpui::test]
fn every_copy_gives_the_source_never_the_path(cx: &mut TestAppContext) {
    let _g = guard("svg-copy");
    let _f = fake();
    let (ws, cx) = open(cx);
    let blocks = reply(&ws, &format!("Before.\n\n{}\n\nAfter.", fence(SQUARE)), cx);
    let path = drawing(&blocks[1]).expect("drawn");
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    assert_eq!(name, learning_skills_store::assets::sha256_hex(SQUARE.as_bytes()), "named by its SHA-256, whole");
    let dir = path.parent().unwrap().to_string_lossy().into_owned();
    let clean = |what: &str, text: &str| {
        assert!(!text.contains(&dir) && !text.contains("robora-reply-svgs"), "{what}: no path: {text}");
        assert!(text.contains(&fence(SQUARE)), "{what}: the source: {text}");
    };
    let i = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len() - 1);
    let editor = ws.read_with(cx, |ws, _| ws.reply_views.get(&i).unwrap().editor.clone());
    // A selection over it, and the caret on the picture alone.
    let (all, one) = editor.update(cx, |ed, _| {
        ed.core.select_all();
        let all = ed.core.selected_text(ed.core.sel.unwrap());
        ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: blocks[1].id, offset: 0 }));
        (all, ed.core.caret_block_source().unwrap())
    });
    assert!(all.contains(&dir) && one.contains(&dir), "the editor's own text has the path: a copy must take it out");
    // ⌘C, as the app does it: over a selection, then on the picture alone.
    let copy = |cx: &mut VisualTestContext, all: bool| {
        editor.update_in(cx, |ed, window, cx| {
            if all {
                ed.core.select_all();
            } else {
                ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: blocks[1].id, offset: 0 }));
            }
            window.focus(&ed.focus, cx);
        });
        cx.dispatch_action(crate::editor::Copy);
        cx.run_until_parked();
        cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
    };
    clean("⌘C over a selection", &copy(cx, true));
    clean("⌘C on the picture", &copy(cx, false));
    // The reply's Copy, and Copy Chat.
    ws.update(cx, |ws, cx| ws.copy_reply(i, cx));
    clean("the reply's Copy", &cx.read_from_clipboard().and_then(|c| c.text()).unwrap());
    let id = ws.update(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    ws.update(cx, |ws, cx| ws.copy_chat(id, cx));
    clean("Copy Chat", &cx.read_from_clipboard().and_then(|c| c.text()).unwrap());
    // Ask About Selection never takes a reply's text: a reply is
    // read-only, so the path can't reach the AI that way either (⌘L, and
    // the reply's menu has no such item).
    editor.update_in(cx, |ed, window, cx| {
        ed.core.select_all();
        window.focus(&ed.focus, cx);
    });
    cx.dispatch_action(crate::editor::AskAboutSelection);
    editor.update(cx, |ed, cx| ed.ask_about_selection(cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.asking_about.is_empty()), "nothing asked from a reply");
    // Text with no drawing is as it was; another picture's Markdown too.
    assert_eq!(crate::reply_pictures::for_copy("![a](x.png) and ![b](".into()), "![a](x.png) and ![b](");
    done();
}

/// A stray `![` before a drawn picture keeps the text between them: only
/// `![alt](path)` as one piece is a picture (the reviewer's case).
#[::core::prelude::v1::test]
fn a_stray_bracket_before_a_drawing_keeps_the_text() {
    let path = format!("/tmp/robora-reply-svgs-123/{}.svg", "a".repeat(64));
    let text = format!("see ![x] words here ![]({path}) end");
    assert_eq!(crate::reply_pictures::for_copy(text), "see ![x] words here  end");
    let text = format!("a ![b (c) ![]({path}) d");
    assert_eq!(crate::reply_pictures::for_copy(text), "a ![b (c)  d");
    let text = "keep ![x](y.png) and ![z]".to_string();
    assert_eq!(crate::reply_pictures::for_copy(text.clone() + " robora-reply-svgs-"), text + " robora-reply-svgs-");
}

/// At quit this app's folder goes, and only it: another running app's
/// stays. The quit and the launch are wired: the app's quit removes it,
/// and launch sweeps (not only the first drawing).
#[::core::prelude::v1::test]
fn quit_removes_only_ours_and_launch_sweeps() {
    let _d = crate::persistence::TestDir::new("reply-svgs-quit");
    let parent = super::reply_svgs_dir().parent().unwrap().to_path_buf();
    let ours = super::reply_svgs_dir();
    let live = parent.join(format!("robora-reply-svgs-{}", std::os::unix::process::parent_id()));
    for f in [&ours, &live] {
        std::fs::create_dir_all(f).unwrap();
    }
    std::fs::write(ours.join("abc.svg"), "<svg/>").unwrap();
    super::remove_ours();
    assert!(!ours.exists(), "ours went at quit");
    assert!(live.is_dir(), "another running app's stays");
    let _ = std::fs::remove_dir_all(&live);
    let app = include_str!("app.rs");
    let quit = &app[app.find("cx.on_app_quit(").unwrap()..];
    assert!(quit[..quit.find(".detach()").unwrap()].contains("reply_pictures::remove_ours()"), "the quit removes ours");
    let main = include_str!("main.rs");
    let launch = &main[main.find("fn main()").unwrap()..];
    let at = launch.find("reply_pictures::sweep_at_launch()").expect("launch sweeps");
    assert!(at < launch.find("gpui_platform::application()").unwrap(), "before the app starts");
}
