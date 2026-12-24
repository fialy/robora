//! Duplicate on a note locked from the AI: the copy and its lock are one
//! save. If the lock can't be written, there's no copy, and a notice says
//! so: never a readable copy of a locked note. A Hands Off note's copy is
//! Hands Off the same way (decision 60).

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (crate::persistence::TestDir, Entity<Workspace>, DocId, &'a mut VisualTestContext) {
    open_marked(cx, name, |c, src| {
        crate::ai_lock_ui::toggle_in(c, src).expect("locked");
    })
}

fn open_marked<'a>(cx: &'a mut TestAppContext, name: &str, mark: impl FnOnce(&rusqlite::Connection, DocId)) -> (crate::persistence::TestDir, Entity<Workspace>, DocId, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    let src = ws.update_in(cx, |ws, window, cx| {
        let src = ws.shared.update(cx, |sh, _| {
            let src = sh.library.create_note("SYNC TEST marked", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            src
        });
        ws.open(src, window, cx);
        src
    });
    cx.run_until_parked();
    crate::persistence::with_conn(|c| mark(c, src));
    (dir, ws, src, cx)
}

fn copies(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Vec<DocId>, Vec<DocId>) {
    let is_copy = |lib: &learning_skills_core::Library| lib.roots().iter().copied().filter(|&d| lib.get(d).is_some_and(|n| n.title.text.ends_with("(copy)"))).collect::<Vec<_>>();
    let shown = ws.read_with(cx, |ws, cx| is_copy(ws.lib(cx)));
    let saved = is_copy(&crate::persistence::load().expect("the library loads"));
    (shown, saved)
}

#[gpui::test]
fn a_locked_notes_copy_is_saved_locked_or_not_at_all(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, src, cx) = open(cx, "duplicate-lock");
    crate::ai_lock::FAIL_WRITES.with(|f| f.set(true));
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(src, window, cx));
    cx.run_until_parked();
    crate::ai_lock::FAIL_WRITES.with(|f| f.set(false));
    assert_eq!(copies(&ws, cx), (vec![], vec![]), "no copy, shown or saved");
    let notice = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("Couldn\u{2019}t duplicate a locked note."));
    // The write works: the copy, saved and locked.
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(src, window, cx));
    cx.run_until_parked();
    let (shown, saved) = copies(&ws, cx);
    assert_eq!((shown.len(), saved.len()), (1, 1));
    let mut locked = false;
    crate::persistence::with_conn(|c| locked = crate::ai_lock::access_in(c).unwrap().is_locked(shown[0]));
    assert!(locked, "the copy is locked");
}

/// The original's level can't be read (the reviewer's find): no copy at
/// all, never an open copy of a locked note.
#[gpui::test]
fn a_copy_whose_level_cant_be_read_is_not_saved(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, src, cx) = open(cx, "duplicate-unreadable");
    crate::ai_lock::FAIL_READS.with(|f| f.set(true));
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(src, window, cx));
    cx.run_until_parked();
    crate::ai_lock::FAIL_READS.with(|f| f.set(false));
    assert_eq!(copies(&ws, cx), (vec![], vec![]), "no copy, shown or saved");
    let notice = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("Couldn\u{2019}t duplicate the note."));
}

fn access() -> learning_skills_core::ai_access::AiAccess {
    let mut a = None;
    crate::persistence::with_conn(|c| a = Some(crate::ai_lock::access_in(c).unwrap()));
    a.unwrap()
}

/// A Hands Off note's copy is Hands Off, in the same save; if that can't
/// be written, there's no copy.
#[gpui::test]
fn a_hands_off_notes_copy_is_saved_hands_off_or_not_at_all(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, src, cx) = open_marked(cx, "duplicate-hands-off", |c, src| {
        crate::ai_lock_ui::toggle_hands_off_in(c, src).expect("hands off");
    });
    crate::ai_lock::FAIL_WRITES.with(|f| f.set(true));
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(src, window, cx));
    cx.run_until_parked();
    crate::ai_lock::FAIL_WRITES.with(|f| f.set(false));
    assert_eq!(copies(&ws, cx), (vec![], vec![]), "no copy, shown or saved");
    let notice = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("Couldn\u{2019}t duplicate a note marked AI Hands Off."));
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(src, window, cx));
    cx.run_until_parked();
    let (shown, saved) = copies(&ws, cx);
    assert_eq!((shown.len(), saved.len()), (1, 1));
    let a = access();
    assert!(a.is_hands_off(shown[0]) && !a.is_locked(shown[0]), "the copy is Hands Off, not more");
    // The row and view menus read it at once (the cache was refreshed).
    let mut badge = false;
    crate::persistence::with_conn(|c| badge = crate::ai_lock_ui::list_in(c, crate::ai_lock::List::HandsOff).contains(&shown[0]));
    assert!(badge);
}

/// Locked and Hands Off: the copy is locked (the higher one), not both.
/// A plain note's copy has neither.
#[gpui::test]
fn a_copy_takes_the_higher_level_and_a_plain_one_none(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, src, cx) = open_marked(cx, "duplicate-both", |c, src| {
        crate::ai_lock_ui::toggle_hands_off_in(c, src).expect("hands off");
        crate::ai_lock_ui::toggle_in(c, src).expect("locked");
    });
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(src, window, cx));
    cx.run_until_parked();
    let (shown, _) = copies(&ws, cx);
    assert!(access().is_locked(shown[0]));
    let plain = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let p = sh.library.create_note("SYNC TEST plain", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            p
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(plain, window, cx));
    cx.run_until_parked();
    let copy = ws.read_with(cx, |ws, cx| ws.lib(cx).roots().iter().copied().find(|&d| ws.lib(cx).get(d).is_some_and(|n| n.title.text == "SYNC TEST plain (copy)")));
    let copy = copy.expect("the plain copy");
    let a = access();
    assert!(!a.is_locked(copy) && !a.is_hands_off(copy));
}

/// The copy takes its original's read level, the same six cases as the
/// engine's `duplicate_note` (coordination's table, 2026-12-23).
#[gpui::test]
fn a_copy_reads_as_its_original_in_each_case(cx: &mut TestAppContext) {
    use crate::ai_lock_ui::{toggle_hands_off_in, toggle_in};
    #[derive(Debug, PartialEq)]
    enum L {
        Open,
        HandsOff,
        Locked,
    }
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, _src, cx) = open_marked(cx, "duplicate-six", |_, _| {});
    // The locks as marks, as the app moves them at start (the other tests
    // here are the lists from before, with no inheritance).
    crate::persistence::with_conn(|c| {
        crate::ai_lock::move_lists_in(c).unwrap();
        assert!(learning_skills_store::ai_marks::moved_in(c).unwrap());
    });
    // (case, parent locked, what's done to the note, the copy's level)
    type Mark = fn(&rusqlite::Connection, DocId);
    let cases: [(&str, bool, Mark, L); 6] = [
        ("locked itself", false, |c, n| {
            let _ = toggle_in(c, n).unwrap();
        }, L::Locked),
        ("under a locked parent", true, |_, _| {}, L::Locked),
        ("hands off", false, |c, n| {
            let _ = toggle_hands_off_in(c, n).unwrap();
        }, L::HandsOff),
        ("locked and hands off", false, |c, n| {
            toggle_hands_off_in(c, n).unwrap();
            toggle_in(c, n).unwrap();
        }, L::Locked),
        // The original's own unlock doesn't open it under the lock
        // (lock-holds-below.md), so both read Locked (before, the copy
        // was more closed than the original on purpose).
        ("unlocked under a locked parent", true, |c, n| {
            let _ = toggle_in(c, n).unwrap();
        }, L::Locked),
        // An own Hands Off under a lock reads Locked (lock-holds-below.md;
        // it read Hands Off before), and the copy takes that.
        ("hands off under a locked parent", true, |c, n| {
            let _ = toggle_hands_off_in(c, n).unwrap();
        }, L::Locked),
    ];
    for (i, (case, parent_locked, mark, want)) in cases.into_iter().enumerate() {
        let (parent, note) = ws.update(cx, |ws, cx| {
            ws.shared.update(cx, |sh, _| {
                let p = sh.library.create_note(format!("SYNC TEST parent {i}"), None).unwrap();
                let n = sh.library.create_note(format!("SYNC TEST six {i}"), Some(p)).unwrap();
                crate::persistence::save_changes(&mut sh.library);
                (p, n)
            })
        });
        crate::persistence::with_conn(|c| {
            if parent_locked {
                toggle_in(c, parent).unwrap();
            }
            mark(c, note);
        });
        ws.update_in(cx, |ws, window, cx| ws.duplicate_doc(note, window, cx));
        cx.run_until_parked();
        let title = format!("SYNC TEST six {i} (copy)");
        let copy = ws.read_with(cx, |ws, cx| {
            let lib = ws.lib(cx);
            lib.children(parent).iter().copied().find(|&d| lib.get(d).is_some_and(|n| n.title.text == title))
        });
        let copy = copy.unwrap_or_else(|| panic!("{case}: no copy"));
        let a = access();
        let got = if a.is_locked(copy) { L::Locked } else if a.is_hands_off(copy) { L::HandsOff } else { L::Open };
        assert_eq!(got, want, "{case}");
    }
}
