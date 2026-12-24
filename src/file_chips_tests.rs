//! What he sees of the files he hands the AI (`file_chips.rs`): a chip for
//! each file waiting with its ×, the long-document warning, what wasn't
//! taken until he types, the button's open panel, files dropped on the
//! panel, ⌘V of copied files or a screenshot, and the Settings line.

use crate::app::Workspace;
use crate::design::text_field::Paste;
use gpui::{ClipboardEntry, ClipboardItem, ClipboardString, Entity, ExternalPaths, Focusable, Image, ImageFormat, TestAppContext, VisualTestContext};
use std::path::PathBuf;

fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workspace>, &'a mut VisualTestContext, impl Sized + use<>) {
    let dir = crate::persistence::held_test_dir(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx, dir)
}

fn drawn(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(Box::leak(s.to_string().into_boxed_str())).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx.debug_bounds(Box::leak(s.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{s} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn waiting(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).attachments.as_ref().map(|a| a.waiting().map(|f| f.name.clone()).collect()).unwrap_or_default())
}

/// Wait for files read off the main thread.
fn settle(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    for _ in 0..100 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("not done in time");
}

fn source(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-chips-from-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A chip for each file waiting, with its kind and size; past 20 pages
/// the warning; the × takes it off; what wasn't taken is said until he
/// types; sent, the chips go.
#[gpui::test]
fn each_file_waiting_has_a_chip_with_its_x(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "chips");
    assert!(!drawn(cx, "agent-files"), "nothing to show");
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.hand_over_bytes("SYNC TEST notes.md", b"# Sound", None, cx);
            c.hand_over_bytes("SYNC TEST zip.zip", b"PK\x03\x04\x14\x00\x00\x00", None, cx);
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(drawn(cx, "agent-file-1") && !drawn(cx, "agent-file-2"));
    assert!(drawn(cx, "agent-file-refused-0"), "the zip is said");
    let pages: Vec<Option<&str>> = (0..21).map(|_| Some("SYNC TEST page")).collect();
    let pdf = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.hand_over_bytes("SYNC TEST long.pdf", &crate::pdf::tests::make_pdf(&pages), None, cx))).unwrap();
    settle(cx, |cx| drawn(cx, &format!("agent-file-warning-{pdf}")));
    // He types: what wasn't taken is no longer said.
    ws.update_in(cx, |ws, window, cx| {
        let h = ws.agent_field.focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.simulate_input("x");
    cx.run_until_parked();
    assert!(!drawn(cx, "agent-file-refused-0"));
    // The ✕'s 28pt hit area stays inside its own chip.
    let (chip, x) = (cx.debug_bounds("agent-file-1").unwrap(), cx.debug_bounds("agent-file-remove-1").unwrap());
    assert!(x.size.width >= gpui::px(28.) && x.left() >= chip.left() && x.right() <= chip.right() && x.top() >= chip.top() && x.bottom() <= chip.bottom(), "{x:?} in {chip:?}");
    click(cx, "agent-file-remove-1");
    assert_eq!(waiting(&ws, cx), ["SYNC TEST long.pdf"]);
    assert!(!drawn(cx, "agent-file-1"));
}

/// The button opens the system's open panel; what he picks is handed over.
#[gpui::test]
fn the_button_opens_the_open_panel(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "chips-pick");
    let from = source("pick");
    let f = from.join("SYNC TEST picked.md");
    std::fs::write(&f, "# Picked").unwrap();
    click(cx, "agent-add-file");
    assert!(cx.did_prompt_for_paths(), "the open panel opens");
    cx.simulate_path_prompt_response(move |_| Some(vec![f]));
    settle(cx, |cx| !waiting(&ws, cx).is_empty());
    assert_eq!(waiting(&ws, cx), ["SYNC TEST picked.md"]);
    assert!(drawn(cx, "agent-file-1"));
    let _ = std::fs::remove_dir_all(&from);
}

/// Files dropped on the panel are handed over; a folder dropped with them
/// is said.
#[gpui::test]
fn files_dropped_on_the_panel_are_handed_over(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "chips-drop");
    let from = source("drop");
    let f = from.join("SYNC TEST dropped.md");
    std::fs::write(&f, "# Dropped").unwrap();
    let at = cx.debug_bounds("agent-transcript").or_else(|| cx.debug_bounds("agent-panel")).expect("the panel").center();
    cx.simulate_event(gpui::FileDropEvent::Entered { position: at, paths: gpui::ExternalPaths(vec![f, from.clone()].into()) });
    cx.simulate_event(gpui::FileDropEvent::Submit { position: at });
    settle(cx, |cx| ws.read_with(cx, |ws, cx| !ws.chat.read(cx).file_refusals.is_empty()));
    assert_eq!(waiting(&ws, cx), ["SYNC TEST dropped.md"]);
    ws.read_with(cx, |ws, cx| assert_eq!(ws.chat.read(cx).file_refusals, [crate::attachments::NOT_A_FILE]));
    let _ = std::fs::remove_dir_all(&from);
}

/// ⌘V in the composer: copied files are handed over, not their names
/// typed; a screenshot alone is a picture; text is text, as ever.
#[gpui::test]
fn pasting_files_or_a_screenshot_hands_them_over(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "chips-paste");
    let from = source("paste");
    let f = from.join("SYNC TEST copied.md");
    std::fs::write(&f, "# Copied").unwrap();
    ws.update_in(cx, |ws, window, cx| {
        let h = ws.agent_field.focus_handle(cx);
        window.focus(&h, cx)
    });
    let files = ClipboardItem { entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(vec![f].into())), ClipboardEntry::String(ClipboardString::new("SYNC TEST copied.md".into()))] };
    cx.write_to_clipboard(files);
    cx.dispatch_action(Paste);
    settle(cx, |cx| !waiting(&ws, cx).is_empty());
    assert_eq!(waiting(&ws, cx), ["SYNC TEST copied.md"]);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "", "no name typed");
    let mut png = Vec::new();
    ::image::RgbImage::new(4, 3).write_to(&mut std::io::Cursor::new(&mut png), ::image::ImageFormat::Png).unwrap();
    cx.write_to_clipboard(ClipboardItem { entries: vec![ClipboardEntry::Image(Image { format: ImageFormat::Png, bytes: png, id: 1 })] });
    cx.dispatch_action(Paste);
    cx.run_until_parked();
    assert_eq!(waiting(&ws, cx), ["SYNC TEST copied.md", "Pasted picture.png"]);
    cx.write_to_clipboard(ClipboardItem::new_string("SYNC TEST words".into()));
    cx.dispatch_action(Paste);
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "SYNC TEST words");
    assert_eq!(waiting(&ws, cx).len(), 2);
    let _ = std::fs::remove_dir_all(&from);
}

/// Settings says where a file's content goes, and no more than that.
#[test]
fn the_settings_line_promises_no_more_than_is_true() {
    let line = crate::assistants::FILES_GO;
    assert!(line.contains("stay on this Mac") && line.contains("goes where your text goes"));
    assert!(!line.to_lowercase().contains("never"), "a reply may name a file: nothing is promised never to leave");
}
