//! Link values from Swift (`set_block_runs`, and `save_block_edit`
//! through it) are checked at the boundary: one that would write a broken
//! link into the note's Markdown is refused, with nothing saved.

use super::*;
use crate::blocks_tests::engine;

fn run(text: &str, link: Option<&str>) -> Run {
    Run { text: text.into(), bold: false, italic: false, code: false, strike: false, link: link.map(Into::into), web: false }
}

/// A one-item note; its uid and the item's id.
fn item(e: &Engine) -> (String, u64) {
    let uid = e.create_note(None, "SYNC TEST links".into()).unwrap();
    e.set_markdown(uid.clone(), "- a\n".into()).unwrap();
    let id = e.note(uid.clone()).unwrap().blocks[0].id;
    (uid, id)
}

/// Each broken value is refused in words, and the block stays as it was.
#[test]
fn a_broken_link_from_swift_is_refused_and_nothing_is_saved() {
    let e = engine("links-bad");
    for link in ["", "note:", "note:  ", "note:Ot]]her", "note:Ot[[her", "note:Ot|her", "note:Ot\nher", "https://a.org/\nb", "https://a.org/\rb", "https://x.org/a>b", "https://x.org/a<b", "https://x.org/a <b>"] {
        let (uid, id) = item(&e);
        let res = e.set_block_runs(uid.clone(), id, vec![run("a ", None), run("x", Some(link))], None);
        assert!(matches!(&res, Err(EngineError::Other { message }) if message.contains("link")), "{link:?}: {res:?}");
        assert_eq!(e.markdown(uid).unwrap().trim(), "- a", "{link:?}: unchanged");
    }
}

/// Every good form is kept as it is, and reads back the same.
#[test]
fn good_links_are_kept() {
    let e = engine("links-good");
    for (text, link, md) in [
        ("Other", "note:Other", "- a [[Other]]"),
        ("shown", "note:Other", "- a [[Other|shown]]"),
        ("Other#^x1", "note:Other#^x1", "- a [[Other#^x1]]"),
        ("x", "note:#Heading", "- a [[#Heading|x]]"),
        ("x", "https://a.org/(b) c", "- a [x](<https://a.org/(b) c>)"),
        ("x", "mailto:a@b.org", "- a [x](mailto:a@b.org)"),
    ] {
        let (uid, id) = item(&e);
        e.set_block_runs(uid.clone(), id, vec![run("a ", None), run(text, Some(link))], None).unwrap();
        assert_eq!(e.markdown(uid.clone()).unwrap().trim(), md);
        assert_eq!(e.block_runs(uid, id).unwrap()[1].link.as_deref(), Some(link));
    }
}

/// The rich field's save goes through the same check: a link already in
/// the note, edited around, still saves.
#[test]
fn the_rich_fields_save_keeps_a_stored_link() {
    let e = engine("links-edit");
    let (uid, id) = item(&e);
    e.set_markdown(uid.clone(), "- a [[Other|shown]] b\n".into()).unwrap();
    let mut x = e.open_block_edit(uid.clone(), id).unwrap();
    x.replace(9, 9, "!");
    e.save_block_edit(&mut x).unwrap();
    assert_eq!(e.markdown(uid).unwrap().trim(), "- a [[Other|shown]] b!");
}

/// A link already stored in the block (one the Mac wrote, say) never
/// stops the block saving: only a new broken value is refused.
#[test]
fn a_link_already_in_the_block_still_saves() {
    let e = engine("links-stored");
    let (uid, id) = item(&e);
    e.with(|s| {
        let doc = s.id(&uid)?;
        let b = &mut s.lib.get_mut(doc).unwrap().blocks[0];
        b.text = learning_skills_core::RichText::plain("a ");
        let mut l = learning_skills_core::RichText::default();
        l.push("x", learning_skills_core::Marks { link: Some("note:A|B".into()), ..Default::default() });
        b.text.append(&l);
        s.lib.mark_dirty(doc);
        s.save()
    })
    .unwrap();
    let mut runs = e.block_runs(uid.clone(), id).unwrap();
    runs.push(run("!", None));
    e.set_block_runs(uid.clone(), id, runs, None).unwrap();
    assert_eq!(e.block_runs(uid, id).unwrap().iter().map(|r| r.text.as_str()).collect::<String>(), "a x!");
}

