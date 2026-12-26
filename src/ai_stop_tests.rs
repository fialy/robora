//! Stopping the AI (`stop_ai`), in a whole `Workspace` on a temporary
//! library, with fake `claude` runs (no real one runs in tests).

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::{ChildHandle, RunEvent};
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use serde_json::json;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// A turn under way, its `claude` faked: what's sent on the channel is
/// what it reads.
fn turn_running(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Tidy my notes", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Working on it".into()))).unwrap();
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    tx
}

fn log_of(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Line> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone())
}

/// The stand-in for `claude`: a process that would run for a minute.
#[test]
fn the_running_child_is_killed_and_a_finished_one_is_never_signalled() {
    let handle = crate::chat::ChildHandle::default();
    let mut child = handle.start(std::process::Command::new("/bin/sleep").arg("60")).unwrap().unwrap();
    let t = std::time::Instant::now();
    handle.kill();
    let status = handle.wait(&mut child).unwrap();
    assert!(!status.success() && t.elapsed() < std::time::Duration::from_secs(5), "{status:?}");
    // Cleared after `wait`: nothing is signalled.
    let handle = ChildHandle::default();
    let mut other = handle.start(std::process::Command::new("/bin/sleep").arg("60")).unwrap().unwrap();
    handle.clear(other.id());
    handle.kill();
    // Long enough for a signal, had one been sent, to have ended it.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(other.try_wait().unwrap().is_none(), "still running: never signalled");
    other.kill().unwrap();
    other.wait().unwrap();
}

/// ⌘. while a turn runs: it stops, the chat says so, and what the run
/// still sends isn't shown.
#[gpui::test]
fn cmd_period_stops_the_turn_and_the_chat_says_so(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-turn");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let tx = turn_running(&ws, cx);
    cx.dispatch_action(crate::app::StopAi);
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "not running any more");
    assert!(matches!(log_of(&ws, cx).last(), Some(Line::System(t)) if t == crate::chat::STOPPED));
    // The run, still sending: nothing of it shows.
    let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(" and more".into())));
    let _ = tx.send_blocking(RunEvent::Err("`claude` exited without a reply".into()));
    cx.run_until_parked();
    let log = log_of(&ws, cx);
    assert!(matches!(log.last(), Some(Line::System(t)) if t == crate::chat::STOPPED), "{log:?}");
    assert!(!log.iter().any(|l| matches!(l, Line::Assistant(t) if t.contains("and more")) || matches!(l, Line::Error(_))), "{log:?}");
    assert!(tx.is_closed(), "the turn's channel is closed: an Ollama turn stops making calls");
}

/// A question open on the card is kept, and a call sent before the stop
/// isn't applied; one sent after is.
#[gpui::test]
fn stop_keeps_the_question_and_answers_the_calls_waiting(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-calls");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "ask");
    let (ws, cx) = open(cx);
    // A parked question.
    let args = json!({ "title": "Asked about" });
    let res = ws.update_in(cx, |ws, window, cx| ws.apply_call("create_note", &args, crate::mcp_bridge::asked_now(), window, cx));
    let (q_tx, q_rx) = std::sync::mpsc::channel();
    crate::mcp_bridge::deliver(crate::mcp_bridge::Call::new("create_note", args, q_tx), res).expect("parked");
    // A call sent, not applied yet: on the loop's channel, read once the
    // stop has happened (the loop reads only when the main thread is free).
    let (loop_tx, loop_rx) = async_channel::unbounded();
    cx.update(|_, cx| crate::mcp_bridge::serve_calls(loop_rx, cx));
    let (w_tx, w_rx) = std::sync::mpsc::channel();
    let notes = ws.read_with(cx, |ws, cx| ws.lib(cx).len());
    loop_tx.send_blocking(crate::mcp_bridge::Call::new("create_note", json!({ "title": "Waiting" }), w_tx)).unwrap();
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx), "there was something to stop"));
    cx.run_until_parked();
    let kept = q_rx.recv().unwrap().unwrap();
    assert!(kept[0]["text"].as_str().unwrap().contains("kept"), "{kept:?}");
    assert!(crate::ai_ask::question().is_none());
    assert_eq!(w_rx.try_recv().unwrap(), Err(crate::mcp_bridge::STOPPED.into()));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).len()), notes, "nothing made");
    // One sent after the stop goes through.
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (a_tx, a_rx) = std::sync::mpsc::channel();
    loop_tx.send_blocking(crate::mcp_bridge::Call::new("create_note", json!({ "title": "After" }), a_tx)).unwrap();
    cx.run_until_parked();
    let after = a_rx.try_recv().unwrap();
    assert!(after.is_ok(), "a call after the stop goes through: {after:?}");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).len()), notes + 1);
    // Nothing left to stop.
    assert!(!ws.update(cx, |ws, cx| ws.stop_ai(cx)));
}

/// Esc stops the AI from the AI panel's field and from the note when it
/// has nothing of its own to close; not while a rename has it.
#[gpui::test]
fn esc_stops_the_ai_where_nothing_else_wants_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-esc");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    let busy = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy());
    // In the AI panel's field.
    let _tx = turn_running(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.agent_field.focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_keystrokes("escape");
    assert!(!busy(&ws, cx), "Esc in the AI field stops it");
    // In the note, with nothing of its own to close.
    let _tx = turn_running(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("escape");
    assert!(!busy(&ws, cx), "Esc in the note stops it");
    // A rename has Esc first: it's cancelled, the AI goes on.
    let _tx = turn_running(&ws, cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    ws.update_in(cx, |ws, window, cx| ws.start_rename(id, None, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert_eq!(ws.read_with(cx, |ws, _| ws.renaming), None, "the rename was cancelled");
    assert!(busy(&ws, cx), "and the AI wasn't stopped");
}

// ---- A run stopped before its `claude` starts ----

/// A fake `claude` that notes each start in a file, and what it's told to
/// do then; its folder.
fn fake_claude(name: &str, script: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("lsk-stop-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("claude");
    std::fs::write(&fake, format!("#!/bin/sh\necho started >> \"{}\"\n{script}\n", dir.join("starts").display())).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, fake)
}

fn starts(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join("starts")).map_or(0, |s| s.lines().count())
}

fn run(find: impl FnOnce() -> Option<std::path::PathBuf> + Send + 'static, dir: &std::path::Path, handle: &ChildHandle) -> async_channel::Receiver<RunEvent> {
    let prompts = crate::chat::Prompts { fresh: "SYNC TEST fresh".into(), turn: None };
    crate::chat::run_claude(find, dir.to_path_buf(), prompts, handle.clone(), crate::web_pages::Web::Off)
}

/// Waits (really) for the run's thread to end.
fn ended(rx: &async_channel::Receiver<RunEvent>) {
    while rx.recv_blocking().is_ok() {}
}

/// Stopped, or a note locked, while the run still looks for `claude` (or
/// waits for the last run to exit): it never starts, so nothing is sent.
#[test]
fn a_run_stopped_before_its_claude_starts_never_starts() {
    let _data = crate::persistence::TestDir::new("stop-before");
    let (dir, fake) = fake_claude("before", "");
    let handle = ChildHandle::default();
    let (found, wait) = std::sync::mpsc::channel::<()>();
    let rx = run(
        move || {
            wait.recv().unwrap();
            Some(fake)
        },
        &dir,
        &handle,
    );
    handle.kill();
    found.send(()).unwrap();
    ended(&rx);
    assert_eq!(starts(&dir), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each turn has a handle of its own: the last one's Stop doesn't keep the
/// next from starting.
#[gpui::test]
fn the_next_turn_starts_after_a_stop(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("stop-next");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let killed = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.chat.read(cx).child.killed());
    let _first = turn_running(&ws, cx);
    ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
    assert!(killed(&ws, cx));
    let _next = turn_running(&ws, cx);
    assert!(!killed(&ws, cx));
}

/// The saved chats' lines, as another start would read them.
fn saved() -> Vec<Vec<String>> {
    let lines = |id| crate::persistence::load_chat_with_uids(id).0.iter().map(|l| format!("{l:?}")).collect();
    crate::persistence::list_chats().iter().map(|c| lines(c.id)).collect()
}

fn debug(lines: &[Line]) -> Vec<String> {
    lines.iter().map(|l| format!("{l:?}")).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Quit,
    /// The app quits with its last window (`main::quit_mode`).
    LastWindow,
}

fn end(how: End, ws: Entity<Workspace>, cx: &mut VisualTestContext) {
    if how == End::LastWindow {
        drop(ws);
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        return cx.cx.app.borrow_mut().shutdown();
    }
    cx.cx.app.borrow_mut().shutdown();
    // Alive until now: it's the quit that saves, not the window going.
    drop(ws);
}

/// `text` sent, and `words` of the answer come.
fn asked(ws: &Entity<Workspace>, text: &str, words: Option<&str>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    if let Some(w) = words {
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(w.into()))).unwrap();
    }
    cx.run_until_parked();
    tx
}

fn done(tx: &async_channel::Sender<RunEvent>, cx: &mut VisualTestContext) {
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "Done".into(), is_error: false, session: None, resume_failed: false })).unwrap();
    cx.run_until_parked();
}

/// Quitting in the middle of an answer, by ⌘Q or with the last window,
/// keeps the question, what was answered and that it was stopped: in a new
/// chat, also before the first word, and in a saved one. It's the chat put
/// back at the next start.
fn quitting_keeps_it(cx: &mut TestAppContext, how: End, kept: bool, words: Option<&str>) {
    let _look = crate::design::theme_tests::hold_look();
    // A folder of its own for each case: they'd share one otherwise.
    let _dir = crate::persistence::TestDir::new(&format!("quit-answer-{how:?}-{kept}-{}", words.is_some()));
    let _turn = crate::ai_ask::tests::turn();
    swept(&_dir);
    let (ws, cx) = open(cx);
    let mut want = vec![];
    if kept {
        let tx = asked(&ws, "Tidy my notes", Some("Tidied."), cx);
        done(&tx, cx);
        want.extend([Line::User("Tidy my notes".into()), Line::Assistant("Tidied.".into())]);
    }
    let _tx = asked(&ws, "What links here?", words, cx);
    end(how, ws, cx);
    want.push(Line::User("What links here?".into()));
    want.extend(words.map(|w| Line::Assistant(w.into())));
    want.push(Line::System(crate::chat::STOPPED.into()));
    assert_eq!(saved(), [debug(&want)]);
    let id = crate::persistence::list_chats()[0].id;
    assert_eq!(crate::persistence::read_meta(crate::session::AGENT_CHAT), Some(id.to_string()));
}

#[gpui::test]
fn quitting_keeps_a_new_chats_question_and_answer_so_far(cx: &mut TestAppContext) {
    quitting_keeps_it(cx, End::Quit, false, Some("Two notes"));
}

#[gpui::test]
fn quitting_before_the_first_word_keeps_the_question(cx: &mut TestAppContext) {
    quitting_keeps_it(cx, End::Quit, false, None);
}

#[gpui::test]
fn quitting_keeps_a_saved_chats_last_question(cx: &mut TestAppContext) {
    quitting_keeps_it(cx, End::Quit, true, Some("Two notes"));
}

#[gpui::test]
fn closing_the_last_window_keeps_a_new_chat(cx: &mut TestAppContext) {
    quitting_keeps_it(cx, End::LastWindow, false, Some("Two notes"));
}

#[gpui::test]
fn closing_the_last_window_keeps_a_saved_chats_last_question(cx: &mut TestAppContext) {
    quitting_keeps_it(cx, End::LastWindow, true, None);
}

/// Two windows share the chat. One closed: the answer goes on. Then ⌘Q
/// with two again: it's kept once.
#[gpui::test]
fn one_window_closed_goes_on_and_two_quit_keep_it_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("quit-two");
    let _turn = crate::ai_ask::tests::turn();
    swept(&_dir);
    let (ws, cx) = open(cx);
    for close in [true, false] {
        let mut second = cx.clone();
        let (ws2, cx2) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
        cx2.run_until_parked();
        drop(ws2);
        if close {
            let tx = asked(&ws, "Tidy my notes", Some("Working"), cx);
            cx2.update(|window, _| window.remove_window());
            cx.run_until_parked();
            assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "the answer goes on");
            done(&tx, cx);
        }
    }
    let _tx = asked(&ws, "And the rest?", Some("Two"), cx);
    end(End::Quit, ws, cx);
    let stopped = saved().concat().iter().filter(|l| l.contains(crate::chat::STOPPED)).count();
    assert_eq!((saved().len(), saved()[0].len(), stopped), (1, 5, 1));
}

/// Nothing running: nothing is added, and the chat isn't written again.
#[gpui::test]
fn quitting_with_nothing_running_adds_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("quit-idle");
    let _turn = crate::ai_ask::tests::turn();
    swept(&_dir);
    let (ws, cx) = open(cx);
    let tx = asked(&ws, "Tidy my notes", Some("Tidied."), cx);
    done(&tx, cx);
    let before = (saved(), crate::persistence::list_chats());
    end(End::Quit, ws, cx);
    assert_eq!((saved(), crate::persistence::list_chats()), before);
}

/// In Live with Claude, and in a quiz (its tally is kept too).
#[gpui::test]
fn quitting_in_live_keeps_what_was_said(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("quit-live");
    let _turn = crate::ai_ask::tests::turn();
    swept(&_dir);
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        ws.chat.update(cx, |c, cx| {
            c.push(Line::User("What's in my tree note?".into()), cx);
            c.push(Line::Assistant("It says".into()), cx);
            c.agent_streaming = true;
        })
    });
    end(End::Quit, ws, cx);
    let want = [Line::User("What's in my tree note?".into()), Line::Assistant("It says".into()), Line::System(crate::chat::STOPPED.into())];
    assert_eq!(saved(), [debug(&want)]);
}

#[gpui::test]
fn quitting_in_a_quiz_keeps_its_tally(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("quit-quiz");
    let _turn = crate::ai_ask::tests::turn();
    swept(&_dir);
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx));
        ws.start_quiz(cx);
    });
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("First question?".into()))).unwrap();
    cx.run_until_parked();
    end(End::Quit, ws, cx);
    let lines = saved().concat();
    assert!(lines.iter().any(|l| l.contains("First question?")) && lines.last().unwrap().contains("Quiz stopped"), "{lines:?}");
}

/// A panel turn's `claude` is started with its turn id, which its MCP
/// server passes back with each call; one started without a turn has
/// none.
#[test]
fn a_panel_turns_claude_gets_its_turn() {
    let _data = crate::persistence::TestDir::new("turn-env");
    for (name, turn, want) in [("with", Some(42), "42"), ("without", None, "")] {
        let (dir, fake) = fake_claude(&format!("turn-{name}"), &format!("printf '%s' \"${}\" > \"$(dirname \"$0\")/turn\"", crate::mcp_bridge::TURN_ENV));
        let prompts = crate::chat::Prompts { fresh: "SYNC TEST fresh".into(), turn };
        let rx = crate::chat::run_claude(move || Some(fake), dir.clone(), prompts, ChildHandle::default(), crate::web_pages::Web::Off);
        ended(&rx);
        assert_eq!(std::fs::read_to_string(dir.join("turn")).unwrap(), want, "{name}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- A stopped turn's later calls, and a `claude` that doesn't go ----
//
// These tests stop turns and look at which numbers are stopped; the app
// keeps both in one place for all its windows, so they take their turn
// (`ai_ask::tests::turn`), as the tests that set the counter back do.

/// A call of turn `turn` made now, applied as the app's loop applies it.
/// `None`: it was parked for a yes. Its place among the stops is its own
/// (another test's Stop doesn't count for it): only its turn decides.
fn call_in(turn: Option<u64>, tool: &str, args: serde_json::Value, cx: &mut VisualTestContext) -> Option<Result<Vec<serde_json::Value>, String>> {
    let (reply, got) = std::sync::mpsc::channel();
    let call = crate::mcp_bridge::Call { turn, stops: u64::MAX, ..crate::mcp_bridge::Call::new(tool, args, reply) };
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(call, cx));
    cx.run_until_parked();
    got.try_recv().ok()
}

/// `call_in`, for one that's parked: where its answer comes.
fn parked_in(turn: u64, tool: &str, args: serde_json::Value, cx: &mut VisualTestContext) -> std::sync::mpsc::Receiver<Result<Vec<serde_json::Value>, String>> {
    let (reply, got) = std::sync::mpsc::channel();
    let call = crate::mcp_bridge::Call { turn: Some(turn), stops: u64::MAX, ..crate::mcp_bridge::Call::new(tool, args, reply) };
    let id = gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(call, cx));
    cx.run_until_parked();
    assert!(id.is_some() && crate::ai_ask::question().is_some(), "{tool}: asked");
    got
}

fn running_turn(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> u64 {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).journal_turn)
}

fn busy(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy())
}

/// A note with one line, saved and open.
fn note_open(ws: &Entity<Workspace>, title: &str, cx: &mut VisualTestContext) -> learning_skills_core::DocId {
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note(title, None).unwrap();
            sh.library.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown("as he left it");
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
    cx.run_until_parked();
    id
}

/// Everything a call could change: the library in memory and on disk, the
/// open note as the editor has it, the AI's Undo list for `turn`, and
/// whether a question is open.
fn state(ws: &Entity<Workspace>, turn: u64, cx: &mut VisualTestContext) -> String {
    use learning_skills_core::format::markdown::to_markdown;
    let all = |lib: &learning_skills_core::Library| {
        let mut ids = lib.roots().to_vec();
        let mut i = 0;
        while i < ids.len() {
            ids.extend_from_slice(lib.children(ids[i]));
            i += 1;
        }
        let mut notes: Vec<String> = ids.into_iter().filter_map(|id| lib.get(id).map(to_markdown)).collect();
        notes.sort();
        format!("{} notes: {notes:?}", lib.len())
    };
    let (memory, editor) = ws.read_with(cx, |ws, cx| (all(ws.lib(cx)), to_markdown(&ws.editor.read(cx).core.doc)));
    let disk = crate::persistence::load().map(|l| all(&l)).unwrap_or_default();
    let undo = crate::ai_journal::journal().entries.iter().filter(|e| e.turn == Some(turn) && !e.notes.is_empty()).count();
    format!("memory {memory}\ndisk {disk}\neditor {editor}\nundo {undo}\nasked {}", crate::ai_ask::question().is_some())
}

/// A turn that was stopped sends more calls afterwards (its `claude`
/// outlived the signal, or its tool server still had them): each is
/// refused and changes nothing, reads and the web question too. The next
/// turn's calls go through, and the stopped one's are still refused while
/// it runs.
#[gpui::test]
fn a_stopped_turns_later_calls_are_refused_and_change_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-later");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    crate::persistence::write_meta(crate::web_pages::KEY, "1");
    crate::persistence::write_meta(crate::web_pages::ASK_KEY, "1");
    let (ws, cx) = open(cx);
    let id = note_open(&ws, "SYNC TEST stopped", cx);
    let s = id.0.to_string();
    let _first = turn_running(&ws, cx);
    let stopped = running_turn(&ws, cx);
    // While it runs, its calls are applied.
    let while_running = call_in(Some(stopped), "append_to_note", json!({ "id_or_slug": s, "markdown": "added while it ran" }), cx);
    assert!(matches!(while_running, Some(Ok(_))), "{while_running:?}");
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx)));
    cx.run_until_parked();
    let before = state(&ws, stopped, cx);
    assert!(before.contains("added while it ran") && before.contains("undo 1"), "{before}");
    let later = || {
        vec![
            ("read_note", json!({ "id_or_slug": s })),
            ("list_notes", json!({})),
            ("append_to_note", json!({ "id_or_slug": s, "markdown": "added after the stop" })),
            ("write_note", json!({ "id_or_slug": s, "markdown": "written after the stop" })),
            ("create_note", json!({ "title": "SYNC TEST made after the stop" })),
            ("add_svg", json!({ "note": s, "svg": "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>" })),
            ("add_page", json!({ "note": s, "title": "T", "html": "<!DOCTYPE html><title>T</title></html>" })),
            ("run_command", json!({ "id": "note.rename", "args": { "note": s, "title": "SYNC TEST renamed after the stop" } })),
            ("run_command", json!({ "id": "edit.insert_at_cursor", "args": { "markdown": "typed after the stop" } })),
            ("delete_note", json!({ "id_or_slug": s })),
            (crate::web_pages::TOOL, json!({ "tool_name": "WebSearch", "input": { "query": "after the stop" } })),
        ]
    };
    for (tool, args) in later() {
        assert_eq!(call_in(Some(stopped), tool, args, cx), Some(Err(crate::mcp_bridge::STOPPED.into())), "{tool}, after the stop");
    }
    assert_eq!(state(&ws, stopped, cx), before, "nothing changed, in memory, on disk, in the editor or in the Undo list");
    // Another provider's turn makes its calls on its own thread, for the
    // turn that thread works for: the same answer.
    crate::ai_journal::set_caller_turn(Some(stopped));
    let (reply, got) = std::sync::mpsc::channel();
    let call = crate::mcp_bridge::Call { stops: u64::MAX, ..crate::mcp_bridge::Call::new("delete_note", json!({ "id_or_slug": s }), reply) };
    crate::ai_journal::set_caller_turn(None);
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(call, cx));
    assert_eq!(got.try_recv().unwrap(), Err(crate::mcp_bridge::STOPPED.into()));
    // The next turn, started right after: its own calls go through, and
    // the stopped one's still don't (its web question isn't asked in the
    // new turn's name either).
    let _next = turn_running(&ws, cx);
    let next = running_turn(&ws, cx);
    assert_ne!(next, stopped);
    for (tool, args) in later() {
        assert_eq!(call_in(Some(stopped), tool, args, cx), Some(Err(crate::mcp_bridge::STOPPED.into())), "{tool}, while the next turn runs");
    }
    assert_eq!(state(&ws, stopped, cx), before);
    let ok = call_in(Some(next), "append_to_note", json!({ "id_or_slug": s, "markdown": "added by the next turn" }), cx);
    assert!(matches!(ok, Some(Ok(_))), "{ok:?}");
    let now = state(&ws, next, cx);
    assert!(now.contains("added by the next turn") && now.contains("undo 1") && !now.contains("after the stop"), "{now}");
    // And one from outside any turn (Neovim's, say).
    let outside = call_in(None, "read_note", json!({ "id_or_slug": s }), cx);
    assert!(matches!(outside, Some(Ok(_))), "{outside:?}");
    // The next turn's web question is asked as before.
    assert_eq!(call_in(Some(next), crate::web_pages::TOOL, json!({ "tool_name": "WebSearch", "input": { "query": "the next turn's" } }), cx), None, "parked for a yes");
    assert!(crate::ai_ask::question().is_some());
    ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
}

/// How a turn is stopped other than by ⌘. or Esc.
#[derive(Clone, Copy, Debug)]
enum Stop {
    /// The phone's Stop, the relay turned off, its device removed
    /// (`ai_relay::stop_running`).
    Phone,
    /// A page opened that he hadn't given (`web_pages::WENT_AROUND`).
    WebRule,
}

fn stop_by(how: Stop, ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| match how {
            Stop::Phone => assert!(c.stop(cx)),
            Stop::WebRule => assert!(c.stop_saying(Line::Error(crate::web_pages::WENT_AROUND.into()), cx)),
        })
    });
    cx.run_until_parked();
}

/// A turn asks before it deletes or edits, and is stopped while its card
/// is open, by a way that isn't ⌘.: the card closes, kept, and nothing is
/// changed. A yes that still gets to it (answered as the turn was being
/// stopped, on the Mac or the phone) changes nothing either, at the
/// answer and where the call is applied.
#[gpui::test]
fn a_stopped_turns_question_is_closed_and_a_yes_to_it_changes_nothing(cx: &mut TestAppContext) {
    use crate::ai_ask::{Answer, AskHost};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-asked");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "ask");
    let (ws, cx) = open(cx);
    let id = note_open(&ws, "SYNC TEST asked about", cx);
    let s = id.0.to_string();
    let asks = || vec![("delete_note", json!({ "id_or_slug": s })), ("append_to_note", json!({ "id_or_slug": s, "markdown": "added on a yes" }))];
    for how in [Stop::Phone, Stop::WebRule] {
        for (tool, args) in asks() {
            let case = format!("{tool}, stopped by {how:?}");
            let _tx = turn_running(&ws, cx);
            let turn = running_turn(&ws, cx);
            let before = state(&ws, turn, cx);
            let answer = parked_in(turn, tool, args.clone(), cx);
            stop_by(how, &ws, cx);
            assert!(crate::ai_ask::question().is_none(), "{case}: its card is closed");
            let kept = answer.try_recv().expect("answered").unwrap();
            assert!(kept[0]["text"].as_str().unwrap().contains("kept"), "{case}: {kept:?}");
            assert_eq!(state(&ws, turn, cx), before, "{case}");
            // A yes that still gets to a question of that turn's: asked
            // again here as the stopped turn's, then answered yes.
            for through_the_host in [true, false] {
                let (reply, got) = std::sync::mpsc::channel();
                let asked = {
                    let _t = crate::ai_journal::Applying::new(Some(turn));
                    crate::ai_ask::park(tool, args.clone(), "Sure?".into(), reply).expect("parked")
                };
                let settled = ws.update_in(cx, |ws, window, cx| {
                    crate::ai_ask::settle(asked, Answer::Yes, |tool, args| match through_the_host {
                        // As the card and the phone apply it.
                        true => ws.apply_answered(tool, args, window, cx),
                        // The answer's own check, whatever applies it.
                        false => match ws.apply_call(tool, args, crate::mcp::Asked::Yes, window, cx)? {
                            crate::mcp::Outcome::Done(parts) => Ok(parts),
                            crate::mcp::Outcome::Ask(_) => Err("asked again".into()),
                        },
                    })
                });
                cx.run_until_parked();
                assert!(settled);
                assert_eq!(got.try_recv().unwrap(), Err(crate::mcp_bridge::STOPPED.into()), "{case}, through the host: {through_the_host}");
                assert_eq!(state(&ws, turn, cx), before, "{case}");
            }
            // Where it's applied, on its own.
            let applied = {
                let _t = crate::ai_journal::Applying::new(Some(turn));
                ws.update_in(cx, |ws, window, cx| ws.apply_answered(tool, &args, window, cx))
            };
            assert_eq!(applied, Err(crate::mcp_bridge::STOPPED.into()), "{case}");
            assert_eq!(state(&ws, turn, cx), before, "{case}");
        }
    }
    // A turn that wasn't stopped: its card works as before.
    let _tx = turn_running(&ws, cx);
    let turn = running_turn(&ws, cx);
    for (tool, args) in asks().into_iter().rev() {
        let answer = parked_in(turn, tool, args, cx);
        let (asked, ..) = crate::ai_ask::question().unwrap();
        ws.update_in(cx, |ws, window, cx| crate::ai_ask::settle(asked, Answer::Yes, |tool, args| ws.apply_answered(tool, args, window, cx)));
        cx.run_until_parked();
        let did = answer.try_recv().expect("answered");
        assert!(did.is_ok(), "{tool}: {did:?}");
        match tool {
            "delete_note" => assert!(!ws.read_with(cx, |ws, cx| ws.lib(cx).contains(id)), "deleted on his yes"),
            _ => assert!(state(&ws, turn, cx).contains("added on a yes")),
        }
    }
    ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
}

/// Live with Ollama or the AI on this Mac has no typed turn of its own:
/// an utterance gets a new number, never the last typed turn's, which may
/// have been stopped (its calls would all be refused).
#[gpui::test]
fn a_live_utterance_after_a_stopped_turn_has_a_number_of_its_own(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-live-turn");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let _first = turn_running(&ws, cx);
    let stopped = running_turn(&ws, cx);
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx)));
    assert!(crate::mcp_bridge::turn_stopped(stopped));
    let _tx = said_live(&ws, crate::app::Provider::Ollama, cx);
    let live = running_turn(&ws, cx);
    assert!(live != stopped && !crate::mcp_bridge::turn_stopped(live), "{live} after {stopped}");
    // Stopped in its turn, it's that number that's refused.
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx)));
    assert!(crate::mcp_bridge::turn_stopped(live));
    drop(ws);
    gone(cx);
}

/// Live is on (its recogniser and its `claude` aren't started in tests),
/// and an utterance goes to `provider`, whose answer is faked.
fn said_live(ws: &Entity<Workspace>, provider: crate::app::Provider, cx: &mut VisualTestContext) -> async_channel::Sender<crate::ollama::OllamaEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        ws.chat.update(cx, |c, _| {
            c.provider = provider;
            c.fake_ollama.push_back(rx);
        });
        ws.dispatch_live_utterance("What's in this note?".into(), cx);
    });
    cx.run_until_parked();
    tx
}

/// A typed turn runs while Live is turned on and off again, and while a
/// Live reply ends: it's still the running turn, shown as one, and Stop
/// still stops it. (It used to be forgotten: not marked, not killed, and
/// out of Stop's reach, while its `claude` went on.)
#[gpui::test]
fn a_typed_turn_stays_stoppable_when_live_goes_on_and_off(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-live-typed");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let tx = turn_running(&ws, cx);
    let typed = running_turn(&ws, cx);
    let handle = ws.read_with(cx, |ws, cx| ws.chat.read(cx).child.clone());
    // Live on, then off with its button (`toggle_live`'s off).
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        ws.stop_live(cx);
    });
    cx.run_until_parked();
    assert!(busy(&ws, cx), "the typed turn is still the running one after Live went off");
    // A Live reply ending meanwhile (what its `Result` does).
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.finish_reply(cx)));
    assert!(busy(&ws, cx), "and after a Live reply ended");
    assert!(!crate::mcp_bridge::turn_stopped(typed) && !handle.killed() && !tx.is_closed(), "it goes on");
    // Stop finds it.
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx), "there's a turn to stop"));
    cx.run_until_parked();
    assert!(!busy(&ws, cx) && crate::mcp_bridge::turn_stopped(typed) && handle.killed() && tx.is_closed());
    assert!(log_of(&ws, cx).iter().any(|l| matches!(l, Line::System(t) if t == crate::chat::STOPPED)));
    drop(ws);
    gone(cx);
}

/// Live with Ollama or the AI on this Mac, turned off with its button
/// while an utterance is being answered: that run is stopped (its number
/// refused, its channel closed), not left running where Stop can't find it.
#[gpui::test]
fn turning_live_off_stops_the_utterance_being_answered(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-live-off");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    // (The AI on this Mac goes the same way; its turn isn't faked here.)
    let tx = said_live(&ws, crate::app::Provider::Ollama, cx);
    let live = running_turn(&ws, cx);
    assert!(busy(&ws, cx) && !crate::mcp_bridge::turn_stopped(live), "answering");
    ws.update(cx, |ws, cx| ws.stop_live(cx));
    cx.run_until_parked();
    assert!(crate::mcp_bridge::turn_stopped(live), "what it still sends is refused");
    assert!(!busy(&ws, cx), "and the chat is free");
    assert!(tx.is_closed(), "its channel is closed: it makes no more calls");
    assert!(!ws.update(cx, |ws, cx| ws.stop_ai(cx)), "nothing is left for Stop");
    drop(ws);
    gone(cx);
}

/// A new Live utterance while the one before is still being answered
/// replaces it: the old one's number is stopped, the new one's isn't.
#[gpui::test]
fn a_new_live_utterance_stops_the_one_it_replaces(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-stop-live-next");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let _first = said_live(&ws, crate::app::Provider::Ollama, cx);
    let first = running_turn(&ws, cx);
    let _second = said_live(&ws, crate::app::Provider::Ollama, cx);
    let second = running_turn(&ws, cx);
    assert_ne!(first, second);
    assert!(crate::mcp_bridge::turn_stopped(first), "the replaced one's calls are refused");
    assert!(!crate::mcp_bridge::turn_stopped(second) && busy(&ws, cx), "the new one runs");
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx)));
    assert!(crate::mcp_bridge::turn_stopped(second));
    drop(ws);
    gone(cx);
}

/// The window gone before the test's folder is: what it saves as it goes
/// is saved there, and the folder isn't made again after the test.
fn gone(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

/// How long a stand-in `claude` runs when nothing ends it: no test leaves
/// one behind for longer, whatever fails.
const FAKE_SECS: u32 = 12;

/// The body of a script that ignores SIGTERM and says `ready` once it does.
fn deaf(ready: &str) -> String {
    format!("trap '' TERM\n{ready}\ni=0\nwhile [ $i -lt {FAKE_SECS} ]; do sleep 1 >/dev/null 2>&1; i=$((i+1)); done")
}

/// A stand-in child, killed and reaped when the test lets go of it,
/// also when an assertion failed first.
struct Fake(std::process::Child);

impl Drop for Fake {
    fn drop(&mut self) {
        // Through the child's own handle: nothing is sent once it's reaped.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A stand-in for a `claude` that ignores SIGTERM, started on `handle`;
/// back once it does ignore it.
fn deaf_child(handle: &ChildHandle) -> Fake {
    use std::io::BufRead;
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c").arg(deaf("echo ready")).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped());
    let mut child = Fake(handle.start(&mut cmd).unwrap().unwrap());
    let mut line = String::new();
    std::io::BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "ready");
    child
}

/// A stand-in for a `claude` that goes on SIGTERM, started on `handle`.
fn hearing_child(handle: &ChildHandle) -> Fake {
    Fake(handle.start(std::process::Command::new("/bin/sleep").arg(FAKE_SECS.to_string())).unwrap().unwrap())
}

/// A folder removed when the test lets go of it, also when it failed.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What ended it: the signal's number.
fn ended_by(status: std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

/// Long enough for a child that goes on SIGTERM to be seen gone on a busy
/// machine; nothing waits this long when it does go.
const AMPLE: std::time::Duration = std::time::Duration::from_secs(20);

/// One that ignores SIGTERM gets SIGKILL after the wait, not before.
#[test]
fn a_claude_that_ignores_sigterm_is_killed_after_the_wait() {
    let wait = std::time::Duration::from_millis(400);
    let handle = ChildHandle::default();
    let mut child = deaf_child(&handle);
    let t = std::time::Instant::now();
    handle.kill_within(wait);
    let status = handle.wait(&mut child.0).unwrap();
    let took = t.elapsed();
    assert_eq!(ended_by(status), Some(libc::SIGKILL), "{status:?}");
    assert!(took >= wait && took < std::time::Duration::from_secs(u64::from(FAKE_SECS) - 2), "{took:?}");
    assert_eq!(handle.signals(), [libc::SIGTERM, libc::SIGKILL]);
}

/// One that exits on SIGTERM is never sent SIGKILL, and nothing at all is
/// sent once a child has been reaped: not by a stop, not by the wait
/// running out, not at quit.
#[test]
fn one_that_goes_on_sigterm_gets_nothing_more_and_a_reaped_one_gets_nothing() {
    let handle = ChildHandle::default();
    let mut child = hearing_child(&handle);
    // The second signal would come after a wait it doesn't need.
    handle.kill_within(AMPLE);
    assert_eq!(ended_by(handle.wait(&mut child.0).unwrap()), Some(libc::SIGTERM));
    handle.kill_before_quit(AMPLE);
    assert_eq!(handle.signals(), [libc::SIGTERM]);
    // One that ended by itself, then a stop whose wait runs out, and a quit.
    let wait = std::time::Duration::from_millis(100);
    let handle = ChildHandle::default();
    let mut child = Fake(handle.start(&mut std::process::Command::new("/usr/bin/true")).unwrap().unwrap());
    assert!(handle.wait(&mut child.0).unwrap().success());
    handle.kill_within(wait);
    std::thread::sleep(wait * 3);
    let t = std::time::Instant::now();
    handle.kill_before_quit(AMPLE);
    assert!(t.elapsed() < AMPLE / 4, "nothing to wait for");
    assert_eq!(handle.signals(), [] as [i32; 0]);
    assert!(handle.over());
}

/// Stop, through a whole run (`run_claude`), of a `claude` that ignores
/// SIGTERM: it's gone within the wait, and the tool server it started sees
/// its stdin close (here a stand-in that reads until then, as
/// `--mcp-server` does). It was started with this run of the app's word
/// beside its turn.
#[test]
fn stop_ends_a_claude_that_ignores_sigterm_and_its_tool_server_goes_too() {
    let _data = crate::persistence::TestDir::new("stop-deaf");
    let script = format!(
        "d=\"$(dirname \"$0\")\"\nprintf '%s %s' \"${}\" \"${}\" > \"$d/said\"\nmkfifo \"$d/in\"\n(cat \"$d/in\" >/dev/null; echo gone > \"$d/server-gone\") >/dev/null 2>&1 &\nexec 3>\"$d/in\"\n{}",
        crate::mcp_bridge::TURN_ENV,
        crate::mcp_bridge::RUN_ENV,
        deaf("echo ready > \"$d/ready\"").replace("sleep 1 ", "sleep 1 3>&- ")
    );
    let (dir, fake) = fake_claude("deaf", &script);
    let _folder = Folder(dir.clone());
    let handle = ChildHandle::default();
    let prompts = crate::chat::Prompts { fresh: "SYNC TEST fresh".into(), turn: Some(41) };
    let rx = crate::chat::run_claude(move || Some(fake), dir.clone(), prompts, handle.clone(), crate::web_pages::Web::Off);
    let within = |what: &dyn Fn() -> bool, wait: std::time::Duration| {
        let until = std::time::Instant::now() + wait;
        while !what() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        what()
    };
    assert!(within(&|| dir.join("ready").exists(), std::time::Duration::from_secs(5)), "the fake claude started");
    assert_eq!(std::fs::read_to_string(dir.join("said")).unwrap(), format!("41 {}", crate::mcp_bridge::run_id()));
    let t = std::time::Instant::now();
    handle.kill();
    let over = || loop {
        match rx.try_recv() {
            Ok(_) => {}
            Err(async_channel::TryRecvError::Empty) => return false,
            Err(async_channel::TryRecvError::Closed) => return true,
        }
    };
    // Well within the stand-in's own end, which would also end the run.
    let gone = within(&over, crate::chat::KILL_WAIT + std::time::Duration::from_secs(5));
    let took = t.elapsed();
    let server_gone = within(&|| dir.join("server-gone").exists(), std::time::Duration::from_secs(2));
    assert!(gone, "still running {took:?} after Stop");
    assert!(took >= crate::chat::KILL_WAIT, "it had the wait first: {took:?}");
    assert_eq!(handle.signals(), [libc::SIGTERM, libc::SIGKILL]);
    assert!(server_gone, "its tool server saw its stdin close");
    assert!(handle.over());
}

/// A test's folder, removed once more as the test's thread ends: a window
/// still there after the quit saves into it as it's released, which is
/// after the test itself is over.
struct Swept(std::path::PathBuf);

thread_local! {
    static SWEPT: std::cell::RefCell<Option<Swept>> = const { std::cell::RefCell::new(None) };
}

fn swept(dir: &crate::persistence::TestDir) {
    SWEPT.with(|s| *s.borrow_mut() = Some(Swept(dir.0.clone())));
}

impl Drop for Swept {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The run's own thread, which waits for its `claude` and says how it
/// ended.
fn reaped_by_its_run(handle: &ChildHandle, mut child: Fake) -> std::thread::JoinHandle<Option<i32>> {
    let handle = handle.clone();
    std::thread::spawn(move || ended_by(handle.wait(&mut child.0).unwrap()))
}

/// The app quits (⌘Q, or its last window closed) while a `claude` runs
/// that ignores SIGTERM (`deaf`), also when Stop was pressed just before:
/// it's killed before the quit is over, which it doesn't hold up for
/// long. One that goes on SIGTERM is never sent SIGKILL.
fn quitting_leaves_no_claude(cx: &mut TestAppContext, how: End, stop_first: bool, deaf: bool) {
    let _look = crate::design::theme_tests::hold_look();
    // A folder of its own for each case: they run side by side.
    let _dir = crate::persistence::TestDir::new(&format!("quit-claude-{how:?}-{stop_first}-{deaf}"));
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    swept(&_dir);
    let _tx = turn_running(&ws, cx);
    let handle = ws.read_with(cx, |ws, cx| ws.chat.read(cx).child.clone());
    let run = reaped_by_its_run(&handle, if deaf { deaf_child(&handle) } else { hearing_child(&handle) });
    if stop_first {
        ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx)));
    }
    // One that does go isn't hurried into a kill by a busy machine.
    crate::chat::TEST_QUIT_WAIT.with(|w| w.set((!deaf).then_some(AMPLE)));
    let t = std::time::Instant::now();
    end(how, ws, cx);
    let took = t.elapsed();
    crate::chat::TEST_QUIT_WAIT.with(|w| w.set(None));
    let by = run.join().unwrap();
    let (want, sent) = if deaf { (libc::SIGKILL, vec![libc::SIGTERM, libc::SIGKILL]) } else { (libc::SIGTERM, vec![libc::SIGTERM]) };
    assert_eq!(by, Some(want));
    assert_eq!(handle.signals(), sent);
    // Not held up for long: far from the stand-in's own end.
    assert!(took < std::time::Duration::from_secs(u64::from(FAKE_SECS) / 2), "the quit took {took:?}");
}

#[gpui::test]
fn quitting_kills_a_claude_that_ignores_sigterm(cx: &mut TestAppContext) {
    quitting_leaves_no_claude(cx, End::Quit, false, true);
}

#[gpui::test]
fn quitting_right_after_a_stop_kills_a_claude_that_ignores_sigterm(cx: &mut TestAppContext) {
    quitting_leaves_no_claude(cx, End::Quit, true, true);
}

#[gpui::test]
fn closing_the_last_window_kills_a_claude_that_ignores_sigterm(cx: &mut TestAppContext) {
    quitting_leaves_no_claude(cx, End::LastWindow, false, true);
}

#[gpui::test]
fn quitting_never_sends_sigkill_to_a_claude_that_goes_on_sigterm(cx: &mut TestAppContext) {
    quitting_leaves_no_claude(cx, End::Quit, false, false);
}

/// Stop, a new message, then quit within the wait: the first turn's
/// `claude` is still going (it ignores SIGTERM, and the thread that would
/// kill it ends with the app), and so is the second's. Neither is left:
/// every `claude` the chat started stays within reach until it has gone.
#[gpui::test]
fn quitting_kills_an_earlier_turns_claude_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("quit-claude-two");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    swept(&_dir);
    let child_of = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.chat.read(cx).child.clone());
    let _first = turn_running(&ws, cx);
    let first = child_of(&ws, cx);
    let first_run = reaped_by_its_run(&first, deaf_child(&first));
    ws.update(cx, |ws, cx| assert!(ws.stop_ai(cx)));
    let _second = turn_running(&ws, cx);
    let second = child_of(&ws, cx);
    let second_run = reaped_by_its_run(&second, deaf_child(&second));
    // A name asked for meanwhile: its `claude` is one of the chat's too.
    let name = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.new_child()));
    let name_run = reaped_by_its_run(&name, deaf_child(&name));
    let t = std::time::Instant::now();
    end(End::Quit, ws, cx);
    let took = t.elapsed();
    for (which, run, handle) in [("the first turn's", first_run, first), ("the second turn's", second_run, second), ("a name's", name_run, name)] {
        assert_eq!(run.join().unwrap(), Some(libc::SIGKILL), "{which}");
        assert_eq!(handle.signals(), [libc::SIGTERM, libc::SIGKILL], "{which}");
    }
    assert!(took < std::time::Duration::from_secs(u64::from(FAKE_SECS) / 2), "the quit took {took:?}");
}
