//! A chat's delete pulled before its chat waits, parked, until the lines
//! it saw are here (chat-cut-fixes.md step 4): dropped, the chat would
//! show when it came.

use super::*;
use learning_skills_store::chat;

fn device() -> Connection {
    let conn = learning_skills_store::open_in_memory().unwrap();
    log::enable_sync(&conn, Some("lib")).unwrap();
    conn
}

fn changes(from: &Connection, seq: &mut u64) -> Vec<Pulled> {
    let rows: Vec<String> = from.prepare("SELECT payload FROM pending_changes ORDER BY rowid").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    from.execute("DELETE FROM pending_changes", []).unwrap();
    rows.iter()
        .map(|p| {
            *seq += 1;
            Pulled { seq: *seq, change: Change::from_json(p).unwrap() }
        })
        .collect()
}

fn chat_with(phone: &Connection, uid: &str, lines: &[&str]) {
    log::emit(phone, Op::ChatCreated { uid: uid.into(), created: 1000 }).unwrap();
    for l in lines {
        log::emit(phone, Op::ChatLineAdded { uid: (*l).into(), chat_uid: uid.into(), kind: "user".into(), text: format!("SYNC TEST {l}"), ts: 1, provider: "claude".into(), part: 1, parts: 1 }).unwrap();
    }
}

fn mac() -> Connection {
    let mac = device();
    chat::chat_schema(&mac).unwrap();
    mac
}

fn shown(mac: &Connection) -> Vec<String> {
    chat::list_chats_in(mac).unwrap().into_iter().map(|c| c.title).collect()
}

fn parked(mac: &Connection) -> i64 {
    mac.query_row("SELECT count(*) FROM parked", [], |r| r.get(0)).unwrap()
}

/// (d) The delete first in the batch, its chat and lines after it: the
/// delete waits, then applies in the same batch. The batch again: the
/// same result, nothing parked.
#[test]
fn a_delete_before_its_chat_in_one_batch_applies_once_it_is_whole() {
    let phone = device();
    log::emit(&phone, Op::ChatDeleted { uid: "c".into(), lines: 2 }).unwrap();
    chat_with(&phone, "c", &["l1", "l2"]);
    let mut seq = 0;
    let batch = changes(&phone, &mut seq);
    let mac = mac();
    apply_batch(&mac, &batch).unwrap();
    assert!(shown(&mac).is_empty(), "hidden: {:?}", shown(&mac));
    assert_eq!(parked(&mac), 0);
    apply_batch(&mac, &batch).unwrap();
    assert!(shown(&mac).is_empty());
    assert_eq!(parked(&mac), 0);
}

/// The delete in one batch, its chat in the next: hidden after the second.
#[test]
fn a_delete_pulled_before_its_chat_hides_it_when_the_chat_comes() {
    let phone = device();
    let mac = mac();
    let mut seq = 0;
    chat_with(&phone, "c", &["l1"]);
    let chat = changes(&phone, &mut seq);
    log::emit(&phone, Op::ChatDeleted { uid: "c".into(), lines: 1 }).unwrap();
    let delete = changes(&phone, &mut seq);
    apply_batch(&mac, &delete).unwrap();
    assert_eq!(parked(&mac), 1, "waits");
    apply_batch(&mac, &chat).unwrap();
    assert!(shown(&mac).is_empty());
    assert_eq!(parked(&mac), 0);
}

/// (e) A delete whose lines never all come: the chat stays shown, the
/// delete stays parked, and other changes still apply.
#[test]
fn a_delete_whose_lines_never_all_come_stays_parked_and_keeps_the_chat() {
    let phone = device();
    let mac = mac();
    let mut seq = 0;
    log::emit(&phone, Op::ChatDeleted { uid: "c".into(), lines: 3 }).unwrap();
    chat_with(&phone, "c", &["l1", "l2"]);
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(shown(&mac).len(), 1, "kept, not lost");
    assert_eq!(parked(&mac), 1);
    chat_with(&phone, "d", &["m1"]);
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(shown(&mac).len(), 2, "the next chat came");
    assert_eq!(parked(&mac), 1, "only the delete waits");
}
