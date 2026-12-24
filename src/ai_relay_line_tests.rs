//! 2b: a phone's turn in its own chat (`PhoneLine`), in a whole window on
//! a temporary library, with fake `claude` runs: the Mac answers in that
//! chat, under the phone's line uid and clock time, so the line's later
//! sync is a no-op; a repeated post runs nothing new; what's refused
//! starts nothing and writes nothing.

use super::*;
use crate::agent_panel::{ClaudeEvent, Line};
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_net::relay::{PhoneLine, StartError};
use learning_skills_store::chat::{self as cs, ChatApplied, PulledLine};

const CHAT: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
const LINE: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a60";
const TEXT: &str = "SYNC TEST how do waves carry energy?";

/// A temporary library with its chats converted for sync (8a).
fn guard(name: &str) -> impl Sized {
    let g = crate::persistence::held_test_dir(&format!("relay-line-{name}"));
    crate::persistence::with_conn(|c| {
        cs::migrate_chat_sync(c).unwrap();
    });
    g
}

fn open(cx: &mut TestAppContext) -> (Entity<crate::app::Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(crate::app::Workspace::new_in);
    cx.run_until_parked();
    cx.update(|_, cx| {
        let _ = start(cx);
    });
    cx.run_until_parked();
    (ws, cx)
}

fn run(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    tx
}

/// The phone's clock, an hour ahead of this Mac's.
fn ahead() -> String {
    learning_skills_store::hlc::Hlc { wall_ms: learning_skills_store::now_ms() + 3_600_000, counter: 0, device: "phone".into() }.to_string()
}

fn phone_line(cx: &mut VisualTestContext, chat: &str, line: &str, text: &str, hlc: &str) -> Result<u64, StartError> {
    let pl = PhoneLine { chat: chat.into(), line: line.into(), hlc: hlc.into() };
    let r = gpui::TestAppContext::update(cx, |cx| handle(Job::Start { device: "p1".into(), message: text.into(), note: None, line: Some(pl) }, cx));
    cx.run_until_parked();
    match r {
        Reply::Started(r) => r,
        other => panic!("{other:?}"),
    }
}

/// The chat's stored lines: (uid, kind, text, hlc), in order.
fn stored(chat: &str) -> Vec<(String, String, String, String)> {
    let conn = crate::persistence::open().unwrap();
    let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = ?", [chat], |r| r.get(0)).unwrap();
    let order: Vec<String> = cs::load_chat_lines_in(&conn, id).unwrap().into_iter().filter_map(|(u, _)| u).collect();
    order
        .into_iter()
        .map(|u| conn.query_row("SELECT uid, kind, text, hlc FROM chat_lines WHERE uid = ?", [&u], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap())
        .collect()
}

fn counts() -> (i64, i64) {
    let conn = crate::persistence::open().unwrap();
    conn.query_row("SELECT (SELECT count(*) FROM chats), (SELECT count(*) FROM chat_lines)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

/// A line from the phone, as sync brings it.
fn pull(chat: &str, uid: &str, kind: &str, text: &str, hlc: &str) {
    let conn = crate::persistence::open().unwrap();
    cs::apply_chat_created(&conn, chat, 1).unwrap();
    let l = PulledLine { uid, chat_uid: chat, kind, text, hlc, part: 1, parts: 1 };
    assert_eq!(cs::apply_chat_line(&conn, &l).unwrap(), ChatApplied::Applied);
}

fn prompts(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len())
}

/// A chat the Mac doesn't have yet: the turn runs in it, made under the
/// phone's uid; the phone's line is stored with its own uid and clock
/// time, and the reply after it. A repeated post is the same turn and runs
/// nothing new. The phone's own ops, later by sync, change nothing.
#[gpui::test]
fn a_phone_line_is_answered_in_its_chat_and_its_sync_changes_nothing(cx: &mut TestAppContext) {
    let _g = guard("new");
    let (ws, cx) = open(cx);
    let hlc = ahead();
    let tx = run(&ws, cx);
    let n = phone_line(cx, CHAT, LINE, TEXT, &hlc).unwrap();
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().unwrap().contains(TEXT)));
    let shown = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter(|l| matches!(l, Line::User(u) if u == TEXT)).count());
    assert_eq!(shown, 1, "the line once in the chat");
    let asked = prompts(&ws, cx);
    assert_eq!(phone_line(cx, CHAT, LINE, TEXT, &hlc), Ok(n), "the same post again: the same turn");
    assert_eq!(prompts(&ws, cx), asked, "and nothing run again");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Energy moves; the medium mostly stays put.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let lines = stored(CHAT);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!((lines[0].0.as_str(), lines[0].1.as_str(), lines[0].2.as_str(), lines[0].3.as_str()), (LINE, "user", TEXT, hlc.as_str()));
    assert_eq!((lines[1].1.as_str(), lines[1].2.as_str()), ("assistant", "Energy moves; the medium mostly stays put."));
    assert!(lines[1].3 > lines[0].3, "the reply after the question, by the clock: {lines:?}");
    // The phone's line travels from here too, under its uid, before the
    // reply.
    let queued: Vec<String> = {
        let conn = crate::persistence::open().unwrap();
        conn.prepare("SELECT payload FROM pending_changes WHERE kind LIKE 'chat%' ORDER BY hlc").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    let question = queued.iter().position(|p| p.contains("ChatLineAdded") && p.contains(LINE)).expect("the question, by its uid");
    let reply = queued.iter().position(|p| p.contains("Energy moves")).expect("the reply");
    assert!(question < reply, "{queued:?}");
    // After its turn: answered.
    assert_eq!(phone_line(cx, CHAT, LINE, TEXT, &hlc), Ok(n), "its log kept: still the same turn");
    let before = counts();
    pull(CHAT, LINE, "user", TEXT, &hlc);
    assert_eq!(counts(), before, "one chat, one line");
    assert_eq!(before, (1, 2));
}

/// A chat the Mac has, whose phone line synced first: the turn runs on
/// it, with the line not added twice, at the end of the chat.
#[gpui::test]
fn a_line_that_synced_first_is_not_added_twice(cx: &mut TestAppContext) {
    let _g = guard("synced");
    let (ws, cx) = open(cx);
    let early = learning_skills_store::hlc::Hlc { wall_ms: 1_000, counter: 0, device: "phone".into() }.to_string();
    pull(CHAT, "0190a1b2-0000-7000-8000-000000000001", "user", "SYNC TEST first", &early);
    let hlc = ahead();
    pull(CHAT, LINE, "user", TEXT, &hlc);
    let tx = run(&ws, cx);
    phone_line(cx, CHAT, LINE, TEXT, &hlc).unwrap();
    let users: Vec<String> = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter_map(|l| if let Line::User(u) = l { Some(u.clone()) } else { None }).collect());
    assert_eq!(users, ["SYNC TEST first", TEXT]);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("An answer.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let kinds: Vec<(String, String)> = stored(CHAT).into_iter().map(|(u, k, ..)| (u, k)).collect();
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    assert_eq!(kinds[1], (LINE.to_string(), "user".to_string()));
    assert_eq!(kinds[2].1, "assistant");
}

/// Refused, with no turn started and nothing written: a chat deleted on
/// the Mac (it stays deleted), a line uid another chat has, a clock more
/// than a day ahead.
#[gpui::test]
fn what_the_mac_refuses_starts_nothing(cx: &mut TestAppContext) {
    let _g = guard("refused");
    let (ws, cx) = open(cx);
    pull(CHAT, LINE, "user", TEXT, &ahead());
    let other = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4aff";
    let far = learning_skills_store::hlc::Hlc { wall_ms: learning_skills_store::now_ms() + 25 * 3_600_000, counter: 0, device: "phone".into() }.to_string();
    let _tx = run(&ws, cx);
    let new_line = "0190a1b2-0000-7000-8000-0000000000ee";
    for (what, chat, line, hlc, want) in [
        ("another chat's line", other, LINE, ahead(), StartError::Taken),
        ("a clock a day ahead", other, new_line, far, StartError::FarAhead),
    ] {
        let before = counts();
        assert_eq!(phone_line(cx, chat, line, TEXT, &hlc), Err(want), "{what}");
        assert_eq!(counts(), before, "{what}: nothing written");
        assert_eq!(prompts(&ws, cx), 0, "{what}: nothing run");
        assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).phone_turn), "{what}");
    }
    let conn = crate::persistence::open().unwrap();
    let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = ?", [CHAT], |r| r.get(0)).unwrap();
    drop(conn);
    crate::persistence::delete_chat(id).unwrap();
    assert_eq!(phone_line(cx, CHAT, new_line, TEXT, &ahead()), Err(StartError::Gone));
    assert_eq!(prompts(&ws, cx), 0);
    assert!(crate::persistence::list_chats().is_empty(), "still deleted");
}

/// No AI chosen on the Mac (though the relay's word for the hub is still
/// "claude", not refreshed yet): the turn is refused before the phone's
/// line is taken, so nothing is written, and the Mac's chat is as it was.
#[gpui::test]
fn with_no_ai_chosen_a_phone_line_is_refused_and_nothing_is_taken(cx: &mut TestAppContext) {
    let _g = guard("no-ai");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Nobody));
    let before = counts();
    assert_eq!(phone_line(cx, CHAT, LINE, TEXT, &ahead()), Err(StartError::NoAi));
    assert_eq!(counts(), before, "nothing taken");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), None, "the panel's chat as it was");
}

/// A turn that can't start once the phone's chat is shown (here: no AI
/// chosen, past the relay's own check) puts the panel back: the chat it
/// showed, with its lines, and a save afterwards loses no stored line.
#[gpui::test]
fn a_phone_turn_that_cant_start_puts_the_panel_back(cx: &mut TestAppContext) {
    let _g = guard("put-back");
    let (ws, cx) = open(cx);
    // The panel's own chat, saved.
    let tx = run(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "SYNC TEST a panel question".into(), None, cx)).unwrap());
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("A panel answer.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let shown = |ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| (ws.chat.read(cx).current_chat, format!("{:?}", ws.chat.read(cx).agent_log)));
    let (mine, log) = shown(&ws, cx);
    assert!(mine.is_some());
    // The phone's line, taken; then the turn refused.
    pull(CHAT, LINE, "user", TEXT, &ahead());
    let theirs: i64 = crate::persistence::open().unwrap().query_row("SELECT id FROM chats WHERE uid = ?", [CHAT], |r| r.get(0)).unwrap();
    let got = ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.provider = crate::app::Provider::Nobody;
            c.start_phone_line(theirs, LINE, TEXT.into(), None, cx).is_err()
        })
    });
    assert!(got, "refused");
    assert_eq!(shown(&ws, cx), (mine, log), "the panel's chat, as it was");
    let before = counts();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    assert_eq!(counts(), before, "a save afterwards keeps every stored line");
    assert_eq!(stored(CHAT).len(), 1, "the phone's line still there");
}

/// OpenRouter chosen on the Mac (his own build): set up, but not for the
/// iPhone, and said so in those words; nothing is taken.
#[cfg(feature = "openrouter")]
#[gpui::test]
fn with_openrouter_chosen_the_phone_is_told_it_cant_answer_for_it_yet(cx: &mut TestAppContext) {
    let _g = guard("openrouter");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::OpenRouter));
    let before = counts();
    assert_eq!(phone_line(cx, CHAT, LINE, TEXT, &ahead()), Err(StartError::NotForPhone { local: false }));
    assert_eq!(counts(), before, "nothing taken");
}

/// The AI on this Mac chosen (Local): set up, but only for the Mac, and
/// said so; nothing is taken.
#[gpui::test]
fn with_the_ai_on_this_mac_chosen_the_phone_is_told_it_runs_only_there(cx: &mut TestAppContext) {
    let _g = guard("local-ai");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Local));
    let before = counts();
    assert_eq!(phone_line(cx, CHAT, LINE, TEXT, &ahead()), Err(StartError::NotForPhone { local: true }));
    assert_eq!(counts(), before, "nothing taken");
}
