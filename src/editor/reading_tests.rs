//! Where he's reading, as a sync round shows the open note again.

use crate::app::Workspace;
use crate::recording::tests::{edit, note, open};
use gpui::{Entity, ListOffset, Pixels, TestAppContext, VisualTestContext, px};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};

/// Line `i` of the long note, every third one long.
fn line(i: u64) -> Block {
    let mut b = Block::new(BlockId(1000 + i), BlockKind::Text);
    b.text = RichText::plain(if i % 3 == 0 { "A long line of the note. ".repeat(20) } else { format!("Line {i}.") });
    b
}

fn new_lines(n: u64) -> impl Iterator<Item = Block> {
    (0..n).map(|i| {
        let mut b = line(1);
        b.id = BlockId(5000 + i);
        b
    })
}

/// A note of 150 lines, open and saved, the caret in its first line.
fn long(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    let n = note(ws, "SYNC TEST long", cx);
    edit(ws, cx, |c| {
        c.doc.blocks = (0..150).map(line).collect();
        c.sel = Some(Sel::caret(Pos { block: BlockId(1000), offset: 3 }));
        c.touch();
    });
    ws.update(cx, |ws, cx| ws.flush_current(cx));
    cx.run_until_parked();
    n
}

fn scroll(ws: &Entity<Workspace>, block: u64, by: f32, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        let ix = ed.core.doc.blocks.iter().position(|b| b.id == BlockId(block)).unwrap() + 1;
        ed.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(by) });
        cx.notify();
    }));
    cx.run_until_parked();
}

/// The block at the top of the window (`None`: the title) and how far it's
/// scrolled out.
fn top(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Option<u64>, Pixels) {
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        let t = ed.list.logical_scroll_top();
        (t.item_ix.checked_sub(1).map(|i| ed.core.doc.blocks.get(i).map_or(0, |b| b.id.0)), t.offset_in_item)
    })
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Pos {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.unwrap().caret)
}

/// What a round leaves on disk (`None`: the note was deleted), taken in.
fn round(ws: &Entity<Workspace>, n: DocId, f: Option<&dyn Fn(&mut Vec<Block>)>, typed: Option<&str>, cx: &mut VisualTestContext) {
    let mut disk = crate::persistence::load().unwrap();
    match f {
        Some(f) => {
            let mut doc = disk.get(n).cloned().unwrap();
            f(&mut doc.blocks);
            disk.set_doc(n, doc);
        }
        None => disk.remove(n),
    }
    crate::persistence::save_changes(&mut disk);
    let round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![(n, "iPhone".into())], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false };
    ws.update(cx, |ws, cx| {
        // Typed while the round ran: not saved yet.
        if let Some(t) = typed {
            ws.editor.update(cx, |ed, _| ed.core.insert(t));
        }
        ws.after_phone_sync(round, cx);
    });
    cx.run_until_parked();
}

fn drop_ids(ids: std::ops::Range<u64>) -> impl Fn(&mut Vec<Block>) {
    move |b| b.retain(|b| !ids.contains(&b.id.0))
}

#[gpui::test]
fn a_round_keeps_what_is_at_the_top(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-top");
    let (ws, cx) = open(cx);
    let n = long(&ws, cx);
    scroll(&ws, 1060, 21., cx);
    let was = (Some(1060), px(21.));
    assert_eq!(top(&ws, cx), was);
    round(&ws, n, Some(&|b| _ = b.splice(0..0, new_lines(20))), None, cx);
    assert_eq!(top(&ws, cx), was, "lines added above");
    round(&ws, n, Some(&drop_ids(1010..1050)), None, cx);
    assert_eq!(top(&ws, cx), was, "and gone above");
    // The caret is where it was, far above, and it isn't scrolled to.
    assert_eq!(caret(&ws, cx), Pos { block: BlockId(1000), offset: 3 });
}

#[gpui::test]
fn a_round_without_the_top_row_shows_the_next_one(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-gone");
    let (ws, cx) = open(cx);
    let n = long(&ws, cx);
    scroll(&ws, 1060, 21., cx);
    round(&ws, n, Some(&drop_ids(1060..1062)), None, cx);
    assert_eq!(top(&ws, cx), (Some(1062), px(0.)), "the next one on screen");
    round(&ws, n, Some(&drop_ids(1050..1130)), None, cx);
    // (Nothing that was on screen is left, but there's more below it.)
    assert_eq!(top(&ws, cx), (Some(1049), px(0.)), "the nearest one before");
}

#[gpui::test]
fn a_round_with_the_title_on_screen_stays_at_the_top(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-title");
    let (ws, cx) = open(cx);
    let n = long(&ws, cx);
    edit(&ws, cx, |c| c.sel = Some(Sel::caret(Pos { block: BlockId(1140), offset: 0 })));
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        ed.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(9.) });
        cx.notify();
    }));
    cx.run_until_parked();
    round(&ws, n, Some(&|b| _ = b.splice(0..0, new_lines(20))), None, cx);
    assert_eq!(top(&ws, cx), (None, px(9.)));
}

/// Scrolled to the note's end, with lines added above: still its end.
#[gpui::test]
fn a_round_at_the_notes_end_stays_there(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-end");
    let (ws, cx) = open(cx);
    let n = long(&ws, cx);
    scroll(&ws, 1149, 0., cx);
    let was = top(&ws, cx);
    assert!(was.0.is_some_and(|b| b > 1100 && b < 1149), "{was:?}");
    round(&ws, n, Some(&|b| _ = b.splice(0..0, new_lines(20))), None, cx);
    assert_eq!(top(&ws, cx), was);
}

#[gpui::test]
fn two_windows_each_keep_their_own_place(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-two");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let n = long(&a, acx);
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    b.update_in(bcx, |ws, window, cx| ws.open(n, window, cx));
    bcx.run_until_parked();
    scroll(&a, 1060, 21., acx);
    scroll(&b, 1030, 5., bcx);
    round(&a, n, Some(&|b| _ = b.splice(0..0, new_lines(20))), None, acx);
    bcx.run_until_parked();
    assert_eq!(top(&a, acx), (Some(1060), px(21.)));
    assert_eq!(top(&b, bcx), (Some(1030), px(5.)));
}

/// Typed while the round ran: merged with its change, or, the note deleted
/// elsewhere, kept as a new note. The place stays either way (the new note
/// has the same blocks).
#[gpui::test]
fn typing_during_a_round_keeps_the_place(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-typed");
    let (ws, cx) = open(cx);
    let n = long(&ws, cx);
    // (A later note, so the copy doesn't get the deleted one's number.)
    note(&ws, "SYNC TEST other", cx);
    ws.update_in(cx, |ws, window, cx| ws.open(n, window, cx));
    cx.run_until_parked();
    scroll(&ws, 1060, 21., cx);
    edit(&ws, cx, |c| c.sel = Some(Sel::caret(Pos { block: BlockId(1000), offset: 3 })));
    let was = (Some(1060), px(21.));
    let first = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| {
        let d = &ws.editor.read(cx).core.doc;
        d.blocks.iter().find(|b| b.id == BlockId(1000)).unwrap().text.text.clone()
    });
    round(&ws, n, Some(&|b| b.extend(new_lines(1))), Some("XY"), cx);
    assert!(first(cx).starts_with("A lXYong"), "{}", first(cx));
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().any(|b| b.id == BlockId(5000))), "merged");
    assert_eq!(top(&ws, cx), was, "merged");
    round(&ws, n, None, Some("Z"), cx);
    assert_ne!(ws.read_with(cx, |ws, _| ws.current), Some(n), "a new note");
    assert!(first(cx).starts_with("A lXYZong"), "{}", first(cx));
    assert_eq!(top(&ws, cx), was, "the copy");
}

/// Only the notes that link here are on screen, under the note: they stay.
#[gpui::test]
fn a_round_while_reading_the_backlinks_keeps_them(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("read-foot");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| {
        for i in 0..60 {
            let id = s.library.create_note(format!("SYNC TEST link {i}"), None).unwrap();
            let mut b = Block::new(BlockId(9000 + i), BlockKind::Text);
            b.text = RichText::plain("See [[SYNC TEST long]].");
            s.library.get_mut(id).unwrap().blocks = vec![b];
            s.library.mark_dirty(id);
        }
        crate::persistence::save_changes(&mut s.library);
    }));
    let n = long(&ws, cx);
    ws.update(cx, |ws, cx| {
        let doc = ws.lib(cx).get(n).unwrap().clone();
        ws.show_doc(Some(n), doc, cx);
    });
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).backlinks.len()), 60);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        ed.list.scroll_to(ListOffset { item_ix: 151, offset_in_item: px(500.) });
        cx.notify();
    }));
    cx.run_until_parked();
    let was = top(&ws, cx);
    assert_eq!(was, (Some(0), px(500.)), "under the last block");
    round(&ws, n, Some(&|b| _ = b.splice(0..0, new_lines(20))), None, cx);
    assert_eq!(top(&ws, cx), was);
}
