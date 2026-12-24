//! A library owns many `Document`s as a forest. Documents are keyed by
//! `DocId` for internal use; every doc also carries a stable `slug` string
//! for external references (e.g. `[[1a]]` wiki-links). Slugs are unique
//! across the library.

use crate::{DocId, Document, RichText};
use std::collections::{HashMap, HashSet};

/// A note's row as saving sees it: where it sits in the tree, its slug and
/// its title. The library keeps the last saved state of each, so a save
/// writes only the rows that differ.
#[derive(Debug, Clone, PartialEq)]
pub struct CardState {
    pub parent: Option<DocId>,
    pub position: usize,
    pub slug: String,
    pub title: String,
}

pub struct Library {
    docs: HashMap<DocId, Entry>,
    /// Ordered list of top-level doc ids (so sidebar order is stable).
    roots: Vec<DocId>,
    /// `slug → DocId` for `[[slug]]` resolution.
    by_slug: HashMap<String, DocId>,
    next_id: u64,
    /// Every note `remove` took out (descendants included), so a save can
    /// delete exactly those rows by their own id.
    removed: Vec<DocId>,
    /// Notes whose title or blocks may differ from what's saved: set by
    /// every way in (`set_doc`, `get_mut`, `set_title`, a new note),
    /// cleared by a save. Saving never compares the others.
    dirty: HashSet<DocId>,
    /// Each note's row as last saved (or loaded).
    saved: HashMap<DocId, CardState>,
    /// The last revision handed out; see `rev`.
    last_rev: u64,
}

struct Entry {
    doc: Document,
    /// Changes whenever the note may have changed (each way in that can
    /// change it), and is never reused: a cache keyed on it stays right.
    rev: u64,
    parent: Option<DocId>,
    children: Vec<DocId>,
    slug: String,
}

impl Library {
    pub fn new() -> Self {
        Self {
            docs: HashMap::new(),
            roots: Vec::new(),
            by_slug: HashMap::new(),
            next_id: 1,
            removed: Vec::new(),
            dirty: HashSet::new(),
            saved: HashMap::new(),
            last_rev: 0,
        }
    }

    // ---- what changed since the last save ----

    /// Every note's row as it is now, parents before children.
    pub fn card_states(&self) -> Vec<(DocId, CardState)> {
        let mut out = Vec::with_capacity(self.docs.len());
        let mut stack: Vec<(DocId, Option<DocId>, usize)> =
            self.roots.iter().enumerate().rev().map(|(i, &id)| (id, None, i)).collect();
        while let Some((id, parent, position)) = stack.pop() {
            let Some(e) = self.docs.get(&id) else { continue };
            out.push((id, CardState { parent, position, slug: e.slug.clone(), title: e.doc.title.text.clone() }));
            stack.extend(e.children.iter().enumerate().rev().map(|(i, &c)| (c, Some(id), i)));
        }
        out
    }

    /// `id`'s row as last saved; `None` for a note never saved.
    pub fn saved_card(&self, id: DocId) -> Option<&CardState> {
        self.saved.get(&id)
    }

    /// Record `id`'s row as saved.
    pub fn set_saved_card(&mut self, id: DocId, state: CardState) {
        self.saved.insert(id, state);
    }

    pub fn is_dirty(&self, id: DocId) -> bool {
        self.dirty.contains(&id)
    }

    /// The notes the next save writes.
    pub fn dirty_ids(&self) -> Vec<DocId> {
        self.dirty.iter().copied().collect()
    }

    /// Nothing differs from storage: no note waits to be saved, and none
    /// removed waits to be deleted.
    pub fn is_clean(&self) -> bool {
        self.dirty.is_empty() && self.removed.is_empty()
    }

    pub fn mark_dirty(&mut self, id: DocId) {
        if let Some(e) = self.docs.get_mut(&id) {
            self.last_rev += 1;
            e.rev = self.last_rev;
            self.dirty.insert(id);
        }
    }

    /// The note's revision: different after anything that may have
    /// changed its title or blocks. 0 for a note that isn't here.
    pub fn rev(&self, id: DocId) -> u64 {
        self.docs.get(&id).map_or(0, |e| e.rev)
    }

    /// `id`'s title and blocks are saved.
    pub fn mark_clean(&mut self, id: DocId) {
        self.dirty.remove(&id);
    }

    /// Every note to be written by the next save (an import's library).
    pub fn mark_all_dirty(&mut self) {
        self.dirty = self.docs.keys().copied().collect();
    }

    /// Nothing differs from storage (a library just loaded).
    pub fn mark_all_clean(&mut self) {
        self.dirty.clear();
    }

    /// After a save deleted the removed notes: forget them.
    pub fn clear_removed(&mut self) {
        for id in std::mem::take(&mut self.removed) {
            self.saved.remove(&id);
        }
    }

    /// Insert a stored note under the id it already has (its `cards.id`),
    /// so ids never change between loads. `parent` must already be in.
    /// New notes added later get ids above every id inserted here. `None`
    /// if the id or the slug is already taken.
    pub fn insert_with_id(
        &mut self,
        id: DocId,
        title: impl Into<String>,
        parent: Option<DocId>,
        slug: impl Into<String>,
    ) -> Option<DocId> {
        let slug: String = slug.into();
        if self.docs.contains_key(&id) || self.by_slug.contains_key(&slug) {
            return None;
        }
        self.reserve_ids_through(id.0);
        self.insert_entry(id, title.into(), parent, slug);
        Some(id)
    }

    /// Make every id up to `id` unavailable to new notes (for ids in use
    /// in storage that aren't loaded as notes).
    pub fn reserve_ids_through(&mut self, id: u64) {
        self.next_id = self.next_id.max(id + 1);
    }

    /// The notes `remove` took out since this library was built.
    pub fn removed(&self) -> &[DocId] {
        &self.removed
    }

    /// Insert with an explicit slug. Returns `None` if the slug is already
    /// in use. Used by migration (Luhmann slugs) and by new in-app docs
    /// (UUIDs supplied by the UI).
    pub fn add_with_slug(
        &mut self,
        title: impl Into<String>,
        parent: Option<DocId>,
        slug: impl Into<String>,
    ) -> Option<DocId> {
        let slug: String = slug.into();
        if self.by_slug.contains_key(&slug) {
            return None;
        }
        let id = DocId(self.next_id);
        self.next_id += 1;
        self.insert_entry(id, title.into(), parent, slug);
        // A new note: its title and (empty) blocks are to be saved.
        self.dirty.insert(id);
        Some(id)
    }

    fn insert_entry(&mut self, id: DocId, title: String, parent: Option<DocId>, slug: String) {
        let mut doc = Document::default();
        if !title.is_empty() {
            doc.title = RichText::plain(title);
        }
        self.last_rev += 1;
        let rev = self.last_rev;
        self.docs.insert(id, Entry { doc, rev, parent, children: Vec::new(), slug: slug.clone() });
        self.by_slug.insert(slug, id);
        match parent {
            Some(p) => {
                if let Some(pe) = self.docs.get_mut(&p) {
                    pe.children.push(id);
                }
            }
            None => self.roots.push(id),
        }
    }

    /// A new note, at the end of `parent`'s children (or the top level):
    /// a UUID v4 slug, so notes made on different devices never share
    /// one; created and modified now; to be saved. The one way app and
    /// engine code make notes. `None` if `parent` isn't a note.
    pub fn create_note(&mut self, title: impl Into<String>, parent: Option<DocId>) -> Option<DocId> {
        if parent.is_some_and(|p| !self.docs.contains_key(&p)) {
            return None;
        }
        let id = self
            .add_with_slug(title, parent, uuid::Uuid::new_v4().to_string())
            .expect("UUID collision: effectively impossible");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if let Some(d) = self.get_mut(id) {
            d.created_at = now;
            d.modified_at = now;
        }
        self.mark_dirty(id);
        Some(id)
    }

    /// For tests only: insert with a counter slug (`n1`, `n2`…). Two
    /// libraries make the same ones, so real code uses `create_note`.
    #[doc(hidden)]
    pub fn add_for_tests(&mut self, title: impl Into<String>, parent: Option<DocId>) -> DocId {
        let slug = format!("n{}", self.next_id);
        self.add_with_slug(title, parent, slug).expect("fresh numeric slug can't collide")
    }

    pub fn remove(&mut self, id: DocId) {
        let children: Vec<_> = self
            .docs
            .get(&id)
            .map(|e| e.children.clone())
            .unwrap_or_default();
        for c in children {
            self.remove(c);
        }
        let Some(entry) = self.docs.remove(&id) else { return };
        self.removed.push(id);
        self.dirty.remove(&id);
        self.by_slug.remove(&entry.slug);
        match entry.parent {
            Some(p) => {
                if let Some(pe) = self.docs.get_mut(&p) {
                    pe.children.retain(|c| *c != id);
                }
            }
            None => self.roots.retain(|r| *r != id),
        }
    }

    /// Move `id` under `new_parent` (or to top-level when `None`) at
    /// `new_index` among the new sibling list. Returns `false` and does
    /// nothing if the move is invalid: unknown id, moving into the doc
    /// itself, or into any of its descendants.
    pub fn move_doc(
        &mut self,
        id: DocId,
        new_parent: Option<DocId>,
        new_index: usize,
    ) -> bool {
        if !self.docs.contains_key(&id) {
            return false;
        }
        if let Some(np) = new_parent {
            if np == id || self.is_descendant(np, id) {
                return false;
            }
        }
        let old_parent = self.docs.get(&id).and_then(|e| e.parent);
        if old_parent == new_parent {
            // Same parent — pure reorder. Clamp `new_index` after we pull
            // `id` out so the final slot lands where the user expects.
            let siblings = match new_parent {
                Some(p) => &mut self.docs.get_mut(&p).unwrap().children,
                None => &mut self.roots,
            };
            if let Some(cur) = siblings.iter().position(|&c| c == id) {
                siblings.remove(cur);
                let idx = new_index.min(siblings.len());
                siblings.insert(idx, id);
            }
            return true;
        }
        // Different parent — detach from old, attach to new.
        match old_parent {
            Some(p) => {
                if let Some(pe) = self.docs.get_mut(&p) {
                    pe.children.retain(|c| *c != id);
                }
            }
            None => self.roots.retain(|r| *r != id),
        }
        self.docs.get_mut(&id).unwrap().parent = new_parent;
        let siblings = match new_parent {
            Some(p) => &mut self.docs.get_mut(&p).unwrap().children,
            None => &mut self.roots,
        };
        let idx = new_index.min(siblings.len());
        siblings.insert(idx, id);
        true
    }

    fn is_descendant(&self, maybe_desc: DocId, ancestor: DocId) -> bool {
        let mut cur = Some(maybe_desc);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.docs.get(&c).and_then(|e| e.parent);
        }
        false
    }

    pub fn get(&self, id: DocId) -> Option<&Document> {
        self.docs.get(&id).map(|e| &e.doc)
    }

    /// The note, to change: it counts as changed (dirty) from here on.
    pub fn get_mut(&mut self, id: DocId) -> Option<&mut Document> {
        let e = self.docs.get_mut(&id)?;
        self.last_rev += 1;
        e.rev = self.last_rev;
        self.dirty.insert(id);
        Some(&mut e.doc)
    }

    pub fn set_doc(&mut self, id: DocId, doc: Document) -> bool {
        let Some(e) = self.docs.get_mut(&id) else { return false };
        e.doc = doc;
        self.last_rev += 1;
        e.rev = self.last_rev;
        self.dirty.insert(id);
        true
    }

    pub fn set_title(&mut self, id: DocId, text: impl Into<String>) -> bool {
        let Some(e) = self.docs.get_mut(&id) else { return false };
        e.doc.title = RichText::plain(text.into());
        self.last_rev += 1;
        e.rev = self.last_rev;
        self.dirty.insert(id);
        true
    }

    /// Bumped by every change to any note (`rev` is one note's).
    pub fn revision(&self) -> u64 {
        self.last_rev
    }

    pub fn slug(&self, id: DocId) -> Option<&str> {
        self.docs.get(&id).map(|e| e.slug.as_str())
    }

    pub fn id_for_slug(&self, slug: &str) -> Option<DocId> {
        self.by_slug.get(slug).copied()
    }

    pub fn parent(&self, id: DocId) -> Option<DocId> {
        self.docs.get(&id).and_then(|e| e.parent)
    }

    pub fn children(&self, id: DocId) -> &[DocId] {
        self.docs.get(&id).map(|e| e.children.as_slice()).unwrap_or(&[])
    }

    pub fn roots(&self) -> &[DocId] {
        &self.roots
    }

    /// A note left blank: no title (or "Untitled"), no text in any
    /// block, no block but plain paragraphs, and no notes under it. The
    /// apps remove such a note only if they made it themselves in this
    /// session (never one that came in by sync).
    pub fn is_blank(&self, id: DocId) -> bool {
        let Some(d) = self.get(id) else { return false };
        let title = d.title.text.trim();
        (title.is_empty() || title == "Untitled")
            && d.blocks.iter().all(|b| matches!(b.kind, crate::BlockKind::Text) && b.text.text.trim().is_empty() && b.children.is_empty())
            && self.children(id).is_empty()
    }

    pub fn contains(&self, id: DocId) -> bool {
        self.docs.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, BlockId, BlockKind};

    fn para(text: &str) -> Block {
        let mut b = Block::new(BlockId(1), BlockKind::Text);
        b.text = RichText::plain(text);
        b
    }

    fn blank_note() -> (Library, DocId) {
        let mut lib = Library::new();
        let id = lib.create_note("", None).unwrap();
        (lib, id)
    }

    #[test]
    fn a_new_note_with_one_empty_paragraph_is_blank() {
        let (mut lib, id) = blank_note();
        assert!(lib.get(id).unwrap().blocks.len() <= 1);
        assert!(lib.is_blank(id));
        lib.get_mut(id).unwrap().blocks = vec![para("  ")];
        lib.get_mut(id).unwrap().title = RichText::plain("Untitled");
        assert!(lib.is_blank(id), "spaces and \"Untitled\" count as nothing");
        assert!(!lib.is_blank(DocId(999_999)), "a note that isn't there");
    }

    #[test]
    fn text_a_picture_a_divider_or_a_child_is_not_blank() {
        for kind in [
            BlockKind::Divider,
            BlockKind::Image { src: "a.png".into(), alt: None, width: None },
            BlockKind::Bullet,
            BlockKind::Code { lang: None },
        ] {
            let (mut lib, id) = blank_note();
            let mut b = para("");
            b.kind = kind.clone();
            lib.get_mut(id).unwrap().blocks = vec![b];
            assert!(!lib.is_blank(id), "{kind:?}");
        }
        let (mut lib, id) = blank_note();
        lib.get_mut(id).unwrap().blocks = vec![para("x")];
        assert!(!lib.is_blank(id), "text");
        let (mut lib, id) = blank_note();
        lib.create_note("", Some(id)).unwrap();
        assert!(!lib.is_blank(id), "a child");
    }

    #[test]
    fn a_title_alone_is_not_blank() {
        let (mut lib, id) = blank_note();
        lib.get_mut(id).unwrap().title = RichText::plain("Groceries");
        assert!(!lib.is_blank(id));
    }

    #[test]
    fn add_roots_and_children() {
        let mut lib = Library::new();
        let a = lib.add_for_tests("A", None);
        let b = lib.add_for_tests("B", None);
        let c = lib.add_for_tests("A.1", Some(a));
        assert_eq!(lib.roots(), &[a, b]);
        assert_eq!(lib.children(a), &[c]);
    }

    #[test]
    fn slug_round_trip() {
        let mut lib = Library::new();
        let a = lib.add_with_slug("A", None, "1a").unwrap();
        assert_eq!(lib.slug(a), Some("1a"));
        assert_eq!(lib.id_for_slug("1a"), Some(a));
    }

    #[test]
    fn duplicate_slug_is_rejected() {
        let mut lib = Library::new();
        lib.add_with_slug("A", None, "1").unwrap();
        assert!(lib.add_with_slug("B", None, "1").is_none());
    }

    #[test]
    fn remove_frees_the_slug() {
        let mut lib = Library::new();
        let a = lib.add_with_slug("A", None, "1").unwrap();
        lib.remove(a);
        assert!(lib.add_with_slug("B", None, "1").is_some());
    }

    #[test]
    fn remove_takes_descendants() {
        let mut lib = Library::new();
        let a = lib.add_for_tests("A", None);
        let a1 = lib.add_for_tests("A.1", Some(a));
        let _a11 = lib.add_for_tests("A.1.1", Some(a1));
        lib.remove(a);
        assert!(lib.roots().is_empty());
        assert_eq!(lib.len(), 0);
    }

    #[test]
    fn missing_lookups_do_not_panic() {
        let lib = Library::new();
        assert!(lib.get(DocId(999)).is_none());
        assert_eq!(lib.children(DocId(999)), &[] as &[DocId]);
        assert_eq!(lib.id_for_slug("nope"), None);
    }

    #[test]
    fn create_note_makes_a_uuid_slug_dated_and_dirty() {
        let mut lib = Library::new();
        let a = lib.create_note("A", None).unwrap();
        let b = lib.create_note("B", Some(a)).unwrap();
        assert_ne!(lib.slug(a), lib.slug(b));
        assert_eq!(lib.slug(a).unwrap().len(), 36);
        assert!(lib.get(a).unwrap().created_at > 0);
        assert_eq!(lib.get(a).unwrap().created_at, lib.get(a).unwrap().modified_at);
        assert_eq!(lib.parent(b), Some(a));
        assert!(lib.is_dirty(a));
        // A parent that isn't a note: nothing made.
        assert!(lib.create_note("C", Some(DocId(999_999))).is_none());
    }
}
