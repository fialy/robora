//! Markdown in, the same block ids out.
//!
//! Parsing Markdown makes new blocks with new ids. Were they kept, the
//! three-way merge would see every paragraph deleted and added again, and
//! any edit on the phone would clash with any edit on the Mac. So the
//! parsed blocks are matched to the note's blocks (in document order,
//! nested blocks included): first the longest run of blocks with the same
//! content, then, between those, blocks at the same place of the same
//! kind (an edited paragraph). Matched blocks keep their old id (and fold);
//! only blocks with no match get new ids.

use learning_skills_core::block::random_block_id;
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText, Run};
use std::collections::HashSet;
use std::mem::discriminant;

/// A block as Markdown sees it: no id, no fold, no children (and no table
/// cell ids), and side-by-side runs with the same marks as one run (as a
/// sync's "also edited" marker is put in front of a paragraph).
fn shallow(b: &Block) -> Block {
    let mut s = b.clone();
    s.id = BlockId(0);
    s.folded = false;
    s.children = Vec::new();
    one_run_per_style(&mut s.text);
    if let BlockKind::Table(t) = &mut s.kind {
        for row in &mut t.rows {
            for c in row {
                c.id = BlockId(0);
                one_run_per_style(&mut c.text);
            }
        }
    }
    s
}

fn one_run_per_style(t: &mut RichText) {
    let mut runs: Vec<Run> = Vec::with_capacity(t.runs.len());
    for r in t.runs.drain(..) {
        match runs.last_mut() {
            Some(last) if last.marks == r.marks => last.len += r.len,
            _ => runs.push(r),
        }
    }
    t.runs = runs;
}

/// Blocks as Markdown sees them, children included: what `lossless`
/// compares.
pub fn normalized(blocks: &[Block]) -> Vec<Block> {
    blocks
        .iter()
        .map(|b| {
            let mut s = shallow(b);
            s.children = normalized(&b.children);
            s
        })
        .collect()
}

/// Markdown gives back the same blocks (ids and folds aside), the empty
/// paragraphs that carry nothing left out: Markdown writes those as
/// nothing, and saving from it drops them, which loses nothing.
pub fn lossless(doc: &Document) -> bool {
    let md = crate::body_markdown(doc);
    let kept: Vec<Block> = doc.blocks.iter().filter(|b| !carries_nothing(b)).cloned().collect();
    normalized(&learning_skills_core::format::markdown::from_markdown(&md)) == normalized(&kept)
}

/// A paragraph with no text, no anchor (nothing links to it), no blocks
/// under it, and no marks, colour, alignment or indent.
fn carries_nothing(b: &Block) -> bool {
    matches!(b.kind, BlockKind::Text)
        && b.text.text.is_empty()
        && b.text.runs.iter().all(|r| r.len == 0 && r.marks == Default::default())
        && b.anchor.is_none()
        && b.children.is_empty()
        && b.bg.is_none()
        && b.align == Default::default()
        && b.depth == 0
}

fn flatten<'a>(blocks: &'a [Block], out: &mut Vec<&'a Block>) {
    for b in blocks {
        out.push(b);
        flatten(&b.children, out);
    }
}

/// `new` (from `keep_ids`) is `old` as far as Markdown can tell, with
/// the same ids: saving it would change nothing that shows.
pub fn unchanged(old: &[Block], new: &[Block]) -> bool {
    let (mut o, mut n) = (Vec::new(), Vec::new());
    flatten(old, &mut o);
    flatten(new, &mut n);
    o.len() == n.len() && o.iter().zip(&n).all(|(a, b)| a.id == b.id) && normalized(old) == normalized(new)
}

/// Give `new` (parsed from Markdown) the ids of the blocks of `old` they
/// are; the rest get fresh ones.
pub fn keep_ids(old: &[Block], new: &mut [Block]) {
    let mut o = Vec::new();
    flatten(old, &mut o);
    let n_sig: Vec<Block> = {
        let mut f = Vec::new();
        flatten(new, &mut f);
        f.into_iter().map(shallow).collect()
    };
    let o_sig: Vec<Block> = o.iter().map(|b| shallow(b)).collect();
    let (on, nn) = (o.len(), n_sig.len());

    // Longest common subsequence of equal blocks.
    let mut lcs = vec![vec![0u32; nn + 1]; on + 1];
    for i in (0..on).rev() {
        for j in (0..nn).rev() {
            lcs[i][j] = if o_sig[i] == n_sig[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < on && j < nn {
        if o_sig[i] == n_sig[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    // Between matches: the same place and kind is the same block, edited.
    let mut matched: Vec<Option<usize>> = vec![None; nn];
    let mut prev = (0, 0);
    for &(oi, nj) in pairs.iter().chain(std::iter::once(&(on, nn))) {
        let (gap_o, gap_n) = (prev.0..oi, prev.1..nj);
        for (a, b) in gap_o.zip(gap_n) {
            if discriminant(&o_sig[a].kind) == discriminant(&n_sig[b].kind) {
                matched[b] = Some(a);
            }
        }
        if oi < on {
            matched[nj] = Some(oi);
        }
        prev = (oi + 1, nj + 1);
    }

    // Write the ids, in the same order.
    let mut used: HashSet<u64> = HashSet::new();
    let mut fresh = || loop {
        let id = random_block_id();
        if !used.contains(&id) && !o.iter().any(|b| b.id.0 == id) {
            used.insert(id);
            return BlockId(id);
        }
    };
    let mut k = 0;
    fn assign(blocks: &mut [Block], k: &mut usize, matched: &[Option<usize>], o: &[&Block], fresh: &mut dyn FnMut() -> BlockId) {
        for b in blocks {
            let old = matched[*k].map(|i| o[i]);
            *k += 1;
            match old {
                Some(ob) => {
                    b.id = ob.id;
                    b.folded = ob.folded;
                }
                None => b.id = fresh(),
            }
            if let BlockKind::Table(t) = &mut b.kind {
                let old_cells = old.and_then(|ob| match &ob.kind {
                    BlockKind::Table(ot) => Some(ot),
                    _ => None,
                });
                for (r, row) in t.rows.iter_mut().enumerate() {
                    for (c, cell) in row.iter_mut().enumerate() {
                        cell.id = old_cells.and_then(|ot| ot.rows.get(r)?.get(c)).map_or_else(&mut *fresh, |oc| oc.id);
                    }
                }
            }
            assign(&mut b.children, k, matched, o, fresh);
        }
    }
    assign(new, &mut k, &matched, &o, &mut fresh);
}

/// Give every block of `new` (parsed from Markdown, to go after `old`) a
/// fresh random id, its table cells too, none equal to one of `old`'s or
/// to another in `new`: added blocks, never matched to blocks already
/// there (the sync rules: new blocks get random 63-bit ids).
pub fn fresh_ids(old: &[Block], new: &mut [Block]) {
    let mut used: HashSet<u64> = HashSet::new();
    fn taken(blocks: &[Block], used: &mut HashSet<u64>) {
        for b in blocks {
            used.insert(b.id.0);
            if let BlockKind::Table(t) = &b.kind {
                used.extend(t.rows.iter().flatten().map(|c| c.id.0));
            }
            taken(&b.children, used);
        }
    }
    taken(old, &mut used);
    let mut fresh = || loop {
        let id = random_block_id();
        if used.insert(id) {
            return BlockId(id);
        }
    };
    fn assign(blocks: &mut [Block], fresh: &mut dyn FnMut() -> BlockId) {
        for b in blocks {
            b.id = fresh();
            if let BlockKind::Table(t) = &mut b.kind {
                for cell in t.rows.iter_mut().flatten() {
                    cell.id = fresh();
                }
            }
            assign(&mut b.children, fresh);
        }
    }
    assign(new, &mut fresh);
}
