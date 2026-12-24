//! What the AI may see and change (`docs/design/ai-control.md` §3).
//!
//! - **Trust:** what the assistant may change without asking. A delete
//!   asks at every level.
//! - **Hands off:** the AI reads the note but doesn't change it.
//! - **Locked:** the AI can't read or change the note; to the AI it
//!   doesn't exist ("no such note"), and links to it in other notes show
//!   as `[[link not shown N]]`, as a link to a note that isn't there does
//!   (`AiAccess::unseen`), put back when the AI writes the note.
//!
//! Plain rules on `DocId`s, no storage: the app keeps the sets (by note
//! uid) and builds an [`AiAccess`] from them for each call.

use crate::{DocId, Library, RichText, links};
use std::collections::HashSet;

/// Said in place of the open note when it's locked.
pub const LOCKED_OPEN: &str = "The open note is locked from you: you can't see or change it. Don't guess what's in it.";

/// What the assistant may change (Settings › AI). Deletes always ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trust {
    /// Nothing: it reads, navigates and shows.
    ReadOnly,
    /// Every change asks first.
    AskEach,
    /// Edits go ahead, deletes ask (the owner's default).
    #[default]
    EditsAllowed,
}

impl Trust {
    /// As kept in settings.
    pub fn key(self) -> &'static str {
        match self {
            Trust::ReadOnly => "read_only",
            Trust::AskEach => "ask",
            Trust::EditsAllowed => "edits",
        }
    }

    pub fn from_key(s: &str) -> Option<Trust> {
        [Trust::ReadOnly, Trust::AskEach, Trust::EditsAllowed].into_iter().find(|t| t.key() == s)
    }
}

/// What a call does, for the trust check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Read,
    Navigate,
    Show,
    Edit,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Ask the user first; go ahead only on their yes.
    Ask,
    Refuse(Refusal),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A locked note: answered exactly as for a note that doesn't exist.
    NoSuchNote,
    /// This note is hands-off.
    HandsOff(DocId),
    /// The trust level lets the assistant change nothing.
    ReadOnly,
}

/// The trust level and the per-note marks, for one call.
#[derive(Clone, Debug, Default)]
pub struct AiAccess {
    pub trust: Trust,
    locked: HashSet<DocId>,
    hands_off: HashSet<DocId>,
}

impl AiAccess {
    pub fn new(trust: Trust, locked: impl IntoIterator<Item = DocId>, hands_off: impl IntoIterator<Item = DocId>) -> Self {
        AiAccess { trust, locked: locked.into_iter().collect(), hands_off: hands_off.into_iter().collect() }
    }

    pub fn is_locked(&self, id: DocId) -> bool {
        self.locked.contains(&id)
    }

    pub fn is_hands_off(&self, id: DocId) -> bool {
        self.hands_off.contains(&id)
    }

    /// Whether the AI may know the note exists.
    pub fn visible(&self, id: DocId) -> bool {
        !self.is_locked(id)
    }

    /// May a call with `effect` on `notes` go ahead? For a new note, pass
    /// its parent; for a move, the note and its new parent.
    pub fn check(&self, effect: Effect, notes: &[DocId]) -> Decision {
        if notes.iter().any(|&id| self.is_locked(id)) {
            return Decision::Refuse(Refusal::NoSuchNote);
        }
        match effect {
            Effect::Read | Effect::Navigate | Effect::Show => Decision::Allow,
            Effect::Edit | Effect::Delete => {
                if let Some(&id) = notes.iter().find(|&&id| self.is_hands_off(id)) {
                    return Decision::Refuse(Refusal::HandsOff(id));
                }
                match (self.trust, effect) {
                    (Trust::ReadOnly, _) => Decision::Refuse(Refusal::ReadOnly),
                    (_, Effect::Delete) | (Trust::AskEach, _) => Decision::Ask,
                    (Trust::EditsAllowed, _) => Decision::Allow,
                }
            }
        }
    }

    /// The note's parent as the AI may see it: none when it's locked.
    pub fn visible_parent(&self, lib: &Library, id: DocId) -> Option<DocId> {
        lib.parent(id).filter(|&p| self.visible(p))
    }

    /// A note made under `parent` starts locked when its parent is.
    pub fn child_starts_locked(&self, parent: Option<DocId>) -> bool {
        parent.is_some_and(|p| self.is_locked(p))
    }

    /// What a link's target (a slug, or a title as written) is to the AI
    /// when it may not see it: a locked note, or no note at all. Both read
    /// the same (`[[link not shown N]]`, "a link not shown"), so a guessed
    /// old slug written and read back never tells a locked note from a
    /// missing one (locked-slug-reads-as-missing.md). `None`: a note it
    /// may see, or a file's name (a picture, an attachment), as before.
    pub fn unseen(&self, lib: &Library, target: &str) -> Option<Unseen> {
        // In a table the writer escapes an alias's `|` (`[[slug\|words]]`),
        // so the Markdown's target ends in that `\`.
        let target = target.strip_suffix('\\').unwrap_or(target);
        match links::resolve(lib, target) {
            Some(id) if self.is_locked(id) => Some(Unseen::Note(id)),
            Some(_) => None,
            None if names_a_file(target) => None,
            None => Some(Unseen::Missing(target.trim().to_lowercase())),
        }
    }

    /// Whether a link's target is one the AI may not see (`unseen`).
    pub fn unseen_target(&self, lib: &Library, target: &str) -> bool {
        self.unseen(lib, target).is_some()
    }

    /// `blocks` as the AI may read them, before any Markdown is made of
    /// them: every link to a locked note (a link mark, or `[[…]]` typed as
    /// text) becomes the link `[[link not shown N]]`, in nested blocks, table
    /// cells and callouts too, `map` keeping what each stood for so a
    /// write puts it back as it was written. A copy; the note isn't
    /// changed. (Text-level redaction can't do this: the writer escapes a
    /// cell's `|` and typed brackets, and drops a callout's marks.)
    pub fn for_ai(&self, lib: &Library, blocks: &[crate::Block], map: &mut LockedLinks) -> Vec<crate::Block> {
        blocks
            .iter()
            .map(|b| {
                let mut b = b.clone();
                let raw = matches!(b.kind, crate::BlockKind::Callout);
                b.text = self.text_for_ai(lib, &b.text, if raw { Where::Raw } else { Where::Run }, map);
                if let crate::BlockKind::Table(t) = &mut b.kind {
                    for c in t.rows.iter_mut().flatten() {
                        c.text = self.text_for_ai(lib, &c.text, Where::Cell, map);
                    }
                }
                b.children = self.for_ai(lib, &b.children, map);
                b
            })
            .collect()
    }

    /// A note's body (its title left out: given on its own) as Markdown
    /// the AI may read: through [`Self::for_ai`], then the redactor for
    /// anything left. Every channel that hands the AI a note uses this.
    pub fn body_for_ai(&self, lib: &Library, doc: &crate::Document, map: &mut LockedLinks) -> String {
        let shown = crate::Document { title: RichText::default(), blocks: self.for_ai(lib, &doc.blocks, map), ..doc.clone() };
        map.redact(&crate::format::markdown::to_markdown(&shown), &|t| self.unseen(lib, t))
    }

    fn text_for_ai(&self, lib: &Library, t: &RichText, at: Where, map: &mut LockedLinks) -> RichText {
        // Neighbouring runs of one note link are one link, as the writer
        // merges them.
        let mut spans: Vec<(std::ops::Range<usize>, crate::Marks)> = Vec::new();
        for (r, m) in t.spans() {
            if let Some(last) = spans.last_mut()
                && m.link.is_some()
                && last.1.link == m.link
            {
                last.0.end = r.end;
                continue;
            }
            spans.push((r, m.clone()));
        }
        if !spans.iter().any(|(r, m)| self.span_is_locked(lib, &t.text[r.clone()], m)) {
            return t.clone();
        }
        let mut out = RichText::default();
        let placeholder = |out: &mut RichText, p: String, marks: &crate::Marks| match at {
            Where::Raw => out.push(&format!("[[{p}]]"), crate::Marks::default()),
            _ => {
                let mut m = marks.clone();
                m.link = Some(links::NoteLink::parse_target(&p).url());
                out.push(&p, m)
            }
        };
        let in_cell = |s: String| if matches!(at, Where::Cell) { s.replace('|', r"\|") } else { s };
        for (r, marks) in spans {
            let seg = &t.text[r];
            let note = marks.link.as_deref().and_then(links::NoteLink::from_url);
            if let Some(link) = note {
                match (!link.note.is_empty()).then(|| self.unseen(lib, &link.note)).flatten() {
                    Some(id) => {
                        let core = seg.trim();
                        let lead = &seg[..seg.len() - seg.trim_start().len()];
                        let tail = &seg[seg.trim_end().len()..];
                        let mut plain = marks.clone();
                        plain.link = None;
                        out.push(lead, plain.clone());
                        let original = match at {
                            Where::Raw => core.to_string(),
                            _ => in_cell(links::wiki_markdown(&link, &core.replace(']', ")"))),
                        };
                        placeholder(&mut out, map.placeholder(id, &original), &marks);
                        out.push(tail, plain);
                    }
                    None => out.push(seg, marks),
                }
                continue;
            }
            if marks.code || marks.link.is_some() {
                out.push(seg, marks);
                continue;
            }
            let mut last = 0;
            for (wr, inner) in wiki_spans(seg) {
                let Some(id) = links::parse_wiki(inner).and_then(|(l, _)| (!l.note.is_empty()).then(|| self.unseen(lib, &l.note)).flatten()) else { continue };
                out.push(&seg[last..wr.start], marks.clone());
                let typed = &seg[wr.clone()];
                let original = match at {
                    Where::Raw => typed.to_string(),
                    _ => in_cell(crate::format::markdown::plain_markdown(typed)),
                };
                placeholder(&mut out, map.placeholder(id, &original), &marks);
                last = wr.end;
            }
            out.push(&seg[last..], marks);
        }
        out
    }

    fn span_is_locked(&self, lib: &Library, seg: &str, m: &crate::Marks) -> bool {
        match m.link.as_deref() {
            Some(u) => links::NoteLink::from_url(u).is_some_and(|l| !l.note.is_empty() && self.unseen_target(lib, &l.note)),
            None if m.code => false,
            None => wiki_spans(seg).iter().any(|(_, i)| links::parse_wiki(i).is_some_and(|(l, _)| !l.note.is_empty() && self.unseen_target(lib, &l.note))),
        }
    }

    /// The part `range` of a block's text as the AI may see it (a
    /// selection): as [`Self::plain_text`], and a `[[…]]` typed out to a
    /// locked note only partly inside `range` reads "locked note" too, so
    /// no part of its words or slug goes.
    pub fn plain_text_in(&self, lib: &Library, text: &RichText, range: std::ops::Range<usize>) -> String {
        let r = range.start.min(text.text.len())..range.end.min(text.text.len());
        let locked = |t: &str| self.unseen_target(lib, t);
        let typed: Vec<std::ops::Range<usize>> = wiki_spans(&text.text)
            .into_iter()
            .filter(|(_, inner)| links::parse_wiki(inner).is_some_and(|(l, _)| !l.note.is_empty() && locked(&l.note)))
            .map(|(w, _)| w)
            .collect();
        let mut said = vec![false; typed.len()];
        let mut out = String::new();
        for (sr, m) in text.spans() {
            let (s, e) = (sr.start.max(r.start), sr.end.min(r.end));
            if s >= e {
                continue;
            }
            if m.link.as_deref().and_then(links::NoteLink::from_url).is_some_and(|l| !l.note.is_empty() && locked(&l.note)) {
                out.push_str(UNSEEN_WORDS);
                continue;
            }
            let mut i = s;
            while i < e {
                if let Some(k) = typed.iter().position(|t| t.start <= i && i < t.end) {
                    if !said[k] {
                        said[k] = true;
                        out.push_str(UNSEEN_WORDS);
                    }
                    i = typed[k].end.min(e);
                } else {
                    let next = typed.iter().map(|t| t.start).filter(|&x| x > i).min().unwrap_or(e).min(e);
                    out.push_str(&text.text[i..next]);
                    i = next;
                }
            }
        }
        out
    }

    /// A block's text as the AI may see it (to search in, or to quote):
    /// a link to a locked note shows "locked note" in place of what it
    /// shows (its title, or an alias), and so does `[[…]]` written out.
    pub fn plain_text(&self, lib: &Library, text: &RichText) -> String {
        let locked = |t: &str| self.unseen_target(lib, t);
        let mut out = String::with_capacity(text.text.len());
        for (r, m) in text.spans() {
            let to_locked = m.link.as_deref().and_then(links::NoteLink::from_url).is_some_and(|l| !l.note.is_empty() && locked(&l.note));
            out.push_str(if to_locked { UNSEEN_WORDS } else { &text.text[r] });
        }
        let mut res = String::with_capacity(out.len());
        let mut last = 0;
        for (r, inner) in wiki_spans(&out) {
            if links::parse_wiki(inner).is_some_and(|(l, _)| !l.note.is_empty() && locked(&l.note)) {
                res.push_str(&out[last..r.start]);
                res.push_str(UNSEEN_WORDS);
                last = r.end;
            }
        }
        res.push_str(&out[last..]);
        res
    }
}

/// A link's target the AI may not see: a locked note, or none (its target
/// as `resolve` compares it, trimmed and lower case).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unseen {
    Note(DocId),
    Missing(String),
}

/// A target that names a file rather than a note (`![[photo.png]]`,
/// `[[paper.pdf]]`): never a note, so never a link not shown.
fn names_a_file(target: &str) -> bool {
    const FILES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "heic", "pdf", "m4a", "mp3", "wav", "mp4", "mov"];
    let name = target.split(['#', '|']).next().unwrap_or("").trim();
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && FILES.contains(&ext.to_ascii_lowercase().as_str()))
}

/// The words a link not shown reads as in plain text (search, selections).
pub const UNSEEN_WORDS: &str = "a link not shown";

/// `id` and every note under it ("Lock this and everything under it").
pub fn with_descendants(lib: &Library, id: DocId) -> Vec<DocId> {
    let mut out = Vec::new();
    let mut stack = vec![id];
    while let Some(d) = stack.pop() {
        if !lib.contains(d) {
            continue;
        }
        out.push(d);
        stack.extend(lib.children(d).iter().rev().copied());
    }
    out
}

/// Links not shown (to locked notes, or to none) in the Markdown a chat has
/// been shown, by number: one number per target (`notes[0]` is
/// `[[link not shown 1]]`), and each other form of a link to it (an alias,
/// a heading) a second number under it: `[[link not shown 1-2]]`, so a
/// write gives each back as it was.
/// One per chat, so the numbers hold while it lasts.
#[derive(Clone, Debug, Default)]
pub struct LockedLinks {
    /// Per target: the locked note or the missing name, and each form of
    /// link to it, as written, in the order shown.
    notes: Vec<(Unseen, Vec<String>)>,
}

const PLACEHOLDER: &str = "link not shown ";
/// The placeholder's words before links to missing notes read the same:
/// one sent back now is refused, as any this chat wasn't shown.
const OLD_PLACEHOLDER: &str = "locked note ";

impl LockedLinks {
    pub const fn new() -> Self {
        LockedLinks { notes: Vec::new() }
    }

    /// `md` with every `[[…]]` (embeds too) whose target is locked
    /// replaced by `[[link not shown N]]`: the same note the same N, a second
    /// form of link to it `N-2`, and so on.
    pub fn redact(&mut self, md: &str, locked: &dyn Fn(&str) -> Option<Unseen>) -> String {
        let mut out = String::with_capacity(md.len());
        let mut last = 0;
        for (r, inner) in wiki_spans(md) {
            let Some((link, _)) = links::parse_wiki(inner) else { continue };
            if link.note.is_empty() || inner.starts_with(PLACEHOLDER) || inner.starts_with(OLD_PLACEHOLDER) {
                continue;
            }
            let Some(id) = locked(&link.note) else { continue };
            let p = self.placeholder(id, &md[r.clone()]);
            out.push_str(&md[last..r.start]);
            out.push_str(&format!("[[{p}]]"));
            last = r.end;
        }
        out.push_str(&md[last..]);
        out
    }

    /// `md` from the AI with each `[[link not shown N]]` put back as the link
    /// it stood for. One this chat wasn't shown is refused: the write would
    /// break or invent a link.
    pub fn restore(&self, md: &str) -> Result<String, String> {
        let mut out = String::with_capacity(md.len());
        let mut last = 0;
        for (r, inner) in wiki_spans(md) {
            if inner.starts_with(OLD_PLACEHOLDER) {
                return Err(format!("[[{inner}]] isn't a link this chat was shown; nothing was changed"));
            }
            let Some(n) = inner.strip_prefix(PLACEHOLDER) else { continue };
            let original = self.original(n.trim());
            let Some(original) = original else {
                return Err(format!("[[{inner}]] isn't a link this chat was shown; nothing was changed"));
            };
            out.push_str(&md[last..r.start]);
            out.push_str(original);
            last = r.end;
        }
        out.push_str(&md[last..]);
        Ok(out)
    }
}

impl LockedLinks {
    /// The link `N` or `N-F` stood for: note N's first form, or its F-th.
    /// `N-1` isn't one (it's written `N`).
    fn original(&self, n: &str) -> Option<&String> {
        let num = |s: &str| s.parse::<usize>().ok().filter(|_| s.bytes().all(|b| b.is_ascii_digit()));
        let (note, form) = match n.split_once('-') {
            Some((a, b)) => (num(a)?, num(b).filter(|&f| f >= 2)?),
            None => (num(n)?, 1),
        };
        self.notes.get(note.checked_sub(1)?)?.1.get(form - 1)
    }
}

/// Where a text is written: a block's runs, a table cell (its `|`
/// escaped), or a callout's raw text (no marks).
#[derive(Clone, Copy)]
enum Where {
    Run,
    Cell,
    Raw,
}

impl LockedLinks {
    /// The placeholder (without brackets) for `original`, a link to the
    /// locked note `note` as written: the note's number, and a second one
    /// for each other form of link to it.
    fn placeholder(&mut self, note: Unseen, original: &str) -> String {
        let n = match self.notes.iter().position(|(k, _)| *k == note) {
            Some(i) => i,
            None => {
                self.notes.push((note, Vec::new()));
                self.notes.len() - 1
            }
        };
        let forms = &mut self.notes[n].1;
        let f = match forms.iter().position(|o| o == original) {
            Some(f) => f,
            None => {
                forms.push(original.to_string());
                forms.len() - 1
            }
        };
        match f {
            0 => format!("{PLACEHOLDER}{}", n + 1),
            f => format!("{PLACEHOLDER}{}-{}", n + 1, f + 1),
        }
    }
}

/// `md` with each placeholder (`[[link not shown N]]`, an embed's `!`
/// too) as the plain words "a link not shown": a reply he puts into a
/// note never holds placeholder text, nor a link (insert-selection).
pub fn placeholders_as_words(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut last = 0;
    for (r, inner) in wiki_spans(md) {
        if !inner.starts_with(PLACEHOLDER) {
            continue;
        }
        let start = if r.start > last && md[..r.start].ends_with('!') { r.start - 1 } else { r.start };
        out.push_str(&md[last..start]);
        out.push_str(UNSEEN_WORDS);
        last = r.end;
    }
    out.push_str(&md[last..]);
    out
}

/// Every `[[…]]` in `s` (embeds' too, without their `!`): where it is,
/// brackets included, and what's inside.
fn wiki_spans(s: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = s[from..].find("[[").map(|i| i + from) {
        let Some(len) = s[i + 2..].find("]]") else { break };
        let inner = &s[i + 2..i + 2 + len];
        if inner.contains("[[") || inner.contains('\n') {
            from = i + 2;
            continue;
        }
        let end = i + 2 + len + 2;
        out.push((i..end, inner));
        from = end;
    }
    out
}

#[cfg(test)]
mod tests;
