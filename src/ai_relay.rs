//! The Mac's side of the iPhone relay (ios-chat.md §1.7, step 2a): the
//! hub's `AiRelay`. A phone's turn is the panel's own turn
//! (`Chat::start`), in a new chat, so the tools, `ai_access`, the locks
//! and `ai_ask` apply unchanged.
//!
//! The hub's thread never touches the app: it asks the main thread
//! through a `Mailbox` with a deadline (`MAIN_DEADLINE`), and reads a
//! turn's events from its `TurnLog`, which a listener here fills. A
//! phone's turn keeps the Mac awake (`KeepAwake`) until it ends, is
//! stopped, the switch goes off, the phone is unpaired, or 5 minutes.

use gpui::{App, Global, Task};
use learning_skills_net::relay::{AiRelay, Letter, MAIN_DEADLINE, MacBusy, Mailbox, PhoneLine, RelayEvent, StartError, TurnLog};
use learning_skills_store::chat::RelayRefusal;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// "Let my iPhone use this Mac's AI": "0" off; unset or "1" on.
pub const RELAY_KEY: &str = "ai.relay";
/// A phone's turn keeps the Mac awake at most this long.
pub const KEEP_AWAKE_MAX: Duration = Duration::from_secs(5 * 60);
/// How often a phone's turn looks for a question it asked.
pub const ASK_EVERY: Duration = Duration::from_millis(250);
/// A finished turn's events are kept this long, for a phone that lost
/// the Wi-Fi.
pub const KEEP_LOG: Duration = Duration::from_secs(10 * 60);

/// What the hub asks the main thread.
#[derive(Debug)]
pub(crate) enum Job {
    Start { device: String, message: String, note: Option<String>, line: Option<PhoneLine> },
    Stop { device: String, turn: u64 },
    Answer { device: String, ask: u64, yes: bool },
    Removed { device: String },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Started(Result<u64, StartError>),
    Done(bool),
}

/// What the hub's thread reads without the main thread.
#[derive(Default)]
struct State {
    provider: Option<String>,
    turns: HashMap<u64, (String, Arc<TurnLog>)>,
    /// A phone line's turn (2b), by the line's uid, while its log is kept:
    /// the same post again is that turn, run once.
    lines: HashMap<String, u64>,
}

/// The hub's `AiRelay`: only a mailbox and the shared state.
#[derive(Clone)]
pub(crate) struct MacRelay {
    mailbox: Mailbox<Job, Reply>,
    state: Arc<Mutex<State>>,
    wait: Duration,
}

fn lock(s: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

impl AiRelay for MacRelay {
    fn provider(&self) -> Option<String> {
        lock(&self.state).provider.clone()
    }

    fn start(&self, device: &str, message: String, note: Option<String>, line: Option<PhoneLine>) -> Result<u64, StartError> {
        match self.mailbox.ask(Job::Start { device: device.into(), message, note, line }, self.wait) {
            Ok(Reply::Started(r)) => r,
            Ok(Reply::Done(_)) | Err(MacBusy) => Err(StartError::MacBusy),
        }
    }

    fn stop(&self, device: &str, turn: u64) -> Result<bool, MacBusy> {
        match self.mailbox.ask(Job::Stop { device: device.into(), turn }, self.wait)? {
            Reply::Done(b) => Ok(b),
            Reply::Started(_) => Err(MacBusy),
        }
    }

    fn answer(&self, device: &str, ask: u64, yes: bool) -> Result<bool, MacBusy> {
        match self.mailbox.ask(Job::Answer { device: device.into(), ask, yes }, self.wait)? {
            Reply::Done(b) => Ok(b),
            Reply::Started(_) => Err(MacBusy),
        }
    }

    fn log(&self, device: &str, turn: u64) -> Option<Arc<TurnLog>> {
        let s = lock(&self.state);
        s.turns.get(&turn).filter(|(d, log)| d == device && !log.done_longer_than(KEEP_LOG)).map(|(_, l)| l.clone())
    }

    /// Called from the Mac's own UI (unpairing): never waits.
    fn device_removed(&self, device: &str) {
        self.mailbox.tell(Job::Removed { device: device.into() });
    }
}

/// Keeps the Mac from idle sleep while it's held.
pub(crate) trait KeepAwake {
    fn hold(&self) -> Box<dyn std::any::Any>;
}

/// The running phone turn, on the main thread.
struct Running {
    turn: u64,
    device: String,
    /// Dropped: the Mac may sleep again.
    hold: Option<Box<dyn std::any::Any>>,
    /// The questions asked in it, by id, and whether each is still open.
    asks: Vec<u64>,
    /// The chat the panel showed before (`None`: a new one), shown again
    /// after unless the phone's chat was clicked into.
    before: Option<i64>,
    _tasks: Vec<Task<()>>,
}

/// The relay, on the main thread (one per app).
struct Relay {
    state: Arc<Mutex<State>>,
    awake: Box<dyn KeepAwake>,
    next: u64,
    running: Option<Running>,
    /// Every question a phone turn asked, and the phone it's for.
    asks: HashMap<u64, String>,
    _serve: Task<()>,
}

impl Global for Relay {}

/// Start the relay (with the hub): its `AiRelay`, and the main thread's
/// side reading the hub's questions.
pub(crate) fn start(cx: &mut App) -> MacRelay {
    let (mailbox, letters) = Mailbox::new();
    let state = Arc::new(Mutex::new(State::default()));
    let serve = cx.spawn(async move |cx| {
        while let Ok(letter) = letters.recv().await {
            cx.update(|cx| serve_one(letter, cx));
        }
    });
    cx.set_global(Relay { state: state.clone(), awake: keep_awake(), next: 0, running: None, asks: HashMap::new(), _serve: serve });
    refresh(cx);
    #[cfg(test)]
    let wait = Duration::from_millis(50);
    #[cfg(not(test))]
    let wait = MAIN_DEADLINE;
    #[cfg(test)]
    let _ = MAIN_DEADLINE;
    MacRelay { mailbox, state, wait }
}

/// One of the hub's questions; a late one (the hub gave up) is dropped.
fn serve_one(letter: Letter<Job, Reply>, cx: &mut App) {
    if letter.late() {
        return;
    }
    letter.answer_with(|job| handle(job, cx));
}

/// Whether the switch shows on: set so, and a phone is paired.
pub(crate) fn relay_shown_on(s: &crate::settings::Settings, paired: bool) -> bool {
    s.relay && paired
}

/// The AI the phone would get, if the relay is on.
fn provider_now(cx: &App) -> Option<String> {
    if crate::persistence::read_meta(RELAY_KEY).as_deref() == Some("0") {
        return None;
    }
    let chat = crate::shared::get(cx)?.read(cx).chat.clone();
    match chat.read(cx).provider {
        crate::app::Provider::Claude => {
            #[cfg(not(test))]
            crate::claude_bin::find_quick()?;
            Some("claude".into())
        }
        crate::app::Provider::Ollama => Some("ollama".into()),
        // Not for the iPhone (the owner's own build, the Mac only).
        #[cfg(feature = "openrouter")]
        crate::app::Provider::OpenRouter => None,
        // The phone's answer knows only those two (a sync format): it's
        // told there's no AI, as with the relay off. Never "ollama".
        crate::app::Provider::Local | crate::app::Provider::Nobody => None,
    }
}

/// The settings changed: what the hub says, and a phone turn stops if
/// the relay went off.
pub(crate) fn refresh(cx: &mut App) {
    if !cx.has_global::<Relay>() {
        return;
    }
    let provider = provider_now(cx);
    let off = provider.is_none();
    lock(&cx.global::<Relay>().state).provider = provider;
    if off {
        stop_running(cx);
    }
}

fn chat(cx: &App) -> Option<gpui::Entity<crate::chat::Chat>> {
    Some(crate::shared::get(cx)?.read(cx).chat.clone())
}

/// Stop the phone's running turn, if there is one.
fn stop_running(cx: &mut App) {
    if cx.global::<Relay>().running.is_some()
        && let Some(chat) = chat(cx)
    {
        chat.update(cx, |c, cx| c.stop(cx));
    }
    // Its listener ends it at Done; in case it can't any more:
    end(cx);
}

/// The phone's turn ended: the Mac may sleep, the panel is its own again.
fn end(cx: &mut App) {
    let Some(r) = cx.global_mut::<Relay>().running.take() else { return };
    // Its listener goes with it: the phone is told here it ended (once;
    // a log takes nothing after its Done).
    if let Some((_, log)) = lock(&cx.global::<Relay>().state).turns.get(&r.turn) {
        log.push(RelayEvent::Done);
    }
    let before = r.before;
    drop(r);
    // Until 8a (ios-chat.md §1.7): back to the chat shown before.
    let note = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()).and_then(|w| w.read(cx).ok()?.current_uid(cx));
    if let Some(chat) = chat(cx) {
        chat.update(cx, |c, cx| {
            c.phone_turn = false;
            if !c.phone_chat_kept {
                match before {
                    Some(id) => {
                        c.open_chat(id, note, cx);
                    }
                    None => {
                        c.new_chat(cx);
                    }
                }
            }
            cx.notify();
        });
    }
    let mut s = lock(&cx.global::<Relay>().state);
    s.turns.retain(|_, (_, log)| !log.done_longer_than(KEEP_LOG));
    let State { turns, lines, .. } = &mut *s;
    lines.retain(|_, t| turns.contains_key(t));
}

pub(crate) fn handle(job: Job, cx: &mut App) -> Reply {
    match job {
        Job::Start { device, message, note, line } => Reply::Started(start_turn(device, message, note, line, cx)),
        Job::Stop { device, turn } => {
            let mine = cx.global::<Relay>().running.as_ref().is_some_and(|r| r.turn == turn && r.device == device);
            if mine {
                stop_running(cx);
            }
            Reply::Done(mine)
        }
        Job::Answer { device, ask, yes } => {
            if cx.global::<Relay>().asks.get(&ask) != Some(&device) {
                return Reply::Done(false);
            }
            Reply::Done(settle(ask, yes, cx))
        }
        Job::Removed { device } => {
            if cx.global::<Relay>().running.as_ref().is_some_and(|r| r.device == device) {
                stop_running(cx);
            }
            Reply::Done(true)
        }
    }
}

/// A phone's answer, as a click on the Mac's card: a yes is applied in
/// a window, with every check run again.
fn settle(ask: u64, yes: bool, cx: &mut App) -> bool {
    use crate::ai_ask::{Answer, AskHost};
    if !yes {
        return crate::ai_ask::settle(ask, Answer::Keep, |_, _| unreachable!("only a yes applies"));
    }
    let ws = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>());
    let Some(ws) = ws else {
        return crate::ai_ask::settle(ask, Answer::Yes, |_, _| Err("No window is open on the Mac; nothing was changed.".into()));
    };
    ws.update(cx, |ws, window, cx| crate::ai_ask::settle(ask, Answer::Yes, |tool, args| ws.apply_answered(tool, args, window, cx))).unwrap_or(false)
}

fn start_turn(device: String, message: String, note: Option<String>, line: Option<PhoneLine>, cx: &mut App) -> Result<u64, StartError> {
    if lock(&cx.global::<Relay>().state).provider.is_none() {
        return Err(StartError::Off);
    }
    // The same line posted again (the phone lost the answer): its turn.
    if let Some(pl) = &line {
        let s = lock(&cx.global::<Relay>().state);
        if let Some(turn) = s.lines.get(&pl.line) {
            return match s.turns.get(turn) {
                Some((d, _)) if *d == device => Ok(*turn),
                _ => Err(StartError::Taken),
            };
        }
    }
    let Some(chat) = chat(cx) else { return Err(StartError::Off) };
    if chat.read(cx).busy() {
        return Err(StartError::Busy);
    }
    // The AI chosen now, not as last told to the hub: one the phone can't
    // use refuses here, before anything is taken.
    if provider_now(cx).is_none() {
        // An AI set up, just not for the iPhone: said so.
        match chat.read(cx).provider {
            crate::app::Provider::Local => return Err(StartError::NotForPhone { local: true }),
            #[cfg(feature = "openrouter")]
            crate::app::Provider::OpenRouter => return Err(StartError::NotForPhone { local: false }),
            _ => return Err(StartError::NoAi),
        }
    }
    // The phone's line, into its chat on this Mac (2b), before the turn.
    let target = match &line {
        None => None,
        Some(pl) => {
            chat.update(cx, |c, cx| c.save_current_chat(cx));
            match crate::persistence::take_relay_line(&pl.chat, &pl.line, &message, &pl.hlc) {
                Ok(Ok(id)) => Some((id, pl.line.clone())),
                Ok(Err(r)) => return Err(refused(r)),
                // The library can't be read or written: as unconverted.
                Err(_) => return Err(StartError::NotReady),
            }
        }
    };
    // A new chat, saved as a panel chat is, or the phone's (2b); the panel
    // shows it streaming.
    let mut before = None;
    let rx = chat.update(cx, |c, cx| {
        c.save_current_chat(cx);
        before = c.current_chat;
        let rx = c.subscribe();
        match &target {
            Some((id, uid)) => c.start_phone_line(*id, uid, message, note, cx).map(|_| rx),
            None => {
                c.new_chat(cx);
                c.start(None, message, note, cx).map(|_| rx)
            }
        }
    });
    let Ok(rx) = rx else { return Err(StartError::Busy) };
    chat.update(cx, |c, cx| {
        c.phone_turn = true;
        c.phone_chat_kept = false;
        cx.notify();
    });
    let turn = {
        let r = cx.global_mut::<Relay>();
        r.next += 1;
        r.next
    };
    let log = TurnLog::new();
    {
        let mut s = lock(&cx.global::<Relay>().state);
        s.turns.insert(turn, (device.clone(), log.clone()));
        if let Some((_, uid)) = target {
            s.lines.insert(uid, turn);
        }
    }
    // The turn's events, into its log; its end ends the phone's turn.
    let events = {
        let log = log.clone();
        cx.spawn(async move |cx| {
            while let Ok(ev) = rx.recv().await {
                let done = matches!(ev, crate::chat::TurnEvent::Done);
                log.push(match ev {
                    crate::chat::TurnEvent::Text(t) => RelayEvent::Text(t),
                    crate::chat::TurnEvent::Tool { name, label } => RelayEvent::Tool { name, label },
                    crate::chat::TurnEvent::Error(t) => RelayEvent::Error(t),
                    crate::chat::TurnEvent::Done => RelayEvent::Done,
                });
                if done {
                    cx.update(|cx| {
                        if cx.global::<Relay>().running.as_ref().is_some_and(|r| r.turn == turn) {
                            end(cx);
                        }
                    });
                    break;
                }
            }
        })
    };
    // Its questions, as they come and go (looked at every `ASK_EVERY`).
    let asks = {
        let log = log.clone();
        cx.spawn(async move |cx| {
            loop {
                let go = cx
                    .update(|cx| {
                        let r = cx.global_mut::<Relay>();
                        let Some(run) = r.running.as_mut().filter(|run| run.turn == turn) else { return false };
                        let open = crate::ai_ask::question();
                        for id in run.asks.clone() {
                            if open.as_ref().is_none_or(|(o, ..)| *o != id) {
                                log.push(RelayEvent::Asked { id });
                                run.asks.retain(|a| *a != id);
                            }
                        }
                        if let Some((id, words, delete)) = open
                            && !run.asks.contains(&id)
                            && !r.asks.contains_key(&id)
                        {
                            run.asks.push(id);
                            r.asks.insert(id, run.device.clone());
                            log.push(RelayEvent::Ask { id, words, delete });
                        }
                        true
                    });
                if !go {
                    break;
                }
                cx.background_executor().timer(ASK_EVERY).await;
            }
        })
    };
    // At most 5 minutes awake.
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(KEEP_AWAKE_MAX).await;
        cx.update(|cx| {
            if let Some(run) = cx.global_mut::<Relay>().running.as_mut().filter(|r| r.turn == turn) {
                run.hold = None;
            }
        });
    });
    let hold = cx.global::<Relay>().awake.hold();
    cx.global_mut::<Relay>().running = Some(Running { turn, device, hold: Some(hold), asks: Vec::new(), before, _tasks: vec![events, asks, timer] });
    Ok(turn)
}

/// A refused phone line, as the hub answers it.
fn refused(r: RelayRefusal) -> StartError {
    match r {
        RelayRefusal::Gone => StartError::Gone,
        RelayRefusal::Taken => StartError::Taken,
        RelayRefusal::Answered => StartError::Answered,
        RelayRefusal::Behind => StartError::Behind,
        // Checked at the hub already (`turn_body`): "the phone's clock
        // looks wrong" either way.
        RelayRefusal::BadClock | RelayRefusal::FarAhead => StartError::FarAhead,
        RelayRefusal::NotReady => StartError::NotReady,
    }
}

// ---------- keeping the Mac awake ----------

#[cfg(test)]
thread_local! {
    /// Tests: (taken, released).
    pub static FAKE_AWAKE: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
fn keep_awake() -> Box<dyn KeepAwake> {
    struct Fake;
    struct Hold;
    impl Drop for Hold {
        fn drop(&mut self) {
            FAKE_AWAKE.with(|f| f.set((f.get().0, f.get().1 + 1)));
        }
    }
    impl KeepAwake for Fake {
        fn hold(&self) -> Box<dyn std::any::Any> {
            FAKE_AWAKE.with(|f| f.set((f.get().0 + 1, f.get().1)));
            Box::new(Hold)
        }
    }
    FAKE_AWAKE.with(|f| f.set((0, 0)));
    Box::new(Fake)
}

#[cfg(not(test))]
fn keep_awake() -> Box<dyn KeepAwake> {
    Box::new(power::Assertion)
}

/// `IOPMAssertionCreateWithName`, "no idle sleep", named for the person.
#[cfg(not(test))]
mod power {
    use objc2_core_foundation::CFString;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: &CFString, level: u32, name: &CFString, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    const LEVEL_ON: u32 = 255;

    pub struct Assertion;

    struct Held(u32);

    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: an id IOPMAssertionCreateWithName gave, released once.
            unsafe { IOPMAssertionRelease(self.0) };
        }
    }

    impl super::KeepAwake for Assertion {
        fn hold(&self) -> Box<dyn std::any::Any> {
            let kind = CFString::from_static_str("PreventUserIdleSystemSleep");
            let name = CFString::from_static_str("Answering your iPhone");
            let mut id = 0u32;
            // SAFETY: two CFStrings that live through the call, and an out id.
            let ok = unsafe { IOPMAssertionCreateWithName(&kind, LEVEL_ON, &name, &mut id) } == 0;
            if ok { Box::new(Held(id)) } else { Box::new(()) }
        }
    }
}

#[cfg(test)]
#[path = "ai_relay_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ai_relay_line_tests.rs"]
mod line_tests;
