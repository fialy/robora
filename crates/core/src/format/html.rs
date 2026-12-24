//! A note → one self-contained HTML page for printing to PDF
//! (export-pdf.md). The page reaches nothing: every piece of note text is
//! escaped, no raw HTML from the note gets through, links are only
//! http(s), mailto and the export's own, pictures are `data:` URIs the
//! caller hands in, and a Content-Security-Policy that allows nothing else
//! is the first thing in the head, before anything taken from the note.
//!
//! The caller (the app) decides what the note's outside things become:
//! - `note_href`: a link to another note → its href in the export (the
//!   other note's `.pdf`, relative), or `None` for plain text;
//! - `picture`: a picture's `src` → a `data:` URI of a PNG, JPEG, GIF or
//!   WebP (an SVG is drawn to PNG first; `svg+xml` isn't taken), or `None`
//!   for a line naming it.
//!
//! Links inside the note (`#heading`, `#^anchor`) go to the block's `id`.

use crate::links::NoteLink;
use crate::{Align, Block, BlockKind, Document, Inline, Marks, RichText, Table};
use std::fmt::Write;

/// Nothing but the page itself: no fetches, scripts, frames, forms or base.
pub const CSP: &str =
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

pub struct HtmlOptions<'a> {
    /// This page's path in the export (`Sub/Note.pdf`): a link from it may
    /// climb (`../`) only as far as the export's folder.
    pub here: &'a str,
    pub note_href: &'a dyn Fn(&NoteLink) -> Option<String>,
    pub picture: &'a dyn Fn(&str) -> Option<String>,
}

const STYLE: &str = "\
*{-webkit-print-color-adjust:exact;print-color-adjust:exact}\
body{font:11pt -apple-system,'Helvetica Neue',sans-serif;line-height:1.45;color:#1d1d1f;margin:0}\
h1,h2,h3,h4,h5,h6{break-after:avoid;line-height:1.2;margin:1.1em 0 .4em}\
h1.title{font-size:22pt;margin-top:0}\
p{margin:.35em 0;white-space:pre-wrap;overflow-wrap:anywhere}\
li{white-space:pre-wrap;overflow-wrap:anywhere}\
ul.todo{list-style:none;padding-left:1.2em}\
blockquote{margin:.5em 0;padding-left:.8em;border-left:3px solid #ccc;color:#444}\
.callout{margin:.5em 0;padding:.5em .8em;border-radius:6px;background:#eef3fb;break-inside:avoid}\
pre{margin:.5em 0;padding:.6em .8em;background:#f6f6f6;border-radius:6px;white-space:pre-wrap;overflow-wrap:anywhere;font:9pt ui-monospace,Menlo,monospace}\
code{font-family:ui-monospace,Menlo,monospace;font-size:.9em}\
table{border-collapse:collapse;width:100%;margin:.5em 0}\
thead{display:table-header-group}\
tr{break-inside:avoid}\
td,th{border:1px solid #ccc;padding:3px 6px;vertical-align:top;overflow-wrap:anywhere}\
img{max-width:100%;max-height:640px;object-fit:contain;break-inside:avoid}\
figure{margin:.5em 0;break-inside:avoid}\
.stand-in{color:#777;font-size:.9em}\
hr{border:0;border-top:1px solid #ccc;margin:1em 0}\
a{color:#0a58ca}";

/// `s` safe as HTML text and inside a double-quoted attribute.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Control characters (bar tab and newline) say nothing on paper.
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// A web address the page may link to: http(s) or mailto, nothing else
/// (no `javascript:`, `data:`, `file:` or relative paths). Whitespace
/// anywhere, a leading space too, means no link.
pub fn safe_web_href(url: &str) -> Option<&str> {
    let u = url;
    if u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let scheme = u.split_once(':')?.0.to_ascii_lowercase();
    match scheme.as_str() {
        "http" | "https" => u[scheme.len()..].starts_with("://").then_some(u),
        "mailto" => Some(u),
        _ => None,
    }
}

/// A block's id for links into it: `a-<anchor>`. Anchors are checked
/// (`links::is_anchor`), so the id needs no escaping beyond what it gets.
fn anchor_id(a: &str) -> String {
    format!("a-{a}")
}

/// A heading's id: `h-` and its text's letters and digits, lower-cased,
/// the rest as `-` (as the note's `#heading` links are matched).
pub fn heading_id(text: &str) -> String {
    let mut s = String::from("h-");
    for c in text.trim().chars() {
        if c.is_alphanumeric() {
            s.extend(c.to_lowercase());
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    s.trim_end_matches('-').to_string()
}

/// The `#fragment` a note link points to inside its note, if any.
pub fn fragment(link: &NoteLink) -> Option<String> {
    match (&link.anchor, &link.heading) {
        (Some(a), _) if crate::links::is_anchor(a) => Some(anchor_id(a)),
        (None, Some(h)) => Some(heading_id(h)),
        _ => None,
    }
}

/// What the writing carries: the caller's answers, and the heading ids
/// given so far (a repeated heading gets `-2`, `-3`, …; `#heading` goes to
/// the first, as in the app).
struct Cx<'a> {
    opts: &'a HtmlOptions<'a>,
    ids: std::cell::RefCell<std::collections::HashSet<String>>,
}

impl Cx<'_> {
    fn heading_id(&self, text: &str) -> String {
        let base = heading_id(text);
        let mut ids = self.ids.borrow_mut();
        let mut id = base.clone();
        let mut n = 1;
        while !ids.insert(id.clone()) {
            n += 1;
            id = format!("{base}-{n}");
        }
        id
    }
}

pub fn to_html(doc: &Document, opts: &HtmlOptions) -> String {
    let cx = Cx { opts, ids: Default::default() };
    let mut out = String::new();
    out.push_str("<!DOCTYPE html><html><head>");
    // First, before the title or anything else from the note.
    write!(out, "<meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\">").unwrap();
    out.push_str("<meta charset=\"utf-8\">");
    write!(out, "<title>{}</title>", escape(&doc.title.text)).unwrap();
    write!(out, "<style>{STYLE}</style></head><body>").unwrap();
    if !doc.title.text.is_empty() {
        write!(out, "<h1 class=\"title\">{}</h1>", escape(&doc.title.text)).unwrap();
    }
    blocks(&mut out, &doc.blocks, &cx);
    out.push_str("</body></html>");
    out
}

#[derive(Clone, Copy, PartialEq)]
enum List {
    Bullet,
    Ordered,
    Todo,
}

fn list_of(k: &BlockKind) -> Option<List> {
    match k {
        BlockKind::Bullet => Some(List::Bullet),
        BlockKind::Ordered => Some(List::Ordered),
        BlockKind::Todo { .. } => Some(List::Todo),
        _ => None,
    }
}

fn open_list(out: &mut String, l: List) {
    out.push_str(match l {
        List::Bullet => "<ul>",
        List::Ordered => "<ol>",
        List::Todo => "<ul class=\"todo\">",
    });
}

fn close_list(out: &mut String, l: List) {
    out.push_str(if l == List::Ordered { "</ol>" } else { "</ul>" });
}

/// Blocks in order; list items nest by depth into `<ul>`/`<ol>`.
fn blocks(out: &mut String, bs: &[Block], cx: &Cx) {
    // The open lists: (depth, kind).
    let mut open: Vec<(u8, List)> = Vec::new();
    for b in bs {
        let Some(l) = list_of(&b.kind) else {
            while let Some((_, l)) = open.pop() {
                out.push_str("</li>");
                close_list(out, l);
            }
            block(out, b, cx);
            continue;
        };
        // Close what's deeper, or the same depth of another kind.
        while let Some(&(d, k)) = open.last() {
            if d > b.depth || (d == b.depth && k != l) {
                out.push_str("</li>");
                close_list(out, k);
                open.pop();
            } else {
                break;
            }
        }
        match open.last() {
            Some(&(d, _)) if d == b.depth => out.push_str("</li>"),
            _ => {
                open_list(out, l);
                open.push((b.depth, l));
            }
        }
        out.push_str("<li");
        id_attr(out, b);
        out.push('>');
        if let BlockKind::Todo { done } = b.kind {
            out.push_str(if done { "\u{2611} " } else { "\u{2610} " });
        }
        out.push_str(&inline(&b.text, cx));
    }
    while let Some((_, l)) = open.pop() {
        out.push_str("</li>");
        close_list(out, l);
    }
}

fn id_attr(out: &mut String, b: &Block) {
    if let Some(a) = b.anchor.as_deref().filter(|a| crate::links::is_anchor(a)) {
        write!(out, " id=\"{}\"", escape(&anchor_id(a))).unwrap();
    }
}

fn align_style(a: Align) -> &'static str {
    match a {
        Align::Left => "",
        Align::Center => " style=\"text-align:center\"",
        Align::Right => " style=\"text-align:right\"",
        Align::Justify => " style=\"text-align:justify\"",
    }
}

fn block(out: &mut String, b: &Block, cx: &Cx) {
    let mut id = String::new();
    id_attr(&mut id, b);
    match &b.kind {
        BlockKind::Text => {
            write!(out, "<p{id}{}>{}</p>", align_style(b.align), inline(&b.text, cx)).unwrap();
        }
        BlockKind::Heading { level } => {
            let n = (*level).clamp(1, 6);
            // A block anchor wins; else the heading's own id.
            let id = if id.is_empty() { format!(" id=\"{}\"", escape(&cx.heading_id(&b.text.text))) } else { id };
            write!(out, "<h{n}{id}>{}</h{n}>", inline(&b.text, cx)).unwrap();
        }
        BlockKind::Code { lang } => {
            write!(out, "<pre{id}><code>").unwrap();
            let t = &b.text.text;
            #[cfg(feature = "highlight")]
            let colours = crate::highlight::highlight(t, lang.as_deref(), false);
            #[cfg(not(feature = "highlight"))]
            let colours: Option<Vec<(std::ops::Range<usize>, [u8; 3])>> = { let _ = lang; None };
            match colours {
                Some(spans) => {
                    for (r, [red, green, blue]) in spans {
                        write!(out, "<span style=\"color:#{red:02x}{green:02x}{blue:02x}\">{}</span>", escape(&t[r]))
                            .unwrap();
                    }
                }
                None => out.push_str(&escape(t)),
            }
            out.push_str("</code></pre>");
        }
        BlockKind::Quote => {
            write!(out, "<blockquote{id}>").unwrap();
            if !b.text.is_empty() {
                write!(out, "<p>{}</p>", inline(&b.text, cx)).unwrap();
            }
            blocks(out, &b.children, cx);
            out.push_str("</blockquote>");
        }
        BlockKind::Callout => {
            write!(out, "<div class=\"callout\"{id}>").unwrap();
            if !b.text.is_empty() {
                write!(out, "<p>{}</p>", inline(&b.text, cx)).unwrap();
            }
            blocks(out, &b.children, cx);
            out.push_str("</div>");
        }
        BlockKind::Columns => {
            // One after another, as on a narrow screen.
            write!(out, "<div{id}>").unwrap();
            blocks(out, &b.children, cx);
            out.push_str("</div>");
        }
        BlockKind::Divider => out.push_str("<hr>"),
        BlockKind::Image { src, alt, width } => {
            let alt = alt.as_deref().unwrap_or("");
            match (cx.opts.picture)(src).filter(|u| is_data_picture(u)) {
                Some(data) => {
                    let w = width.filter(|w| w.is_finite() && *w > 0.0).map(|w| format!(" style=\"width:{w:.0}px\"")).unwrap_or_default();
                    // Decoded before it's drawn: a print taken while a large
                    // photo still decodes leaves it out (export-pdf.md step 5).
                    write!(out, "<figure{id}><img src=\"{}\" alt=\"{}\"{w} decoding=\"sync\"></figure>", escape(&data), escape(alt)).unwrap();
                }
                None => {
                    // Never fetched: a web picture is its address, linked.
                    let what = if alt.is_empty() { "Picture" } else { alt };
                    write!(out, "<p class=\"stand-in\"{id}>[{}]", escape(what)).unwrap();
                    if let Some(u) = safe_web_href(src) {
                        write!(out, " <a href=\"{}\">{}</a>", escape(u), escape(u)).unwrap();
                    }
                    out.push_str("</p>");
                }
            }
        }
        BlockKind::File { name, .. } => {
            write!(out, "<p class=\"stand-in\"{id}>[File: {}]</p>", escape(name)).unwrap();
        }
        BlockKind::Audio { .. } => {
            let name = b.clip_name().unwrap_or("Recording");
            write!(out, "<p class=\"stand-in\"{id}>[Recording: {}]</p>", escape(name)).unwrap();
            if b.hidden_words() {
                write!(out, "<p>{}</p>", inline(&b.text, cx)).unwrap();
            }
        }
        BlockKind::Table(t) => table(out, t, &id, cx),
        BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } => unreachable!("lists are written by blocks"),
    }
}

/// A picture the page may show: a `data:` URI of a raster picture and
/// nothing else (not `svg+xml`: drawings come drawn, as PNG).
fn is_data_picture(u: &str) -> bool {
    ["png", "jpeg", "gif", "webp"]
        .iter()
        .any(|t| u.strip_prefix("data:image/").and_then(|r| r.strip_prefix(t)).is_some_and(|r| r.starts_with(";base64,") || r.starts_with(',')))
        && !u.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"')
}

fn table(out: &mut String, t: &Table, id: &str, cx: &Cx) {
    let cols = t.cols();
    if cols == 0 || t.rows.is_empty() {
        return;
    }
    write!(out, "<table{id}>").unwrap();
    let row = |out: &mut String, cells: &[crate::TableCell], tag: &str| {
        out.push_str("<tr>");
        for c in 0..cols {
            let text = cells.get(c).map(|c| inline(&c.text, cx)).unwrap_or_default();
            let a = align_style(t.col_aligns.get(c).copied().unwrap_or_default());
            write!(out, "<{tag}{a}>{text}</{tag}>").unwrap();
        }
        out.push_str("</tr>");
    };
    let mut rows = t.rows.iter();
    if t.header
        && let Some(h) = rows.next()
    {
        out.push_str("<thead>");
        row(out, h, "th");
        out.push_str("</thead>");
    }
    out.push_str("<tbody>");
    for r in rows {
        row(out, r, "td");
    }
    out.push_str("</tbody></table>");
}

/// A link mark's href on the page, or `None` for plain text.
fn href(url: &str, cx: &Cx) -> Option<String> {
    if let Some(link) = NoteLink::from_url(url) {
        if link.note.is_empty() {
            return fragment(&link).map(|f| format!("#{f}"));
        }
        // The caller's: checked like any other, a relative path allowed.
        return (cx.opts.note_href)(&link).filter(|h| safe_export_href(h, cx.opts.here));
    }
    safe_web_href(url).map(str::to_string)
}

/// The export's own link to another note (the plan makes these, never a
/// note): a relative path with an optional `#fragment` that stays inside
/// the export's folder from `here`, or a safe web address. No scheme, no
/// absolute path, no `\\`, no `%` (so no `%2e%2e`), and `..` only as many
/// times, at the start, as `here` is deep.
fn safe_export_href(h: &str, here: &str) -> bool {
    if safe_web_href(h).is_some() {
        return true;
    }
    let path = h.split('#').next().unwrap_or("");
    if path.is_empty()
        || path.starts_with('/')
        || path.contains(['\\', ':', '%'])
        || h.chars().any(|c| c.is_control())
    {
        return false;
    }
    let deep = here.split('/').count().saturating_sub(1);
    let mut up = 0;
    let mut down = false;
    for seg in path.split('/') {
        match seg {
            ".." if !down => up += 1,
            ".." | "." | "" => return false,
            _ => down = true,
        }
    }
    down && up <= deep
}

fn inline(rt: &RichText, cx: &Cx) -> String {
    let mut out = String::new();
    for (r, m) in rt.spans() {
        let text = &rt.text[r];
        let inner = match &m.inline {
            Some(Inline::Equation(src)) => format!("<code>{}</code>", escape(src)),
            Some(Inline::DocLink(_)) => continue,
            None => marked(&escape(text), m),
        };
        match m.link.as_deref().and_then(|u| href(u, cx)) {
            Some(h) => write!(out, "<a href=\"{}\">{inner}</a>", escape(&h)).unwrap(),
            None => out.push_str(&inner),
        }
    }
    out
}

fn marked(text: &str, m: &Marks) -> String {
    let mut s = text.to_string();
    if m.code {
        s = format!("<code>{s}</code>");
    }
    if m.bold {
        s = format!("<b>{s}</b>");
    }
    if m.italic {
        s = format!("<i>{s}</i>");
    }
    if m.underline {
        s = format!("<u>{s}</u>");
    }
    if m.strike {
        s = format!("<s>{s}</s>");
    }
    if let Some(c) = m.color {
        let [r, g, b] = [(c.0 >> 16) as u8, (c.0 >> 8) as u8, c.0 as u8];
        s = format!("<span style=\"color:#{r:02x}{g:02x}{b:02x}\">{s}</span>");
    }
    s
}

#[cfg(test)]
#[path = "html_tests.rs"]
mod tests;
