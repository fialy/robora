//! The only calls an AI path on the phone or in Neovim may use (0a,
//! `docs/design/ai-locks-sync.md` §5): `Engine::agent()`. Every one
//! obeys the note's synced AI level (`learning_skills_store::ai_marks`):
//! a locked note is "no such note", left out of lists, search and
//! backlinks, and links to it read `[[link not shown N]]`. There's no call
//! that changes a level: those are only the user's own.

use crate::{Backlink, Engine, EngineError, NoteRow, State, title_of};
use learning_skills_core::ai_access::{AiAccess, Decision, Effect, LOCKED_OPEN, LockedLinks, Refusal, Trust};
use learning_skills_core::{Block, BlockId, DocId, links};
use learning_skills_store::ai_marks::{AiLevel, notes_at_in};

/// Said when the AI's locks can't be read: nothing is shown.
pub const UNREADABLE: &str = "the AI's note locks couldn't be read; nothing was done";

/// A change the trust level asks the user about first: there's no one to
/// ask here, so it's refused (the researcher, 2026-12-22). When this app
/// gets its own prompt, this is where it asks.
pub const ASK_ON_MAC: &str = "On this device, the assistant asks before each change, and that can only be answered on the Mac. Nothing was changed.";
/// The trust level lets the assistant change nothing (the Mac's words).
pub const READ_ONLY: &str = "The assistant may only read notes (Settings \u{203A} AI); nothing was changed.";
/// After a hands-off note's title (the Mac's words).
pub const HANDS_OFF: &str = " is hands-off: the assistant can read it but not change it. Ask the user to allow edits first; nothing was changed.";

/// This device's trust level for its AI (`meta`, never synced).
pub const TRUST_KEY: &str = "ai.trust";

/// A note as the AI may read it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentNote {
    pub uid: String,
    pub slug: String,
    pub title: String,
    /// The body, with links to locked notes as `[[link not shown N]]`.
    pub markdown: String,
}

/// The open note, as a prompt may tell the AI about it.
#[derive(Debug, Clone, PartialEq)]
pub enum CurrentNote {
    None,
    /// Locked: only `LOCKED_OPEN`; no title, text or selection.
    Locked { said: String },
    Shown { note: AgentNote, selection: Option<String> },
}

/// `Engine::agent()`: see the module.
pub struct Agent<'a> {
    e: &'a Engine,
}

impl Engine {
    /// The calls an AI path may make.
    pub fn agent(&self) -> Agent<'_> {
        Agent { e: self }
    }
}

/// What the AI may see here now. Marks or a trust that can't be read are
/// an error, never "nothing locked".
fn access(s: &State) -> Result<AiAccess, EngineError> {
    let bad = |_| EngineError::Other { message: UNREADABLE.into() };
    let trust = match learning_skills_store::read_meta_in(&s.conn, TRUST_KEY) {
        None => Trust::default(),
        Some(t) => Trust::from_key(&t).ok_or(EngineError::Other { message: UNREADABLE.into() })?,
    };
    let ids = |level| -> Result<Vec<DocId>, EngineError> {
        Ok(notes_at_in(&s.conn, level).map_err(bad)?.iter().filter_map(|u| s.id(u).ok()).collect())
    };
    Ok(AiAccess::new(trust, ids(AiLevel::Locked)?, ids(AiLevel::HandsOff)?))
}

fn find(blocks: &[Block], id: BlockId) -> Option<&Block> {
    blocks.iter().find_map(|b| if b.id == id { Some(b) } else { find(&b.children, id) })
}

impl Agent<'_> {
    fn with<T>(&self, f: impl FnOnce(&mut State, &AiAccess, &mut LockedLinks) -> Result<T, EngineError>) -> Result<T, EngineError> {
        self.e.with(|s| {
            let a = access(s)?;
            let mut links = self.e.ai_links.lock().unwrap_or_else(|p| p.into_inner());
            f(s, &a, &mut links)
        })
    }

    fn note_in(s: &State, a: &AiAccess, links: &mut LockedLinks, id: DocId) -> Result<AgentNote, EngineError> {
        let doc = s.lib.get(id).filter(|_| a.visible(id)).ok_or(EngineError::NotFound)?;
        let md = a.body_for_ai(&s.lib, doc, links);
        Ok(AgentNote { uid: s.uid(id), slug: s.lib.slug(id).unwrap_or_default().to_string(), title: title_of(doc), markdown: md })
    }

    /// The nearest ancestor the AI may see: a locked one in between is
    /// passed over, as if it weren't there.
    fn shown_parent(s: &State, a: &AiAccess, id: DocId) -> Option<DocId> {
        let mut p = s.lib.parent(id);
        while let Some(at) = p.filter(|&at| !a.visible(at)) {
            p = s.lib.parent(at);
        }
        p
    }

    /// How many ancestors the AI may see.
    fn shown_depth(s: &State, a: &AiAccess, id: DocId) -> u32 {
        let mut n = 0;
        let mut p = Self::shown_parent(s, a, id);
        while let Some(at) = p {
            n += 1;
            p = Self::shown_parent(s, a, at);
        }
        n
    }

    /// A row as the AI may see it: its parent and depth over notes it may
    /// see only, and whether any it may see is under it.
    fn row(s: &State, a: &AiAccess, id: DocId) -> NoteRow {
        let mut r = s.row(id, Self::shown_depth(s, a, id));
        r.parent_uid = Self::shown_parent(s, a, id).map(|p| s.uid(p));
        let mut stack: Vec<DocId> = s.lib.children(id).to_vec();
        r.has_children = false;
        while let Some(c) = stack.pop() {
            if a.visible(c) {
                r.has_children = true;
                break;
            }
            stack.extend(s.lib.children(c).iter().copied());
        }
        r
    }

    /// The note, as the AI may read it; a locked one is "no such note".
    pub fn read_note(&self, uid: String) -> Result<AgentNote, EngineError> {
        self.with(|s, a, links| {
            let id = s.id(&uid)?;
            Self::note_in(s, a, links, id)
        })
    }

    /// Every note the AI may know of, in tree order. A note under a
    /// locked one reads as under the nearest note it may see, at that
    /// depth: nothing shows that one is in between.
    pub fn list_notes(&self) -> Result<Vec<NoteRow>, EngineError> {
        self.with(|s, a, _| {
            let mut out = Vec::new();
            let mut stack: Vec<DocId> = s.lib.roots().iter().rev().copied().collect();
            while let Some(id) = stack.pop() {
                if a.visible(id) {
                    out.push(Self::row(s, a, id));
                }
                stack.extend(s.lib.children(id).iter().rev().copied());
            }
            Ok(out)
        })
    }

    /// `Engine::search`, without locked notes.
    pub fn search(&self, query: String) -> Result<Vec<NoteRow>, EngineError> {
        crate::capped("search", &query, crate::caps::TITLE)?;
        self.with(|s, a, _| {
            let State { lib, search, .. } = &mut *s;
            let hits = crate::run_search(lib, search, &query, 60);
            // The index holds a note's raw text, a locked note's title in a
            // link's words among it: a hit counts only if it still matches
            // as the AI sees the note, those words as "locked note".
            let words = learning_skills_core::search::query_words(&query);
            let seen = |t: &learning_skills_core::RichText| a.plain_text(lib, t);
            let kept: Vec<_> = hits
                .into_iter()
                .filter(|h| a.visible(h.id))
                .filter(|h| lib.get(h.id).is_some_and(|d| learning_skills_core::search::still_matches(&d.title.text, &d.blocks, &words, &seen)))
                .map(|h| h.id)
                .collect();
            Ok(kept.into_iter().map(|id| Self::row(s, a, id)).collect())
        })
    }

    /// The notes the AI may see that link to note `uid`; their lines with
    /// links to locked notes as "locked note".
    pub fn backlinks(&self, uid: String) -> Result<Vec<Backlink>, EngineError> {
        self.with(|s, a, _| {
            let id = s.id(&uid)?;
            if !a.visible(id) {
                return Err(EngineError::NotFound);
            }
            Ok(links::backlinks(&s.lib, id)
                .into_iter()
                .filter(|b| a.visible(b.doc))
                .filter_map(|b| {
                    let block = s.lib.get(b.doc).and_then(|d| find(&d.blocks, b.block))?;
                    let line = links::first_words(&a.plain_text(&s.lib, &block.text), 140);
                    Some(Backlink { uid: s.uid(b.doc), title: b.title, block_id: b.block.0, line })
                })
                .collect())
        })
    }

    /// May the AI change `notes` (a note, or a new one's parent)? The
    /// refusal as the AI is told it.
    fn may_change(s: &State, a: &AiAccess, notes: &[DocId]) -> Result<(), EngineError> {
        let no = |m: String| Err(EngineError::Other { message: m });
        match a.check(Effect::Edit, notes) {
            Decision::Allow => Ok(()),
            Decision::Ask => no(ASK_ON_MAC.into()),
            Decision::Refuse(Refusal::NoSuchNote) => Err(EngineError::NotFound),
            Decision::Refuse(Refusal::ReadOnly) => no(READ_ONLY.into()),
            Decision::Refuse(Refusal::HandsOff(id)) => {
                let t = links::shown_title(&s.lib.get(id).map(|d| d.title.text.clone()).unwrap_or_default());
                no(format!("\u{201C}{t}\u{201D}{HANDS_OFF}"))
            }
        }
    }

    fn new_note(&self, parent_uid: Option<String>, title: String) -> Result<String, EngineError> {
        crate::capped("title", &title, crate::caps::TITLE)?;
        self.with(|s, a, _| {
            let parent = parent_uid.as_deref().map(|p| s.id(p)).transpose()?;
            Self::may_change(s, a, &parent.into_iter().collect::<Vec<_>>())?;
            let id = s.lib.create_note(title, parent).ok_or(EngineError::NotFound)?;
            s.save()?;
            Ok(s.uid(id))
        })
    }

    /// A new note at the top level; its uid.
    pub fn create_note(&self, title: String) -> Result<String, EngineError> {
        self.new_note(None, title)
    }

    /// A new note at the end of `parent_uid`'s children; its uid.
    pub fn add_child(&self, parent_uid: String, title: String) -> Result<String, EngineError> {
        self.new_note(Some(parent_uid), title)
    }

    /// Blocks from the AI's Markdown: its `[[link not shown N]]` put back as
    /// the links they stood for (one it wasn't shown is refused).
    fn blocks_of(s: &State, links: &LockedLinks, md: &str) -> Result<Vec<Block>, EngineError> {
        crate::capped_markdown(md)?;
        let md = links.restore(md).map_err(|m| EngineError::Other { message: m })?;
        Ok(s.parse_body(&md))
    }

    /// The note's blocks become `blocks`, saved. If the save fails, the
    /// note in memory is put back as it was: memory never holds what the
    /// database doesn't.
    fn put(s: &mut State, id: DocId, blocks: Vec<Block>) -> Result<(), EngineError> {
        let d = s.lib.get_mut(id).ok_or(EngineError::NotFound)?;
        let was = (std::mem::replace(&mut d.blocks, blocks), d.modified_at);
        d.modified_at = learning_skills_store::now();
        s.lib.mark_dirty(id);
        let saved = s.save();
        if let (Err(_), Some(d)) = (&saved, s.lib.get_mut(id)) {
            (d.blocks, d.modified_at) = was;
        }
        saved
    }

    /// The note's body becomes `md`, its blocks keeping their ids. A note
    /// Markdown can't hold whole (a table, say) isn't written over.
    pub fn write_note(&self, uid: String, md: String) -> Result<(), EngineError> {
        self.with(|s, a, links| {
            let id = s.id(&uid)?;
            Self::may_change(s, a, &[id])?;
            let doc = s.lib.get(id).ok_or(EngineError::NotFound)?;
            if !crate::ids::lossless(doc) {
                return Err(EngineError::NotEditable { reason: "This note has something Markdown can\u{2019}t hold; add to it instead. Nothing was changed.".into() });
            }
            let current = doc.blocks.clone();
            let mut new = Self::blocks_of(s, links, &md)?;
            crate::ids::keep_ids(&current, &mut new);
            if crate::ids::unchanged(&current, &new) {
                return Ok(());
            }
            Self::put(s, id, new)
        })
    }

    /// `md` added at the end of the note; what's there stays as it is.
    pub fn append_to_note(&self, uid: String, md: String) -> Result<(), EngineError> {
        self.with(|s, a, links| {
            let id = s.id(&uid)?;
            Self::may_change(s, a, &[id])?;
            let mut more = Self::blocks_of(s, links, &md)?;
            if more.is_empty() {
                return Ok(());
            }
            let mut blocks = s.lib.get(id).ok_or(EngineError::NotFound)?.blocks.clone();
            crate::ids::fresh_ids(&blocks, &mut more);
            blocks.extend(more);
            Self::put(s, id, blocks)
        })
    }

    /// The note open in the app (`uid`), and what's selected in it, as a
    /// prompt may say them: of a locked one only `LOCKED_OPEN`.
    pub fn current_note(&self, uid: Option<String>, selection: Option<String>) -> Result<CurrentNote, EngineError> {
        self.with(|s, a, links| {
            let Some(id) = uid.as_deref().and_then(|u| s.id(u).ok()) else { return Ok(CurrentNote::None) };
            if !a.visible(id) {
                return Ok(CurrentNote::Locked { said: LOCKED_OPEN.into() });
            }
            let note = Self::note_in(s, a, links, id)?;
            let selection = selection.map(|t| links.redact(&t, &|t| a.unseen(&s.lib, t)));
            Ok(CurrentNote::Shown { note, selection })
        })
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
