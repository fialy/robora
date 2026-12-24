//! New links that are plainly dangerous are saved as their words
//! (link-schemes.md part 4); links already in a note are never changed.

use super::*;
use crate::blocks_tests::{engine, ids, texts};

fn note(e: &Engine, md: &str) -> String {
    let uid = e.create_note(None, "SYNC TEST links".into()).unwrap();
    e.set_markdown(uid.clone(), md.into()).unwrap();
    uid
}

fn run(text: &str, link: Option<&str>) -> Run {
    Run { text: text.into(), bold: false, italic: false, code: false, strike: false, link: link.map(Into::into), web: false }
}

/// A link stored as an older build or another device left it: written
/// past the engine's save, as a sync applies a body.
fn stored(e: &Engine, uid: &str, md: &str) {
    e.with(|s| {
        let id = s.id(uid)?;
        s.lib.get_mut(id).unwrap().blocks = from_markdown(md);
        s.lib.mark_dirty(id);
        save_changes_in(&s.conn, &mut s.lib, learning_skills_store::now())?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_javascript_run_is_saved_as_its_words() {
    let e = engine("phone");
    let uid = note(&e, "first\n");
    let b = ids(&e, &uid)[0];
    e.set_block_runs(uid.clone(), b, vec![run("see ", None), run("this", Some("javascript:alert(1)")), run(" now", None)], None).unwrap();
    assert_eq!(e.markdown(uid.clone()).unwrap().trim(), "see this now");
    let runs = e.block_runs(uid, b).unwrap();
    assert!(runs.iter().all(|r| r.link.is_none()), "{runs:?}");
}

#[test]
fn markdown_with_the_dangerous_schemes_is_saved_as_words() {
    let e = engine("phone");
    let uid = note(&e, "x\n");
    e.set_markdown(uid.clone(), "[t](javascript:alert(1)) [u](VBScript:x) [v](data:text/html,x) [w](file:///Applications/Calculator.app)\n".into()).unwrap();
    assert_eq!(e.markdown(uid).unwrap().trim(), "t u v w");
}

#[test]
fn safe_and_unusual_links_are_kept_as_they_are() {
    let e = engine("phone");
    let long = format!("https://example.com/?q={}", "a".repeat(3000));
    let md = format!("[a](https://example.com) [b](zotero://select/x) [c](app:x) [d](#Heading) [e]({long})\n");
    let uid = note(&e, &md);
    assert_eq!(e.markdown(uid).unwrap().trim_end(), md.trim_end());
}

#[test]
fn a_dangerous_link_already_stored_survives_an_edit_elsewhere_in_its_note() {
    let e = engine("phone");
    let uid = note(&e, "x\n");
    stored(&e, &uid, "[old](javascript:void(0))\n\nsecond\n");
    let b = ids(&e, &uid);
    e.set_block_markdown(uid.clone(), b[1], "second, edited".into(), None).unwrap();
    let link = |e: &Engine| e.block_runs(uid.clone(), ids(e, &uid)[0]).unwrap().into_iter().find_map(|r| r.link);
    assert_eq!(link(&e).as_deref(), Some("javascript:void(0)"), "the stored link is untouched");
    assert_eq!(texts(&e, &uid), ["old", "second, edited"]);
    // Saved again whole, as an editor's Markdown: the note already has
    // that target, and the save only refuses what's new to the note.
    let md = e.markdown(uid.clone()).unwrap();
    e.set_markdown(uid.clone(), md).unwrap();
    assert_eq!(link(&e).as_deref(), Some("javascript:void(0)"));
}

#[test]
fn a_file_link_is_kept_only_for_an_attachment_in_the_files_folder() {
    let e = engine("phone");
    let files = e.with(|s| Ok(s.assets.join(learning_skills_store::files::DIR))).unwrap();
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("paper.pdf"), b"%PDF-1.4").unwrap();
    let inside = format!("file://{}", files.join("paper.pdf").display());
    let outside = format!("file://{}", files.join("..").join("paper.pdf").display());
    let uid = note(&e, &format!("[in]({inside}) [up]({outside}) [none](file:///nowhere/paper.pdf) [bare](paper.pdf)\n"));
    assert_eq!(e.markdown(uid).unwrap().trim_end(), format!("[in]({inside}) up none [bare](paper.pdf)"));
}
