//! Three-way merge of a note's blocks: `base` (the version both sides
//! started from), `ours` and `theirs`. Pure and deterministic: the same
//! inputs give the same blocks on every device.
//!
//! Per block id:
//! - changed on one side only: that side's version; the same change on
//!   both: it;
//! - deleted on one side, untouched on the other: deleted; deleted on one
//!   side and edited on the other: kept, edited (an edit never loses to a
//!   delete);
//! - new on either side: after the block it followed (its nearest
//!   surviving predecessor on that side), ours before theirs at the same
//!   spot;
//! - moved on both sides to different places: the later clock wins;
//!   and changed on both in kind or marks only (the same words): the
//!   later wins too. Both are losses with no twin to show them, so
//!   `merge_with_losses` names them;
//! - changed differently on both sides: a real conflict. Ours stays in
//!   place and theirs goes right below it as a new block, marked
//!   "↳ also edited on <device>: ", so both versions sit side by side.
//!
//! Nested blocks (in quotes, callouts, columns) are merged as one list in
//! document order, each keeping its parent.

use learning_skills_store::BlockRow;
use std::collections::{HashMap, HashSet};

/// What a block says, apart from where it is.
#[derive(Clone, Debug)]
struct Content {
    kind: String,
    text: String,
    runs: String,
    attrs: String,
    depth: i64,
}

/// Two blocks say the same when their runs mark the same text the same
/// way, however the runs are split (a table's cells too): a body read back from Markdown has
/// one run where the stored one had two side by side with the same marks
/// (as an "also edited" block has: its marker is a run of its own).
impl PartialEq for Content {
    fn eq(&self, o: &Self) -> bool {
        self.kind == o.kind
            && self.text == o.text
            && self.depth == o.depth
            && (self.runs == o.runs || styles(&self.runs, self.text.len()) == styles(&o.runs, o.text.len()))
            && (self.attrs == o.attrs || (self.kind == "Table" && cells_styled(&self.attrs).is_some_and(|a| Some(a) == cells_styled(&o.attrs))))
    }
}

/// A table's attrs with each cell's runs as `styles` gives them (the
/// cells keep their runs in `attrs_json`). `None`: not a table we read.
fn cells_styled(attrs: &str) -> Option<serde_json::Value> {
    let mut v: serde_json::Value = serde_json::from_str(attrs).ok()?;
    for row in v.get_mut("rows")?.as_array_mut()? {
        for cell in row.as_array_mut()? {
            let len = cell.get("text").and_then(|t| t.as_str()).map_or(0, str::len);
            let runs = cell.get("runs").map(|r| r.to_string()).unwrap_or_default();
            let runs = if runs == "[]" { String::new() } else { runs };
            let styled: Vec<serde_json::Value> =
                styles(&runs, len).into_iter().map(|(m, n)| serde_json::json!([m, n])).collect();
            cell.as_object_mut()?.insert("runs".into(), styled.into());
        }
    }
    Some(v)
}

/// `runs_json` as (marks, length) with neighbours of the same marks
/// joined; no runs at all is one unmarked run over the whole text.
fn styles(runs: &str, text_len: usize) -> Vec<(serde_json::Map<String, serde_json::Value>, u64)> {
    let parsed: Vec<serde_json::Map<String, serde_json::Value>> = if runs.is_empty() {
        Vec::new()
    } else {
        match serde_json::from_str(runs) {
            Ok(v) => v,
            // Not ours to read: only equal as written.
            Err(_) => return vec![(serde_json::Map::from_iter([("raw".to_string(), runs.into())]), 0)],
        }
    };
    let mut out: Vec<(serde_json::Map<String, serde_json::Value>, u64)> = Vec::new();
    for mut r in parsed {
        let len = r.remove("len").and_then(|l| l.as_u64()).unwrap_or(0);
        if len == 0 {
            continue;
        }
        match out.last_mut() {
            Some((marks, n)) if *marks == r => *n = n.saturating_add(len),
            _ => out.push((r, len)),
        }
    }
    if out.is_empty() && text_len > 0 {
        out.push((serde_json::Map::new(), text_len as u64));
    }
    out
}

fn content(r: &BlockRow) -> Content {
    Content { kind: r.3.clone(), text: r.4.clone(), runs: r.5.clone(), attrs: r.6.clone(), depth: r.7 }
}

/// A body's blocks: id → (parent, content), and the ids in document
/// order (each block, then its children).
struct Side {
    blocks: HashMap<i64, (Option<i64>, Content)>,
    order: Vec<i64>,
}

fn side(rows: &[BlockRow]) -> Side {
    let mut kids: HashMap<Option<i64>, Vec<(i64, i64)>> = HashMap::new();
    let mut blocks = HashMap::new();
    for r in rows {
        kids.entry(r.1).or_default().push((r.2, r.0));
        blocks.insert(r.0, (r.1, content(r)));
    }
    for list in kids.values_mut() {
        list.sort();
    }
    let mut order = Vec::with_capacity(rows.len());
    let mut seen = HashSet::new();
    fn walk(at: Option<i64>, kids: &HashMap<Option<i64>, Vec<(i64, i64)>>, order: &mut Vec<i64>, seen: &mut HashSet<i64>) {
        if let Some(list) = kids.get(&at) {
            for &(_, id) in list {
                if seen.insert(id) {
                    order.push(id);
                    walk(Some(id), kids, order, seen);
                }
            }
        }
    }
    walk(None, &kids, &mut order, &mut seen);
    // Blocks whose parent isn't in the note: after the rest.
    let mut rest: Vec<i64> = rows.iter().map(|r| r.0).filter(|id| !seen.contains(id)).collect();
    rest.sort();
    order.extend(rest);
    Side { blocks, order }
}

/// The blocks of `s` (by id) that are in `base` but moved: their parent
/// changed, or they're not in the longest run of base blocks kept in base
/// order.
fn moved(base: &Side, s: &Side) -> HashSet<i64> {
    let index: HashMap<i64, usize> = base.order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let seq: Vec<(i64, usize)> = s.order.iter().filter_map(|id| index.get(id).map(|&i| (*id, i))).collect();
    // Longest increasing subsequence of base indexes.
    let n = seq.len();
    let mut best = vec![1usize; n];
    let mut prev = vec![usize::MAX; n];
    for i in 0..n {
        for j in 0..i {
            if seq[j].1 < seq[i].1 && best[j] + 1 > best[i] {
                best[i] = best[j] + 1;
                prev[i] = j;
            }
        }
    }
    let mut keep = HashSet::new();
    // Among runs as long, the one ending lowest in base: a block swapped
    // with its neighbour counts as the one that moved past it.
    if let Some(mut i) = (0..n).max_by_key(|&i| (best[i], std::cmp::Reverse(seq[i].1))) {
        loop {
            keep.insert(seq[i].0);
            if prev[i] == usize::MAX {
                break;
            }
            i = prev[i];
        }
    }
    let mut out: HashSet<i64> = seq.iter().map(|s| s.0).filter(|id| !keep.contains(id)).collect();
    for &(id, _) in &seq {
        if s.blocks[&id].0 != base.blocks[&id].0 {
            out.insert(id);
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum From {
    Base,
    Ours,
    Theirs,
}

/// What one side lost to the other's later clock, in a block that kept
/// no twin (losses-said.md): its formatting (kind or marks, the words
/// alike), or its place (moved on both sides to different places).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    Format,
    Place,
}

/// The merged blocks (sorted as stored: by parent, position, id) and the
/// ids of the "also edited" blocks it added.
pub fn merge(
    base: &[BlockRow],
    ours: &[BlockRow],
    theirs: &[BlockRow],
    ours_hlc: &str,
    theirs_hlc: &str,
    their_device: &str,
) -> (Vec<BlockRow>, Vec<i64>) {
    let (blocks, twins, _) = merge_with_losses(base, ours, theirs, ours_hlc, theirs_hlc, their_device);
    (blocks, twins)
}

/// As `merge`, with the blocks where the earlier side lost by clock and
/// kept no twin, in the order they're met (each block once per kind).
/// Which side lost: the earlier clock (`theirs_hlc > ours_hlc`: ours).
/// The merged blocks are exactly `merge`'s.
pub fn merge_with_losses(
    base: &[BlockRow],
    ours: &[BlockRow],
    theirs: &[BlockRow],
    ours_hlc: &str,
    theirs_hlc: &str,
    their_device: &str,
) -> (Vec<BlockRow>, Vec<i64>, Vec<(i64, Lost)>) {
    let (b, o, t) = (side(base), side(ours), side(theirs));
    let (moved_o, moved_t) = (moved(&b, &o), moved(&b, &t));
    let theirs_later = theirs_hlc > ours_hlc;

    // What survives, with what content; and the conflicts.
    let mut ids: Vec<i64> = Vec::new();
    let mut seen = HashSet::new();
    for id in b.order.iter().chain(&o.order).chain(&t.order) {
        if seen.insert(*id) {
            ids.push(*id);
        }
    }
    let mut keep: HashMap<i64, Content> = HashMap::new();
    let mut twins: Vec<(i64, Content)> = Vec::new();
    let mut lost: Vec<(i64, Lost)> = Vec::new();
    for &id in &ids {
        let (bc, oc, tc) = (b.blocks.get(&id).map(|x| &x.1), o.blocks.get(&id).map(|x| &x.1), t.blocks.get(&id).map(|x| &x.1));
        let chosen = match (bc, oc, tc) {
            (Some(bc), Some(oc), Some(tc)) => {
                if oc == bc || oc == tc {
                    Some(tc.clone())
                } else if tc == bc {
                    Some(oc.clone())
                } else if oc.text == tc.text {
                    // Same words, different kind or marks: the later wins.
                    lost.push((id, Lost::Format));
                    Some(if theirs_later { tc.clone() } else { oc.clone() })
                } else {
                    twins.push((id, tc.clone()));
                    Some(oc.clone())
                }
            }
            (Some(bc), None, Some(tc)) => (tc != bc).then(|| tc.clone()),
            (Some(bc), Some(oc), None) => (oc != bc).then(|| oc.clone()),
            (Some(_), None, None) => None,
            (None, Some(oc), None) => Some(oc.clone()),
            (None, None, Some(tc)) => Some(tc.clone()),
            (None, Some(oc), Some(tc)) => {
                if oc != tc {
                    twins.push((id, tc.clone()));
                }
                Some(oc.clone())
            }
            (None, None, None) => None,
        };
        if let Some(c) = chosen {
            keep.insert(id, c);
        }
    }

    // A block moved on both sides to different places (its parent, or
    // the block before it among its siblings): the earlier side's place
    // is lost. Moved on both to the same place: nothing lost.
    let place = |s: &Side, id: i64| -> (Option<i64>, Option<i64>) {
        let parent = s.blocks.get(&id).and_then(|x| x.0);
        let at = s.order.iter().position(|x| *x == id).unwrap_or(s.order.len());
        let before = s.order[..at].iter().rev().find(|x| s.blocks.get(x).and_then(|y| y.0) == parent).copied();
        (parent, before)
    };
    for &id in &ids {
        if keep.contains_key(&id) && b.blocks.contains_key(&id) && moved_o.contains(&id) && moved_t.contains(&id) && place(&o, id) != place(&t, id) {
            lost.push((id, Lost::Place));
        }
    }

    // Where each surviving block's place comes from.
    let from = |id: i64| -> From {
        let in_b = b.blocks.contains_key(&id);
        if in_b {
            match (moved_o.contains(&id), moved_t.contains(&id)) {
                (true, true) => {
                    if theirs_later { From::Theirs } else { From::Ours }
                }
                (true, false) => From::Ours,
                (false, true) => From::Theirs,
                // Moved on neither, but gone from one side (edited on the
                // other): base place.
                _ => From::Base,
            }
        } else if o.blocks.contains_key(&id) {
            From::Ours
        } else {
            From::Theirs
        }
    };
    let mut seq: Vec<i64> = b.order.iter().copied().filter(|id| keep.contains_key(id) && from(*id) == From::Base).collect();
    // Placed blocks and what they were placed after (`None`: the start).
    let mut anchor_of: HashMap<i64, (From, Option<i64>)> = HashMap::new();
    for (who, s) in [(From::Ours, &o), (From::Theirs, &t)] {
        for (i, &id) in s.order.iter().enumerate() {
            if !keep.contains_key(&id) || from(id) != who || seq.contains(&id) {
                continue;
            }
            // Nearest block before it on this side that's placed already.
            let anchor = s.order[..i].iter().rev().copied().find(|p| seq.contains(p));
            let mut at = anchor.map_or(0, |p| seq.iter().position(|x| *x == p).unwrap() + 1);
            if who == From::Theirs {
                // Ours first at the same spot.
                while at < seq.len() && anchor_of.get(&seq[at]) == Some(&(From::Ours, anchor)) {
                    at += 1;
                }
            }
            seq.insert(at, id);
            anchor_of.insert(id, (who, anchor));
        }
    }
    // Anything left (placed after a block placed later): at the end, in
    // id order.
    let mut left: Vec<i64> = keep.keys().copied().filter(|id| !seq.contains(id)).collect();
    left.sort();
    seq.extend(left);

    // The "also edited" blocks, right below their originals.
    let mut taken: HashSet<i64> = keep.keys().copied().collect();
    let mut twin_ids = Vec::new();
    let mut twin_content: HashMap<i64, Content> = HashMap::new();
    let mut twin_parent: HashMap<i64, i64> = HashMap::new();
    for (orig, c) in &twins {
        let id = free_twin_id(*orig, &c.text, &taken);
        taken.insert(id);
        let at = seq.iter().position(|x| x == orig).map_or(seq.len(), |p| p + 1);
        seq.insert(at, id);
        twin_ids.push(id);
        twin_parent.insert(id, *orig);
        twin_content.insert(id, marked(c, their_device));
    }

    // Parents: from the side the place came from; one that's gone: top.
    let parent_by = |id: i64| -> Option<i64> {
        let p = match from(id) {
            From::Base => b.blocks.get(&id).and_then(|x| x.0),
            From::Ours => o.blocks.get(&id).and_then(|x| x.0),
            From::Theirs => t.blocks.get(&id).and_then(|x| x.0),
        };
        p.filter(|p| keep.contains_key(p))
    };
    let mut next: HashMap<Option<i64>, i64> = HashMap::new();
    let mut out: Vec<BlockRow> = Vec::with_capacity(seq.len());
    for id in seq {
        let parent = match twin_parent.get(&id) {
            Some(orig) => parent_by(*orig),
            None => parent_by(id),
        };
        let pos = next.entry(parent).or_insert(0);
        let c = twin_content.get(&id).or_else(|| keep.get(&id)).unwrap();
        out.push((id, parent, *pos, c.kind.clone(), c.text.clone(), c.runs.clone(), c.attrs.clone(), c.depth));
        *pos += 1;
    }
    out.sort_by_key(|r| (r.1, r.2, r.0));
    (out, twin_ids, lost)
}

/// The "also edited" block's id: the first of `orig`'s twin ids (each
/// made from the one before) that isn't taken, the same on every device.
///
/// That walk can come back on itself: an empty text does at once (its
/// step undoes itself), any text can in principle. It never ended there,
/// so no device holds an id from that point on. Only then does it go on
/// differently: the text with a counter mixed in, and past as many tries
/// as there are ids taken, the lowest free id. It always ends.
fn free_twin_id(orig: i64, text: &str, taken: &HashSet<i64>) -> i64 {
    let mut id = twin_id(orig, text);
    let mut tried = HashSet::new();
    while taken.contains(&id) {
        if !tried.insert(id) {
            // Back on itself.
            for n in 1..=taken.len() as u64 + 1 {
                let next = twin_id(id, &format!("{text}\0{n}"));
                if !taken.contains(&next) {
                    return next;
                }
            }
            return (1..).find(|i| !taken.contains(i)).unwrap_or(1);
        }
        id = twin_id(id, text);
    }
    id
}

/// A block id made from another and a text: the same on every device.
fn twin_id(orig: i64, text: &str) -> i64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ (orig as u64);
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let id = (h & (i64::MAX as u64)) as i64;
    if id == 0 { 1 } else { id }
}

/// Theirs, with the marker in front (its runs moved along).
fn marked(c: &Content, device: &str) -> Content {
    let marker = format!("↳ also edited on {device}: ");
    let mut out = c.clone();
    out.text = format!("{marker}{}", c.text);
    if !c.runs.is_empty()
        && let Ok(serde_json::Value::Array(mut runs)) = serde_json::from_str::<serde_json::Value>(&c.runs)
    {
        runs.insert(0, serde_json::json!({ "len": marker.len() }));
        out.runs = serde_json::Value::Array(runs).to_string();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, pos: i64, text: &str) -> BlockRow {
        (id, None, pos, "Text".into(), text.into(), String::new(), String::new(), 0)
    }

    #[test]
    fn huge_run_lengths_from_another_device_dont_panic_the_merge() {
        let runs = |r: &str| -> BlockRow { (1, None, 0, "Text".into(), "abcd".into(), r.into(), String::new(), 0) };
        let huge = format!(r#"[{{"len":{m},"bold":true}},{{"len":{m},"bold":true}}]"#, m = u64::MAX - 1);
        // Neighbours with the same marks are joined: their lengths add up.
        let joined = styles(&huge, 4);
        assert_eq!(joined.len(), 1);
        // Both sides changed, so the merge compares their runs.
        let base = [runs(r#"[{"len":4}]"#)];
        let ours = [runs(r#"[{"len":4,"italic":true}]"#)];
        let theirs = [runs(&huge)];
        let (out, _) = merge(&base, &ours, &theirs, "1", "2", "Mac");
        assert!(!out.is_empty());
    }

    #[test]
    fn a_real_change_of_marks_still_counts() {
        let runs = |r: &str, t: &str| -> BlockRow { (1, None, 0, "Text".into(), t.into(), r.into(), String::new(), 0) };
        let base = [runs(r#"[{"len":4}]"#, "abcd")];
        // Theirs made half of it bold; ours left it: theirs is taken.
        let theirs = [runs(r#"[{"len":2},{"len":2,"bold":true}]"#, "abcd")];
        let (out, twins) = merge(&base, &base, &theirs, "1", "2", "Mac");
        assert!(twins.is_empty());
        assert_eq!(out[0].5, theirs[0].5, "theirs' bold kept");
        // Both changed the marks differently (same words): the later wins,
        // no twin; were they the same, ours would be kept.
        let ours = [runs(r#"[{"len":4,"italic":true}]"#, "abcd")];
        let (out, twins) = merge(&base, &ours, &theirs, "1", "2", "Mac");
        assert!(twins.is_empty());
        assert_eq!(out[0].5, theirs[0].5, "theirs is later");
        let (out, _) = merge(&base, &ours, &theirs, "3", "2", "Mac");
        assert_eq!(out[0].5, ours[0].5, "ours is later");
        // A different link target is a change too.
        let a = [runs(r#"[{"len":4,"link":"https://a.example"}]"#, "abcd")];
        let b = [runs(r#"[{"len":4,"link":"https://b.example"}]"#, "abcd")];
        let (out, _) = merge(&a, &a, &b, "1", "2", "Mac");
        assert_eq!(out[0].5, b[0].5, "theirs' link taken");
        // Bold against plain, and the same marks over different lengths.
        let plain = [runs(r#"[{"len":4}]"#, "abcd")];
        let bold = [runs(r#"[{"len":4,"bold":true}]"#, "abcd")];
        let (out, _) = merge(&plain, &plain, &bold, "1", "2", "Mac");
        assert_eq!(out[0].5, bold[0].5);
        let short = [runs(r#"[{"len":1,"bold":true},{"len":3}]"#, "abcd")];
        let (out, _) = merge(&bold, &bold, &short, "1", "2", "Mac");
        assert_eq!(out[0].5, short[0].5);
    }

    #[test]
    fn table_cells_split_differently_are_the_same_table() {
        let table = |cell_runs: &str| -> BlockRow {
            let attrs = format!(r#"{{"cols":["left"],"rows":[[{{"text":"abcd","runs":{cell_runs}}}]]}}"#);
            (1, None, 0, "Table".into(), String::new(), String::new(), attrs, 0)
        };
        let base = [table(r#"[{"len":4,"bold":true}]"#)];
        let theirs = [table(r#"[{"len":2,"bold":true},{"len":2,"bold":true}]"#)];
        // Ours deleted it; theirs only split a run: it stays deleted.
        let (out, twins) = merge(&base, &[], &theirs, "2", "1", "Mac");
        assert!(out.is_empty() && twins.is_empty());
        // A real change in a cell still counts.
        let changed = [table(r#"[{"len":4}]"#)];
        let (out, _) = merge(&base, &[], &changed, "2", "1", "Mac");
        assert_eq!(out.len(), 1, "an edit never loses to a delete");
    }

    #[test]
    fn runs_split_differently_are_the_same_block() {
        let runs = |r: &str, t: &str| -> BlockRow { (1, None, 0, "Text".into(), t.into(), r.into(), String::new(), 0) };
        // Stored split (bold, bold); read back from Markdown as one run.
        let base = [runs(r#"[{"len":4,"bold":true}]"#, "abcd")];
        let theirs = [runs(r#"[{"len":2,"bold":true},{"len":2,"bold":true}]"#, "abcd")];
        let ours = [runs(r#"[{"len":4,"bold":true}]"#, "abcdef")];
        let (out, twins) = merge(&base, &ours, &theirs, "2", "1", "Mac");
        assert!(twins.is_empty(), "theirs didn't change it");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].4, "abcdef");
        // A plain block: no runs, or one plain run, is the same.
        let base = [runs("", "plain")];
        let theirs = [runs(r#"[{"len":5}]"#, "plain")];
        let (out, twins) = merge(&base, &[], &theirs, "2", "1", "Mac");
        assert!(twins.is_empty() && out.is_empty(), "deleted by ours, unchanged by theirs: deleted");
    }

    /// Blocks from (id, text) in order.
    fn body(items: &[(i64, &str)]) -> Vec<BlockRow> {
        items.iter().enumerate().map(|(i, (id, t))| row(*id, i as i64, t)).collect()
    }

    fn texts(rows: &[BlockRow]) -> Vec<String> {
        let mut r = rows.to_vec();
        r.sort_by_key(|x| (x.1, x.2));
        r.iter().map(|x| x.4.clone()).collect()
    }

    #[test]
    fn different_blocks_edited_on_each_side_merge_with_no_marker() {
        let base = body(&[(1, "a"), (2, "b"), (3, "c")]);
        let ours = body(&[(1, "a!"), (2, "b"), (3, "c")]);
        let theirs = body(&[(1, "a"), (2, "b"), (3, "c?")]);
        let (m, conflicts) = merge(&base, &ours, &theirs, "1", "2", "Phone");
        assert_eq!(texts(&m), ["a!", "b", "c?"]);
        assert!(conflicts.is_empty());
    }

    #[test]
    fn blocks_added_on_both_sides_are_kept_ours_first_at_the_same_spot() {
        let base = body(&[(1, "a"), (2, "b")]);
        let ours = body(&[(1, "a"), (10, "ours after a"), (2, "b"), (11, "ours at end")]);
        let theirs = body(&[(1, "a"), (20, "theirs after a"), (2, "b"), (21, "theirs at end")]);
        let (m, conflicts) = merge(&base, &ours, &theirs, "1", "2", "Phone");
        assert_eq!(texts(&m), ["a", "ours after a", "theirs after a", "b", "ours at end", "theirs at end"]);
        assert!(conflicts.is_empty());
        // At the very start too.
        let ours = body(&[(10, "o0"), (1, "a"), (2, "b")]);
        let theirs = body(&[(20, "t0"), (1, "a"), (2, "b")]);
        assert_eq!(texts(&merge(&base, &ours, &theirs, "1", "2", "P").0), ["o0", "t0", "a", "b"]);
    }

    #[test]
    fn an_edit_wins_over_a_delete_and_an_untouched_delete_stays_deleted() {
        let base = body(&[(1, "a"), (2, "b"), (3, "c")]);
        // Ours deletes b and c; theirs edits b.
        let ours = body(&[(1, "a")]);
        let theirs = body(&[(1, "a"), (2, "b edited"), (3, "c")]);
        assert_eq!(texts(&merge(&base, &ours, &theirs, "1", "2", "P").0), ["a", "b edited"]);
        // And the other way round.
        assert_eq!(texts(&merge(&base, &theirs, &ours, "1", "2", "P").0), ["a", "b edited"]);
    }

    /// Pinned (`block-links-left.md`): the "also edited" copy of a block
    /// with an anchor carries the same anchor, not one of its own, so a
    /// link to it lands on the first of the two, the original.
    #[test]
    fn the_also_edited_copy_keeps_the_original_s_anchor() {
        let anchored = |text: &str| -> BlockRow { (1, None, 0, "Text".into(), text.into(), String::new(), r#"{"anchor":"ab12cd"}"#.into(), 0) };
        let (m, conflicts) = merge(&[anchored("a")], &[anchored("a mine")], &[anchored("a theirs")], "1", "2", "iPhone");
        assert_eq!(texts(&m), ["a mine", "↳ also edited on iPhone: a theirs"]);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(m[0].0, 1, "the original keeps its id, first");
        assert!(m.iter().all(|r| r.6 == r#"{"anchor":"ab12cd"}"#), "the same anchor on both: {m:?}");
    }

    #[test]
    fn the_same_block_edited_on_both_gives_the_side_by_side_pair() {
        let base = body(&[(1, "a"), (2, "b")]);
        let ours = body(&[(1, "a mine"), (2, "b")]);
        let theirs = body(&[(1, "a theirs"), (2, "b")]);
        let (m, conflicts) = merge(&base, &ours, &theirs, "1", "2", "iPhone");
        assert_eq!(texts(&m), ["a mine", "↳ also edited on iPhone: a theirs", "b"]);
        assert_eq!(conflicts.len(), 1);
        assert!(m.iter().any(|r| r.0 == conflicts[0]));
        // The same change on both: no conflict.
        let (m, c) = merge(&base, &ours, &ours, "1", "2", "P");
        assert_eq!(texts(&m), ["a mine", "b"]);
        assert!(c.is_empty());
    }

    #[test]
    fn marks_move_along_behind_the_marker() {
        let base = vec![row(1, 0, "x")];
        let mut ours = vec![row(1, 0, "mine")];
        let mut theirs = vec![row(1, 0, "bold")];
        theirs[0].5 = r#"[{"len":4,"bold":true}]"#.into();
        ours[0].5 = String::new();
        let (m, _) = merge(&base, &ours, &theirs, "1", "2", "P");
        let twin = m.iter().find(|r| r.4.starts_with('↳')).unwrap();
        let marker_len = "↳ also edited on P: ".len();
        assert_eq!(twin.5, format!(r#"[{{"len":{marker_len}}},{{"len":4,"bold":true}}]"#));
    }

    #[test]
    fn a_move_on_one_side_is_kept_and_on_both_the_later_wins() {
        let base = body(&[(1, "a"), (2, "b"), (3, "c")]);
        let ours = body(&[(3, "c"), (1, "a"), (2, "b")]);
        let theirs = body(&[(1, "a"), (2, "b edited"), (3, "c")]);
        assert_eq!(texts(&merge(&base, &ours, &theirs, "1", "2", "P").0), ["c", "a", "b edited"]);
        // Both move c: ours to the front, theirs between a and b.
        let theirs = body(&[(1, "a"), (3, "c"), (2, "b")]);
        assert_eq!(texts(&merge(&base, &ours, &theirs, "1", "2", "P").0), ["a", "c", "b"]);
        assert_eq!(texts(&merge(&base, &ours, &theirs, "3", "2", "P").0), ["c", "a", "b"]);
    }

    /// A drag on one device (several blocks at once: a list item and its
    /// sub-item to the end) against an edit, a delete and a new block on
    /// the other: the move is kept, and nothing of theirs is lost.
    #[test]
    fn a_drag_of_several_blocks_merges_as_a_reorder_with_nothing_lost() {
        let base = body(&[(1, "intro"), (2, "- item"), (3, "  sub"), (4, "middle"), (5, "end")]);
        let ours = body(&[(1, "intro"), (4, "middle"), (5, "end"), (2, "- item"), (3, "  sub")]);
        let theirs = body(&[(1, "intro"), (2, "- item"), (3, "  sub, edited"), (6, "new"), (5, "end")]);
        let (m, also) = merge(&base, &ours, &theirs, "1", "2", "P");
        assert!(also.is_empty(), "no conflict: different changes");
        let t = texts(&m);
        for want in ["intro", "end", "- item", "  sub, edited", "new"] {
            assert!(t.iter().any(|x| x == want), "{want} kept: {t:?}");
        }
        assert!(!t.iter().any(|x| x == "middle"), "their delete of an untouched block stays");
        let at = |w: &str| t.iter().position(|x| x == w).unwrap();
        assert!(at("end") < at("- item") && at("- item") < at("  sub, edited"), "the dragged two moved together: {t:?}");
    }

    #[test]
    fn nested_blocks_keep_their_parent() {
        let quote = |id, pos| (id, None, pos, "Quote".to_string(), String::new(), String::new(), String::new(), 0);
        let child = |id, parent, pos, t: &str| (id, Some(parent), pos, "Text".to_string(), t.to_string(), String::new(), String::new(), 0);
        let base = vec![quote(1, 0), child(2, 1, 0, "in quote")];
        let ours = vec![quote(1, 0), child(2, 1, 0, "in quote"), child(3, 1, 1, "added inside")];
        let theirs = vec![quote(1, 0), child(2, 1, 0, "in quote, edited"), row(4, 1, "after")];
        let (m, _) = merge(&base, &ours, &theirs, "1", "2", "P");
        let get = |id| m.iter().find(|r| r.0 == id).unwrap().clone();
        assert_eq!(get(2).1, Some(1));
        assert_eq!(get(2).4, "in quote, edited");
        assert_eq!((get(3).1, get(3).2), (Some(1), 1));
        assert_eq!((get(4).1, get(4).2), (None, 1));
    }

    /// The merge, on a thread: `None` if it hasn't finished in 5 s.
    fn merge_in_time(base: Vec<BlockRow>, ours: Vec<BlockRow>, theirs: Vec<BlockRow>) -> Option<(Vec<BlockRow>, Vec<i64>)> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(merge(&base, &ours, &theirs, "1", "2", "P"));
        });
        rx.recv_timeout(std::time::Duration::from_secs(5)).ok()
    }

    /// A clash whose twin id walk comes back on itself still ends, with
    /// both versions kept under distinct ids. An empty text does it at
    /// once (its twin id step undoes itself): a block cleared on one
    /// device, edited on the other, for the second time. Seed 2161 of the
    /// randomised test hung there. A text can do it too: for "a", these
    /// two ids step to each other.
    #[test]
    fn a_clash_whose_twin_ids_come_back_on_themselves_still_ends() {
        let first = twin_id(7, "");
        let cases = [
            // The block's earlier "also edited" twin, of an empty text, is there.
            (7, "", vec![row(7, 0, "mine"), row(first, 1, "↳ also edited on P: ")]),
            // Another block already has the id the walk steps back to.
            (13051600833064449, "a", vec![row(13051600833064449, 0, "mine"), row(3291044831193664575, 1, "other")]),
        ];
        for (orig, text, ours) in cases {
            let base: Vec<BlockRow> = ours.iter().map(|r| if r.0 == orig { row(orig, 0, "x") } else { r.clone() }).collect();
            let theirs: Vec<BlockRow> = ours.iter().map(|r| if r.0 == orig { row(orig, 0, text) } else { r.clone() }).collect();
            let (m, twins) = merge_in_time(base, ours.clone(), theirs).unwrap_or_else(|| panic!("the merge of {orig} with {text:?} never ended"));
            assert_eq!(twins.len(), 1, "{orig}: both versions kept");
            let ids: HashSet<i64> = m.iter().map(|r| r.0).collect();
            assert_eq!(ids.len(), m.len(), "{orig}: an id twice");
            assert!(ours.iter().all(|r| ids.contains(&r.0)), "{orig}: a block lost");
            assert!(m.iter().any(|r| r.0 == twins[0] && r.4 == format!("↳ also edited on P: {text}")), "{orig}: {m:?}");
        }
    }

    /// For any block, any text (empty too) and any ids taken, the twin id
    /// walk ends on a free id; wherever the walk of older builds ended, it
    /// ends on that same id, so no twin already stored changes.
    #[test]
    fn the_twin_id_walk_always_ends_and_keeps_every_id_it_made_before() {
        // The walk of older builds, cut off: `None` where it never ended.
        fn old(orig: i64, text: &str, taken: &HashSet<i64>) -> Option<i64> {
            let mut id = twin_id(orig, text);
            for _ in 0..=taken.len() + 1 {
                if !taken.contains(&id) {
                    return Some(id);
                }
                id = twin_id(id, text);
            }
            None
        }
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rand = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let texts = ["", "a", "one", "↳ also edited on P: ", "  sub, edited"];
        let (mut ended_before, mut cycled) = (0, 0);
        for case in 0..4000 {
            let orig = (rand() >> 1) as i64 | 1;
            let text = texts[case % texts.len()];
            // Taken: the start of this block's own walk (so the walk is
            // pushed along it), now and then a cycle back, and noise.
            let mut taken: HashSet<i64> = (0..rand() % 6).map(|_| (rand() >> 1) as i64).collect();
            taken.insert(orig);
            let mut id = twin_id(orig, text);
            for _ in 0..rand() % 5 {
                taken.insert(id);
                id = twin_id(id, text);
            }
            let (orig, text) = if case % 50 == 0 { (13051600833064449, "a") } else { (orig, text) };
            if case % 50 == 0 {
                taken.extend([13051600833064449, 3291044831193664575]);
            }
            let got = free_twin_id(orig, text, &taken);
            assert!(!taken.contains(&got), "case {case}: {got} is taken");
            match old(orig, text, &taken) {
                Some(want) => {
                    assert_eq!(got, want, "case {case}: an id older builds made changed");
                    ended_before += 1;
                }
                None => cycled += 1,
            }
            assert_eq!(free_twin_id(orig, text, &taken), got, "case {case}: not the same every time");
        }
        assert!(ended_before > 1000 && cycled > 100, "{ended_before} ended before, {cycled} cycled");
    }

    #[test]
    fn merging_is_deterministic() {
        let base = body(&[(1, "a"), (2, "b")]);
        let ours = body(&[(1, "x"), (5, "new"), (2, "b")]);
        let theirs = body(&[(1, "y"), (2, "b"), (6, "n2")]);
        let a = merge(&base, &ours, &theirs, "1", "2", "P");
        for _ in 0..5 {
            assert_eq!(merge(&base, &ours, &theirs, "1", "2", "P"), a);
        }
    }
}
