//! The trash (`docs/design/trash.md` §6): deleted notes listed from their
//! tombstones, restored as a `NoteCreated` with the same uid and a
//! `NoteBodySet`, emptied locally. Made-up notes, temporary libraries,
//! engines on one fake hub.

use learning_skills_engine::trash::Emptied;
use learning_skills_engine::{Engine, NoteRow};
use learning_skills_hub::SharedHub;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use rusqlite::Connection;

struct Device {
    engine: Engine,
    side: Connection,
    t: FakeTransport,
}

fn device(hub: &SharedHub, dir: &std::path::Path, name: &str) -> Device {
    let db = dir.join(format!("{name}.db"));
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some("lib-trash")).unwrap();
    }
    let engine = Engine::open(db.to_string_lossy().into_owned(), name.into()).unwrap();
    Device { engine, side: Connection::open(&db).unwrap(), t: FakeTransport::new(hub.clone()) }
}

impl Device {
    fn sync(&self) {
        self.engine.sync_via(&self.t, true, 800).unwrap();
    }
    fn note(&self, parent: Option<&str>, title: &str, text: &str) -> String {
        let uid = self.engine.create_note(parent.map(String::from), format!("SYNC TEST {title}")).unwrap();
        self.engine.insert_block_after(uid.clone(), None, text.into()).unwrap();
        uid
    }
    fn row(&self, uid: &str) -> Option<NoteRow> {
        self.engine.tree().unwrap().into_iter().find(|r| r.uid == uid)
    }
    fn parent(&self, uid: &str) -> Option<String> {
        self.row(uid).unwrap().parent_uid
    }
    /// The note's blocks: (id, Markdown).
    fn blocks(&self, uid: &str) -> Vec<(u64, String)> {
        let v = self.engine.note(uid.into()).unwrap();
        v.blocks.iter().map(|b| (b.id, self.engine.block_markdown(uid.into(), b.id).unwrap())).collect()
    }
    fn trashed(&self) -> Vec<String> {
        self.engine.trashed_notes().unwrap().into_iter().map(|t| t.uid).collect()
    }
    /// Kinds of the changes waiting to go, oldest first.
    fn waiting(&self) -> Vec<String> {
        let mut stmt = self.side.prepare("SELECT kind FROM pending_changes WHERE pushed = 0 ORDER BY rowid").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }
}

fn two() -> (tempfile::TempDir, Device, Device) {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-trash");
    let mac = device(&hub, dir.path(), "SYNC TEST Mac");
    let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
    (dir, mac, phone)
}

// 1. A note with a child, deleted, then restored: the same uid, slug and
// block ids, under its old parent, with the child; the other device too.
#[test]
fn a_restored_note_comes_back_whole_with_its_child_on_both_devices() {
    let (_dir, mac, phone) = two();
    let top = mac.note(None, "top", "top text");
    let p = mac.note(Some(&top), "p", "p text");
    let c = mac.note(Some(&p), "c", "c text");
    mac.sync();
    phone.sync();
    let (p_row, c_row) = (mac.row(&p).unwrap(), mac.row(&c).unwrap());
    let (p_blocks, c_blocks) = (mac.blocks(&p), mac.blocks(&c));

    mac.engine.delete(p.clone()).unwrap();
    assert!(mac.row(&p).is_none() && mac.row(&c).is_none());
    let t = mac.trashed();
    assert!(t.contains(&p) && t.contains(&c), "{t:?}");
    mac.sync();
    phone.sync();
    assert!(phone.row(&p).is_none() && phone.trashed().contains(&p));

    let back = mac.engine.restore_note(p.clone()).unwrap();
    assert_eq!(back, [p.clone(), c.clone()]);
    let mut first = true;
    for d in [&mac, &phone] {
        if !std::mem::take(&mut first) {
            mac.sync();
            phone.sync();
        }
        assert_eq!(d.row(&p).unwrap(), p_row);
        assert_eq!(d.row(&c).unwrap(), c_row);
        assert_eq!(d.blocks(&p), p_blocks);
        assert_eq!(d.blocks(&c), c_blocks);
        assert!(d.trashed().is_empty(), "{:?}", d.trashed());
    }
}

// 2. Its parent still deleted: the note lands at the top level, and the
// parent stays in the trash.
#[test]
fn a_child_restored_alone_goes_to_the_top_and_its_parent_stays_in_the_trash() {
    let (_dir, mac, phone) = two();
    let g = mac.note(None, "g", "g text");
    let p = mac.note(Some(&g), "p", "p text");
    mac.sync();
    mac.engine.delete(g.clone()).unwrap();
    assert_eq!(mac.engine.restore_note(p.clone()).unwrap(), std::slice::from_ref(&p));
    assert_eq!(mac.parent(&p), None);
    assert!(mac.row(&g).is_none());
    assert_eq!(mac.trashed(), std::slice::from_ref(&g));
    mac.sync();
    phone.sync();
    assert_eq!(phone.parent(&p), None);
    assert!(phone.row(&g).is_none() && phone.trashed() == [g.clone()]);
    // Its parent restored later doesn't take it back: it was put at the
    // top, and that's where it stays, on both.
    mac.engine.restore_note(g.clone()).unwrap();
    mac.sync();
    phone.sync();
    for d in [&mac, &phone] {
        assert_eq!(d.parent(&p), None);
        assert!(d.row(&g).is_some());
    }
}

// 3. An unpushed edit, then the delete, then the restore: the edit is in
// the restored note on both devices.
#[test]
fn an_unpushed_edit_before_the_delete_is_in_the_restored_note_on_both_devices() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "n", "first");
    mac.sync();
    phone.sync();
    let id = mac.blocks(&n)[0].0;
    mac.engine.set_block_markdown(n.clone(), id, "SYNC TEST edited before the delete".into(), None).unwrap();
    mac.engine.delete(n.clone()).unwrap();
    mac.engine.restore_note(n.clone()).unwrap();
    // The delete was never sent, and now it never goes.
    assert!(!mac.waiting().contains(&"deleted".to_string()), "{:?}", mac.waiting());
    let want = vec![(id, "SYNC TEST edited before the delete".to_string())];
    assert_eq!(mac.blocks(&n), want);
    mac.sync();
    phone.sync();
    mac.sync();
    assert_eq!(phone.blocks(&n), want);
    assert_eq!(mac.blocks(&n), want);
}

// 4. An edit from another device to a trashed note brings it back on
// both, and out of the trash.
#[test]
fn an_edit_elsewhere_takes_a_note_out_of_the_trash() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "n", "first");
    mac.sync();
    phone.sync();
    let id = phone.blocks(&n)[0].0;
    mac.engine.delete(n.clone()).unwrap();
    mac.sync();
    phone.engine.set_block_markdown(n.clone(), id, "SYNC TEST edited on the phone".into(), None).unwrap();
    phone.sync();
    mac.sync();
    for d in [&mac, &phone] {
        assert!(d.row(&n).is_some());
        assert!(d.trashed().is_empty());
        assert_eq!(d.blocks(&n), [(id, "SYNC TEST edited on the phone".to_string())]);
    }
}

// 5. The same note restored on two devices at once: one note, no
// duplicates, no twin blocks.
#[test]
fn a_note_restored_on_both_devices_at_once_is_one_note() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "n", "first");
    mac.sync();
    phone.sync();
    let blocks = mac.blocks(&n);
    mac.engine.delete(n.clone()).unwrap();
    mac.sync();
    phone.sync();
    mac.engine.restore_note(n.clone()).unwrap();
    phone.engine.restore_note(n.clone()).unwrap();
    for _ in 0..2 {
        mac.sync();
        phone.sync();
    }
    for d in [&mac, &phone] {
        let rows: Vec<NoteRow> = d.engine.tree().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(d.blocks(&n), blocks);
        assert!(d.waiting().is_empty());
    }
}

// Condition 3: a delete made elsewhere without seeing the restore loses
// to it, as any delete loses to an edit.
#[test]
fn a_delete_that_never_saw_the_restore_loses_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-trash");
    let mac = device(&hub, dir.path(), "SYNC TEST Mac");
    let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
    let vim = device(&hub, dir.path(), "SYNC TEST Neovim");
    let n = mac.note(None, "n", "first");
    let other = mac.note(None, "other", "kept");
    for d in [&mac, &phone, &vim] {
        d.sync();
    }
    // The Mac deletes and restores; Neovim, which never heard of either,
    // deletes the note later and reaches the hub first.
    mac.engine.delete(n.clone()).unwrap();
    mac.engine.restore_note(n.clone()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    vim.engine.delete(n.clone()).unwrap();
    vim.sync();
    for _ in 0..2 {
        for d in [&mac, &phone, &vim] {
            d.sync();
        }
    }
    for d in [&mac, &phone, &vim] {
        assert!(d.row(&n).is_some(), "the note is gone on one device");
        assert!(d.row(&other).is_some());
        assert_eq!(d.blocks(&n)[0].1, "first");
    }
}

// Condition 3: a delete made after the restore was seen wins, everywhere.
#[test]
fn a_delete_after_the_restore_was_seen_wins() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "n", "first");
    mac.sync();
    phone.sync();
    mac.engine.delete(n.clone()).unwrap();
    mac.sync();
    phone.sync();
    mac.engine.restore_note(n.clone()).unwrap();
    mac.sync();
    phone.sync();
    assert!(phone.row(&n).is_some());
    phone.engine.delete(n.clone()).unwrap();
    phone.sync();
    mac.sync();
    for d in [&mac, &phone] {
        assert!(d.row(&n).is_none());
        assert_eq!(d.trashed(), std::slice::from_ref(&n));
    }
}

// 6. Emptying, and 30 days later: the list is empty, nothing is pushed,
// and the tombstone stays, so a late edit still brings the note back.
#[test]
fn emptying_the_trash_and_the_30_days_are_local_and_keep_the_tombstone() {
    let (_dir, mac, phone) = two();
    let a = mac.note(None, "a", "a text");
    let b = mac.note(None, "b", "b text");
    mac.sync();
    phone.sync();
    mac.engine.delete(a.clone()).unwrap();
    mac.sync();
    let waiting = mac.waiting();
    let files = std::fs::read_dir(_dir.path()).unwrap().count();

    // 30 days and a minute later (an injected clock): nothing listed.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let later = now + 30 * 24 * 3600 * 1000 + 60_000;
    assert_eq!(learning_skills_store::trash::trashed(&mac.side, now).unwrap().len(), 1);
    assert!(learning_skills_store::trash::trashed(&mac.side, later).unwrap().is_empty());

    mac.engine.delete(b.clone()).unwrap();
    mac.sync();
    assert_eq!(mac.trashed(), [b.clone(), a.clone()]);
    let shown = mac.engine.trashed_notes().unwrap();
    assert_eq!(mac.engine.empty_trash(&shown).unwrap(), Emptied::Done);
    assert!(mac.trashed().is_empty());
    assert_eq!(mac.waiting(), waiting, "emptying sent something");
    assert_eq!(std::fs::read_dir(_dir.path()).unwrap().count(), files);

    // A late edit from the phone still brings b back on the Mac.
    let id = phone.blocks(&b)[0].0;
    phone.engine.set_block_markdown(b.clone(), id, "SYNC TEST a late edit".into(), None).unwrap();
    phone.sync();
    mac.sync();
    assert_eq!(mac.blocks(&b), [(id, "SYNC TEST a late edit".to_string())]);
    // A note deleted after the emptying is listed again.
    mac.engine.delete(b.clone()).unwrap();
    assert_eq!(mac.trashed(), [b]);
}

// 7. A restore goes out only as changes every build reads.
#[test]
fn a_restore_sends_only_ops_older_builds_know() {
    let (_dir, mac, _phone) = two();
    let n = mac.note(None, "n", "first");
    mac.sync();
    mac.engine.delete(n.clone()).unwrap();
    mac.sync();
    mac.engine.restore_note(n.clone()).unwrap();
    assert_eq!(mac.waiting(), ["created", "body"]);
}

#[test]
fn only_a_trashed_note_can_be_restored() {
    let (_dir, mac, _phone) = two();
    let n = mac.note(None, "n", "first");
    assert!(mac.engine.restore_note(n.clone()).is_err());
    assert!(mac.engine.restore_note("01a29e00-0000-7000-8000-000000000000".into()).is_err());
    assert!(mac.row(&n).is_some());
}

// A note never pushed, typed into, deleted, restored: its words come from
// its unsent creation, and the other device gets one note with them.
#[test]
fn a_note_deleted_before_it_was_ever_sent_comes_back_with_its_words() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "n", "first");
    let id = mac.blocks(&n)[0].0;
    mac.engine.set_block_markdown(n.clone(), id, "SYNC TEST typed before any sync".into(), None).unwrap();
    assert_eq!(mac.waiting(), ["created"], "the words went into the unsent creation");
    mac.engine.delete(n.clone()).unwrap();
    assert_eq!(mac.trashed(), std::slice::from_ref(&n));
    mac.engine.restore_note(n.clone()).unwrap();
    let want = vec![(id, "SYNC TEST typed before any sync".to_string())];
    assert_eq!(mac.blocks(&n), want);
    mac.sync();
    phone.sync();
    mac.sync();
    for d in [&mac, &phone] {
        assert_eq!(d.engine.tree().unwrap().len(), 1);
        assert_eq!(d.blocks(&n), want);
        assert!(d.waiting().is_empty(), "{:?}", d.waiting());
    }
}

// A child emptied from the trash before its parent was deleted stays out
// when the parent is restored.
#[test]
fn a_child_emptied_from_the_trash_doesnt_come_back_with_its_parent() {
    let (_dir, mac, _phone) = two();
    let p = mac.note(None, "p", "p text");
    let gone = mac.note(Some(&p), "gone", "emptied");
    let kept = mac.note(Some(&p), "kept", "deleted with p");
    mac.engine.delete(gone.clone()).unwrap();
    let shown = mac.engine.trashed_notes().unwrap();
    assert_eq!(mac.engine.empty_trash(&shown).unwrap(), Emptied::Done);
    mac.engine.delete(p.clone()).unwrap();
    assert_eq!(mac.engine.restore_note(p.clone()).unwrap(), [p.clone(), kept.clone()]);
    assert!(mac.row(&gone).is_none());
    assert!(mac.trashed().is_empty(), "{:?}", mac.trashed());
}

// A child whose link name another note took meanwhile: nothing comes
// back and nothing is sent, and both stay in the trash.
#[test]
fn a_restore_that_fails_part_way_changes_nothing() {
    let (_dir, mac, _phone) = two();
    let p = mac.note(None, "p", "p text");
    let c = mac.note(Some(&p), "c", "c text");
    let other = mac.note(None, "other", "other text");
    mac.engine.delete(p.clone()).unwrap();
    let c_slug: String = mac.side.query_row("SELECT slug FROM note_sync WHERE uid = ?", [&c], |r| r.get(0)).unwrap();
    mac.side.execute("UPDATE cards SET slug = ? WHERE uid = ?", [&c_slug, &other]).unwrap();
    let waiting = mac.waiting();
    let err = mac.engine.restore_note(p.clone()).unwrap_err();
    assert!(format!("{err:?}").contains("another note here already uses its link name"), "{err:?}");
    assert!(mac.row(&p).is_none() && mac.row(&c).is_none());
    assert_eq!(mac.waiting(), waiting, "a failed restore sent something");
    let cards: i64 = mac.side.query_row("SELECT count(*) FROM cards WHERE uid IN (?, ?)", [&p, &c], |r| r.get(0)).unwrap();
    assert_eq!(cards, 0);
    let t = mac.trashed();
    assert!(t.contains(&p) && t.contains(&c), "{t:?}");
}

// The owner's questions before Deleted Notes is switched on (2026-12-23).

// (a) A note deleted on the phone is in the Mac's Deleted Notes once the
// Mac has synced, with its title, as a delete made on the Mac is.
#[test]
fn a_delete_made_on_the_phone_is_listed_on_the_mac() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "phone deletes", "its words");
    mac.sync();
    phone.sync();
    phone.engine.delete(n.clone()).unwrap();
    phone.sync();
    assert!(mac.trashed().is_empty(), "not before the Mac syncs");
    mac.sync();
    assert!(mac.row(&n).is_none());
    let t = mac.engine.trashed_notes().unwrap();
    assert_eq!(t.iter().map(|t| (t.uid.clone(), t.title.clone())).collect::<Vec<_>>(), [(n.clone(), "SYNC TEST phone deletes".to_string())]);
    // The Mac app's list is the same store call on its library.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    assert_eq!(learning_skills_store::trash::trashed(&mac.side, now).unwrap().len(), 1);
}

// (b) The 30 days: past them a note is only no longer listed or
// restorable. Nothing runs and nothing is removed: its tombstone keeps its
// text, its picture files stay, the delete stays in the log so the phone
// keeps it deleted; a note restored before then is untouched.
#[test]
fn past_30_days_a_note_is_only_unlisted_and_nothing_is_removed() {
    let (dir, mac, phone) = two();
    let gone = mac.note(None, "gone", "the gone words");
    let kept = mac.note(None, "kept", "the kept words");
    let pic = dir.path().join("assets-pic.png");
    std::fs::write(&pic, b"made-up picture").unwrap();
    mac.sync();
    phone.sync();
    mac.engine.delete(gone.clone()).unwrap();
    mac.engine.delete(kept.clone()).unwrap();
    mac.engine.restore_note(kept.clone()).unwrap();
    mac.sync();
    phone.sync();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let later = now + learning_skills_store::trash::KEEP_MS + 60_000;
    assert!(learning_skills_store::trash::trashed(&mac.side, later).unwrap().is_empty());
    assert!(matches!(learning_skills_store::trash::restore(&mac.side, &gone, later), Err(learning_skills_store::trash::RestoreError::NotTrashed)));
    // Its text is still in the database, in the tombstone.
    let body: String = mac.side.query_row("SELECT base_body FROM note_sync WHERE uid = ?", [&gone], |r| r.get(0)).unwrap();
    assert!(body.contains("the gone words"), "{body}");
    assert!(pic.exists(), "no file is removed");
    // Deleted on both devices still; the restored one is on both.
    mac.sync();
    phone.sync();
    assert!(mac.row(&gone).is_none() && phone.row(&gone).is_none());
    assert_eq!(mac.blocks(&kept)[0].1, "the kept words");
    assert_eq!(phone.blocks(&kept)[0].1, "the kept words");
}

// (c) A note the phone deleted, restored on the Mac: the same uid, slug,
// block ids and child; a link to it from another note works again
// (backlinks); its lock, kept by uid, is still there; and the phone has it
// back whole.
#[test]
fn a_restore_of_a_phone_delete_comes_back_whole_on_both_devices() {
    let (_dir, mac, phone) = two();
    let p = mac.note(None, "restored", "restored words");
    let c = mac.note(Some(&p), "child", "child words");
    let slug = mac.row(&p).unwrap().slug;
    let linking = mac.note(None, "linking", &format!("see [[{slug}]]"));
    mac.side.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('ai.locked', ?)", [format!("[\"{p}\"]")]).unwrap();
    mac.sync();
    phone.sync();
    let (p_row, c_row, p_blocks, c_blocks) = (mac.row(&p).unwrap(), mac.row(&c).unwrap(), mac.blocks(&p), mac.blocks(&c));
    assert_eq!(mac.engine.backlinks(p.clone()).unwrap().iter().map(|b| b.uid.clone()).collect::<Vec<_>>(), [linking.clone()]);

    phone.engine.delete(p.clone()).unwrap();
    phone.sync();
    mac.sync();
    assert!(mac.row(&p).is_none() && mac.trashed().contains(&p));
    assert_eq!(mac.engine.restore_note(p.clone()).unwrap(), [p.clone(), c.clone()]);
    mac.sync();
    phone.sync();
    for d in [&mac, &phone] {
        assert_eq!(d.row(&p).unwrap(), p_row);
        assert_eq!(d.row(&c).unwrap(), c_row);
        assert_eq!(d.row(&p).unwrap().slug, slug);
        assert_eq!(d.blocks(&p), p_blocks);
        assert_eq!(d.blocks(&c), c_blocks);
        assert_eq!(d.engine.backlinks(p.clone()).unwrap().iter().map(|b| b.uid.clone()).collect::<Vec<_>>(), [linking.clone()], "the link works again");
        assert!(d.trashed().is_empty());
    }
    let locked: String = mac.side.query_row("SELECT value FROM meta WHERE key = 'ai.locked'", [], |r| r.get(0)).unwrap();
    assert!(locked.contains(&p), "still locked: {locked}");
}

// The reviewer's points (2026-12-23).

// A body change the hub already took never beats the newer agreed body:
// a restore brings back only a change still waiting to go.
#[test]
fn a_restore_ignores_a_body_already_pushed() {
    let (_dir, mac, phone) = two();
    let n = mac.note(None, "pushed", "the agreed words");
    mac.sync();
    phone.sync();
    // A stale body change, marked as taken by the hub but not echoed yet.
    let rev: i64 = mac.side.query_row("SELECT rev FROM note_sync WHERE uid = ?", [&n], |r| r.get(0)).unwrap();
    learning_skills_store::log::emit(&mac.side, learning_skills_store::change::Op::NoteBodySet { uid: n.clone(), base_rev: rev, body: "[]".into() }).unwrap();
    mac.side.execute("UPDATE pending_changes SET pushed = 1 WHERE uid = ? AND kind = 'body'", [&n]).unwrap();
    mac.engine.delete(n.clone()).unwrap();
    mac.engine.restore_note(n.clone()).unwrap();
    assert_eq!(mac.blocks(&n).into_iter().map(|b| b.1).collect::<Vec<_>>(), ["the agreed words"]);
}

// A child restored on its own goes to the top; its parent restored after
// it comes back alone: the child stays at the top, nothing is doubled.
#[test]
fn a_child_restored_before_its_parent_stays_at_the_top_once() {
    let (_dir, mac, phone) = two();
    let p = mac.note(None, "parent", "p words");
    let c = mac.note(Some(&p), "child", "c words");
    mac.sync();
    phone.sync();
    mac.engine.delete(p.clone()).unwrap();
    assert_eq!(mac.engine.restore_note(c.clone()).unwrap(), [c.clone()]);
    assert_eq!(mac.parent(&c), None);
    assert_eq!(mac.engine.restore_note(p.clone()).unwrap(), [p.clone()]);
    assert_eq!(mac.parent(&c), None, "it stays where it was put back");
    mac.sync();
    phone.sync();
    for d in [&mac, &phone] {
        let rows = d.engine.tree().unwrap();
        assert_eq!(rows.iter().filter(|r| r.uid == c).count(), 1);
        assert_eq!(rows.iter().filter(|r| r.uid == p).count(), 1);
        assert_eq!(d.parent(&c), None);
    }
}

// trash.md §6 test 8: a note locked only through the note above it,
// restored alone while that note stays deleted, lands at the top and must
// still read as locked to the AI, here and on the other device. Over the
// hub the Mac runs, which takes lock changes (the fake one doesn't).
#[test]
fn a_note_locked_only_by_its_parent_stays_locked_when_restored_alone() {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-trash");
    let (mac, phone) = (device(&hub, dir.path(), "SYNC TEST Mac"), device(&hub, dir.path(), "SYNC TEST iPhone"));
    let t = learning_skills_hub::LocalTransport { hub: hub.clone() };
    let sync = || {
        mac.engine.sync_via(&t, true, 800).unwrap();
        phone.engine.sync_via(&t, true, 800).unwrap();
    };
    let p = mac.note(None, "locked parent", "p words");
    let c = mac.note(Some(&p), "child", "c words");
    learning_skills_store::ai_marks::set_ai_level_in(&mac.side, &p, learning_skills_store::ai_marks::AiLevel::Locked).unwrap();
    sync();
    assert!(mac.engine.agent().read_note(c.clone()).is_err() && phone.engine.agent().read_note(c.clone()).is_err(), "locked by its parent, on both");
    mac.engine.delete(p.clone()).unwrap();
    assert_eq!(mac.engine.restore_note(c.clone()).unwrap(), [c.clone()]);
    assert_eq!(mac.parent(&c), None);
    assert!(mac.engine.agent().read_note(c.clone()).is_err(), "still locked at the top");
    sync();
    assert!(phone.row(&c).is_some() && phone.parent(&c).is_none());
    assert!(phone.engine.agent().read_note(c.clone()).is_err(), "and on the phone");
    // Restored with its parent instead, it reads locked from it as before:
    // no mark of its own is made.
    let q = mac.note(None, "locked q", "q words");
    let d = mac.note(Some(&q), "d", "d words");
    learning_skills_store::ai_marks::set_ai_level_in(&mac.side, &q, learning_skills_store::ai_marks::AiLevel::Locked).unwrap();
    mac.engine.delete(q.clone()).unwrap();
    mac.engine.restore_note(q.clone()).unwrap();
    assert!(mac.engine.agent().read_note(d.clone()).is_err());
    assert_eq!(learning_skills_store::ai_marks::levels_in(&mac.side).unwrap().own(&d), None);
}

// lock-holds-below.md test 10: a lock holds past a Hands Off between.
// Grandparent locked, parent Hands Off, both deleted; the child restored
// alone, at the top: it read Locked (from the grandparent), so it's kept
// locked. Before, the parent's Hands Off stopped the walk and it came back
// open.
#[test]
fn a_lock_above_a_hands_off_parent_is_kept_when_restored_alone() {
    use learning_skills_store::ai_marks::{self, AiLevel};
    let (_dir, mac, _phone) = two();
    let g = mac.note(None, "locked grandparent", "g words");
    let p = mac.note(Some(&g), "hands off parent", "p words");
    let c = mac.note(Some(&p), "child", "c words");
    ai_marks::set_ai_level_in(&mac.side, &g, AiLevel::Locked).unwrap();
    ai_marks::set_ai_level_in(&mac.side, &p, AiLevel::HandsOff).unwrap();
    assert_eq!(ai_marks::ai_level_in(&mac.side, &c).unwrap(), AiLevel::Locked);
    mac.engine.delete(g.clone()).unwrap();
    assert_eq!(mac.engine.restore_note(c.clone()).unwrap(), [c.clone()]);
    assert_eq!(mac.parent(&c), None);
    assert_eq!(ai_marks::ai_level_in(&mac.side, &c).unwrap(), AiLevel::Locked, "kept locked at the top");
    assert!(mac.engine.agent().read_note(c.clone()).is_err());
}

// A tombstone whose parent names a note this device knows nothing of: it
// read as locked (`Levels::of`: a missing parent reads as locked), so it
// comes back locked.
#[test]
fn a_note_whose_parent_is_unknown_comes_back_locked() {
    let (_dir, mac, _phone) = two();
    let p = mac.note(None, "vanished parent", "p words");
    let c = mac.note(Some(&p), "child", "c words");
    mac.engine.delete(p.clone()).unwrap();
    mac.side.execute("DELETE FROM note_sync WHERE uid = ?", [&p]).unwrap();
    assert_eq!(mac.engine.restore_note(c.clone()).unwrap(), [c.clone()]);
    assert_eq!(mac.parent(&c), None);
    assert!(mac.engine.agent().read_note(c.clone()).is_err(), "locked, as it read");
    // A note that was at the top already comes back as open as it was.
    let top = mac.note(None, "top", "top words");
    mac.engine.delete(top.clone()).unwrap();
    mac.engine.restore_note(top.clone()).unwrap();
    assert!(mac.engine.agent().read_note(top.clone()).is_ok());
}

// A delete pulled from the phone while the Mac's question was open: Empty
// hides nothing, and both notes stay listed (empty-hides-only-shown.md).
#[test]
fn a_delete_pulled_while_asking_empties_nothing() {
    let (_dir, mac, phone) = two();
    let a = mac.note(None, "a", "a text");
    let b = mac.note(None, "b", "b text");
    mac.sync();
    phone.sync();
    mac.engine.delete(a.clone()).unwrap();
    let shown = mac.engine.trashed_notes().unwrap();
    phone.engine.delete(b.clone()).unwrap();
    phone.sync();
    mac.sync();
    assert_eq!(mac.engine.empty_trash(&shown).unwrap(), Emptied::Changed);
    let mut listed = mac.trashed();
    listed.sort();
    let mut want = vec![a, b];
    want.sort();
    assert_eq!(listed, want);
}
