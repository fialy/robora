//! The phone's Lock from AI, Lock This and Everything Under It, and AI
//! Hands Off (swift-api-gaps.md §1). Marks by uid, synced through the
//! existing `NoteAiAccessSet` op, read as every AI path reads them
//! (`ai_marks::Levels`). Never on `Engine::agent()`: an AI can't change a
//! lock.

use super::*;
use learning_skills_store::ai_marks::AiLevel;
use learning_skills_store::chat;

/// What the phone may set a note to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiLevelChoice {
    None,
    HandsOff,
    Locked,
}

impl From<AiLevelChoice> for AiLevel {
    fn from(c: AiLevelChoice) -> Self {
        match c {
            AiLevelChoice::None => AiLevel::None,
            AiLevelChoice::HandsOff => AiLevel::HandsOff,
            AiLevelChoice::Locked => AiLevel::Locked,
        }
    }
}

impl From<AiLevel> for AiLevelChoice {
    fn from(l: AiLevel) -> Self {
        match l {
            AiLevel::None => AiLevelChoice::None,
            AiLevel::HandsOff => AiLevelChoice::HandsOff,
            AiLevel::Locked => AiLevelChoice::Locked,
        }
    }
}

/// A note's level as the AI reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiLevelView {
    /// As every AI path reads it: its own marks, or locked from above.
    pub level: AiLevelChoice,
    /// False: it has no marks of its own (inherited, or never set).
    pub own_mark: bool,
    /// This note and every note under it read as locked.
    pub tree_locked: bool,
}

/// "Unlock it first": Hands Off on a note the AI can't read at all.
pub const UNLOCK_FIRST: &str = "This note is locked from AI. Unlock it first.";

impl State {
    /// Note `id` and every note under it, the note first.
    fn with_descendants(&self, id: DocId) -> Vec<DocId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.lib.children(d).iter().rev().copied());
        }
        out
    }

    fn level_view(&self, id: DocId) -> Result<AiLevelView, EngineError> {
        let levels = ai_marks::levels_in(&self.conn)?;
        let uid = self.uid(id);
        Ok(AiLevelView {
            level: levels.of(&uid).into(),
            own_mark: levels.own(&uid).is_some(),
            tree_locked: self.with_descendants(id).iter().all(|&d| levels.of(&self.uid(d)) == AiLevel::Locked),
        })
    }

    /// Set each note in `uids` to `to` where `change` says so, then cut the
    /// chats if one the AI could read is now locked; one transaction.
    fn set_levels(&self, uids: &[String], change: impl Fn(Option<AiLevel>, AiLevel) -> Option<AiLevel>) -> Result<(), EngineError> {
        let levels = ai_marks::levels_in(&self.conn)?;
        learning_skills_store::in_tx(&self.conn, || {
            let mut closed = false;
            for uid in uids {
                let read = levels.of(uid);
                if let Some(to) = change(levels.own(uid), read) {
                    // An unlock of its own lock puts back what the note was
                    // before it: Hands Off, or open (unlock-restores-hands-off.md).
                    let to = if to == AiLevel::None && levels.own(uid) == Some(AiLevel::Locked) { ai_marks::restored_level_in(&self.conn, uid)? } else { to };
                    ai_marks::set_ai_level_in(&self.conn, uid, to)?;
                    closed |= to == AiLevel::Locked && read != AiLevel::Locked;
                }
            }
            // A phone with no chat yet has no chat tables: nothing to cut.
            if closed && has_chats(&self.conn)? {
                chat::cut_chats_in(&self.conn)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}

fn has_chats(conn: &rusqlite::Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('chats', 'chat_lines')", [], |r| r.get::<_, i64>(0)).map(|n| n == 2)
}

impl Engine {
    /// Note `uid`'s level, as the AI reads it.
    pub fn ai_level(&self, uid: String) -> Result<AiLevelView, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            s.level_view(id)
        })
    }

    /// Lock from AI, AI Hands Off, or open, for this note only. A note
    /// locked from above, locked by hand, gets a lock of its own, so it
    /// stays locked if the one above opens. Opening takes away only its own
    /// mark: a note held by a lock or Hands Off above stays held, and gets
    /// nothing written, as on the Mac (lock-holds-below.md). Unlocking its
    /// own lock puts back what it was before: Hands Off if it was, and the
    /// view says what it reads. Hands Off on a note that reads as locked is
    /// refused: unlock it first. Locking a note the AI could read cuts
    /// every chat (none resumes, what they had isn't sent again).
    pub fn set_ai_level(&self, uid: String, level: AiLevelChoice) -> Result<AiLevelView, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let to = AiLevel::from(level);
            let levels = ai_marks::levels_in(&s.conn)?;
            if to == AiLevel::HandsOff && levels.of(&uid) == AiLevel::Locked {
                return Err(EngineError::NotEditable { reason: UNLOCK_FIRST.into() });
            }
            // Nothing to write when its own mark says so already, or when a
            // note with no mark of its own is opened: open already, or held
            // from above, where a mark would sync and change nothing. A note
            // locked only from above, locked by hand, gets a lock of its own
            // (as the Mac).
            s.set_levels(std::slice::from_ref(&uid), |own, _| match own {
                Some(o) if o == to => None,
                None if to == AiLevel::None => None,
                _ => Some(to),
            })?;
            s.level_view(id)
        })
    }

    /// Every note that reads as locked from AI (its own mark, or under a
    /// locked note), in tree order: one read of the marks, the rule every
    /// AI path uses. For the tree's lock icons; read again after a sync
    /// round and after a lock change. Marks that can't be read are an
    /// error, never an empty list.
    pub fn locked_notes(&self) -> Result<Vec<String>, EngineError> {
        self.with(|s| {
            let levels = ai_marks::levels_in(&s.conn)?;
            let mut out = Vec::new();
            for &root in s.lib.roots() {
                for id in s.with_descendants(root) {
                    let uid = s.uid(id);
                    if levels.of(&uid) == AiLevel::Locked {
                        out.push(uid);
                    }
                }
            }
            Ok(out)
        })
    }

    /// Lock This and Everything Under It (`locked`), or unlock them all:
    /// every note under it too, in one transaction. Locking raises each
    /// note's own mark to Locked (a hands-off one too); unlocking gives
    /// each with a lock of its own what it was before (Hands Off, or open),
    /// as the Mac's `toggle_subtree_in` does. One held by a lock above the
    /// tree stays locked, with nothing written.
    pub fn set_tree_locked(&self, uid: String, locked: bool) -> Result<AiLevelView, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let uids: Vec<String> = s.with_descendants(id).into_iter().map(|d| s.uid(d)).collect();
            s.set_levels(&uids, |own, _| match locked {
                true => (own != Some(AiLevel::Locked)).then_some(AiLevel::Locked),
                false => (own == Some(AiLevel::Locked)).then_some(AiLevel::None),
            })?;
            s.level_view(id)
        })
    }
}
