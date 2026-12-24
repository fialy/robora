//! Links between notes. A note link is a link mark on the text it shows
//! (the note's title, or an alias): `note:<slug>`, `note:<slug>#<heading>`
//! or `note:<slug>#^<anchor>`. In Markdown it's Obsidian's
//! `[[slug|shown]]` (`[[slug]]` when the text is the slug).

use crate::{Block, BlockId, BlockKind, DocId, Library, RichText};

/// What a link mark's URL starts with when it points at a note.
pub const PREFIX: &str = "note:";

/// A link to a note, a heading in it, or a block of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteLink {
    /// The note's slug (or, in text not yet resolved, its title). Empty:
    /// the note the link is in.
    pub note: String,
    pub heading: Option<String>,
    pub anchor: Option<String>,
}

impl NoteLink {
    pub fn note(slug: impl Into<String>) -> Self {
        NoteLink { note: slug.into(), heading: None, anchor: None }
    }

    /// The part after `[[` (and before `|`): `slug`, `slug#heading`,
    /// `slug#^anchor`.
    pub fn parse_target(t: &str) -> NoteLink {
        let t = t.trim();
        if let Some((n, a)) = t.split_once("#^") {
            return NoteLink { note: n.trim().into(), heading: None, anchor: Some(a.trim().into()) };
        }
        if let Some((n, h)) = t.split_once('#') {
            return NoteLink { note: n.trim().into(), heading: Some(h.trim().into()), anchor: None };
        }
        NoteLink::note(t)
    }

    /// As written inside `[[…]]`.
    pub fn target(&self) -> String {
        match (&self.heading, &self.anchor) {
            (_, Some(a)) => format!("{}#^{a}", self.note),
            (Some(h), None) => format!("{}#{h}", self.note),
            (None, None) => self.note.clone(),
        }
    }

    /// The link mark's URL.
    pub fn url(&self) -> String {
        format!("{PREFIX}{}", self.target())
    }

    /// A link mark's URL, if it's a note link.
    pub fn from_url(url: &str) -> Option<NoteLink> {
        url.strip_prefix(PREFIX).map(NoteLink::parse_target)
    }
}

/// `[[inner]]`'s parts: the target and the alias after `|`, if any.
/// `None` for what isn't a note link (empty, or with brackets inside).
pub fn parse_wiki(inner: &str) -> Option<(NoteLink, Option<String>)> {
    if inner.contains('[') || inner.contains(']') || inner.contains('\n') {
        return None;
    }
    let (target, alias) = match inner.split_once('|') {
        Some((t, a)) => (t, Some(a.trim().to_string()).filter(|a| !a.is_empty())),
        None => (inner, None),
    };
    let link = NoteLink::parse_target(target);
    if link.note.is_empty() && link.heading.is_none() && link.anchor.is_none() {
        return None;
    }
    Some((link, alias))
}

/// `[[…]]` as Markdown for a link showing `text`.
pub fn wiki_markdown(link: &NoteLink, text: &str) -> String {
    let target = link.target();
    if text == target { format!("[[{target}]]") } else { format!("[[{target}|{text}]]") }
}

/// Whether `s` can be an anchor read from ` ^anchor` (Obsidian's: letters,
/// digits and dashes).
pub fn is_anchor(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A block's text ending in ` ^anchor`: where that suffix starts (its
/// space) and the anchor.
pub fn trailing_anchor(text: &str) -> Option<(usize, &str)> {
    let t = text.trim_end_matches([' ', '\t']);
    let caret = t.rfind('^')?;
    let anchor = &t[caret + 1..];
    if !is_anchor(anchor) {
        return None;
    }
    let before = &t[..caret];
    let cut = before.trim_end_matches([' ', '\t']).len();
    // `^` must follow a space (or be the whole block), as Obsidian writes it.
    if cut == before.len() && cut != 0 {
        return None;
    }
    Some((cut, anchor))
}

/// The block's text without its ` ^anchor` suffix, marks kept.
pub fn strip_trailing_anchor(text: &RichText) -> Option<(RichText, String)> {
    let (cut, anchor) = trailing_anchor(&text.text)?;
    Some((text.slice(0..cut), anchor.to_string()))
}

/// A new anchor not among `taken`: six of [a-z0-9].
pub fn new_anchor(taken: &dyn Fn(&str) -> bool) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut x = now ^ SEQ.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed) ^ 0x2545_f491_4f6c_dd1d;
    loop {
        let mut s = String::with_capacity(6);
        for _ in 0..6 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let d = (x % 36) as u8;
            s.push(if d < 10 { (b'0' + d) as char } else { (b'a' + d - 10) as char });
        }
        if !taken(&s) {
            return s;
        }
    }
}

/// A block's anchor, made (unique among `blocks`) if it has none yet.
pub fn ensure_anchor(blocks: &mut [Block], index: usize) -> Option<String> {
    if let Some(a) = blocks.get(index)?.anchor.clone() {
        return Some(a);
    }
    let taken = |s: &str| blocks.iter().any(|b| b.anchor.as_deref() == Some(s));
    let a = new_anchor(&taken);
    blocks[index].anchor = Some(a.clone());
    Some(a)
}

/// The first words of `text`, at most `max` characters, cut at a word
/// (a block link's shown text).
pub fn first_words(text: &str, max: usize) -> String {
    let t = text.split('\n').find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if t.chars().count() <= max {
        return t.to_string();
    }
    let cut: String = t.chars().take(max).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > max / 3 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end_matches([' ', ',', ';', ':', '.']))
}

/// `[[…]]` written out as text in `s` (not `![[…]]` embeds): where each
/// is, brackets included, and what's inside.
pub fn plain_wiki_spans(s: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = s[from..].find("[[").map(|i| i + from) {
        let Some(len) = s[i + 2..].find("]]") else { break };
        let inner = &s[i + 2..i + 2 + len];
        let end = i + 2 + len + 2;
        if s[..i].ends_with('!') || inner.contains("[[") || inner.contains('\n') {
            from = i + 2;
            continue;
        }
        out.push((i..end, inner));
        from = end;
    }
    out
}

/// Every note a note's blocks link to, as (slug or title as written,
/// anchor or ""): link marks, and `[[…]]` still written as text outside
/// code. A link to the note itself (`[[#^a]]`) gets `own` as its slug.
pub fn doc_links(blocks: &[Block], own: &str) -> Vec<(String, String)> {
    fn walk(blocks: &[Block], own: &str, out: &mut Vec<(String, String)>) {
        for b in blocks {
            let mut push = |l: NoteLink| {
                let note = if l.note.is_empty() { own.to_string() } else { l.note };
                let item = (note, l.anchor.unwrap_or_default());
                if !out.contains(&item) {
                    out.push(item);
                }
            };
            if !matches!(b.kind, crate::BlockKind::Code { .. }) {
                for (r, m) in b.text.spans() {
                    if let Some(l) = m.link.as_deref().and_then(NoteLink::from_url) {
                        push(l);
                    } else if !m.code && m.link.is_none() {
                        for (_, inner) in plain_wiki_spans(&b.text.text[r]) {
                            if let Some((l, _)) = parse_wiki(inner) {
                                push(l);
                            }
                        }
                    }
                }
            }
            walk(&b.children, own, out);
        }
    }
    let mut out = Vec::new();
    walk(blocks, own, &mut out);
    out
}

/// Note links that show their target as written (`[[131a]]`,
/// `[[131a#^blk1]]`, `[[131a#Heading]]` read from Markdown) show the
/// note's title instead, where `title_of` knows it, as a pasted link does
/// (the app's `pasted_link`): to a block, the title; to a heading,
/// "Title › Heading". Links with an alias stay.
pub fn show_titles(blocks: &mut [Block], title_of: &dyn Fn(&str) -> Option<String>) {
    for b in blocks.iter_mut() {
        let hits: Vec<(std::ops::Range<usize>, String, crate::Marks)> = b
            .text
            .spans()
            .filter_map(|(r, m)| {
                let l = m.link.as_deref().and_then(NoteLink::from_url)?;
                if b.text.text[r.clone()] != l.target() {
                    return None;
                }
                let title = title_of(&l.note)?;
                let shown = match (&l.heading, &l.anchor) {
                    (Some(h), None) => format!("{title} \u{203A} {h}"),
                    _ => title,
                };
                Some((r, shown, m.clone()))
            })
            .collect();
        for (r, title, m) in hits.into_iter().rev() {
            let mut ins = RichText::default();
            ins.push(&title, m);
            b.text.replace(r, &ins);
        }
        show_titles(&mut b.children, title_of);
    }
}

/// The note links in a block's text: each link mark's target.
pub fn links_in(text: &RichText) -> Vec<NoteLink> {
    text.spans().filter_map(|(_, m)| m.link.as_deref().and_then(NoteLink::from_url)).collect()
}

/// A note's title as shown: its Markdown stripped, "Untitled" if empty.
pub fn shown_title(title: &str) -> String {
    let t = crate::format::markdown::strip_markdown(title);
    let t = t.trim();
    if t.is_empty() { "Untitled".to_string() } else { t.to_string() }
}

/// The note a link's target means: its slug, else a title as written
/// (case ignored), for `[[Title]]` text not yet converted.
pub fn resolve(lib: &Library, target: &str) -> Option<DocId> {
    if let Some(id) = lib.id_for_slug(target) {
        return Some(id);
    }
    let t = target.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    let mut stack: Vec<DocId> = lib.roots().to_vec();
    while let Some(id) = stack.pop() {
        stack.extend(lib.children(id).iter().copied());
        if lib.get(id).is_some_and(|d| shown_title(&d.title.text).to_lowercase() == t) {
            return Some(id);
        }
    }
    None
}

/// `resolve`'s title lookup built once, for many links in one pass (an
/// export): the same answers, from one walk in `resolve`'s order, where
/// the first note with a title is the one a link reaches.
pub struct TitleIndex {
    by_title: std::collections::HashMap<String, DocId>,
}

impl TitleIndex {
    pub fn new(lib: &Library) -> TitleIndex {
        let mut by_title = std::collections::HashMap::new();
        let mut stack: Vec<DocId> = lib.roots().to_vec();
        while let Some(id) = stack.pop() {
            stack.extend(lib.children(id).iter().copied());
            if let Some(d) = lib.get(id) {
                by_title.entry(shown_title(&d.title.text).to_lowercase()).or_insert(id);
            }
        }
        TitleIndex { by_title }
    }

    /// As `resolve(lib, target)`, for the library this was built from.
    pub fn resolve(&self, lib: &Library, target: &str) -> Option<DocId> {
        if let Some(id) = lib.id_for_slug(target) {
            return Some(id);
        }
        let t = target.trim().to_lowercase();
        if t.is_empty() {
            return None;
        }
        self.by_title.get(&t).copied()
    }
}

/// What "Copy Link to Note" puts on the clipboard: `[[Title]]` when that
/// title, pasted or typed, reaches exactly this note (`resolve`), else
/// `[[slug]]`, which always does (a title shared with another note, one
/// with brackets, `|` or `#` in it, or one that is some note's slug).
/// `None` for a note that isn't there.
pub fn note_link(lib: &Library, id: DocId) -> Option<String> {
    let slug = lib.slug(id)?;
    let title = shown_title(&lib.get(id)?.title.text);
    let plain = !title.contains(['[', ']', '|', '#', '\n']) && title.trim() == title;
    let t = title.to_lowercase();
    let mut same = 0;
    let mut stack: Vec<DocId> = lib.roots().to_vec();
    while let Some(n) = stack.pop() {
        stack.extend(lib.children(n).iter().copied());
        if lib.get(n).is_some_and(|d| shown_title(&d.title.text).to_lowercase() == t) {
            same += 1;
        }
    }
    let unique = plain && same == 1 && lib.id_for_slug(&title).is_none() && resolve(lib, &title) == Some(id);
    Some(if unique { format!("[[{title}]]") } else { format!("[[{slug}]]") })
}

/// A note's links to `slug` (its blocks, as backlinks to show).
#[derive(Clone, Debug, PartialEq)]
pub struct Backlink {
    pub doc: DocId,
    pub title: String,
    pub block: BlockId,
    /// The block's text, shortened.
    pub line: String,
}

/// The notes that link to note `id`, each block that does once.
pub fn backlinks(lib: &Library, id: DocId) -> Vec<Backlink> {
    let Some(slug) = lib.slug(id).map(str::to_string) else { return Vec::new() };
    let title_l = lib.get(id).map(|d| shown_title(&d.title.text).to_lowercase()).unwrap_or_default();
    let mut out = Vec::new();
    let mut stack: Vec<DocId> = lib.roots().to_vec();
    while let Some(from) = stack.pop() {
        stack.extend(lib.children(from).iter().copied());
        if from == id {
            continue;
        }
        let Some(doc) = lib.get(from) else { continue };
        fn walk(blocks: &[Block], slug: &str, title_l: &str, hit: &mut dyn FnMut(&Block)) {
            for b in blocks {
                let to_it = |l: NoteLink| l.note == slug || l.note.to_lowercase() == title_l;
                let marked = b.text.spans().any(|(_, m)| m.link.as_deref().and_then(NoteLink::from_url).is_some_and(to_it));
                let written = b.text.text.contains("[[")
                    && plain_wiki_spans(&b.text.text).into_iter().any(|(_, i)| parse_wiki(i).is_some_and(|(l, _)| to_it(l)));
                if marked || written {
                    hit(b);
                }
                walk(&b.children, slug, title_l, hit);
            }
        }
        let title = shown_title(&doc.title.text);
        walk(&doc.blocks, &slug, &title_l, &mut |b: &Block| {
            out.push(Backlink { doc: from, title: title.clone(), block: b.id, line: first_words(&b.text.text, 140) });
        });
    }
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then(a.doc.0.cmp(&b.doc.0)));
    out
}

/// Web addresses written out in `text` (`https://…`, `http://…`), without
/// the punctuation that closes the sentence or the brackets around them.
/// Not in inline code, nor where there's a link already. Only found, to be
/// drawn and opened: the text stays as it is.
pub fn web_addresses(text: &RichText) -> Vec<std::ops::Range<usize>> {
    let t = text.text.as_str();
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    // Each part of the text is looked at once, whatever is in it: this runs
    // as the note is drawn.
    let mut seen = 0;
    let runs: Vec<(std::ops::Range<usize>, bool)> = text.spans().map(|(r, m)| (r, m.code || m.link.is_some())).collect();
    let mut run = 0;
    for (colon, _) in t.match_indices("://") {
        let scheme = |s: &str| {
            let from = colon.checked_sub(s.len())?;
            t.get(from..colon).filter(|w| w.eq_ignore_ascii_case(s)).map(|_| from)
        };
        let Some(start) = scheme("https").or_else(|| scheme("http")) else { continue };
        let host = colon + 3;
        if start < seen || t[..start].ends_with(char::is_alphanumeric) || !t[host..].starts_with(char::is_alphanumeric) {
            continue;
        }
        let whole = &t[host..host + t[host..].find(ends_address).unwrap_or(t.len() - host)];
        seen = host + whole.len();
        let end = host + without_closing(whole).len();
        while runs.get(run).is_some_and(|(r, _)| r.end <= start) {
            run += 1;
        }
        if runs[run..].iter().take_while(|(r, _)| r.start < end).any(|(_, taken)| *taken) {
            continue;
        }
        out.push(start..end);
    }
    out
}

/// A character no address goes on after: a space, a quote or an angle
/// bracket around it, and the invisible ones that could hide where it
/// really goes.
fn ends_address(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '`' | '\u{201c}' | '\u{201d}' | '\u{ab}' | '\u{bb}')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// `rest` without what closes the sentence after it: punctuation, and a
/// bracket that wasn't opened in it.
fn without_closing(mut rest: &str) -> &str {
    // How many more of each bracket close than open.
    let mut over = [0isize; 3];
    for b in rest.bytes() {
        if let Some(i) = b"([{".iter().position(|&o| o == b) {
            over[i] -= 1;
        } else if let Some(i) = b")]}".iter().position(|&c| c == b) {
            over[i] += 1;
        }
    }
    while let Some(c) = rest.chars().next_back() {
        match c {
            ')' | ']' | '}' => {
                let i = ")]}".find(c).unwrap_or(0);
                if over[i] <= 0 {
                    break;
                }
                over[i] -= 1;
            }
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '\u{2019}' | '\u{2026}' => {}
            _ => break,
        }
        rest = &rest[..rest.len() - c.len_utf8()];
    }
    rest
}

/// The longest link target that's followed, in bytes.
pub const MAX_TARGET: usize = 2048;

/// What a click on a link's target does (link-schemes.md): only web,
/// mail, phone and note links open; a file only as an attachment, through
/// the files folder's checks; anything else is refused and shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An empty target: nothing happens.
    Nothing,
    /// A note link, as `[[…]]` has it (`slug`, `slug#heading`, `#^id`); an
    /// empty note part is the note the link is in.
    Note(String),
    /// https, http, mailto or tel: the system opens it.
    System,
    /// A bare one-component name: an attachment, if the files folder has
    /// a file by that name.
    File(String),
    /// A `file:` URL's path, decoded: an attachment only if it's a file in
    /// the files folder. Only `file:///path` and `file://localhost/path`;
    /// the one-slash `file:/path` is refused.
    FileUrl(String),
    /// Anything else: not opened.
    Refused,
}

/// `t`, as a click would follow it.
pub fn target(t: &str) -> Target {
    let t = t.trim();
    if t.is_empty() {
        return Target::Nothing;
    }
    // Too long, or a control character anywhere in it.
    if t.len() > MAX_TARGET || t.chars().any(|c| c.is_control()) {
        return Target::Refused;
    }
    // The scheme: letters, digits, `+`, `-`, `.`, from a letter, to `:`.
    let scheme = t.split_once(':').map(|(s, _)| s).filter(|s| {
        let mut c = s.chars();
        c.next().is_some_and(|c| c.is_ascii_alphabetic()) && c.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let Some(scheme) = scheme else {
        if t.starts_with('#') {
            return Target::Note(t.to_string());
        }
        // One plain name, no hidden or parent one.
        if t.starts_with('.') || t.contains(['/', '\\']) {
            return Target::Refused;
        }
        return Target::File(t.to_string());
    };
    let rest = &t[scheme.len() + 1..];
    match scheme.to_ascii_lowercase().as_str() {
        "note" => Target::Note(rest.to_string()),
        "https" | "http" | "mailto" | "tel" => Target::System,
        "file" => {
            let path = rest.strip_prefix("//").and_then(|r| r.strip_prefix("localhost").or(Some(r))).filter(|p| p.starts_with('/'));
            match path.and_then(percent_decoded) {
                Some(p) => Target::FileUrl(p),
                None => Target::Refused,
            }
        }
        _ => Target::Refused,
    }
}

/// `%XX` decoded, as UTF-8; `None` if it isn't.
fn percent_decoded(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether `t` opens as a web, mail, phone or note link.
pub fn safe_target(t: &str) -> bool {
    matches!(target(t), Target::System | Target::Note(_))
}

/// The longest new link target a save keeps, in bytes: a guard, not a
/// rule (real web addresses run long; the click side has its own limit).
pub const MAX_SAVED_TARGET: usize = 64 * 1024;

/// What a save does with a link target it hasn't stored before
/// (link-schemes.md part 4). Only what's plainly dangerous is refused:
/// links in notes already, of any kind, are never changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveCheck {
    Keep,
    /// Saved as its words, with no link.
    Refuse,
    /// A `file:` URL's decoded path: kept only if it's an attachment, a
    /// file in the library's files folder (the caller checks).
    FileUrl(String),
}

/// `t`, as a save would keep it.
pub fn save_check(t: &str) -> SaveCheck {
    if t.len() > MAX_SAVED_TARGET {
        return SaveCheck::Refuse;
    }
    // Read as a URL parser reads it (browsers, WebKit): tab, LF and CR
    // dropped anywhere, C0 controls and spaces trimmed at both ends. So
    // `java\tscript:` or `\u{1}javascript:` is the script it opens as.
    let cleaned: String = t.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    let t = cleaned.trim_matches(|c: char| c <= ' ');
    let Some((scheme, rest)) = t.split_once(':') else { return SaveCheck::Keep };
    match scheme.to_ascii_lowercase().as_str() {
        "javascript" | "vbscript" | "data" => SaveCheck::Refuse,
        // The click side's reading of `file:`, minus its length limit.
        "file" => match rest.strip_prefix("//").and_then(|r| r.strip_prefix("localhost").or(Some(r))).filter(|p| p.starts_with('/')).and_then(percent_decoded) {
            Some(p) => SaveCheck::FileUrl(p),
            None => SaveCheck::Refuse,
        },
        _ => SaveCheck::Keep,
    }
}

/// Every link target in `blocks` (their children and table cells too).
pub fn link_targets(blocks: &[Block]) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    each_text(blocks, &mut |t| out.extend(t.spans().filter_map(|(_, m)| m.link.clone())));
    out
}

/// Links whose target `refuse` says no to become plain words; the targets
/// taken off, in order.
pub fn unlink(blocks: &mut [Block], refuse: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut gone = Vec::new();
    each_text_mut(blocks, &mut |t| {
        let mut changed = false;
        for r in &mut t.runs {
            if r.marks.link.as_deref().is_some_and(refuse) {
                gone.extend(r.marks.link.take());
                changed = true;
            }
        }
        if changed {
            // Neighbours with the same marks become one run again.
            let mut out: Vec<crate::Run> = Vec::with_capacity(t.runs.len());
            for r in t.runs.drain(..) {
                match out.last_mut() {
                    Some(last) if last.marks == r.marks => last.len += r.len,
                    _ => out.push(r),
                }
            }
            t.runs = out;
        }
    });
    gone
}

fn each_text(blocks: &[Block], f: &mut dyn FnMut(&RichText)) {
    for b in blocks {
        f(&b.text);
        if let BlockKind::Table(t) = &b.kind {
            t.rows.iter().flatten().for_each(|c| f(&c.text));
        }
        each_text(&b.children, f);
    }
}

fn each_text_mut(blocks: &mut [Block], f: &mut dyn FnMut(&mut RichText)) {
    for b in blocks {
        f(&mut b.text);
        if let BlockKind::Table(t) = &mut b.kind {
            t.rows.iter_mut().flatten().for_each(|c| f(&mut c.text));
        }
        each_text_mut(&mut b.children, f);
    }
}

#[cfg(test)]
#[path = "link_target_tests.rs"]
mod link_target_tests;

#[cfg(test)]
#[path = "link_save_tests.rs"]
mod link_save_tests;

#[cfg(test)]
#[path = "web_address_tests.rs"]
mod web_address_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The export's index answers every link as `resolve` does: titles
    /// shared at different depths and roots, case, spaces, a title that's
    /// another note's slug, Untitled, and none.
    #[test]
    fn the_title_index_answers_as_resolve_does() {
        let mut lib = Library::new();
        let a = lib.create_note("Biology", None).unwrap();
        let b = lib.create_note("Chemistry", None).unwrap();
        let cells = lib.create_note("Cells", Some(a)).unwrap();
        lib.create_note("cells", Some(b)).unwrap();
        lib.create_note("CELLS", Some(cells)).unwrap();
        lib.create_note("Biology", Some(b)).unwrap();
        let slug = lib.slug(cells).unwrap().to_string();
        lib.create_note(&slug, Some(a)).unwrap();
        lib.create_note("", Some(cells)).unwrap();
        lib.create_note("", None).unwrap();
        lib.create_note("  Spaced  ", Some(b)).unwrap();
        let index = TitleIndex::new(&lib);
        let mut targets: Vec<String> = ["", "  ", "untitled", "Untitled", "nothing", "Spaced", "  spaced  "].map(String::from).to_vec();
        let mut stack: Vec<DocId> = lib.roots().to_vec();
        while let Some(id) = stack.pop() {
            stack.extend(lib.children(id).iter().copied());
            let t = shown_title(&lib.get(id).unwrap().title.text).to_string();
            targets.extend([t.clone(), t.to_uppercase(), format!(" {t} "), lib.slug(id).unwrap().to_string()]);
        }
        for t in &targets {
            assert_eq!(index.resolve(&lib, t), resolve(&lib, t), "{t:?}");
        }
        assert!(resolve(&lib, "cells").is_some() && resolve(&lib, "Biology").is_some());
    }

    #[test]
    fn a_note_s_link_is_its_title_only_when_that_reaches_just_it() {
        let mut lib = Library::new();
        let a = lib.create_note("Stoicism", None).unwrap();
        let child = lib.create_note("Notes", Some(a)).unwrap();
        let other = lib.create_note("notes", None).unwrap();
        let odd = lib.create_note("A [b] | c # d", None).unwrap();
        let blank = lib.create_note("", None).unwrap();
        assert_eq!(note_link(&lib, a).as_deref(), Some("[[Stoicism]]"));
        assert_eq!(resolve(&lib, "Stoicism"), Some(a), "and that reaches it");
        for id in [child, other, odd] {
            let l = note_link(&lib, id).unwrap();
            assert_eq!(l, format!("[[{}]]", lib.slug(id).unwrap()), "{l}");
            assert_eq!(resolve(&lib, &l[2..l.len() - 2]), Some(id));
        }
        // Untitled: shown as "Untitled", which no link of that text reaches.
        let l = note_link(&lib, blank).unwrap();
        assert_eq!(resolve(&lib, &l[2..l.len() - 2]), Some(blank), "{l}");
        assert_eq!(note_link(&lib, DocId(999_999)), None);
    }

    #[test]
    fn targets_parse_and_print_back() {
        for t in ["131a", "131a#Some heading", "131a#^ab12cd", "The Book of Low Tides#^4a91c7"] {
            assert_eq!(NoteLink::parse_target(t).target(), t);
            let url = NoteLink::parse_target(t).url();
            assert_eq!(NoteLink::from_url(&url).unwrap().target(), t);
        }
        assert_eq!(NoteLink::parse_target("a#^b").anchor.as_deref(), Some("b"));
        assert_eq!(NoteLink::parse_target("a#b").heading.as_deref(), Some("b"));
        assert!(NoteLink::from_url("https://x").is_none());
    }

    #[test]
    fn wiki_insides() {
        let (l, a) = parse_wiki("131a|the alias").unwrap();
        assert_eq!((l.note.as_str(), a.as_deref()), ("131a", Some("the alias")));
        assert_eq!(parse_wiki("131a").unwrap().1, None);
        assert!(parse_wiki("").is_none());
        assert!(parse_wiki("a[b").is_none());
        let (l, _) = parse_wiki("#^abc").unwrap();
        assert_eq!((l.note.as_str(), l.anchor.as_deref()), ("", Some("abc")), "a block of this note");
        assert_eq!(wiki_markdown(&NoteLink::note("131a"), "131a"), "[[131a]]");
        assert_eq!(wiki_markdown(&NoteLink::note("131a"), "Title"), "[[131a|Title]]");
    }

    #[test]
    fn anchors_at_the_end_of_a_block() {
        assert_eq!(trailing_anchor("text ^ab12cd"), Some((4, "ab12cd")));
        assert_eq!(trailing_anchor("text   ^nose-check-01  "), Some((4, "nose-check-01")));
        assert_eq!(trailing_anchor("^solo"), Some((0, "solo")));
        assert_eq!(trailing_anchor("x^2"), None, "not after a space");
        assert_eq!(trailing_anchor("Repetition (^0, ^1, ^-1)."), None);
        assert_eq!(trailing_anchor("a ^"), None);
        let rt = RichText::plain("café ^q1w2e3");
        let (t, a) = strip_trailing_anchor(&rt).unwrap();
        assert_eq!((t.text.as_str(), a.as_str()), ("café", "q1w2e3"));
    }

    #[test]
    fn new_anchors_are_six_and_unique() {
        let a = new_anchor(&|_| false);
        assert_eq!(a.len(), 6);
        assert!(a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        let mut blocks = vec![Block::new(crate::BlockId(1), crate::BlockKind::Text), Block::new(crate::BlockId(2), crate::BlockKind::Text)];
        let x = ensure_anchor(&mut blocks, 0).unwrap();
        assert_eq!(ensure_anchor(&mut blocks, 0).unwrap(), x, "kept");
        let y = ensure_anchor(&mut blocks, 1).unwrap();
        assert_ne!(x, y);
    }

    #[test]
    fn plain_spans_skip_embeds() {
        let s = "a [[x]] b ![[pic.png]] [[y|Y]] [[open";
        let got: Vec<_> = plain_wiki_spans(s).into_iter().map(|(r, i)| (&s[r], i)).collect();
        assert_eq!(got, [("[[x]]", "x"), ("[[y|Y]]", "y|Y")]);
    }

    #[test]
    fn a_notes_links_from_marks_and_text() {
        let mut b = Block::new(crate::BlockId(1), crate::BlockKind::Text);
        b.text = RichText::plain("see [[old]] and ");
        b.text.push("T", crate::Marks { link: Some("note:131a#^ab12cd".into()), ..Default::default() });
        b.text.push(" and ", Default::default());
        b.text.push("[[in code]]", crate::Marks { code: true, ..Default::default() });
        b.text.push("me", crate::Marks { link: Some("note:#^zz".into()), ..Default::default() });
        let mut code = Block::new(crate::BlockId(2), crate::BlockKind::Code { lang: None });
        code.text = RichText::plain("[[not a link]]");
        let got = doc_links(&[b, code], "self");
        assert_eq!(got, [("old".into(), "".into()), ("131a".into(), "ab12cd".into()), ("self".into(), "zz".into())]);
    }

    #[test]
    fn first_words_cut_at_a_word() {
        assert_eq!(first_words("short", 60), "short");
        assert_eq!(first_words("\n  second line first", 60), "second line first");
        let long = "the quick brown fox jumps over the lazy dog and keeps on running far away";
        let w = first_words(long, 30);
        assert!(w.ends_with('…') && w.chars().count() <= 31, "{w}");
        assert!(long.starts_with(w.trim_end_matches('…')));
    }
}

#[cfg(test)]
mod show_titles_tests {
    use super::*;

    /// A link to a block or a heading written as its target (the AI's
    /// `[[slug#^blk1]]`) shows the note's title, as a pasted one does
    /// (`pasted_link`): "Title" for a block, "Title › heading" for a
    /// heading; an alias stays; an unknown note stays as written.
    #[test]
    fn block_and_heading_links_show_the_title() {
        let mut blocks = crate::format::markdown::from_markdown(
            "[[abc]] [[abc#^blk1]] [[abc#Far heading]] [[abc#^blk1|mine]] [[zzz#^q]]",
        );
        let title_of = |s: &str| (s == "abc").then(|| "Target".to_string());
        show_titles(&mut blocks, &title_of);
        let shown: Vec<String> = blocks[0].text.spans().filter(|(_, m)| m.link.is_some()).map(|(r, _)| blocks[0].text.text[r].to_string()).collect();
        assert_eq!(shown, ["Target", "Target", "Target \u{203A} Far heading", "mine", "zzz#^q"]);
        // The links themselves are as written.
        let urls: Vec<String> = links_in(&blocks[0].text).iter().map(|l| l.target()).collect();
        assert_eq!(urls, ["abc", "abc#^blk1", "abc#Far heading", "abc#^blk1", "zzz#^q"]);
    }
}
