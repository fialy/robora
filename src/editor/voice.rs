//! The editor's side of push-to-talk (`voice_commands`): dictated words
//! go in at the caret as typing does (one undo step), "undo" undoes, and
//! the caret's place is where the "Dictating…" pill shows. Tested in
//! `voice_commands_tests`, in a whole window.

use super::Editor;
use gpui::{Bounds, Context, Pixels, point, px, size};

impl Editor {
    /// Put `text` in at the caret, as typed, with a space before it when
    /// it would run into a word. False with no caret (nothing is put in).
    pub(crate) fn insert_dictated(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(sel) = self.core.sel.filter(|_| !self.read_only) else { return false };
        let before = self.block_text(sel.caret.block).and_then(|(_, t)| t.get(..sel.caret.offset)?.chars().last());
        let joins = text.starts_with(|c: char| c.is_whitespace() || ".,;:!?)".contains(c));
        let text = if before.is_some_and(|c| !c.is_whitespace()) && !joins { format!(" {text}") } else { text.to_string() };
        // One dictation, one undo step.
        self.core.reset_coalesce();
        self.core.insert(&text);
        self.core.reset_coalesce();
        self.reveal = Some(0);
        cx.notify();
        true
    }

    /// Undo, as ⌘Z does.
    pub(crate) fn undo_dictated(&mut self, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.core.undo();
        self.vim.insert_moved(&mut self.core);
        self.reveal = Some(0);
        cx.notify();
    }

    /// The notice shown, if one is (tests).
    #[cfg(test)]
    pub(crate) fn notice_text(&self) -> Option<String> {
        self.notice.clone()
    }

    /// Where the caret is drawn, in the window, if it is.
    pub(crate) fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        let caret = self.core.sel?.caret;
        let cache = self.text_cache.borrow();
        let l = cache.get(&caret.block)?;
        let at = l.position_for(caret.offset);
        Some(Bounds::new(point(at.x, at.y), size(px(1.), l.line_height)))
    }
}
