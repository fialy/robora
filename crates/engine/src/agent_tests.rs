//! 0a §8: `Engine::agent()` obeys the synced AI levels (tests 1, 2, 7, 8).

use super::*;
use crate::blocks_tests::engine;
use learning_skills_store::ai_marks::{AiLevel, set_ai_level_in};

/// A word only the locked note has, in its title and body.
const SECRET: &str = "Zebrafish";

struct Fixture {
    e: Engine,
    scales: String,
    secret: String,
    secret_slug: String,
}

/// Piano › (Scales, Zebrafish diary); Scales links to the diary. The
/// diary is locked as a pulled mark would lock it.
fn fixture(name: &str) -> Fixture {
    let e = engine(name);
    let piano = e.create_note(None, "Piano".into()).unwrap();
    let scales = e.create_note(Some(piano.clone()), "Scales".into()).unwrap();
    let secret = e.create_note(Some(piano), format!("{SECRET} diary")).unwrap();
    e.set_markdown(secret.clone(), format!("The {SECRET} lives here.")).unwrap();
    let secret_slug = e.note(secret.clone()).unwrap().slug;
    e.set_markdown(scales.clone(), format!("Practice daily, see [[{secret_slug}]].")).unwrap();
    level(&e, &secret, AiLevel::Locked);
    Fixture { e, scales, secret, secret_slug }
}

fn level(e: &Engine, uid: &str, l: AiLevel) {
    let s = e.state.lock().unwrap();
    set_ai_level_in(&s.conn, uid, l).unwrap();
}

/// The error a call gave, as said (none: it worked).
fn err<T>(r: Result<T, EngineError>) -> Option<String> {
    r.err().map(|e| e.to_string())
}

const NO_SUCH: Option<&str> = Some("no such note");

fn clean(what: &str, text: &str) {
    assert!(!text.contains(SECRET), "{what}: {text}");
}

#[test]
fn the_fixture_shows_the_secret_when_nothing_is_locked() {
    let f = fixture("agent-open");
    level(&f.e, &f.secret, AiLevel::None);
    assert!(f.e.agent().read_note(f.secret.clone()).unwrap().markdown.contains(SECRET));
    assert!(f.e.agent().search(SECRET.into()).unwrap().iter().any(|r| r.uid == f.secret));
}

/// §8.1: a locked note is "no such note" to every read, and a link to it
/// reads `[[locked note N]]`.
#[test]
fn a_locked_note_never_appears_in_a_read() {
    let f = fixture("agent-locked");
    let a = f.e.agent();
    assert_eq!(err(a.read_note(f.secret.clone())).as_deref(), NO_SUCH);
    assert_eq!(err(a.backlinks(f.secret.clone())).as_deref(), NO_SUCH);
    let list = a.list_notes().unwrap();
    assert!(list.iter().all(|r| r.uid != f.secret));
    for r in &list {
        clean("a listed title", &r.title);
    }
    assert!(a.search(SECRET.into()).unwrap().is_empty(), "no hit, no count");
    let scales = a.read_note(f.scales.clone()).unwrap();
    clean("a note linking to it", &scales.markdown);
    assert!(!scales.markdown.contains(&f.secret_slug), "{}", scales.markdown);
    assert!(scales.markdown.contains("[[link not shown 1]]"), "{}", scales.markdown);
    // The same link, the same number.
    assert!(a.read_note(f.scales.clone()).unwrap().markdown.contains("[[link not shown 1]]"));
}

/// A note under a locked one is hidden, its own unlock aside: a lock
/// holds everything under it (lock-holds-below.md, 2026-12-23; before,
/// an opened one listed with no parent). Backlinks from a locked note are
/// left out, and a backlink line names no locked note.
#[test]
fn around_a_locked_note() {
    let f = fixture("agent-around");
    let child = f.e.create_note(Some(f.secret.clone()), "Inner".into()).unwrap();
    // Made under the locked diary, it's locked too (§3); opened again
    // here, to stand for a note that was there before the lock.
    level(&f.e, &child, AiLevel::None);
    let target = f.e.create_note(None, "Target".into()).unwrap();
    let t_slug = f.e.note(target.clone()).unwrap().slug;
    f.e.set_markdown(f.secret.clone(), format!("{SECRET} links [[{t_slug}]]")).unwrap();
    f.e.set_markdown(f.scales.clone(), format!("[[{t_slug}]] and [[{}]]", f.secret_slug)).unwrap();
    let a = f.e.agent();
    let list = a.list_notes().unwrap();
    let row = |uid: &str| list.iter().find(|r| r.uid == uid).unwrap().clone();
    // Piano › [locked diary] › Inner: held by the diary, not listed.
    assert!(list.iter().all(|r| r.uid != child), "held by the locked diary");
    assert!(row(&f.scales).parent_uid.is_some());
    // A locked root: its child is hidden, opened or not.
    level(&f.e, &f.scales, AiLevel::None);
    let root_secret = f.e.create_note(None, "SYNC TEST hidden root".into()).unwrap();
    let under = f.e.create_note(Some(root_secret.clone()), "SYNC TEST under".into()).unwrap();
    level(&f.e, &root_secret, AiLevel::Locked);
    assert!(a.list_notes().unwrap().iter().all(|r| r.uid != under), "a note with no marks under a locked one is hidden");
    level(&f.e, &under, AiLevel::None);
    assert!(a.list_notes().unwrap().iter().all(|r| r.uid != under), "its own unlock doesn't open it under the lock");
    let piano = a.list_notes().unwrap().into_iter().find(|r| r.title == "Piano").unwrap();
    assert!(piano.has_children, "Scales is still under it");
    let back = a.backlinks(target).unwrap();
    assert_eq!(back.iter().map(|b| b.uid.as_str()).collect::<Vec<_>>(), [f.scales.as_str()]);
    for b in &back {
        clean("a backlink line", &b.line);
    }
    assert!(back[0].line.contains("a link not shown"), "{}", back[0].line);
}

/// §8.2: a hands-off note is read as usual.
#[test]
fn a_hands_off_note_is_read() {
    let f = fixture("agent-hands-off");
    level(&f.e, &f.scales, AiLevel::HandsOff);
    assert_eq!(f.e.agent().read_note(f.scales.clone()).unwrap().title, "Scales");
}

/// §8.8: the open note, locked: only the words, no title, text or
/// selection. Shown: with its links redacted, selection too.
#[test]
fn the_open_note() {
    let f = fixture("agent-current");
    let a = f.e.agent();
    let locked = a.current_note(Some(f.secret.clone()), Some(format!("{SECRET} selected"))).unwrap();
    assert_eq!(locked, CurrentNote::Locked { said: LOCKED_OPEN.into() });
    clean("the locked open note", &format!("{locked:?}"));
    assert_eq!(a.current_note(None, None).unwrap(), CurrentNote::None);
    match a.current_note(Some(f.scales.clone()), Some(format!("see [[{}]]", f.secret_slug))).unwrap() {
        CurrentNote::Shown { note, selection } => {
            assert_eq!(note.title, "Scales");
            clean("the open note", &note.markdown);
            assert_eq!(selection.as_deref(), Some("see [[link not shown 1]]"));
        }
        other => panic!("{other:?}"),
    }
}

/// Locks that can't be read refuse every read, never "nothing locked".
#[test]
fn locks_that_cant_be_read_refuse_every_read() {
    let f = fixture("agent-unreadable");
    f.e.state.lock().unwrap().conn.execute_batch("DROP TABLE ai_marks").unwrap();
    let a = f.e.agent();
    let bad = Some(UNREADABLE);
    assert_eq!(err(a.read_note(f.scales.clone())).as_deref(), bad);
    assert_eq!(err(a.list_notes()).as_deref(), bad);
    assert_eq!(err(a.search("x".into())).as_deref(), bad);
    assert_eq!(err(a.backlinks(f.scales.clone())).as_deref(), bad);
    assert_eq!(err(a.current_note(Some(f.scales.clone()), None)).as_deref(), bad);
}

/// A trust level that can't be read refuses too.
#[test]
fn a_trust_that_cant_be_read_refuses() {
    let f = fixture("agent-trust");
    learning_skills_store::write_meta_in(&f.e.state.lock().unwrap().conn, TRUST_KEY, "anything").unwrap();
    assert_eq!(err(f.e.agent().list_notes()).as_deref(), Some(UNREADABLE));
}

/// §8.7: `agent()` has no call that changes a level; its calls, pinned.
#[test]
fn agent_has_only_these_calls() {
    let src = include_str!("agent.rs");
    let body = &src[src.find("impl Agent<'_> {").unwrap()..src.find("#[cfg(test)]").unwrap()];
    let calls: Vec<&str> = body.lines().filter_map(|l| l.trim().strip_prefix("pub fn ")).map(|l| l.split('(').next().unwrap()).collect();
    assert_eq!(calls, ["read_note", "list_notes", "search", "backlinks", "create_note", "add_child", "write_note", "append_to_note", "current_note"]);
    assert!(!src.contains("set_ai_level_in"), "no setter");
}

fn trust(e: &Engine, t: &str) {
    learning_skills_store::write_meta_in(&e.state.lock().unwrap().conn, TRUST_KEY, t).unwrap();
}

fn body(e: &Engine, uid: &str) -> String {
    e.markdown(uid.into()).unwrap()
}

/// Writes with edits allowed (the default): they go, a link to a locked
/// note written back as `[[locked note 1]]` is the real link again, and
/// one the AI wasn't shown is refused.
#[test]
fn writes_go_and_keep_links_to_a_locked_note() {
    let f = fixture("agent-write");
    let a = f.e.agent();
    let shown = a.read_note(f.scales.clone()).unwrap().markdown;
    a.write_note(f.scales.clone(), format!("{shown}\n\nAnd arpeggios.")).unwrap();
    let now = body(&f.e, &f.scales);
    assert!(now.contains(&f.secret_slug) && now.contains("arpeggios"), "{now}");
    a.append_to_note(f.scales.clone(), "SYNC TEST added".into()).unwrap();
    assert!(body(&f.e, &f.scales).trim_end().ends_with("SYNC TEST added"), "{}", body(&f.e, &f.scales));
    assert!(body(&f.e, &f.scales).contains(&f.secret_slug), "what was there stays");
    let e = err(a.write_note(f.scales.clone(), "see [[locked note 7]]".into())).unwrap();
    assert!(e.contains("isn't a link this chat was shown"), "{e}");
    let top = a.create_note("SYNC TEST top".into()).unwrap();
    let child = a.add_child(top.clone(), "SYNC TEST child".into()).unwrap();
    assert_eq!(f.e.note(child).unwrap().title, "SYNC TEST child");
}

/// §8.1 for writes: a locked note, or a new one under it, is "no such
/// note", and nothing changes.
#[test]
fn a_locked_note_cant_be_written_or_added_under() {
    let f = fixture("agent-write-locked");
    let a = f.e.agent();
    let before = body(&f.e, &f.secret);
    assert_eq!(err(a.write_note(f.secret.clone(), "gone".into())).as_deref(), NO_SUCH);
    assert_eq!(err(a.append_to_note(f.secret.clone(), "more".into())).as_deref(), NO_SUCH);
    assert_eq!(err(a.add_child(f.secret.clone(), "under".into())).as_deref(), NO_SUCH);
    assert_eq!(body(&f.e, &f.secret), before);
    assert!(f.e.tree().unwrap().iter().all(|r| r.title != "under"));
}

/// §8.2: a hands-off note's writes are refused with the Mac's words; its
/// read works.
#[test]
fn a_hands_off_note_cant_be_changed() {
    let f = fixture("agent-write-hands-off");
    level(&f.e, &f.scales, AiLevel::HandsOff);
    let a = f.e.agent();
    let before = body(&f.e, &f.scales);
    let said = format!("\u{201C}Scales\u{201D}{HANDS_OFF}");
    assert_eq!(err(a.write_note(f.scales.clone(), "x".into())), Some(said.clone()));
    assert_eq!(err(a.append_to_note(f.scales.clone(), "x".into())), Some(said.clone()));
    assert_eq!(err(a.add_child(f.scales.clone(), "x".into())), Some(said));
    assert_eq!(body(&f.e, &f.scales), before);
    assert!(a.read_note(f.scales.clone()).is_ok());
}

/// "Ask first": no one to ask here, so a change is refused in words the
/// person can act on; reads still work, per call.
#[test]
fn ask_first_refuses_each_change_and_reads_still_work() {
    let f = fixture("agent-ask");
    trust(&f.e, "ask");
    let a = f.e.agent();
    let before = body(&f.e, &f.scales);
    assert_eq!(
        err(a.write_note(f.scales.clone(), "x".into())).as_deref(),
        Some("On this device, the assistant asks before each change, and that can only be answered on the Mac. Nothing was changed.")
    );
    assert_eq!(err(a.append_to_note(f.scales.clone(), "x".into())).as_deref(), Some(ASK_ON_MAC));
    assert_eq!(err(a.create_note("x".into())).as_deref(), Some(ASK_ON_MAC));
    assert_eq!(body(&f.e, &f.scales), before);
    assert!(a.read_note(f.scales.clone()).is_ok());
    assert!(!a.list_notes().unwrap().is_empty());
}

/// Read-only trust: every change refused, reads go.
#[test]
fn read_only_refuses_every_change() {
    let f = fixture("agent-read-only");
    trust(&f.e, "read_only");
    let a = f.e.agent();
    assert_eq!(err(a.write_note(f.scales.clone(), "x".into())).as_deref(), Some(READ_ONLY));
    assert_eq!(err(a.add_child(f.scales.clone(), "x".into())).as_deref(), Some(READ_ONLY));
    assert!(a.read_note(f.scales.clone()).is_ok());
}

/// A note Markdown can't hold whole isn't written over; adding to it is
/// fine.
#[test]
fn a_note_markdown_cant_hold_is_only_added_to() {
    let f = fixture("agent-lossy");
    let a = f.e.agent();
    let id = f.e.state.lock().unwrap().id(&f.scales).unwrap();
    {
        let mut s = f.e.state.lock().unwrap();
        let d = s.lib.get_mut(id).unwrap();
        d.blocks[0].bg = Some(learning_skills_core::Color(0x00ff00));
        s.lib.mark_dirty(id);
        s.save().unwrap();
    }
    assert!(!f.e.can_edit_as_markdown(f.scales.clone()).unwrap(), "the fixture is lossy");
    assert!(err(a.write_note(f.scales.clone(), "x".into())).unwrap().contains("add to it instead"));
    a.append_to_note(f.scales.clone(), "SYNC TEST more".into()).unwrap();
    assert!(f.e.state.lock().unwrap().lib.get(id).unwrap().blocks[0].bg.is_some(), "kept");
}

fn block_ids(e: &Engine, uid: &str) -> Vec<u64> {
    let s = e.state.lock().unwrap();
    let mut out = Vec::new();
    fn walk(b: &[Block], out: &mut Vec<u64>) {
        for b in b {
            out.push(b.id.0);
            walk(&b.children, out);
        }
    }
    walk(&s.lib.get(s.id(uid).unwrap()).unwrap().blocks, &mut out);
    out
}

/// The reviewer's probe: the same text appended twice is two sets of new
/// blocks, every id distinct and random (the sync rules: new blocks get
/// random 63-bit ids), and both saved.
#[test]
fn appending_the_same_text_twice_gives_new_ids_each_time() {
    let f = fixture("agent-append-twice");
    let a = f.e.agent();
    for _ in 0..2 {
        a.append_to_note(f.scales.clone(), "SYNC TEST one\n\n- SYNC TEST two\n  - SYNC TEST nested".into()).unwrap();
    }
    let ids = block_ids(&f.e, &f.scales);
    let distinct: std::collections::HashSet<u64> = ids.iter().copied().collect();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}");
    assert!(ids.iter().all(|&i| i > 1 << 20), "random, not from_markdown's: {ids:?}");
    let stored = learning_skills_store::read_library(&f.e.state.lock().unwrap().conn).unwrap();
    let id = f.e.state.lock().unwrap().id(&f.scales).unwrap();
    assert_eq!(stored.get(id).unwrap().blocks.len(), 1 + 2 * 3, "both appends saved (a nested item is a block of its own)");
}

/// A write with two identical new paragraphs: distinct ids too.
#[test]
fn a_write_with_twin_paragraphs_gives_distinct_ids() {
    let f = fixture("agent-write-twins");
    f.e.agent().write_note(f.scales.clone(), "SYNC TEST same\n\nSYNC TEST same\n\nSYNC TEST same".into()).unwrap();
    let ids = block_ids(&f.e, &f.scales);
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), 3, "{ids:?}");
}

/// A save that fails leaves the note in memory as it was, and its next
/// write still works.
#[test]
fn a_save_that_fails_leaves_the_note_as_it_was() {
    let f = fixture("agent-save-fails");
    let a = f.e.agent();
    let before = (body(&f.e, &f.scales), block_ids(&f.e, &f.scales));
    f.e.state.lock().unwrap().conn.execute_batch("CREATE TRIGGER no_blocks BEFORE INSERT ON blocks BEGIN SELECT RAISE(ABORT, 'full'); END;").unwrap();
    assert!(a.append_to_note(f.scales.clone(), "SYNC TEST lost".into()).is_err());
    assert!(a.write_note(f.scales.clone(), "SYNC TEST lost too".into()).is_err());
    assert_eq!((body(&f.e, &f.scales), block_ids(&f.e, &f.scales)), before);
    f.e.state.lock().unwrap().conn.execute_batch("DROP TRIGGER no_blocks").unwrap();
    a.append_to_note(f.scales.clone(), "SYNC TEST kept".into()).unwrap();
    assert!(body(&f.e, &f.scales).contains("SYNC TEST kept"));
}

/// A note that links to a locked note with the locked note's title as
/// the link's words (every Mac picker link) is no hit for those words:
/// the AI sees "locked note" there, so its search does too. In a nested
/// block and a table cell as well. Its own words still find it.
#[test]
fn a_locked_notes_title_in_a_links_words_is_no_hit() {
    let e = engine("agent-link-words");
    let scales = e.create_note(None, "Scales".into()).unwrap();
    let secret = e.create_note(None, format!("{SECRET} diary")).unwrap();
    let slug = e.note(secret.clone()).unwrap().slug;
    e.set_markdown(scales.clone(), format!("Practice daily, see [[{slug}|{SECRET} diary]].\n\n- a list\n  - nested [[{slug}|{SECRET} nested]]\n\n| a | b |\n|---|---|\n| [[{slug}|{SECRET} cell]] | x |\n")).unwrap();
    level(&e, &secret, AiLevel::Locked);
    let a = e.agent();
    assert!(a.search(SECRET.into()).unwrap().is_empty(), "no hit, no count");
    assert!(a.search(format!("{SECRET} nested")).unwrap().is_empty());
    assert!(a.search(format!("{SECRET} cell")).unwrap().is_empty());
    assert_eq!(a.search("practice".into()).unwrap().len(), 1, "its own words still find it");
    // Unlocked again: found by those words.
    level(&e, &secret, AiLevel::None);
    assert_eq!(e.agent().search(SECRET.into()).unwrap().iter().filter(|r| r.uid == scales).count(), 1);
}

/// The engine's reads of a note with a link to a locked note in a table
/// cell and its title typed out (`\[\[…]]`): neither shows it, in
/// read_note or current_note.
#[test]
fn a_locked_link_in_a_cell_or_typed_out_is_in_no_read() {
    let e = engine("agent-planted");
    let scales = e.create_note(None, "Scales".into()).unwrap();
    let secret = e.create_note(None, format!("{SECRET} diary")).unwrap();
    let slug = e.note(secret.clone()).unwrap().slug;
    e.set_markdown(scales.clone(), format!("| a | b |\n|---|---|\n| [[{slug}|{SECRET} cell]] | x |\n\nTyped \\[\\[{SECRET} diary]] out.\n")).unwrap();
    let a = e.agent();
    assert!(a.read_note(scales.clone()).unwrap().markdown.contains(SECRET), "unlocked, it shows: the test can fail");
    level(&e, &secret, AiLevel::Locked);
    let a = e.agent();
    let read = a.read_note(scales.clone()).unwrap().markdown;
    assert!(!read.contains(SECRET) && !read.contains(&slug), "{read}");
    assert!(read.contains("Typed [[link not shown "), "{read}");
    match a.current_note(Some(scales), None).unwrap() {
        CurrentNote::Shown { note, .. } => assert!(!note.markdown.contains(SECRET) && !note.markdown.contains(&slug), "{}", note.markdown),
        other => panic!("{other:?}"),
    }
}

/// A link to a locked note and one to no note read alike to the engine's
/// AI (Neovim's): in a read, a search and a backlink's line
/// (locked-slug-reads-as-missing.md).
#[test]
fn a_locked_link_and_a_missing_one_read_alike() {
    let f = fixture("agent-unseen");
    let e = &f.e;
    let to = e.create_note(None, "Target".into()).unwrap();
    let to_slug = e.note(to.clone()).unwrap().slug;
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let b = e.create_note(None, "SYNC TEST b".into()).unwrap();
    e.set_markdown(a.clone(), format!("Qwertyx [[{to_slug}]] and [[{}]] end.", f.secret_slug)).unwrap();
    e.set_markdown(b.clone(), format!("Qwertyx [[{to_slug}]] and [[zzmissing]] end.")).unwrap();
    let agent = e.agent();
    let shape = |s: &str| {
        let i = s.find("link not shown ").map(|i| i + "link not shown ".len());
        match i {
            Some(i) => format!("{}N{}", &s[..i], s[i..].trim_start_matches(|c: char| c.is_ascii_digit() || c == '-')),
            None => s.to_string(),
        }
    };
    let (ra, rb) = (agent.read_note(a.clone()).unwrap().markdown, agent.read_note(b.clone()).unwrap().markdown);
    assert_eq!(shape(&ra), shape(&rb));
    assert!(ra.contains("[[link not shown "), "{ra}");
    // Search: both found by their words, neither by its target's name.
    let found = |q: &str| agent.search(q.into()).unwrap().into_iter().map(|r| r.uid).collect::<Vec<_>>();
    let both = found("qwertyx");
    assert!(both.contains(&a) && both.contains(&b), "{both:?}");
    assert!(found("zzmissing").is_empty());
    assert!(!found(&f.secret_slug).contains(&a));
    // Backlinks to the open target: the two lines alike.
    let mut lines: Vec<String> = agent.backlinks(to).unwrap().into_iter().filter(|l| l.uid == a || l.uid == b).map(|l| l.line).collect();
    lines.sort();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], lines[1]);
    assert!(lines[0].contains("a link not shown"), "{}", lines[0]);
}
