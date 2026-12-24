//! A sync round that cut the saved chats (`Event::ChatsCut`: a lock
//! pulled, or a note pulled under a locked one): the open chat is cut as a
//! lock here cuts it, after the running turn is stopped, in every window
//! (chat-cut-fixes.md, part 1, R10–R12). A temporary library, made-up
//! notes only; the store's cut is written as the apply writes it.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use crate::phone::Round;
use gpui::{Entity, TestAppContext, VisualTestContext};

const SECRET: &str = "PULLED-SECRET";

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        ws.chat.update(cx, |c, cx| _ = c.new_chat(cx));
    });
    cx.run_until_parked();
    (ws, cx)
}

/// A Claude Code turn asking `text`; its answer comes through the sender
/// (held open: the turn runs until it's sent `Done`).
fn start(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

fn finish(tx: &async_channel::Sender<RunEvent>, answer: &str, cx: &mut VisualTestContext) {
    let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(answer.into())));
    let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: answer.into(), is_error: false, session: None, resume_failed: false }));
    let _ = tx.send_blocking(RunEvent::Done);
    cx.run_until_parked();
}

fn last_prompt(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap_or_default())
}

/// What the apply does in its transaction, then the round it reports.
fn pulled_cut(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    pulled_cut_by(ws, false, cx);
}

fn pulled_cut_by(ws: &Entity<Workspace>, by_move: bool, cx: &mut VisualTestContext) {
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    let round = Round { changed: false, study: false, conflicts: vec![], from: vec![], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: Some(by_move), opened: vec![], disk_full: false };
    ws.update(cx, |ws, cx| _ = ws.after_phone_sync(round, cx));
    cx.run_until_parked();
}

fn is_cut(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).is_cut())
}

/// A pulled cut, after a finished turn: the open chat is cut; the next
/// prompt has nothing from before.
#[gpui::test]
fn a_pulled_cut_cuts_the_open_chat(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut");
    let (ws, cx) = open(cx);
    let tx = start(&ws, "FIRST-QUESTION", cx);
    finish(&tx, SECRET, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    pulled_cut(&ws, cx);
    assert!(is_cut(&ws, cx));
    let tx = start(&ws, "SECOND-QUESTION", cx);
    let next = last_prompt(&ws, cx);
    finish(&tx, "ok", cx);
    assert!(!next.contains(SECRET) && !next.contains("FIRST-QUESTION") && next.contains("SECOND-QUESTION"), "{next}");
}

/// R10: the cut arrives while a turn runs (the store's cut written before
/// that turn's lines were saved). The turn is stopped, then the chat is
/// cut at its last line: the next prompt has neither its question nor
/// what it had answered; a late answer adds nothing.
#[gpui::test]
fn a_pulled_cut_during_a_turn_stops_it_and_cuts_after_it(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut-running");
    let (ws, cx) = open(cx);
    let tx = start(&ws, "RUNNING-QUESTION", cx);
    let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(format!("partly {SECRET}"))));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    pulled_cut(&ws, cx);
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "the turn stopped");
    finish(&tx, "late words", cx);
    let since: Vec<Line> = ws.read_with(cx, |ws, cx| ws.chat.read(cx).since_the_cut().to_vec());
    assert!(since.is_empty(), "everything of the stopped turn is before the cut: {since:?}");
    // Saved and opened again (as after a quit): still cut after that turn.
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    let saved_cut = crate::persistence::chat_cut(id);
    let lines = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len());
    assert!(saved_cut >= lines, "the store's cut is at the chat's last line: {saved_cut} of {lines}");
    let tx = start(&ws, "NEXT-QUESTION", cx);
    let next = last_prompt(&ws, cx);
    finish(&tx, "ok", cx);
    assert!(!next.contains(SECRET) && !next.contains("RUNNING-QUESTION") && !next.contains("late words"), "{next}");
}

/// R11: two windows, Live on in both: a pulled cut drops Live in each, and
/// both show the one chat cut.
#[gpui::test]
fn a_pulled_cut_reaches_every_window(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut-windows");
    let (ws, cx) = open(cx);
    let tx = start(&ws, "about it", cx);
    finish(&tx, SECRET, cx);
    let (other, cx) = cx.add_window_view(|window, cx| Workspace::new_window_in(None, window, cx));
    cx.run_until_parked();
    for w in [&ws, &other] {
        w.update(cx, |ws, cx| {
            ws.live_on = true;
            cx.notify();
        });
    }
    pulled_cut(&ws, cx);
    assert!(!ws.read_with(cx, |ws, _| ws.live_on) && !other.read_with(cx, |ws, _| ws.live_on), "Live off in both");
    assert!(other.read_with(cx, |ws, cx| ws.chat.read(cx).is_cut()), "the other window's chat is cut");
}

/// R12: the app quit after the apply cut the saved chats and before it
/// cut the open one: reopened, the chat reads its cut from the library.
#[gpui::test]
fn a_cut_the_app_never_saw_holds_after_a_relaunch(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut-relaunch");
    let (ws, cx) = open(cx);
    let tx = start(&ws, "FIRST-QUESTION", cx);
    finish(&tx, SECRET, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    // The apply's cut, and no round reported (the app quit).
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    ws.update(cx, |ws, cx| _ = ws.chat.update(cx, |c, cx| c.new_chat(cx)));
    ws.update(cx, |ws, cx| _ = ws.chat.update(cx, |c, cx| c.open_chat(id, None, cx)));
    assert!(is_cut(&ws, cx), "cut from the library");
    let tx = start(&ws, "SECOND-QUESTION", cx);
    let next = last_prompt(&ws, cx);
    finish(&tx, "ok", cx);
    assert!(!next.contains(SECRET) && !next.contains("FIRST-QUESTION"), "{next}");
}

/// A round whose apply cut the chats and whose later step failed (the
/// push, the next page, the network): no `Round`, but the store is cut.
/// The running turn stops and Live is off at once, and the next prompt is
/// clean.
#[gpui::test]
fn a_round_that_cut_and_then_failed_still_cuts(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut-failed-round");
    let (ws, cx) = open(cx);
    let tx = start(&ws, "FIRST-QUESTION", cx);
    finish(&tx, SECRET, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    let tx = start(&ws, "RUNNING-QUESTION", cx);
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        cx.notify();
    });
    let before = crate::persistence::read_meta(crate::phone::CHAT_CUT_KEY);
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    ws.update(cx, |ws, cx| ws.after_round(Err("the hub went away".into()), before, cx));
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "the turn stopped");
    assert!(!ws.read_with(cx, |ws, _| ws.live_on), "Live off");
    assert!(is_cut(&ws, cx));
    finish(&tx, "late", cx);
    let tx = start(&ws, "NEXT-QUESTION", cx);
    let next = last_prompt(&ws, cx);
    finish(&tx, "ok", cx);
    assert!(!next.contains(SECRET) && !next.contains("FIRST-QUESTION") && !next.contains("RUNNING-QUESTION"), "{next}");
}

/// A failed round that cut nothing cuts nothing.
#[gpui::test]
fn a_failed_round_that_cut_nothing_cuts_nothing(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut-failed-none");
    let (ws, cx) = open(cx);
    let tx = start(&ws, "about it", cx);
    finish(&tx, SECRET, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    let before = crate::persistence::read_meta(crate::phone::CHAT_CUT_KEY);
    ws.update(cx, |ws, cx| ws.after_round(Err("offline".into()), before, cx));
    cx.run_until_parked();
    assert!(!is_cut(&ws, cx));
}

/// The store's cut is written under the key the failed-round check reads
/// (the store's own name for it is private).
#[test]
fn a_store_cut_changes_the_key_the_round_reads() {
    let _g = crate::persistence::held_test_dir("pulled-cut-key");
    let before = crate::persistence::read_meta(crate::phone::CHAT_CUT_KEY);
    crate::persistence::save_chat(None, "SYNC TEST chat", &[Line::User("hi".into())]).unwrap();
    crate::persistence::with_conn(|c| learning_skills_store::chat::cut_chats_in(c).unwrap());
    assert_ne!(crate::persistence::read_meta(crate::phone::CHAT_CUT_KEY), before);
}

/// How a pulled cut was made is kept for the line's words: a move's as
/// "move", a lock's (or a round with both) as "lock".
#[gpui::test]
fn a_pulled_cut_keeps_its_kind(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("pulled-cut-kind");
    let (ws, cx) = open(cx);
    pulled_cut_by(&ws, true, cx);
    assert_eq!(crate::persistence::read_meta(crate::phone::CUT_BY_KEY).as_deref(), Some("move"));
    pulled_cut_by(&ws, false, cx);
    assert_eq!(crate::persistence::read_meta(crate::phone::CUT_BY_KEY).as_deref(), Some("lock"));
}

/// A round's batches each say how they cut: a lock in any of them, before
/// or after a move, words the cut as a lock; only moves, as a move.
#[test]
fn a_lock_and_a_move_in_one_round_read_as_a_lock() {
    use crate::phone::cut_kind;
    let fold = |kinds: &[bool]| kinds.iter().fold(None, |so_far, &by_move| cut_kind(so_far, by_move));
    assert_eq!(fold(&[]), None);
    assert_eq!(fold(&[true]), Some(true));
    assert_eq!(fold(&[true, true]), Some(true));
    assert_eq!(fold(&[true, false]), Some(false), "a lock after a move");
    assert_eq!(fold(&[false, true]), Some(false), "a move after a lock");
    assert_eq!(fold(&[false]), Some(false));
}
