//! A round where the hub refuses the chats' or the AI locks' changes:
//! the notes go, those wait, and the engine's report says how many were
//! refused, so an app can say a lock or a chat is waiting.

use super::*;
use crate::blocks_tests::engine;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use learning_skills_store::ai_marks::{AiLevel, set_ai_level_in};
use learning_skills_store::change::{Change, Op};
use learning_skills_store::chat::{ChatLine, Sending, save_and_send_chat_in};

/// A hub that reads chats and AI changes, and refuses those it's told to.
struct Refusing {
    inner: FakeTransport,
    chats: std::cell::Cell<bool>,
    ai: std::cell::Cell<bool>,
}

impl Transport for Refusing {
    fn reads_chats(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[Change]) -> Result<learning_skills_sync::PushResult, TransportError> {
        if self.chats.get() && changes.iter().any(|c| c.op.is_chat()) {
            return Err(TransportError::Permanent("SYNC TEST: no chats here".into()));
        }
        if self.ai.get() && changes.iter().any(|c| matches!(c.op, Op::NoteAiAccessSet { .. })) {
            return Err(TransportError::Permanent("SYNC TEST: no locks here".into()));
        }
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
}

fn waiting(e: &Engine, like: &str) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE pushed = 0 AND kind LIKE ?", [like], |r| r.get(0))?)).unwrap()
}

#[test]
fn refused_chats_and_locks_are_in_the_report_and_wait() {
    let e = engine("sync-refused");
    e.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some("sync-refused"))?)).unwrap();
    let note = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    e.with(|s| Ok(set_ai_level_in(&s.conn, &note, AiLevel::Locked).map(drop)?)).unwrap();
    e.with(|s| learning_skills_store::chat::migrate_chat_sync(&s.conn).map(drop).map_err(|message| EngineError::Other { message })).unwrap();
    let lines = [(None, ChatLine::new("user", "SYNC TEST hello")), (None, ChatLine::new("assistant", "SYNC TEST hi"))];
    e.with(|s| Ok(save_and_send_chat_in(&mut s.conn, None, "SYNC TEST chat", &lines, &[], 2, &Sending { open_from: None, providers: &[] }).map(drop)?)).unwrap();
    let (chats, locks) = (waiting(&e, "chat_%"), waiting(&e, "ai_access"));
    assert!(chats > 0 && locks > 0, "{chats} chat and {locks} lock changes to send");

    let t = Refusing { inner: FakeTransport::new(fake_hub("sync-refused")), chats: true.into(), ai: true.into() };
    let r = e.sync_via(&t, true, 800).unwrap();
    assert!(r.pushed > 0, "the note went");
    assert_eq!((r.chats_refused, r.ai_access_refused), (chats as u32, locks as u32), "the report says what was refused");
    assert_eq!((waiting(&e, "chat_%"), waiting(&e, "ai_access")), (chats, locks), "they wait");

    // The hub takes locks now, not chats yet.
    t.ai.set(false);
    let r = e.sync_via(&t, true, 800).unwrap();
    assert_eq!((r.chats_refused, r.ai_access_refused), (chats as u32, 0));
    assert_eq!((waiting(&e, "chat_%"), waiting(&e, "ai_access")), (chats, 0));
    t.chats.set(false);
    let r = e.sync_via(&t, true, 800).unwrap();
    assert_eq!((r.chats_refused, r.ai_access_refused), (0, 0));
    assert_eq!(waiting(&e, "chat_%"), 0, "the chat went");
}
