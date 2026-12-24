//! The sidebars' + adds a child in place (docs/tasks/add-child-in-place.md):
//! a new "Untitled" row being named, under its parent, while the open note
//! stays as it was.

use super::Workspace;
use crate::sidebar::Slot;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// A note "Parent" with one child "Older", made in the library (not
/// opened), and the note that's open.
fn parent(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId) {
    ws.update(cx, |ws, cx| {
        let open = ws.current.expect("a note is open");
        let p = ws.shared.update(cx, |sh, _| {
            let p = sh.library.create_note("Parent", None).unwrap();
            sh.library.create_note("Older", Some(p)).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            p
        });
        (p, open)
    })
}

/// The open note as it is: which note, its text, and where the keys go.
fn open_state(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Option<DocId>, String) {
    ws.read_with(cx, |ws, cx| (ws.current, learning_skills_core::format::markdown::to_markdown(&ws.editor.read(cx).core.doc)))
}

fn add(ws: &Entity<Workspace>, cx: &mut VisualTestContext, parent: DocId, slot: Slot) -> DocId {
    let id = ws.update_in(cx, |ws, window, cx| ws.add_child_in_place(parent, slot, window, cx)).expect("a child is made");
    cx.run_until_parked();
    id
}

fn type_title(ws: &Entity<Workspace>, cx: &mut VisualTestContext, text: &str) {
    ws.update(cx, |ws, cx| ws.rename_field.update(cx, |f, cx| f.set_text(text, cx)));
}

fn title(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).map(|d| d.title.text.clone()))
}

#[gpui::test]
fn the_plus_adds_one_child_last_being_named_and_leaves_the_open_note(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-one");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    let before = open_state(&ws, cx);
    let id = add(&ws, cx, p, Slot::Tree);
    ws.read_with(cx, |ws, cx| {
        let kids = ws.lib(cx).children(p).to_vec();
        assert_eq!(kids.len(), 2, "exactly one note made");
        assert_eq!(kids.last(), Some(&id), "it goes last");
        assert_eq!(ws.renaming, Some(id), "being named");
        assert_eq!(ws.rename_slot, Some(Slot::Tree), "in its row, not the editor's title");
        assert!(ws.rename_field.read(cx).text().is_empty(), "nothing typed yet: the row says Untitled");
        assert_eq!(crate::sidebar::new_child_label(ws, cx).as_deref(), Some("New note under \u{201c}Parent\u{201d}, title"), "VoiceOver");
    });
    assert_eq!(open_state(&ws, cx), before, "the open note is as it was");
}

#[gpui::test]
fn a_typed_title_then_return_names_it_without_opening_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-return");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    let before = open_state(&ws, cx);
    let id = add(&ws, cx, p, Slot::Tree);
    type_title(&ws, cx, "Scales");
    ws.update_in(cx, |ws, window, cx| ws.commit_rename(window, cx));
    cx.run_until_parked();
    assert_eq!(title(&ws, cx, id).as_deref(), Some("Scales"));
    assert_eq!(open_state(&ws, cx), before, "still not opened");
}

#[gpui::test]
fn escape_with_nothing_typed_removes_it_and_after_typing_keeps_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-escape");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    let blank = add(&ws, cx, p, Slot::Tree);
    ws.update_in(cx, |ws, window, cx| ws.cancel_rename(window, cx));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "gone without asking: nothing was written in it");
    assert_eq!(title(&ws, cx, blank), None, "the blank new note is gone");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).children(p).len()), 1);

    let typed = add(&ws, cx, p, Slot::Tree);
    type_title(&ws, cx, "Ab");
    ws.update_in(cx, |ws, window, cx| ws.cancel_rename(window, cx));
    cx.run_until_parked();
    assert_eq!(title(&ws, cx, typed).as_deref(), Some("Ab"), "Escape after typing keeps the title");
    assert_eq!(ws.read_with(cx, |ws, _| ws.renaming), None);
}

#[gpui::test]
fn a_second_plus_while_naming_keeps_the_first_title(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-second");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    let first = add(&ws, cx, p, Slot::Tree);
    type_title(&ws, cx, "First");
    let second = add(&ws, cx, p, Slot::Tree);
    assert_eq!(title(&ws, cx, first).as_deref(), Some("First"));
    assert_eq!(ws.read_with(cx, |ws, _| ws.renaming), Some(second));
}

#[gpui::test]
fn a_child_of_a_locked_note_is_locked(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-lock");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[p], true).unwrap();
    });
    let id = add(&ws, cx, p, Slot::Tree);
    let mut locked = false;
    crate::persistence::with_conn(|c| locked = crate::ai_lock_ui::locked_in(c).contains(&id));
    assert!(locked, "locked from the start");
}

#[gpui::test]
fn return_without_a_change_writes_no_rename(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-unchanged");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    let rev = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.lib(cx).rev(p));
    let before = rev(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.start_rename(p, Some(Slot::Tree), window, cx);
        ws.commit_rename(window, cx);
    });
    assert_eq!(rev(&ws, cx), before, "the same title: no set_title, nothing to sync");
}

#[gpui::test]
fn a_folded_parent_unfolds_in_the_list_that_was_clicked(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-unfold");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| {
        sh.collapsed.insert(p);
        sh.subtree_collapsed.insert(p);
    }));
    add(&ws, cx, p, Slot::Tree);
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.sh(cx).collapsed.contains(&p), "unfolded in the tree");
        assert!(ws.sh(cx).subtree_collapsed.contains(&p), "the right panel's own folding is left alone");
    });
}

#[gpui::test]
fn a_pinned_parent_names_its_child_in_the_tree_row(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("add-child-pinned");
    let (ws, cx) = open(cx);
    let (p, _) = parent(&ws, cx);
    add(&ws, cx, p, Slot::Pinned);
    assert_eq!(ws.read_with(cx, |ws, _| ws.rename_slot), Some(Slot::Tree));
}

/// The row's +, the row menu's "New Child" and the right panel's + all
/// add in place (none of them still calls `create_doc`, which opens).
#[test]
fn every_add_child_button_adds_in_place() {
    let sidebar = include_str!("sidebar.rs");
    let subtree = include_str!("subtree.rs");
    assert!(!sidebar.contains("create_doc(Some("), "the sidebar's + and New Child");
    assert!(!subtree.contains("create_doc(Some("), "the right panel's +");
    assert_eq!(sidebar.matches("add_child_in_place(").count(), 2);
    assert_eq!(subtree.matches("add_child_in_place(").count(), 1);
}

/// Forty lines in a note, open, the caret in the last: a place to go back
/// to.
fn long_note(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST long", None).unwrap();
            let text: String = (0..40).map(|i| format!("Line {i}\n\n")).collect();
            sh.library.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown(&text);
            crate::persistence::save_changes(&mut sh.library);
            id
        });
        ws.open(id, window, cx);
        ws.editor.update(cx, |ed, cx| {
            ed.set_vim(true, false, cx);
            let last = ed.core.doc.blocks.last().unwrap().id;
            ed.restore_place(crate::session::Place { caret: Some((last, 3)), scroll: Some((last, 0.)) });
        });
        id
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| ws.current.unwrap())
}

/// As the Vim key does: the new child is open, its title being named.
fn vim_child(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    ws.update(cx, |ws, cx| ws.editor.update(cx, |_, cx| cx.emit(crate::editor::EditorEvent::NewChild)));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!((ws.renaming, ws.rename_slot), (ws.current, None), "in the note's own title");
        ws.current.unwrap()
    })
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> crate::session::Place {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).place())
}

#[gpui::test]
fn escape_on_a_blank_child_made_with_the_vim_key_goes_back(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-child-blank");
    let (ws, cx) = open(cx);
    let p = long_note(&ws, cx);
    let place = caret(&ws, cx);
    assert_eq!(place.caret.map(|c| c.1), Some(3));
    // Forward leads somewhere too.
    let other = parent(&ws, cx).0;
    let history = ws.update(cx, |ws, _| {
        ws.nav_history = vec![p, other];
        ws.nav_cursor = 0;
        (ws.nav_history.clone(), 0)
    });
    let notes = ws.read_with(cx, |ws, cx| ws.lib(cx).len());
    let id = vim_child(&ws, cx);
    let mut uid = String::new();
    crate::persistence::with_conn(|c| uid = c.query_row("SELECT uid FROM cards WHERE id = ?1", [id.0 as i64], |r| r.get(0)).unwrap());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "nothing was written in it: no question");
    assert_eq!(title(&ws, cx, id), None, "the blank child is gone");
    ws.update_in(cx, |ws, window, cx| {
        assert_eq!((ws.current, ws.renaming, ws.naming_new), (Some(p), None, None));
        assert_eq!(ws.lib(cx).len(), notes);
        assert!(ws.editor.read(cx).focus_handle(cx).is_focused(window), "the keys are the note's");
        assert_eq!((ws.nav_history.clone(), ws.nav_cursor), history, "Back and Forward as before");
    });
    let back = caret(&ws, cx);
    assert_eq!((back.caret, back.scroll.map(|s| s.0)), (place.caret, place.scroll.map(|s| s.0)), "at your place in it");
    // Gone on disk too, so also after a restart; and the other devices
    // hear of it.
    let (mut left, mut told) = (1, 0);
    crate::persistence::with_conn(|c| {
        left = c.query_row("SELECT count(*) FROM cards WHERE uid = ?1", [&uid], |r| r.get(0)).unwrap();
        told = c.query_row("SELECT count(*) FROM pending_changes WHERE uid = ?1 AND kind = 'deleted'", [&uid], |r| r.get(0)).unwrap();
    });
    assert_eq!((left, told), (0, 1));
}

#[gpui::test]
fn escape_keeps_a_vim_child_with_anything_in_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-child-kept");
    let (ws, cx) = open(cx);
    let p = long_note(&ws, cx);
    // One letter in the title.
    let id = vim_child(&ws, cx);
    cx.simulate_keystrokes("a escape");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx, id).as_deref(), Some("a"));
    assert_eq!(ws.read_with(cx, |ws, _| (ws.current, ws.renaming)), (Some(id), None), "and it stays open");
    // Text in it meanwhile (the AI's, say), not saved yet.
    ws.update_in(cx, |ws, window, cx| ws.open(p, window, cx));
    let id = vim_child(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            ed.core.doc.blocks = learning_skills_core::format::markdown::from_markdown("written");
            ed.core.touch();
        })
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(id), "text in it");
    assert!(open_state(&ws, cx).1.contains("written"));
    // A note under it.
    ws.update_in(cx, |ws, window, cx| ws.open(p, window, cx));
    let id = vim_child(&ws, cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.create_note("Under it", Some(id)).unwrap()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx, id).as_deref(), Some(""), "a note under it");
    assert_eq!(ws.read_with(cx, |ws, _| ws.renaming), None);
}

/// Escape later on, in a rename of the same note, takes nothing back; and
/// ⌘N's note isn't a child: Escape leaves it open, as before.
#[gpui::test]
fn escape_removes_only_in_the_first_naming_of_a_child(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-child-only");
    let (ws, cx) = open(cx);
    long_note(&ws, cx);
    let id = vim_child(&ws, cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.start_rename(id, None, window, cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(id));
    assert!(title(&ws, cx, id).is_some());

    let new = ws.update_in(cx, |ws, window, cx| ws.create_doc(None, window, cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(new));
}

// ---- "New Child" in the open note's menus (new-child-and-search-jk.md) ----

/// The ⋯ menu's or the right-click menu's "New Child": one child under
/// the open note, opened and being named; Escape on it while blank takes
/// it away and goes back.
#[gpui::test]
fn new_child_from_the_note_menus_opens_it_and_escape_goes_back(cx: &mut TestAppContext) {
    use gpui::{Modifiers, point, px};
    let _dir = crate::persistence::TestDir::new("menu-child");
    let (ws, cx) = open(cx);
    let p = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let kids = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.lib(cx).children(p).len());
    for item in ["opt-new-child", "ctx-new-child"] {
        let (before, notes) = (kids(&ws, cx), ws.read_with(cx, |ws, cx| ws.lib(cx).len()));
        if item == "opt-new-child" {
            ws.update(cx, |ws, cx| {
                ws.options_menu = Some(point(px(400.), px(60.)));
                cx.notify();
            });
        } else {
            ws.update_in(cx, |ws, window, cx| {
                let f = ws.editor.read(cx).focus_handle(cx);
                window.focus(&f, cx);
            });
            cx.simulate_keystrokes("shift-f10");
        }
        cx.run_until_parked();
        let b = cx.debug_bounds(item).unwrap_or_else(|| panic!("{item} isn't drawn"));
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(kids(&ws, cx), before + 1, "{item}: one child");
        let id = ws.read_with(cx, |ws, cx| {
            assert_eq!((ws.renaming, ws.lib(cx).parent(ws.current.unwrap())), (ws.current, Some(p)), "{item}: opened, its title being named");
            ws.current.unwrap()
        });
        assert_ne!(id, p);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(title(&ws, cx, id), None, "{item}: the blank child is gone");
        ws.read_with(cx, |ws, cx| assert_eq!((ws.current, ws.lib(cx).len()), (Some(p), notes), "{item}: back"));
    }
}

/// With no note open it's there, but off.
#[gpui::test]
fn new_child_is_off_with_no_note_open(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("menu-child-none");
    let (ws, cx) = open(cx);
    let off = ws.update(cx, |ws, cx| {
        ws.current = None;
        super::add_child::open_child_item(ws, "opt-new-child", |_, _, _| {}, cx).is_disabled()
    });
    assert!(off);
}
