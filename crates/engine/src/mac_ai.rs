//! Asking the paired Mac's AI from the phone (ios-chat.md §1, step 3):
//! the relay client. The question goes with the phone's chat and its
//! line's uid and clock time (2b), and the line is saved here only once
//! the Mac has taken it, so a Mac that's asleep, busy or refusing leaves
//! nothing behind. The turn's events are folded here into the same items
//! `open_chat` gives, so Swift draws a live turn and a stored one alike.
//! No network call holds the engine.

use crate::chats::{ChatItem, ChatStep, ChatView, LINE_MAX};
use crate::{Engine, EngineError, caps, capped};
use learning_skills_net::{HttpTransport, RelayError, RelayLine, TurnEvent};
use learning_skills_store::chat as ch;

const EMPTY_LINE: &str = "There's nothing to send: type a question first.";
const TOO_LONG: &str = "That's too long to send: keep it under 32 KB, or put the long part in a note.";
/// `hello` says the Mac has no AI for the phone (the switch off, or none
/// it can use).
pub const NO_MAC_AI: &str = "Your Mac isn't answering for your iPhone: on the Mac, turn on \u{201C}Let my iPhone use this Mac\u{2019}s AI\u{201D} in Settings \u{203A} AI, and choose Claude or Ollama there.";
/// The Mac lost the turn (it quit, or restarted): what it answered comes
/// by sync.
pub const MAC_STOPPED: &str = "Your Mac stopped answering. What it had answered arrives with the next sync.";
/// Past the relay's limit: the rest is in the chat.
pub const REST_BY_SYNC: &str = "The rest of the answer is in the chat on your Mac; it arrives with the next sync.";

/// The most of the Mac's own words (a refusal, a failed turn) the phone
/// shows, in characters: they come over the network.
pub const MAC_WORDS_MAX: usize = 500;

fn cut(s: String) -> String {
    if s.chars().count() <= MAC_WORDS_MAX { s } else { s.chars().take(MAC_WORDS_MAX).collect() }
}

/// A question the Mac asks before a change.
#[derive(Clone, Debug, PartialEq)]
pub struct MacAsk {
    pub id: u64,
    /// Its words, as the Mac's card shows them.
    pub words: String,
    /// A delete: the "yes" is said as one.
    pub delete: bool,
}

/// A turn on the Mac, as it stands here.
#[derive(Clone, Debug, PartialEq)]
pub struct MacTurnView {
    pub turn: u64,
    pub chat_uid: String,
    /// The turn's answer so far: its steps, then the reply's text, and a
    /// failure or notice if there is one.
    pub items: Vec<ChatItem>,
    /// Waiting for a yes or no, here or on the Mac.
    pub ask: Option<MacAsk>,
    /// The Mac couldn't be reached on the last try: nothing's lost, the
    /// next try goes on from here.
    pub reconnecting: bool,
    /// Over: answered, stopped, or lost (`MAC_STOPPED`).
    pub done: bool,
}

/// A turn started, and the chat with your line in it.
#[derive(Clone, Debug, PartialEq)]
pub struct MacStarted {
    pub turn: MacTurnView,
    pub chat: ChatView,
}

/// A turn's state between polls.
#[derive(Clone, Debug, Default)]
pub(crate) struct LiveTurn {
    chat_uid: String,
    after: u64,
    steps: Vec<ChatStep>,
    text: String,
    notes: Vec<ChatItem>,
    ask: Option<MacAsk>,
    reconnecting: bool,
    done: bool,
}

impl LiveTurn {
    fn view(&self, turn: u64) -> MacTurnView {
        let mut items = Vec::new();
        if !self.steps.is_empty() {
            items.push(ChatItem::Steps { steps: self.steps.clone() });
        }
        if !self.text.is_empty() {
            items.push(ChatItem::Reply { text: self.text.clone() });
        }
        items.extend(self.notes.iter().cloned());
        MacTurnView { turn, chat_uid: self.chat_uid.clone(), items, ask: self.ask.clone(), reconnecting: self.reconnecting, done: self.done }
    }

    fn fold(&mut self, events: Vec<(u64, TurnEvent)>, done: bool) {
        for (n, e) in events {
            if n <= self.after {
                continue;
            }
            self.after = n;
            match e {
                TurnEvent::Text(t) => self.text.push_str(&t),
                TurnEvent::Tool { name, label } => {
                    let label = label.unwrap_or_else(|| crate::chats::step_label(&name));
                    self.steps.push(ChatStep { label, tool: name });
                }
                TurnEvent::Ask { id, words, delete } => self.ask = Some(MacAsk { id, words, delete }),
                TurnEvent::Asked { id } => {
                    if self.ask.as_ref().is_some_and(|a| a.id == id) {
                        self.ask = None;
                    }
                }
                TurnEvent::Error(t) => self.notes.push(ChatItem::Error { text: cut(t) }),
                TurnEvent::Truncated => self.notes.push(ChatItem::Notice { text: REST_BY_SYNC.into() }),
                TurnEvent::Done => self.done = true,
            }
        }
        self.done |= done;
        if self.done {
            self.ask = None;
        }
    }
}

fn refused(e: RelayError) -> EngineError {
    match e {
        RelayError::Refused { message, .. } => EngineError::Other { message: cut(message) },
        RelayError::Transport(t) => t.into(),
    }
}

impl Engine {
    /// The Mac at `host`/`port`, as sync reaches it (pinned once upgraded).
    fn mac(&self, host: &str, port: u16, token: &str) -> Result<HttpTransport, EngineError> {
        capped("address", host, caps::ADDRESS)?;
        capped("token", token, caps::TOKEN)?;
        let pinned = self.with(|s| crate::hub_pin(&s.conn))?;
        Ok(match pinned {
            Some((pin, tls_port)) => HttpTransport::pinned(&format!("{host}:{tls_port}"), token, &pin),
            None => HttpTransport::new(&format!("{host}:{port}"), token),
        })
    }

    /// The Mac's AI as the phone can use it: "claude" or "ollama", or
    /// `None` (the switch off, or no AI the phone can use).
    pub fn mac_ai(&self, host: String, port: u16, token: String) -> Result<Option<String>, EngineError> {
        Ok(self.mac(&host, port, &token)?.relay_ai()?)
    }

    /// Ask the Mac's AI: your line, in chat `chat_uid` (none: a new chat),
    /// about note `note_uid`. Your line is saved, and queued for sync,
    /// only once the Mac has taken it: a Mac that's asleep, busy or says
    /// no leaves nothing here.
    pub fn ask_mac(&self, host: String, port: u16, token: String, chat_uid: Option<String>, text: String, note_uid: Option<String>) -> Result<MacStarted, EngineError> {
        if text.trim().is_empty() {
            return Err(EngineError::Other { message: EMPTY_LINE.into() });
        }
        if text.len() > LINE_MAX {
            return Err(EngineError::Other { message: TOO_LONG.into() });
        }
        if let Some(n) = &note_uid {
            capped("note", n, learning_skills_store::ai_marks::AI_MARK_MAX)?;
        }
        let mac = self.mac(&host, port, &token)?;
        if mac.relay_ai()?.is_none() {
            return Err(EngineError::Other { message: NO_MAC_AI.into() });
        }
        // The line's uid and clock time, made here; nothing saved yet.
        let line = self.with(|s| {
            if !ch::prepare_chat_sync(&s.conn) {
                return Err(EngineError::Other { message: "The chats couldn't be set up for sync; nothing was sent.".into() });
            }
            let chat = match &chat_uid {
                Some(u) => {
                    crate::chats::id_of(&s.conn, u)?;
                    u.clone()
                }
                None => learning_skills_store::log::new_uid(),
            };
            Ok(RelayLine { chat, line: learning_skills_store::log::new_uid(), hlc: learning_skills_store::log::tick(&s.conn)? })
        })?;
        let turn = mac.relay_start(&text, note_uid.as_deref(), Some(&line)).map_err(refused)?;
        // Taken by the Mac: saved here under the same uid and clock time,
        // and queued (the Mac sends its copy too; both are one line).
        let chat = self.with(|s| {
            let id = match ch::take_relay_line_in(&mut s.conn, &line.chat, &line.line, &text, &line.hlc, learning_skills_store::now_ms())? {
                Ok(id) => id,
                // The Mac's copy, and its answer, came first by sync.
                Err(ch::RelayRefusal::Answered) => crate::chats::id_of(&s.conn, &line.chat)?,
                Err(r) => return Err(EngineError::Other { message: format!("your line couldn't be saved here ({r:?}); the Mac has it, and it comes back with the next sync") }),
            };
            let lines = ch::load_chat_lines_in(&s.conn, id)?;
            let title: String = s.conn.query_row("SELECT title FROM chats WHERE id = ?", [id], |r| r.get(0))?;
            // The relayed line keeps the clock the Mac took it with, so
            // the two agree; any other line takes its change's clock.
            ch::save_and_send_keeping_clock_in(
                &mut s.conn,
                Some(id),
                &title,
                &lines,
                &[],
                learning_skills_store::now(),
                &ch::Sending { open_from: None, providers: &[] },
                std::slice::from_ref(&line.line),
            )?;
            // Ended turns go; the one started stays until it ends.
            s.live_turns.retain(|_, t| !t.done);
            let live = LiveTurn { chat_uid: line.chat.clone(), ..Default::default() };
            let view = live.view(turn);
            s.live_turns.insert(turn, live);
            Ok((crate::chats::view_of(&s.conn, id)?, view))
        })?;
        Ok(MacStarted { turn: chat.1, chat: chat.0 })
    }

    /// The turn as it stands after one long poll of the Mac (up to its
    /// wait, about 25 seconds). Call again until `done`. Unreachable:
    /// `reconnecting`, nothing lost. The Mac lost the turn: `done`, with
    /// `MAC_STOPPED`.
    pub fn mac_turn(&self, host: String, port: u16, token: String, turn: u64) -> Result<MacTurnView, EngineError> {
        let (after, done) = self.with(|s| s.live_turns.get(&turn).map(|t| (t.after, t.done)).ok_or(EngineError::NotFound))?;
        if done {
            return self.with(|s| Ok(s.live_turns[&turn].view(turn)));
        }
        let got = self.mac(&host, port, &token)?.relay_events(turn, after);
        self.with(|s| {
            let t = s.live_turns.get_mut(&turn).ok_or(EngineError::NotFound)?;
            match got {
                Ok((events, done)) => {
                    t.reconnecting = false;
                    t.fold(events, done);
                }
                Err(RelayError::Transport(learning_skills_sync::TransportError::Offline)) => t.reconnecting = true,
                Err(RelayError::Refused { status: 404, .. }) => {
                    t.reconnecting = false;
                    t.notes.push(ChatItem::Error { text: MAC_STOPPED.into() });
                    t.fold(Vec::new(), true);
                }
                Err(e) => return Err(refused(e)),
            }
            Ok(t.view(turn))
        })
    }

    /// Answer the Mac's question `ask` in turn `turn`. `false`: it was
    /// answered already (on the Mac), or timed out.
    pub fn answer_mac(&self, host: String, port: u16, token: String, turn: u64, ask: u64, yes: bool) -> Result<bool, EngineError> {
        let done = self.mac(&host, port, &token)?.relay_answer(ask, yes).map_err(refused)?;
        self.with(|s| {
            if let Some(t) = s.live_turns.get_mut(&turn).filter(|t| t.ask.as_ref().is_some_and(|a| a.id == ask)) {
                t.ask = None;
            }
            Ok(done)
        })
    }

    /// Stop the turn. `false`: it had ended.
    pub fn stop_mac_turn(&self, host: String, port: u16, token: String, turn: u64) -> Result<bool, EngineError> {
        self.mac(&host, port, &token)?.relay_stop(turn).map_err(refused)
    }
}

#[cfg(test)]
#[path = "mac_ai_tests.rs"]
mod tests;
