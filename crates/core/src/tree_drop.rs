//! Where a note dragged in the sidebar lands: the pointer over the shown
//! rows becomes a `DropAt` (`hit`), and a `DropAt` becomes the parent and
//! index `Library::move_doc` takes (`resolve`). No window here, so the math
//! is tested on its own.
//!
//! Any note can take children, so a row's middle half drops into it and
//! only its top and bottom quarters drop beside it. Between rows, the depth
//! comes from the pointer's sideways travel (as in Quiet's `slot_depth`),
//! clamped to what the neighbours allow: under the last child of a branch,
//! moving left drops after that branch's parent, one level up.
//!
//! The rows can be a whole tree (the sidebar: depth 0 is the top level) or
//! one note's descendants (the subtree panel: depth 0 is that note's
//! children, `root`). A drop is named by the note it lands next to, so its
//! parent is that note's parent either way; `root` only says where a drop
//! with no rows to land by goes.

use crate::DocId;
use crate::library::Library;

/// A shown row of the sidebar's tree: the note, its depth, whether it has
/// children (`sidebar::flat_rows` builds these, folded branches skipped).
pub type Row = (DocId, usize, bool);

/// Where a drop puts the note, named by the note it lands next to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropAt {
    /// A sibling just before this note.
    Before(DocId),
    /// A sibling just after this note (and everything under it).
    After(DocId),
    /// The last child of this note.
    Into(DocId),
    /// The last note at the top level.
    End,
}

/// What a drop does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// `Library::move_doc(id, parent, index)`: `index` counts the siblings
    /// with the moved note already taken out.
    Move { parent: Option<DocId>, index: usize },
    /// It's where it already is.
    Stay,
    /// Onto itself or into its own subtree (or a note that's gone).
    Invalid,
}

/// How a hit shows: a line in the gap above shown row `gap` (`gap ==
/// rows.len()`: below the last), indented to `depth`; or a wash on row `i`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Line { gap: usize, depth: usize },
    Row(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub at: DropAt,
    pub mark: Mark,
}

/// The share of a row's height at its top and at its bottom that drops
/// beside it; the middle drops into it.
pub const EDGE: f32 = 0.25;

/// The drop under the pointer, `y` down from the top of the first row (the
/// scroll already taken off), each row `pitch` tall. `desired` is the depth
/// the pointer asks for between rows; it's clamped to what the rows around
/// the gap allow. Below the last row is the gap after it. `root`: the note
/// the rows are the descendants of (`None`: the whole tree).
pub fn hit(rows: &[Row], y: f32, pitch: f32, desired: usize, root: Option<DocId>) -> Hit {
    if rows.is_empty() {
        let at = root.map_or(DropAt::End, DropAt::Into);
        return Hit { at, mark: Mark::Line { gap: 0, depth: 0 } };
    }
    if y < 0. {
        return gap_hit(rows, 0, desired);
    }
    let i = (y / pitch).floor() as usize;
    if i >= rows.len() {
        return gap_hit(rows, rows.len(), desired);
    }
    let frac = (y - i as f32 * pitch) / pitch;
    if frac < EDGE {
        gap_hit(rows, i, desired)
    } else if frac > 1. - EDGE {
        gap_hit(rows, i + 1, desired)
    } else {
        Hit { at: DropAt::Into(rows[i].0), mark: Mark::Row(i) }
    }
}

/// The gap above shown row `gap`: at most one level under the row above
/// it, at least as deep as the row below it (so the rows below keep their
/// parent).
fn gap_hit(rows: &[Row], gap: usize, desired: usize) -> Hit {
    let next = rows.get(gap);
    let Some(prev) = gap.checked_sub(1).and_then(|i| rows.get(i)) else {
        let first = rows[0];
        return Hit { at: DropAt::Before(first.0), mark: Mark::Line { gap: 0, depth: first.1 } };
    };
    let min = next.map_or(0, |n| n.1);
    let max = prev.1 + 1;
    let depth = desired.clamp(min.min(max), max);
    let mark = Mark::Line { gap, depth };
    if depth == max {
        // Under `prev`: before its first child if they show right below,
        // else its last (a leaf's only) child.
        let at = match next {
            Some(n) if n.1 == depth => DropAt::Before(n.0),
            _ => DropAt::Into(prev.0),
        };
        return Hit { at, mark };
    }
    // Shallower than `prev`: after its ancestor at that depth, the nearest
    // row above at that depth in a depth-first list.
    let anchor = rows[..gap].iter().rev().find(|r| r.1 == depth).map_or(prev.0, |r| r.0);
    Hit { at: DropAt::After(anchor), mark }
}

/// `maybe` is `of` or somewhere under it.
fn within(lib: &Library, maybe: DocId, of: DocId) -> bool {
    let mut cur = Some(maybe);
    while let Some(c) = cur {
        if c == of {
            return true;
        }
        cur = lib.parent(c);
    }
    false
}

fn siblings(lib: &Library, parent: Option<DocId>) -> &[DocId] {
    match parent {
        Some(p) => lib.children(p),
        None => lib.roots(),
    }
}

/// What dropping `id` at `at` does.
pub fn resolve(lib: &Library, id: DocId, at: DropAt) -> Landing {
    if !lib.contains(id) {
        return Landing::Invalid;
    }
    let (parent, raw) = match at {
        DropAt::Before(t) | DropAt::After(t) => {
            if !lib.contains(t) {
                return Landing::Invalid;
            }
            // Right before or after itself: where it is.
            if t == id {
                return Landing::Stay;
            }
            if within(lib, t, id) {
                return Landing::Invalid;
            }
            let p = lib.parent(t);
            let Some(i) = siblings(lib, p).iter().position(|&s| s == t) else { return Landing::Invalid };
            (p, i + usize::from(matches!(at, DropAt::After(_))))
        }
        DropAt::Into(t) => {
            if !lib.contains(t) || within(lib, t, id) {
                return Landing::Invalid;
            }
            (Some(t), lib.children(t).len())
        }
        DropAt::End => (None, lib.roots().len()),
    };
    let mut index = raw;
    if lib.parent(id) == parent {
        // `move_doc` takes the note out before it puts it back: the slots
        // after its old place move up one.
        if let Some(old) = siblings(lib, parent).iter().position(|&s| s == id) {
            if old < raw {
                index -= 1;
            }
            if index == old {
                return Landing::Stay;
            }
        }
    }
    Landing::Move { parent, index }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PITCH: f32 = 31.;

    /// Every row shown, depth-first.
    fn rows(lib: &Library) -> Vec<Row> {
        fn walk(lib: &Library, id: DocId, depth: usize, out: &mut Vec<Row>) {
            let kids = lib.children(id);
            out.push((id, depth, !kids.is_empty()));
            for &k in kids {
                walk(lib, k, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        for &r in lib.roots() {
            walk(lib, r, 0, &mut out);
        }
        out
    }

    /// The y of row `i`'s top quarter, middle, bottom quarter.
    fn top(i: usize) -> f32 {
        i as f32 * PITCH + 2.
    }
    fn mid(i: usize) -> f32 {
        i as f32 * PITCH + PITCH / 2.
    }
    fn bottom(i: usize) -> f32 {
        (i + 1) as f32 * PITCH - 2.
    }

    /// Drop `id` where `y` hits (asking for `desired`), and move it.
    fn drop(lib: &mut Library, id: DocId, y: f32, desired: usize) -> Landing {
        let h = hit(&rows(lib), y, PITCH, desired, None);
        let l = resolve(lib, id, h.at);
        if let Landing::Move { parent, index } = l {
            assert!(lib.move_doc(id, parent, index));
        }
        l
    }

    fn titles(lib: &Library, ids: &[DocId]) -> Vec<String> {
        ids.iter().map(|&i| lib.get(i).unwrap().title.text.clone()).collect()
    }

    /// a b c d at the top level.
    fn flat() -> (Library, [DocId; 4]) {
        let mut lib = Library::new();
        let ids = ["a", "b", "c", "d"].map(|t| lib.add_for_tests(t, None));
        (lib, ids)
    }

    #[test]
    fn moving_down_lands_at_the_line() {
        let (mut lib, [a, ..]) = flat();
        // The line under c (row 2): a goes between c and d.
        let h = hit(&rows(&lib), bottom(2), PITCH, 0, None);
        assert_eq!(h.mark, Mark::Line { gap: 3, depth: 0 });
        drop(&mut lib, a, bottom(2), 0);
        assert_eq!(titles(&lib, lib.roots()), ["b", "c", "a", "d"]);
    }

    #[test]
    fn moving_up_lands_at_the_line() {
        let (mut lib, [.., d]) = flat();
        // The line over b (row 1): d goes between a and b.
        drop(&mut lib, d, top(1), 0);
        assert_eq!(titles(&lib, lib.roots()), ["a", "d", "b", "c"]);
    }

    #[test]
    fn the_middle_of_a_row_nests() {
        let (mut lib, [a, b, ..]) = flat();
        let h = hit(&rows(&lib), mid(1), PITCH, 0, None);
        assert_eq!(h, Hit { at: DropAt::Into(b), mark: Mark::Row(1) });
        drop(&mut lib, a, mid(1), 0);
        assert_eq!(lib.children(b), [a]);
        assert_eq!(titles(&lib, lib.roots()), ["b", "c", "d"]);
    }

    #[test]
    fn under_a_leaf_asking_deeper_nests() {
        let (mut lib, [a, b, ..]) = flat();
        // Between b and c, the pointer moved a level right.
        drop(&mut lib, a, bottom(1), 1);
        assert_eq!(lib.children(b), [a]);
    }

    /// a (a1 a2) b.
    fn branch() -> (Library, [DocId; 4]) {
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        let a1 = lib.add_for_tests("a1", Some(a));
        let a2 = lib.add_for_tests("a2", Some(a));
        let b = lib.add_for_tests("b", None);
        (lib, [a, a1, a2, b])
    }

    #[test]
    fn between_a_parent_and_its_first_child_is_the_first_child() {
        let (mut lib, [a, a1, a2, b]) = branch();
        // Under row a (its children show below): before a1, whatever's asked.
        assert_eq!(hit(&rows(&lib), bottom(0), PITCH, 0, None).at, DropAt::Before(a1));
        drop(&mut lib, b, bottom(0), 0);
        assert_eq!(lib.children(a), [b, a1, a2]);
    }

    #[test]
    fn outdents_from_the_end_of_a_branch() {
        let (mut lib, [a, a1, a2, _]) = branch();
        // The gap after a2 (row 2), above b: depth 1 stays in a, 0 is after a.
        assert_eq!(hit(&rows(&lib), bottom(2), PITCH, 1, None).at, DropAt::After(a2));
        let h = hit(&rows(&lib), bottom(2), PITCH, 0, None);
        assert_eq!(h, Hit { at: DropAt::After(a), mark: Mark::Line { gap: 3, depth: 0 } });
        drop(&mut lib, a1, bottom(2), 0);
        assert_eq!(titles(&lib, lib.roots()), ["a", "a1", "b"]);
        assert_eq!(lib.children(a), [a2]);
    }

    #[test]
    fn drops_after_the_last_row_at_the_top_level() {
        let (mut lib, [_, a1, ..]) = branch();
        // Far below everything, the pointer moved left: the top level's end.
        let below = 20. * PITCH;
        let h = hit(&rows(&lib), below, PITCH, 0, None);
        assert_eq!(h.mark, Mark::Line { gap: 4, depth: 0 });
        drop(&mut lib, a1, below, 0);
        assert_eq!(titles(&lib, lib.roots()), ["a", "b", "a1"]);
        // An empty tree: the end.
        assert_eq!(hit(&[], 5., PITCH, 3, None).at, DropAt::End);
    }

    #[test]
    fn a_note_cant_go_into_itself_or_under_itself() {
        let (lib, [a, a1, ..]) = branch();
        assert_eq!(resolve(&lib, a, DropAt::Into(a)), Landing::Invalid);
        assert_eq!(resolve(&lib, a, DropAt::Into(a1)), Landing::Invalid);
        assert_eq!(resolve(&lib, a, DropAt::Before(a1)), Landing::Invalid);
        assert_eq!(resolve(&lib, a, DropAt::After(a1)), Landing::Invalid);
    }

    #[test]
    fn dropping_where_it_is_does_nothing() {
        let (lib, [a, b, c, _]) = flat();
        for at in [DropAt::Before(b), DropAt::After(b), DropAt::Before(c), DropAt::After(a)] {
            assert_eq!(resolve(&lib, b, at), Landing::Stay, "{at:?}");
        }
        let (lib, [a, _, a2, b]) = branch();
        assert_eq!(resolve(&lib, a2, DropAt::Into(a)), Landing::Stay, "already a's last child");
        assert_eq!(resolve(&lib, b, DropAt::End), Landing::Stay);
        assert_eq!(resolve(&lib, b, DropAt::After(a)), Landing::Stay);
    }

    // ---- one note's descendants (the subtree panel) ----

    /// `root`'s descendants, its children at depth 0.
    fn rooted_rows(lib: &Library, root: DocId) -> Vec<Row> {
        rows(lib).into_iter().skip_while(|r| r.0 != root).skip(1).take_while(|r| r.1 > 0).map(|(id, d, k)| (id, d - 1, k)).collect()
    }

    /// Drop `id` in `root`'s panel where `y` hits, and move it.
    fn drop_under(lib: &mut Library, root: DocId, id: DocId, y: f32, desired: usize) -> Landing {
        let h = hit(&rooted_rows(lib, root), y, PITCH, desired, Some(root));
        let l = resolve(lib, id, h.at);
        if let Landing::Move { parent, index } = l {
            assert!(lib.move_doc(id, parent, index));
        }
        l
    }

    /// x at the top level; r with a, b (b1), c under it.
    fn rooted() -> (Library, DocId, [DocId; 4]) {
        let mut lib = Library::new();
        lib.add_for_tests("x", None);
        let r = lib.add_for_tests("r", None);
        let a = lib.add_for_tests("a", Some(r));
        let b = lib.add_for_tests("b", Some(r));
        let b1 = lib.add_for_tests("b1", Some(b));
        let c = lib.add_for_tests("c", Some(r));
        (lib, r, [a, b, b1, c])
    }

    #[test]
    fn under_a_root_depth_0_is_the_roots_children() {
        let (mut lib, r, [a, b, b1, c]) = rooted();
        assert_eq!(rooted_rows(&lib, r), vec![(a, 0, false), (b, 0, true), (b1, 1, false), (c, 0, false)]);
        // Below everything, as far left as it goes: the root's last child,
        // not the top level.
        drop_under(&mut lib, r, a, 20. * PITCH, 0);
        assert_eq!(lib.parent(a), Some(r));
        assert_eq!(lib.children(r), [b, c, a]);
        assert_eq!(titles(&lib, lib.roots()), ["x", "r"]);
    }

    #[test]
    fn under_a_root_outdenting_stops_at_its_children() {
        let (mut lib, r, [_, b, b1, c]) = rooted();
        // The gap under b1 (row 2), asking for depth 0: after b, in r.
        let h = hit(&rooted_rows(&lib, r), bottom(2), PITCH, 0, Some(r));
        assert_eq!(h.at, DropAt::After(b));
        drop_under(&mut lib, r, b1, bottom(2), 0);
        assert_eq!(lib.parent(b1), Some(r));
        assert_eq!(lib.children(r).last(), Some(&c));
    }

    #[test]
    fn under_a_root_moves_land_at_the_line() {
        let (mut lib, r, [a, b, b1, c]) = rooted();
        // c up, over b (row 1): a c b.
        drop_under(&mut lib, r, c, top(1), 0);
        assert_eq!(lib.children(r), [a, c, b]);
        // a down, under c (rows now a c b b1): the gap under c, row 1.
        drop_under(&mut lib, r, a, bottom(1), 0);
        assert_eq!(lib.children(r), [c, a, b]);
        assert_eq!(lib.children(b), [b1]);
    }

    #[test]
    fn the_header_drops_at_the_end_of_the_roots_children() {
        let (mut lib, r, [a, b, b1, c]) = rooted();
        let l = resolve(&lib, b1, DropAt::Into(r));
        assert_eq!(l, Landing::Move { parent: Some(r), index: 3 });
        if let Landing::Move { parent, index } = l {
            lib.move_doc(b1, parent, index);
        }
        assert_eq!(lib.children(r), [a, b, c, b1]);
        // No rows at all: the header's drop.
        assert_eq!(hit(&[], 4., PITCH, 0, Some(r)).at, DropAt::Into(r));
        // The root's last child onto the header: where it is.
        assert_eq!(resolve(&lib, b1, DropAt::Into(r)), Landing::Stay);
    }
}
