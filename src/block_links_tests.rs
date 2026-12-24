//! Links to one block (`block-links.md`): ␣zl and the ⋯ menu copy one,
//! the `[[` picker lists a note's headings (`#`) and blocks (`#^`) and
//! gives a picked block an anchor, and following one lands on the block,
//! lit up for a moment. On made-up notes only.

use crate::app::Workspace;
use crate::editor::wikilink::Row;
use crate::editor::{EditorEvent, LinkOpen};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Pos, RichText, Sel};

const ANCHORED: &str = "ab12cd";
const FAR: BlockId = BlockId(13);
const SECOND: BlockId = BlockId(11);

fn block(id: u64, kind: BlockKind, text: &str) -> Block {
    let mut b = Block::new(BlockId(id), kind);
    b.text = RichText::plain(text);
    b
}

/// The target: two headings, a block with no anchor, filler, and a block
/// far down with one.
fn target_blocks() -> Vec<Block> {
    let mut v = vec![
        block(10, BlockKind::Heading { level: 2 }, "First heading"),
        block(11, BlockKind::Text, "Second block, with some words in it"),
        block(12, BlockKind::Heading { level: 2 }, "Deep heading"),
    ];
    for i in 0..40 {
        v.push(block(100 + i, BlockKind::Text, &format!("Filler {i}")));
    }
    let mut far = block(13, BlockKind::Text, "The far block");
    far.anchor = Some(ANCHORED.into());
    v.push(far);
    for i in 0..40 {
        v.push(block(200 + i, BlockKind::Text, &format!("After {i}")));
    }
    v
}

struct Notes {
    target: DocId,
    slug: String,
    source: DocId,
}

/// A window on the source note ("SYNC TEST source", one block), with the
/// target next to it; the caret at the source's end.
fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (crate::persistence::TestDir, Entity<Workspace>, Notes, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    let notes = ws.update_in(cx, |ws, window, cx| {
        let notes = ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let target = lib.create_note("SYNC TEST target", None).unwrap();
            lib.get_mut(target).unwrap().blocks = target_blocks();
            let source = lib.create_note("SYNC TEST source", None).unwrap();
            lib.get_mut(source).unwrap().blocks = vec![block(500, BlockKind::Text, "See ")];
            crate::persistence::save_changes(lib);
            Notes { target, slug: lib.slug(target).unwrap().to_string(), source }
        });
        ws.open(notes.source, window, cx);
        notes
    });
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.sel = Some(Sel::caret(Pos { block: BlockId(500), offset: 4 }))));
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    (dir, ws, notes, cx)
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.text())
}

fn editor_block(ws: &Entity<Workspace>, id: BlockId, cx: &mut VisualTestContext) -> Block {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == id).cloned().expect("the block"))
}

fn saved_block(ws: &Entity<Workspace>, doc: DocId, id: BlockId, cx: &mut VisualTestContext) -> Block {
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(doc).unwrap().blocks.iter().find(|b| b.id == id).cloned().expect("the block"))
}

fn current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, _| ws.current)
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Pos> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.map(|s| s.caret))
}

fn lit(ws: &Entity<Workspace>, id: BlockId, cx: &mut VisualTestContext) -> f32 {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).flash_of(id))
}

fn top_row(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).list.logical_scroll_top().item_ix)
}

fn index_of(id: BlockId) -> usize {
    target_blocks().iter().position(|b| b.id == id).unwrap()
}

/// The target opened in Vim's Normal mode, the cursor on `id`.
fn target_in_vim(ws: &Entity<Workspace>, notes: &Notes, id: BlockId, cx: &mut VisualTestContext) {
    let t = notes.target;
    ws.update_in(cx, |ws, window, cx| ws.open(t, window, cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.set_vim(true, false, cx);
            ed.core.sel = Some(Sel::caret(Pos { block: id, offset: 3 }));
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
}

/// ␣zl: `[[slug#^anchor]]` for the cursor's block, the anchor made once;
/// a second ␣zl gives the same link.
#[gpui::test]
fn space_zl_copies_a_link_to_the_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-zl");
    target_in_vim(&ws, &notes, SECOND, cx);
    assert_eq!(editor_block(&ws, SECOND, cx).anchor, None);
    cx.simulate_keystrokes("space z l");
    cx.run_until_parked();
    let anchor = editor_block(&ws, SECOND, cx).anchor.expect("it got an anchor");
    assert_eq!(clipboard(cx), Some(format!("[[{}#^{anchor}]]", notes.slug)));
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone()).is_some_and(|n| n.contains("copied")), "a notice says so");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    cx.simulate_keystrokes("space z l");
    cx.run_until_parked();
    assert_eq!(editor_block(&ws, SECOND, cx).anchor.as_deref(), Some(anchor.as_str()), "the same anchor");
    assert_eq!(clipboard(cx), Some(format!("[[{}#^{anchor}]]", notes.slug)));
    // A block that already had one keeps it.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.sel = Some(Sel::caret(Pos { block: FAR, offset: 0 }))));
    cx.simulate_keystrokes("space z l");
    cx.run_until_parked();
    assert_eq!(clipboard(cx), Some(format!("[[{}#^{ANCHORED}]]", notes.slug)));
}

/// The Shortcuts page lists ␣zl (it reads the leader table).
#[gpui::test]
fn space_zl_is_on_the_shortcuts_page(cx: &mut TestAppContext) {
    let rows = cx.update(|cx| crate::shortcuts::rows(cx));
    assert!(rows.iter().any(|r| r.keys.join(" ").contains("z l") && r.name.contains("link to this block")), "␣zl listed");
}

/// The note's ⋯ menu has Copy Link to Block, for the caret's block.
#[gpui::test]
fn the_more_menu_copies_a_link_to_the_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-more");
    let t = notes.target;
    ws.update_in(cx, |ws, window, cx| ws.open(t, window, cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| ed.core.sel = Some(Sel::caret(Pos { block: FAR, offset: 2 })));
        ws.options_menu = Some(gpui::point(gpui::px(300.), gpui::px(80.)));
        cx.notify();
    });
    cx.run_until_parked();
    let b = cx.debug_bounds("opt-copy-block-link").expect("the ⋯ menu has it");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(clipboard(cx), Some(format!("[[{}#^{ANCHORED}]]", notes.slug)));
    assert!(ws.read_with(cx, |ws, _| ws.options_menu.is_none()), "the menu closed");
}

fn popup_rows(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Row> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).wiki.as_ref().map(|w| w.rows.clone()).unwrap_or_default())
}

/// In `[[`, after the note: `#` lists its headings, `#^` its blocks by
/// their first words, filtered as he types. Picking a block with no
/// anchor gives it one, saved to the target, and puts in the link with
/// the block's first words.
#[gpui::test]
fn the_picker_lists_headings_and_blocks_and_anchors_a_picked_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-picker");
    cx.simulate_input("[[SYNC TEST target#");
    cx.run_until_parked();
    let rows = popup_rows(&ws, cx);
    let headings: Vec<String> = rows.iter().filter_map(|r| if let Row::Heading { text, .. } = r { Some(text.clone()) } else { None }).collect();
    assert_eq!(headings, ["First heading", "Deep heading"], "{rows:?}");
    cx.simulate_input("De");
    cx.run_until_parked();
    assert_eq!(popup_rows(&ws, cx).len(), 1, "filtered as he types");
    cx.simulate_keystrokes("backspace backspace");
    cx.simulate_input("^");
    cx.run_until_parked();
    let rows = popup_rows(&ws, cx);
    assert!(rows.iter().all(|r| matches!(r, Row::Block { .. })) && rows.len() > 3, "blocks: {rows:?}");
    cx.simulate_input("some words");
    cx.run_until_parked();
    let rows = popup_rows(&ws, cx);
    assert!(matches!(rows.as_slice(), [Row::Block { id, anchor: None, .. }] if *id == SECOND), "{rows:?}");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let anchor = saved_block(&ws, notes.target, SECOND, cx).anchor.expect("the target's block got an anchor");
    let src = editor_block(&ws, BlockId(500), cx);
    let url = learning_skills_core::links::NoteLink { note: notes.slug.clone(), heading: None, anchor: Some(anchor) }.url();
    let shown: Vec<String> = src.text.spans().filter(|(_, m)| m.link.as_deref() == Some(url.as_str())).map(|(r, _)| src.text.text[r].to_string()).collect();
    assert_eq!(shown.len(), 1, "the link is in: {:?}", src.text.text);
    assert!(shown[0].starts_with("Second block"), "shown by its first words: {shown:?}");
    let _ = notes.source;
}

fn follow(ws: &Entity<Workspace>, target: String, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.editor.update(cx, |_, cx| cx.emit(EditorEvent::OpenSlug { target, how: LinkOpen::Here })));
    cx.run_until_parked();
}

/// Following `[[slug#^anchor]]`: the note, scrolled to the block, the
/// caret at its start, the block lit up for a moment.
#[gpui::test]
fn following_a_block_link_lands_on_the_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-follow");
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert_eq!(caret(&ws, cx), Some(Pos { block: FAR, offset: 0 }), "the caret at the block's start");
    assert_eq!(top_row(&ws, cx), index_of(FAR) + 1, "scrolled to it");
    // (It fades on the wall clock, as before: `tint_blocks`.)
    assert!(lit(&ws, FAR, cx) > 0.5, "lit up");
}

/// A heading link lands on the heading the same way.
#[gpui::test]
fn following_a_heading_link_lands_on_the_heading(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-heading");
    follow(&ws, format!("{}#Deep heading", notes.slug), cx);
    assert_eq!(caret(&ws, cx), Some(Pos { block: BlockId(12), offset: 0 }));
    assert!(lit(&ws, BlockId(12), cx) > 0.5);
}

/// An anchor that isn't there: the note at its top, and a short notice.
#[gpui::test]
fn a_missing_anchor_opens_the_note_at_its_top(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-missing");
    follow(&ws, format!("{}#^gone00", notes.slug), cx);
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert_eq!(top_row(&ws, cx), 0, "at its top");
    let notice = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone());
    assert!(notice.is_some_and(|n| n.contains("isn\u{2019}t in this note") || n.contains("isn't in this note")), "a notice says so");
}

/// With Reduce Motion (or fades off): the caret and the scroll, no light.
#[gpui::test]
fn with_reduce_motion_there_is_no_light(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-reduced");
    crate::design::motion::set_fades(false);
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    crate::design::motion::set_fades(true);
    assert_eq!(caret(&ws, cx), Some(Pos { block: FAR, offset: 0 }));
    assert_eq!(top_row(&ws, cx), index_of(FAR) + 1, "scrolled to it");
    assert_eq!(lit(&ws, FAR, cx), 0., "no light");
}

/// `open_at` (a backlink's click goes through it): the same landing.
#[gpui::test]
fn open_at_lands_on_the_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-open-at");
    let t = notes.target;
    ws.update_in(cx, |ws, window, cx| ws.open_backlink(t, FAR, window, cx));
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert_eq!(caret(&ws, cx), Some(Pos { block: FAR, offset: 0 }));
    assert!(lit(&ws, FAR, cx) > 0.5);
}

/// The anchor a picked block gets travels: after a round with a paired
/// phone (the Mac's hub on loopback), the phone's copy of the target has
/// it, and the link's note resolves there.
#[gpui::test]
fn a_new_anchor_reaches_the_phone(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (dir, ws, notes, cx) = open(cx, "block-link-sync");
    let phone = crate::phone_harness_tests::pair_phone(&ws, &dir, cx);
    crate::phone_harness_tests::mac_round(&ws, cx);
    phone.sync();
    cx.simulate_input("[[SYNC TEST target#^some words");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let anchor = saved_block(&ws, notes.target, SECOND, cx).anchor.expect("anchored");
    ws.update(cx, |ws, cx| ws.flush_current(cx));
    crate::phone_harness_tests::mac_round(&ws, cx);
    phone.sync();
    let uid = phone.uid("SYNC TEST target");
    let md = phone.engine.markdown(uid.clone()).unwrap();
    assert!(md.lines().any(|l| l.starts_with("Second block") && l.ends_with(&format!(" ^{anchor}"))), "the phone has the anchor:\n{md}");
    assert_eq!(phone.engine.resolve(notes.slug.clone()).unwrap(), Some(uid), "the link's note resolves on the phone");
    let src = phone.engine.markdown(phone.uid("SYNC TEST source")).unwrap();
    assert!(src.contains(&format!("#^{anchor}")), "and the link itself arrived:\n{src}");
    crate::phone_harness_tests::stop_hub(&ws, cx);
}

/// The block a link lands on fades by the app's clock, not the wall's:
/// real time passing (a slow, loaded run) leaves it lit; the app's clock
/// passing the fade puts it out.
#[gpui::test]
fn the_landing_blocks_light_fades_by_the_apps_clock(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-fade");
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    std::thread::sleep(crate::editor::wikilink::FLASH + std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(lit(&ws, FAR, cx) > 0.9, "still lit: no time passed for the app");
    cx.executor().advance_clock(crate::editor::wikilink::FLASH + std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(lit(&ws, FAR, cx), 0., "out, once the app's clock passed it");
}

/// Duplicate: the copy's blocks are new blocks, with new ids (none the
/// source's); a link to the copy's anchor lands in the copy, and one to
/// the source's still lands in the source, which is unchanged.
#[gpui::test]
fn a_duplicate_has_its_own_block_ids_and_its_links_still_land(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "block-link-duplicate");
    let t = notes.target;
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(t, window, cx));
    cx.run_until_parked();
    let copy = current(&ws, cx).unwrap();
    assert_ne!(copy, t);
    let (src, dup, slug) = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        (lib.get(t).unwrap().blocks.clone(), lib.get(copy).unwrap().blocks.clone(), lib.slug(copy).unwrap().to_string())
    });
    assert_eq!(src, target_blocks(), "the source as it was");
    assert_eq!(dup.len(), src.len());
    let ids: std::collections::HashSet<BlockId> = dup.iter().map(|b| b.id).collect();
    assert_eq!(ids.len(), dup.len(), "no two the same");
    assert!(src.iter().all(|b| !ids.contains(&b.id)), "no id of the source's");
    assert!(dup.iter().zip(&src).all(|(d, s)| d.text == s.text && d.kind == s.kind && d.anchor == s.anchor), "the same blocks otherwise");
    // Saved so too.
    let far_copy = dup.iter().find(|b| b.anchor.as_deref() == Some(ANCHORED)).unwrap().id;
    assert_eq!(saved_block(&ws, copy, far_copy, cx).text.text, "The far block");
    follow(&ws, format!("{slug}#^{ANCHORED}"), cx);
    assert_eq!((current(&ws, cx), caret(&ws, cx)), (Some(copy), Some(Pos { block: far_copy, offset: 0 })), "the copy's link lands in the copy");
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    assert_eq!((current(&ws, cx), caret(&ws, cx)), (Some(t), Some(Pos { block: FAR, offset: 0 })), "the source's in the source");
}

// ---- A missing block says so, a moved one is still found
// (`block-links-left.md`). Nothing is ever rewritten.

const MOVED: &str = "mv12ab";

/// A note "SYNC TEST <name>" with one block carrying `anchor` (and its
/// text), saved.
fn note_with_anchor(ws: &Entity<Workspace>, name: &str, anchor: &str, cx: &mut VisualTestContext) -> DocId {
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let id = lib.create_note(format!("SYNC TEST {name}"), None).unwrap();
            let mut b = block(700, BlockKind::Text, &format!("The moved block, in {name}"));
            b.anchor = Some(anchor.into());
            lib.get_mut(id).unwrap().blocks = vec![block(701, BlockKind::Text, "Before it"), b];
            crate::persistence::save_changes(lib);
            id
        })
    })
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone())
}

const NOT_HERE: &str = "That block isn\u{2019}t in this note any more";

fn says_not_here(n: Option<String>) -> bool {
    n.is_some_and(|n| n.contains("isn\u{2019}t in this note any more") || n.contains("isn't in this note any more"))
}

/// 1. Moved to one other note: that note, at the block, lit, with "The
/// block moved to …". The link, the anchor and both notes stay as they were.
#[gpui::test]
fn a_link_to_a_moved_block_opens_where_it_went(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-moved");
    let other = note_with_anchor(&ws, "other", MOVED, cx);
    let before = ws.read_with(cx, |ws, cx| (ws.lib(cx).get(notes.target).cloned(), ws.lib(cx).get(other).cloned(), ws.lib(cx).get(notes.source).cloned()));
    let target = format!("{}#^{MOVED}", notes.slug);
    follow(&ws, target.clone(), cx);
    assert_eq!(current(&ws, cx), Some(other), "the note it moved to");
    assert_eq!(caret(&ws, cx), Some(Pos { block: BlockId(700), offset: 0 }), "at the block");
    assert!(lit(&ws, BlockId(700), cx) > 0.5, "lit up");
    assert_eq!(notice(&ws, cx).as_deref(), Some("The block moved to \u{201c}SYNC TEST other\u{201d}."));
    let after = ws.read_with(cx, |ws, cx| (ws.lib(cx).get(notes.target).cloned(), ws.lib(cx).get(other).cloned(), ws.lib(cx).get(notes.source).cloned()));
    assert_eq!(before, after, "nothing rewritten");
    assert_eq!(saved_block(&ws, other, BlockId(700), cx).anchor.as_deref(), Some(MOVED));
}

/// 2. In no note: the named note at its top, and the line.
#[gpui::test]
fn a_link_to_a_deleted_block_says_it_isnt_there(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-deleted");
    follow(&ws, format!("{}#^{MOVED}", notes.slug), cx);
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert_eq!(top_row(&ws, cx), 0);
    assert!(says_not_here(notice(&ws, cx)), "{:?}", notice(&ws, cx));
}

/// 3. In two other notes: no guess. The named note, the line, and
/// neither of the two opened.
#[gpui::test]
fn an_anchor_in_two_other_notes_is_not_guessed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-two");
    let a = note_with_anchor(&ws, "one", MOVED, cx);
    let b = note_with_anchor(&ws, "two", MOVED, cx);
    follow(&ws, format!("{}#^{MOVED}", notes.slug), cx);
    let now = current(&ws, cx);
    assert_eq!(now, Some(notes.target));
    assert!(now != Some(a) && now != Some(b));
    assert!(says_not_here(notice(&ws, cx)));
    let _ = NOT_HERE;
}

/// The named note is gone (its slug resolves nowhere): one live note with
/// the anchor opens with the "moved" notice; none gives "There's no note".
#[gpui::test]
fn a_gone_note_s_block_is_found_in_one_other_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, _notes, cx) = open(cx, "block-link-gone-note");
    let other = note_with_anchor(&ws, "other", MOVED, cx);
    follow(&ws, format!("00000000-0000-4000-8000-000000000000#^{MOVED}"), cx);
    assert_eq!(current(&ws, cx), Some(other));
    assert_eq!(notice(&ws, cx).as_deref(), Some("The block moved to \u{201c}SYNC TEST other\u{201d}."));
    follow(&ws, "00000000-0000-4000-8000-000000000000#^zz9999".into(), cx);
    assert_eq!(current(&ws, cx), Some(other), "nothing else opened");
    assert!(notice(&ws, cx).is_some_and(|n| n.starts_with("There's no note")), "{:?}", notice(&ws, cx));
}

/// A note in Deleted Notes isn't in the library, so it never matches,
/// even as the only note with the anchor.
#[gpui::test]
fn a_deleted_note_never_holds_the_moved_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-trashed");
    let other = note_with_anchor(&ws, "other", MOVED, cx);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(other, Some(1), window, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| !ws.lib(cx).contains(other)), "in Deleted Notes");
    // Its "Deleted … Undo" notice keeps its 10 seconds (no notice takes
    // a delete's Undo away): past them.
    cx.executor().advance_clock(std::time::Duration::from_secs(11));
    cx.run_until_parked();
    follow(&ws, format!("{}#^{MOVED}", notes.slug), cx);
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert!(says_not_here(notice(&ws, cx)), "{:?}", notice(&ws, cx));
}

/// Anchors are matched exactly; a bare `#^` or one an anchor can't be
/// is no block at all, with no scan (and so no guess).
#[gpui::test]
fn only_an_exact_anchor_matches(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-exact");
    let _other = note_with_anchor(&ws, "other", MOVED, cx);
    for bad in ["MV12AB", "mv12a", "mv12ab ", "", "mv12ab#^x", "mv%31%32ab", "mv.*"] {
        follow(&ws, format!("{}#^{bad}", notes.slug), cx);
        let trimmed = bad.trim();
        if trimmed == MOVED {
            continue;
        }
        assert_eq!(current(&ws, cx), Some(notes.target), "{bad:?} opens the named note");
    }
}

/// 4. Merged on two devices: both versions kept, the "also edited" copy
/// with the same anchor (the merge copies the block's attributes; see the
/// sync crate's pin). Following lands on the first, the original.
#[gpui::test]
fn a_merged_block_s_link_lands_on_the_original(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-merged");
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let doc = sh.library.get_mut(notes.target).unwrap();
            let at = doc.blocks.iter().position(|b| b.id == FAR).unwrap();
            let mut twin = block(14, BlockKind::Text, "\u{21b3} also edited on iPhone: The far block, theirs");
            twin.anchor = Some(ANCHORED.into());
            doc.blocks.insert(at + 1, twin);
            crate::persistence::save_changes(&mut sh.library);
        })
    });
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    assert_eq!(caret(&ws, cx), Some(Pos { block: FAR, offset: 0 }), "the original");
    assert_eq!(notice(&ws, cx), None, "found, so nothing said");
}

/// 5. Deleted and undone: the block is back, and the link lands on it.
/// Then the whole note through Deleted Notes and back.
#[gpui::test]
fn a_restored_block_or_note_is_found_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-restored");
    target_in_vim(&ws, &notes, FAR, cx);
    cx.simulate_keystrokes("d d");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().all(|b| b.id != FAR)), "deleted");
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    assert_eq!((current(&ws, cx), caret(&ws, cx)), (Some(notes.target), Some(Pos { block: FAR, offset: 0 })), "after undo");
    // The whole note, deleted and restored from Deleted Notes.
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(notes.target, Some(1), window, cx));
    cx.run_until_parked();
    let uid = crate::trash_ui::rows().into_iter().find(|r| r.title == "SYNC TEST target").map(|r| r.uid).expect("in Deleted Notes");
    ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&uid, window, cx));
    cx.run_until_parked();
    let back = ws.read_with(cx, |ws, cx| ws.lib(cx).id_for_slug(&notes.slug)).expect("restored");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    follow(&ws, format!("{}#^{ANCHORED}", notes.slug), cx);
    assert_eq!((current(&ws, cx), caret(&ws, cx)), (Some(back), Some(Pos { block: FAR, offset: 0 })), "after a restore");
}

/// The AI never learns where a block moved: following a link from a
/// readable note into a locked one leaves the locked note's title and
/// text out of what the AI is given (the notice is the owner's only).
#[gpui::test]
fn the_ai_is_not_told_where_a_block_moved(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, notes, cx) = open(cx, "block-link-ai");
    let locked = note_with_anchor(&ws, "hidden place", MOVED, cx);
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::toggle_in(c, locked).expect("locked");
    });
    follow(&ws, format!("{}#^{MOVED}", notes.slug), cx);
    assert_eq!(current(&ws, cx), Some(locked), "the owner is taken there");
    let seen = ws.read_with(cx, |ws, cx| ws.on_screen(cx)).expect("the AI's view");
    assert!(!seen.contains("hidden place") && !seen.contains("The moved block"), "{seen}");
    let (reply, got) = std::sync::mpsc::channel();
    let source = notes.source;
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("read_note", serde_json::json!({ "id_or_slug": source.0.to_string() }), reply), cx));
    cx.run_until_parked();
    let r = format!("{:?}", got.recv().unwrap());
    assert!(!r.contains("hidden place") && !r.contains("The moved block"), "{r}");
}

/// 6. The scan on a miss, over 50,000 made-up blocks: measured, not
///    limited. `cargo test -p learning-skills-app -- --ignored moved_block_scan`.
#[test]
#[ignore = "a measure, run by hand"]
fn moved_block_scan_over_fifty_thousand_blocks() {
    let mut lib = learning_skills_core::Library::new();
    for n in 0..500u64 {
        let id = lib.create_note(format!("SYNC TEST bulk {n}"), None).unwrap();
        lib.get_mut(id).unwrap().blocks = (0..100u64)
            .map(|i| {
                let mut b = block(n * 1000 + i + 1, BlockKind::Text, "Some words in a block");
                b.anchor = (i % 10 == 0).then(|| format!("a{n}x{i}"));
                b
            })
            .collect();
    }
    let t = std::time::Instant::now();
    let found = crate::editor::wikilink::moved_to(&lib, "a499x90", None);
    let took = t.elapsed();
    assert!(found.is_some());
    println!("moved_to over 50,000 blocks: {took:?}");
}
