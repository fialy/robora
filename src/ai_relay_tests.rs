//! The Mac's side of the iPhone relay (ios-chat.md §1.7), in a whole
//! window on a temporary library, with fake `claude` runs and a fake
//! keep-awake. The hub's HTTP side is tested in crates/net.

use super::*;
use crate::agent_panel::{ClaudeEvent, Line};
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_net::relay::{AiRelay, RelayEvent, StartError};

fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("relay-{name}"))
}

/// A window, and the relay on, as when the hub starts.
fn open(cx: &mut TestAppContext) -> (Entity<crate::app::Workspace>, MacRelay, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    cx.run_until_parked();
    let relay = cx.update(|_, cx| start(cx));
    cx.run_until_parked();
    (ws, relay, cx)
}

fn run(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    tx
}

fn phone_turn(cx: &mut VisualTestContext, device: &str, message: &str, note: Option<String>) -> Result<u64, StartError> {
    let r = job(cx, Job::Start { device: device.into(), message: message.into(), note, line: None });
    cx.run_until_parked();
    match r {
        Reply::Started(r) => r,
        other => panic!("{other:?}"),
    }
}

/// A question from the hub, as the app's task serves it (not inside a
/// window's update).
fn job(cx: &mut VisualTestContext, j: Job) -> Reply {
    gpui::TestAppContext::update(cx, |cx| handle(j, cx))
}

fn events(relay: &MacRelay, device: &str, turn: u64) -> Vec<RelayEvent> {
    relay.log(device, turn).expect("its log").after(0, std::time::Duration::ZERO).0.into_iter().map(|(_, e)| e).collect()
}

fn holds() -> (u32, u32) {
    FAKE_AWAKE.with(|f| f.get())
}

#[gpui::test]
fn a_phone_turn_is_the_panels_own_turn_in_a_new_chat(cx: &mut TestAppContext) {
    let _g = guard("turn");
    let (ws, relay, cx) = open(cx);
    // The panel's chat before.
    let tx = run(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "a panel question".into(), None, cx)).unwrap());
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("A panel answer.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert_eq!(relay.provider().as_deref(), Some("claude"));
    let tx = run(&ws, cx);
    let n = phone_turn(cx, "p1", "what is a b-tree", None).unwrap();
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().unwrap().contains("what is a b-tree")), "the same prompt path");
    assert!(
        ws.read_with(cx, |ws, cx| matches!(ws.chat.read(cx).agent_log.first(), Some(Line::User(u)) if u == "what is a b-tree")),
        "a new chat: the panel's question isn't in it"
    );
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).phone_turn), "the panel says it's the iPhone's");
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("phone-turn").is_some(), "\u{201C}Answering your iPhone\u{2026}\u{201D} above the composer");
    assert!(cx.debug_bounds("agent-working").is_some() && cx.debug_bounds("mark-moving").is_some(), "the rings, as in a turn from here");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("A tree.".into()))).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-working").is_some() && cx.debug_bounds("mark-moving").is_some(), "while its text comes too");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse("write_note".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-working").is_none(), "and gone at its end");
    let ev = events(&relay, "p1", n);
    assert!(ev.contains(&RelayEvent::Text("A tree.".into())), "{ev:?}");
    assert!(ev.iter().any(|e| matches!(e, RelayEvent::Tool { name, .. } if name.contains("write_note"))), "{ev:?}");
    assert_eq!(ev.last(), Some(&RelayEvent::Done));
    assert!(relay.log("p2", n).is_none(), "another phone's turn: not shown");
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).phone_turn));
    cx.run_until_parked();
    assert!(cx.debug_bounds("phone-turn").is_none(), "gone at its end");
}

#[gpui::test]
fn a_locked_note_never_reaches_the_prompt_from_the_phone(cx: &mut TestAppContext) {
    let _g = guard("locked");
    let (ws, _relay, cx) = open(cx);
    let (id, slug, body) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.expect("a note is shown");
        (id, ws.lib(cx).slug(id).unwrap().to_string(), ws.lib(cx).get(id).unwrap().blocks[0].text.text.clone())
    });
    assert!(!body.is_empty());
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let tx = run(&ws, cx);
    phone_turn(cx, "p1", "what does this say", Some(slug)).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let p = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().unwrap().clone());
    assert!(!p.contains(&body), "the locked note's text isn't sent");
}

#[gpui::test]
fn one_turn_at_a_time_either_way(cx: &mut TestAppContext) {
    let _g = guard("busy");
    let (ws, _relay, cx) = open(cx);
    let tx = run(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "the panel's".into(), None, cx)).unwrap());
    assert_eq!(phone_turn(cx, "p1", "hi", None), Err(StartError::Busy), "the panel is answering: 409");
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let _tx = run(&ws, cx);
    phone_turn(cx, "p1", "hi", None).unwrap();
    assert!(ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "panel".into(), None, cx))).is_err(), "and the panel waits");
    assert_eq!(phone_turn(cx, "p2", "me too", None), Err(StartError::Busy), "a second phone too");
}

#[gpui::test]
fn the_phone_answers_its_question_once_and_the_mac_card_goes(cx: &mut TestAppContext) {
    let _g = guard("ask");
    let (ws, relay, cx) = open(cx);
    let _tx = run(&ws, cx);
    let n = phone_turn(cx, "p1", "delete it", None).unwrap();
    let (reply, answer) = std::sync::mpsc::channel();
    let id = crate::ai_ask::park("delete_note", serde_json::json!({ "id": "x" }), "Delete \u{201C}Old\u{201D}?".into(), reply).unwrap();
    cx.executor().advance_clock(ASK_EVERY);
    cx.run_until_parked();
    assert!(events(&relay, "p1", n).contains(&RelayEvent::Ask { id, words: "Delete \u{201C}Old\u{201D}?".into(), delete: true }));
    assert_eq!(job(cx, Job::Answer { device: "p2".into(), ask: id, yes: false }), Reply::Done(false), "not its question");
    assert_eq!(job(cx, Job::Answer { device: "p1".into(), ask: id, yes: false }), Reply::Done(true));
    cx.run_until_parked();
    assert!(!crate::ai_ask::asking(), "settled: the Mac's card goes");
    cx.executor().advance_clock(ASK_EVERY);
    cx.run_until_parked();
    assert_eq!(answer.recv().unwrap().unwrap()[0]["text"], crate::ai_ask::KEPT);
    assert!(events(&relay, "p1", n).contains(&RelayEvent::Asked { id }));
    assert_eq!(job(cx, Job::Answer { device: "p1".into(), ask: id, yes: true }), Reply::Done(false), "second answer: 410");
}

/// A yes from the phone is a click on the Mac's card: applied in the
/// window, with its checks run again (here the note isn't there).
#[gpui::test]
fn the_phones_yes_is_applied_in_the_window(cx: &mut TestAppContext) {
    let _g = guard("yes");
    let (ws, _relay, cx) = open(cx);
    let _tx = run(&ws, cx);
    phone_turn(cx, "p1", "delete it", None).unwrap();
    let (reply, answer) = std::sync::mpsc::channel();
    let id = crate::ai_ask::park("delete_note", serde_json::json!({ "id": "no-such-note" }), "Delete?".into(), reply).unwrap();
    cx.executor().advance_clock(ASK_EVERY);
    cx.run_until_parked();
    assert_eq!(job(cx, Job::Answer { device: "p1".into(), ask: id, yes: true }), Reply::Done(true));
    let got = answer.recv().unwrap();
    assert!(got.is_err(), "it went through apply_answered, which looked for the note: {got:?}");
}

#[gpui::test]
fn keep_awake_only_for_a_phone_turn_and_released_at_its_end(cx: &mut TestAppContext) {
    let _g = guard("awake");
    let (ws, relay, cx) = open(cx);
    // A panel turn: never.
    let tx = run(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "panel".into(), None, cx)).unwrap());
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert_eq!(holds(), (0, 0));
    // Done.
    let tx = run(&ws, cx);
    phone_turn(cx, "p1", "one", None).unwrap();
    assert_eq!(holds(), (1, 0), "taken");
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert_eq!(holds(), (1, 1), "released at done");
    // The phone's stop.
    let _tx = run(&ws, cx);
    let n = phone_turn(cx, "p1", "two", None).unwrap();
    assert_eq!(job(cx, Job::Stop { device: "p2".into(), turn: n }), Reply::Done(false), "not its turn");
    assert_eq!(job(cx, Job::Stop { device: "p1".into(), turn: n }), Reply::Done(true));
    cx.run_until_parked();
    assert_eq!(holds(), (2, 2), "released at stop");
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "stopped");
    assert_eq!(events(&relay, "p1", n).last(), Some(&RelayEvent::Done));
    // ⌘. on the Mac.
    let _tx = run(&ws, cx);
    phone_turn(cx, "p1", "three", None).unwrap();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.stop(cx)));
    cx.run_until_parked();
    assert_eq!(holds(), (3, 3), "released at the Mac's stop");
    // Five minutes.
    let _tx = run(&ws, cx);
    phone_turn(cx, "p1", "four", None).unwrap();
    cx.executor().advance_clock(KEEP_AWAKE_MAX + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(holds(), (4, 4), "released at 5 minutes");
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "the turn itself goes on");
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.stop(cx)));
    cx.run_until_parked();
    assert_eq!(holds(), (4, 4), "once");
}

#[gpui::test]
fn switching_off_or_unpairing_ends_the_phone_turn_and_lets_the_mac_sleep(cx: &mut TestAppContext) {
    let _g = guard("off");
    let (ws, relay, cx) = open(cx);
    let _tx = run(&ws, cx);
    phone_turn(cx, "p1", "one", None).unwrap();
    crate::persistence::write_meta(RELAY_KEY, "0");
    cx.update(|_, cx| refresh(cx));
    cx.run_until_parked();
    assert_eq!(relay.provider(), None, "off: hello says null, the endpoints 403");
    assert_eq!(holds(), (1, 1), "released at switch-off");
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "and its turn stopped");
    assert_eq!(phone_turn(cx, "p1", "two", None), Err(StartError::Off));
    crate::persistence::write_meta(RELAY_KEY, "1");
    cx.update(|_, cx| refresh(cx));
    let _tx = run(&ws, cx);
    phone_turn(cx, "p1", "three", None).unwrap();
    job(cx, Job::Removed { device: "p2".into() });
    assert_eq!(holds(), (2, 1), "another phone unpaired: nothing");
    job(cx, Job::Removed { device: "p1".into() });
    cx.run_until_parked();
    assert_eq!(holds(), (2, 2), "released at unpairing");
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.is_empty()), "stopped, back to the (new) chat shown before");
}

/// The hub gave up waiting (its deadline passed): the Mac doesn't start a
/// turn nobody is waiting for.
#[gpui::test]
fn a_late_question_from_the_hub_is_dropped(cx: &mut TestAppContext) {
    let _g = guard("late");
    let (ws, relay, cx) = open(cx);
    let _tx = run(&ws, cx);
    assert!(relay.start("p1", "too late".into(), None, None).is_err(), "nobody answered in time");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "not started afterwards");
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.is_empty()));
}

#[gpui::test]
fn the_switch_is_on_by_default_once_a_phone_is_paired(cx: &mut TestAppContext) {
    let _g = guard("switch");
    let (_ws, relay, _cx) = open(cx);
    assert_eq!(relay.provider().as_deref(), Some("claude"), "unset: on");
    let s = crate::settings::Settings::load_in(&crate::persistence::open().unwrap());
    assert!(s.relay, "the setting's default");
    assert!(!relay_shown_on(&s, false), "no phone paired: shown off");
    assert!(relay_shown_on(&s, true), "paired: on");
    let off = s.with(&crate::settings::Change::Relay(false));
    assert!(!relay_shown_on(&off, true));
}

/// Until 8a (ios-chat.md §1.7): the panel shows the phone's chat while
/// it runs, keeps what you were typing, and goes back to your chat after.
#[gpui::test]
fn after_the_phones_turn_the_panel_goes_back_to_your_chat_and_keeps_your_words(cx: &mut TestAppContext) {
    let _g = guard("back");
    let (ws, _relay, cx) = open(cx);
    let tx = run(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "my own question".into(), None, cx)).unwrap());
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        ws.set_agent_text("half a thought", cx);
    });
    let tx = run(&ws, cx);
    phone_turn(cx, "p1", "the phone's question", None).unwrap();
    let mine = |ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| matches!(ws.chat.read(cx).agent_log.first(), Some(Line::User(u)) if u == "my own question"))
    };
    assert!(!mine(&ws, cx), "the phone's chat is shown");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "half a thought", "your words stay");
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(mine(&ws, cx), "back to your chat");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "half a thought");
    assert!(
        ws.read_with(cx, |ws, cx| ws.sh(cx).chats.iter().any(|c| c.title.contains("the phone"))),
        "the phone's chat is saved, in the history"
    );
}

/// Clicked into the phone's chat while it ran: it stays.
#[gpui::test]
fn a_click_into_the_phones_chat_keeps_it_shown(cx: &mut TestAppContext) {
    let _g = guard("stay");
    let (ws, _relay, cx) = open(cx);
    let tx = run(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "my own question".into(), None, cx)).unwrap());
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    let tx = run(&ws, cx);
    phone_turn(cx, "p1", "the phone's question", None).unwrap();
    let b = cx.debug_bounds("agent-scroll").expect("the transcript");
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(
        ws.read_with(cx, |ws, cx| matches!(ws.chat.read(cx).agent_log.first(), Some(Line::User(u)) if u == "the phone's question")),
        "still the phone's chat"
    );
    // The next phone turn, not clicked into: back to the one shown before.
    let tx = run(&ws, cx);
    phone_turn(cx, "p1", "a second one", None).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(
        ws.read_with(cx, |ws, cx| matches!(ws.chat.read(cx).agent_log.first(), Some(Line::User(u)) if u == "the phone's question")),
        "a click counts for its own turn only"
    );
}

/// The AI on this Mac (`local_ai`): the phone's answer knows only Claude
/// and Ollama, so it's told there's no AI, never "ollama".
#[gpui::test]
fn with_the_ai_on_this_mac_chosen_the_phone_is_told_there_s_no_ai(cx: &mut TestAppContext) {
    let _g = guard("local");
    let (ws, relay, cx) = open(cx);
    for (p, said) in [(crate::app::Provider::Local, None), (crate::app::Provider::Ollama, Some("ollama")), (crate::app::Provider::Local, None), (crate::app::Provider::Nobody, None)] {
        ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = p));
        cx.update(|_, cx| refresh(cx));
        cx.run_until_parked();
        assert_eq!(relay.provider().as_deref(), said, "{p:?}");
    }
    assert_eq!(phone_turn(cx, "p1", "one", None), Err(StartError::Off), "and a phone turn doesn't start");
}
