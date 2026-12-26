use super::*;
use learning_skills_core::format::markdown;
use crate::mcp::{Ctx, apply, direct_in};
use serde_json::{Value, json};

/// A word only the locked note has: its title, its body, its picture.
const SECRET: &str = "Zebrafish";

struct Fixture {
    dir: std::path::PathBuf,
    conn: Connection,
    scales: DocId,
    secret: DocId,
    secret_slug: String,
}

/// Piano › (Scales, Zebrafish diary › Inner). Scales links to the diary
/// and has a picture of its own; the diary has its own picture. The diary
/// is locked in `meta`, saved to a temporary library.
fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("lsa-ai-lock-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    crate::persistence::use_test_dir(&dir);
    let pic = |n: &str| {
        let p = dir.join("assets").join(n);
        ::image::RgbImage::from_pixel(4, 4, ::image::Rgb([0, 0, 255])).save(&p).unwrap();
        n.to_string()
    };
    let (secret_pic, own_pic) = (pic(&format!("{SECRET}.png")), pic("scales.png"));
    let conn = crate::persistence::open_at(&dir.join("library.db")).unwrap();
    let mut lib = Library::new();
    let piano = lib.create_note("Piano", None).unwrap();
    let scales = lib.create_note("Scales", Some(piano)).unwrap();
    let secret = lib.create_note(format!("{SECRET} diary"), Some(piano)).unwrap();
    lib.create_note("Inner", Some(secret)).unwrap();
    let secret_slug = lib.slug(secret).unwrap().to_string();
    lib.get_mut(secret).unwrap().blocks = markdown::from_markdown(&format!("The {SECRET} lives here.\n\n![]({secret_pic})"));
    let mut blocks = markdown::from_markdown(&format!("Practice daily, see [[{secret_slug}]].\n\n![]({own_pic})"));
    let title_of = |slug: &str| lib.id_for_slug(slug).and_then(|id| lib.get(id)).map(|d| d.title.text.clone());
    learning_skills_core::links::show_titles(&mut blocks, &title_of);
    lib.get_mut(scales).unwrap().blocks = blocks;
    crate::persistence::save_changes_in(&conn, &mut lib, 100).unwrap();
    set_locked_in(&conn, &[secret], true).unwrap();
    Fixture { dir, conn, scales, secret, secret_slug }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A call made while the app is closed: the locks come from `meta`.
fn direct(f: &Fixture, tool: &str, args: Value) -> Result<String, String> {
    let assets = f.dir.join("assets");
    direct_in(&f.conn, &Ctx { assets: &assets, web_ok: false }, tool, &args, 200).map(|parts| serde_json::to_string(&parts).unwrap())
}

/// Neither the secret word nor the locked note's slug.
fn assert_clean(f: &Fixture, what: &str, text: &str) {
    assert!(!text.to_lowercase().contains(&SECRET.to_lowercase()), "{what} shows the locked note: {text}");
    assert!(!text.contains(&f.secret_slug), "{what} shows the locked note's slug: {text}");
}

#[test]
fn the_test_library_does_show_the_secret_when_nothing_is_locked() {
    // Without this, the tests below could pass by never finding it.
    let f = fixture("unlocked");
    set_locked_in(&f.conn, &[f.secret], false).unwrap();
    assert!(direct(&f, "list_notes", json!({ "parent": "1" })).unwrap().contains(SECRET));
    assert!(direct(&f, "search", json!({ "query": SECRET })).unwrap().contains(SECRET));
    assert!(direct(&f, "read_note", json!({ "id_or_slug": f.scales.0.to_string() })).unwrap().contains(SECRET));
    assert!(direct(&f, "read_note", json!({ "id_or_slug": f.secret_slug })).is_ok());
}

#[test]
fn a_locked_note_never_appears_in_a_tool_reply_with_the_app_closed() {
    let f = fixture("replies");
    let scales = f.scales.0.to_string();
    for (tool, args) in [
        ("list_notes", json!({})),
        ("list_notes", json!({ "parent": "1" })),
        ("search", json!({ "query": "diary" })),
        ("search", json!({ "query": "practice" })),
        ("read_note", json!({ "id_or_slug": scales })),
    ] {
        let out = direct(&f, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"));
        assert_clean(&f, &format!("{tool} {args}"), &out);
    }
    // The unlocked child of the locked note is listed, with no parent.
    let roots: Value = serde_json::from_str(&direct(&f, "list_notes", json!({ "parent": "1" })).unwrap()).unwrap();
    let text = roots[0]["text"].as_str().unwrap();
    let listed: Vec<Value> = serde_json::from_str(text).unwrap();
    assert_eq!(listed.iter().map(|n| n["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Scales"]);
}

#[test]
fn a_search_that_only_matches_a_locked_note_finds_nothing_and_no_count() {
    let f = fixture("search");
    for q in [SECRET, "lives here", "diary"] {
        let out = direct(&f, "search", json!({ "query": q })).unwrap();
        let parts: Vec<Value> = serde_json::from_str(&out).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0]["text"].as_str().unwrap(), "[]", "{q}: {out}");
    }
}

#[test]
fn every_call_on_a_locked_note_reads_as_no_such_note() {
    let f = fixture("calls");
    let s = f.secret_slug.clone();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>";
    for (tool, args) in [
        ("read_note", json!({ "id_or_slug": s })),
        ("read_note", json!({ "id_or_slug": f.secret.0.to_string() })),
        ("view_image", json!({ "id_or_slug": s })),
        ("write_note", json!({ "id_or_slug": s, "markdown": "gone" })),
        ("delete_note", json!({ "id_or_slug": s, "recursive": true })),
        ("add_svg", json!({ "note": s, "svg": svg })),
        ("add_page", json!({ "note": s, "title": "T", "html": "<!DOCTYPE html><title>T</title></html>" })),
        ("list_notes", json!({ "parent": s })),
        ("create_note", json!({ "title": "Under it", "parent": s })),
    ] {
        let target = args.get("id_or_slug").or(args.get("note")).or(args.get("parent")).and_then(Value::as_str).unwrap().to_string();
        let e = direct(&f, tool, args.clone()).expect_err(&format!("{tool} {args}"));
        // The same answer as for a note that isn't there, the AI's own input aside.
        let mut missing = args.clone();
        for k in ["id_or_slug", "note", "parent"] {
            if missing.get(k).is_some() {
                missing[k] = json!("no-such-note");
            }
        }
        let want = direct(&f, tool, missing).expect_err("a missing note is an error");
        assert_eq!(e.replace(&target, "X"), want.replace("no-such-note", "X"), "{tool}");
        assert!(!e.contains(SECRET), "{tool}: {e}");
    }
    // Nothing was changed or made.
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    let doc = lib.get(f.secret).expect("not deleted");
    assert!(markdown::to_markdown(doc).contains("lives here"));
    assert_eq!(lib.children(f.secret).len(), 1, "nothing made under it");
}

#[test]
fn a_locked_notes_picture_cant_be_fetched_even_by_its_file_name() {
    let f = fixture("picture");
    let scales = f.scales.0.to_string();
    for image in [format!("{SECRET}.png"), f.dir.join("assets").join(format!("{SECRET}.png")).to_string_lossy().into_owned(), "2".to_string()] {
        // Refused: no picture sent. (The error repeats the name asked for.)
        let e = direct(&f, "view_image", json!({ "id_or_slug": scales, "image": image })).expect_err(&image);
        assert!(!e.contains(&f.secret_slug), "{e}");
    }
    // Its own picture still comes.
    let own = direct(&f, "view_image", json!({ "id_or_slug": scales, "image": "1" })).unwrap();
    assert!(own.contains("\"image\""), "{}", &own[..own.len().min(200)]);
}

#[test]
fn writing_back_a_note_keeps_its_links_to_a_locked_note() {
    let f = fixture("writeback");
    let scales = f.scales.0.to_string();
    let before = crate::persistence::read_library(&f.conn).unwrap().get(f.scales).unwrap().clone();
    let read: Value = serde_json::from_str(&direct(&f, "read_note", json!({ "id_or_slug": scales })).unwrap()).unwrap();
    let note: Value = serde_json::from_str(read[0]["text"].as_str().unwrap()).unwrap();
    let md = note["markdown"].as_str().unwrap();
    assert!(md.contains("[[link not shown "), "{md}");
    // Written back as read: read_note gives the body alone.
    direct(&f, "write_note", json!({ "id_or_slug": scales, "markdown": md })).unwrap();
    let after = crate::persistence::read_library(&f.conn).unwrap().get(f.scales).unwrap().clone();
    assert_eq!(after.blocks, before.blocks, "the link to the locked note came back as it was");
    // One the chat wasn't shown is refused, and nothing changes.
    let e = direct(&f, "write_note", json!({ "id_or_slug": scales, "markdown": "see [[link not shown 999]]" })).unwrap_err();
    assert!(e.contains("nothing was changed"), "{e}");
    assert_eq!(crate::persistence::read_library(&f.conn).unwrap().get(f.scales).unwrap().blocks, before.blocks);
}

#[test]
fn the_same_calls_in_the_app_obey_the_lock() {
    // The app applies calls with `access()`, built by the same `access_in`.
    let f = fixture("in-app");
    let access = access_in(&f.conn).unwrap();
    let mut lib = crate::persistence::read_library(&f.conn).unwrap();
    let assets = f.dir.join("assets");
    let cx = Ctx { assets: &assets, web_ok: false };
    let out = apply(&mut lib, &cx, &access, "search", &json!({ "query": SECRET })).unwrap();
    assert_eq!(out[0]["text"], "[]");
    assert!(apply(&mut lib, &cx, &access, "read_note", &json!({ "id_or_slug": f.secret_slug })).is_err());
}

#[test]
fn locks_that_cant_be_read_refuse_every_call() {
    let f = fixture("unreadable");
    f.conn.execute("UPDATE meta SET value = 'not json' WHERE key = ?", params![LOCKED_KEY]).unwrap();
    for tool in ["list_notes", "search"] {
        let e = direct(&f, tool, json!({ "query": "x" })).unwrap_err();
        assert_eq!(e, UNREADABLE, "{tool}");
    }
}

#[test]
fn the_open_note_in_a_prompt() {
    let f = fixture("prompt");
    let access = access_in(&f.conn).unwrap();
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    assert_eq!(open_note(&lib, Some(f.secret), &access), OpenNote::Locked);
    assert_eq!(open_note(&lib, None, &access), OpenNote::None);
    match open_note(&lib, Some(f.scales), &access) {
        OpenNote::Shown { title, markdown, .. } => {
            assert_eq!(title, "Scales");
            assert_clean(&f, "the prompt's note", &markdown);
            assert!(markdown.contains("[[link not shown "), "{markdown}");
        }
        other => panic!("{other:?}"),
    }
    assert_clean(&f, "the locked line", LOCKED_OPEN);
}

#[test]
fn a_note_not_saved_yet_cant_be_locked_silently() {
    let f = fixture("unsaved");
    assert!(set_locked_in(&f.conn, &[DocId(9999)], true).is_err());
    // Unlock, lock again: kept once.
    set_locked_in(&f.conn, &[f.secret], true).unwrap();
    assert_eq!(locked_uids(&f.conn).unwrap().len(), 1);
    set_locked_in(&f.conn, &[f.secret], false).unwrap();
    assert!(locked_uids(&f.conn).unwrap().is_empty());
}

/// The chats in `f`: two, each with a session and lines.
fn chats(f: &Fixture) -> (i64, i64) {
    use learning_skills_store::chat::{ChatLine, save_chat_in, set_chat_session_in};
    let mut c = crate::persistence::open_at(&f.dir.join("library.db")).unwrap();
    let mut one = |n: usize| {
        let lines: Vec<ChatLine> = (0..n).map(|i| ChatLine::new("user", &i.to_string())).collect();
        let id = save_chat_in(&mut c, None, "chat", &lines, 1).unwrap();
        set_chat_session_in(&c, id, Some("sess")).unwrap();
        id
    };
    (one(2), one(3))
}

fn cut(f: &Fixture, id: i64) -> (bool, usize) {
    use learning_skills_store::chat::{chat_cut_in, chat_session_in};
    (chat_session_in(&f.conn, id).is_none(), chat_cut_in(&f.conn, id))
}

/// Locking a note the AI could read cuts every chat's memory: it may have
/// seen the note in any of them.
#[test]
fn a_lock_cuts_every_chat() {
    let f = fixture("cut");
    let (a, b) = chats(&f);
    assert_eq!(set_in(&f.conn, List::Locked, &[f.scales], true), Ok(true));
    assert_eq!((cut(&f, a), cut(&f, b)), ((true, 2), (true, 3)));
}

/// Nothing the AI could read before is closed to it: the chats stay.
#[test]
fn only_a_note_that_becomes_unreadable_cuts() {
    let f = fixture("no-cut");
    let (a, _) = chats(&f);
    assert_eq!(set_in(&f.conn, List::Locked, &[f.secret], true), Ok(false), "it was locked already");
    assert_eq!(set_in(&f.conn, List::HandsOff, &[f.scales], true), Ok(false), "still readable");
    assert_eq!(set_in(&f.conn, List::Locked, &[f.secret], false), Ok(false), "an unlock");
    assert_eq!(cut(&f, a), (false, 0));
    // Unlocked, it could be read again; one of two is enough.
    assert_eq!(set_in(&f.conn, List::Locked, &[f.secret, f.scales], true), Ok(true));
    assert_eq!(cut(&f, a), (true, 2));
}

/// A note the AI never saw (`lock_new_in`) is locked without a cut.
#[test]
fn a_new_note_is_locked_without_a_cut() {
    let f = fixture("new-no-cut");
    let (a, _) = chats(&f);
    lock_new_in(&f.conn, &[f.scales]).unwrap();
    assert!(access_in(&f.conn).unwrap().is_locked(f.scales));
    assert_eq!(cut(&f, a), (false, 0));
}

/// The lock and the cut are one: if the chats can't be cut, the note isn't
/// shown as locked either.
#[test]
fn a_lock_without_its_cut_isnt_made() {
    let f = fixture("cut-fails");
    f.conn.execute_batch("DROP TABLE chat_lines").unwrap();
    assert!(set_in(&f.conn, List::Locked, &[f.scales], true).is_err());
    assert!(!access_in(&f.conn).unwrap().is_locked(f.scales));
}

fn inner_of(f: &Fixture) -> DocId {
    DocId(f.conn.query_row("SELECT id FROM cards WHERE title = 'Inner'", [], |r| r.get::<_, i64>(0)).unwrap() as u64)
}

/// A note made under the locked diary after the move, by an older build
/// (no marks of its own): it reads as locked, like the diary.
fn made_after_the_move(f: &Fixture) -> DocId {
    let mut lib = crate::persistence::read_library(&f.conn).unwrap();
    let id = lib.create_note("SYNC TEST made later", Some(f.secret)).unwrap();
    crate::persistence::save_changes_in(&f.conn, &mut lib, 300).unwrap();
    id
}

/// 0a §4: the lists in `meta` moved to marks.
fn moved(name: &str) -> Fixture {
    let f = fixture(name);
    set_in(&f.conn, List::HandsOff, &[f.scales], true).unwrap();
    assert!(move_lists_in(&f.conn).unwrap().is_some(), "a backup first, on disk");
    f
}

fn ai_changes(f: &Fixture) -> i64 {
    f.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'ai_access'", [], |r| r.get(0)).unwrap()
}

/// Moved, the same locks hold, now from the marks: every call on the
/// locked note is "no such note" with the app closed, and the hands-off
/// one is still hands-off. `meta` isn't read any more.
#[test]
fn moved_to_marks_the_locks_hold_and_meta_isnt_read() {
    let f = moved("moved");
    assert_eq!(ai_changes(&f), 3, "one per note in the lists, and Inner's unlock");
    let access = access_in(&f.conn).unwrap();
    assert!(!access.visible(f.secret));
    // Under the locked diary, Inner has the unlock the move gave it, but
    // a lock holds everything under it (lock-holds-below.md, 2026-12-23):
    // hidden while the diary is locked (it read open before).
    assert!(!access.visible(inner_of(&f)));
    assert!(access.visible(f.scales));
    assert_eq!(ids_in(&f.conn, List::HandsOff).unwrap(), [f.scales]);
    let e = direct(&f, "read_note", json!({ "id_or_slug": f.secret_slug })).unwrap_err();
    assert!(!e.contains(SECRET), "{e}");
    assert_clean(&f, "a search", &direct(&f, "search", json!({ "query": SECRET })).unwrap());
    // The old list emptied by hand: still locked, and an unreadable one
    // isn't read either.
    f.conn.execute("UPDATE meta SET value = 'not json' WHERE key = ?", params![LOCKED_KEY]).unwrap();
    assert!(!access_in(&f.conn).unwrap().visible(f.secret));
    // A second launch: nothing more.
    assert_eq!(move_lists_in(&f.conn), Ok(None));
    assert_eq!(ai_changes(&f), 3);
}

/// Moved: setting goes to the marks, synced, and never lowers a level.
#[test]
fn moved_a_lock_set_here_syncs_and_hands_off_never_lowers_it() {
    let f = moved("moved-set");
    let n = ai_changes(&f);
    // Hands-off on the locked note: still locked, nothing sent.
    set_in(&f.conn, List::HandsOff, &[f.secret], true).unwrap();
    assert!(!access_in(&f.conn).unwrap().visible(f.secret));
    // Out of hands-off, where it isn't: still locked.
    set_in(&f.conn, List::HandsOff, &[f.secret], false).unwrap();
    assert!(!access_in(&f.conn).unwrap().visible(f.secret));
    assert_eq!(ai_changes(&f), n, "neither changed anything");
    // Unlocked: open, and sent.
    assert!(!set_in(&f.conn, List::Locked, &[f.secret], false).unwrap());
    assert!(access_in(&f.conn).unwrap().visible(f.secret));
    assert_eq!(ai_changes(&f), n + 1);
    // Locked again: closed, and the chats are cut as before.
    assert!(set_in(&f.conn, List::Locked, &[f.secret], true).unwrap());
    assert!(!access_in(&f.conn).unwrap().visible(f.secret));
    // A new note under it (`lock_new_in`): a mark too.
    lock_new_in(&f.conn, &[f.scales]).unwrap();
    // The diary, Scales, and Inner: its unlock from the move doesn't open
    // it under the locked diary (lock-holds-below.md; it was 2 before).
    assert_eq!(ids_in(&f.conn, List::Locked).unwrap().len(), 3);
    assert_eq!(ai_changes(&f), n + 3);
    assert!(set_in(&f.conn, List::Locked, &[DocId(9999)], true).is_err(), "not saved: an error");
}

/// Moved: marks that can't be read refuse every call, never "nothing
/// locked".
#[test]
fn moved_marks_that_cant_be_read_refuse_every_call() {
    let f = moved("moved-unreadable");
    f.conn.execute_batch("DROP TABLE ai_marks").unwrap();
    for tool in ["list_notes", "search"] {
        assert_eq!(direct(&f, tool, json!({ "query": "x" })).unwrap_err(), UNREADABLE, "{tool}");
    }
}

/// Wired at launch, before the app starts.
#[test]
fn the_lists_move_at_launch() {
    let main = include_str!("../main.rs");
    let launch = &main[main.find("fn main()").unwrap()..];
    let at = launch.find("ai_lock::move_lists_at_start(").expect("launch moves them");
    assert!(at < launch.find("gpui_platform::application()").unwrap());
}

/// Moved: a note made under the locked diary later, with no marks of its
/// own, reads as locked like the diary (0a §3, the read rule). Locked on its own, it gets a lock
/// of its own, which cuts nothing (the AI couldn't read it) and stays
/// when the diary is opened. Unlocked by hand, under a locked diary too,
/// it's open.
#[test]
fn moved_a_note_locked_by_the_one_above_can_be_locked_and_opened_on_its_own() {
    let f = moved("moved-inherited");
    let inner = made_after_the_move(&f);
    let n = ai_changes(&f);
    assert!(!access_in(&f.conn).unwrap().visible(inner), "locked, like the diary");
    assert!(!set_in(&f.conn, List::Locked, &[inner], true).unwrap(), "unreadable already: nothing cut");
    assert_eq!(ai_changes(&f), n + 1, "but a lock of its own");
    set_in(&f.conn, List::Locked, &[f.secret], false).unwrap();
    assert!(access_in(&f.conn).unwrap().visible(f.secret));
    assert!(!access_in(&f.conn).unwrap().visible(inner), "its own lock stays");
    set_in(&f.conn, List::Locked, &[f.secret], true).unwrap();
    set_in(&f.conn, List::Locked, &[inner], false).unwrap();
    // Its own lock goes, but the diary holds it (lock-holds-below.md;
    // before, this opened it under the locked diary).
    assert!(!access_in(&f.conn).unwrap().visible(inner), "still held by the locked diary");
    assert!(!access_in(&f.conn).unwrap().visible(f.secret));
    set_in(&f.conn, List::Locked, &[f.secret], false).unwrap();
    assert!(access_in(&f.conn).unwrap().visible(inner), "open once the diary is");
}

/// Moved: a note made later under the diary, locked only by it: an
/// unlock of it alone writes nothing (a mark there would sync and change
/// nothing, lock-holds-below.md), and it stays locked with the diary.
/// Before, it opened with an unlock of its own.
#[test]
fn moved_a_note_locked_only_by_the_one_above_isnt_opened_alone() {
    let f = moved("moved-open-inherited");
    let inner = made_after_the_move(&f);
    let n = ai_changes(&f);
    set_in(&f.conn, List::Locked, &[inner], false).unwrap();
    assert!(!access_in(&f.conn).unwrap().visible(inner));
    assert!(!access_in(&f.conn).unwrap().visible(f.secret));
    assert_eq!(ai_changes(&f), n, "nothing written");
}

/// Deleted and restored from Deleted Notes, a locked note is still locked
/// and a hands-off one still hands-off, to every AI call: the marks are
/// by uid, and a restore keeps the uid.
#[test]
fn a_restored_note_keeps_its_lock_and_hands_off() {
    let f = moved("restore-locks");
    // As the app opens its library: the change log on, so a delete leaves
    // a tombstone (`persistence::open`).
    learning_skills_store::log::enable_sync(&f.conn, None).unwrap();
    let uid_of = |id| super::uid_of(&f.conn, id).unwrap();
    let (secret_uid, scales_uid) = (uid_of(f.secret), uid_of(f.scales));
    let mut lib = crate::persistence::read_library(&f.conn).unwrap();
    let scales_slug = lib.slug(f.scales).unwrap().to_string();
    lib.remove(f.secret);
    lib.remove(f.scales);
    crate::persistence::save_changes_in(&f.conn, &mut lib, 400).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    for u in [&secret_uid, &scales_uid] {
        learning_skills_store::trash::restore(&f.conn, u, now).unwrap();
    }
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    let (secret, scales) = (lib.id_for_slug(&f.secret_slug).unwrap(), lib.id_for_slug(&scales_slug).unwrap());
    assert_eq!((uid_of(secret), uid_of(scales)), (secret_uid.clone(), scales_uid.clone()), "the same notes");
    let access = access_in(&f.conn).unwrap();
    assert!(!access.visible(secret), "still locked");
    assert_eq!(ids_in(&f.conn, List::HandsOff).unwrap(), [scales], "still hands-off");
    let e = direct(&f, "read_note", json!({ "id_or_slug": f.secret_slug })).unwrap_err();
    assert!(!e.contains(SECRET), "{e}");
}

/// Piano › Scales, Scales hands-off by hand; "Lock This and Everything
/// Under It" on Piano, then "Unlock This and Everything Under It". The
/// lock raises Scales to locked; the unlock puts its own hands-off back,
/// and Piano is open again (the owner's yes, unlock-restores-hands-off.md;
/// this replaces the pin of the old behaviour, where Scales ended open).
#[test]
fn lock_all_then_unlock_all_puts_a_hands_off_child_back() {
    use learning_skills_store::ai_marks::{AiLevel, ai_level_in, own_level_in};
    let f = moved("lock-all-hands-off");
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    let piano = lib.parent(f.scales).unwrap();
    let (p, c) = (super::uid_of(&f.conn, piano).unwrap(), super::uid_of(&f.conn, f.scales).unwrap());
    let levels = || {
        let l = |u: &str| (own_level_in(&f.conn, u).unwrap(), ai_level_in(&f.conn, u).unwrap());
        (l(&p), l(&c))
    };
    assert_eq!(levels(), ((AiLevel::None, AiLevel::None), (AiLevel::HandsOff, AiLevel::HandsOff)));
    crate::ai_lock_ui::toggle_subtree_in(&f.conn, &lib, piano).unwrap();
    assert_eq!(levels(), ((AiLevel::Locked, AiLevel::Locked), (AiLevel::Locked, AiLevel::Locked)));
    crate::ai_lock_ui::toggle_subtree_in(&f.conn, &lib, piano).unwrap();
    assert_eq!(levels(), ((AiLevel::None, AiLevel::None), (AiLevel::HandsOff, AiLevel::HandsOff)), "hands-off again, not open");
}

/// Scales gains a link to the diary in a table cell, one in a callout,
/// and the diary's title typed out as `[[…]]`: every form the Markdown
/// writer escapes or drops. Each says "drill", so search finds its block.
fn planted(name: &str) -> Fixture {
    use learning_skills_core::{Block, BlockId, BlockKind, RichText};
    let f = fixture(name);
    let mut lib = crate::persistence::read_library(&f.conn).unwrap();
    let slug = f.secret_slug.clone();
    let url = learning_skills_core::links::NoteLink::parse_target(&slug).url();
    let mut more = markdown::from_markdown(&format!("| drill | b |\n|---|---|\n| [[{slug}|{SECRET} cell]] | x |\n"));
    let mut typed = Block::new(BlockId(0x5e1), BlockKind::Text);
    typed.text = RichText::plain(format!("drill typed [[{SECRET} diary]] out"));
    let mut callout = Block::new(BlockId(0x5e2), BlockKind::Callout);
    callout.text = RichText::plain(format!("drill {SECRET} diary"));
    let n = callout.text.text.len();
    callout.text.update_marks(6..n, |m| m.link = Some(url.clone()));
    more.push(typed);
    more.push(callout);
    for (i, b) in more.iter_mut().enumerate() {
        b.id = BlockId(0x5e00 + i as u64);
    }
    lib.get_mut(f.scales).unwrap().blocks.extend(more);
    crate::persistence::save_changes_in(&f.conn, &mut lib, 200).unwrap();
    f
}

/// Every channel that hands the AI a note as Markdown, with a link to the
/// locked diary in a cell, a callout and typed out: none shows its title
/// or slug. (A new channel belongs here.)
#[test]
fn a_locked_link_in_a_cell_a_callout_or_typed_out_reaches_no_channel() {
    let f = planted("planted");
    let scales = f.scales.0.to_string();
    // Unlocked, the planted forms do show it (the test can fail).
    set_locked_in(&f.conn, &[f.secret], false).unwrap();
    let open = direct(&f, "read_note", json!({ "id_or_slug": scales })).unwrap();
    assert!(open.contains(&format!("{SECRET} cell")) && open.contains(&format!("{SECRET} diary")), "{open}");
    set_locked_in(&f.conn, &[f.secret], true).unwrap();
    let read = direct(&f, "read_note", json!({ "id_or_slug": scales })).unwrap();
    assert_clean(&f, "read_note", &read);
    assert!(read.contains("drill typed [[link not shown "), "{read}");
    assert_clean(&f, "read_note's blocks", &direct(&f, "read_note", json!({ "id_or_slug": scales, "blocks": true })).unwrap());
    let found = direct(&f, "search", json!({ "query": "drill" })).unwrap();
    assert!(found.contains("drill typed"), "the blocks are there: {found}");
    assert_clean(&f, "search's blocks", &found);
    let access = access_in(&f.conn).unwrap();
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    match open_note(&lib, Some(f.scales), &access) {
        OpenNote::Shown { markdown, .. } => assert_clean(&f, "the prompt's note (and Ask About This Note)", &markdown),
        other => panic!("{other:?}"),
    }
}

/// Written back as read, the planted cell and typed text come back as
/// they were, ids and all: a read and a write lose nothing. (The callout
/// is left out: no Markdown write keeps a callout, locked links or not.)
#[test]
fn a_planted_note_written_back_as_read_keeps_its_links() {
    let f = planted("planted-back");
    let scales = f.scales.0.to_string();
    let not_callout = |bs: Vec<learning_skills_core::Block>| bs.into_iter().filter(|b| !matches!(b.kind, learning_skills_core::BlockKind::Callout | learning_skills_core::BlockKind::Quote)).collect::<Vec<_>>();
    let before = not_callout(crate::persistence::read_library(&f.conn).unwrap().get(f.scales).unwrap().blocks.clone());
    let read: Value = serde_json::from_str(&direct(&f, "read_note", json!({ "id_or_slug": scales })).unwrap()).unwrap();
    let note: Value = serde_json::from_str(read[0]["text"].as_str().unwrap()).unwrap();
    let md = note["markdown"].as_str().unwrap();
    assert_clean(&f, "the read", md);
    direct(&f, "write_note", json!({ "id_or_slug": scales, "markdown": md })).unwrap();
    let after = not_callout(crate::persistence::read_library(&f.conn).unwrap().get(f.scales).unwrap().blocks.clone());
    assert_eq!(after, before, "{md}");
}

// ---- Unlocking puts "AI Hands Off" back (unlock-restores-hands-off.md) ----

/// Piano › (Scales, Zebrafish diary › Inner), Scales hands-off by hand:
/// "Lock This and Everything Under It" on Piano, then "Unlock This and
/// Everything Under It". Scales is hands-off again; Piano open; and the
/// diary, locked by hand before, open (it was open before its own lock).
#[test]
fn lock_all_then_unlock_all_puts_hands_off_back() {
    use learning_skills_store::ai_marks::{AiLevel, ai_level_in};
    let f = moved("unlock-restores");
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    let piano = lib.parent(f.scales).unwrap();
    let uid = |id| super::uid_of(&f.conn, id).unwrap();
    let read = |id| ai_level_in(&f.conn, &uid(id)).unwrap();
    assert_eq!((read(piano), read(f.scales)), (AiLevel::None, AiLevel::HandsOff));
    crate::ai_lock_ui::toggle_subtree_in(&f.conn, &lib, piano).unwrap();
    assert_eq!((read(piano), read(f.scales), read(f.secret)), (AiLevel::Locked, AiLevel::Locked, AiLevel::Locked));
    crate::ai_lock_ui::toggle_subtree_in(&f.conn, &lib, piano).unwrap();
    assert_eq!((read(piano), read(f.scales), read(f.secret)), (AiLevel::None, AiLevel::HandsOff, AiLevel::None));
    assert_eq!(ids_in(&f.conn, List::HandsOff).unwrap(), [f.scales], "the AI sees it as hands-off again");
}

/// One note: Hands Off, then Lock from AI, then Unlock for AI: Hands Off.
/// A note locked only from above, unlocked by hand: open, as today.
#[test]
fn a_single_unlock_puts_hands_off_back_and_an_inherited_one_stays_held() {
    use learning_skills_store::ai_marks::{AiLevel, ai_level_in};
    let f = moved("unlock-one");
    let uid = |id| super::uid_of(&f.conn, id).unwrap();
    let read = |id| ai_level_in(&f.conn, &uid(id)).unwrap();
    set_locked_in(&f.conn, &[f.scales], true).unwrap();
    assert_eq!(read(f.scales), AiLevel::Locked);
    set_locked_in(&f.conn, &[f.scales], false).unwrap();
    assert_eq!(read(f.scales), AiLevel::HandsOff);
    // Inner, locked and unlocked on its own: its own level is open again,
    // but the diary holds it (lock-holds-below.md; it read open before).
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    let inner = lib.children(f.secret)[0];
    set_locked_in(&f.conn, &[inner], true).unwrap();
    set_locked_in(&f.conn, &[inner], false).unwrap();
    assert_eq!(learning_skills_store::ai_marks::levels_in(&f.conn).unwrap().own(&uid(inner)), Some(AiLevel::None));
    assert_eq!(read(inner), AiLevel::Locked);
}

// Hands Off holds everything under it (lock-holds-below.md, tests 17,
// 20, 21): through the access the Mac builds from the marks.

/// Scales (hands-off, `moved`) › Child, with no marks: hands-off too.
fn under_hands_off(f: &Fixture) -> DocId {
    let mut lib = crate::persistence::read_library(&f.conn).unwrap();
    let id = lib.create_note("SYNC TEST child", Some(f.scales)).unwrap();
    lib.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown("one paragraph");
    crate::persistence::save_changes_in(&f.conn, &mut lib, 300).unwrap();
    id
}

fn body(f: &Fixture, id: DocId) -> String {
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    learning_skills_core::format::markdown::to_markdown(lib.get(id).unwrap())
}

/// The refusal: today's Hands Off words, for the note named, never the
/// note above it.
fn refused_as_hands_off(e: &str) {
    assert!(e.contains("\u{201C}SYNC TEST child\u{201D} is hands-off: the assistant can read it but not change it."), "{e}");
    assert!(!e.contains("Scales"), "the note holding it isn't named: {e}");
}

/// 17. Every write tool family on a child of a Hands Off note: refused,
/// with today's words, nothing changed.
#[test]
fn every_write_on_a_child_of_a_hands_off_note_is_refused() {
    let f = moved("hands-off-child-writes");
    let child = under_hands_off(&f);
    let before = body(&f, child);
    let c = child.0.to_string();
    let block = crate::persistence::read_library(&f.conn).unwrap().get(child).unwrap().blocks[0].id.0.to_string();
    for (tool, args) in [
        ("write_note", json!({ "id_or_slug": c, "markdown": "replaced" })),
        ("replace_block", json!({ "id_or_slug": c, "block_id": block, "markdown": "replaced" })),
        ("insert_after_block", json!({ "id_or_slug": c, "block_id": block, "markdown": "added" })),
        ("append_to_note", json!({ "id_or_slug": c, "markdown": "added" })),
        ("add_svg", json!({ "note": child.0, "svg": "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>" })),
        ("add_page", json!({ "note": child.0, "title": "T", "html": "<!DOCTYPE html><title>T</title></html>" })),
        ("run_command", json!({ "id": "note.rename", "args": { "note": c, "title": "Renamed" } })),
    ] {
        refused_as_hands_off(&direct(&f, tool, args).expect_err(tool));
    }
    assert_eq!(body(&f, child), before, "nothing changed");
    // It still reads as usual.
    assert!(direct(&f, "read_note", json!({ "id_or_slug": c })).is_ok());
}

/// 20. The AI's new note under a Hands Off child: refused with the same
/// words.
#[test]
fn a_new_note_under_a_hands_off_branch_is_refused() {
    let f = moved("hands-off-create");
    let child = under_hands_off(&f);
    let n = crate::persistence::read_library(&f.conn).unwrap().len();
    refused_as_hands_off(&direct(&f, "create_note", json!({ "title": "SYNC TEST new", "parent": child.0.to_string() })).unwrap_err());
    assert_eq!(crate::persistence::read_library(&f.conn).unwrap().len(), n);
}

/// 21. The AI's move of a note out of the branch, or of another note in:
/// refused; his own move of the same note goes through.
#[test]
fn the_ais_moves_into_or_out_of_a_hands_off_branch_are_refused_and_his_arent() {
    let f = moved("hands-off-move");
    let child = under_hands_off(&f);
    let out = direct(&f, "run_command", json!({ "id": "note.move", "args": { "note": child.0.to_string() } })).unwrap_err();
    refused_as_hands_off(&out);
    let mut lib = crate::persistence::read_library(&f.conn).unwrap();
    let other = lib.create_note("SYNC TEST other", None).unwrap();
    crate::persistence::save_changes_in(&f.conn, &mut lib, 400).unwrap();
    let into = direct(&f, "run_command", json!({ "id": "note.move", "args": { "note": other.0.to_string(), "parent": child.0.to_string() } })).unwrap_err();
    refused_as_hands_off(&into);
    let lib = crate::persistence::read_library(&f.conn).unwrap();
    assert_eq!(lib.parent(child), Some(f.scales), "not moved");
    // His own move: through.
    let mut lib = lib;
    assert!(lib.move_doc(child, None, 0));
    crate::persistence::save_changes_in(&f.conn, &mut lib, 500).unwrap();
    assert_eq!(crate::persistence::read_library(&f.conn).unwrap().parent(child), None);
    assert!(!ids_in(&f.conn, List::HandsOff).unwrap().contains(&child), "out of the branch, it's open");
}

// Do 3: the first launch with the rule (tests 6, 7, 18).

/// A chat that read a note, saved to the fixture's library.
fn a_chat_read(f: &Fixture, words: &str) -> i64 {
    chat_lines(f, None, &[words])
}

/// Chat `id` (or a new one) saved with `lines`.
fn chat_lines(f: &Fixture, id: Option<i64>, lines: &[&str]) -> i64 {
    use learning_skills_store::chat::{ChatLine, save_chat_in};
    let mut c = crate::persistence::open_at(&f.dir.join("library.db")).unwrap();
    let lines: Vec<ChatLine> = lines.iter().map(|l| ChatLine::new("assistant", l)).collect();
    save_chat_in(&mut c, id, "SYNC TEST chat", &lines, 1).unwrap()
}

fn cut_of(f: &Fixture, chat: i64) -> usize {
    learning_skills_store::chat::chat_cut_in(&f.conn, chat)
}

/// The library as the rule before left it: moved, and the key unset, as
/// an older build leaves it.
fn before_the_rule(name: &str) -> Fixture {
    let f = moved(name);
    learning_skills_store::write_meta_in(&f.conn, READ_RULE_KEY, "").unwrap();
    f
}

/// 6. Inner (opened by the move under the locked diary) reads Locked now:
/// the chat that read it is cut once, the line names it, the key is "2",
/// and the next launch cuts nothing.
#[test]
fn the_first_launch_cuts_once_for_a_note_newly_locked() {
    let f = before_the_rule("rule-first");
    let chat = a_chat_read(&f, "Inner says hello");
    assert_eq!(cut_of(&f, chat), 0);
    assert!(read_rule_cut_in(&f.conn).unwrap());
    assert_eq!(cut_of(&f, chat), 1, "cut");
    assert_eq!(learning_skills_store::read_meta_in(&f.conn, READ_RULE_KEY).as_deref(), Some("2"));
    assert_eq!(
        take_read_rule_notice(&f.conn).as_deref(),
        Some("\u{201C}Inner\u{201D} is now locked from AI, because the note above it is.")
    );
    assert_eq!(take_read_rule_notice(&f.conn), None, "said once");
    chat_lines(&f, Some(chat), &["Inner says hello", "later"]);
    assert!(!read_rule_cut_in(&f.conn).unwrap(), "the second launch");
    assert_eq!(cut_of(&f, chat), 1, "not cut again");
}

/// 6, the other half: nothing reads Locked that didn't (Inner given a
/// lock of its own first): nothing cut, nothing said, the key set.
#[test]
fn the_first_launch_with_nothing_newly_locked_cuts_nothing() {
    let f = before_the_rule("rule-nothing");
    set_in(&f.conn, List::Locked, &[inner_of(&f)], true).unwrap();
    let chat = a_chat_read(&f, "about the piano");
    let cut = cut_of(&f, chat);
    assert!(!read_rule_cut_in(&f.conn).unwrap());
    assert_eq!(cut_of(&f, chat), cut);
    assert_eq!(take_read_rule_notice(&f.conn), None);
    assert_eq!(learning_skills_store::read_meta_in(&f.conn, READ_RULE_KEY).as_deref(), Some("2"));
}

/// 7. Marks that can't be read at the first launch: every chat is cut,
/// and it's said.
#[test]
fn the_first_launch_with_unreadable_marks_cuts_and_says_so() {
    let f = before_the_rule("rule-unreadable");
    set_in(&f.conn, List::Locked, &[inner_of(&f)], true).unwrap();
    let chat = a_chat_read(&f, "about the piano");
    f.conn.execute("DROP TABLE ai_marks", []).unwrap();
    assert!(read_rule_cut_in(&f.conn).unwrap());
    assert_eq!(cut_of(&f, chat), 1);
    assert_eq!(take_read_rule_notice(&f.conn).as_deref(), Some(READ_RULE_UNREADABLE));
}

/// 18. A note newly Hands Off (under hands-off Scales, opened before by
/// nothing) and read in a chat: no cut, nothing said.
#[test]
fn the_first_launch_with_a_note_newly_hands_off_cuts_nothing() {
    let f = before_the_rule("rule-hands-off");
    set_in(&f.conn, List::Locked, &[inner_of(&f)], true).unwrap();
    under_hands_off(&f);
    let chat = a_chat_read(&f, "SYNC TEST child: one paragraph");
    assert!(!read_rule_cut_in(&f.conn).unwrap());
    assert_eq!(cut_of(&f, chat), 0);
    assert_eq!(take_read_rule_notice(&f.conn), None);
}

/// lock-rule-followups.md part 2: the check's transaction fails (a
/// library open read-only): the key isn't written, the line is left,
/// the chats from before are paused. The next launch's check succeeds:
/// cut, the key, nothing paused.
#[test]
fn a_check_that_cant_be_saved_is_said_and_tried_again() {
    let f = before_the_rule("rule-unsaved");
    let chat = a_chat_read(&f, "Inner says hello");
    let ro = rusqlite::Connection::open_with_flags(f.dir.join("library.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    crate::ai_lock_ui::read_rule_at_start_in(&ro);
    assert_eq!(learning_skills_store::read_meta_in(&f.conn, READ_RULE_KEY).as_deref(), Some(""), "not written");
    assert_eq!(cut_of(&f, chat), 0);
    assert!(chat_paused(Some(chat)) && !chat_paused(None) && !chat_paused(Some(chat + 1)));
    assert_eq!(take_read_rule_notice(&f.conn).as_deref(), Some(READ_RULE_UNSAVED));
    assert_eq!(take_read_rule_notice(&f.conn), None, "said once");
    assert!(chat_paused(Some(chat)), "paused all launch");
    // The next launch.
    forget_failed_check();
    crate::ai_lock_ui::read_rule_at_start_in(&f.conn);
    assert_eq!(cut_of(&f, chat), 1);
    assert_eq!(learning_skills_store::read_meta_in(&f.conn, READ_RULE_KEY).as_deref(), Some("2"));
    assert!(!chat_paused(Some(chat)), "a check that succeeds pauses nothing");
}
