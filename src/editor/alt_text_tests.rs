//! A picture's alt text being typed as its note is left, copied or shown
//! again: it goes into its own picture, never into another note's.

use crate::app::Workspace;
use crate::clip::tests::setup;
use crate::recording::tests::{edit, flush, note, open};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Document};

const PIC: BlockId = BlockId(900);

fn alt_in(doc: &Document) -> Option<String> {
    doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Image { alt, .. } if b.id == PIC => Some(alt.clone()),
        _ => None,
    }).expect("the picture")
}

fn on_disk(n: DocId) -> Option<String> {
    alt_in(crate::persistence::open_library().unwrap().get(n).unwrap())
}

/// The open note gets a picture whose alt text is `was`, saved, and its
/// card is opened.
fn card(ws: &Entity<Workspace>, was: &str, cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    let kind = BlockKind::Image { src: "00000000-cat.png".into(), alt: Some(was.into()), width: None };
    edit(ws, cx, |c| {
        c.doc.blocks.push(Block::new(PIC, kind));
        c.touch();
    });
    flush(ws, cx);
    let n = ws.read_with(cx, |ws, _| ws.current.unwrap());
    assert_eq!(on_disk(n).as_deref(), Some(was));
    open_card(ws, cx);
}

fn open_card(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| ws.editor.update(cx, |ed, cx| ed.edit_alt_text(PIC, window, cx)));
    cx.run_until_parked();
    assert!(is_open(ws, cx), "the card is open");
}

fn is_open(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).alt_edit.is_some())
}

#[gpui::test]
fn leaving_the_note_keeps_the_alt_text(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("alt-leave", cx);
    let other = note(&ws, "SYNC TEST other", cx);
    ws.update_in(cx, |ws, window, cx| ws.open(n, window, cx));
    card(&ws, "A cat", cx);
    for (i, how) in ["open", "new note", "duplicate"].into_iter().enumerate() {
        if i > 0 {
            ws.update_in(cx, |ws, window, cx| ws.open(n, window, cx));
            cx.run_until_parked();
            open_card(&ws, cx);
        }
        cx.simulate_input(how);
        ws.update_in(cx, |ws, window, cx| match how {
            "open" => ws.open(other, window, cx),
            "new note" => _ = ws.make_doc(None, cx),
            _ => ws.duplicate_doc(n, window, cx),
        });
        cx.run_until_parked();
        assert_ne!(ws.read_with(cx, |ws, _| ws.current), Some(n), "{how}: left");
        assert!(!is_open(&ws, cx), "{how}: no card over the next note");
        assert_eq!(on_disk(n).as_deref(), Some(how), "{how}: in its own note");
    }
}

/// The note deleted with its alt text still being typed: the text is in
/// the log before the delete.
#[gpui::test]
fn deleting_the_note_writes_the_alt_text_first(cx: &mut TestAppContext) {
    use crate::delete_saves_tests::{logged, saved_before_the_delete, uid};
    let (_g, ws, n, cx) = setup("alt-delete", cx);
    crate::persistence::with_conn(|c| learning_skills_store::log::enable_sync(c, None).unwrap());
    card(&ws, "A cat", cx);
    cx.simulate_input("Described before the delete");
    let u = uid(n);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(n, Some(1), window, cx));
    cx.run_until_parked();
    let log = logged(&u, "Described before the delete");
    assert!(saved_before_the_delete(&log), "{log:?}");
}

#[gpui::test]
fn quitting_keeps_the_alt_text(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("alt-quit", cx);
    card(&ws, "A cat", cx);
    cx.simulate_input("Typed");
    cx.cx.app.borrow_mut().shutdown();
    assert_eq!(on_disk(n).as_deref(), Some("Typed"));
}

/// The note goes away under the card and its copy, with the same picture,
/// comes instead: no card, and the copy stays as it was.
#[gpui::test]
fn the_alt_text_never_lands_in_a_copy(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("alt-copy", cx);
    card(&ws, "A cat", cx);
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(n, window, cx));
    cx.run_until_parked();
    let copy = ws.read_with(cx, |ws, _| ws.current.unwrap());
    ws.update_in(cx, |ws, window, cx| ws.open(n, window, cx));
    cx.run_until_parked();
    open_card(&ws, cx);
    cx.simulate_input("Typed");
    ws.update(cx, |ws, cx| {
        ws.current = Some(copy);
        let doc = ws.lib(cx).get(copy).unwrap().clone();
        ws.show_doc(Some(copy), doc, cx);
    });
    cx.run_until_parked();
    assert!(!is_open(&ws, cx), "no card over the copy");
    ws.update_in(cx, |ws, window, cx| ws.editor.update(cx, |ed, cx| ed.save_alt_text(window, cx)));
    // The copy's picture is a new block (its own id): the one picture there.
    let alt = ws.read_with(cx, |ws, cx| {
        let pics: Vec<_> = ws.editor.read(cx).core.doc.blocks.iter().filter_map(|b| match &b.kind {
            BlockKind::Image { alt, .. } => Some((b.id, alt.clone())),
            _ => None,
        }).collect();
        assert_eq!(pics.len(), 1);
        assert_ne!(pics[0].0, PIC, "the copy's own id");
        pics[0].1.clone()
    });
    assert_eq!(alt.as_deref(), Some("A cat"));
}

/// The note `n` shown again as a sync round does, changed by `f`.
fn reload(ws: &Entity<Workspace>, n: DocId, f: impl FnOnce(&mut Document), cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        let mut doc = ws.lib(cx).get(n).unwrap().clone();
        doc.blocks[0].text = learning_skills_core::RichText::plain("From the phone.");
        f(&mut doc);
        let sel = ws.editor.read(cx).core.sel;
        ws.show_doc_keeping(doc, sel, cx);
    });
    cx.run_until_parked();
}

/// A sync round while he types: the card stays with the keys, and Save
/// goes into the note as it is by then, as one undo step.
#[gpui::test]
fn a_reload_keeps_the_card_open(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("alt-reload", cx);
    card(&ws, "A cat", cx);
    cx.simulate_input("Two");
    reload(&ws, n, |_| {}, cx);
    assert!(is_open(&ws, cx), "still open");
    cx.simulate_input(" cats");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!is_open(&ws, cx));
    let now = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| (ws.editor.read(cx).core.doc.blocks[0].text.text.clone(), alt_in(&ws.editor.read(cx).core.doc)));
    assert_eq!(now(cx), ("From the phone.".into(), Some("Two cats".into())));
    edit(&ws, cx, |c| {
        assert!(c.undo());
        assert!(!c.undo(), "one undo step");
    });
    assert_eq!(now(cx), ("From the phone.".into(), Some("A cat".into())));
}

/// The picture is gone from the note that comes in: no card, and the keys
/// are the note's again.
#[gpui::test]
fn a_reload_without_the_picture_closes_the_card(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("alt-gone", cx);
    card(&ws, "A cat", cx);
    edit(&ws, cx, |c| c.sel = Some(Sel::caret(Pos { block: c.doc.blocks[0].id, offset: 0 })));
    cx.simulate_input("Two");
    reload(&ws, n, |d| d.blocks.retain(|b| b.id != PIC), cx);
    assert!(!is_open(&ws, cx), "no card");
    cx.simulate_input("Z");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.text.clone()), "ZFrom the phone.");
}

/// Save on a card nobody typed in: the same.
#[gpui::test]
fn saving_an_untouched_card_changes_nothing(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("alt-save", cx);
    let long = "x".repeat(300);
    card(&ws, &long, cx);
    let steps = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.revision());
    let save = cx.debug_bounds("alt-text-save").expect("Save").center();
    cx.simulate_click(save, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(&ws, cx));
    ws.read_with(cx, |ws, cx| {
        let core = &ws.editor.read(cx).core;
        assert_eq!(alt_in(&core.doc), Some(long));
        assert_eq!(core.revision(), steps, "no undo step");
    });
}

/// A card nobody typed in changes nothing, even when the alt text is
/// longer than the field takes.
#[gpui::test]
fn an_untouched_card_changes_nothing(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("alt-untouched", cx);
    let long = "x".repeat(300);
    card(&ws, &long, cx);
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(n, window, cx));
    cx.run_until_parked();
    assert!(!is_open(&ws, cx));
    assert_eq!(on_disk(n), Some(long));
}

/// The same note in two windows: the one that closes has the card, and the
/// other shows what was typed.
#[gpui::test]
fn closing_a_window_tells_the_other_one(cx: &mut TestAppContext) {
    let mut second = cx.clone();
    let (_g, ws, n, cx) = setup("alt-window", cx);
    card(&ws, "A cat", cx);
    let (b, bcx) = open(&mut second);
    b.update_in(bcx, |ws, window, cx| ws.open(n, window, cx));
    bcx.run_until_parked();
    cx.update(|window, _| window.activate_window());
    cx.simulate_input("Typed");
    assert!(is_open(&ws, cx));
    // (A window held here wouldn't be let go.)
    drop(ws);
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(on_disk(n).as_deref(), Some("Typed"));
    assert_eq!(b.read_with(bcx, |ws, cx| alt_in(&ws.editor.read(cx).core.doc)).as_deref(), Some("Typed"), "the other window");
}
