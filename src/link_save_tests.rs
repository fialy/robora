//! The Mac's saves check links (link-schemes.md part 5): a link new to
//! its note, to a plainly dangerous target, is saved as its words, with
//! the block's id kept, and said with its target and Copy. A link the
//! note already has, as stored, is never changed. The check is the
//! engine's own, so the Mac stores what the phone and Neovim would.
//! Made-up notes in temporary folders only.

use crate::app::Workspace;
use gpui::{ClipboardItem, Entity, Focusable as _, TestAppContext, VisualTestContext};
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_core::links::link_targets;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, Marks, Pos, RichText, Sel};
use serde_json::json;

/// The notice's words, as the task has them.
const KEPT_AS_TEXT: &str = "A link that wasn\u{2019}t safe was kept as plain text:";

const DANGEROUS: &str = "[t](javascript:alert(1)) [u](VBScript:x) [v](data:text/html,x) [w](file:///Applications/Calculator.app)";

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    (ws, cx)
}

/// A note "SYNC TEST links" with `md` as its body, written by `save`, and
/// open.
fn note_saved_by(ws: &Entity<Workspace>, cx: &mut VisualTestContext, md: &str, save: impl FnOnce(&mut Library)) -> DocId {
    let id = ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST links", None).unwrap();
            sh.library.get_mut(id).unwrap().blocks = from_markdown(md);
            save(&mut sh.library);
            id
        });
        ws.open(id, window, cx);
        id
    });
    cx.run_until_parked();
    let _ = crate::persistence::take_unlinked();
    id
}

fn note(ws: &Entity<Workspace>, cx: &mut VisualTestContext, md: &str) -> DocId {
    note_saved_by(ws, cx, md, crate::persistence::save_changes)
}

/// A note as an older build or another device left it: written past the
/// Mac's check, as a sync round writes a body.
fn old_note(ws: &Entity<Workspace>, cx: &mut VisualTestContext, md: &str) -> DocId {
    note_saved_by(ws, cx, md, |lib| crate::persistence::with_conn(|c| learning_skills_store::save_changes_in(c, lib, 1).unwrap()))
}

/// The note's blocks in the database, read on a connection of its own.
fn stored(id: DocId) -> Vec<Block> {
    let conn = learning_skills_store::open_at(&crate::persistence::db_path()).unwrap();
    learning_skills_store::read_doc_blocks(&conn, id.0 as i64).unwrap()
}

fn texts(bs: &[Block]) -> Vec<String> {
    bs.iter().map(|b| b.text.text.clone()).collect()
}

fn targets(bs: &[Block]) -> Vec<String> {
    let mut t: Vec<String> = link_targets(bs).into_iter().collect();
    t.sort();
    t
}

fn shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Block> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.clone())
}

/// The notice on screen, and what its Copy holds.
fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Option<String>, Option<String>) {
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        (ed.notice.clone(), ed.notice_copy.clone())
    })
}

fn said(ws: &Entity<Workspace>, cx: &mut VisualTestContext, target: &str) {
    assert_eq!(notice(ws, cx), (Some(KEPT_AS_TEXT.to_string()), Some(target.to_string())), "said, with the target behind Copy");
}

/// ⌘V in the open note, the caret at the end of its block `i`.
fn paste(ws: &Entity<Workspace>, cx: &mut VisualTestContext, i: usize, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    ws.update_in(cx, |ws, window, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = &ed.core.doc.blocks[i];
            ed.core.sel = Some(Sel::caret(Pos { block: b.id, offset: b.text.text.len() }));
        });
        let focus = ws.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    cx.dispatch_action(crate::editor::Paste);
    cx.run_until_parked();
}

fn linked(words: &str, target: &str) -> RichText {
    let mut t = RichText::plain("see ");
    t.push(words, Marks { link: Some(target.into()), ..Marks::default() });
    t.push(" now", Marks::default());
    t
}

/// (1) A `javascript:` link pasted into the open note: saved as its
/// words in the same block, the editor showing what was saved, and said.
/// ⌘Z goes back to before the paste and stays there.
#[gpui::test]
fn a_pasted_javascript_link_is_saved_as_words_and_said(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-paste");
    let (ws, cx) = open(cx);
    let id = note(&ws, cx, "An older line.\n");
    let block = stored(id)[0].id;
    paste(&ws, cx, 0, " See [this](javascript:alert(1)) now");
    let now = stored(id);
    assert_eq!(texts(&now), ["An older line. See this now"], "the words are all there");
    assert_eq!(now[0].id, block, "the block keeps its id");
    assert!(targets(&now).is_empty(), "no link is stored: {:?}", now[0].text.runs);
    assert_eq!(shown(&ws, cx), now, "the editor shows what was saved");
    said(&ws, cx, "javascript:alert(1)");
    // Undo: before the paste, not the link again.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        assert!(ed.core.undo());
        cx.notify();
    }));
    cx.run_until_parked();
    assert_eq!(texts(&shown(&ws, cx)), ["An older line."]);
    assert_eq!(texts(&stored(id)), ["An older line."]);
    // Redo brings the pasted link back into the editor: refused again.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        assert!(ed.core.redo());
        cx.notify();
    }));
    cx.run_until_parked();
    assert_eq!(texts(&stored(id)), ["An older line. See this now"]);
    assert!(targets(&stored(id)).is_empty() && targets(&shown(&ws, cx)).is_empty());
}

/// (2) The AI's tools in the app, on the open note and on another, and
/// a reply put into the note: each dangerous link is its words.
#[gpui::test]
fn the_ais_dangerous_links_are_saved_as_words(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-ai");
    let (ws, cx) = open(cx);
    let other = note(&ws, cx, "Other.\n");
    let id = note(&ws, cx, "An older line.\n");
    let block = stored(id)[0].id;
    let call = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, tool: &str, to: DocId, md: &str| {
        let args = json!({ "id_or_slug": to.0.to_string(), "markdown": md });
        let r = ws.update(cx, |ws, cx| ws.apply_tool_call(tool, &args, crate::mcp::Asked::Yes, cx));
        assert!(matches!(r, Ok(crate::mcp::Outcome::Done(_))), "{:?}", r.map(|_| ()));
        cx.run_until_parked();
    };
    call(&ws, cx, "append_to_note", id, "[t](javascript:alert(1))");
    let now = stored(id);
    assert_eq!(texts(&now), ["An older line.", "t"]);
    assert_eq!(now[0].id, block);
    assert!(targets(&now).is_empty(), "{now:?}");
    assert_eq!(shown(&ws, cx), now, "the open note shows what was saved");
    said(&ws, cx, "javascript:alert(1)");
    // Another note, written whole: every kind the rule refuses, and a
    // web link beside them kept.
    call(&ws, cx, "write_note", other, &format!("{DANGEROUS} [ok](https://example.com)"));
    assert_eq!(texts(&stored(other)), ["t u v w ok"]);
    assert_eq!(targets(&stored(other)), ["https://example.com"]);
    // A reply put into the note (`mcp::reply_blocks`).
    let _ = crate::persistence::take_unlinked();
    let i = ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.agent_log.push(crate::agent_panel::Line::Assistant("Read [more](vbscript:x) here.".into()));
            c.agent_log.len() - 1
        })
    });
    ws.update(cx, |ws, cx| ws.insert_reply(i, None, cx)).unwrap();
    cx.run_until_parked();
    let now = stored(id);
    assert!(texts(&now).iter().any(|t| t.contains("Read more here.")), "{:?}", texts(&now));
    assert!(targets(&now).is_empty(), "{now:?}");
    assert_eq!(shown(&ws, cx), now);
}

/// (2) The AI's tools with the app closed (`--mcp-server`): the same.
#[test]
fn the_ais_dangerous_links_are_saved_as_words_with_the_app_closed() {
    let d = crate::persistence::TestDir::new("link-save-direct");
    let conn = crate::persistence::open_at(&crate::persistence::db_path()).unwrap();
    let mut lib = Library::new();
    let id = lib.create_note("SYNC TEST links", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("An older line.\n");
    crate::persistence::save_changes_in(&conn, &mut lib, 1).unwrap();
    let block = lib.get(id).unwrap().blocks[0].id;
    let args = json!({ "id_or_slug": id.0.to_string(), "markdown": DANGEROUS });
    crate::mcp::direct_in(&conn, &crate::mcp::Ctx { assets: &d.0.join("assets"), web_ok: false }, "append_to_note", &args, 2).unwrap();
    let now = learning_skills_store::read_doc_blocks(&conn, id.0 as i64).unwrap();
    assert_eq!(texts(&now), ["An older line.", "t u v w"]);
    assert_eq!(now[0].id, block);
    assert!(targets(&now).is_empty(), "{now:?}");
}

/// (3) A Markdown file imported: its dangerous link is words in the new
/// note, its web link kept, and it's said.
#[gpui::test]
fn an_imported_files_dangerous_link_is_saved_as_words(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-import");
    let (ws, cx) = open(cx);
    let parent = note(&ws, cx, "Parent.\n");
    let src = std::env::temp_dir().join(format!("lsk-link-save-{}-import", std::process::id()));
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    let file = src.join("SYNC TEST a.md");
    std::fs::write(&file, "# Alpha\n\nClick [here](javascript:alert(1)) or [there](https://example.com).\n").unwrap();
    ws.update(cx, |ws, cx| ws.import_markdown(vec![file], cx));
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&src);
    let child = ws.read_with(cx, |ws, cx| ws.lib(cx).children(parent)[0]);
    let now = stored(child);
    assert_eq!(texts(&now), ["Click here or there."]);
    assert_eq!(targets(&now), ["https://example.com"]);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(child).unwrap().blocks.clone()), now, "the library holds what was saved");
    assert!(crate::persistence::take_unlinked().is_empty(), "it was said");
}

/// (4) A scheme split or led by control characters, as a URL parser
/// reads it, through the editor's own save (`save_note`) and the
/// structural one.
#[test]
fn a_link_with_control_characters_in_its_scheme_is_saved_as_words() {
    let _d = crate::persistence::TestDir::new("link-save-control");
    let mut lib = Library::new();
    let id = lib.create_note("SYNC TEST links", None).unwrap();
    crate::persistence::save_changes(&mut lib);
    let bad = ["java\tscript:alert(1)", "\u{1}javascript:x", "da\nta:text/html,x", " \u{1f}\tvb\nscript:x"];
    for (i, t) in bad.iter().enumerate() {
        let mut b = Block::new(BlockId(100 + i as u64), BlockKind::Text);
        b.text = linked("this", t);
        lib.get_mut(id).unwrap().blocks = vec![b];
        // The editor's save, then the structural one, turn about.
        if i % 2 == 0 { crate::persistence::save_note(&mut lib, id) } else { crate::persistence::save_changes(&mut lib) }
        let now = stored(id);
        assert_eq!(now.len(), 1, "{t:?}");
        assert_eq!((now[0].id, &now[0].text), (BlockId(100 + i as u64), &RichText::plain("see this now")), "{t:?}");
        assert_eq!(lib.get(id).unwrap().blocks, now, "{t:?}: the library holds what was saved");
        assert_eq!(crate::persistence::take_unlinked(), [(id, t.to_string())], "{t:?}: to be said");
    }
}

/// (5) Every link the rule keeps is stored exactly as written: web, mail,
/// phone, note and same-note links, a pack link, other apps' schemes, an
/// attachment by name and by a `file:` URL into the files folder.
#[test]
fn safe_links_are_stored_unchanged() {
    let d = crate::persistence::TestDir::new("link-save-safe");
    let files = crate::persistence::assets_dir().join(learning_skills_store::files::DIR);
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("report.pdf"), b"%PDF-1.4\n%made up for a test\n").unwrap();
    let url = format!("file://{}", files.join("report.pdf").display());
    let long = format!("https://example.com/?q={}", "a".repeat(3000));
    let md = format!(
        "[a](https://example.com) [b](HTTP://example.com) [c](mailto:someone@example.com) [d](tel:+31201234567)\n\n\
         [e](note:abc#Heading) [[Some note]] [f](#Heading) [g](robora://pack/abc123)\n\n\
         [h](zotero://select/x) [i](app:x) [j](example.com) [k](report.pdf) [l]({url}) [m]({long})\n"
    );
    let mut lib = Library::new();
    let id = lib.create_note("SYNC TEST links", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown(&md);
    let before = lib.get(id).unwrap().blocks.clone();
    assert_eq!(link_targets(&before).len(), 14, "{:?}", targets(&before));
    crate::persistence::save_changes(&mut lib);
    assert_eq!(stored(id), before);
    // And through the editor's save, each paragraph the other way round.
    lib.get_mut(id).unwrap().blocks.reverse();
    let before = lib.get(id).unwrap().blocks.clone();
    crate::persistence::save_note(&mut lib, id);
    assert_eq!(stored(id), before);
    assert!(crate::persistence::take_unlinked().is_empty(), "nothing to say");
    drop(d);
}

/// (6) A dangerous link the note already holds (an older build's, or
/// another device's by sync) stays exactly as it is when the note is
/// edited elsewhere and saved, by typing or by the AI; a new one beside
/// it is still refused.
#[gpui::test]
fn a_dangerous_link_already_stored_survives_edits_elsewhere_in_its_note(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-old");
    let (ws, cx) = open(cx);
    let id = old_note(&ws, cx, "[old](javascript:void(0))\n\nsecond\n");
    let before = stored(id);
    assert_eq!(targets(&before), ["javascript:void(0)"], "stored as it came");
    // Typed in the other paragraph.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        let b = &ed.core.doc.blocks[1];
        ed.core.sel = Some(Sel::caret(Pos { block: b.id, offset: b.text.text.len() }));
        ed.core.insert(", edited");
        cx.notify();
    }));
    cx.run_until_parked();
    let now = stored(id);
    assert_eq!(texts(&now), ["old", "second, edited"]);
    assert_eq!(now[0], before[0], "the stored link's block is untouched");
    assert_eq!(shown(&ws, cx), now);
    assert_eq!(notice(&ws, cx).1, None, "nothing was said");
    // The AI adds a line.
    let args = json!({ "id_or_slug": id.0.to_string(), "markdown": "third" });
    ws.update(cx, |ws, cx| ws.apply_tool_call("append_to_note", &args, crate::mcp::Asked::Yes, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(stored(id)[0], before[0]);
    assert_eq!(notice(&ws, cx).1, None, "nothing was said");
    // A new dangerous link beside it: that one only.
    paste(&ws, cx, 1, " and [new](javascript:alert(2))");
    let now = stored(id);
    assert_eq!(texts(&now), ["old", "second, edited and new", "third"]);
    assert_eq!(targets(&now), ["javascript:void(0)"]);
    assert_eq!(now[0], before[0]);
    assert_eq!(shown(&ws, cx), now);
    said(&ws, cx, "javascript:alert(2)");
}

/// (7) The same Markdown saved by the Mac and by the engine (the phone's
/// and Neovim's save) is the same rows, byte for byte.
#[test]
fn the_mac_and_the_engine_store_the_same_for_the_same_input() {
    let d = crate::persistence::TestDir::new("link-save-same");
    // Both libraries in one folder, so both have the same files folder.
    let files = d.0.join("assets").join(learning_skills_store::files::DIR);
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("report.pdf"), b"%PDF-1.4\n%made up for a test\n").unwrap();
    let url = format!("file://{}", files.join("report.pdf").display());
    let md = format!(
        "See {DANGEROUS} and [x](JAVASCRIPT:x) here.\n\n\
         - [a](https://example.com) [b](mailto:someone@example.com) [c](tel:+31201234567) [[Some note]] [d](#Heading)\n\
         - [e](zotero://select/x) [f](report.pdf) [g]({url}) [h](file:///etc/hosts) [i](file:/one-slash)\n\n\
         | [j](data:x) | [k](https://example.com) |\n| --- | --- |\n| [l](vbscript:y) | plain |\n"
    );
    let rows = |conn: &rusqlite::Connection| -> Vec<(String, String, String, String, i64)> {
        let mut q = conn.prepare("SELECT kind, text, runs_json, attrs_json, depth FROM blocks ORDER BY doc_id, parent_block IS NOT NULL, parent_block, position").unwrap();
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap().map(Result::unwrap).collect()
    };
    // The Mac.
    let mac = crate::persistence::open_at(&d.0.join("mac.db")).unwrap();
    let mut lib = Library::new();
    let id = lib.create_note("SYNC TEST links", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown(&md);
    crate::persistence::save_changes_in(&mac, &mut lib, 1).unwrap();
    let on_mac = rows(&mac);
    // The engine.
    let path = d.0.join("phone.db");
    let engine = learning_skills_engine::Engine::open(path.to_string_lossy().into_owned(), "SYNC TEST phone".into()).unwrap();
    let uid = engine.create_note(None, "SYNC TEST links".into()).unwrap();
    engine.set_markdown(uid, md.clone()).unwrap();
    let on_phone = rows(&learning_skills_store::open_at(&path).unwrap());
    assert_eq!(on_mac, on_phone);
    // And it's what the rule says: the dangerous ones gone, the rest kept.
    let all: String = on_mac.iter().map(|r| format!("{} {}\n", r.1, r.2)).collect();
    for gone in ["javascript:", "JAVASCRIPT:", "VBScript:", "vbscript:", "data:", "Calculator.app", "/etc/hosts", "one-slash"] {
        assert!(!all.contains(gone), "{gone}: {all}");
    }
    for kept in ["https://example.com", "mailto:someone@example.com", "tel:+31201234567", "zotero://select/x", "report.pdf", url.as_str()] {
        assert!(all.contains(kept), "{kept}: {all}");
    }
    assert!(on_mac[0].1.starts_with("See t u v w and x here."), "{:?}", on_mac[0].1);
    assert_eq!(crate::persistence::take_unlinked().len(), 9, "each one to be said");
}

// ---- how it's said ----

fn waiting(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts())
}

/// (a) One save with three dangerous links: one notice, its count 3, the
/// first target behind Copy; nothing waits behind it and none was replaced.
#[gpui::test]
fn three_links_in_one_save_are_said_once_with_their_count(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-three");
    let (ws, cx) = open(cx);
    let id = note(&ws, cx, "An older line.\n");
    paste(&ws, cx, 0, " [a](javascript:1) [b](vbscript:2) [c](data:text/html,3)");
    assert_eq!(texts(&stored(id)), ["An older line. a b c"]);
    assert!(targets(&stored(id)).is_empty());
    assert_eq!(shown(&ws, cx), stored(id));
    assert_eq!(
        notice(&ws, cx),
        (Some("3 links that weren\u{2019}t safe were kept as plain text:".to_string()), Some("javascript:1".to_string())),
        "one notice, with the count and the first target"
    );
    assert_eq!(waiting(&ws, cx), Vec::<String>::new(), "and only one");
}

/// (b) Twenty-five in one save, more than wait by name: all stored as
/// words, the editor showing what was stored, and one notice whose count
/// is all 25.
#[gpui::test]
fn twenty_five_links_in_one_save_are_all_counted(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-many");
    let (ws, cx) = open(cx);
    let id = note(&ws, cx, "An older line.\n");
    let many: String = (0..25).map(|i| format!(" [l{i}](javascript:{i})")).collect();
    paste(&ws, cx, 0, &many);
    let now = stored(id);
    assert!(targets(&now).is_empty(), "{now:?}");
    assert!(now[0].text.text.ends_with("l23 l24"), "{:?}", texts(&now));
    assert_eq!(shown(&ws, cx), now, "the editor shows what was stored");
    assert_eq!(
        notice(&ws, cx),
        (Some("25 links that weren\u{2019}t safe were kept as plain text:".to_string()), Some("javascript:0".to_string())),
        "the number said is the number kept as words"
    );
    assert_eq!(waiting(&ws, cx), Vec::<String>::new());
    // Nothing is left to be found, and said again, by the next save.
    paste(&ws, cx, 0, " more");
    assert_eq!(waiting(&ws, cx), Vec::<String>::new(), "said once");
    assert!(crate::persistence::take_unlinked().is_empty());
}

/// (c) A notice of something lost is showing, and sync's notices wait
/// behind it: the link's notice replaces none of them, isn't folded into
/// "and n more", and shows after the loss.
#[gpui::test]
fn a_loss_showing_stays_and_the_links_notice_comes_after_it(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-after-loss");
    let (ws, cx) = open(cx);
    let id = note(&ws, cx, "An older line.\n");
    let lost = "SYNC TEST: a title was dropped".to_string();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.queue_loss(lost.clone(), None, Vec::new(), cx);
            // More of sync's than wait one by one.
            for i in 0..7 {
                ed.queue_notice(format!("SYNC TEST: also edited on device {i}"), cx);
            }
        })
    });
    cx.run_until_parked();
    let before = waiting(&ws, cx);
    paste(&ws, cx, 0, " See [this](javascript:alert(1)) now");
    assert!(targets(&stored(id)).is_empty());
    assert_eq!(notice(&ws, cx).0, Some(lost), "the loss still shows");
    let now = waiting(&ws, cx);
    assert_eq!(now.iter().filter(|w| *w == KEPT_AS_TEXT).count(), 1, "it waits, whole: {now:?}");
    assert!(before.iter().all(|w| now.contains(w)), "and pushed none out: {before:?} then {now:?}");
    // The loss's time ends: the link's notice, with its target and Copy.
    cx.executor().advance_clock(std::time::Duration::from_secs(13));
    cx.run_until_parked();
    said(&ws, cx, "javascript:alert(1)");
}

/// (d) The AI writes a dangerous link into a note that isn't the one in
/// front: the notice names that note, and no editor showing it (another
/// pane here, another window) keeps the link.
#[gpui::test]
fn a_link_in_a_note_not_in_front_is_said_by_name_and_gone_from_every_view(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("link-save-elsewhere");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let y = note(&a, acx, "In front.\n");
    let x = a.update(acx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let x = sh.library.create_note("SYNC TEST the other", None).unwrap();
            sh.library.get_mut(x).unwrap().blocks = from_markdown("An older line.\n");
            crate::persistence::save_changes(&mut sh.library);
            x
        })
    });
    // X in the left pane, Y in front on the right.
    a.update_in(acx, |ws, window, cx| {
        ws.open(x, window, cx);
        ws.open_to_the_right(y, window, cx);
    });
    acx.run_until_parked();
    let left = a.read_with(acx, |ws, _| {
        assert_eq!((ws.current, ws.panes.parked[&0].current), (Some(y), Some(x)));
        ws.panes.parked[&0].editor.clone()
    });
    let append = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, md: &str| {
        let _ = crate::persistence::take_unlinked();
        let args = json!({ "id_or_slug": x.0.to_string(), "markdown": md });
        let r = ws.update(cx, |ws, cx| ws.apply_tool_call("append_to_note", &args, crate::mcp::Asked::Yes, cx));
        assert!(matches!(r, Ok(crate::mcp::Outcome::Done(_))));
        cx.run_until_parked();
    };
    // The pane's copy of X holds the link, in step with the library, as a
    // view that took the AI's words before the save's check would.
    let holds = |ed: &Entity<crate::editor::Editor>, cx: &mut VisualTestContext, md: &str| {
        ed.update(cx, |ed, _| {
            ed.core.doc.blocks = from_markdown(md);
            ed.core.touch();
            ed.core.revision()
        })
    };
    let rev = holds(&left, acx, "An older line.\n\n[t](javascript:alert(1))\n");
    a.update(acx, |ws, _| ws.panes.parked.get_mut(&0).unwrap().synced_rev = rev);
    append(&a, acx, "[t](javascript:alert(1))");
    assert_eq!(texts(&stored(x)), ["An older line.", "t"]);
    assert!(targets(&stored(x)).is_empty());
    assert_eq!(
        notice(&a, acx),
        (Some("A link in \u{201c}SYNC TEST the other\u{201d} that wasn\u{2019}t safe was kept as plain text:".to_string()), Some("javascript:alert(1)".to_string())),
        "said by the note's name"
    );
    assert!(targets(&left.read_with(acx, |ed, _| ed.core.doc.blocks.clone())).is_empty(), "the other pane keeps no link");
    assert!(a.read_with(acx, |ws, cx| ws.panes.parked[&0].synced_rev == left.read(cx).core.revision()), "and has nothing to save");

    // A second window on X, holding another such link: gone there too,
    // whichever window hears of it first.
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_window_in(Some(x), window, cx));
    bcx.run_until_parked();
    let there = b.read_with(bcx, |ws, _| ws.editor.clone());
    let rev = holds(&there, bcx, "An older line.\n\nt\n\n[u](vbscript:x)\n");
    b.update(bcx, |ws, _| ws.synced_rev = rev);
    append(&a, acx, "[u](vbscript:x)");
    bcx.run_until_parked();
    assert!(targets(&stored(x)).is_empty());
    assert!(targets(&there.read_with(bcx, |ed, _| ed.core.doc.blocks.clone())).is_empty(), "the other window keeps no link");
    assert!(targets(&left.read_with(acx, |ed, _| ed.core.doc.blocks.clone())).is_empty());
    // Said once, in the window that heard first.
    let all: Vec<String> = [(&a, &mut *acx), (&b, &mut *bcx)]
        .into_iter()
        .flat_map(|(ws, cx)| ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone().into_iter().chain(ws.editor.read(cx).waiting_texts()).collect::<Vec<_>>()))
        .filter(|w| w.contains("kept as plain text"))
        .collect();
    assert_eq!(all.len(), 2, "one notice for each save, none twice: {all:?}");
    assert!(crate::persistence::take_unlinked().is_empty());
}

/// (e) With the app closed (`--mcp-server`) nobody is there to be told:
/// the tool's reply says it, after its usual words, and nothing is left
/// waiting in a process that has no window to say it.
#[test]
fn with_the_app_closed_the_tools_reply_says_links_were_kept_as_text() {
    let d = crate::persistence::TestDir::new("link-save-direct-said");
    let conn = crate::persistence::open_at(&crate::persistence::db_path()).unwrap();
    let mut lib = Library::new();
    let id = lib.create_note("SYNC TEST links", None).unwrap();
    crate::persistence::save_changes_in(&conn, &mut lib, 1).unwrap();
    let cx = crate::mcp::Ctx { assets: &d.0.join("assets"), web_ok: false };
    let said = |parts: Vec<serde_json::Value>| -> Vec<String> { parts.iter().map(|p| p["text"].as_str().unwrap_or_default().to_string()).collect() };
    let call = |md: &str, now| crate::mcp::direct_in(&conn, &cx, "append_to_note", &json!({ "id_or_slug": id.0.to_string(), "markdown": md }), now).unwrap();
    let usual = said(call("plain words", 2));
    assert_eq!(usual.len(), 1, "{usual:?}");
    let one = said(call("[t](javascript:alert(1))", 3));
    assert_eq!(one, [usual[0].clone(), "1 link wasn\u{2019}t safe and was kept as plain text.".to_string()]);
    let many: String = (0..25).map(|i| format!(" [l{i}](javascript:{i})")).collect();
    let more = said(call(&many, 4));
    assert_eq!(more, [usual[0].clone(), "25 links weren\u{2019}t safe and were kept as plain text.".to_string()]);
    assert!(crate::persistence::take_unlinked().is_empty(), "nothing waits where no window takes it");
    assert_eq!(said(call("plain again", 5)), usual, "and a later reply is the usual one");
}
