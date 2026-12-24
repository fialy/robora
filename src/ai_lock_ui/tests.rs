use super::*;
use learning_skills_core::Library;

struct Fixture {
    dir: std::path::PathBuf,
    conn: Connection,
    piano: DocId,
    secret: DocId,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Piano › (Scales, Secret › Inner), Secret locked; in its own library
/// file, so tests running side by side don't share a cache entry.
fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("lsa-ai-lock-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = crate::persistence::open_at(&dir.join("library.db")).unwrap();
    let mut lib = Library::new();
    let piano = lib.create_note("Piano", None).unwrap();
    lib.create_note("Scales", Some(piano)).unwrap();
    let secret = lib.create_note("Secret", Some(piano)).unwrap();
    lib.create_note("Inner", Some(secret)).unwrap();
    crate::persistence::save_changes_in(&conn, &mut lib, 100).unwrap();
    set_in(&conn, &[secret], true).unwrap();
    Fixture { dir, conn, piano, secret }
}

fn lib(f: &Fixture) -> Library {
    crate::persistence::read_library(&f.conn).unwrap()
}

/// A note made in the library, saved (it has its uid then).
fn add(f: &Fixture, title: &str, parent: Option<DocId>) -> DocId {
    let mut l = lib(f);
    let id = l.create_note(title, parent).unwrap();
    crate::persistence::save_changes_in(&f.conn, &mut l, 200).unwrap();
    id
}

fn locked(f: &Fixture) -> Vec<DocId> {
    let mut v: Vec<DocId> = locked_in(&f.conn).into_iter().collect();
    v.sort_by_key(|d| d.0);
    v
}

#[test]
fn the_menu_says_lock_or_unlock() {
    assert_eq!(labels(false, false), ("Lock from AI on This Mac", "Lock This and Everything Under It"));
    assert_eq!(labels(true, false), ("Unlock for AI", "Lock This and Everything Under It"));
    assert_eq!(labels(true, true), ("Unlock for AI", "Unlock This and Everything Under It"));
}

#[test]
fn locking_and_unlocking_a_note_and_everything_under_it() {
    let f = fixture("subtree");
    let l = lib(&f);
    let inner = l.children(f.secret)[0];
    assert_eq!(locked(&f), vec![f.secret]);
    assert!(!subtree_locked(&f.conn, &l, f.piano));
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    assert_eq!(locked(&f).len(), 4, "Piano, Scales, Secret and Inner");
    assert!(subtree_locked(&f.conn, &l, f.piano));
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    assert!(locked(&f).is_empty());
    // Only the subtree: locking Secret's leaves Piano and Scales open.
    toggle_subtree_in(&f.conn, &l, f.secret).unwrap();
    assert_eq!(locked(&f), { let mut v = vec![f.secret, inner]; v.sort_by_key(|d| d.0); v });
    toggle_in(&f.conn, f.secret).unwrap();
    assert_eq!(locked(&f), vec![inner]);
}

#[test]
fn a_new_child_of_a_locked_note_starts_locked() {
    let f = fixture("create");
    let under = add(&f, "Under it", Some(f.secret));
    inherit_in(&f.conn, Some(f.secret), under);
    let elsewhere = add(&f, "Elsewhere", Some(f.piano));
    inherit_in(&f.conn, Some(f.piano), elsewhere);
    let top = add(&f, "Top", None);
    inherit_in(&f.conn, None, top);
    assert!(locked(&f).contains(&under));
    assert!(!locked(&f).contains(&elsewhere) && !locked(&f).contains(&top));
    // The AI's path sees it as locked too: the same list.
    assert!(crate::ai_lock::access_in(&f.conn).unwrap().is_locked(under));
}

#[test]
fn a_copy_is_never_more_open_than_its_original() {
    let f = fixture("duplicate");
    let copy = add(&f, "Secret (copy)", Some(f.piano));
    duplicate_in(&f.conn, &lib(&f), f.secret, copy);
    assert!(locked(&f).contains(&copy), "the copy of a locked note");
    let l = lib(&f);
    let inner = l.children(f.secret)[0];
    let copy2 = add(&f, "Inner (copy)", Some(f.secret));
    duplicate_in(&f.conn, &lib(&f), inner, copy2);
    assert!(locked(&f).contains(&copy2), "a copy put under a locked note");
    let open = add(&f, "Scales (copy)", Some(f.piano));
    let scales = l.children(f.piano)[0];
    duplicate_in(&f.conn, &lib(&f), scales, open);
    assert!(!locked(&f).contains(&open));
}

#[test]
fn notes_a_sync_brings_in_under_a_locked_note_are_locked_on_arrival() {
    let f = fixture("sync");
    let before = lib(&f);
    let scales = before.children(f.piano)[0];
    // The round: a note under Secret, one under that, one elsewhere, and
    // Scales moved under Secret (not new: it stays open).
    let mut after = lib(&f);
    let child = after.create_note("From the phone", Some(f.secret)).unwrap();
    let grandchild = after.create_note("Under that", Some(child)).unwrap();
    let elsewhere = after.create_note("Also new", Some(f.piano)).unwrap();
    let at = after.children(f.secret).len();
    assert!(after.move_doc(scales, Some(f.secret), at));
    crate::persistence::save_changes_in(&f.conn, &mut after, 300).unwrap();
    let after = lib(&f);
    arrived_in(&f.conn, &before, &after);
    let l = locked(&f);
    assert!(l.contains(&child) && l.contains(&grandchild), "{l:?}");
    assert!(!l.contains(&elsewhere) && !l.contains(&scales), "{l:?}");
}

#[test]
fn the_cache_is_kept_per_library_file() {
    // Two libraries with the same note ids: a lock in one isn't in the other.
    let a = fixture("cache-a");
    let b = fixture("cache-b");
    assert_eq!(a.secret, b.secret);
    toggle_in(&b.conn, b.secret).unwrap();
    assert_eq!(locked(&a), vec![a.secret]);
    assert!(locked(&b).is_empty());
    // And it follows every change, without reading stale entries.
    toggle_in(&a.conn, a.piano).unwrap();
    assert_eq!(locked(&a).len(), 2);
    assert!(locked(&b).is_empty());
}

#[test]
fn the_views_menu_offers_the_open_notes_lock() {
    let f = fixture("options");
    let label = |cur| open_note_locked(&f.conn, cur).map(|l| labels(l, false).0);
    assert_eq!(label(None), None, "no note open: no item");
    assert_eq!(label(Some(f.secret)), Some("Unlock for AI"));
    assert_eq!(label(Some(f.piano)), Some("Lock from AI on This Mac"));
    toggle_in(&f.conn, f.piano).unwrap();
    assert_eq!(label(Some(f.piano)), Some("Unlock for AI"), "it follows the lock");
}

/// A note the AI never saw, locked by its place: his chats stay. (Adding
/// a note under a locked one would otherwise wipe them each time.)
#[test]
fn new_notes_locked_by_their_place_dont_cut_the_chats() {
    use learning_skills_store::chat::{ChatLine, chat_cut_in, chat_session_in, save_chat_in, set_chat_session_in};
    let f = fixture("no-cut");
    let mut c = crate::persistence::open_at(&f.dir.join("library.db")).unwrap();
    let chat = save_chat_in(&mut c, None, "chat", &[ChatLine::new("user", "hi")], 1).unwrap();
    set_chat_session_in(&c, chat, Some("sess")).unwrap();
    let kept = || (chat_session_in(&f.conn, chat), chat_cut_in(&f.conn, chat)) == (Some("sess".into()), 0);

    let child = add(&f, "New child", Some(f.secret));
    inherit_in(&f.conn, Some(f.secret), child);
    let copy = add(&f, "Secret (copy)", Some(f.piano));
    duplicate_in(&f.conn, &lib(&f), f.secret, copy);
    let before = lib(&f);
    let came = add(&f, "From the phone", Some(f.secret));
    arrived_in(&f.conn, &before, &lib(&f));
    let l = locked(&f);
    assert!(l.contains(&child) && l.contains(&copy) && l.contains(&came), "{l:?}");
    assert!(kept());

    // His own lock of a note the AI could read does; an unlock doesn't.
    assert_eq!(toggle_in(&f.conn, f.secret), Ok(false));
    assert!(kept());
    assert_eq!(toggle_subtree_in(&f.conn, &lib(&f), f.piano), Ok(true));
    assert_eq!((chat_session_in(&f.conn, chat), chat_cut_in(&f.conn, chat)), (None, 1));
}

/// Moved to marks (0a §4): a sync brings in a child the phone opened
/// under the locked note, and one with no marks. Nothing is written for
/// either: the opened one keeps its unlock, and both read as locked (a
/// lock holds everything under it, lock-holds-below.md; the opened one
/// read open before).
#[test]
fn moved_a_sync_brings_notes_in_and_no_mark_is_made() {
    use learning_skills_store::ai_marks::{AiLevel, ai_level_in, set_ai_level_in};
    let f = fixture("arrived-moved");
    crate::ai_lock::move_lists_in(&f.conn).unwrap();
    let before = lib(&f);
    let opened = add(&f, "SYNC TEST opened on the phone", Some(f.secret));
    let bare = add(&f, "SYNC TEST from an older build", Some(f.secret));
    let uid = |id: DocId| -> String { f.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap() };
    set_ai_level_in(&f.conn, &uid(opened), AiLevel::None).unwrap();
    let marks = || -> i64 { f.conn.query_row("SELECT count(*) FROM ai_marks", [], |r| r.get(0)).unwrap() };
    let n = marks();
    arrived_in(&f.conn, &before, &lib(&f));
    assert_eq!(marks(), n, "no mark made");
    assert_eq!(ai_level_in(&f.conn, &uid(opened)).unwrap(), AiLevel::Locked);
    assert_eq!(ai_level_in(&f.conn, &uid(bare)).unwrap(), AiLevel::Locked);
}

/// After a sync round the badges are read again: a lock pulled from the
/// phone shows at once, not at the next change made here.
#[test]
fn a_sync_round_refreshes_the_badges() {
    use std::collections::HashSet;
    let _dir = crate::persistence::TestDir::new("ai-lock-badges-after-sync");
    let mut l = Library::new();
    let id = l.create_note("SYNC TEST locked on the phone", None).unwrap();
    crate::persistence::with_conn(|c| crate::persistence::save_changes_in(c, &mut l, 100).unwrap());
    let shown = || {
        let mut out = HashSet::new();
        crate::persistence::with_conn(|c| out = locked_in(c));
        out
    };
    assert!(shown().is_empty());
    // As a pulled mark lands: in the database, not through `set_in`.
    crate::persistence::with_conn(|c| {
        let uid: String = c.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
        crate::ai_lock::move_lists_in(c).unwrap();
        learning_skills_store::ai_marks::set_ai_level_in(c, &uid, learning_skills_store::ai_marks::AiLevel::Locked).unwrap();
    });
    assert!(shown().is_empty(), "the cache, as before");
    let mut lib = Library::new();
    crate::persistence::with_conn(|c| lib = crate::persistence::read_library(c).unwrap());
    after_sync(&lib, &lib);
    assert!(shown().contains(&id));
}

// A lock or Hands Off holds everything under it (lock-holds-below.md).
// The fixture as at launch: the locks are marks, so the rule applies.

fn marks_fixture(name: &str) -> Fixture {
    let f = fixture(name);
    crate::ai_lock::move_lists_in(&f.conn).unwrap();
    forget_cached(&f.conn, List::Locked);
    forget_cached(&f.conn, List::HandsOff);
    f
}

fn kids(f: &Fixture) -> (DocId, DocId, DocId) {
    let l = lib(f);
    let scales = l.children(f.piano)[0];
    let inner = l.children(f.secret)[0];
    (scales, f.secret, inner)
}

fn marks_rows(f: &Fixture) -> i64 {
    f.conn.query_row("SELECT count(*) FROM ai_marks", [], |r| r.get(0)).unwrap()
}

/// 3. Piano locked alone; "Unlock This and Everything Under It" on it;
/// Piano locked alone again: everything under it reads Locked.
#[test]
fn unlock_everything_then_lock_the_top_alone_holds_all_under_it() {
    let f = marks_fixture("holds-3");
    set_in(&f.conn, &[f.piano], true).unwrap();
    let l = lib(&f);
    assert!(subtree_locked(&f.conn, &l, f.piano), "all read locked from Piano");
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    assert!(locked(&f).is_empty());
    set_in(&f.conn, &[f.piano], true).unwrap();
    let (scales, secret, inner) = kids(&f);
    assert_eq!(locked(&f), { let mut v = vec![f.piano, scales, secret, inner]; v.sort_by_key(|d| d.0); v });
}

/// 4. "Lock This and Everything Under It", "Unlock…", then Piano alone:
/// everything under it reads Locked.
#[test]
fn lock_all_unlock_all_then_the_top_alone_holds_all_under_it() {
    let f = marks_fixture("holds-4");
    let l = lib(&f);
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    assert!(locked(&f).is_empty());
    set_in(&f.conn, &[f.piano], true).unwrap();
    assert_eq!(locked(&f).len(), 4);
}

/// A note locked only from above: its item reads "Locked by “Piano”",
/// greyed; asked anyway, nothing is written and it stays locked.
#[test]
fn a_note_locked_from_above_is_not_offered_an_unlock_and_none_is_written() {
    let f = marks_fixture("holds-greyed");
    set_in(&f.conn, &[f.piano], true).unwrap();
    let (scales, _, _) = kids(&f);
    let l = lib(&f);
    let r = reading_in(&f.conn, scales).unwrap();
    assert_eq!(lock_words(&r, &l), ("Locked by \u{201C}Piano\u{201D}".to_string(), false));
    let rows = marks_rows(&f);
    set_in(&f.conn, &[scales], false).unwrap();
    assert_eq!(marks_rows(&f), rows, "no mark that changes nothing");
    assert!(locked(&f).contains(&scales));
    // The holder itself is offered its unlock.
    assert_eq!(lock_words(&reading_in(&f.conn, f.piano).unwrap(), &l), ("Unlock for AI".to_string(), true));
}

/// Its own lock under a locked note: "Unlock for AI" takes its own lock
/// away, and it says it's still locked by the note above.
#[test]
fn an_own_lock_under_a_lock_unlocks_and_says_it_is_still_locked() {
    let f = marks_fixture("holds-still");
    set_in(&f.conn, &[f.piano], true).unwrap();
    let l = lib(&f);
    let r = reading_in(&f.conn, f.secret).unwrap();
    assert_eq!(lock_words(&r, &l), ("Unlock for AI".to_string(), true));
    toggle_in(&f.conn, f.secret).unwrap();
    assert!(locked(&f).contains(&f.secret));
    assert_eq!(still_words(&reading_in(&f.conn, f.secret).unwrap(), &l).as_deref(), Some("Still locked by \u{201C}Piano\u{201D}."));
}

/// 19. A child of a Hands Off note: "Hands Off by “Piano”", greyed; "Let
/// AI Edit" on it writes no mark. Its own Hands Off under it: "Let AI
/// Edit" takes it away, and it's still hands off by Piano.
#[test]
fn hands_off_from_above_is_greyed_and_its_own_lets_go() {
    let f = marks_fixture("holds-19");
    set_in(&f.conn, &[f.secret], false).unwrap();
    set_list_in(&f.conn, List::HandsOff, &[f.piano], true).unwrap();
    let (scales, _, inner) = kids(&f);
    let l = lib(&f);
    let r = reading_in(&f.conn, scales).unwrap();
    assert_eq!(hands_off_words(&r, &l), ("Hands Off by \u{201C}Piano\u{201D}".to_string(), false));
    let rows = marks_rows(&f);
    set_list_in(&f.conn, List::HandsOff, &[scales], false).unwrap();
    assert_eq!(marks_rows(&f), rows, "no mark written");
    assert!(list_in(&f.conn, List::HandsOff).contains(&scales));
    assert!(list_in(&f.conn, List::HandsOff).contains(&inner), "the grandchild too");
    // Its own Hands Off under Piano's.
    set_list_in(&f.conn, List::HandsOff, &[f.secret], true).unwrap();
    let r = reading_in(&f.conn, f.secret).unwrap();
    assert_eq!(hands_off_words(&r, &l), ("Let AI Edit".to_string(), true));
    toggle_hands_off_in(&f.conn, f.secret).unwrap();
    assert!(list_in(&f.conn, List::HandsOff).contains(&f.secret));
    assert_eq!(still_words(&reading_in(&f.conn, f.secret).unwrap(), &l).as_deref(), Some("Still hands off by \u{201C}Piano\u{201D}."));
    // Hands Off is never offered under a lock.
    set_in(&f.conn, &[f.piano], true).unwrap();
    assert!(!hands_off_words(&reading_in(&f.conn, scales).unwrap(), &l).1);
}

/// 9. The first launch with the rule: Inner (its unlock from the move,
/// under the locked diary) shows the lock right after it, though the
/// badges were read before (as the rule before had them: open).
#[test]
fn right_after_the_first_launch_the_tree_shows_the_lock() {
    let f = marks_fixture("rule-badge");
    let (_, _, inner) = kids(&f);
    learning_skills_store::write_meta_in(&f.conn, crate::ai_lock::READ_RULE_KEY, "").unwrap();
    // The badges as an older build read them: Inner not among the locked.
    let stale: HashSet<DocId> = list_in(&f.conn, List::Locked).into_iter().filter(|&id| id != inner).collect();
    CACHE.lock().unwrap().insert(key(&f.conn, List::Locked), stale);
    assert!(!is_locked_in(&f.conn, inner));
    read_rule_at_start(&f.dir.join("library.db"));
    assert!(is_locked_in(&f.conn, inner), "the lock, not the open row");
    assert!(!is_hands_off_in(&f.conn, inner));
    assert_eq!(learning_skills_store::read_meta_in(&f.conn, crate::ai_lock::READ_RULE_KEY).as_deref(), Some("2"));
}

/// A lock from a newer version (rank 3): the menu says so, greyed, and
/// Hands Off isn't offered.
#[test]
fn a_newer_versions_lock_is_shown_and_not_offered_to_unlock() {
    let f = marks_fixture("holds-newer");
    let (scales, _, _) = kids(&f);
    let uid: String = f.conn.query_row("SELECT uid FROM cards WHERE id = ?", [scales.0 as i64], |r| r.get(0)).unwrap();
    f.conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES ('m-newer', ?, 3, '')", [&uid]).unwrap();
    let l = lib(&f);
    let r = reading_in(&f.conn, scales).unwrap();
    assert_eq!(lock_words(&r, &l), ("Locked from AI by a newer version of Robora".to_string(), false));
    assert!(!hands_off_words(&r, &l).1);
}

/// A rank-3 mark (a newer version's) on `id`.
fn newer_on(f: &Fixture, id: DocId, mark: &str) {
    let uid: String = f.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
    f.conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES (?, ?, 3, '')", [mark, uid.as_str()]).unwrap();
    forget_cached(&f.conn, List::Locked);
}

fn uid_newer(f: &Fixture, id: DocId) -> bool {
    let uid: String = f.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
    learning_skills_store::ai_marks::newer_mark_in(&f.conn, &uid).unwrap()
}

/// lock-rule-followups.md part 1: "Unlock This and Everything Under It"
/// skips a child a newer version locked: it stays locked, its mark
/// uncovered; the rest open; said. Two such children: counted.
#[test]
fn unlock_everything_skips_a_newer_versions_lock_and_says_so() {
    let f = marks_fixture("subtree-newer");
    let (scales, secret, inner) = kids(&f);
    let l = lib(&f);
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    newer_on(&f, scales, "m-newer-1");
    assert!(subtree_locked(&f.conn, &l, f.piano));
    let (_, said) = toggle_subtree_said_in(&f.conn, &l, f.piano).unwrap();
    assert_eq!(said.as_deref(), Some("1 note stays locked: a newer version of Robora locked it."));
    assert!(locked(&f).contains(&scales) && uid_newer(&f, scales), "still locked, its mark not covered");
    for open in [f.piano, secret, inner] {
        assert!(!locked(&f).contains(&open), "{open:?} opened");
    }
    // Two children a newer version locked.
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    newer_on(&f, secret, "m-newer-2");
    let (_, said) = toggle_subtree_said_in(&f.conn, &l, f.piano).unwrap();
    assert_eq!(said.as_deref(), Some("2 notes stay locked: a newer version of Robora locked them."));
    assert!(uid_newer(&f, scales) && uid_newer(&f, secret));
    assert!(!locked(&f).contains(&f.piano));
    assert!(locked(&f).contains(&inner), "under the newer lock, held by it");
}

/// No newer marks: the unlock says nothing more.
#[test]
fn unlock_everything_with_no_newer_lock_says_nothing_more() {
    let f = marks_fixture("subtree-no-newer");
    let l = lib(&f);
    toggle_subtree_in(&f.conn, &l, f.piano).unwrap();
    let (_, said) = toggle_subtree_said_in(&f.conn, &l, f.piano).unwrap();
    assert_eq!(said, None);
    assert!(locked(&f).is_empty());
}
