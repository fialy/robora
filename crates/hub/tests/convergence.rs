//! Random edits on 2–3 devices, synced in random order with faults in
//! between: once everyone has synced, every device has the same tree,
//! titles and bodies, and no text typed anywhere was lost unless a
//! device deleted it after seeing it.

mod common;

use common::*;
use learning_skills_hub::testing::fake_hub;
use learning_skills_sync::Crash;
use proptest::prelude::*;
use std::collections::HashSet;

#[derive(Clone, Debug)]
enum Action {
    Create { dev: usize, parent: usize },
    Edit { dev: usize, note: usize, block: usize },
    AddBlock { dev: usize, note: usize },
    Rename { dev: usize, note: usize },
    Move { dev: usize, note: usize, parent: Option<usize>, index: usize },
    Delete { dev: usize, note: usize },
    Sync { dev: usize, fault: u8 },
}

fn action() -> impl Strategy<Value = Action> {
    let dev = 0usize..3;
    prop_oneof![
        2 => (dev.clone(), 0usize..8).prop_map(|(dev, parent)| Action::Create { dev, parent }),
        4 => (dev.clone(), 0usize..8, 0usize..3).prop_map(|(dev, note, block)| Action::Edit { dev, note, block }),
        1 => (dev.clone(), 0usize..8).prop_map(|(dev, note)| Action::AddBlock { dev, note }),
        1 => (dev.clone(), 0usize..8).prop_map(|(dev, note)| Action::Rename { dev, note }),
        2 => (dev.clone(), 0usize..8, proptest::option::of(0usize..8), 0usize..4)
            .prop_map(|(dev, note, parent, index)| Action::Move { dev, note, parent, index }),
        1 => (dev.clone(), 0usize..8).prop_map(|(dev, note)| Action::Delete { dev, note }),
        4 => (dev, 0u8..8).prop_map(|(dev, fault)| Action::Sync { dev, fault }),
    ]
}

/// A text a device had in front of it and overwrote or deleted (a
/// conflict's "↳ also edited on …: " block holds the text after the
/// marker).
fn forget(gone: &mut HashSet<String>, text: &str) {
    gone.insert(text.to_string());
    if let Some((_, t)) = text.rsplit_once(": ") {
        gone.insert(t.to_string());
    }
}

fn pick(uids: &[String], i: usize) -> Option<String> {
    (!uids.is_empty()).then(|| uids[i % uids.len()].clone())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("PROPTEST_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(48), ..ProptestConfig::default() })]

    #[test]
    fn devices_converge(n in 2usize..=3, actions in proptest::collection::vec(action(), 1..40)) {
        let hub = fake_hub(LIBRARY);
        let mut devs: Vec<Device> = (0..n).map(|i| Device::new(&hub, &format!("D{i}"))).collect();
        // Text whose loss is allowed: overwritten or deleted by a device
        // that had it in front of it.
        let mut written: HashSet<String> = HashSet::new();
        let mut gone: HashSet<String> = HashSet::new();
        let mut counter = 0;
        for a in actions {
            counter += 1;
            match a {
                Action::Create { dev, parent } => {
                    let d = &mut devs[dev % n];
                    let p = pick(&d.uids(), parent).filter(|_| parent % 3 != 0);
                    let text = format!("t{counter}");
                    written.insert(text.clone());
                    d.create(&format!("N{counter}"), p.as_deref(), &text);
                }
                Action::Edit { dev, note, block } => {
                    let d = &mut devs[dev % n];
                    if let Some(u) = pick(&d.uids(), note) {
                        let text = format!("e{counter}");
                        written.insert(text.clone());
                        let len = d.texts(&u).len();
                        if let Some(old) = d.edit_block(&u, block.min(len.saturating_sub(1)), &text) {
                            forget(&mut gone, &old);
                        }
                    }
                }
                Action::AddBlock { dev, note } => {
                    let d = &mut devs[dev % n];
                    if let Some(u) = pick(&d.uids(), note) {
                        let text = format!("b{counter}");
                        written.insert(text.clone());
                        d.edit_block(&u, usize::MAX, &text);
                    }
                }
                Action::Rename { dev, note } => {
                    let d = &mut devs[dev % n];
                    if let Some(u) = pick(&d.uids(), note) {
                        d.rename(&u, &format!("R{counter}"));
                    }
                }
                Action::Move { dev, note, parent, index } => {
                    let d = &mut devs[dev % n];
                    let uids = d.uids();
                    if let Some(u) = pick(&uids, note) {
                        let p = parent.and_then(|p| pick(&uids, p));
                        d.move_to(&u, p.as_deref(), index);
                    }
                }
                Action::Delete { dev, note } => {
                    let d = &mut devs[dev % n];
                    if let Some(u) = pick(&d.uids(), note) {
                        // What it deletes, children included, is gone.
                        let snap = d.snapshot();
                        let i = snap.iter().position(|s| s.1 == u).unwrap();
                        let depth = snap[i].0;
                        for s in snap[i..].iter().take_while(|s| s.1 == u || s.0 > depth) {
                            for t in &s.3 {
                                forget(&mut gone, t);
                            }
                        }
                        d.delete(&u);
                    }
                }
                Action::Sync { dev, fault } => {
                    let d = &devs[dev % n];
                    {
                        let mut f = d.t.faults.borrow_mut();
                        match fault {
                            0 => f.drop_push_answer = true,
                            1 => f.duplicate = true,
                            2 => f.shuffle = true,
                            3 => f.offline = true,
                            _ => {}
                        }
                    }
                    match fault {
                        4 => d.sync_crash(Crash::AfterPush),
                        5 => d.sync_crash(Crash::AfterApply),
                        _ => {
                            let _ = learning_skills_sync::sync_once(&d.conn, &d.t);
                        }
                    }
                    d.t.faults.borrow_mut().offline = false;
                }
            }
        }
        let refs: Vec<&Device> = devs.iter().collect();
        settle(&refs);
        assert_same(&refs);
        // No text lost that nobody deleted or overwrote.
        let have: HashSet<String> = devs[0]
            .snapshot()
            .into_iter()
            .flat_map(|s| s.3)
            .flat_map(|t| vec![t.clone(), t.rsplit(": ").next().unwrap_or("").to_string()])
            .collect();
        for t in written.difference(&gone) {
            prop_assert!(have.contains(t), "lost {t}");
        }
    }
}
