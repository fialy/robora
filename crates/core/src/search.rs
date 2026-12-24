//! Searching notes by title and text: the desktop's ⌘K search and the
//! phone's, the same ranking. The index keeps each note's lowercased text
//! and is refreshed by note revision, so a keystroke's search is cheap.

use crate::{Block, DocId, Library};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// One hit in the results list. Title is already stripped of markdown
/// decoration; snippet includes a short window of context around the first
/// match in the body.
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub id: DocId,
    pub title: String,
    pub path: String,
    pub snippet: String,
}

/// What search reads of each note, kept between keystrokes: the shown
/// title and the body, plus their lowercase forms. An entry is rebuilt
/// only when its note's revision changes (saved, renamed, edited), so a
/// keystroke doesn't lowercase the whole library again.
#[derive(Default)]
pub struct SearchIndex {
    entries: HashMap<DocId, Entry>,
}

struct Entry {
    rev: u64,
    title: String,
    title_l: String,
    body: String,
    body_l: String,
    modified_at: i64,
}

impl SearchIndex {
    /// Every note of `lib` in tree order, each entry up to date.
    fn sync(&mut self, lib: &Library) -> Vec<DocId> {
        let ids = walk(lib);
        if self.entries.len() > ids.len() {
            let keep: HashSet<DocId> = ids.iter().copied().collect();
            self.entries.retain(|id, _| keep.contains(id));
        }
        for &id in &ids {
            let rev = lib.rev(id);
            if self.entries.get(&id).is_some_and(|e| e.rev == rev) {
                continue;
            }
            let Some(doc) = lib.get(id) else { continue };
            let title = crate::format::markdown::strip_markdown(&doc.title.text);
            let body = plain_body(&doc.blocks);
            self.entries.insert(
                id,
                Entry {
                    rev,
                    title_l: title.to_lowercase(),
                    body_l: body.to_lowercase(),
                    title,
                    body,
                    modified_at: doc.modified_at,
                },
            );
        }
        ids
    }
}

/// How well one note matches; smaller sorts first.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// Query words not in the title (every word is in title or body).
    words_not_in_title: usize,
    /// 0 title equals the query, 1 starts with it, 2 a word in it starts
    /// with it, 3 contains it, 4 none of these.
    tier: u8,
    /// Fewer is worse: stored negated. Only counts when tier is 4.
    body_matches: std::cmp::Reverse<usize>,
    title_chars: usize,
    newest: std::cmp::Reverse<i64>,
}

pub fn title_tier(title_l: &str, q: &str) -> u8 {
    if title_l == q {
        0
    } else if title_l.starts_with(q) {
        1
    } else if title_l
        .match_indices(q)
        .any(|(i, _)| !title_l[..i].chars().next_back().is_some_and(char::is_alphanumeric))
    {
        2
    } else if title_l.contains(q) {
        3
    } else {
        4
    }
}

/// Where a search looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Titles and text.
    All,
    /// Titles only: each word must be in the title.
    Titles,
}

fn rank(e: &Entry, words: &[String], q: &str, scope: Scope) -> Option<Rank> {
    let mut not_in_title = 0;
    for w in words {
        if !e.title_l.contains(w.as_str()) {
            if scope == Scope::Titles || !e.body_l.contains(w.as_str()) {
                return None;
            }
            not_in_title += 1;
        }
    }
    let tier = title_tier(&e.title_l, q);
    let body_matches = if tier == 4 {
        words.iter().map(|w| count(&e.body_l, w)).sum()
    } else {
        0
    };
    Some(Rank {
        words_not_in_title: not_in_title,
        tier,
        body_matches: std::cmp::Reverse(body_matches),
        title_chars: e.title.chars().count(),
        newest: std::cmp::Reverse(e.modified_at),
    })
}

/// How many times `w` is in `text`, not overlapping (`str::matches`). A
/// one-byte word (one letter, as he starts typing) is counted byte by
/// byte: the same count, without the search's set-up for each match.
fn count(text: &str, w: &str) -> usize {
    match w.as_bytes() {
        [b] => text.bytes().filter(|c| c == b).count(),
        _ => text.matches(w).count(),
    }
}

/// Every note that has each word of `query` in its title or body
/// (case ignored), best first, then the first `limit`. Titles rank above
/// bodies; see `Rank`. Ties keep tree order.
pub fn run_search(lib: &Library, index: &mut SearchIndex, query: &str, limit: usize) -> Vec<SearchHit> {
    run_search_in(lib, index, query, limit, Scope::All)
}

/// `run_search`, in titles and text or in titles only.
pub fn run_search_in(lib: &Library, index: &mut SearchIndex, query: &str, limit: usize, scope: Scope) -> Vec<SearchHit> {
    let words = query_words(query);
    if words.is_empty() {
        return Vec::new();
    }
    let q = words.join(" ");
    let ids = index.sync(lib);
    let mut hits: Vec<(Rank, usize, DocId)> = ids
        .iter()
        .enumerate()
        .filter_map(|(i, id)| rank(&index.entries[id], &words, &q, scope).map(|r| (r, i, *id)))
        .collect();
    hits.sort_unstable_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    hits.truncate(limit);
    hits.into_iter()
        .map(|(_, _, id)| {
            let e = &index.entries[&id];
            let needle = words.iter().find(|w| e.body_l.contains(w.as_str()));
            let snippet = match needle {
                Some(w) => snippet_from(&e.body, w, 120),
                None => e.body.chars().take(120).collect(),
            };
            let title = if e.title.is_empty() { "Untitled".to_string() } else { e.title.clone() };
            SearchHit { id, title, path: breadcrumb(lib, id), snippet }
        })
        .collect()
}

/// The words a query searches for: split at spaces, lowercased. A note
/// matches when it has every one.
pub fn query_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// The line a search found in a note's body: the first block holding
/// every one of the search's `words` that its `title` doesn't, at the
/// first of them (tables skipped: a cell isn't a place to open at).
/// None: the title holds them all, or no one block does.
pub fn first_match(title: &str, blocks: &[Block], words: &[String]) -> Option<crate::Pos> {
    let title = title.to_lowercase();
    let wanted: Vec<String> = words.iter().filter(|w| !title.contains(w.as_str())).cloned().collect();
    if wanted.is_empty() {
        return None;
    }
    blocks.iter().filter(|b| !matches!(b.kind, crate::BlockKind::Table(_))).find_map(|b| {
        let lower = b.text.text.to_lowercase();
        if !wanted.iter().all(|w| lower.contains(w.as_str())) {
            return None;
        }
        match_ranges(&b.text.text, &wanted).first().map(|r| crate::Pos { block: b.id, offset: r.start })
    })
}

/// Where `words` (from [`query_words`]) occur in `text`, case ignored, as
/// byte ranges of `text` itself: in order, overlapping ones merged. For
/// marking the matches in a title or snippet.
pub fn match_ranges(text: &str, words: &[String]) -> Vec<Range<usize>> {
    // The lowercase text, and for each of its bytes the start of the
    // original character it came from (lowercasing can change lengths).
    let mut lower = String::with_capacity(text.len());
    let mut from = Vec::with_capacity(text.len() + 1);
    for (i, ch) in text.char_indices() {
        for l in ch.to_lowercase() {
            lower.push(l);
            from.resize(lower.len(), i);
        }
    }
    from.push(text.len());
    let mut out: Vec<Range<usize>> = Vec::new();
    for w in words.iter().filter(|w| !w.is_empty()) {
        for (s, m) in lower.match_indices(w.as_str()) {
            let (a, b) = (from[s], from[s + m.len()]);
            if a < b {
                out.push(a..b);
            }
        }
    }
    out.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(out.len());
    for r in out {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

fn walk(lib: &Library) -> Vec<DocId> {
    let mut out = Vec::new();
    for &r in lib.roots() {
        push(lib, r, &mut out);
    }
    out
}

fn push(lib: &Library, id: DocId, out: &mut Vec<DocId>) {
    out.push(id);
    for &c in lib.children(id) {
        push(lib, c, out);
    }
}

/// Whether a note still matches every one of `words` (from
/// [`query_words`]) when its text is read through `seen`: the same rule
/// as the search (each word in the title or the body, case ignored, the
/// body walked as the index walks it: children and table cells too).
/// For a caller that may not show all of a note's text: the AI, which
/// sees a link to a locked note as "locked note" (`AiAccess::plain_text`).
pub fn still_matches(title: &str, blocks: &[Block], words: &[String], seen: &dyn Fn(&crate::RichText) -> String) -> bool {
    fn walk(blocks: &[Block], seen: &dyn Fn(&crate::RichText) -> String, out: &mut Vec<String>) {
        for b in blocks {
            match &b.kind {
                crate::BlockKind::Table(t) => out.extend(t.rows.iter().flatten().map(|c| seen(&c.text))),
                _ => out.push(seen(&b.text)),
            }
            walk(&b.children, seen, out);
        }
    }
    let title_l = crate::format::markdown::strip_markdown(title).to_lowercase();
    let mut parts = Vec::new();
    walk(blocks, seen, &mut parts);
    let body_l = parts.join(" ").to_lowercase();
    !words.is_empty() && words.iter().all(|w| title_l.contains(w.as_str()) || body_l.contains(w.as_str()))
}

/// A note's words in reading order, joined by spaces: each block's text,
/// then the blocks under it, then the next; a table's cells row by row in
/// place of its own (empty) text. A note without either reads as before.
fn plain_body(blocks: &[Block]) -> String {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
        for b in blocks {
            match &b.kind {
                crate::BlockKind::Table(t) => out.extend(t.rows.iter().flatten().map(|c| c.text.text.as_str())),
                _ => out.push(b.text.text.as_str()),
            }
            walk(&b.children, out);
        }
    }
    let mut parts = Vec::new();
    walk(blocks, &mut parts);
    parts.join(" ")
}

fn breadcrumb(lib: &Library, id: DocId) -> String {
    let mut chain: Vec<String> = Vec::new();
    let mut cur = Some(id);
    while let Some(c) = cur {
        if let Some(doc) = lib.get(c) {
            let t = crate::format::markdown::strip_markdown(&doc.title.text);
            chain.push(if t.is_empty() { "Untitled".to_string() } else { t });
        }
        cur = lib.parent(c);
    }
    chain.reverse();
    // Drop the last entry — it's the doc's own title, which the row already shows.
    if chain.len() > 1 {
        chain.pop();
    }
    chain.join(" / ")
}

fn snippet_from(body: &str, needle: &str, span: usize) -> String {
    let body_l = body.to_lowercase();
    let Some(byte_i) = body_l.find(needle) else {
        return body
            .chars()
            .take(span)
            .collect::<String>()
            .replace('\n', " ");
    };
    // Work in char indices so a smart quote or accent in `body` doesn't
    // land us mid-codepoint (Rust panics on non-char-boundary slices).
    let char_i = body_l[..byte_i].chars().count();
    let needle_chars = needle.chars().count();
    let body_chars: Vec<char> = body.chars().collect();
    let total = body_chars.len();
    let start_c = char_i.saturating_sub(span / 3).min(total);
    let end_c = (char_i + needle_chars + span / 2).min(total);
    let start_c = start_c.min(end_c);
    let mut s: String = body_chars[start_c..end_c].iter().collect();
    if start_c > 0 {
        s.insert(0, '\u{2026}');
    }
    if end_c < total {
        s.push('\u{2026}');
    }
    s.replace('\n', " ")
}


#[cfg(test)]
mod tests {
    use super::{Scope, SearchIndex, match_ranges, query_words, run_search, run_search_in};
    use crate::{Block, BlockId, BlockKind, DocId, Library, RichText};

    fn note(lib: &mut Library, title: &str, body: &str, modified: i64) -> DocId {
        let id = lib.add_for_tests(title, None);
        let d = lib.get_mut(id).unwrap();
        let mut b = Block::new(BlockId(1), BlockKind::Text);
        b.text = RichText::plain(body);
        d.blocks = vec![b];
        d.modified_at = modified;
        id
    }

    fn titles(lib: &Library, ix: &mut SearchIndex, q: &str, limit: usize) -> Vec<String> {
        run_search(lib, ix, q, limit).into_iter().map(|h| h.title).collect()
    }

    #[test]
    fn a_titles_only_search_leaves_out_notes_that_match_by_their_text() {
        let mut lib = Library::new();
        note(&mut lib, "Work", "calligraphies", 5);
        note(&mut lib, "Calligraphies", "", 1);
        note(&mut lib, "Plan", "", 1);
        let mut ix = SearchIndex::default();
        let got: Vec<String> = run_search_in(&lib, &mut ix, "calligraphies", 60, Scope::Titles).into_iter().map(|h| h.title).collect();
        assert_eq!(got, ["Calligraphies"]);
        // Every word must be in the title.
        assert!(run_search_in(&lib, &mut ix, "calligraphies work", 60, Scope::Titles).is_empty());
        assert_eq!(run_search_in(&lib, &mut ix, "calligraphies", 60, Scope::All).len(), 2);
    }

    #[test]
    fn an_exact_title_beats_a_body_match() {
        let mut lib = Library::new();
        note(&mut lib, "Work", "calligraphies calligraphies calligraphies", 5);
        note(&mut lib, "Plan", "about calligraphies", 5);
        note(&mut lib, "Calligraphies", "", 1);
        let mut ix = SearchIndex::default();
        assert_eq!(titles(&lib, &mut ix, "calligraphies", 60), ["Calligraphies", "Work", "Plan"]);
    }

    #[test]
    fn while_typing_a_prefix_beats_a_contains() {
        let mut lib = Library::new();
        note(&mut lib, "Recall", "", 9);
        note(&mut lib, "My calligraphybook", "", 9);
        note(&mut lib, "Notes", "calligraphies", 9);
        note(&mut lib, "Calligraphies", "", 1);
        let mut ix = SearchIndex::default();
        for q in ["cal", "call", "calligra"] {
            assert_eq!(titles(&lib, &mut ix, q, 60)[0], "Calligraphies", "{q}");
        }
        // starts with, then a word starts with, then contains, then body.
        assert_eq!(
            titles(&lib, &mut ix, "call", 60),
            ["Calligraphies", "My calligraphybook", "Recall", "Notes"]
        );
    }

    #[test]
    fn ties_go_to_the_shorter_title_then_the_newest() {
        let mut lib = Library::new();
        note(&mut lib, "Rust lifetimes", "", 1);
        note(&mut lib, "Rust", "", 1);
        note(&mut lib, "Rust traits", "", 1);
        note(&mut lib, "Rust macros", "", 2);
        let mut ix = SearchIndex::default();
        assert_eq!(
            titles(&lib, &mut ix, "rust", 60),
            ["Rust", "Rust macros", "Rust traits", "Rust lifetimes"]
        );
    }

    #[test]
    fn every_word_of_a_query_must_be_there() {
        let mut lib = Library::new();
        note(&mut lib, "Calligraphies 2024", "", 1);
        note(&mut lib, "Calligraphies", "notes from 2024", 1);
        note(&mut lib, "Calligraphies old", "nothing", 1);
        note(&mut lib, "Agenda", "calligraphies in 2024", 1);
        let mut ix = SearchIndex::default();
        assert_eq!(
            titles(&lib, &mut ix, "Calligraphies  2024", 60),
            ["Calligraphies 2024", "Calligraphies", "Agenda"]
        );
    }

    #[test]
    fn the_limit_is_applied_after_sorting() {
        let mut lib = Library::new();
        for i in 0..10 {
            note(&mut lib, &format!("Note {i}"), "calligraphies", 1);
        }
        note(&mut lib, "Calligraphies", "", 1);
        let mut ix = SearchIndex::default();
        let got = titles(&lib, &mut ix, "calligraphies", 3);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], "Calligraphies");
    }

    #[test]
    fn a_saved_or_renamed_note_is_searched_as_it_is_now() {
        let mut lib = Library::new();
        let a = note(&mut lib, "Alpha", "one", 1);
        let mut ix = SearchIndex::default();
        assert_eq!(titles(&lib, &mut ix, "beta", 60), Vec::<String>::new());
        lib.set_title(a, "Beta");
        assert_eq!(titles(&lib, &mut ix, "beta", 60), ["Beta"]);
        lib.get_mut(a).unwrap().blocks[0].text = RichText::plain("gamma");
        assert_eq!(titles(&lib, &mut ix, "gamma", 60), ["Beta"]);
        assert!(titles(&lib, &mut ix, "one", 60).is_empty());
        lib.remove(a);
        assert!(titles(&lib, &mut ix, "beta", 60).is_empty());
    }

    #[test]
    fn the_query_words_are_split_on_spaces_and_lowercased() {
        assert_eq!(query_words("  Rust   SYNC "), ["rust", "sync"]);
        assert!(query_words("   ").is_empty());
    }

    #[test]
    fn match_ranges_mark_each_query_word_case_ignored() {
        let words = query_words("rust sync");
        assert_eq!(match_ranges("Sync in Rust", &words), [0..4, 8..12]);
        // Overlapping and touching matches merge; no match, no ranges.
        let merged = match_ranges("rustrust", &query_words("rust str"));
        assert_eq!((merged.len(), merged[0].clone()), (1, 0..8));
        assert!(match_ranges("Notes", &words).is_empty());
    }

    #[test]
    fn match_ranges_are_byte_ranges_of_the_original_text() {
        // "É" is two bytes; its lowercase too, but "İ" lowercases to three.
        // The marks land on the original's characters all the same.
        let t = "Élan İstanbul";
        let r = match_ranges(t, &query_words("élan stanbul"));
        let got: Vec<&str> = r.iter().map(|r| &t[r.clone()]).collect();
        assert_eq!(got, ["Élan", "stanbul"]);
    }

    // ---- blocks under blocks, and tables (search-nested-and-tables.md) ----

    fn text(id: u64, t: &str) -> Block {
        let mut b = Block::new(BlockId(id), BlockKind::Text);
        b.text = RichText::plain(t);
        b
    }

    /// "parent", with "level one" under it and "deep zebracorn here" under
    /// that; then "next".
    fn nested() -> Vec<Block> {
        let mut one = text(2, "level one");
        one.children.push(text(3, "deep zebracorn here"));
        let mut parent = text(1, "parent");
        parent.children.push(one);
        vec![parent, text(4, "next")]
    }

    fn with_blocks(lib: &mut Library, title: &str, blocks: Vec<Block>) -> DocId {
        let id = lib.add_for_tests(title, None);
        lib.get_mut(id).unwrap().blocks = blocks;
        id
    }

    #[test]
    fn a_word_two_levels_down_is_found_and_shown() {
        let mut lib = Library::new();
        let id = with_blocks(&mut lib, "Animals", nested());
        let mut ix = SearchIndex::default();
        let hits = run_search(&lib, &mut ix, "zebracorn", 60);
        assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [id]);
        assert!(hits[0].snippet.contains("zebracorn"), "{}", hits[0].snippet);
    }

    #[test]
    fn a_word_in_a_table_cell_is_found_and_shown() {
        let mut lib = Library::new();
        let mut t = crate::Table::empty(2, 2);
        t.rows[0] = vec![crate::TableCell::plain("name"), crate::TableCell::plain("kind")];
        t.rows[1] = vec![crate::TableCell::plain("the quokka"), crate::TableCell::plain("rare")];
        let mut table = Block::new(BlockId(2), BlockKind::Table(t));
        table.text = RichText::default();
        let id = with_blocks(&mut lib, "Zoo", vec![text(1, "Above."), table]);
        let mut ix = SearchIndex::default();
        let hits = run_search(&lib, &mut ix, "quokka", 60);
        assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [id]);
        assert!(hits[0].snippet.contains("quokka"), "{}", hits[0].snippet);
        // Row by row: a word from each, in reading order.
        assert_eq!(super::plain_body(&lib.get(id).unwrap().blocks), "Above. name kind the quokka rare");
    }

    /// Reading order: a block, what's under it, then its next sibling.
    #[test]
    fn the_body_reads_in_order() {
        assert_eq!(super::plain_body(&nested()), "parent level one deep zebracorn here next");
    }

    /// A note changed after it was read is read again, what's under its
    /// blocks too.
    #[test]
    fn a_changed_note_is_read_again_with_its_children() {
        let mut lib = Library::new();
        let id = with_blocks(&mut lib, "Later", vec![text(1, "top")]);
        let mut ix = SearchIndex::default();
        assert!(run_search(&lib, &mut ix, "axolotl", 60).is_empty());
        lib.get_mut(id).unwrap().blocks[0].children.push(text(2, "an axolotl"));
        assert_eq!(run_search(&lib, &mut ix, "axolotl", 60).len(), 1);
    }

    /// The quick count is `str::matches`' count, for one letter and more.
    #[test]
    fn counting_is_the_same_as_matches() {
        for text in ["", "aaaa", "banana", "é é e", "the the", "x"] {
            for w in ["a", "an", "ana", "e", "é", "the", "zz"] {
                assert_eq!(super::count(text, w), text.matches(w).count(), "{text:?} {w:?}");
            }
        }
    }
}

#[cfg(test)]
mod first_match_tests {
    use super::first_match;
    use crate::{Block, BlockId, BlockKind, Pos, RichText};

    fn b(id: u64, kind: BlockKind, t: &str) -> Block {
        let mut b = Block::new(BlockId(id), kind);
        b.text = RichText::plain(t);
        b
    }

    #[test]
    fn the_line_with_every_word_the_title_lacks() {
        let blocks = vec![b(1, BlockKind::Text, "Zebras and lions"), b(2, BlockKind::Text, "A striped Zebra here"), b(3, BlockKind::Text, "zebra striped")];
        let w = |q: &str| super::query_words(q);
        assert_eq!(first_match("Animals", &blocks, &w("zebra")), Some(Pos { block: BlockId(1), offset: 0 }), "the first line with it, at it");
        assert_eq!(first_match("Animals", &blocks, &w("striped zebra")), Some(Pos { block: BlockId(2), offset: 2 }), "both words in one line, at the first");
        assert_eq!(first_match("Zebra facts", &blocks, &w("zebra")), None, "the title holds it");
        assert_eq!(first_match("Zebra facts", &blocks, &w("zebra lions")), Some(Pos { block: BlockId(1), offset: 11 }), "only what the title lacks");
        assert_eq!(first_match("Animals", &blocks, &w("lions striped")), None, "no one line has both");
        assert_eq!(first_match("Animals", &blocks, &[]), None);
    }

    #[test]
    fn a_table_is_not_a_place_to_open_at() {
        let t = crate::format::markdown::from_markdown("| zebra |\n|---|\n| x |\n").remove(0);
        assert!(matches!(t.kind, BlockKind::Table(_)));
        let blocks = vec![t, b(5, BlockKind::Text, "a zebra")];
        assert_eq!(first_match("", &blocks, &super::query_words("zebra")), Some(Pos { block: BlockId(5), offset: 2 }));
    }
}
