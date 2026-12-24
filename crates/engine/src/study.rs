//! Study sessions: the app's `study_sessions` / `study_items` tables
//! (`learning_skills_store::study`), for a device that runs one session at
//! a time. A session's visited notes are items of kind `note`, keyed by
//! the note's slug and labelled by its title, each note once per session,
//! as the desktop app records them.

use crate::{Engine, EngineError, State, title_of};
use learning_skills_store::study::{self as st, StudySession};

/// A session as an editor shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionView {
    pub id: i64,
    pub name: String,
    /// Unix seconds.
    pub started: i64,
    pub ended: Option<i64>,
    /// When the current pause began; `None` while running (or ended).
    pub paused_at: Option<i64>,
    /// Time studied so far (or in all, once ended): its span less pauses.
    pub studied_secs: i64,
    /// How many notes (and files) were visited.
    pub items: u32,
    /// Synced from another device: its name. That device owns it, and
    /// it's read-only here. `None`: this device's.
    pub device: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StudyItemView {
    pub ts: i64,
    /// `note` (key: the note's slug) or `file` (key: a path).
    pub kind: String,
    pub key: String,
    pub label: String,
    /// A `note` item's note, if this library has it.
    pub uid: Option<String>,
}

/// Left open longer than this, a session is over: it ends at its last visit.
const STALE_SECS: i64 = 12 * 3600;

fn now() -> i64 {
    learning_skills_store::now()
}

fn view(s: &State, x: &StudySession, at: i64) -> Result<SessionView, EngineError> {
    let items: u32 = s.conn.query_row("SELECT count(*) FROM study_items WHERE session = ?", [x.id], |r| r.get(0))?;
    // A pause in progress stops the clock where it began.
    let end = x.ended.or(x.paused_at).unwrap_or(at);
    Ok(SessionView {
        id: x.id,
        name: x.name.clone(),
        started: x.started,
        ended: x.ended,
        paused_at: if x.ended.is_none() { x.paused_at } else { None },
        studied_secs: (end - x.started - x.paused_ms / 1000).max(0),
        items,
        device: st::owner_name_in(&s.conn, x.id)?,
    })
}

/// This device's open session, after ending one left open too long. A
/// session synced from another device is never it, so it's never ended
/// here (`open_session_in` takes only this device's).
fn open(s: &State) -> Result<Option<StudySession>, EngineError> {
    let Some(x) = st::open_session_in(&s.conn)? else { return Ok(None) };
    if now() - x.started < STALE_SECS {
        return Ok(Some(x));
    }
    let end = st::last_item_ts_in(&s.conn, x.id)?.unwrap_or(x.started).max(x.started);
    st::end_session_in(&s.conn, x.id, end)?;
    Ok(None)
}

/// Session `id` is here and this device's: another device's is
/// read-only here.
fn mine(s: &State, id: i64) -> Result<(), EngineError> {
    if !st::load_sessions(&s.conn)?.iter().any(|x| x.id == id) {
        return Err(EngineError::NotFound);
    }
    match st::owner_name_in(&s.conn, id)? {
        Some(device) => Err(EngineError::Other { message: format!("This session is from {device}, so it can only be changed there.") }),
        None => Ok(()),
    }
}

fn no_session() -> EngineError {
    EngineError::Other { message: "no study session is running".into() }
}

impl Engine {
    /// The session running or paused now, if any.
    pub fn study_current(&self) -> Result<Option<SessionView>, EngineError> {
        self.with(|s| open(s)?.map(|x| view(s, &x, now())).transpose())
    }

    /// Start a session named `name` (trimmed); blank, it's named for now
    /// in this device's local time, as every device names it ("Study · Dec
    /// 9, 07:05", `study::session_name`). One already open is carried on
    /// (and resumed if paused) instead.
    pub fn study_start(&self, name: String) -> Result<SessionView, EngineError> {
        crate::capped("session's name", &name, crate::caps::TITLE)?;
        self.with(|s| {
            let t = now();
            let id = match open(s)? {
                Some(x) => {
                    st::resume_session_in(&s.conn, x.id, t)?;
                    x.id
                }
                None => {
                    let name = match name.trim() {
                        "" => st::session_name(t),
                        n => n.to_string(),
                    };
                    st::start_session_in(&s.conn, &name, t)?
                }
            };
            let x = st::load_sessions(&s.conn)?.into_iter().find(|y| y.id == id).ok_or_else(no_session)?;
            view(s, &x, t)
        })
    }

    pub fn study_pause(&self) -> Result<SessionView, EngineError> {
        self.with(|s| {
            let x = open(s)?.ok_or_else(no_session)?;
            st::pause_session_in(&s.conn, x.id, now())?;
            let x = st::open_session_in(&s.conn)?.ok_or_else(no_session)?;
            view(s, &x, now())
        })
    }

    pub fn study_resume(&self) -> Result<SessionView, EngineError> {
        self.with(|s| {
            let x = open(s)?.ok_or_else(no_session)?;
            st::resume_session_in(&s.conn, x.id, now())?;
            let x = st::open_session_in(&s.conn)?.ok_or_else(no_session)?;
            view(s, &x, now())
        })
    }

    /// End the open session; it comes back as ended.
    pub fn study_stop(&self) -> Result<SessionView, EngineError> {
        self.with(|s| {
            let x = open(s)?.ok_or_else(no_session)?;
            st::end_session_in(&s.conn, x.id, now())?;
            let x = st::load_sessions(&s.conn)?.into_iter().find(|y| y.id == x.id).ok_or_else(no_session)?;
            view(s, &x, now())
        })
    }

    /// Note `uid` was opened: recorded in the open session (running or
    /// paused), once per session. `false`: no session, or seen already.
    pub fn study_visit(&self, uid: String) -> Result<bool, EngineError> {
        self.with(|s| match open(s)? {
            Some(x) => visit(s, x.id, &uid, now()),
            None => Ok(false),
        })
    }

    /// Every session, the latest first.
    pub fn study_sessions(&self) -> Result<Vec<SessionView>, EngineError> {
        self.with(|s| {
            let _ = open(s)?; // a stale one ends first
            let t = now();
            st::load_sessions(&s.conn)?.iter().map(|x| view(s, x, t)).collect()
        })
    }

    /// Rename session `id`, one of this device's own: the name trimmed,
    /// not empty, at most a title's length. The new name syncs.
    pub fn study_rename(&self, id: i64, name: String) -> Result<SessionView, EngineError> {
        crate::capped("session's name", &name, crate::caps::TITLE)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(EngineError::Other { message: "The session's name can't be empty.".into() });
        }
        self.with(|s| {
            mine(s, id)?;
            st::rename_session_in(&s.conn, id, name)?;
            let x = st::load_sessions(&s.conn)?.into_iter().find(|y| y.id == id).ok_or(EngineError::NotFound)?;
            view(s, &x, now())
        })
    }

    /// Delete session `id`, one of this device's own, and its visits, on
    /// this device only: a delete doesn't sync, and the other devices keep
    /// the session (as the Mac's delete says). The open one may be
    /// deleted; then none is open.
    pub fn study_delete(&self, id: i64) -> Result<(), EngineError> {
        self.with(|s| {
            mine(s, id)?;
            st::delete_session_in(&mut s.conn, id)?;
            Ok(())
        })
    }

    /// A session's visits, in order.
    pub fn study_items(&self, session: i64) -> Result<Vec<StudyItemView>, EngineError> {
        self.with(|s| {
            let mut q = s.conn.prepare("SELECT ts, kind, key, label FROM study_items WHERE session = ? ORDER BY ts, rowid")?;
            let rows: Vec<(i64, String, String, Option<String>)> =
                q.query_map([session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
            Ok(rows
                .into_iter()
                .map(|(ts, kind, key, label)| {
                    let uid = (kind == "note").then(|| s.lib.id_for_slug(&key).map(|id| s.uid(id))).flatten();
                    StudyItemView { ts, label: label.unwrap_or_else(|| key.clone()), kind, key, uid }
                })
                .collect())
        })
    }
}

fn visit(s: &State, session: i64, uid: &str, t: i64) -> Result<bool, EngineError> {
    let id = s.id(uid)?;
    let slug = s.lib.slug(id).unwrap_or_default().to_string();
    if slug.is_empty() {
        return Ok(false);
    }
    let seen: bool = s.conn.query_row(
        "SELECT count(*) > 0 FROM study_items WHERE session = ? AND kind = 'note' AND key = ?",
        rusqlite::params![session, slug],
        |r| r.get(0),
    )?;
    if seen {
        return Ok(false);
    }
    let label = s.lib.get(id).map(title_of).unwrap_or_default();
    st::add_study_item_in(&s.conn, session, t, "note", &slug, &label)?;
    Ok(true)
}
