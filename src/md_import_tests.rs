//! Markdown files as child notes (import-markdown-file.md). Made-up files
//! in a temp folder only, never his.

use crate::app::Workspace;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::{Block, BlockKind, DocId};
use std::path::{Path, PathBuf};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.simulate_resize(size(px(1100.), px(800.)));
    cx.run_until_parked();
    (ws, cx)
}

/// A folder of made-up files beside the test's own data folder.
fn source(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-mdimport-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// "SYNC TEST parent", the only note, open.
fn parent(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    let id = ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            for r in sh.library.roots().to_vec() {
                sh.library.remove(r);
            }
            let id = sh.library.create_note("SYNC TEST parent", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            id
        });
        ws.open(id, window, cx);
        id
    });
    cx.run_until_parked();
    id
}

fn import(ws: &Entity<Workspace>, paths: Vec<PathBuf>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.import_markdown(paths, cx));
    cx.run_until_parked();
}

/// The children of `p` on disk: (title, slug, blocks).
fn children(p: DocId) -> Vec<(String, String, Vec<Block>)> {
    let lib = crate::persistence::open_library().unwrap();
    lib.children(p).iter().map(|&c| {
        let d = lib.get(c).unwrap();
        (d.title.text.clone(), lib.slug(c).unwrap_or_default().to_string(), d.blocks.clone())
    }).collect()
}

fn texts(bs: &[Block]) -> Vec<String> {
    bs.iter().map(|b| b.text.text.clone()).collect()
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (String, String) {
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        (ed.notice.clone().unwrap_or_default(), ed.notice_details.clone().unwrap_or_default())
    })
}

/// Three files, three children in the order picked: a UUID slug each; the
/// title from a first "# " line (taken out of the body), else the file's
/// name; the blocks from the Markdown, each with a new random id.
#[gpui::test]
fn three_files_become_three_children_in_order(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-three");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("three");
    let a = write(&src, "SYNC TEST a.md", "# Alpha\n\nFirst **words**.\n\n- one\n- two\n");
    let b = write(&src, "SYNC TEST b.markdown", "No heading here.\n\nSee [[Some note]].\n");
    let c = write(&src, "SYNC TEST c.md", "Intro first.\n\n# Later heading\n");
    import(&ws, vec![c.clone(), a.clone(), b.clone()], cx);
    let kids = children(p);
    let titles: Vec<&str> = kids.iter().map(|k| k.0.as_str()).collect();
    assert_eq!(titles, ["SYNC TEST c", "Alpha", "SYNC TEST b"], "in the order picked");
    for (_, slug, _) in &kids {
        assert!(uuid::Uuid::parse_str(slug).is_ok(), "a UUID slug: {slug}");
    }
    assert_eq!(texts(&kids[1].2), ["First words.", "one", "two"], "the heading left the body");
    // The link as any typed `[[…]]` is kept: its words, linking by name.
    assert_eq!(texts(&kids[2].2), ["No heading here.", "See Some note."]);
    let t = &kids[2].2[1].text;
    let link = t.spans().find(|(r, _)| r.start == 4).and_then(|(_, m)| m.link.clone());
    assert!(link.as_deref().and_then(learning_skills_core::links::NoteLink::from_url).is_some_and(|l| l.note == "Some note"), "{link:?}");
    assert_eq!(texts(&kids[0].2), ["Intro first.", "Later heading"]);
    assert!(matches!(kids[0].2[1].kind, BlockKind::Heading { level: 1, .. }), "{:?}", kids[0].2[1].kind);
    let ids: Vec<u64> = kids.iter().flat_map(|k| k.2.iter().map(|b| b.id.0)).collect();
    assert!(ids.iter().all(|&i| i > 1_000_000), "new random ids, not the reader's 1, 2, 3: {ids:?}");
    let (line, _) = notice(&ws, cx);
    assert_eq!(line, "Imported 3 notes.");
    let _ = std::fs::remove_dir_all(&src);
}

/// No note open: they go at the top level.
#[gpui::test]
fn with_no_note_open_they_go_at_the_top(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-top");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.current = None;
        ws.show_doc(None, Default::default(), cx);
        let _ = window;
    });
    let src = source("top");
    let a = write(&src, "SYNC TEST top.md", "words\n");
    import(&ws, vec![a], cx);
    let lib = crate::persistence::open_library().unwrap();
    let roots: Vec<String> = lib.roots().iter().map(|&r| lib.get(r).unwrap().title.text.clone()).collect();
    assert_eq!(roots, ["SYNC TEST parent", "SYNC TEST top"]);
    assert!(children(p).is_empty());
    let _ = std::fs::remove_dir_all(&src);
}

/// A picture beside the file is copied into assets/ and shown.
#[gpui::test]
fn a_picture_beside_the_file_is_copied(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-picture");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("picture");
    std::fs::create_dir_all(src.join("img")).unwrap();
    std::fs::write(src.join("img/a.png"), png()).unwrap();
    let f = write(&src, "SYNC TEST pic.md", "Above.\n\n![A red dot](img/a.png)\n");
    import(&ws, vec![f], cx);
    let kids = children(p);
    let BlockKind::Image { src: name, alt, .. } = &kids[0].2[1].kind else { panic!("{:?}", kids[0].2) };
    assert_eq!(alt.as_deref(), Some("A red dot"));
    assert!(!name.contains('/'), "a name in assets/: {name}");
    let stored = crate::persistence::assets_dir().join(name);
    assert_eq!(std::fs::read(&stored).unwrap(), png(), "copied");
    assert!(crate::editor::image::resolve(name).is_file(), "shown");
    assert_eq!(notice(&ws, cx).0, "Imported 1 note, 1 picture.");
    let _ = std::fs::remove_dir_all(&src);
}

/// Each picture that isn't a file in its own folder is refused: it stays
/// as its words, and the summary lists it. Nothing is fetched.
#[gpui::test]
fn pictures_out_of_the_folder_are_refused(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-refused");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let root = source("refused");
    let src = root.join("notes");
    std::fs::create_dir_all(&src).unwrap();
    let secret = root.join("secret.png");
    std::fs::write(&secret, png()).unwrap();
    std::os::unix::fs::symlink(&secret, src.join("link.png")).unwrap();
    std::fs::write(src.join("big.png"), vec![0u8; (learning_skills_store::assets::MAX_BYTES + 1) as usize]).unwrap();
    std::fs::create_dir_all(src.join("dir.png")).unwrap();
    let md = format!(
        "![up](../secret.png)\n\n![abs]({})\n\n![link](link.png)\n\n![web](https://example.com/x.png)\n\n![big](big.png)\n\n![folder](dir.png)\n\n![](missing.png)\n",
        secret.display()
    );
    let f = write(&src, "SYNC TEST refused.md", &md);
    import(&ws, vec![f], cx);
    let kids = children(p);
    let blocks = &kids[0].2;
    assert!(blocks.iter().all(|b| b.kind == BlockKind::Text), "{blocks:?}");
    assert_eq!(texts(blocks), ["up", "abs", "link", "web", "big", "folder", "missing.png"], "their words stay");
    let (line, details) = notice(&ws, cx);
    assert!(line.starts_with("Imported 1 note. 7 pictures weren\u{2019}t brought in"), "{line}");
    for (what, why) in [
        ("../secret.png", "outside the file\u{2019}s folder"),
        (&secret.display().to_string(), "outside the file\u{2019}s folder"),
        ("link.png", "outside the file\u{2019}s folder"),
        ("https://example.com/x.png", "on the web"),
        ("big.png", "too big"),
        ("dir.png", "not a file"),
        ("missing.png", "not found"),
    ] {
        assert!(details.contains(&format!("{what}: {why}")), "{what}: {why} in {details}");
    }
    let assets = crate::persistence::assets_dir();
    assert!(std::fs::read_dir(&assets).map_or(true, |d| d.count() == 0), "nothing copied");
    let _ = std::fs::remove_dir_all(&root);
}

/// A file that isn't UTF-8, or is over 5 MB, isn't imported; the others
/// are, and the summary says why.
#[gpui::test]
fn files_that_cant_be_read_are_left_with_reasons(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-unreadable");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("unreadable");
    let good = write(&src, "SYNC TEST good.md", "fine\n");
    let latin = src.join("SYNC TEST latin.md");
    std::fs::write(&latin, b"caf\xe9\n").unwrap();
    let big = src.join("SYNC TEST big.md");
    std::fs::write(&big, vec![b'a'; (super::MAX_BYTES + 1) as usize]).unwrap();
    let txt = write(&src, "SYNC TEST plain.txt", "not markdown\n");
    import(&ws, vec![latin, good, big, txt], cx);
    let kids = children(p);
    assert_eq!(kids.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(), ["SYNC TEST good"]);
    let (line, details) = notice(&ws, cx);
    assert!(line.starts_with("Imported 1 note. 3 files weren\u{2019}t imported: SYNC TEST latin.md, SYNC TEST big.md, SYNC TEST plain.txt."), "{line}");
    for (name, why) in [("SYNC TEST latin.md", "not UTF-8 text"), ("SYNC TEST big.md", "over 5 MB"), ("SYNC TEST plain.txt", "not a Markdown file")] {
        assert!(details.contains(&format!("{name}: {why}")), "{name}: {why} in {details}");
    }
    let _ = std::fs::remove_dir_all(&src);
}

/// More than 200 at once: the first 200 are imported, each one after
/// them is named in the summary.
#[gpui::test]
fn past_200_files_are_named_and_left(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-many");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("many");
    let paths: Vec<PathBuf> = (0..super::MAX_FILES + 1).map(|i| write(&src, &format!("SYNC TEST {i}.md"), "x\n")).collect();
    import(&ws, paths, cx);
    assert_eq!(children(p).len(), super::MAX_FILES);
    let (line, details) = notice(&ws, cx);
    assert_eq!(line, "Imported 200 notes. 1 file wasn\u{2019}t imported: SYNC TEST 200.md.");
    assert!(details.contains("SYNC TEST 200.md: beyond the first 200 at once"), "{details}");
    let _ = std::fs::remove_dir_all(&src);
}

/// ⌘Z right after takes them all back in one step, to Deleted Notes; the
/// open note's own undo is untouched.
#[gpui::test]
fn one_undo_takes_them_all_back(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-undo");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("undo");
    let paths = vec![write(&src, "SYNC TEST one.md", "one\n"), write(&src, "SYNC TEST two.md", "two\n")];
    import(&ws, paths, cx);
    assert_eq!(children(p).len(), 2);
    ws.update_in(cx, |ws, window, cx| {
        let h = ws.editor.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert!(children(p).is_empty(), "both gone");
    let trashed: Vec<String> = crate::trash_ui::rows().into_iter().map(|r| r.title).collect();
    assert!(trashed.contains(&"SYNC TEST one".to_string()) && trashed.contains(&"SYNC TEST two".to_string()), "{trashed:?}");
    assert!(crate::persistence::open_library().unwrap().contains(p), "the open note stays");
    assert_eq!(notice(&ws, cx).0, "2 imported notes moved to Deleted Notes.");
    // A second ⌘Z is the note's own again: nothing more goes.
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert!(crate::persistence::open_library().unwrap().contains(p));
    let _ = std::fs::remove_dir_all(&src);
}

/// Typed in the note after the import: ⌘Z undoes the typing, not the
/// import.
#[gpui::test]
fn after_an_edit_undo_is_the_notes_own(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-edit");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("edit");
    import(&ws, vec![write(&src, "SYNC TEST one.md", "one\n")], cx);
    ws.update_in(cx, |ws, window, cx| {
        let h = ws.editor.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.simulate_input("x");
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(children(p).len(), 1, "the import stays");
    let _ = std::fs::remove_dir_all(&src);
}

/// File › Import Markdown Files… opens the open panel; the ⋯ menu's row
/// too. What's picked is imported.
#[gpui::test]
fn the_menus_open_the_open_panel(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-panel");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("panel");
    let f = write(&src, "SYNC TEST picked.md", "picked\n");
    cx.dispatch_action(super::ImportMarkdown);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "the open panel opens");
    let picked = f.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
    cx.run_until_parked();
    assert_eq!(children(p).len(), 1);
    ws.update(cx, |ws, cx| {
        ws.options_menu = Some(gpui::point(px(400.), px(40.)));
        cx.notify();
    });
    cx.run_until_parked();
    let b = cx.debug_bounds("opt-import-md").expect("the ⋯ menu's row");
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(move |_| Some(vec![f]));
    cx.run_until_parked();
    assert_eq!(children(p).len(), 2);
    let _ = std::fs::remove_dir_all(&src);
}

/// No file name reaches the log: stderr is caught while it runs, and
/// searched.
#[gpui::test]
fn no_file_name_is_logged(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-log");
    let (ws, cx) = open(cx);
    parent(&ws, cx);
    let src = source("log");
    let good = write(&src, "SYNC TEST zebracorn.md", "![](../quokkaphant.png)\n");
    let bad = src.join("SYNC TEST lynxotter.md");
    std::fs::write(&bad, b"\xff\xfe").unwrap();
    let caught = src.join("stderr.txt");
    let file = std::fs::File::create(&caught).unwrap();
    // SAFETY: fd 2 is put back before this test returns.
    let saved = unsafe { libc::dup(2) };
    unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&file), 2) };
    import(&ws, vec![good, bad], cx);
    unsafe {
        libc::dup2(saved, 2);
        libc::close(saved);
    }
    let text = std::fs::read_to_string(&caught).unwrap();
    for name in ["zebracorn", "quokkaphant", "lynxotter"] {
        assert!(!text.contains(name), "{name} was logged");
    }
    assert!(notice(&ws, cx).1.contains("lynxotter"), "it's in the summary");
    let _ = std::fs::remove_dir_all(&src);
}

fn focus_note(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        let h = ws.editor.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
}

fn uid(id: DocId) -> String {
    let conn = crate::persistence::open().unwrap();
    conn.query_row("SELECT uid FROM cards WHERE id = ?1", [id.0 as i64], |r| r.get(0)).unwrap()
}

/// Imports "SYNC TEST one" … "SYNC TEST four" under the parent: their ids.
fn import_four(ws: &Entity<Workspace>, name: &str, cx: &mut VisualTestContext) -> (DocId, Vec<DocId>, PathBuf) {
    let p = parent(ws, cx);
    let src = source(name);
    let paths = ["one", "two", "three", "four"].iter().map(|n| write(&src, &format!("SYNC TEST {n}.md"), &format!("{n}\n"))).collect();
    import(ws, paths, cx);
    let lib = crate::persistence::open_library().unwrap();
    (p, lib.children(p).to_vec(), src)
}

/// Changed since the import (edited elsewhere, given a note under it,
/// linked to from a note outside it): ⌘Z leaves it, and says so; only the
/// one still as it was made goes.
#[gpui::test]
fn undo_keeps_notes_changed_since(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-changed");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let (p, kids, src) = import_four(&ws, "changed", cx);
    let slug_three = crate::persistence::open_library().unwrap().slug(kids[2]).unwrap().to_string();
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            // One: edited (as another pane or a sync would).
            sh.library.get_mut(kids[0]).unwrap().blocks[0].text = learning_skills_core::RichText::plain("SYNC TEST edited");
            sh.library.mark_dirty(kids[0]);
            // Two: a note under it.
            sh.library.create_note("SYNC TEST under", Some(kids[1])).unwrap();
            // Three: linked to from the parent.
            let mut b = Block::new(learning_skills_core::BlockId(9_000_001), BlockKind::Text);
            b.text = learning_skills_core::format::markdown::from_markdown(&format!("[[{slug_three}]]")).remove(0).text;
            sh.library.get_mut(p).unwrap().blocks.push(b);
            sh.library.mark_dirty(p);
            crate::persistence::save_changes(&mut sh.library);
            cx.notify();
        })
    });
    cx.run_until_parked();
    focus_note(&ws, cx);
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    let lib = crate::persistence::open_library().unwrap();
    assert!(lib.contains(kids[0]) && lib.contains(kids[1]) && lib.contains(kids[2]), "the changed ones stay");
    assert!(!lib.contains(kids[3]), "the one as it was made goes");
    assert_eq!(
        notice(&ws, cx).0,
        "1 imported note moved to Deleted Notes. 3 notes were changed since the import, so kept: SYNC TEST one, SYNC TEST two, SYNC TEST three."
    );
    let _ = std::fs::remove_dir_all(&src);
}

/// Taken back by ⌘Z, then restored from Deleted Notes: back under the
/// note it was imported into.
#[gpui::test]
fn a_note_taken_back_is_restored_under_its_parent(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-restore");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let (p, kids, src) = import_four(&ws, "restore", cx);
    let u = uid(kids[1]);
    focus_note(&ws, cx);
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert!(children(p).is_empty());
    ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&u, window, cx));
    cx.run_until_parked();
    let back: Vec<String> = children(p).into_iter().map(|k| k.0).collect();
    assert_eq!(back, ["SYNC TEST two"], "under its parent again");
    let _ = std::fs::remove_dir_all(&src);
}

/// ⌘Z in another note after the import is that note's own: nothing of the
/// import goes.
#[gpui::test]
fn undo_in_another_note_takes_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-other-note");
    let (ws, cx) = open(cx);
    let (p, kids, src) = import_four(&ws, "other", cx);
    let other = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST other", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(other, window, cx));
    cx.run_until_parked();
    focus_note(&ws, cx);
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(children(p).len(), kids.len(), "all still there");
    // Back in the parent: the chance has gone.
    ws.update_in(cx, |ws, window, cx| ws.open(p, window, cx));
    cx.run_until_parked();
    focus_note(&ws, cx);
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(children(p).len(), kids.len());
    let _ = std::fs::remove_dir_all(&src);
}

/// A recording a file names from elsewhere is left as its words and
/// listed; a picture written `my%20pic.png` is found.
#[gpui::test]
fn foreign_recordings_are_words_and_encoded_names_are_found(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-audio");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("audio");
    std::fs::write(src.join("my pic.png"), png()).unwrap();
    let f = write(&src, "SYNC TEST audio.md", "<!-- audio: /Users/someone/audio/x.m4a (12s) -->\n\n![](my%20pic.png)\n");
    import(&ws, vec![f], cx);
    let kids = children(p);
    let blocks = &kids[0].2;
    assert!(blocks.iter().all(|b| !matches!(b.kind, BlockKind::Audio { .. })), "{blocks:?}");
    assert!(matches!(blocks.last().unwrap().kind, BlockKind::Image { .. }), "{blocks:?}");
    let (line, details) = notice(&ws, cx);
    assert!(line.contains("1 recording wasn\u{2019}t brought in"), "{line}");
    assert!(details.contains("/Users/someone/audio/x.m4a: not one of this Mac\u{2019}s recordings"), "{details}");
    let _ = std::fs::remove_dir_all(&src);
}

/// Deleted Notes switched off: no ⌘Z for an import (nothing is ever
/// removed outright); ⌘Z is the note's own.
#[gpui::test]
fn with_deleted_notes_off_undo_takes_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-trash-off");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let (ws, cx) = open(cx);
    let (p, kids, src) = import_four(&ws, "trash-off", cx);
    focus_note(&ws, cx);
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(children(p).len(), kids.len(), "none removed");
    let _ = std::fs::remove_dir_all(&src);
}

/// Two panes: ⌘Z in the other pane's note takes nothing; ⌘Z back in the
/// pane the import went to takes it all back, and the other note stays.
#[gpui::test]
fn undo_in_a_second_pane(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("md-import-two-panes");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let p = parent(&ws, cx);
    let src = source("two-panes");
    import(&ws, vec![write(&src, "SYNC TEST one.md", "one\n"), write(&src, "SYNC TEST two.md", "two\n")], cx);
    assert_eq!(children(p).len(), 2);
    let first = ws.read_with(cx, |ws, _| ws.editor.clone());
    let other = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST other pane", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.split_with(other, crate::app::panes::Side::Right, window, cx));
    cx.run_until_parked();
    let second = ws.read_with(cx, |ws, _| ws.editor.clone());
    assert_ne!(first.entity_id(), second.entity_id(), "two panes");
    ws.update_in(cx, |_, window, cx| window.focus(&second.focus_handle(cx), cx));
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(children(p).len(), 2, "the other pane's ⌘Z takes nothing");
    ws.update_in(cx, |_, window, cx| window.focus(&first.focus_handle(cx), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert!(children(p).is_empty(), "both gone");
    let lib = crate::persistence::open_library().unwrap();
    assert!(lib.contains(p) && lib.contains(other), "the open notes stay");
    let _ = std::fs::remove_dir_all(&src);
}
