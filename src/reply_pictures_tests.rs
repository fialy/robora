//! A reply's pictures, in a whole `Workspace` with a fake `claude` run and
//! a local server that counts what's asked of it.

use crate::agent_panel::ClaudeEvent;
use crate::app::Workspace;
use crate::chat::RunEvent;
use crate::editor::image;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::BlockKind;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A server on this Mac that answers every request with a small PNG, and
/// counts them.
pub(crate) fn server() -> (String, Arc<AtomicUsize>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            n.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let mut png = Vec::new();
            image_png(&mut png);
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n", png.len()).as_bytes());
            let _ = s.write_all(&png);
        }
    });
    (base, asked)
}

fn image_png(out: &mut Vec<u8>) {
    let img = ::image::RgbaImage::from_pixel(4, 4, ::image::Rgba([200, 30, 30, 255]));
    img.write_to(&mut std::io::Cursor::new(out), ::image::ImageFormat::Png).unwrap();
}

pub(crate) fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

/// A reply of `md`, drawn in the panel, and its blocks as shown.
pub(crate) fn reply(ws: &Entity<Workspace>, md: &str, cx: &mut VisualTestContext) -> Vec<learning_skills_core::Block> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Show me a chart.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(md.into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: md.into(), is_error: false, session: None, resume_failed: false })).unwrap();
    cx.run_until_parked();
    settle(cx);
    ws.read_with(cx, |ws, cx| {
        let i = ws.chat.read(cx).agent_log.len() - 1;
        ws.reply_views.get(&i).expect("the reply is drawn").editor.read(cx).core.doc.blocks.clone()
    })
}

/// Time for a download to start and end.
pub(crate) fn settle(cx: &mut VisualTestContext) {
    for _ in 0..20 {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

pub(crate) fn guard(name: &str) -> impl Sized {
    image::set_web_pictures(true);
    // The look first, and let go last: the folder goes while it's held.
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("reply-pics-{name}")), look)
}

#[gpui::test]
fn a_web_picture_in_a_reply_is_a_link_and_never_fetched(cx: &mut TestAppContext) {
    let _g = guard("web");
    let (base, asked) = server();
    let (ws, cx) = open(cx);
    for (md, words) in [("![chart](URL/p.png?q=my%20note)", "chart"), ("![](URL/q.png?q=more)", "URL/q.png?q=more")] {
        let url = md[md.find("URL").unwrap()..md.len() - 1].replace("URL", &base);
        let blocks = reply(&ws, &md.replace("URL", &base), cx);
        assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing was asked of the server");
        assert!(!image::fetching(&url));
        let b = &blocks[0];
        assert!(matches!(b.kind, BlockKind::Text), "{:?}", b.kind);
        assert_eq!(b.text.text, words.replace("URL", &base));
        assert_eq!(b.text.runs[0].marks.link.as_deref(), Some(url.as_str()), "a link to it");
        // A click opens it in the browser, as a link does.
        let i = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len() - 1);
        let at = cx.debug_bounds(Box::leak(format!("agent-reply-{i}").into_boxed_str())).expect("the reply");
        cx.simulate_click(at.origin + gpui::point(gpui::px(8.), at.size.height / 2.), Modifiers::none());
        assert_eq!(cx.opened_url().as_deref(), Some(url.as_str()));
    }
}

#[gpui::test]
fn only_a_file_in_assets_is_drawn(cx: &mut TestAppContext) {
    let _g = guard("files");
    let (ws, cx) = open(cx);
    let assets = crate::persistence::assets_dir();
    std::fs::create_dir_all(&assets).unwrap();
    let mut png = Vec::new();
    image_png(&mut png);
    std::fs::write(assets.join("ours.png"), &png).unwrap();
    let outside = assets.parent().unwrap().join("outside.png");
    std::fs::write(&outside, &png).unwrap();
    let md = format!(
        "![ours](ours.png)\n\n![from the root]({})\n\n![up](../outside.png)\n\n![in a folder](sub/ours.png)",
        outside.display()
    );
    let blocks = reply(&ws, &md, cx);
    assert!(matches!(&blocks[0].kind, BlockKind::Image { src, .. } if src == "ours.png"), "drawn: {:?}", blocks[0].kind);
    let words: Vec<_> = blocks[1..].iter().map(|b| (matches!(b.kind, BlockKind::Image { .. }), b.text.text.clone())).collect();
    assert_eq!(words[..3], [(false, "from the root".into()), (false, "up".into()), (false, "in a folder".into())]);
}

/// A note's web picture is fetched as before.
#[gpui::test]
fn a_notes_web_picture_is_as_today(cx: &mut TestAppContext) {
    let _g = guard("note");
    let (base, asked) = server();
    let (ws, cx) = open(cx);
    let url = format!("{base}/note.png");
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST picture", None).unwrap();
            sh.library.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown(&format!("![a tree]({url})"));
            id
        });
        ws.open(id, window, cx);
    });
    cx.run_until_parked();
    settle(cx);
    assert!(matches!(&ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].kind.clone()), BlockKind::Image { .. }));
    assert_eq!(asked.load(Ordering::SeqCst), 1, "downloaded");
}

/// Pictures inside another block too (a callout's, say).
#[::core::prelude::v1::test]
fn a_picture_inside_another_block_too() {
    use learning_skills_core::{Block, BlockId};
    let pic = Block::new(BlockId(2), BlockKind::Image { src: "https://example.invalid/p.png".into(), alt: Some("inside".into()), width: None });
    let mut outer = Block::new(BlockId(1), BlockKind::Quote);
    outer.children = vec![pic];
    let mut blocks = vec![outer];
    super::only_safe_pictures(&mut blocks);
    let b = &blocks[0].children[0];
    assert!(matches!(b.kind, BlockKind::Text));
    assert_eq!((b.text.text.as_str(), b.text.runs[0].marks.link.as_deref()), ("inside", Some("https://example.invalid/p.png")));
}
