//! A recording's menu and Rename… (docs/tasks/recordings.md, part 4).

use super::clip_block::tests::last;
use super::clip_menu::save_name;
use super::image::LAUNCHED;
use crate::app::Workspace;
use crate::clip::tests::{LEN, ONE, TWO, sel, setup, sounding, wait};
use crate::recording::tests::{B, RECORDED, click, edit, flush, note, notice, open, start};
use gpui::{Entity, Modifiers, MouseButton, MouseDownEvent, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};
use std::path::PathBuf;

const ROWS: [&str; 7] = ["ctx-clip-play", "ctx-clip-rename", "ctx-clip-try", "ctx-clip-again", "ctx-clip-save", "ctx-clip-finder", "ctx-clip-delete"];

fn right_click(b: BlockId, cx: &mut VisualTestContext) {
    let p = cx.debug_bounds(sel("audio-pill", b)).unwrap().origin + point(px(5.), px(5.));
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

/// The menu's rows that are shown.
fn rows(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let mut all: Vec<_> = ROWS.into_iter().chain(["ctx-clip-stop", "ctx-cut", "ctx-pic-open"]).filter_map(|r| cx.debug_bounds(r).map(|b| (b.top(), r))).collect();
    all.sort_by(|a, b| a.partial_cmp(b).unwrap());
    all.into_iter().map(|(_, r)| r).collect()
}

fn blocks(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Block> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.clone())
}

fn block(ws: &Entity<Workspace>, b: BlockId, cx: &mut VisualTestContext) -> Block {
    blocks(ws, cx).into_iter().find(|x| x.id == b).expect("the block")
}

fn undo(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    edit(ws, cx, |c| assert!(c.undo()));
}

/// Rename… from the menu, `text` typed over what's there, and a key.
fn rename(b: BlockId, text: &str, key: &str, cx: &mut VisualTestContext) {
    right_click(b, cx);
    click("ctx-clip-rename", cx);
    assert!(cx.debug_bounds(sel("audio-rename", b)).is_some(), "a field in its place");
    if text.is_empty() { cx.simulate_keystrokes("backspace") } else { cx.simulate_input(text) }
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert!(cx.debug_bounds(sel("audio-rename", b)).is_none(), "closed");
}

fn file(ws: &Entity<Workspace>, b: BlockId, cx: &mut VisualTestContext) -> PathBuf {
    match block(ws, b, cx).kind {
        // Its file in audio/, as the app finds it (a bare name since
        // 2026-12-22).
        BlockKind::Audio { src, .. } => crate::recording::clip_file(&src).unwrap_or_else(|| src.into()),
        k => panic!("{k:?}"),
    }
}

#[gpui::test]
fn its_rows_by_right_click_the_dots_and_the_keys(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-rows", cx);
    right_click(ONE, cx);
    assert_eq!(rows(cx), ROWS);
    assert!(last(ONE).lit, "it's selected");
    click("ctx-clip-play", cx);
    assert_eq!((rows(cx), sounding().len()), (vec![], 1));
    wait(1., cx);
    click(sel("audio-more", ONE), cx);
    assert_eq!(rows(cx), ROWS);
    click("ctx-clip-play", cx);
    assert_eq!(sounding(), [], "Pause");
    edit(&ws, cx, |c| c.sel = Some(Sel::caret(Pos { block: TWO, offset: 0 })));
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert_eq!(rows(cx), ROWS);
    LAUNCHED.with(|l| l.borrow_mut().clear());
    click("ctx-clip-finder", cx);
    // The file the check resolved (`recording::clip_file`).
    let f = file(&ws, TWO, cx).canonicalize().unwrap();
    assert_eq!(LAUNCHED.with(|l| l.borrow().clone()), [("reveal", f)]);
}

#[gpui::test]
fn rename_in_place_is_one_undo_step(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-rename", cx);
    let name = |cx: &mut VisualTestContext| block(&ws, ONE, cx).text.text;
    let before = blocks(&ws, cx);
    rename(ONE, "A new name", "enter", cx);
    assert_eq!(name(cx), "A new name", "typed over the old one");
    flush(&ws, cx);
    let saved = crate::persistence::open_library().unwrap();
    assert_eq!(saved.get(n).unwrap().blocks.iter().find(|b| b.id == ONE).unwrap().clip_name(), Some("A new name"));
    undo(&ws, cx);
    assert_eq!(blocks(&ws, cx), before);
    rename(ONE, "Not this", "escape", cx);
    assert_eq!(name(cx), "Lecture 1");
    // At most 100 characters; spaces at the ends go.
    rename(ONE, &format!(" {}", "x".repeat(300)), "enter", cx);
    assert_eq!(name(cx), "x".repeat(99));
    // Empty: called after its date again.
    rename(ONE, "", "enter", cx);
    let b = block(&ws, ONE, cx);
    assert!(b.text.is_empty());
    let f = file(&ws, ONE, cx);
    assert!(crate::clip_name::shown(&b, f.to_str().unwrap()).starts_with("Recording, "));
    // Return on that date changes nothing: it isn't written down.
    let rev = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.revision());
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.revision()), rev);
}

/// A double click on the name; a click elsewhere saves.
#[gpui::test]
fn a_double_click_renames_and_a_click_elsewhere_saves(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-double", cx);
    // Losing the focus counts only in the window in front.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let p = cx.debug_bounds(sel("audio-name", ONE)).unwrap().origin + point(px(8.), px(8.));
    for click_count in [1, 2] {
        cx.simulate_event(MouseDownEvent { position: p, modifiers: Modifiers::none(), button: MouseButton::Left, click_count, first_mouse: false });
        cx.simulate_event(gpui::MouseUpEvent { position: p, modifiers: Modifiers::none(), button: MouseButton::Left, click_count });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds(sel("audio-rename", ONE)).is_some(), click_count == 2);
    }
    cx.simulate_input("Two words");
    cx.run_until_parked();
    click(sel("audio-rename", ONE), cx);
    assert!(cx.debug_bounds(sel("audio-rename", ONE)).is_some(), "a click in it");
    let r = cx.debug_bounds(sel("audio-rename", ONE)).unwrap();
    cx.simulate_click(point(r.left() + px(2.), r.center().y), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds(sel("audio-rename", ONE)).is_some(), "nor at its edge");
    assert_eq!(sounding(), [], "its space is a space");
    let p = cx.debug_bounds("editor-row-1").unwrap().center();
    cx.simulate_click(p, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(block(&ws, ONE, cx).text.text, "Two words");
    assert!(cx.debug_bounds(sel("audio-rename", ONE)).is_none());
}

/// Words the old bug let in stay in the note, under it.
#[gpui::test]
fn renaming_one_with_hidden_words_keeps_them(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-hidden", cx);
    let words = "my notes\nof the lecture";
    edit(&ws, cx, |c| {
        c.doc.blocks.iter_mut().find(|b| b.id == ONE).unwrap().text = RichText::plain(words);
        c.touch();
    });
    let before = blocks(&ws, cx);
    for key in ["enter", "escape"] {
        right_click(ONE, cx);
        click("ctx-clip-rename", cx);
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(blocks(&ws, cx), before, "{key} at once changes nothing");
    }
    rename(ONE, "Lecture 1", "enter", cx);
    let now = blocks(&ws, cx);
    let i = now.iter().position(|b| b.id == ONE).unwrap();
    assert_eq!((now[i].clip_name(), now[i + 1].text.text.as_str()), (Some("Lecture 1"), words));
    undo(&ws, cx);
    assert_eq!(blocks(&ws, cx), before);
}

#[test]
fn save_as_suggests_a_safe_name() {
    for (name, file) in [
        ("Lecture 3 (part 1)", "Lecture 3 (part 1).m4a"),
        ("Recording, 21 Dec 2026, 13:20", "Recording, 21 Dec 2026, 13-20.m4a"),
        ("a/b\\c:d", "a-b-c-d.m4a"),
        ("../../x", "-..-x.m4a"),
        (".hidden", "hidden.m4a"),
        ("..", "Recording.m4a"),
        ("  ", "Recording.m4a"),
        ("two\nlines", "two-lines.m4a"),
    ] {
        assert_eq!(save_name(name, "m4a"), file, "{name:?}");
    }
    assert!(save_name(&"x".repeat(300), "m4a").len() <= 84);
}

#[gpui::test]
fn save_as_copies_and_never_moves(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-save", cx);
    let own = file(&ws, ONE, cx);
    let bytes = std::fs::read(&own).unwrap();
    let to = crate::persistence::app_dir().join("copy.m4a");
    for pick in [to.clone(), own.clone()] {
        right_click(ONE, cx);
        click("ctx-clip-save", cx);
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(move |_| Some(pick));
        cx.run_until_parked();
    }
    assert_eq!(std::fs::read(&to).unwrap(), bytes);
    assert_eq!(std::fs::read(&own).unwrap(), bytes, "still there, also when it's saved onto itself");
    let nowhere = crate::persistence::app_dir().join("no folder").join("x.m4a");
    right_click(ONE, cx);
    click("ctx-clip-save", cx);
    cx.simulate_new_path_selection(move |_| Some(nowhere));
    cx.run_until_parked();
    assert!(notice(&ws, cx).starts_with("Couldn't save the recording"));
}

/// Without its file: only Rename… and Delete do something.
#[gpui::test]
fn without_its_file(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-gone", cx);
    std::fs::remove_file(file(&ws, ONE, cx)).unwrap();
    LAUNCHED.with(|l| l.borrow_mut().clear());
    right_click(ONE, cx);
    for row in ["ctx-clip-play", "ctx-clip-save", "ctx-clip-finder"] {
        click(row, cx);
        assert_eq!(rows(cx), ROWS, "{row} is greyed: the menu stays");
    }
    assert!(sounding().is_empty() && !cx.did_prompt_for_new_path() && LAUNCHED.with(|l| l.borrow().is_empty()));
    cx.simulate_keystrokes("escape");
    rename(ONE, "Still named", "enter", cx);
    assert_eq!(block(&ws, ONE, cx).clip_name(), Some("Still named"));
    right_click(ONE, cx);
    click("ctx-clip-delete", cx);
    assert!(blocks(&ws, cx).iter().all(|b| b.id != ONE));
}

/// Its file stays, so undo brings back one that plays.
#[gpui::test]
fn delete_stops_it_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-delete", cx);
    let own = file(&ws, ONE, cx);
    let before = blocks(&ws, cx);
    click(sel("audio-play", ONE), cx);
    right_click(ONE, cx);
    click("ctx-clip-delete", cx);
    assert_eq!(blocks(&ws, cx).len(), before.len() - 1);
    flush(&ws, cx);
    assert!(sounding().is_empty() && own.is_file());
    undo(&ws, cx);
    assert_eq!(blocks(&ws, cx), before);
    click(sel("audio-play", ONE), cx);
    assert_eq!(sounding().len(), 1);
    assert_eq!(LEN, 20.);
}

/// While it records: Stop and Delete. Delete ends it and keeps the sound:
/// a line says where, and undo brings the block back with it.
#[gpui::test]
fn while_it_records_stop_and_delete(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-records", cx);
    RECORDED.set(3.);
    start(&ws, B, cx);
    right_click(B, cx);
    assert_eq!(rows(cx), ["ctx-clip-stop", "ctx-clip-delete"]);
    click("ctx-clip-delete", cx);
    flush(&ws, cx);
    assert!(blocks(&ws, cx).iter().all(|b| b.id != B));
    let said = notice(&ws, cx);
    assert!(said.starts_with("The recording stopped: its place in the note was deleted. It\u{2019}s kept as "), "{said}");
    let kept = std::fs::read_dir(crate::persistence::app_dir().join("audio")).unwrap().count();
    assert_eq!(kept, 3, "the sound so far, beside the two there");
    undo(&ws, cx);
    let f = file(&ws, B, cx);
    assert!(f.is_file(), "back as a finished recording: {f:?}");
    click(sel("audio-play", B), cx);
    assert_eq!(sounding().len(), 1);
    // Stop, from the menu.
    edit(&ws, cx, |c| c.doc.blocks.push(Block::new(BlockId(900), BlockKind::Text)));
    start(&ws, BlockId(900), cx);
    right_click(BlockId(900), cx);
    click("ctx-clip-stop", cx);
    assert!(file(&ws, BlockId(900), cx).is_file());
}

/// What the window's user does to leave the note.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leave {
    Back,
    Sidebar,
    SwitchTab,
    CloseTab,
    ClosePane,
    NewNote,
    Duplicate,
    CloseWindow,
    CloseButton,
    LastWindow,
    Quit,
}

/// A name being typed goes into its own note, on disk, however the note
/// is left. The note that comes instead is untouched, and has no field.
fn leaving_keeps_the_name(how: Leave, cx: &mut TestAppContext) {
    let mut second = cx.clone();
    let (_g, ws, n, cx) = setup("menu-leave", cx);
    cx.update(|window, _| window.activate_window());
    let other = note(&ws, "SYNC TEST other", cx);
    ws.update_in(cx, |ws, window, cx| match how {
        // Two tabs, or a pane beside it.
        Leave::SwitchTab | Leave::CloseTab => ws.open_in_new_tab(n, false, window, cx),
        Leave::ClosePane => ws.split_with(n, crate::app::panes::Side::Right, window, cx),
        _ => ws.open(n, window, cx),
    });
    cx.run_until_parked();
    let before = crate::persistence::open_library().unwrap().get(other).cloned();
    // The note in another window: it must have the name as well.
    let closes = matches!(how, Leave::CloseWindow | Leave::CloseButton);
    let two = closes.then(|| {
        let (b, bcx) = open(&mut second);
        b.update_in(bcx, |ws, window, cx| ws.open(n, window, cx));
        bcx.run_until_parked();
        (b, bcx)
    });
    cx.update(|window, _| window.activate_window());
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).clip_edit.is_some()), "{how:?}: still open");
    // (A window held here wouldn't be let go.)
    let closes = closes || how == Leave::LastWindow;
    let ws = (!closes).then_some(ws);
    let shown = ws.as_ref();
    match how {
        Leave::Back => crate::test_keys::press_command(cx, "nav.back"),
        Leave::Sidebar => click(Box::leak(format!("row-title-{}", other.0).into_boxed_str()), cx),
        Leave::SwitchTab => shown.unwrap().update_in(cx, |ws, window, cx| ws.switch_tab(0, window, cx)),
        Leave::CloseTab => cx.simulate_keystrokes("cmd-w"),
        Leave::ClosePane => shown.unwrap().update_in(cx, |ws, window, cx| assert!(ws.close_focused_pane(window, cx))),
        Leave::NewNote => shown.unwrap().update(cx, |ws, cx| _ = ws.make_doc(None, cx)),
        Leave::Duplicate => shown.unwrap().update_in(cx, |ws, window, cx| ws.duplicate_doc(n, window, cx)),
        Leave::CloseWindow => cx.simulate_keystrokes("cmd-shift-w"),
        Leave::CloseButton | Leave::LastWindow => cx.update(|window, _| window.remove_window()),
        Leave::Quit => cx.cx.app.borrow_mut().shutdown(),
    }
    if how != Leave::Quit {
        cx.run_until_parked();
    }
    if let Some(ws) = ws.filter(|_| how != Leave::Quit) {
        ws.read_with(cx, |ws, cx| {
            assert_ne!(ws.current, Some(n), "{how:?}: left");
            assert!(ws.editor.read(cx).clip_edit.is_none(), "{how:?}: no field");
        });
    }
    let name = |doc: &learning_skills_core::Document| doc.blocks.iter().find(|b| b.id == ONE).unwrap().text.text.clone();
    let lib = crate::persistence::open_library().unwrap();
    assert_eq!(name(lib.get(n).unwrap()), "Typed", "{how:?}: on disk, in its note");
    assert_eq!(lib.get(other).map(|d| &d.blocks), before.as_ref().map(|d| &d.blocks), "{how:?}: the other one");
    if let Some((b, bcx)) = two {
        bcx.run_until_parked();
        assert_eq!(b.read_with(bcx, |ws, cx| name(&ws.editor.read(cx).core.doc)), "Typed", "{how:?}: the other window");
    }
}

#[gpui::test]
fn leaving_by_back_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::Back, cx);
}

#[gpui::test]
fn leaving_by_the_sidebar_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::Sidebar, cx);
}

#[gpui::test]
fn leaving_by_another_tab_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::SwitchTab, cx);
}

#[gpui::test]
fn leaving_by_closing_the_tab_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::CloseTab, cx);
}

#[gpui::test]
fn leaving_by_closing_the_pane_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::ClosePane, cx);
}

#[gpui::test]
fn leaving_by_a_new_note_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::NewNote, cx);
}

#[gpui::test]
fn leaving_by_duplicating_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::Duplicate, cx);
}

#[gpui::test]
fn leaving_by_closing_the_window_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::CloseWindow, cx);
}

#[gpui::test]
fn leaving_by_the_close_button_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::CloseButton, cx);
}

#[gpui::test]
fn leaving_by_quitting_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::Quit, cx);
}

/// The note `n` shown again as a sync round does, changed by `f`.
fn reload(ws: &Entity<Workspace>, n: learning_skills_core::DocId, f: impl FnOnce(&mut Vec<Block>), cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        let mut doc = ws.lib(cx).get(n).unwrap().clone();
        f(&mut doc.blocks);
        let sel = ws.editor.read(cx).core.sel;
        ws.show_doc_keeping(doc, sel, cx);
    });
    cx.run_until_parked();
}

fn words(id: u64, text: &str) -> Block {
    let mut b = Block::new(BlockId(id), BlockKind::Text);
    b.text = RichText::plain(text);
    b
}

fn renaming(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).clip_edit.is_some())
}

/// The note is written by the AI, then shown again by a sync round, while
/// a name is typed: the field stays with the keys, and nothing of the name
/// is in the note before Return, which is one undo step.
#[gpui::test]
fn a_reload_keeps_the_name_field_open(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-reload", cx);
    cx.update(|window, _| window.activate_window());
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    let md = ws.read_with(cx, |ws, cx| learning_skills_core::format::markdown::to_markdown(ws.lib(cx).get(n).unwrap()));
    let (reply, _answer) = std::sync::mpsc::channel();
    let args = serde_json::json!({ "id_or_slug": n.0.to_string(), "markdown": format!("New first line.\n\n{md}") });
    TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("write_note", args, reply), cx));
    cx.run_until_parked();
    assert!(renaming(&ws, cx), "after the AI: still open");
    reload(&ws, n, |_| {}, cx);
    assert!(renaming(&ws, cx), "after a round: still open");
    assert_eq!(block(&ws, ONE, cx).clip_name(), Some("Lecture 1"), "no half a name");
    cx.simulate_input(" on");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!renaming(&ws, cx));
    flush(&ws, cx);
    let saved = crate::persistence::open_library().unwrap().get(n).unwrap().blocks.clone();
    assert_eq!(saved[0].text.text, "New first line.");
    assert_eq!(saved.iter().find(|b| b.id == ONE).unwrap().clip_name(), Some("Typed on"));
    edit(&ws, cx, |c| {
        assert!(c.undo());
        assert!(!c.undo(), "one undo step");
    });
    assert_eq!(block(&ws, ONE, cx).clip_name(), Some("Lecture 1"));
}

/// The reload isn't a click elsewhere, but a click after it still is.
#[gpui::test]
fn a_click_elsewhere_after_a_reload_saves_the_name(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-reload-click", cx);
    cx.update(|window, _| window.activate_window());
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    reload(&ws, n, |b| b.insert(0, words(901, "From the phone.")), cx);
    assert_eq!(block(&ws, ONE, cx).clip_name(), Some("Lecture 1"), "not yet");
    let other = cx.debug_bounds(sel("audio-pill", TWO)).unwrap().origin + point(px(4.), px(4.));
    cx.simulate_click(other, Modifiers::none());
    cx.run_until_parked();
    assert!(!renaming(&ws, cx));
    assert_eq!(block(&ws, ONE, cx).clip_name(), Some("Typed"));
}

/// The recording is gone from the note that comes in, or its block is
/// something else now: no field, and the keys are the note's again.
#[gpui::test]
fn a_reload_without_the_recording_closes_the_field(cx: &mut TestAppContext) {
    without_the_recording(|b| b.retain(|b| b.id != ONE), cx);
}

#[gpui::test]
fn a_reload_with_text_in_its_place_closes_the_field(cx: &mut TestAppContext) {
    without_the_recording(|b| b.iter_mut().filter(|b| b.id == ONE).for_each(|b| b.kind = BlockKind::Text), cx);
}

fn without_the_recording(f: fn(&mut Vec<Block>), cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-reload-gone", cx);
    cx.update(|window, _| window.activate_window());
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    edit(&ws, cx, |c| c.sel = Some(Sel::caret(Pos { block: BlockId(901), offset: 0 })));
    reload(&ws, n, |b| {
        f(b);
        b.insert(0, words(901, "From the phone."));
    }, cx);
    assert!(!renaming(&ws, cx));
    cx.simulate_input("Z");
    assert_eq!(block(&ws, BlockId(901), cx).text.text, "ZFrom the phone.");
}

/// A long note with the recordings in the middle, scrolled to them, and a
/// name being typed for the first.
fn long_note<'a>(name: &'static str, cx: &'a mut TestAppContext) -> (impl Sized, Entity<Workspace>, learning_skills_core::DocId, &'a mut VisualTestContext) {
    let (g, ws, n, cx) = setup(name, cx);
    cx.update(|window, _| window.activate_window());
    edit(&ws, cx, |c| {
        c.doc.blocks.splice(0..0, (1000..1080).map(|i| words(i, "A line of the note.")));
        c.doc.blocks.extend((3000..3080).map(|i| words(i, "A line after it.")));
        c.touch();
    });
    flush(&ws, cx);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        let ix = ed.core.doc.blocks.iter().position(|b| b.id == ONE).unwrap();
        ed.list.scroll_to(gpui::ListOffset { item_ix: ix - 5, offset_in_item: px(7.) });
        cx.notify();
    }));
    cx.run_until_parked();
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    (g, ws, n, cx)
}

/// Where the name field is, if it's drawn, and whether half a name was saved.
fn field_at(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> gpui::Pixels {
    assert!(renaming(ws, cx), "still open");
    assert_eq!(block(ws, ONE, cx).clip_name(), Some("Lecture 1"), "no half a name");
    cx.debug_bounds(sel("audio-rename", ONE)).expect("in sight").top()
}

/// Far down a long note it all stays where it is on screen, with lines
/// added above. With some of what was on screen gone, or a lot new just
/// above the recording, it's still in sight.
#[gpui::test]
fn a_reload_keeps_the_field_in_sight(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = long_note("menu-reload-long", cx);
    let before = field_at(&ws, cx);
    reload(&ws, n, |b| _ = b.splice(0..0, (2000..2030).map(|i| words(i, "From the phone."))), cx);
    assert_eq!(field_at(&ws, cx), before, "where it was");
    reload(&ws, n, |b| b.retain(|b| b.id != BlockId(1076)), cx);
    let now = field_at(&ws, cx);
    assert!(now <= before, "{now} was {before}");
    // The next row is at the top, whole.
    let top = ws.read_with(cx, |ws, cx| ws.editor.read(cx).list.logical_scroll_top());
    assert_eq!(top.offset_in_item, px(0.));
    reload(&ws, n, |b| {
        let i = b.iter().position(|b| b.id == ONE).unwrap();
        b.splice(i - 1..i - 1, (2000..2060).map(|i| words(i, "From the phone.")));
    }, cx);
    field_at(&ws, cx);
    cx.simulate_input(" on");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(block(&ws, ONE, cx).clip_name(), Some("Typed on"));
}

/// At the note's top the title stays; with a lot new under it, the
/// recording is still in sight.
#[gpui::test]
fn a_reload_at_the_notes_top_keeps_the_field_in_sight(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-reload-top", cx);
    cx.update(|window, _| window.activate_window());
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    let before = field_at(&ws, cx);
    reload(&ws, n, |b| b.push(words(901, "From the phone.")), cx);
    assert_eq!(field_at(&ws, cx), before, "where it was");
    reload(&ws, n, |b| _ = b.splice(0..0, (2000..2090).map(|i| words(i, "From the phone."))), cx);
    field_at(&ws, cx);
}

/// `replace_doc` on its own: no field, and no held bar, in the new note.
/// The same recording in it goes on where it was held.
#[gpui::test]
fn replacing_the_note_lets_go_of_everything(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-replace", cx);
    let hold = |cx: &mut VisualTestContext| {
        let r = cx.debug_bounds(sel("audio-bar", ONE)).unwrap();
        cx.simulate_mouse_down(point(r.left() + r.size.width * 0.5, r.center().y), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).scrub.is_some()) && sounding().is_empty());
    };
    let replace = |same: bool, cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
            let doc = if same { ed.core.doc.clone() } else { Default::default() };
            ed.replace_doc(doc, cx);
        }));
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| {
            let ed = ws.editor.read(cx);
            assert!(ed.scrub.is_none() && ed.clip_edit.is_none());
        });
    };
    click(sel("audio-play", ONE), cx);
    hold(cx);
    replace(true, cx);
    assert_eq!(sounding().len(), 1, "it plays on");
    assert!((sounding()[0].1 - 10.).abs() < 0.2, "from where it was held");
    ws.update_in(cx, |ws, window, cx| ws.editor.update(cx, |ed, cx| ed.rename_clip(ONE, window, cx)));
    hold(cx);
    replace(false, cx);
    assert_eq!(sounding(), [], "not in this note");
}

/// A held bar is let go with its note: the copy of a note has the same
/// recordings, and stays as it was.
#[gpui::test]
fn a_held_bar_does_nothing_to_the_next_note(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-held", cx);
    let r = cx.debug_bounds(sel("audio-bar", ONE)).unwrap();
    cx.simulate_mouse_down(r.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(n, window, cx));
    cx.run_until_parked();
    cx.simulate_mouse_up(r.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let mine = in_copy(&ws, n, ONE, cx);
    assert_ne!(mine, ONE, "the copy's own block");
    assert_eq!(last(mine).view, Default::default());
}

/// The copy's block where `id` is in the source (the copy has new ids).
fn in_copy(ws: &Entity<Workspace>, source: DocId, id: BlockId, cx: &mut VisualTestContext) -> BlockId {
    ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let at = lib.get(source).unwrap().blocks.iter().position(|b| b.id == id).unwrap();
        lib.get(ws.current.unwrap()).unwrap().blocks[at].id
    })
}

#[gpui::test]
fn leaving_by_closing_the_last_window_keeps_the_name(cx: &mut TestAppContext) {
    leaving_keeps_the_name(Leave::LastWindow, cx);
}

/// The note is deleted while a name is typed: the name goes with it, not
/// into its copy, which has the same recordings.
#[gpui::test]
fn a_deleted_notes_name_never_lands_in_its_copy(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-copy", cx);
    cx.update(|window, _| window.activate_window());
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(n, window, cx));
    cx.run_until_parked();
    let copy = ws.read_with(cx, |ws, _| ws.current.unwrap());
    ws.update_in(cx, |ws, window, cx| ws.open(n, window, cx));
    cx.run_until_parked();
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    ws.update(cx, |ws, cx| {
        ws.current = Some(copy);
        let doc = ws.lib(cx).get(copy).unwrap().clone();
        ws.show_doc(Some(copy), doc, cx);
    });
    cx.run_until_parked();
    let mine = in_copy(&ws, n, ONE, cx);
    let name = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == mine).unwrap().text.text.clone());
    assert_eq!(name, "Lecture 1");
}

/// The other pane gets the keys: this one still shows its note, and the
/// name is saved.
#[gpui::test]
fn going_to_the_other_pane_keeps_the_name(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("menu-panes", cx);
    cx.update(|window, _| window.activate_window());
    let other = note(&ws, "SYNC TEST other", cx);
    ws.update_in(cx, |ws, window, cx| ws.split_with(n, crate::app::panes::Side::Right, window, cx));
    cx.run_until_parked();
    right_click(ONE, cx);
    click("ctx-clip-rename", cx);
    cx.simulate_input("Typed");
    let parked = ws.read_with(cx, |ws, _| *ws.panes.parked.keys().next().unwrap());
    ws.update_in(cx, |ws, window, cx| ws.focus_pane(parked, window, cx));
    cx.run_until_parked();
    flush(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(other));
    let lib = crate::persistence::open_library().unwrap();
    assert_eq!(lib.get(n).unwrap().blocks.iter().find(|b| b.id == ONE).unwrap().text.text, "Typed");
}

/// Record Again from its menu: a take runs into it, drawn as recording,
/// with no Play; Stop puts the new take in its place, its name kept.
#[gpui::test]
fn record_again_from_the_menu(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("menu-again", cx);
    let before = block(&ws, ONE, cx);
    right_click(ONE, cx);
    click("ctx-clip-again", cx);
    assert!(ws.read_with(cx, |ws, cx| ws.shared.read(cx).recording.is_some()), "a take runs");
    assert_eq!(block(&ws, ONE, cx), before, "untouched while it runs");
    assert!(cx.debug_bounds(sel("audio-play", ONE)).is_none(), "no Play while it records");
    click(sel("audio-stop", ONE), cx);
    let after = block(&ws, ONE, cx);
    assert_eq!((after.id, &after.text), (before.id, &before.text));
    assert_ne!(file(&ws, ONE, cx), match before.kind { BlockKind::Audio { src, .. } => PathBuf::from(src), k => panic!("{k:?}") });
}
