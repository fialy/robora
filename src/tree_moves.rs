//! Moving through the note tree with keys (`tree-moves.md`): up to the
//! parent, into a child (the one last visited under it this session, else
//! the first), and to the next or previous note at this level. Each opens
//! in the current tab, as Back and Forward do, and joins their history.

use super::*;
use learning_skills_core::tree_nav;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Parent,
    Child,
    Next,
    Previous,
}

thread_local! {
    /// Each parent's child last shown, this session.
    static LAST_CHILD: RefCell<HashMap<DocId, DocId>> = RefCell::new(HashMap::new());
}

/// Note `id` was shown: it's its parent's last-visited child now.
pub(crate) fn seen(lib: &learning_skills_core::Library, id: DocId) {
    if let Some(p) = lib.parent(id) {
        LAST_CHILD.with(|m| m.borrow_mut().insert(p, id));
    }
}

/// Where `mv` goes from `id`, or the quiet notice when it goes nowhere.
pub(crate) fn target(lib: &learning_skills_core::Library, id: DocId, mv: Move) -> Result<DocId, &'static str> {
    match mv {
        Move::Parent => tree_nav::parent(lib, id).ok_or("Already at the top"),
        Move::Child => {
            let last = LAST_CHILD.with(|m| m.borrow().get(&id).copied());
            tree_nav::child(lib, id, last).ok_or("No notes under this one")
        }
        Move::Next => tree_nav::step(lib, id, true).ok_or("No other note"),
        Move::Previous => tree_nav::step(lib, id, false).ok_or("No other note"),
    }
}

impl Workspace {
    /// A tree move from the open note: opened here, or a quiet notice.
    pub(crate) fn tree_move(&mut self, mv: Move, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cur) = self.current else { return };
        match target(self.lib(cx), cur, mv) {
            Ok(to) => self.open(to, window, cx),
            Err(msg) => self.editor.update(cx, |ed, cx| ed.show_notice(msg.into(), cx)),
        }
    }
}

/// Vim's own tree keys in the note, for the Shortcuts page's "Note tree"
/// group (the ⌃⌘ arrows and ␣zk ␣zj come from the catalog and the leader
/// table).
pub(crate) fn shortcut_rows() -> Vec<crate::shortcuts::Row> {
    use crate::shortcuts::{Group, Row, mac_typed};
    let row = |name: &str, keys: &'static str| Row {
        group: Group::NoteTree,
        name: name.to_string(),
        keys: vec![mac_typed(keys)],
        typed: vec![keys.to_string()],
        also: "vim tree sibling",
    };
    vec![
        row("The next note at this level (Vim Normal)", "] n"),
        row("The previous note at this level (Vim Normal)", "[ n"),
        row("The last note under the same parent (Vim Normal)", "] shift-n"),
        row("The first note under the same parent (Vim Normal)", "[ shift-n"),
    ]
}
