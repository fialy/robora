//! Walking a note's blocks to rewrite their links, for `build` and
//! `import`. A note link is a link mark `note:<slug>…` on the text it
//! shows; `[[…]]` written as plain text (outside code) also counts as a
//! link, by slug or by title (`links::doc_links`), so it's rewritten too.

use learning_skills_core::links::{NoteLink, parse_wiki, plain_wiki_spans};
use learning_skills_core::{Block, BlockId, BlockKind, Marks, RichText};

/// What a link becomes: a note link (`None`: no link, plain text), and
/// the text it shows (`None`: as it was).
pub(crate) struct Mapped {
    pub link: Option<NoteLink>,
    pub text: Option<String>,
}

/// Web and mail links stay; any other scheme (`file:`, `javascript:`, an
/// app's own) is dropped, its text kept.
fn safe_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("https://") || u.starts_with("http://") || u.starts_with("mailto:")
}

/// `text` with each note link mark given to `mark` (with the text it
/// shows), and each `[[…]]` written as text given to `plain` (with its
/// alias). A link to the note itself (`[[#^a]]`) stays.
pub(crate) fn rewrite_text(
    text: &RichText,
    mark: &dyn Fn(&NoteLink, &str) -> Mapped,
    plain: &dyn Fn(&NoteLink, Option<&str>, &str) -> Mapped,
) -> RichText {
    let mut out = RichText::default();
    for (r, m) in text.spans() {
        let s = &text.text[r];
        match m.link.as_deref() {
            Some(url) => match NoteLink::from_url(url) {
                Some(l) if l.note.is_empty() => out.push(s, m.clone()),
                Some(l) => {
                    let to = mark(&l, s);
                    let mut m = m.clone();
                    m.link = to.link.map(|l| l.url());
                    out.push(to.text.as_deref().unwrap_or(s), m);
                }
                None => {
                    let mut m = m.clone();
                    if !safe_url(url) {
                        m.link = None;
                    }
                    out.push(s, m);
                }
            },
            None if m.code => out.push(s, m.clone()),
            None => push_plain(&mut out, s, m, plain),
        }
    }
    out.normalize_runs();
    out
}

/// Plain text `s`, its `[[…]]` spans rewritten by `plain`.
fn push_plain(out: &mut RichText, s: &str, m: &Marks, plain: &dyn Fn(&NoteLink, Option<&str>, &str) -> Mapped) {
    let mut at = 0;
    for (r, inner) in plain_wiki_spans(s) {
        let Some((l, alias)) = parse_wiki(inner) else { continue };
        if l.note.is_empty() {
            continue;
        }
        out.push(&s[at..r.start], m.clone());
        let to = plain(&l, alias.as_deref(), inner);
        let shown = to.text.unwrap_or_else(|| alias.clone().unwrap_or_else(|| l.note.clone()));
        let mut lm = m.clone();
        lm.link = to.link.map(|l| l.url());
        out.push(&shown, lm);
        at = r.end;
    }
    out.push(&s[at..], m.clone());
}

/// `f` on every text in `blocks` that can hold links: blocks' text (not
/// code blocks') and table cells, children included.
pub(crate) fn map_texts(blocks: &mut [Block], f: &dyn Fn(&RichText) -> RichText) {
    for b in blocks {
        match &mut b.kind {
            BlockKind::Code { .. } => {}
            BlockKind::Table(t) => {
                for row in &mut t.rows {
                    for cell in row {
                        cell.text = f(&cell.text);
                    }
                }
                b.text = f(&b.text);
            }
            _ => b.text = f(&b.text),
        }
        map_texts(&mut b.children, f);
    }
}

/// `keep` on every block, children included (a block dropped takes its
/// children with it).
pub(crate) fn retain(blocks: &mut Vec<Block>, keep: &mut dyn FnMut(&mut Block) -> bool) {
    blocks.retain_mut(|b| keep(b));
    for b in blocks {
        retain(&mut b.children, keep);
    }
}

/// New random 63-bit ids for every block and table cell, all different:
/// what `keep_ids` gives blocks that match no old one.
pub(crate) fn fresh_ids(blocks: &mut [Block]) {
    let mut used = std::collections::HashSet::new();
    let mut fresh = || loop {
        let id = learning_skills_core::block::random_block_id();
        if used.insert(id) {
            return BlockId(id);
        }
    };
    fn walk(blocks: &mut [Block], fresh: &mut dyn FnMut() -> BlockId) {
        for b in blocks {
            b.id = fresh();
            if let BlockKind::Table(t) = &mut b.kind {
                for row in &mut t.rows {
                    for cell in row {
                        cell.id = fresh();
                    }
                }
            }
            walk(&mut b.children, fresh);
        }
    }
    walk(blocks, &mut fresh);
}
