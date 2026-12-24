//! A note the chat has read, moved under a note locked from AI (any way:
//! a drag or Move to, the AI's own move, an undo, a restore): the chats
//! are cut as a lock cuts them. The next turn of every provider has
//! nothing from before; Live stops in every window (chat-cut-fixes.md,
//! part 0). A temporary library, made-up notes only.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::{Provider, Workspace};
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use learning_skills_core::tree_drop::DropAt;

const SECRET: &str = "MOVED-SECRET";

struct Notes {
    /// Read by the chat.
    n: DocId,
    /// Locked from AI.
    p: DocId,
    /// Open, never locked.
    q: DocId,
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, Notes, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    let notes = ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        // The one chat is the app's: a fresh one per library.
        ws.chat.update(cx, |c, cx| _ = c.new_chat(cx));
        ws.shared.update(cx, |sh, _| {
            let mut make = |title: &str, body: &str| {
                let id = sh.library.create_note(title, None).unwrap();
                sh.library.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown(body);
                id
            };
            let n = make("SYNC TEST moved", &format!("{SECRET} words"));
            let p = make("SYNC TEST locked", "the locked one");
            let q = make("SYNC TEST open", "an open one");
            crate::persistence::save_changes(&mut sh.library);
            Notes { n, p, q }
        })
    });
    crate::persistence::with_conn(|c| {
        // As at launch: the locks are marks, so a lock is inherited.
        crate::ai_lock::move_lists_in(c).unwrap();
        crate::ai_lock_ui::set_in(c, &[notes.p], true).unwrap();
    });
    cx.run_until_parked();
    (ws, notes, cx)
}

/// One turn with `provider` about the open note `about`, answered with
/// `answer`: what was sent to it, as text.
fn turn(ws: &Entity<Workspace>, provider: Provider, about: DocId, text: &str, answer: &str, cx: &mut VisualTestContext) -> String {
    ws.update_in(cx, |ws, window, cx| ws.open(about, window, cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = provider;
            match provider {
                Provider::Claude => {
                    let (tx, rx) = async_channel::unbounded();
                    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(answer.into()))).unwrap();
                    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: answer.into(), is_error: false, session: None, resume_failed: false })).unwrap();
                    tx.send_blocking(RunEvent::Done).unwrap();
                    c.fake_runs.push_back(rx);
                }
                Provider::Ollama => {
                    let (tx, rx) = async_channel::unbounded();
                    tx.send_blocking(crate::ollama::OllamaEvent::AssistantText(answer.into())).unwrap();
                    c.fake_ollama.push_back(rx);
                    // Held open: the history it was sent is read below.
                    std::mem::forget(tx);
                }
                #[cfg(feature = "openrouter")]
                Provider::OpenRouter => {
                    let (tx, rx) = async_channel::unbounded();
                    tx.send_blocking(crate::openrouter::Event::Text(answer.into())).unwrap();
                    tx.send_blocking(crate::openrouter::Event::Done(Default::default())).unwrap();
                    c.fake_openrouter.push_back(rx);
                }
                _ => unreachable!(),
            }
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let sent = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        match provider {
            Provider::Claude => c.prompts.last().cloned().unwrap_or_default(),
            // The history, and the message that goes after it.
            Provider::Ollama => format!("{}\n{}", serde_json::to_string(&c.ollama_history).unwrap(), c.ollama_sent.last().cloned().unwrap_or_default()),
            #[cfg(feature = "openrouter")]
            Provider::OpenRouter => serde_json::to_string(&c.openrouter_sent.last().cloned().unwrap_or_default()).unwrap(),
            _ => unreachable!(),
        }
    });
    if provider == Provider::Ollama {
        // Ended as Stop ends it, so the next turn can start.
        ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
        cx.run_until_parked();
    }
    sent
}

fn move_into(ws: &Entity<Workspace>, id: DocId, at: DropAt, cx: &mut VisualTestContext) {
    assert!(ws.update(cx, |ws, cx| ws.move_doc_to(id, at, crate::sidebar::Slot::Tree, cx)));
    cx.run_until_parked();
}

fn is_cut(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).is_cut())
}

/// Every provider: N read, N moved under locked P; the next turn has none
/// of N's text and none of the first turn's words.
#[gpui::test]
fn a_move_under_a_lock_cuts_every_providers_next_turn(cx: &mut TestAppContext) {
    #[cfg(feature = "openrouter")]
    let providers = [Provider::Claude, Provider::Ollama, Provider::OpenRouter];
    #[cfg(not(feature = "openrouter"))]
    let providers = [Provider::Claude, Provider::Ollama];
    for provider in providers {
        let _g = crate::persistence::held_test_dir(&format!("move-lock-{provider:?}"));
        let (ws, notes, cx) = open(cx);
        let first = turn(&ws, provider, notes.n, "FIRST-QUESTION about it", &format!("It says {SECRET}."), cx);
        assert!(first.contains(SECRET), "{provider:?}: before the move it went along: {first}");
        move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
        assert!(is_cut(&ws, cx), "{provider:?}: the open chat is cut");
        let next = turn(&ws, provider, notes.q, "SECOND-QUESTION", "ok", cx);
        assert!(!next.contains(SECRET) && !next.contains("FIRST-QUESTION"), "{provider:?}: {next}");
        assert!(next.contains("SECOND-QUESTION"), "{provider:?}: {next}");
        drop(ws);
    }
}

/// A move that leaves N readable cuts nothing; out from under a lock
/// neither; back under it cuts.
#[gpui::test]
fn only_a_move_that_closes_a_note_cuts(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-only-closing");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    assert!(!is_cut(&ws, cx), "still readable: no cut");
    move_into(&ws, notes.n, DropAt::End, cx);
    assert!(!is_cut(&ws, cx));
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert!(is_cut(&ws, cx), "under the lock: cut");
    // Out again, read again, and back: a second cut, at the new place.
    move_into(&ws, notes.n, DropAt::End, cx);
    let before = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
    turn(&ws, Provider::Claude, notes.n, "again", SECRET, cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    let cut_at = ws.read_with(cx, |ws, cx| ws.chat.read(cx).since_the_cut().len());
    assert_eq!(cut_at, 0, "everything said so far is behind the cut");
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len()) > before);
}

/// The chat read a child; its parent is moved under the lock: the child
/// reads locked too, so the chats are cut.
#[gpui::test]
fn moving_the_parent_of_a_read_note_cuts(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-parent");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    assert!(!is_cut(&ws, cx));
    move_into(&ws, notes.q, DropAt::Into(notes.p), cx);
    assert!(is_cut(&ws, cx));
}

/// The AI's own move tool can't put a note under a locked one (refused)
/// or, if it does, cuts. And its Undo: N was under P when the AI moved it
/// out; P has been locked since; the Undo puts N back under it, closed:
/// cut.
#[gpui::test]
fn the_ais_move_and_its_undo_cut_too(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-ai");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    let mv = |ws: &Entity<Workspace>, parent: DocId, cx: &mut VisualTestContext| {
        let args = serde_json::json!({ "note": notes.n.0.to_string(), "parent": parent.0.to_string() });
        let out = ws.update_in(cx, |ws, window, cx| ws.run_command("note.move", &args, crate::app::commands::By::Ai, window, cx));
        cx.run_until_parked();
        out
    };
    let out = mv(&ws, notes.p, cx);
    let under = ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)) == Some(notes.p);
    assert!(if under { is_cut(&ws, cx) } else { out.is_err() }, "{out:?}");
    // N under Q (open); the AI moves it to the top, as a journal entry.
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    turn(&ws, Provider::Claude, notes.n, "about it again", SECRET, cx);
    let snap = ws.read_with(cx, |ws, cx| crate::ai_journal::Snapshot::take(ws.lib(cx), &[notes.n]));
    let args = serde_json::json!({ "note": notes.n.0.to_string() });
    ws.update_in(cx, |ws, window, cx| ws.run_command("note.move", &args, crate::app::commands::By::Ai, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), None);
    let entry = ws.read_with(cx, |ws, cx| snap.entry(ws.lib(cx))).expect("an undoable move");
    let id = entry.id;
    crate::ai_journal::journal().push(entry);
    // Q locked with no cut (as a pulled lock is today), and read again.
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[notes.q]).unwrap());
    let cut_before = ws.read_with(cx, |ws, cx| ws.chat.read(cx).since_the_cut().len());
    assert!(cut_before > 0);
    ws.update(cx, |ws, cx| _ = ws.undo_ai_entry(id, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), Some(notes.q), "back under Q");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).since_the_cut().len()), 0, "the undo cut");
}

/// The reviewer's subtree cases: N with its own Hands Off moved under the
/// lock reads Locked now, held by the lock above (lock-holds-below.md,
/// 2026-12-23; before, its Hands Off kept it readable and nothing was
/// cut), so the chats that read it are cut; between two locked parents
/// nothing is newly closed (no cut).
#[gpui::test]
fn a_hands_off_note_moved_under_a_lock_is_cut_and_one_locked_already_isnt(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-own-marks");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.n).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert!(is_cut(&ws, cx), "held by the lock above: the chats that read it are cut");
    // Q locked too: N between the two. A turn after the cut, so a new cut
    // would show.
    turn(&ws, Provider::Claude, notes.q, "about Q", "q", cx);
    let since = ws.read_with(cx, |ws, cx| ws.chat.read(cx).since_the_cut().len());
    assert!(since > 0);
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[notes.q]).unwrap());
    move_into(&ws, notes.n, DropAt::End, cx);
    let n = notes.n;
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[n]).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).since_the_cut().len()), since, "locked all along: no new cut");
}

/// Restored from Deleted Notes under a parent that was locked meanwhile
/// without a cut (as a lock that arrives by sync is, until part 1): the
/// restored note reads locked, so the chats are cut.
#[gpui::test]
fn a_restore_under_a_locked_parent_cuts(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-restore");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    let mut uid = String::new();
    crate::persistence::with_conn(|c| uid = c.query_row("SELECT uid FROM cards WHERE id = ?1", [notes.n.0 as i64], |r| r.get(0)).unwrap());
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(notes.n, Some(1), window, cx));
    cx.run_until_parked();
    // Q locked with no cut: what a pulled lock does today.
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[notes.q]).unwrap());
    assert!(!is_cut(&ws, cx));
    ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&uid, window, cx));
    cx.run_until_parked();
    assert!(is_cut(&ws, cx), "put back under a locked note: cut");
}

/// The same restore from the Deleted Notes panel (the ⋯ menu's), by
/// Return on its row: the chats are cut as by `restore_deleted`.
#[gpui::test]
fn a_restore_from_the_panel_under_a_locked_parent_cuts(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-restore-panel");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(notes.n, Some(1), window, cx));
    cx.run_until_parked();
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[notes.q]).unwrap());
    assert!(!is_cut(&ws, cx));
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    assert!(cx.debug_bounds("trash-row-0").is_some(), "the panel lists it");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    // Restored with an id of its own: the open note is it, by its title.
    let title = ws.read_with(cx, |ws, cx| ws.current.and_then(|id| ws.lib(cx).get(id).map(|d| d.title.text.clone())));
    assert_eq!(title.as_deref(), Some("SYNC TEST moved"), "restored and opened");
    assert!(ws.read_with(cx, |ws, _| ws.trash_rows.is_none()), "the panel closed");
    assert!(is_cut(&ws, cx), "put back under a locked note from the panel: cut");
}

/// A new note under the locked one (made, imported, a copy) was never
/// read: nothing is cut.
#[gpui::test]
fn a_new_note_under_a_lock_cuts_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-new");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            sh.library.create_note("SYNC TEST new under", Some(notes.p)).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(!is_cut(&ws, cx));
}

/// Live, in this window and another, stops at a move's cut as at a lock's.
#[gpui::test]
fn a_move_under_a_lock_stops_live_in_every_window(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-live");
    let (ws, notes, vcx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, vcx);
    let (other, vcx) = vcx.add_window_view(|window, cx| Workspace::new_window_in(None, window, cx));
    vcx.run_until_parked();
    for w in [&ws, &other] {
        w.update(vcx, |ws, cx| {
            ws.live_on = true;
            cx.notify();
        });
    }
    move_into(&ws, notes.n, DropAt::Into(notes.p), vcx);
    assert!(!ws.read_with(vcx, |ws, _| ws.live_on), "this window's Live stopped");
    assert!(!other.read_with(vcx, |ws, _| ws.live_on), "the other window's Live stopped");
    // The one chat both windows show (windows.md §5): cut for both.
    assert_eq!(ws.read_with(vcx, |ws, _| ws.chat.entity_id()), other.read_with(vcx, |ws, _| ws.chat.entity_id()));
    assert!(other.read_with(vcx, |ws, cx| ws.chat.read(cx).is_cut()), "the other window's chat is cut");
    let lines = ws.read_with(vcx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(lines.iter().any(|l| matches!(l, Line::System(s) if s.contains("live session stopped"))), "{lines:?}");
}

/// The cut can't be written: the move isn't saved either, so there's
/// never a note closed with the chats uncut.
#[gpui::test]
fn a_cut_that_cant_be_written_fails_the_whole_move(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-failing-cut");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    crate::persistence::with_conn(|c| {
        c.execute_batch(&format!(
            "CREATE TRIGGER no_cut_in BEFORE INSERT ON meta WHEN NEW.key = '{k}' BEGIN SELECT RAISE(ABORT, 'no cut'); END;
             CREATE TRIGGER no_cut_up BEFORE UPDATE ON meta WHEN NEW.key = '{k}' BEGIN SELECT RAISE(ABORT, 'no cut'); END;",
            k = "ai.chat_cut"
        ))
        .unwrap()
    });
    let saved = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            assert!(sh.library.move_doc(notes.n, Some(notes.p), 0));
            let mut out = Ok(());
            crate::persistence::with_conn(|c| out = crate::persistence::save_changes_in(c, &mut sh.library, crate::persistence::now()));
            out
        })
    });
    assert!(saved.is_err(), "the save fails as a whole");
    let on_disk = crate::persistence::load().unwrap();
    assert_eq!(on_disk.parent(notes.n), None, "the move isn't saved");
}

/// What the AI could read before a save can't be read: the save cuts
/// (fail closed), even with nothing moved.
#[gpui::test]
fn an_unreadable_before_cuts(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-unreadable");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    crate::ai_lock::FAIL_BEFORE.with(|f| f.set(true));
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    crate::ai_lock::FAIL_BEFORE.with(|f| f.set(false));
    assert!(is_cut(&ws, cx), "cut, not left to chance");
}

fn saved_chat(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> i64 {
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("the chat is saved")
}

/// A cut written to the store that the open chat never heard of (no flag,
/// no notify: another path, a pulled lock): the next send catches it, so
/// nothing from before goes, for every provider's history.
#[gpui::test]
fn a_store_cut_reaches_the_next_send(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-store-cut");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "FIRST-QUESTION about it", SECRET, cx);
    saved_chat(&ws, cx);
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    assert!(!is_cut(&ws, cx), "the open chat hasn't heard");
    let next = turn(&ws, Provider::Claude, notes.q, "SECOND-QUESTION", "ok", cx);
    assert!(!next.contains(SECRET) && !next.contains("FIRST-QUESTION"), "{next}");
    assert!(is_cut(&ws, cx));
}

/// An older, lower cut saved after the store's (a chat saved with what it
/// had in memory) never lowers it.
#[gpui::test]
fn a_cut_never_moves_back(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-never-back");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    let id = saved_chat(&ws, cx);
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    let cut = crate::persistence::chat_cut(id);
    assert!(cut >= 2, "{cut}");
    crate::persistence::set_chat_cut(id, 1);
    assert_eq!(crate::persistence::chat_cut(id), cut, "not lowered");
}

/// The log holds lines that aren't saved one for one (a stopped turn's
/// line, steps): cut here, more turns, then a store cut whose count is at
/// or under the log's cut. Still caught: the store is compared with
/// itself, not with the log's count.
#[gpui::test]
fn a_store_cut_is_caught_whatever_the_logs_count(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-lock-units");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", "ok", cx);
    // Lines the store never keeps one for one, then a cut here.
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            for _ in 0..6 {
                c.push(Line::System("live session stopped".into()), cx);
            }
            c.cut_here();
        })
    });
    let id = saved_chat(&ws, cx);
    let log_cut = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
    turn(&ws, Provider::Claude, notes.n, "FIRST-QUESTION after the cut", SECRET, cx);
    saved_chat(&ws, cx);
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    let stored = crate::persistence::chat_cut(id);
    let next = turn(&ws, Provider::Claude, notes.q, "SECOND-QUESTION", "ok", cx);
    assert!(!next.contains(SECRET) && !next.contains("FIRST-QUESTION"), "log cut {log_cut}, store cut {stored}: {next}");
}

// ---- The line at the cut (chat-cut-fixes.md, 0b) ----

use crate::ai_lock_ui::LockHost as _;
use crate::chat::{CUT_LINE_LOCK, CUT_LINE_MOVE};

fn cut_line(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(usize, &'static str)> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).cut_line())
}

fn drawn(cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.debug_bounds("chat-cut-line").is_some()
}

/// A lock from AI, by his click: the lock path's cut.
fn lock_by_hand(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) {
    let mut cut = false;
    crate::persistence::with_conn(|c| cut = crate::ai_lock_ui::set_in(c, &[id], true).unwrap());
    assert!(cut, "it was readable");
    ws.update(cx, |ws, cx| ws.chats_cut(cx));
    cx.run_until_parked();
}

/// R6, R7: a lock's cut and a move's draw the line at the cut, each in its
/// words; its words are never sent to any provider.
#[gpui::test]
fn the_line_at_the_cut_says_what_cut_it_and_is_never_sent(cx: &mut TestAppContext) {
    #[cfg(feature = "openrouter")]
    let providers = [Provider::Claude, Provider::Ollama, Provider::OpenRouter];
    #[cfg(not(feature = "openrouter"))]
    let providers = [Provider::Claude, Provider::Ollama];
    for provider in providers {
        let _g = crate::persistence::held_test_dir(&format!("cut-line-{provider:?}"));
        let (ws, notes, cx) = open(cx);
        turn(&ws, provider, notes.n, "about it", "ok", cx);
        assert_eq!(cut_line(&ws, cx), None);
        assert!(!drawn(cx), "no line before a cut");
        lock_by_hand(&ws, notes.q, cx);
        let len = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
        assert_eq!(cut_line(&ws, cx), Some((len, CUT_LINE_LOCK)), "{provider:?}");
        assert!(drawn(cx), "{provider:?}: drawn");
        let next = turn(&ws, provider, notes.n, "after the lock", "ok", cx);
        assert!(!next.contains("no longer sent to the AI"), "{provider:?}: {next}");
        move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
        let len = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
        assert_eq!(cut_line(&ws, cx), Some((len, CUT_LINE_MOVE)), "{provider:?}: the move's words, at the new cut");
        let last = turn(&ws, provider, notes.q, "after the move", "ok", cx);
        assert!(!last.contains("no longer sent to the AI") && !last.contains("locked from AI"), "{provider:?}: {last}");
        // Not a chat line: not in the log, so not saved.
        let lines = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
        assert!(!lines.iter().any(|l| format!("{l:?}").contains("no longer sent")), "{lines:?}");
        drop(ws);
    }
}

/// R8: two cuts in one chat: one line, at the latest, also once the
/// saved chat is opened again.
#[gpui::test]
fn two_cuts_draw_one_line_at_the_latest_also_reopened(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("cut-line-two");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "one", "ok", cx);
    lock_by_hand(&ws, notes.q, cx);
    let first = cut_line(&ws, cx).unwrap().0;
    turn(&ws, Provider::Claude, notes.n, "two", "ok", cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    let (second, words) = cut_line(&ws, cx).unwrap();
    assert!(second > first);
    assert_eq!(words, CUT_LINE_MOVE);
    let id = saved_chat(&ws, cx);
    ws.update(cx, |ws, cx| _ = ws.chat.update(cx, |c, cx| c.new_chat(cx)));
    assert_eq!(cut_line(&ws, cx), None, "a new chat has none");
    // As after a relaunch: the kind comes from the library, not memory.
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.forget_cut_by()));
    ws.update(cx, |ws, cx| _ = ws.chat.update(cx, |c, cx| c.open_chat(id, None, cx)));
    assert_eq!(cut_line(&ws, cx), Some((second, CUT_LINE_MOVE)), "reopened: at the latest cut");
    assert!(drawn(cx));
}

/// R9: a new chat, never saved, cut, then saved and opened again: all its
/// lines are above the line.
#[gpui::test]
fn a_new_chat_cut_before_its_first_save_keeps_the_line_after_its_lines(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("cut-line-new");
    let (ws, notes, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            for n in 0..5 {
                c.push(if n % 2 == 0 { Line::User(format!("line {n}")) } else { Line::Assistant(format!("line {n}")) }, cx);
            }
        })
    });
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), None, "not saved yet");
    lock_by_hand(&ws, notes.q, cx);
    let id = saved_chat(&ws, cx);
    ws.update(cx, |ws, cx| _ = ws.chat.update(cx, |c, cx| c.new_chat(cx)));
    ws.update(cx, |ws, cx| _ = ws.chat.update(cx, |c, cx| c.open_chat(id, None, cx)));
    let len = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
    assert_eq!(len, 5);
    assert_eq!(cut_line(&ws, cx), Some((5, CUT_LINE_LOCK)), "all 5 above the line");
}

/// The editor's notice: a move's cut has its own words, a lock's its own.
#[gpui::test]
fn a_move_and_a_lock_each_have_their_notice(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("cut-line-notice");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", "ok", cx);
    let notice = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone());
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    // A move of yours says it in its own notice, with Undo
    // (note-menu-move-to.md step 3); the AI's and a restore's say
    // `MOVE_NOTICE` (`after_cut`).
    assert_eq!(
        notice(&ws, cx).as_deref(),
        Some("Moved \u{201C}SYNC TEST moved\u{201D} under \u{201C}SYNC TEST locked\u{201D}, a note locked from AI; its chats were cut.")
    );
    move_into(&ws, notes.n, DropAt::End, cx);
    turn(&ws, Provider::Claude, notes.n, "again", "ok", cx);
    let mut cut = false;
    crate::persistence::with_conn(|c| cut = crate::ai_lock_ui::set_in(c, &[notes.n], true).unwrap());
    assert!(cut);
    ws.update(cx, |ws, cx| crate::ai_lock_ui::after_change_for_tests(ws, Some(Ok(true)), cx));
    cx.run_until_parked();
    // It waits while the move's Undo has time left, as behind a delete's;
    // that move out of the lock says so first (test 6).
    assert_eq!(notice(&ws, cx).as_deref(), Some(LEFT_LOCKED));
    cx.executor().advance_clock(std::time::Duration::from_secs(9));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::ai_lock_ui::CHAT_NOTICE));
}

/// The kind can't be written: the lock still holds and still cuts; the
/// line reads as a lock's.
#[gpui::test]
fn a_kind_that_cant_be_written_never_fails_the_lock(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("cut-line-kind-fails");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", "ok", cx);
    crate::persistence::with_conn(|c| {
        c.execute_batch(&format!(
            "CREATE TRIGGER no_kind_in BEFORE INSERT ON meta WHEN NEW.key = '{k}' BEGIN SELECT RAISE(ABORT, 'no'); END;
             CREATE TRIGGER no_kind_up BEFORE UPDATE ON meta WHEN NEW.key = '{k}' BEGIN SELECT RAISE(ABORT, 'no'); END;",
            k = crate::ai_lock::CUT_BY_KEY
        ))
        .unwrap()
    });
    lock_by_hand(&ws, notes.n, cx);
    let mut locked = false;
    crate::persistence::with_conn(|c| locked = !crate::ai_lock::access_in(c).unwrap().visible(notes.n));
    assert!(locked, "the lock holds");
    let len = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
    assert_eq!(cut_line(&ws, cx), Some((len, CUT_LINE_LOCK)), "cut, in a lock's words");
    // A move's cut too: saved, cut.
    move_into(&ws, notes.q, DropAt::Into(notes.p), cx);
    assert_eq!(crate::persistence::load().unwrap().parent(notes.q), Some(notes.p), "the move is saved");
}

// ---- "Move to…" in the note's ⋯ menu and right-click (note-menu-move-to.md) ----

/// Opens the ⋯ menu, or the editor's right-click menu, and clicks `item`.
fn click_in_note_menu(ws: &Entity<Workspace>, item: &str, cx: &mut VisualTestContext) {
    use gpui::{Focusable, Modifiers, point, px};
    if item.starts_with("opt-") {
        ws.update(cx, |ws, cx| {
            ws.options_menu = Some(point(px(400.), px(60.)));
            cx.notify();
        });
    } else {
        ws.update_in(cx, |ws, window, cx| {
            let f = ws.editor.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        cx.simulate_keystrokes("shift-f10");
    }
    cx.run_until_parked();
    let b = cx.debug_bounds(Box::leak(item.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{item} isn't drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// 1. With a note open, both menus have "Move to…", which opens the
/// picker for that note with its filter focused; with none, the ⋯ menu
/// hasn't got it.
#[gpui::test]
fn move_to_is_in_the_note_menus(cx: &mut TestAppContext) {
    use gpui::{point, px};
    let _g = crate::persistence::held_test_dir("move-to-note-menus");
    let (ws, notes, cx) = open(cx);
    for item in ["opt-move-to", "ctx-move-to"] {
        ws.update_in(cx, |ws, window, cx| ws.open(notes.n, window, cx));
        cx.run_until_parked();
        click_in_note_menu(&ws, item, cx);
        let (picked, menu) = ws.read_with(cx, |ws, _| (ws.move_picker.as_ref().map(|p| p.id), ws.options_menu.is_some()));
        assert_eq!(picked, Some(notes.n), "{item}: the picker, for the open note");
        assert!(!menu, "{item}: the menu closed");
        // Its filter has the keys: Escape there closes the picker.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, _| ws.move_picker.is_none()), "{item}: the filter was focused");
    }
    ws.update(cx, |ws, cx| {
        ws.current = None;
        ws.options_menu = Some(point(px(400.), px(60.)));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("opt-move-to").is_none(), "no note open: no Move to");
}

/// 2. Moved from the ⋯ menu's picker under a locked note: the chats are
/// cut as any move does (this path is `move_doc_to`); moved out again,
/// nothing more is cut.
#[gpui::test]
fn move_to_from_the_note_menu_obeys_the_lock(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-to-note-menu-lock");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    ws.update_in(cx, |ws, window, cx| ws.open(notes.n, window, cx));
    cx.run_until_parked();
    click_in_note_menu(&ws, "opt-move-to", cx);
    // Typed into its filter: the first match is picked.
    cx.simulate_input("SYNC TEST locked");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let (parent, picker) = ws.read_with(cx, |ws, cx| (ws.lib(cx).parent(notes.n), ws.move_picker.is_some()));
    assert_eq!((parent, picker), (Some(notes.p), false), "moved under the locked note, the picker closed");
    assert!(is_cut(&ws, cx), "the chats are cut");
    assert_eq!(cut_line(&ws, cx).map(|(_, words)| words), Some(CUT_LINE_MOVE), "the cut line says a move made it");
    // And back out to the top level, from the same item.
    click_in_note_menu(&ws, "opt-move-to", cx);
    // ↑ to the first row, "Top level".
    cx.simulate_keystrokes("up up up up up up");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| crate::move_picker::listed(ws, cx)).map(|l| l.1), Some(Some(0)), "Top level picked");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), None, "back at the top level");
}

/// 3. The picker from the ⋯ menu offers neither the note nor a note
/// under it (pin: the picker is the row menu's, unchanged).
#[gpui::test]
fn move_to_from_the_note_menu_never_offers_the_note_or_its_children(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-to-note-menu-self");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.q, DropAt::Into(notes.n), cx);
    ws.update_in(cx, |ws, window, cx| ws.open(notes.n, window, cx));
    cx.run_until_parked();
    click_in_note_menu(&ws, "opt-move-to", cx);
    let (targets, _, _) = ws.read_with(cx, |ws, cx| crate::move_picker::listed(ws, cx)).expect("the picker is open");
    assert!(!targets.contains(&Some(notes.n)) && !targets.contains(&Some(notes.q)), "{targets:?}");
    assert!(targets.contains(&Some(notes.p)) && targets.contains(&None), "{targets:?}");
}

// A note that leaves a locked note by a move says so
// (docs/tasks/lock-left-by-move.md, the local move).

fn editor_notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone())
}

fn no_chat(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.agent_open = false;
        ws.editor.update(cx, |ed, _| ed.notice = None);
        cx.notify();
    });
    cx.run_until_parked();
}

fn child_of(ws: &Entity<Workspace>, parent: DocId, title: &str, cx: &mut VisualTestContext) -> DocId {
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note(title, Some(parent)).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    })
}

const LEFT_LOCKED: &str = "\u{201C}SYNC TEST moved\u{201D} is no longer under a note locked from AI. The assistant can read it again.";

/// 4. Moved out of a locked note, no chat open: the notice names it.
#[gpui::test]
fn a_move_out_of_a_locked_note_says_so_with_no_chat_open(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-local");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    no_chat(&ws, cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED));
}

const LEFT_HANDS_OFF: &str = "\u{201C}SYNC TEST moved\u{201D} is no longer under a Hands Off note. The assistant can change it again.";

/// The level the AI reads `id` at now.
fn read_level(id: DocId) -> learning_skills_store::ai_marks::AiLevel {
    let mut l = learning_skills_store::ai_marks::AiLevel::Locked;
    crate::persistence::with_conn(|c| {
        let uid: String = c.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
        l = learning_skills_store::ai_marks::levels_in(c).unwrap().of(&uid);
    });
    l
}

/// 5. Out of a Hands Off note: Hands Off holds what's under it
/// (lock-holds-below.md), so a note moved out can be changed by the AI
/// again, and that's said in its own words (before, Hands Off wasn't
/// inherited and nothing was said).
#[gpui::test]
fn a_move_out_of_a_hands_off_note_says_it_can_be_changed_again(cx: &mut TestAppContext) {
    use learning_skills_store::ai_marks::AiLevel;
    let _g = crate::persistence::held_test_dir("lock-left-hands-off");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    assert_eq!(read_level(notes.n), AiLevel::HandsOff, "held by Q");
    no_chat(&ws, cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(read_level(notes.n), AiLevel::None);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_HANDS_OFF));
    assert!(!is_cut(&ws, cx), "the AI could read it all along: nothing cut");
}

/// A note with its own Hands Off moved out of a Hands Off note: still
/// Hands Off, nothing said. Into another Hands Off note: nothing said.
#[gpui::test]
fn a_move_that_leaves_it_hands_off_says_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-hands-off-kept");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    let other = child_of(&ws, notes.q, "SYNC TEST other", cx);
    move_into(&ws, other, DropAt::End, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, other).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    no_chat(&ws, cx);
    move_into(&ws, notes.n, DropAt::Into(other), cx);
    // Only the move's own words, with Undo: nothing about the AI.
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some("Moved \u{201C}SYNC TEST moved\u{201D} to \u{201C}SYNC TEST other\u{201D}."), "Hands Off to Hands Off");
    // Its own Hands Off, given at the top (under a Hands Off note it
    // reads so already, and the toggle writes nothing), goes with it.
    move_into(&ws, notes.n, DropAt::End, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.n).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    no_chat(&ws, cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(read_level(notes.n), learning_skills_store::ai_marks::AiLevel::HandsOff);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some("Moved \u{201C}SYNC TEST moved\u{201D} to the top level."), "its own Hands Off goes with it: only the move's words");
}

/// One save opening a note to reading and another to changes (a single
/// drag can't: only a save of several moves, as a sync's): both said,
/// the lock's first.
#[gpui::test]
fn a_save_that_opens_both_ways_says_both(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-both");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    // N under locked P, C under Hands Off Q; one save moves both out.
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    let c = child_of(&ws, notes.q, "SYNC TEST changeable", cx);
    no_chat(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            assert!(sh.library.move_doc(notes.n, None, 0));
            assert!(sh.library.move_doc(c, None, 0));
            crate::persistence::save_changes(&mut sh.library);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        editor_notice(&ws, cx).as_deref(),
        Some(format!("{LEFT_LOCKED} \u{201C}SYNC TEST changeable\u{201D} is no longer under a Hands Off note. The assistant can change it again.").as_str())
    );
}

/// From a locked note to a Hands Off one: the AI can read it again.
#[gpui::test]
fn from_locked_to_hands_off_has_the_locks_words(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-to-hands-off");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    no_chat(&ws, cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED));
}

/// A note and its child moved out together: the first named, "and 1 more".
#[gpui::test]
fn several_notes_out_name_the_first_and_count_the_rest(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-several");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    child_of(&ws, notes.n, "SYNC TEST child", cx);
    no_chat(&ws, cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(
        editor_notice(&ws, cx).as_deref(),
        Some("\u{201C}SYNC TEST moved\u{201D} and 1 more are no longer under a note locked from AI. The assistant can read them again.")
    );
}

/// Nothing opens, nothing said: a note locked itself moved out, a move
/// from one locked note to another, an open note moved, a note deleted.
#[gpui::test]
fn a_move_that_opens_nothing_says_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-none");
    let (ws, notes, cx) = open(cx);
    let other = child_of(&ws, notes.q, "SYNC TEST other locked", cx);
    move_into(&ws, other, DropAt::End, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[other], true).unwrap());
    no_chat(&ws, cx);
    // An open note moved about.
    move_into(&ws, notes.q, DropAt::Before(notes.p), cx);
    // Locked to locked.
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    move_into(&ws, notes.n, DropAt::Into(other), cx);
    // Its own lock goes with it.
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[notes.n], true).unwrap());
    move_into(&ws, notes.n, DropAt::End, cx);
    // Only the move's own words, with Undo: nothing about the AI.
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some("Moved \u{201C}SYNC TEST moved\u{201D} to the top level."));
    // A note under a locked one, deleted.
    let gone = child_of(&ws, notes.p, "SYNC TEST gone", cx);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(gone, Some(1), window, cx));
    cx.run_until_parked();
    assert!(!editor_notice(&ws, cx).is_some_and(|n| n.contains("no longer under")), "a delete isn't a move out: {:?}", editor_notice(&ws, cx));
}

/// A save that fails as a whole (its cut can't be written) says nothing:
/// neither the note it would have opened nor the cut.
#[gpui::test]
fn a_save_that_fails_says_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-failed-save");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    no_chat(&ws, cx);
    crate::persistence::with_conn(|c| {
        c.execute_batch(
            "CREATE TRIGGER no_cut_in BEFORE INSERT ON meta WHEN NEW.key = 'ai.chat_cut' BEGIN SELECT RAISE(ABORT, 'no cut'); END;
             CREATE TRIGGER no_cut_up BEFORE UPDATE ON meta WHEN NEW.key = 'ai.chat_cut' BEGIN SELECT RAISE(ABORT, 'no cut'); END;",
        )
        .unwrap()
    });
    let saved = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            // One save: N out (opened), Q under the lock (a cut, which fails).
            assert!(sh.library.move_doc(notes.n, None, 0));
            assert!(sh.library.move_doc(notes.q, Some(notes.p), 0));
            let mut out = Ok(());
            crate::persistence::with_conn(|c| out = crate::persistence::save_changes_in(c, &mut sh.library, crate::persistence::now()));
            out
        })
    });
    assert!(saved.is_err());
    // Before any watch runs: nothing was kept to be said.
    assert!(crate::ai_lock::take_opened_by_move().is_empty() && !crate::ai_lock::take_cut_by_move(), "nothing left to say");
    ws.update(cx, |ws, cx| ws.shared.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    assert_eq!(editor_notice(&ws, cx), None);
}

/// Two saves before the watch runs, out and back under the lock: nothing
/// named. Out, back and out again: named once ("is", not "and 1 more").
#[gpui::test]
fn what_is_named_is_how_it_is_when_said(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-stale");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    no_chat(&ws, cx);
    let moves = |ws: &Entity<Workspace>, to: &[Option<DocId>], cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| {
            ws.shared.update(cx, |sh, cx| {
                for &p in to {
                    assert!(sh.library.move_doc(notes.n, p, 0));
                    crate::persistence::save_changes(&mut sh.library);
                }
                // One watch for all of them.
                cx.notify();
            })
        });
        cx.run_until_parked();
    };
    moves(&ws, &[None, Some(notes.p)], cx);
    assert_eq!(editor_notice(&ws, cx), None, "back under the lock");
    moves(&ws, &[None, Some(notes.p), None], cx);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED), "once");
}

fn level_of(id: DocId) -> learning_skills_store::ai_marks::AiLevel {
    let mut l = learning_skills_store::ai_marks::AiLevel::None;
    crate::persistence::with_conn(|c| {
        let uid: String = c.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
        l = learning_skills_store::ai_marks::levels_in(c).unwrap().of(&uid);
    });
    l
}

fn uid_of(id: DocId) -> String {
    let mut u = String::new();
    crate::persistence::with_conn(|c| u = c.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap());
    u
}

/// A restore never opens a note: one locked itself stays locked, and so
/// does one locked through a parent that stays deleted.
#[gpui::test]
fn a_restored_note_stays_locked(cx: &mut TestAppContext) {
    use learning_skills_store::ai_marks::AiLevel;
    let _g = crate::persistence::held_test_dir("lock-left-restore");
    let (ws, notes, cx) = open(cx);
    // Locked itself, deleted, restored.
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[notes.q], true).unwrap());
    let q = uid_of(notes.q);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(notes.q, Some(1), window, cx));
    cx.run_until_parked();
    crate::trash_ui::restore(&q).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.restore_deleted(&q, window, cx));
    cx.run_until_parked();
    let q_now = crate::persistence::load().unwrap().roots().iter().find(|&&id| uid_of(id) == q).copied().expect("back");
    assert_eq!(level_of(q_now), AiLevel::Locked, "its own lock kept");
    // Under the locked parent, deleted with it; only the child restored.
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    let n = uid_of(notes.n);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(notes.p, Some(1), window, cx));
    cx.run_until_parked();
    crate::trash_ui::restore(&n).unwrap();
    let lib = crate::persistence::load().unwrap();
    let n_now = lib.roots().iter().find(|&&id| uid_of(id) == n).copied().expect("the child back, at the top");
    assert_eq!(level_of(n_now), AiLevel::Locked, "locked from above, kept");
    assert!(!editor_notice(&ws, cx).is_some_and(|t| t.contains("no longer under")));
}

/// lock-rule-followups.md part 2: the first launch's check couldn't be
/// saved. A chat from before this launch isn't continued (nothing sent,
/// the words said, his text kept); a new chat works.
#[gpui::test]
fn after_a_failed_check_an_older_chat_is_paused_and_a_new_one_works(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("rule-check-failed");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.q, "first", "one", cx);
    let older = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    crate::persistence::with_conn(crate::ai_lock::read_rule_failed_in);
    let prompts = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len());
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("again", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        assert_eq!(c.prompts.len(), prompts, "nothing sent");
        assert!(matches!(c.agent_log.last(), Some(Line::Error(t)) if t == crate::ai_lock::READ_RULE_UNSAVED));
        assert_eq!(c.current_chat, Some(older));
    });
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "again", "his text stays");
    // A new chat: sent.
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| _ = c.new_chat(cx)));
    turn(&ws, Provider::Claude, notes.q, "fresh", "two", cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len()), prompts + 1);
    crate::ai_lock::forget_failed_check();
}

/// A move changes what a note reads (under the new rule a lock and Hands
/// Off both hold what's under them): the badges are read again, so the
/// tree and the menus never go by a level from before the move.
#[gpui::test]
fn a_move_reads_the_badges_again(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-badges");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    let shown = |id: DocId| {
        let mut out = (false, false);
        crate::persistence::with_conn(|c| out = (crate::ai_lock_ui::locked_in(c).contains(&id), crate::ai_lock_ui::list_in(c, crate::ai_lock::List::HandsOff).contains(&id)));
        out
    };
    assert_eq!(shown(notes.n), (false, false));
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert_eq!(shown(notes.n), (true, false), "under the lock: the lock");
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    assert_eq!(shown(notes.n), (false, true), "under Hands Off: Hands Off");
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(shown(notes.n), (false, false), "out: open");
}

fn badges(id: DocId) -> (bool, bool) {
    let mut out = (false, false);
    crate::persistence::with_conn(|c| out = (crate::ai_lock_ui::locked_in(c).contains(&id), crate::ai_lock_ui::list_in(c, crate::ai_lock::List::HandsOff).contains(&id)));
    out
}

fn in_list(list: crate::ai_lock::List, id: DocId) -> bool {
    let mut out = false;
    crate::persistence::with_conn(|c| out = crate::ai_lock::ids_in(c, list).unwrap().contains(&id));
    out
}

/// The manager's test: moved out from under a lock (the badges read while
/// it was under it), he chooses Lock from AI: it reads Locked. The toggle
/// reads the database at the click, never the badges.
#[gpui::test]
fn moved_out_from_under_a_lock_lock_from_ai_locks_it(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-then-lock");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert_eq!(badges(notes.n), (true, false), "the badges read under the lock");
    move_into(&ws, notes.n, DropAt::End, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_in(c, notes.n).unwrap());
    assert_eq!(read_level(notes.n), learning_skills_store::ai_marks::AiLevel::Locked, "Lock from AI locked it");
    assert_eq!(badges(notes.n), (true, false));
}

/// The same for Hands Off: moved out from under a Hands Off note, he
/// chooses AI Hands Off: it reads Hands Off.
#[gpui::test]
fn moved_out_from_under_hands_off_hands_off_sets_it(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-then-hands-off");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    assert_eq!(badges(notes.n), (false, true), "the badges read under Hands Off");
    move_into(&ws, notes.n, DropAt::End, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.n).unwrap());
    assert_eq!(read_level(notes.n), learning_skills_store::ai_marks::AiLevel::HandsOff, "AI Hands Off set it");
    assert_eq!(badges(notes.n), (false, true));
}

/// The toggles on their own, with badges that are behind: whatever they
/// show, each goes by what the note reads now.
#[gpui::test]
fn the_toggle_goes_by_the_database_not_the_badges(cx: &mut TestAppContext) {
    use crate::ai_lock::List;
    let _g = crate::persistence::held_test_dir("toggle-db");
    let (_ws, notes, _cx) = open(cx);
    crate::persistence::with_conn(|c| crate::ai_lock_ui::stale_for_tests(c, List::Locked, &[notes.q]));
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_in(c, notes.q).unwrap());
    assert!(in_list(List::Locked, notes.q), "locked, as the open note's item offered");
    crate::persistence::with_conn(|c| crate::ai_lock_ui::stale_for_tests(c, List::Locked, &[]));
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_in(c, notes.p).unwrap());
    assert!(!in_list(List::Locked, notes.p), "unlocked, as the locked note's item offered");
    crate::persistence::with_conn(|c| crate::ai_lock_ui::stale_for_tests(c, List::HandsOff, &[notes.n]));
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.n).unwrap());
    assert!(in_list(List::HandsOff, notes.n), "AI Hands Off set it");
}

/// Put back from Deleted Notes under a locked note: the badges are read
/// again, so it shows the lock it now reads.
#[gpui::test]
fn a_note_put_back_under_a_lock_shows_it(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("restore-badges");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    let mut uid = String::new();
    crate::persistence::with_conn(|c| uid = c.query_row("SELECT uid FROM cards WHERE id = ?", [notes.n.0 as i64], |r| r.get(0)).unwrap());
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(notes.n, Some(1), window, cx));
    cx.run_until_parked();
    // The badges read with nothing locked under P.
    crate::persistence::with_conn(|c| crate::ai_lock_ui::stale_for_tests(c, crate::ai_lock::List::Locked, &[notes.p]));
    crate::trash_ui::restore(&uid).unwrap();
    // Read by uid: the note is back under its uid.
    let mut back = (learning_skills_store::ai_marks::AiLevel::None, None::<i64>);
    crate::persistence::with_conn(|c| {
        back = (learning_skills_store::ai_marks::levels_in(c).unwrap().of(&uid), c.query_row("SELECT id FROM cards WHERE uid = ?", [&uid], |r| r.get(0)).ok());
    });
    assert_eq!(back.0, learning_skills_store::ai_marks::AiLevel::Locked);
    let id = DocId(back.1.expect("back in the library") as u64);
    assert!(badges(id).0, "put back under the lock: shown locked");
}

/// Every AI mark stored, and the lock changes waiting to be sent.
fn marks_and_sent() -> (i64, i64) {
    let mut out = (0, 0);
    crate::persistence::with_conn(|c| {
        out = (
            c.query_row("SELECT count(*) FROM ai_marks", [], |r| r.get(0)).unwrap(),
            c.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'ai_access'", [], |r| r.get(0)).unwrap(),
        )
    });
    out
}

/// The level note `id` reads, from the marks on disk.
fn reads(id: DocId) -> learning_skills_store::ai_marks::AiLevel {
    let mut out = None;
    crate::persistence::with_conn(|c| {
        let uid: String = c.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
        out = Some(learning_skills_store::ai_marks::levels_in(c).unwrap().of(&uid));
    });
    out.unwrap()
}

/// moves-write-no-locks.md tests 1 and 2 on the Mac (a pin: the lock
/// line's Mac never wrote these): his move under a locked note and out
/// again writes no mark and sends no lock; the note reads by its place.
#[gpui::test]
fn his_moves_in_and_out_write_no_ai_mark(cx: &mut TestAppContext) {
    use learning_skills_store::ai_marks::AiLevel;
    let _g = crate::persistence::held_test_dir("move-writes-no-lock");
    let (ws, notes, cx) = open(cx);
    let before = marks_and_sent();
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert_eq!((reads(notes.n), marks_and_sent()), (AiLevel::Locked, before));
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!((reads(notes.n), marks_and_sent()), (AiLevel::None, before));
}

/// Test 5 on the Mac (a pin): the AI's move and its Undo write no mark;
/// the level follows the note's place each time.
#[gpui::test]
fn the_ais_move_and_its_undo_write_no_ai_mark(cx: &mut TestAppContext) {
    use learning_skills_store::ai_marks::AiLevel;
    let _g = crate::persistence::held_test_dir("move-writes-no-lock-ai");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    let snap = ws.read_with(cx, |ws, cx| crate::ai_journal::Snapshot::take(ws.lib(cx), &[notes.n]));
    let args = serde_json::json!({ "note": notes.n.0.to_string() });
    ws.update_in(cx, |ws, window, cx| ws.run_command("note.move", &args, crate::app::commands::By::Ai, window, cx)).unwrap();
    cx.run_until_parked();
    let entry = ws.read_with(cx, |ws, cx| snap.entry(ws.lib(cx))).expect("an undoable move");
    let id = entry.id;
    crate::ai_journal::journal().push(entry);
    // Q locked after the move: the Undo puts N back under a lock.
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[notes.q]).unwrap());
    let before = marks_and_sent();
    assert_eq!(reads(notes.n), AiLevel::None);
    ws.update(cx, |ws, cx| _ = ws.undo_ai_entry(id, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), Some(notes.q), "back under Q");
    assert_eq!((reads(notes.n), marks_and_sent()), (AiLevel::Locked, before));
}

/// The other way round: the AI moved N under Q, Q was locked since, and
/// the move's Undo takes N out from under it. N is back at the top
/// level, the assistant can read it again, no mark was written and no
/// lock queued to send, and he is told.
#[gpui::test]
fn undoing_the_ais_move_out_of_a_note_locked_since_opens_it(cx: &mut TestAppContext) {
    use learning_skills_store::ai_marks::AiLevel;
    let _g = crate::persistence::held_test_dir("move-undo-out-of-lock-ai");
    let (ws, notes, cx) = open(cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), None, "N at the top level");
    let snap = ws.read_with(cx, |ws, cx| crate::ai_journal::Snapshot::take(ws.lib(cx), &[notes.n]));
    let args = serde_json::json!({ "note": notes.n.0.to_string(), "parent": notes.q.0.to_string() });
    ws.update_in(cx, |ws, window, cx| ws.run_command("note.move", &args, crate::app::commands::By::Ai, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), Some(notes.q), "the AI moved it under Q");
    let entry = ws.read_with(cx, |ws, cx| snap.entry(ws.lib(cx))).expect("an undoable move");
    let id = entry.id;
    crate::ai_journal::journal().push(entry);
    // Q locked after the move: N reads locked, by its place.
    crate::persistence::with_conn(|c| crate::ai_lock::lock_new_in(c, &[notes.q]).unwrap());
    let before = marks_and_sent();
    assert_eq!(reads(notes.n), AiLevel::Locked);
    no_chat(&ws, cx);
    ws.update(cx, |ws, cx| _ = ws.undo_ai_entry(id, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(notes.n)), None, "back at the top level");
    let mut stored = Some(0);
    crate::persistence::with_conn(|c| stored = c.query_row("SELECT parent FROM cards WHERE id = ?", [notes.n.0 as i64], |r| r.get::<_, Option<i64>>(0)).unwrap());
    assert_eq!(stored, None, "and so in the database");
    assert_eq!(reads(notes.n), AiLevel::None, "the assistant can read it again");
    assert_eq!(marks_and_sent(), before, "no mark written, no lock queued to send");
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED));
}

// ---- Undo for a move you make (note-menu-move-to.md, step 3) ----

/// The editor's notice, if it offers a move's Undo.
fn move_notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        ed.notice_undo_move.then(|| ed.notice.clone()).flatten()
    })
}

/// The notice's words, whatever it offers.
fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone())
}

fn click_undo(cx: &mut VisualTestContext) {
    let b = cx.debug_bounds("notice-undo").expect("the notice's Undo is drawn");
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

/// (parent, index among its siblings).
fn place(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> (Option<DocId>, usize) {
    ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let parent = lib.parent(id);
        let siblings = match parent {
            Some(p) => lib.children(p),
            None => lib.roots(),
        };
        (parent, siblings.iter().position(|&s| s == id).expect("among its siblings"))
    })
}

/// Types `title` into the open picker's filter and takes the first match.
fn pick(title: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(title);
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

/// 4. Each way of moving a note says so, with Undo, and Undo puts it back
/// at its old parent and index: the ⋯ menu, the right-click, the row
/// menu, the palette, and a drag (its drop is `move_doc_to`, as
/// `finish_row_drag` calls it).
#[gpui::test]
fn every_move_says_so_and_undo_puts_it_back(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let _g = crate::persistence::held_test_dir("move-undo-paths");
    let (ws, notes, cx) = open(cx);
    let before = place(&ws, notes.n, cx);
    assert_eq!(before.0, None, "at the top level");
    for path in ["menu", "right-click", "row", "palette", "drag"] {
        ws.update_in(cx, |ws, window, cx| ws.open(notes.n, window, cx));
        cx.run_until_parked();
        match path {
            "menu" | "right-click" => {
                click_in_note_menu(&ws, if path == "menu" { "opt-move-to" } else { "ctx-move-to" }, cx);
                pick("SYNC TEST open", cx);
            }
            "row" => {
                let at = cx.debug_bounds(Box::leak(format!("row-title-{}", notes.n.0).into_boxed_str())).expect("its row").center();
                cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
                cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
                cx.run_until_parked();
                let b = cx.debug_bounds("row-menu-move").expect("the row menu's Move to…");
                cx.simulate_click(b.center(), Modifiers::none());
                cx.run_until_parked();
                pick("SYNC TEST open", cx);
            }
            "palette" => {
                ws.update_in(cx, |ws, window, cx| ws.run_command("note.move_picker", &serde_json::json!({}), crate::app::commands::By::User, window, cx)).unwrap();
                cx.run_until_parked();
                pick("SYNC TEST open", cx);
            }
            _ => move_into(&ws, notes.n, DropAt::Into(notes.q), cx),
        }
        assert_eq!(place(&ws, notes.n, cx).0, Some(notes.q), "{path}: moved");
        assert_eq!(move_notice(&ws, cx).as_deref(), Some("Moved \u{201C}SYNC TEST moved\u{201D} to \u{201C}SYNC TEST open\u{201D}."), "{path}");
        click_undo(cx);
        assert_eq!(place(&ws, notes.n, cx), before, "{path}: back at its old parent and index");
        assert_eq!(move_notice(&ws, cx), None, "{path}: the Undo is gone");
    }
    // To the top level, from under Q.
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(move_notice(&ws, cx).as_deref(), Some("Moved \u{201C}SYNC TEST moved\u{201D} to the top level."));
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx), (Some(notes.q), 0));
}

/// 4. Its old index among siblings, clamped when there are fewer now.
#[gpui::test]
fn undo_puts_it_back_at_its_index_or_the_end(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-index");
    let (ws, notes, cx) = open(cx);
    // N, P, Q last at the top level, at k, k + 1, k + 2 (a new library
    // has its own first note): P under Q, and back between N and Q.
    let k = place(&ws, notes.n, cx).1;
    assert_eq!((place(&ws, notes.p, cx), place(&ws, notes.q, cx)), ((None, k + 1), (None, k + 2)));
    move_into(&ws, notes.p, DropAt::Into(notes.q), cx);
    click_undo(cx);
    assert_eq!(place(&ws, notes.p, cx), (None, k + 1), "P back between N and Q");
    // Q (index 2) under N; then P under N too, not by us (as a pull
    // moves it): one note left at the top level, so Q goes at the end.
    move_into(&ws, notes.q, DropAt::Into(notes.n), cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| assert!(sh.library.move_doc(notes.p, Some(notes.n), 0))));
    click_undo(cx);
    assert_eq!(place(&ws, notes.q, cx), (None, k + 1), "last, after N: its index k + 2 is past the end now");
}

/// 5. A move under a locked note that cut the chats says so; Undo puts it
/// back, and the chats stay cut.
#[gpui::test]
fn undo_of_a_move_that_cut_the_chats_keeps_them_cut(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-cut");
    let (ws, notes, cx) = open(cx);
    turn(&ws, Provider::Claude, notes.n, "about it", SECRET, cx);
    let before = place(&ws, notes.n, cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert!(is_cut(&ws, cx));
    assert_eq!(
        move_notice(&ws, cx).as_deref(),
        Some("Moved \u{201C}SYNC TEST moved\u{201D} under \u{201C}SYNC TEST locked\u{201D}, a note locked from AI; its chats were cut."),
        "one notice, with Undo"
    );
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx), before, "back where it was");
    assert!(is_cut(&ws, cx), "the chats stay cut");
    assert_eq!(notice(&ws, cx).as_deref(), Some("Moved back. The chats stay cut."));
}

/// 7. The old parent deleted since: nothing moves, and it says so.
#[gpui::test]
fn undo_when_the_old_parent_is_gone_does_nothing_and_says_so(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-gone");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.remove(notes.q)));
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx).0, None, "it stays at the top level");
    assert_eq!(notice(&ws, cx).as_deref(), Some("\u{201C}SYNC TEST open\u{201D} isn\u{2019}t there any more, so \u{201C}SYNC TEST moved\u{201D} stays where it is."));
}

/// 7. The old parent moved since: the note goes back under it, wherever
/// it is now.
#[gpui::test]
fn undo_follows_an_old_parent_that_moved(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-parent-moved");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| assert!(sh.library.move_doc(notes.q, Some(notes.p), 0))));
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx), (Some(notes.q), 0), "under Q, now under P");
}

/// 8. A pulled move of the same note after ours: Undo does nothing, and
/// says so.
#[gpui::test]
fn undo_after_a_pulled_move_of_the_note_does_nothing_and_says_so(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-pulled");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    // As a pull applies it: in the library, not through `move_doc_to`.
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| assert!(sh.library.move_doc(notes.n, None, 2))));
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx), (None, 2), "it stays where the other device put it");
    assert_eq!(notice(&ws, cx).as_deref(), Some("\u{201C}SYNC TEST moved\u{201D} was moved on another device since, so it stays there."));
}

/// 7. The old parent moved under the note since: it can't go back under
/// it (a note can't go inside itself), so it stays, and it says so.
#[gpui::test]
fn undo_that_would_put_it_inside_itself_does_nothing_and_says_so(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-cycle");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| assert!(sh.library.move_doc(notes.q, Some(notes.n), 0))));
    let at = place(&ws, notes.n, cx);
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx), at, "it stays where it is");
    assert_eq!(notice(&ws, cx).as_deref(), Some("\u{201C}SYNC TEST moved\u{201D} can\u{2019}t go back under \u{201C}SYNC TEST open\u{201D}, so it stays where it is."));
}

/// A notice that came while a move's Undo showed waits behind it; Undo
/// clicked puts the note back without a word of its own, and what waited
/// shows at once, as after a delete's Undo.
#[gpui::test]
fn what_waited_behind_a_moves_undo_shows_once_it_is_clicked(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("move-undo-waiting");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.p, DropAt::Into(notes.q), cx);
    assert!(move_notice(&ws, cx).is_some(), "the move's notice, with Undo");
    let lost = "SYNC TEST a title was lost".to_string();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.queue_loss(lost.clone(), None, Vec::new(), cx)));
    assert_ne!(notice(&ws, cx).as_deref(), Some(lost.as_str()), "it waits behind the Undo");
    click_undo(cx);
    assert_eq!(place(&ws, notes.p, cx).0, None, "P is back");
    assert_eq!(notice(&ws, cx).as_deref(), Some(lost.as_str()), "what waited shows at once");
}

/// A move's Undo still gets through while a failed save is said: the
/// move's notice shows at once over it, Undo puts the note back, and the
/// failed save's notice comes back after it (as a delete's Undo does,
/// `save_health_tests::an_undo_gets_through_a_failed_save`). Once saves
/// work again, the database has the note where the Undo put it.
#[gpui::test]
fn a_moves_undo_gets_through_a_failed_save(cx: &mut TestAppContext) {
    use crate::persistence::{TestFail, fail_saves_for_test};
    use gpui::Focusable as _;
    let _g = crate::persistence::held_test_dir("move-undo-failed-save");
    fail_saves_for_test(None);
    let (ws, notes, cx) = open(cx);
    let failed = crate::save_health::DISK_FULL_WORDS;
    let before = place(&ws, notes.p, cx);
    assert_eq!(before.0, None, "P at the top level");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.n, window, cx));
    cx.run_until_parked();
    fail_saves_for_test(Some(TestFail::Save("database or disk is full".into())));
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.editor.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_input("SYNC TEST typed");
    assert_eq!(notice(&ws, cx).as_deref(), Some(failed), "the failed save is said");
    move_into(&ws, notes.p, DropAt::Into(notes.q), cx);
    assert_eq!(place(&ws, notes.p, cx).0, Some(notes.q), "moved");
    assert_eq!(
        move_notice(&ws, cx).as_deref(),
        Some("Moved \u{201C}SYNC TEST locked\u{201D} to \u{201C}SYNC TEST open\u{201D}."),
        "the move's notice, with Undo, shows at once over the failed save's"
    );
    click_undo(cx);
    assert_eq!(place(&ws, notes.p, cx), before, "P back at its old parent and index");
    assert_eq!(move_notice(&ws, cx), None, "the Undo is gone");
    assert_eq!(notice(&ws, cx).as_deref(), Some(failed), "the failed save's notice is back");
    // Saves work again: what is written is P where the Undo put it.
    fail_saves_for_test(None);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| crate::persistence::save_changes(&mut sh.library));
        cx.notify();
    });
    let mut parent = Some(0);
    crate::persistence::with_conn(|c| parent = c.query_row("SELECT parent FROM cards WHERE id = ?", [notes.p.0 as i64], |r| r.get::<_, Option<i64>>(0)).unwrap());
    assert_eq!(parent, None, "in the database, P is at the top level");
    // And with saves working, an Undo clicked brings no failed save's
    // notice back.
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some(crate::save_health::SAVED), "saved, and said");
    move_into(&ws, notes.p, DropAt::Into(notes.q), cx);
    click_undo(cx);
    assert_eq!(notice(&ws, cx), None, "nothing to say once it is saved");
}

/// A loss that waited behind a move's Undo, with a save failing: Undo
/// clicked, the loss shows first, then the failed save's notice; a plain
/// notice still waits behind that one.
#[gpui::test]
fn a_loss_behind_a_moves_undo_comes_before_the_failed_save(cx: &mut TestAppContext) {
    use crate::persistence::{TestFail, fail_saves_for_test};
    use gpui::Focusable as _;
    let _g = crate::persistence::held_test_dir("move-undo-failed-save-loss");
    fail_saves_for_test(None);
    let (ws, notes, cx) = open(cx);
    let failed = crate::save_health::DISK_FULL_WORDS;
    ws.update_in(cx, |ws, window, cx| ws.open(notes.n, window, cx));
    cx.run_until_parked();
    fail_saves_for_test(Some(TestFail::Save("database or disk is full".into())));
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.editor.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_input("SYNC TEST typed");
    assert_eq!(notice(&ws, cx).as_deref(), Some(failed), "the failed save is said");
    move_into(&ws, notes.p, DropAt::Into(notes.q), cx);
    assert!(move_notice(&ws, cx).is_some(), "the move's Undo shows");
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.queue_notice("SYNC TEST plain".into(), cx);
            ed.queue_loss("SYNC TEST lost".into(), None, Vec::new(), cx);
        })
    });
    click_undo(cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some("SYNC TEST lost"), "the loss first");
    cx.executor().advance_clock(std::time::Duration::from_secs(13));
    assert_eq!(notice(&ws, cx).as_deref(), Some(failed), "then the failed save's notice");
    let waiting = ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts());
    assert_eq!(waiting, vec!["SYNC TEST plain".to_string()], "the plain one still waits behind it");
    fail_saves_for_test(None);
}

// The pulled move (lock-left-by-move.md, step 2): a round whose batches
// said a move there took notes out from under a locked note.

/// A round as the sync reports it: `opened` by a move there, the library
/// changed.
fn pulled_round(ws: &Entity<Workspace>, opened: Vec<(DocId, crate::ai_lock::Opened)>, cx: &mut VisualTestContext) {
    let round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened, disk_full: false };
    ws.update(cx, |ws, cx| _ = ws.after_phone_sync(round, cx));
    cx.run_until_parked();
}

/// Moved out there (the Mac's move under the locked note lost to it): the
/// notice names it, with no chat open, and never as a chat line.
#[gpui::test]
fn a_pulled_move_out_of_a_locked_note_says_so(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-pulled");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    // What the pulled batch did: the note at the top level again.
    move_into(&ws, notes.n, DropAt::End, cx);
    no_chat(&ws, cx);
    let lines_before = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
    pulled_round(&ws, vec![(notes.n, crate::ai_lock::Opened::Read)], cx);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len()), lines_before, "never a chat line");
}

/// Out in one chunk and back in the next: it reads locked after the
/// round, so nothing is said.
#[gpui::test]
fn a_pulled_move_out_and_back_says_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-pulled-back");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    no_chat(&ws, cx);
    pulled_round(&ws, vec![(notes.n, crate::ai_lock::Opened::Read)], cx);
    assert_eq!(editor_notice(&ws, cx), None);
}

/// A moved parent and its child: the first named, "and 1 more"; a note
/// in two chunks' events is counted once.
#[gpui::test]
fn a_pulled_parent_and_child_name_the_first_and_count_the_rest(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-pulled-two");
    let (ws, notes, cx) = open(cx);
    let child = child_of(&ws, notes.n, "SYNC TEST child", cx);
    no_chat(&ws, cx);
    let mut round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false };
    let id_of = |u: &str| if u == "n" { Some(notes.n) } else if u == "c" { Some(child) } else { None };
    use learning_skills_store::ai_marks::AiLevel::{Locked, None as Open};
    let out = |u: &str| (u.to_string(), Locked, Open);
    crate::phone::add_opened(&mut round, &[out("n"), out("c")], &["n".to_string(), "c".to_string()], &id_of);
    crate::phone::add_opened(&mut round, &[out("n"), out("gone")], &["n".to_string(), "gone".to_string()], &id_of);
    assert_eq!(round.opened, [(notes.n, crate::ai_lock::Opened::Read), (child, crate::ai_lock::Opened::Read)]);
    ws.update(cx, |ws, cx| _ = ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    assert_eq!(
        editor_notice(&ws, cx).as_deref(),
        Some("\u{201C}SYNC TEST moved\u{201D} and 1 more are no longer under a note locked from AI. The assistant can read them again.")
    );
}

/// A round with no note opened by a move (a pulled unlock is not one):
/// nothing is said.
#[gpui::test]
fn a_round_with_nothing_moved_out_says_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-pulled-none");
    let (ws, _notes, cx) = open(cx);
    no_chat(&ws, cx);
    pulled_round(&ws, vec![], cx);
    assert_eq!(editor_notice(&ws, cx), None);
}

/// Moved out from under a Hands Off note there: said as a move here is,
/// that the assistant can change it again.
#[gpui::test]
fn a_pulled_move_out_of_a_hands_off_note_says_it_can_be_changed_again(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("left-hands-off-pulled");
    let (ws, notes, cx) = open(cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::toggle_hands_off_in(c, notes.q).unwrap());
    move_into(&ws, notes.n, DropAt::Into(notes.q), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    no_chat(&ws, cx);
    pulled_round(&ws, vec![(notes.n, crate::ai_lock::Opened::Edit)], cx);
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_HANDS_OFF));
}

/// The kind comes from the batch's levels: Hands Off to open is an edit,
/// Locked to Hands Off a read, and a level that didn't open isn't said.
#[test]
fn a_pulled_batch_says_what_each_note_was_opened_to() {
    use crate::ai_lock::Opened::{Edit, Read};
    use learning_skills_store::ai_marks::AiLevel::{HandsOff, Locked, None as Open};
    let mut round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false };
    let ids = ["a", "b", "c"];
    let id_of = |u: &str| ids.iter().position(|x| *x == u).map(|i| DocId(i as u64 + 1));
    let notes = [("a".to_string(), HandsOff, Open), ("b".to_string(), Locked, HandsOff), ("c".to_string(), HandsOff, HandsOff)];
    crate::phone::add_opened(&mut round, &notes, &["a".into(), "b".into(), "c".into()], &id_of);
    assert_eq!(round.opened, [(DocId(1), Edit), (DocId(2), Read)]);
}

/// One round that moved a note out from under a lock and brought a
/// paragraph clash: both are said, each in its turn (the round's notice
/// queue), neither replacing the other.
#[gpui::test]
fn a_pulled_move_out_waits_its_turn_with_the_rounds_other_notices(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-pulled-queue");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    no_chat(&ws, cx);
    let clash = vec![(notes.q, "SYNC TEST clash".to_string(), learning_skills_core::BlockId(1), "iPhone".to_string())];
    let round = crate::phone::Round { changed: true, study: false, conflicts: clash, from: vec![], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![(notes.n, crate::ai_lock::Opened::Read)], disk_full: false };
    ws.update(cx, |ws, cx| _ = ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    let mut said = vec![editor_notice(&ws, cx)];
    for _ in 0..4 {
        cx.executor().advance_clock(std::time::Duration::from_secs(13));
        cx.run_until_parked();
        said.push(editor_notice(&ws, cx));
    }
    let clash_words = "SYNC TEST clash: a paragraph was also edited on iPhone; both versions are in the note";
    assert!(said.iter().any(|s| s.as_deref() == Some(LEFT_LOCKED)), "{said:?}");
    assert!(said.iter().any(|s| s.as_deref() == Some(clash_words)), "{said:?}");
}

/// The open note typed in and deleted elsewhere, in the same round that
/// moved another note out from under a lock: "kept as a new note" (queued
/// first by the round) stays its whole time, then the move is said. The
/// move's notice waits; it never replaces the loss.
#[gpui::test]
fn a_pulled_move_out_never_replaces_a_loss_said_before_it(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("lock-left-pulled-loss");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    move_into(&ws, notes.n, DropAt::End, cx);
    no_chat(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open(notes.q, window, cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.insert("SYNC TEST typed")));
    let mut disk = crate::persistence::load().unwrap();
    disk.remove(notes.q);
    crate::persistence::save_changes(&mut disk);
    let round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![(notes.n, crate::ai_lock::Opened::Read)], disk_full: false };
    ws.update(cx, |ws, cx| _ = ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    let kept = editor_notice(&ws, cx).unwrap_or_default();
    assert!(kept.contains("kept as a new note"), "the loss first: {kept}");
    cx.executor().advance_clock(std::time::Duration::from_secs(11));
    cx.run_until_parked();
    assert_eq!(editor_notice(&ws, cx), Some(kept), "for its whole time");
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(editor_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED), "then the move");
}

/// Test 6 (the-join.md, step 4: the lock-left words first). Moved out
/// from under a locked note by you: the move's own notice says the
/// assistant can read it again, with Undo. Undo puts it back under the
/// lock, and then no notice says it can be read: none waited.
#[gpui::test]
fn moved_out_from_under_a_lock_the_words_come_with_undo_and_none_stay_after_it(cx: &mut TestAppContext) {
    use learning_skills_store::ai_marks::AiLevel;
    let _g = crate::persistence::held_test_dir("lock-left-undo");
    let (ws, notes, cx) = open(cx);
    move_into(&ws, notes.n, DropAt::Into(notes.p), cx);
    assert_eq!(read_level(notes.n), AiLevel::Locked, "held by P");
    move_into(&ws, notes.n, DropAt::End, cx);
    assert_eq!(read_level(notes.n), AiLevel::None);
    assert_eq!(move_notice(&ws, cx).as_deref(), Some(LEFT_LOCKED), "the lock-left words, as the move's notice, with Undo");
    click_undo(cx);
    assert_eq!(place(&ws, notes.n, cx).0, Some(notes.p), "back under P");
    assert_eq!(read_level(notes.n), AiLevel::Locked, "and locked again");
    for _ in 0..3 {
        let shown = notice(&ws, cx);
        assert!(!shown.as_deref().is_some_and(|s| s.contains("can read it again")), "no notice says it can be read: {shown:?}");
        cx.executor().advance_clock(std::time::Duration::from_secs(9));
        cx.run_until_parked();
    }
    ws.read_with(cx, |ws, cx| assert!(ws.editor.read(cx).waiting_texts().iter().all(|t| !t.contains("can read it again")), "none waits either"));
}
