//! Applying changes pulled from the hub, in the hub's order.
//!
//! The rules (each the same on every device, so every device that has
//! seen the same log ends with the same notes):
//! - Created: a new note. Its parent isn't here yet: parked, and retried
//!   after each change that does apply. Created for a note that's here:
//!   its place and title, by clock, as a move and a rename.
//! - Moved: every placement (creations and moves) is kept and the tree is
//!   the replay of all of them in clock order, skipping any that would put
//!   a note inside itself (parked, reason `cycle`): the later move wins,
//!   and a cycle resolves the same everywhere.
//! - Renamed: the later clock wins.
//! - BodySet: the hub only takes a body made over the current version, so
//!   these arrive in order. With no unsent edit of ours, it's the body.
//!   With one, the two are merged (`merge`) against the version both
//!   started from, and our unsent change carries the merged body instead.
//! - Deleted: a tombstone. An edit never loses to a delete. The hub takes
//!   a delete only if it was made over the note's current body version, so
//!   a delete in its log saw every edit before it; an edit after it was
//!   made without seeing it, and brings the note back (a body or title
//!   change; a creation only if newer than the delete). A delete arriving
//!   while we have an edit the hub hasn't handed back yet: ours comes
//!   after it, so the note just stays. A note whose parent is deleted
//!   shows at the top level.
//! - Our own changes coming back: already applied here; only their
//!   pending row goes (`engine` did the version bookkeeping on push).

use crate::merge::merge_with_losses;
use crate::{Event, Pulled};
use learning_skills_store::hlc;
use learning_skills_store::change::{Change, Op, hash};
use learning_skills_store::ai_marks;
use learning_skills_store::log::{self, NoteSync, add_move, body_rows, write_body};
use learning_skills_store::{BlockRow, now};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeSet, HashMap};

/// What applying a batch changed.
#[derive(Default)]
pub(crate) struct Batch {
    pub changed: BTreeSet<String>,
    pub events: Vec<Event>,
    replay: bool,
    /// Bodies for notes that get a row now (new or restored).
    bodies: HashMap<String, String>,
    /// A study session or visit came in.
    study: bool,
    /// Our renames and moves the hub took in this round
    /// (`apply_batch_with`).
    pushed: Pushed,
    /// The hub's log read again from its start (`crate::restate`).
    restating: bool,
}

/// Our renames and moves the hub took in a round: note uid, the clock
/// time of the latest title (or place) we sent. A later one that comes
/// in for one of them dropped ours, and says so (`Event::TitleDropped`,
/// `Event::PlaceDropped`).
#[derive(Debug, Clone, Default)]
pub struct Pushed {
    pub titles: HashMap<String, String>,
    pub places: HashMap<String, String>,
    /// Our chat renames the hub took, by chat uid (part 4).
    pub chat_titles: HashMap<String, String>,
}

enum Outcome {
    Applied,
    Parked(&'static str),
}

/// Apply `changes` (in hub order) in one transaction; then the tree is
/// replayed and the stored notes made to match.
pub fn apply_batch(conn: &Connection, changes: &[Pulled]) -> rusqlite::Result<Vec<Event>> {
    apply_batch_with(conn, changes, &Pushed::default())
}

/// As `apply_batch`, knowing which of our renames and moves the hub
/// took in this round (`Pushed`): a later title or place that comes in
/// for one of them dropped ours, and says so.
pub fn apply_batch_with(conn: &Connection, changes: &[Pulled], pushed: &Pushed) -> rusqlite::Result<Vec<Event>> {
    apply_batch_in(conn, changes, pushed, false)
}

/// As `apply_batch_with`, reading the hub's log again from its start
/// (`crate::restate`): a change applied before only teaches the hub's
/// version of its note.
pub(crate) fn apply_batch_restating(conn: &Connection, changes: &[Pulled], pushed: &Pushed) -> rusqlite::Result<Vec<Event>> {
    apply_batch_in(conn, changes, pushed, true)
}

fn apply_batch_in(conn: &Connection, changes: &[Pulled], pushed: &Pushed, restating: bool) -> rusqlite::Result<Vec<Event>> {
    let mut sorted: Vec<&Pulled> = changes.iter().collect();
    sorted.sort_by_key(|p| p.seq);
    let mut b = Batch { pushed: pushed.clone(), restating, ..Batch::default() };
    // Chats (8a): migrated first if need be, outside the batch's
    // transaction and after a backup (`prepare_chat_sync`); otherwise
    // their ops wait, parked.
    let chats_parked = || conn.query_row("SELECT 1 FROM parked WHERE reason = 'chat' LIMIT 1", [], |_| Ok(())).is_ok();
    if sorted.iter().any(|p| p.change.op.is_chat()) || chats_parked() {
        learning_skills_store::chat::prepare_chat_sync(conn);
    }
    let mut cut = None;
    let mut opened = None;
    learning_skills_store::in_tx(conn, || {
        let before = ai_marks::locked_notes_in(conn)?;
        let created = never_known(conn, &sorted)?;
        for p in sorted {
            apply_one(conn, &p.change, p.seq as i64, &mut b)?;
        }
        finish(conn, &mut b)?;
        let after = ai_marks::locked_notes_in(conn)?;
        cut = cut_if_closed(conn, &before, &after, &created)?;
        opened = before.opened(&after);
        Ok(())
    })?;
    let mut events = std::mem::take(&mut b.events);
    if !b.changed.is_empty() {
        events.insert(0, Event::NotesChanged(b.changed.into_iter().collect()));
    }
    if b.study {
        events.push(Event::StudyChanged);
    }
    if let Some(by_move) = cut {
        events.push(Event::ChatsCut { by_move });
    }
    if let Some((notes, moved)) = opened {
        events.push(Event::NotesOpened { notes, moved });
    }
    Ok(events)
}

/// A lock from AI cuts the chats wherever it was set (chat-cut-fixes.md):
/// if the batch took a note that was here and readable to locked (a lock,
/// a move under a locked note, a lock the hub lost coming back), every
/// saved chat is cut, in the batch's own transaction, as a lock set here
/// does. Judged by the levels before the batch and after it: nothing goes
/// to an AI in between, so a note locked and unlocked within one batch
/// cuts nothing. The same batch again changes no level, so cuts nothing.
/// A note the batch brought back under a locked one (deleted here, then
/// edited or restored elsewhere) cuts; one this device never knew doesn't.
/// A library with no chats (a phone's, Neovim's) has nothing to cut.
/// The notes the batch creates that this device has never known (no
/// `note_sync` row, not even a tombstone): a `NoteCreated` for one it
/// knew is a come-back (a restore from Deleted Notes elsewhere sends the
/// note's first uid), which cuts like any other.
fn never_known<'a>(conn: &Connection, sorted: &[&'a Pulled]) -> rusqlite::Result<std::collections::HashSet<&'a str>> {
    let mut out = std::collections::HashSet::new();
    for p in sorted {
        if let Op::NoteCreated { uid, .. } = &p.change.op
            && conn.query_row("SELECT 1 FROM note_sync WHERE uid = ?", [uid], |_| Ok(())).optional()?.is_none()
        {
            out.insert(uid.as_str());
        }
    }
    Ok(out)
}

fn cut_if_closed(conn: &Connection, before: &ai_marks::LockedNotes, after: &ai_marks::LockedNotes, created: &std::collections::HashSet<&str>) -> rusqlite::Result<Option<bool>> {
    let Some(by_move) = before.newly_locked(after, created) else {
        return Ok(None);
    };
    let chats = conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'chat_lines'", [], |_| Ok(())).optional()?.is_some();
    if !chats {
        return Ok(None);
    }
    learning_skills_store::chat::cut_chats_in(conn)?;
    Ok(Some(by_move))
}

/// One change, from its JSON. Idempotent like the batch.
pub fn apply_remote(conn: &Connection, payload: &str) -> rusqlite::Result<Vec<Event>> {
    match Change::from_json(payload) {
        Some(change) => apply_batch(conn, &[Pulled { seq: 0, change }]),
        None => Ok(Vec::new()),
    }
}

/// A rename from another device `c` (to `title`) that clashes with ours
/// (`ns.title`, made here, not the same words), on a note that isn't
/// deleted here (whether the rename brings it back or not, a notice
/// about a note that's gone would mislead): theirs is earlier, so ours
/// stays; or theirs is later and ours is the one the hub took this
/// round, so theirs wins. Anything else
/// looks like an ordinary rename and says nothing. A change is looked at
/// once: one applied already (a batch again, after a crash or a restart)
/// or one of our own never gets here (`apply_one`). So "at most one":
/// a crash after applying loses that notice rather than repeating it,
/// and if our rename went out but the pull failed, the next round's
/// later title says nothing (ours wasn't pushed in that round). Both
/// are by design, not bugs.
fn title_dropped(conn: &Connection, c: &Change, ns: &NoteSync, title: &str, b: &Batch) -> Option<Event> {
    if ns.deleted || title == ns.title {
        return None;
    }
    let ours = learning_skills_store::hlc::Hlc::parse(&ns.title_hlc).is_some_and(|h| h.device == log::device_id(conn));
    if !ours {
        return None;
    }
    let (kept, dropped) = if c.hlc.as_str() < hlc::as_stored(&ns.title_hlc) {
        (ns.title.clone(), title.to_string())
    } else if c.hlc.as_str() > hlc::as_stored(&ns.title_hlc) && b.pushed.titles.get(&ns.uid) == Some(&ns.title_hlc) {
        (title.to_string(), ns.title.clone())
    } else {
        return None;
    };
    Some(Event::TitleDropped { uid: ns.uid.clone(), kept, dropped, device: c.device_name.clone() })
}

/// A chat rename from another device `c` that clashes with ours (made
/// here), by `title_dropped`'s rule (losses-said.md part 4): theirs is
/// earlier, so ours stays; or theirs is later and ours is the one the hub
/// took this round, so theirs wins. A chat not here, hidden, or with the
/// same name says nothing; so does a rename that may have been made
/// after seeing ours. Drawing only: `apply_chat_renamed` decides.
fn chat_title_dropped(conn: &Connection, c: &Change, chat: &str, title: &str, b: &Batch) -> rusqlite::Result<Option<Event>> {
    if !learning_skills_store::chat::chats_synced(conn) {
        return Ok(None);
    }
    let here: Option<(String, Option<String>, i64)> = conn
        .query_row("SELECT title, title_hlc, deleted FROM chats WHERE uid = ?", [chat], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((ours, Some(ours_hlc), 0)) = here else { return Ok(None) };
    if ours == title || learning_skills_store::hlc::Hlc::parse(&ours_hlc).is_none_or(|h| h.device != log::device_id(conn)) {
        return Ok(None);
    }
    let (kept, dropped) = if c.hlc.as_str() < hlc::as_stored(&ours_hlc) {
        (ours, title.to_string())
    } else if c.hlc.as_str() > hlc::as_stored(&ours_hlc) && b.pushed.chat_titles.get(chat) == Some(&ours_hlc) {
        (title.to_string(), ours)
    } else {
        return Ok(None);
    };
    Ok(Some(Event::ChatTitleDropped { chat: chat.to_string(), kept, dropped, device: c.device_name.clone() }))
}

/// A move from another device `c` (to `parent`, `key`) that clashes
/// with ours (made here, to another place), on a note that isn't
/// deleted here, by the rule `title_dropped` uses (losses-said.md part
/// 2): theirs is earlier, so ours stays; or theirs is later and ours is
/// the one the hub took this round, so theirs wins. Anything else looks
/// like an ordinary move (it may have been made after seeing ours) and
/// says nothing. Drawing only: the replay places the note as before.
fn place_dropped(conn: &Connection, c: &Change, ns: &NoteSync, parent: Option<&str>, b: &Batch) -> Option<Event> {
    // Under the same parent, only the order among its siblings differs:
    // each device makes its own order keys, so that isn't said.
    if ns.deleted || ns.parent_uid.as_deref() == parent {
        return None;
    }
    let ours = learning_skills_store::hlc::Hlc::parse(&ns.place_hlc).is_some_and(|h| h.device == log::device_id(conn));
    if !ours {
        return None;
    }
    let (kept_parent, dropped_parent, ours_lost) = if c.hlc.as_str() < hlc::as_stored(&ns.place_hlc) {
        (ns.parent_uid.clone(), parent.map(str::to_string), false)
    } else if c.hlc.as_str() > hlc::as_stored(&ns.place_hlc) && b.pushed.places.get(&ns.uid) == Some(&ns.place_hlc) {
        (parent.map(str::to_string), ns.parent_uid.clone(), true)
    } else {
        return None;
    };
    Some(Event::PlaceDropped { uid: ns.uid.clone(), kept_parent, dropped_parent, ours_lost, device: c.device_name.clone() })
}

/// The losses of one merge (losses-said.md part 1), into the batch's
/// events: one `MergeLost` per note, device and side, each block once.
/// Never fails the apply.
fn merge_lost(events: &mut Vec<Event>, uid: &str, lost: Vec<(i64, crate::merge::Lost)>, ours: bool, from: &str) {
    if lost.is_empty() {
        return;
    }
    let had = events.iter_mut().find_map(|e| match e {
        Event::MergeLost { uid: u, blocks, ours_lost, device } if u == uid && *ours_lost == ours && device == from => Some(blocks),
        _ => None,
    });
    match had {
        Some(blocks) => {
            for l in lost {
                if !blocks.contains(&l) {
                    blocks.push(l);
                }
            }
        }
        None => {
            let mut blocks = Vec::new();
            for l in lost {
                if !blocks.contains(&l) {
                    blocks.push(l);
                }
            }
            events.push(Event::MergeLost { uid: uid.to_string(), blocks, ours_lost: ours, device: from.to_string() });
        }
    }
}

fn is_applied(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT 1 FROM applied_changes WHERE change_id = ?", params![id], |_| Ok(()))
        .optional()
        .map(|o| o.is_some())
}

fn mark_applied(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT OR IGNORE INTO applied_changes(change_id) VALUES (?)", params![id])?;
    conn.execute("DELETE FROM parked WHERE change_id = ?", params![id])?;
    Ok(())
}

fn apply_one(conn: &Connection, c: &Change, seq: i64, b: &mut Batch) -> rusqlite::Result<()> {
    // Ours: made here, or one of ours another device sent again after the
    // hub went back (with its first id, under that device's name). The
    // hub keeps one change per id, so it's the one waiting here.
    let ours = c.device == log::device_id(conn) || waits_here(conn, &c.id)?;
    if b.restating {
        crate::restate::seen(conn, c)?;
        if is_applied(conn, &c.id)? || ours {
            crate::restate::hub_version(conn, c)?;
        } else {
            crate::restate::before_new(conn, c)?;
        }
    }
    if is_applied(conn, &c.id)? {
        // Applied here before: if we sent it again (a start over, with
        // the id it was first made with), its pending row goes now.
        return own_echo(conn, c);
    }
    // Waiting to apply. A 'cycle' row isn't: its move is applied (or is
    // our own) and only skipped in the replay, so our own comes back as
    // any echo does (`replay` checks that).
    let parked: bool = conn
        .query_row("SELECT 1 FROM parked WHERE change_id = ? AND reason != 'cycle'", params![c.id], |_| Ok(()))
        .optional()?
        .is_some();
    if parked {
        return Ok(());
    }
    log::observe(conn, &c.hlc)?;
    if ours {
        own_echo(conn, c)?;
        mark_applied(conn, &c.id)?;
        return Ok(());
    }
    match apply_op(conn, c, b)? {
        Outcome::Applied => {
            mark_applied(conn, &c.id)?;
            retry_parked(conn, b)
        }
        Outcome::Parked(reason) => {
            conn.execute(
                "INSERT OR IGNORE INTO parked(change_id, payload, reason, seq) VALUES (?, ?, ?, ?)",
                params![c.id, c.to_json(), reason, seq],
            )?;
            Ok(())
        }
    }
}

/// A study session's change (`None` for any other): only the device that
/// owns a session changes it, so there's nothing to merge. An update or a
/// visit whose session isn't here yet waits, parked.
fn apply_study(conn: &Connection, c: &Change, b: &mut Batch) -> rusqlite::Result<Option<Outcome>> {
    use learning_skills_store::study as st;
    let done = match &c.op {
        Op::SessionStarted { uid, name, started } => Some(st::apply_session_started(conn, uid, name, *started, &c.device, &c.device_name)?),
        Op::SessionUpdated { uid, rev, name, ended, paused_ms, paused_at } => {
            st::apply_session_updated(conn, &c.device, uid, *rev, name, *ended, *paused_ms, *paused_at)?
        }
        Op::ItemVisited { uid, session_uid, ts, kind, key, label } => st::apply_item_visited(conn, uid, session_uid, *ts, kind, key, label)?,
        _ => return Ok(None),
    };
    Ok(Some(match done {
        None => Outcome::Parked("session"),
        Some(changed) => {
            b.study |= changed;
            Outcome::Applied
        }
    }))
}

/// Retry parked changes, oldest first, until none more applies.
fn retry_parked(conn: &Connection, b: &mut Batch) -> rusqlite::Result<()> {
    loop {
        let parked: Vec<String> = conn
            .prepare("SELECT payload FROM parked WHERE reason != 'cycle' ORDER BY seq, change_id")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut progress = false;
        for p in parked {
            let Some(c) = Change::from_json(&p) else { continue };
            if let Outcome::Applied = apply_op(conn, &c, b)? {
                mark_applied(conn, &c.id)?;
                progress = true;
                break;
            }
        }
        if !progress {
            return Ok(());
        }
    }
}

/// Our own change, back from the hub: its pending row goes. One whose push
/// answer was lost is taken as the hub took it.
fn own_echo(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    let pushed: Option<i64> =
        conn.query_row("SELECT pushed FROM pending_changes WHERE change_id = ?", params![c.id], |r| r.get(0)).optional()?;
    if pushed == Some(0) {
        crate::engine::accepted(conn, c)?;
    }
    conn.execute("DELETE FROM pending_changes WHERE change_id = ?", params![c.id])?;
    Ok(())
}

/// A change with this id waits here to go (or for its echo).
fn waits_here(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT 1 FROM pending_changes WHERE change_id = ?", params![id], |_| Ok(())).optional().map(|o| o.is_some())
}

/// Local edits of note `uid` (body, title, or its creation) that haven't
/// come back from the hub yet: either not pushed, or pushed and so later
/// in the hub's log than the change being applied.
fn unechoed_edits(conn: &Connection, uid: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT 1 FROM pending_changes WHERE uid = ? AND kind IN ('body', 'renamed', 'created') LIMIT 1",
        params![uid],
        |_| Ok(()),
    )
    .optional()
    .map(|o| o.is_some())
}

/// Our delete of `uid` hasn't come back from the hub: whatever we're
/// applying now is before it in the hub's log. A title or place change
/// then doesn't bring the note back (on any device: they apply the delete
/// after it). A body change does: the hub refuses our delete, made over
/// the body before it.
fn own_delete_pending(conn: &Connection, uid: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT 1 FROM pending_changes WHERE uid = ? AND kind = 'deleted'", params![uid], |_| Ok(()))
        .optional()
        .map(|o| o.is_some())
}

/// A note deleted here comes back: an edit made without seeing the
/// delete. Our delete of it, if the hub hasn't taken it, is dropped (the
/// hub refused it, or will); one it took is earlier in its log than this
/// edit, so every device brings the note back the same way.
fn revive(conn: &Connection, ns: &mut NoteSync, b: &mut Batch) -> rusqlite::Result<()> {
    keep_lock_from_above(conn, ns)?;
    ns.deleted = false;
    conn.execute("DELETE FROM pending_changes WHERE uid = ? AND kind = 'deleted' AND pushed = 0", params![ns.uid])?;
    b.changed.insert(ns.uid.clone());
    b.events.push(Event::Restored { uid: ns.uid.clone() });
    b.replay = true;
    Ok(())
}

/// A note brought back whose parent stays deleted (or isn't known) shows at
/// the top level, where nothing above it is locked: if it read as locked
/// from above, it gets its own Locked mark, as a restore from Deleted
/// Notes gives one (lock-left-by-move.md 1b). The existing op, sent to
/// the other devices; an unreadable marks table fails the batch, never
/// "open". If the parent comes back later (in this batch or another), the
/// note keeps this lock of its own: locked more than needed, never less,
/// as after a restore. Don't remove it then; only he unlocks.
fn keep_lock_from_above(conn: &Connection, ns: &NoteSync) -> rusqlite::Result<()> {
    let Some(parent) = ns.parent_uid.as_deref() else { return Ok(()) };
    let live = NoteSync::load(conn, parent)?.is_some_and(|p| !p.deleted && p.local_id.is_some());
    if live {
        return Ok(());
    }
    let all = NoteSync::all(conn)?;
    let by_uid: HashMap<&str, &NoteSync> = all.iter().map(|n| (n.uid.as_str(), n)).collect();
    if ai_marks::locked_from_above(&ai_marks::levels_in(conn)?, &by_uid, ns) {
        ai_marks::set_ai_level_in(conn, &ns.uid, ai_marks::AiLevel::Locked)?;
    }
    Ok(())
}

fn apply_op(conn: &Connection, c: &Change, b: &mut Batch) -> rusqlite::Result<Outcome> {
    if let Some(outcome) = apply_study(conn, c, b)? {
        return Ok(outcome);
    }
    let uid = c.op.uid().to_string();
    let ns = NoteSync::load(conn, &uid)?;
    match &c.op {
        Op::NoteCreated { parent_uid, order_key, title, slug, body, .. } => match ns {
            Some(mut ns) => {
                // Here already: place and title by clock.
                add_move(conn, &c.id, &uid, &c.hlc, parent_uid.as_deref(), order_key)?;
                b.replay = true;
                if c.hlc.as_str() > hlc::as_stored(&ns.title_hlc) {
                    ns.title = title.clone();
                    ns.title_hlc = c.hlc.clone();
                }
                // Known only by a delete that came first (after a hub
                // restore): its slug is the creation's, so a note brought
                // back has the same one everywhere. A slug a note already
                // has (made up when it came back before this) is kept:
                // nothing renames a slug.
                if ns.slug.is_empty() {
                    ns.slug = slug.clone();
                }
                if ns.deleted && c.hlc.as_str() > hlc::as_stored(&ns.deleted_hlc) && !own_delete_pending(conn, &uid)? {
                    revive(conn, &mut ns, b)?;
                    // Its body: the latest agreed one (bodies change only
                    // through the hub's versions), or this one if none is.
                    if ns.rev == 0 {
                        ns.base_body = body.clone();
                        log::set_base_change(conn, c)?;
                    }
                    if !has_row(conn, &ns)? {
                        let body = ns.base_body.clone();
                        ns.body_hash = hash(&body);
                        b.bodies.insert(uid.clone(), body);
                    }
                }
                b.changed.insert(uid);
                ns.save(conn)?;
                Ok(Outcome::Applied)
            }
            None => {
                if let Some(p) = parent_uid
                    && NoteSync::load(conn, p)?.is_none()
                {
                    return Ok(Outcome::Parked("parent"));
                }
                add_move(conn, &c.id, &uid, &c.hlc, parent_uid.as_deref(), order_key)?;
                b.replay = true;
                b.bodies.insert(uid.clone(), body.clone());
                NoteSync {
                    uid: uid.clone(),
                    rev: 1,
                    base_body: body.clone(),
                    body_hash: hash(body),
                    title: title.clone(),
                    title_hlc: c.hlc.clone(),
                    parent_uid: parent_uid.clone(),
                    order_key: order_key.clone(),
                    place_hlc: c.hlc.clone(),
                    slug: slug.clone(),
                    ..Default::default()
                }
                .save(conn)?;
                log::set_base_change(conn, c)?;
                b.changed.insert(uid);
                Ok(Outcome::Applied)
            }
        },
        Op::NoteMoved { parent_uid, order_key, .. } => {
            let Some(here) = ns else { return Ok(Outcome::Parked("note")) };
            if let Some(e) = place_dropped(conn, c, &here, parent_uid.as_deref(), b) {
                // One per note and device in a batch: that device's last
                // move (its earlier place it replaced itself, no loss);
                // each other device's is said too.
                b.events.retain(|x| !matches!(x, Event::PlaceDropped { uid, device, .. } if *uid == here.uid && *device == c.device_name));
                b.events.push(e);
            }
            // Kept even for a deleted note (it doesn't bring it back): the
            // replay then places it the same everywhere if it does come back.
            add_move(conn, &c.id, &uid, &c.hlc, parent_uid.as_deref(), order_key)?;
            b.replay = true;
            b.changed.insert(uid);
            Ok(Outcome::Applied)
        }
        Op::NoteRenamed { title, .. } => {
            let Some(mut ns) = ns else { return Ok(Outcome::Parked("note")) };
            if let Some(e) = title_dropped(conn, c, &ns, title, b) {
                b.events.push(e);
            }
            if c.hlc.as_str() > hlc::as_stored(&ns.title_hlc) {
                ns.title = title.clone();
                ns.title_hlc = c.hlc.clone();
            }
            if ns.deleted && !own_delete_pending(conn, &uid)? {
                revive(conn, &mut ns, b)?;
                if !has_row(conn, &ns)? {
                    b.bodies.insert(uid.clone(), ns.base_body.clone());
                    ns.body_hash = hash(&ns.base_body);
                }
            }
            b.changed.insert(uid);
            ns.save(conn)?;
            Ok(Outcome::Applied)
        }
        Op::NoteBodySet { base_rev, body, .. } => {
            let Some(mut ns) = ns else { return Ok(Outcome::Parked("note")) };
            ns.rev = ns.rev.max(base_rev + 1);
            let old_base = ns.base_body.clone();
            if ns.deleted {
                revive(conn, &mut ns, b)?;
            }
            if has_unsent_body(conn, &uid)? {
                let ours = unsent_body(conn, &ns, &uid)?;
                let ours_hlc = unsent_body_hlc(conn, &uid)?;
                let (merged, twins, lost) =
                    merge_with_losses(&rows(&old_base)?, &rows(&ours)?, &rows(body)?, &ours_hlc, &c.hlc, &c.device_name);
                let merged = serde_json::to_string(&merged).expect("rows serialize");
                ns.base_body = body.clone();
                log::set_base_change(conn, c)?;
                set_body(conn, &mut ns, &merged, b)?;
                carry_merged(conn, &uid, &merged)?;
                for block in twins {
                    b.events.push(Event::Conflict { uid: uid.clone(), block, device: c.device_name.clone() });
                }
                merge_lost(&mut b.events, &uid, lost, c.hlc > ours_hlc, &c.device_name);
            } else {
                ns.base_body = body.clone();
                log::set_base_change(conn, c)?;
                set_body(conn, &mut ns, body, b)?;
            }
            if !c.device_name.is_empty() {
                b.events.push(Event::BodyFrom { uid: uid.clone(), device: c.device_name.clone() });
            }
            b.changed.insert(uid);
            ns.save(conn)?;
            Ok(Outcome::Applied)
        }
        Op::NoteDeleted { .. } => {
            let Some(mut ns) = ns else {
                NoteSync { uid, deleted: true, deleted_hlc: c.hlc.clone(), ..Default::default() }.save(conn)?;
                return Ok(Outcome::Applied);
            };
            if ns.deleted {
                return Ok(Outcome::Applied);
            }
            if unechoed_edits(conn, &uid)? {
                // An edit of ours that comes after this in the hub's log
                // (or will): it brings the note back on every device, so
                // here it just stays.
                return Ok(Outcome::Applied);
            }
            ns.deleted = true;
            ns.deleted_hlc = c.hlc.clone();
            ns.save(conn)?;
            b.changed.insert(uid);
            Ok(Outcome::Applied)
        }
        // Applied by `apply_study`, before this.
        Op::SessionStarted { .. } | Op::SessionUpdated { .. } | Op::ItemVisited { .. } => Ok(Outcome::Applied),
        // Chats (8a): a chat, then its lines, each applied once; a line
        // whose chat isn't here (or a library whose chats aren't migrated
        // yet) waits, parked; a rename applies if it's the later one; a
        // delete hides the chat if it saw every line here.
        Op::ChatCreated { uid, created } => Ok(match learning_skills_store::chat::apply_chat_created(conn, uid, *created) {
            Ok(_) => Outcome::Applied,
            Err(rusqlite::Error::ToSqlConversionFailure(_)) => Outcome::Parked("chat"),
            Err(e) => return Err(e),
        }),
        Op::ChatLineAdded { uid, chat_uid, kind, text, part, parts, .. } => {
            let l = learning_skills_store::chat::PulledLine { uid, chat_uid, kind, text, hlc: &c.hlc, part: *part, parts: *parts };
            Ok(match learning_skills_store::chat::apply_chat_line(conn, &l)? {
                learning_skills_store::chat::ChatApplied::Applied => Outcome::Applied,
                learning_skills_store::chat::ChatApplied::Waits => Outcome::Parked("chat"),
            })
        }
        Op::ChatRenamed { uid, title } => {
            if let Some(e) = chat_title_dropped(conn, c, uid, title, b)? {
                // One per chat and device in a batch: that device's last
                // rename (its earlier name it replaced itself, no loss);
                // each other device's is said too.
                b.events.retain(|x| !matches!(x, Event::ChatTitleDropped { chat, device, .. } if chat == uid && *device == c.device_name));
                b.events.push(e);
            }
            Ok(match learning_skills_store::chat::apply_chat_renamed(conn, uid, title, &c.hlc)? {
            learning_skills_store::chat::ChatApplied::Applied => Outcome::Applied,
            learning_skills_store::chat::ChatApplied::Waits => Outcome::Parked("chat"),
            })
        }
        Op::ChatDeleted { uid, lines } => Ok(match learning_skills_store::chat::apply_chat_deleted(conn, uid, *lines)? {
            learning_skills_store::chat::ChatApplied::Applied => Outcome::Applied,
            learning_skills_store::chat::ChatApplied::Waits => Outcome::Parked("chat"),
        }),
        // AI access (0a): a mark and its covers, in any order, once. A
        // level from a later build waits, parked and kept whole, for this
        // one to be updated; the pull goes on past it.
        Op::NoteAiAccessSet { uid, mark, level, covers } => {
            let Some(level) = learning_skills_store::ai_marks::AiLevel::from_key(level) else {
                return Ok(Outcome::Parked("ai_access"));
            };
            learning_skills_store::ai_marks::apply_ai_access_in(conn, uid, mark, level, covers, &c.hlc)?;
            Ok(Outcome::Applied)
        }
    }
}

/// A body's rows. One that won't read is an error, never "no blocks":
/// as a side of the merge it would read as every block deleted (theirs)
/// or added (the base) (unreadable-body-never-empties.md).
fn rows(body: &str) -> rusqlite::Result<Vec<BlockRow>> {
    serde_json::from_str(body).map_err(|e| rusqlite::Error::ToSqlConversionFailure(format!("an unreadable note body: {e}").into()))
}

/// A pulled change this build can't read safely: its clock isn't in the
/// fixed form (as text it would win, or lose, every race it's in), or it
/// carries a note body that won't read. It's never applied: the pull
/// stops before it (`engine::pull`).
pub fn unreadable(c: &Change) -> bool {
    if !learning_skills_store::hlc::is_fixed(&c.hlc) {
        return true;
    }
    match &c.op {
        Op::NoteBodySet { body, .. } | Op::NoteCreated { body, .. } => serde_json::from_str::<Vec<BlockRow>>(body).is_err(),
        _ => false,
    }
}

/// An unsent body change of ours (a body edit, or a creation the hub
/// hasn't taken).
fn has_unsent_body(conn: &Connection, uid: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT 1 FROM pending_changes WHERE uid = ? AND pushed = 0 AND kind = 'body' LIMIT 1",
        params![uid],
        |_| Ok(()),
    )
    .optional()
    .map(|o| o.is_some())
}

/// Our version of a note with an unsent body change: its row's body, or
/// (its row is gone: we deleted it) the change's.
fn unsent_body(conn: &Connection, ns: &NoteSync, uid: &str) -> rusqlite::Result<String> {
    if has_row(conn, ns)? {
        return body_rows(conn, ns.local_id.unwrap());
    }
    let payload: String = conn.query_row(
        "SELECT payload FROM pending_changes WHERE uid = ? AND pushed = 0 AND kind = 'body' ORDER BY rowid DESC LIMIT 1",
        params![uid],
        |r| r.get(0),
    )?;
    Ok(match Change::from_json(&payload).map(|c| c.op) {
        Some(Op::NoteBodySet { body, .. }) => body,
        _ => ns.base_body.clone(),
    })
}

fn has_row(conn: &Connection, ns: &NoteSync) -> rusqlite::Result<bool> {
    match ns.local_id {
        Some(id) => Ok(conn.query_row("SELECT 1 FROM cards WHERE id = ?", params![id], |_| Ok(())).optional()?.is_some()),
        None => Ok(false),
    }
}

fn unsent_body_hlc(conn: &Connection, uid: &str) -> rusqlite::Result<String> {
    conn.query_row(
        "SELECT hlc FROM pending_changes WHERE uid = ? AND pushed = 0 AND kind = 'body' ORDER BY rowid DESC LIMIT 1",
        params![uid],
        |r| r.get(0),
    )
}

/// Our unsent body changes of `uid` become one, carrying `merged`, made
/// over the version now agreed (set when it's pushed). The first keeps
/// its id only if it was never sent: one that was may be on the hub, or
/// on another device, under that id with its old body (the hub took it
/// and the answer was cut; or the hub went back after another device
/// took it), and a change already applied there under that id is never
/// applied again. So it gets a new id: the hub keeps both, and every
/// device takes the merged body.
fn carry_merged(conn: &Connection, uid: &str, merged: &str) -> rusqlite::Result<()> {
    let ids: Vec<(String, String, bool)> = conn
        .prepare(
            "SELECT change_id, payload, sent = 1 OR change_id IN (SELECT change_id FROM restated)
             FROM pending_changes WHERE uid = ? AND pushed = 0 AND kind = 'body' ORDER BY rowid",
        )?
        .query_map(params![uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let Some(((first, payload, went_out), rest)) = ids.split_first() else { return Ok(()) };
    if let Some(mut c) = Change::from_json(payload) {
        if let Op::NoteBodySet { body, .. } = &mut c.op {
            *body = merged.to_string();
        }
        if *went_out {
            // A change made now, over the body just pulled (observed
            // already): a new clock time too, after every change applied
            // here (the clock rule). The merge reads it (`unsent_body_hlc`)
            // for same-words and both-moved clashes: kept at the first
            // edit's time, a later pull stamped before our last edit would
            // win them. A later stamp only makes an edit win more over a
            // delete. (One clock per note is coarse: ours now also beats a
            // pull stamped after our last edit for blocks styled earlier,
            // as the last edit's clock did before.)
            c.id = log::new_uid();
            c.hlc = log::tick(conn)?;
            conn.execute(
                "UPDATE pending_changes SET change_id = ?, hlc = ?, payload = ?, sent = 0 WHERE change_id = ?",
                params![c.id, c.hlc, c.to_json(), first],
            )?;
        } else {
            // Never sent, so no device holds this id with its old body:
            // its clock time can move.
            c.hlc = log::tick(conn)?;
            conn.execute(
                "UPDATE pending_changes SET hlc = ?, payload = ?, sent = 0 WHERE change_id = ?",
                params![c.hlc, c.to_json(), first],
            )?;
        }
    }
    for (id, _, _) in rest {
        conn.execute("DELETE FROM pending_changes WHERE change_id = ?", params![id])?;
    }
    Ok(())
}

/// The note's body here becomes `body`.
fn set_body(conn: &Connection, ns: &mut NoteSync, body: &str, b: &mut Batch) -> rusqlite::Result<()> {
    ns.body_hash = hash(body);
    if has_row(conn, ns)? {
        let id = ns.local_id.unwrap();
        write_body(conn, id, &ns.slug, body)?;
        conn.execute("UPDATE cards SET modified_at = ? WHERE id = ?", params![now(), id])?;
        b.bodies.remove(&ns.uid);
    } else {
        // Written when its row is made (`materialize`).
        b.bodies.insert(ns.uid.clone(), body.to_string());
    }
    Ok(())
}

/// After a batch: the tree replayed if any placement came in, then the
/// stored notes made to match `note_sync`.
fn finish(conn: &Connection, b: &mut Batch) -> rusqlite::Result<()> {
    if b.replay {
        replay(conn)?;
    }
    materialize(conn, b)
}

/// Every placement in clock order; one that would put a note inside
/// itself is skipped (and parked as `cycle`). Each note's place in
/// `note_sync` is the result.
pub(crate) fn replay(conn: &Connection) -> rusqlite::Result<()> {
    let mut moves: Vec<(String, String, String, Option<String>, String)> = conn
        .prepare("SELECT change_id, uid, hlc, parent_uid, order_key FROM moves ORDER BY hlc, change_id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    // A stored clock not in the fixed form goes first, as the oldest: as
    // text it could sort last and keep its place for good.
    moves.sort_by(|a, b| (hlc::as_stored(&a.2), &a.0).cmp(&(hlc::as_stored(&b.2), &b.0)));
    let mut place: HashMap<String, (Option<String>, String, String)> = HashMap::new();
    let mut cycles = Vec::new();
    for (id, uid, hlc, parent, key) in moves {
        if let Some(p) = &parent {
            // Would `uid` be its own ancestor?
            let mut at = Some(p.clone());
            let mut steps = 0;
            let mut cycle = false;
            while let Some(a) = at {
                if a == uid {
                    cycle = true;
                    break;
                }
                steps += 1;
                if steps > 100_000 {
                    break;
                }
                at = place.get(&a).and_then(|x| x.0.clone());
            }
            if cycle {
                cycles.push((id, uid, parent.clone(), key));
                continue;
            }
        }
        place.insert(uid, (parent, key, hlc));
    }
    conn.execute("DELETE FROM parked WHERE reason = 'cycle'", [])?;
    for (id, uid, parent, key) in cycles {
        // Only a move already applied, or our own not back yet, is ever
        // skipped as a cycle: apply_one lets a 'cycle' row's echo through.
        #[cfg(debug_assertions)]
        {
            let known = |sql: &str| conn.query_row(sql, params![id], |_| Ok(())).optional().map(|o| o.is_some());
            debug_assert!(
                known("SELECT 1 FROM applied_changes WHERE change_id = ?")? || known("SELECT 1 FROM pending_changes WHERE change_id = ?")?,
                "a move skipped as a cycle was never applied: {id}"
            );
        }
        let payload = serde_json::json!({ "uid": uid, "parent_uid": parent, "order_key": key }).to_string();
        conn.execute("INSERT OR IGNORE INTO parked(change_id, payload, reason) VALUES (?, ?, 'cycle')", params![id, payload])?;
    }
    for mut ns in NoteSync::all(conn)? {
        if let Some((parent, key, hlc)) = place.get(&ns.uid)
            && (ns.parent_uid != *parent || ns.order_key != *key || ns.place_hlc != *hlc)
        {
            ns.parent_uid = parent.clone();
            ns.order_key = key.clone();
            ns.place_hlc = hlc.clone();
            ns.save(conn)?;
        }
    }
    Ok(())
}

/// Make `cards` match `note_sync`: a row for every live note (new ones
/// get one), none for deleted ones, each under its parent (the top level
/// if its parent is deleted or not here), titles and order keys as agreed,
/// and positions in order-key order (uid breaking ties, so every device
/// orders equal keys alike).
fn materialize(conn: &Connection, b: &mut Batch) -> rusqlite::Result<()> {
    let all = NoteSync::all(conn)?;
    let by_uid: HashMap<&str, &NoteSync> = all.iter().map(|n| (n.uid.as_str(), n)).collect();
    let live = |u: &str| by_uid.get(u).is_some_and(|n| !n.deleted);
    // Deleted notes lose their rows.
    for ns in all.iter().filter(|n| n.deleted && n.local_id.is_some()) {
        let id = ns.local_id.unwrap();
        conn.execute("DELETE FROM blocks WHERE doc_id = ?", params![id])?;
        conn.execute("DELETE FROM links WHERE from_id = ?", params![id])?;
        conn.execute("DELETE FROM cards WHERE id = ?", params![id])?;
        conn.execute("UPDATE note_sync SET local_id = NULL WHERE uid = ?", params![ns.uid])?;
    }
    // Live notes, parents first.
    let depth = |n: &NoteSync| -> usize {
        let mut d = 0;
        let mut at = n.parent_uid.clone();
        while let Some(p) = at {
            if !live(&p) || d > 10_000 {
                break;
            }
            d += 1;
            at = by_uid.get(p.as_str()).and_then(|x| x.parent_uid.clone());
        }
        d
    };
    let mut order: Vec<&NoteSync> = all.iter().filter(|n| !n.deleted).collect();
    order.sort_by_key(|n| (depth(n), n.uid.clone()));
    let mut local: HashMap<String, i64> = HashMap::new();
    for ns in &order {
        if let Some(id) = ns.local_id {
            let exists: bool =
                conn.query_row("SELECT 1 FROM cards WHERE id = ?", params![id], |_| Ok(())).optional()?.is_some();
            if exists {
                local.insert(ns.uid.clone(), id);
            }
        }
    }
    for ns in order {
        let parent = ns.parent_uid.as_deref().filter(|p| live(p)).and_then(|p| local.get(p).copied());
        match local.get(&ns.uid) {
            Some(&id) => {
                conn.execute(
                    "UPDATE cards SET parent = ?, order_key = ?, title = ? WHERE id = ?
                       AND (parent IS NOT ? OR order_key != ? OR title != ?)",
                    params![parent, ns.order_key, ns.title, id, parent, ns.order_key, ns.title],
                )?;
                if let Some(body) = b.bodies.remove(&ns.uid) {
                    write_body(conn, id, &ns.slug, &body)?;
                }
            }
            None => {
                let id = next_local_id(conn)?;
                let slug = free_slug(conn, &ns.slug, &ns.uid)?;
                let t = now();
                conn.execute(
                    "INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at, uid, order_key)
                     VALUES (?, ?, 0, ?, ?, ?, ?, ?, ?)",
                    params![id, parent, slug, ns.title, t, t, ns.uid, ns.order_key],
                )?;
                let body = b.bodies.remove(&ns.uid).unwrap_or_else(|| ns.base_body.clone());
                write_body(conn, id, &slug, &body)?;
                conn.execute(
                    "UPDATE note_sync SET local_id = ?, slug = ?, body_hash = ? WHERE uid = ?",
                    params![id, slug, hash(&body_rows(conn, id)?), ns.uid],
                )?;
                local.insert(ns.uid.clone(), id);
            }
        }
    }
    // Positions within each sibling list.
    // (id, parent, order key, uid, position)
    type Card = (i64, Option<i64>, String, String, i64);
    let rows: Vec<Card> = conn
        .prepare("SELECT id, parent, order_key, uid, position FROM cards")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    // Sibling lists: (order key, uid, id, position).
    type Sibling = (String, String, i64, i64);
    let mut groups: HashMap<Option<i64>, Vec<Sibling>> = HashMap::new();
    for (id, parent, key, uid, pos) in rows {
        groups.entry(parent).or_default().push((key, uid, id, pos));
    }
    for list in groups.values_mut() {
        list.sort();
        for (i, (_, _, id, pos)) in list.iter().enumerate() {
            if *pos != i as i64 {
                conn.execute("UPDATE cards SET position = ? WHERE id = ?", params![i as i64, id])?;
            }
        }
    }
    Ok(())
}

/// A local id for a new note: above every id in use (notes, blocks,
/// links), so it never takes the blocks of a note that's gone.
fn next_local_id(conn: &Connection) -> rusqlite::Result<i64> {
    let max: i64 = conn.query_row(
        "SELECT max(coalesce((SELECT max(id) FROM cards), 0), coalesce((SELECT max(doc_id) FROM blocks), 0),
                    coalesce((SELECT max(from_id) FROM links), 0))",
        [],
        |r| r.get(0),
    )?;
    Ok(max + 1)
}

/// `slug`, or one made unique with the note's uid if another note here
/// has it.
fn free_slug(conn: &Connection, slug: &str, uid: &str) -> rusqlite::Result<String> {
    let base = if slug.is_empty() { format!("u-{}", &uid[uid.len().saturating_sub(8)..]) } else { slug.to_string() };
    let mut s = base.clone();
    let mut n = 0;
    while conn.query_row("SELECT 1 FROM cards WHERE slug = ?", params![s], |_| Ok(())).optional()?.is_some() {
        n += 1;
        s = format!("{base}-{}", &uid[uid.len().saturating_sub(4 + n)..]);
    }
    Ok(s)
}

#[cfg(test)]
#[path = "chat_cut_tests.rs"]
mod chat_cut_tests;

#[cfg(test)]
#[path = "chat_delete_wait_tests.rs"]
mod chat_delete_wait_tests;

#[cfg(test)]
#[path = "revive_lock_tests.rs"]
mod revive_lock_tests;

#[cfg(test)]
#[path = "notes_opened_tests.rs"]
mod notes_opened_tests;
