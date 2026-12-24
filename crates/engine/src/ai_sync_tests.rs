//! AI locks travelling between devices through the hub (0a,
//! `docs/design/ai-locks-sync.md`), on made-up data: what the unlock rule
//! (`unlock-restores-hands-off.md`) rests on, since it puts back the
//! Hands Off a lock covered from the covers that synced.

use super::*;
use crate::blocks_tests::{Mac, pair};
use learning_skills_store::ai_marks::{self, AiLevel};

/// Every mark, as (mark, note, level, covered by), sorted.
fn marks(conn: &rusqlite::Connection) -> Vec<(String, String, Option<i64>, Option<String>)> {
    conn.prepare("SELECT mark_uid, note_uid, level, covered_by FROM ai_marks ORDER BY mark_uid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn phone_marks(phone: &Engine) -> Vec<(String, String, Option<i64>, Option<String>)> {
    phone.with(|s| Ok(marks(&s.conn))).unwrap()
}

fn set(phone: &Engine, uid: &str, level: AiLevel) {
    phone.with(|s| Ok(ai_marks::set_ai_level_in(&s.conn, uid, level).map(|_| ())?)).unwrap();
}

fn level_on_phone(phone: &Engine, uid: &str) -> AiLevel {
    phone.with(|s| Ok(ai_marks::ai_level_in(&s.conn, uid)?)).unwrap()
}

fn both_sync(phone: &Engine, mac: &Mac, pt: &learning_skills_hub::testing::FakeTransport) {
    phone.sync_via(pt, true, 800).unwrap();
    mac.sync();
    phone.sync_via(pt, true, 800).unwrap();
}

#[test]
fn a_lock_set_on_one_device_holds_on_the_other() {
    let (phone, mac, pt, uid) = pair();
    set(&phone, &uid, AiLevel::Locked);
    both_sync(&phone, &mac, &pt);
    assert_eq!(ai_marks::ai_level_in(&mac.conn, &uid).unwrap(), AiLevel::Locked, "the phone's lock holds on the Mac");

    // And the other way: the Mac makes another note Hands Off.
    let other = phone.create_note(None, "SYNC TEST other".into()).unwrap();
    both_sync(&phone, &mac, &pt);
    ai_marks::set_ai_level_in(&mac.conn, &other, AiLevel::HandsOff).unwrap();
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(level_on_phone(&phone, &other), AiLevel::HandsOff, "the Mac's Hands Off holds on the phone");
    assert_eq!(marks(&mac.conn), phone_marks(&phone), "both hold the same marks");
}

/// A lock-all over a note that was Hands Off covers that mark; the cover
/// arrives on the other device with the Hands Off mark itself intact, so
/// an unlock there can put it back.
#[test]
fn a_lock_alls_covered_hands_off_arrives_intact() {
    let (phone, mac, pt, uid) = pair();
    let child = phone.create_note(Some(uid.clone()), "SYNC TEST child".into()).unwrap();
    set(&phone, &child, AiLevel::HandsOff);
    both_sync(&phone, &mac, &pt);
    let hands_off: String = mac.conn.query_row("SELECT mark_uid FROM ai_marks WHERE note_uid = ? AND level = 1", [&child], |r| r.get(0)).unwrap();

    // Lock all: the note and the one under it, as the Mac's lock-all does.
    for u in [&uid, &child] {
        set(&phone, u, AiLevel::Locked);
    }
    both_sync(&phone, &mac, &pt);

    for u in [&uid, &child] {
        assert_eq!(ai_marks::ai_level_in(&mac.conn, u).unwrap(), AiLevel::Locked, "locked on the Mac");
    }
    let (level, covered_by): (Option<i64>, Option<String>) =
        mac.conn.query_row("SELECT level, covered_by FROM ai_marks WHERE mark_uid = ?", [&hands_off], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(level, Some(1), "the Hands Off mark is still there, as Hands Off");
    let lock: String = mac.conn.query_row("SELECT mark_uid FROM ai_marks WHERE note_uid = ? AND level = 2", [&child], |r| r.get(0)).unwrap();
    assert_eq!(covered_by, Some(lock), "covered by the lock that synced");
    assert_eq!(marks(&mac.conn), phone_marks(&phone), "both hold the same marks and covers");
}

/// A hub from before 0a, which doesn't say it reads AI-access changes:
/// none is pushed to it, and the lock waits on the device, unlost, for a
/// hub that does.
#[test]
fn a_lock_waits_on_the_device_for_a_hub_that_reads_it() {
    let (phone, mac, pt, uid) = pair();
    pt.ai_access.set(false);
    set(&phone, &uid, AiLevel::Locked);
    phone.sync_via(&pt, true, 800).unwrap();
    let on_hub = pt.hub.lock().unwrap().pull(None, 10_000).unwrap().changes.iter().filter(|p| p.change.op.is_ai_access()).count();
    assert_eq!(on_hub, 0, "nothing of it pushed to the older hub");
    let waiting: i64 = phone.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'ai_access' AND pushed = 0", [], |r| r.get(0))?)).unwrap();
    assert_eq!(waiting, 1, "the lock waits here");
    mac.sync();
    assert_eq!(ai_marks::ai_level_in(&mac.conn, &uid).unwrap(), AiLevel::None, "the Mac hasn't got it");

    pt.ai_access.set(true);
    both_sync(&phone, &mac, &pt);
    assert_eq!(ai_marks::ai_level_in(&mac.conn, &uid).unwrap(), AiLevel::Locked, "it goes once the hub reads it");
}
