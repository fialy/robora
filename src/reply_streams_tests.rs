//! An answer cut off by a crash keeps what was written, and says so
//! (ai-reply-saved-as-it-streams.md): the reply is saved after each
//! finished paragraph and every 5 s while text comes, and at the next
//! launch a turn that never ended gets `CUT_OFF` under it, once.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::time::Duration;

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

fn send(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

fn delta(tx: &async_channel::Sender<RunEvent>, t: &str, cx: &mut VisualTestContext) {
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(t.into()))).unwrap();
    cx.run_until_parked();
}

fn chat_id(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> i64 {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("the question is saved")
}

/// What another start reads: the chat's lines on disk.
fn on_disk(id: i64) -> Vec<Line> {
    crate::persistence::load_chat_with_uids(id).0
}

fn dbg_lines(lines: &[Line]) -> Vec<String> {
    lines.iter().map(|l| format!("{l:?}")).collect()
}

fn answer_on_disk(id: i64) -> String {
    on_disk(id).into_iter().find_map(|l| if let Line::Assistant(t) = l { Some(t) } else { None }).unwrap_or_default()
}

fn cut_lines(id: i64) -> usize {
    on_disk(id).iter().filter(|l| matches!(l, Line::System(t) if t == crate::chat::CUT_OFF)).count()
}

/// 1. Three paragraphs streamed, then the app gone without the turn
/// ending (nothing quits or stops it): the first two are on disk. One
/// paragraph's tokens alone save nothing (never a save per token).
#[gpui::test]
fn a_reply_is_saved_paragraph_by_paragraph(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-paragraphs");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST tell me", cx);
    let id = chat_id(&ws, cx);
    delta(&tx, "SYNC TEST one", cx);
    delta(&tx, " still one.", cx);
    assert_eq!(answer_on_disk(id), "", "no save inside a paragraph");
    delta(&tx, "\n\nSYNC TEST two.", cx);
    delta(&tx, "\n", cx);
    delta(&tx, "\nSYNC TEST thr", cx);
    let kept = answer_on_disk(id);
    assert!(kept.starts_with("SYNC TEST one still one.\n\nSYNC TEST two."), "{kept:?}");
    // A paragraph that ends with a new message from Claude counts too.
    delta(&tx, "ee.", cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart)).unwrap();
    delta(&tx, "SYNC TEST four", cx);
    assert!(answer_on_disk(id).contains("SYNC TEST three."), "{:?}", answer_on_disk(id));
}

/// While text keeps coming without a paragraph's end, it's saved at least
/// every 5 s.
#[gpui::test]
fn a_long_paragraph_is_saved_every_five_seconds(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-five");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST tell me", cx);
    let id = chat_id(&ws, cx);
    delta(&tx, "SYNC TEST a", cx);
    cx.executor().advance_clock(Duration::from_secs(3));
    delta(&tx, " b", cx);
    assert_eq!(answer_on_disk(id), "", "not yet 5 s");
    cx.executor().advance_clock(Duration::from_secs(3));
    delta(&tx, " c", cx);
    assert_eq!(answer_on_disk(id), "SYNC TEST a b c");
}

/// 2. At the next launch the cut-off line is under that turn, stored, and
/// a second launch doesn't add another.
#[gpui::test]
fn a_turn_cut_by_a_crash_says_so_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-cut");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST tell me", cx);
    let id = chat_id(&ws, cx);
    delta(&tx, "SYNC TEST one.", cx);
    delta(&tx, "\n\nSYNC TEST tw", cx);
    // The crash: nothing ends the turn; the next launch reads the disk.
    assert_eq!(crate::persistence::close_cut_turns(), 1);
    let lines = dbg_lines(&on_disk(id));
    assert_eq!(lines.last(), Some(&format!("{:?}", Line::System(crate::chat::CUT_OFF.into()))), "{lines:?}");
    assert_eq!(lines[0], format!("{:?}", Line::User("SYNC TEST tell me".into())));
    assert_eq!(crate::persistence::close_cut_turns(), 0);
    assert_eq!(cut_lines(id), 1);
    drop(tx);
}

/// Cut before the first word: the question alone, then the line.
#[gpui::test]
fn a_turn_cut_before_its_first_word_says_so_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-cut-early");
    let (ws, cx) = open(cx);
    let _tx = send(&ws, "SYNC TEST tell me", cx);
    let id = chat_id(&ws, cx);
    assert_eq!(crate::persistence::close_cut_turns(), 1);
    assert_eq!(dbg_lines(&on_disk(id)), dbg_lines(&[Line::User("SYNC TEST tell me".into()), Line::System(crate::chat::CUT_OFF.into())]));
}

/// 3. A turn that ended normally, or with "Stopped by you.", gets no
/// cut-off line.
#[gpui::test]
fn a_turn_that_ended_gets_no_cut_off_line(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-ended");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST first", cx);
    delta(&tx, "SYNC TEST one.\n\nSYNC TEST two.", cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "Done".into(), is_error: false, session: None, resume_failed: false })).unwrap();
    cx.run_until_parked();
    let first = chat_id(&ws, cx);
    let tx = send(&ws, "SYNC TEST second", cx);
    delta(&tx, "SYNC TEST half.\n\nSYNC TEST mo", cx);
    ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
    cx.run_until_parked();
    assert_eq!(crate::persistence::close_cut_turns(), 0);
    assert_eq!(cut_lines(first), 0);
    assert!(matches!(on_disk(first).last(), Some(Line::System(t)) if t == crate::chat::STOPPED));
}

/// The chat's `ChatLineAdded` texts logged for the other devices.
fn sent_texts() -> Vec<String> {
    let mut out = Vec::new();
    crate::persistence::with_conn(|c| {
        out = c
            .prepare("SELECT json_extract(payload, '$.op.text') FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatLineAdded' ORDER BY rowid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
    });
    out
}

/// 4. Chat sync (pin), a new chat: nothing of it is pushed while its first
/// turn is answered, however often it's saved (no device lists it under
/// its first message mid-answer); it goes once the cut-off line ends it,
/// with the line.
#[gpui::test]
fn a_new_chat_mid_answer_has_nothing_in_the_push(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-sync");
    crate::persistence::with_conn(|c| _ = learning_skills_store::chat::migrate_chat_sync(c).unwrap());
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST tell me", cx);
    let id = chat_id(&ws, cx);
    delta(&tx, "SYNC TEST one.\n\nSYNC TEST two.\n\nSYNC TEST th", cx);
    assert!(answer_on_disk(id).contains("SYNC TEST two."), "saved");
    assert_eq!(sent_texts(), Vec::<String>::new(), "nothing, not even the question");
    assert_eq!(chats_created(), 0, "nor the chat");
    assert_eq!(crate::persistence::close_cut_turns(), 1);
    let sent = sent_texts();
    assert_eq!(sent.first().map(String::as_str), Some("SYNC TEST tell me"), "{sent:?}");
    assert!(sent.iter().any(|t| t.starts_with("SYNC TEST one.\n\nSYNC TEST two.")), "{sent:?}");
    assert_eq!(sent.last().map(String::as_str), Some(crate::chat::CUT_OFF));
}

/// A later turn in a chat already sent: its question goes when it's
/// asked, its half-written reply doesn't (8a), until the cut-off line.
#[gpui::test]
fn a_later_turns_half_reply_is_not_sent_until_it_has_an_end(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-sync-later");
    crate::persistence::with_conn(|c| _ = learning_skills_store::chat::migrate_chat_sync(c).unwrap());
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST first", cx);
    delta(&tx, "SYNC TEST answered.", cx);
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let tx = send(&ws, "SYNC TEST second", cx);
    delta(&tx, "SYNC TEST half.\n\nSYNC TEST mo", cx);
    let sent = sent_texts();
    assert_eq!(sent.last().map(String::as_str), Some("SYNC TEST second"), "{sent:?}");
    assert!(!sent.iter().any(|t| t.contains("SYNC TEST half.")), "{sent:?}");
    assert_eq!(crate::persistence::close_cut_turns(), 1);
    assert!(sent_texts().iter().any(|t| t.starts_with("SYNC TEST half.")));
    assert_eq!(sent_texts().last().map(String::as_str), Some(crate::chat::CUT_OFF));
}

fn chats_created() -> i64 {
    let mut n = 0;
    crate::persistence::with_conn(|c| n = c.query_row("SELECT count(*) FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatCreated'", [], |r| r.get(0)).unwrap());
    n
}

/// A new chat while its first turn is answered is in no list, though it's
/// on disk; cut off by a crash, the next launch lists it under its first
/// message. A later turn's chat stays listed while it's answered.
#[gpui::test]
fn a_new_chat_is_listed_only_once_its_first_turn_ends(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-list");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST tell me", cx);
    delta(&tx, "SYNC TEST one.\n\nSYNC TEST tw", cx);
    let id = chat_id(&ws, cx);
    assert!(crate::persistence::list_chats().is_empty());
    assert!(ws.read_with(cx, |ws, cx| crate::shared::get(cx).unwrap().read(cx).chats.is_empty()), "nor in the app's list");
    assert_eq!(crate::persistence::close_cut_turns(), 1);
    let listed = crate::persistence::list_chats();
    assert_eq!(listed.iter().map(|c| (c.id, c.title.as_str())).collect::<Vec<_>>(), [(id, "SYNC TEST tell me")]);
    drop(tx);
    let tx = send(&ws, "SYNC TEST again", cx);
    delta(&tx, "SYNC TEST one.\n\nSYNC TEST tw", cx);
    assert_eq!(crate::persistence::list_chats().len(), 1, "a later turn's chat stays listed");
}

/// Wired at launch, before the app starts.
#[test]
fn launch_closes_cut_turns() {
    let main = include_str!("main.rs");
    let launch = &main[main.find("fn main()").unwrap()..];
    let at = launch.find("persistence::close_cut_turns()").expect("launch closes cut turns");
    assert!(at > launch.find("persistence::sync_chats_at_start(").unwrap(), "after chats are converted");
    assert!(at < launch.find("gpui_platform::application()").unwrap());
}

/// Every write to the library refused (a full disk): chat lines and meta.
fn refuse_writes(on: bool) {
    crate::persistence::with_conn(|c| {
        c.execute_batch(if on {
            "CREATE TRIGGER no_lines BEFORE UPDATE ON chat_lines BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER no_new_lines BEFORE INSERT ON chat_lines BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER no_meta BEFORE INSERT ON meta BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER no_meta_change BEFORE UPDATE ON meta BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER no_meta_gone BEFORE DELETE ON meta BEGIN SELECT RAISE(ABORT, 'full'); END;"
        } else {
            "DROP TRIGGER no_lines; DROP TRIGGER no_new_lines; DROP TRIGGER no_meta; DROP TRIGGER no_meta_change; DROP TRIGGER no_meta_gone;"
        })
        .unwrap()
    })
}

/// A new chat cut off by a crash, as the next launch finds it: on disk,
/// its first turn open and marked, and not this run's.
fn cut_new_chat_from_an_earlier_run() -> i64 {
    let lines = [Line::User("SYNC TEST tell me".into()), Line::Assistant("SYNC TEST half".into())];
    let (id, _) = crate::persistence::save_chat_lines(None, "SYNC TEST tell me", &lines, &[], Some(0), &["claude", "claude"]).unwrap();
    crate::persistence::mark_open_turn(id, Some("claude"), true);
    // The earlier run's memory is gone; its mark on disk stays.
    crate::persistence::forget_answering_for_tests();
    id
}

/// A close that fails at launch on a full disk (every write refused,
/// meta too): the new chat is listed all the same, with what was saved,
/// it's said once, and the next launch closes it.
#[gpui::test]
fn a_close_that_fails_leaves_the_chat_listed_and_tries_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-close-fails");
    let id = cut_new_chat_from_an_earlier_run();
    refuse_writes(true);
    assert_eq!(crate::persistence::close_cut_turns(), 0);
    assert_eq!(crate::persistence::list_chats().iter().map(|c| c.id).collect::<Vec<_>>(), [id], "listed, not hidden");
    assert_eq!(crate::persistence::take_cut_not_closed().as_deref(), Some(crate::persistence::CUT_NOT_CLOSED));
    assert_eq!(crate::persistence::take_cut_not_closed(), None, "said once");
    refuse_writes(false);
    assert_eq!(cut_lines(id), 0);
    assert_eq!(crate::persistence::close_cut_turns(), 1, "the next launch");
    assert_eq!(cut_lines(id), 1);
    let _ = cx;
}

/// The first window says a failed close once.
#[gpui::test]
fn the_first_window_says_a_close_failed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-close-said");
    let id = cut_new_chat_from_an_earlier_run();
    refuse_writes(true);
    assert_eq!(crate::persistence::close_cut_turns(), 0);
    refuse_writes(false);
    let (ws, cx) = open(cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text()).as_deref(), Some(crate::persistence::CUT_NOT_CLOSED));
    assert!(crate::persistence::list_chats().iter().any(|c| c.id == id));
}

/// ⌘Q mid-answer is an expected quit: the turn closes on the way out with
/// "Stopped by you." (`ai_stop`), so the next launch adds no cut-off line.
#[gpui::test]
fn a_quit_mid_answer_is_not_said_to_be_cut_off(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-streams-quit");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST tell me", cx);
    delta(&tx, "SYNC TEST one.\n\nSYNC TEST tw", cx);
    let id = chat_id(&ws, cx);
    cx.cx.app.borrow_mut().shutdown();
    drop(ws);
    assert_eq!(crate::persistence::close_cut_turns(), 0);
    assert_eq!(cut_lines(id), 0);
    assert!(matches!(on_disk(id).last(), Some(Line::System(t)) if t == crate::chat::STOPPED));
    assert_eq!(crate::persistence::list_chats().len(), 1, "listed");
    drop(tx);
}

