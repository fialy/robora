//! The trash (`docs/design/trash.md`): a view of the tombstones a delete
//! leaves in `note_sync`, nothing new on the wire or in the schema.
//!
//! - Listed: notes deleted in the last 30 days, but not a delete "Empty"
//!   was shown and hid (local `meta`, not synced).
//! - Restored: the card written back with its uid, slug, title and
//!   blocks (ids kept), then a `NoteCreated` and a `NoteBodySet`. The body
//!   change makes a restore count as an edit, so a delete made elsewhere
//!   without seeing it loses to it, as any delete loses to an edit; one
//!   made after seeing it wins.
//! - Emptied: the rows that were shown are hidden, each by its uid and the
//!   clock of the delete shown; a later delete of the same note shows. If
//!   the list changed while asking, nothing is hidden. The tombstones stay,
//!   with their text, so a late edit from another device is still
//!   recognised.

use crate::change::{Change, Op, hash};
use crate::log::{self, NoteSync};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};

/// How long a deleted note is listed.
pub const KEEP_MS: u64 = 30 * 24 * 3600 * 1000;

/// The newest delete clock the last "Empty" hid. Read alone by older
/// builds, and here only when `META_EMPTIED_UIDS` isn't written yet.
pub const META_EMPTIED_BEFORE: &str = "trash.emptied_before";

/// The deletes "Empty" hid: a JSON object, uid → the clock of the delete
/// that was shown. A note is hidden while its delete is no newer.
pub const META_EMPTIED_UIDS: &str = "trash.emptied_uids";

#[derive(Debug, Clone, PartialEq)]
pub struct Trashed {
    pub uid: String,
    pub title: String,
    /// Its parent when it was deleted (may be trashed too, or gone).
    pub parent_uid: Option<String>,
    pub deleted_ms: u64,
    /// The clock of its delete: with `uid`, what "Empty" was shown.
    pub deleted_hlc: String,
}

/// What "Empty" did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptied {
    Done,
    /// The list wasn't what was shown any more: nothing was hidden.
    Changed,
}

#[derive(Debug)]
pub enum RestoreError {
    NotTrashed,
    /// Another note here has its slug.
    SlugTaken(String),
    Db(rusqlite::Error),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::NotTrashed => write!(f, "that note isn't in the trash"),
            RestoreError::SlugTaken(_) => write!(f, "It can't be restored: another note here already uses its link name."),
            RestoreError::Db(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RestoreError {}

impl From<rusqlite::Error> for RestoreError {
    fn from(e: rusqlite::Error) -> Self {
        RestoreError::Db(e)
    }
}

fn wall_ms(hlc: &str) -> u64 {
    crate::hlc::Hlc::parse(hlc).map_or(0, |h| h.wall_ms)
}

/// What "Empty" hid on this device.
enum Hidden {
    /// An older build's Empty: every delete up to this clock.
    Before(String),
    /// uid → the clock of the delete that was shown.
    Shown(HashMap<String, String>),
}

impl Hidden {
    fn read(conn: &Connection) -> Hidden {
        match crate::read_meta_in(conn, META_EMPTIED_UIDS) {
            Some(json) => Hidden::Shown(serde_json::from_str(&json).unwrap_or_default()),
            None => Hidden::Before(crate::read_meta_in(conn, META_EMPTIED_BEFORE).unwrap_or_default()),
        }
    }

    fn hides(&self, ns: &NoteSync) -> bool {
        match self {
            Hidden::Before(cutoff) => ns.deleted_hlc.as_str() <= cutoff.as_str(),
            Hidden::Shown(map) => map.get(&ns.uid).is_some_and(|seen| ns.deleted_hlc.as_str() <= seen.as_str()),
        }
    }
}

/// A tombstone of a note that was here: one a device never had (a delete
/// pulled before its creation) has no slug, and nothing to restore.
fn in_trash(ns: &NoteSync, hidden: &Hidden, now_ms: u64) -> bool {
    ns.deleted && !ns.slug.is_empty() && !hidden.hides(ns) && wall_ms(&ns.deleted_hlc) + KEEP_MS > now_ms
}

/// The notes in the trash at `now_ms`, the latest deleted first.
pub fn trashed(conn: &Connection, now_ms: u64) -> rusqlite::Result<Vec<Trashed>> {
    let hidden = Hidden::read(conn);
    let mut out: Vec<(String, Trashed)> = NoteSync::all(conn)?
        .into_iter()
        .filter(|ns| in_trash(ns, &hidden, now_ms))
        .map(|ns| {
            let t = Trashed {
                uid: ns.uid,
                title: ns.title,
                parent_uid: ns.parent_uid,
                deleted_ms: wall_ms(&ns.deleted_hlc),
                deleted_hlc: ns.deleted_hlc.clone(),
            };
            (ns.deleted_hlc, t)
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.uid.cmp(&b.1.uid)));
    Ok(out.into_iter().map(|(_, t)| t).collect())
}

/// "Empty": hides the rows that were `shown` (uid, delete clock), as
/// drawn when it was pressed. If the list holds anything else now,
/// nothing is hidden and it's `Changed`. Only this device; nothing is
/// sent and no text is removed.
pub fn empty(conn: &Connection, shown: &[(String, String)]) -> rusqlite::Result<Emptied> {
    let now_ms = crate::now_ms();
    let tx = conn.unchecked_transaction()?;
    let seen: HashSet<(&str, &str)> = shown.iter().map(|(u, h)| (u.as_str(), h.as_str())).collect();
    if trashed(&tx, now_ms)?.iter().any(|t| !seen.contains(&(t.uid.as_str(), t.deleted_hlc.as_str()))) {
        return Ok(Emptied::Changed);
    }
    let all = NoteSync::all(&tx)?;
    let mut map = match Hidden::read(&tx) {
        Hidden::Shown(map) => map,
        // An older build's cutoff: what it hides stays hidden.
        Hidden::Before(cutoff) => {
            let old = Hidden::Before(cutoff);
            all.iter().filter(|ns| ns.deleted && old.hides(ns)).map(|ns| (ns.uid.clone(), ns.deleted_hlc.clone())).collect()
        }
    };
    for (uid, hlc) in shown {
        let e = map.entry(uid.clone()).or_default();
        if hlc.as_str() > e.as_str() {
            *e = hlc.clone();
        }
    }
    // Past the 30 days nothing is listed anyway.
    map.retain(|_, hlc| wall_ms(hlc) + KEEP_MS > now_ms);
    let json = serde_json::to_string(&map).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    crate::write_meta_in(&tx, META_EMPTIED_UIDS, &json)?;
    // For older builds, which read only this: the newest delete shown.
    if let Some(newest) = shown.iter().map(|(_, h)| h).max() {
        let before = crate::read_meta_in(&tx, META_EMPTIED_BEFORE).unwrap_or_default();
        if newest.as_str() > before.as_str() {
            crate::write_meta_in(&tx, META_EMPTIED_BEFORE, newest)?;
        }
    }
    tx.commit()?;
    Ok(Emptied::Done)
}

/// The body to bring back: the newest body change of ours still waiting
/// for the hub (an edit made just before the delete), else the last
/// agreed one.
fn last_body(conn: &Connection, ns: &NoteSync) -> rusqlite::Result<String> {
    let payloads: Vec<String> = conn
        .prepare("SELECT payload FROM pending_changes WHERE uid = ? AND kind IN ('body', 'created') AND pushed = 0 ORDER BY rowid DESC")?
        .query_map(params![ns.uid], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for p in payloads {
        if let Some(Change { op: Op::NoteBodySet { body, .. } | Op::NoteCreated { body, .. }, .. }) = Change::from_json(&p) {
            return Ok(body);
        }
    }
    Ok(ns.base_body.clone())
}

fn next_local_id(conn: &Connection) -> rusqlite::Result<i64> {
    let max: i64 = conn.query_row(
        "SELECT max(coalesce((SELECT max(id) FROM cards), 0), coalesce((SELECT max(doc_id) FROM blocks), 0),
                    coalesce((SELECT max(from_id) FROM links), 0))",
        [],
        |r| r.get(0),
    )?;
    Ok(max + 1)
}

/// Restore `uid` and every note under it still in the trash, parents
/// before children, siblings in their old order. A note whose parent is
/// neither here nor coming back goes to the top level. Returns the uids
/// brought back, in that order. Run inside a transaction; the caller
/// reads the library again.
pub fn restore(conn: &Connection, uid: &str, now_ms: u64) -> Result<Vec<String>, RestoreError> {
    let hidden = Hidden::read(conn);
    let all = NoteSync::all(conn)?;
    let first = all.iter().find(|ns| ns.uid == uid).filter(|ns| in_trash(ns, &hidden, now_ms)).ok_or(RestoreError::NotTrashed)?;
    let mut children: HashMap<&str, Vec<&NoteSync>> = HashMap::new();
    // Only notes still in the trash come back with it: not a child
    // deleted on its own long ago, or one emptied from the trash.
    for ns in all.iter().filter(|ns| in_trash(ns, &hidden, now_ms)) {
        if let Some(p) = ns.parent_uid.as_deref() {
            children.entry(p).or_default().push(ns);
        }
    }
    let mut order = vec![first];
    let mut i = 0;
    while i < order.len() {
        let mut kids = children.get(order[i].uid.as_str()).cloned().unwrap_or_default();
        kids.sort_by(|a, b| a.order_key.cmp(&b.order_key).then_with(|| a.uid.cmp(&b.uid)));
        order.extend(kids);
        i += 1;
    }
    let live: HashSet<&str> = all.iter().filter(|ns| !ns.deleted && ns.local_id.is_some()).map(|ns| ns.uid.as_str()).collect();
    // Locks as they read before the restore: a note that goes to the top
    // because the note above it stays deleted must not lose a lock it had
    // only from above (trash.md §6, 8).
    let levels = crate::ai_marks::levels_in(conn)?;
    let by_uid: HashMap<&str, &NoteSync> = all.iter().map(|ns| (ns.uid.as_str(), ns)).collect();
    let mut keep_locked = Vec::new();
    let mut back: HashMap<String, i64> = HashMap::new();
    let mut parents = HashSet::new();
    for ns in order {
        let mut ns = ns.clone();
        let parent_uid = ns.parent_uid.clone().filter(|p| live.contains(p.as_str()) || back.contains_key(p));
        if parent_uid.is_none() && ns.parent_uid.is_some() && crate::ai_marks::locked_from_above(&levels, &by_uid, &ns) {
            keep_locked.push(ns.uid.clone());
        }
        let parent: Option<i64> = match &parent_uid {
            Some(p) => match back.get(p) {
                Some(&id) => Some(id),
                None => conn.query_row("SELECT id FROM cards WHERE uid = ?", params![p], |r| r.get(0)).optional()?,
            },
            None => None,
        };
        if conn.query_row("SELECT 1 FROM cards WHERE slug = ?", params![ns.slug], |_| Ok(())).optional()?.is_some() {
            return Err(RestoreError::SlugTaken(ns.slug));
        }
        let body = last_body(conn, &ns)?;
        let id = next_local_id(conn)?;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        conn.execute(
            "INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at, uid, order_key)
             VALUES (?, ?, 0, ?, ?, ?, ?, ?, ?)",
            params![id, parent, ns.slug, ns.title, t, t, ns.uid, ns.order_key],
        )?;
        log::write_body(conn, id, &ns.slug, &body)?;
        // Our own delete not sent yet: it never goes.
        conn.execute("DELETE FROM pending_changes WHERE uid = ? AND kind = 'deleted' AND pushed = 0", params![ns.uid])?;
        let c = log::emit(
            conn,
            Op::NoteCreated {
                uid: ns.uid.clone(),
                parent_uid: parent_uid.clone(),
                order_key: ns.order_key.clone(),
                title: ns.title.clone(),
                slug: ns.slug.clone(),
                body: body.clone(),
            },
        )?;
        log::add_move(conn, &c.id, &ns.uid, &c.hlc, parent_uid.as_deref(), &ns.order_key)?;
        // A body change too: a device that has the tombstone keeps its own
        // agreed body on a revive, and a body change on a deleted note
        // brings it back whatever the clocks say.
        log::emit(conn, Op::NoteBodySet { uid: ns.uid.clone(), base_rev: ns.rev, body })?;
        ns.deleted = false;
        ns.local_id = Some(id);
        ns.parent_uid = parent_uid;
        ns.place_hlc = c.hlc;
        ns.body_hash = hash(&log::body_rows(conn, id)?);
        ns.save(conn)?;
        parents.insert(parent);
        back.insert(ns.uid.clone(), id);
    }
    for p in parents {
        renumber(conn, p)?;
    }
    for uid in keep_locked {
        crate::ai_marks::set_ai_level_in(conn, &uid, crate::ai_marks::AiLevel::Locked)?;
    }
    let mut out: Vec<(i64, String)> = back.into_iter().map(|(u, id)| (id, u)).collect();
    out.sort();
    Ok(out.into_iter().map(|(_, u)| u).collect())
}

/// `position` in one sibling list, by order key (as sync's `materialize`).
fn renumber(conn: &Connection, parent: Option<i64>) -> rusqlite::Result<()> {
    let rows: Vec<(String, String, i64, i64)> = conn
        .prepare("SELECT order_key, uid, id, position FROM cards WHERE parent IS ?")?
        .query_map(params![parent], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut rows = rows;
    rows.sort();
    for (i, (.., id, pos)) in rows.iter().enumerate() {
        if *pos != i as i64 {
            conn.execute("UPDATE cards SET position = ? WHERE id = ?", params![i as i64, id])?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "trash_tests.rs"]
mod tests;
