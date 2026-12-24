//! Empty hides only the notes that were shown (docs/tasks/empty-hides-only-shown.md).
//! Made-up tombstones in an in-memory database; never the real library.

use super::*;
use crate::hlc::Hlc;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

/// A note deleted `ago_ms` before now (on a device whose clock says so).
fn tomb(conn: &Connection, uid: &str, ago_ms: u64) -> String {
    let hlc = Hlc::tick(None, now() - ago_ms, "phone").to_string();
    NoteSync {
        uid: uid.into(),
        deleted: true,
        deleted_hlc: hlc.clone(),
        title: format!("SYNC TEST {uid}"),
        slug: format!("slug-{uid}"),
        ..Default::default()
    }
    .save(conn)
    .unwrap();
    hlc
}

fn listed(conn: &Connection) -> Vec<String> {
    let mut v: Vec<String> = trashed(conn, now()).unwrap().into_iter().map(|t| t.uid).collect();
    v.sort();
    v
}

/// The rows as the panel drew them.
fn shown(conn: &Connection) -> Vec<(String, String)> {
    trashed(conn, now()).unwrap().into_iter().map(|t| (t.uid, t.deleted_hlc)).collect()
}

fn db() -> Connection {
    crate::open_in_memory().unwrap()
}

// 1. A delete while the question was open: nothing is hidden.
#[test]
fn a_delete_during_the_question_empties_nothing() {
    let c = db();
    tomb(&c, "a", 3000);
    tomb(&c, "b", 2000);
    let seen = shown(&c);
    tomb(&c, "c", 1000);
    assert_eq!(empty(&c, &seen).unwrap(), Emptied::Changed);
    assert_eq!(listed(&c), ["a", "b", "c"]);
}

// 1b. The same note deleted again (restored and deleted elsewhere) while
// asking is a change too: he saw the older delete, not this one.
#[test]
fn a_note_deleted_again_during_the_question_empties_nothing() {
    let c = db();
    tomb(&c, "a", 3000);
    let seen = shown(&c);
    tomb(&c, "a", 500);
    assert_eq!(empty(&c, &seen).unwrap(), Emptied::Changed);
    assert_eq!(listed(&c), ["a"]);
}

// 2. A delete after Empty is listed.
#[test]
fn a_delete_after_the_empty_is_listed() {
    let c = db();
    tomb(&c, "a", 3000);
    tomb(&c, "b", 2000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    // Made here after the click, by the Mac's own clock.
    let t = log::tick(&c).unwrap();
    NoteSync { uid: "c".into(), deleted: true, deleted_hlc: t, title: "SYNC TEST c".into(), slug: "slug-c".into(), ..Default::default() }
        .save(&c)
        .unwrap();
    assert_eq!(listed(&c), ["c"]);
}

// 3. A delete pulled later from a device whose clock is behind.
#[test]
fn a_pulled_delete_with_an_older_clock_is_listed() {
    let c = db();
    tomb(&c, "a", 1000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    tomb(&c, "c", 60_000);
    assert_eq!(listed(&c), ["c"]);
}

// 4. A note hidden by Empty, restored elsewhere and deleted again there
// (a newer clock), is listed again.
#[test]
fn a_hidden_note_deleted_again_is_listed_again() {
    let c = db();
    tomb(&c, "a", 60_000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    assert!(listed(&c).is_empty());
    tomb(&c, "a", 1000);
    assert_eq!(listed(&c), ["a"]);
}

// 4b. ... even when that delete arrives after a later Empty whose rows
// were all newer than it.
#[test]
fn a_hidden_note_deleted_again_shows_after_a_later_empty_of_newer_rows() {
    let c = db();
    tomb(&c, "x", 30_000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    tomb(&c, "y", 10_000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    // x was restored on the phone and deleted there again, between the two.
    tomb(&c, "x", 20_000);
    assert_eq!(listed(&c), ["x"]);
}

// 5. Pin: a hidden note isn't restorable from the panel, as today.
#[test]
fn a_hidden_note_cant_be_restored_from_the_panel() {
    let c = db();
    tomb(&c, "a", 1000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    assert!(matches!(restore(&c, "a", now()), Err(RestoreError::NotTrashed)));
}

// 6. Pin: Empty on an unchanged list hides exactly the shown rows, and
// a second Empty keeps the first one's rows hidden.
#[test]
fn empty_on_an_unchanged_list_hides_exactly_the_shown_rows() {
    let c = db();
    tomb(&c, "a", 3000);
    tomb(&c, "b", 2000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    assert!(listed(&c).is_empty());
    tomb(&c, "c", 1000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    assert!(listed(&c).is_empty());
}

// An empty list asked about with nothing in it is a no-op.
#[test]
fn empty_with_nothing_shown_and_nothing_listed_is_done() {
    let c = db();
    assert_eq!(empty(&c, &[]).unwrap(), Emptied::Done);
}

// An older build's Empty (a cutoff, no list of rows) reads as it did, and
// the next Empty keeps what it hid hidden.
#[test]
fn an_older_builds_empty_still_hides_what_it_hid() {
    let c = db();
    tomb(&c, "old", 60_000);
    let cut = Hlc::tick(None, now() - 30_000, "mac").to_string();
    crate::write_meta_in(&c, META_EMPTIED_BEFORE, &cut).unwrap();
    assert!(listed(&c).is_empty());
    tomb(&c, "b", 1000);
    assert_eq!(empty(&c, &shown(&c)).unwrap(), Emptied::Done);
    assert!(listed(&c).is_empty());
    // A delete pulled with an older clock than that cutoff now shows.
    tomb(&c, "late", 45_000);
    assert_eq!(listed(&c), ["late"]);
}

// Only meta on this Mac: nothing waits to be sent.
#[test]
fn empty_sends_nothing() {
    let c = db();
    tomb(&c, "a", 1000);
    empty(&c, &shown(&c)).unwrap();
    let n: i64 = c.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}
