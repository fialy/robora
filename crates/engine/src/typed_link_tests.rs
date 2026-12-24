//! A link typed in the phone's formatted field (iphone-app's (B),
//! 2026-12-23): once its closing `]]` or `)` is typed, `after_typing`
//! turns `[[Title]]`, `[[Title|shown]]` or `[text](url)` into a link, as
//! `**b**` becomes bold, read by the Markdown reader so it's what the same
//! Markdown would be. Anything else stays as typed.

use super::*;
use crate::Engine;
use crate::blocks_tests::engine;

/// A one-item note "- a", open for editing with the caret at its end.
fn open(e: &Engine) -> (String, u64, BlockEdit) {
    let uid = e.create_note(None, "SYNC TEST typed links".into()).unwrap();
    e.set_markdown(uid.clone(), "- a\n".into()).unwrap();
    let id = e.note(uid.clone()).unwrap().blocks[0].id;
    let mut x = e.open_block_edit(uid.clone(), id).unwrap();
    x.select(1, 1);
    (uid, id, x)
}

/// Type `s` at the caret a character at a time, as the keyboard does.
fn type_in(x: &mut BlockEdit, s: &str) {
    for ch in s.chars() {
        let (_, at) = x.caret();
        x.replace(at, at, &ch.to_string());
        x.after_typing();
    }
}

fn shown(x: &BlockEdit) -> Vec<(String, Option<String>, bool)> {
    x.runs().into_iter().map(|r| (r.text, r.link, r.bold)).collect()
}

fn r(t: &str, l: Option<&str>) -> (String, Option<String>, bool) {
    (t.into(), l.map(Into::into), false)
}

/// Each form becomes its link; the caret goes after it, and what's typed
/// next is outside it; it saves as the same Markdown.
#[test]
fn a_typed_link_becomes_a_link() {
    let e = engine("typed-links");
    for (typed, text, link, md) in [
        ("[[Other]]", "Other", "note:Other", "- a [[Other]] b"),
        ("[[Other|shown]]", "shown", "note:Other", "- a [[Other|shown]] b"),
        ("[[Other#^x1]]", "Other#^x1", "note:Other#^x1", "- a [[Other#^x1]] b"),
        ("[x](https://x.org)", "x", "https://x.org", "- a [x](https://x.org) b"),
    ] {
        let (uid, _, mut x) = open(&e);
        type_in(&mut x, " ");
        type_in(&mut x, typed);
        assert_eq!(shown(&x), [r("a ", None), r(text, Some(link))], "{typed}");
        let end = 2 + text.encode_utf16().count() as u32;
        assert_eq!(x.caret(), (end, end), "{typed}: the caret after the link");
        type_in(&mut x, " b");
        assert_eq!(shown(&x)[2], r(" b", None), "{typed}: typed next is outside it");
        e.save_block_edit(&mut x).unwrap();
        assert_eq!(e.markdown(uid).unwrap().trim(), md);
    }
}

/// iphone-app's: `[[` with no closing `]]` stays as text and saves
/// unchanged.
#[test]
fn an_unclosed_link_stays_as_text() {
    let e = engine("typed-unclosed");
    let (uid, id, mut x) = open(&e);
    type_in(&mut x, " [[Other");
    assert_eq!(shown(&x), [r("a [[Other", None)]);
    e.save_block_edit(&mut x).unwrap();
    assert_eq!(e.markdown(uid.clone()).unwrap().trim(), r"- a \[\[Other", "saved escaped");
    let runs = e.block_runs(uid.clone(), id).unwrap();
    assert_eq!((runs.len(), runs[0].text.as_str(), runs[0].link.as_deref()), (1, "a [[Other", None));
    assert_eq!(e.open_block_edit(uid, id).unwrap().runs(), runs, "it reopens the same");
}

/// What isn't a link stays as typed: a picture (`![[…]]`, `![x](…)`),
/// empty parts, a broken target, a line too long, plain brackets.
#[test]
fn what_isnt_a_link_stays_as_typed() {
    let e = engine("typed-not");
    let long = format!("[[{}]]", "x".repeat(201));
    for typed in ["![[pic.png]]", "![x](https://x.org/p.png)", "[[]]", "[[ ]]", "[[|x]]", "[x]()", "[](https://x.org)", "[x]", "[x] (y)", "[[a]b]]", long.as_str()] {
        let (_, _, mut x) = open(&e);
        type_in(&mut x, " ");
        type_in(&mut x, typed);
        assert_eq!(shown(&x), [r(&format!("a {typed}"), None)], "{typed}");
    }
}

/// In code (a code mark on), nothing turns into a link.
#[test]
fn in_code_it_stays_as_typed() {
    let e = engine("typed-code");
    let (_, _, mut x) = open(&e);
    type_in(&mut x, " ");
    x.toggle(crate::Mark::Code);
    type_in(&mut x, "[[Other]]");
    assert!(x.runs().iter().all(|r| r.link.is_none()), "{:?}", shown(&x));
}

/// Bold on when it's typed: the link is bold too.
#[test]
fn the_marks_it_was_typed_with_stay() {
    let e = engine("typed-bold");
    let (_, _, mut x) = open(&e);
    type_in(&mut x, " ");
    x.toggle(crate::Mark::Bold);
    type_in(&mut x, "[[Other]]");
    assert_eq!(shown(&x)[1], ("Other".into(), Some("note:Other".into()), true));
}

/// A link typed after an emoji: offsets in UTF-16 units stay right.
#[test]
fn after_an_emoji_the_caret_is_right() {
    let e = engine("typed-emoji");
    let (_, _, mut x) = open(&e);
    type_in(&mut x, " 😀[[Other]]");
    assert_eq!(shown(&x), [r("a 😀", None), r("Other", Some("note:Other"))]);
    assert_eq!(x.caret(), (9, 9));
}

/// A link closed in the middle of a line: the caret goes right after
/// it, before the words that follow.
#[test]
fn closed_in_the_middle_the_caret_is_after_it() {
    let e = engine("typed-middle");
    let (uid, _, mut x) = open(&e);
    type_in(&mut x, " tail");
    x.select(1, 1);
    type_in(&mut x, " [[Other]]");
    assert_eq!(shown(&x), [r("a ", None), r("Other", Some("note:Other")), r(" tail", None)]);
    assert_eq!(x.caret(), (7, 7));
    type_in(&mut x, "!");
    e.save_block_edit(&mut x).unwrap();
    assert_eq!(e.markdown(uid).unwrap().trim(), "- a [[Other]]! tail");
}

/// The join gate: a typed link `save_check` would refuse stays as typed,
/// visibly, never a link the save then drops; an attachment's file: URL
/// becomes a link.
#[test]
fn a_typed_unsafe_link_stays_as_typed() {
    let e = engine("typed-unsafe");
    for typed in ["[x](javascript:alert(1))", "[x](JAVASCRIPT:x)", "[x](vbscript:x)", "[x](data:text/html,hi)", "[x](file:///etc/passwd)"] {
        let (_, _, mut x) = open(&e);
        type_in(&mut x, " ");
        type_in(&mut x, typed);
        assert_eq!(shown(&x), [r(&format!("a {typed}"), None)], "{typed}");
    }
    let files = e.with(|s| Ok(s.assets.join(learning_skills_store::files::DIR))).unwrap();
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("paper.pdf"), b"%PDF-1.4").unwrap();
    let inside = format!("file://{}", files.join("paper.pdf").display());
    let (uid, _, mut x) = open(&e);
    type_in(&mut x, " ");
    type_in(&mut x, &format!("[paper]({inside})"));
    assert_eq!(shown(&x), [r("a ", None), r("paper", Some(&inside))]);
    e.save_block_edit(&mut x).unwrap();
    assert!(e.markdown(uid).unwrap().contains(&format!("[paper]({inside})")), "kept by the save");
}
