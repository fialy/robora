//! Starting over (hub-went-back.md, step B): the hub's log went back (the
//! Mac's `library.db` restored from a backup, say), so this device reads
//! it again from the start and sends back what the hub lost, as its notes
//! are now. Nothing here talks to the network: the engine pulls and
//! pushes as in any round.
//!
//! 1. `begin`: what the device knew of the hub's versions is forgotten
//!    (each note's `rev` and `base_body`), and so are its cursor and
//!    what the hub had taken but not handed back. The notes as shown
//!    are untouched.
//! 2. The log, read again from its start (`apply`'s restating batches):
//!    a change applied here before only teaches the hub's version again,
//!    so that version is the base of any merge, as it is for every
//!    device. A new one (made after the restore) applies as usual; if the
//!    note here differs from the hub's version just before it, our body
//!    is queued first, so the two merge (both versions kept) instead of
//!    ours being overwritten (`before_new`).
//! 3. `finish`: what the hub hasn't, queued to go: a note it never had (as
//!    its creation, with its first id and clock), a body that differs, a
//!    title or a placement newer than any it has (at the clock it was
//!    made, so the same one wins everywhere), a delete it lost. A note
//!    the hub has as it is here costs nothing. Every AI mark held here
//!    goes again too (`ai_marks::restate_in`): a lock the hub lost must
//!    still reach a device that never had it. So does every chat line the log
//!    didn't show (`chat::restate_in`), with its chat, title and delete:
//!    a chat survives as long as any device holds it.
//!
//! Each step is one transaction; `META_RESTATING` says a start over is
//! under way, so a crash anywhere is finished by the next round. While it
//! is, nothing is pushed.

use learning_skills_store::change::{Change, Op};
use learning_skills_store::log::{self, NoteSync, body_rows};
use learning_skills_store::{now, read_meta_in, write_meta_in};
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) fn is_on(conn: &Connection) -> bool {
    read_meta_in(conn, log::META_RESTATING).as_deref() == Some("1")
}

/// Step 1, on the hub's word.
pub(crate) fn begin(conn: &Connection) -> rusqlite::Result<()> {
    learning_skills_store::in_tx(conn, || {
        for k in [log::META_CURSOR, log::META_CURSOR_ID, log::META_CURSOR_FP, log::META_ACKED] {
            conn.execute("DELETE FROM meta WHERE key = ?", [k])?;
        }
        write_meta_in(conn, log::META_RESTATING, "1")?;
        conn.execute_batch("DELETE FROM restate_seen; DELETE FROM restate_hub; DELETE FROM restate_mine; DELETE FROM restate_sessions; DELETE FROM restate_visits; DELETE FROM restate_marks; DELETE FROM restate_covers; DELETE FROM restate_chats; DELETE FROM restate_chat_parts; DELETE FROM restate_chat_titles; DELETE FROM restate_chat_deletes;")?;
        // The version agreed here, before it's forgotten: the change it
        // came from, its clock and its body.
        let agreed: Vec<(String, String, Option<String>, Option<String>)> = conn
            .prepare("SELECT ns.uid, ns.base_body, nb.change_id, nb.hlc FROM note_sync ns LEFT JOIN note_base nb ON nb.uid = ns.uid WHERE ns.rev > 0")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        for (uid, body, change_id, hlc) in agreed {
            conn.execute(
                "INSERT INTO restate_mine(uid, change_id, hlc, body) VALUES (?, ?, ?, ?)",
                params![uid, change_id, hlc.unwrap_or_default(), body],
            )?;
        }
        // Taken by the hub, not handed back: it lost them, or hands them
        // back as the log is read again. Either way they're not waited for.
        conn.execute("DELETE FROM pending_changes WHERE pushed = 1", [])?;
        conn.execute("UPDATE note_sync SET rev = 0, base_body = '[]'", [])?;
        Ok(())
    })
}

/// What the log says, as it's read again: every change id, and each
/// note's latest title clock and last word on deletion.
pub(crate) fn seen(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    conn.execute("INSERT OR IGNORE INTO restate_seen(change_id) VALUES (?)", [&c.id])?;
    match &c.op {
        Op::SessionStarted { uid, .. } => {
            conn.execute("INSERT OR IGNORE INTO restate_sessions(uid) VALUES (?)", [uid])?;
            return Ok(());
        }
        Op::SessionUpdated { uid, rev, .. } => {
            conn.execute(
                "INSERT INTO restate_sessions(uid, rev) VALUES (?1, ?2) ON CONFLICT(uid) DO UPDATE SET rev = max(rev, ?2)",
                params![uid, rev],
            )?;
            return Ok(());
        }
        Op::ItemVisited { uid, .. } => {
            conn.execute("INSERT OR IGNORE INTO restate_visits(uid) VALUES (?)", [uid])?;
            return Ok(());
        }
        // Chats (8a): what the log holds of each.
        Op::ChatCreated { uid, .. } => {
            conn.execute("INSERT OR IGNORE INTO restate_chats(uid) VALUES (?)", [uid])?;
            return Ok(());
        }
        Op::ChatLineAdded { uid, part, parts, .. } => {
            conn.execute("INSERT OR IGNORE INTO restate_chat_parts(uid, part, parts) VALUES (?, ?, ?)", params![uid, part, parts])?;
            return Ok(());
        }
        Op::ChatRenamed { uid, .. } => {
            conn.execute(
                "INSERT INTO restate_chat_titles(uid, hlc) VALUES (?1, ?2) ON CONFLICT(uid) DO UPDATE SET hlc = max(hlc, ?2)",
                params![uid, c.hlc],
            )?;
            return Ok(());
        }
        Op::ChatDeleted { uid, .. } => {
            conn.execute("INSERT OR IGNORE INTO restate_chat_deletes(uid) VALUES (?)", [uid])?;
            return Ok(());
        }
        Op::NoteAiAccessSet { mark, covers, .. } => {
            conn.execute("INSERT OR IGNORE INTO restate_marks(mark_uid) VALUES (?)", [mark])?;
            for m in covers {
                conn.execute("INSERT OR IGNORE INTO restate_covers(mark_uid, covered_by) VALUES (?, ?)", params![m, mark])?;
            }
            return Ok(());
        }
        _ => {}
    }
    let (title, deleted): (Option<&str>, Option<i64>) = match &c.op {
        Op::NoteCreated { .. } => (Some(&c.hlc), None),
        Op::NoteRenamed { .. } => (Some(&c.hlc), Some(0)),
        Op::NoteBodySet { .. } => (None, Some(0)),
        Op::NoteDeleted { .. } => (None, Some(1)),
        _ => return Ok(()),
    };
    conn.execute("INSERT OR IGNORE INTO restate_hub(uid) VALUES (?)", [c.op.uid()])?;
    if let Some(h) = title {
        conn.execute("UPDATE restate_hub SET title_hlc = ?2 WHERE uid = ?1 AND title_hlc < ?2", params![c.op.uid(), h])?;
    }
    if let Some(d) = deleted {
        conn.execute("UPDATE restate_hub SET deleted = ? WHERE uid = ?", params![d, c.op.uid()])?;
    }
    Ok(())
}

/// A change applied here before (or our own): only the hub's version of
/// its note, learnt again. The note as shown stays as it is. The very
/// change the version agreed here came from: that version, as kept here
/// (a creation sent again with its first id may carry another body).
pub(crate) fn hub_version(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    let Some(mut ns) = NoteSync::load(conn, c.op.uid())? else { return Ok(()) };
    let mine: Option<String> =
        conn.query_row("SELECT body FROM restate_mine WHERE uid = ? AND change_id = ?", params![ns.uid, c.id], |r| r.get(0)).optional()?;
    match &c.op {
        Op::NoteBodySet { base_rev, body, .. } if base_rev + 1 >= ns.rev => {
            ns.rev = base_rev + 1;
            ns.base_body = mine.unwrap_or_else(|| body.clone());
        }
        Op::NoteCreated { body, .. } if ns.rev == 0 => {
            ns.rev = 1;
            ns.base_body = mine.unwrap_or_else(|| body.clone());
        }
        _ => return Ok(()),
    }
    log::set_base_change(conn, c)?;
    ns.save(conn)
}

/// A change made after the restore, about to apply: if it sets or
/// deletes a note whose body here isn't the hub's version just before it,
/// ours is queued first (unless an edit of ours already waits), so it
/// merges with theirs or keeps the note, instead of being lost.
pub(crate) fn before_new(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    if !matches!(c.op, Op::NoteBodySet { .. } | Op::NoteDeleted { .. }) {
        return Ok(());
    }
    let Some(ns) = NoteSync::load(conn, c.op.uid())? else { return Ok(()) };
    if ns.deleted || waits(conn, &ns.uid, &["body", "created"])? {
        return Ok(());
    }
    // A delete by the device that made the version agreed here saw it:
    // ours is that version, not an edit it missed, so the delete stands.
    if matches!(c.op, Op::NoteDeleted { .. }) && made_by(conn, &ns.uid)?.is_some_and(|d| Some(d) == device_of(&c.hlc)) {
        return Ok(());
    }
    let Some(ours) = shown_body(conn, &ns)? else { return Ok(()) };
    if !same_body(&ours, &ns.base_body) {
        queue_body(conn, &ns.uid, ours)?;
    }
    Ok(())
}

/// Paired with hub `hub_id`: kept here. Another hub than the one this
/// device was paired with (a new Mac) is read from its start, and what it
/// lacks goes to it, as for a hub that went back: `true`. The same hub,
/// or the first known: nothing else changes. Only what faces the hub is
/// forgotten; the notes, waiting changes and files here all stay.
pub fn paired_with(conn: &Connection, hub_id: &str) -> rusqlite::Result<bool> {
    // From the network: kept only if it looks like an id.
    if hub_id.is_empty() || hub_id.len() > 128 || !hub_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Ok(false);
    }
    let before = read_meta_in(conn, log::META_HUB_ID);
    let other = before.as_deref().is_some_and(|b| b != hub_id);
    learning_skills_store::in_tx(conn, || {
        if other && !is_on(conn) {
            begin(conn)?;
        }
        write_meta_in(conn, log::META_HUB_ID, hub_id)
    })?;
    Ok(other)
}

/// Step 3: what the hub hasn't, queued to go. Returns how many notes.
pub(crate) fn finish(conn: &Connection) -> rusqlite::Result<usize> {
    let mut count = 0;
    learning_skills_store::in_tx(conn, || {
        let uids: Vec<String> = conn.prepare("SELECT uid FROM note_sync ORDER BY uid")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let mut notes = 0;
        for uid in uids {
            let Some(ns) = NoteSync::load(conn, &uid)? else { continue };
            if restate_note(conn, &ns)? {
                notes += 1;
                offer_pictures(conn, &ns)?;
            }
        }
        // Study sessions (this device's own): not notes, lost the same way.
        learning_skills_store::study::restate_in(conn)?;
        // AI marks (0a): every one held here, after the notes they mark.
        let (_, skipped) = learning_skills_store::ai_marks::restate_in(conn)?;
        if skipped > 0 {
            // The count only: no mark, note or title.
            eprintln!("start over: {skipped} AI marks the hub would refuse were not sent again");
        }
        // Chats (8a): every one held here the log didn't show whole.
        let (_, left) = learning_skills_store::chat::restate_in(conn)?;
        if left > 0 {
            // The count only: no chat, line or title.
            eprintln!("start over: {left} chat lines that can't go were not sent again");
        }
        conn.execute("DELETE FROM meta WHERE key = ?", [log::META_RESTATING])?;
        conn.execute_batch("DELETE FROM restate_seen; DELETE FROM restate_hub; DELETE FROM restate_mine; DELETE FROM restate_sessions; DELETE FROM restate_visits; DELETE FROM restate_marks; DELETE FROM restate_covers; DELETE FROM restate_chats; DELETE FROM restate_chat_parts; DELETE FROM restate_chat_titles; DELETE FROM restate_chat_deletes;")?;
        count = notes;
        Ok(())
    })?;
    Ok(count)
}

/// The pictures (and recordings) of a note sent again go up again too:
/// the restore may have lost them with it (the Mac's folder restored as
/// well). Each one this device has, once (by name, however many notes
/// show it); the hub keeps one it has already. A note in the backup whose
/// picture upload didn't make it isn't sent again, so neither is its
/// picture (hub-went-back.md).
fn offer_pictures(conn: &Connection, ns: &NoteSync) -> rusqlite::Result<()> {
    let Some(id) = ns.local_id.filter(|_| !ns.deleted) else { return Ok(()) };
    let blocks = learning_skills_store::library_io::read_doc_blocks(conn, id)?;
    for name in learning_skills_store::assets::refs(&blocks) {
        conn.execute("UPDATE assets SET pushed = 0 WHERE name = ? AND have = 1 AND pushed = 1", [&name])?;
    }
    Ok(())
}

fn restate_note(conn: &Connection, ns: &NoteSync) -> rusqlite::Result<bool> {
    let hub: Option<(String, i64)> =
        conn.query_row("SELECT title_hlc, deleted FROM restate_hub WHERE uid = ?", [&ns.uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if ns.deleted {
        // Deleted here, alive on the hub: the delete goes again, made
        // over the hub's version (refused if the hub has an edit since).
        let alive_there = ns.rev > 0 && hub.as_ref().is_none_or(|(_, d)| *d == 0);
        if alive_there && !waits(conn, &ns.uid, &["deleted"])? && !ns.deleted_hlc.is_empty() {
            queue(conn, None, &ns.deleted_hlc, Op::NoteDeleted { uid: ns.uid.clone() })?;
            return Ok(true);
        }
        // Deleted here, and the hub's log has no creation of it (the
        // restore lost both): its creation goes again first, as agreed
        // here, then the delete, so a device that never had the note gets
        // them in order, and one that sends the creation again later can't
        // bring it back unseen. One never agreed here (made and deleted
        // before it went) has nothing to send.
        let agreed: Option<String> = conn.query_row("SELECT body FROM restate_mine WHERE uid = ?", [&ns.uid], |r| r.get(0)).optional()?;
        if ns.rev == 0
            && hub.is_none()
            && !ns.deleted_hlc.is_empty()
            && let Some(body) = agreed
        {
            if !restate_creation(conn, ns, body)? {
                return Ok(false);
            }
            if !waits(conn, &ns.uid, &["deleted"])? {
                queue(conn, None, &ns.deleted_hlc, Op::NoteDeleted { uid: ns.uid.clone() })?;
            }
            after_restated(conn, &ns.uid)?;
            return Ok(true);
        }
        return Ok(false);
    }
    let Some(body) = shown_body(conn, ns)? else { return Ok(false) };
    if ns.rev == 0 {
        return restate_creation(conn, ns, body);
    }
    let mut any = false;
    if !waits(conn, &ns.uid, &["body", "created"])? && !same_body(&body, &ns.base_body) {
        queue_body(conn, &ns.uid, body)?;
        any = true;
    }
    let hub_title = hub.map(|(t, _)| t).unwrap_or_default();
    if ns.title_hlc > hub_title && !waits(conn, &ns.uid, &["renamed"])? {
        queue(conn, None, &ns.title_hlc, Op::NoteRenamed { uid: ns.uid.clone(), title: ns.title.clone() })?;
        any = true;
    }
    any |= restate_moves(conn, &ns.uid, None)?;
    Ok(any)
}

/// A note the hub's log has no creation of: its creation goes again,
/// with its first id and clock (a device that has it already skips it);
/// then its body as it is now (`body`) if that differs, its title and
/// moves, and our waiting changes to it after them. `false`: its creation
/// waits to go already.
fn restate_creation(conn: &Connection, ns: &NoteSync, body: String) -> rusqlite::Result<bool> {
    if waits(conn, &ns.uid, &["created"])? {
        return Ok(false);
    }
    let first: Option<(String, String, Option<String>, String)> = conn
        .query_row("SELECT change_id, hlc, parent_uid, order_key FROM moves WHERE uid = ? ORDER BY hlc LIMIT 1", [&ns.uid], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    let (id, hlc, parent_uid, order_key) = match first {
        Some((id, hlc, p, k)) => (Some(id), hlc, p, k),
        None => (None, log::tick(conn)?, ns.parent_uid.clone(), ns.order_key.clone()),
    };
    // With its first id it carries its first body, which a device that
    // had it took as its base: so only when that's the version agreed
    // here (known as it was); otherwise none, and the body follows as
    // a change of its own (a device that had the creation skips it).
    let mine: Option<(Option<String>, String)> =
        conn.query_row("SELECT change_id, body FROM restate_mine WHERE uid = ?", [&ns.uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let first_body = match mine {
        Some((Some(c), b)) if id.as_deref() == Some(c.as_str()) => b,
        _ if id.is_none() => body.clone(),
        _ => "[]".to_string(),
    };
    let op = Op::NoteCreated { uid: ns.uid.clone(), parent_uid, order_key, title: ns.title.clone(), slug: ns.slug.clone(), body: first_body.clone() };
    queue(conn, id.as_deref(), &hlc, op)?;
    if !same_body(&body, &first_body) && !waits(conn, &ns.uid, &["body"])? {
        queue_body(conn, &ns.uid, body)?;
    }
    if ns.title_hlc > hlc {
        queue(conn, None, &ns.title_hlc, Op::NoteRenamed { uid: ns.uid.clone(), title: ns.title.clone() })?;
    }
    restate_moves(conn, &ns.uid, id.as_deref())?;
    after_restated(conn, &ns.uid)?;
    Ok(true)
}

/// This device's own changes to the note still waiting go after what was
/// just sent again for it (an edit made over its creation, after it).
fn after_restated(conn: &Connection, uid: &str) -> rusqlite::Result<()> {
    // Sent ones too: one the hub refused before the start over waits.
    let waiting: Vec<(String, String, String, i64, String, String, i64)> = conn
        .prepare(
            "SELECT change_id, hlc, payload, created_at, uid, kind, sent FROM pending_changes
             WHERE uid = ? AND pushed = 0 AND change_id NOT IN (SELECT change_id FROM restated) ORDER BY rowid",
        )?
        .query_map([uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
        .collect::<Result<_, _>>()?;
    for (id, hlc, payload, at, uid, kind, sent) in waiting {
        conn.execute("DELETE FROM pending_changes WHERE change_id = ?", [&id])?;
        conn.execute(
            "INSERT INTO pending_changes(change_id, hlc, payload, created_at, uid, kind, sent) VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![id, hlc, payload, at, uid, kind, sent],
        )?;
    }
    Ok(())
}

/// The note's placements the hub's log hasn't (but `except`), with their
/// own ids and clocks.
fn restate_moves(conn: &Connection, uid: &str, except: Option<&str>) -> rusqlite::Result<bool> {
    let lost: Vec<(String, String, Option<String>, String)> = conn
        .prepare(
            "SELECT change_id, hlc, parent_uid, order_key FROM moves
             WHERE uid = ? AND change_id NOT IN (SELECT change_id FROM restate_seen)
               AND change_id NOT IN (SELECT change_id FROM pending_changes) ORDER BY hlc",
        )?
        .query_map([uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut any = false;
    for (id, hlc, parent_uid, order_key) in lost {
        if Some(id.as_str()) == except {
            continue;
        }
        queue(conn, Some(&id), &hlc, Op::NoteMoved { uid: uid.to_string(), parent_uid, order_key })?;
        any = true;
    }
    Ok(any)
}

/// The device that made the version agreed here before the start over.
fn made_by(conn: &Connection, uid: &str) -> rusqlite::Result<Option<String>> {
    let hlc: Option<String> = conn.query_row("SELECT hlc FROM restate_mine WHERE uid = ?", [uid], |r| r.get(0)).optional()?;
    Ok(hlc.as_deref().and_then(device_of))
}

/// The device a clock time was made on (a change sent again keeps the
/// clock, and so the device, it was first made with).
fn device_of(hlc: &str) -> Option<String> {
    learning_skills_store::hlc::Hlc::parse(hlc).map(|h| h.device)
}

/// A change of ours of one of `kinds` that hasn't gone yet.
fn waits(conn: &Connection, uid: &str, kinds: &[&str]) -> rusqlite::Result<bool> {
    for k in kinds {
        let found = conn
            .query_row("SELECT 1 FROM pending_changes WHERE uid = ? AND kind = ? AND pushed = 0 LIMIT 1", params![uid, k], |_| Ok(()))
            .optional()?;
        if found.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The note's body as shown here (`None`: it has no row here).
fn shown_body(conn: &Connection, ns: &NoteSync) -> rusqlite::Result<Option<String>> {
    let Some(id) = ns.local_id else { return Ok(None) };
    if conn.query_row("SELECT 1 FROM cards WHERE id = ?", [id], |_| Ok(())).optional()?.is_none() {
        return Ok(None);
    }
    body_rows(conn, id).map(Some)
}

fn same_body(a: &str, b: &str) -> bool {
    a == b || serde_json::from_str::<serde_json::Value>(a).ok().zip(serde_json::from_str::<serde_json::Value>(b).ok()).is_some_and(|(a, b)| a == b)
}

/// Our body, to go over the hub's version (set when it's pushed): a new
/// change at a new clock (bodies merge; their clock only names a twin).
fn queue_body(conn: &Connection, uid: &str, body: String) -> rusqlite::Result<()> {
    let hlc = log::tick(conn)?;
    queue(conn, None, &hlc, Op::NoteBodySet { uid: uid.to_string(), base_rev: 0, body })
}

/// Into `pending_changes`, marked restated: with `id` (one first made,
/// that the hub lost) or a new one, at `hlc`.
fn queue(conn: &Connection, id: Option<&str>, hlc: &str, op: Op) -> rusqlite::Result<()> {
    let id = id.map_or_else(log::new_uid, str::to_string);
    let c = Change::new(id, log::device_id(conn), log::device_name(conn), hlc.to_string(), log::library_id(conn), op);
    conn.execute(
        "INSERT OR IGNORE INTO pending_changes(change_id, hlc, payload, created_at, uid, kind) VALUES (?, ?, ?, ?, ?, ?)",
        params![c.id, c.hlc, c.to_json(), now(), c.op.uid(), c.op.kind()],
    )?;
    conn.execute("INSERT OR IGNORE INTO restated(change_id) VALUES (?)", [&c.id])?;
    Ok(())
}
