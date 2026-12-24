//! Markdown: `from_markdown` (on pulldown-cmark, see `read`) and
//! `to_markdown` (its inverse, see `write`), plus the pipe-table repair
//! for blocks saved before tables were parsed and `strip_markdown` for
//! labels.
//!
//! Variants that don't map to plain Markdown (Columns, Audio) are emitted
//! as HTML comments so round-tripping flags them rather than losing them
//! silently.

mod read;
mod tidy;
mod write;

pub use read::{InlineRead, audio_line, from_markdown, lone_image, read_inline};
pub use tidy::tidy;
pub use write::{leaves_blocks_out, to_markdown};
pub(crate) use write::plain_markdown;
#[doc(hidden)]
pub use tidy::{FirstLook, first_look_counts};

use crate::{Align, Block, BlockKind, Table, TableCell};

/// Fold GFM pipe tables that are hiding inside already-loaded blocks.
/// Runs on any `Vec<Block>` fresh out of a loader so docs saved before the
/// table parser existed self-heal on open — no DB migration needed.
///
/// Two scanning phases cover the two shapes we see in old data:
/// - **within-block**: one `Text` block whose body is many newline-joined
///   lines (how the pre-table `from_markdown` wrote them). Split the body,
///   detect a table, and emit up to three replacement blocks: prefix Text,
///   Table, suffix Text.
/// - **cross-block**: a run of single-line `Text` blocks (how the per-line
///   paste path writes them) that together form a table. Collapse the
///   matched range into one Table block.
pub fn fold_pipe_tables(blocks: &mut Vec<Block>) {
    use crate::{BlockId, RichText};

    // Phase 1: within-block. Walk forward; when a Text block's body is
    // multi-line and contains a table, splice in prefix/table/suffix.
    let mut i = 0usize;
    while i < blocks.len() {
        if !matches!(blocks[i].kind, BlockKind::Text) {
            i += 1;
            continue;
        }
        let text = blocks[i].text.text.clone();
        if !text.contains('\n') {
            i += 1;
            continue;
        }
        let lines: Vec<&str> = text.split('\n').collect();
        let matched = (0..lines.len().saturating_sub(1))
            .find_map(|start| pipe_table(&lines[start..]).map(|(t, n)| (start, n, t)));
        let Some((start, consumed, tbl)) = matched else {
            i += 1;
            continue;
        };
        let end = start + consumed;
        let has_prefix = start > 0;
        let has_suffix = end < lines.len() && lines[end..].iter().any(|l| !l.is_empty());
        let old_id = blocks[i].id;
        let depth = blocks[i].depth;
        // Synthesize derived ids for the extra blocks we introduce. The
        // golden-ratio offset keeps them unlikely to collide with any id
        // the engine later allocates via `fresh_id` (which just increments).
        let synth = |k: u64| BlockId(old_id.0.wrapping_add(k.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        let mut replacement: Vec<Block> = Vec::with_capacity(3);
        if has_prefix {
            let mut b = Block::new(old_id, BlockKind::Text);
            b.text = RichText::plain(lines[..start].join("\n"));
            b.depth = depth;
            replacement.push(b);
        }
        let table_id = if has_prefix { synth(1) } else { old_id };
        let mut tb = Block::new(table_id, BlockKind::Table(tbl));
        tb.depth = depth;
        replacement.push(tb);
        if has_suffix {
            let mut b = Block::new(synth(2), BlockKind::Text);
            b.text = RichText::plain(lines[end..].join("\n"));
            b.depth = depth;
            replacement.push(b);
        }
        blocks.splice(i..=i, replacement);
        // Advance past prefix (if any) + the table. Leave any suffix for
        // the next iteration so it can be further split (nested tables).
        i += if has_prefix { 2 } else { 1 };
    }

    // Phase 2: cross-block. A run of consecutive single-line Text blocks
    // may still form a table (that's how `paste()` per-line writes it).
    let mut i = 0usize;
    while i < blocks.len() {
        if !matches!(blocks[i].kind, BlockKind::Text) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < blocks.len() && matches!(blocks[end].kind, BlockKind::Text) {
            end += 1;
        }
        let run: Vec<&str> = blocks[i..end]
            .iter()
            .map(|b| b.text.text.as_str())
            .collect();
        let matched = (0..run.len().saturating_sub(1))
            .find_map(|start| pipe_table(&run[start..]).map(|(t, n)| (start, n, t)));
        if let Some((rel_start, consumed, tbl)) = matched {
            let abs_start = i + rel_start;
            let abs_end = abs_start + consumed;
            let id = blocks[abs_start].id;
            let tb = Block::new(id, BlockKind::Table(tbl));
            blocks.splice(abs_start..abs_end, std::iter::once(tb));
            i = abs_start + 1;
        } else {
            i = end;
        }
    }
}

/// Try to parse a GFM pipe table starting at `lines[0]`. On success returns
/// the `Table` and the number of lines consumed. The first line is the
/// header, the second line is the `:---:` separator (which encodes column
/// alignment), and subsequent lines are body rows — parsing stops at the
/// first non-table line. `|` inside a cell can be escaped as `\|`.
fn pipe_table(lines: &[&str]) -> Option<(Table, usize)> {
    let head = *lines.first()?;
    let sep = *lines.get(1)?;
    if !head.contains('|') || !sep.contains('|') {
        return None;
    }
    let header = split_cells(head);
    let seps = split_cells(sep);
    if header.is_empty() || header.len() != seps.len() {
        return None;
    }
    // Every separator cell must be of the form `:---:` / `:---` / `---:` /
    // `---` (at least one dash, optional `:` on either side). Reject
    // anything else so we don't eat regular pipe-containing paragraphs.
    let is_sep = |c: &str| {
        let t = c.trim().trim_matches(':');
        !t.is_empty() && t.chars().all(|ch| ch == '-')
    };
    if !seps.iter().all(|c| is_sep(c)) {
        return None;
    }
    let col_aligns: Vec<Align> = seps
        .iter()
        .map(|c| {
            let t = c.trim();
            let lead = t.starts_with(':');
            let trail = t.ends_with(':');
            match (lead, trail) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            }
        })
        .collect();

    let cols = col_aligns.len();
    let mk_row = |raw: &str| -> Vec<TableCell> {
        let mut cells: Vec<TableCell> = split_cells(raw)
            .into_iter()
            .map(|t| TableCell::plain(t.trim().to_string()))
            .collect();
        cells.resize_with(cols, TableCell::default);
        cells.truncate(cols);
        cells
    };
    let mut rows: Vec<Vec<TableCell>> = vec![mk_row(head)];
    let mut consumed = 2; // header + separator
    while let Some(&l) = lines.get(consumed) {
        if l.trim().is_empty() || !l.contains('|') {
            break;
        }
        rows.push(mk_row(l));
        consumed += 1;
    }
    Some((Table { col_aligns, rows, ..Table::default() }, consumed))
}

/// Split one pipe-table row into its cells, honoring `\|` escapes. Strips
/// the optional leading/trailing `|` that GFM allows.
fn split_cells(line: &str) -> Vec<String> {
    let mut inner = line.trim();
    if let Some(rest) = inner.strip_prefix('|') {
        inner = rest;
    }
    if let Some(rest) = inner.strip_suffix('|') {
        inner = rest;
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if next == '|' || next == '\\' {
                    cur.push(chars.next().unwrap());
                    continue;
                }
            }
            cur.push(c);
        } else if c == '|' {
            out.push(cur.trim().to_string());
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// Strip plain-markdown decoration from a short string — meant for the
/// sidebar, subtree, breadcrumbs, and anywhere else a title is shown to
/// the user as a label rather than as editable content.
///
/// Handles:
/// - Leading `#` / `##` / … up to six (optional trailing space)
/// - `**bold**`, `__bold__`, `*italic*`, `_italic_`, `~~strike~~`, `` `code` ``
/// - `[text](url)` → `text`, `[[slug]]` → `slug`
/// - Leading bullet / quote / todo markers (`- `, `* `, `> `, `[] `, `[x] `)
///
/// Does NOT try to parse nested structures — this is purely cosmetic
/// cleanup for single-line display.
pub fn strip_markdown(input: &str) -> String {
    let mut s = input.trim_start().to_string();
    // Strip leading heading hashes (# … ######) + optional space.
    while s.starts_with('#') {
        s.remove(0);
    }
    if s.starts_with(' ') {
        s = s.trim_start().to_string();
    }
    // Strip leading list / quote / todo markers.
    for prefix in ["- ", "* ", "> ", "[ ] ", "[x] ", "[] "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    // Replace `[[slug]]` → `slug`.
    s = strip_wrapped(&s, "[[", "]]");
    // Replace `[text](url)` → `text`.
    s = strip_markdown_link(&s);
    // Replace paired delimiters. Order matters: longer first (`**` / `__`
    // / `~~` before `*` / `_`) so a bold pattern doesn't look like italic
    // italic with an extra char on each side.
    for delim in ["**", "__", "~~", "*", "_", "`"] {
        s = strip_paired(&s, delim);
    }
    s
}

/// Remove `[text](url)` patterns, keeping just the visible `text`.
fn strip_markdown_link(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'['
            && !(i + 1 < bytes.len() && bytes[i + 1] == b'[')
        {
            let text_start = i + 1;
            let mut j = text_start;
            while j < bytes.len() && bytes[j] != b']' {
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b']' && bytes[j + 1] == b'(' {
                let mut k = j + 2;
                while k < bytes.len() && bytes[k] != b')' {
                    k += 1;
                }
                if k < bytes.len() {
                    if let Ok(label) = std::str::from_utf8(&bytes[text_start..j]) {
                        out.push_str(label);
                    }
                    i = k + 1;
                    continue;
                }
            }
        }
        // A whole char: `i` is always on a char boundary (it only stops
        // past ASCII bytes), and a byte `as char` would turn `–` into `â`
        // plus two control chars.
        let c = s[i..].chars().next().expect("char boundary");
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Replace wrapped `<open>X<close>` runs with just `X`. Repeats so
/// `[[a]][[b]]` both get stripped.
fn strip_wrapped(s: &str, open: &str, close: &str) -> String {
    let mut out = s.to_string();
    loop {
        let Some(a) = out.find(open) else { break };
        let Some(b) = out[a + open.len()..].find(close) else { break };
        let inner = out[a + open.len()..a + open.len() + b].to_string();
        out.replace_range(a..a + open.len() + b + close.len(), &inner);
    }
    out
}

/// Replace paired delimiter runs (`**X**`, `_X_`, `` `X` ``) with `X`.
fn strip_paired(s: &str, delim: &str) -> String {
    let mut out = s.to_string();
    loop {
        let Some(a) = out.find(delim) else { break };
        let after = a + delim.len();
        let Some(b) = out[after..].find(delim) else { break };
        if b == 0 {
            // Empty pair — just drop both delimiters so we don't loop forever.
            out.replace_range(a..after + delim.len(), "");
            continue;
        }
        let inner = out[after..after + b].to_string();
        out.replace_range(a..after + b + delim.len(), &inner);
    }
    out
}

#[cfg(test)]
mod tests {
    /// What `to_markdown` writes of nested blocks: a quote's own blocks,
    /// and nothing else.
    #[test]
    fn leaves_blocks_out_says_what_the_writer_drops() {
        use crate::{Block, BlockId, BlockKind, RichText};
        let words = |n: u64, w: &str| Block { text: RichText::plain(w), ..Block::new(BlockId(n), BlockKind::Text) };
        let with = |kind: BlockKind, under: Vec<Block>| Block { children: under, ..Block::new(BlockId(1), kind) };
        let none: Vec<Block> = Vec::new();
        assert!(!leaves_blocks_out(&from_markdown("one\n\n- two\n  - three\n\n> quoted")), "lists nest by depth");
        assert!(!leaves_blocks_out(&[with(BlockKind::Quote, vec![words(2, "in the quote")])]));
        assert!(!leaves_blocks_out(&[with(BlockKind::Audio { src: "a.m4a".into(), duration_s: 1.0 }, none.clone())]));
        for kind in [BlockKind::Callout, BlockKind::Text, BlockKind::Bullet, BlockKind::Image { src: "p.png".into(), alt: None, width: None }] {
            let b = with(kind.clone(), vec![words(2, "under it")]);
            assert!(leaves_blocks_out(&[b.clone()]), "{kind:?}");
            let md = to_markdown(&crate::Document { blocks: vec![b], ..Default::default() });
            assert!(!md.contains("under it"), "{kind:?}: the writer does drop it: {md}");
        }
        assert!(leaves_blocks_out(&[with(BlockKind::Columns, none)]), "columns aren't written at all");
        let deep = with(BlockKind::Quote, vec![with(BlockKind::Text, vec![words(3, "two down")])]);
        assert!(leaves_blocks_out(&[deep]), "only one level under a quote");
    }

    use super::*;
    use crate::*;

    /// A lone `[[` earlier on the line doesn't swallow a later `[[note]]`:
    /// that one is still a link, and the lone one stays as written.
    #[test]
    fn a_lone_double_bracket_leaves_a_later_link_a_link() {
        let blocks = from_markdown("Type [[ and a few letters. This links back to [[abc-123]].");
        let t = &blocks[0].text;
        assert_eq!(t.text, "Type [[ and a few letters. This links back to abc-123.");
        let at = t.text.find("abc-123").unwrap();
        let link = t.spans().find(|(r, _)| r.start == at).and_then(|(_, m)| m.link.clone());
        assert!(link.as_deref().and_then(crate::links::NoteLink::from_url).is_some_and(|l| l.note == "abc-123"), "{link:?}");
        assert!(t.spans().filter(|(r, _)| r.start < at).all(|(_, m)| m.link.is_none()), "the lone [[ is plain text");
    }

    /// The check for a web address cut the name at byte 7, which may be
    /// inside a letter: a picture (or a link on a line of its own) with
    /// such a name stopped the app.
    #[test]
    fn a_picture_whose_name_has_accents_is_read() {
        for src in ["\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}.png", "abc\u{65e5}\u{672c}\u{8a9e}.png", "https:/\u{e9}\u{e9}\u{e9}.png"] {
            let b = from_markdown(&format!("![A]({src})"));
            assert!(matches!(&b[0].kind, BlockKind::Image { src: s, .. } if s == src), "{src}: {:?}", b[0].kind);
        }
    }

    /// A picture's alt text with brackets and a backslash comes back as
    /// it was (they're escaped in `![…]`).
    #[test]
    fn a_pictures_alt_with_brackets_and_a_backslash_round_trips() {
        let alt = r"a [b] c\d";
        let pic = Block::new(BlockId(7), BlockKind::Image { src: "cat.png".into(), alt: Some(alt.into()), width: None });
        let doc = Document { blocks: vec![pic], ..Document::default() };
        let md = to_markdown(&doc);
        let back = from_markdown(&md);
        let kind = back.iter().map(|b| &b.kind).find(|k| matches!(k, BlockKind::Image { .. }));
        assert_eq!(kind, Some(&BlockKind::Image { src: "cat.png".into(), alt: Some(alt.into()), width: None }), "{md}");
        // An old file's lone backslash, not before a bracket, stays.
        let old = from_markdown(r"![C:\photos](cat.png)");
        assert_eq!(old[0].kind, BlockKind::Image { src: "cat.png".into(), alt: Some(r"C:\photos".into()), width: None });
    }

    fn recording(src: &str, duration_s: f32) -> Block {
        Block::new(BlockId(7), BlockKind::Audio { src: src.into(), duration_s })
    }

    /// A recording is read back as the block it was: an AI that writes a
    /// note again, or an edit in Neovim, turned it into a line of text.
    #[test]
    fn a_recording_comes_back_as_it_was() {
        for (src, d) in [
            ("/Users/me/audio/6f1c.m4a", 3.),
            ("/Users/me/audio/6f1c.m4a", 83.459_78),
            ("/a (b)/caf\u{e9} --> x (2.0s) \\n.m4a", 0.00001),
            ("/two\nlines>.m4a", 12.5),
            // While it's being recorded.
            ("", 0.),
        ] {
            let mut under = recording(src, d);
            under.depth = 1;
            let mut anchored = recording(src, d);
            anchored.anchor = Some("3b7714".into());
            let text = |t: &str| Block { text: RichText::plain(t), ..Block::new(BlockId(1), BlockKind::Text) };
            let item = Block { text: RichText::plain("item"), ..Block::new(BlockId(1), BlockKind::Bullet) };
            let doc = Document { blocks: vec![text("before"), recording(src, d), anchored, text("after"), item, under], ..Document::default() };
            let md = to_markdown(&doc);
            let back = from_markdown(&md);
            let show = |bs: &[Block]| bs.iter().map(|b| (b.kind.clone(), b.depth, b.text.clone(), b.anchor.clone())).collect::<Vec<_>>();
            assert_eq!(show(&back), show(&doc.blocks), "{md}");
        }
        // As it was written before.
        assert_eq!(from_markdown("<!-- audio: /x/a.m4a (3.0s) -->")[0].kind, recording("/x/a.m4a", 3.).kind);
    }

    /// Its name is in the line, whatever is in it. Old lines have none.
    #[test]
    fn a_recordings_name_comes_back() {
        for name in ["Lecture 3", "a --> b", "take (3.0s)", "(2.0s): x", r"C:\new (a) [b] <c>", "\u{201C}caf\u{e9}\u{201D} \"x\" ^abc", "[[note]] *b* `c`", "(", "s)"] {
            for src in ["/Users/me/audio/6f1c.m4a", "/x (2.0s): y (1.0s) --> z.m4a", ""] {
                let clip = Block { text: RichText::plain(name), ..recording(src, 3.5) };
                assert_eq!(clip.clip_name(), Some(name));
                let anchored = Block { anchor: Some("3b7714".into()), ..clip.clone() };
                let doc = Document { blocks: vec![clip, anchored], ..Document::default() };
                let md = to_markdown(&doc);
                assert_eq!(md.matches("<!--").count(), 2 + 2 * name.matches("<!--").count(), "in its line: {md}");
                let back = from_markdown(&md);
                let show = |bs: &[Block]| bs.iter().map(|b| (b.kind.clone(), b.text.clone(), b.anchor.clone())).collect::<Vec<_>>();
                assert_eq!(show(&back), show(&doc.blocks), "{md}");
            }
        }
        // One the AI or Neovim wrote: the limits hold.
        let long = from_markdown(&format!("<!-- audio: /x/a.m4a (3.0s):  two\\nlines {} -->", "x".repeat(300)));
        assert!(long[0].text.text.starts_with("two lines x") && long[0].text.text.chars().count() == 100, "{long:?}");
        for md in ["<!-- audio: /x/a.m4a (3.0s) name -->", "<!-- audio: /x/a.m4a (3.0s): a (b) -->", "<!-- audio: /x/a.m4a (3.0s): a > b -->"] {
            assert_eq!(from_markdown(md)[0].kind, BlockKind::Text, "{md}");
        }
    }

    /// Words that got into one by an old bug, more than a name: under it.
    #[test]
    fn hidden_words_are_no_name() {
        let mut bold = RichText::plain("my notes");
        bold.update_marks(0..2, |m| m.bold = true);
        for t in [RichText::plain("one\ntwo"), RichText::plain("x".repeat(101)), bold] {
            let b = Block { text: t.clone(), ..recording("/x/a.m4a", 3.) };
            assert!(b.clip_name().is_none() && b.hidden_words());
            let back = from_markdown(&to_markdown(&Document { blocks: vec![b], ..Document::default() }));
            assert_eq!((back[0].text.len(), &back[1].text), (0, &t));
        }
    }

    /// Only a line exactly in that form is a recording; and text that
    /// says one stays text, written and read again.
    #[test]
    fn what_only_looks_like_a_recording_stays_text() {
        for md in [
            "<!-- audio: /x/a.m4a (3.0s) --> and more",
            "See <!-- audio: /x/a.m4a (3.0s) -->",
            "<!-- audio: /x/a.m4a -->",
            "<!-- audio: /x/a.m4a (s) -->",
            "<!-- audio: /x/a.m4a (-3.0s) -->",
            "<!-- audio: /x/a.m4a (1e9s) -->",
            "<!-- audio: /x/a.m4a (NaNs) -->",
            "<!-- audio: /x/a.m4a (infs) -->",
            "<!-- audio: /x/\\a.m4a (3.0s) -->",
            "<!-- Audio: /x/a.m4a (3.0s) -->",
            "<!-- audio: /x/a.m4a (3.0s) -->\nanother line",
        ] {
            let b = from_markdown(md);
            assert!(b.iter().all(|b| !matches!(b.kind, BlockKind::Audio { .. })) || md.contains('\n'), "{md}: {b:?}");
        }
        for t in ["<!-- audio: /x/a*b*_c_.m4a (3.0s) -->", "one\n<!-- audio: /x/a.m4a (3.0s) -->\ntwo"] {
            for kind in [BlockKind::Text, BlockKind::Quote, BlockKind::Bullet] {
                let doc = Document { blocks: vec![Block { text: RichText::plain(t), ..Block::new(BlockId(1), kind.clone()) }], ..Document::default() };
                let md = to_markdown(&doc);
                let back = from_markdown(&md);
                assert_eq!(back.iter().map(|b| (&b.kind, b.text.text.as_str())).collect::<Vec<_>>(), [(&kind, t)], "{md}");
            }
        }
    }

    /// Link text with brackets and a backslash also comes back as it was.
    #[test]
    fn link_text_with_brackets_and_a_backslash_round_trips() {
        let md = r"See \[a\] [x \[b\] c\\d](https://example.com) here.";
        let back = from_markdown(md);
        let t = &back[0].text;
        assert_eq!(t.text, r"See [a] x [b] c\d here.");
        let doc = Document { blocks: back.clone(), ..Document::default() };
        let again = from_markdown(&to_markdown(&doc));
        assert_eq!(again[0].text, back[0].text, "{}", to_markdown(&doc));
    }

    #[test]
    fn strip_markdown_keeps_non_ascii() {
        assert_eq!(strip_markdown("ongeveer 50–80 woorden"), "ongeveer 50–80 woorden");
        assert_eq!(strip_markdown("café [“link”](u) 🎨"), "café “link” 🎨");
    }

    #[test]
    fn empty_doc_is_empty() {
        assert_eq!(to_markdown(&Document::default()), "");
    }

    #[test]
    fn title_heading_paragraph() {
        let mut d = Document::default();
        d.title = RichText::plain("Hello");
        let mut h = Block::new(BlockId(1), BlockKind::Heading { level: 2 });
        h.text = RichText::plain("Section");
        let mut p = Block::new(BlockId(2), BlockKind::Text);
        p.text = RichText::plain("Body.");
        d.blocks.extend([h, p]);
        assert_eq!(to_markdown(&d), "# Hello\n\n## Section\n\nBody.\n\n");
    }

    #[test]
    fn todos_and_bullets() {
        let mut d = Document::default();
        let mut t1 = Block::new(BlockId(1), BlockKind::Todo { done: false });
        t1.text = RichText::plain("do");
        let mut t2 = Block::new(BlockId(2), BlockKind::Todo { done: true });
        t2.text = RichText::plain("done");
        let mut b = Block::new(BlockId(3), BlockKind::Bullet);
        b.text = RichText::plain("note");
        d.blocks.extend([t1, t2, b]);
        assert_eq!(to_markdown(&d), "- [ ] do\n- [x] done\n- note\n");
    }

    #[test]
    fn fenced_code() {
        let mut d = Document::default();
        let mut c = Block::new(BlockId(1), BlockKind::Code { lang: Some("rust".into()) });
        c.text = RichText::plain("fn main() {}");
        d.blocks.push(c);
        assert_eq!(to_markdown(&d), "```rust\nfn main() {}\n```\n\n");
    }

    #[test]
    fn heading_level_clamped_to_six() {
        let mut d = Document::default();
        let mut h = Block::new(BlockId(1), BlockKind::Heading { level: 9 });
        h.text = RichText::plain("deep");
        d.blocks.push(h);
        assert_eq!(to_markdown(&d), "###### deep\n\n");
    }

    #[test]
    fn reads_paragraphs_and_mixed_blocks() {
        let md = "# Title\n\nFirst para line one\nline two\n\n- bullet\n- [x] done todo\n- [ ] undone\n\n> a quote\n\n```rust\nfn x() {}\n```\n\n1. first\n2. second";
        let blocks = from_markdown(md);
        // Expected: Heading, Text (para), Bullet, Todo done, Todo undone, Quote, Code, Ordered, Ordered
        assert!(matches!(blocks[0].kind, BlockKind::Heading { level: 1 }));
        assert_eq!(blocks[0].text.text, "Title");
        assert!(matches!(blocks[1].kind, BlockKind::Text));
        // A soft line break inside a paragraph is a line break, as in
        // Obsidian.
        assert_eq!(blocks[1].text.text, "First para line one\nline two");
        assert!(matches!(blocks[2].kind, BlockKind::Bullet));
        assert!(matches!(blocks[3].kind, BlockKind::Todo { done: true }));
        assert!(matches!(blocks[4].kind, BlockKind::Todo { done: false }));
        assert!(matches!(blocks[5].kind, BlockKind::Quote));
        assert!(matches!(blocks[6].kind, BlockKind::Code { lang: Some(ref l) } if l == "rust"));
        assert_eq!(blocks[6].text.text, "fn x() {}");
        assert!(matches!(blocks[7].kind, BlockKind::Ordered));
        assert!(matches!(blocks[8].kind, BlockKind::Ordered));
    }

    #[test]
    fn empty_input_produces_no_blocks() {
        assert!(from_markdown("").is_empty());
        assert!(from_markdown("\n\n\n").is_empty());
    }

    #[test]
    fn parses_pipe_table() {
        let md = "| a | b |\n| :--- | ---: |\n| 1 | 2 |\n| 3 \\| four | 5 |\n";
        let blocks = from_markdown(md);
        assert_eq!(blocks.len(), 1);
        let BlockKind::Table(t) = &blocks[0].kind else { panic!("not a table") };
        assert_eq!(t.col_aligns, vec![Align::Left, Align::Right]);
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.rows[0][0].text.text, "a");
        assert_eq!(t.rows[0][1].text.text, "b");
        assert_eq!(t.rows[2][0].text.text, "3 | four");
    }

    #[test]
    fn writes_pipe_table() {
        let mut d = Document::default();
        let tbl = Table {
            col_aligns: vec![Align::Center, Align::Right],
            rows: vec![
                vec![TableCell::plain("h1"), TableCell::plain("h2")],
                vec![TableCell::plain("a"), TableCell::plain("b")],
            ],
            ..Table::default()
        };
        d.blocks.push(Block::new(BlockId(1), BlockKind::Table(tbl)));
        let out = to_markdown(&d);
        assert!(out.contains("| h1 | h2 |"));
        assert!(out.contains("| :---: | ---: |"));
        assert!(out.contains("| a | b |"));
    }

    #[test]
    fn fold_splits_single_multiline_block_with_table() {
        use crate::RichText;
        let mut b = Block::new(BlockId(42), BlockKind::Text);
        b.text = RichText::plain(
            "intro paragraph\n| Term | Meaning |\n|---|---|\n| X | Y |\ntrailing text",
        );
        let mut blocks = vec![b];
        fold_pipe_tables(&mut blocks);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0].kind, BlockKind::Text));
        assert_eq!(blocks[0].text.text, "intro paragraph");
        let BlockKind::Table(t) = &blocks[1].kind else { panic!() };
        assert_eq!(t.cols(), 2);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(blocks[2].text.text, "trailing text");
    }

    #[test]
    fn fold_upgrades_text_rows_into_table() {
        use crate::RichText;
        let mut next = 1u64;
        let mut mk = |k: BlockKind, s: &str| {
            let mut b = Block::new(BlockId(next), k);
            next += 1;
            b.text = RichText::plain(s);
            b
        };
        let mut blocks = vec![
            mk(BlockKind::Heading { level: 2 }, "Terminology"),
            mk(BlockKind::Text, "| Term | Meaning |"),
            mk(BlockKind::Text, "|---|---|"),
            mk(BlockKind::Text, "| **BFS** | search |"),
            mk(BlockKind::Text, "| **DFS** | search |"),
            mk(BlockKind::Heading { level: 3 }, "Next"),
        ];
        fold_pipe_tables(&mut blocks);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0].kind, BlockKind::Heading { .. }));
        let BlockKind::Table(t) = &blocks[1].kind else { panic!("expected table") };
        assert_eq!(t.cols(), 2);
        assert_eq!(t.rows.len(), 3);
        assert!(matches!(blocks[2].kind, BlockKind::Heading { .. }));
    }

    #[test]
    fn non_mappable_kinds_are_flagged() {
        let mut d = Document::default();
        d.blocks.push(Block::new(BlockId(1), BlockKind::Columns));
        let out = to_markdown(&d);
        assert!(out.contains("<!--") && out.contains("Columns"));
    }
}
