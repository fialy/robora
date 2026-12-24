//! Undo for a move you make (note-menu-move-to.md, step 3; his "yes",
//! 2026-12-23). Every move of yours goes through `Workspace::move_doc_to`
//! (the ⋯ menu, the right-click, the row menu, the palette's "Move this
//! note to…", a drag in the tree), which says so on the editor's notice
//! line with an Undo. Undo puts the note back under its old parent at its
//! old index among its siblings (clamped), through the same structural
//! save, so the lock checks run again. It never brings back chats a move
//! cut, and it never moves a note someone else moved since.

use crate::app::Workspace;
use gpui::Context;
use learning_skills_core::tree_drop::DropAt;
use learning_skills_core::{DocId, Library};

/// The last move you made in this window, for its notice's Undo.
pub struct LastMove {
    id: DocId,
    /// Its title then, for the words if it's gone or was moved since.
    title: String,
    /// Where it was: its parent, and its index among its siblings.
    from: (Option<DocId>, usize),
    /// The old parent's title then, for the words if it's gone.
    from_title: String,
    /// The parent the move put it under: elsewhere now, another device
    /// (or the AI) moved it since.
    to: Option<DocId>,
    /// The move cut the chats (under a note locked from AI).
    cut: bool,
}

/// `id`'s parent and its index among its siblings.
pub fn place_of(lib: &Library, id: DocId) -> (Option<DocId>, usize) {
    let parent = lib.parent(id);
    let siblings = match parent {
        Some(p) => lib.children(p),
        None => lib.roots(),
    };
    (parent, siblings.iter().position(|&s| s == id).unwrap_or(0))
}

fn title(lib: &Library, id: DocId) -> String {
    learning_skills_core::links::shown_title(&lib.get(id).map(|d| d.title.text.clone()).unwrap_or_default())
}

/// Where to drop `id` so it lands at `index` among `parent`'s children
/// (without itself): before the one there now, else last.
fn drop_at(lib: &Library, id: DocId, (parent, index): (Option<DocId>, usize)) -> DropAt {
    let siblings: Vec<DocId> = match parent {
        Some(p) => lib.children(p),
        None => lib.roots(),
    }
    .iter()
    .copied()
    .filter(|&s| s != id)
    .collect();
    match (siblings.get(index), parent) {
        (Some(&s), _) => DropAt::Before(s),
        (None, Some(p)) => DropAt::Into(p),
        (None, None) => DropAt::End,
    }
}

impl Workspace {
    /// `move_doc_to` moved `id` from `from`: one notice, with Undo. A
    /// drop where it already was says nothing.
    pub(crate) fn said_moved(&mut self, id: DocId, from: (Option<DocId>, usize), cut: bool, opened: &[(DocId, crate::ai_lock::Opened)], cx: &mut Context<Self>) {
        let lib = self.lib(cx);
        let now = place_of(lib, id);
        if now == from {
            // No move to undo; what it opened is still said, on its own.
            if !opened.is_empty() {
                crate::ai_lock_ui::after_opened(self, opened, cx);
            }
            return;
        }
        let mut still = Vec::new();
        if !opened.is_empty() {
            crate::persistence::with_conn(|c| still = crate::ai_lock::still_opened_in(c, opened).unwrap_or_default());
        }
        let lib = self.lib(cx);
        let (name, from_title) = (title(lib, id), from.0.map(|p| title(lib, p)).unwrap_or_default());
        // What the AI may read now comes first: a cut, else the notes
        // opened to it, else where it went.
        let opened_words = if cut { None } else { crate::ai_lock_ui::opened_words(lib, &still) };
        let msg = match (now.0, cut, opened_words) {
            (Some(p), true, _) => format!("Moved \u{201C}{name}\u{201D} under \u{201C}{}\u{201D}, a note locked from AI; its chats were cut.", title(lib, p)),
            (_, false, Some(words)) => words,
            (Some(p), false, None) => format!("Moved \u{201C}{name}\u{201D} to \u{201C}{}\u{201D}.", title(lib, p)),
            (None, _, _) => format!("Moved \u{201C}{name}\u{201D} to the top level."),
        };
        self.last_move = Some(LastMove { id, title: name, from, from_title, to: now.0, cut });
        self.editor.update(cx, |ed, cx| ed.show_move_notice(msg, cx));
    }

    /// The notice's Undo: the last move put back, if nothing since makes
    /// that wrong; else nothing moves, and it says why.
    pub(crate) fn undo_move(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.last_move.take() else { return };
        let lib = self.lib(cx);
        let refused = if !lib.contains(m.id) {
            Some(format!("\u{201C}{}\u{201D} isn\u{2019}t there any more, so nothing was moved.", m.title))
        } else if lib.parent(m.id) != m.to {
            Some(format!("\u{201C}{}\u{201D} was moved on another device since, so it stays there.", m.title))
        } else if m.from.0.is_some_and(|p| !lib.contains(p)) {
            Some(format!("\u{201C}{}\u{201D} isn\u{2019}t there any more, so \u{201C}{}\u{201D} stays where it is.", m.from_title, m.title))
        } else {
            None
        };
        if let Some(msg) = refused {
            self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
            return;
        }
        let at = drop_at(lib, m.id, m.from);
        if !self.place_doc(m.id, at, crate::sidebar::Slot::Tree, cx) {
            // Refused, saying nothing itself: the old parent is inside
            // the note now (a note can't go inside itself).
            let msg = match m.from.0 {
                Some(_) => format!("\u{201C}{}\u{201D} can\u{2019}t go back under \u{201C}{}\u{201D}, so it stays where it is.", m.title, m.from_title),
                None => format!("\u{201C}{}\u{201D} can\u{2019}t go back to the top level, so it stays where it is.", m.title),
            };
            self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
            return;
        }
        // Put back under a locked note: cut as any move there cuts.
        let cut_now = self.cut_after_move(cx);
        let msg = if cut_now {
            m.from.0.map(|p| format!("Moved back under \u{201C}{}\u{201D}, a note locked from AI; its chats were cut.", title(self.lib(cx), p)))
        } else {
            m.cut.then(|| "Moved back. The chats stay cut.".to_string())
        };
        if let Some(msg) = msg {
            self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
        }
    }

    /// A move's save cut the chats: what a lock's cut does now (the open
    /// chat cut, what runs stopped), said by the move's own notice rather
    /// than the watch on `Shared`'s.
    pub(crate) fn cut_after_move(&mut self, cx: &mut Context<Self>) -> bool {
        use crate::ai_lock_ui::LockHost as _;
        let cut = crate::ai_lock::take_cut_by_move();
        if cut {
            self.chats_cut(cx);
        }
        cut
    }
}
