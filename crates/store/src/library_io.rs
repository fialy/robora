//! The library in SQLite: one row per note in `cards`, one per block in
//! `blocks`. Notes keep their row id as their `DocId`; across devices
//! they're known by `uid`, and siblings sort by `order_key` (a fractional
//! index, `frac`). A save writes only rows that differ, and, once sync is
//! on (`log::enable_sync`), records what it changed in the change log in
//! the same transaction.

use crate::block_row;
use crate::{in_tx, now};
use learning_skills_core::{Block, CardState, DocId, Document, Library};
use rusqlite::{Connection, params};
use std::collections::HashMap;

/// The one loader: the app at startup, `reload_library_from_disk` and the
/// MCP server all read through it, so every process sees the same ids.
/// `None` if there's nothing to load (an empty fresh install).
pub fn load_at(path: &std::path::Path) -> Option<Library> {
    let conn = match crate::open_at(path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("learning-skills-app: open db failed: {e}");
            return None;
        }
    };
    let lib = read_library(&conn).unwrap_or_else(|e| {
        eprintln!("learning-skills-app: read failed: {e}");
        Library::new()
    });
    if lib.is_empty() { None } else { Some(lib) }
}

/// Every note keeps its `cards.id` as its `DocId`. Parents go in before
/// their children (walking the tree from the roots, siblings by
/// order key), whatever order the rows are stored in. A card whose parent
/// is missing becomes a top-level note.
pub fn read_library(conn: &Connection) -> rusqlite::Result<Library> {
    read_with(conn, &mut |_| None)
}

/// The library as stored, reusing `old`'s blocks for every note not in
/// `changed`: after a sync batch, only the notes it changed are read
/// again. Everything else (the tree, slugs, titles, dates, saved rows) is
/// read from `cards` as `read_library` does, so moves, deletes and order
/// come out the same. Only for an `old` with nothing unsaved (`is_clean`):
/// otherwise its blocks may differ from storage, and it reads everything.
pub fn read_library_reusing(conn: &Connection, mut old: Library, changed: &std::collections::HashSet<DocId>) -> rusqlite::Result<Library> {
    if !old.is_clean() {
        eprintln!("learning-skills: unsaved changes in memory after a sync batch (a save failed?): reading the whole library");
        return read_library(conn);
    }
    read_with(conn, &mut |id| {
        if changed.contains(&id) {
            return None;
        }
        old.get(id)?;
        old.get_mut(id).map(|d| std::mem::take(&mut d.blocks))
    })
}

/// `read_library`, with each note's blocks from `reuse` when it has them
/// (tidied the same way), else from storage.
fn read_with(conn: &Connection, reuse: &mut dyn FnMut(DocId) -> Option<Vec<Block>>) -> rusqlite::Result<Library> {
    struct Card {
        id: i64,
        parent: Option<i64>,
        position: i64,
        order_key: String,
        slug: String,
        title: String,
        created_at: i64,
        modified_at: i64,
    }
    let cards: Vec<Card> = conn
        .prepare("SELECT id, parent, position, order_key, slug, title, created_at, modified_at FROM cards")?
        .query_map([], |r| {
            Ok(Card {
                id: r.get(0)?,
                parent: r.get(1)?,
                position: r.get(2)?,
                order_key: r.get(3)?,
                slug: r.get(4)?,
                title: r.get(5)?,
                created_at: r.get(6)?,
                modified_at: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let ids: std::collections::HashSet<i64> = cards.iter().map(|c| c.id).collect();
    let mut kids: HashMap<Option<i64>, Vec<usize>> = HashMap::new();
    for (i, c) in cards.iter().enumerate() {
        let parent = c.parent.filter(|p| ids.contains(p) && *p != c.id);
        kids.entry(parent).or_default().push(i);
    }
    for list in kids.values_mut() {
        // By order key; rows with none yet ('', written by hand) by
        // position.
        list.sort_by(|&a, &b| {
            let (a, b) = (&cards[a], &cards[b]);
            (&a.order_key, a.position, a.id).cmp(&(&b.order_key, b.position, b.id))
        });
    }
    let mut lib = Library::new();
    let mut done = vec![false; cards.len()];
    // Depth-first from the roots; anything not reached (a parent loop)
    // goes in at the top level after.
    let mut order: Vec<(usize, Option<i64>)> = Vec::with_capacity(cards.len());
    let mut stack: Vec<(usize, Option<i64>)> =
        kids.get(&None).map(|l| l.iter().rev().map(|&i| (i, None)).collect()).unwrap_or_default();
    loop {
        while let Some((i, parent)) = stack.pop() {
            if done[i] {
                continue;
            }
            done[i] = true;
            order.push((i, parent));
            if let Some(l) = kids.get(&Some(cards[i].id)) {
                stack.extend(l.iter().rev().map(|&k| (k, Some(cards[i].id))));
            }
        }
        match (0..cards.len()).find(|&i| !done[i]) {
            Some(i) => stack.push((i, None)),
            None => break,
        }
    }
    for (i, parent) in order {
        let c = &cards[i];
        let id = DocId(c.id as u64);
        let parent = parent.map(|p| DocId(p as u64)).filter(|p| lib.contains(*p));
        let slug = if c.slug.is_empty() { format!("n{}", c.id) } else { c.slug.clone() };
        if lib.insert_with_id(id, c.title.clone(), parent, slug).is_none() {
            // A duplicate slug (shouldn't happen): keep the note, under
            // a slug made from its id.
            if lib.insert_with_id(id, c.title.clone(), parent, format!("n{}", c.id)).is_none() {
                continue;
            }
        }
        let mut blocks = match reuse(id) {
            Some(b) => b,
            None => read_doc_blocks(conn, c.id)?,
        };
        // As Markdown would have it, where nothing visible differs (trailing
        // spaces, marks on edge spaces): so Markdown copies, exports and the
        // phone's Markdown editing give the note back as it is. Written
        // only when the note is next saved.
        learning_skills_core::format::markdown::tidy(&mut blocks);
        if let Some(d) = lib.get_mut(id) {
            d.blocks = blocks;
            d.created_at = c.created_at;
            d.modified_at = c.modified_at;
        }
        // The row as stored, so a save writes only rows that differ from it.
        lib.set_saved_card(
            id,
            CardState { parent: c.parent.map(|p| DocId(p as u64)), position: c.position as usize, slug: c.slug.clone(), title: c.title.clone() },
        );
    }
    // Just read: nothing differs from storage.
    lib.mark_all_clean();
    // New notes never take an id still used by blocks or links of a note
    // that's gone.
    let max_used: i64 = conn.query_row(
        "SELECT max(coalesce((SELECT max(doc_id) FROM blocks), 0), coalesce((SELECT max(from_id) FROM links), 0))",
        [],
        |r| r.get(0),
    )?;
    if max_used > 0 {
        lib.reserve_ids_through(max_used as u64);
    }
    Ok(lib)
}

/// Read one doc's blocks and stitch their children back together. SQL
/// stores them flat (one row per block, `parent_block` pointer to the
/// enclosing nest); we rebuild the `Vec<Block>` tree the editor expects.
pub fn read_doc_blocks(conn: &Connection, doc_raw_id: i64) -> rusqlite::Result<Vec<Block>> {
    Ok(blocks_from_rows(stored_rows(conn, doc_raw_id)?))
}

/// Blocks from their stored rows (in any order): each list by
/// `position`, children under their parents.
pub fn blocks_from_rows(rows: Vec<BlockRow>) -> Vec<Block> {
    use std::collections::HashMap;
    let mut children_of: HashMap<i64, Vec<(i64, i64, Block)>> = HashMap::new();
    let mut tops: Vec<(i64, i64, Block)> = Vec::new();
    for (id, parent, position, kind, text, runs_json, attrs_json, depth) in rows {
        let b = block_row::row_to_block(block_row::RawBlockRow { id, kind, text, runs_json, attrs_json, depth });
        match parent {
            Some(p) => children_of.entry(p).or_default().push((position, id, b)),
            None => tops.push((position, id, b)),
        }
    }
    for list in children_of.values_mut() {
        list.sort_by_key(|&(p, id, _)| (p, id));
    }
    tops.sort_by_key(|&(p, id, _)| (p, id));
    fn attach(b: &mut Block, children_of: &mut HashMap<i64, Vec<(i64, i64, Block)>>) {
        if let Some(kids) = children_of.remove(&(b.id.0 as i64)) {
            for (_, _, mut k) in kids {
                attach(&mut k, children_of);
                b.children.push(k);
            }
        }
    }
    tops.into_iter()
        .map(|(_, _, mut b)| {
            attach(&mut b, &mut children_of);
            b
        })
        .collect()
}

/// One stored block row, as a body travels: (id, parent_block, position,
/// kind, text, runs_json, attrs_json, depth).
pub type BlockRow = (i64, Option<i64>, i64, String, String, String, String, i64);

/// The rows `doc`'s blocks are stored as, sorted like `stored_rows`.
fn doc_rows(doc: &Document) -> Vec<BlockRow> {
    rows_of(&doc.blocks)
}

/// The rows `blocks` are stored as, sorted like `stored_rows`.
pub fn rows_of(blocks: &[Block]) -> Vec<BlockRow> {
    fn walk(out: &mut Vec<BlockRow>, parent: Option<i64>, blocks: &[Block]) {
        for (pos, b) in blocks.iter().enumerate() {
            out.push((
                b.id.0 as i64,
                parent,
                pos as i64,
                block_row::kind_tag(&b.kind).to_string(),
                b.text.text.clone(),
                block_row::runs_to_json(&b.text.runs),
                block_row::block_attrs_json(b),
                b.depth as i64,
            ));
            walk(out, Some(b.id.0 as i64), &b.children);
        }
    }
    let mut out = Vec::new();
    walk(&mut out, None, blocks);
    out.sort_by_key(|r| (r.1, r.2, r.0));
    out
}

/// The block rows stored for note `id`.
pub(crate) fn stored_rows(conn: &Connection, id: i64) -> rusqlite::Result<Vec<BlockRow>> {
    conn.prepare_cached(
        "SELECT id, parent_block, position, kind, text, runs_json, attrs_json, depth
         FROM blocks WHERE doc_id = ? ORDER BY parent_block, position, id",
    )?
    .query_map(params![id], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
    })?
    .collect()
}

/// Write one note's row and blocks in place, by its own id. Its blocks
/// are rewritten, and `modified_at` set to `now_ts`, only when its title
/// or blocks differ from what's stored; `created_at` of an existing row
/// is never changed. Caller owns the transaction.
fn write_note(
    conn: &Connection,
    lib: &Library,
    id: DocId,
    parent: Option<DocId>,
    pos: i64,
    key: Option<&str>,
    now_ts: i64,
) -> rusqlite::Result<()> {
    let Some(doc) = lib.get(id) else { return Ok(()) };
    let raw = id.0 as i64;
    let slug = lib.slug(id).unwrap_or("").to_string();
    let stored_title: Option<String> = conn
        .query_row("SELECT title FROM cards WHERE id = ?", params![raw], |r| r.get(0))
        .ok();
    let rows = doc_rows(doc);
    let blocks_changed = stored_rows(conn, raw)? != rows;
    let changed = stored_title.as_deref() != Some(doc.title.text.as_str()) || blocks_changed;
    let created = if doc.created_at != 0 { doc.created_at } else { now_ts };
    // A new row gets its uid here; an existing row keeps its uid, and its
    // order key unless it has a new one.
    conn.execute(
        "INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at, uid, order_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?9, coalesce(?10, ''))
         ON CONFLICT(id) DO UPDATE SET
           parent = excluded.parent,
           position = excluded.position,
           slug = excluded.slug,
           title = excluded.title,
           order_key = coalesce(?10, cards.order_key),
           modified_at = CASE WHEN ?8 THEN excluded.modified_at ELSE cards.modified_at END",
        params![raw, parent.map(|p| p.0 as i64), pos, slug, doc.title.text, created, now_ts, changed, crate::log::new_uid(), key],
    )?;
    if blocks_changed {
        write_doc_blocks(conn, id, doc)?;
        write_doc_links(conn, id, &slug, &doc.blocks)?;
    }
    Ok(())
}

/// Live migration: `links` gets `to_anchor` (a block link's anchor, ''
/// for a link to the note), part of its key. Old rows keep their links,
/// with ''.
pub fn links_to_anchor(conn: &Connection) -> rusqlite::Result<()> {
    let has: bool = conn
        .query_row("SELECT 1 FROM pragma_table_info('links') WHERE name = 'to_anchor'", [], |_| Ok(true))
        .unwrap_or(false);
    if has {
        return Ok(());
    }
    conn.execute_batch(
        "BEGIN;
         CREATE TABLE links_new (
           from_id   INTEGER NOT NULL,
           to_slug   TEXT NOT NULL,
           to_anchor TEXT NOT NULL DEFAULT '',
           PRIMARY KEY (from_id, to_slug, to_anchor)
         );
         INSERT OR IGNORE INTO links_new(from_id, to_slug) SELECT from_id, to_slug FROM links;
         DROP TABLE links;
         ALTER TABLE links_new RENAME TO links;
         CREATE INDEX IF NOT EXISTS idx_links_to ON links(to_slug);
         COMMIT;",
    )
}

/// The `links` rows of note `id`, as its blocks have them now (link marks
/// and `[[…]]` still in the text). Caller owns the transaction.
pub fn write_doc_links(conn: &Connection, id: DocId, own_slug: &str, blocks: &[Block]) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM links WHERE from_id = ?", params![id.0 as i64])?;
    let mut stmt = conn.prepare_cached("INSERT OR IGNORE INTO links(from_id, to_slug, to_anchor) VALUES (?, ?, ?)")?;
    for (slug, anchor) in learning_skills_core::links::doc_links(blocks, own_slug) {
        stmt.execute(params![id.0 as i64, slug, anchor])?;
    }
    Ok(())
}

/// Delete one note that was removed: its row, its blocks and its links,
/// all by its own id.
fn delete_note(conn: &Connection, id: DocId) -> rusqlite::Result<()> {
    let raw = id.0 as i64;
    conn.execute("DELETE FROM blocks WHERE doc_id = ?", params![raw])?;
    conn.execute("DELETE FROM links WHERE from_id = ?", params![raw])?;
    conn.execute("DELETE FROM cards WHERE id = ?", params![raw])?;
    Ok(())
}

/// What a save wrote: the rows as they now are, and the notes whose
/// title and blocks are now stored. `Library::saved_changes` takes it.
#[derive(Default)]
pub struct Written {
    cards: Vec<(DocId, CardState)>,
    notes: Vec<DocId>,
}

/// The structural save: only what differs from the last save. A note
/// marked dirty is written whole (its row, and its blocks if they
/// changed); a clean note whose place, slug or title differs from its
/// saved row gets just that row updated; every other note isn't read or
/// written. Then the notes `lib` removed are deleted. Never renumbers,
/// never empties `cards`.
fn write_tree(conn: &Connection, lib: &Library, now_ts: i64) -> rusqlite::Result<Written> {
    let mut out = Written::default();
    let mut keys = order_keys(conn, lib)?;
    for (id, state) in lib.card_states() {
        let key = keys.remove(&id);
        // A note with no saved row on record (one an import put in) is
        // written whole too: nothing says its stored blocks are its own.
        if lib.is_dirty(id) || lib.saved_card(id).is_none() {
            write_note(conn, lib, id, state.parent, state.position as i64, key.as_deref(), now_ts)?;
            out.notes.push(id);
        } else if lib.saved_card(id) != Some(&state) || key.is_some() {
            write_card(conn, lib, id, &state, key.as_deref(), now_ts)?;
        } else {
            continue;
        }
        out.cards.push((id, state));
    }
    for &id in lib.removed() {
        if !lib.contains(id) {
            delete_note(conn, id)?;
        }
    }
    let removed: Vec<DocId> = lib.removed().iter().copied().filter(|&id| !lib.contains(id)).collect();
    let touched: Vec<DocId> = out.cards.iter().map(|c| c.0).collect();
    crate::log::record(conn, &touched, &removed)?;
    Ok(out)
}

/// New order keys for the notes that need one: those added or moved to
/// another parent, and any whose stored key no longer sorts where the
/// library has it (a reorder among siblings). Only sibling lists the save
/// touches are looked at. As few notes as possible get a new key: the
/// longest run of stored keys already in order is kept, and the others
/// get keys between their neighbours.
fn order_keys(conn: &Connection, lib: &Library) -> rusqlite::Result<HashMap<DocId, String>> {
    let mut parents: Vec<Option<DocId>> = Vec::new();
    let mut moved_in: std::collections::HashSet<DocId> = std::collections::HashSet::new();
    for (id, state) in lib.card_states() {
        let saved = lib.saved_card(id);
        let placed = saved.is_some_and(|s| s.parent == state.parent && s.position == state.position);
        if placed {
            continue;
        }
        if saved.is_none_or(|s| s.parent != state.parent) {
            moved_in.insert(id);
        }
        if !parents.contains(&state.parent) {
            parents.push(state.parent);
        }
    }
    let mut out = HashMap::new();
    let mut stmt = conn.prepare_cached("SELECT order_key FROM cards WHERE id = ?")?;
    for parent in parents {
        let kids = match parent {
            Some(p) => lib.children(p),
            None => lib.roots(),
        };
        let mut stored: Vec<Option<String>> = Vec::with_capacity(kids.len());
        for (i, &k) in kids.iter().enumerate() {
            let key: Option<String> = if moved_in.contains(&k) {
                None
            } else {
                stmt.query_row(params![k.0 as i64], |r| r.get(0)).ok()
            };
            // '' (a row written without a key) only holds first place.
            stored.push(key.filter(|s| crate::frac::is_valid(s) || (s.is_empty() && i == 0)));
        }
        for (k, key) in kids.iter().zip(rekey(&stored)) {
            if let Some(key) = key {
                out.insert(*k, key);
            }
        }
    }
    Ok(out)
}

/// For siblings in order with their stored keys (`None`: has none): the
/// new key of each that needs one. Keeps the longest strictly increasing
/// run of stored keys, ending at its earliest end on a tie, each kept key
/// reached from the earliest one before it that can (the keys a save
/// writes, and so sends, never depend on how this is computed).
/// O(k log k): a top-level list of thousands was O(k²) on every save.
pub fn rekey(stored: &[Option<String>]) -> Vec<Option<String>> {
    let n = stored.len();
    // `piles[l]`: the indices whose longest run ending there has length
    // l + 1, in index order; their keys never rise along a pile, and the
    // piles' last keys rise strictly (patience sorting).
    let mut piles: Vec<Vec<usize>> = Vec::new();
    let mut prev = vec![usize::MAX; n];
    let key = |i: usize| stored[i].as_deref().expect("only keyed indices are on piles");
    for (i, k) in stored.iter().enumerate() {
        let Some(k) = k.as_deref() else { continue };
        // The first pile whose last key isn't below `k`.
        let l = piles.partition_point(|p| key(*p.last().expect("piles aren't empty")) < k);
        if l > 0 {
            // The earliest index on the pile before with a key below `k`:
            // past those not below it (the keys fall along the pile).
            let p = &piles[l - 1];
            prev[i] = p[p.partition_point(|&j| key(j) >= k)];
        }
        match piles.get_mut(l) {
            Some(p) => p.push(i),
            None => piles.push(vec![i]),
        }
    }
    let mut keep = vec![false; n];
    if let Some(mut i) = piles.last().map(|p| p[0]) {
        loop {
            keep[i] = true;
            if prev[i] == usize::MAX {
                break;
            }
            i = prev[i];
        }
    }
    // The next kept index after each, from the end.
    let mut next = vec![usize::MAX; n + 1];
    for i in (0..n).rev() {
        next[i] = if keep[i] { i } else { next[i + 1] };
    }
    let mut out = vec![None; n];
    let mut lo: Option<String> = None;
    for i in 0..n {
        if keep[i] {
            lo = stored[i].clone();
            continue;
        }
        let hi = stored.get(next[i + 1]).and_then(|k| k.as_deref());
        let key = crate::frac::between(lo.as_deref(), hi);
        lo = Some(key.clone());
        out[i] = Some(key);
    }
    out
}

/// A clean note's row only: its place, slug and title (its blocks are
/// stored and unchanged; `modified_at` stays). A row that's gone gets a
/// whole write.
fn write_card(conn: &Connection, lib: &Library, id: DocId, st: &CardState, key: Option<&str>, now_ts: i64) -> rusqlite::Result<()> {
    let n = conn.execute(
        "UPDATE cards SET parent = ?, position = ?, slug = ?, title = ?, order_key = coalesce(?, order_key) WHERE id = ?",
        params![st.parent.map(|p| p.0 as i64), st.position as i64, st.slug, st.title, key, id.0 as i64],
    )?;
    if n == 0 {
        write_note(conn, lib, id, st.parent, st.position as i64, key, now_ts)?;
    }
    Ok(())
}

/// Record a save's rows and notes as stored.
fn mark_written(lib: &mut Library, w: Written) {
    for (id, st) in w.cards {
        lib.set_saved_card(id, st);
    }
    for id in w.notes {
        lib.mark_clean(id);
    }
    lib.clear_removed();
}

pub fn write_library(conn: &Connection, lib: &Library) -> rusqlite::Result<()> {
    write_library_at(conn, lib, now())
}

fn write_library_at(conn: &Connection, lib: &Library, now_ts: i64) -> rusqlite::Result<()> {
    write_changes_at(conn, lib, now_ts).map(|_| ())
}

fn write_changes_at(conn: &Connection, lib: &Library, now_ts: i64) -> rusqlite::Result<Written> {
    let mut w = None;
    in_tx(conn, || {
        w = Some(write_tree(conn, lib, now_ts)?);
        Ok(())
    })?;
    Ok(w.unwrap_or_default())
}

/// The structural save for a library that lives on (the app's): writes
/// what changed, then remembers it as saved, so the next save writes
/// only what changes after this.
pub fn save_changes_in(conn: &Connection, lib: &mut Library, now_ts: i64) -> rusqlite::Result<()> {
    let w = write_changes_at(conn, lib, now_ts)?;
    mark_written(lib, w);
    Ok(())
}

/// `save_changes_in`, with `after` in the same transaction (the notes
/// just written have their uids): if it fails, nothing is saved, and the
/// library still holds what's unsaved.
pub fn save_changes_then_in(conn: &Connection, lib: &mut Library, now_ts: i64, after: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> rusqlite::Result<()> {
    let mut w = None;
    in_tx(conn, || {
        w = Some(write_changes_at(conn, lib, now_ts)?);
        after(conn)
    })?;
    mark_written(lib, w.unwrap_or_default());
    Ok(())
}

/// Replace the block rows for one doc in the `blocks` table. Caller owns
/// the enclosing transaction.
pub fn write_doc_blocks(conn: &Connection, doc_id: DocId, doc: &Document) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM blocks WHERE doc_id = ?",
        params![doc_id.0 as i64],
    )?;
    let mut stmt = conn.prepare_cached(
        "INSERT INTO blocks(id, doc_id, parent_block, position, kind, text, runs_json, attrs_json, depth)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    for (pos, b) in doc.blocks.iter().enumerate() {
        insert_block_row(&mut stmt, doc_id, None, pos as i64, b)?;
    }
    // A picture the note names that this device doesn't know: a row.
    crate::assets::note_refs(conn, &doc.blocks)
}

fn insert_block_row(
    stmt: &mut rusqlite::CachedStatement<'_>,
    doc_id: DocId,
    parent_block: Option<u64>,
    pos: i64,
    b: &Block,
) -> rusqlite::Result<()> {
    let kind_tag = block_row::kind_tag(&b.kind);
    let attrs = block_row::block_attrs_json(b);
    let runs = block_row::runs_to_json(&b.text.runs);
    stmt.execute(params![
        b.id.0 as i64,
        doc_id.0 as i64,
        parent_block.map(|p| p as i64),
        pos,
        kind_tag,
        b.text.text,
        runs,
        attrs,
        b.depth as i64,
    ])?;
    for (i, child) in b.children.iter().enumerate() {
        insert_block_row(stmt, doc_id, Some(b.id.0), i as i64, child)?;
    }
    Ok(())
}

pub fn save_note_in(conn: &Connection, lib: &mut Library, id: DocId, now_ts: i64) -> rusqlite::Result<()> {
    if !lib.is_dirty(id) {
        return Ok(());
    }
    let Some(doc) = lib.get(id) else { return Ok(()) };
    if save_doc_tx(conn, id, doc, now_ts)? {
        lib.mark_clean(id);
    }
    Ok(())
}

/// One note's title and blocks, in place by its own id; nothing is
/// written (and `modified_at` stays) if neither changed. `false`: the note
/// has no row yet (the structural save adds it).
fn save_doc_tx(
    conn: &Connection,
    id: DocId,
    doc: &Document,
    now_ts: i64,
) -> rusqlite::Result<bool> {
    let raw = id.0 as i64;
    let Some((stored_title, slug)) = conn
        .query_row("SELECT title, slug FROM cards WHERE id = ?", params![raw], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .ok()
    else {
        return Ok(false);
    };
    let blocks_changed = stored_rows(conn, raw)? != doc_rows(doc);
    if stored_title == doc.title.text && !blocks_changed {
        return Ok(true);
    }
    in_tx(conn, || {
        conn.execute(
            "UPDATE cards SET title = ?, modified_at = ? WHERE id = ?",
            params![doc.title.text, now_ts, raw],
        )?;
        if blocks_changed {
            write_doc_blocks(conn, id, doc)?;
            write_doc_links(conn, id, &slug, &doc.blocks)?;
        }
        crate::log::record(conn, &[id], &[])
    })?;
    Ok(true)
}

pub fn stored_ids_in(conn: &Connection) -> rusqlite::Result<(HashMap<String, i64>, i64)> {
    let map = conn
        .prepare("SELECT slug, id FROM cards WHERE slug != ''")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<HashMap<String, i64>>>()?;
    let max: i64 = conn.query_row(
        "SELECT max(coalesce((SELECT max(id) FROM cards), 0), coalesce((SELECT max(doc_id) FROM blocks), 0),
                    coalesce((SELECT max(from_id) FROM links), 0))",
        [],
        |r| r.get(0),
    )?;
    Ok((map, max))
}

pub fn save_library_with_links_in(conn: &Connection, lib: &Library, links: &[(DocId, String)]) -> rusqlite::Result<()> {
    in_tx(conn, || {
        write_tree(conn, lib, now())?;
        // The import's links replace those of the notes it wrote.
        let mut del = conn.prepare("DELETE FROM links WHERE from_id = ?")?;
        let mut stack: Vec<DocId> = lib.roots().to_vec();
        while let Some(id) = stack.pop() {
            del.execute(params![id.0 as i64])?;
            stack.extend_from_slice(lib.children(id));
        }
        let mut stmt = conn.prepare("INSERT OR IGNORE INTO links(from_id, to_slug) VALUES (?, ?)")?;
        for (from_id, to_slug) in links {
            stmt.execute(params![from_id.0 as i64, to_slug])?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod id_tests {
    use super::*;
    use crate::{now, open_at, orphan_blocks};
    use std::fs;
    use std::path::PathBuf;

    /// The app's `copy_if_edited`: the open note's editor text into the
    /// library, when it changed since last copied.
    fn copy_if_edited(lib: &mut Library, id: DocId, core: &learning_skills_core::Core, synced: &mut u64, now_ts: i64) {
        if core.revision() == *synced {
            return;
        }
        *synced = core.revision();
        lib.set_doc(id, core.doc.clone());
        if let Some(d) = lib.get_mut(id) {
            if d.created_at == 0 {
                d.created_at = now_ts;
            }
            d.modified_at = now_ts;
        }
    }
    use learning_skills_core::format::markdown::from_markdown;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lsa-ids-{name}-{}-{}", std::process::id(), now()));
        let _ = fs::create_dir_all(&dir);
        dir.join("library.db")
    }

    /// Six notes stored in an order unlike the tree's: children with ids
    /// below their parents', roots with the largest ids, rows inserted
    /// shuffled. Each note's text names it. Tree: 40 > (7 > 3, 12), 25 > 9.
    fn fixture(name: &str) -> (PathBuf, Connection) {
        let path = temp_path(name);
        let c = open_at(&path).unwrap();
        let cards: [(i64, Option<i64>, i64, &str); 6] =
            [(12, Some(7), 1, "twelve"), (3, Some(7), 0, "three"), (25, None, 1, "twentyfive"), (9, Some(25), 0, "nine"), (40, None, 0, "forty"), (7, Some(40), 0, "seven")];
        for (id, parent, pos, name) in cards {
            c.execute(
                "INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![id, parent, pos, name, format!("Note {name}"), 1000 + id, 2000 + id],
            )
            .unwrap();
            let doc = Document { blocks: from_markdown(&format!("text of {name}\n\n- more {name}")), ..Default::default() };
            write_doc_blocks(&c, DocId(id as u64), &doc).unwrap();
            c.execute("INSERT INTO links(from_id, to_slug) VALUES (?, ?)", params![id, format!("to-{name}")]).unwrap();
        }
        (path, c)
    }

    fn text_of(lib: &Library, id: u64) -> String {
        lib.get(DocId(id)).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join(" | ")
    }

    fn assert_own_text(lib: &Library) {
        for (id, name) in [(3, "three"), (7, "seven"), (9, "nine"), (12, "twelve"), (25, "twentyfive"), (40, "forty")] {
            assert_eq!(lib.slug(DocId(id)), Some(name));
            assert_eq!(text_of(lib, id), format!("text of {name} | more {name}"), "note {id}");
        }
    }

    fn dates(c: &Connection) -> Vec<(i64, i64, i64)> {
        c.prepare("SELECT id, created_at, modified_at FROM cards ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn notes_load_under_their_card_ids_in_tree_order() {
        let (_p, c) = fixture("load");
        let lib = read_library(&c).unwrap();
        assert_eq!(lib.roots(), &[DocId(40), DocId(25)]);
        assert_eq!(lib.children(DocId(40)), &[DocId(7)]);
        assert_eq!(lib.children(DocId(7)), &[DocId(3), DocId(12)]);
        assert_eq!(lib.children(DocId(25)), &[DocId(9)]);
        assert_own_text(&lib);
    }

    /// Every row of `cards` and `blocks`, to see what a save changed.
    type CardRow = (i64, Option<i64>, i64, String, String, i64, i64);

    fn snapshot(c: &Connection) -> (Vec<CardRow>, Vec<(i64, i64, String)>) {
        let cards = c
            .prepare("SELECT id, parent, position, slug, title, created_at, modified_at FROM cards ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let blocks = c
            .prepare("SELECT id, doc_id, text FROM blocks ORDER BY doc_id, id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        (cards, blocks)
    }

    /// The app's open/leave steps without a window: `Workspace::open_inner`
    /// saves the note it leaves (`flush_current`: `copy_if_edited`, then
    /// `save_note`) and shows the next one in a fresh core.
    struct Session {
        lib: Library,
        open: Option<(DocId, learning_skills_core::Core, u64)>,
    }

    impl Session {
        fn flush(&mut self, c: &Connection, now_ts: i64) {
            if let Some((id, core, synced)) = self.open.as_mut() {
                copy_if_edited(&mut self.lib, *id, core, synced, now_ts);
                save_note_in(c, &mut self.lib, *id, now_ts).unwrap();
            }
        }

        fn open(&mut self, c: &Connection, id: u64, now_ts: i64) {
            self.flush(c, now_ts);
            let core = learning_skills_core::Core::new(self.lib.get(DocId(id)).unwrap().clone());
            let rev = core.revision();
            self.open = Some((DocId(id), core, rev));
        }

        fn core(&mut self) -> &mut learning_skills_core::Core {
            &mut self.open.as_mut().unwrap().1
        }
    }

    /// Notes load tidied for Markdown (a heading's trailing space, a bold
    /// run's), and loading writes nothing: the stored rows change only
    /// when the note is next saved.
    #[test]
    fn notes_load_tidied_without_writing() {
        let (_p, c) = fixture("tidy");
        let mut heading = learning_skills_core::Block::new(learning_skills_core::BlockId(500), learning_skills_core::BlockKind::Heading { level: 2 });
        heading.text = learning_skills_core::RichText::plain("Nine Oars at Dawn ");
        let mut para = learning_skills_core::Block::new(learning_skills_core::BlockId(501), learning_skills_core::BlockKind::Text);
        para.text.push("Ferry number: ", learning_skills_core::Marks { bold: true, ..Default::default() });
        para.text.push("%d", learning_skills_core::Marks { code: true, ..Default::default() });
        write_doc_blocks(&c, DocId(9), &Document { blocks: vec![heading, para], ..Default::default() }).unwrap();
        let before = snapshot(&c);
        let changes = c.total_changes();
        let lib = read_library(&c).unwrap();
        let blocks = &lib.get(DocId(9)).unwrap().blocks;
        assert_eq!(blocks[0].text.text, "Nine Oars at Dawn");
        let runs: Vec<(String, bool)> = blocks[1].text.spans().map(|(r, m)| (blocks[1].text.text[r].to_string(), m.bold)).collect();
        assert_eq!(runs, vec![("Ferry number:".into(), true), (" ".into(), false), ("%d".into(), false)]);
        assert!(!lib.is_dirty(DocId(9)));
        assert_eq!(c.total_changes(), changes, "loading wrote rows");
        assert_eq!(snapshot(&c), before);
        // The raw rows are as stored.
        assert_eq!(read_doc_blocks(&c, 9).unwrap()[0].text.text, "Nine Oars at Dawn ");
    }

    #[test]
    fn opening_notes_writes_nothing() {
        let (_p, c) = fixture("open-only");
        let before = snapshot(&c);
        let changes = c.total_changes();
        let mut s = Session { lib: read_library(&c).unwrap(), open: None };
        s.open(&c, 12, 9000);
        s.open(&c, 9, 9001);
        s.open(&c, 12, 9002);
        s.flush(&c, 9003);
        assert_eq!(c.total_changes(), changes, "opening notes wrote rows");
        assert_eq!(snapshot(&c), before);
    }

    #[test]
    fn leaving_an_edited_note_saves_just_it() {
        let (_p, c) = fixture("leave-edited");
        let before = snapshot(&c);
        let mut s = Session { lib: read_library(&c).unwrap(), open: None };
        s.open(&c, 12, 9000);
        s.open(&c, 9, 9001);
        let core = s.core();
        let b = core.doc.blocks[0].id;
        let end = core.doc.blocks[0].text.text.len();
        core.sel = Some(learning_skills_core::Sel::caret(learning_skills_core::Pos { block: b, offset: end }));
        core.insert("!");
        s.open(&c, 12, 9500);
        let after = snapshot(&c);
        for (old, new) in before.0.iter().zip(&after.0) {
            if old.0 == 9 {
                assert_eq!(new.6, 9500, "the edited note's modified_at");
                assert_eq!(new.5, old.5, "its created_at");
            } else {
                assert_eq!(new, old, "note {} changed", old.0);
            }
        }
        let text = |snap: &(_, Vec<(i64, i64, String)>), doc: i64| {
            snap.1.iter().filter(|b| b.1 == doc).map(|b| b.2.clone()).collect::<Vec<_>>()
        };
        assert_eq!(text(&after, 9)[0], "text of nine!");
        for doc in [3, 7, 12, 25, 40] {
            assert_eq!(text(&after, doc), text(&before, doc));
        }
        // Back and forth again: the saved note is clean, nothing more.
        let changes = c.total_changes();
        s.open(&c, 9, 9600);
        s.open(&c, 12, 9700);
        assert_eq!(c.total_changes(), changes);
    }

    #[test]
    fn moving_a_note_writes_only_its_row() {
        let (_p, c) = fixture("move");
        let before = snapshot(&c);
        let mut lib = read_library(&c).unwrap();
        // 12 is the last child of 7: to the end of 25's children.
        assert!(lib.move_doc(DocId(12), Some(DocId(25)), 99));
        let changes = c.total_changes();
        save_changes_in(&c, &mut lib, 9000).unwrap();
        assert_eq!(c.total_changes() - changes, 1, "one row updated");
        let after = snapshot(&c);
        assert_eq!(after.1, before.1, "no blocks written");
        for (old, new) in before.0.iter().zip(&after.0) {
            if old.0 == 12 {
                assert_eq!((new.1, new.2), (Some(25), 1));
                assert_eq!((&new.3, &new.4, new.5, new.6), (&old.3, &old.4, old.5, old.6));
            } else {
                assert_eq!(new, old, "note {} changed", old.0);
            }
        }
        // Saved: the next structural save has nothing to write.
        let changes = c.total_changes();
        save_changes_in(&c, &mut lib, 9100).unwrap();
        assert_eq!(c.total_changes(), changes);
    }

    #[test]
    fn a_structural_save_writes_the_dirty_note_and_new_and_deleted_ones() {
        let (_p, c) = fixture("structural");
        let mut lib = read_library(&c).unwrap();
        lib.get_mut(DocId(3)).unwrap().blocks = from_markdown("three, edited");
        let new = lib.add_with_slug("Fresh", Some(DocId(25)), "fresh".to_string()).unwrap();
        lib.remove(DocId(9));
        save_changes_in(&c, &mut lib, 9000).unwrap();
        let again = read_library(&c).unwrap();
        assert_eq!(text_of(&again, 3), "three, edited");
        assert_eq!(again.slug(new), Some("fresh"));
        assert_eq!(again.parent(new), Some(DocId(25)));
        assert!(!again.contains(DocId(9)));
        assert_eq!(text_of(&again, 12), "text of twelve | more twelve");
        assert!(!lib.is_dirty(DocId(3)) && !lib.is_dirty(new));
    }

    #[test]
    fn an_edit_is_on_disk_when_the_app_quits_right_after() {
        let (path, c) = fixture("quit");
        let mut s = Session { lib: read_library(&c).unwrap(), open: None };
        s.open(&c, 40, 9000);
        let core = s.core();
        let b = core.doc.blocks[0].id;
        core.sel = Some(learning_skills_core::Sel::caret(learning_skills_core::Pos { block: b, offset: 0 }));
        core.insert("Last words: ");
        // What the editor's observer does on the notify after the edit;
        // then the app quits: nothing else runs.
        s.flush(&c, 9001);
        drop(s);
        drop(c);
        let lib = read_library(&open_at(&path).unwrap()).unwrap();
        assert_eq!(text_of(&lib, 40), "Last words: text of forty | more forty");
    }

    #[test]
    fn edit_save_reload_keeps_every_note_its_own_text() {
        let (_p, c) = fixture("edit");
        let mut lib = read_library(&c).unwrap();
        // Edit note 12 through the per-keystroke save, then a full save.
        let mut doc = lib.get(DocId(12)).unwrap().clone();
        doc.blocks = from_markdown("edited twelve");
        lib.set_doc(DocId(12), doc.clone());
        save_doc_tx(&c, DocId(12), &doc, 5000).unwrap();
        write_library_at(&c, &lib, 6000).unwrap();
        let again = read_library(&c).unwrap();
        assert_eq!(text_of(&again, 12), "edited twelve");
        for (id, name) in [(3, "three"), (7, "seven"), (9, "nine"), (25, "twentyfive"), (40, "forty")] {
            assert_eq!(text_of(&again, id), format!("text of {name} | more {name}"), "note {id}");
        }
        // And once more, through a reload in between.
        let mut doc = again.get(DocId(3)).unwrap().clone();
        doc.blocks = from_markdown("edited three");
        save_doc_tx(&c, DocId(3), &doc, 7000).unwrap();
        let third = read_library(&c).unwrap();
        assert_eq!(text_of(&third, 3), "edited three");
        assert_eq!(text_of(&third, 12), "edited twelve");
        assert_eq!(text_of(&third, 9), "text of nine | more nine");
    }

    #[test]
    fn saves_keep_ids_and_created_at_and_touch_only_the_edited_note() {
        let (_p, c) = fixture("dates");
        let before = dates(&c);
        let mut lib = read_library(&c).unwrap();
        for t in [3000, 3001, 3002] {
            write_library_at(&c, &lib, t).unwrap();
            lib = read_library(&c).unwrap();
        }
        assert_eq!(dates(&c), before, "unchanged notes: same ids, created_at and modified_at");
        let mut doc = lib.get(DocId(9)).unwrap().clone();
        doc.blocks = from_markdown("nine, edited");
        lib.set_doc(DocId(9), doc.clone());
        save_doc_tx(&c, DocId(9), &doc, 4000).unwrap();
        // A save with nothing new changes nothing.
        save_doc_tx(&c, DocId(9), &doc, 4500).unwrap();
        write_library_at(&c, &lib, 4600).unwrap();
        // A rename through the full save.
        lib.set_title(DocId(25), "Renamed");
        write_library_at(&c, &lib, 4700).unwrap();
        let after = dates(&c);
        for ((id, cr, m), (id2, cr2, m2)) in before.iter().zip(&after) {
            assert_eq!((id, cr), (id2, cr2));
            match id {
                9 => assert_eq!(*m2, 4000),
                25 => assert_eq!(*m2, 4700),
                _ => assert_eq!(m, m2, "note {id}"),
            }
        }
    }

    #[test]
    fn the_mcp_loader_and_the_app_agree_on_ids() {
        let (path, c) = fixture("agree");
        drop(c);
        // The app and the MCP server both read through `load_at`, each with
        // its own connection.
        let app = load_at(&path).unwrap();
        let mcp = load_at(&path).unwrap();
        let ids = |l: &Library| {
            let mut v: Vec<(u64, String)> = [3u64, 7, 9, 12, 25, 40]
                .iter()
                .filter(|&&i| l.contains(DocId(i)))
                .map(|&i| (i, l.slug(DocId(i)).unwrap().to_string()))
                .collect();
            v.sort();
            v
        };
        assert_eq!(ids(&app).len(), 6);
        assert_eq!(ids(&app), ids(&mcp));
        // A note the MCP server adds gets an id above every stored one, and
        // the app sees it under the same id.
        let mut m = mcp;
        let new = m.add_with_slug("From MCP", Some(DocId(25)), "u-1").unwrap();
        assert!(new.0 > 40);
        write_library(&open_at(&path).unwrap(), &m).unwrap();
        let app2 = load_at(&path).unwrap();
        assert_eq!(app2.id_for_slug("u-1"), Some(new));
        assert_own_text(&app2);
    }

    #[test]
    fn deleting_a_note_removes_only_its_own_blocks_and_links() {
        let (_p, c) = fixture("delete");
        let mut lib = read_library(&c).unwrap();
        lib.remove(DocId(12));
        write_library_at(&c, &lib, 5000).unwrap();
        let count = |sql: &str, id: i64| -> i64 { c.query_row(sql, params![id], |r| r.get(0)).unwrap() };
        for (id, n) in [(12, 0), (3, 2), (7, 2), (9, 2), (25, 2), (40, 2)] {
            assert_eq!(count("SELECT count(*) FROM blocks WHERE doc_id = ?", id), n, "blocks of {id}");
            assert_eq!(count("SELECT count(*) FROM links WHERE from_id = ?", id), n / 2, "links of {id}");
            assert_eq!(count("SELECT count(*) FROM cards WHERE id = ?", id), n / 2, "card {id}");
        }
        // Blocks of a note without a card are reported, and a save leaves
        // them alone.
        c.execute("INSERT INTO blocks(id, doc_id, parent_block, position, kind) VALUES (1, 77, NULL, 0, 'Text')", []).unwrap();
        write_library_at(&c, &read_library(&c).unwrap(), 5100).unwrap();
        assert_eq!(orphan_blocks(&c).unwrap(), (1, vec![77]));
        // …and a new note doesn't take that id.
        let mut lib = read_library(&c).unwrap();
        assert!(lib.add_with_slug("new", None, "u-2").unwrap().0 > 77);
    }

    #[test]
    fn links_get_to_anchor_and_are_refilled_on_save() {
        // An old database: links without to_anchor.
        let path = temp_path("links-old");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE links (from_id INTEGER NOT NULL, to_slug TEXT NOT NULL, PRIMARY KEY (from_id, to_slug));
                 INSERT INTO links VALUES (3, 'old-a'), (3, 'old-b');",
            )
            .unwrap();
        }
        let c = open_at(&path).unwrap();
        let rows = |c: &Connection, id: i64| -> Vec<(String, String)> {
            c.prepare("SELECT to_slug, to_anchor FROM links WHERE from_id = ? ORDER BY to_slug, to_anchor")
                .unwrap()
                .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(rows(&c, 3), [("old-a".to_string(), String::new()), ("old-b".to_string(), String::new())], "kept, with ''");
        drop(c);
        let c = open_at(&path).unwrap();
        assert_eq!(rows(&c, 3).len(), 2, "the migration runs once");
        // A note saved with links: its rows are what its blocks link to.
        c.execute("INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES (3, NULL, 0, 'three', 'Three', 1, 1)", []).unwrap();
        let mut lib = read_library(&c).unwrap();
        let blocks = from_markdown("to [[131a|A]] and [[131a#^ab12cd]] and [[#^self1]]\n\n`[[code]]` ![[pic.png]]");
        lib.get_mut(DocId(3)).unwrap().blocks = blocks;
        save_note_in(&c, &mut lib, DocId(3), 50).unwrap();
        assert_eq!(
            rows(&c, 3),
            [("131a".into(), "".into()), ("131a".into(), "ab12cd".into()), ("three".into(), "self1".into())]
        );
    }

    #[test]
    fn the_import_save_keeps_notes_it_does_not_name() {
        let (_p, c) = fixture("import");
        // An import naming only note 25 (by its stored id) with new links.
        let mut lib = Library::new();
        lib.insert_with_id(DocId(25), "Note twentyfive", None, "twentyfive").unwrap();
        lib.get_mut(DocId(25)).unwrap().blocks = from_markdown("text of twentyfive\n\n- more twentyfive");
        save_library_with_links_in(&c, &lib, &[(DocId(25), "x".into())]).unwrap();
        let all = read_library(&c).unwrap();
        assert_own_text(&all);
        let links: i64 = c.query_row("SELECT count(*) FROM links", [], |r| r.get(0)).unwrap();
        assert_eq!(links, 6, "25's link replaced, the others kept");
    }
}

#[cfg(test)]
#[path = "library_io_reuse_tests.rs"]
mod reuse_tests;

#[cfg(test)]
#[path = "library_io_rekey_tests.rs"]
mod rekey_tests;
