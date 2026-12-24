//! 0a step 1: AI locks through a hub (`docs/design/ai-locks-sync.md`).
//! The owner's yes, 2026-12-22: "yes, AI locks may sync with the new
//! ai_access flag".

mod common;

use common::*;
use learning_skills_store::ai_marks::{AiLevel, ai_level_in, set_ai_level_in};
use learning_skills_store::change::Change;
use learning_skills_sync::{PullResult, PushResult, Transport, TransportError, sync_once};

/// The device's fake transport to a hub that says `"ai_access": 1`, or not.
struct Hub<'a>(&'a learning_skills_hub::testing::FakeTransport, bool);

impl Transport for Hub<'_> {
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        Ok(self.1)
    }
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull(after, limit)
    }
}

fn settle(ds: &[&Device]) {
    for _ in 0..4 {
        for d in ds {
            sync_once(&d.conn, &Hub(&d.t, true)).unwrap();
        }
    }
}

fn unpushed(d: &Device, kind: &str) -> i64 {
    d.conn.query_row("SELECT count(*) FROM pending_changes WHERE pushed = 0 AND kind = ?", [kind], |r| r.get(0)).unwrap()
}

/// A lock made on A reaches B; then a lock on A and an unlock on B at the
/// same time end locked on both.
#[test]
fn a_lock_goes_through_the_hub_and_wins_over_an_unlock_it_never_saw() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (a, b) = (Device::new(&hub, "A"), Device::new(&hub, "B"));
    set_ai_level_in(&a.conn, "note-1", AiLevel::HandsOff).unwrap();
    settle(&[&a, &b]);
    assert_eq!(ai_level_in(&b.conn, "note-1").unwrap(), AiLevel::HandsOff);
    set_ai_level_in(&a.conn, "note-1", AiLevel::Locked).unwrap();
    set_ai_level_in(&b.conn, "note-1", AiLevel::None).unwrap();
    settle(&[&b, &a]);
    assert_eq!(ai_level_in(&a.conn, "note-1").unwrap(), AiLevel::Locked);
    assert_eq!(ai_level_in(&b.conn, "note-1").unwrap(), AiLevel::Locked);
    // B unlocks having seen the lock: open on both.
    set_ai_level_in(&b.conn, "note-1", AiLevel::None).unwrap();
    settle(&[&b, &a]);
    assert_eq!(ai_level_in(&a.conn, "note-1").unwrap(), AiLevel::None);
}

/// The gate: to a hub that doesn't say `"ai_access": 1`, the op waits and
/// the notes still go; once the hub says it, the op goes.
#[test]
fn a_hub_that_doesnt_read_ai_access_gets_none_and_the_notes_still_go() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let mut a = Device::new(&hub, "A");
    set_ai_level_in(&a.conn, "note-1", AiLevel::Locked).unwrap();
    a.create("SYNC TEST note", None, "SYNC TEST text");
    sync_once(&a.conn, &Hub(&a.t, false)).unwrap();
    assert_eq!(unpushed(&a, "ai_access"), 1, "waits");
    assert_eq!(a.conn.query_row("SELECT count(*) FROM pending_changes WHERE pushed = 0 AND kind <> 'ai_access'", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "the notes went");
    sync_once(&a.conn, &Hub(&a.t, true)).unwrap();
    assert_eq!(unpushed(&a, "ai_access"), 0);
}

/// A level from a later build ("read_only"): this build parks it, kept
/// whole for when it's updated, and its pull goes on past it: the note
/// made after it arrives.
#[test]
fn a_level_from_a_later_build_is_parked_and_the_pull_goes_on() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "A"), Device::new(&hub, "B"));
    let op = learning_skills_store::change::Op::NoteAiAccessSet { uid: "note-1".into(), mark: "m-later".into(), level: "read_only".into(), covers: vec![] };
    let later = Change::new("later-1".into(), "newer".into(), "Newer".into(), "0001766260000000.000000.newer".into(), LIBRARY.into(), op);
    a.t.push(std::slice::from_ref(&later)).unwrap();
    let uid = a.create("SYNC TEST after", None, "SYNC TEST text");
    sync_once(&a.conn, &Hub(&a.t, true)).unwrap();
    sync_once(&b.conn, &Hub(&b.t, true)).expect("the pull goes on");
    assert!(b.id(&uid).is_some(), "the note after it arrived");
    let parked: Vec<String> = b.conn.prepare("SELECT change_id FROM parked").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(parked, ["later-1"], "kept whole");
    assert_eq!(ai_level_in(&b.conn, "note-1").unwrap(), AiLevel::None);
    sync_once(&b.conn, &Hub(&b.t, true)).expect("and again");
}
