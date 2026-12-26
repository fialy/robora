//! Only safe links open (link-schemes.md): web, mail, phone and note
//! links; an attachment only through the files folder's checks; anything
//! else shows a notice with the target and Copy, and opens nothing.

use super::file_block::OPENED;
use super::render::LinkHit;
use crate::editor::{Editor, EditorEvent, LinkOpen};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};
use std::cell::RefCell;
use std::rc::Rc;

const PDF: &[u8] = b"%PDF-1.4\n%made up for a test\n";

/// A data folder of its own, with `report.pdf` in its files folder, an
/// `.app` folder there, and a link there pointing out of it.
fn files(name: &str) -> (crate::persistence::TestDir, std::path::PathBuf) {
    let d = crate::persistence::TestDir::new(&format!("link-open-{name}"));
    let files = crate::persistence::assets_dir().join(learning_skills_store::files::DIR);
    std::fs::create_dir_all(files.join("Calc.app/Contents")).unwrap();
    std::fs::write(files.join("report.pdf"), PDF).unwrap();
    let outside = crate::persistence::assets_dir().join("outside.pdf");
    std::fs::write(&outside, PDF).unwrap();
    std::os::unix::fs::symlink(&outside, files.join("out.pdf")).unwrap();
    (d, files)
}

/// An editor on a note with one line, linked to `target`.
fn open<'a>(target: &str, cx: &'a mut TestAppContext) -> (Entity<Editor>, &'a mut VisualTestContext, Rc<RefCell<Vec<String>>>) {
    let (ed, cx, seen, _) = open_with_packs(target, cx);
    (ed, cx, seen)
}

/// As `open`, and the pack links it asked the app to open.
fn open_with_packs<'a>(target: &str, cx: &'a mut TestAppContext) -> (Entity<Editor>, &'a mut VisualTestContext, Rc<RefCell<Vec<String>>>, Rc<RefCell<Vec<String>>>) {
    OPENED.with(|o| o.borrow_mut().clear());
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut b = Block::new(BlockId(1), BlockKind::Text);
    b.text = RichText::plain("Open the link here.");
    b.text.update_marks(5..13, |m| m.link = Some(target.to_string()));
    let doc = Document { blocks: vec![b], ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let packs = Rc::new(RefCell::new(Vec::new()));
    let (s, k) = (seen.clone(), packs.clone());
    cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| match ev {
            EditorEvent::OpenSlug { target, .. } => s.borrow_mut().push(target.clone()),
            EditorEvent::OpenPack(link) => k.borrow_mut().push(link.clone()),
            _ => {}
        })
        .detach()
    });
    (ed, cx, seen, packs)
}

fn click(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    let p = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(1)).expect("laid out").rects_for(6..9)[0].center());
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_mouse_down(p, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn menu_open(ed: &Entity<Editor>, target: &str, cx: &mut VisualTestContext) {
    ed.update(cx, |ed, cx| ed.open_link_from_menu(&LinkHit::Url(target.into()), LinkOpen::Here, cx));
    cx.run_until_parked();
}

fn notice(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
    ed.read_with(cx, |ed, _| ed.notice.clone())
}

/// Opened nothing, and said so with the target and Copy.
fn refused(ed: &Entity<Editor>, target: &str, cx: &mut VisualTestContext, seen: &Rc<RefCell<Vec<String>>>) {
    assert_eq!(cx.opened_url(), None, "{target}: nothing opened");
    assert!(OPENED.with(|o| o.borrow().is_empty()), "{target}: no file opened");
    assert!(seen.borrow().is_empty(), "{target}: no note followed");
    let n = notice(ed, cx).unwrap_or_default();
    assert!(n.contains("This link wasn\u{2019}t opened"), "{target}: {n:?}");
    assert_eq!(ed.read_with(cx, |ed, _| ed.notice_copy.clone()).as_deref(), Some(target.trim()), "{target}: Copy has it");
}

#[gpui::test]
fn an_app_behind_a_file_link_opens_nothing_by_click_or_menu(cx: &mut TestAppContext) {
    let _d = files("an_app_behind_a_file_link_opens_nothing_by_click_or_menu");
    let t = "file:///Applications/Calculator.app";
    let (ed, cx, seen) = open(t, cx);
    click(&ed, cx);
    refused(&ed, t, cx, &seen);
    ed.update(cx, |ed, _| ed.notice = None);
    menu_open(&ed, t, cx);
    refused(&ed, t, cx, &seen);
}

#[gpui::test]
fn other_schemes_open_nothing(cx: &mut TestAppContext) {
    let _d = files("other_schemes_open_nothing");
    for t in ["javascript:alert(1)", "JaVaScRiPt:alert(1)", "foo:bar", "app:x", "data:text/html,x", "example.com"] {
        let (ed, cx, seen) = open(t, cx);
        click(&ed, cx);
        refused(&ed, t, cx, &seen);
    }
}

#[gpui::test]
fn copy_puts_the_target_on_the_clipboard(cx: &mut TestAppContext) {
    let _d = files("copy_puts_the_target_on_the_clipboard");
    let t = "foo:bar";
    let (ed, cx, _) = open(t, cx);
    click(&ed, cx);
    let r = cx.debug_bounds("notice-copy").expect("Copy is drawn");
    cx.simulate_click(r.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(t));
}

/// A YouTube video plays in the app: not in the browser, by any way of
/// following its link. Its menu still has the browser.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_youtube_video_plays_in_the_app(cx: &mut TestAppContext) {
    let _d = files("a_youtube_video_plays_in_the_app");
    let t = "https://www.youtube.com/watch?v=jNQXAC9IVRw&t=30";
    let (ed, cx, _) = open(t, cx);
    let played = Rc::new(RefCell::new(Vec::new()));
    let p = played.clone();
    cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| {
            if let EditorEvent::PlayVideo { video, block } = ev {
                p.borrow_mut().push((video.id().to_string(), *block));
            }
        })
        .detach()
    });
    click(&ed, cx);
    menu_open(&ed, t, cx);
    assert_eq!(*played.borrow(), vec![("jNQXAC9IVRw".to_string(), Some(BlockId(1))); 2]);
    assert_eq!(cx.opened_url(), None, "not the browser");
    // The menu's row.
    let p = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(1)).unwrap().rects_for(6..9)[0].center());
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let row = cx.debug_bounds("ctx-link-browser").expect("Open in Browser");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.opened_url().is_some_and(|u| u.starts_with("https://www.youtube.com/watch?v=jNQXAC9IVRw")));
    assert_eq!(played.borrow().len(), 2);
}

/// A page with a copy here opens in its window, one the assistant made too;
/// without a copy a claude.ai link is a web link, and a made page's says why
/// nothing opens.
#[gpui::test]
fn a_saved_page_opens_here_and_only_with_its_copy(cx: &mut TestAppContext) {
    let _d = files("a_saved_page_opens_here_and_only_with_its_copy");
    let pages = crate::persistence::app_dir().join("pages");
    std::fs::create_dir_all(pages.join("madeUpPage1")).unwrap();
    std::fs::write(pages.join("madeUpPage1/page.html"), "<title>Made up</title>").unwrap();
    let (made, _) = learning_skills_lesson::Saved::make(&pages, "A ball", "<!DOCTYPE html></html>", "0123456789abcdef").unwrap();
    for t in ["https://claude.ai/artifact/madeUpPage1", &made] {
        let (ed, cx, seen) = open(t, cx);
        let before = cx.update(|_, cx| cx.windows().len());
        click(&ed, cx);
        assert_eq!(cx.update(|_, cx| cx.windows().len()), before + 1, "{t}: its window");
        assert_eq!((cx.opened_url(), notice(&ed, cx)), (None, None), "{t}");
        assert!(seen.borrow().is_empty() && OPENED.with(|o| o.borrow().is_empty()), "{t}");
    }
    let gone = "a-ball-fedcba9876543210.html";
    let (ed, cx, _) = open(gone, cx);
    click(&ed, cx);
    assert_eq!(cx.opened_url(), None);
    assert_eq!(notice(&ed, cx).as_deref(), Some(crate::page_window::ELSEWHERE));
    let web = "https://claude.ai/artifact/notSaved99";
    let (ed, cx, _) = open(web, cx);
    click(&ed, cx);
    assert_eq!(cx.opened_url().as_deref(), Some(web), "the browser");
}

/// In a table: the table's block, which the note keeps.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_youtube_link_in_a_cell_names_its_table(cx: &mut TestAppContext) {
    let _d = files("a_youtube_link_in_a_cell_names_its_table");
    let t = "https://youtu.be/jNQXAC9IVRw";
    let (ed, cx, _) = open(t, cx);
    let doc = learning_skills_core::format::markdown::from_markdown(&format!("| a | b |\n|---|---|\n| [x]({t}) | c |\n"));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| {
            if let EditorEvent::PlayVideo { block, .. } = ev {
                s.borrow_mut().push(*block);
            }
        })
        .detach()
    });
    let table = ed.update(cx, |ed, _| {
        ed.core.doc.blocks = doc;
        ed.core.doc.blocks[0].id = BlockId(1);
        ed.core.ensure_cell_ids();
        ed.core.touch();
        let b = &ed.core.doc.blocks[0];
        let BlockKind::Table(t) = &b.kind else { panic!("a table") };
        let cell = t.rows[1][0].id;
        assert_ne!(cell, b.id);
        ed.core.sel = Some(learning_skills_core::Sel::caret(learning_skills_core::Pos { block: cell, offset: 0 }));
        b.id
    });
    menu_open(&ed, t, cx);
    assert_eq!(*seen.borrow(), [Some(table)]);
}

#[gpui::test]
fn other_youtube_pages_and_look_alikes_go_to_the_system(cx: &mut TestAppContext) {
    let _d = files("other_youtube_pages_and_look_alikes_go_to_the_system");
    for t in ["https://www.youtube.com/@someone", "https://youtube.com.example.com/watch?v=jNQXAC9IVRw", "https://example.com/youtu.be/jNQXAC9IVRw", "http://youtu.be/x"] {
        let (ed, cx, _) = open(t, cx);
        click(&ed, cx);
        assert_eq!(cx.opened_url().as_deref(), Some(t));
    }
}

#[gpui::test]
fn web_mail_and_phone_go_to_the_system(cx: &mut TestAppContext) {
    let _d = files("web_mail_and_phone_go_to_the_system");
    for t in ["https://example.com", "HTTP://example.org/a", "mailto:a@example.com", "tel:+15550100"] {
        let (ed, cx, _) = open(t, cx);
        click(&ed, cx);
        assert_eq!(cx.opened_url().as_deref(), Some(t), "a click");
        assert_eq!(notice(&ed, cx), None);
    }
    let (ed, cx, _) = open("https://example.com/m", cx);
    menu_open(&ed, "https://example.com/m", cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/m"), "the menu's Open");
}

#[gpui::test]
fn a_bare_hash_is_a_jump_in_the_same_note(cx: &mut TestAppContext) {
    let _d = files("a_bare_hash_is_a_jump_in_the_same_note");
    for t in ["#Heading", "#^blk1"] {
        let (ed, cx, seen) = open(t, cx);
        click(&ed, cx);
        assert_eq!(*seen.borrow(), [t.to_string()], "followed as a note link, the note left empty");
        assert_eq!(cx.opened_url(), None);
    }
}

#[gpui::test]
fn an_empty_target_does_nothing(cx: &mut TestAppContext) {
    let _d = files("an_empty_target_does_nothing");
    let (ed, cx, seen) = open("https://example.com", cx);
    menu_open(&ed, "  ", cx);
    assert_eq!(cx.opened_url(), None);
    assert!(seen.borrow().is_empty());
    assert_eq!(notice(&ed, cx), None, "and says nothing");
}

#[gpui::test]
fn an_attachment_opens_through_the_files_checks(cx: &mut TestAppContext) {
    let (_d, files) = files("an_attachment_opens_through_the_files_checks");
    let real = files.canonicalize().unwrap().join("report.pdf");
    let url = format!("file://{}", files.join("report.pdf").display());
    for t in ["report.pdf", url.as_str()] {
        let (ed, cx, _) = open(t, cx);
        click(&ed, cx);
        assert_eq!(cx.opened_url(), None, "{t}: not as a URL");
        assert_eq!(OPENED.with(|o| o.borrow().clone()), [vec![real.to_string_lossy().to_string()]], "{t}: in its default app, as a File block opens it");
        assert_eq!(notice(&ed, cx), None);
    }
}

#[gpui::test]
fn what_isnt_an_attachment_is_refused(cx: &mut TestAppContext) {
    let (_d, files) = files("what_isnt_an_attachment_is_refused");
    let outside = crate::persistence::assets_dir().join("outside.pdf");
    let targets = [
        "../outside.pdf".to_string(),
        outside.display().to_string(),
        format!("file://{}", outside.display()),
        format!("file://{}/../outside.pdf", files.display()),
        "out.pdf".to_string(),
        format!("file://{}", files.join("out.pdf").display()),
        "Calc.app".to_string(),
        format!("file://{}", files.join("Calc.app").display()),
        "missing.pdf".to_string(),
    ];
    for t in &targets {
        let (ed, cx, seen) = open(t, cx);
        click(&ed, cx);
        refused(&ed, t, cx, &seen);
    }
}

/// The app's own pack link ("Open in Robora") opens Find Packs inside the
/// app, never through the system; a bad one, or another robora: link, is
/// refused.
#[gpui::test]
fn a_pack_link_opens_in_the_app_and_a_bad_one_is_refused(cx: &mut TestAppContext) {
    let _d = files("a_pack_link_opens_in_the_app_and_a_bad_one_is_refused");
    let good = "robora://pack/pk_0123456789abcdef0123456789abcdef";
    let (ed, cx2, _, packs) = open_with_packs(good, cx);
    click(&ed, cx2);
    assert_eq!(*packs.borrow(), [good.to_string()]);
    assert_eq!(cx2.opened_url(), None, "not through the system");
    assert_eq!(notice(&ed, cx2), None);
    for bad in ["robora://pack/pk_0123", "robora://pack/../../etc/passwd", "robora://note/pk_0123456789abcdef0123456789abcdef", "robora://settings"] {
        let (ed, cx, seen, packs) = open_with_packs(bad, cx);
        click(&ed, cx);
        assert!(packs.borrow().is_empty(), "{bad}");
        refused(&ed, bad, cx, &seen);
    }
}

/// A target with a control character in it is refused, whatever its
/// scheme.
#[gpui::test]
fn a_target_with_a_control_character_is_refused(cx: &mut TestAppContext) {
    let _d = files("a_target_with_a_control_character_is_refused");
    for bad in ["https://a.example/\nx", "https://a.example/\tx", "mailto:a@example.com\u{7f}"] {
        let (ed, cx, seen) = open(bad, cx);
        click(&ed, cx);
        refused(&ed, bad, cx, &seen);
    }
}

/// Two different links refused while a delete's Undo shows: each waits as
/// its own notice, and once the Undo has gone each shows in turn with its
/// own target behind Copy.
#[gpui::test]
fn two_refused_links_during_an_undo_each_keep_their_own_copy(cx: &mut TestAppContext) {
    let _d = files("two_refused_links_during_an_undo_each_keep_their_own_copy");
    let (ed, cx, _) = open("https://example.com", cx);
    ed.update(cx, |ed, cx| ed.show_notice_with_undo("Deleted \u{201c}SYNC TEST A\u{201d}.".into(), "uid-a".into(), cx));
    menu_open(&ed, "foo:one", cx);
    menu_open(&ed, "bar:two", cx);
    let copy = |ed: &Entity<Editor>, cx: &mut VisualTestContext| ed.read_with(cx, |ed, _| (ed.notice_undo.clone(), ed.notice_copy.clone()));
    assert_eq!(copy(&ed, cx), (Some("uid-a".into()), None), "the Undo keeps its place, with no Copy");
    cx.executor().advance_clock(crate::trash_ui::UNDO_FOR + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(copy(&ed, cx), (None, Some("foo:one".into())), "the first refused link's own notice");
    cx.executor().advance_clock(std::time::Duration::from_secs(9));
    cx.run_until_parked();
    assert_eq!(copy(&ed, cx), (None, Some("bar:two".into())), "then the second's, with its own target");
}
