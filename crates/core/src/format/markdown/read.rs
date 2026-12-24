//! Markdown → blocks, on pulldown-cmark (CommonMark with GFM tables, task
//! lists and strikethrough).
//!
//! - Paragraphs are `Text`. A line break is a `\n`, soft (a single
//!   newline) or hard (two trailing spaces, a trailing `\`), as Obsidian
//!   shows them with "strict line breaks" off. Only a heading (setext) or
//!   a table cell, which are one line, joins its lines with a space.
//! - List items are `Bullet` / `Ordered` / `Todo`, `depth` the nesting
//!   level. An item's later paragraphs are `Text` one level deeper.
//! - A block quote is one `Quote`: its paragraphs and lines joined with
//!   `\n`. A callout's
//!   `[!note]` line stays as text.
//! - Code is `Code { lang }`, exactly as written.
//! - `---` / `***` / `___` is a `Divider`.
//! - A paragraph that is only one image (`![alt](src)`, `![[name.png]]`,
//!   `![[name.png|300]]`) is an `Image` block (`lone_image`). Images
//!   inside a sentence, other embeds (`![[note]]`) and HTML stay as the
//!   text they were written as.
//! - The line a recording is written as (`audio_line`), alone, is an
//!   `Audio` block again.
//!
//! Inline marks become `Marks` on runs. A note link (`[[slug]]`,
//! `[[slug|alias]]`, `[[slug#heading]]`, `[[slug#^anchor]]`) is a link
//! mark `note:<target>` on its alias, or on the target as written.
//! Other Obsidian syntax (`![[embed]]`, `==highlight==`) comes through as
//! the text it was written as: CommonMark would split it, read emphasis or
//! escapes inside it, or take `[[a]](b)` for a link, so those spans are
//! found in the source first and copied over whole.
//!
//! A block ending in ` ^anchor` (Obsidian's block id) gets that anchor;
//! it isn't part of the text.

use crate::{Align, Block, BlockId, BlockKind, Marks, RichText, Table, TableCell};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// A recording's line in Markdown: a comment, so other apps show nothing.
/// `\`, `>` and line breaks in the path are escaped, so it can't end the
/// comment or the line. The length is written in full, so the block that's
/// read back is the same one. A name follows it, its `(` escaped too: the
/// length's is the line's last.
pub fn audio_line(src: &str, duration_s: f32, name: &str) -> String {
    let safe = |s: &str| s.replace('\\', r"\\").replace('>', r"\>").replace('\n', r"\n").replace('\r', r"\r");
    let src = safe(src);
    let name = if name.is_empty() { String::new() } else { format!(": {}", safe(name).replace('(', r"\(")) };
    let mut len = duration_s.to_string();
    if !len.contains('.') {
        len.push_str(".0");
    }
    format!("<!-- audio: {src} ({len}s){name} -->")
}

/// The `Audio` block `line` was written from (`audio_line`), and its name;
/// `None` if it's not exactly in that form.
pub fn read_audio_line(line: &str) -> Option<(BlockKind, String)> {
    let (path, rest) = line.strip_prefix("<!-- audio: ")?.strip_suffix(" -->")?.rsplit_once(" (")?;
    let (len, name) = rest.split_once("s)")?;
    let name = match name {
        "" => String::new(),
        n => crate::clean_clip_name(&unescaped(n.strip_prefix(": ")?)?),
    };
    if !len.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let duration_s: f32 = len.parse().ok().filter(|d: &f32| d.is_finite())?;
    Some((BlockKind::Audio { src: unescaped(path)?, duration_s }, name))
}

/// A part of `audio_line` as it was; `None` if it wasn't written there.
fn unescaped(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                e @ ('\\' | '>' | '(') => e,
                _ => return None,
            },
            '>' | '\n' | '\r' => return None,
            c => c,
        });
    }
    Some(out)
}

pub fn from_markdown(src: &str) -> Vec<Block> {
    read(src, true).0
}

/// What `read_inline` made of a block's text.
#[derive(Debug, Clone, PartialEq)]
pub enum InlineRead {
    /// No marks in it (as text, it stays as it is).
    Plain,
    /// The text with its inline syntax turned into marks.
    Marks(RichText),
    /// Not inline text alone: what it reads as instead ("a list", "a line
    /// break", …).
    NotInline(&'static str),
}

/// Read `text` as the inline content of one block, with nothing in front
/// of it (so `*ptr` or `1.` at its start isn't taken for a list marker by
/// the caller, which already knows the block's kind): `**bold**`,
/// `*italic*`, `~~strike~~`, `` `code` ``, links and autolinks become
/// marks; Obsidian syntax stays as text. Leading and trailing spaces are
/// kept. Anything that reads as more than inline text (a list, a heading,
/// a line break, several paragraphs) is `NotInline`.
pub fn read_inline(text: &str) -> InlineRead {
    if text.contains('\n') {
        return InlineRead::NotInline("a line break");
    }
    let core = text.trim();
    if core.is_empty() {
        return InlineRead::Plain;
    }
    let lead = &text[..text.len() - text.trim_start().len()];
    let trail = &text[text.trim_end().len()..];
    let (blocks, _) = read(core, false);
    match blocks.as_slice() {
        [b] if b.kind == BlockKind::Text && b.depth == 0 => {
            if b.text.runs.iter().all(|r| r.marks == Marks::default()) {
                return InlineRead::Plain;
            }
            let mut rt = RichText::default();
            rt.push(lead, Marks::default());
            for (r, m) in b.text.spans() {
                rt.push(&b.text.text[r], m.clone());
            }
            rt.push(trail, Marks::default());
            InlineRead::Marks(rt)
        }
        [b] => InlineRead::NotInline(match b.kind {
            BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } => "a list",
            BlockKind::Heading { .. } => "a heading",
            BlockKind::Quote => "a quote",
            BlockKind::Code { .. } => "code",
            BlockKind::Divider => "a divider",
            BlockKind::Table(_) => "a table",
            _ => "a block",
        }),
        [] => InlineRead::Plain,
        _ => InlineRead::NotInline("several blocks"),
    }
}

/// `wiki`: `[[…]]` becomes note links and ` ^id` blocks' anchors;
/// otherwise both stay text.
fn read(src: &str, wiki: bool) -> (Vec<Block>, usize) {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    // An Obsidian span that starts or ends inside inline code (`` `[[` ``
    // and a `]]` further on) is no span: the code is code.
    let code: Vec<Range<usize>> = Parser::new_ext(src, opts)
        .into_offset_iter()
        .filter_map(|(ev, r)| matches!(ev, Event::Code(_)).then_some(r))
        .collect();
    let spans = obsidian_spans(src)
        .into_iter()
        .filter(|s| !code.iter().any(|c| (c.contains(&s.start) || c.contains(&(s.end - 1))) && !(c.start <= s.start && s.end <= c.end)))
        .collect();
    let mut r = Reader {
        src,
        spans,
        span_done: Vec::new(),
        out: Vec::new(),
        next_id: 1,
        marks: Vec::new(),
        cur: None,
        lists: Vec::new(),
        items: Vec::new(),
        quote: None,
        quote_level: 0,
        quote_marker: false,
        code: None,
        html: None,
        skip: 0,
        table: None,
        joined: 0,
        wiki,
        block_escaped: Vec::new(),
    };
    r.span_done = vec![false; r.spans.len()];
    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        r.event(ev, range);
    }
    r.flush();
    (r.out, r.joined)
}

/// An inline mark on the stack while its span is open.
#[derive(Clone)]
enum Mark {
    Bold,
    Italic,
    Strike,
    Link(String),
}

/// A block being filled with inline content.
struct Pending {
    kind: BlockKind,
    depth: u8,
    text: RichText,
    /// A soft break in it was read as a space.
    joined: bool,
    /// Where in `text` a character was written escaped (`\^`, `\!`): such
    /// a `^` starts no anchor and such a `!` no picture.
    escaped: Vec<usize>,
}

struct Item {
    kind: BlockKind,
    depth: u8,
    /// The item's own block (its first paragraph) has been emitted.
    started: bool,
}

struct TableBuf {
    aligns: Vec<Align>,
    rows: Vec<Vec<TableCell>>,
    row: Vec<TableCell>,
    cell: Option<RichText>,
}

struct Reader<'a> {
    src: &'a str,
    /// Obsidian spans in the source, each copied as written.
    spans: Vec<Range<usize>>,
    span_done: Vec<bool>,
    out: Vec<Block>,
    next_id: u64,
    marks: Vec<Mark>,
    cur: Option<Pending>,
    /// Open lists: ordered or not.
    lists: Vec<bool>,
    items: Vec<Item>,
    /// The quote being read (top level), and how many are open.
    quote: Option<(u8, RichText)>,
    quote_level: usize,
    /// A list marker was just written into the quote: its paragraph goes
    /// on the marker's line.
    quote_marker: bool,
    code: Option<(Option<String>, u8, String)>,
    html: Option<(u8, String)>,
    /// Inside a link or image written out as its source (images always;
    /// links that start inside an Obsidian span): how many are open.
    skip: usize,
    table: Option<TableBuf>,
    /// Blocks emitted with `Pending::joined`.
    joined: usize,
    /// Note links and anchors are read (`read`).
    wiki: bool,
    /// `Pending::escaped` of the block `push_block` is emitting.
    block_escaped: Vec<usize>,
}

impl<'a> Reader<'a> {
    fn push_block(&mut self, kind: BlockKind, depth: u8, text: RichText) {
        let mut b = Block::new(BlockId(self.next_id), kind);
        self.next_id += 1;
        b.depth = depth;
        b.text = text;
        let texty = matches!(
            b.kind,
            BlockKind::Text
                | BlockKind::Heading { .. }
                | BlockKind::Bullet
                | BlockKind::Ordered
                | BlockKind::Todo { .. }
                | BlockKind::Quote
                | BlockKind::Callout
        );
        let escaped = std::mem::take(&mut self.block_escaped);
        if texty
            && self.wiki
            && let Some((t, a)) = crate::links::strip_trailing_anchor(&b.text)
            // `\^id`: text, not an anchor.
            && !escaped.contains(&(b.text.text.trim_end_matches([' ', '\t']).len() - a.len() - 1))
        {
            b.text = t;
            b.anchor = Some(a);
        }
        self.out.push(b);
    }

    /// Emit the block being filled, if any. A paragraph that's only one
    /// image is an Image block.
    fn flush(&mut self) {
        if let Some(mut p) = self.cur.take() {
            self.joined += p.joined as usize;
            // `\![…](…)`: text, not a picture.
            let lead = p.text.text.len() - p.text.text.trim_start().len();
            if p.kind == BlockKind::Text
                && !p.escaped.contains(&lead)
                && let Some(img) = lone_image(&p.text)
            {
                p.kind = img;
                p.text = RichText::default();
            }
            self.block_escaped = p.escaped;
            self.push_block(p.kind, p.depth, p.text);
        }
    }

    /// The depth a block starting now gets: one under the open item, or 0.
    fn inner_depth(&self) -> u8 {
        self.items.last().map_or(0, |i| i.depth + 1)
    }

    fn current_marks(&self) -> Marks {
        let mut m = Marks::default();
        for k in &self.marks {
            match k {
                Mark::Bold => m.bold = true,
                Mark::Italic => m.italic = true,
                Mark::Strike => m.strike = true,
                Mark::Link(u) => m.link = Some(u.clone()),
            }
        }
        m
    }

    /// Where inline text goes now: a table cell, the quote, the block
    /// being filled, or (inline content straight in a tight list item) the
    /// open item's own block, started here.
    fn sink(&mut self) -> &mut RichText {
        if let Some(t) = self.table.as_mut()
            && let Some(c) = t.cell.as_mut()
        {
            return c;
        }
        if self.quote.is_some() {
            return &mut self.quote.as_mut().unwrap().1;
        }
        if self.cur.is_none() {
            let (kind, depth) = match self.items.last_mut() {
                Some(it) if !it.started => {
                    it.started = true;
                    (it.kind.clone(), it.depth)
                }
                Some(it) => (BlockKind::Text, it.depth + 1),
                None => (BlockKind::Text, 0),
            };
            self.cur = Some(Pending { kind, depth, text: RichText::default(), joined: false, escaped: Vec::new() });
        }
        &mut self.cur.as_mut().unwrap().text
    }

    fn push_text(&mut self, s: &str, marks: Marks) {
        self.sink().push(s, marks);
    }

    /// Plain inline text from the source range `r`, with the Obsidian
    /// spans in it copied from the source instead.
    fn text(&mut self, t: &str, r: Range<usize>) {
        let m = self.current_marks();
        // A character written escaped comes as text of its own, just after
        // its `\`: noted where it lands in the block being filled.
        let backslashes = self.src.as_bytes()[..r.start].iter().rev().take_while(|&&b| b == b'\\').count();
        let in_cell = self.table.as_ref().is_some_and(|t| t.cell.is_some());
        if backslashes % 2 == 1 && !in_cell && self.quote.is_none() {
            let _ = self.sink();
            if let Some(p) = self.cur.as_mut() {
                p.escaped.push(p.text.text.len());
            }
        }
        // Wholly inside a span: the span, once.
        if let Some(i) = self.spans.iter().position(|s| s.start <= r.start && r.end <= s.end) {
            self.emit_span(i, m);
            return;
        }
        // Text as written (no escapes or entities in it): split at spans.
        if t.len() == r.len() && self.src.get(r.clone()) == Some(t) {
            let mut at = r.start;
            while at < r.end {
                match self.spans.iter().position(|s| s.start <= at && at < s.end) {
                    Some(i) => {
                        let end = self.spans[i].end.min(r.end);
                        self.emit_span(i, m.clone());
                        at = end;
                    }
                    None => {
                        let next = self
                            .spans
                            .iter()
                            .filter(|s| s.start > at && s.start < r.end)
                            .map(|s| s.start)
                            .min()
                            .unwrap_or(r.end);
                        self.push_text(&self.src[at..next].to_string(), m.clone());
                        at = next;
                    }
                }
            }
            return;
        }
        self.push_text(t, m);
    }

    fn emit_span(&mut self, i: usize, m: Marks) {
        if !self.span_done[i] {
            self.span_done[i] = true;
            let mut s = self.src[self.spans[i].clone()].to_string();
            // In a table cell a `|` is written `\|` (`[[a\|A]]`, as Obsidian
            // does): the span is read without that `\`.
            if self.table.as_ref().is_some_and(|t| t.cell.is_some()) {
                s = s.replace(r"\|", "|");
            }
            // `[[…]]` (not an embed): a note link on what it shows.
            if let Some(inner) = s.strip_prefix("[[").and_then(|r| r.strip_suffix("]]"))
                && m.link.is_none()
                && self.wiki
                && let Some((link, alias)) = crate::links::parse_wiki(inner)
            {
                let shown = alias.unwrap_or_else(|| link.target());
                self.push_text(&shown, Marks { link: Some(link.url()), ..m });
                return;
            }
            self.push_text(&s, m);
        }
    }

    fn event(&mut self, ev: Event<'_>, range: Range<usize>) {
        // Code and raw HTML take their text verbatim.
        if let Some((_, _, body)) = self.code.as_mut() {
            match ev {
                Event::Text(t) => body.push_str(&t),
                Event::End(TagEnd::CodeBlock) => self.end_code(),
                _ => {}
            }
            return;
        }
        if let Some((_, body)) = self.html.as_mut() {
            match ev {
                Event::Html(t) | Event::Text(t) => body.push_str(&t),
                Event::End(TagEnd::HtmlBlock) => {
                    let (depth, body) = self.html.take().unwrap();
                    let body = body.strip_suffix('\n').unwrap_or(&body).to_string();
                    if self.quote.is_some() {
                        self.quote_line(&body);
                    } else {
                        self.flush();
                        // ` ^id` after a recording is its anchor.
                        let body = RichText::plain(body);
                        let (line, anchor) = match crate::links::strip_trailing_anchor(&body) {
                            Some((t, a)) => (t, Some(a)),
                            None => (body.clone(), None),
                        };
                        match read_audio_line(&line.text).filter(|_| self.wiki) {
                            Some((clip, name)) => {
                                self.push_block(clip, depth, RichText::plain(name));
                                if let Some(b) = self.out.last_mut() {
                                    b.anchor = anchor;
                                }
                            }
                            None => self.push_block(BlockKind::Text, depth, body),
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        // Inside something written out as its source at its start.
        if self.skip > 0 {
            match ev {
                Event::Start(Tag::Image { .. } | Tag::Link { .. }) => self.skip += 1,
                Event::End(TagEnd::Image | TagEnd::Link) => self.skip -= 1,
                _ => {}
            }
            return;
        }
        match ev {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => self.text(&t, range),
            Event::Code(t) => {
                let m = self.current_marks();
                if let Some(i) = self.spans.iter().position(|s| s.start <= range.start && range.end <= s.end) {
                    self.emit_span(i, m);
                } else {
                    self.push_text(&t, Marks { code: true, ..m });
                }
            }
            Event::InlineHtml(t) | Event::Html(t) => {
                let m = self.current_marks();
                // `<br>` in a table cell is its line break.
                if self.table.is_some() && is_br(&t) {
                    self.push_text("\n", m);
                } else {
                    self.push_text(&t, m);
                }
            }
            Event::SoftBreak => {
                // A line break is a line break (Obsidian's way), but a
                // heading or a table cell is one line.
                let one_line = self.table.is_some()
                    || self.cur.as_ref().is_some_and(|p| matches!(p.kind, BlockKind::Heading { .. }));
                let s = if one_line { " " } else { "\n" };
                let m = self.current_marks();
                self.push_text(s, m);
                if one_line
                    && self.table.is_none()
                    && let Some(p) = self.cur.as_mut()
                {
                    p.joined = true;
                }
            }
            Event::HardBreak => {
                let m = self.current_marks();
                self.push_text("\n", m);
            }
            Event::Rule => {
                if self.quote.is_some() {
                    self.quote_line("---");
                } else {
                    self.flush();
                    let d = self.inner_depth();
                    self.push_block(BlockKind::Divider, d, RichText::default());
                }
            }
            Event::TaskListMarker(done) => {
                let kind = BlockKind::Todo { done };
                if self.quote.is_some() {
                    let m = self.current_marks();
                    self.push_text(if done { "[x] " } else { "[ ] " }, m);
                } else if let Some(it) = self.items.last_mut() {
                    it.kind = kind.clone();
                    if let Some(p) = self.cur.as_mut() {
                        p.kind = kind;
                    }
                }
            }
            // Not enabled (footnotes, math): keep the source.
            _ => {
                let s = self.src[range].to_string();
                let m = self.current_marks();
                self.push_text(&s, m);
            }
        }
    }

    /// A line of text into the quote, on a line of its own.
    fn quote_line(&mut self, s: &str) {
        if let Some((_, q)) = self.quote.as_mut() {
            if !q.is_empty() {
                q.push("\n", Marks::default());
            }
            q.push(s, Marks::default());
        }
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                if let Some((_, q)) = self.quote.as_mut() {
                    if std::mem::take(&mut self.quote_marker) {
                        // On the list marker's line.
                    } else if !q.is_empty() && !q.text.ends_with('\n') {
                        q.push("\n", Marks::default());
                    }
                } else if self.table.is_none() {
                    self.flush();
                    let (kind, depth) = match self.items.last_mut() {
                        Some(it) if !it.started => {
                            it.started = true;
                            (it.kind.clone(), it.depth)
                        }
                        Some(it) => (BlockKind::Text, it.depth + 1),
                        None => (BlockKind::Text, 0),
                    };
                    self.cur = Some(Pending { kind, depth, text: RichText::default(), joined: false, escaped: Vec::new() });
                }
            }
            Tag::Heading { level, .. } => {
                let level = level as u8;
                if self.quote.is_some() {
                    self.quote_line("");
                    let hashes = format!("{} ", "#".repeat(level as usize));
                    self.push_text(&hashes, Marks::default());
                } else {
                    self.flush();
                    let depth = self.inner_depth();
                    if let Some(it) = self.items.last_mut() {
                        it.started = true;
                    }
                    self.cur = Some(Pending { kind: BlockKind::Heading { level }, depth, text: RichText::default(), joined: false, escaped: Vec::new() });
                }
            }
            Tag::BlockQuote(_) => {
                self.quote_level += 1;
                if self.quote_level == 1 {
                    self.flush();
                    let depth = self.inner_depth();
                    if let Some(it) = self.items.last_mut() {
                        it.started = true;
                    }
                    self.quote = Some((depth, RichText::default()));
                }
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let l = info.trim();
                        (!l.is_empty()).then(|| l.to_string())
                    }
                    CodeBlockKind::Indented => None,
                };
                if self.quote.is_none() {
                    self.flush();
                }
                let depth = self.inner_depth();
                if let Some(it) = self.items.last_mut() {
                    it.started = true;
                }
                self.code = Some((lang, depth, String::new()));
            }
            Tag::HtmlBlock => {
                if self.quote.is_none() {
                    self.flush();
                }
                self.html = Some((self.inner_depth(), String::new()));
            }
            Tag::List(first) => {
                // A tight item's text ends where its sub-list starts.
                if self.quote.is_none() {
                    self.flush();
                }
                self.lists.push(first.is_some());
            }
            Tag::Item => {
                if self.quote.is_some() {
                    let ordered = self.lists.last().copied().unwrap_or(false);
                    self.quote_line("");
                    let indent = "  ".repeat(self.lists.len().saturating_sub(1));
                    self.push_text(&format!("{indent}{}", if ordered { "1. " } else { "- " }), Marks::default());
                    self.quote_marker = true;
                    return;
                }
                self.flush();
                let ordered = self.lists.last().copied().unwrap_or(false);
                let depth = self.lists.len().saturating_sub(1) as u8;
                self.items.push(Item {
                    kind: if ordered { BlockKind::Ordered } else { BlockKind::Bullet },
                    depth,
                    started: false,
                });
            }
            Tag::Table(aligns) => {
                self.flush();
                self.table = Some(TableBuf {
                    aligns: aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::Right,
                            Alignment::Left | Alignment::None => Align::Left,
                        })
                        .collect(),
                    rows: Vec::new(),
                    row: Vec::new(),
                    cell: None,
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    t.row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(t) = self.table.as_mut() {
                    t.cell = Some(RichText::default());
                }
            }
            Tag::Emphasis => self.marks.push(Mark::Italic),
            Tag::Strong => self.marks.push(Mark::Bold),
            Tag::Strikethrough => self.marks.push(Mark::Strike),
            // `[[a]](b)`: CommonMark's link `[a](b)` inside Obsidian's
            // brackets. The source, with the span in it, is the text.
            Tag::Link { .. } | Tag::Image { .. }
                if matches!(tag, Tag::Image { .. })
                    || self.spans.iter().any(|s| s.start <= range.start && range.start < s.end) =>
            {
                let s = self.src[range.clone()].to_string();
                self.text(&s, range);
                self.skip = 1;
            }
            Tag::Link { dest_url, .. } => self.marks.push(Mark::Link(dest_url.to_string())),
            // Not enabled; nothing to keep track of.
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                if self.quote.is_none() && self.table.is_none() {
                    self.flush();
                }
            }
            TagEnd::Heading(_) => {
                if self.quote.is_none() {
                    self.flush();
                }
            }
            TagEnd::BlockQuote(_) => {
                self.quote_level = self.quote_level.saturating_sub(1);
                if self.quote_level == 0
                    && let Some((depth, text)) = self.quote.take()
                {
                    self.push_block(BlockKind::Quote, depth, text);
                }
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::Item => {
                if self.quote.is_some() {
                    return;
                }
                self.flush();
                if let Some(it) = self.items.pop()
                    && !it.started
                {
                    // An empty item ("- ") is still an item.
                    self.push_block(it.kind, it.depth, RichText::default());
                }
            }
            TagEnd::TableCell => {
                if let Some(t) = self.table.as_mut()
                    && let Some(c) = t.cell.take()
                {
                    t.row.push(TableCell::new(c));
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    let cols = t.aligns.len();
                    let rows = t
                        .rows
                        .into_iter()
                        .map(|mut r| {
                            r.resize_with(cols, TableCell::default);
                            r
                        })
                        .collect();
                    let depth = self.inner_depth();
                    self.push_block(BlockKind::Table(Table { col_aligns: t.aligns, rows, ..Table::default() }), depth, RichText::default());
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                self.marks.pop();
            }
            _ => {}
        }
    }

    fn end_code(&mut self) {
        let Some((lang, depth, body)) = self.code.take() else { return };
        let body = body.strip_suffix('\n').unwrap_or(&body).to_string();
        if self.quote.is_some() {
            self.quote_line(&body);
        } else {
            self.push_block(BlockKind::Code { lang }, depth, RichText::plain(body));
        }
    }
}

/// Picture extensions an Obsidian embed (`![[name.png]]`) or a local
/// `![alt](src)` must have to be a picture.
const PICTURE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];

fn has_picture_ext(name: &str) -> bool {
    let name = name.split(['?', '#']).next().unwrap_or(name);
    name.rsplit_once('.').is_some_and(|(_, e)| PICTURE_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The Image block a paragraph stands for, if its text is only one image
/// (spaces around it aside) and has no marks (`` `![a](b)` `` is code,
/// `[![a](b)](c)` a link):
/// - `![alt](src)`: a web picture (http/https, any name), or a local one
///   named `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp` or `.svg`. A title
///   (`![a](b "t")`) is dropped, `<src>` unwrapped.
/// - `![[name.png]]`, `![[name.png|300]]`, `![[name.png|300x200]]`: the
///   picture extensions only, any case; the number is the width. Notes,
///   blocks (`#^id`), canvases, bases, audio and video are other embeds.
pub fn lone_image(text: &RichText) -> Option<BlockKind> {
    if text.spans().any(|(_, m)| *m != Marks::default()) {
        return None;
    }
    let t = text.text.trim();
    if t.contains('\n') {
        return None;
    }
    if let Some(inner) = t.strip_prefix("![[").and_then(|r| r.strip_suffix("]]")) {
        if inner.contains("[[") || inner.contains("]]") {
            return None;
        }
        let (name, size) = match inner.split_once('|') {
            Some((n, s)) => (n.trim(), Some(s.trim())),
            None => (inner.trim(), None),
        };
        if name.is_empty() || name.contains('#') || !has_picture_ext(name) {
            return None;
        }
        let width = match size {
            None => None,
            Some(s) => {
                let w = s.split_once('x').map_or(s, |(w, _)| w);
                Some(w.parse::<u32>().ok().filter(|&w| w > 0)? as f32)
            }
        };
        return Some(BlockKind::Image { src: name.to_string(), alt: None, width });
    }
    let rest = t.strip_prefix("![")?;
    let (alt, after) = split_alt(rest)?;
    let dest = after.strip_suffix(')')?;
    if dest.contains(['(', ')']) && !dest.starts_with('<') {
        return None;
    }
    let dest = dest.trim();
    let src = if let Some(d) = dest.strip_prefix('<') {
        d.split_once('>').map(|(s, after)| (s, after.trim()))
            .filter(|(_, after)| after.is_empty() || after.starts_with(['"', '\'']))?
            .0
    } else {
        match dest.split_once(char::is_whitespace) {
            Some((s, title)) if title.trim_start().starts_with(['"', '\'', '(']) => s,
            Some(_) => return None,
            None => dest,
        }
    };
    let starts = |p: &str| src.len() > 8 && src.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p));
    let web = starts("http://") || starts("https://");
    if src.is_empty() || !(web || has_picture_ext(src)) {
        return None;
    }
    let alt = alt.trim();
    Some(BlockKind::Image { src: src.to_string(), alt: (!alt.is_empty()).then(|| alt.to_string()), width: None })
}

/// A picture's alt, from just after `![`: up to the first `](` that
/// isn't escaped, with `\\`, `\[` and `\]` taken back (the writer escapes
/// them); any other backslash stays as it is. With the rest after `](`.
/// `None` for a bracket that isn't escaped (not a picture line).
fn split_alt(rest: &str) -> Option<(String, &str)> {
    let mut alt = String::new();
    let mut chars = rest.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some((_, '\\' | '[' | ']'))) => alt.push(chars.next()?.1),
            ']' if rest[i..].starts_with("](") => return Some((alt, &rest[i + 2..])),
            '[' | ']' => return None,
            c => alt.push(c),
        }
    }
    None
}

/// Obsidian spans in `src`, each on one line: `[[…]]` (with a leading `!`
/// for an embed) and `==…==`. Spans inside code are found too, but only
/// plain text events ever use them, so code stays code.
pub(super) fn obsidian_spans(src: &str) -> Vec<Range<usize>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'[' && b[i + 1] == b'[' {
            // Not when another `[[` comes first: this one is a lone `[[`
            // ("type [[ and…"), and the later one gets its own chance.
            if let Some(len) = src[i + 2..].find("]]")
                && !src[i + 2..i + 2 + len].contains('\n')
                && !src[i + 2..i + 2 + len].contains("[[")
                && len > 0
            {
                let start = if i > 0 && b[i - 1] == b'!' { i - 1 } else { i };
                let end = i + 2 + len + 2;
                out.push(start..end);
                i = end;
                continue;
            }
        } else if b[i] == b'=' && b[i + 1] == b'=' {
            if let Some(len) = src[i + 2..].find("==")
                && len > 0
                && !src[i + 2..i + 2 + len].contains('\n')
                && !src[i + 2..].starts_with(' ')
            {
                let end = i + 2 + len + 2;
                out.push(i..end);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// `<br>`, `<br/>`, `<br />`, any case.
fn is_br(t: &str) -> bool {
    let t: String = t.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    matches!(t.as_str(), "<br>" | "<br/>")
}
