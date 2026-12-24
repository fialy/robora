//! "Locked from AI" in the app (`docs/design/ai-control.md` §3): the row
//! menu's items, the lock on a row and a tab, and the rules that keep a
//! note made in a locked place locked (a new child, a copy, a note a sync
//! brings in). The list itself is `ai_lock`'s, in `meta`, on this Mac.
//!
//! The rows ask on every frame, so the list is cached here, one entry per
//! library file (the app has one; tests side by side have one each).
//! Every change goes through `set_in`, which refreshes it.

use crate::app::Workspace;
use crate::design::menu::MenuItem;
use crate::design::{color, icon};
use gpui::{AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window, div};
use learning_skills_core::ai_access::with_descendants;
use learning_skills_core::{DocId, Library};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use crate::ai_lock::{List, Opened, Reading};
pub use crate::ai_lock::reading_in;
use learning_skills_store::ai_marks::AiLevel;

/// (library file, list) → its notes.
type Cache = HashMap<(String, List), HashSet<DocId>>;

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(conn: &Connection, list: List) -> (String, List) {
    (conn.path().unwrap_or_default().to_string(), list)
}

/// The notes in `list` in `conn`'s library. Lists that can't be read
/// show no badges; the AI's path refuses everything then
/// (`ai_lock::UNREADABLE`).
pub fn list_in(conn: &Connection, list: List) -> HashSet<DocId> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.entry(key(conn, list)).or_insert_with(|| crate::ai_lock::ids_in(conn, list).unwrap_or_default().into_iter().collect()).clone()
}

/// The notes locked in `conn`'s library.
pub fn locked_in(conn: &Connection) -> HashSet<DocId> {
    list_in(conn, List::Locked)
}

fn is_locked_in(conn: &Connection, id: DocId) -> bool {
    locked_in(conn).contains(&id)
}

fn is_hands_off_in(conn: &Connection, id: DocId) -> bool {
    list_in(conn, List::HandsOff).contains(&id)
}

/// Lock or unlock `ids`, and refresh the cache. True if that cut the
/// chats (`ai_lock::set_in`).
pub fn set_in(conn: &Connection, ids: &[DocId], on: bool) -> Result<bool, String> {
    set_list_in(conn, List::Locked, ids, on)
}

/// Lock notes the AI has never been able to read, and refresh the cache.
fn lock_new_in(conn: &Connection, ids: &[DocId]) -> Result<(), String> {
    let out = crate::ai_lock::lock_new_in(conn, ids);
    forget_cached(conn, List::Locked);
    out
}

/// `ai_lock::read_rule_cut_in` on the library at `db`, at launch before
/// any AI access is built; the badges are read again after it.
pub fn read_rule_at_start(db: &std::path::Path) {
    let Ok(conn) = crate::persistence::open_at(db) else { return };
    read_rule_at_start_in(&conn);
}

/// `read_rule_at_start` on `conn`. A check that fails is said, and the
/// chats from before are paused this launch (`ai_lock::chat_paused`).
pub fn read_rule_at_start_in(conn: &Connection) {
    if let Err(e) = crate::ai_lock::read_rule_cut_in(conn) {
        eprintln!("learning-skills-app: {e}");
        crate::ai_lock::read_rule_failed_in(conn);
    }
    forget_cached(conn, List::Locked);
    forget_cached(conn, List::HandsOff);
}

/// Tests only: the badges for `list` say `ids`, as badges that are
/// behind would.
#[cfg(test)]
pub fn stale_for_tests(conn: &Connection, list: List, ids: &[DocId]) {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(key(conn, list), ids.iter().copied().collect());
}

/// Every library's badges read again: a save changed what a note reads
/// without a lock written (a move, `ai_lock::settle_after_save`). Takes
/// no connection, as the save's may still be held.
pub fn forget_badges() {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn forget_cached(conn: &Connection, list: List) {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).remove(&key(conn, list));
}

/// Put `ids` in `list` or take them out, and refresh the cache.
pub fn set_list_in(conn: &Connection, list: List, ids: &[DocId], on: bool) -> Result<bool, String> {
    let out = crate::ai_lock::set_in(conn, list, ids, on);
    forget_cached(conn, list);
    out
}

/// The notes in `list` now, read from the database at the click: a
/// toggle never acts on the badges' cache, which can be behind (a move
/// changes what a note reads). Unreadable: an error, nothing written.
fn list_now(conn: &Connection, list: List) -> Result<HashSet<DocId>, String> {
    crate::ai_lock::ids_in(conn, list).map(|ids| ids.into_iter().collect())
}

/// "AI hands off" / "Let AI edit".
pub fn toggle_hands_off_in(conn: &Connection, id: DocId) -> Result<bool, String> {
    let on = !list_now(conn, List::HandsOff)?.contains(&id);
    set_list_in(conn, List::HandsOff, &[id], on)
}

/// The row menu's "Lock from AI on this Mac" / "Unlock for AI".
pub fn toggle_in(conn: &Connection, id: DocId) -> Result<bool, String> {
    let on = !list_now(conn, List::Locked)?.contains(&id);
    set_in(conn, &[id], on)
}

/// Whether `id` and every note under it are locked.
pub fn subtree_locked(conn: &Connection, lib: &Library, id: DocId) -> bool {
    let locked = locked_in(conn);
    with_descendants(lib, id).iter().all(|d| locked.contains(d))
}

/// "Lock this and everything under it", or unlock them all if they are.
/// The menu uses `toggle_subtree_said_in`, for its words; tests use this.
#[cfg(test)]
pub fn toggle_subtree_in(conn: &Connection, lib: &Library, id: DocId) -> Result<bool, String> {
    toggle_subtree_said_in(conn, lib, id).map(|(cut, _)| cut)
}

/// `toggle_subtree_in`, with what it says. An unlock skips each note a
/// newer version of Robora locked (`newer_mark_in`: covering that mark
/// would open a lock this build can't read), writes nothing for it, and
/// still unlocks the notes under it; the words count the ones skipped.
pub fn toggle_subtree_said_in(conn: &Connection, lib: &Library, id: DocId) -> Result<(bool, Option<String>), String> {
    let all = with_descendants(lib, id);
    let locked = list_now(conn, List::Locked)?;
    if !all.iter().all(|d| locked.contains(d)) {
        return set_in(conn, &all, true).map(|cut| (cut, None));
    }
    let (newer, rest): (Vec<DocId>, Vec<DocId>) = all.into_iter().partition(|&d| newer_lock_in(conn, d));
    let cut = if rest.is_empty() { false } else { set_in(conn, &rest, false)? };
    Ok((cut, newer_stays_words(newer.len())))
}

/// Note `id` carries a mark a newer version wrote. Unreadable: as if it
/// did, so it's never opened by mistake.
fn newer_lock_in(conn: &Connection, id: DocId) -> bool {
    let uid: rusqlite::Result<String> = conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0));
    uid.and_then(|u| learning_skills_store::ai_marks::newer_mark_in(conn, &u)).unwrap_or(true)
}

/// "1 note stays locked: …" / "n notes stay locked: …"; none: nothing.
pub fn newer_stays_words(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 note stays locked: a newer version of Robora locked it.".into()),
        n => Some(format!("{n} notes stay locked: a newer version of Robora locked them.")),
    }
}

/// A note just made under `parent` (and saved): locked if its parent is.
pub fn inherit_in(conn: &Connection, parent: Option<DocId>, id: DocId) {
    if parent.is_some_and(|p| is_locked_in(conn, p)) {
        let _ = lock_new_in(conn, &[id]);
    }
}

/// Whether a copy of `src` put under `parent` is locked: if `src` is, or
/// if it goes under a locked note. A copy is never more open than its
/// original.
#[cfg(test)]
fn copy_locked_in(conn: &Connection, src: DocId, parent: Option<DocId>) -> bool {
    is_locked_in(conn, src) || parent.is_some_and(|p| is_locked_in(conn, p))
}

/// `copy` of `src` (saved): locked if `copy_locked_in` says so.
#[cfg(test)]
pub fn duplicate_in(conn: &Connection, lib: &Library, src: DocId, copy: DocId) {
    if copy_locked_in(conn, src, lib.parent(copy)) {
        let _ = lock_new_in(conn, &[copy]);
    }
}

/// After a sync round: each note that's in `after` and not in `before`,
/// with a locked parent, is locked; parents first, so a new note under a
/// new locked one is locked too. A note only moved under one stays as it
/// was: a lock covers the note, not its place.
///
/// Once the locks are marks, nothing: a note that arrives with no marks
/// of its own reads as locked under a locked one (0a §3, the read rule),
/// and a mark made here would sync and undo an unlock made on the device
/// it came from (the reviewer's probe, 2026-12-22).
pub fn arrived_in(conn: &Connection, before: &Library, after: &Library) {
    if learning_skills_store::ai_marks::moved_in(conn).unwrap_or(true) {
        return;
    }
    let mut locked = locked_in(conn);
    let mut new_locks = Vec::new();
    let mut stack: Vec<DocId> = after.roots().iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if !before.contains(id) && after.parent(id).is_some_and(|p| locked.contains(&p)) {
            locked.insert(id);
            new_locks.push(id);
        }
        stack.extend(after.children(id).iter().rev().copied());
    }
    if !new_locks.is_empty() {
        let _ = lock_new_in(conn, &new_locks);
    }
}

/// The two items' labels: (this note, this note and everything under it).
pub fn labels(locked: bool, subtree_locked: bool) -> (&'static str, &'static str) {
    (
        if locked { "Unlock for AI" } else { "Lock from AI on This Mac" },
        if subtree_locked { "Unlock This and Everything Under It" } else { "Lock This and Everything Under It" },
    )
}

/// The app's library: `f` with its connection (nothing if it can't open).
fn with_app<T: Default>(f: impl FnOnce(&Connection) -> T) -> T {
    let mut out = T::default();
    crate::persistence::with_conn(|c| out = f(c));
    out
}

/// Settings › AI: where a lock holds, and where it doesn't yet.
pub const SETTINGS_NOTE: &str = "Notes locked from AI are locked on this Mac only. The Claude split in Neovim can still read them until locks sync.";

/// What the menu items and the badge need from the view they're in: the
/// app's `Workspace`, or a small host in a test (the Workspace opens the
/// real library).
pub trait LockHost: Sized + 'static {
    /// `f` with the library's connection; not called if it can't open.
    fn lock_conn(&self, f: &mut dyn FnMut(&Connection));
    fn lock_library<'a>(&'a self, cx: &'a App) -> &'a Library;
    /// A chat with the assistant is open (it may have seen a note).
    fn chat_open(&self, cx: &App) -> bool;
    /// `details`: what Copy Details copies, if the notice has it.
    fn lock_notice(&mut self, msg: String, details: Option<String>, cx: &mut Context<Self>);
    /// A lock cut the saved chats: what runs now stops, and the open chat
    /// is cut too.
    fn chats_cut(&mut self, cx: &mut Context<Self>);
}

impl LockHost for Workspace {
    fn lock_conn(&self, f: &mut dyn FnMut(&Connection)) {
        crate::persistence::with_conn(|c| f(c));
    }
    fn lock_library<'a>(&'a self, cx: &'a App) -> &'a Library {
        self.lib(cx)
    }
    fn chat_open(&self, cx: &App) -> bool {
        // The one chat, in `Shared` (windows.md §5).
        !self.chat.read(cx).agent_log.is_empty()
    }
    fn lock_notice(&mut self, msg: String, details: Option<String>, cx: &mut Context<Self>) {
        self.editor.update(cx, |ed, cx| match details {
            Some(d) => ed.show_notice_with_details(msg, d, cx),
            None => ed.show_notice(msg, cx),
        });
    }
    fn chats_cut(&mut self, cx: &mut Context<Self>) {
        // The running turn has the note's text, or may; Live as well.
        self.stop_ai(cx);
        self.chat.update(cx, |c, cx| {
            c.cut_here();
            cx.notify();
        });
    }
}

/// `f` with `h`'s connection; `None` if it can't open.
fn with_host<H: LockHost, T>(h: &H, f: impl FnOnce(&Connection) -> T) -> Option<T> {
    let mut f = Some(f);
    let mut out = None;
    h.lock_conn(&mut |c| out = f.take().map(|f| f(c)));
    out
}

/// A note's lock, as its row menu shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowLock {
    pub locked: bool,
    pub hands_off: bool,
    /// The lock item's and the Hands Off item's words, and whether each
    /// is offered (`item_words`).
    pub words: ((String, bool), (String, bool)),
    /// It and every note under it are locked.
    pub all: bool,
    pub has_children: bool,
}

pub fn row_lock<H: LockHost>(h: &H, id: DocId, cx: &App) -> RowLock {
    let lib = h.lock_library(cx);
    let has_children = !lib.children(id).is_empty();
    with_host(h, |c| RowLock {
        locked: is_locked_in(c, id),
        hands_off: is_hands_off_in(c, id),
        words: item_words(is_locked_in(c, id), is_hands_off_in(c, id), reading_in(c, id).ok(), lib),
        all: has_children && subtree_locked(c, lib, id),
        has_children,
    })
    .unwrap_or(RowLock { locked: false, hands_off: false, words: item_words(false, false, None, lib), all: false, has_children })
}

// ---- the hooks ----

/// The row menu's three items (always three, so the menu's height is
/// fixed): the lock; the lock of everything under it (off for a note with
/// nothing under it); hands off (off for a locked note: a lock is more).
/// `close` closes the menu.
pub fn row_menu_items<H: LockHost>(
    id: DocId,
    s: RowLock,
    close: impl Fn(&mut H, &mut Window, &mut Context<H>) + Clone + 'static,
    cx: &mut Context<H>,
) -> [MenuItem; 3] {
    let (_, under) = labels(s.locked, s.all);
    let close_all = close.clone();
    let close_hands = close.clone();
    let words = s.words;
    [
        lock_item("row-menu-ai-lock", id, s.locked, words.0, close, cx),
        MenuItem::new("row-menu-ai-lock-all", under).icon(if s.all { "lock-open" } else { "lock" }).disabled(!s.has_children).on_click(
            cx.listener(move |h: &mut H, _, window, cx| {
                close_all(h, window, cx);
                let r = with_host(h, |c| toggle_subtree_said_in(c, h.lock_library(cx), id));
                let said = r.as_ref().and_then(|r| r.as_ref().ok()).and_then(|(_, w)| w.clone());
                after_change(h, r.map(|r| r.map(|(cut, _)| cut)), cx);
                if let Some(w) = said {
                    h.lock_notice(w, None, cx);
                }
            }),
        ),
        hands_off_item("row-menu-ai-hands-off", id, s.hands_off, words.1, close_hands, cx),
    ]
}

/// The two items' words and whether each is offered, for a note that
/// reads `locked` / `hands_off` (`reading`: how, if known).
fn item_words(locked: bool, hands_off: bool, reading: Option<Reading>, lib: &Library) -> ((String, bool), (String, bool)) {
    match reading {
        Some(r) => (lock_words(&r, lib), hands_off_words(&r, lib)),
        None => ((labels(locked, false).0.to_string(), true), (hands_off_label(hands_off).to_string(), !locked)),
    }
}

/// "“Title”", as a held note's item names the note holding it.
fn holder_title(r: &Reading, lib: &Library) -> String {
    let t = r.by.and_then(|b| lib.get(b)).map(|d| learning_skills_core::links::shown_title(&d.title.text)).unwrap_or_else(|| "the note above".into());
    format!("\u{201C}{t}\u{201D}")
}

/// A note locked by a mark this build can't read (a newer version's).
pub const NEWER_LOCK: &str = "Locked from AI by a newer version of Robora";

/// The lock item: for a newer version's lock, `NEWER_LOCK`, greyed;
/// "Locked by “Parent”", greyed, for a note locked only
/// from above (unlocking it alone would change nothing); else lock or
/// unlock, offered.
pub fn lock_words(r: &Reading, lib: &Library) -> (String, bool) {
    if r.newer {
        return (NEWER_LOCK.to_string(), false);
    }
    if r.only_from_above(AiLevel::Locked) {
        return (format!("Locked by {}", holder_title(r, lib)), false);
    }
    (labels(r.level == AiLevel::Locked, false).0.to_string(), true)
}

/// The Hands Off item: never offered for a locked note; "Hands Off by
/// “Parent”", greyed, for one hands off only from above; else "AI Hands
/// Off" / "Let AI Edit".
pub fn hands_off_words(r: &Reading, lib: &Library) -> (String, bool) {
    match r.level {
        AiLevel::Locked => (hands_off_label(false).to_string(), false),
        AiLevel::HandsOff if r.own != Some(AiLevel::HandsOff) => (format!("Hands Off by {}", holder_title(r, lib)), false),
        l => (hands_off_label(l == AiLevel::HandsOff).to_string(), true),
    }
}

/// After its own lock or Hands Off was taken away: what still holds it,
/// if a note above does.
pub fn still_words(r: &Reading, lib: &Library) -> Option<String> {
    match r.level {
        AiLevel::Locked if r.only_from_above(AiLevel::Locked) => Some(format!("Still locked by {}.", holder_title(r, lib))),
        AiLevel::HandsOff if r.only_from_above(AiLevel::HandsOff) => Some(format!("Still hands off by {}.", holder_title(r, lib))),
        _ => None,
    }
}

/// After an item's change on note `id`: said, and if a note above still
/// holds it, that too.
fn after_item<H: LockHost>(h: &mut H, id: DocId, r: Option<Result<bool, String>>, cx: &mut Context<H>) {
    let ok = matches!(r, Some(Ok(_)));
    after_change(h, r, cx);
    if ok {
        let still = with_host(h, |c| reading_in(c, id).ok()).flatten().and_then(|r| still_words(&r, h.lock_library(cx)));
        if let Some(w) = still {
            h.lock_notice(w, None, cx);
        }
    }
}

/// "AI hands off" / "Let AI edit" for note `id`, with its words and
/// whether it's offered (`hands_off_words`).
fn hands_off_item<H: LockHost>(
    elem: &'static str,
    id: DocId,
    on: bool,
    (label, offered): (String, bool),
    close: impl Fn(&mut H, &mut Window, &mut Context<H>) + 'static,
    cx: &mut Context<H>,
) -> MenuItem {
    MenuItem::new(elem, label).icon(if on { "pencil" } else { "pencil-off" }).disabled(!offered).on_click(cx.listener(
        move |h: &mut H, _, window, cx| {
            close(h, window, cx);
            let r = with_host(h, |c| toggle_hands_off_in(c, id));
            after_item(h, id, r, cx);
        },
    ))
}

pub fn hands_off_label(on: bool) -> &'static str {
    if on { "Let AI Edit" } else { "AI Hands Off" }
}

/// "Lock from AI on this Mac" / "Unlock for AI" for note `id`, with its
/// words and whether it's offered (`lock_words`); `close` closes the menu
/// it's in.
fn lock_item<H: LockHost>(
    elem: &'static str,
    id: DocId,
    locked: bool,
    (label, offered): (String, bool),
    close: impl Fn(&mut H, &mut Window, &mut Context<H>) + 'static,
    cx: &mut Context<H>,
) -> MenuItem {
    MenuItem::new(elem, label).icon(if locked { "lock-open" } else { "lock" }).disabled(!offered).on_click(cx.listener(
        move |h: &mut H, _, window, cx| {
            close(h, window, cx);
            let r = with_host(h, |c| toggle_in(c, id));
            after_item(h, id, r, cx);
        },
    ))
}

/// Whether the open note is locked: none when no note is open (the view's
/// ⋯ menu then has no lock item).
pub fn open_note_locked(conn: &Connection, current: Option<DocId>) -> Option<bool> {
    current.map(|id| is_locked_in(conn, id))
}

/// The view's ⋯ menu: the open note's lock and hands off (`close` closes
/// the menu); none when no note is open.
pub fn options_item<H: LockHost>(
    h: &H,
    current: Option<DocId>,
    close: impl Fn(&mut H) + Clone + 'static,
    cx: &mut Context<H>,
) -> Vec<MenuItem> {
    let Some(id) = current else { return Vec::new() };
    let Some(locked) = with_host(h, |c| open_note_locked(c, current)).flatten() else { return Vec::new() };
    let hands_off = with_host(h, |c| is_hands_off_in(c, id)).unwrap_or(false);
    let reading = with_host(h, |c| reading_in(c, id).ok()).flatten();
    let words = item_words(locked, hands_off, reading, h.lock_library(cx));
    let close2 = close.clone();
    vec![
        lock_item("opt-ai-lock", id, locked, words.0, move |h, _, _| close(h), cx),
        hands_off_item("opt-ai-hands-off", id, hands_off, words.1, move |h, _, _| close2(h), cx),
    ]
}

/// The editor's right-click: the shown note's lock and hands off, the
/// same items as the row menu's (`close` closes the editor's menu).
pub fn editor_items<H: LockHost>(
    h: &H,
    id: DocId,
    close: impl Fn(&mut H, &mut Window, &mut Context<H>) + Clone + 'static,
    cx: &mut Context<H>,
) -> Vec<MenuItem> {
    let Some((locked, hands_off, reading)) = with_host(h, |c| (is_locked_in(c, id), is_hands_off_in(c, id), reading_in(c, id).ok())) else { return Vec::new() };
    let words = item_words(locked, hands_off, reading, h.lock_library(cx));
    vec![lock_item("ctx-ai-lock", id, locked, words.0, close.clone(), cx), hands_off_item("ctx-ai-hands-off", id, hands_off, words.1, close, cx)]
}

/// A sync round cut the saved chats: what a lock's cut does here.
pub(crate) fn after_pulled_cut<H: LockHost>(h: &mut H, cx: &mut Context<H>) {
    after_change(h, Some(Ok(true)), cx);
}

/// After a lock or unlock: an error said; if it cut the chats, what's
/// running stops, and an open chat is said to start afresh.
fn after_change<H: LockHost>(h: &mut H, r: Option<Result<bool, String>>, cx: &mut Context<H>) {
    if matches!(r, Some(Ok(true))) {
        h.chats_cut(cx);
    }
    after_change_said(h, r, cx);
}

#[cfg(test)]
pub(crate) fn after_change_for_tests<H: LockHost>(h: &mut H, r: Option<Result<bool, String>>, cx: &mut Context<H>) {
    after_change(h, r, cx);
}

/// A save cut the chats (`ai_lock::cut_if_newly_locked_in`): what a lock's
/// cut does, the same function, so the two can't drift.
pub(crate) fn after_cut<H: LockHost>(h: &mut H, cx: &mut Context<H>) {
    h.chats_cut(cx);
    if h.chat_open(cx) {
        h.lock_notice(MOVE_NOTICE.to_string(), None, cx);
    }
}

fn after_change_said<H: LockHost>(h: &mut H, r: Option<Result<bool, String>>, cx: &mut Context<H>) {
    // The raw error only in Copy Details (brand round 3).
    let msg = match r {
        None => Some(("The lock couldn't be saved: the library isn't open.".to_string(), None)),
        Some(Err(e)) => Some(("The lock couldn't be saved, so the note is as it was. Try again.".to_string(), Some(crate::feedback::details("Saving a lock", &e)))),
        Some(Ok(true)) if h.chat_open(cx) => Some((CHAT_NOTICE.to_string(), None)),
        Some(Ok(_)) => None,
    };
    if let Some((msg, details)) = msg {
        h.lock_notice(msg, details, cx);
    }
    cx.notify();
}

/// After a move under a locked note cut the chats (`after_cut`).
/// The notice for notes a move took out from under a locked note, or a
/// Hands Off one: for each kind, the first by title, "and N more"; a
/// move that did both says both, the lock's first.
pub fn opened_words(lib: &Library, opened: &[(DocId, Opened)]) -> Option<String> {
    let line = |kind: Opened| -> Option<String> {
        let ids: Vec<DocId> = opened.iter().filter(|&&(_, k)| k == kind).map(|&(id, _)| id).collect();
        let first = ids.first()?;
        let title = format!("\u{201C}{}\u{201D}", learning_skills_core::links::shown_title(&lib.get(*first)?.title.text));
        let more = ids.len() - 1;
        let (who, verb, it) = if more == 0 { (title, "is", "it") } else { (format!("{title} and {more} more"), "are", "them") };
        Some(match kind {
            Opened::Read => format!("{who} {verb} no longer under a note locked from AI. The assistant can read {it} again."),
            Opened::Edit => format!("{who} {verb} no longer under a Hands Off note. The assistant can change {it} again."),
        })
    };
    match (line(Opened::Read), line(Opened::Edit)) {
        (Some(r), Some(e)) => Some(format!("{r} {e}")),
        (r, e) => r.or(e),
    }
}

/// Notes a move opened to the AI: the notice naming them, those still
/// here and still open now (moved back, or locked by hand, since: not
/// named), each once. The opening kind: a click opens the first. It
/// waits its turn with any other notice (`queue_notice_opening`), so a
/// sync round's loss said before it is never replaced.
pub(crate) fn after_opened(ws: &mut Workspace, opened: &[(DocId, Opened)], cx: &mut Context<Workspace>) {
    let mut now = Vec::new();
    crate::persistence::with_conn(|c| now = crate::ai_lock::still_opened_in(c, opened).unwrap_or_default());
    let lib = ws.lib(cx);
    let Some(words) = opened_words(lib, &now) else { return };
    // The first named: the lock's, if there's one.
    let first = now.iter().find(|&&(_, k)| k == Opened::Read).unwrap_or(&now[0]).0;
    let block = lib.get(first).and_then(|d| d.blocks.first()).map(|b| b.id);
    ws.editor.update(cx, |ed, cx| match block {
        Some(b) => ed.queue_notice_opening(words, first, b, cx),
        None => ed.show_notice(words, cx),
    });
}

pub const MOVE_NOTICE: &str = "Moved under a note locked from AI. From here on, the assistant no longer has what was said in your chats before.";
pub const CHAT_NOTICE: &str = "Locked from AI. From here on, the assistant no longer has what was said in your chats before.";

/// The mark after a note's title: a lock for a locked note, a crossed
/// pencil for a hands-off one, nothing otherwise.
fn mark<H: LockHost>(h: &H, id: DocId) -> Option<gpui::Svg> {
    let (locked, hands_off) = with_host(h, |c| (is_locked_in(c, id), is_hands_off_in(c, id))).unwrap_or((false, false));
    if locked {
        Some(icon("lock", 12., color::muted_foreground()).ml_1().debug_selector(|| "ai-lock-badge".into()))
    } else if hands_off {
        Some(icon("pencil-off", 12., color::muted_foreground()).ml_1().debug_selector(|| "ai-hands-off-badge".into()))
    } else {
        None
    }
}

/// The mark after a tab's title.
pub fn badge<H: LockHost>(h: &H, id: DocId) -> Option<AnyElement> {
    mark(h, id).map(IntoElement::into_any_element)
}

/// A row's title: as it was, or with its mark on one line right after
/// it, the title truncating first so the mark stays.
pub fn row_title<H: LockHost>(h: &H, id: DocId, title: String) -> AnyElement {
    let Some(mark) = mark(h, id) else { return title.into_any_element() };
    div()
        .flex()
        .items_center()
        .min_w_0()
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().debug_selector(|| "ai-lock-title".into()).child(title))
        .child(mark)
        .into_any_element()
}

/// `create_doc`, after the new note is saved.
pub fn after_create(parent: Option<DocId>, id: DocId) {
    with_app(|c| inherit_in(c, parent, id));
}

/// A copy's level: its original's, as the AI reads it (decision 60, the
/// engine's `duplicate_note` too). Once the locks are marks, that's all:
/// a note reads what the rule gives it, and a lock or Hands Off above
/// holds it whatever its own mark (lock-holds-below.md: an own Hands Off
/// or unlock under a locked note reads Locked, and so does its copy; with
/// no mark, it reads as the note above). Before, nothing is inherited, so a copy under a locked note
/// is locked. Never more open than the original.
///
/// Read in the copy's own save (`duplicate_doc`), from the database and
/// not the badges' cache, and an error is an error: a read that fails
/// leaves no copy, never an open one of a locked or Hands Off note.
pub fn copy_level_in(conn: &Connection, src: DocId, parent: Option<DocId>) -> rusqlite::Result<Option<List>> {
    let err = |e: String| rusqlite::Error::ToSqlConversionFailure(format!("the original\u{2019}s AI level: {e}").into());
    let read = |list: List| crate::ai_lock::ids_in(conn, list).map_err(err);
    let locked_ids = read(List::Locked)?;
    let marks = learning_skills_store::ai_marks::moved_in(conn)?;
    let locked = locked_ids.contains(&src) || (!marks && parent.is_some_and(|p| locked_ids.contains(&p)));
    if locked {
        Ok(Some(List::Locked))
    } else if read(List::HandsOff)?.contains(&src) {
        Ok(Some(List::HandsOff))
    } else {
        Ok(None)
    }
}

/// The copy's level, in its save's transaction (`copy_level_in` said which).
pub fn mark_copy_in(conn: &Connection, copy: DocId, list: List) -> rusqlite::Result<()> {
    crate::ai_lock::mark_new_in_tx(conn, list, &[copy]).map_err(|e| rusqlite::Error::ToSqlConversionFailure(format!("the copy\u{2019}s AI level: {e}").into()))
}

/// After a copy was saved with a level: the badges read that list again.
pub fn after_duplicate(list: List) {
    with_app(|c| forget_cached(c, list));
}

/// A sync round, before its library replaces `before`. The badges are
/// read again: a pulled mark, or a note now under a locked one, changes
/// what they show.
pub fn after_sync(before: &Library, after: &Library) {
    with_app(|c| {
        arrived_in(c, before, after);
        forget_cached(c, List::Locked);
        forget_cached(c, List::HandsOff);
    });
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod cut_tests;
#[cfg(test)]
mod ui_tests;
