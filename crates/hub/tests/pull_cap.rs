//! A pull answer has a size cap (EDGE-CASES.md, checked 2026-12-20): a
//! few big notes, or one edited many times, mustn't make one answer of
//! hundreds of MB that a phone has to hold in memory. The hub stops at
//! `MAX_PULL_BYTES`, always with at least one change, and says there's
//! more; a device's pull goes on while `has_more`, as it always has.

mod common;

use common::*;
use learning_skills_hub::{Hub, MAX_PULL_BYTES, MemStorage, SharedHub, SqliteStorage, Storage};
use std::sync::{Arc, Mutex};

const MIB: usize = 1 << 20;

fn hubs() -> Vec<(&'static str, SharedHub)> {
    let on = |s: Box<dyn Storage>| Arc::new(Mutex::new(Hub::new(s, "local", LIBRARY)));
    vec![("memory", on(Box::<MemStorage>::default())), ("sqlite", on(Box::new(SqliteStorage::in_memory().unwrap())))]
}

/// About `mib` MiB of text, different for each `n`.
fn text(n: usize, mib: usize) -> String {
    format!("note {n} ") + &"word ".repeat(mib * MIB / 5)
}

fn bytes(rows: &[(u64, String)]) -> usize {
    rows.iter().map(|(_, p)| p.len()).sum()
}

#[test]
fn an_answer_stops_at_the_cap_and_says_there_is_more() {
    for (kind, hub) in hubs() {
        let mut mac = Device::new(&hub, "Mac");
        let uids: Vec<String> = (0..6).map(|n| mac.create(&format!("Big {n}"), None, &text(n, 1))).collect();
        mac.sync();
        let (rows, more) = hub.lock().unwrap().pull_rows(None, 200).unwrap();
        assert!(!rows.is_empty(), "{kind}");
        assert!(bytes(&rows) <= MAX_PULL_BYTES, "{kind}: {} bytes in one answer", bytes(&rows));
        assert!(more, "{kind}: the rest waits for the next answer");
        // Small answers aren't cut: everything after the big notes comes at once.
        let last = rows.last().unwrap().0;
        let (rest, _) = hub.lock().unwrap().pull_rows(Some(last), 200).unwrap();
        assert!(!rest.is_empty(), "{kind}");
        assert_eq!(uids.len(), 6);
    }
}

#[test]
fn one_change_bigger_than_the_cap_still_comes_alone() {
    for (kind, hub) in hubs() {
        let mut mac = Device::new(&hub, "Mac");
        mac.create("Huge", None, &text(0, MAX_PULL_BYTES / MIB + 1));
        mac.create("Small", None, "after it");
        mac.sync();
        let mut after = None;
        let mut answers = 0;
        loop {
            let (rows, more) = hub.lock().unwrap().pull_rows(after, 200).unwrap();
            assert!(!rows.is_empty(), "{kind}: never an empty answer that says there's more");
            if bytes(&rows) > MAX_PULL_BYTES {
                assert_eq!(rows.len(), 1, "{kind}: a change over the cap comes alone");
            }
            answers += 1;
            after = Some(rows.last().unwrap().0);
            if !more {
                break;
            }
        }
        assert!(answers >= 2, "{kind}");
    }
}

#[test]
fn a_device_gets_everything_across_capped_answers() {
    for (kind, hub) in hubs() {
        let mut mac = Device::new(&hub, "Mac");
        for n in 0..5 {
            mac.create(&format!("Big {n}"), None, &text(n, 1));
        }
        mac.create("Small", None, "the last one");
        mac.sync();
        let phone = Device::new(&hub, "Phone");
        let r = phone.sync();
        assert_eq!(r.pulled, 6, "{kind}");
        // The library read once (each helper call reads all of it again).
        let lib = phone.lib();
        let mut got: Vec<(String, String)> =
            lib.roots().iter().map(|&id| lib.get(id).unwrap()).map(|d| (d.title.text.clone(), d.blocks.iter().map(|b| b.text.text.clone()).collect::<String>())).collect();
        got.sort();
        for (n, (title, body)) in got.iter().take(5).enumerate() {
            assert_eq!(title, &format!("Big {n}"), "{kind}");
            assert!(body.starts_with(&format!("note {n} ")) && body.len() > MIB / 2, "{kind}: Big {n} whole");
        }
        assert_eq!(got[5], ("Small".to_string(), "the last one".to_string()), "{kind}");
    }
}
