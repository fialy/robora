//! A title from another device that clashed with ours
//! (title-dropped-notice.md, the Mac): the round's notice in neutral
//! words, the open note's typed title kept and said (test 5), and a locked
//! note named as the sidebar names it (test 6).

use crate::app::Workspace;
use crate::phone::{Round, renamed_both, title_losses};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{DocId, RichText};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn clash(id: u64, kept: &str, dropped: &str) -> (DocId, String, String, String) {
    (DocId(id), kept.into(), dropped.into(), "iPhone".into())
}

fn round(titles: Vec<(DocId, String, String, String)>) -> Round {
    Round { changed: false, study: false, conflicts: vec![], from: vec![], titles, merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false }
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text())
}

#[test]
fn up_to_three_notes_each_say_their_titles() {
    assert_eq!(title_losses(&[]), vec![]);
    let one = "Renamed here and on iPhone: \u{201C}Trees\u{201D} was kept, \u{201C}Plants\u{201D} was dropped.";
    let only = |t: &[(DocId, String, String, String)]| title_losses(t).into_iter().map(|l| (l.doc, l.msg, l.list.len())).collect::<Vec<_>>();
    assert_eq!(only(&[clash(4, "Trees", "Plants")]), vec![(DocId(4), one.into(), 0)]);
    // One note twice in a round: its last clash, whose kept is its title now.
    assert_eq!(only(&[clash(4, "Shrubs", "Trees"), clash(4, "Trees", "Plants")]), vec![(DocId(4), one.into(), 0)]);
    let three = only(&[clash(7, "A", "B"), clash(4, "C", "D"), clash(7, "E", "A"), clash(9, "F", "G")]);
    assert_eq!(three.iter().map(|t| t.0).collect::<Vec<_>>(), [DocId(7), DocId(4), DocId(9)], "one each, in order");
    assert!(three[0].1.contains("\u{201C}E\u{201D} was kept, \u{201C}A\u{201D} was dropped"));
}

#[test]
fn four_or_more_are_counted_with_every_dropped_title_listed() {
    let seven: Vec<_> = (1..=7).map(|i| clash(i, &format!("Kept {i}"), &format!("Dropped {i}"))).collect();
    let losses = title_losses(&seven);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].doc, DocId(1));
    assert_eq!(losses[0].msg, "7 notes were renamed here and on another device. The later titles were kept. Show what was dropped");
    assert_eq!(losses[0].list.len(), 7);
    assert!((1..=7).all(|i| losses[0].list.iter().any(|l| l.contains(&format!("\u{201C}Dropped {i}\u{201D} was dropped")))));
}

#[gpui::test]
fn a_round_s_clash_is_said_also_for_a_locked_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("title-dropped-locked");
    let (ws, cx) = open(cx);
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let id = s.library.create_note("SYNC TEST trees", None).unwrap();
            crate::persistence::save_changes(&mut s.library);
            id
        })
    });
    // Locked from AI: the sidebar still shows its title, so the notice does.
    let conn = crate::persistence::open().unwrap();
    crate::ai_lock_ui::set_in(&conn, &[id], true).unwrap();
    ws.update(cx, |ws, cx| ws.after_phone_sync(round(vec![(id, "SYNC TEST trees".into(), "SYNC TEST plants".into(), "iPhone".into())]), cx));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), Some(renamed_both("SYNC TEST trees", "SYNC TEST plants", "iPhone")));
    // The next round's lost title waits for the notice showing, then
    // goes ahead of that round's paragraph edited on both (a loss first,
    // notices-wait-their-turn.md); the paragraph is said after it.
    let both = Round { conflicts: vec![(id, "SYNC TEST trees".into(), learning_skills_core::BlockId(1), "iPhone".into())], ..round(vec![(id, "a".into(), "b".into(), "iPhone".into())]) };
    ws.update(cx, |ws, cx| ws.after_phone_sync(both, cx));
    cx.executor().advance_clock(std::time::Duration::from_secs(13));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), Some(renamed_both("a", "b", "iPhone")), "the lost title first");
    cx.executor().advance_clock(std::time::Duration::from_secs(13));
    cx.run_until_parked();
    assert!(notice(&ws, cx).unwrap().contains("a paragraph was also edited"), "then the paragraph");
}

/// Test 5: the open note's title typed here, not saved, and a different
/// one came in: the typed one stays, on screen and on disk, with the notice.
#[gpui::test]
fn the_open_note_s_typed_title_stays_and_is_said(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("title-dropped-typed");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.expect("a note is shown"));
    let before = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().title.text.clone());
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            ed.core.doc.title = RichText::plain("SYNC TEST typed here");
            ed.core.touch();
        })
    });
    // The round brought another title for it (from the iPhone).
    let mut disk = crate::persistence::load().unwrap();
    disk.set_title(id, "SYNC TEST from the iPhone");
    crate::persistence::save_changes(&mut disk);
    let r = Round { changed: true, from: vec![(id, "iPhone".into())], ..round(vec![]) };
    ws.update(cx, |ws, cx| ws.after_phone_sync(r, cx));
    cx.run_until_parked();
    let shown = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.title.text.clone());
    assert_eq!(shown, "SYNC TEST typed here", "the typed title stays");
    assert_ne!(before, shown);
    let saved = crate::persistence::load().unwrap().get(id).unwrap().title.text.clone();
    assert_eq!(saved, "SYNC TEST typed here", "and is saved, to go out");
    assert_eq!(notice(&ws, cx), Some(renamed_both("SYNC TEST typed here", "SYNC TEST from the iPhone", "iPhone")));
    // Typed and the same title came in: nothing to say.
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            ed.notice = None;
            ed.core.doc.title = RichText::plain("SYNC TEST same");
            ed.core.touch();
        })
    });
    let mut disk = crate::persistence::load().unwrap();
    disk.set_title(id, "SYNC TEST same");
    crate::persistence::save_changes(&mut disk);
    let r = Round { changed: true, from: vec![(id, "iPhone".into())], ..round(vec![]) };
    ws.update(cx, |ws, cx| ws.after_phone_sync(r, cx));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), None);
}
