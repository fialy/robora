//! Sync scenarios between devices through a hub, each rule on its own.

mod common;

use common::*;
use learning_skills_core::BlockKind;
use learning_skills_hub::testing::fake_hub;
use learning_skills_hub::{Hub, LocalTransport, SqliteStorage};
use learning_skills_sync::{Crash, Event, apply_remote};
use std::sync::{Arc, Mutex};

#[test]
fn notes_created_renamed_moved_and_deleted_reach_the_other_device() {
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let p = a.create("Parent", None, "one\n\ntwo");
    let c = a.create("Child", Some(&p), "child text");
    let q = a.create("Other", None, "");
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(b.texts(&p), ["one", "two"]);
    assert_eq!(b.parent(&c).as_deref(), Some(p.as_str()));

    a.rename(&p, "Parent!");
    a.move_to(&c, Some(&q), 0);
    a.delete(&p);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(b.title(&p), None);
    assert_eq!(b.parent(&c).as_deref(), Some(q.as_str()));
}

#[test]
fn a_new_device_gets_the_whole_library_from_the_bootstrap() {
    let hub = fake_hub(LIBRARY);
    // A library written before sync was on.
    let conn = learning_skills_store::open_in_memory().unwrap();
    let mut lib = learning_skills_core::Library::new();
    let top = lib.add_for_tests("Top", None);
    for i in 0..30 {
        lib.add_for_tests(format!("n{i}"), Some(top));
    }
    learning_skills_store::save_changes_in(&conn, &mut lib, 1).unwrap();
    learning_skills_store::log::enable_sync(&conn, Some(LIBRARY)).unwrap();
    let t = learning_skills_hub::testing::FakeTransport::new(hub.clone());
    learning_skills_sync::sync_once(&conn, &t).unwrap();
    let phone = Device::new(&hub, "Phone");
    phone.sync();
    let lib2 = phone.lib();
    assert_eq!(lib2.len(), 31);
    let top2 = lib2.roots()[0];
    let titles: Vec<String> = lib2.children(top2).iter().map(|&c| lib2.get(c).unwrap().title.text.clone()).collect();
    assert_eq!(titles, (0..30).map(|i| format!("n{i}")).collect::<Vec<_>>(), "in order");
}

#[test]
fn different_paragraphs_edited_apart_merge_into_one_note() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "first\n\nsecond\n\nthird");
    settle(&[&a, &b]);
    // Apart for a long time: many edits each, to different paragraphs.
    for i in 0..20 {
        a.edit_block(&n, 0, &format!("first, mac {i}"));
        b.edit_block(&n, 2, &format!("third, phone {i}"));
    }
    a.sync();
    let r = b.sync();
    assert!(!r.events.iter().any(|e| matches!(e, Event::Conflict { .. })), "{:?}", r.events);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(a.texts(&n), ["first, mac 19", "second", "third, phone 19"]);
}

#[test]
fn the_same_paragraph_edited_on_both_sits_side_by_side() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "shared\n\nend");
    settle(&[&a, &b]);
    a.edit_block(&n, 0, "the Mac's version");
    b.edit_block(&n, 0, "the phone's version");
    a.sync();
    let r = b.sync();
    assert!(r.events.iter().any(|e| matches!(e, Event::Conflict { uid, .. } if *uid == n)));
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    // The phone merged: its own stays in place, the Mac's right below.
    assert_eq!(a.texts(&n), ["the phone's version", "↳ also edited on Mac: the Mac's version", "end"]);
}

/// A recording's name is its block's own text, so it syncs as any text.
#[test]
fn a_recordings_name_syncs_and_two_names_are_both_kept() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "above\n\n<!-- audio: /x/a.m4a (3.5s): Lecture -->\n\nend");
    settle(&[&a, &b]);
    let clips = |d: &Device| {
        let lib = d.lib();
        let blocks = &lib.get(d.id(&n).unwrap()).unwrap().blocks;
        blocks.iter().filter(|b| matches!(&b.kind, BlockKind::Audio { src, duration_s } if src == "/x/a.m4a" && *duration_s == 3.5)).map(|b| b.clip_name().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(clips(&b), ["Lecture"]);
    a.edit_block(&n, 1, "Lecture 3");
    b.edit_block(&n, 2, "the end");
    settle(&[&a, &b]);
    assert_eq!((clips(&a), clips(&b)), (vec!["Lecture 3".to_string()], vec!["Lecture 3".to_string()]));
    assert_eq!(a.texts(&n)[2], "the end");
    a.edit_block(&n, 1, "On the Mac");
    b.edit_block(&n, 1, "On the phone");
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(clips(&a), ["On the phone", "\u{21b3} also edited on Mac: On the Mac"]);
}

#[test]
fn runs_split_differently_on_one_side_are_no_conflict() {
    use learning_skills_core::{Marks, Run};
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "first\n\nsplit me\n\nend");
    // On the Mac the middle paragraph is two bold runs side by side (as
    // an "also edited" block's marker is a run of its own).
    let bold = Marks { bold: true, ..Marks::default() };
    let mut lib = a.lib();
    let id = a.id(&n).unwrap();
    lib.get_mut(id).unwrap().blocks[1].text.runs = vec![Run { len: 5, marks: bold.clone() }, Run { len: 3, marks: bold.clone() }];
    lib.mark_dirty(id);
    a.save(lib);
    settle(&[&a, &b]);
    // The phone saves the same text as one bold run (as an editor reading
    // Markdown back does), and edits the first paragraph; not sent yet.
    let mut lib = b.lib();
    let id = b.id(&n).unwrap();
    lib.get_mut(id).unwrap().blocks[1].text.runs = vec![Run { len: 8, marks: bold.clone() }];
    lib.mark_dirty(id);
    b.save(lib);
    b.edit_block(&n, 0, "first, on the phone");
    // Meanwhile the Mac edits the middle paragraph.
    a.edit_block(&n, 1, "split me, edited on the Mac");
    a.sync();
    let r = b.sync();
    assert!(!r.events.iter().any(|e| matches!(e, Event::Conflict { .. })), "a conflict nobody made: {:?}", r.events);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(a.texts(&n), ["first, on the phone", "split me, edited on the Mac", "end"]);
}

#[test]
fn blocks_added_on_both_sides_are_all_kept() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "a\n\nb");
    settle(&[&a, &b]);
    a.edit_block(&n, 9, "added on mac");
    b.edit_block(&n, 9, "added on phone");
    b.remove_block(&n, 0);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    let t = a.texts(&n);
    assert_eq!(t.len(), 3, "{t:?}");
    assert!(t.contains(&"added on mac".to_string()) && t.contains(&"added on phone".to_string()));
    assert!(!t.contains(&"a".to_string()), "a deleted block untouched elsewhere stays deleted");
}

#[test]
fn two_hundred_offline_changes_arrive_in_order() {
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Phone"), Device::new(&hub, "Mac"));
    a.t.faults.borrow_mut().offline = true;
    let top = a.create("Offline", None, "");
    let mut kids = Vec::new();
    for i in 0..60 {
        kids.push(a.create(&format!("n{i:02}"), Some(&top), &format!("text {i}")));
    }
    for (i, k) in kids.iter().enumerate().take(70) {
        a.set_text(k, &format!("text {i}, edited"));
        a.rename(k, &format!("N{i:02}"));
    }
    // Reverse the order of the first ten.
    for k in kids.iter().take(10) {
        a.move_to(k, Some(&top), 0);
    }
    assert!(a.sync_err_offline());
    a.t.faults.borrow_mut().offline = false;
    a.sync();
    b.sync();
    assert_same(&[&a, &b]);
    let lib = b.lib();
    let top_id = b.id(&top).unwrap();
    let titles: Vec<String> = lib.children(top_id).iter().map(|&c| lib.get(c).unwrap().title.text.clone()).collect();
    let mut want: Vec<String> = (0..10).rev().map(|i| format!("N{i:02}")).collect();
    want.extend((10..60).map(|i| format!("N{i:02}")));
    assert_eq!(titles, want);
    assert_eq!(b.texts(&kids[59]), ["text 59, edited"]);
}

trait OfflineCheck {
    fn sync_err_offline(&self) -> bool;
}

impl OfflineCheck for Device {
    fn sync_err_offline(&self) -> bool {
        matches!(
            learning_skills_sync::sync_once(&self.conn, &self.t),
            Err(learning_skills_sync::SyncError::Transport(learning_skills_sync::TransportError::Offline))
        )
    }
}

#[test]
fn a_note_edited_on_one_device_and_deleted_on_another_comes_back_on_both() {
    for deleter_first in [true, false] {
        let hub = fake_hub(LIBRARY);
        let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
        let n = a.create("Note", None, "old text");
        settle(&[&a, &b]);
        b.set_text(&n, "edited offline on the phone");
        a.delete(&n);
        if deleter_first {
            a.sync();
            b.sync();
        } else {
            b.sync();
            a.sync();
        }
        settle(&[&a, &b]);
        assert_same(&[&a, &b]);
        assert_eq!(a.texts(&n), ["edited offline on the phone"], "deleter first: {deleter_first}");
    }
}

#[test]
fn a_delete_after_seeing_the_edit_stays_a_delete() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "x");
    settle(&[&a, &b]);
    b.set_text(&n, "edited");
    settle(&[&a, &b]);
    a.delete(&n);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(b.title(&n), None);
}

#[test]
fn a_note_created_under_a_parent_deleted_elsewhere_lands_at_the_top() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let p = a.create("Parent", None, "");
    settle(&[&a, &b]);
    let c = b.create("Child, made offline", Some(&p), "keep me");
    a.delete(&p);
    a.sync();
    b.sync();
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(a.title(&p), None);
    assert_eq!(a.parent(&c), None);
    assert_eq!(a.texts(&c), ["keep me"]);
}

#[test]
fn a_move_into_a_deleted_parent_lands_at_the_top() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let p = a.create("Parent", None, "");
    let x = a.create("X", None, "x");
    settle(&[&a, &b]);
    b.move_to(&x, Some(&p), 0);
    a.delete(&p);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(a.parent(&x), None);
}

#[test]
fn moves_into_each_other_resolve_the_same_everywhere() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let x = a.create("X", None, "");
    let y = a.create("Y", None, "");
    settle(&[&a, &b]);
    assert!(a.move_to(&x, Some(&y), 0));
    assert!(b.move_to(&y, Some(&x), 0));
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    // The later move would make a cycle: skipped, the earlier stands.
    assert_eq!(a.parent(&x).as_deref(), Some(y.as_str()));
    assert_eq!(a.parent(&y), None);
    let cycles: i64 = conn_of(&a).query_row("SELECT count(*) FROM parked WHERE reason = 'cycle'", [], |r| r.get(0)).unwrap();
    assert_eq!(cycles, 1);
    // A later move resolves it.
    a.move_to(&x, None, 0);
    b.sync();
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
}

#[test]
fn renames_and_moves_on_both_the_later_wins() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "");
    let p = a.create("P", None, "");
    let q = a.create("Q", None, "");
    settle(&[&a, &b]);
    a.rename(&n, "from the mac");
    a.move_to(&n, Some(&p), 0);
    std::thread::sleep(std::time::Duration::from_millis(3));
    b.rename(&n, "from the phone, later");
    b.move_to(&n, Some(&q), 0);
    // The earlier pushes last.
    b.sync();
    a.sync();
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(a.title(&n).as_deref(), Some("from the phone, later"));
    assert_eq!(a.parent(&n).as_deref(), Some(q.as_str()));
}

#[test]
fn a_child_that_arrives_before_its_parent_is_parked_then_applied() {
    let hub = fake_hub(LIBRARY);
    let mut a = Device::new(&hub, "Mac");
    let p = a.create("Parent", None, "");
    let c = a.create("Child", Some(&p), "c");
    let changes: Vec<_> = learning_skills_store::log::pending(&a.conn).unwrap().into_iter().map(|x| x.0).collect();
    let b = Device::new(&hub, "Phone");
    let child = changes.iter().find(|x| x.uid == c).unwrap();
    let parent = changes.iter().find(|x| x.uid == p).unwrap();
    apply_remote(&b.conn, &child.to_json()).unwrap();
    assert_eq!(b.title(&c), None);
    let parked: i64 = b.conn.query_row("SELECT count(*) FROM parked WHERE reason = 'parent'", [], |r| r.get(0)).unwrap();
    assert_eq!(parked, 1);
    apply_remote(&b.conn, &parent.to_json()).unwrap();
    assert_eq!(b.parent(&c).as_deref(), Some(p.as_str()));
    // Applying again changes nothing.
    let before = b.snapshot();
    apply_remote(&b.conn, &child.to_json()).unwrap();
    apply_remote(&b.conn, &parent.to_json()).unwrap();
    assert_eq!(b.snapshot(), before);
}

#[test]
fn a_stale_body_push_is_refused_then_merged_and_taken() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "one\n\ntwo");
    settle(&[&a, &b]);
    a.edit_block(&n, 0, "one (mac)");
    a.sync();
    b.edit_block(&n, 1, "two (phone)");
    // The phone's body was made over the old version: refused, then
    // merged with the Mac's and pushed again, in the same round.
    let r = b.sync();
    assert!(r.pushed >= 1);
    assert_eq!(b.pending(), 0);
    a.sync();
    assert_same(&[&a, &b]);
    assert_eq!(a.texts(&n), ["one (mac)", "two (phone)"]);
}

#[test]
fn lost_answers_crashes_duplicates_and_shuffles_change_nothing() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = a.create("Note", None, "one\n\ntwo");
    a.t.faults.borrow_mut().drop_push_answer = true;
    let _ = learning_skills_sync::sync_once(&a.conn, &a.t);
    a.sync_crash(Crash::AfterPush);
    b.t.faults.borrow_mut().duplicate = true;
    b.sync_crash(Crash::AfterApply);
    b.t.faults.borrow_mut().shuffle = true;
    // A batch out of order (or with a change twice in it) is refused
    // whole; the next round pulls it again.
    let _ = learning_skills_sync::sync_once(&b.conn, &b.t);
    b.sync();
    a.edit_block(&n, 0, "one!");
    b.edit_block(&n, 1, "two!");
    a.t.faults.borrow_mut().drop_push_answer = true;
    let _ = learning_skills_sync::sync_once(&a.conn, &a.t);
    b.t.faults.borrow_mut().shuffle = true;
    b.t.faults.borrow_mut().duplicate = true;
    let _ = learning_skills_sync::sync_once(&b.conn, &b.t);
    b.sync();
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    assert_eq!(a.texts(&n), ["one!", "two!"]);
    // The hub has each change once.
    let r = hub.lock().unwrap().pull(None, 10_000).unwrap();
    let mut ids: Vec<_> = r.changes.iter().map(|p| p.change.id.clone()).collect();
    let n_all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n_all);
}

#[test]
fn the_sqlite_hub_and_the_local_transport_work_like_the_fake() {
    let dir = std::env::temp_dir().join(format!("lsa-hub-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");
    // The Mac: its library and its hub in one database file.
    let mac = learning_skills_store::open_at(&db).unwrap();
    let mut lib = learning_skills_core::Library::new();
    let n = lib.add_for_tests("On the Mac", None);
    learning_skills_store::save_changes_in(&mac, &mut lib, 1).unwrap();
    learning_skills_store::log::enable_sync(&mac, Some(LIBRARY)).unwrap();
    let hub = Arc::new(Mutex::new(Hub::new(Box::new(SqliteStorage::open(&db).unwrap()), "local", LIBRARY)));
    let local = LocalTransport { hub: hub.clone() };
    learning_skills_sync::sync_once(&mac, &local).unwrap();
    // A phone against the same hub.
    let mut phone = Device::new(&hub, "Phone");
    phone.sync();
    let uid: String = mac.query_row("SELECT uid FROM cards WHERE id = ?", [n.0 as i64], |r| r.get(0)).unwrap();
    assert_eq!(phone.title(&uid).as_deref(), Some("On the Mac"));
    phone.rename(&uid, "Renamed on the phone");
    phone.sync();
    learning_skills_sync::sync_once(&mac, &local).unwrap();
    let title: String = mac.query_row("SELECT title FROM cards WHERE uid = ?", [&uid], |r| r.get(0)).unwrap();
    assert_eq!(title, "Renamed on the phone");
    drop(mac);
    drop(hub);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn notes_made_on_two_devices_keep_one_slug_each_everywhere() {
    let hub = fake_hub(LIBRARY);
    let (mut a, mut b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    a.create("Shared", None, "x");
    settle(&[&a, &b]);
    // Both libraries now hand out the same next id: counter slugs (`n…`)
    // would collide here.
    let made = |d: &mut Device, title: &str| {
        let mut lib = d.lib();
        let id = lib.create_note(title, None).unwrap();
        let slug = lib.slug(id).unwrap().to_string();
        assert!(uuid_like(&slug), "{slug}");
        d.save(lib);
        (d.uid(id), slug)
    };
    let (ua, sa) = made(&mut a, "On the Mac");
    let (ub, sb) = made(&mut b, "On the phone");
    assert_ne!(sa, sb);
    settle(&[&a, &b]);
    assert_same(&[&a, &b]);
    let slugs = |d: &Device| -> Vec<(String, String)> {
        let c = conn_of(d);
        let mut st = c.prepare("SELECT uid, slug FROM cards ORDER BY uid").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    };
    // The same slug for each note on both sides, and no slug twice.
    assert_eq!(slugs(&a), slugs(&b));
    let all = slugs(&a);
    let mut distinct: Vec<_> = all.iter().map(|(_, s)| s.clone()).collect();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), all.len());
    assert!(all.contains(&(ua, sa)) && all.contains(&(ub, sb)));
}

fn uuid_like(s: &str) -> bool {
    s.len() == 36 && s.chars().filter(|&c| c == '-').count() == 4
}

/// 6c: a blank new child made with `+` and removed with Escape, as the
/// Mac does (`create_note`, saved; then `remove`, saved). With a round in
/// between and without one, the hub sees it as a create then a delete,
/// and both devices end equal with no note left over.
#[test]
fn a_blank_new_child_removed_with_escape_syncs_as_a_create_then_a_delete() {
    use learning_skills_store::change::{Change, Op};
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let p = a.create("Parent", None, "text");
    settle(&[&a, &b]);
    let blank = |a: &mut Device, round_between: bool| -> String {
        let mut lib = a.lib();
        let parent = a.id(&p).unwrap();
        let id = lib.create_note("", Some(parent)).unwrap();
        a.save(lib);
        let uid = a.uid(id);
        if round_between {
            settle(&[a, &b]);
            assert_eq!(b.parent(&uid).as_deref(), Some(p.as_str()), "the blank note reached the phone first");
        }
        let mut lib = a.lib();
        lib.remove(a.id(&uid).unwrap());
        a.save(lib);
        settle(&[a, &b]);
        uid
    };
    let synced_first = blank(&mut a, true);
    let never_synced = blank(&mut a, false);
    assert_same(&[&a, &b]);
    for uid in [&synced_first, &never_synced] {
        assert_eq!(a.title(uid), None);
        assert_eq!(b.title(uid), None, "no leftover on the phone");
    }
    assert_eq!(b.lib().children(b.id(&p).unwrap()).len(), 0);
    assert_eq!(b.lib().len(), 1, "only the parent");
    // The log: for each, its create, then its delete, and nothing after.
    let rows = hub.lock().unwrap().pull_rows(None, 10_000).unwrap().0;
    let ops: Vec<Change> = rows.iter().map(|(_, s)| Change::from_json(s).unwrap()).collect();
    for uid in [&synced_first, &never_synced] {
        let mine: Vec<&str> = ops
            .iter()
            .filter(|c| &c.uid == uid)
            .map(|c| match &c.op {
                Op::NoteCreated { .. } => "create",
                Op::NoteDeleted { .. } => "delete",
                _ => "other",
            })
            .collect();
        assert_eq!(mine.first(), Some(&"create"), "{uid}: {mine:?}");
        assert_eq!(mine.last(), Some(&"delete"), "{uid}: {mine:?}");
        assert_eq!(mine.iter().filter(|o| **o == "delete").count(), 1, "{uid}: {mine:?}");
    }
}
