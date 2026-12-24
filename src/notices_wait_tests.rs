//! A sync round's notices wait their turn, and a lost title is always
//! said (notices-wait-their-turn.md). Made-up libraries in test folders;
//! rounds handed straight to `after_phone_sync`.

use crate::app::Workspace;
use crate::phone::Round;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{BlockId, DocId};
use std::time::Duration;

const CLASH_FOR: Duration = Duration::from_secs(12);

fn open<'a>(name: &str, cx: &'a mut TestAppContext) -> (impl Sized + use<>, Entity<Workspace>, [DocId; 3], &'a mut VisualTestContext) {
    let dir = crate::persistence::held_test_dir(&format!("notices-wait-{name}"));
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    let ids = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let ids = ["SYNC TEST open", "SYNC TEST clash", "SYNC TEST title"].map(|t| s.library.create_note(t, None).unwrap());
            crate::persistence::save_changes(&mut s.library);
            ids
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(ids[0], window, cx));
    cx.run_until_parked();
    (dir, ws, ids, cx)
}

fn round(changed: bool, conflicts: Vec<(DocId, String, BlockId, String)>, titles: Vec<(DocId, String, String, String)>) -> Round {
    Round { changed, study: false, conflicts, from: vec![], titles, merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false }
}

fn clash(id: DocId) -> Vec<(DocId, String, BlockId, String)> {
    vec![(id, "SYNC TEST clash".into(), BlockId(1), "iPhone".into())]
}

fn title(id: DocId) -> Vec<(DocId, String, String, String)> {
    vec![(id, "SYNC TEST title".into(), "SYNC TEST other".into(), "iPhone".into())]
}

const CLASH_WORDS: &str = "SYNC TEST clash: a paragraph was also edited on iPhone; both versions are in the note";

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text())
}

fn wait(d: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(d);
    cx.run_until_parked();
}

/// 1. A paragraph clash in one note and a title clash in another, in one
/// round: the clash first, the title after the clash's time.
#[gpui::test]
fn a_clash_and_a_title_in_one_round_are_both_said(cx: &mut TestAppContext) {
    let (_dir, ws, [_, c, t], cx) = open("both", cx);
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, clash(c), title(t)), cx));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(CLASH_WORDS), "the clash first");
    wait(CLASH_FOR - Duration::from_secs(1), cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some(CLASH_WORDS), "for its whole time");
    wait(Duration::from_secs(2), cx);
    let words = crate::phone::title_losses(&title(t)).remove(0).msg;
    assert_eq!(notice(&ws, cx), Some(words), "then the lost title");
}

/// 2. The open note deleted elsewhere while typed in, and a clash in
/// another note, in one round: "kept as a new note" first, then the clash.
#[gpui::test]
fn kept_as_a_new_note_then_the_clash(cx: &mut TestAppContext) {
    let (_dir, ws, [o, c, _], cx) = open("kept", cx);
    // Typed since the last save (the editor's own save hasn't run yet).
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.insert("SYNC TEST typed")));
    // Another device deletes the open note: gone on disk.
    let mut disk = crate::persistence::load().unwrap();
    disk.remove(o);
    crate::persistence::save_changes(&mut disk);
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(true, clash(c), vec![]), cx));
    cx.run_until_parked();
    let kept = notice(&ws, cx).unwrap_or_default();
    assert!(kept.contains("kept as a new note"), "first: {kept}");
    // A loss is said for 12 s.
    wait(Duration::from_secs(11), cx);
    assert_eq!(notice(&ws, cx), Some(kept), "for its whole time");
    wait(Duration::from_secs(2), cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some(CLASH_WORDS), "then the clash");
}

/// 3. Clicking the first notice (it opens its note) shows the next at once.
#[gpui::test]
fn clicking_a_notice_shows_the_next_at_once(cx: &mut TestAppContext) {
    let (_dir, ws, [_, c, t], cx) = open("click", cx);
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, clash(c), title(t)), cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let b = cx.debug_bounds("notice").expect("the notice is drawn");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    let words = crate::phone::title_losses(&title(t)).remove(0).msg;
    assert_eq!(notice(&ws, cx), Some(words), "no wait for the old timer");
}

/// 4. A notice waiting while the note is switched still shows.
#[gpui::test]
fn a_waiting_notice_survives_a_note_switch(cx: &mut TestAppContext) {
    let (_dir, ws, [_, c, t], cx) = open("switch", cx);
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, clash(c), title(t)), cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.open(t, window, cx));
    cx.run_until_parked();
    wait(CLASH_FOR + Duration::from_secs(1), cx);
    let words = crate::phone::title_losses(&title(t)).remove(0).msg;
    assert_eq!(notice(&ws, cx), Some(words));
}

/// 5. Seven queued behind one showing: five show, the last "and 3 more".
#[gpui::test]
fn at_most_five_wait_and_the_rest_are_counted(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("seven", cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.queue_notice(format!("SYNC TEST showing"), cx);
            for i in 1..=7 {
                ed.queue_notice(format!("SYNC TEST {i}"), cx);
            }
        })
    });
    cx.run_until_parked();
    let mut seen = vec![];
    for _ in 0..8 {
        wait(Duration::from_secs(7), cx);
        if let Some(n) = notice(&ws, cx) {
            seen.push(n);
        }
    }
    assert_eq!(seen, ["SYNC TEST 1", "SYNC TEST 2", "SYNC TEST 3", "SYNC TEST 4", "and 3 more changes from sync; see each note"]);
}

/// 6. A delete's Undo still takes the place at once (pin), and the round's
/// notice waits behind it.
#[gpui::test]
fn a_delete_s_undo_still_takes_the_place(cx: &mut TestAppContext) {
    let (_dir, ws, [_, c, _], cx) = open("undo", cx);
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, clash(c), vec![]), cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice_with_undo("Deleted \u{201C}SYNC TEST z\u{201D}.".into(), "uid-z".into(), cx)));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some("Deleted \u{201C}SYNC TEST z\u{201D}."));
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, clash(c), vec![]), cx));
    wait(crate::trash_ui::UNDO_FOR + Duration::from_secs(1), cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some(CLASH_WORDS), "the round's waits behind it");
}

/// 7. Seven lost titles in one round: counted, and its click lists all
/// seven dropped titles; it's never folded.
#[gpui::test]
fn seven_lost_titles_are_all_said(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("seven-titles", cx);
    let seven: Vec<_> = (1..=7).map(|i| (DocId(1000 + i), format!("SYNC TEST kept {i}"), format!("SYNC TEST dropped {i}"), "iPhone".to_string())).collect();
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, vec![], seven), cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(notice(&ws, cx).unwrap().starts_with("7 notes were renamed"));
    // The only place they're said: it doesn't time out.
    wait(Duration::from_secs(120), cx);
    assert!(notice(&ws, cx).unwrap().starts_with("7 notes were renamed"), "still there after two minutes");
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let b = cx.debug_bounds("notice").expect("the notice is drawn");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    let list = notice(&ws, cx).unwrap();
    assert!((1..=7).all(|i| list.contains(&format!("\u{201C}SYNC TEST dropped {i}\u{201D} was dropped"))), "{list}");
}

/// 8. A loss never folds: with the waiting list full of plain notices, a
/// lost title still waits on its own, ahead of them.
#[gpui::test]
fn a_loss_never_folds_and_waits_ahead(cx: &mut TestAppContext) {
    let (_dir, ws, [_, _, t], cx) = open("loss-ahead", cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.queue_notice("SYNC TEST showing".into(), cx);
            for i in 1..=7 {
                ed.queue_notice(format!("SYNC TEST {i}"), cx);
            }
        })
    });
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(false, vec![], title(t)), cx));
    let words = crate::phone::title_losses(&title(t)).remove(0).msg;
    let waiting = ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts());
    assert_eq!(waiting.first(), Some(&words), "the loss first: {waiting:?}");
    assert_eq!(waiting.iter().filter(|w| **w == words).count(), 1);
    assert_eq!(waiting.last().map(String::as_str), Some("and 3 more changes from sync; see each note"));
}

/// 9. "and n more" when clicked shows what it stands for.
#[gpui::test]
fn and_n_more_shows_what_it_stands_for(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("fold-click", cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.queue_notice("SYNC TEST showing".into(), cx);
            for i in 1..=7 {
                ed.queue_notice(format!("SYNC TEST {i}"), cx);
            }
        })
    });
    for _ in 0..5 {
        wait(Duration::from_secs(7), cx);
    }
    assert_eq!(notice(&ws, cx).as_deref(), Some("and 3 more changes from sync; see each note"));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let b = cx.debug_bounds("notice").expect("drawn");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some("SYNC TEST 5\nSYNC TEST 6\nSYNC TEST 7"));
}
