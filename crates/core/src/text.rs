//! `RichText` is a plain `String` plus a run-length list of styled runs.
//!
//! Invariants (checked by `check_invariants` in the tests, upheld by every
//! method here as long as callers don't poke `runs` directly):
//!
//! 1. Run lengths add up to `text.len()`.
//! 2. Every run ends on a UTF-8 char boundary.
//! 3. No run has length 0.
//! 4. No two neighbouring runs have equal `Marks`.
//!
//! `push` is the only place runs are created or merged; every other edit
//! (`append`, `slice`, `replace`, `insert_plain`, `split_off`, `delete`) is
//! built on it, so the invariants only have to be enforced in one spot.

use std::ops::Range;

use crate::block::Color;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichText {
    pub text: String,
    pub runs: Vec<Run>,
}

impl RichText {
    pub fn plain(s: impl Into<String>) -> Self {
        let text = s.into();
        let runs = if text.is_empty() {
            Vec::new()
        } else {
            vec![Run { len: text.len(), marks: Marks::default() }]
        };
        Self { text, runs }
    }

    /// Sum of `run.len` across every run. Must equal `text.len()`.
    pub fn runs_len(&self) -> usize {
        self.runs.iter().map(|r| r.len).sum()
    }

    /// Make the runs fit the text, for runs read from outside (a stored
    /// or synced row): cut them at the text's end, move each end back
    /// onto a character boundary, drop empty ones, and end with a plain
    /// run if they fall short. The text itself never changes. Runs that
    /// already fit stay exactly as they are. Returns whether any changed.
    pub fn normalize_runs(&mut self) -> bool {
        let total = self.text.len();
        let fit = self.runs.iter().try_fold(0usize, |at, r| {
            let end = at.checked_add(r.len)?;
            (r.len > 0 && end <= total && self.text.is_char_boundary(end)).then_some(end)
        });
        if fit == Some(total) {
            return false;
        }
        let mut out: Vec<Run> = Vec::with_capacity(self.runs.len() + 1);
        let mut at = 0usize;
        for r in self.runs.drain(..) {
            let mut end = at.saturating_add(r.len).min(total);
            while end > at && !self.text.is_char_boundary(end) {
                end -= 1;
            }
            if end > at {
                out.push(Run { len: end - at, marks: r.marks });
                at = end;
            }
        }
        if at < total {
            out.push(Run { len: total - at, marks: Marks::default() });
        }
        self.runs = out;
        true
    }

    /// Iterate `(byte_range, marks)` pairs covering the text exactly.
    pub fn spans(&self) -> impl Iterator<Item = (Range<usize>, &Marks)> {
        let mut at = 0usize;
        self.runs.iter().map(move |r| {
            let start = at;
            at += r.len;
            (start..at, &r.marks)
        })
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Append `s` with `marks` at the end. Empty `s` is a no-op; if the last
    /// run already has equal marks it grows, otherwise a new run is added.
    /// The only place runs get merged.
    pub fn push(&mut self, s: &str, marks: Marks) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        match self.runs.last_mut() {
            Some(last) if last.marks == marks => last.len += s.len(),
            _ => self.runs.push(Run { len: s.len(), marks }),
        }
    }

    /// Append every run of `other`, merging at the seam if marks match.
    pub fn append(&mut self, other: &RichText) {
        for (r, marks) in other.spans() {
            self.push(&other.text[r], marks.clone());
        }
    }

    /// The formatted text in `range`. The range is clamped to the text and
    /// moved back onto char boundaries, so a stale offset can't panic.
    pub fn slice(&self, range: Range<usize>) -> RichText {
        let range = self.clamp(range);
        let mut out = RichText::default();
        for (r, marks) in self.spans() {
            let s = r.start.max(range.start);
            let e = r.end.min(range.end);
            if s < e {
                out.push(&self.text[s..e], marks.clone());
            }
        }
        out
    }

    /// Replace `range` with `insert`, keeping the formatting on both sides.
    /// The one real edit operation; everything else is built on it.
    pub fn replace(&mut self, range: Range<usize>, insert: &RichText) {
        let range = self.clamp(range);
        let mut out = self.slice(0..range.start);
        out.append(insert);
        out.append(&self.slice(range.end..self.len()));
        *self = out;
    }

    /// Insert plain `s` at `at`, all carrying `marks`.
    pub fn insert_plain(&mut self, at: usize, s: &str, marks: Marks) {
        let mut ins = RichText::default();
        ins.push(s, marks);
        self.replace(at..at, &ins);
    }

    /// Remove `range`, keeping the formatting on both sides.
    pub fn delete(&mut self, range: Range<usize>) {
        self.replace(range, &RichText::default());
    }

    /// Split at `at`: `self` keeps `..at`, the returned tail is `at..`.
    pub fn split_off(&mut self, at: usize) -> RichText {
        let tail = self.slice(at..self.len());
        *self = self.slice(0..at);
        tail
    }

    /// Marks that text typed at `offset` should inherit.
    ///
    /// - Strictly inside a run: that run's marks (minus `inline`), so typing
    ///   in the middle of a link or code span stays part of it.
    /// - At the end of a run: the left run's marks with `link`, `code` and
    ///   `inline` cleared, so typing right after a link or code span doesn't
    ///   extend it. At offset 0 the first run plays "left run".
    pub fn marks_at(&self, offset: usize) -> Marks {
        let mut left: Option<&Marks> = None;
        for (r, marks) in self.spans() {
            if r.start < offset && offset < r.end {
                return Marks { inline: None, ..marks.clone() };
            }
            if offset <= r.start {
                // offset is at the boundary before this run (or at 0).
                return typing_marks(left.unwrap_or(marks));
            }
            left = Some(marks);
        }
        left.map(typing_marks).unwrap_or_default()
    }

    /// The marks of the run the character at `offset` is in, as they are
    /// (a link included); the last run's at the end.
    pub fn marks_at_run(&self, offset: usize) -> Marks {
        let mut last = None;
        for (r, marks) in self.spans() {
            if r.start <= offset && offset < r.end {
                return marks.clone();
            }
            last = Some(marks);
        }
        last.cloned().unwrap_or_default()
    }

    /// Apply `f` to the marks of the text in `range`, splitting runs at
    /// its ends. Rebuilt through `push`, so no empty runs and equal
    /// neighbours merge (bold applied next to bold joins it).
    pub fn update_marks(&mut self, range: Range<usize>, f: impl Fn(&mut Marks)) {
        let range = self.clamp(range);
        if range.is_empty() {
            return;
        }
        let mut out = RichText::default();
        for (r, marks) in self.spans() {
            let s = r.start.max(range.start).min(r.end);
            let e = r.end.min(range.end).max(s);
            out.push(&self.text[r.start..s], marks.clone());
            let mut m = marks.clone();
            f(&mut m);
            out.push(&self.text[s..e], m);
            out.push(&self.text[e..r.end], marks.clone());
        }
        *self = out;
    }

    /// Every character in `range` has marks satisfying `pred`. An empty
    /// range asks about what typing there would get.
    pub fn all_marks(&self, range: Range<usize>, pred: impl Fn(&Marks) -> bool) -> bool {
        let range = self.clamp(range);
        if range.is_empty() {
            return pred(&self.marks_at(range.start));
        }
        self.spans()
            .filter(|(r, _)| r.start < range.end && r.end > range.start)
            .all(|(_, m)| pred(m))
    }

    /// `range` clamped to the text and moved back onto char boundaries.
    fn clamp(&self, range: Range<usize>) -> Range<usize> {
        let e = self.text.floor_char_boundary(range.end);
        let s = self.text.floor_char_boundary(range.start).min(e);
        s..e
    }
}

/// Marks inherited by newly typed text at a run boundary: links, code and
/// inline objects don't extend past their end.
fn typing_marks(m: &Marks) -> Marks {
    Marks { link: None, code: false, inline: None, ..m.clone() }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// Byte length in `RichText::text`. Must align to UTF-8 char boundaries.
    pub len: usize,
    pub marks: Marks,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub color: Option<Color>,
    pub link: Option<String>,
    /// When set, this run is an embedded object. Its text is a placeholder
    /// character and `len` is that character's UTF-8 byte length, like any
    /// other run: 1 for an ASCII stand-in, 3 for U+FFFC. Neighbouring
    /// objects with equal `Inline` values merge like any other equal marks.
    pub inline: Option<Inline>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Equation(String),
    DocLink(DocId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocId(pub u64);

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Assert the four invariants from the module docs.
    pub(crate) fn check_invariants(t: &RichText) {
        assert_eq!(t.runs_len(), t.text.len(), "run lengths != text.len() in {t:?}");
        for (r, _) in t.spans() {
            assert!(r.start < r.end, "zero-length run in {t:?}");
            assert!(t.text.is_char_boundary(r.end), "run ends mid-char at {} in {t:?}", r.end);
        }
        for w in t.runs.windows(2) {
            assert_ne!(w[0].marks, w[1].marks, "unmerged neighbouring runs in {t:?}");
        }
    }

    fn bold() -> Marks {
        Marks { bold: true, ..Marks::default() }
    }

    fn link() -> Marks {
        Marks { link: Some("https://example.com".into()), ..Marks::default() }
    }

    /// "hi " + bold "there" + " you"
    fn sample() -> RichText {
        let mut t = RichText::default();
        t.push("hi ", Marks::default());
        t.push("there", bold());
        t.push(" you", Marks::default());
        check_invariants(&t);
        t
    }

    fn lens(t: &RichText) -> Vec<(usize, bool)> {
        t.runs.iter().map(|r| (r.len, r.marks.bold)).collect()
    }

    #[test]
    fn push_merges_equal_marks_and_skips_empty() {
        let mut t = RichText::default();
        t.push("a", bold());
        t.push("", Marks::default());
        t.push("b", bold());
        t.push("c", Marks::default());
        check_invariants(&t);
        assert_eq!(lens(&t), vec![(2, true), (1, false)]);
    }

    #[test]
    fn slice_cuts_runs() {
        let t = sample();
        let s = t.slice(1..5); // "i th"
        check_invariants(&s);
        assert_eq!(s.text, "i th");
        assert_eq!(lens(&s), vec![(2, false), (2, true)]);
    }

    #[test]
    fn slice_clamps_out_of_range() {
        let t = sample();
        let s = t.slice(9..100);
        check_invariants(&s);
        assert_eq!(s.text, "you");
        // Reversed on purpose (`8..3` is refused by clippy as empty).
        let e = t.slice(std::ops::Range { start: 8, end: 3 });
        check_invariants(&e);
        assert!(e.is_empty());
    }

    #[test]
    fn replace_keeps_both_sides() {
        let mut t = sample();
        let mut ins = RichText::default();
        ins.push("X", Marks::default());
        t.replace(4..7, &ins); // "hi t" + "X" + "e you"
        check_invariants(&t);
        assert_eq!(t.text, "hi tXe you");
        assert_eq!(lens(&t), vec![(3, false), (1, true), (1, false), (1, true), (4, false)]);
    }

    #[test]
    fn delete_merges_neighbours_that_meet() {
        let mut t = sample();
        t.delete(3..8); // remove all of "there"
        check_invariants(&t);
        assert_eq!(t.text, "hi  you");
        assert_eq!(lens(&t), vec![(7, false)]);
    }

    #[test]
    fn split_off_both_halves_keep_marks() {
        let mut t = sample();
        let tail = t.split_off(5); // "hi th" | "ere you"
        check_invariants(&t);
        check_invariants(&tail);
        assert_eq!(t.text, "hi th");
        assert_eq!(tail.text, "ere you");
        assert_eq!(lens(&t), vec![(3, false), (2, true)]);
        assert_eq!(lens(&tail), vec![(3, true), (4, false)]);
    }

    #[test]
    fn append_merges_at_seam() {
        let mut a = RichText::default();
        a.push("ab", bold());
        let mut b = RichText::default();
        b.push("cd", bold());
        b.push("e", Marks::default());
        a.append(&b);
        check_invariants(&a);
        assert_eq!(lens(&a), vec![(4, true), (1, false)]);
    }

    #[test]
    fn marks_at_inside_end_and_start() {
        let t = sample();
        assert!(t.marks_at(5).bold, "inside bold");
        assert!(t.marks_at(8).bold, "end of bold inherits left");
        assert!(!t.marks_at(3).bold, "start of bold inherits left (plain)");
        assert!(!t.marks_at(0).bold);
        assert!(!t.marks_at(12).bold);
        assert_eq!(RichText::default().marks_at(0), Marks::default());

        let mut b = RichText::default();
        b.push("x", bold());
        assert!(b.marks_at(0).bold, "offset 0 uses first run");
    }

    #[test]
    fn marks_at_does_not_extend_link_or_code_at_end() {
        let mut t = RichText::default();
        t.push("go ", Marks::default());
        t.push("here", Marks { bold: true, ..link() });
        t.push("x", Marks { code: true, ..Marks::default() });
        let at_end_of_link = t.marks_at(7);
        assert_eq!(at_end_of_link.link, None);
        assert!(at_end_of_link.bold, "other marks still extend");
        assert!(t.marks_at(5).link.is_some(), "inside a link stays in it");
        assert!(!t.marks_at(8).code, "end of code doesn't extend");
    }

    #[test]
    fn multibyte_text() {
        let mut t = RichText::default();
        t.push("你", Marks::default());
        t.push("好🙂", bold());
        t.push("é", Marks::default());
        check_invariants(&t);
        // A mid-char range is pulled back onto boundaries rather than panicking.
        let s = t.slice(1..5);
        check_invariants(&s);
        assert_eq!(s.text, "你");
        let tail = t.clone().split_off(3);
        check_invariants(&tail);
        assert_eq!(tail.text, "好🙂é");
        t.insert_plain(6, "!", t.marks_at(6));
        check_invariants(&t);
        assert_eq!(t.text, "你好!🙂é");
        assert_eq!(lens(&t), vec![(3, false), (8, true), (2, false)]);
    }

    #[test]
    fn inline_object_placeholder_len_is_its_byte_len() {
        let mut t = RichText::default();
        t.push("a", Marks::default());
        t.push("\u{FFFC}", Marks { inline: Some(Inline::Equation("x^2".into())), ..Marks::default() });
        t.push("b", Marks::default());
        check_invariants(&t);
        assert_eq!(t.runs[1].len, 3);
        // Typing right after the object doesn't turn the typed text into one.
        assert_eq!(t.marks_at(4).inline, None);
        t.delete(1..4);
        check_invariants(&t);
        assert_eq!(t.text, "ab");
    }
}

#[cfg(test)]
mod mark_tests {
    use super::tests::check_invariants;
    use super::*;

    fn bold() -> Marks {
        Marks { bold: true, ..Marks::default() }
    }

    #[test]
    fn update_marks_splits_runs_at_the_range() {
        let mut t = RichText::plain("hello world");
        t.update_marks(6..11, |m| m.bold = true);
        check_invariants(&t);
        assert_eq!(t.runs.len(), 2);
        assert_eq!(t.marks_at(8), bold());
        assert!(!t.all_marks(0..6, |m| m.bold));
        assert!(t.all_marks(6..11, |m| m.bold));
    }

    #[test]
    fn update_marks_merges_equal_neighbours() {
        let mut t = RichText::default();
        t.push("ab", bold());
        t.push("cd", Marks::default());
        t.update_marks(2..4, |m| m.bold = true);
        check_invariants(&t);
        assert_eq!(t.runs.len(), 1);
        // And back off the middle: three runs, none empty.
        t.update_marks(1..3, |m| m.bold = false);
        check_invariants(&t);
        assert_eq!(t.runs.len(), 3);
    }

    #[test]
    fn update_marks_on_multibyte_text_and_bad_ranges() {
        let mut t = RichText::plain("\u{4f60}\u{597d}\u{1f600}");
        // 4..5 is inside 好: clamped back onto boundaries (3..3: nothing).
        t.update_marks(4..5, |m| m.italic = true);
        check_invariants(&t);
        assert_eq!(t.runs.len(), 1);
        t.update_marks(3..99, |m| m.italic = true);
        check_invariants(&t);
        assert!(t.all_marks(3..10, |m| m.italic));
        assert!(!t.all_marks(0..10, |m| m.italic));
    }

    #[test]
    fn all_marks_on_an_empty_range_asks_about_typing_there() {
        let mut t = RichText::default();
        t.push("ab", bold());
        assert!(t.all_marks(1..1, |m| m.bold));
        assert!(t.all_marks(2..2, |m| m.bold)); // bold carries on after it
        let mut c = RichText::default();
        c.push("ab", Marks { code: true, ..Marks::default() });
        assert!(!c.all_marks(2..2, |m| m.code)); // code doesn't
    }
}
