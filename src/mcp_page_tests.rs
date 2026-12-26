//! `add_page`: the page in the data folder and its link in the note, or
//! neither. Made-up notes and pages only.
use super::*;
use learning_skills_core::ai_access::Trust;

const PAGE: &str = "<!DOCTYPE html><html><head><title>T</title></head><body><script>1</script></body></html>";

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("lsa-page-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn pages(&self) -> usize {
        std::fs::read_dir(self.0.join("pages")).map_or(0, |d| d.count())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn note() -> (Library, DocId) {
    let mut lib = Library::new();
    let id = lib.create_note("Timing", None).unwrap();
    lib.get_mut(id).unwrap().blocks = markdown::from_markdown("one\n\ntwo");
    (lib, id)
}

fn run(lib: &mut Library, d: &Dir, a: &AiAccess, args: Value, asked: Asked) -> Result<Outcome, String> {
    apply_checked(lib, &Ctx { assets: &d.0.join("assets"), web_ok: false }, a, "add_page", &args, asked)
}

#[test]
fn a_page_is_saved_and_its_link_is_where_asked() {
    let d = Dir::new("made");
    let (mut lib, id) = note();
    let first = lib.get(id).unwrap().blocks[0].id.0.to_string();
    let a = AiAccess::new(Trust::EditsAllowed, [], []);
    let html = PAGE.replace("<title>T<", "<title>A ball to throw<");
    run(&mut lib, &d, &a, json!({ "note": id.0.to_string(), "title": "A ball\nto throw", "html": html, "after_block": first }), Asked::No).unwrap();
    let b = &lib.get(id).unwrap().blocks;
    assert_eq!((b.len(), b[1].text.text.as_str()), (3, "A ball to throw"));
    let link = b[1].text.spans().next().unwrap().1.link.clone().unwrap();
    assert!(link.starts_with("a-ball-to-throw-") && learning_skills_lesson::is_made(&link));
    // A save keeps it, a click takes it for an attachment's name, and what
    // the AI reads and writes back is the same link.
    use learning_skills_core::links::{SaveCheck, Target, save_check, target};
    assert_eq!((save_check(&link), target(&link)), (SaveCheck::Keep, Target::File(link.clone())));
    let md = markdown::to_markdown(lib.get(id).unwrap());
    assert!(md.contains(&format!("[A ball to throw]({link})")), "{md}");
    assert_eq!(markdown::from_markdown(&md).iter().flat_map(|b| b.text.spans()).filter_map(|(_, m)| m.link.clone()).collect::<Vec<_>>(), [link.clone()]);
    let saved = learning_skills_lesson::Saved::find(&d.0.join("pages"), &link).unwrap();
    assert_eq!(saved.html().unwrap(), html.as_bytes());
}

#[test]
fn a_call_that_is_refused_leaves_no_page_and_no_link() {
    let d = Dir::new("refused");
    let (mut lib, id) = note();
    let n = id.0.to_string();
    let good = json!({ "note": n, "title": "T", "html": PAGE });
    let allowed = AiAccess::new(Trust::EditsAllowed, [], []);
    let large = format!("<!DOCTYPE html>{}</html>", "x".repeat(learning_skills_lesson::LARGEST));
    for (a, args, says) in [
        (&AiAccess::new(Trust::EditsAllowed, [id], []), good.clone(), "no such note"),
        (&AiAccess::new(Trust::EditsAllowed, [], [id]), good.clone(), "hands-off"),
        (&AiAccess::new(Trust::ReadOnly, [], []), good.clone(), "only read"),
        (&allowed, json!({ "note": n, "title": "T", "html": large }), "512 KB"),
        (&allowed, json!({ "note": n, "title": "T", "html": "<p>part" }), "whole HTML"),
        (&allowed, json!({ "note": n, "title": "Another", "html": PAGE }), "<title>"),
        (&allowed, json!({ "note": n, "title": " ", "html": PAGE }), "title"),
        (&allowed, json!({ "note": n, "title": "T", "html": PAGE, "after_block": "99" }), "no block 99"),
    ] {
        let e = run(&mut lib, &d, a, args, Asked::No).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    assert!(run(&mut lib, &d, &allowed, good.clone(), Asked::Busy).is_err(), "another question is open");
    let ask = AiAccess::new(Trust::AskEach, [], []);
    assert!(matches!(run(&mut lib, &d, &ask, good.clone(), Asked::No).unwrap(), Outcome::Ask(q) if q == "Let the assistant add the page \u{201C}T\u{201D} to \u{201C}Timing\u{201D}?"));
    // The page can't be written: no link either.
    std::fs::write(d.0.join("pages"), "in the way").unwrap();
    assert!(run(&mut lib, &d, &allowed, good.clone(), Asked::No).unwrap_err().contains("couldn't be saved"));
    std::fs::remove_file(d.0.join("pages")).unwrap();
    assert_eq!((d.pages(), lib.get(id).unwrap().blocks.len()), (0, 2));
    run(&mut lib, &d, &ask, good, Asked::Yes).unwrap();
    assert_eq!((d.pages(), lib.get(id).unwrap().blocks.len()), (1, 3));
}

#[test]
fn with_the_app_closed_a_link_that_cant_be_saved_takes_its_page_along() {
    let d = Dir::new("closed");
    let conn = crate::persistence::open_at(&d.0.join("library.db")).unwrap();
    let (mut lib, id) = note();
    crate::persistence::save_changes_in(&conn, &mut lib, 1).unwrap();
    conn.execute_batch("PRAGMA query_only = 1").unwrap();
    let assets = d.0.join("assets");
    let call = || direct_in(&conn, &Ctx { assets: &assets, web_ok: false }, "add_page", &json!({ "note": id.0.to_string(), "title": "T", "html": PAGE }), 2);
    assert!(call().unwrap_err().contains("couldn't be saved"));
    assert_eq!(d.pages(), 0);
    conn.execute_batch("PRAGMA query_only = 0").unwrap();
    call().unwrap();
    assert_eq!(d.pages(), 1);
}
