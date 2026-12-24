//! The change log and each note's sync state.
//!
//! Once sync is on for a database (`enable_sync`), every save records
//! what it changed, in the same transaction (`record`): it compares each
//! note it wrote with the note's row in `note_sync` (title, place, body
//! fingerprint) and appends the changes that tell it to another device to
//! `pending_changes`. Typing coalesces: while a note's body change hasn't
//! been sent yet, a new edit replaces its body rather than adding another.
//!
//! `note_sync` is also what the sync engine (`learning_skills_sync`)
//! keeps per note: the body every device agreed on (`base_body`, as of
//! `rev`: the common ancestor a merge starts from), the clock times of the
//! last rename and move, the note's place as the replay of moves puts it,
//! and tombstones.

use crate::change::{Change, Op, hash};
use crate::hlc::Hlc;
use crate::{now, now_ms, read_meta_in, write_meta_in};
use rusqlite::{Connection, OptionalExtension, params};

pub const META_ENABLED: &str = "sync.log";
pub const META_DEVICE_ID: &str = "device_id";
pub const META_DEVICE_NAME: &str = "device_name";
pub const META_LIBRARY_ID: &str = "library_id";
pub const META_HLC: &str = "sync.hlc";
pub const META_CURSOR: &str = "sync_cursor";
/// The id of the change at the cursor's seq (hub-went-back.md).
pub const META_CURSOR_ID: &str = "sync_cursor_id";
/// The hub's log fingerprint at the cursor's seq (restore-cursor-check.md):
/// shown at the next pull with the cursor, so the hub checks the whole log
/// read, not one row. None from a hub that has none: the id alone is checked.
pub const META_CURSOR_FP: &str = "sync_cursor_fp";
/// The last of our changes the hub said it stored: "<seq> <change id>".
pub const META_ACKED: &str = "sync_acked";
/// "1" while starting over: the hub's log read again from its start, and
/// what it lost not yet queued to go (`learning_skills_sync`'s restate).
pub const META_RESTATING: &str = "sync_restating";
/// The id of the hub this device was last paired with (its `hello`'s
/// `hub_id`): another one means reading that hub from its start.
pub const META_HUB_ID: &str = "sync_hub_id";

pub fn new_uid() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// `cards.uid` and `cards.order_key`, added and filled once: a UUIDv7 for
/// every note, and keys in the notes' current order. The database file is
/// copied next to itself first (`<db>.pre-sync-<time>`); if that fails,
/// nothing is changed and opening fails. Each open also fills either for
/// rows written without them (by hand, or by an older build).
pub fn migrate_ids(conn: &Connection) -> rusqlite::Result<()> {
    let has_uid: bool = conn
        .query_row("SELECT 1 FROM pragma_table_info('cards') WHERE name = 'uid'", [], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    if !has_uid {
        let notes: i64 = conn.query_row("SELECT count(*) FROM cards", [], |r| r.get(0))?;
        if let Some(path) = conn.path().filter(|p| !p.is_empty())
            && notes > 0
        {
            // Checked and recorded as an automatic backup (`backups.rs`).
            let backup = match crate::backups::auto_backup(conn, std::path::Path::new(path), "pre-sync") {
                Ok(b) => b,
                Err(e) => {
                    return Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                        Some(format!("not migrating: the backup before it failed ({e})")),
                    ));
                }
            };
            eprintln!("learning-skills: copied the library to {} before adding note ids", crate::for_log(&backup.display().to_string()));
        }
        crate::in_tx(conn, || {
            conn.execute("ALTER TABLE cards ADD COLUMN uid TEXT NOT NULL DEFAULT ''", [])?;
            conn.execute("ALTER TABLE cards ADD COLUMN order_key TEXT NOT NULL DEFAULT ''", [])?;
            Ok(())
        })?;
    }
    conn.execute("CREATE UNIQUE INDEX IF NOT EXISTS idx_cards_uid ON cards(uid) WHERE uid != ''", [])?;
    fill_ids(conn)?;
    if read_meta_in(conn, META_DEVICE_ID).is_none() {
        write_meta_in(conn, META_DEVICE_ID, &new_uid())?;
    }
    if read_meta_in(conn, META_DEVICE_NAME).is_none() {
        write_meta_in(conn, META_DEVICE_NAME, "Unnamed device")?;
    }
    Ok(())
}

/// A uid for every row without one; order keys for every sibling list
/// that has none yet, in its position order.
fn fill_ids(conn: &Connection) -> rusqlite::Result<()> {
    let missing: Vec<i64> =
        conn.prepare("SELECT id FROM cards WHERE uid = ''")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let unkeyed: Vec<Option<i64>> = conn
        .prepare("SELECT DISTINCT parent FROM cards WHERE order_key = ''")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if missing.is_empty() && unkeyed.is_empty() {
        return Ok(());
    }
    crate::in_tx(conn, || {
        for id in missing {
            conn.execute("UPDATE cards SET uid = ? WHERE id = ?", params![new_uid(), id])?;
        }
        for parent in unkeyed {
            let rows: Vec<(i64, String)> = conn
                .prepare("SELECT id, order_key FROM cards WHERE parent IS ? ORDER BY position, id")?
                .query_map(params![parent], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            // Only a list with no keys at all: one that has some is keyed
            // by saves (`library_io::order_keys`).
            if rows.iter().all(|r| r.1.is_empty()) {
                for ((id, _), key) in rows.iter().zip(crate::frac::spread(rows.len())) {
                    conn.execute("UPDATE cards SET order_key = ? WHERE id = ?", params![key, id])?;
                }
            }
        }
        Ok(())
    })
}

/// The sync tables, created if missing.
pub fn sync_schema(conn: &Connection) -> rusqlite::Result<()> {
    // `restate_covers` first had one column (a join-wip build): scratch,
    // emptied by every start over, so made again with both.
    let old_covers = conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'restate_covers'", [], |_| Ok(())).is_ok()
        && conn.query_row("SELECT 1 FROM pragma_table_info('restate_covers') WHERE name = 'covered_by'", [], |_| Ok(())).is_err();
    if old_covers {
        conn.execute_batch("DROP TABLE restate_covers")?;
    }
    conn.execute_batch(
        "
        -- Changes made here, oldest first (rowid), until the hub has them
        -- and they came back: `sent` once a push was tried (it's never
        -- coalesced into again), `pushed` once the hub said it has it.
        CREATE TABLE IF NOT EXISTS pending_changes (
          change_id  TEXT PRIMARY KEY,
          hlc        TEXT NOT NULL,
          payload    TEXT NOT NULL,
          created_at INTEGER NOT NULL,
          uid        TEXT NOT NULL DEFAULT '',
          kind       TEXT NOT NULL DEFAULT '',
          sent       INTEGER NOT NULL DEFAULT 0,
          pushed     INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_pending_uid ON pending_changes(uid);
        -- Every change already applied (or seen come back, for our own).
        CREATE TABLE IF NOT EXISTS applied_changes (change_id TEXT PRIMARY KEY);
        -- Changes that can't apply yet (their note or its parent isn't
        -- here), retried as others apply; and moves skipped for a cycle.
        CREATE TABLE IF NOT EXISTS parked (
          change_id TEXT PRIMARY KEY,
          payload   TEXT NOT NULL,
          reason    TEXT NOT NULL,
          seq       INTEGER NOT NULL DEFAULT 0
        );
        -- `base_body`: the note's body as of `rev`, the last version every
        -- device agreed on (block rows as JSON, `body_rows`). `body_hash`:
        -- the body as last recorded or applied here, to see local edits.
        CREATE TABLE IF NOT EXISTS note_sync (
          uid         TEXT PRIMARY KEY,
          rev         INTEGER NOT NULL DEFAULT 0,
          base_body   TEXT NOT NULL DEFAULT '[]',
          body_hash   TEXT NOT NULL DEFAULT '',
          deleted     INTEGER NOT NULL DEFAULT 0,
          deleted_hlc TEXT NOT NULL DEFAULT '',
          local_id    INTEGER,
          title       TEXT NOT NULL DEFAULT '',
          title_hlc   TEXT NOT NULL DEFAULT '',
          parent_uid  TEXT,
          order_key   TEXT NOT NULL DEFAULT '',
          place_hlc   TEXT NOT NULL DEFAULT '',
          slug        TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_note_sync_local ON note_sync(local_id);
        -- Every placement a note was given (its creation and each move),
        -- replayed in clock order to place notes the same on every device.
        CREATE TABLE IF NOT EXISTS moves (
          change_id  TEXT PRIMARY KEY,
          uid        TEXT NOT NULL,
          hlc        TEXT NOT NULL,
          parent_uid TEXT,
          order_key  TEXT NOT NULL
        );
        -- Starting over (hub-went-back.md): changes sent again for a hub
        -- that lost them, some at the clock they were first made (kept
        -- here only, never sent); and, while it reads the hub's log again,
        -- what it saw there: every change id, and each note's latest
        -- title clock and whether its last word there was a delete.
        CREATE TABLE IF NOT EXISTS restated (change_id TEXT PRIMARY KEY);
        -- The change each note's `base_body` came from (its creation or a
        -- body) and its clock; and, during a start over, that change, its
        -- clock and the body as they were before it began (`restate.rs`).
        CREATE TABLE IF NOT EXISTS note_base (uid TEXT PRIMARY KEY, change_id TEXT NOT NULL, hlc TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS restate_mine (uid TEXT PRIMARY KEY, change_id TEXT, hlc TEXT NOT NULL DEFAULT '', body TEXT NOT NULL DEFAULT '[]');
        CREATE TABLE IF NOT EXISTS restate_seen (change_id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS restate_hub (
          uid       TEXT PRIMARY KEY,
          title_hlc TEXT NOT NULL DEFAULT '',
          deleted   INTEGER NOT NULL DEFAULT 0
        );
        -- The study sessions it saw there (the latest `rev` of each), and
        -- their visits, by uid.
        CREATE TABLE IF NOT EXISTS restate_sessions (uid TEXT PRIMARY KEY, rev INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS restate_visits (uid TEXT PRIMARY KEY);
        -- The AI marks it saw there (0a), by mark uid.
        CREATE TABLE IF NOT EXISTS restate_marks (mark_uid TEXT PRIMARY KEY);
        -- And the covers it saw there: the covered mark, and the mark
        -- that covered it there.
        CREATE TABLE IF NOT EXISTS restate_covers (mark_uid TEXT NOT NULL, covered_by TEXT NOT NULL, PRIMARY KEY (mark_uid, covered_by));
        -- The chats it saw there (8a), by uid: their creations, each
        -- line's parts (a line is seen when all its parts are), the
        -- newest title clock of each, and their deletes.
        CREATE TABLE IF NOT EXISTS restate_chats (uid TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS restate_chat_parts (uid TEXT NOT NULL, part INTEGER NOT NULL, parts INTEGER NOT NULL, PRIMARY KEY (uid, part));
        CREATE TABLE IF NOT EXISTS restate_chat_titles (uid TEXT PRIMARY KEY, hlc TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS restate_chat_deletes (uid TEXT PRIMARY KEY);
        ",
    )
}

pub fn enabled(conn: &Connection) -> bool {
    read_meta_in(conn, META_ENABLED).as_deref() == Some("1")
}

pub fn device_id(conn: &Connection) -> String {
    read_meta_in(conn, META_DEVICE_ID).unwrap_or_default()
}

pub fn device_name(conn: &Connection) -> String {
    read_meta_in(conn, META_DEVICE_NAME).unwrap_or_else(|| "Unnamed device".into())
}

pub fn library_id(conn: &Connection) -> String {
    read_meta_in(conn, META_LIBRARY_ID).unwrap_or_default()
}

/// Turn the change log on: every note gets a `NoteCreated` (parents
/// first) and its row in `note_sync`, so a hub this device pushes to can
/// hand the whole library to a new device. `library_id`: the library this
/// joins (`None`: a new one). Does nothing if it's on already.
pub fn enable_sync(conn: &Connection, library_id: Option<&str>) -> rusqlite::Result<()> {
    if enabled(conn) {
        return Ok(());
    }
    crate::in_tx(conn, || {
        write_meta_in(conn, META_ENABLED, "1")?;
        if read_meta_in(conn, META_LIBRARY_ID).is_none() || library_id.is_some() {
            write_meta_in(conn, META_LIBRARY_ID, &library_id.map_or_else(new_uid, str::to_string))?;
        }
        let ids: Vec<i64> = conn.prepare("SELECT id FROM cards")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in parents_first(conn, &ids)? {
            record_note(conn, id)?;
        }
        // And the study sessions this device owns.
        crate::study::record_history_in(conn)
    })
}

/// The next clock time for a change made here.
pub fn tick(conn: &Connection) -> rusqlite::Result<String> {
    let last = read_meta_in(conn, META_HLC).and_then(|s| Hlc::parse(&s));
    let t = Hlc::tick(last.as_ref(), now_ms(), &device_id(conn)).to_string();
    write_meta_in(conn, META_HLC, &t)?;
    Ok(t)
}

/// The clock after seeing a change made at `remote`.
pub fn observe(conn: &Connection, remote: &str) -> rusqlite::Result<()> {
    let Some(remote) = Hlc::parse(remote) else { return Ok(()) };
    let last = read_meta_in(conn, META_HLC).and_then(|s| Hlc::parse(&s));
    let t = Hlc::recv(last.as_ref(), &remote, now_ms(), &device_id(conn)).to_string();
    write_meta_in(conn, META_HLC, &t)
}

/// Make a change here: a new id and clock time, into `pending_changes`.
/// Returns it.
///
/// A chat change (8a) out of bounds (`Op::check`) is refused here, so it
/// never reaches the hub, which would refuse its whole batch.
pub fn emit(conn: &Connection, op: Op) -> rusqlite::Result<Change> {
    if op.is_chat() || op.is_ai_access() {
        op.check().map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    }
    let hlc = tick(conn)?;
    let c = Change::new(new_uid(), device_id(conn), device_name(conn), hlc, library_id(conn), op);
    conn.execute(
        "INSERT INTO pending_changes(change_id, hlc, payload, created_at, uid, kind) VALUES (?, ?, ?, ?, ?, ?)",
        params![c.id, c.hlc, c.to_json(), now(), c.op.uid(), c.op.kind()],
    )?;
    Ok(c)
}

/// One note's sync state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteSync {
    pub uid: String,
    pub rev: i64,
    pub base_body: String,
    pub body_hash: String,
    pub deleted: bool,
    /// When it was deleted (a creation older than that doesn't bring it
    /// back; an edit does, whenever it was made).
    pub deleted_hlc: String,
    pub local_id: Option<i64>,
    pub title: String,
    pub title_hlc: String,
    pub parent_uid: Option<String>,
    pub order_key: String,
    pub place_hlc: String,
    pub slug: String,
}

const NS_COLS: &str =
    "uid, rev, base_body, body_hash, deleted, deleted_hlc, local_id, title, title_hlc, parent_uid, order_key, place_hlc, slug";

fn ns_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NoteSync> {
    Ok(NoteSync {
        uid: r.get(0)?,
        rev: r.get(1)?,
        base_body: r.get(2)?,
        body_hash: r.get(3)?,
        deleted: r.get::<_, i64>(4)? != 0,
        deleted_hlc: r.get(5)?,
        local_id: r.get(6)?,
        title: r.get(7)?,
        title_hlc: r.get(8)?,
        parent_uid: r.get(9)?,
        order_key: r.get(10)?,
        place_hlc: r.get(11)?,
        slug: r.get(12)?,
    })
}

impl NoteSync {
    pub fn load(conn: &Connection, uid: &str) -> rusqlite::Result<Option<NoteSync>> {
        conn.query_row(&format!("SELECT {NS_COLS} FROM note_sync WHERE uid = ?"), params![uid], ns_from_row).optional()
    }

    pub fn by_local_id(conn: &Connection, id: i64) -> rusqlite::Result<Option<NoteSync>> {
        conn.query_row(&format!("SELECT {NS_COLS} FROM note_sync WHERE local_id = ? AND deleted = 0"), params![id], ns_from_row)
            .optional()
    }

    pub fn all(conn: &Connection) -> rusqlite::Result<Vec<NoteSync>> {
        conn.prepare(&format!("SELECT {NS_COLS} FROM note_sync"))?.query_map([], ns_from_row)?.collect()
    }

    pub fn save(&self, conn: &Connection) -> rusqlite::Result<()> {
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO note_sync({NS_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
            ),
            params![
                self.uid,
                self.rev,
                self.base_body,
                self.body_hash,
                self.deleted as i64,
                self.deleted_hlc,
                self.local_id,
                self.title,
                self.title_hlc,
                self.parent_uid,
                self.order_key,
                self.place_hlc,
                self.slug,
            ],
        )?;
        Ok(())
    }
}

/// Record a placement (a creation or a move) for the replay.
pub fn add_move(conn: &Connection, change_id: &str, uid: &str, hlc: &str, parent_uid: Option<&str>, key: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO moves(change_id, uid, hlc, parent_uid, order_key) VALUES (?, ?, ?, ?, ?)",
        params![change_id, uid, hlc, parent_uid, key],
    )?;
    Ok(())
}

/// The note's agreed body (`base_body`) came from change `c`.
pub fn set_base_change(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO note_base(uid, change_id, hlc) VALUES (?, ?, ?)
         ON CONFLICT(uid) DO UPDATE SET change_id = excluded.change_id, hlc = excluded.hlc",
        params![c.op.uid(), c.id, c.hlc],
    )?;
    Ok(())
}

/// A note's body as it travels: its stored block rows, as JSON.
pub fn body_rows(conn: &Connection, local_id: i64) -> rusqlite::Result<String> {
    let rows = crate::library_io::stored_rows(conn, local_id)?;
    Ok(serde_json::to_string(&rows).expect("rows serialize"))
}

/// Replace note `local_id`'s blocks (and its links) with `body` (as
/// `body_rows` makes it). A body that doesn't parse leaves it empty.
pub fn write_body(conn: &Connection, local_id: i64, slug: &str, body: &str) -> rusqlite::Result<()> {
    // A body that won't read writes nothing: read as "no blocks", it
    // would empty the note (unreadable-body-never-empties.md).
    let rows: Vec<crate::library_io::BlockRow> =
        serde_json::from_str(body).map_err(|e| rusqlite::Error::ToSqlConversionFailure(format!("an unreadable note body: {e}").into()))?;
    conn.execute("DELETE FROM blocks WHERE doc_id = ?", params![local_id])?;
    let mut ins = conn.prepare_cached(
        "INSERT OR IGNORE INTO blocks(id, doc_id, parent_block, position, kind, text, runs_json, attrs_json, depth)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    for (id, parent, pos, kind, text, runs, attrs, depth) in rows {
        ins.execute(params![id, local_id, parent, pos, kind, text, runs, attrs, depth])?;
    }
    let blocks = crate::library_io::read_doc_blocks(conn, local_id)?;
    // A synced note naming a picture this device hasn't got: `have = 0`.
    crate::assets::note_refs(conn, &blocks)?;
    crate::library_io::write_doc_links(conn, learning_skills_core::DocId(local_id as u64), slug, &blocks)
}

/// `ids` ordered so every note comes after its parent.
pub fn parents_first(conn: &Connection, ids: &[i64]) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached("SELECT parent FROM cards WHERE id = ?")?;
    let mut with_depth = Vec::with_capacity(ids.len());
    for &id in ids {
        let mut depth = 0;
        let mut at = id;
        while depth < 10_000 {
            let Some(p): Option<i64> = stmt.query_row(params![at], |r| r.get(0)).optional()?.flatten() else { break };
            depth += 1;
            at = p;
        }
        with_depth.push((depth, id));
    }
    with_depth.sort();
    Ok(with_depth.into_iter().map(|(_, id)| id).collect())
}

/// After a save wrote notes `touched` and deleted `removed` (local ids):
/// the changes that tell another device, if sync is on. Runs inside the
/// save's transaction.
pub fn record(conn: &Connection, touched: &[learning_skills_core::DocId], removed: &[learning_skills_core::DocId]) -> rusqlite::Result<()> {
    if !enabled(conn) {
        return Ok(());
    }
    let ids: Vec<i64> = touched.iter().map(|d| d.0 as i64).collect();
    for id in parents_first(conn, &ids)? {
        record_note(conn, id)?;
    }
    for d in removed {
        if let Some(mut ns) = NoteSync::by_local_id(conn, d.0 as i64)? {
            let c = emit(conn, Op::NoteDeleted { uid: ns.uid.clone() })?;
            ns.deleted = true;
            ns.deleted_hlc = c.hlc;
            ns.local_id = None;
            ns.save(conn)?;
        }
    }
    Ok(())
}

/// The uid of note `id`, given one if it has none.
fn uid_of(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    let uid: Option<String> = conn.query_row("SELECT uid FROM cards WHERE id = ?", params![id], |r| r.get(0)).optional()?;
    match uid {
        Some(u) if u.is_empty() => {
            let u = new_uid();
            conn.execute("UPDATE cards SET uid = ? WHERE id = ?", params![u, id])?;
            Ok(Some(u))
        }
        other => Ok(other),
    }
}

/// Compare note `id` as stored with its `note_sync` row; emit what differs.
fn record_note(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    let Some(uid) = uid_of(conn, id)? else { return Ok(()) };
    let (parent, order_key, title, slug): (Option<i64>, String, String, String) = conn.query_row(
        "SELECT parent, order_key, title, slug FROM cards WHERE id = ?",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let parent_uid = match parent {
        Some(p) => uid_of(conn, p)?,
        None => None,
    };
    let body = body_rows(conn, id)?;
    let body_hash = hash(&body);
    let Some(mut ns) = NoteSync::load(conn, &uid)? else {
        let c = emit(
            conn,
            Op::NoteCreated {
                uid: uid.clone(),
                parent_uid: parent_uid.clone(),
                order_key: order_key.clone(),
                title: title.clone(),
                slug: slug.clone(),
                body,
            },
        )?;
        add_move(conn, &c.id, &uid, &c.hlc, parent_uid.as_deref(), &order_key)?;
        // rev 0: no version agreed yet; the hub taking the creation makes
        // this body version 1.
        return NoteSync {
            uid,
            rev: 0,
            base_body: "[]".into(),
            body_hash,
            deleted: false,
            deleted_hlc: String::new(),
            local_id: Some(id),
            title,
            title_hlc: c.hlc.clone(),
            parent_uid,
            order_key,
            place_hlc: c.hlc,
            slug,
        }
        .save(conn);
    };
    if ns.deleted {
        return Ok(());
    }
    ns.local_id = Some(id);
    if title != ns.title {
        let c = emit(conn, Op::NoteRenamed { uid: uid.clone(), title: title.clone() })?;
        ns.title = title;
        ns.title_hlc = c.hlc;
    }
    if parent_uid != ns.parent_uid || order_key != ns.order_key {
        let c = emit(conn, Op::NoteMoved { uid: uid.clone(), parent_uid: parent_uid.clone(), order_key: order_key.clone() })?;
        add_move(conn, &c.id, &uid, &c.hlc, parent_uid.as_deref(), &order_key)?;
        ns.parent_uid = parent_uid;
        ns.order_key = order_key;
        ns.place_hlc = c.hlc;
    }
    if body_hash != ns.body_hash {
        // `base_rev` is set again when it's pushed (`learning_skills_sync`):
        // the version the hub has by then.
        if !coalesce_body(conn, &uid, &body)? {
            emit(conn, Op::NoteBodySet { uid: uid.clone(), base_rev: ns.rev, body })?;
        }
        ns.body_hash = body_hash;
    }
    ns.save(conn)
}

/// A body edit while the note's last body change (or its creation) is
/// still unsent: the new body goes into that change. `false`: there's
/// none to go into. Never one sent again for a hub that lost it
/// (`restated`): one with its first id may reach the hub from another
/// device first, and the hub keeps only one change per id.
fn coalesce_body(conn: &Connection, uid: &str, body: &str) -> rusqlite::Result<bool> {
    let open: Option<(String, String)> = conn
        .query_row(
            "SELECT change_id, payload FROM pending_changes
             WHERE uid = ? AND kind IN ('body', 'created') AND sent = 0
               AND change_id NOT IN (SELECT change_id FROM restated)
             ORDER BY rowid DESC LIMIT 1",
            params![uid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, payload)) = open else { return Ok(false) };
    let Some(mut c) = Change::from_json(&payload) else { return Ok(false) };
    match &mut c.op {
        // The edit is made now: a body change's clock moves with it, in
        // the row and the payload. A merge reads it for same-words and
        // both-moved clashes, and kept at the first edit's time a pull
        // stamped before this edit would win them.
        Op::NoteBodySet { body: b, .. } => {
            *b = body.to_string();
            c.hlc = tick(conn)?;
        }
        // A creation's clock is also its place and title clock: moved
        // here, a move or rename made before this edit would lose to it.
        // Nothing compares a creation's body by clock.
        Op::NoteCreated { body: b, .. } => *b = body.to_string(),
        _ => return Ok(false),
    }
    conn.execute("UPDATE pending_changes SET hlc = ?, payload = ? WHERE change_id = ?", params![c.hlc, c.to_json(), id])?;
    Ok(true)
}

/// Pending changes not yet confirmed by the hub, oldest first:
/// (change, sent, pushed).
pub fn pending(conn: &Connection) -> rusqlite::Result<Vec<(Change, bool, bool)>> {
    let rows: Vec<(String, i64, i64)> = conn
        .prepare("SELECT payload, sent, pushed FROM pending_changes ORDER BY rowid")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows.into_iter().filter_map(|(p, s, d)| Change::from_json(&p).map(|c| (c, s != 0, d != 0))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use learning_skills_core::format::markdown::from_markdown;
    use learning_skills_core::{DocId, Library};

    fn kinds(conn: &Connection) -> Vec<String> {
        pending(conn).unwrap().iter().map(|(c, _, _)| format!("{}:{}", c.op.kind(), c.op.uid())).collect()
    }

    fn uid(conn: &Connection, id: DocId) -> String {
        conn.query_row("SELECT uid FROM cards WHERE id = ?", params![id.0 as i64], |r| r.get(0)).unwrap()
    }

    /// Every clock this build writes is in the fixed form the pull now
    /// insists on (`hlc::is_fixed`), and reads back as itself: `tick`,
    /// `observe` (`Hlc::recv`) and `emit`, from a fresh clock, after a far
    /// later remote one, and with the counter past 99 999.
    #[test]
    fn every_clock_this_build_writes_is_in_the_fixed_form() {
        let c = crate::open_in_memory().unwrap();
        enable_sync(&c, None).unwrap();
        let mut seen = vec![tick(&c).unwrap()];
        let far = crate::hlc::Hlc { wall_ms: now_ms() + 86_400_000, counter: 7, device: "phone-1".into() }.to_string();
        observe(&c, &far).unwrap();
        seen.push(read_meta_in(&c, META_HLC).unwrap());
        for _ in 0..3 {
            seen.push(tick(&c).unwrap());
        }
        seen.push(emit(&c, Op::NoteRenamed { uid: "u".into(), title: "SYNC TEST".into() }).unwrap().hlc);
        let big = crate::hlc::Hlc { wall_ms: now_ms() + 86_400_000, counter: 123_456, device: "phone-1".into() }.to_string();
        observe(&c, &big).unwrap();
        seen.push(tick(&c).unwrap());
        for h in &seen {
            assert!(crate::hlc::is_fixed(h), "{h}");
            assert_eq!(crate::hlc::Hlc::parse(h).unwrap().to_string(), *h);
        }
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
    }

    #[test]
    fn nothing_is_logged_until_sync_is_on() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        lib.add_for_tests("a", None);
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        assert!(pending(&c).unwrap().is_empty());
        assert!(!device_id(&c).is_empty());
    }

    #[test]
    fn enabling_logs_every_note_parents_first() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        let a1 = lib.add_for_tests("a1", Some(a));
        let b = lib.add_for_tests("b", None);
        // a1 under b, then b under nothing: b has a lower id than a1's parent... order by depth.
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        enable_sync(&c, None).unwrap();
        let k = kinds(&c);
        assert_eq!(k.len(), 3);
        assert!(k.iter().all(|s| s.starts_with("created:")));
        let pos = |id| k.iter().position(|s| s.ends_with(&uid(&c, id))).unwrap();
        assert!(pos(a) < pos(a1));
        let _ = b;
        // Again: nothing more.
        enable_sync(&c, None).unwrap();
        assert_eq!(kinds(&c).len(), 3);
    }

    #[test]
    fn a_save_logs_renames_moves_bodies_and_deletes() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        let b = lib.add_for_tests("b", None);
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        enable_sync(&c, None).unwrap();
        c.execute("UPDATE pending_changes SET sent = 1, pushed = 1", []).unwrap();
        let before = kinds(&c).len();

        lib.set_title(a, "A!");
        lib.move_doc(b, Some(a), 0);
        lib.get_mut(a).unwrap().blocks = from_markdown("hello");
        lib.mark_dirty(a);
        crate::save_changes_in(&c, &mut lib, 2).unwrap();
        let k = kinds(&c)[before..].to_vec();
        let (ua, ub) = (uid(&c, a), uid(&c, b));
        assert!(k.contains(&format!("renamed:{ua}")), "{k:?}");
        assert!(k.contains(&format!("moved:{ub}")), "{k:?}");
        assert!(k.contains(&format!("body:{ua}")), "{k:?}");
        let n = kinds(&c).len();
        // Saving again with nothing new logs nothing.
        crate::save_changes_in(&c, &mut lib, 3).unwrap();
        assert_eq!(kinds(&c).len(), n);
        lib.remove(a);
        crate::save_changes_in(&c, &mut lib, 4).unwrap();
        let k = kinds(&c);
        assert!(k.contains(&format!("deleted:{ua}")) && k.contains(&format!("deleted:{ub}")), "{k:?}");
        assert!(NoteSync::load(&c, &ua).unwrap().unwrap().deleted);
    }

    #[test]
    fn typing_coalesces_into_the_unsent_body_change() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        enable_sync(&c, None).unwrap();
        c.execute("UPDATE pending_changes SET sent = 1, pushed = 1", []).unwrap();
        for (i, text) in ["h", "he", "hel", "hello"].iter().enumerate() {
            lib.get_mut(a).unwrap().blocks = from_markdown(text);
            lib.mark_dirty(a);
            crate::save_note_in(&c, &mut lib, a, 10 + i as i64).unwrap();
        }
        let bodies: Vec<Change> = pending(&c).unwrap().into_iter().map(|p| p.0).filter(|c| c.op.kind() == "body").collect();
        assert_eq!(bodies.len(), 1, "one body change for the whole edit");
        let Op::NoteBodySet { body, .. } = &bodies[0].op else { panic!() };
        assert!(body.contains("hello"));
        // Once it's been sent, the next edit is a change of its own.
        c.execute("UPDATE pending_changes SET sent = 1", []).unwrap();
        lib.get_mut(a).unwrap().blocks = from_markdown("hello!");
        lib.mark_dirty(a);
        crate::save_note_in(&c, &mut lib, a, 20).unwrap();
        let bodies: Vec<Change> = pending(&c).unwrap().into_iter().map(|p| p.0).filter(|c| c.op.kind() == "body").collect();
        assert_eq!(bodies.len(), 2);
    }

    #[test]
    fn body_rows_round_trip_through_write_body() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        let b = lib.add_for_tests("b", None);
        lib.get_mut(a).unwrap().blocks = from_markdown("# Title\n\n- one\n- **two** [[b]]\n\n| x | y |\n|---|---|\n| 1 | 2 |");
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        let body = body_rows(&c, a.0 as i64).unwrap();
        write_body(&c, b.0 as i64, "b", &body).unwrap();
        assert_eq!(body_rows(&c, b.0 as i64).unwrap(), body);
        let again = crate::read_library(&c).unwrap();
        assert_eq!(again.get(a).unwrap().blocks, again.get(b).unwrap().blocks);
    }

    #[test]
    fn a_synced_body_whose_runs_dont_fit_its_text_is_read_with_all_its_text() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        // As another device might send it: runs past the text's end, one
        // cutting into ✅, and a table cell's run far too long.
        let text = "see [[b]] done ✅";
        let cell = format!(r#"{{"cols":["left"],"rows":[[{{"text":"好","runs":[{{"len":{}}}]}}]]}}"#, u64::MAX);
        let body = serde_json::to_string(&vec![
            (11i64, None::<i64>, 0i64, "Text".to_string(), text.to_string(), r#"[{"len":17,"bold":true},{"len":50}]"#.to_string(), String::new(), 0i64),
            (12, None, 1, "Table".into(), String::new(), String::new(), cell, 0),
        ])
        .unwrap();
        write_body(&c, a.0 as i64, "a", &body).unwrap();
        let lib = crate::read_library(&c).unwrap();
        let blocks = &lib.get(a).unwrap().blocks;
        assert_eq!(blocks[0].text.text, text);
        assert_eq!(blocks[0].text.runs_len(), text.len());
        let learning_skills_core::BlockKind::Table(t) = &blocks[1].kind else { panic!("not a table") };
        assert_eq!(t.rows[0][0].text.text, "好");
        assert_eq!(t.rows[0][0].text.runs_len(), "好".len());
    }

    #[test]
    fn migration_backs_up_then_fills_uids_and_order_keys_in_tree_order() {
        let dir = std::env::temp_dir().join(format!("lsa-migrate-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.db");
        // A database as the app wrote it before sync: no uid, no order_key;
        // siblings by position, stored out of order.
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE cards (id INTEGER PRIMARY KEY, parent INTEGER, position INTEGER NOT NULL DEFAULT 0,
                   slug TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', body_xml TEXT NOT NULL DEFAULT '',
                   created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL);
                 INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES
                   (5, NULL, 1, 'b', 'B', 1, 1), (9, 5, 2, 'b3', 'B3', 1, 1), (2, NULL, 0, 'a', 'A', 1, 1),
                   (7, 5, 0, 'b1', 'B1', 1, 1), (3, 5, 1, 'b2', 'B2', 1, 1);",
            )
            .unwrap();
        }
        let before = {
            let c = crate::open_at(&path).unwrap();
            let lib = crate::read_library(&c).unwrap();
            let ids = |l: &Library, p: Option<DocId>| -> Vec<u64> {
                match p { Some(p) => l.children(p), None => l.roots() }.iter().map(|d| d.0).collect()
            };
            (ids(&lib, None), ids(&lib, Some(DocId(5))))
        };
        assert_eq!(before, (vec![2, 5], vec![7, 3, 9]));
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("library.db.pre-sync-"))
            .collect();
        assert_eq!(backups.len(), 1, "copied once, before");
        let old = rusqlite::Connection::open(backups[0].path()).unwrap();
        let cols: i64 =
            old.query_row("SELECT count(*) FROM pragma_table_info('cards') WHERE name = 'uid'", [], |r| r.get(0)).unwrap();
        assert_eq!(cols, 0, "the copy is the database as it was");
        let c = crate::open_at(&path).unwrap();
        let rows: Vec<(i64, String, String)> = c
            .prepare("SELECT id, uid, order_key FROM cards ORDER BY parent, order_key")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(rows.iter().all(|r| r.1.len() == 36 && crate::frac::is_valid(&r.2)), "{rows:?}");
        let uids: std::collections::HashSet<_> = rows.iter().map(|r| r.1.clone()).collect();
        assert_eq!(uids.len(), 5);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![2, 5, 7, 3, 9]);
        // Opening again changes nothing and makes no second copy.
        let total = c.total_changes();
        drop(c);
        let c = crate::open_at(&path).unwrap();
        assert_eq!(c.total_changes(), 0);
        let _ = total;
        let n = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().contains("pre-sync")).count();
        assert_eq!(n, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_and_moved_notes_get_keys_between_their_neighbours() {
        let c = crate::open_in_memory().unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("a", None);
        let b = lib.add_for_tests("b", None);
        let d = lib.add_for_tests("d", None);
        crate::save_changes_in(&c, &mut lib, 1).unwrap();
        let key = |id: DocId| -> String {
            c.query_row("SELECT order_key FROM cards WHERE id = ?", params![id.0 as i64], |r| r.get(0)).unwrap()
        };
        assert!(key(a) < key(b) && key(b) < key(d));
        let (ka, kb, kd) = (key(a), key(b), key(d));
        // d first: only d's key changes.
        lib.move_doc(d, None, 0);
        crate::save_changes_in(&c, &mut lib, 2).unwrap();
        assert_eq!((key(a), key(b)), (ka.clone(), kb.clone()));
        assert!(key(d) < ka && key(d) != kd);
        // And back between a and b.
        lib.move_doc(d, None, 1);
        crate::save_changes_in(&c, &mut lib, 2).unwrap();
        assert!(ka < key(d) && key(d) < kb);
        // A new one first.
        let e = lib.add_with_slug("e", None, "e".to_string()).unwrap();
        lib.move_doc(e, None, 0);
        crate::save_changes_in(&c, &mut lib, 3).unwrap();
        assert!(key(e) < ka);
        let again = crate::read_library(&c).unwrap();
        assert_eq!(again.roots(), &[e, a, d, b]);
        assert_eq!(again.roots(), lib.roots());
    }
}
