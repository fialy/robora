//! Which notes of a library survive Markdown and back (the check that lets
//! the phone edit a note as Markdown), and where the rest first break.
//!
//! Run it on a copy, never on the live library:
//!
//! ```text
//! sqlite3 ~/Library/Application\ Support/learning-skills-app/library.db ".backup '/tmp/x/copy.db'"
//! cargo run -p learning_skills_engine --example roundtrip -- /tmp/x/copy.db [--all] [--examples N] [--list]
//! ```
//!
//! The database is opened read-only. `--all` prints every note's result,
//! `--list` every failing note with the first block that differs.

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_core::{Block, BlockKind, Document};
use learning_skills_engine::{body_markdown, lossless, normalized};
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;

fn flatten(blocks: &[Block], out: &mut Vec<Block>) {
    for b in blocks {
        let mut s = b.clone();
        s.children = Vec::new();
        out.push(s);
        flatten(&b.children, out);
    }
}

fn kind_name(k: &BlockKind) -> String {
    format!("{k:?}").split(['(', ' ', '{']).next().unwrap_or("?").to_string()
}

/// A block, short: kind, depth and its runs with their marks.
fn show(b: Option<&Block>) -> String {
    let Some(b) = b else { return "(none)".into() };
    let mut s = format!("{} d{} ", kind_name(&b.kind), b.depth);
    if let BlockKind::Table(t) = &b.kind {
        let cells: Vec<String> = t.rows.iter().flatten().map(|c| format!("{:?}", c.text.text)).collect();
        s.push_str(&format!("cells {}", cells.join(" ")));
    } else {
        for (r, m) in b.text.spans() {
            let mut tags = String::new();
            for (on, t) in [(m.bold, "b"), (m.italic, "i"), (m.code, "c"), (m.strike, "s")] {
                if on {
                    tags.push_str(t);
                }
            }
            if let Some(l) = &m.link {
                tags.push_str(&format!("→{l}"));
            }
            s.push_str(&format!("{:?}{} ", &b.text.text[r], if tags.is_empty() { String::new() } else { format!("[{tags}]") }));
        }
    }
    s.chars().take(300).collect()
}

fn has_content(d: &Document) -> bool {
    !d.blocks.iter().all(|b| matches!(b.kind, BlockKind::Text) && b.text.text.trim().is_empty() && b.children.is_empty())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("usage: roundtrip <copy.db> [--all] [--list] [--examples N]");
        std::process::exit(2);
    };
    let all = args.iter().any(|a| a == "--all");
    let list = args.iter().any(|a| a == "--list");
    let per_kind: usize = args.iter().position(|a| a == "--examples").and_then(|i| args.get(i + 1)).and_then(|n| n.parse().ok()).unwrap_or(2);
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).expect("open the copy read-only");
    let lib = learning_skills_store::library_io::read_library(&conn).expect("read the library");

    let (mut notes, mut content, mut ok_content) = (0, 0, 0);
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut examples: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // What loading tidied (`markdown::tidy`): stored rows that differ
    // from the loaded note, and so change when the note is next saved.
    let (mut tidied_notes, mut tidied_blocks) = (0usize, 0usize);
    let mut tidy_examples: Vec<String> = Vec::new();
    let mut ids: Vec<_> = Vec::new();
    let mut stack: Vec<_> = lib.roots().iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        ids.push(id);
        stack.extend(lib.children(id).iter().rev().copied());
    }
    for id in ids {
        let Some(doc) = lib.get(id) else { continue };
        notes += 1;
        let raw = learning_skills_store::library_io::read_doc_blocks(&conn, id.0 as i64).expect("read blocks");
        let (mut rf, mut tf) = (Vec::new(), Vec::new());
        flatten(&raw, &mut rf);
        flatten(&doc.blocks, &mut tf);
        let n = rf.iter().zip(&tf).filter(|(a, b)| a != b).count();
        if n > 0 {
            tidied_notes += 1;
            tidied_blocks += n;
            if tidy_examples.len() < per_kind * 3
                && let Some((a, b)) = rf.iter().zip(&tf).find(|(a, b)| a != b)
            {
                tidy_examples.push(format!("  {:?}\n    STORED {}\n    LOADED {}", doc.title.text, show(Some(a)), show(Some(b))));
            }
        }
        let ok = lossless(doc);
        let filled = has_content(doc);
        if filled {
            content += 1;
            if ok {
                ok_content += 1;
            }
        }
        if all {
            println!("{} {}", if ok { "ok  " } else { "FAIL" }, doc.title.text);
        }
        if ok {
            continue;
        }
        let md = body_markdown(doc);
        let (mut before, mut after) = (Vec::new(), Vec::new());
        flatten(&normalized(&doc.blocks), &mut before);
        flatten(&normalized(&from_markdown(&md)), &mut after);
        let i = (0..before.len().max(after.len())).find(|&i| before.get(i) != after.get(i)).unwrap_or(0);
        let kind = before.get(i).map_or("(extra block)".to_string(), |b| kind_name(&b.kind));
        *by_kind.entry(kind.clone()).or_default() += 1;
        let line = format!("  {:?}\n    BEFORE {}\n    AFTER  {}", doc.title.text, show(before.get(i)), show(after.get(i)));
        if list {
            println!("FAIL [{kind}]\n{line}");
        }
        let ex = examples.entry(kind).or_default();
        if ex.len() < per_kind {
            ex.push(line);
        }
    }
    let failing: usize = by_kind.values().sum();
    println!();
    println!("{notes} notes, {content} with content; {failing} not lossless");
    println!(
        "lossless with content: {ok_content}/{content} = {:.1}%",
        if content == 0 { 100.0 } else { 100.0 * ok_content as f64 / content as f64 }
    );
    println!("tidied on load (stored rows change when the note is next saved): {tidied_notes} notes, {tidied_blocks} blocks");
    for e in &tidy_examples {
        println!("{e}");
    }
    println!("first differing block, by kind:");
    let mut kinds: Vec<_> = by_kind.iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(a.1));
    for (k, n) in kinds {
        println!("  {n:5}  {k}");
        for e in &examples[k] {
            println!("{e}");
        }
    }
}
