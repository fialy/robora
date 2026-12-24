//! `tidy`: blocks made the way Markdown writes them, where the difference
//! can't be seen, so they read back from Markdown as they are.
//!
//! - Spaces and tabs at the end of a line are dropped (Markdown drops
//!   them), and around a heading and a table cell (each is one trimmed
//!   line). Spaces starting a paragraph's line stay: they can be seen.
//! - Bold, italic, strike and a link don't cover whitespace at the edges
//!   of the stretch they mark: `**a **` can't be written (`**` doesn't
//!   close after a space), so `"a "`[bold] becomes `"a"`[bold] `" "`. Code
//!   keeps its marks and its spaces: they are part of the code.
//!
//! Run where notes are loaded; it changes nothing that's already tidy.

use crate::{Block, BlockKind, Marks, RichText};

/// Tidy `blocks` and their children; whether anything changed.
pub fn tidy(blocks: &mut [Block]) -> bool {
    tidy_with(blocks, tidy_text)
}

/// For measuring a library (the first look's pass rate, start-up.md):
/// how many texts there are, how many the first look passes, and how
/// many the whole pass would change. Changes nothing.
#[doc(hidden)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FirstLook {
    pub texts: usize,
    pub passed: usize,
    pub changed: usize,
}

#[doc(hidden)]
pub fn first_look_counts(blocks: &[Block]) -> FirstLook {
    let mut c = FirstLook::default();
    let mut one = |rt: &RichText, one_line: bool| {
        c.texts += 1;
        if already_tidy(rt, one_line) {
            c.passed += 1;
        } else if tidy_text_whole(&mut rt.clone(), one_line) {
            c.changed += 1;
        }
    };
    fn walk(blocks: &[Block], one: &mut dyn FnMut(&RichText, bool)) {
        for b in blocks {
            match &b.kind {
                BlockKind::Heading { .. } => one(&b.text, true),
                BlockKind::Text | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Quote => one(&b.text, false),
                BlockKind::Table(t) => t.rows.iter().flatten().for_each(|cell| one(&cell.text, true)),
                _ => {}
            }
            walk(&b.children, one);
        }
    }
    walk(blocks, &mut one);
    c
}

fn tidy_with(blocks: &mut [Block], text: fn(&mut RichText, bool) -> bool) -> bool {
    let mut changed = false;
    for b in blocks.iter_mut() {
        match &mut b.kind {
            BlockKind::Heading { .. } => changed |= text(&mut b.text, true),
            BlockKind::Text | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Quote => {
                changed |= text(&mut b.text, false);
            }
            BlockKind::Table(t) => {
                for cell in t.rows.iter_mut().flatten() {
                    changed |= text(&mut cell.text, true);
                }
            }
            _ => {}
        }
        changed |= tidy_with(&mut b.children, text);
    }
    changed
}

/// One text: `one_line` trims both ends (a heading, a table cell).
/// Most texts are tidy already: a first look sees that without the
/// character-by-character pass (1.3 s of a 10,000-note start).
fn tidy_text(rt: &mut RichText, one_line: bool) -> bool {
    if already_tidy(rt, one_line) {
        return false;
    }
    tidy_text_whole(rt, one_line)
}

/// Whether `tidy_text_whole` would leave `rt` as it is and say so. Only
/// ever "yes" when it would; a doubt is "no", and the whole pass decides.
/// Its rule, piece by piece:
/// - the runs fit the text (else `normalize_runs` changes them);
/// - no two neighbouring runs have the same marks (the pass joins them);
/// - no bold, italic, strike or link run starts or ends on whitespace
///   (the pass takes the mark off it; every marked stretch's ends are
///   run ends, and code or an embedded object only ever keeps a mark);
/// - no space or tab ends a line, nor (one line) starts one.
fn already_tidy(rt: &RichText, one_line: bool) -> bool {
    let t = rt.text.as_str();
    let mut at = 0usize;
    let mut before: Option<&Marks> = None;
    for r in &rt.runs {
        let Some(end) = at.checked_add(r.len).filter(|&e| r.len > 0 && e <= t.len() && t.is_char_boundary(e)) else { return false };
        if before == Some(&r.marks) {
            return false;
        }
        let m = &r.marks;
        if (m.bold || m.italic || m.strike || m.link.is_some()) && (t[at..end].starts_with(char::is_whitespace) || t[at..end].ends_with(char::is_whitespace)) {
            return false;
        }
        before = Some(m);
        at = end;
    }
    if at != t.len() {
        return false;
    }
    // Spaces, tabs and line ends are one byte each, never inside another
    // character's bytes.
    let b = t.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b' ' || c == b'\t' {
            if b.get(i + 1).is_none_or(|&n| n == b'\n') {
                return false;
            }
            if one_line && (i == 0 || b[i - 1] == b'\n') {
                return false;
            }
        }
    }
    true
}

/// `tidy_text` the whole way, every character looked at.
fn tidy_text_whole(rt: &mut RichText, one_line: bool) -> bool {
    // Runs read from outside may not fit the text (`normalize_runs`).
    let fixed = rt.normalize_runs();
    let mut chars: Vec<(char, Marks)> = Vec::with_capacity(rt.text.len());
    for (r, m) in rt.spans() {
        chars.extend(rt.text[r].chars().map(|c| (c, m.clone())));
    }
    let n = chars.len();
    let blank = |c: char| c == ' ' || c == '\t';
    // Spaces ending each line (not code: its spaces are its own), and
    // starting a one-line text.
    let mut drop = vec![false; n];
    let mut i = 0;
    while i < n {
        if chars[i].0 == '\n' {
            i += 1;
            continue;
        }
        let end = (i..n).find(|&j| chars[j].0 == '\n').unwrap_or(n);
        let mut j = end;
        while j > i && blank(chars[j - 1].0) && !chars[j - 1].1.code {
            j -= 1;
            drop[j] = true;
        }
        if one_line {
            let mut k = i;
            while k < j && blank(chars[k].0) && !chars[k].1.code {
                drop[k] = true;
                k += 1;
            }
        }
        i = end;
    }
    let mut kept: Vec<(char, Marks)> = chars.iter().zip(&drop).filter(|(_, d)| !**d).map(|(c, _)| c.clone()).collect();
    // Marks off the whitespace at the edges of each stretch they mark.
    type Get = fn(&Marks) -> Option<String>;
    type Clear = fn(&mut Marks);
    let kinds: [(Get, Clear); 4] = [
        (|m| m.bold.then(String::new), |m| m.bold = false),
        (|m| m.italic.then(String::new), |m| m.italic = false),
        (|m| m.strike.then(String::new), |m| m.strike = false),
        (|m| m.link.clone(), |m| m.link = None),
    ];
    let edge = |(c, m): &(char, Marks)| c.is_whitespace() && !m.code && m.inline.is_none();
    for (get, clear) in kinds {
        let mut s = 0;
        while s < kept.len() {
            let Some(v) = get(&kept[s].1) else {
                s += 1;
                continue;
            };
            let e = (s..kept.len()).find(|&j| get(&kept[j].1).as_ref() != Some(&v)).unwrap_or(kept.len());
            let mut a = s;
            while a < e && edge(&kept[a]) {
                clear(&mut kept[a].1);
                a += 1;
            }
            let mut z = e;
            while z > a && edge(&kept[z - 1]) {
                clear(&mut kept[z - 1].1);
                z -= 1;
            }
            s = e;
        }
    }
    let mut out = RichText::default();
    let mut buf = String::new();
    let mut cur: Option<Marks> = None;
    for (c, m) in kept {
        if cur.as_ref() != Some(&m) {
            if let Some(cm) = cur.take() {
                out.push(&buf, cm);
            }
            buf.clear();
            cur = Some(m);
        }
        buf.push(c);
    }
    if let Some(cm) = cur {
        out.push(&buf, cm);
    }
    if out == *rt {
        return fixed;
    }
    *rt = out;
    true
}

#[cfg(test)]
mod first_look_props {
    use super::{tidy, tidy_text_whole, tidy_with};
    use crate::{Block, BlockId, BlockKind, Marks, RichText, Run, Table, TableCell};
    use proptest::prelude::*;

    /// Characters that matter to `tidy`: blanks, line ends, other
    /// whitespace (a no-break space), letters of one to four bytes.
    fn text() -> impl Strategy<Value = String> {
        proptest::collection::vec(prop::sample::select(vec!['a', 'b', ' ', ' ', '\t', '\n', '\u{a0}', 'é', '✅', '𝄞']), 0..14).prop_map(|v| v.into_iter().collect())
    }

    fn marks() -> impl Strategy<Value = Marks> {
        (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>(), prop::sample::select(vec![None, Some("a".to_string()), Some("b".to_string())])).prop_map(|(bold, italic, strike, code, link)| Marks {
            bold,
            italic,
            strike,
            code,
            link,
            ..Marks::default()
        })
    }

    /// Runs that fit the text (cut at character boundaries; neighbours may
    /// have the same marks), or runs of any lengths at all.
    fn rich() -> impl Strategy<Value = RichText> {
        (text(), proptest::collection::vec((0usize..6, marks()), 0..6), any::<bool>()).prop_map(|(text, cuts, fit)| {
            let runs = if fit {
                let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).chain([text.len()]).collect();
                let mut runs: Vec<Run> = vec![];
                let mut at = 0;
                for (k, (n, m)) in cuts.iter().enumerate() {
                    let Some(&end) = ends.iter().filter(|&&e| e > at).nth(*n) else { break };
                    let end = if k + 1 == cuts.len() { text.len() } else { end };
                    runs.push(Run { len: end - at, marks: m.clone() });
                    at = end;
                    if at == text.len() {
                        break;
                    }
                }
                if at < text.len() {
                    runs.push(Run { len: text.len() - at, marks: Marks::default() });
                }
                runs
            } else {
                cuts.into_iter().map(|(len, marks)| Run { len, marks }).collect()
            };
            RichText { text, runs }
        })
    }

    fn block() -> impl Strategy<Value = Block> {
        let leaf = (0u8..7, rich(), proptest::collection::vec(rich(), 0..4)).prop_map(|(k, text, cells)| {
            let kind = match k {
                0 => BlockKind::Heading { level: 2 },
                1 => BlockKind::Text,
                2 => BlockKind::Bullet,
                3 => BlockKind::Todo { done: false },
                4 => BlockKind::Quote,
                5 => BlockKind::Table(Table { col_aligns: vec![], rows: vec![cells.into_iter().map(|text| TableCell { text, id: BlockId(1) }).collect()], header: true, widths: None }),
                _ => BlockKind::Code { lang: None },
            };
            let mut b = Block::new(BlockId(1), kind);
            b.text = text;
            b
        });
        leaf.prop_recursive(3, 24, 4, |inner| {
            (inner.clone(), proptest::collection::vec(inner, 0..4)).prop_map(|(mut b, kids)| {
                b.children = kids;
                b
            })
        })
    }

    proptest::proptest! {
        #![proptest_config(ProptestConfig::with_cases(4000))]
        /// The first look changes nothing: the same blocks, and the same
        /// answer to "did anything change", as tidying every character.
        #[test]
        fn the_first_look_skips_only_what_tidy_would_leave(blocks in proptest::collection::vec(block(), 0..4)) {
            let (mut quick, mut whole) = (blocks.clone(), blocks.clone());
            let (a, b) = (tidy(&mut quick), tidy_with(&mut whole, tidy_text_whole));
            prop_assert_eq!(&quick, &whole);
            prop_assert_eq!(a, b);
        }
    }

    /// The fixtures tidy is known by: each gives the same either way.
    #[test]
    fn the_known_cases_are_the_same_either_way() {
        let bold = Marks { bold: true, ..Marks::default() };
        let link = Marks { link: Some("x".into()), ..Marks::default() };
        let code = Marks { code: true, ..Marks::default() };
        let cases: Vec<(&str, Vec<Run>)> = vec![
            ("plain", vec![Run { len: 5, marks: Marks::default() }]),
            ("a ", vec![Run { len: 2, marks: bold.clone() }]),
            ("a b", vec![Run { len: 2, marks: bold.clone() }, Run { len: 1, marks: Marks::default() }]),
            (" a", vec![Run { len: 2, marks: link.clone() }]),
            ("x  \ny", vec![Run { len: 5, marks: Marks::default() }]),
            ("code  ", vec![Run { len: 6, marks: code }]),
            ("ab", vec![Run { len: 1, marks: bold.clone() }, Run { len: 1, marks: bold.clone() }]),
            ("", vec![]),
            ("", vec![Run { len: 0, marks: Marks::default() }]),
            ("   ", vec![Run { len: 3, marks: Marks::default() }]),
            ("done ✅ yes ", vec![Run { len: 158, marks: Marks::default() }]),
        ];
        for (t, runs) in cases {
            for kind in [BlockKind::Text, BlockKind::Heading { level: 1 }] {
                let mut b = Block::new(BlockId(1), kind);
                b.text = RichText { text: t.into(), runs: runs.clone() };
                let (mut quick, mut whole) = (vec![b.clone()], vec![b]);
                assert_eq!(tidy(&mut quick), tidy_with(&mut whole, tidy_text_whole), "{t:?}");
                assert_eq!(quick, whole, "{t:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tidy;
    use crate::{Block, BlockId, BlockKind, Marks, RichText, Run};

    #[test]
    fn tidy_on_runs_that_dont_fit_the_text_keeps_all_the_text() {
        let bold = Marks { bold: true, ..Marks::default() };
        for runs in [
            vec![Run { len: 158, marks: Marks::default() }],
            vec![Run { len: 2, marks: bold.clone() }],
            vec![Run { len: 6, marks: bold.clone() }, Run { len: usize::MAX, marks: Marks::default() }],
        ] {
            let mut b = Block::new(BlockId(1), BlockKind::Text);
            b.text = RichText { text: "done ✅ yes ".into(), runs };
            let mut blocks = vec![b];
            tidy(&mut blocks);
            let t = &blocks[0].text;
            assert_eq!(t.text, "done ✅ yes", "only the trailing space goes");
            assert_eq!(t.runs_len(), t.text.len());
        }
    }

    /// The counts for a library's pass rate: each text once, whether the
    /// first look passed it, and whether the whole pass would change it.
    #[test]
    fn first_look_counts_each_text_once_and_agrees_with_tidy() {
        let bold = Marks { bold: true, ..Marks::default() };
        let text = |t: &str, runs: Vec<Run>| {
            let mut b = Block::new(BlockId(1), BlockKind::Text);
            b.text = RichText { text: t.into(), runs };
            b
        };
        let plain = text("tidy", vec![Run { len: 4, marks: Marks::default() }]);
        // Bold, tidy, but more than one run: the first look may doubt it.
        let marked = text("a b", vec![Run { len: 1, marks: bold.clone() }, Run { len: 2, marks: Marks::default() }]);
        // A trailing space: the whole pass drops it.
        let mut untidy = text("x ", vec![Run { len: 2, marks: Marks::default() }]);
        untidy.children.push(plain.clone());
        let picture = Block::new(BlockId(2), BlockKind::Divider);
        let blocks = vec![plain, marked, untidy, picture];

        let c = super::first_look_counts(&blocks);
        assert_eq!(c.texts, 4, "texts counted: the three and the child");
        assert_eq!(c.changed, 1, "only the trailing space changes");
        assert!(c.passed >= 2 && c.passed <= 3, "the two plain ones pass: {c:?}");
        assert!(c.passed + c.changed <= c.texts);
        let mut copy = blocks.clone();
        assert_eq!(tidy(&mut copy), c.changed > 0);
    }
}
