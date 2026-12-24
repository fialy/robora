//! A save that fails is said, stays said, is retried, and isn't lost at a
//! quit he makes (mac-failed-save-said.md). The store is made to fail by a
//! test hook (`persistence::fail_saves_for_test`); no disk is filled. A
//! made-up library in a test folder.

use crate::app::Workspace;
use crate::persistence::{SaveFail, TestFail, fail_saves_for_test, save_failure};
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use std::time::Duration;

const FULL: &str = "database or disk is full";

fn open<'a>(name: &str, cx: &'a mut TestAppContext) -> (impl Sized + use<>, Entity<Workspace>, DocId, &'a mut VisualTestContext) {
    let dir = crate::persistence::held_test_dir(&format!("save-health-{name}"));
    fail_saves_for_test(None);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let id = s.library.create_note("SYNC TEST save", None).unwrap();
            crate::persistence::save_changes(&mut s.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
    cx.run_until_parked();
    (dir, ws, id, cx)
}

/// Types into the open note's body.
fn type_in(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.editor.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text())
}

fn details(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_details.clone())
}

fn mark(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds("not-saved-mark").is_some()
}

fn wait(secs: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(secs));
    cx.run_until_parked();
}

/// What's stored for the note (its blocks' text), read from the library
/// file through a fresh load.
fn stored(id: DocId) -> String {
    let lib = crate::persistence::load().expect("the test library");
    lib.get(id).map(|d| d.blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

/// 1. Typing while the disk is full: his words for it, still there after
/// 12 s, and the mark.
#[gpui::test]
fn a_full_disk_is_said_and_stays_said(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("full", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    type_in(&ws, "SYNC TEST words", cx);
    assert_eq!(save_failure().map(|f| f.kind), Some(SaveFail::DiskFull));
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS));
    wait(12, cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS), "it stays");
    assert!(mark(cx), "the Not saved mark shows");
    fail_saves_for_test(None);
}

/// 2. The disk has room again: within one retry the words are saved with
/// no edit, "Saved." shows and the mark goes.
#[gpui::test]
fn a_retry_saves_without_another_edit(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("retry", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    type_in(&ws, "SYNC TEST kept", cx);
    // The save after typing has failed too: only the retry is left.
    wait(3, cx);
    assert!(!stored(id).contains("SYNC TEST kept"), "not saved yet");
    fail_saves_for_test(None);
    wait(6, cx);
    assert!(save_failure().is_some(), "nothing has saved it before the retry");
    wait(2, cx);
    assert!(stored(id).contains("SYNC TEST kept"), "saved by the retry");
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::SAVED));
    assert!(!mark(cx), "the mark has gone");
    assert_eq!(save_failure(), None);
}

/// 3. Quitting with the save still failing: the question comes; "Keep as
/// File…" to a folder of his writes the note's Markdown, and a place
/// inside the library's folder is refused.
#[gpui::test]
fn quitting_unsaved_offers_to_keep_a_file(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("quit", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    type_in(&ws, "SYNC TEST to keep", cx);
    let unsaved = ws.update(cx, |ws, cx| crate::save_health::unsaved_markdown(ws.lib(cx)));
    assert!(unsaved.as_deref().is_some_and(|m| m.contains("SYNC TEST save") && m.contains("SYNC TEST to keep")), "{unsaved:?}");
    let out = std::env::temp_dir().join(format!("lsk-save-health-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let file = out.join("unsaved.md");
    crate::save_health::keep_as_file(&file, unsaved.as_deref().unwrap()).unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("SYNC TEST to keep"));
    std::fs::remove_dir_all(&out).unwrap();
    let inside = crate::persistence::db_path().parent().unwrap().join("unsaved.md");
    assert!(crate::save_health::keep_as_file(&inside, "x").is_err(), "never inside the library's folder");
    assert!(!inside.exists());
    assert!(crate::save_health::must_ask_before_quitting(ws.read_with(cx, |ws, cx| ws.lib(cx).is_clean())));
    // The quit asks; Cancel quits nothing.
    let quit = std::rc::Rc::new(std::cell::Cell::new(false));
    let q = quit.clone();
    ws.update_in(cx, |ws, window, cx| ws.before_leaving(window, cx, move |_, _| q.set(true)));
    assert!(cx.has_pending_prompt(), "he's asked");
    cx.simulate_prompt_answer(crate::save_health::CANCEL);
    cx.run_until_parked();
    assert!(!quit.get(), "Cancel quits nothing");
    fail_saves_for_test(None);
}

/// 4. Quitting with everything saved: nothing to ask.
#[gpui::test]
fn quitting_saved_asks_nothing(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("quit-clean", cx);
    type_in(&ws, "SYNC TEST saved", cx);
    assert!(!crate::save_health::must_ask_before_quitting(ws.read_with(cx, |ws, cx| ws.lib(cx).is_clean())));
    let quit = std::rc::Rc::new(std::cell::Cell::new(false));
    let q = quit.clone();
    ws.update_in(cx, |ws, window, cx| ws.before_leaving(window, cx, move |_, _| q.set(true)));
    assert!(!cx.has_pending_prompt(), "nothing to ask");
    assert!(quit.get(), "it quits at once");
}

/// 5. An AI tool edit with the store failing: the AI hears it, he's told,
/// and the edit stays on screen.
#[gpui::test]
fn an_ai_edit_that_cant_be_saved_is_said(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("ai", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    let args = serde_json::json!({ "id_or_slug": id.0.to_string(), "markdown": "SYNC TEST from the AI" });
    let out = ws.update(cx, |ws, cx| ws.apply_tool_call("append_to_note", &args, crate::mcp::Asked::No, cx).map(|_| ()));
    cx.run_until_parked();
    assert!(out.is_err_and(|e| e.contains("couldn't be saved")), "the AI hears it");
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS), "he's told");
    let shown = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().any(|b| b.text.text.as_str().contains("SYNC TEST from the AI")));
    assert!(shown, "the edit stays on screen");
    fail_saves_for_test(None);
}

/// 6. A rename with the store failing: the same notice and mark.
#[gpui::test]
fn a_rename_that_cant_be_saved_is_said(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("rename", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            s.library.get_mut(id).unwrap().title = learning_skills_core::RichText::plain("SYNC TEST renamed");
            s.library.mark_dirty(id);
            crate::persistence::save_changes(&mut s.library);
        })
    });
    cx.run_until_parked();
    assert!(mark(cx));
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS));
    fail_saves_for_test(None);
}

/// 7. The library won't open: its own words, the raw error behind Copy
/// details only.
#[gpui::test]
fn a_library_that_wont_open_is_said(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("open", cx);
    fail_saves_for_test(Some(TestFail::Open("unable to open database file".into())));
    type_in(&ws, "SYNC TEST x", cx);
    assert_eq!(save_failure().map(|f| f.kind), Some(SaveFail::NotOpened));
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::NOT_OPENED_WORDS));
    assert!(details(&ws, cx).is_some_and(|d| d.contains("unable to open database file")), "the raw error is behind Copy details");
    assert!(!notice(&ws, cx).unwrap().contains("unable to open"), "and not in the words");
    fail_saves_for_test(None);
}

/// A delete's Undo still gets through while a failed save is said, and
/// the failed save's notice comes back after it; other notices wait.
#[gpui::test]
fn an_undo_gets_through_a_failed_save(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("undo", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    type_in(&ws, "SYNC TEST y", cx);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice("SYNC TEST waits".into(), cx)));
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS), "a plain notice waits");
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice_with_undo("Deleted \u{201C}SYNC TEST z\u{201D}.".into(), "uid-z".into(), cx)));
    assert_eq!(notice(&ws, cx).as_deref(), Some("Deleted \u{201C}SYNC TEST z\u{201D}."), "the Undo shows at once");
    cx.executor().advance_clock(crate::trash_ui::UNDO_FOR + Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS), "the failed save's notice is back");
    fail_saves_for_test(None);
}

/// The red close button on the last window, with a save still failing:
/// the same question as Close Window, and the window stays until it's
/// answered. With everything saved it just closes.
#[gpui::test]
fn the_close_button_asks_too(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("close-button", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    type_in(&ws, "SYNC TEST unsaved", cx);
    assert!(!cx.simulate_close(), "the window stays");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "he's asked");
    cx.simulate_prompt_answer(crate::save_health::CANCEL);
    cx.run_until_parked();
    fail_saves_for_test(None);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| crate::persistence::save_changes(&mut s.library)));
    assert!(cx.simulate_close(), "saved: it closes");
}

/// The kept file names each note by its title above its text, an
/// untitled one as "Untitled".
#[gpui::test]
fn the_kept_file_names_each_note(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("titles", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    let other = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let other = s.library.create_note("", None).unwrap();
            if let Some(d) = s.library.get_mut(other) {
                let mut b = learning_skills_core::Block::new(learning_skills_core::BlockId(77), learning_skills_core::BlockKind::Text);
                b.text = learning_skills_core::RichText::plain("SYNC TEST untitled text");
                d.blocks = vec![b];
            }
            s.library.mark_dirty(other);
            s.library.mark_dirty(id);
            other
        })
    });
    let md = ws.update(cx, |ws, cx| crate::save_health::unsaved_markdown(ws.lib(cx))).unwrap();
    let titled = md.find("# SYNC TEST save").expect("the note's title");
    let untitled = md.find("# Untitled").expect("an untitled note's heading");
    let text = md.find("SYNC TEST untitled text").expect("its text");
    assert!(untitled < text && titled != untitled, "{md}");
    let _ = other;
    fail_saves_for_test(None);
}

/// Keep with nothing to put in a file (only a deletion waits): said, and
/// nothing quits.
#[gpui::test]
fn an_empty_keep_says_so_and_quits_nothing(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open("empty-keep", cx);
    // Another note than the open one, saved; then only its deletion waits.
    let other = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let other = s.library.create_note("SYNC TEST other", None).unwrap();
            crate::persistence::save_changes(&mut s.library);
            other
        })
    });
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.remove(other)));
    assert!(ws.update(cx, |ws, cx| crate::save_health::unsaved_markdown(ws.lib(cx))).is_none());
    let quit = std::rc::Rc::new(std::cell::Cell::new(false));
    let q = quit.clone();
    ws.update_in(cx, |ws, window, cx| ws.before_leaving(window, cx, move |_, _| q.set(true)));
    assert!(cx.has_pending_prompt(), "he's asked");
    cx.simulate_prompt_answer(crate::save_health::KEEP);
    cx.run_until_parked();
    assert!(!quit.get(), "nothing quits");
    assert!(!cx.has_pending_prompt(), "no save panel for nothing");
    let all = ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        ed.notice_text().into_iter().chain(ed.waiting_texts()).collect::<Vec<_>>()
    });
    assert!(all.iter().any(|n| n == crate::save_health::NOTHING_TO_KEEP), "{all:?}");
    // Then the failure's words come back: it still isn't saved.
    cx.executor().advance_clock(Duration::from_secs(7));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS));
    fail_saves_for_test(None);
}

/// Keep, and the file can't be written (here: a place inside the
/// library's folder): "Not kept" is said at once, over the failure's
/// words, and nothing quits.
#[gpui::test]
fn a_keep_that_can_t_be_written_says_so_at_once(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("keep-refused", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            s.library.mark_dirty(id);
            crate::persistence::save_changes(&mut s.library);
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS), "the failure is said");
    let quit = std::rc::Rc::new(std::cell::Cell::new(false));
    let q = quit.clone();
    ws.update_in(cx, |ws, window, cx| ws.before_leaving(window, cx, move |_, _| q.set(true)));
    assert!(cx.has_pending_prompt(), "he's asked");
    cx.simulate_prompt_answer(crate::save_health::KEEP);
    cx.run_until_parked();
    let inside = crate::persistence::db_path().parent().unwrap().join("SYNC TEST kept.md");
    cx.simulate_new_path_selection(|_| Some(inside.clone()));
    cx.run_until_parked();
    assert!(!quit.get(), "nothing quits");
    assert!(!inside.exists(), "nothing written there");
    let shown = notice(&ws, cx).unwrap_or_default();
    assert!(shown.starts_with("Not kept:"), "said at once: {shown}");
    fail_saves_for_test(None);
}

/// While saves keep failing, sync losses still get their turn: each is
/// shown once, in order, for its whole time, and the failure's words are
/// back between them and after them. Nothing waits for a save that may
/// not come, nothing is dropped and nothing is said twice.
#[gpui::test]
fn losses_get_through_while_saves_fail(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("losses-through", cx);
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            s.library.mark_dirty(id);
            crate::persistence::save_changes(&mut s.library);
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::DISK_FULL_WORDS));
    let one = "SYNC TEST one: a title was dropped".to_string();
    let two = "SYNC TEST two: a title was dropped".to_string();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.queue_loss(one.clone(), None, Vec::new(), cx);
            ed.queue_loss(two.clone(), None, Vec::new(), cx);
        })
    });
    cx.run_until_parked();
    // What shows, a second at a time, for two minutes.
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..120 {
        if let Some(n) = notice(&ws, cx)
            && seen.last() != Some(&n)
        {
            seen.push(n);
        }
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }
    let failed = crate::save_health::DISK_FULL_WORDS.to_string();
    assert_eq!(seen, vec![one, failed.clone(), two, failed], "each loss once, the failure between and after");
    fail_saves_for_test(None);
}

/// A loss showing keeps its time when the failure changes its words (a
/// full disk, then another error); the new words follow it.
#[gpui::test]
fn a_loss_showing_isn_t_replaced_by_new_failure_words(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("loss-kept", cx);
    let fail_now = |raw: &str, ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        fail_saves_for_test(Some(TestFail::Save(raw.into())));
        ws.update(cx, |ws, cx| {
            ws.shared.update(cx, |s, _| {
                s.library.mark_dirty(id);
                crate::persistence::save_changes(&mut s.library);
            });
            cx.notify();
        });
        cx.run_until_parked();
    };
    fail_now(FULL, &ws, cx);
    let lost = "SYNC TEST: a title was dropped".to_string();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.queue_loss(lost.clone(), None, Vec::new(), cx)));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), Some(lost.clone()), "the loss shows");
    fail_now("disk I/O error", &ws, cx);
    assert_eq!(notice(&ws, cx), Some(lost), "still the loss");
    cx.executor().advance_clock(Duration::from_secs(13));
    cx.run_until_parked();
    let after = notice(&ws, cx).unwrap_or_default();
    assert!(after != crate::save_health::DISK_FULL_WORDS && after.starts_with("Robora couldn"), "then the new words: {after}");
    fail_saves_for_test(None);
}

/// A loss showing keeps its time when the save starts working again:
/// "Saved." comes after it, not over it.
#[gpui::test]
fn a_loss_showing_keeps_its_time_when_the_save_recovers(cx: &mut TestAppContext) {
    let (_dir, ws, id, cx) = open("loss-recovers", cx);
    let save = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| {
            ws.shared.update(cx, |s, _| {
                s.library.mark_dirty(id);
                crate::persistence::save_changes(&mut s.library);
            });
            cx.notify();
        });
        cx.run_until_parked();
    };
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    save(&ws, cx);
    let lost = "SYNC TEST: a title was dropped".to_string();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.queue_loss(lost.clone(), None, Vec::new(), cx)));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), Some(lost.clone()), "the loss shows");
    fail_saves_for_test(None);
    save(&ws, cx);
    assert_eq!(notice(&ws, cx), Some(lost), "still the loss when the save works");
    cx.executor().advance_clock(Duration::from_secs(13));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::SAVED), "then \u{201C}Saved.\u{201D}");
}
