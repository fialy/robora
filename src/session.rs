//! Where you left off: the open note, your place in each of the last notes
//! opened, the back/forward history, the agent panel and its chat, the
//! last search and the window. All of it lives in `meta` as small values,
//! written only when one changes. The notes themselves are never written
//! for it.
//!
//! A place in a note is the caret (block id + offset) and the scroll
//! position as the first block on screen plus how far into it, not as
//! pixels, since heights change with the font and the window's width.
//!
//! This module only reads, writes and checks values; the Workspace
//! decides when (`app.rs`).

use learning_skills_core::{BlockId, DocId, Document, Library};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Notes whose place is remembered, most recent first.
pub const MAX_PLACES: usize = 50;
/// Back/forward history kept, oldest dropped first.
pub const MAX_HISTORY: usize = 50;

pub const NOTE: &str = "session.note";
pub const PLACES: &str = "session.places";
pub const HISTORY: &str = "session.history";
pub const AGENT_OPEN: &str = "agent.open";
pub const AGENT_CHAT: &str = "agent.chat";
pub const SEARCH: &str = "search.query";
pub const WINDOW: &str = "window.bounds";

/// Your place in a note.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Place {
    /// The caret: block and byte offset. Only kept when the note had the
    /// keys, and restored as a caret (never a selection).
    pub caret: Option<(BlockId, usize)>,
    /// The first block on screen and how far it's scrolled past the top,
    /// in points. None: the top (the title).
    pub scroll: Option<(BlockId, f32)>,
}

/// The main window: its frame in points, from the top left of the screen
/// it's on, which screen that is (its stable id), and whether it was full
/// screen (the frame is then the one it returns to).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub fullscreen: bool,
    pub display: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub note: Option<DocId>,
    /// Most recent first, at most `MAX_PLACES`.
    pub places: Vec<(DocId, Place)>,
    pub history: Vec<DocId>,
    pub cursor: usize,
    pub agent_open: bool,
    pub agent_chat: Option<i64>,
    pub search_query: String,
    pub window: Option<WindowPlace>,
}

impl Session {
    /// The place remembered for note `id`.
    pub fn place(&self, id: DocId) -> Option<Place> {
        self.places.iter().find(|(d, _)| *d == id).map(|(_, p)| *p)
    }

    /// Remember `place` for note `id`: it moves to the front; the oldest
    /// past `MAX_PLACES` is forgotten.
    pub fn remember(&mut self, id: DocId, place: Place) {
        self.places.retain(|(d, _)| *d != id);
        self.places.insert(0, (id, place));
        self.places.truncate(MAX_PLACES);
    }

    /// The history, at most `MAX_HISTORY` long (the oldest go), with the
    /// cursor still on the same note.
    pub fn set_history(&mut self, history: &[DocId], cursor: usize) {
        let drop = history.len().saturating_sub(MAX_HISTORY);
        self.history = history[drop..].to_vec();
        self.cursor = cursor.saturating_sub(drop).min(self.history.len().saturating_sub(1));
    }
}

fn read(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?", params![key], |r| r.get::<_, String>(0)).ok()
}

/// The session saved in `conn`'s meta, with notes no longer in `lib`
/// left out (the open note, places, history).
pub fn load_in(conn: &Connection, lib: &Library) -> Session {
    let mut s = Session::default();
    s.note = read(conn, NOTE).and_then(|v| v.parse::<u64>().ok()).map(DocId).filter(|&id| lib.contains(id));
    if let Some(Value::Array(rows)) = read(conn, PLACES).and_then(|v| serde_json::from_str(&v).ok()) {
        for r in rows {
            let n = |i: usize| r.get(i).and_then(Value::as_u64);
            let Some(id) = n(0).map(DocId).filter(|&id| lib.contains(id)) else { continue };
            let caret = n(1).zip(n(2)).map(|(b, o)| (BlockId(b), o as usize));
            let scroll = n(3).zip(r.get(4).and_then(Value::as_f64)).map(|(b, o)| (BlockId(b), o as f32));
            if s.places.len() < MAX_PLACES && s.place(id).is_none() {
                s.places.push((id, Place { caret, scroll }));
            }
        }
    }
    if let Some(v) = read(conn, HISTORY).and_then(|v| serde_json::from_str::<Value>(&v).ok()) {
        let ids: Vec<DocId> = v["ids"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(DocId).collect();
        let cursor = v["cursor"].as_u64().unwrap_or(0) as usize;
        let (history, cursor) = without_deleted(&ids, cursor, lib);
        s.set_history(&history, cursor);
    }
    s.agent_open = read(conn, AGENT_OPEN).as_deref() == Some("1");
    s.agent_chat = read(conn, AGENT_CHAT).and_then(|v| v.parse().ok());
    s.search_query = read(conn, SEARCH).unwrap_or_default();
    s.window = read(conn, WINDOW).as_deref().and_then(parse_window);
    s
}

/// A window place as stored (`WINDOW`).
pub fn parse_window(v: &str) -> Option<WindowPlace> {
    let v: Value = serde_json::from_str(v).ok()?;
    let f = |k: &str| v[k].as_f64().map(|x| x as f32);
    let (w, h) = (f("w")?, f("h")?);
    (w > 0. && h > 0.).then(|| WindowPlace {
        x: f("x").unwrap_or(0.),
        y: f("y").unwrap_or(0.),
        w,
        h,
        fullscreen: v["fullscreen"].as_bool().unwrap_or(false),
        display: v["display"].as_str().map(str::to_string),
    })
}

/// The history without the notes `lib` no longer has (and without the
/// repeats that leaves), and where the cursor is in it now: on the same
/// note if it's still there, else the nearest one before it.
pub fn without_deleted(ids: &[DocId], cursor: usize, lib: &Library) -> (Vec<DocId>, usize) {
    let mut out: Vec<DocId> = Vec::new();
    let mut at = 0;
    for (i, &id) in ids.iter().enumerate() {
        if lib.contains(id) && out.last() != Some(&id) {
            out.push(id);
        }
        if i == cursor {
            at = out.len().saturating_sub(1);
        }
    }
    (out, at.min(cursor))
}

/// Every value as it's stored in meta.
fn values(s: &Session) -> Vec<(&'static str, String)> {
    let places: Vec<Value> = s
        .places
        .iter()
        .map(|(id, p)| {
            json!([
                id.0,
                p.caret.map(|(b, _)| b.0),
                p.caret.map(|(_, o)| o),
                p.scroll.map(|(b, _)| b.0),
                p.scroll.map(|(_, o)| (o * 10.).round() / 10.)
            ])
        })
        .collect();
    let ids: Vec<u64> = s.history.iter().map(|d| d.0).collect();
    let mut v = vec![
        (NOTE, s.note.map(|d| d.0.to_string()).unwrap_or_default()),
        (PLACES, Value::Array(places).to_string()),
        (HISTORY, json!({ "ids": ids, "cursor": s.cursor }).to_string()),
        (AGENT_OPEN, if s.agent_open { "1" } else { "0" }.to_string()),
        (AGENT_CHAT, s.agent_chat.map(|c| c.to_string()).unwrap_or_default()),
        (SEARCH, s.search_query.clone()),
    ];
    if let Some(w) = &s.window {
        let r = |x: f32| x.round();
        let j = json!({ "x": r(w.x), "y": r(w.y), "w": r(w.w), "h": r(w.h), "fullscreen": w.fullscreen, "display": w.display });
        v.push((WINDOW, j.to_string()));
    }
    v
}

/// Writes the session's values that changed since the last write (or
/// since they were loaded). Only `meta` is touched.
#[derive(Default)]
pub struct Writer {
    written: HashMap<&'static str, String>,
}

impl Writer {
    /// A writer that knows `s` is what's stored already.
    pub fn knowing(s: &Session) -> Self {
        Writer { written: values(s).into_iter().collect() }
    }

    /// Writes what changed in `s`; returns how many values were written.
    pub fn save_in(&mut self, conn: &Connection, s: &Session) -> usize {
        let changed: Vec<(&'static str, String)> =
            values(s).into_iter().filter(|(k, v)| self.written.get(k) != Some(v)).collect();
        if changed.is_empty() {
            return 0;
        }
        // One commit for all of them: switching notes stays quick.
        let Ok(tx) = conn.unchecked_transaction() else { return 0 };
        for (k, v) in &changed {
            let ok = tx.execute(
                "INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            );
            if ok.is_err() {
                return 0;
            }
        }
        if tx.commit().is_err() {
            return 0;
        }
        let n = changed.len();
        self.written.extend(changed);
        n
    }
}

/// `place` as far as it still fits `doc`: a caret or scroll position whose
/// block is gone goes (the note then opens at its top), and a caret past
/// its block's end (or inside a char) moves back to where it can be.
pub fn fit_place(doc: &Document, place: Place) -> Place {
    let text = |b: BlockId| doc.blocks.iter().find(|x| x.id == b).map(|x| x.text.text.as_str());
    let caret = place.caret.and_then(|(b, o)| {
        let t = text(b)?;
        let mut o = o.min(t.len());
        while !t.is_char_boundary(o) {
            o -= 1;
        }
        Some((b, o))
    });
    let scroll = place.scroll.filter(|(b, _)| text(*b).is_some()).map(|(b, o)| (b, o.max(0.)));
    Place { caret, scroll }
}

/// The window's frame, moved if it would open where no screen is (one
/// was unplugged): centred on the main screen, no bigger than it. It
/// counts as on a screen while a strip of its title bar (100 × 30 points)
/// is on one, as macOS itself does. Screens are frames in the window's
/// coordinates (its own screen: `(0, 0, width, height)`); none when its
/// screen is gone.
pub fn fit_window(w: WindowPlace, screens: &[(f32, f32, f32, f32)], main: (f32, f32, f32, f32)) -> WindowPlace {
    let on = screens.iter().any(|&(sx, sy, sw, sh)| {
        let across = (w.x + w.w).min(sx + sw) - w.x.max(sx);
        let down = (w.y + 30.).min(sy + sh) - w.y.max(sy);
        across >= 100. && down >= 30.
    });
    if on {
        return w;
    }
    let (mx, my, mw, mh) = main;
    let (ww, wh) = (w.w.min(mw), w.h.min(mh));
    WindowPlace { x: mx + (mw - ww) / 2., y: my + (mh - wh) / 2., w: ww, h: wh, ..w }
}

#[cfg(test)]
mod tests {
    use super::*;
    use learning_skills_core::{Block, BlockKind, RichText};

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lsa-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("library.db")
    }

    /// A library of three notes (the first a root, the others under it),
    /// each with three paragraphs, saved in a temporary database.
    fn library(name: &str) -> (Connection, Library, [DocId; 3]) {
        let conn = crate::persistence::open_at(&tmp(name)).unwrap();
        let mut lib = Library::new();
        let a = lib.add_for_tests("First", None);
        let b = lib.add_for_tests("Second", Some(a));
        let c = lib.add_for_tests("Third", Some(b));
        for id in [a, b, c] {
            let d = lib.get_mut(id).unwrap();
            d.blocks = (1..=3)
                .map(|i| {
                    let mut bl = Block::new(BlockId(i), BlockKind::Text);
                    bl.text = RichText::plain(format!("paragraph {i}"));
                    bl
                })
                .collect();
        }
        crate::persistence::save_changes_in(&conn, &mut lib, 1).unwrap();
        let lib = crate::persistence::read_library(&conn).unwrap();
        (conn, lib, [a, b, c])
    }

    /// The note the app opens: the saved one, else the first in the tree.
    fn opened(s: &Session, lib: &Library) -> Option<DocId> {
        s.note.or_else(|| lib.roots().first().copied())
    }

    fn notes_tables(conn: &Connection) -> String {
        let q = |sql: &str| -> String {
            let mut st = conn.prepare(sql).unwrap();
            let rows: Vec<String> = st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect();
            rows.join("\n")
        };
        q("SELECT id || '|' || ifnull(parent,'') || '|' || position || '|' || title || '|' || modified_at FROM cards ORDER BY id")
            + &q("SELECT doc_id || '|' || id || '|' || position || '|' || text || '|' || runs_json FROM blocks ORDER BY doc_id, id")
    }

    #[test]
    fn the_saved_note_opens_at_startup() {
        let (conn, lib, [_, b, _]) = library("note");
        Writer::default().save_in(&conn, &Session { note: Some(b), ..Session::default() });
        let back = load_in(&conn, &lib);
        assert_eq!(back.note, Some(b));
        assert_eq!(opened(&back, &lib), Some(b));
    }

    #[test]
    fn a_deleted_note_falls_back_to_the_first_note() {
        let (conn, mut lib, [a, _, c]) = library("deleted");
        Writer::default().save_in(&conn, &Session { note: Some(c), ..Session::default() });
        lib.remove(c);
        let back = load_in(&conn, &lib);
        assert_eq!(back.note, None);
        assert_eq!(opened(&back, &lib), Some(a));
    }

    #[test]
    fn caret_and_scroll_come_back_per_note_also_after_switching() {
        let (conn, lib, [a, b, c]) = library("places");
        let mut s = Session::default();
        let mut w = Writer::default();
        // In A: caret in paragraph 2, scrolled into paragraph 2.
        let in_a = Place { caret: Some((BlockId(2), 4)), scroll: Some((BlockId(2), 12.5)) };
        s.remember(a, in_a);
        s.note = Some(b);
        w.save_in(&conn, &s);
        // Then B, then C, then back to A.
        let in_b = Place { caret: Some((BlockId(3), 9)), scroll: None };
        s.remember(b, in_b);
        s.remember(c, Place::default());
        s.note = Some(a);
        w.save_in(&conn, &s);
        let back = load_in(&conn, &lib);
        assert_eq!(back.note, Some(a));
        assert_eq!(back.place(a), Some(in_a));
        assert_eq!(back.place(b), Some(in_b));
        assert_eq!(back.places.first().map(|p| p.0), Some(c), "most recent first");
        // And as the editor gets it, for the note as it is.
        assert_eq!(fit_place(lib.get(a).unwrap(), back.place(a).unwrap()), in_a);
        // Only 50 are kept.
        for i in 0..60 {
            s.remember(DocId(1000 + i), Place::default());
        }
        assert_eq!(s.places.len(), MAX_PLACES);
        assert!(s.place(a).is_none());
    }

    #[test]
    fn a_deleted_block_falls_back_to_the_top() {
        let (_conn, mut lib, [a, ..]) = library("block");
        let place = Place { caret: Some((BlockId(3), 99)), scroll: Some((BlockId(3), 20.)) };
        // a caret past the end comes back to the end
        assert_eq!(fit_place(lib.get(a).unwrap(), place).caret, Some((BlockId(3), "paragraph 3".len())));
        lib.get_mut(a).unwrap().blocks.retain(|b| b.id != BlockId(3));
        assert_eq!(fit_place(lib.get(a).unwrap(), place), Place::default());
    }

    #[test]
    fn the_history_skips_deleted_ids() {
        let (conn, mut lib, [a, b, c]) = library("history");
        let mut s = Session::default();
        // A B C B A, the cursor on the second B
        s.set_history(&[a, b, c, b, a], 3);
        Writer::default().save_in(&conn, &s);
        lib.remove(c);
        let back = load_in(&conn, &lib);
        // C goes, and the B B it leaves becomes one B (the cursor's)
        assert_eq!(back.history, vec![a, b, a]);
        assert_eq!(back.cursor, 1);
        // at most 50, the cursor on the same note
        let long: Vec<DocId> = (0..80).map(|i| DocId(500 + i)).collect();
        s.set_history(&long, 70);
        assert_eq!(s.history.len(), MAX_HISTORY);
        assert_eq!(s.history[s.cursor], DocId(570));
    }

    #[test]
    fn a_window_off_every_screen_is_centred_on_the_main_one() {
        let main = (0., 0., 1512., 982.);
        let external = (1512., 0., 2560., 1440.);
        let w = WindowPlace { x: 2000., y: 200., w: 1400., h: 900., fullscreen: false, display: None };
        // on the external screen: kept
        assert_eq!(fit_window(w.clone(), &[main, external], main), w);
        // the external screen unplugged: centred on the main one
        let c = fit_window(w, &[main], main);
        assert_eq!((c.x, c.y, c.w, c.h), (56., 41., 1400., 900.));
        // bigger than the main screen: shrunk to it
        let big = WindowPlace { x: -5000., y: 0., w: 2400., h: 1300., fullscreen: true, display: None };
        let c = fit_window(big, &[main], main);
        assert_eq!((c.x, c.y, c.w, c.h, c.fullscreen), (0., 0., 1512., 982., true));
        // a sliver still on screen (title bar reachable) counts
        let edge = WindowPlace { x: 1400., y: 100., w: 800., h: 600., fullscreen: false, display: None };
        assert_eq!(fit_window(edge.clone(), &[main], main), edge);
        // its screen gone (none given): centred on the main one
        assert_eq!(fit_window(edge, &[], main).x, 356.);
        // stored and read back
        let back = parse_window(&values(&Session { window: Some(c.clone()), ..Session::default() })[6].1).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn restoring_writes_nothing_to_the_note_tables() {
        let (conn, lib, [a, b, _]) = library("readonly");
        let before = notes_tables(&conn);
        let changes = conn.total_changes();
        let mut s = Session { note: Some(b), agent_open: true, agent_chat: Some(3), search_query: "graph".into(), ..Session::default() };
        s.remember(b, Place { caret: Some((BlockId(1), 2)), scroll: Some((BlockId(2), 4.)) });
        s.set_history(&[a, b], 1);
        let mut w = Writer::default();
        assert_eq!(w.save_in(&conn, &s), 6);
        // Unchanged: nothing written again.
        assert_eq!(w.save_in(&conn, &s), 0);
        let back = load_in(&conn, &lib);
        let _ = fit_place(lib.get(b).unwrap(), back.place(b).unwrap());
        // A writer that knows what's stored writes nothing either.
        assert_eq!(Writer::knowing(&back).save_in(&conn, &back), 0);
        assert_eq!(back.search_query, "graph");
        assert_eq!(notes_tables(&conn), before);
        // Only the six meta values were written.
        assert_eq!(conn.total_changes() - changes, 6);
    }
}
