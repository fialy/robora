//! Undo right after a delete (trash.md §7 C), behind its switch (off until
//! the owner says yes). Made-up libraries in the test folder only.

use super::Workspace;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, DocId};
use std::collections::HashMap;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1100.), px(800.)));
    cx.run_until_parked();
    (ws, cx)
}

/// Only these notes: First; A › B › C, A › D; Z. By their titles.
fn notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> HashMap<&'static str, DocId> {
    let made = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            let old = sh.library.roots().to_vec();
            let mut n = HashMap::new();
            for (title, under) in [("First", None), ("A", None), ("B", Some("A")), ("C", Some("B")), ("D", Some("A")), ("Z", None)] {
                let parent = under.map(|p| n[p]);
                let id = sh.library.create_note(title, parent).unwrap();
                let mut b = Block::new(BlockId(500), BlockKind::Text);
                b.text = learning_skills_core::RichText::plain(format!("words of {title}"));
                sh.library.get_mut(id).unwrap().blocks = vec![b];
                n.insert(title, id);
            }
            old.into_iter().for_each(|id| sh.library.remove(id));
            crate::persistence::save_changes(&mut sh.library);
            cx.notify();
            n
        })
    });
    cx.run_until_parked();
    made
}

fn delete(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) {
    ws.update_in(cx, |ws, window, cx| ws.delete_doc(id, window, cx));
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
}

fn uid(id: DocId) -> String {
    let conn = crate::persistence::open().unwrap();
    conn.query_row("SELECT uid FROM cards WHERE id = ?1", [id.0 as i64], |r| r.get(0)).unwrap()
}

/// The note with this uid as it's saved: (title, parent's uid, slug).
fn saved(uid: &str) -> Option<(String, Option<String>, String)> {
    let conn = crate::persistence::open().unwrap();
    conn.query_row(
        "SELECT c.title, p.uid, c.slug FROM cards c LEFT JOIN cards p ON p.id = c.parent WHERE c.uid = ?1",
        [uid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .ok()
}

fn pending(uid: &str, kind: &str) -> i64 {
    let conn = crate::persistence::open().unwrap();
    conn.query_row("SELECT count(*) FROM pending_changes WHERE uid = ?1 AND kind = ?2", [uid, kind], |r| r.get(0)).unwrap()
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Option<String>, Option<String>) {
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        (ed.notice.clone(), ed.notice_undo.clone())
    })
}

fn titles(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut out = Vec::new();
        fn walk(lib: &learning_skills_core::Library, id: DocId, depth: usize, out: &mut Vec<String>) {
            out.push(format!("{}{}", "  ".repeat(depth), lib.get(id).unwrap().title.text));
            for &c in lib.children(id) {
                walk(lib, c, depth + 1, out);
            }
        }
        for &r in lib.roots() {
            walk(lib, r, 0, &mut out);
        }
        out
    })
}

#[gpui::test]
fn with_the_switch_off_a_delete_offers_no_undo(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-off");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    assert!(!crate::trash_ui::on(), "off unless switched on");
    delete(&ws, cx, n["A"]);
    assert_eq!(notice(&ws, cx).1, None, "no Undo");
    assert!(cx.debug_bounds("notice-undo").is_none());
}

#[gpui::test]
fn undo_brings_back_the_note_and_those_under_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-on");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let before = titles(&ws, cx);
    let uids: HashMap<&str, String> = ["A", "B", "C", "D"].into_iter().map(|t| (t, uid(n[t]))).collect();
    let slugs: HashMap<&str, String> = uids.iter().map(|(t, u)| (*t, saved(u).unwrap().2)).collect();
    // Its making is still waiting to sync here (no hub in a test).
    let made: HashMap<&str, i64> = uids.iter().map(|(t, u)| (*t, pending(u, "created"))).collect();
    delete(&ws, cx, n["A"]);
    assert!(saved(&uids["A"]).is_none() && saved(&uids["C"]).is_none(), "gone");
    let (msg, undo) = notice(&ws, cx);
    assert_eq!(msg.as_deref(), Some("Deleted \u{201C}A\u{201D} and the 3 notes under it."));
    assert_eq!(undo.as_deref(), Some(uids["A"].as_str()));

    let b = cx.debug_bounds("notice-undo").expect("Undo is drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();

    assert_eq!(titles(&ws, cx), before, "the same notes in the same places");
    for t in ["A", "B", "C", "D"] {
        let (title, _, slug) = saved(&uids[t]).unwrap_or_else(|| panic!("{t} is back, with its uid"));
        assert_eq!((title.as_str(), &slug), (t, &slugs[t]), "its title and slug");
        assert_eq!(pending(&uids[t], "created"), made[t] + 1, "{t}'s restore goes to sync");
        assert_eq!(pending(&uids[t], "deleted"), 0, "{t}'s delete, never sent, doesn't go");
    }
    assert_eq!(saved(&uids["C"]).unwrap().1.as_deref(), Some(uids["B"].as_str()), "C still under B");
    let shown = ws.read_with(cx, |ws, cx| ws.current.and_then(|id| ws.lib(cx).get(id)).map(|d| d.title.text.clone()));
    assert_eq!(shown.as_deref(), Some("A"), "the note brought back is open");
    let words = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let c = lib.roots().iter().flat_map(|&r| std::iter::once(r).chain(crate::subtree::flat_descendants(lib, &Default::default(), r).into_iter().map(|x| x.0))).find(|&id| lib.get(id).unwrap().title.text == "C").unwrap();
        let b = &lib.get(c).unwrap().blocks[0];
        (b.id, b.text.text.clone())
    });
    assert_eq!(words, (BlockId(500), "words of C".to_string()), "its words, with their block id");
    assert_eq!(notice(&ws, cx).1, None, "Undo is spent");
}

use crate::phone_harness_tests::{mac_id, mac_round, pair_phone, stop_hub};

fn click_undo(cx: &mut VisualTestContext) {
    let b = cx.debug_bounds("notice-undo").expect("Undo is drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// The phone's notes: (uid, parent's uid) by title.
fn phone_tree(phone: &crate::phone_harness_tests::Phone) -> HashMap<String, (String, Option<String>)> {
    phone.engine.tree().unwrap().into_iter().map(|r| (r.title, (r.uid, r.parent_uid))).collect()
}

/// A › B › C made on the phone, on the Mac after a round. Their uids.
fn three_from_phone(
    phone: &crate::phone_harness_tests::Phone,
    ws: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> (String, String, String) {
    let a = phone.engine.create_note(None, "SYNC TEST A".into()).unwrap();
    let b = phone.engine.create_note(Some(a.clone()), "SYNC TEST B".into()).unwrap();
    let c = phone.engine.create_note(Some(b.clone()), "SYNC TEST C".into()).unwrap();
    phone.engine.set_markdown(c.clone(), "words of C".into()).unwrap();
    phone.sync();
    mac_round(ws, cx);
    (a, b, c)
}

/// The delete already went out (the phone pulled it) when Undo is
/// clicked: the restore brings the notes back on the phone too, with their
/// uids, places, block ids and words.
#[gpui::test]
fn undo_after_the_phone_pulled_the_delete_brings_it_back_there(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("trash-undo-phone");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (a, b, c) = three_from_phone(&phone, &ws, cx);
    let c_block = phone.engine.note(c.clone()).unwrap().blocks[0].id;

    delete(&ws, cx, mac_id(&a));
    mac_round(&ws, cx);
    phone.sync();
    let tree = phone_tree(&phone);
    assert!(!tree.contains_key("SYNC TEST A") && !tree.contains_key("SYNC TEST C"), "the phone pulled the delete");

    click_undo(cx);
    mac_round(&ws, cx);
    phone.sync();
    let tree = phone_tree(&phone);
    assert_eq!(tree.get("SYNC TEST A"), Some(&(a.clone(), None)), "A is back on the phone, with its uid");
    assert_eq!(tree.get("SYNC TEST B"), Some(&(b.clone(), Some(a.clone()))), "B under A");
    assert_eq!(tree.get("SYNC TEST C"), Some(&(c.clone(), Some(b.clone()))), "C under B");
    let note = phone.engine.note(c.clone()).unwrap();
    assert_eq!(note.blocks[0].id, c_block, "C's block id kept");
    assert_eq!(phone.engine.markdown(c).unwrap().trim(), "words of C");
    stop_hub(&ws, cx);
}

/// The phone edited C before it pulled the Mac's delete: the edit isn't
/// lost, after the delete, the Undo and the rounds, on either device.
#[gpui::test]
fn an_edit_made_on_the_phone_before_the_delete_reached_it_is_kept(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("trash-undo-phone-edit");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (a, _b, c) = three_from_phone(&phone, &ws, cx);

    delete(&ws, cx, mac_id(&a));
    mac_round(&ws, cx);
    // Offline on the phone, before it hears of the delete.
    phone.engine.set_markdown(c.clone(), "words of C, edited on the phone".into()).unwrap();
    phone.sync();
    mac_round(&ws, cx);
    if cx.debug_bounds("notice-undo").is_some() {
        click_undo(cx);
    } else {
        // The round's own notice replaced the Undo's: the same restore.
        ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&a, window, cx));
        cx.run_until_parked();
    }
    mac_round(&ws, cx);
    phone.sync();
    mac_round(&ws, cx);

    let on_phone = phone.engine.markdown(c.clone()).unwrap();
    assert!(on_phone.contains("edited on the phone"), "the phone keeps its edit: {on_phone:?}");
    let on_mac = ws.read_with(cx, |ws, cx| {
        let conn = crate::persistence::open().unwrap();
        let id: Option<i64> = conn.query_row("SELECT id FROM cards WHERE uid = ?1", [&c], |r| r.get(0)).ok();
        id.and_then(|id| ws.lib(cx).get(DocId(id as u64)).map(|d| d.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n")))
    });
    assert!(on_mac.as_deref().is_some_and(|t| t.contains("edited on the phone")), "the Mac has it too: {on_mac:?}");
    assert!(phone_tree(&phone).contains_key("SYNC TEST A"), "A is back");
    stop_hub(&ws, cx);
}

/// Undo while the delete's push is in flight: the hub has taken it, but
/// the Mac hasn't marked it sent yet (staged by putting the deletes back,
/// unsent, after the round). The restore drops it as unsent; the hub's copy still
/// reaches the phone, and the restore's changes after it bring the notes
/// back there.
#[gpui::test]
fn undo_while_the_delete_is_in_flight_still_brings_it_back_on_the_phone(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("trash-undo-in-flight");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (a, b, c) = three_from_phone(&phone, &ws, cx);

    delete(&ws, cx, mac_id(&a));
    // The deletes as they wait before the round, kept aside.
    let conn = crate::persistence::open().unwrap();
    conn.execute_batch("CREATE TABLE test_in_flight AS SELECT * FROM pending_changes WHERE kind = 'deleted' AND pushed = 0").unwrap();
    mac_round(&ws, cx);
    assert_eq!(pending(&a, "deleted"), 0, "the hub took it, and it left the queue");
    // Staged: the hub has them, and here they're still on their way.
    let back = conn.execute("INSERT INTO pending_changes SELECT * FROM test_in_flight", []).unwrap();
    assert_eq!(back, 3, "the three deletes, as unsent");

    click_undo(cx);
    assert_eq!(pending(&a, "deleted"), 0, "dropped as unsent");
    mac_round(&ws, cx);
    phone.sync();
    let tree = phone_tree(&phone);
    assert_eq!(tree.get("SYNC TEST A"), Some(&(a.clone(), None)), "A back on the phone");
    assert_eq!(tree.get("SYNC TEST C"), Some(&(c.clone(), Some(b.clone()))), "C under B");
    assert_eq!(phone.engine.markdown(c).unwrap().trim(), "words of C");
    stop_hub(&ws, cx);
}

/// The owner's two-button form (2026-12-23) with Undo: the question is
/// Cancel, then Delete. Return presses the first (Cancel); Escape answers
/// the one called Cancel, or closes it; neither deletes nor offers Undo.
/// Delete deletes and offers Undo.
#[gpui::test]
fn the_two_button_question_cancels_on_return_and_escape_and_delete_offers_undo(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-two-buttons");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let labels: Vec<String> = super::delete_buttons().iter().map(|b| b.label().to_string()).collect();
    assert_eq!(labels, ["Cancel", "Delete"]);
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let a = uid(n["A"]);
    // Return: the first button. Escape: the one called Cancel, or closed.
    for answer in [Some(0), labels.iter().position(|l| l == "Cancel"), None] {
        ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(n["A"], answer, window, cx));
        cx.run_until_parked();
        assert!(saved(&a).is_some(), "{answer:?} keeps it");
        assert_eq!(notice(&ws, cx).1, None, "{answer:?} offers no Undo");
    }
    // The question itself, answered Cancel by its label.
    ws.update_in(cx, |ws, window, cx| ws.delete_doc(n["A"], window, cx));
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(saved(&a).is_some());
    delete(&ws, cx, n["A"]);
    assert!(saved(&a).is_none(), "Delete deletes");
    assert_eq!(notice(&ws, cx).1.as_deref(), Some(a.as_str()), "and offers Undo");
}

/// A notice that comes while a delete's Undo still has time (a sync
/// round's, with a phone paired) waits behind it: Undo stays for its whole
/// time, and the other notice shows after, with what it opens.
#[gpui::test]
fn a_notice_that_comes_during_the_undo_waits_behind_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-waits");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let a = uid(n["A"]);
    delete(&ws, cx, n["A"]);
    let deleted = notice(&ws, cx);
    assert_eq!(deleted.1.as_deref(), Some(a.as_str()));
    let z = n["Z"];
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice_opening("Synced with your iPhone.".into(), z, BlockId(500), cx)));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), deleted, "Undo is still there");
    assert!(cx.debug_bounds("notice-undo").is_some());
    cx.executor().advance_clock(crate::trash_ui::UNDO_FOR + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), (Some("Synced with your iPhone.".into()), None), "then the other one");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_open), Some((z, BlockId(500))), "with what it opens");
    // A later delete's Undo isn't held back: it takes the place at once.
    let zu = uid(z);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice("Saved.".into(), cx)));
    delete(&ws, cx, z);
    assert_eq!(notice(&ws, cx).1, Some(zu));
}

/// Two notices during the Undo, an error with its details, then a plain
/// one: both shown after it, in order, the error with its details. None is
/// dropped.
#[gpui::test]
fn notices_waiting_behind_the_undo_all_show_in_order(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-queue");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    delete(&ws, cx, n["A"]);
    let deleted = notice(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.show_notice_with_details("Couldn\u{2019}t sync with your iPhone.".into(), "SYNC TEST details".into(), cx);
            ed.show_notice("Synced with your iPhone.".into(), cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), deleted, "Undo first");
    let details = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_details.clone());
    cx.executor().advance_clock(crate::trash_ui::UNDO_FOR + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).0.as_deref(), Some("Couldn\u{2019}t sync with your iPhone."), "the error, kept");
    assert_eq!(details(&ws, cx).as_deref(), Some("SYNC TEST details"));
    cx.executor().advance_clock(std::time::Duration::from_secs(13));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), (Some("Synced with your iPhone.".into()), None), "then the plain one");
}

/// The same plain notice three times during the Undo (a round every few
/// seconds) shows once after it, not three times in a row.
#[gpui::test]
fn the_same_plain_notice_waits_once(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-same");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    delete(&ws, cx, n["A"]);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            for _ in 0..3 {
                ed.show_notice("Synced with your iPhone.".into(), cx);
            }
        })
    });
    cx.executor().advance_clock(crate::trash_ui::UNDO_FOR + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).0.as_deref(), Some("Synced with your iPhone."));
    cx.executor().advance_clock(std::time::Duration::from_secs(7));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).0, None, "once");
}

/// Undo clicked with an error waiting: the note comes back, then the
/// error shows with its details; nothing the restore does hides it.
#[gpui::test]
fn after_undo_the_waiting_error_shows(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-click-queue");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let a = uid(n["A"]);
    delete(&ws, cx, n["A"]);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice_with_details("Couldn\u{2019}t sync with your iPhone.".into(), "SYNC TEST details".into(), cx)));
    cx.run_until_parked();
    let b = cx.debug_bounds("notice-undo").expect("Undo drawn");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(saved(&a).is_some(), "restored");
    assert_eq!(notice(&ws, cx).0.as_deref(), Some("Couldn\u{2019}t sync with your iPhone."), "the error, after the restore");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_details.clone()).as_deref(), Some("SYNC TEST details"));
}

/// Restored another way (Deleted Notes) while its Undo still shows: the
/// delete's Undo notice goes, so a late press can't say "It couldn't be
/// restored". Nothing else is said for it.
#[gpui::test]
fn restoring_a_deleted_note_takes_its_undo_notice_away(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-restored");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let u = uid(n["Z"]);
    delete(&ws, cx, n["Z"]);
    assert_eq!(notice(&ws, cx).1.as_deref(), Some(u.as_str()), "the delete's Undo shows");
    ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&u, window, cx));
    cx.run_until_parked();
    let (words, undo) = notice(&ws, cx);
    assert_eq!(undo, None, "its Undo is gone");
    assert!(!words.as_deref().unwrap_or_default().starts_with("Deleted"), "the delete's words are gone: {words:?}");
    let waiting = ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts());
    assert!(!words.iter().chain(waiting.iter()).any(|w| w.contains("couldn\u{2019}t be restored")), "{words:?} {waiting:?}");
    assert!(saved(&u).is_some(), "it's back");
}

/// A delete's Undo clicked while a save is failing: the restore is
/// refused and said (restoring reloads the library, which would drop the
/// words not saved yet). Once saves work, an Undo clicked says nothing more.
#[gpui::test]
fn undo_clicked_over_a_failed_save_brings_its_notice_back(cx: &mut TestAppContext) {
    use crate::persistence::{TestFail, fail_saves_for_test};
    use gpui::Focusable as _;
    let _dir = crate::persistence::held_test_dir("trash-undo-failed-save");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    fail_saves_for_test(None);
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let failed = crate::save_health::DISK_FULL_WORDS;
    let (a, z) = (uid(n["A"]), uid(n["Z"]));
    // The delete is saved; then saves start failing, and its Undo shows
    // over their notice (as `show_notice_with_undo` puts it there).
    delete(&ws, cx, n["A"]);
    let deleted = notice(&ws, cx).0.expect("the delete is said");
    assert!(saved(&a).is_none(), "A is deleted");
    ws.update_in(cx, |ws, window, cx| ws.open(n["First"], window, cx));
    cx.run_until_parked();
    fail_saves_for_test(Some(TestFail::Save("database or disk is full".into())));
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.editor.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_input("SYNC TEST typed");
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).0.as_deref(), Some(failed), "the failed save is said");
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice_with_undo(deleted.clone(), a.clone(), cx)));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), (Some(deleted), Some(a.clone())), "the delete's Undo shows over it");
    click_undo(cx);
    assert!(saved(&a).is_none(), "A is not restored while the typed words can't be saved");
    assert_eq!(notice(&ws, cx), (Some(super::RESTORE_WAITS_FOR_SAVE.to_string()), None), "the refusal is said, with no Undo");
    // Saves work again: said, and an Undo clicked then leaves nothing.
    fail_saves_for_test(None);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| crate::persistence::save_changes(&mut sh.library));
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).0.as_deref(), Some(crate::save_health::SAVED), "saved, and said");
    delete(&ws, cx, n["Z"]);
    assert_eq!(notice(&ws, cx).1.as_deref(), Some(z.as_str()));
    click_undo(cx);
    assert!(saved(&z).is_some(), "Z is back");
    assert_eq!(notice(&ws, cx).0, None, "nothing to say once it is saved");
}

// Deletes and their Undo while saving fails (`fail_saves_for_test`: every
// save fails and nothing is written; the trash's own writes still work).

const FULL: &str = "database or disk is full";

/// Saves fail from here until this is dropped (also if the test fails).
struct SavesFail;

fn saves_fail() -> SavesFail {
    crate::persistence::fail_saves_for_test(Some(crate::persistence::TestFail::Save(FULL.into())));
    SavesFail
}

impl Drop for SavesFail {
    fn drop(&mut self) {
        crate::persistence::fail_saves_for_test(None);
    }
}

/// The note's words in the database, on a fresh read.
fn stored_words(id: DocId) -> String {
    let conn = learning_skills_store::open_at(&crate::persistence::db_path()).unwrap();
    let mut q = conn.prepare("SELECT text FROM blocks WHERE doc_id = ?1 ORDER BY position").unwrap();
    q.query_map([id.0 as i64], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect::<Vec<_>>().join("\n")
}

/// The note's words in memory: the library's.
fn words_in_memory(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).map(|d| d.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n")))
}

/// The open note's words in its editor.
fn words_in_editor(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n"))
}

/// `words` typed at the start of the open note, nothing drawn or saved yet.
fn type_at_start(ws: &Entity<Workspace>, cx: &mut VisualTestContext, words: &str) {
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::Sel::caret(learning_skills_core::Pos { block, offset: 0 }));
            ed.core.insert(words);
            cx.notify();
        })
    });
}

/// Undo clicked; or, if the failed save's notice has taken its place,
/// the same restore as Deleted Notes' "Restore" makes.
fn undo_or_restore(ws: &Entity<Workspace>, cx: &mut VisualTestContext, uid: &str) {
    if cx.debug_bounds("notice-undo").is_some() {
        click_undo(cx);
    } else {
        ws.update_in(cx, |ws, window, cx| ws.restore_deleted(uid, window, cx));
        cx.run_until_parked();
    }
}

/// Every notice, the one showing first.
fn all_notices(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        ed.notice.clone().into_iter().chain(ed.waiting_texts()).collect()
    })
}

/// (b) A is deleted (saved, Undo showing); saving starts to fail; words
/// are typed in the open note; Undo is clicked. The restore is refused in
/// plain words, and the typed words stay: in the editor, in memory, and
/// in the database once saving works again. Then the restore works.
#[gpui::test]
fn undo_while_saving_fails_keeps_the_words_typed_since(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-undo-unsaved-words");
    crate::persistence::fail_saves_for_test(None);
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let first = n["First"];
    ws.update_in(cx, |ws, window, cx| ws.open(first, window, cx));
    cx.run_until_parked();
    let a = uid(n["A"]);
    delete(&ws, cx, n["A"]);
    assert!(saved(&a).is_none(), "A's delete is saved");
    assert_eq!(notice(&ws, cx).1.as_deref(), Some(a.as_str()), "its Undo shows");

    let failing = saves_fail();
    type_at_start(&ws, cx, "SYNC TEST typed");
    cx.run_until_parked();
    assert_eq!(stored_words(first), "words of First", "the typed words couldn't be saved");
    undo_or_restore(&ws, cx, &a);

    assert_eq!(words_in_memory(&ws, cx, first).as_deref(), Some("SYNC TEST typedwords of First"), "the typed words are still in memory");
    assert_eq!(words_in_editor(&ws, cx), "SYNC TEST typedwords of First", "and in the open note");
    assert_eq!(stored_words(first), "words of First", "not saved yet");
    assert!(saved(&a).is_none(), "A isn't restored while that can't be saved");
    assert!(crate::trash_ui::rows().iter().any(|r| r.uid == a), "it stays in Deleted Notes");
    let said = all_notices(&ws, cx);
    assert_eq!(said.first().map(String::as_str), Some(super::RESTORE_WAITS_FOR_SAVE), "said at once: {said:?}");

    // Saving works again: the retry writes the typed words.
    drop(failing);
    cx.executor().advance_clock(crate::save_health::RETRY + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(stored_words(first), "SYNC TEST typedwords of First", "saved once saving works");
    // And now the restore works, the words untouched.
    ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&a, window, cx));
    cx.run_until_parked();
    assert!(saved(&a).is_some(), "A is back");
    assert_eq!(words_in_memory(&ws, cx, first).as_deref(), Some("SYNC TEST typedwords of First"));
    assert_eq!(stored_words(first), "SYNC TEST typedwords of First");
}
