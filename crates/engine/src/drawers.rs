//! The phone's drawers and breadcrumb: the tree one level at a time with
//! child counts, a note's parents, and this device's recent notes and
//! pins. Recent notes and pins are kept in this device's `meta`, never
//! synced, as the Mac keeps its own pins (`sidebar.pinned`).

use crate::{Engine, EngineError, State, title_of};
use learning_skills_core::DocId;
use learning_skills_store::{read_meta_in, write_meta_in};

/// A note in a level of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteChild {
    pub uid: String,
    pub title: String,
    /// How many notes are right under it.
    pub child_count: u32,
}

/// A note named in a list: the breadcrumb, recent notes, pins.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteRef {
    pub uid: String,
    pub title: String,
}

/// This device's recent notes, newest first (uids, one a line).
const META_RECENT: &str = "drawer.recent";
/// This device's pins, in his order (uids, one a line).
const META_PINNED: &str = "drawer.pinned";
/// The most recent notes kept.
pub const MAX_RECENT: usize = 10;
/// The most pins kept (a bound on what's stored; no one pins so many).
pub const MAX_PINS: usize = 200;

impl State {
    fn note_ref(&self, id: DocId) -> NoteRef {
        NoteRef { uid: self.uid(id), title: self.lib.get(id).map(title_of).unwrap_or_default() }
    }

    /// A stored list of uids, the notes still here only.
    fn listed(&self, key: &str) -> Vec<DocId> {
        read_meta_in(&self.conn, key).unwrap_or_default().lines().filter_map(|uid| self.id(uid).ok()).collect()
    }

    fn keep_list(&self, key: &str, ids: &[DocId]) -> Result<(), EngineError> {
        let text: Vec<String> = ids.iter().map(|&id| self.uid(id)).filter(|u| !u.is_empty()).collect();
        Ok(write_meta_in(&self.conn, key, &text.join("\n"))?)
    }
}

impl Engine {
    /// The notes right under `parent_uid` (`None`: the top level), in the
    /// tree's order, each with its own count.
    pub fn children(&self, parent_uid: Option<String>) -> Result<Vec<NoteChild>, EngineError> {
        self.with(|s| {
            let ids = match parent_uid.as_deref() {
                Some(uid) => s.lib.children(s.id(uid)?),
                None => s.lib.roots(),
            };
            Ok(ids
                .iter()
                .filter(|&&id| s.lib.contains(id))
                .map(|&id| NoteChild { uid: s.uid(id), title: s.lib.get(id).map(title_of).unwrap_or_default(), child_count: s.lib.children(id).len() as u32 })
                .collect())
        })
    }

    /// Note `uid`'s parents, the top one first (none at the top level).
    pub fn parents(&self, uid: String) -> Result<Vec<NoteRef>, EngineError> {
        self.with(|s| {
            let mut chain = Vec::new();
            let mut at = s.lib.parent(s.id(&uid)?);
            while let Some(p) = at {
                // A loop can't be stored (`move_doc` refuses one); stop anyway.
                if chain.len() > s.lib.len() {
                    break;
                }
                chain.push(s.note_ref(p));
                at = s.lib.parent(p);
            }
            chain.reverse();
            Ok(chain)
        })
    }

    /// Note `uid` was opened here: first among the recent notes.
    pub fn note_opened(&self, uid: String) -> Result<(), EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let mut ids = s.listed(META_RECENT);
            ids.retain(|&i| i != id);
            ids.insert(0, id);
            ids.truncate(MAX_RECENT);
            s.keep_list(META_RECENT, &ids)
        })
    }

    /// The notes opened here lately, newest first, at most `limit` (and
    /// at most `MAX_RECENT`); deleted ones aren't listed.
    pub fn recent_notes(&self, limit: u32) -> Result<Vec<NoteRef>, EngineError> {
        self.with(|s| Ok(s.listed(META_RECENT).into_iter().take(limit as usize).map(|id| s.note_ref(id)).collect()))
    }

    /// This device's pins, in his order; deleted notes aren't listed.
    pub fn pinned(&self) -> Result<Vec<NoteRef>, EngineError> {
        self.with(|s| Ok(s.listed(META_PINNED).into_iter().map(|id| s.note_ref(id)).collect()))
    }

    /// Pin note `uid` at place `at` (`None`, or past the end: the end).
    /// Pinned already: moved there.
    pub fn pin(&self, uid: String, at: Option<u32>) -> Result<(), EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let mut ids = s.listed(META_PINNED);
            ids.retain(|&i| i != id);
            if ids.len() >= MAX_PINS {
                return Err(EngineError::Other { message: format!("At most {MAX_PINS} pinned notes.") });
            }
            let at = at.map_or(ids.len(), |a| (a as usize).min(ids.len()));
            ids.insert(at, id);
            s.keep_list(META_PINNED, &ids)
        })
    }

    /// Unpin note `uid` (not pinned, or gone: nothing to do).
    pub fn unpin(&self, uid: String) -> Result<(), EngineError> {
        self.with(|s| {
            let Ok(id) = s.id(&uid) else { return Ok(()) };
            let mut ids = s.listed(META_PINNED);
            ids.retain(|&i| i != id);
            s.keep_list(META_PINNED, &ids)
        })
    }
}
