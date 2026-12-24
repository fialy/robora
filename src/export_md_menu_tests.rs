//! Export as Markdown from the row menu: the questions, the dialogs, the
//! files written and the summary, in a window, on a made-up library.

use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::format::markdown::{from_markdown, to_markdown};
use std::fs;

fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workspace>, &'a mut VisualTestContext, impl Sized + use<>) {
    let dir = crate::persistence::held_test_dir(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    (ws, cx, dir)
}

/// Biology ▸ Cells (a picture), Genetics ▸ DNA, and a locked Secret plans
/// with a note under it.
fn notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> [DocId; 5] {
    let assets = crate::persistence::assets_dir();
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("3fa2c1-cell.png"), b"cell picture").unwrap();
    let ids = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let root = lib.create_note("SYNC TEST Biology", None).unwrap();
            let cells = lib.create_note("Cells", Some(root)).unwrap();
            lib.get_mut(cells).unwrap().blocks = from_markdown("Small.\n\n![](3fa2c1-cell.png)");
            let g = lib.create_note("Genetics", Some(root)).unwrap();
            let dna = lib.create_note("DNA", Some(g)).unwrap();
            let secret = lib.create_note("Secret plans", Some(root)).unwrap();
            lib.get_mut(secret).unwrap().blocks = from_markdown("The vault code.");
            let under = lib.create_note("Under the secret", Some(secret)).unwrap();
            let s = lib.slug(secret).unwrap().to_string();
            lib.get_mut(dna).unwrap().blocks = from_markdown(&format!("See [[{s}]]."));
            crate::persistence::save_changes(lib);
            let _ = under;
            [root, cells, g, dna, secret]
        })
    });
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[ids[4]], true).unwrap());
    cx.run_until_parked();
    ids
}

fn out_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsx-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn everything(dir: &Path) -> String {
    let mut s = String::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            s.push_str(&p.display().to_string());
            s.push('\n');
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(t) = fs::read_to_string(&p) {
                s.push_str(&t);
            }
        }
    }
    s
}

fn library(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(DocId, String)> {
    ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut v: Vec<_> = super::notes_in(lib, lib.roots()[0], true).into_iter().filter_map(|id| lib.get(id).map(|d| (id, to_markdown(d)))).collect();
        v.sort_by_key(|(id, _)| id.0);
        v
    })
}

#[gpui::test]
fn the_row_menu_offers_one_note_and_with_its_children_only_when_it_has_some(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "export-menu-items");
    let [root, cells, ..] = notes(&ws, cx);
    let n = |id, cx: &mut VisualTestContext| ws.update(cx, |ws, cx| menu_items(ws, id, crate::sidebar::close_row_menu, cx).len());
    // Markdown and PDF, each for the note and (with children) its tree.
    assert_eq!(n(root, cx), 4);
    assert_eq!(n(cells, cx), 2);
}

/// The tree, standard links: asked about the locked note with the
/// plain-text line, left out; the folder picked; the files written; the
/// summary on screen; the library as it was.
#[gpui::test]
fn a_tree_export_from_the_menu_leaves_the_locked_note_out(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "export-menu-tree");
    let [root, ..] = notes(&ws, cx);
    let before = library(&ws, cx);
    let out = out_dir("menu-tree");
    ws.update_in(cx, |ws, window, cx| ws.export_markdown(root, true, window, cx));
    cx.run_until_parked();
    assert!(cx.pending_prompt().is_some_and(|(q, _)| q.contains("as Markdown")), "{:?}", cx.pending_prompt());
    cx.simulate_prompt_answer(STANDARD);
    cx.run_until_parked();
    let (q, detail) = cx.pending_prompt().expect("the locked question");
    assert!(q.contains("1 note here is locked from the AI") && detail == PLAIN_TEXT, "{q} / {detail}");
    cx.simulate_prompt_answer(LEAVE_OUT);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    let picked = out.clone();
    cx.simulate_path_prompt_response(move |o| {
        assert!(o.directories && !o.files);
        Some(vec![picked])
    });
    cx.run_until_parked();
    let (title, detail) = cx.pending_prompt().expect("the summary");
    assert_eq!(title, "Exported 4 notes and 1 file.");
    assert!(detail.contains("1 note locked from the AI was left out, with 1 note under it."), "{detail}");
    assert!(detail.contains("in the order of your tree:\nSYNC TEST Biology.md\nCells.md\nGenetics/Genetics.md\nGenetics/DNA.md"), "{detail}");
    let root_dir = out.join("SYNC TEST Biology");
    assert_eq!(fs::read(root_dir.join("assets/3fa2c1-cell.png")).unwrap(), b"cell picture");
    assert!(fs::read_to_string(root_dir.join("Cells.md")).unwrap().contains("![](assets/3fa2c1-cell.png)"));
    assert!(fs::read_to_string(root_dir.join("Genetics/DNA.md")).unwrap().contains("See a locked note."));
    let all = everything(&out) + &title + &detail;
    for leak in ["Secret plans", "vault code", "Under the secret"] {
        assert!(!all.contains(leak), "{leak}: {all}");
    }
    cx.simulate_prompt_answer("OK");
    assert_eq!(library(&ws, cx), before, "the library as it was");
    assert_eq!(crate::persistence::read_meta(LINKS_KEY).as_deref(), Some("standard"));
    let _ = fs::remove_dir_all(&out);
}

/// One note, the links he chose last time first: the save dialog, the
/// file and its copy beside it.
#[gpui::test]
fn one_note_goes_to_the_save_dialogs_path(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "export-menu-one");
    let [_, cells, ..] = notes(&ws, cx);
    crate::persistence::write_meta(LINKS_KEY, "standard");
    let out = out_dir("menu-one");
    ws.update_in(cx, |ws, window, cx| ws.export_markdown(cells, false, window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer(OBSIDIAN);
    cx.run_until_parked();
    // Nothing locked in it: no second question.
    assert!(cx.did_prompt_for_new_path(), "{:?}", cx.pending_prompt());
    let file = out.join("Cells.md");
    let f = file.clone();
    cx.simulate_new_path_selection(move |_| Some(f));
    cx.run_until_parked();
    assert_eq!(cx.pending_prompt().map(|p| p.0).as_deref(), Some("Exported 1 note and 1 file."));
    assert!(fs::read_to_string(&file).unwrap().contains("![](assets/3fa2c1-cell.png)"));
    assert!(out.join("assets/3fa2c1-cell.png").exists());
    assert_eq!(crate::persistence::read_meta(LINKS_KEY).as_deref(), Some("wiki"));
    cx.simulate_prompt_answer("OK");
    let _ = fs::remove_dir_all(&out);
}

/// The locked note itself: asked, and Cancel exports nothing (no dialog).
/// Include exports it.
#[gpui::test]
fn a_locked_note_is_exported_only_when_he_says_so(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "export-menu-locked");
    let [.., secret] = notes(&ws, cx);
    let out = out_dir("menu-locked");
    ws.update_in(cx, |ws, window, cx| ws.export_markdown(secret, false, window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer(OBSIDIAN);
    cx.run_until_parked();
    let (q, detail) = cx.pending_prompt().expect("asked");
    assert!(q.contains("This note is locked from the AI") && detail == PLAIN_TEXT, "{q}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_new_path() && !cx.has_pending_prompt());
    ws.update_in(cx, |ws, window, cx| ws.export_markdown(secret, false, window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer(OBSIDIAN);
    cx.run_until_parked();
    cx.simulate_prompt_answer(INCLUDE);
    cx.run_until_parked();
    let file = out.join("Secret plans.md");
    let f = file.clone();
    cx.simulate_new_path_selection(move |_| Some(f));
    cx.run_until_parked();
    assert!(fs::read_to_string(&file).unwrap().contains("The vault code."));
    cx.simulate_prompt_answer("OK");
    let _ = fs::remove_dir_all(&out);
}

/// Return presses the first button: for a locked note it's Cancel, and
/// for a tree it's Leave Them Out. Answered so, nothing is written.
#[gpui::test]
fn the_default_answer_never_exports_a_locked_note(cx: &mut TestAppContext) {
    for (root, n) in [(true, 1), (false, 1), (false, 3)] {
        let (_, buttons) = locked_question(root, n);
        assert!(!buttons[0].is_cancel() && buttons[0].label() != INCLUDE, "Return: {root} {n}");
        let focused = mac_focus(&buttons).map(|i| buttons[i].label().to_string());
        assert!(focused.as_deref().is_some_and(|f| f != INCLUDE), "Space: {root} {n} {focused:?}");
        assert!(buttons.iter().any(|b| b.label() == "Cancel"), "Escape");
    }
    let (ws, cx, _dir) = open(cx, "export-menu-default");
    let [.., secret] = notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.export_markdown(secret, false, window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer(OBSIDIAN);
    cx.run_until_parked();
    let first = locked_question(true, 1).1[0].label().to_string();
    cx.simulate_prompt_answer(&first);
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_new_path() && !cx.has_pending_prompt());
    // The focused one and Cancel export nothing either.
    for answer in ["Cancel".to_string(), locked_question(true, 1).1[mac_focus(&locked_question(true, 1).1).unwrap()].label().to_string()] {
        ws.update_in(cx, |ws, window, cx| ws.export_markdown(secret, false, window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer(OBSIDIAN);
        cx.run_until_parked();
        cx.simulate_prompt_answer(&answer);
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path() && !cx.has_pending_prompt(), "{answer}");
    }
}

/// Where gpui_platform_macos's `prompt` puts the first focus: the last
/// button that isn't cancel-type, if it isn't the first.
pub(crate) fn mac_focus(buttons: &[PromptButton]) -> Option<usize> {
    buttons.iter().enumerate().rev().find(|(_, b)| !b.is_cancel()).map(|(i, _)| i).filter(|&i| i > 0)
}

/// Include Them covers the notes counted when he was asked: one locked
/// afterwards is left out.
#[gpui::test]
fn a_note_locked_after_the_question_is_left_out(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "export-menu-late-lock");
    let [root, cells, ..] = notes(&ws, cx);
    let out = out_dir("menu-late-lock");
    ws.update_in(cx, |ws, window, cx| ws.export_markdown(root, true, window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer(OBSIDIAN);
    cx.run_until_parked();
    cx.simulate_prompt_answer(INCLUDE);
    cx.run_until_parked();
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[cells], true).unwrap());
    let picked = out.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
    cx.run_until_parked();
    let root_dir = out.join("SYNC TEST Biology");
    assert!(fs::read_to_string(root_dir.join("Secret plans/Secret plans.md")).unwrap().contains("The vault code."));
    assert!(!root_dir.join("Cells.md").exists() && !root_dir.join("assets/3fa2c1-cell.png").exists(), "{}", everything(&out));
    cx.simulate_prompt_answer("OK");
    let _ = fs::remove_dir_all(&out);
}

/// The copy the plan runs on, off the main thread, plans exactly as the
/// library does: links to notes outside the export (by slug and by
/// title) and to a locked one, the tree's order, the front matter.
#[gpui::test]
fn the_copy_plans_as_the_library_does(cx: &mut TestAppContext) {
    let (ws, cx, _dir) = open(cx, "export-menu-copy");
    let [root, _, genetics, dna, secret] = notes(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let other = lib.create_note("Elsewhere", None).unwrap();
            lib.get_mut(other).unwrap().blocks = from_markdown("Not exported.");
            let s = lib.slug(other).unwrap().to_string();
            lib.get_mut(dna).unwrap().blocks = from_markdown(&format!("See [[{s}]], [[Elsewhere]], [[Genetics]] and [[Secret plans]]."));
        })
    });
    for (at, with_children, include) in [(root, true, false), (root, true, true), (genetics, true, false), (dna, false, false)] {
        ws.update(cx, |ws, cx| {
            let snap = super::snapshot(ws, at, with_children, cx).unwrap();
            let lib = ws.lib(cx);
            let now = super::Now::take(lib, &snap, at, with_children, include);
            let ask = |l| {
                let locked = |n| now.locked.contains(&n);
                let uid = |n| snap.uids.get(&n).cloned();
                let source = |k: &learning_skills_core::BlockKind| crate::export_md::source_for(k, &snap.assets, &snap.audio);
                export::plan(&Ask { lib: l, root: at, with_children, links: Links::Standard, include_locked: false, locked: &locked, uid: &uid, source: &source, assets: ASSETS }).unwrap()
            };
            let (real, copied) = (ask(lib), ask(&now.lib));
            assert_eq!(copied, real, "{at:?} {with_children} {include}");
            assert!(include || everything_of(&copied).contains("a locked note"));
            assert_eq!(now.locked.contains(&secret), !include);
        });
    }
}

fn everything_of(p: &Plan) -> String {
    p.files.iter().map(|f| f.text.as_str()).collect()
}
