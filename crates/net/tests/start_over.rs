//! A device told to start over (hub-went-back.md, step B; the owner's yes,
//! 2026-12-22). The Mac's `library.db`, with its hub, is put back from a
//! backup; a phone that synced since reads the hub's log again from the
//! start and sends back what the hub lost, as its notes are now. Nothing
//! it had is lost, an edit made on the Mac after the restore is merged
//! with it (both versions kept), and a note the hub already matches costs
//! nothing.

use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HttpTransport, HubServer, Options, pair};
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{
    Crash, PullResult, PushResult, StartOver, SyncReport, Transport, TransportError, sync_once, sync_once_with,
};
use learning_skills_store::change::Change;
use rusqlite::Connection;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-start-over-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(path: &Path, lib_id: &str) -> HubServer {
    // Each Mac's own (kept across a restore, as the Mac's is).
    let hub_id = format!("hub-{}", &lib_id[lib_id.len() - 8..]);
    let mut o = Options::new(path.to_path_buf(), "Test Mac", &hub_id, lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    HubServer::start(o).unwrap()
}

fn find(lib: &Library, title: &str) -> learning_skills_core::DocId {
    lib.roots().iter().copied().find(|&id| lib.get(id).unwrap().title.text == title).unwrap_or_else(|| panic!("no note {title:?}"))
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 1).unwrap();
}

/// The note's blocks become `text`'s, the first ones keeping their ids
/// (an edit of the same blocks, as the editor makes it).
fn edit(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = find(&lib, title);
    let old: Vec<_> = lib.get(id).unwrap().blocks.iter().map(|b| b.id).collect();
    let mut blocks = from_markdown(text);
    for (b, id) in blocks.iter_mut().zip(old) {
        b.id = id;
    }
    lib.get_mut(id).unwrap().blocks = blocks;
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

fn rename(conn: &Connection, title: &str, to: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = find(&lib, title);
    assert!(lib.set_title(id, to));
    save_changes_in(conn, &mut lib, 3).unwrap();
}

fn delete(conn: &Connection, title: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = find(&lib, title);
    lib.remove(id);
    save_changes_in(conn, &mut lib, 4).unwrap();
}

/// (title, texts) of every note, sorted by title.
fn notes(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let lib = read_library(conn).unwrap();
    let mut out: Vec<_> = lib
        .roots()
        .iter()
        .map(|&id| lib.get(id).unwrap())
        .map(|d| (d.title.text.clone(), d.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>()))
        .collect();
    out.sort();
    out
}

fn texts(conn: &Connection) -> Vec<String> {
    notes(conn).into_iter().flat_map(|(t, b)| std::iter::once(t).chain(b)).collect()
}

/// Pushes, never pulls (the round stops after its push, as when the
/// hub's disk fills or the connection drops there).
struct PushOnly(HttpTransport);

impl Transport for PushOnly {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, _: Option<u64>, _: usize) -> Result<PullResult, TransportError> {
        Err(TransportError::Offline)
    }
}

/// The Mac (its library and its hub in one file) and its paired phones.
struct World {
    dir: PathBuf,
    path: PathBuf,
    lib_id: String,
    mac: Option<Connection>,
    server: Option<HubServer>,
    phones: Vec<Connection>,
    tokens: Vec<String>,
}

impl World {
    /// The Mac with `mac_notes` notes ("Note 0", …, each with one
    /// paragraph), and `phones` phones paired and synced.
    fn new(name: &str, mac_notes: usize, phones: usize) -> World {
        let dir = scratch(name);
        let path = dir.join("library.db");
        let mac = open_at(&path).unwrap();
        let mut lib = Library::new();
        for n in 0..mac_notes {
            let a = lib.add_for_tests(format!("Note {n}"), None);
            lib.get_mut(a).unwrap().blocks = from_markdown(&format!("text {n}"));
            lib.mark_dirty(a);
        }
        save_changes_in(&mac, &mut lib, 1).unwrap();
        write_meta_in(&mac, log::META_DEVICE_NAME, "Mac").unwrap();
        log::enable_sync(&mac, None).unwrap();
        let lib_id = log::library_id(&mac);
        let server = start(&path, &lib_id);
        let addr = format!("127.0.0.1:{}", server.port);
        let mut w = World { dir, path, lib_id: lib_id.clone(), mac: Some(mac), server: None, phones: Vec::new(), tokens: Vec::new() };
        for i in 0..phones {
            let token = pair(&addr, &server.new_code(), &format!("p{i}"), &format!("Phone {i}")).unwrap().token;
            let conn = open_in_memory().unwrap();
            write_meta_in(&conn, log::META_DEVICE_NAME, &format!("Phone {i}")).unwrap();
            log::enable_sync(&conn, Some(&lib_id)).unwrap();
            w.phones.push(conn);
            w.tokens.push(token);
        }
        w.server = Some(server);
        w.mac_sync();
        for i in 0..phones {
            w.sync(i);
        }
        w
    }

    fn mac(&self) -> &Connection {
        self.mac.as_ref().unwrap()
    }

    fn phone(&self, i: usize) -> &Connection {
        &self.phones[i]
    }

    fn t(&self, i: usize) -> HttpTransport {
        HttpTransport::new(&format!("127.0.0.1:{}", self.server.as_ref().unwrap().port), &self.tokens[i])
    }

    fn mac_sync(&self) -> SyncReport {
        sync_once(self.mac(), &LocalTransport { hub: self.server.as_ref().unwrap().hub() }).unwrap()
    }

    fn sync(&self, i: usize) -> SyncReport {
        sync_once(self.phone(i), &self.t(i)).unwrap_or_else(|e| panic!("phone {i}: {e}"))
    }

    /// Syncs until nothing moves: the phones, then the Mac, a few times.
    fn settle(&self) {
        for _ in 0..4 {
            for i in 0..self.phones.len() {
                self.sync(i);
            }
            self.mac_sync();
        }
    }

    /// Every device has the same notes, and nothing left waiting to go or
    /// to come back (a change the hub lost would wait for good).
    fn assert_agree(&self) {
        for i in 0..self.phones.len() {
            assert_eq!(notes(self.phone(i)), notes(self.mac()), "phone {i} and the Mac");
            let waiting: i64 = self.phone(i).query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap();
            assert_eq!(waiting, 0, "phone {i}: changes still waiting");
        }
    }

    /// A copy of the Mac's file now: its notes and its hub's log.
    fn backup(&self) -> PathBuf {
        let to = self.dir.join(format!("backup-{}.db", learning_skills_store::now_ms()));
        self.mac().execute("VACUUM INTO ?", [to.to_str().unwrap()]).unwrap();
        to
    }

    /// The backup put back, as Time Machine does: the Mac and its hub
    /// stopped, the file replaced, both opened again.
    fn restore(&mut self, from: &Path) {
        self.server.take().unwrap().stop();
        self.mac.take();
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.path.display()));
        }
        std::fs::copy(from, &self.path).unwrap();
        self.mac = Some(open_at(&self.path).unwrap());
        self.server = Some(start(&self.path, &self.lib_id));
    }

    /// The hub's log as stored: every change, in order.
    fn hub_log(&self) -> Vec<Change> {
        let (rows, _) = learning_skills_hub::lock(&self.server.as_ref().unwrap().hub()).pull_rows(None, 100_000).unwrap();
        rows.iter().map(|(_, p)| Change::from_json(p).unwrap()).collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(s) = self.server.take() {
            s.stop();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Test 1 (hub-went-back.md §6): what the phone wrote after the backup
/// comes back to the Mac, and the phone says it started over once.
#[test]
fn a_restored_mac_gets_back_what_the_phone_sent_after_the_backup() {
    let mut w = World::new("restored", 2, 1);
    let backup = w.backup();
    add_note(w.phone(0), "From the phone", "written after the backup");
    edit(w.phone(0), "Note 0", "edited on the phone");
    rename(w.phone(0), "Note 1", "Renamed on the phone");
    w.sync(0);
    w.mac_sync();
    let before = notes(w.phone(0));
    assert_eq!(notes(w.mac()), before, "the Mac had them");
    let title_hlc: String = w.phone(0).query_row("SELECT title_hlc FROM note_sync WHERE title = 'Renamed on the phone'", [], |r| r.get(0)).unwrap();

    w.restore(&backup);
    assert!(!texts(w.mac()).iter().any(|t| t == "From the phone"), "the restore lost them");
    let r = w.sync(0);
    assert_eq!(r.started_over, Some(StartOver::WentBack));
    w.mac_sync();
    assert_eq!(notes(w.phone(0)), before, "the phone lost nothing");
    assert_eq!(notes(w.mac()), before, "the Mac has them back");
    // The rename went again at its own clock, not a new one.
    let renamed: Vec<_> = w.hub_log().into_iter().filter(|c| matches!(&c.op, learning_skills_store::change::Op::NoteRenamed { title, .. } if title == "Renamed on the phone")).collect();
    assert_eq!(renamed.len(), 1, "sent again once");
    assert_eq!(renamed[0].hlc, title_hlc, "at the clock it was made");
    let marked: i64 = w.phone(0).query_row("SELECT count(*) FROM restated WHERE change_id = ?", [&renamed[0].id], |r| r.get(0)).unwrap();
    assert_eq!(marked, 1, "marked restated here (never sent)");
    assert!(!w.hub_log().iter().any(|c| c.to_json().contains("restated")), "the mark isn't in what was sent");
    let again = w.sync(0);
    assert_eq!((again.started_over, again.pushed), (None, 0), "once only");
}

/// Each note's title, slug and its blocks' ids, sorted by title.
fn slugs_and_ids(conn: &Connection) -> Vec<(String, String, Vec<String>)> {
    let lib = read_library(conn).unwrap();
    let mut out: Vec<_> = lib
        .roots()
        .iter()
        .map(|&id| lib.get(id).unwrap())
        .map(|d| {
            let slug: String = conn.query_row("SELECT slug FROM cards WHERE title = ?", [&d.title.text], |r| r.get(0)).unwrap();
            (d.title.text.clone(), slug, d.blocks.iter().map(|b| format!("{:?}", b.id)).collect())
        })
        .collect();
    out.sort();
    out
}

/// A note the restore lost goes again with the slug and the block ids it
/// had (slugs come only from the note's creation; block ids are kept
/// across edits): links to it and the blocks' places still hold.
#[test]
fn a_note_sent_again_keeps_its_slug_and_its_blocks_ids() {
    let mut w = World::new("ids-kept", 1, 1);
    let backup = w.backup();
    add_note(w.phone(0), "From the phone", "one\n\ntwo\n\nthree");
    edit(w.phone(0), "Note 0", "text 0, edited\n\na block of its own");
    w.sync(0);
    w.mac_sync();
    let before = slugs_and_ids(w.phone(0));
    assert_eq!(slugs_and_ids(w.mac()), before, "the Mac had them");

    w.restore(&backup);
    assert_ne!(slugs_and_ids(w.mac()), before, "the restore lost them");
    w.sync(0);
    w.sync(0);
    w.mac_sync();
    assert_eq!(slugs_and_ids(w.phone(0)), before, "nothing changed on the phone");
    assert_eq!(slugs_and_ids(w.mac()), before, "the Mac has them back, with their slugs and block ids");
}

/// Test 3: a hub whose log was reset (set up again, the same library):
/// the phone sends everything, and every note is there once.
#[test]
fn a_reset_log_gets_every_note_back_once() {
    let w = World::new("reset", 3, 1);
    add_note(w.phone(0), "From the phone", "one more");
    w.settle();
    let before = notes(w.phone(0));
    w.mac().execute_batch("DELETE FROM hub_log; DELETE FROM hub_revs;").unwrap();
    let r = w.sync(0);
    assert_eq!(r.started_over, Some(StartOver::WentBack));
    w.settle();
    assert_eq!(notes(w.phone(0)), before);
    w.assert_agree();
}

/// Test 9: pushed, but restored before it came back: the hub took it
/// (so it was marked pushed), the phone's cursor still before it. It's
/// told to start over all the same, and the text is back on the hub.
#[test]
fn a_push_the_restore_lost_before_it_came_back_is_sent_again() {
    let mut w = World::new("pushed", 1, 1);
    let backup = w.backup();
    edit(w.phone(0), "Note 0", "pushed, never pulled back");
    let r = sync_once_with(w.phone(0), &PushOnly(w.t(0)), None);
    assert!(r.is_err(), "the pull failed");
    let pushed: i64 = w.phone(0).query_row("SELECT count(*) FROM pending_changes WHERE pushed = 1", [], |r| r.get(0)).unwrap();
    assert_eq!(pushed, 1, "the hub took it");
    w.restore(&backup);
    let r = w.sync(0);
    assert_eq!(r.started_over, Some(StartOver::WentBack));
    w.mac_sync();
    assert!(texts(w.mac()).iter().any(|t| t == "pushed, never pulled back"), "{:?}", notes(w.mac()));
    w.assert_agree();
}

/// Renamed on the Mac after the restore: the phone's older rename (sent
/// again at its own clock) loses, and the Mac's name stays everywhere.
#[test]
fn a_rename_on_the_mac_after_the_restore_beats_the_phones_older_one() {
    let mut w = World::new("rename", 1, 1);
    let backup = w.backup();
    rename(w.phone(0), "Note 0", "The phone's name");
    w.sync(0);
    w.restore(&backup);
    rename(w.mac(), "Note 0", "The Mac's name");
    w.mac_sync();
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    assert_eq!(notes(w.mac())[0].0, "The Mac's name");
    w.assert_agree();
}

/// Deleted on the phone after the backup, edited on the Mac after the
/// restore: the edit stays (an edit never loses to a delete).
#[test]
fn a_note_edited_on_the_mac_after_the_restore_stays_though_the_phone_deleted_it() {
    let mut w = World::new("delete-edit", 2, 1);
    let backup = w.backup();
    delete(w.phone(0), "Note 0");
    w.sync(0);
    w.restore(&backup);
    edit(w.mac(), "Note 0", "edited on the Mac after the restore");
    w.mac_sync();
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    assert!(texts(w.mac()).iter().any(|t| t == "edited on the Mac after the restore"));
    w.assert_agree();
}

/// Deleted on the phone after the backup, not touched since: the delete
/// goes again, and the note is gone everywhere.
#[test]
fn a_delete_the_restore_lost_is_sent_again() {
    let mut w = World::new("delete", 2, 1);
    let backup = w.backup();
    delete(w.phone(0), "Note 0");
    w.sync(0);
    w.restore(&backup);
    assert_eq!(notes(w.mac()).len(), 2, "back on the Mac");
    w.sync(0);
    w.settle();
    assert_eq!(notes(w.mac()).iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), ["Note 1"]);
    w.assert_agree();
}

/// Two phones restating at once, both having edited the same block after
/// the backup: both versions are kept (as before the restore), the same
/// text on both is one block, not a twin, and all agree.
#[test]
fn two_phones_restating_at_once_keep_both_versions_and_no_twin_for_the_same_text() {
    let mut w = World::new("two", 2, 2);
    let backup = w.backup();
    edit(w.phone(0), "Note 0", "the first phone's words");
    edit(w.phone(1), "Note 0", "the second phone's words");
    edit(w.phone(0), "Note 1", "the same words");
    edit(w.phone(1), "Note 1", "the same words");
    rename(w.phone(0), "Note 1", "Renamed by the first phone");
    w.settle();
    let before = notes(w.mac());
    let note0 = &before.iter().find(|n| n.0 == "Note 0").unwrap().1;
    assert!(note0.iter().any(|t| t.contains("first")) && note0.iter().any(|t| t.contains("second")), "{note0:?}");
    assert_eq!(before.iter().find(|n| n.0 == "Renamed by the first phone").unwrap().1, ["the same words"]);
    w.restore(&backup);
    // Both at once: each pulls before the other's restatement is in.
    let (a, b) = (w.sync(0), w.sync(1));
    assert_eq!((a.started_over, b.started_over), (Some(StartOver::WentBack), Some(StartOver::WentBack)));
    let mut events = Vec::new();
    for _ in 0..4 {
        events.extend(w.sync(0).events);
        events.extend(w.sync(1).events);
        w.mac_sync();
    }
    // Sent again, the rename the second phone had applied is the same
    // title at the same clock there: nothing to say, and no new twin.
    let said: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, learning_skills_sync::Event::TitleDropped { .. } | learning_skills_sync::Event::Conflict { .. }))
        .collect();
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(notes(w.mac()), before, "as before the restore: nothing lost, nothing doubled");
    w.assert_agree();
}

/// A crash after the start over is written down (a), or after the log
/// was read again (b): the next sync finishes it, and nothing is doubled.
#[test]
fn a_crash_during_the_start_over_is_finished_by_the_next_sync() {
    for at in [Crash::AfterStartOver, Crash::AfterRestatePull] {
        let mut w = World::new(&format!("crash-{at:?}"), 2, 1);
        let backup = w.backup();
        add_note(w.phone(0), "From the phone", "after the backup");
        edit(w.phone(0), "Note 1", "edited after the backup");
        w.sync(0);
        let before = notes(w.phone(0));
        w.restore(&backup);
        assert!(matches!(sync_once_with(w.phone(0), &w.t(0), Some(at)), Err(learning_skills_sync::SyncError::Crashed)), "{at:?}");
        w.sync(0);
        w.settle();
        assert_eq!(notes(w.phone(0)), before, "{at:?}");
        w.assert_agree();
    }
}

/// The cost: of 20 notes, the 2 the phone changed after the backup are
/// sent; the hub already has the others as they are.
#[test]
fn only_the_notes_that_differ_are_sent() {
    let mut w = World::new("cost", 20, 1);
    let backup = w.backup();
    edit(w.phone(0), "Note 3", "changed after the backup");
    edit(w.phone(0), "Note 7", "changed after the backup too");
    w.sync(0);
    w.restore(&backup);
    let r = w.sync(0);
    assert_eq!(r.started_over, Some(StartOver::WentBack));
    assert_eq!(r.pushed, 2, "only the two that differ");
    w.mac_sync();
    w.assert_agree();
}

/// The danger the start over is built around: the phone edited a block
/// after the backup, the Mac edits the same block after the restore. A
/// plain pull would put the Mac's body over the phone's; both versions
/// are kept instead, and the phone's other edits to that note stay.
#[test]
fn a_block_edited_on_the_phone_before_and_on_the_mac_after_the_restore_keeps_both() {
    let mut w = World::new("both-sides", 1, 1);
    edit(w.mac(), "Note 0", "first\n\nsecond");
    w.settle();
    let backup = w.backup();
    edit(w.phone(0), "Note 0", "first, from the phone\n\nsecond, from the phone");
    w.sync(0);
    w.restore(&backup);
    edit(w.mac(), "Note 0", "first, from the Mac after the restore\n\nsecond");
    w.mac_sync();
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    let t = texts(w.mac());
    for want in ["first, from the phone", "first, from the Mac after the restore", "second, from the phone"] {
        assert!(t.iter().any(|x| x.ends_with(want)), "{want:?} kept: {t:?}");
    }
    w.assert_agree();
}

/// Found by the randomised run (wide, seed 1): a note the restore lost
/// that one phone made and then edited (the edit not sent yet), and
/// another phone had pulled before the edit. Each starts over; the edit
/// mustn't be overwritten by the other phone's older copy.
#[test]
fn an_edit_on_a_note_the_restore_lost_beats_another_phones_older_copy() {
    let mut w = World::new("older-copy", 1, 2);
    let backup = w.backup();
    add_note(w.phone(0), "Made after the backup", "first words");
    let _ = sync_once_with(w.phone(0), &PushOnly(w.t(0)), None);
    edit(w.phone(0), "Made after the backup", "first words, edited");
    w.sync(1);
    assert!(texts(w.phone(1)).iter().any(|t| t == "first words"), "the second phone has the older copy");
    w.restore(&backup);
    w.settle();
    assert!(texts(w.mac()).iter().any(|t| t == "first words, edited"), "{:?}", notes(w.mac()));
    w.assert_agree();
}

/// Found by the randomised run (wide, seed 1, shrunk): a note the restore
/// lost, made and then deleted on one phone (the delete not sent yet),
/// and pulled by another phone before the delete. The second phone's
/// copy is the very version the delete was made over, so the delete
/// stands: the note doesn't come back.
#[test]
fn a_delete_by_the_phone_that_made_the_note_stands_over_another_phones_copy() {
    let mut w = World::new("delete-own", 1, 2);
    let backup = w.backup();
    add_note(w.phone(0), "Made, then deleted", "short-lived");
    let _ = sync_once_with(w.phone(0), &PushOnly(w.t(0)), None);
    delete(w.phone(0), "Made, then deleted");
    w.sync(1);
    assert!(texts(w.phone(1)).iter().any(|t| t == "short-lived"), "the second phone has it");
    w.restore(&backup);
    w.settle();
    assert!(!texts(w.mac()).iter().any(|t| t == "Made, then deleted"), "{:?}", notes(w.mac()));
    w.assert_agree();
}

/// Found by the randomised run (wide, seed 3): a phone's round cut after
/// its push (so `acked` waits for the pull), the Mac restored, and the
/// other phone's changes taking the log past that number. The first
/// phone's next push mustn't move `acked` onto the restored log's numbers
/// before its pull has checked the old one: the hub lost what it pushed.
#[test]
fn a_push_after_the_restore_doesnt_hide_what_the_hub_lost() {
    let mut w = World::new("acked-first", 1, 2);
    let backup = w.backup();
    for i in 0..3 {
        add_note(w.phone(0), &format!("Lost {i}"), &format!("lost words {i}"));
    }
    let _ = sync_once_with(w.phone(0), &PushOnly(w.t(0)), None);
    w.restore(&backup);
    for i in 0..10 {
        add_note(w.phone(1), &format!("Other {i}"), &format!("other words {i}"));
    }
    w.sync(1);
    add_note(w.phone(0), "After", "after words");
    let r = w.sync(0);
    assert_eq!(r.started_over, Some(StartOver::WentBack), "{r:?}");
    w.settle();
    for i in 0..3 {
        assert!(texts(w.mac()).iter().any(|t| *t == format!("lost words {i}")), "{:?}", notes(w.mac()));
    }
    w.assert_agree();
}

/// Refuses its first `n` pulls as a hub's error would (`Permanent`),
/// then passes everything on.
struct RefusesPulls(HttpTransport, std::cell::Cell<u32>);

impl Transport for RefusesPulls {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.pull_from(&learning_skills_sync::Cursor { after, ..Default::default() }, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        if self.1.get() > 0 {
            self.1.set(self.1.get() - 1);
            return Err(TransportError::Permanent("refused".into()));
        }
        self.0.pull_from(from, limit)
    }
}

/// As above, with the round's first pull refused: the push still goes,
/// but it mustn't move `acked` on, since no pull has checked the old one.
#[test]
fn a_push_after_a_refused_pull_doesnt_hide_what_the_hub_lost() {
    let mut w = World::new("acked-refused", 1, 2);
    let backup = w.backup();
    for i in 0..3 {
        add_note(w.phone(0), &format!("Lost {i}"), &format!("lost words {i}"));
    }
    let _ = sync_once_with(w.phone(0), &PushOnly(w.t(0)), None);
    w.restore(&backup);
    for i in 0..10 {
        add_note(w.phone(1), &format!("Other {i}"), &format!("other words {i}"));
    }
    w.sync(1);
    add_note(w.phone(0), "After", "after words");
    let _ = sync_once_with(w.phone(0), &RefusesPulls(w.t(0), std::cell::Cell::new(2)), None);
    let r = w.sync(0);
    assert_eq!(r.started_over, Some(StartOver::WentBack), "{r:?}");
    w.settle();
    for i in 0..3 {
        assert!(texts(w.mac()).iter().any(|t| *t == format!("lost words {i}")), "{:?}", notes(w.mac()));
    }
    w.assert_agree();
}

/// Stores the push, then loses the hub's answer (the connection cut after
/// the hub did it).
struct LosesPushAnswer(HttpTransport);

impl Transport for LosesPushAnswer {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)?;
        Err(TransportError::Offline)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull(after, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull_from(from, limit)
    }
}

/// Found by the randomised run (wide, seed 13): a phone's start over cut
/// short (a crash part way, or its push's answer lost), then an edit
/// there, while the other phone sends the lost note again first. The
/// edit reaches everyone.
#[test]
fn an_edit_after_a_start_over_cut_short_reaches_everyone() {
    for cut in ["start", "read", "answer"] {
        let mut w = World::new(&format!("cut-{cut}"), 1, 2);
        let backup = w.backup();
        add_note(w.phone(1), "Shared", "first words");
        w.sync(1);
        w.sync(0);
        w.restore(&backup);
        let r = match cut {
            "start" => sync_once_with(w.phone(0), &w.t(0), Some(Crash::AfterStartOver)),
            "read" => sync_once_with(w.phone(0), &w.t(0), Some(Crash::AfterRestatePull)),
            _ => sync_once_with(w.phone(0), &LosesPushAnswer(w.t(0)), None),
        };
        assert!(r.is_err(), "{cut}: {r:?}");
        edit(w.phone(0), "Shared", "edited after the cut");
        w.sync(1);
        w.settle();
        assert!(texts(w.mac()).iter().any(|t| t == "edited after the cut"), "{cut}: {:?}", notes(w.mac()));
        w.assert_agree();
    }
}

/// Pulls, never pushes (the connection drops at the push).
struct PullOnly(HttpTransport);

impl Transport for PullOnly {
    fn push(&self, _: &[Change]) -> Result<PushResult, TransportError> {
        Err(TransportError::Offline)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull(after, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull_from(from, limit)
    }
}

/// Found by the randomised run (wide, seed 13): a phone's start over
/// queued a lost note's creation with its first id, and the push stopped
/// before it went. An edit there then mustn't go into that creation: the
/// other phone sends the same creation (the same id) first, and the hub
/// keeps only one, so the edit would be dropped as a repeat.
#[test]
fn an_edit_to_a_creation_sent_again_goes_as_a_change_of_its_own() {
    let mut w = World::new("resent-creation", 1, 2);
    let backup = w.backup();
    for i in 0..110 {
        add_note(w.phone(1), &format!("N {i}"), &format!("words {i}"));
    }
    add_note(w.phone(1), "Shared", "first words");
    w.sync(1);
    w.sync(0);
    w.restore(&backup);
    let r = sync_once_with(w.phone(0), &PullOnly(w.t(0)), None);
    assert!(r.is_err(), "{r:?}");
    edit(w.phone(0), "Shared", "edited after the cut");
    w.sync(1);
    w.settle();
    assert!(texts(w.mac()).iter().any(|t| t == "edited after the cut"), "{:?}", notes(w.mac()).iter().find(|(t, _)| t == "Shared"));
    w.assert_agree();
}

/// Each note's title and slug, by title.
fn slugs(conn: &Connection) -> Vec<(String, String)> {
    let mut stmt = conn.prepare("SELECT title, slug FROM cards ORDER BY title").unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

/// Found by the randomised run (wide, seed 26): a note the restore lost,
/// deleted on one phone (after it had it) while another phone sends the
/// lost note again. Every device gets its creation before its delete,
/// and no device makes a stand-in for a note it hasn't seen (a slug of
/// its own): the delete stands everywhere, and every slug agrees.
#[test]
fn a_delete_of_a_note_the_restore_lost_goes_after_its_creation() {
    let mut w = World::new("lost-then-deleted", 1, 3);
    let backup = w.backup();
    add_note(w.phone(0), "Made after the backup", "short-lived");
    w.sync(0);
    w.sync(1);
    w.restore(&backup);
    delete(w.phone(1), "Made after the backup");
    w.sync(1);
    w.sync(0);
    w.settle();
    assert!(!texts(w.mac()).iter().any(|t| t == "Made after the backup"), "{:?}", notes(w.mac()));
    for i in 0..3 {
        assert_eq!(slugs(w.phone(i)), slugs(w.mac()), "phone {i}");
    }
    w.assert_agree();
}

/// The same, the other way round: the phone that has the note reads the
/// other's delete while it starts over, and keeps an edit made after the
/// restore; its body goes after the note's creation.
#[test]
fn an_edit_kept_over_a_delete_of_a_lost_note_goes_after_its_creation() {
    let mut w = World::new("lost-edited-deleted", 1, 3);
    let backup = w.backup();
    add_note(w.phone(0), "Made after the backup", "first words");
    w.sync(0);
    w.sync(1);
    w.restore(&backup);
    edit(w.phone(0), "Made after the backup", "edited after the restore");
    delete(w.phone(1), "Made after the backup");
    w.sync(1);
    w.sync(0);
    w.settle();
    assert!(texts(w.mac()).iter().any(|t| t == "edited after the restore"), "{:?}", notes(w.mac()));
    for i in 0..3 {
        assert_eq!(slugs(w.phone(i)), slugs(w.mac()), "phone {i}");
    }
    w.assert_agree();
}

/// Which phones each have synced since the restore, by name.
fn synced_since(w: &World) -> Option<Vec<(String, bool)>> {
    learning_skills_net::pairing::restore_status(w.mac()).unwrap().map(|s| s.devices.into_iter().map(|d| (d.name, d.synced_since)).collect())
}

/// The Mac's Sync card after a restore (hub-went-back.md §3): which
/// devices have synced since and which haven't, from the hub's own record
/// of the "start over" it told each. Nothing before a restore; a second
/// restore starts the list again; dismissed, it's gone.
#[test]
fn the_mac_knows_which_devices_have_synced_since_the_restore() {
    let mut w = World::new("card", 1, 2);
    assert_eq!(synced_since(&w), None, "no restore yet");
    let backup = w.backup();
    add_note(w.phone(0), "After", "words");
    w.sync(0);
    w.sync(1);
    assert_eq!(synced_since(&w), None, "syncing as usual says nothing");
    w.restore(&backup);
    w.sync(0);
    let names: Vec<String> = learning_skills_net::pairing::list(w.mac()).unwrap().into_iter().map(|d| d.name).collect();
    assert_eq!(synced_since(&w), Some(vec![(names[0].clone(), true), (names[1].clone(), false)]));
    w.sync(1);
    assert_eq!(synced_since(&w), Some(vec![(names[0].clone(), true), (names[1].clone(), true)]));
    // Another restore: the list starts again.
    let second = w.backup();
    add_note(w.phone(1), "After the second", "more");
    w.sync(1);
    w.sync(0);
    w.restore(&second);
    w.sync(1);
    assert_eq!(synced_since(&w), Some(vec![(names[0].clone(), false), (names[1].clone(), true)]));
    learning_skills_net::pairing::dismiss_restore_status(w.mac()).unwrap();
    assert_eq!(synced_since(&w), None);
}

/// Each study session here: its name, whether it ended, and its visits'
/// keys, by name.
fn sessions(conn: &Connection) -> Vec<(String, bool, Vec<String>)> {
    let mut out: Vec<(String, bool, Vec<String>)> = learning_skills_store::study::load_sessions(conn)
        .unwrap()
        .into_iter()
        .map(|s| {
            let mut keys: Vec<String> =
                conn.prepare("SELECT key FROM study_items WHERE session = ?").unwrap().query_map([s.id], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            keys.sort();
            (s.name, s.ended.is_some(), keys)
        })
        .collect();
    out.sort();
    out
}

/// Study sessions aren't notes, but the restore loses them the same way:
/// a session started after the backup, and what was done to one the
/// backup has (ended since, or a note visited since), go again from the
/// phone that owns them, and every device ends with them whole.
#[test]
fn a_phones_study_sessions_the_restore_lost_go_again() {
    use learning_skills_store::study::{add_study_item_in, end_session_in, start_session_in};
    let mut w = World::new("sessions", 1, 2);
    let older = start_session_in(w.phone(0), "SYNC TEST older", 1_000).unwrap();
    add_study_item_in(w.phone(0), older, 1_001, "note", "n1", "Note 0").unwrap();
    let open = start_session_in(w.phone(0), "SYNC TEST open", 1_500).unwrap();
    w.sync(0);
    w.mac_sync();
    let backup = w.backup();
    // Each loses one thing only: its end (a newer rev), its visit, or
    // the whole of it.
    end_session_in(w.phone(0), older, 1_003).unwrap();
    // Only a visit since (a visit doesn't change a session's rev).
    add_study_item_in(w.phone(0), open, 1_501, "note", "n2", "Note 1").unwrap();
    start_session_in(w.phone(0), "SYNC TEST newer", 2_000).unwrap();
    w.sync(0);
    w.mac_sync();
    w.restore(&backup);
    w.settle();
    let want = vec![
        ("SYNC TEST newer".to_string(), false, vec![]),
        ("SYNC TEST older".to_string(), true, vec!["n1".to_string()]),
        ("SYNC TEST open".to_string(), false, vec!["n2".to_string()]),
    ];
    assert_eq!(sessions(w.phone(0)), want, "the phone that owns them");
    assert_eq!(sessions(w.mac()), want, "the Mac");
    assert_eq!(sessions(w.phone(1)), want, "the other phone");
    w.assert_agree();
}

fn png(c: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(12, 7, image::Rgba([c, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A phone with its own folder (so with pictures), paired with the Mac.
fn phone_on_disk(w: &mut World, name: &str) -> usize {
    let dir = w.dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = open_at(&dir.join("library.db")).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(&w.lib_id)).unwrap();
    let server = w.server.as_ref().unwrap();
    let token = pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), name, name).unwrap().token;
    w.phones.push(conn);
    w.tokens.push(token);
    w.phones.len() - 1
}

/// A note `title` showing picture `name`.
fn picture_note(conn: &Connection, title: &str, name: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title.to_string(), None);
    lib.get_mut(id).unwrap().blocks = from_markdown(&format!("![]({name})"));
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

/// A restore of the Mac's folder (its library and its pictures) loses
/// a picture sent since the backup. The phone that has it, starting
/// over, sends it again with the note it sent again, so it reaches the
/// Mac and the other phone, once however many notes show it; a picture
/// the Mac kept isn't sent again.
#[test]
fn a_picture_the_restore_lost_goes_again_with_its_note() {
    let mut w = World::new("pictures", 0, 0);
    let (a, b) = (phone_on_disk(&mut w, "Phone A"), phone_on_disk(&mut w, "Phone B"));
    let kept = learning_skills_store::assets::add(w.phone(a), &png(10), "png", None).unwrap();
    picture_note(w.phone(a), "SYNC TEST kept", &kept);
    w.sync(a);
    let backup = w.backup();
    let lost = learning_skills_store::assets::add(w.phone(a), &png(200), "png", None).unwrap();
    picture_note(w.phone(a), "SYNC TEST lost", &lost);
    picture_note(w.phone(a), "SYNC TEST lost too", &lost);
    assert_eq!(w.sync(a).files.uploaded, std::slice::from_ref(&lost));
    let on_mac = w.dir.join("assets").join(&lost);
    assert!(on_mac.is_file());
    w.restore(&backup);
    std::fs::remove_file(&on_mac).unwrap();

    let r = w.sync(a);
    assert!(r.started_over.is_some(), "{r:?}");
    assert_eq!(r.files.uploaded, std::slice::from_ref(&lost), "only the lost one goes again");
    assert_eq!(std::fs::read(&on_mac).unwrap(), png(200));
    w.settle();
    let at_b = w.dir.join("Phone B").join("assets").join(&lost);
    assert_eq!(std::fs::read(&at_b).unwrap(), png(200), "the other phone has it");
    let _ = b;
}

/// Paired with the hub at `w`'s Mac, as a phone would: its token, and the
/// hub's id.
fn pair_with(w: &World, name: &str) -> (String, String) {
    let server = w.server.as_ref().unwrap();
    let p = pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), name, name).unwrap();
    (p.token, p.hub_id)
}

fn transport_to(w: &World, token: &str) -> HttpTransport {
    HttpTransport::new(&format!("127.0.0.1:{}", w.server.as_ref().unwrap().port), token)
}

/// Says which calls a round made, in order.
struct Calls(HttpTransport, std::cell::RefCell<Vec<&'static str>>);

impl Transport for Calls {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.1.borrow_mut().push("push");
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.1.borrow_mut().push("pull");
        self.0.pull(after, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.1.borrow_mut().push("pull");
        self.0.pull_from(from, limit)
    }
}

/// Test 4 (hub-went-back.md): a phone paired with another hub (a new
/// Mac) reads it from its start, and what that hub lacks goes to it: the
/// notes it had, and an edit not yet sent, after its note's creation.
/// Only what faces the hub is forgotten; nothing of the phone's own.
#[test]
fn a_phone_paired_with_another_hub_brings_it_its_notes_and_a_waiting_edit() {
    let w = World::new("first-mac", 2, 1);
    let (_, first_hub) = pair_with(&w, "Phone 0 again");
    learning_skills_sync::paired_with(w.phone(0), &first_hub).unwrap();
    edit(w.phone(0), "Note 1", "edited before the move");

    let other = World::new("second-mac", 0, 0);
    let (token, hub_id) = pair_with(&other, "Phone 0");
    assert_ne!(hub_id, first_hub);
    assert!(learning_skills_sync::paired_with(w.phone(0), &hub_id).unwrap(), "another hub: start over");
    let t = Calls(transport_to(&other, &token), Default::default());
    let r = sync_once(w.phone(0), &t).unwrap();
    assert!(r.restated > 0, "{r:?}");
    // Read from its start before anything goes to it (not after a push
    // the new hub couldn't place).
    assert_eq!(t.1.borrow().first(), Some(&"pull"), "{:?}", t.1.borrow());
    other.settle();
    other.mac_sync();
    assert_eq!(notes(other.mac()), notes(w.phone(0)), "the new Mac has the phone's notes");
    assert!(texts(other.mac()).iter().any(|t| t == "edited before the move"), "{:?}", notes(other.mac()));
    let waiting: i64 = w.phone(0).query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap();
    assert_eq!(waiting, 0);
}

/// Test 5: paired again with the same hub, nothing is forgotten: the
/// cursor stays, nothing is pulled again, and an edit waiting still goes.
#[test]
fn a_phone_paired_again_with_the_same_hub_keeps_its_place() {
    let w = World::new("same-mac", 2, 1);
    let (_, hub) = pair_with(&w, "Phone 0 first");
    learning_skills_sync::paired_with(w.phone(0), &hub).unwrap();
    let cursor = learning_skills_store::read_meta_in(w.phone(0), log::META_CURSOR);
    edit(w.phone(0), "Note 1", "edited before pairing again");
    let (token, again) = pair_with(&w, "Phone 0 second");
    assert_eq!(again, hub);
    assert!(!learning_skills_sync::paired_with(w.phone(0), &again).unwrap());
    assert_eq!(learning_skills_store::read_meta_in(w.phone(0), log::META_CURSOR), cursor);
    let r = sync_once(w.phone(0), &transport_to(&w, &token)).unwrap();
    assert!(r.started_over.is_none() && r.restated == 0, "{r:?}");
    assert_eq!(r.pushed, 1, "{r:?}");
    w.mac_sync();
    assert!(texts(w.mac()).iter().any(|t| t == "edited before pairing again"));
}

// AI access (0a) and a Mac that went back: a lock the restore lost is
// sent again by the device that set it, as it was made (its mark, level,
// clock and covers), so the add-wins rule decides as it did before; and
// on that device the note is never open to its AI in between.

use learning_skills_store::ai_marks::{AiLevel, ai_level_in, set_ai_level_in};

fn uid_of(conn: &Connection, title: &str) -> String {
    conn.query_row("SELECT uid FROM note_sync WHERE title = ?", [title], |r| r.get(0)).unwrap()
}

/// A phone's transport that checks, at every push and pull of its sync,
/// that `uid` reads as `level` on the phone.
struct Watch<'a> {
    t: HttpTransport,
    conn: &'a Connection,
    uid: String,
    level: AiLevel,
    calls: std::cell::Cell<u32>,
}

impl Watch<'_> {
    fn check(&self) {
        self.calls.set(self.calls.get() + 1);
        assert_eq!(ai_level_in(self.conn, &self.uid).unwrap(), self.level, "open to this device's AI in between (call {})", self.calls.get());
    }
}

impl Transport for Watch<'_> {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.check();
        let r = self.t.push(changes);
        self.check();
        r
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.check();
        let r = self.t.pull(after, limit);
        self.check();
        r
    }
    fn pull_from(&self, cursor: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.check();
        let r = self.t.pull_from(cursor, limit);
        self.check();
        r
    }
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        self.t.reads_ai_access()
    }
    fn reads_chats(&self) -> Result<bool, TransportError> {
        self.t.reads_chats()
    }
}

fn ai_access_ops(w: &World, mark: Option<&str>) -> usize {
    w.hub_log().iter().filter(|c| matches!(&c.op, learning_skills_store::change::Op::NoteAiAccessSet { mark: m, .. } if mark.is_none_or(|x| x == m))).count()
}

#[test]
fn a_lock_the_restore_lost_is_set_again_everywhere_and_never_open_on_the_device_that_set_it() {
    let mut w = World::new("ai-lock", 2, 2);
    let backup = w.backup();
    let uid = uid_of(w.phone(0), "Note 0");
    let lock = set_ai_level_in(w.phone(0), &uid, AiLevel::Locked).unwrap();
    w.settle();
    for conn in [w.phone(0), w.phone(1), w.mac()] {
        assert_eq!(ai_level_in(conn, &uid).unwrap(), AiLevel::Locked);
    }
    w.restore(&backup);
    assert_eq!(ai_level_in(w.mac(), &uid).unwrap(), AiLevel::None, "the restore lost the lock");
    assert_eq!(ai_access_ops(&w, None), 0);

    // The other phone starts over first: it keeps the lock it pulled.
    assert_eq!(w.sync(1).started_over, Some(StartOver::WentBack));
    assert_eq!(ai_level_in(w.phone(1), &uid).unwrap(), AiLevel::Locked);
    // The phone that set it: locked at every step of its start over.
    let watch = Watch { t: w.t(0), conn: w.phone(0), uid: uid.clone(), level: AiLevel::Locked, calls: 0.into() };
    let r = sync_once(w.phone(0), &watch).unwrap();
    assert_eq!(r.started_over, Some(StartOver::WentBack));
    assert!(watch.calls.get() >= 4, "watched: {}", watch.calls.get());
    let learning_skills_store::change::Op::NoteAiAccessSet { mark, .. } = &lock.op else { unreachable!() };
    assert_eq!(ai_access_ops(&w, Some(mark)), 1, "sent again once, the same mark");
    let sent = w.hub_log().into_iter().find(|c| matches!(&c.op, learning_skills_store::change::Op::NoteAiAccessSet { .. })).unwrap();
    assert_eq!((sent.hlc.as_str(), &sent.op), (lock.hlc.as_str(), &lock.op), "as it was made: its clock, level and covers");
    w.settle();
    for (who, conn) in [("phone 0", w.phone(0)), ("phone 1", w.phone(1)), ("the Mac", w.mac())] {
        assert_eq!(ai_level_in(conn, &uid).unwrap(), AiLevel::Locked, "{who}");
    }
    assert_eq!(ai_access_ops(&w, None), 1, "nothing doubled");
    w.assert_agree();
}

#[test]
fn a_lock_and_its_unlock_both_lost_come_back_as_an_unlock() {
    let mut w = World::new("ai-unlock", 1, 1);
    let backup = w.backup();
    let uid = uid_of(w.phone(0), "Note 0");
    set_ai_level_in(w.phone(0), &uid, AiLevel::Locked).unwrap();
    let unlock = set_ai_level_in(w.phone(0), &uid, AiLevel::None).unwrap();
    w.settle();
    w.restore(&backup);
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    assert_eq!(ai_access_ops(&w, None), 2, "the lock and the unlock");
    let sent = w.hub_log().into_iter().find(|c| c.id != unlock.id && matches!(&c.op, learning_skills_store::change::Op::NoteAiAccessSet { level, .. } if level == "none")).unwrap();
    assert_eq!(sent.op, unlock.op, "the unlock covers the same lock");
    assert_eq!(ai_level_in(w.mac(), &uid).unwrap(), AiLevel::None);
    assert_eq!(ai_level_in(w.phone(0), &uid).unwrap(), AiLevel::None);
}

#[test]
fn an_unlock_sent_again_never_opens_a_lock_made_elsewhere_after_the_restore() {
    let mut w = World::new("ai-race", 1, 2);
    let backup = w.backup();
    let uid = uid_of(w.phone(0), "Note 0");
    set_ai_level_in(w.phone(0), &uid, AiLevel::Locked).unwrap();
    set_ai_level_in(w.phone(0), &uid, AiLevel::None).unwrap();
    w.settle();
    w.restore(&backup);
    // After the restore, the other phone locks it (it saw phone 0's
    // marks, so its lock covers them; the Mac locks it too, seeing none).
    assert_eq!(w.sync(1).started_over, Some(StartOver::WentBack));
    set_ai_level_in(w.mac(), &uid, AiLevel::Locked).unwrap();
    w.mac_sync();
    // Phone 0's unlock, sent again, covers only what it saw: the Mac's
    // lock stands, on every device. Fail closed.
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    for (who, conn) in [("phone 0", w.phone(0)), ("phone 1", w.phone(1)), ("the Mac", w.mac())] {
        assert_eq!(ai_level_in(conn, &uid).unwrap(), AiLevel::Locked, "{who}");
    }
}

// Chats (8a) and a Mac that went back: each device sends again what it
// wrote that the log lost (a chat's creation, its lines by their first
// ids, a rename, a delete), never a line another device wrote, nor a
// chat held back or never sent.

use learning_skills_store::chat::{self, ChatLine, Sending};

const DONE: Sending = Sending { open_from: None, providers: &[] };

/// Every device's chats converted for sync.
fn chats_on(w: &World) {
    for conn in w.phones.iter().chain(w.mac.iter()) {
        chat::migrate_chat_sync(conn).unwrap();
    }
}

/// A new chat on phone `i`, saved and sent: its id here.
fn new_chat(w: &mut World, i: usize, title: &str, lines: &[ChatLine]) -> i64 {
    let with: Vec<(Option<String>, ChatLine)> = lines.iter().map(|l| (None, l.clone())).collect();
    chat::save_and_send_chat_in(&mut w.phones[i], None, title, &with, &[], 2, &DONE).unwrap().0
}

/// Lines added to chat `uid` on phone `i`, sent.
fn add_lines(w: &mut World, i: usize, uid: &str, more: &[ChatLine]) {
    let id = chat_id(&w.phones[i], uid);
    let mut with: Vec<(Option<String>, ChatLine)> = chat::load_chat_lines_in(&w.phones[i], id).unwrap();
    with.extend(more.iter().map(|l| (None, l.clone())));
    let title = chat::list_chats_in(&w.phones[i]).unwrap().into_iter().find(|c| c.id == id).unwrap().title;
    chat::save_and_send_chat_in(&mut w.phones[i], Some(id), &title, &with, &[], 3, &DONE).unwrap();
}

fn chat_uid(conn: &Connection, id: i64) -> String {
    conn.query_row("SELECT uid FROM chats WHERE id = ?", [id], |r| r.get(0)).unwrap()
}

fn chat_id(conn: &Connection, uid: &str) -> i64 {
    conn.query_row("SELECT id FROM chats WHERE uid = ?", [uid], |r| r.get(0)).unwrap()
}

/// Chat `uid` as a device shows it: (title, lines in order, deleted).
fn chat_here(conn: &Connection, uid: &str) -> Option<(String, Vec<String>, bool)> {
    let (id, title, deleted): (i64, String, i64) =
        conn.query_row("SELECT id, title, deleted FROM chats WHERE uid = ?", [uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
    let lines = chat::load_chat_lines_in(conn, id).unwrap().into_iter().map(|(_, l)| l.text).collect();
    Some((title, lines, deleted == 1))
}

/// The chat ops in the hub's log for chat `uid`: (creations, each line's
/// parts by line uid, renames, deletes).
fn chat_ops(w: &World, uid: &str) -> (usize, std::collections::BTreeMap<String, Vec<u32>>, usize, usize) {
    use learning_skills_store::change::Op;
    let (mut made, mut lines, mut renamed, mut deleted) = (0, std::collections::BTreeMap::<String, Vec<u32>>::new(), 0, 0);
    for c in w.hub_log() {
        match &c.op {
            Op::ChatCreated { uid: u, .. } if u == uid => made += 1,
            Op::ChatLineAdded { uid: l, chat_uid, part, .. } if chat_uid == uid => lines.entry(l.clone()).or_default().push(*part),
            Op::ChatRenamed { uid: u, .. } if u == uid => renamed += 1,
            Op::ChatDeleted { uid: u, .. } if u == uid => deleted += 1,
            _ => {}
        }
    }
    (made, lines, renamed, deleted)
}

#[test]
fn a_chat_the_restore_lost_comes_back_whole_with_each_line_once() {
    let mut w = World::new("chat-lost", 1, 2);
    chats_on(&w);
    w.settle();
    let backup = w.backup();
    // Begun on phone 0 after the backup, with a line long enough to go in
    // parts; phone 1 adds a line; phone 0 renames it.
    let long = format!("SYNC TEST long {}", "x".repeat(learning_skills_store::change::CHAT_PART_MAX + 10));
    let id = new_chat(&mut w, 0, "", &[ChatLine::new("user", "SYNC TEST asked on phone 0"), ChatLine::new("assistant", &long)]);
    let uid = chat_uid(w.phone(0), id);
    w.settle();
    add_lines(&mut w, 1, &uid, &[ChatLine::new("user", "SYNC TEST asked on phone 1")]);
    w.settle();
    chat::rename_chat_in(w.phone(0), id, "SYNC TEST renamed on phone 0").unwrap();
    w.settle();
    let whole = chat_here(w.phone(0), &uid).unwrap();
    assert_eq!(whole.1.len(), 3);
    assert_eq!(chat_here(w.mac(), &uid).as_ref(), Some(&whole), "the Mac had it all");

    w.restore(&backup);
    assert_eq!(chat_here(w.mac(), &uid), None, "the restore lost the chat");
    for i in [1, 0] {
        assert_eq!(w.sync(i).started_over, Some(StartOver::WentBack), "phone {i}");
    }
    w.settle();
    for (who, conn) in [("phone 0", w.phone(0)), ("phone 1", w.phone(1)), ("the Mac", w.mac())] {
        let (title, lines, deleted) = chat_here(conn, &uid).unwrap_or_else(|| panic!("{who}: no chat"));
        assert_eq!((title.as_str(), deleted), ("SYNC TEST renamed on phone 0", false), "{who}");
        let mut lines = lines;
        lines.sort();
        let mut want = whole.1.clone();
        want.sort();
        assert_eq!(lines, want, "{who}: every line, once");
    }
    let (made, lines, renamed, deleted) = chat_ops(&w, &uid);
    assert_eq!((made, renamed, deleted), (1, 1, 0), "the creation and the rename, once each");
    assert_eq!(lines.len(), 3, "three lines");
    for (line, parts) in &lines {
        let mut p = parts.clone();
        p.sort();
        p.dedup();
        assert_eq!(&p, parts, "line {line}: no part twice");
    }
    assert!(lines.values().any(|p| p.len() > 1), "the long line went in its parts");
    w.assert_agree();
}

#[test]
fn a_chat_delete_the_restore_lost_is_sent_again() {
    let mut w = World::new("chat-delete", 1, 1);
    chats_on(&w);
    let id = new_chat(&mut w, 0, "SYNC TEST to delete", &[ChatLine::new("user", "SYNC TEST one line")]);
    let uid = chat_uid(w.phone(0), id);
    w.settle();
    let backup = w.backup();
    chat::delete_chat_in(&mut w.phones[0], id).unwrap();
    w.settle();
    assert!(chat_here(w.mac(), &uid).unwrap().2, "deleted on the Mac");
    w.restore(&backup);
    assert!(!chat_here(w.mac(), &uid).unwrap().2, "the restore brought it back");
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    assert!(chat_here(w.mac(), &uid).unwrap().2, "deleted again on the Mac");
    assert_eq!(chat_ops(&w, &uid).3, 1, "the delete, once");
}

#[test]
fn a_chat_held_back_or_never_sent_stays_unsent_through_a_start_over() {
    let mut w = World::new("chat-held", 1, 1);
    chats_on(&w);
    let backup = w.backup();
    let sent = new_chat(&mut w, 0, "SYNC TEST sent", &[ChatLine::new("user", "SYNC TEST sent line")]);
    let with = [(None, ChatLine::new("user", "SYNC TEST kept here"))];
    let unsent = chat::save_chat_lines_in(&mut w.phones[0], None, "SYNC TEST never sent", &with, &[], 2).unwrap().0;
    let held = chat::save_chat_lines_in(&mut w.phones[0], None, "SYNC TEST held", &with, &[], 2).unwrap().0;
    w.phone(0).execute("UPDATE chat_lines SET sent = 2 WHERE chat_id = ?", [held]).unwrap();
    w.settle();
    w.restore(&backup);
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.settle();
    assert!(chat_here(w.mac(), &chat_uid(w.phone(0), sent)).is_some(), "the sent one is back");
    for id in [unsent, held] {
        let uid = chat_uid(w.phone(0), id);
        assert_eq!(chat_here(w.mac(), &uid), None, "never sent by a start over");
        assert_eq!(chat_ops(&w, &uid).1.len(), 0);
    }
}

/// A phone that never syncs again after the restore: what it wrote and
/// locked is still put back, by the phone that has it.
#[test]
fn a_lock_and_a_line_from_a_phone_that_never_comes_back_are_put_back_by_the_other() {
    let mut w = World::new("gone-phone", 1, 2);
    chats_on(&w);
    let id = new_chat(&mut w, 0, "SYNC TEST shared", &[ChatLine::new("user", "SYNC TEST from phone 0")]);
    let chat = chat_uid(w.phone(0), id);
    w.settle();
    let backup = w.backup();
    let uid = uid_of(w.phone(1), "Note 0");
    set_ai_level_in(w.phone(1), &uid, AiLevel::Locked).unwrap();
    add_lines(&mut w, 1, &chat, &[ChatLine::new("user", "SYNC TEST from phone 1")]);
    w.settle();
    w.restore(&backup);
    // Phone 1 is gone (lost, wiped): only phone 0 starts over.
    assert_eq!(w.sync(0).started_over, Some(StartOver::WentBack));
    w.mac_sync();
    assert_eq!(ai_level_in(w.mac(), &uid).unwrap(), AiLevel::Locked, "phone 1's lock, put back by phone 0");
    let (_, lines, _) = chat_here(w.mac(), &chat).unwrap();
    assert!(lines.iter().any(|l| l == "SYNC TEST from phone 1"), "phone 1's line, put back by phone 0: {lines:?}");
}

/// Both phones start over at once (each reads the log before the other
/// sends): every line and mark still lands once on every device.
#[test]
fn two_phones_putting_back_the_same_chat_and_lock_at_once_double_nothing() {
    let mut w = World::new("both-at-once", 1, 2);
    chats_on(&w);
    let backup = w.backup();
    let id = new_chat(&mut w, 0, "SYNC TEST both", &[ChatLine::new("user", "SYNC TEST one"), ChatLine::new("assistant", "SYNC TEST two")]);
    let chat = chat_uid(w.phone(0), id);
    let uid = uid_of(w.phone(0), "Note 0");
    set_ai_level_in(w.phone(0), &uid, AiLevel::Locked).unwrap();
    w.settle();
    w.restore(&backup);
    // Each pulls the whole log (starting over) without pushing, then both push.
    for i in 0..2 {
        let _ = sync_once(w.phone(i), &PullOnly(w.t(i)));
    }
    for i in 0..2 {
        w.sync(i);
    }
    w.settle();
    for (who, conn) in [("phone 0", w.phone(0)), ("phone 1", w.phone(1)), ("the Mac", w.mac())] {
        let (_, lines, _) = chat_here(conn, &chat).unwrap_or_else(|| panic!("{who}"));
        assert_eq!(lines, ["SYNC TEST one", "SYNC TEST two"], "{who}: each line once");
        assert_eq!(ai_level_in(conn, &uid).unwrap(), AiLevel::Locked, "{who}");
    }
    let (_, lines, _, _) = chat_ops(&w, &chat);
    assert_eq!(lines.len(), 2);
    assert!(lines.values().all(|parts| parts.len() == 2), "both phones sent each line again: {lines:?}");
    assert_eq!(ai_access_ops(&w, None), 2, "and the lock");
    // The hub counts each line once, so a delete that saw both isn't refused.
    let here = chat_id(w.phone(1), &chat);
    chat::delete_chat_in(&mut w.phones[1], here).unwrap();
    w.settle();
    assert!(chat_here(w.mac(), &chat).unwrap().2, "deleted: the hub counted two lines, not four");
}
