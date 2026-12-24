//! The phone's lock calls (swift-api-gaps.md §1), on temporary libraries.

use super::*;
use crate::ai_levels::{AiLevelChoice as C, AiLevelView, UNLOCK_FIRST};
use crate::blocks_tests::{engine, pair};
use learning_skills_store::ai_marks::{AiLevel, ai_level_in};

fn ai_changes(e: &Engine) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'ai_access'", [], |r| r.get(0))?)).unwrap()
}

/// A chat with a line, resuming a Claude session: what a lock cuts.
fn chat_with_session(e: &Engine) -> i64 {
    let uid = e.send_line(None, "what is in my notes?".into()).unwrap().uid;
    e.with(|s| {
        let id: i64 = s.conn.query_row("SELECT id FROM chats WHERE uid = ?", [&uid], |r| r.get(0))?;
        learning_skills_store::chat::set_chat_session_in(&s.conn, id, Some("session-1"))?;
        Ok(id)
    })
    .unwrap()
}

fn session(e: &Engine, chat: i64) -> Option<String> {
    e.with(|s| Ok(learning_skills_store::chat::chat_session_in(&s.conn, chat))).unwrap()
}

fn view(level: C, own_mark: bool, tree_locked: bool) -> AiLevelView {
    AiLevelView { level, own_mark, tree_locked }
}

#[test]
fn a_lock_reads_locked_and_the_ai_cant_read_the_note() {
    let e = engine("lv-lock");
    let n = e.create_note(None, "SYNC TEST lock".into()).unwrap();
    assert_eq!(e.ai_level(n.clone()).unwrap(), view(C::None, false, false));
    assert!(e.agent().read_note(n.clone()).is_ok());
    assert_eq!(e.set_ai_level(n.clone(), C::Locked).unwrap(), view(C::Locked, true, true));
    assert_eq!(e.ai_level(n.clone()).unwrap(), view(C::Locked, true, true));
    assert!(matches!(e.agent().read_note(n.clone()), Err(EngineError::NotFound)));
    assert_eq!(e.set_ai_level(n.clone(), C::None).unwrap(), view(C::None, true, false));
    assert!(e.agent().read_note(n).is_ok());
}

#[test]
fn locking_cuts_the_chats_and_hands_off_doesnt() {
    let e = engine("lv-cut");
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let b = e.create_note(None, "SYNC TEST b".into()).unwrap();
    let chat = chat_with_session(&e);
    e.set_ai_level(a.clone(), C::HandsOff).unwrap();
    assert_eq!(session(&e, chat).as_deref(), Some("session-1"), "hands off: the chat goes on");
    e.set_ai_level(b.clone(), C::Locked).unwrap();
    assert_eq!(session(&e, chat), None, "a lock: no chat resumes");
    // Locking one that was already unreadable cuts nothing new.
    e.with(|s| Ok(learning_skills_store::chat::set_chat_session_in(&s.conn, chat, Some("session-2"))?)).unwrap();
    e.set_ai_level(b, C::Locked).unwrap();
    assert_eq!(session(&e, chat).as_deref(), Some("session-2"));
}

#[test]
fn the_tree_lock_covers_every_note_under_it_and_unlocking_puts_back_what_was_there() {
    let e = engine("lv-tree");
    let p = e.create_note(None, "SYNC TEST p".into()).unwrap();
    let c = e.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    let g = e.create_note(Some(c.clone()), "SYNC TEST g".into()).unwrap();
    let other = e.create_note(None, "SYNC TEST other".into()).unwrap();
    e.set_ai_level(g.clone(), C::HandsOff).unwrap();
    let chat = chat_with_session(&e);
    assert_eq!(e.set_tree_locked(p.clone(), true).unwrap(), view(C::Locked, true, true));
    for u in [&p, &c, &g] {
        assert_eq!(e.ai_level(u.clone()).unwrap().level, C::Locked, "{u}");
        assert!(e.agent().read_note(u.clone()).is_err());
    }
    assert_eq!(e.ai_level(c.clone()).unwrap(), view(C::Locked, true, true), "a lock of its own");
    assert_eq!(e.ai_level(other.clone()).unwrap().level, C::None);
    assert_eq!(session(&e, chat), None, "cut");
    assert_eq!(e.set_tree_locked(p.clone(), false).unwrap(), view(C::None, true, false));
    for u in [&p, &c] {
        assert_eq!(e.ai_level(u.clone()).unwrap().level, C::None, "{u}: open, as before the lock");
    }
    assert_eq!(e.ai_level(g.clone()).unwrap(), view(C::HandsOff, true, false), "hands off again, as before the lock");
}

#[test]
fn hands_off_on_a_locked_note_is_refused_and_nothing_is_sent() {
    let e = engine("lv-refuse");
    let p = e.create_note(None, "SYNC TEST p".into()).unwrap();
    let c = e.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    e.set_ai_level(p.clone(), C::Locked).unwrap();
    let n = ai_changes(&e);
    for u in [&p, &c] {
        let err = e.set_ai_level(u.clone(), C::HandsOff).unwrap_err();
        assert!(matches!(&err, EngineError::NotEditable { reason } if reason == UNLOCK_FIRST), "{err:?}");
    }
    assert_eq!(ai_changes(&e), n, "nothing emitted");
    assert_eq!(e.ai_level(c.clone()).unwrap(), view(C::Locked, false, true), "locked from above");
}

#[test]
fn setting_what_a_note_already_is_sends_nothing() {
    let e = engine("lv-same");
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let n = ai_changes(&e);
    e.set_ai_level(a.clone(), C::None).unwrap();
    assert_eq!(ai_changes(&e), n, "open already");
    e.set_ai_level(a.clone(), C::Locked).unwrap();
    e.set_ai_level(a.clone(), C::Locked).unwrap();
    e.set_tree_locked(a.clone(), true).unwrap();
    assert_eq!(ai_changes(&e), n + 1);
}

/// A note made under a locked one has a lock of its own; opening it on
/// its own takes that away, but the lock above still holds it
/// (lock-holds-below.md, as on the Mac): it opens when the note above
/// does.
#[test]
fn a_note_locked_from_above_stays_locked_when_opened_on_its_own() {
    let e = engine("lv-open-inherited");
    let p = e.create_note(None, "SYNC TEST p".into()).unwrap();
    e.set_ai_level(p.clone(), C::Locked).unwrap();
    let c = e.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    let n = ai_changes(&e);
    assert_eq!(e.set_ai_level(c.clone(), C::None).unwrap(), view(C::Locked, true, true));
    assert_eq!(ai_changes(&e), n + 1, "its own lock taken away");
    assert!(e.agent().read_note(c.clone()).is_err());
    e.set_ai_level(p.clone(), C::None).unwrap();
    assert!(e.agent().read_note(c).is_ok(), "open with the note above");
}

/// A phone that never had a chat has no chat tables: a lock still works.
#[test]
fn a_lock_works_before_any_chat() {
    let e = engine("lv-no-chats");
    let n = e.create_note(None, "SYNC TEST n".into()).unwrap();
    assert_eq!(e.set_ai_level(n.clone(), C::Locked).unwrap().level, C::Locked);
    assert_eq!(e.set_tree_locked(n.clone(), false).unwrap().level, C::None);
}

#[test]
fn an_unknown_note_is_not_found() {
    let e = engine("lv-unknown");
    assert!(matches!(e.ai_level("nope".into()), Err(EngineError::NotFound)));
    assert!(matches!(e.set_ai_level("nope".into(), C::Locked), Err(EngineError::NotFound)));
    assert!(matches!(e.set_tree_locked("nope".into(), true), Err(EngineError::NotFound)));
}

/// Over the hub the Mac runs (the fake one takes no lock changes): a lock
/// set on the phone reaches the Mac through the existing op.
#[test]
fn a_lock_set_on_the_phone_reaches_the_mac() {
    let (phone, mac, _pt, uid) = pair();
    let hub = mac.t.hub.clone();
    let t = learning_skills_hub::LocalTransport { hub };
    phone.set_tree_locked(uid.clone(), true).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac.sync();
    assert_eq!(ai_level_in(&mac.conn, &uid).unwrap(), AiLevel::Locked);
    phone.set_ai_level(uid.clone(), C::None).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac.sync();
    assert_eq!(ai_level_in(&mac.conn, &uid).unwrap(), AiLevel::None);
}

#[test]
fn locked_notes_lists_every_note_that_reads_locked_in_tree_order() {
    let e = engine("lv-list");
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let p = e.create_note(None, "SYNC TEST p".into()).unwrap();
    let c = e.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    let g = e.create_note(Some(c.clone()), "SYNC TEST g".into()).unwrap();
    let h = e.create_note(Some(p.clone()), "SYNC TEST h".into()).unwrap();
    let z = e.create_note(None, "SYNC TEST z".into()).unwrap();
    assert!(e.locked_notes().unwrap().is_empty());
    e.set_ai_level(z.clone(), C::Locked).unwrap();
    e.set_ai_level(a.clone(), C::HandsOff).unwrap();
    e.set_ai_level(p.clone(), C::Locked).unwrap();
    // A note made under p with no mark of its own, the way an older
    // build's sync brings one: locked by reading.
    e.with(|s| Ok(s.conn.execute("DELETE FROM ai_marks WHERE note_uid = ?", [&g]).map(drop)?)).unwrap();
    e.set_ai_level(h.clone(), C::None).unwrap();
    assert_eq!(e.locked_notes().unwrap(), [p.clone(), c, g, h, z], "not the hands-off one; one opened under p is still held by it");
}

#[test]
fn locked_notes_fails_when_the_marks_cant_be_read() {
    let e = engine("lv-list-broken");
    e.create_note(None, "SYNC TEST n".into()).unwrap();
    e.with(|s| Ok(s.conn.execute_batch("DROP TABLE ai_marks")?)).unwrap();
    assert!(e.locked_notes().is_err(), "never an empty list");
}

/// Unlock-all on a note under a locked one, as the Mac's
/// `toggle_subtree_in` does: only a lock of its own is taken away, so a
/// note held by the lock above stays locked and nothing is written
/// (lock-holds-below.md); a lock of its own inside the tree is lifted.
#[test]
fn unlock_all_under_a_locked_note_opens_that_tree_only() {
    let e = engine("lv-unlock-under");
    let top = e.create_note(None, "SYNC TEST top".into()).unwrap();
    let p = e.create_note(Some(top.clone()), "SYNC TEST p".into()).unwrap();
    let c = e.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    let side = e.create_note(Some(top.clone()), "SYNC TEST side".into()).unwrap();
    e.set_ai_level(top.clone(), C::Locked).unwrap();
    e.set_ai_level(c.clone(), C::Locked).unwrap();
    let n = ai_changes(&e);
    assert_eq!(e.set_tree_locked(p.clone(), false).unwrap(), view(C::Locked, false, true), "held by top");
    assert_eq!(ai_changes(&e), n + 1, "only c's own lock is taken away");
    assert_eq!(e.ai_level(c.clone()).unwrap(), view(C::Locked, true, true), "still held by top");
    assert_eq!(e.ai_level(side).unwrap(), view(C::Locked, false, true), "still locked from above");
    e.set_ai_level(top.clone(), C::None).unwrap();
    assert!(e.agent().read_note(c).is_ok(), "open with top");
}

/// A header turned off on the phone reaches the Mac's store as off.
#[test]
fn a_header_turned_off_reaches_the_mac() {
    let (phone, mac, pt, _) = pair();
    let uid = phone.create_note(None, "SYNC TEST table".into()).unwrap();
    phone.set_markdown(uid.clone(), "| a | b |\n|---|---|\n| c | d |\n".into()).unwrap();
    let id = phone.note(uid.clone()).unwrap().blocks[0].id;
    phone.set_table_header(uid.clone(), id, false).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    let lib = read_library(&mac.conn).unwrap();
    let doc_id: i64 = mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [&uid], |r| r.get(0)).unwrap();
    match &lib.get(DocId(doc_id as u64)).unwrap().blocks[0].kind {
        BlockKind::Table(t) => assert!(!t.header),
        k => panic!("{k:?}"),
    }
}

// ---- Unlocking puts "AI Hands Off" back (unlock-restores-hands-off.md) ----

/// Hands Off, then Lock from AI, then Unlock for AI: Hands Off, and the
/// view the phone gets says so. Locked straight from open: open.
#[test]
fn a_single_unlock_puts_hands_off_back() {
    let e = engine("lv-restore-one");
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let b = e.create_note(None, "SYNC TEST b".into()).unwrap();
    e.set_ai_level(a.clone(), C::HandsOff).unwrap();
    e.set_ai_level(a.clone(), C::Locked).unwrap();
    assert_eq!(e.set_ai_level(a.clone(), C::None).unwrap(), view(C::HandsOff, true, false));
    e.set_ai_level(b.clone(), C::Locked).unwrap();
    assert_eq!(e.set_ai_level(b.clone(), C::None).unwrap(), view(C::None, true, false));
    // "Let AI Edit" on a Hands Off note still opens it.
    assert_eq!(e.set_ai_level(a.clone(), C::None).unwrap(), view(C::None, true, false));
}

/// Two lock cycles over a Hands Off: Hands Off after each. Hands Off,
/// then "Let AI Edit", then a lock: open after it, as just before.
#[test]
fn a_second_lock_cycle_and_a_let_ai_edit_before_the_lock() {
    let e = engine("lv-restore-cycles");
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let b = e.create_note(None, "SYNC TEST b".into()).unwrap();
    e.set_ai_level(a.clone(), C::HandsOff).unwrap();
    for round in 1..=2 {
        e.set_ai_level(a.clone(), C::Locked).unwrap();
        assert_eq!(e.set_ai_level(a.clone(), C::None).unwrap().level, C::HandsOff, "round {round}");
    }
    e.set_ai_level(b.clone(), C::HandsOff).unwrap();
    e.set_ai_level(b.clone(), C::None).unwrap();
    e.set_ai_level(b.clone(), C::Locked).unwrap();
    assert_eq!(e.set_ai_level(b.clone(), C::None).unwrap().level, C::None);
}

/// A child unlocked on its own while its branch was locked stays open
/// after unlock-all; one locked only by inheritance stays held until the
/// note above opens (lock-holds-below.md).
#[test]
fn a_child_opened_under_the_lock_and_an_inherited_one_come_back_open() {
    let e = engine("lv-restore-child");
    let p = e.create_note(None, "SYNC TEST p".into()).unwrap();
    let c = e.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    let d = e.create_note(Some(p.clone()), "SYNC TEST d".into()).unwrap();
    e.set_ai_level(c.clone(), C::HandsOff).unwrap();
    e.set_tree_locked(p.clone(), true).unwrap();
    let back = e.set_ai_level(c.clone(), C::None).unwrap();
    assert_eq!(back.level, C::Locked, "its own unlock puts Hands Off back, held by p's lock");
    assert!(back.own_mark);
    e.set_ai_level(c.clone(), C::None).unwrap();
    e.set_tree_locked(p.clone(), false).unwrap();
    assert_eq!(e.ai_level(c.clone()).unwrap().level, C::None, "opened by him while locked: open");
    // Only p locked: d reads locked from it and opens by hand.
    e.set_ai_level(p.clone(), C::Locked).unwrap();
    e.with(|s| Ok(s.conn.execute("DELETE FROM ai_marks WHERE note_uid = ?", [&d]).map(drop)?)).unwrap();
    assert_eq!(e.ai_level(d.clone()).unwrap(), view(C::Locked, false, true));
    assert_eq!(e.set_ai_level(d.clone(), C::None).unwrap().level, C::Locked, "held by p");
    e.set_ai_level(p.clone(), C::None).unwrap();
    assert_eq!(e.ai_level(d).unwrap().level, C::None, "open with p");
}

/// The Mac's sync over the hub it runs (the fake transport takes no lock
/// changes).
fn mac_sync(mac: &crate::blocks_tests::Mac, t: &learning_skills_hub::LocalTransport) {
    learning_skills_sync::sync_once(&mac.conn, t).unwrap();
}

/// Every mark, as stored.
fn marks_of(conn: &rusqlite::Connection) -> Vec<(String, String, Option<i64>, Option<String>)> {
    let mut st = conn.prepare("SELECT mark_uid, note_uid, level, covered_by FROM ai_marks ORDER BY mark_uid").unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

/// The Mac's level of `uid` (its marks, synced).
fn on_mac(mac: &crate::blocks_tests::Mac, uid: &str) -> AiLevel {
    ai_level_in(&mac.conn, uid).unwrap()
}

/// Hands Off set on the Mac, then the branch locked on the Mac, synced;
/// unlock-all on the phone: Hands Off again on both, after both sync.
/// Syncing again changes nothing.
#[test]
fn a_lock_from_one_device_unlocked_on_the_other_puts_hands_off_back_on_both() {
    let (phone, mac, _pt, p) = pair();
    let t = learning_skills_hub::LocalTransport { hub: mac.t.hub.clone() };
    let c = phone.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac_sync(&mac, &t);
    learning_skills_store::ai_marks::set_ai_level_in(&mac.conn, &c, AiLevel::HandsOff).unwrap();
    for u in [&p, &c] {
        learning_skills_store::ai_marks::set_ai_level_in(&mac.conn, u, AiLevel::Locked).unwrap();
    }
    mac_sync(&mac, &t);
    phone.sync_via(&t, true, 800).unwrap();
    assert_eq!(phone.ai_level(c.clone()).unwrap().level, C::Locked);
    phone.set_tree_locked(p.clone(), false).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac_sync(&mac, &t);
    assert_eq!((phone.ai_level(c.clone()).unwrap().level, on_mac(&mac, &c)), (C::HandsOff, AiLevel::HandsOff));
    assert_eq!((phone.ai_level(p.clone()).unwrap().level, on_mac(&mac, &p)), (C::None, AiLevel::None));
    // The same changes again, both ways, twice: nothing more.
    let n = ai_changes(&phone);
    let (on_phone, on_the_mac) = (phone.with(|s| Ok(marks_of(&s.conn))).unwrap(), marks_of(&mac.conn));
    assert_eq!(on_phone, on_the_mac, "the same marks on both");
    for _ in 0..2 {
        phone.sync_via(&t, true, 800).unwrap();
        mac_sync(&mac, &t);
    }
    assert_eq!((phone.ai_level(c.clone()).unwrap().level, on_mac(&mac, &c), ai_changes(&phone)), (C::HandsOff, AiLevel::HandsOff, n), "again: nothing more");
    assert_eq!((phone.with(|s| Ok(marks_of(&s.conn))).unwrap(), marks_of(&mac.conn)), (on_phone, on_the_mac.clone()), "marks unchanged");
    // Every mark's op applied to the Mac twice more, its covers as stored:
    // still the same.
    for _ in 0..2 {
        for (mark, note, level, _) in on_the_mac.iter().filter(|m| m.2.is_some()) {
            let covers: Vec<String> = on_the_mac.iter().filter(|m| m.3.as_deref() == Some(mark)).map(|m| m.0.clone()).collect();
            let level = [AiLevel::None, AiLevel::HandsOff, AiLevel::Locked][level.unwrap() as usize];
            learning_skills_store::ai_marks::apply_ai_access_in(&mac.conn, note, mark, level, &covers, "9").unwrap();
        }
    }
    let replayed = marks_of(&mac.conn);
    assert_eq!(replayed.iter().map(|m| (&m.0, &m.1, m.2, &m.3)).collect::<Vec<_>>(), on_the_mac.iter().map(|m| (&m.0, &m.1, m.2, &m.3)).collect::<Vec<_>>(), "applied twice: the same");
    assert_eq!(on_mac(&mac, &c), AiLevel::HandsOff);
}

/// Hands Off set on the Mac as the phone locks all, neither having seen
/// the other: after both sync, unlock-all on the phone gives Hands Off on
/// both.
#[test]
fn a_hands_off_made_as_the_other_device_locked_comes_back_on_both() {
    let (phone, mac, _pt, p) = pair();
    let t = learning_skills_hub::LocalTransport { hub: mac.t.hub.clone() };
    let c = phone.create_note(Some(p.clone()), "SYNC TEST c".into()).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac_sync(&mac, &t);
    learning_skills_store::ai_marks::set_ai_level_in(&mac.conn, &c, AiLevel::HandsOff).unwrap();
    phone.set_tree_locked(p.clone(), true).unwrap();
    mac_sync(&mac, &t);
    phone.sync_via(&t, true, 800).unwrap();
    mac_sync(&mac, &t);
    assert_eq!((phone.ai_level(c.clone()).unwrap().level, on_mac(&mac, &c)), (C::Locked, AiLevel::Locked), "the lock wins while it's on");
    phone.set_tree_locked(p.clone(), false).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac_sync(&mac, &t);
    assert_eq!((phone.ai_level(c.clone()).unwrap().level, on_mac(&mac, &c)), (C::HandsOff, AiLevel::HandsOff));
}
