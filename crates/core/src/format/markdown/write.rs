//! Blocks → Markdown, the reader's inverse: reading what this writes gives
//! the same blocks back.
//!
//! - Marks become `**bold**`, `*italic*`, `~~strike~~`, `` `code` `` and
//!   `[text](url)`, nested (link outermost, code innermost) and closed and
//!   reopened where runs overlap. Spaces at a run's edges go outside its
//!   delimiters, where they can still close.
//! - Characters Markdown would read as syntax are escaped; Obsidian's
//!   `![[…]]` and `==…==` are written as they are. A note link (a link
//!   mark `note:…`) is `[[target|shown]]`, or `[[target]]` when it shows
//!   the target; `[[…]]` that is plain text is written `\[\[…]]`, so it
//!   reads back as text.
//! - A block's anchor is ` ^anchor` at the end of its last line.
//! - Lists are indented by their ancestors' markers (2 spaces under a
//!   bullet or todo, 3 under a number); a `Text` one level under an item is
//!   that item's next paragraph.
//! - A `\n` in a paragraph is a plain newline (the reader keeps it), or
//!   `\` on an otherwise empty line, which would end the paragraph; a
//!   quote writes each of its lines after `> `.

use super::read::obsidian_spans;
use crate::{Align, Block, BlockKind, Document, Marks, RichText, Table, TableCell};
use std::fmt::Write;

/// Whether `to_markdown` leaves blocks out of `blocks`: it writes the
/// blocks under a quote (one level), and no others, and nothing of
/// columns. A note like that read as Markdown isn't all of it, so its
/// body must never be replaced by Markdown made from what was read.
pub fn leaves_blocks_out(blocks: &[Block]) -> bool {
    fn out(bs: &[Block], in_quote: bool) -> bool {
        bs.iter().any(|b| {
            matches!(b.kind, BlockKind::Columns)
                || (!b.children.is_empty() && (in_quote || !matches!(b.kind, BlockKind::Quote)))
                || out(&b.children, matches!(b.kind, BlockKind::Quote))
        })
    }
    out(blocks, false)
}

pub fn to_markdown(doc: &Document) -> String {
    let mut out = String::new();
    if !doc.title.text.is_empty() {
        writeln!(out, "# {}", doc.title.text).unwrap();
        writeln!(out).unwrap();
    }
    write_blocks(&mut out, &doc.blocks);
    out
}

/// ` ^anchor` for a block that has one.
fn anchor_tag(b: &Block) -> String {
    match &b.anchor {
        Some(a) if crate::links::is_anchor(a) => format!(" ^{a}"),
        _ => String::new(),
    }
}

fn is_list(k: &BlockKind) -> bool {
    matches!(k, BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. })
}

/// Width of an item's marker: where its content (and nested lists) start.
fn marker_width(k: &BlockKind) -> usize {
    if matches!(k, BlockKind::Ordered) { 3 } else { 2 }
}

fn write_blocks(out: &mut String, blocks: &[Block]) {
    // The open list items above the block being written: (depth, width).
    let mut items: Vec<(u8, usize)> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        while items.last().is_some_and(|&(d, _)| d >= b.depth) {
            items.pop();
        }
        // Not under an item: depth means nothing in Markdown.
        if b.depth > 0 && items.last().is_none_or(|&(d, _)| d + 1 < b.depth) && !is_list(&b.kind) {
            items.clear();
        }
        let indent = " ".repeat(items.iter().map(|&(_, w)| w).sum());
        let next_is_list = blocks.get(i + 1).is_some_and(|n| is_list(&n.kind));
        if is_list(&b.kind) {
            let marker = match &b.kind {
                BlockKind::Ordered => "1. ".to_string(),
                BlockKind::Todo { done } => format!("- [{}] ", if *done { 'x' } else { ' ' }),
                _ => "- ".to_string(),
            };
            let cont = format!("{indent}{}", " ".repeat(marker_width(&b.kind)));
            let body = inline(&b.text, &Ctx { cont: &cont, ..Ctx::default() });
            let tag = anchor_tag(b);
            writeln!(out, "{indent}{marker}{body}{tag}").unwrap();
            items.push((b.depth, marker_width(&b.kind)));
            // A list ends with a blank line, so what follows isn't read as
            // part of its last item.
            if !next_is_list && i + 1 < blocks.len() {
                writeln!(out).unwrap();
            }
        } else {
            let mut chunk = String::new();
            write_block(&mut chunk, b, &indent);
            if !matches!(b.kind, BlockKind::Code { .. } | BlockKind::Table(_) | BlockKind::Divider | BlockKind::Image { .. }) {
                chunk.push_str(&anchor_tag(b));
            }
            // Words hidden in a recording, more than its name: a paragraph
            // under it.
            if b.hidden_words() {
                chunk.push_str("\n\n");
                write_block(&mut chunk, &Block { kind: BlockKind::Text, ..b.clone() }, &indent);
            }
            for line in chunk.lines() {
                if line.is_empty() {
                    writeln!(out).unwrap();
                } else {
                    writeln!(out, "{indent}{line}").unwrap();
                }
            }
            if i + 1 < blocks.len() || !chunk.is_empty() {
                writeln!(out).unwrap();
            }
            if b.depth == 0 {
                items.clear();
            }
        }
    }
}

/// One non-list block, without its indent (the caller adds it to every
/// line, and `indent` is what a hard break's next line needs on top).
fn write_block(out: &mut String, b: &Block, indent: &str) {
    match &b.kind {
        BlockKind::Text => {
            out.push_str(&inline(&b.text, &Ctx { cont: indent, paragraph: true, ..Ctx::default() }));
        }
        BlockKind::Heading { level } => {
            // Markdown caps at h6; clamp so an h9 doesn't emit nine hashes.
            let hashes = "#".repeat((*level as usize).clamp(1, 6));
            let body = inline(&b.text, &Ctx { breaks: Breaks::Space, heading: true, ..Ctx::default() });
            write!(out, "{hashes} {body}").unwrap();
        }
        BlockKind::Code { lang } => {
            let t = b.text.text.as_str();
            let fence = "`".repeat(longest_run(t, '`').max(2) + 1);
            let lang = lang.as_deref().unwrap_or("");
            writeln!(out, "{fence}{lang}").unwrap();
            writeln!(out, "{t}").unwrap();
            write!(out, "{fence}").unwrap();
        }
        BlockKind::Quote => {
            let body = inline(&b.text, &Ctx { breaks: Breaks::Quote, ..Ctx::default() });
            let mut lines: Vec<String> = Vec::new();
            if !body.is_empty() || b.children.is_empty() {
                lines.push(format!("> {body}"));
            }
            for child in &b.children {
                let mut child_out = String::new();
                write_block(&mut child_out, child, "");
                lines.push(format!("> {child_out}").replace('\n', "\n> "));
            }
            // Empty quote lines are written as a bare `>`.
            let joined = lines.join("\n");
            let tidy: Vec<&str> = joined.split('\n').map(|l| l.trim_end_matches(' ')).collect();
            out.push_str(&tidy.join("\n"));
        }
        BlockKind::Callout => {
            writeln!(out, "> [!NOTE]").unwrap();
            let lines: Vec<String> = b.text.text.lines().map(|l| format!("> {l}")).collect();
            out.push_str(&lines.join("\n"));
        }
        BlockKind::Divider => out.push_str("---"),
        BlockKind::Image { src, alt, .. } => {
            // `\`, `[` and `]` escaped, so the alt can't end `![…]` early
            // (`read::image_line` takes them back).
            let alt = alt.as_deref().unwrap_or("").replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
            // A path with spaces or brackets in `<…>`, or it isn't one.
            if src.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>')) {
                write!(out, "![{alt}](<{src}>)").unwrap();
            } else {
                write!(out, "![{alt}]({src})").unwrap();
            }
        }
        BlockKind::File { path, name } => {
            write!(out, "[{name}]({path})").unwrap();
        }
        BlockKind::Audio { src, duration_s } => {
            out.push_str(&super::read::audio_line(src, *duration_s, b.clip_name().unwrap_or("")));
        }
        BlockKind::Table(t) => write_table(out, t),
        // Not expressible in plain Markdown v0; flagged for the writer.
        BlockKind::Columns => {
            write!(out, "<!-- {:?} omitted in markdown v0 -->", b.kind).unwrap();
        }
        BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } => {
            unreachable!("list items are written by write_blocks")
        }
    }
}

/// Write a `Table` as a GFM pipe-table (header row, alignment row, body).
/// Cells keep their marks; `|` is escaped and newlines become spaces so a
/// row stays one line.
fn write_table(out: &mut String, t: &Table) {
    let cols = t.cols();
    if cols == 0 || t.rows.is_empty() {
        return;
    }
    let row_line = |cells: &[TableCell]| -> String {
        let mut s = String::from("|");
        for c in 0..cols {
            let text = cells
                .get(c)
                .map(|c| inline(&c.text, &Ctx { breaks: Breaks::Br, ..Ctx::default() }))
                .unwrap_or_default();
            s.push(' ');
            s.push_str(&text.replace('|', r"\|"));
            s.push_str(" |");
        }
        s
    };
    let mut lines = vec![row_line(&t.rows[0])];
    let mut sep = String::from("|");
    for c in 0..cols {
        sep.push_str(match t.col_aligns.get(c) {
            Some(Align::Center) => " :---: |",
            Some(Align::Right) => " ---: |",
            _ => " :--- |",
        });
    }
    lines.push(sep);
    for row in &t.rows[1..] {
        lines.push(row_line(row));
    }
    out.push_str(&lines.join("\n"));
}

// ---- inline ----

/// What a `\n` in the text becomes.
#[derive(Clone, Copy, Default, PartialEq)]
enum Breaks {
    /// A newline, the next line indented by `Ctx::cont`.
    #[default]
    Hard,
    /// A new `> ` line.
    Quote,
    /// A space (a heading is one line).
    Space,
    /// `<br>` (a table cell is one line).
    Br,
}

#[derive(Default)]
struct Ctx<'a> {
    breaks: Breaks,
    /// The indent a continuation line needs (inside a list item).
    cont: &'a str,
    /// A heading: a closing `#` run at the end would be stripped.
    heading: bool,
    /// A paragraph: one that is only a picture's Markdown would be read as
    /// a picture.
    paragraph: bool,
}

/// A mark that wraps text in delimiters, in nesting order (outermost first).
#[derive(Clone, PartialEq)]
enum Wrap {
    Link(String),
    Bold,
    Italic,
    Strike,
}

fn wraps(m: &Marks) -> Vec<Wrap> {
    let mut v = Vec::new();
    // A note link is written whole as `[[…]]` (`inline`), not wrapped.
    if let Some(u) = m.link.as_ref().filter(|u| !u.starts_with(crate::links::PREFIX)) {
        v.push(Wrap::Link(u.clone()));
    }
    if m.bold {
        v.push(Wrap::Bold);
    }
    if m.italic {
        v.push(Wrap::Italic);
    }
    if m.strike {
        v.push(Wrap::Strike);
    }
    v
}

fn open(w: &Wrap) -> &'static str {
    match w {
        Wrap::Link(_) => "[",
        Wrap::Bold => "**",
        Wrap::Italic => "*",
        Wrap::Strike => "~~",
    }
}

fn close(w: &Wrap) -> String {
    match w {
        Wrap::Link(u) => {
            let needs_angle = u.chars().any(|c| c.is_whitespace() || c == '(' || c == ')' || c == '<' || c == '>');
            if needs_angle { format!("](<{u}>)") } else { format!("]({u})") }
        }
        w => open(w).to_string(),
    }
}

/// Plain text as a paragraph's run writes it (its `[[` escaped): for the
/// AI's redaction, which must give back exactly what was written.
pub(crate) fn plain_markdown(s: &str) -> String {
    inline(&RichText::plain(s), &Ctx { paragraph: false, ..Ctx::default() })
}

/// A run's text as Markdown, marks and all.
fn inline(rt: &RichText, ctx: &Ctx) -> String {
    let text = rt.text.as_str();
    let lone = ctx.paragraph && super::read::lone_image(rt).is_some();
    let code: Vec<std::ops::Range<usize>> = rt.spans().filter(|(_, m)| m.code).map(|(r, _)| r).collect();
    let esc = escapes(text, &code, ctx.heading, lone);
    let mut w = Out { s: String::new(), line_empty: true, ctx };
    let mut stack: Vec<Wrap> = Vec::new();
    // Spaces after the last run's text: written after its closers.
    let mut trail = (0usize, 0usize);
    let mut in_link = false;
    // Neighbouring runs of one note link (part of it bold, say) are one
    // `[[…]]`: merged here, with the first run's other marks.
    let mut spans: Vec<(std::ops::Range<usize>, &Marks)> = Vec::new();
    for (r, m) in rt.spans() {
        let note = |m: &Marks| m.link.as_deref().filter(|u| u.starts_with(crate::links::PREFIX)).map(str::to_string);
        if let Some(last) = spans.last_mut()
            && note(m).is_some()
            && note(last.1) == note(m)
        {
            last.0.end = r.end;
            continue;
        }
        spans.push((r, m));
    }
    for (r, marks) in spans {
        let note = marks.link.as_deref().and_then(crate::links::NoteLink::from_url);
        // The marks already open that this run keeps stay open (outermost
        // first); the rest open inside them. So `*a **b** c*` keeps its
        // italic open across the bold, spaces and all.
        let want = {
            let w = wraps(marks);
            let k = stack.iter().take_while(|s| w.contains(s)).count();
            let mut v = stack[..k].to_vec();
            v.extend(w.into_iter().filter(|x| !stack[..k].contains(x)));
            v
        };
        let seg = &text[r.clone()];
        // Code keeps its spaces: they are part of it (`code` pads where
        // Markdown would strip them). Other marks' spaces at the edges go
        // outside the delimiters, where `**` and `*` can still open and
        // close.
        let (core_start, core_end) = if marks.code && note.is_none() {
            (r.start, r.end)
        } else {
            (r.start + (seg.len() - seg.trim_start().len()), r.start + seg.trim_end().len())
        };
        if core_start >= core_end {
            // Only spaces: the marks they don't have are closed first,
            // then they are written plain, so a space between two bold
            // runs stays outside both (`**a:** **b**`) and a marked space
            // opens nothing (`** **` would be text).
            let k = stack.iter().zip(&want).take_while(|(a, b)| a == b).count();
            while stack.len() > k {
                let c = stack.pop().unwrap();
                w.raw(&close(&c));
            }
            in_link = stack.iter().any(|s| matches!(s, Wrap::Link(_)));
            w.plain(text, &esc, trail.0..trail.1, in_link);
            w.plain(text, &esc, r, in_link);
            trail = (0, 0);
            continue;
        }
        let k = stack.iter().zip(&want).take_while(|(a, b)| a == b).count();
        while stack.len() > k {
            let c = stack.pop().unwrap();
            w.raw(&close(&c));
        }
        w.plain(text, &esc, trail.0..trail.1, in_link);
        w.plain(text, &esc, r.start..core_start, in_link);
        for o in &want[k..] {
            w.raw(open(o));
            stack.push(o.clone());
        }
        in_link = stack.iter().any(|s| matches!(s, Wrap::Link(_)));
        if let Some(link) = &note {
            // The shown text as it is: `]` would end the link early.
            let shown = text[core_start..core_end].replace(']', ")");
            w.raw(&crate::links::wiki_markdown(link, &shown));
        } else if marks.code {
            w.code(&text[core_start..core_end]);
        } else {
            w.plain(text, &esc, core_start..core_end, in_link);
        }
        trail = (core_end, r.end);
    }
    while let Some(c) = stack.pop() {
        w.raw(&close(&c));
    }
    w.plain(text, &esc, trail.0..trail.1, false);
    w.s
}

struct Out<'a> {
    s: String,
    /// Nothing written on the current line yet (a hard break needs `\`).
    line_empty: bool,
    ctx: &'a Ctx<'a>,
}

impl Out<'_> {
    fn raw(&mut self, s: &str) {
        if !s.is_empty() {
            self.s.push_str(s);
            self.line_empty = false;
        }
    }

    fn newline(&mut self) {
        match self.ctx.breaks {
            Breaks::Space => self.s.push(' '),
            Breaks::Br => self.s.push_str("<br>"),
            Breaks::Quote => {
                self.s.push_str("\n> ");
                self.line_empty = true;
                return;
            }
            Breaks::Hard => {
                // A plain newline; an empty line would end the paragraph,
                // so that one breaks with a `\` instead.
                self.s.push_str(if self.line_empty { "\\\n" } else { "\n" });
                self.s.push_str(self.ctx.cont);
                self.line_empty = true;
                return;
            }
        }
        self.line_empty = false;
    }

    /// Plain text `text[r]`, escaped where `esc` says.
    fn plain(&mut self, text: &str, esc: &[bool], r: std::ops::Range<usize>, in_link: bool) {
        for (i, c) in text[r.clone()].char_indices() {
            let at = r.start + i;
            if c == '\n' {
                self.newline();
                continue;
            }
            if esc[at] || (in_link && c == ']') {
                self.s.push('\\');
            }
            self.s.push(c);
            self.line_empty = false;
        }
    }

    /// An inline code span: enough backticks, and padded with a space when
    /// the code starts or ends with a backtick or a space.
    fn code(&mut self, code: &str) {
        let ticks = "`".repeat(longest_run(code, '`') + 1);
        // Markdown strips one space from each end of code that starts and
        // ends with one, unless it is only spaces.
        let spaced = code.starts_with(' ') && code.ends_with(' ') && !code.trim_start_matches(' ').is_empty();
        let pad = code.starts_with('`') || code.ends_with('`') || spaced;
        let p = if pad { " " } else { "" };
        let code = code.replace('\n', " ");
        self.raw(&format!("{ticks}{p}{code}{p}{ticks}"));
    }
}

fn longest_run(s: &str, c: char) -> usize {
    let mut best = 0;
    let mut cur = 0;
    for ch in s.chars() {
        if ch == c {
            cur += 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best
}

/// Which characters of `text` need a `\` in front: those Markdown would
/// read as syntax where they stand. Obsidian spans are left as they are.
///
/// `lone`: the text is a paragraph that is only a picture's Markdown. It's
/// written escaped (`\![…](…)`, `\!\[\[…]]`) so it reads back as text.
///
/// `code`: where code runs are (written as code, not escaped). An Obsidian
/// span over one isn't kept: it would read back as text, code and all.
fn escapes(text: &str, code: &[std::ops::Range<usize>], heading: bool, lone: bool) -> Vec<bool> {
    let mut esc = vec![false; text.len() + 1];
    let mut keep = vec![false; text.len() + 1];
    if lone {
        let at = text.len() - text.trim_start().len();
        esc[at] = true;
        for (i, c) in text.char_indices() {
            esc[i] |= c == '[';
        }
        return esc;
    }
    // Embeds and highlights are kept as they are. A plain `[[…]]` is not:
    // it's text (a note link is a link mark, written by `inline`), so its
    // brackets are escaped like any other, and it reads back as text.
    let obsidian = obsidian_spans(text)
        .into_iter()
        // Nor one with a backtick in it: unescaped, it would pair with a
        // code span's.
        .filter(|s| !text[s.clone()].starts_with("[[") && !text[s.clone()].contains('`') && !code.iter().any(|c| c.start < s.end && s.start < c.end));
    for s in obsidian.chain(verbatim_spans(text)) {
        keep[s].fill(true);
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let ws = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    for (n, &(i, c)) in chars.iter().enumerate() {
        if keep[i] {
            continue;
        }
        let prev = n.checked_sub(1).map(|p| chars[p].1);
        let next = chars.get(n + 1).map(|&(_, c)| c);
        let line_start = prev.is_none() || prev == Some('\n');
        // Inside an ATX heading (always one line) the text is read as
        // inline content only, so none of the start-of-line block syntax
        // below (`1.`, `#`, `-`, `+`, `>`, `=`) needs a `\` there.
        let block_start = line_start && !heading;
        esc[i] = match c {
            '\\' => next.is_none_or(|n| n.is_ascii_punctuation() || n == '\n'),
            '`' | '~' | '[' => true,
            '*' => line_start || !(ws(prev) && ws(next)),
            '_' => !((alnum(prev) && alnum(next)) || (ws(prev) && ws(next))),
            '<' => next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')),
            '&' => entity_at(&text[i..]),
            '#' | '-' | '+' | '>' => block_start,
            // `==` that isn't a kept highlight: `=\=`, so it starts none.
            '=' => block_start || prev == Some('='),
            '.' | ')' => {
                // `1.` / `1)` starting a line would start a list.
                let line = text[..i].rsplit('\n').next().unwrap_or("");
                !heading && !line.is_empty() && line.len() <= 9 && line.bytes().all(|b| b.is_ascii_digit())
            }
            _ => false,
        };
    }
    // Text ending like an anchor (` ^3b7714`) would be read as the
    // block's anchor: `\^`.
    if let Some((_, anchor)) = crate::links::trailing_anchor(text) {
        let caret = text.trim_end_matches([' ', '\t']).len() - anchor.len() - 1;
        if !keep[caret] {
            esc[caret] = true;
        }
    }
    // A heading's closing `#` run would be dropped.
    if heading {
        let t = text.trim_end_matches('#');
        if t.len() < text.len() && (t.is_empty() || t.ends_with(' ')) {
            esc[t.len()] = true;
        }
    }
    esc
}

/// Syntax the reader keeps as the text it was written as, so writing it
/// unescaped reads back the same and stays what it was in other apps: an
/// image `![alt](src)`, an HTML tag `<b>` / `</b>` / `<!-- … -->`, and a
/// callout's `[!note]` at the start.
fn verbatim_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    if text.starts_with("[!")
        && let Some(end) = text.find(']')
        && text[2..end].chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && end > 2
    {
        out.push(0..end + 1);
    }
    let line_end = |from: usize| text[from..].find('\n').map_or(text.len(), |n| from + n);
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let eol = line_end(i);
        if rest.starts_with("![")
            && let Some(mid) = text[i..eol].find("](")
            && let Some(close) = text[i + mid..eol].find(')')
        {
            let end = i + mid + close + 1;
            out.push(i..end);
            i = end;
            continue;
        }
        if rest.starts_with('<')
            && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!')
            && let Some(close) = text[i..eol].find('>')
            && !text[i + 1..i + close].contains('<')
            // A line that would be read as a recording is escaped.
            && !audio_line_at(text, i)
        {
            out.push(i..i + close + 1);
            i += close + 1;
            continue;
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// Whether the line `text[at..]` starts, alone, reads as a recording (with
/// an anchor after it too).
fn audio_line_at(text: &str, at: usize) -> bool {
    let from = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let to = text[at..].find('\n').map_or(text.len(), |n| at + n);
    let line = text[at..to].trim_end();
    let line = crate::links::trailing_anchor(line).map_or(line, |(cut, _)| line[..cut].trim_end());
    text[from..at].trim().is_empty() && super::read::read_audio_line(line).is_some()
}

/// `&name;` or `&#…;` starting `s`: an entity Markdown would decode.
fn entity_at(s: &str) -> bool {
    let body = &s[1..];
    let Some(end) = body.find(';') else { return false };
    let name = &body[..end];
    let name = name.strip_prefix('#').unwrap_or(name);
    !name.is_empty() && name.len() <= 32 && name.chars().all(|c| c.is_ascii_alphanumeric())
}
