//! The phone asking the Mac's AI (`mac_ai.rs`), over real HTTP on
//! 127.0.0.1 to a real hub with a fake Mac behind it: what's saved when,
//! the events folded into the sheet's items, the ask card, and the Mac
//! asleep, busy, refusing, lost mid-turn and quit mid-turn.

use super::*;
use crate::blocks_tests::engine;
use learning_skills_net::relay::{AiRelay, MacBusy, PhoneLine, RelayEvent, StartError, TurnLog};
use learning_skills_net::{HubServer, Options, pair};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TEXT: &str = "SYNC TEST how does sound travel?";

/// A start the fake Mac got: the message, its note, the phone's line.
type Started = (String, Option<String>, Option<PhoneLine>);

/// The Mac, faked behind a real hub.
#[derive(Default)]
struct FakeMac {
    provider: Mutex<Option<String>>,
    refuse: Mutex<Option<StartError>>,
    started: Mutex<Vec<Started>>,
    turns: Mutex<HashMap<u64, (String, Arc<TurnLog>)>>,
    asks: Mutex<HashSet<u64>>,
    answered: Mutex<Vec<(u64, bool)>>,
    stopped: Mutex<Vec<u64>>,
    /// The phone's engine, to see whether it's held when the Mac is asked.
    probe: Mutex<Option<Arc<Engine>>>,
    /// At each start: whether the phone's engine was free.
    free_at_start: Mutex<Vec<bool>>,
}

impl AiRelay for FakeMac {
    fn provider(&self) -> Option<String> {
        self.provider.lock().unwrap().clone()
    }
    fn start(&self, device: &str, message: String, note: Option<String>, line: Option<PhoneLine>) -> Result<u64, StartError> {
        if let Some(e) = *self.refuse.lock().unwrap() {
            return Err(e);
        }
        if let Some(e) = self.probe.lock().unwrap().as_ref() {
            self.free_at_start.lock().unwrap().push(e.state.try_lock().is_ok());
        }
        self.started.lock().unwrap().push((message, note, line));
        let mut t = self.turns.lock().unwrap();
        let n = t.len() as u64 + 1;
        t.insert(n, (device.into(), TurnLog::new()));
        Ok(n)
    }
    fn stop(&self, device: &str, turn: u64) -> Result<bool, MacBusy> {
        let mine = self.turns.lock().unwrap().get(&turn).is_some_and(|(d, _)| d == device);
        if mine {
            self.stopped.lock().unwrap().push(turn);
        }
        Ok(mine)
    }
    fn answer(&self, _device: &str, ask: u64, yes: bool) -> Result<bool, MacBusy> {
        let open = self.asks.lock().unwrap().remove(&ask);
        if open {
            self.answered.lock().unwrap().push((ask, yes));
        }
        Ok(open)
    }
    fn log(&self, device: &str, turn: u64) -> Option<Arc<TurnLog>> {
        self.turns.lock().unwrap().get(&turn).filter(|(d, _)| d == device).map(|(_, l)| l.clone())
    }
    fn device_removed(&self, _device: &str) {}
}

struct Mac {
    server: Option<HubServer>,
    port: u16,
    token: String,
    fake: Arc<FakeMac>,
}

impl Mac {
    fn log(&self, turn: u64) -> Arc<TurnLog> {
        self.fake.turns.lock().unwrap()[&turn].1.clone()
    }
}

/// A Mac's hub with the relay on, and this phone paired to it.
fn mac(name: &str) -> Mac {
    let dir = std::env::temp_dir().join(format!("lsa-mac-ai-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = learning_skills_store::open_at(&path).unwrap();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    let fake = Arc::new(FakeMac::default());
    *fake.provider.lock().unwrap() = Some("claude".into());
    let mut o = Options::new(path, "Test Mac", "hub-1", &learning_skills_store::log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.ai = Some(fake.clone());
    o.poll_wait = Duration::from_millis(100);
    let server = HubServer::start(o).unwrap();
    let port = server.port;
    let token = pair(&format!("127.0.0.1:{port}"), &server.new_code(), "phone-1", "phone-1").unwrap().token;
    Mac { server: Some(server), port, token, fake }
}

fn ask(e: &Engine, m: &Mac, chat: Option<String>, text: &str) -> Result<MacStarted, EngineError> {
    e.ask_mac("127.0.0.1".into(), m.port, m.token.clone(), chat, text.into(), None)
}

fn poll(e: &Engine, m: &Mac, turn: u64) -> MacTurnView {
    e.mac_turn("127.0.0.1".into(), m.port, m.token.clone(), turn).unwrap()
}

/// Nothing of the chat here: no chat, no line, nothing queued.
fn nothing_saved(e: &Engine, what: &str) {
    assert!(e.chats(0).unwrap().is_empty(), "{what}: no chat");
    let (lines, queued): (i64, i64) = e
        .with(|s| {
            let lines = if ch::chats_synced(&s.conn) { s.conn.query_row("SELECT count(*) FROM chat_lines", [], |r| r.get(0))? } else { 0 };
            Ok((lines, s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind LIKE 'chat%'", [], |r| r.get(0))?))
        })
        .unwrap();
    assert_eq!((lines, queued), (0, 0), "{what}");
}

/// The Mac takes the question: your line is saved here under the uid and
/// clock time it got, queued for sync, and the chat waits. The events
/// come in as the sheet's items; the Mac's question is answered from
/// here; the turn ends. A second question goes into the same chat.
#[test]
fn a_question_to_the_mac_is_answered_in_the_sheet() {
    let e = engine("mac-ai-turn");
    let m = mac("turn");
    let started = ask(&e, &m, None, TEXT).unwrap();
    assert_eq!((started.chat.items.clone(), started.chat.waiting), (vec![ChatItem::You { text: TEXT.into() }], true));
    assert_eq!((started.turn.items.clone(), started.turn.done), (vec![], false));
    let sent = m.fake.started.lock().unwrap()[0].clone();
    let line = sent.2.clone().expect("with the phone's line");
    assert_eq!((sent.0.as_str(), line.chat.as_str()), (TEXT, started.chat.uid.as_str()));
    let (uid, hlc): (String, String) = e.with(|s| Ok(s.conn.query_row("SELECT uid, hlc FROM chat_lines", [], |r| Ok((r.get(0)?, r.get(1)?)))?)).unwrap();
    assert_eq!((uid.as_str(), hlc.as_str()), (line.line.as_str(), line.hlc.as_str()), "saved under what the Mac got");
    let queued: String = e.with(|s| Ok(s.conn.query_row("SELECT group_concat(payload) FROM pending_changes WHERE kind LIKE 'chat%'", [], |r| r.get(0))?)).unwrap();
    assert!(queued.contains(&line.line) && queued.contains("ChatCreated"), "queued for sync: {queued}");
    // The Mac's steps and words, and its question.
    let turn = started.turn.turn;
    let log = m.log(turn);
    log.push(RelayEvent::Tool { name: "read_note".into(), label: None });
    log.push(RelayEvent::Tool { name: "search".into(), label: Some("Searching for \u{201C}sound\u{201D}\u{2026}".into()) });
    log.push(RelayEvent::Text("Sound is a pressure wave".into()));
    m.fake.asks.lock().unwrap().insert(7);
    log.push(RelayEvent::Ask { id: 7, words: "Add a line to \u{201C}Waves\u{201D}?".into(), delete: false });
    let v = poll(&e, &m, turn);
    assert_eq!(
        v.items,
        [
            ChatItem::Steps {
                steps: vec![
                    ChatStep { label: "Read a note".into(), tool: "read_note".into() },
                    ChatStep { label: "Searching for \u{201C}sound\u{201D}\u{2026}".into(), tool: "search".into() },
                ]
            },
            ChatItem::Reply { text: "Sound is a pressure wave".into() },
        ]
    );
    assert_eq!(v.ask, Some(MacAsk { id: 7, words: "Add a line to \u{201C}Waves\u{201D}?".into(), delete: false }));
    assert!(!v.done && !v.reconnecting);
    // Answered here.
    assert!(e.answer_mac("127.0.0.1".into(), m.port, m.token.clone(), turn, 7, true).unwrap());
    assert_eq!(*m.fake.answered.lock().unwrap(), [(7, true)]);
    assert!(!e.answer_mac("127.0.0.1".into(), m.port, m.token.clone(), turn, 7, true).unwrap(), "once");
    log.push(RelayEvent::Asked { id: 7 });
    // A second question, answered on the Mac: the card goes here too.
    log.push(RelayEvent::Ask { id: 8, words: "Make a note \u{201C}Sound\u{201D}?".into(), delete: false });
    assert_eq!(poll(&e, &m, turn).ask.map(|a| a.id), Some(8));
    log.push(RelayEvent::Asked { id: 8 });
    assert_eq!(poll(&e, &m, turn).ask, None, "answered on the Mac");
    log.push(RelayEvent::Text(", carried by air.".into()));
    log.push(RelayEvent::Done);
    let v = poll(&e, &m, turn);
    assert_eq!(v.items.last(), Some(&ChatItem::Reply { text: "Sound is a pressure wave, carried by air.".into() }));
    assert_eq!((v.ask.clone(), v.done), (None, true));
    assert_eq!(poll(&e, &m, turn), v, "over: the same, without asking the Mac");
    // The next question: the same chat.
    ask(&e, &m, Some(started.chat.uid.clone()), "SYNC TEST and light?").unwrap();
    assert_eq!(m.fake.started.lock().unwrap()[1].2.as_ref().unwrap().chat, started.chat.uid);
}

/// Before anything is sent, a Mac asleep or away, one whose AI is off for
/// the phone, a busy one and one refusing the line (another chat's uid):
/// each said in plain words, and nothing saved or queued here.
#[test]
fn a_mac_that_cant_take_the_question_leaves_nothing_here() {
    let e = engine("mac-ai-refused");
    // Asleep: nothing listening.
    let free = crate::test_ports::refused_port();
    let r = e.ask_mac("127.0.0.1".into(), free, "t".into(), None, TEXT.into(), None);
    assert!(matches!(r, Err(EngineError::Offline)), "{r:?}");
    nothing_saved(&e, "asleep");
    let m = mac("refused");
    *m.fake.provider.lock().unwrap() = None;
    assert_eq!(ask(&e, &m, None, TEXT).unwrap_err().to_string(), NO_MAC_AI);
    nothing_saved(&e, "off");
    *m.fake.provider.lock().unwrap() = Some("claude".into());
    for (refusal, words) in [
        (StartError::Busy, "Your Mac is answering something else; try again in a moment."),
        (StartError::Taken, "This line doesn't match the one on your Mac; sync, then send it again."),
        (StartError::NoAi, "This Mac has no AI set up: choose one in Settings \u{203A} AI."),
    ] {
        *m.fake.refuse.lock().unwrap() = Some(refusal);
        assert_eq!(ask(&e, &m, None, TEXT).unwrap_err().to_string(), words, "{refusal:?}");
        nothing_saved(&e, &format!("{refusal:?}"));
    }
    // Empty or too long: not even asked.
    *m.fake.refuse.lock().unwrap() = None;
    assert!(ask(&e, &m, None, "  ").is_err());
    assert!(ask(&e, &m, None, &"x".repeat(LINE_MAX + 1)).is_err());
    assert!(m.fake.started.lock().unwrap().is_empty());
}

/// The Mac out of reach mid-turn: `reconnecting`, the answer so far kept,
/// and the next poll goes on from there. The Mac quit and came back
/// without the turn: over, saying so. A truncated answer says where the
/// rest is.
#[test]
fn a_turn_lost_mid_way_says_so_and_loses_nothing() {
    let e = engine("mac-ai-lost");
    let mut m = mac("lost");
    let turn = ask(&e, &m, None, TEXT).unwrap().turn.turn;
    m.log(turn).push(RelayEvent::Text("Sound is".into()));
    let before = poll(&e, &m, turn);
    assert_eq!(before.items, [ChatItem::Reply { text: "Sound is".into() }]);
    // Out of reach.
    m.server.take().unwrap().stop();
    let away = poll(&e, &m, turn);
    assert!(away.reconnecting && !away.done, "{away:?}");
    assert_eq!(away.items, before.items, "nothing lost");
    // Back, but the turn forgotten (the Mac quit and started again).
    let m2 = mac("lost-back");
    let back = e.mac_turn("127.0.0.1".into(), m2.port, m2.token.clone(), turn).unwrap();
    assert!(back.done && !back.reconnecting, "{back:?}");
    assert_eq!(back.items, [ChatItem::Reply { text: "Sound is".into() }, ChatItem::Error { text: MAC_STOPPED.into() }]);
    // Truncated, then stopped from here.
    let t2 = ask(&e, &m2, None, "SYNC TEST a long one").unwrap().turn.turn;
    m2.log(t2).push(RelayEvent::Truncated);
    assert_eq!(poll(&e, &m2, t2).items, [ChatItem::Notice { text: REST_BY_SYNC.into() }]);
    assert!(e.stop_mac_turn("127.0.0.1".into(), m2.port, m2.token.clone(), t2).unwrap());
    assert_eq!(*m2.fake.stopped.lock().unwrap(), [t2]);
    assert!(matches!(e.mac_turn("127.0.0.1".into(), m2.port, m2.token.clone(), 999), Err(EngineError::NotFound)), "not a turn from here");
}

/// What the Mac says comes over the network: its refusal's words and a
/// failed turn's are cut to `MAC_WORDS_MAX` characters before the phone
/// shows them, between letters.
#[test]
fn the_macs_words_are_cut_before_they_are_shown() {
    let long = "é".repeat(MAC_WORDS_MAX * 3);
    let e = refused(RelayError::Refused { status: 409, code: "busy".into(), message: long.clone() });
    assert_eq!(e.to_string().chars().count(), MAC_WORDS_MAX);
    let mut t = LiveTurn::default();
    t.fold(vec![(1, TurnEvent::Error(long))], false);
    assert_eq!(t.view(1).items, [ChatItem::Error { text: "é".repeat(MAC_WORDS_MAX) }]);
}

/// The Mac is asked with the phone's engine let go (no network under the
/// lock): its line is saved under the lock only before and after.
#[test]
fn the_mac_is_asked_with_the_engine_let_go() {
    let e = Arc::new(engine("mac-ai-unlocked"));
    let m = mac("unlocked");
    *m.fake.probe.lock().unwrap() = Some(e.clone());
    ask(&e, &m, None, TEXT).unwrap();
    assert_eq!(*m.fake.free_at_start.lock().unwrap(), [true]);
    *m.fake.probe.lock().unwrap() = None;
}
