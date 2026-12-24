//! The clock rule (found by the wide run, seed 20261223544): a change a
//! device makes is stamped after every change it has already applied.
//! A body edit of ours that went out unanswered, then merged with a body
//! pulled from another device, is sent again under a new id: a change
//! made now, over the pulled one.

use super::*;
use crate::blocks_tests::{ids, pair, texts};
use learning_skills_sync::Transport;

#[test]
fn a_merged_body_sent_again_is_stamped_after_the_body_it_merged() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();
    // It went out, and no answer came: the hub may have it or not.
    phone.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1 WHERE kind = 'body'", [])?)).unwrap();
    let ours: String = phone.with(|s| Ok(s.conn.query_row("SELECT change_id FROM pending_changes WHERE kind = 'body'", [], |r| r.get(0))?)).unwrap();
    mac.edit(&uid, 4, "p5, Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    let log = pt.pull(None, 10_000).unwrap().changes;
    let mac_body = log.iter().filter(|p| p.change.device_name == "Mac" && p.change.op.kind() == "body").map(|p| p.change.hlc.clone()).max().unwrap();
    let merged: Vec<_> = log.iter().filter(|p| p.change.device_name != "Mac" && p.change.op.kind() == "body" && p.change.id != ours).collect();
    assert!(!merged.is_empty(), "the merged body went out under a new id");
    for p in merged {
        assert!(p.change.hlc > mac_body, "sent again at {}, not after {}, the body it merged", p.change.hlc, mac_body);
    }
}

/// Our body sent unanswered, carried over a pulled body, and a delete
/// from a third device that never saw the merge: an edit beats a delete,
/// so the note stays everywhere, with the merged body.
#[test]
fn a_carried_merge_still_beats_a_delete_it_never_saw() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();
    phone.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1 WHERE kind = 'body'", [])?)).unwrap();
    mac.edit(&uid, 4, "p5, Mac");
    mac.sync();
    let nvim = crate::blocks_tests::Mac::new(&pt.hub, "lib-b");
    nvim.sync();
    learning_skills_store::log::emit(&nvim.conn, learning_skills_store::change::Op::NoteDeleted { uid: uid.clone() }).unwrap();
    nvim.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    let want = ["p1, phone", "p2", "p3", "p4", "p5, Mac", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    assert_eq!(mac.texts(&uid), want, "the delete didn't win over the merged body");
}

/// The merged change applied twice has no further effect.
#[test]
fn the_carried_merge_applied_twice_changes_nothing() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();
    phone.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1 WHERE kind = 'body'", [])?)).unwrap();
    mac.edit(&uid, 4, "p5, Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    let log = pt.pull(None, 10_000).unwrap().changes;
    learning_skills_sync::apply::apply_batch(&mac.conn, &log).unwrap();
    let before = mac.conn.total_changes();
    learning_skills_sync::apply::apply_batch(&mac.conn, &log).unwrap();
    assert_eq!(mac.conn.total_changes(), before, "again: nothing");
    assert_eq!(mac.texts(&uid), ["p1, phone", "p2", "p3", "p4", "p5, Mac", "p6"]);
}

// The reviewer's cases: the merge decides a same-words clash (marks or
// kind) and a block moved on both sides by the body clocks. Our pending
// bodies P1 (t1) and P3 (t3) are carried as one: stamped t1, a pull at
// t2 between them would win over P3 with no twin.

use learning_skills_core::format::markdown::{from_markdown, to_markdown};
use learning_skills_core::DocId;
use learning_skills_store::read_library;

fn mac_doc(mac: &crate::blocks_tests::Mac, uid: &str) -> (DocId, learning_skills_core::Library) {
    let id: i64 = mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).unwrap();
    (DocId(id as u64), read_library(&mac.conn).unwrap())
}

fn mac_save(mac: &crate::blocks_tests::Mac, id: DocId, mut lib: learning_skills_core::Library) {
    lib.mark_dirty(id);
    learning_skills_store::save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
}

fn mac_md(mac: &crate::blocks_tests::Mac, uid: &str) -> String {
    let (id, lib) = mac_doc(mac, uid);
    to_markdown(lib.get(id).unwrap())
}

/// P1 went out and no answer came, so the next edit is a change of its own.
fn went_out_unanswered(phone: &Engine) {
    phone.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1 WHERE kind = 'body'", [])?)).unwrap();
}

fn tick_apart() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

fn body_rows(phone: &Engine) -> Vec<(String, String, String)> {
    phone
        .with(|s| {
            let mut st = s.conn.prepare("SELECT change_id, hlc, payload FROM pending_changes WHERE kind = 'body' AND pushed = 0 ORDER BY rowid")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<Vec<_>, _>>()?;
            Ok(v)
        })
        .unwrap()
}

/// P1, then the Mac's change at t2 (kept back), then P3; a third device's
/// edit elsewhere is what the phone's first sync merges (its answer lost);
/// then the Mac's t2 change arrives. Returns the third device.
fn clash(phone: &Engine, mac: &crate::blocks_tests::Mac, pt: &FakeTransport, uid: &str, at_t2: impl FnOnce(), at_t3: impl FnOnce()) -> crate::blocks_tests::Mac {
    let b = ids(phone, uid);
    phone.set_block_markdown(uid.to_string(), b[0], "p1, phone".into(), None).unwrap();
    went_out_unanswered(phone);
    tick_apart();
    at_t2();
    tick_apart();
    at_t3();
    assert_eq!(body_rows(phone).len(), 2, "two pending bodies, P1 and P3");
    let third = crate::blocks_tests::Mac::new(&pt.hub, "lib-b");
    third.sync();
    third.edit(uid, 5, "p6, third");
    third.sync();
    pt.faults.borrow_mut().drop_push_answer = true;
    let _ = phone.sync_via(pt, true, 800);
    for _ in 0..2 {
        mac.sync();
        phone.sync_via(pt, true, 800).unwrap();
    }
    mac.sync();
    third
}

use learning_skills_hub::testing::FakeTransport;

#[test]
fn a_restyle_made_after_the_first_pending_edit_isnt_lost_to_an_older_restyle() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    clash(
        &phone,
        &mac,
        &pt,
        &uid,
        || {
            let (id, mut lib) = mac_doc(&mac, &uid);
            lib.get_mut(id).unwrap().blocks[1].text = from_markdown("*p2*")[0].text.clone();
            mac_save(&mac, id, lib);
        },
        || {
            phone.set_block_markdown(uid.clone(), b[1], "**p2**".into(), None).unwrap();
        },
    );
    assert_eq!(phone.block_markdown(uid.clone(), b[1]).unwrap().trim(), "**p2**", "our later restyle is kept here");
    assert!(mac_md(&mac, &uid).contains("**p2**"), "and on the Mac: {}", mac_md(&mac, &uid));
}

#[test]
fn a_move_made_after_the_first_pending_edit_isnt_lost_to_an_older_move() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    clash(
        &phone,
        &mac,
        &pt,
        &uid,
        || {
            // The Mac moves p3 to the end.
            let (id, mut lib) = mac_doc(&mac, &uid);
            let blocks = &mut lib.get_mut(id).unwrap().blocks;
            let p3 = blocks.remove(2);
            blocks.push(p3);
            mac_save(&mac, id, lib);
        },
        || {
            // Here, later: p3 to the top.
            phone.move_block(uid.clone(), b[2], Some(b[0])).unwrap();
        },
    );
    let want = ["p3", "p1, phone", "p2", "p4", "p5", "p6, third"];
    assert_eq!(texts(&phone, &uid), want, "our later move is kept here");
    assert_eq!(mac.texts(&uid), want, "and on the Mac");
}

#[test]
fn the_carried_change_is_stamped_after_ours_and_the_pulled_one_in_row_and_payload() {
    let (phone, _mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();
    went_out_unanswered(&phone);
    tick_apart();
    phone.set_block_markdown(uid.clone(), b[2], "p3, phone".into(), None).unwrap();
    assert_eq!(body_rows(&phone).len(), 2, "two pending bodies, P1 and P3");
    let tn = body_rows(&phone).last().unwrap().1.clone();
    let third = crate::blocks_tests::Mac::new(&pt.hub, "lib-b");
    third.sync();
    third.edit(&uid, 5, "p6, third");
    third.sync();
    let pulled = pt.pull(None, 10_000).unwrap().changes.iter().filter(|p| p.change.device_name == "Mac").map(|p| p.change.hlc.clone()).max().unwrap();
    // Offline after the pull: the carried change stays pending to look at.
    let r = phone.with(|s| {
        let batch = pt.pull(None, 10_000).unwrap().changes;
        learning_skills_sync::apply::apply_batch(&s.conn, &batch).map_err(Into::into)
    });
    r.unwrap();
    let rows = body_rows(&phone);
    assert_eq!(rows.len(), 1, "carried as one");
    let (_, col, payload) = &rows[0];
    let c = learning_skills_sync::Change::from_json(payload).unwrap();
    assert_eq!(&c.hlc, col, "the row's clock and the payload's are one");
    assert!(*col > tn, "{col} is after our newest edit {tn}");
    assert!(*col > pulled, "{col} is after the pulled body {pulled}");
}

#[test]
fn the_carried_change_is_taken_once() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    let _third = clash(
        &phone,
        &mac,
        &pt,
        &uid,
        || {},
        || {
            phone.set_block_markdown(uid.clone(), b[2], "p3, phone".into(), None).unwrap();
        },
    );
    assert_eq!(phone.pending().unwrap().count, 0);
    let log = pt.pull(None, 10_000).unwrap().changes;
    let ours: Vec<_> = log.iter().filter(|p| p.change.device_name != "Mac" && p.change.op.kind() == "body").map(|p| p.change.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    assert!(ours.iter().all(|c| seen.insert(c.id.clone())), "each id on the hub once");
    let n = log.len();
    pt.push(&ours).unwrap();
    assert_eq!(pt.pull(None, 10_000).unwrap().changes.len(), n, "a second push adds nothing");
    assert_eq!(texts(&phone, &uid), mac.texts(&uid));
}

/// Typing coalesces: a restyle at t3 goes into the unsent body change made
/// at t1. A pull stamped t2 restyling the same block is merged in the
/// first sync after.
#[test]
fn a_restyle_typed_into_an_unsent_change_isnt_lost_to_an_older_restyle() {
    let (phone, mac, pt, uid) = pair();
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();
    tick_apart();
    let (id, mut lib) = mac_doc(&mac, &uid);
    lib.get_mut(id).unwrap().blocks[1].text = from_markdown("*p2*")[0].text.clone();
    mac_save(&mac, id, lib);
    mac.sync();
    tick_apart();
    phone.set_block_markdown(uid.clone(), b[1], "**p2**".into(), None).unwrap();
    assert_eq!(body_rows(&phone).len(), 1, "typing coalesced");
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(phone.block_markdown(uid.clone(), b[1]).unwrap().trim(), "**p2**", "our later restyle is kept here");
    assert!(mac_md(&mac, &uid).contains("**p2**"), "and on the Mac: {}", mac_md(&mac, &uid));
}

/// Typed into an unsent body change, its clock moves to the new edit, in
/// the row and the payload alike.
#[test]
fn typing_into_an_unsent_body_change_moves_its_clock() {
    let (phone, _mac, _pt, uid) = pair();
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();
    let before = body_rows(&phone)[0].1.clone();
    tick_apart();
    phone.set_block_markdown(uid.clone(), b[1], "p2, phone".into(), None).unwrap();
    let rows = body_rows(&phone);
    assert_eq!(rows.len(), 1, "typing coalesced");
    let c = learning_skills_sync::Change::from_json(&rows[0].2).unwrap();
    assert_eq!(c.hlc, rows[0].1, "the row's clock and the payload's are one");
    assert!(rows[0].1 > before, "{} is after the first edit's {before}", rows[0].1);
}

/// A new note moved and renamed here, then typed into before it's sent:
/// its creation's clock is its place and title clock, so it stays as it
/// was, and the move and the rename hold everywhere.
#[test]
fn a_new_note_moved_and_renamed_then_typed_into_keeps_its_place_and_title() {
    let (phone, mac, pt, _uid) = pair();
    let parent = phone.create_note(None, "SYNC TEST parent".into()).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    let n = phone.create_note(None, "SYNC TEST child".into()).unwrap();
    tick_apart();
    phone.move_note(n.clone(), Some(parent.clone()), None).unwrap();
    phone.rename(n.clone(), "SYNC TEST renamed".into()).unwrap();
    tick_apart();
    phone.insert_block_after(n.clone(), None, "typed".into()).unwrap();
    for _ in 0..2 {
        phone.sync_via(&pt, true, 800).unwrap();
        mac.sync();
    }
    for (who, conn) in [("phone", None), ("Mac", Some(&mac.conn))] {
        let (p, t): (Option<String>, String) = match conn {
            Some(c) => c.query_row("SELECT parent_uid, title FROM note_sync WHERE uid = ?", [&n], |r| Ok((r.get(0)?, r.get(1)?))).unwrap(),
            None => phone.with(|s| Ok(s.conn.query_row("SELECT parent_uid, title FROM note_sync WHERE uid = ?", [&n], |r| Ok((r.get(0)?, r.get(1)?)))?)).unwrap(),
        };
        assert_eq!(p.as_deref(), Some(parent.as_str()), "the move holds on the {who}");
        assert_eq!(t, "SYNC TEST renamed", "the rename holds on the {who}");
    }
}
