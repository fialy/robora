//! The phone's speed targets (the iPhone survey), measured through the
//! calls the Swift API wraps, on 1,600 made-up notes in a temporary
//! library: start to the first list under 1 s, a note open under 150 ms,
//! search under 100 ms a letter. Run optimised, by hand:
//! `cargo test --release -p learning_skills_engine --test speed -- --ignored --nocapture`
//! (`LSK_SPEED_NOTES=10000` for a bigger library; 1,600 by default).

use learning_skills_engine::Engine;
use std::time::{Duration, Instant};

const WORDS: &[&str] = &[
    "lecture", "memory", "practice", "notes", "chapter", "fraction", "theorem", "language", "spaced", "review", "question", "answer", "example", "summary",
    "history", "biology", "chemistry", "music", "piano", "grammar", "vocabulary", "exercise", "problem", "proof", "lemma", "concept", "method", "study",
];

/// A made-up paragraph of `n` words, from `seed`.
fn words(seed: &mut u64, n: usize) -> String {
    (0..n)
        .map(|_| {
            *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            WORDS[(*seed >> 33) as usize % WORDS.len()]
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How many notes, and how many of them at the top.
fn sizes() -> (usize, usize) {
    let n = std::env::var("LSK_SPEED_NOTES").ok().and_then(|v| v.parse().ok()).unwrap_or(1600);
    (n, (n / 27).max(60))
}

fn library(dir: &std::path::Path) -> (String, Vec<String>) {
    let (count, top) = sizes();
    let db = dir.join("library.db").to_string_lossy().into_owned();
    let e = Engine::open(db.clone(), "Phone".into()).unwrap();
    let mut seed = 7u64;
    let mut uids: Vec<String> = Vec::new();
    let mut last_saves = Vec::new();
    for i in 0..count {
        // Some at the top; the rest under an earlier note, up to some depth.
        let parent = if i < top { None } else { Some(uids[(i * 7919) % (i / 2).max(1)].clone()) };
        let uid = e.create_note(parent, format!("SYNC TEST {} {i}", words(&mut seed, 3))).unwrap();
        // Most notes some hundreds of words; one in twenty long.
        let paras = if i % 20 == 0 { 120 } else { 4 + i % 12 };
        let md: String = (0..paras).map(|p| if p % 5 == 0 { format!("## {}\n\n", words(&mut seed, 3)) } else { format!("- {}\n\n", words(&mut seed, 40)) }).collect();
        let t = Instant::now();
        e.set_markdown(uid.clone(), md).unwrap();
        if i + 100 >= count {
            last_saves.push(t.elapsed());
        }
        uids.push(uid);
    }
    println!("a note's save, the last 100 made: {}", spread(last_saves));
    for uid in uids.iter().step_by(97).take(10) {
        e.note_opened(uid.clone()).unwrap();
        e.pin(uid.clone(), None).unwrap();
    }
    (db, uids)
}

fn spread(mut v: Vec<Duration>) -> String {
    v.sort();
    format!("median {:.1} ms, worst {:.1} ms", v[v.len() / 2].as_secs_f64() * 1e3, v[v.len() - 1].as_secs_f64() * 1e3)
}

#[test]
#[ignore = "a measurement, run by hand optimised"]
fn the_phones_speed_targets_on_1600_notes() {
    let (count, top_count) = sizes();
    let dir = std::env::temp_dir().join(format!("lsa-speed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let t = Instant::now();
    let (db, uids) = library(&dir);
    println!("made {count} notes in {:.1} s", t.elapsed().as_secs_f64());

    // Start: open the library, then the drawer's first lists.
    let (mut starts, mut opens) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        let t = Instant::now();
        let e = Engine::open(db.clone(), "Phone".into()).unwrap();
        opens.push(t.elapsed());
        let top = e.children(None).unwrap();
        let _ = (e.pinned().unwrap(), e.recent_notes(10).unwrap());
        starts.push(t.elapsed());
        assert_eq!(top.len(), top_count);
    }
    println!("start to first list: {} (of which Engine::open {})", spread(starts), spread(opens));
    // Where the open goes: reading every note's blocks.
    let mut reads = Vec::new();
    for _ in 0..3 {
        let conn = learning_skills_store::open_at(std::path::Path::new(&db)).unwrap();
        let t = Instant::now();
        let lib = learning_skills_store::read_library(&conn).unwrap();
        reads.push(t.elapsed());
        assert_eq!(lib.len(), count);
    }
    println!("  of which read_library: {}", spread(reads));

    let e = Engine::open(db.clone(), "Phone".into()).unwrap();
    // A note open, as the phone does it: the note, its breadcrumb, its
    // children, what links to it, and the recent list updated.
    let (mut opens, mut long) = (Vec::new(), Vec::new());
    for (i, uid) in uids.iter().enumerate().step_by(31) {
        let t = Instant::now();
        let v = e.note(uid.clone()).unwrap();
        let _ = (e.parents(uid.clone()).unwrap(), e.children(Some(uid.clone())).unwrap(), e.backlinks(uid.clone()).unwrap());
        e.note_opened(uid.clone()).unwrap();
        let d = t.elapsed();
        if i % 20 == 0 { long.push(d) } else { opens.push(d) }
        assert!(!v.blocks.is_empty());
    }
    println!("note open (with drawers): {}; long notes (120 blocks): {}", spread(opens), spread(long));

    // Search, a letter at a time.
    for q in ["vocabulary", "theorem lem"] {
        let mut letters = Vec::new();
        for n in 1..=q.len() {
            let t = Instant::now();
            let _ = e.search_hits(q[..n].to_string()).unwrap();
            letters.push(t.elapsed());
        }
        println!("search {q:?} a letter at a time: {}", spread(letters));
    }
    drop(e);
    std::fs::remove_dir_all(&dir).unwrap();
}
