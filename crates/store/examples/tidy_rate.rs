//! The first look's pass rate on a library (docs/design/start-up.md,
//! step 1): counts only, nothing of the notes is printed. The library is
//! opened read-only, and the owner's own library is refused: run it on a
//! copy.
//!
//! cargo run --release -p learning-skills-store --example tidy_rate -- <copy.db>

use learning_skills_core::format::markdown::{FirstLook, first_look_counts};
use rusqlite::{Connection, OpenFlags};

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: tidy_rate <a copy of a library.db>");
        std::process::exit(2);
    };
    let real = std::path::Path::new(&path).canonicalize().map(|p| p.to_string_lossy().contains("Application Support/learning-skills-app")).unwrap_or(false);
    if real {
        eprintln!("refused: that's the app's own library; run this on a copy");
        std::process::exit(2);
    }
    let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open read-only");
    let ids: Vec<i64> = conn.prepare("SELECT id FROM cards").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let mut sum = FirstLook::default();
    let mut notes_all_passed = 0;
    let started = std::time::Instant::now();
    for id in &ids {
        let blocks = learning_skills_store::library_io::read_doc_blocks(&conn, *id).expect("read blocks");
        let c = first_look_counts(&blocks);
        sum.texts += c.texts;
        sum.passed += c.passed;
        sum.changed += c.changed;
        if c.passed == c.texts {
            notes_all_passed += 1;
        }
    }
    let pct = |n: usize, of: usize| if of == 0 { 0.0 } else { 100.0 * n as f64 / of as f64 };
    println!("notes: {} ({} with every text passing the first look, {:.1}%)", ids.len(), notes_all_passed, pct(notes_all_passed, ids.len()));
    println!("texts: {}", sum.texts);
    println!("passed the first look: {} ({:.1}%)", sum.passed, pct(sum.passed, sum.texts));
    println!("whole pass, unchanged: {} ({:.1}%)", sum.texts - sum.passed - sum.changed, pct(sum.texts - sum.passed - sum.changed, sum.texts));
    println!("whole pass, changed:   {} ({:.1}%)", sum.changed, pct(sum.changed, sum.texts));
    println!("counted in {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
}
