//! Text input through the platform's input method: plain typing, dead keys
//! (⌥E E → é), press-and-hold accents, CJK compositions, the emoji picker,
//! dictation and text replacements all arrive here, as
//! `EntityInputHandler` calls.
//!
//! The platform sees one block: the caret's (`head_text`), with the
//! selection inside it (`reported_range`). Its offsets are UTF-16 and may be
//! stale, so each is converted (`from16`) and clamped (`clamp_range`)
//! before use: a slice past the end panics inside the window procedure,
//! which can't unwind.

use super::{Editor, SlashState};
use gpui::*;
use learning_skills_core::{Pos, Sel};
use std::ops::Range;

/// UTF-8 offset `o` in `s` → UTF-16 (clamped to `s`, floored to a char).
pub(crate) fn to16(s: &str, o: usize) -> usize {
    s[..s.floor_char_boundary(o.min(s.len()))].encode_utf16().count()
}

/// UTF-16 offset `o16` in `s` → UTF-8: the char it falls in or after,
/// `s.len()` past the end.
pub(crate) fn from16(s: &str, o16: usize) -> usize {
    let mut n = 0;
    for (i, ch) in s.char_indices() {
        if n >= o16 {
            return i;
        }
        n += ch.len_utf16();
    }
    s.len()
}

/// `r` inside `s`, on char boundaries, start ≤ end.
pub(crate) fn clamp_range(s: &str, r: Range<usize>) -> Range<usize> {
    let e = s.floor_char_boundary(r.end.min(s.len()));
    s.floor_char_boundary(r.start.min(s.len())).min(e)..e
}

/// The composition, if it's still in the text: one the text changed under
/// (out of range or off char boundaries) reads as none.
pub(crate) fn live_marked(s: &str, marked: Option<Range<usize>>) -> Option<Range<usize>> {
    marked.filter(|r| clamp_range(s, r.clone()) == *r)
}

/// A UTF-16 range in `s` → a clamped UTF-8 one.
fn range8(s: &str, r16: &Range<usize>) -> Range<usize> {
    clamp_range(s, from16(s, r16.start)..from16(s, r16.end))
}

impl Editor {
    /// The caret block's text: all the platform sees.
    fn head_text(&self) -> Option<String> {
        let sel = self.core.sel?;
        self.block_text(sel.caret.block).map(|(_, t)| t.to_string())
    }

    /// The selection as the platform sees it, within the caret's block: a
    /// cross-block selection reads as a caret at its head. `bool`: the
    /// head is before the anchor.
    fn reported_range(&self, text: &str) -> (Range<usize>, bool) {
        let Some(sel) = self.core.sel else { return (0..0, false) };
        let h = sel.caret.offset.min(text.len());
        if sel.anchor.block == sel.caret.block {
            let a = sel.anchor.offset.min(text.len());
            (a.min(h)..a.max(h), h < a)
        } else {
            (h..h, false)
        }
    }

    /// The composition in the caret block, if live.
    fn live_marked_range(&self) -> Option<Range<usize>> {
        let (b, r) = self.marked.as_ref()?;
        let sel = self.core.sel?;
        if *b != sel.caret.block {
            return None;
        }
        let (_, t) = self.block_text(*b)?;
        live_marked(t, Some(r.clone()))
    }

    /// After text lands in the document: the slash menu's query follows
    /// it (a space right after the `/` closes it), and a `/` typed at a
    /// text block's start or after whitespace opens the menu.
    fn after_text(&mut self, text: &str) {
        if let Some(state) = self.slash.as_mut() {
            if state.query.is_empty() && text.starts_with(char::is_whitespace) {
                self.slash = None;
                self.slash_at = None;
            } else {
                state.query.push_str(text);
                state.cursor = 0;
            }
        } else if text == "/"
            && let Some(sel) = self.core.sel
            && self.slash_opens_at(sel.caret.block, sel.caret.offset)
        {
            self.slash_at = Some((sel.caret.block, sel.caret.offset - 1));
            self.slash = Some(SlashState {
                block_id: sel.caret.block,
                query: String::new(),
                cursor: 0,
                max_h: super::slash::MAX_H,
                at: None,
                scroll: Default::default(),
            });
        }
        self.wiki_after_text(text);
        self.target_x = None;
        self.at_row_end = None;
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let t = self.head_text()?;
        let r = range8(&t, &range);
        actual.replace(to16(&t, r.start)..to16(&t, r.end));
        Some(t[r].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let t = self.head_text()?;
        let (r, reversed) = self.reported_range(&t);
        Some(UTF16Selection { range: to16(&t, r.start)..to16(&t, r.end), reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let r = self.live_marked_range()?;
        let (_, t) = self.block_text(self.marked.as_ref()?.0)?;
        Some(to16(t, r.start)..to16(t, r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            cx.notify();
        }
    }

    /// Final text: typing, a composition's commit, an accent replacing the
    /// letter before it, a text replacement, dictation.
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text == " " && let Some(id) = self.selected_clip() {
            cx.emit(super::EditorEvent::Audio(super::render::AudioAction::Toggle(id)));
            return;
        }
        // Vim: `jk` in Insert is Esc (not in a composition).
        if self.marked.is_none() && self.vim.jk_escape(&mut self.core, text, cx.background_executor().now()) {
            self.at_row_end = None;
            self.target_x = None;
            self.reveal = Some(0);
            cx.notify();
            return;
        }
        let live = self.live_marked_range();
        let marked = self.marked.take();
        if let (Some(r), Some((b, _))) = (live, marked) {
            // A composition's commit: in place of what was composed, still
            // the composition's undo step.
            self.core.compose_in_block(b, r, text);
            self.core.after_typing();
        } else if let Some(t) = self.head_text() {
            let (rep, _) = self.reported_range(&t);
            let target = range.map(|r16| range8(&t, &r16));
            match target {
                // Somewhere else in the block (an accent replacing the
                // letter typed before it, a text replacement).
                Some(r) if r != rep => {
                    let head = self.core.sel.map(|s| s.caret.block);
                    if let Some(head) = head {
                        self.core.replace_in_block(head, r, text);
                        self.core.after_typing();
                    }
                }
                // At the selection: plain typing, as before (a range,
                // even across blocks, is deleted first; markdown shortcuts
                // run).
                _ => self.core.insert(text),
            }
        } else {
            self.core.insert(text);
        }
        self.after_text(text);
        if self.vim.on && self.vim.mode == learning_skills_core::editor::vim::Mode::Insert {
            self.vim.typed_text(text);
        }
        self.reveal = Some(0);
        cx.notify();
    }

    /// A composition in progress (dead key, pinyin, kana): shown in the
    /// text, underlined, until it's committed or cancelled.
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sel) = self.core.sel else { return };
        if sel.anchor.block != sel.caret.block {
            self.core.delete_selection();
        }
        let Some(head) = self.core.sel.map(|s| s.caret.block) else { return };
        let Some(t) = self.head_text() else { return };
        let live = self.live_marked_range();
        let continuing = live.is_some();
        let r = clamp_range(
            &t,
            match (live, range) {
                (Some(r), _) => r,
                (None, Some(r16)) => range8(&t, &r16),
                (None, None) => self.reported_range(&t).0,
            },
        );
        if continuing {
            self.core.compose_in_block(head, r.clone(), text);
        } else {
            self.core.replace_in_block(head, r.clone(), text);
        }
        // On a picture or divider the composition went into a new paragraph
        // after it: it's marked there.
        let head = self.core.sel.map(|s| s.caret.block).unwrap_or(head);
        self.marked = (!text.is_empty()).then(|| (head, r.start..r.start + text.len()));
        // The caret (or selection) the input method wants inside the
        // composition.
        if let Some(ns) = new_sel
            && let Some(t2) = self.head_text()
        {
            let base = to16(&t2, r.start);
            let a = from16(&t2, base + ns.start);
            let b = from16(&t2, base + ns.end);
            self.core.sel = Some(Sel {
                anchor: Pos { block: head, offset: a },
                caret: Pos { block: head, offset: b },
            });
        }
        self.target_x = None;
        cx.notify();
    }

    /// Where the input method's candidate window goes: under the range.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let head = self.core.sel?.caret.block;
        let t = self.head_text()?;
        let r = range8(&t, &range);
        let cache = self.text_cache.borrow();
        let l = cache.get(&head)?;
        let a = l.position_for(r.start);
        let b = l.position_for(r.end);
        Some(Bounds::from_corners(a, point(b.x.max(a.x), b.y + l.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let head = self.core.sel?.caret.block;
        let t = self.head_text()?;
        let cache = self.text_cache.borrow();
        let l = cache.get(&head)?;
        Some(to16(&t, l.index_for(p).min(t.len())))
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_range, from16, live_marked, to16};

    // "aé你😀": a (1 byte, 1 unit), é (2, 1), 你 (3, 1), 😀 (4, 2).
    const S: &str = "a\u{e9}\u{4f60}\u{1f600}";

    #[test]
    fn utf8_to_utf16() {
        assert_eq!(to16(S, 0), 0);
        assert_eq!(to16(S, 1), 1); // after a
        assert_eq!(to16(S, 3), 2); // after é
        assert_eq!(to16(S, 6), 3); // after 你
        assert_eq!(to16(S, 10), 5); // after 😀 (a surrogate pair)
        // Inside a char: floored to its start.
        assert_eq!(to16(S, 2), 1);
        assert_eq!(to16(S, 8), 3);
        // Past the end.
        assert_eq!(to16(S, 99), 5);
    }

    #[test]
    fn utf16_to_utf8() {
        assert_eq!(from16(S, 0), 0);
        assert_eq!(from16(S, 1), 1);
        assert_eq!(from16(S, 2), 3);
        assert_eq!(from16(S, 3), 6);
        // Between 😀's two halves: the char after it starts... it's the
        // last char, so the end.
        assert_eq!(from16(S, 4), 10);
        assert_eq!(from16(S, 5), 10);
        assert_eq!(from16(S, 99), 10);
        assert_eq!(from16("", 3), 0);
    }

    #[test]
    fn round_trip_on_char_boundaries() {
        for (i, _) in S.char_indices().chain([(S.len(), ' ')]) {
            assert_eq!(from16(S, to16(S, i)), i);
        }
    }

    #[test]
    fn clamp_range_stays_in_the_text_on_boundaries() {
        assert_eq!(clamp_range(S, 0..10), 0..10);
        assert_eq!(clamp_range(S, 2..8), 1..6); // é and 你 split: floored
        assert_eq!(clamp_range(S, 5..99), 3..10); // past the end
        assert_eq!(clamp_range(S, 50..99), 10..10);
        assert_eq!(clamp_range(S, std::ops::Range { start: 6, end: 3 }), 3..3); // reversed: empty at the end
        assert_eq!(clamp_range("", 1..4), 0..0);
    }

    #[test]
    fn live_marked_drops_a_stale_composition() {
        assert_eq!(live_marked(S, Some(3..6)), Some(3..6));
        assert_eq!(live_marked(S, Some(3..20)), None); // text shrank under it
        assert_eq!(live_marked(S, Some(4..6)), None); // off a boundary
        assert_eq!(live_marked(S, None), None);
    }
}
