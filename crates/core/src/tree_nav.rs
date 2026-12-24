//! Moving between notes by the tree, as the Neovim plugin's `]n` `[n` `]N`
//! `[N` do (`nvim/lua/lskills/init.lua`): in the tree's own order, folds
//! not counted. And up to the parent, or into a child (`tree-moves.md`).

use crate::DocId;
use crate::library::Library;

/// `]n` (`forward`) or `[n`: the next or previous note at `id`'s level or
/// higher in tree order: its next sibling, else its parent's, and so on;
/// past the end, round to the first top-level note (or, going back, the
/// last one). `None` only when the library is empty or `id` is the one note.
pub fn step(lib: &Library, id: DocId, forward: bool) -> Option<DocId> {
    let rows = rows(lib);
    let i = rows.iter().position(|&(d, _)| d == id)?;
    let depth = rows[i].1;
    let found = if forward {
        rows[i + 1..].iter().find(|r| r.1 <= depth)
    } else {
        rows[..i].iter().rev().find(|r| r.1 <= depth)
    };
    let to = match found {
        Some(r) => r.0,
        None if forward => *lib.roots().first()?,
        None => *lib.roots().last()?,
    };
    (to != id).then_some(to)
}

/// `]N` (`last`) or `[N`: the last or first note under `id`'s parent (the
/// top-level notes for a top-level one). `None` when that's `id` itself.
pub fn edge(lib: &Library, id: DocId, last: bool) -> Option<DocId> {
    let sibs = match lib.parent(id) {
        Some(p) => lib.children(p),
        None => lib.roots(),
    };
    let to = if last { *sibs.last()? } else { *sibs.first()? };
    (to != id).then_some(to)
}

/// Up one level: `id`'s parent. `None` at the top.
pub fn parent(lib: &Library, id: DocId) -> Option<DocId> {
    lib.parent(id)
}

/// Into a child of `id`: `last` (the child last visited under it) while
/// it's still one of its children, else the first. `None` with no
/// children.
pub fn child(lib: &Library, id: DocId, last: Option<DocId>) -> Option<DocId> {
    let kids = lib.children(id);
    match last {
        Some(l) if kids.contains(&l) => Some(l),
        _ => kids.first().copied(),
    }
}

/// Every note in tree order, with its depth.
fn rows(lib: &Library) -> Vec<(DocId, usize)> {
    fn push(lib: &Library, id: DocId, depth: usize, out: &mut Vec<(DocId, usize)>) {
        out.push((id, depth));
        for &c in lib.children(id) {
            push(lib, c, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for &r in lib.roots() {
        push(lib, r, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A (A1, A2 (A2a), A3), B, C (C1).
    fn lib() -> (Library, [DocId; 8]) {
        let mut lib = Library::new();
        let a = lib.create_note("A", None).unwrap();
        let a1 = lib.create_note("A1", Some(a)).unwrap();
        let a2 = lib.create_note("A2", Some(a)).unwrap();
        let a2a = lib.create_note("A2a", Some(a2)).unwrap();
        let a3 = lib.create_note("A3", Some(a)).unwrap();
        let b = lib.create_note("B", None).unwrap();
        let c = lib.create_note("C", None).unwrap();
        let c1 = lib.create_note("C1", Some(c)).unwrap();
        (lib, [a, a1, a2, a2a, a3, b, c, c1])
    }

    #[test]
    fn next_and_previous_stay_at_the_level_or_go_up() {
        let (lib, [a, a1, a2, a2a, a3, b, c, c1]) = lib();
        assert_eq!(step(&lib, a1, true), Some(a2));
        assert_eq!(step(&lib, a2, true), Some(a3), "past A2's child");
        assert_eq!(step(&lib, a3, true), Some(b), "the last child: up to the parent's next");
        assert_eq!(step(&lib, a2a, true), Some(a3), "an only child: its parent's next");
        assert_eq!(step(&lib, a3, false), Some(a2));
        assert_eq!(step(&lib, a1, false), Some(a), "the first child: back to the parent");
        assert_eq!(step(&lib, b, false), Some(a), "a top-level note skips the one before's children");
        assert_eq!(step(&lib, c1, true), Some(a), "past the end: round to the first");
        assert_eq!(step(&lib, a, false), Some(c), "before the start: the last top-level note");
    }

    #[test]
    fn first_and_last_are_under_the_same_parent() {
        let (lib, [a, a1, a2, a2a, a3, b, c, _]) = lib();
        assert_eq!(edge(&lib, a2, true), Some(a3));
        assert_eq!(edge(&lib, a2, false), Some(a1));
        assert_eq!(edge(&lib, a3, true), None, "already the last");
        assert_eq!(edge(&lib, a2a, false), None, "an only child");
        assert_eq!(edge(&lib, b, true), Some(c), "top level: the last top-level note");
        assert_eq!(edge(&lib, b, false), Some(a));
    }

    #[test]
    fn up_to_the_parent_and_none_at_the_top() {
        let (lib, [a, _, a2, a2a, _, b, _, _]) = lib();
        assert_eq!(parent(&lib, a2a), Some(a2));
        assert_eq!(parent(&lib, a2), Some(a));
        assert_eq!(parent(&lib, a), None, "already at the top");
        assert_eq!(parent(&lib, b), None);
    }

    #[test]
    fn into_the_last_visited_child_else_the_first() {
        let (lib, [a, a1, a2, a2a, a3, b, c, c1]) = lib();
        assert_eq!(child(&lib, a, None), Some(a1), "the first child");
        assert_eq!(child(&lib, a, Some(a3)), Some(a3), "the one last visited");
        assert_eq!(child(&lib, a, Some(a2a)), Some(a1), "not a child of this one: the first");
        assert_eq!(child(&lib, a, Some(c1)), Some(a1));
        assert_eq!(child(&lib, c, None), Some(c1));
        assert_eq!(child(&lib, b, None), None, "no children");
        assert_eq!(child(&lib, a2, Some(a2a)), Some(a2a));
    }

    #[test]
    fn one_note_goes_nowhere() {
        let mut lib = Library::new();
        let a = lib.create_note("A", None).unwrap();
        assert_eq!(step(&lib, a, true), None);
        assert_eq!(edge(&lib, a, true), None);
    }
}
