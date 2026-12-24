//! Positions and selections. UTF-8-safe offset helpers.

use crate::BlockId;
use unicode_segmentation::UnicodeSegmentation;

/// A position in the document: which block and the byte offset into its
/// `text.text`. Offsets must land on a UTF-8 char boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    pub block: BlockId,
    pub offset: usize,
}

/// A selection. Collapsed when `anchor == caret`; otherwise it spans
/// text between them. `caret` is the moving end (where shift+arrow lands
/// on next); `anchor` is the fixed end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sel {
    pub anchor: Pos,
    pub caret: Pos,
}

impl Sel {
    pub fn caret(p: Pos) -> Self {
        Self { anchor: p, caret: p }
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.caret
    }
}

/// Step `o` back by one grapheme cluster (what reads as one character:
/// 👍🏽, 🇳🇱, an e with a combining accent). Floors at 0.
pub fn step_back(s: &str, o: usize) -> usize {
    let o = clamp_boundary(s, o);
    s[..o].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
}

/// Step `o` forward by one grapheme cluster. Ceilings at `s.len()`.
pub fn step_forward(s: &str, o: usize) -> usize {
    let o = clamp_boundary(s, o);
    s[o..].graphemes(true).next().map_or(s.len(), |g| o + g.len())
}

/// Punctuation a word move skips over, as macOS does: ASCII, general
/// punctuation (dashes, quotes, ellipsis), CJK and fullwidth punctuation.
fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c,
            '\u{00A1}'..='\u{00BF}'
            | '\u{2010}'..='\u{2027}'
            | '\u{2030}'..='\u{205E}'
            | '\u{3000}'..='\u{303F}'
            | '\u{FF01}'..='\u{FF0F}'
            | '\u{FF1A}'..='\u{FF20}'
            | '\u{FF3B}'..='\u{FF40}'
            | '\u{FF5B}'..='\u{FF65}')
}

/// A word segment a word move stops at: not just spaces or punctuation.
/// (Emoji count: ⌥→ steps over 👍🏽 as one word.)
fn is_word(seg: &str) -> bool {
    seg.chars().any(|c| !c.is_whitespace() && !is_punct(c))
}

/// ⌥←: the start of the word before `o` (Unicode word boundaries, so
/// "café" is one word and each of 你好世界 is one). 0 if there's none.
pub fn prev_word(s: &str, o: usize) -> usize {
    let o = clamp_boundary(s, o);
    let mut last = 0;
    for (i, w) in s.split_word_bound_indices() {
        if i >= o {
            break;
        }
        if is_word(w) {
            last = i;
        }
    }
    last
}

/// ⌥→: the end of the word after `o`; `s.len()` if there's none.
pub fn next_word(s: &str, o: usize) -> usize {
    let o = clamp_boundary(s, o);
    for (i, w) in s.split_word_bound_indices() {
        let end = i + w.len();
        if end > o && is_word(w) {
            return end;
        }
    }
    s.len()
}

/// Double-click: the word segment at `o` (the one starting at or
/// containing it; at the very end, the last one). On a space or
/// punctuation, that run or mark, so something sane is selected.
pub fn word_at(s: &str, o: usize) -> (usize, usize) {
    let o = clamp_boundary(s, o);
    let mut last = (0, 0);
    for (i, w) in s.split_word_bound_indices() {
        let end = i + w.len();
        if o < end {
            return (i, end);
        }
        last = (i, end);
    }
    last
}

/// Walk `o` back to the nearest valid UTF-8 boundary, clamping to `[0, s.len()]`.
pub fn clamp_boundary(s: &str, mut o: usize) -> usize {
    o = o.min(s.len());
    while o > 0 && !s.is_char_boundary(o) {
        o -= 1;
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_back_ascii() {
        assert_eq!(step_back("abc", 0), 0);
        assert_eq!(step_back("abc", 1), 0);
        assert_eq!(step_back("abc", 3), 2);
    }

    #[test]
    fn step_back_multibyte() {
        let s = "a\u{00e9}\u{65e5}b";
        assert_eq!(s.len(), 7);
        assert_eq!(step_back(s, 7), 6);
        assert_eq!(step_back(s, 6), 3);
        assert_eq!(step_back(s, 3), 1);
        assert_eq!(step_back(s, 1), 0);
    }

    #[test]
    fn step_forward_multibyte() {
        let s = "a\u{00e9}b";
        assert_eq!(step_forward(s, 0), 1);
        assert_eq!(step_forward(s, 1), 3);
        assert_eq!(step_forward(s, 3), 4);
        assert_eq!(step_forward(s, 4), 4);
    }

    #[test]
    fn clamp_boundary_lands_on_boundary() {
        let s = "a\u{00e9}b";
        assert_eq!(clamp_boundary(s, 2), 1);
        assert_eq!(clamp_boundary(s, 100), 4);
    }

    #[test]
    fn collapsed_vs_range() {
        let p = Pos { block: BlockId(1), offset: 0 };
        let q = Pos { block: BlockId(1), offset: 3 };
        assert!(Sel::caret(p).is_collapsed());
        assert!(!Sel { anchor: p, caret: q }.is_collapsed());
    }

    // ---- graphemes ----

    const THUMB: &str = "\u{1f44d}\u{1f3fd}"; // 👍🏽: 8 bytes
    const FLAG: &str = "\u{1f1f3}\u{1f1f1}"; // 🇳🇱: 8 bytes
    const E_ACUTE: &str = "e\u{301}"; // e + ◌́: 3 bytes

    #[test]
    fn steps_over_whole_grapheme_clusters() {
        let s = format!("a{THUMB}b");
        assert_eq!(step_forward(&s, 1), 9);
        assert_eq!(step_back(&s, 9), 1);
        assert_eq!(step_forward(FLAG, 0), 8);
        assert_eq!(step_back(FLAG, 8), 0);
        let s = format!("caf{E_ACUTE}!");
        assert_eq!(step_forward(&s, 3), 6);
        assert_eq!(step_back(&s, 6), 3);
    }

    #[test]
    fn grapheme_steps_clamp_at_both_ends_and_bad_offsets() {
        assert_eq!(step_back("", 0), 0);
        assert_eq!(step_forward("", 0), 0);
        assert_eq!(step_back("ab", 0), 0);
        assert_eq!(step_forward("ab", 2), 2);
        assert_eq!(step_forward("ab", 99), 2);
        assert_eq!(step_back("ab", 99), 1);
        // Inside 👍🏽's bytes: floored to its start first.
        assert_eq!(step_forward(THUMB, 2), 8);
    }

    // ---- words ----

    #[test]
    fn words_in_cafe_au_lait() {
        let s = "caf\u{e9} au lait"; // café = 0..5, au = 6..8, lait = 9..13
        assert_eq!(next_word(s, 0), 5);
        assert_eq!(next_word(s, 5), 8);
        assert_eq!(next_word(s, 8), 13);
        assert_eq!(next_word(s, 13), 13);
        assert_eq!(prev_word(s, 13), 9);
        assert_eq!(prev_word(s, 9), 6);
        assert_eq!(prev_word(s, 6), 0);
        assert_eq!(prev_word(s, 0), 0);
        assert_eq!(word_at(s, 2), (0, 5));
        assert_eq!(word_at(s, 5), (5, 6)); // the space
        assert_eq!(word_at(s, 13), (9, 13)); // at the end: the last word
    }

    #[test]
    fn decomposed_accent_stays_in_its_word() {
        let s = format!("caf{E_ACUTE} au"); // café = 0..6
        assert_eq!(next_word(&s, 0), 6);
        assert_eq!(word_at(&s, 4), (0, 6));
    }

    #[test]
    fn each_han_character_is_a_word() {
        let s = "\u{4f60}\u{597d}\u{4e16}\u{754c}"; // 你好世界, 3 bytes each
        assert_eq!(next_word(s, 0), 3);
        assert_eq!(next_word(s, 3), 6);
        assert_eq!(prev_word(s, 12), 9);
        assert_eq!(word_at(s, 4), (3, 6));
    }

    #[test]
    fn emoji_and_flags_are_one_word() {
        let s = format!("a {THUMB} b");
        assert_eq!(next_word(&s, 1), 10);
        assert_eq!(prev_word(&s, 11), 2);
        assert_eq!(word_at(&s, 2), (2, 10));
        assert_eq!(word_at(FLAG, 0), (0, 8));
    }

    #[test]
    fn word_moves_skip_punctuation() {
        let s = "hello, world."; // hello 0..5, world 7..12
        assert_eq!(next_word(s, 5), 12);
        assert_eq!(prev_word(s, 7), 0);
        assert_eq!(prev_word(s, 13), 7);
        assert_eq!(next_word(s, 12), 13); // nothing left: the end
        // Double-click on punctuation selects just it.
        assert_eq!(word_at(s, 5), (5, 6));
        // Only punctuation: to the ends.
        assert_eq!(next_word("...", 0), 3);
        assert_eq!(prev_word("...", 3), 0);
    }

    #[test]
    fn word_helpers_on_empty_and_out_of_range() {
        assert_eq!(word_at("", 0), (0, 0));
        assert_eq!(next_word("", 0), 0);
        assert_eq!(prev_word("", 0), 0);
        assert_eq!(word_at("ab", 99), (0, 2));
        assert_eq!(next_word("ab cd", 99), 5);
    }
}
