//! The app's one AI chat (`docs/design/windows.md` §5): its lines, its
//! Claude session or Ollama history, and the turn that's running. Held
//! as an `Entity<Chat>` in `Shared`; every window's AI panel shows it and
//! redraws when it notifies. The turn's task is spawned here, never on a
//! window, so closing the window that started it doesn't stop the reply.

use crate::agent_panel::{self, ClaudeEvent, Line};
use crate::app::{PromptMode, PromptNote, Provider};
use crate::persistence;
use gpui::{App, Context, Task};
use std::collections::HashMap;

/// A turn started with `Chat::start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnId(pub u64);

/// `start` was refused: a turn is running (one at a time, app-wide).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Busy;

/// What the running reply is doing, for the line above the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activity {
    /// Sent; nothing back yet.
    Starting,
    /// The first event came, or a tool answered.
    Thinking,
    /// Its text streams.
    Answering,
    /// `read_note`: its title, or `None` when it's locked (never shown).
    Reading(Option<String>),
    Searching,
    /// `write_note`: as `Reading`.
    Writing(Option<String>),
    /// `create_note`.
    Making,
    /// Any other tool.
    Working,
}

impl Activity {
    pub fn line(&self) -> String {
        match self {
            Activity::Starting => "Starting\u{2026}".into(),
            Activity::Thinking => "Thinking\u{2026}".into(),
            Activity::Answering => "Writing\u{2026}".into(),
            Activity::Reading(Some(t)) => format!("Reading \u{201C}{t}\u{201D}\u{2026}"),
            Activity::Reading(None) => "Reading a note\u{2026}".into(),
            Activity::Searching => "Searching\u{2026}".into(),
            Activity::Writing(Some(t)) => format!("Writing \u{201C}{t}\u{201D}\u{2026}"),
            Activity::Writing(None) => "Writing a note\u{2026}".into(),
            Activity::Making => "Making a note\u{2026}".into(),
            Activity::Working => "Working\u{2026}".into(),
        }
    }

    /// A tool call, as the bridge gets it. A locked note's title (or one
    /// whose locks couldn't be read) is never shown.
    pub fn for_call(tool: &str, args: &serde_json::Value, lib: &learning_skills_core::Library, access: Option<&learning_skills_core::ai_access::AiAccess>) -> Activity {
        let title = || {
            args["id_or_slug"]
                .as_str()
                .and_then(|s| crate::mcp::resolve(lib, s))
                .filter(|&id| access.is_some_and(|a| !a.is_locked(id)))
                .and_then(|id| lib.get(id))
                .map(|n| n.title.text.clone())
                .filter(|t| !t.trim().is_empty())
        };
        match tool {
            "read_note" => Activity::Reading(title()),
            "write_note" | "append_to_note" | "insert_after_block" | "replace_block" => Activity::Writing(title()),
            "create_note" => Activity::Making,
            "search" | "list_notes" => Activity::Searching,
            _ => Activity::Working,
        }
    }
}

/// What a turn does, for listeners with no window (the iPhone relay).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnEvent {
    Text(String),
    /// A tool step: its name, and its words once the bridge saw its call
    /// (`live_steps`).
    Tool { name: String, label: Option<String> },
    Error(String),
    Done,
}

/// What a `claude` run sends back to the turn.
pub(crate) enum RunEvent {
    Claude(ClaudeEvent),
    /// What the stream's fields said about the turn (`claude_health`),
    /// sent before its result or error so their words follow from it.
    Health { state: crate::claude_health::PanelState, structured: bool },
    Err(String),
    Done,
}

pub struct Chat {
    pub agent_log: Vec<Line>,
    /// An error line's technical text, by its index in `agent_log`, for
    /// its "Copy details" (not saved with the chat).
    pub(crate) error_details: HashMap<usize, String>,
    /// The running turn's `RunEvent::Health`, for its error's words.
    turn_health: Option<(crate::claude_health::PanelState, bool)>,
    /// The saved chat `agent_log` holds (`None`: a new chat, not saved
    /// yet: it is on its first reply, or has no user message).
    pub current_chat: Option<i64>,
    /// A reply is streaming into `agent_log`: chats can't be switched,
    /// or the rest of the reply would land in the other one.
    pub agent_streaming: bool,
    /// Which provider wrote each reply this run (by line index): a reply
    /// from another provider than the current one is labelled.
    pub line_providers: HashMap<usize, Provider>,
    /// OpenRouter replies' cost lines ("DeepSeek V4.1 Flash 1214 ·
    /// $0.0012"), by line index; not saved with the chat.
    #[cfg(feature = "openrouter")]
    pub(crate) line_costs: HashMap<usize, String>,
    /// What an OpenRouter turn did to notes ("[In that answer you made
    /// note 1697 …]"), by its message's line index: sent with the next
    /// turns, so "continue" knows the note. Not saved with the chat.
    #[cfg(feature = "openrouter")]
    pub(crate) turn_notes: HashMap<usize, String>,
    /// This turn read a file he handed over (`read_attachment`): at its
    /// end, the notes it changed are named.
    turn_read_file: bool,
    /// The newest journal entry when this turn started: the turn's changes
    /// are the entries after it.
    turn_journal_from: u64,
    /// This turn's id (`ai_journal::new_turn`): its calls carry it.
    pub(crate) journal_turn: u64,
    /// The changed-notes lines (by index), each with its turn: their
    /// "Undo this turn".
    pub(crate) changed_turns: HashMap<usize, u64>,
    /// The notes OpenRouter made in this chat (id, title), so it never
    /// makes one twice (`Ask::made`). Not saved with the chat.
    #[cfg(feature = "openrouter")]
    pub(crate) made_notes: Vec<(u64, String)>,
    /// How many of `agent_log`'s first lines came before the last lock
    /// from AI: shown, but never sent again (`cut_here`).
    cut: usize,
    /// The store's own cut for this chat when it last read or wrote it: a
    /// higher one there is a cut this chat hasn't caught (`start_turn`).
    /// The store counts saved lines, `cut` the log's, so each is compared
    /// only with itself.
    store_cut_seen: usize,
    /// What made the cut, for the line drawn there (`cut_line`).
    cut_by: crate::ai_lock::CutBy,
    /// The addresses web searches in this chat found (`web_pages`), since
    /// the last lock. In memory only: after a restart, a page needs a new
    /// search.
    pub(crate) web_found: std::collections::HashSet<String>,
    /// The reply (or Live) that runs started with web search on.
    pub(crate) web_run: crate::web_pages::Web,
    /// `chat_fingerprint(agent_log)` when it was last saved or loaded, so
    /// an unchanged chat isn't saved again (that would move it to the top).
    chat_saved_hash: u64,
    // Moved from `Workspace`, where nothing read it either.
    #[allow(dead_code)]
    pub agent_session: learning_skills_agent::Session,
    /// Which model backs the agent. Claude = subprocess; Ollama = local
    /// HTTP at `OLLAMA_HOST` (default `http://127.0.0.1:11434`).
    pub provider: Provider,
    /// Ollama-side conversation history, kept ourselves since there's no
    /// server-side session. Reset when the provider flips.
    pub ollama_history: Vec<serde_json::Value>,
    /// Whom `ollama_history` was last asked with: the provider, address and
    /// model. Another one gets it built again from the chat's lines, and a
    /// turn's history is kept only if they're still the ones chosen (a
    /// switch during an answer never hands one AI the other's history).
    pub(crate) history_for: Option<(Provider, String, String)>,
    /// Bumped each time another chat (or a new one) is shown, so every
    /// window resets its views of the lines and goes to the end.
    pub(crate) shown: u64,
    /// The session's chat was put back (by the first window).
    pub(crate) restored: bool,
    /// The task reading the running (or last) turn's events.
    turn: Option<Task<()>>,
    /// The running `claude`, so it can be stopped (`stop`).
    pub(crate) child: ChildHandle,
    /// Every `claude` this chat started that may not have gone yet (the
    /// turns', the names'): none is left when the app quits (`new_child`).
    pub(crate) children: Vec<ChildHandle>,
    /// The number of the run under way: a typed turn's, or a Live
    /// utterance's to Ollama or the AI on this Mac. Until its own end or a
    /// stop, the chat is busy, whatever Live does meanwhile.
    pub(crate) running: Option<u64>,
    /// That run is a Live utterance's: it goes when Live does.
    run_is_live: bool,
    /// Names asked for, by chat (`chat_name`).
    pub(crate) naming: HashMap<i64, crate::chat_name::Naming>,
    turns: u64,
    pub(crate) subscribers: Vec<async_channel::Sender<TurnEvent>>,
    /// Says the start of a reply to a spoken question (`spoken`).
    pub(crate) voice: crate::spoken::Voice,
    /// The spoken quiz under way, if one is (`quiz`).
    pub(crate) quiz: Option<crate::quiz::Quiz>,
    /// The running turn is the iPhone's (`ai_relay`): the panel says so.
    pub(crate) phone_turn: bool,
    /// Clicked into the phone's chat while it ran: it stays shown after.
    pub(crate) phone_chat_kept: bool,
    /// What the running reply is doing (`activity_line`).
    pub(crate) activity: Activity,
    /// The tool lines' words this run, by their index in `agent_log`
    /// (`live_steps`; in memory only).
    pub(crate) steps: HashMap<usize, crate::live_steps::Step>,
    /// The call being written, while nothing says yet what it's about: no
    /// line is drawn for it.
    writing: Option<(String, crate::live_steps::PartialArgs)>,
    /// Its id, if it's a web tool's (`web_pages::Answer`).
    writing_web: Option<String>,
    /// Tool lines the bridge hasn't labelled yet, oldest first.
    unlabeled: std::collections::VecDeque<usize>,
    /// Labels whose stream line hasn't come yet.
    early: std::collections::VecDeque<crate::live_steps::Step>,
    /// The step the bridge labelled last (its journal entry goes there).
    last_labeled: Option<usize>,
    /// A tool line whose `TurnEvent::Tool` waits for its label.
    tool_event_due: Option<usize>,
    /// Step blocks the user unfolded, by their first line.
    pub(crate) opened_steps: std::collections::HashSet<usize>,
    /// The folds of repeated edits opened (`live_steps::fold_edits`), by
    /// their first step's line: kept apart from `opened_steps`, whose
    /// keys are blocks' starts, and cleared with them.
    pub(crate) opened_edits: std::collections::HashSet<usize>,
    /// The uid of each line in `agent_log` as loaded or last saved (8a;
    /// empty before the migration). The log only grows or loses its last
    /// lines, so a uid past its end is a line dropped here.
    line_uids: Vec<Option<String>>,
    /// The reply saved as it streams (`stream_reply`): the turn's
    /// paragraphs ended at its last save, and when that was.
    stream_breaks: usize,
    stream_saved_at: Option<std::time::Instant>,
    /// Tests: the next turns' `claude` runs, fed by the test.
    #[cfg(test)]
    pub(crate) fake_runs: std::collections::VecDeque<async_channel::Receiver<RunEvent>>,
    /// Tests: the next Ollama turns' events, in place of the HTTP thread.
    #[cfg(test)]
    pub(crate) fake_ollama: std::collections::VecDeque<async_channel::Receiver<crate::ollama::OllamaEvent>>,
    /// OpenRouter turns for tests, and the messages each was sent.
    #[cfg(all(test, feature = "openrouter"))]
    pub(crate) fake_openrouter: std::collections::VecDeque<async_channel::Receiver<crate::openrouter::Event>>,
    #[cfg(all(test, feature = "openrouter"))]
    pub(crate) openrouter_sent: Vec<Vec<serde_json::Value>>,
    /// Tests: the notes each OpenRouter turn was told the chat made.
    #[cfg(all(test, feature = "openrouter"))]
    pub(crate) openrouter_made: Vec<Vec<(u64, String)>>,
    /// Tests: each name asked for, and where its answer goes.
    #[cfg(test)]
    pub(crate) fake_names: Vec<(String, async_channel::Sender<Option<String>>, crate::chat_name::Who)>,
    /// Tests: each turn's `claude` prompt, and what Ollama was sent.
    #[cfg(test)]
    pub(crate) prompts: Vec<String>,
    #[cfg(test)]
    pub(crate) ollama_sent: Vec<String>,
    /// Tests: where the AI on this Mac's tool calls go, for the test to
    /// hand to `mcp_bridge::route_call`, as the app's own channel does
    /// (`mcp_bridge::in_app`). None: no tools.
    #[cfg(test)]
    pub(crate) local_calls: Option<std::sync::mpsc::Sender<crate::mcp_bridge::Call>>,
    /// The files he handed this chat, this run (`attachments`, `chat_files`).
    pub(crate) attachments: Option<crate::attachments::Attachments>,
    /// Why files weren't taken, for the chips to say until the next keystroke.
    pub(crate) file_refusals: Vec<String>,
}

/// The message as the model gets it: a spoken one with the line that
/// asks for a short answer first (`spoken::SPOKEN_HINT`). The chat keeps
/// the message as it was asked.
pub(crate) fn to_model(message: &str, spoken: bool) -> String {
    if spoken { format!("{message}\n\n{}", crate::spoken::SPOKEN_HINT) } else { message.to_string() }
}

/// The note the prompt is about, by its uid (its slug), as the AI may see
/// it (`ai_lock::open_note_now`, through `prompt_note`).
fn note_for_prompt(uid: &str, cx: &App) -> Option<PromptNote> {
    let shared = crate::shared::get(cx)?;
    crate::app::prompt_note(uid, &shared.read(cx).library)
}

/// The line at a chat's cut (chat-cut-fixes.md, 0b).
pub const CUT_LINE_LOCK: &str = "A note was locked from AI. Messages above stay here for you to read but are no longer sent to the AI.";
pub const CUT_LINE_MOVE: &str = "A note was moved under a note locked from AI. Messages above stay here for you to read but are no longer sent to the AI.";

impl Chat {
    /// Reply text came for the last message (a tool line in between
    /// doesn't count).
    fn replied(&self) -> bool {
        self.agent_log
            .iter()
            .rev()
            .take_while(|l| !matches!(l, Line::User(_)))
            .any(|l| matches!(l, Line::Assistant(t) if !t.is_empty()))
    }

    /// A tool call's line. A reply with no text yet (its "…") is dropped
    /// first: the text after the tool starts a reply of its own, so the
    /// placeholder would stay above the tool line for good.
    fn push_tool_line(&mut self, line: Line) {
        if let Some(Line::Assistant(t)) = self.agent_log.last() {
            self.voice.tool(t);
        }
        if matches!(self.agent_log.last(), Some(Line::Assistant(t)) if t.is_empty()) {
            self.agent_log.pop();
            self.line_providers.remove(&self.agent_log.len());
        }
        self.agent_log.push(line);
    }

    pub fn new(provider: Provider) -> Self {
        Chat {
            attachments: None,
            file_refusals: Vec::new(),
            agent_log: Vec::new(),
            error_details: Default::default(),
            turn_health: None,
            current_chat: None,
            agent_streaming: false,
            line_providers: Default::default(),
            #[cfg(feature = "openrouter")]
            line_costs: Default::default(),
            #[cfg(feature = "openrouter")]
            turn_notes: Default::default(),
            turn_read_file: false,
            turn_journal_from: 0,
            journal_turn: 0,
            changed_turns: Default::default(),
            #[cfg(feature = "openrouter")]
            made_notes: Vec::new(),
            cut: 0,
            store_cut_seen: 0,
            cut_by: Default::default(),
            web_found: Default::default(),
            web_run: Default::default(),
            chat_saved_hash: chat_fingerprint(&[]),
            agent_session: learning_skills_agent::Session::default(),
            provider,
            ollama_history: Vec::new(),
            history_for: None,
            shown: 0,
            restored: false,
            turn: None,
            child: ChildHandle::default(),
            children: Vec::new(),
            running: None,
            run_is_live: false,
            turns: 0,
            subscribers: Vec::new(),
            voice: crate::spoken::Voice::new(),
            quiz: None,
            phone_turn: false,
            phone_chat_kept: false,
            activity: Activity::Starting,
            steps: HashMap::new(),
            writing: None,
            writing_web: None,
            unlabeled: Default::default(),
            early: Default::default(),
            last_labeled: None,
            tool_event_due: None,
            opened_steps: Default::default(),
            opened_edits: Default::default(),
            line_uids: Vec::new(),
            naming: HashMap::new(),
            stream_breaks: 0,
            stream_saved_at: None,
            #[cfg(test)]
            fake_names: Vec::new(),
            #[cfg(test)]
            fake_runs: Default::default(),
            #[cfg(test)]
            fake_ollama: Default::default(),
            #[cfg(all(test, feature = "openrouter"))]
            fake_openrouter: Default::default(),
            #[cfg(all(test, feature = "openrouter"))]
            openrouter_sent: Vec::new(),
            #[cfg(all(test, feature = "openrouter"))]
            openrouter_made: Vec::new(),
            #[cfg(test)]
            prompts: Vec::new(),
            #[cfg(test)]
            ollama_sent: Vec::new(),
            #[cfg(test)]
            local_calls: None,
        }
    }

    /// A turn is running.
    pub fn busy(&self) -> bool {
        self.agent_streaming
    }

    /// Stop the running turn (ai-control.md §5): its events are no longer
    /// read, `claude` is killed, an Ollama turn makes no more calls (its
    /// channel is closed), and the chat says so. False if none was running.
    pub fn stop(&mut self, cx: &mut Context<Self>) -> bool {
        self.stop_saying(Line::System(STOPPED.into()), cx)
    }

    /// `stop`, with `why` as the chat's last line.
    pub(crate) fn stop_saying(&mut self, why: Line, cx: &mut Context<Self>) -> bool {
        self.voice.stop();
        if !self.busy() {
            return self.end_quiz("Quiz stopped", cx);
        }
        self.turn = None;
        self.child.kill();
        // Whatever it still sends is refused (`mcp_bridge::route_call`),
        // and a question of its still open is closed, kept.
        crate::mcp_bridge::stop_turn(self.journal_turn);
        self.running = None;
        self.mark_running_step_failed();
        self.flush_tool_event();
        if matches!(self.agent_log.last(), Some(Line::Assistant(t)) if t.is_empty()) {
            self.agent_log.pop();
            self.line_providers.remove(&self.agent_log.len());
        }
        self.agent_log.push(why);
        self.finish_reply(cx);
        self.emit(TurnEvent::Done);
        self.end_quiz("Quiz stopped", cx);
        true
    }

    /// Start a spoken quiz on the note `note` (its uid), with `quiz` as
    /// its state: the AI is told the rules (`quiz::start_prompt`).
    pub fn start_quiz(&mut self, quiz: crate::quiz::Quiz, screen: Option<String>, cx: &mut Context<Chat>) -> Result<TurnId, Busy> {
        if self.busy() {
            return Err(Busy);
        }
        let shown = format!("{}\u{201C}{}\u{201D}", crate::quiz::SHOWN, quiz.title);
        let model = crate::quiz::start_prompt(&quiz.title, quiz.length);
        let note = Some(quiz.note.clone());
        self.quiz = Some(quiz);
        self.start_turn(None, shown, model, note, screen, true, cx)
    }

    /// An answer in the quiz: sent, counted, with which one it is.
    pub fn answer_quiz(&mut self, answer: String, screen: Option<String>, cx: &mut Context<Chat>) -> Result<TurnId, Busy> {
        if self.busy() {
            return Err(Busy);
        }
        let Some(q) = &mut self.quiz else { return Err(Busy) };
        q.answers += 1;
        let model = crate::quiz::answer_prompt(&answer, q.answers, q.length);
        let note = Some(q.note.clone());
        self.start_turn(None, answer, model, note, screen, true, cx)
    }

    /// End the quiz, if one is on, with its tally in the chat
    /// ("{why}: 2 got it, …"). Whether one was on.
    pub fn end_quiz(&mut self, why: &str, cx: &mut Context<Self>) -> bool {
        let Some(q) = self.quiz.take() else { return false };
        self.agent_log.push(Line::System(format!("{why}: {}.", q.tally.line())));
        cx.notify();
        true
    }

    /// `study.grade`: how the quiz's answer went, kept on this Mac only.
    pub fn grade(&mut self, question: &str, grade: learning_skills_store::quiz::Grade, cx: &mut Context<Self>) -> Result<String, String> {
        let Some(q) = &mut self.quiz else {
            return Err("No spoken quiz is running; nothing was recorded.".into());
        };
        persistence::record_quiz_result(&q.note, question, grade).map_err(|e| format!("couldn't keep the grade ({e})"))?;
        q.tally.add(grade);
        let said = format!("Recorded. So far: {}.", q.tally.line());
        cx.notify();
        Ok(said)
    }

    /// The turns' events from now on, for a listener with no window.
    // The iPhone relay (to come) is its first user.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn subscribe(&mut self) -> async_channel::Receiver<TurnEvent> {
        let (tx, rx) = async_channel::unbounded();
        self.subscribers.push(tx);
        rx
    }

    /// To every live subscriber; the closed ones are dropped.
    fn emit(&mut self, ev: TurnEvent) {
        self.subscribers.retain(|s| s.try_send(ev.clone()).is_ok());
    }

    /// What windows compare to tell new content came: the number of
    /// lines and the last one's length.
    pub(crate) fn mark(&self) -> (usize, usize) {
        let last = match self.agent_log.last() {
            Some(Line::User(t) | Line::Assistant(t) | Line::System(t) | Line::Error(t)) => t.len(),
            None => 0,
        };
        (self.agent_log.len(), last)
    }

    /// A line in the chat (live mode, dictation, recording).
    pub fn push(&mut self, line: Line, cx: &mut Context<Self>) {
        self.agent_log.push(line);
        cx.notify();
    }

    /// A Claude turn's error, with Copy Details (Claude Code's version
    /// too), in the words its stream's fields call for (`claude_health`).
    fn push_claude_error(&mut self, error: String) {
        let (state, structured) = self.turn_health.take().unwrap_or((crate::claude_health::PanelState::Error, false));
        let shown = crate::claude_health::shown_error(&state, structured, &error, crate::helper_check::last_signed_in());
        self.error_details.insert(self.agent_log.len(), crate::helper_check::claude_details("A Claude turn", &error));
        self.agent_log.push(Line::Error(shown));
    }

    /// An error in the AI panel in plain words; `what` and `error` are what
    /// its "Copy details" copies.
    pub fn push_error(&mut self, plain: &str, what: &str, error: String, cx: &mut Context<Self>) {
        self.error_details.insert(self.agent_log.len(), crate::feedback::details(what, &error));
        self.agent_log.push(Line::Error(plain.to_string()));
        cx.notify();
    }

    /// Send `message` in chat `chat` (`None`: the current one; another
    /// one is switched to first, as opening it does), about the note
    /// `note` (its uid), to the current provider.
    // A window sends with what's on screen (`start_on_screen`); a sender
    // with no window, as the iPhone relay will be, with none.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn start(&mut self, chat: Option<i64>, message: String, note: Option<String>, cx: &mut Context<Chat>) -> Result<TurnId, Busy> {
        self.start_on_screen(chat, message, note, None, false, cx)
    }

    /// `start`, with what's on screen where it was sent
    /// (`Workspace::on_screen`) in Claude's prompt. A `spoken` message's
    /// reply starts out loud (`spoken`).
    pub fn start_on_screen(
        &mut self,
        chat: Option<i64>,
        message: String,
        note: Option<String>,
        screen: Option<String>,
        spoken: bool,
        cx: &mut Context<Chat>,
    ) -> Result<TurnId, Busy> {
        self.start_turn(chat, message.clone(), to_model(&message, spoken), note, screen, spoken, cx)
    }

    /// Whether what's sent next has the body of note `slug` already: it's
    /// the open one, `open`. With Ollama only its history's first message
    /// has that.
    pub(crate) fn has_body(&self, open: Option<&str>, slug: &str) -> bool {
        open == Some(slug) && (self.provider == Provider::Claude || self.ollama_history.is_empty())
    }

    /// `start_on_screen`, about the notes `about` rather than the open one
    /// (`ask_about`): they go along in this one message.
    pub(crate) fn start_about(
        &mut self,
        about: Vec<(PromptNote, Option<String>)>,
        message: String,
        note: Option<String>,
        screen: Option<String>,
        spoken: bool,
        cx: &mut Context<Chat>,
    ) -> Result<TurnId, Busy> {
        let asked: Vec<crate::ask_about::Asked> = about
            .iter()
            .filter_map(|(n, part)| match n {
                PromptNote::Shown { id, slug, title, markdown } => {
                    let body = (part.is_none() && !self.has_body(note.as_deref(), slug)).then_some(markdown.as_str());
                    Some(crate::ask_about::Asked { id: *id, slug, title, body, part: part.as_deref() })
                }
                _ => None,
            })
            .collect();
        if asked.is_empty() {
            // The files he handed over go with it (`chat_files`).
            let (shown, model) = self.with_files(message.clone(), to_model(&message, spoken));
            let started = self.start_turn(None, shown, model, note, screen, spoken, cx);
            if started.is_ok() {
                self.files_sent();
            }
            return started;
        }
        let model = crate::ask_about::for_model(&asked) + &to_model(&message, spoken);
        let titles: Vec<_> = asked
            .iter()
            .map(|a| {
                let t = crate::ask_about::shown_title(a.title);
                if a.part.is_some() { format!("{t} (selection)") } else { t }
            })
            .collect();
        let shown = learning_skills_store::chat::about_line(&titles.join(" \u{00B7} "), &message);
        let (shown, model) = self.with_files(shown, model);
        let started = self.start_turn(None, shown, model, note, screen, spoken, cx);
        if started.is_ok() {
            self.files_sent();
        }
        started
    }

    /// A turn: `shown` in the chat, `model` sent to the provider.
    #[allow(clippy::too_many_arguments)]
    fn start_turn(
        &mut self,
        chat: Option<i64>,
        shown: String,
        model: String,
        note: Option<String>,
        screen: Option<String>,
        spoken: bool,
        cx: &mut Context<Chat>,
    ) -> Result<TurnId, Busy> {
        // No assistant chosen yet: nothing is sent, his text stays; the
        // panel lists them, and Send says why it's dimmed.
        if self.busy() || self.provider == Provider::Nobody {
            return Err(Busy);
        }
        // A new message: the last answer isn't said any further.
        self.voice.stop();
        if spoken {
            self.voice.begin(self.quiz.as_ref().map(|_| learning_skills_core::format::spoken::QUIZ_CHARS));
        }
        let note = note.and_then(|uid| note_for_prompt(&uid, cx));
        if let Some(id) = chat.filter(|id| self.current_chat != Some(*id)) {
            self.save_current_chat(cx);
            self.show_saved(id, note.as_ref());
        }
        // The AI locks' check failed at launch: a chat from before isn't
        // continued, and nothing of it is sent (a new chat is).
        if crate::ai_lock::chat_paused(self.current_chat) {
            self.agent_log.push(Line::Error(crate::ai_lock::READ_RULE_UNSAVED.into()));
            cx.notify();
            return Err(Busy);
        }
        // A cut the store has and this chat hasn't caught (a save that
        // didn't reach the watch on Shared, a lock that came by sync): this
        // chat is cut now, before anything is built for any provider. An
        // unreadable cut reads as all cut.
        if let Some(id) = self.current_chat
            && persistence::chat_cut(id) > self.store_cut_seen
        {
            self.cut_here();
        }
        self.opened_steps.clear();
        self.opened_edits.clear();
        self.agent_log.push(Line::User(shown));
        self.agent_log.push(Line::Assistant(String::new()));
        self.line_providers.insert(self.agent_log.len() - 1, self.provider);
        self.turns += 1;
        self.turn_read_file = false;
        self.new_journal_turn();
        self.run_is_live = false;
        match self.provider {
            Provider::Claude => self.send_via_claude(model, note.as_ref(), screen.as_deref(), cx),
            Provider::Ollama => self.send_via_ollama(model, note.as_ref(), cx),
            #[cfg(feature = "openrouter")]
            Provider::OpenRouter => self.send_via_openrouter(model, note.as_ref(), cx),
            Provider::Local => self.send_via_local(model, note.as_ref(), cx),
            Provider::Nobody => unreachable!("refused above"),
        }
        // The question is on disk from the start, its turn open (not sent
        // yet, 8a): a crash before the reply's end keeps it.
        self.stream_breaks = 0;
        self.stream_saved_at = Some(cx.background_executor().now());
        if self.busy() {
            self.save_current_chat(cx);
        }
        cx.notify();
        Ok(TurnId(self.turns))
    }

    /// A turn id of its own for what's sent next (`start_turn`, and a Live
    /// utterance to Ollama or the AI on this Mac, which has no `start_turn`):
    /// its calls never carry an earlier turn's number, which may be a
    /// stopped one's (`mcp_bridge::stop_turn`).
    pub(crate) fn new_journal_turn(&mut self) {
        self.turn_journal_from = crate::ai_journal::journal().entries.last().map_or(0, |e| e.id);
        self.journal_turn = crate::ai_journal::new_turn();
    }

    /// A Live utterance to Ollama or the AI on this Mac is sent next. The
    /// run before it, if it still answers, is replaced: stopped, so what it
    /// still sends is refused.
    pub(crate) fn begin_live_run(&mut self) {
        if let Some(old) = self.running.take() {
            self.turn = None;
            self.child.kill();
            crate::mcp_bridge::stop_turn(old);
            self.mark_running_step_failed();
        }
        self.new_journal_turn();
        self.run_is_live = true;
    }

    /// A Live utterance's run is under way (`begin_live_run`).
    pub(crate) fn live_run(&self) -> bool {
        self.run_is_live && self.running.is_some()
    }

    /// A handle for a `claude` about to be started, kept until it has
    /// gone (`kill_children_before_quit`).
    pub(crate) fn new_child(&mut self) -> ChildHandle {
        self.children.retain(|c| !c.over());
        let child = ChildHandle::default();
        self.children.push(child.clone());
        child
    }

    /// The app quits: no `claude` this chat started outlives it. One that
    /// hasn't gone on its SIGTERM (now, or at a Stop a moment ago) is
    /// killed here, as the thread that would do it ends with the app.
    pub(crate) fn kill_children_before_quit(&mut self) {
        ChildHandle::kill_all_before_quit(&self.children, quit_wait());
        self.children.retain(|c| !c.over());
    }

    /// The run under way has ended (its own end, never Live's): its reply
    /// is finished.
    fn end_run(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.finish_reply(cx);
    }

    /// What the message just added may be sent with: the lines before it
    /// (it and its empty reply are the last two), from the last lock on.
    fn earlier(&self) -> &[Line] {
        let end = self.agent_log.len().saturating_sub(2);
        &self.agent_log[self.cut.min(end)..end]
    }

    /// Whether a lock cut the chat (`cut_here`).
    pub(crate) fn is_cut(&self) -> bool {
        self.cut > 0
    }

    /// Where the line "no longer sent to the AI" goes (before log line
    /// `.0`; the log's length: at its end) and its words. Drawn from the
    /// cut, never a chat line: not saved, not synced, never sent. One
    /// line, at the latest cut.
    pub(crate) fn cut_line(&self) -> Option<(usize, &'static str)> {
        (self.cut > 0).then(|| {
            let words = match self.cut_by {
                crate::ai_lock::CutBy::Lock => CUT_LINE_LOCK,
                crate::ai_lock::CutBy::Move => CUT_LINE_MOVE,
            };
            (self.cut.min(self.agent_log.len()), words)
        })
    }

    /// Tests: what a relaunch knows of the last cut's kind before it reads
    /// a chat (nothing).
    #[cfg(test)]
    pub(crate) fn forget_cut_by(&mut self) {
        self.cut_by = Default::default();
    }

    /// The chat's lines from the last lock on.
    pub(crate) fn since_the_cut(&self) -> &[Line] {
        &self.agent_log[self.cut.min(self.agent_log.len())..]
    }

    /// A note was locked from AI: this chat may have it, so nothing said
    /// here so far is sent again, by either provider. The saved chats are
    /// cut with the lock itself (`ai_lock::set_in`); this one may not be
    /// saved yet, or have more lines. Call `stop` first.
    pub(crate) fn cut_here(&mut self) {
        // Nor is a chat named from it.
        self.naming.drain().for_each(|(_, n)| n.cancel());
        // A run that ends late may not put its session back.
        self.turn = None;
        // The files go with the chat's memory (ai-read-files.md §5).
        self.drop_files();
        self.ollama_history.clear();
        self.history_for = None;
        self.cut = self.agent_log.len();
        self.cut_by = persistence::cut_by();
        self.web_found.clear();
        // Nothing from before the cut goes: not the notes it made either.
        #[cfg(feature = "openrouter")]
        self.made_notes.clear();
        if let Some(id) = self.current_chat {
            persistence::set_chat_cut(id, self.cut);
            self.store_cut_seen = persistence::chat_cut(id);
        }
    }

    /// The Ollama turn (also live mode's, whose lines are in already).
    pub(crate) fn send_via_ollama(&mut self, msg: String, note: Option<&PromptNote>, cx: &mut Context<Self>) {
        self.web_run = crate::web_pages::Web::Off;
        self.agent_streaming = true;
        self.running = Some(self.journal_turn);
        self.activity = Activity::Starting;
        let (host, model) = crate::settings::ollama_target();
        let asked = (Provider::Ollama, host.clone(), model.clone());
        self.history_from(asked.clone(), note);
        #[cfg(not(test))]
        let rx = {
            let (tx, rx) = async_channel::unbounded::<crate::ollama::OllamaEvent>();
            let mut history = std::mem::take(&mut self.ollama_history);
            let (host, model) = (host.clone(), model.clone());
            let turn = self.journal_turn;
            std::thread::spawn(move || {
                crate::ai_journal::set_caller_turn(Some(turn));
                crate::ollama::run_turn(&msg, &host, &model, &mut history, &tx);
            });
            rx
        };
        // Never a real Ollama in tests.
        #[cfg(test)]
        let rx = {
            self.ollama_sent.push(msg);
            self.fake_ollama.pop_front().unwrap_or_else(|| {
                let (tx, rx) = async_channel::unbounded();
                let _ = tx.send_blocking(crate::ollama::OllamaEvent::Error("no fake Ollama turn queued".into()));
                let _ = tx.send_blocking(crate::ollama::OllamaEvent::Done(Vec::new()));
                rx
            })
        };

        let who = crate::chat_name::Who::Ollama { host, model };
        self.turn = Some(cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let is_done = matches!(ev, crate::ollama::OllamaEvent::Done(_));
                let (who, asked) = (who.clone(), asked.clone());
                let _ = this.update(cx, move |chat, cx| chat.on_http_event(ev, who, asked, cx));
                // Its tool calls were applied as they came (`mcp_bridge`):
                // nothing to read from disk again.
                if is_done {
                    break;
                }
            }
        }));
    }

    /// The OpenRouter turn. Its messages are made afresh each time from the
    /// chat since its cut, never kept between turns: what was said before
    /// a lock is never sent. So earlier turns' tool results aren't sent
    /// again, only what was said. The open note and what's asked about are
    /// as for Ollama (`compose_ollama_prompt`, the locked note withheld).
    #[cfg(feature = "openrouter")]
    pub(crate) fn send_via_openrouter(&mut self, msg: String, note: Option<&PromptNote>, cx: &mut Context<Self>) {
        use crate::openrouter::Event;
        self.web_run = crate::web_pages::Web::Off;
        self.agent_streaming = true;
        self.running = Some(self.journal_turn);
        self.activity = Activity::Starting;
        let mut messages = agent_panel::ollama_history(&crate::app::compose_ollama_prompt(note), &self.earlier_with_notes(), agent_panel::HISTORY_BUDGET);
        messages.push(serde_json::json!({ "role": "user", "content": msg }));
        let made = self.made_notes.clone();
        #[cfg(not(test))]
        let rx = {
            let (tx, rx) = async_channel::unbounded::<Event>();
            let (model, limit, effort, cheapest) = crate::settings::openrouter_choices();
            let turn = self.journal_turn;
            std::thread::spawn(move || {
                crate::ai_journal::set_caller_turn(Some(turn));
                let ask = crate::openrouter::Ask { effort, cheapest, made, ..crate::openrouter::ask_for(&model, limit) };
                crate::openrouter::run_turn(messages, &ask, &tx);
            });
            rx
        };
        // Never the real OpenRouter in tests.
        #[cfg(test)]
        let rx = {
            self.openrouter_sent.push(messages);
            self.openrouter_made.push(made);
            self.fake_openrouter.pop_front().unwrap_or_else(|| {
                let (tx, rx) = async_channel::unbounded();
                let _ = tx.send_blocking(Event::Error("no fake OpenRouter turn queued".into()));
                let _ = tx.send_blocking(Event::Done(Default::default()));
                rx
            })
        };
        self.turn = Some(cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let is_done = matches!(ev, Event::Done(_));
                let _ = this.update(cx, move |chat, cx| {
                    match &ev {
                        Event::Text(_) => chat.activity = Activity::Answering,
                        Event::Done(_) => {}
                        _ if chat.activity == Activity::Starting => chat.activity = Activity::Thinking,
                        _ => {}
                    }
                    match ev {
                        Event::Text(t) => {
                            chat.calls_made();
                            chat.flush_tool_event();
                            chat.emit(TurnEvent::Text(t.clone()));
                            chat.stream_reply(&t, false, Provider::OpenRouter, cx);
                        }
                        Event::ToolCall(name, args) => chat.tool_called(&name, &args, cx),
                        Event::Made(id, title) => chat.made_notes.push((id, title)),
                        Event::Changed(said) => {
                            if let Some(u) = chat.agent_log.iter().rposition(|l| matches!(l, Line::User(_))) {
                                chat.turn_notes.insert(u, said);
                            }
                        }
                        Event::ToolFailed => chat.mark_last_step_failed(),
                        Event::Error(e) => {
                            // From asking the model, never from a step (a
                            // step's error goes back to it in words): the
                            // steps made are done.
                            chat.calls_made();
                            chat.flush_tool_event();
                            chat.emit(TurnEvent::Error(e.clone()));
                            chat.agent_log.push(Line::Error(e));
                        }
                        Event::Done(spent) => {
                            chat.flush_tool_event();
                            chat.add_cost(&spent);
                            chat.end_run(cx);
                            chat.emit(TurnEvent::Done);
                            // No call to name the chat: it keeps the name
                            // from its first message, which costs nothing.
                        }
                    }
                    cx.notify();
                });
                if is_done {
                    break;
                }
            }
        }));
    }

    /// The chat since its cut, as `earlier`, with what each OpenRouter
    /// turn did to notes after it, as the AI's.
    #[cfg(feature = "openrouter")]
    fn earlier_with_notes(&self) -> Vec<Line> {
        let start = self.cut.min(self.agent_log.len().saturating_sub(2));
        let mut out = Vec::new();
        let mut turn: Option<usize> = None;
        let close = |turn: Option<usize>, out: &mut Vec<Line>| {
            if let Some(said) = turn.and_then(|u| self.turn_notes.get(&u)) {
                out.push(Line::Assistant(said.clone()));
            }
        };
        for (i, l) in self.earlier().iter().enumerate() {
            if matches!(l, Line::User(_)) {
                close(turn, &mut out);
                turn = Some(start + i);
            }
            out.push(l.clone());
        }
        close(turn, &mut out);
        out
    }

    /// A finished OpenRouter turn's cost, under its last reply.
    #[cfg(feature = "openrouter")]
    pub(crate) fn add_cost(&mut self, spent: &crate::openrouter::Spent) {
        if spent.tokens_in == 0 && spent.tokens_out == 0 && spent.cost.is_none() {
            return;
        }
        // This turn's reply only (after its message): a turn without one
        // said its cost in its error, never under an earlier reply.
        let from = self.agent_log.iter().rposition(|l| matches!(l, Line::User(_))).map_or(0, |u| u + 1);
        if let Some(i) = self.agent_log[from..].iter().rposition(|l| matches!(l, Line::Assistant(t) if !t.is_empty())) {
            self.line_costs.insert(from + i, format!("{} \u{b7} {}", spent.model, spent.line()));
        }
    }

    /// The history for a turn asked of `asked`: kept if it was built for
    /// the same, otherwise built again. It starts with a short,
    /// tool-focused system prompt (Hermes/Qwen/Gemma skip tools when
    /// handed Claude's long compose_prompt, but obey a terse one), then the
    /// chat's earlier turns since the last lock.
    fn history_from(&mut self, asked: (Provider, String, String), note: Option<&PromptNote>) {
        if self.history_for.as_ref() != Some(&asked) {
            self.ollama_history.clear();
        }
        if self.ollama_history.is_empty() {
            self.ollama_history =
                agent_panel::ollama_history(&crate::app::compose_ollama_prompt(note), self.earlier(), agent_panel::HISTORY_BUDGET);
        }
        self.history_for = Some(asked);
    }

    /// Whom a message would be asked of now, for `provider`.
    fn asked_now(&self) -> Option<(Provider, String, String)> {
        match self.provider {
            Provider::Ollama => {
                let (h, m) = crate::settings::ollama_target();
                Some((Provider::Ollama, h, m))
            }
            Provider::Local => {
                let (h, m) = crate::settings::local_target();
                Some((Provider::Local, h, m))
            }
            Provider::Claude | Provider::Nobody => None,
            // Its messages are made afresh each turn: no history kept.
            #[cfg(feature = "openrouter")]
            Provider::OpenRouter => None,
        }
    }

    /// One event of an Ollama turn or another AI's on this Mac. The
    /// history it hands back is kept only if what's chosen is still
    /// `asked`.
    fn on_http_event(&mut self, ev: crate::ollama::OllamaEvent, who: crate::chat_name::Who, asked: (Provider, String, String), cx: &mut Context<Self>) {
        use crate::ollama::OllamaEvent;
        match &ev {
            OllamaEvent::AssistantText(_) => self.activity = Activity::Answering,
            OllamaEvent::Done(_) => {}
            _ if self.activity == Activity::Starting => self.activity = Activity::Thinking,
            _ => {}
        }
        match ev {
            OllamaEvent::AssistantText(t) => {
                self.calls_made();
                self.flush_tool_event();
                self.emit(TurnEvent::Text(t.clone()));
                self.stream_reply(&t, false, asked.0, cx);
            }
            OllamaEvent::ToolCall(name, args) => self.tool_called(&name, &args, cx),
            OllamaEvent::Error(e) => {
                self.mark_running_step_failed();
                self.flush_tool_event();
                self.emit(TurnEvent::Error(e.clone()));
                self.agent_log.push(Line::Error(e));
            }
            OllamaEvent::ErrorWithDetails(e, raw) => {
                self.mark_running_step_failed();
                self.flush_tool_event();
                self.emit(TurnEvent::Error(e.clone()));
                self.error_details.insert(self.agent_log.len(), crate::feedback::details("An Ollama turn", &raw));
                self.agent_log.push(Line::Error(e));
            }
            OllamaEvent::Done(history) => {
                if self.asked_now().as_ref() == Some(&asked) {
                    self.ollama_history = history;
                } else {
                    self.ollama_history.clear();
                    self.history_for = None;
                }
                self.flush_tool_event();
                // Also the end of its error paths: the turn always sends
                // `Done` after an `Error`.
                self.end_run(cx);
                self.emit(TurnEvent::Done);
                self.name_chat(who, cx);
            }
        }
        cx.notify();
    }

    /// Another AI on this Mac (`local_ai`): one turn, streamed (also
    /// live mode's, whose lines are in already). No web tools.
    pub(crate) fn send_via_local(&mut self, msg: String, note: Option<&PromptNote>, cx: &mut Context<Self>) {
        self.web_run = crate::web_pages::Web::Off;
        self.agent_streaming = true;
        self.running = Some(self.journal_turn);
        self.activity = Activity::Starting;
        let (host, model) = crate::settings::local_target();
        let asked = (Provider::Local, host.clone(), model.clone());
        self.history_from(asked.clone(), note);
        let (tx, rx) = async_channel::unbounded::<crate::local_ai::stream::LocalEvent>();
        let mut history = std::mem::take(&mut self.ollama_history);
        {
            let (host, model) = (host.clone(), model.clone());
            #[cfg(not(test))]
            let dispatch = crate::mcp::dispatch_pub;
            #[cfg(test)]
            let dispatch = {
                let calls = self.local_calls.clone();
                move |name: &str, args: &serde_json::Value| -> Result<String, String> {
                    let calls = calls.as_ref().ok_or("no tools in this test")?;
                    let (reply, rx) = std::sync::mpsc::channel();
                    calls.send(crate::mcp_bridge::Call::new(name, args.clone(), reply)).map_err(|_| "the test is over".to_string())?;
                    let parts = rx.recv_timeout(std::time::Duration::from_secs(10)).map_err(|_| "the test didn't answer".to_string())??;
                    Ok(parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"))
                }
            };
            let turn = self.journal_turn;
            std::thread::spawn(move || {
                crate::ai_journal::set_caller_turn(Some(turn));
                local_turn(&msg, &host, &model, &mut history, dispatch, &tx)
            });
        }
        let who = crate::chat_name::Who::Local { host, model };
        self.turn = Some(cx.spawn(async move |this, cx| {
            use crate::local_ai::stream::LocalEvent;
            use crate::ollama::OllamaEvent;
            loop {
                // Tests: looked for on a timer the test moves, so the turn's
                // own thread never wakes the test's scheduler.
                #[cfg(test)]
                let ev = loop {
                    match rx.try_recv() {
                        Ok(ev) => break Some(ev),
                        Err(async_channel::TryRecvError::Empty) => cx.background_executor().timer(std::time::Duration::from_millis(5)).await,
                        Err(_) => break None,
                    }
                };
                #[cfg(not(test))]
                let ev = rx.recv().await.ok();
                let Some(ev) = ev else { break };
                let is_done = matches!(ev, LocalEvent::Done(_));
                let ev = match ev {
                    LocalEvent::Text(t) => OllamaEvent::AssistantText(t),
                    LocalEvent::ToolCall(n, a) => OllamaEvent::ToolCall(n, a),
                    LocalEvent::Error(e) => OllamaEvent::Error(e),
                    LocalEvent::Done(h) => OllamaEvent::Done(h),
                };
                let (who, asked) = (who.clone(), asked.clone());
                let _ = this.update(cx, move |chat, cx| chat.on_http_event(ev, who, asked, cx));
                if is_done {
                    break;
                }
            }
        }));
    }

    /// Send to Claude Code: `claude -p`, streaming JSON lines back. Every
    /// turn starts afresh, with the chat's earlier turns in the prompt:
    /// Claude Code keeps no copy of the app's chats (claude-no-copy.md), so
    /// there's no session to resume.
    fn send_via_claude(&mut self, msg: String, note: Option<&PromptNote>, screen: Option<&str>, cx: &mut Context<Self>) {
        use crate::app::compose_prompt;
        let web = crate::web_pages::Web::now();
        self.web_run = web;
        let fresh = compose_prompt(
            note,
            screen,
            &msg,
            PromptMode::Fresh { history: agent_panel::conversation_section(self.earlier(), agent_panel::HISTORY_BUDGET), web: web.is_on() },
        );
        self.agent_streaming = true;
        self.running = Some(self.journal_turn);
        self.activity = Activity::Starting;
        // The last turn's `claude` may still be going: it stays reachable.
        self.child = self.new_child();
        #[cfg(test)]
        let rx = {
            // Never the real `claude` in tests.
            self.prompts.push(fresh);
            self.fake_runs.pop_front().unwrap_or_else(|| {
                let (tx, rx) = async_channel::unbounded();
                let _ = tx.send_blocking(RunEvent::Err("no fake run queued".into()));
                let _ = tx.send_blocking(RunEvent::Done);
                rx
            })
        };
        // A scripted turn for recordings (test runs only: `demo_turn`).
        #[cfg(not(test))]
        let rx = if crate::demo_turn::on() {
            crate::demo_turn::play(crate::demo_turn::Target::of(note))
        } else {
            run_claude(crate::claude_bin::find, turn_dir(), Prompts { fresh, turn: Some(self.journal_turn) }, self.child.clone(), web)
        };

        self.turn = Some(cx.spawn(async move |this, cx| {
            // A new message (after a tool call) starts on a new paragraph.
            let mut new_message = false;
            // Done at its `result` line (agent-speed.md, phase 2, part 5).
            let mut finished = false;
            while let Ok(first) = rx.recv().await {
                // With whatever else is waiting: one change, one redraw,
                // however fast the pieces come.
                let batch = waiting(first, &rx);
                let done = batch.iter().any(|ev| matches!(ev, RunEvent::Done));
                // A long text being written into a note changes nothing here.
                let quiet = batch.iter().all(|ev| matches!(ev, RunEvent::Claude(ClaudeEvent::ToolInput(_))));
                let _ = this.update(cx, |chat, cx| {
                    let lines = chat.agent_log.len();
                    for ev in batch {
                        // The first event: thinking, and again after a tool.
                        match &ev {
                            RunEvent::Claude(ClaudeEvent::Delta(_)) => chat.activity = Activity::Answering,
                            RunEvent::Claude(ClaudeEvent::MessageStart) => chat.activity = Activity::Thinking,
                            RunEvent::Done => {}
                            _ if chat.activity == Activity::Starting => chat.activity = Activity::Thinking,
                            _ => {}
                        }
                        match ev {
                            // Nothing is resumed: its session isn't kept.
                            RunEvent::Claude(ClaudeEvent::Session(_)) => {}
                            RunEvent::Claude(ClaudeEvent::MessageStart) => {
                                // Claude goes on once the calls are answered.
                                chat.calls_made();
                                new_message = true;
                            }
                            RunEvent::Claude(ClaudeEvent::Delta(t)) => {
                                chat.line_for_unread_call();
                                chat.flush_tool_event();
                                chat.emit(TurnEvent::Text(t.clone()));
                                chat.stream_reply(&t, std::mem::take(&mut new_message), Provider::Claude, cx);
                            }
                            RunEvent::Claude(ClaudeEvent::ToolUse(name)) => {
                                let short = name.strip_prefix("mcp__learning-skills-app__").unwrap_or(&name).to_string();
                                chat.tool_started(&short);
                            }
                            RunEvent::Claude(ClaudeEvent::WebUse { id, tool }) => {
                                chat.tool_started(&tool);
                                chat.writing_web = Some(id);
                            }
                            RunEvent::Claude(ClaudeEvent::ToolInput(piece)) => chat.tool_input(&piece, cx),
                            RunEvent::Claude(ClaudeEvent::Web(seen)) => {
                                if chat.web_seen(seen) {
                                    // Its calls still waiting change nothing.
                                    crate::mcp_bridge::stop_calls();
                                    chat.stop_saying(Line::Error(crate::web_pages::WENT_AROUND.into()), cx);
                                    return;
                                }
                            }
                            RunEvent::Claude(ClaudeEvent::BlockEnd) => chat.tool_written(cx),
                            RunEvent::Claude(ClaudeEvent::Result { text, is_error, .. }) => {
                                chat.line_for_unread_call();
                                chat.flush_tool_event();
                                if is_error {
                                    chat.mark_running_step_failed();
                                    chat.emit(TurnEvent::Error(text.clone()));
                                    chat.push_claude_error(text);
                                } else if !chat.replied() {
                                    // No deltas came: the result is the reply.
                                    chat.emit(TurnEvent::Text(text.clone()));
                                    chat.append_reply(&text, false, Provider::Claude);
                                }
                                // Done now: the process exits a little later.
                                if !std::mem::replace(&mut finished, true) {
                                    chat.end_run(cx);
                                    chat.emit(TurnEvent::Done);
                                    chat.name_chat(crate::chat_name::Who::Claude, cx);
                                }
                            }
                            RunEvent::Health { state, structured } => chat.turn_health = Some((state, structured)),
                            // After the result too: still shown, and saved.
                            RunEvent::Err(e) => {
                                chat.flush_tool_event();
                                if !finished {
                                    chat.mark_running_step_failed();
                                    chat.emit(TurnEvent::Error(e.clone()));
                                }
                                chat.push_claude_error(e);
                                if finished {
                                    chat.save_current_chat(cx);
                                }
                            }
                            // Also the end of the error paths.
                            RunEvent::Done => {
                                chat.line_for_unread_call();
                                chat.flush_tool_event();
                                if !std::mem::replace(&mut finished, true) {
                                    chat.end_run(cx);
                                    chat.emit(TurnEvent::Done);
                                }
                            }
                        }
                    }
                    if !quiet || chat.agent_log.len() != lines {
                        cx.notify();
                    }
                });
                // Claude has no shell (`claude_bin::only_our_tools`): every
                // change came through the bridge and is applied already.
                if done {
                    break;
                }
            }
        }));
    }

    /// Streamed reply text: onto the reply being written (a new one if a
    /// system line came between), on a new paragraph if `new_paragraph`.
    /// `from` writes it: `provider` may have been switched meanwhile.
    /// Each window decides whether it follows the end (`Workspace`).
    pub(crate) fn append_reply(&mut self, t: &str, new_paragraph: bool, from: Provider) {
        if t.is_empty() {
            return;
        }
        if !matches!(self.agent_log.last(), Some(Line::Assistant(_))) {
            self.agent_log.push(Line::Assistant(String::new()));
            self.line_providers.insert(self.agent_log.len() - 1, from);
        }
        if let Some(Line::Assistant(buf)) = self.agent_log.last_mut() {
            if new_paragraph && !buf.is_empty() {
                buf.push_str("\n\n");
            }
            buf.push_str(t);
            self.voice.text(buf);
        }
    }

    /// Streamed reply text (`append_reply`), saved as it comes: after each
    /// finished paragraph and at least every `SAVE_EVERY` while text keeps
    /// coming, never per token, so a crash keeps what was written. What's
    /// still being written isn't sent (`save_current_chat`, 8a).
    pub(crate) fn stream_reply(&mut self, t: &str, new_paragraph: bool, from: Provider, cx: &mut Context<Self>) {
        self.append_reply(t, new_paragraph, from);
        let breaks = self.paragraphs_ended();
        let now = cx.background_executor().now();
        let due = self.stream_saved_at.is_none_or(|at| now.saturating_duration_since(at) >= SAVE_EVERY);
        if breaks > self.stream_breaks || due {
            self.stream_breaks = breaks;
            self.stream_saved_at = Some(now);
            self.save_current_chat(cx);
        }
    }

    /// The running turn's paragraphs that have ended: each break inside a
    /// reply, and each reply a later one follows.
    fn paragraphs_ended(&self) -> usize {
        let from = self.agent_log.iter().rposition(|l| matches!(l, Line::User(_))).map_or(0, |i| i + 1);
        let replies: Vec<&str> = self.agent_log[from..].iter().filter_map(|l| if let Line::Assistant(t) = l { Some(t.as_str()) } else { None }).collect();
        replies.iter().map(|t| t.matches("\n\n").count()).sum::<usize>() + replies.len().saturating_sub(1)
    }

    /// A reply ended (finished or failed): chats may switch again, and the
    /// chat is saved, once per reply rather than per streamed token.
    /// `tool` (Claude's name has its server in front) is the file reader.
    fn note_file_read(&mut self, tool: &str) {
        if tool.rsplit("__").next() == Some(crate::attachments::TOOL) {
            self.turn_read_file = true;
        }
    }

    /// After a turn that read a file he handed over: the notes it changed,
    /// by title, so a file's influence is never quiet. Once per turn.
    fn name_changed_notes(&mut self, cx: &App) {
        if !std::mem::replace(&mut self.turn_read_file, false) {
            return;
        }
        let shared = crate::shared::get(cx);
        let lib = shared.as_ref().map(|s| &s.read(cx).library);
        let mut seen = Vec::new();
        let mut titles = Vec::new();
        // Only this turn's own calls: not Live's or Neovim's made meanwhile.
        for e in crate::ai_journal::journal().entries.iter().filter(|e| e.id > self.turn_journal_from && e.turn == Some(self.journal_turn)) {
            for t in &e.notes {
                if seen.contains(&t.id) {
                    continue;
                }
                seen.push(t.id);
                let now = lib.as_ref().and_then(|l| l.get(t.id));
                let title = now.or(t.after.as_ref()).or(t.before.as_ref()).map(|d| d.title.text.clone()).unwrap_or_default();
                titles.push(format!("\u{201C}{}\u{201D}", learning_skills_core::links::shown_title(&title)));
            }
        }
        if !titles.is_empty() {
            self.changed_turns.insert(self.agent_log.len(), self.journal_turn);
            self.agent_log.push(Line::System(format!("{CHANGED_IN_TURN}{}.", titles.join(", "))));
        }
    }

    pub(crate) fn finish_reply(&mut self, cx: &mut Context<Self>) {
        // A run of the chat's own is still under way (a typed turn while
        // Live says its reply is over, or is turned off): it isn't
        // finished by anyone else, so it stays shown, and stoppable.
        if self.running.is_some() {
            return;
        }
        self.name_changed_notes(cx);
        let last = match self.agent_log.last() {
            Some(Line::Assistant(t)) => t.as_str(),
            _ => "",
        };
        self.voice.finish(last);
        // Stopped, or its Claude ended, with a search still asked about.
        crate::ai_ask::drop_search();
        self.calls_made();
        // The finished turn's steps close; an earlier turn's stay.
        let asked = self.agent_log.iter().rposition(|l| matches!(l, Line::User(_))).unwrap_or(0);
        self.opened_steps.retain(|&at| at < asked);
        self.opened_edits.retain(|&at| at < asked);
        self.agent_streaming = false;
        self.save_current_chat(cx);
        cx.notify();
    }

    /// For a save (8a): the first line still being written (with a turn
    /// under way: everything after its question), and who answered each
    /// line, as synced chats name them. A question takes its reply's; a
    /// line from before this run, "claude".
    pub(crate) fn sending(&self) -> (Option<usize>, Vec<&'static str>) {
        let open_from = self
            .busy()
            .then(|| self.agent_log.iter().rposition(|l| matches!(l, Line::User(_))).map_or(0, |i| i + 1));
        let name = |p: &Provider| match p {
            Provider::Ollama => "ollama",
            #[cfg(feature = "openrouter")]
            Provider::OpenRouter => "key",
            Provider::Local => "local",
            Provider::Claude | Provider::Nobody => "claude",
        };
        let providers = (0..self.agent_log.len())
            .map(|i| {
                let own = match self.agent_log[i] {
                    Line::User(_) => self.line_providers.get(&(i + 1)),
                    _ => self.line_providers.get(&i),
                };
                own.map_or("claude", name)
            })
            .collect();
        (open_from, providers)
    }

    /// Save `agent_log` as the current chat (a new one if it has none yet)
    /// and refresh `chats`. Skipped when it has no user message, or hasn't
    /// changed since it was saved or loaded.
    pub fn save_current_chat(&mut self, cx: &mut Context<Self>) {
        if !self.agent_log.iter().any(|l| matches!(l, Line::User(_))) {
            return;
        }
        // What's still being written isn't sent (8a): the same lines with a
        // turn under way and after it ended are two saves, so the finished
        // reply always goes.
        let (open_from, providers) = self.sending();
        // A new chat's first turn still open: on disk, but in no list and
        // not sent at all until it ends (`persistence::list_chats`), so no
        // device lists it under its first message mid-answer.
        let first = open_from.is_some() && self.agent_log.iter().filter(|l| matches!(l, Line::User(_))).count() == 1;
        let open_from = if first { Some(0) } else { open_from };
        let hash = chat_fingerprint(&self.agent_log).wrapping_add(open_from.map_or(0, |i| (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        if self.current_chat.is_some() && hash == self.chat_saved_hash {
            return;
        }
        let Some(shared) = crate::shared::get(cx) else { return };
        // A new chat is titled by its first message; a saved one keeps
        // its title (which may be the user's own, from Rename).
        let title = self
            .current_chat
            .and_then(|id| shared.read(cx).chats.iter().find(|c| c.id == id))
            .map(|c| c.title.clone())
            .unwrap_or_else(|| persistence::chat_title(&self.agent_log));
        match persistence::save_chat_lines(self.current_chat, &title, &self.agent_log, &self.line_uids, open_from, &providers) {
            Ok((id, uids)) => {
                self.line_uids = uids;
                self.current_chat = Some(id);
                self.chat_saved_hash = hash;
                // A turn still open is marked, for the next launch to say
                // it was cut off if it never ends (`close_cut_turns`).
                persistence::mark_open_turn(id, open_from.map(|_| providers.last().copied().unwrap_or("claude")), first);
                // A chat cut before it was saved for the first time.
                if self.cut > 0 && self.cut != usize::MAX {
                    persistence::set_chat_cut(id, self.cut);
                    self.store_cut_seen = persistence::chat_cut(id);
                }
                shared.update(cx, |sh, cx| { cx.notify(); sh.chats = persistence::list_chats() });
                cx.notify();
            }
            Err(e) => eprintln!("save chat: {e}"),
        }
    }

    /// Put `lines` in the chat as chat `id` (`None`: a new chat), with
    /// `note` the one open where it was asked for (Ollama's prompt).
    /// Ollama's history belongs to the chat that was showing, so it goes.
    pub(crate) fn show_chat(&mut self, id: Option<i64>, lines: Vec<Line>, note: Option<&PromptNote>) {
        self.voice.stop();
        // Another chat (or a new one): the files were this one's. The
        // same saved chat shown again keeps them.
        if id.is_none() || id != self.current_chat {
            self.drop_files();
        }
        // Another chat: the quiz was this one's.
        self.quiz = None;
        self.chat_saved_hash = chat_fingerprint(&lines);
        self.cut = id.map_or(0, persistence::chat_cut);
        self.store_cut_seen = self.cut;
        self.cut_by = persistence::cut_by();
        self.web_found.clear();
        // Ollama's history is rebuilt from the chat's lines (none for a
        // new chat: it's primed on the first message).
        self.ollama_history = if lines.is_empty() {
            Vec::new()
        } else {
            agent_panel::ollama_history(&crate::app::compose_ollama_prompt(note), &lines[self.cut.min(lines.len())..], agent_panel::HISTORY_BUDGET)
        };
        self.agent_log = lines;
        self.line_uids.clear();
        self.error_details.clear();
        self.changed_turns.clear();
        self.steps.clear();
        self.writing = None;
        self.unlabeled.clear();
        self.early.clear();
        self.last_labeled = None;
        self.tool_event_due = None;
        self.opened_steps.clear();
        self.opened_edits.clear();
        self.current_chat = id;
        self.line_providers.clear();
        #[cfg(feature = "openrouter")]
        self.line_costs.clear();
        #[cfg(feature = "openrouter")]
        self.turn_notes.clear();
        #[cfg(feature = "openrouter")]
        self.made_notes.clear();
        // Every window: new views, and the chat's end.
        self.shown += 1;
    }

    /// Turns started in this window's chat so far.
    pub(crate) fn turns(&self) -> u64 {
        self.turns
    }

    /// The line above the composer while a reply runs.
    pub fn activity_line(&self) -> Option<String> {
        self.agent_streaming.then(|| self.state_words())
    }

    /// The running state in words: the running step's own label
    /// ("Searching for “wgpu shaders”…") once the bridge saw its call,
    /// else the state's.
    pub fn state_words(&self) -> String {
        self.running_step().and_then(|at| self.steps.get(&at)).map(|s| s.live.clone()).unwrap_or_else(|| self.activity.line())
    }

    /// The line of steps at `start` was clicked: open, or closed again.
    pub(crate) fn toggle_edits(&mut self, first: usize) {
        if !self.opened_edits.remove(&first) {
            self.opened_edits.insert(first);
        }
    }

    pub(crate) fn toggle_steps(&mut self, start: usize) {
        if !self.opened_steps.remove(&start) {
            self.opened_steps.insert(start);
        }
    }

    /// The tool line the turn is on, if nothing came after it.
    fn running_step(&self) -> Option<usize> {
        if !self.agent_streaming {
            return None;
        }
        let at = self.agent_log.iter().rposition(|l| !matches!(l, Line::Assistant(t) if t.is_empty()))?;
        crate::live_steps::tool_of(&self.agent_log[at]).map(|_| at)
    }

    /// A tool call starts in the stream. Its line comes with its words, as
    /// soon as its arguments say them (`tool_input`), or at once if the
    /// bridge saw the call first.
    fn tool_started(&mut self, tool: &str) {
        self.note_file_read(tool);
        self.line_for_unread_call();
        // The text is over; what the call does isn't known yet.
        if self.activity == Activity::Answering {
            self.activity = Activity::Thinking;
        }
        if self.early.iter().any(|s| s.tool == tool) {
            self.tool_line(tool);
        } else {
            self.writing = Some((tool.to_string(), Default::default()));
        }
    }

    /// Whether a call is being written that has no line yet.
    pub(crate) fn call_coming(&self) -> bool {
        self.writing.is_some()
    }

    /// A piece of the call's arguments: once the one it's named by is
    /// finished, its line. A note's whole text may come after that.
    fn tool_input(&mut self, piece: &str, cx: &mut Context<Self>) {
        let Some((tool, args)) = &mut self.writing else { return };
        if !args.push(piece) {
            return;
        }
        let so_far = args.so_far();
        if crate::live_steps::naming_arg(tool).is_some_and(|k| so_far[k].is_string()) {
            let tool = std::mem::take(tool);
            self.writing = None;
            self.tool_called(&tool, &so_far, cx);
        }
    }

    /// The call is written: its line, if it hasn't one yet.
    fn tool_written(&mut self, cx: &mut Context<Self>) {
        if let Some((tool, args)) = self.writing.take() {
            self.tool_called(&tool, &args.all(), cx);
        }
    }

    /// A call whose arguments are known, not made yet: its line, in words.
    /// (Claude's stream, Live and Ollama alike.)
    pub(crate) fn tool_called(&mut self, tool: &str, args: &serde_json::Value, cx: &mut Context<Self>) {
        self.note_file_read(tool);
        self.line_for_unread_call();
        self.flush_tool_event();
        let Some(shared) = crate::shared::get(cx) else { return self.tool_line(tool) };
        let access = crate::ai_lock::access().ok();
        let activity = Activity::for_call(tool, args, &shared.read(cx).library, access.as_ref());
        let mut step = crate::live_steps::for_call(tool, args, &activity);
        // The bridge saw it first: made already, with its journal entry.
        let early = self.early.iter().position(|s| s.tool == tool && s.live == step.live).and_then(|i| self.early.remove(i));
        step.waiting = early.is_none();
        step.call = self.writing_web.take().filter(|_| crate::live_steps::is_web(tool));
        if let Some(early) = early {
            step.journal = early.journal;
            if early.missed {
                step.didnt_work(early.why);
            }
        }
        self.push_tool_line(crate::live_steps::stored_line(tool, Some(&step)));
        self.emit(TurnEvent::Tool { name: tool.into(), label: Some(step.live.clone()) });
        self.steps.insert(self.agent_log.len() - 1, step);
        self.activity = activity;
        // A piece of a call's arguments draws nothing by itself.
        cx.notify();
    }

    /// A web tool's call in Live, which gets it whole.
    pub(crate) fn web_called(&mut self, id: String, tool: &str, args: &serde_json::Value, cx: &mut Context<Self>) {
        self.writing_web = Some(id);
        self.tool_called(tool, args, cx);
    }

    /// Something else came before a call's arguments did: its line without
    /// them, for the bridge to label.
    fn line_for_unread_call(&mut self) {
        if let Some((tool, _)) = self.writing.take() {
            self.tool_line(&tool);
        }
    }

    /// The calls asked for are over (Claude goes on, or the turn ended).
    pub(crate) fn calls_made(&mut self) {
        self.line_for_unread_call();
        for s in self.steps.values_mut() {
            s.waiting = false;
        }
    }

    /// A tool line without its arguments, labelled at once if the bridge
    /// saw the call first.
    fn tool_line(&mut self, tool: &str) {
        self.flush_tool_event();
        let early = self.early.iter().position(|s| s.tool == tool).and_then(|i| self.early.remove(i));
        self.push_tool_line(crate::live_steps::stored_line(tool, early.as_ref()));
        let at = self.agent_log.len() - 1;
        match early {
            Some(step) => {
                self.emit(TurnEvent::Tool { name: tool.into(), label: Some(step.live.clone()) });
                self.steps.insert(at, step);
            }
            None => {
                self.unlabeled.push_back(at);
                self.tool_event_due = Some(at);
            }
        }
    }

    /// The bridge has a call. The line that was waiting for it is made now,
    /// its words as they are: the one with the same words, or the oldest of
    /// the same tool. Without one, its words go on the oldest unlabelled
    /// line of the same tool (calls reach the bridge in order), or wait for
    /// it. False if nothing new is said.
    pub(crate) fn label_step(&mut self, step: crate::live_steps::Step) -> bool {
        let of_tool = |s: &crate::live_steps::Step| s.waiting && s.tool == step.tool;
        let same = self.steps.iter().filter(|(_, s)| of_tool(s) && s.live == step.live).map(|(&at, _)| at).min();
        if let Some(at) = same.or_else(|| self.steps.iter().filter(|(_, s)| of_tool(s)).map(|(&at, _)| at).min()) {
            if let Some(s) = self.steps.get_mut(&at) {
                s.waiting = false;
            }
            self.last_labeled = Some(at);
            return false;
        }
        if self.writing.as_ref().is_some_and(|(t, _)| *t == step.tool)
            && let Some((tool, _)) = self.writing.take()
        {
            self.tool_line(&tool);
        }
        let Some(i) = self.unlabeled.iter().position(|&at| crate::live_steps::tool_of(&self.agent_log[at]) == Some(step.tool.as_str())) else {
            self.last_labeled = None;
            self.early.push_back(step);
            return true;
        };
        let at = self.unlabeled.remove(i).unwrap_or_default();
        if self.tool_event_due == Some(at) {
            self.tool_event_due = None;
            self.emit(TurnEvent::Tool { name: step.tool.clone(), label: Some(step.live.clone()) });
        }
        self.steps.insert(at, step);
        self.last_labeled = Some(at);
        true
    }

    /// The journal entry the last labelled call made (an edit's Undo).
    pub(crate) fn step_journal(&mut self, id: u64) {
        match self.last_labeled {
            Some(at) => {
                if let Some(s) = self.steps.get_mut(&at) {
                    s.journal = Some(id);
                }
            }
            None => {
                if let Some(s) = self.early.back_mut() {
                    s.journal = Some(id);
                }
            }
        }
    }

    /// The last labelled call didn't work (the bridge has its result): its
    /// step says so, with why.
    pub(crate) fn step_didnt_work(&mut self, why: crate::live_steps::Why) {
        let step = match self.last_labeled {
            Some(at) => self.steps.get_mut(&at),
            None => self.early.back_mut(),
        };
        if let Some(s) = step {
            s.didnt_work(Some(why));
        }
    }

    /// A tool event still waiting for its label goes now, without one.
    fn flush_tool_event(&mut self) {
        if let Some(at) = self.tool_event_due.take() {
            let name = crate::live_steps::tool_of(&self.agent_log[at]).unwrap_or_default().to_string();
            self.emit(TurnEvent::Tool { name, label: None });
        }
    }

    /// Stopped or failed mid-step: that step is marked, with those asked
    /// for and never made, and its list stays open.
    pub(crate) fn mark_running_step_failed(&mut self) {
        // One still being written was never made: no line.
        self.writing = None;
        for s in self.steps.values_mut().filter(|s| s.waiting) {
            s.waiting = false;
            s.failed = true;
        }
        if let Some(at) = self.running_step() {
            let tool = crate::live_steps::tool_of(&self.agent_log[at]).unwrap_or_default().to_string();
            self.steps
                .entry(at)
                .or_insert_with(|| crate::live_steps::Step { done: crate::live_steps::stored_words(&tool), tool, live: String::new(), ..Default::default() })
                .failed = true;
        }
    }

    /// The last step's tool failed (OpenRouter says so after it ran): its ✕.
    #[cfg(feature = "openrouter")]
    pub(crate) fn mark_last_step_failed(&mut self) {
        let Some(at) = self.agent_log.iter().rposition(|l| crate::live_steps::tool_of(l).is_some()) else { return };
        let tool = crate::live_steps::tool_of(&self.agent_log[at]).unwrap_or_default().to_string();
        let s = self
            .steps
            .entry(at)
            .or_insert_with(|| crate::live_steps::Step { done: crate::live_steps::stored_words(&tool), tool, live: String::new(), ..Default::default() });
        s.waiting = false;
        s.failed = true;
        // "Couldn't …"; the bridge gave the reason, if the call got there.
        s.didnt_work(Some(crate::live_steps::Why::Other));
    }

    /// "New chat": keep the current one, start an empty one. Ignored
    /// while a reply streams (false).
    pub fn new_chat(&mut self, cx: &mut Context<Self>) -> bool {
        if self.agent_streaming {
            return false;
        }
        self.save_current_chat(cx);
        self.show_chat(None, Vec::new(), None);
        cx.notify();
        true
    }

    /// Show saved chat `id`. Ignored while a reply streams (false).
    pub fn open_chat(&mut self, id: i64, note: Option<String>, cx: &mut Context<Self>) -> bool {
        if self.agent_streaming {
            return false;
        }
        if self.current_chat != Some(id) {
            self.save_current_chat(cx);
            let note = note.and_then(|uid| note_for_prompt(&uid, cx));
            self.show_saved(id, note.as_ref());
        }
        cx.notify();
        true
    }

    /// A phone's turn (2b) on its line `line_uid`, which ends saved chat
    /// `id` (`persistence::take_relay_line`): the chat shown without it,
    /// then the turn adds it back under its uid, so the line is in the
    /// chat, and in what's sent, once.
    pub(crate) fn start_phone_line(&mut self, id: i64, line_uid: &str, message: String, note: Option<String>, cx: &mut Context<Self>) -> Result<TurnId, Busy> {
        if self.busy() {
            return Err(Busy);
        }
        self.save_current_chat(cx);
        let before = self.current_chat;
        let (mut lines, mut uids) = persistence::load_chat_with_uids(id);
        if uids.last().and_then(|u| u.as_deref()) == Some(line_uid) {
            lines.pop();
            uids.pop();
        }
        let prompt_note = note.clone().and_then(|uid| note_for_prompt(&uid, cx));
        self.show_chat(Some(id), lines, prompt_note.as_ref());
        self.line_uids = uids;
        // Its uid before the turn starts: the question is saved as it's
        // sent (`start`), under the uid it came with.
        let at = self.agent_log.len();
        self.line_uids.resize(at, None);
        self.line_uids.push(Some(line_uid.to_string()));
        let turn = match self.start(Some(id), message, note, cx) {
            Ok(t) => t,
            // Not started: the panel as it was, from what's saved.
            Err(e) => {
                match before {
                    Some(b) => self.show_saved(b, None),
                    None => self.show_chat(None, Vec::new(), None),
                }
                cx.notify();
                return Err(e);
            }
        };
        Ok(turn)
    }

    /// Show saved chat `id` with its lines' uids (8a's save by uid).
    fn show_saved(&mut self, id: i64, note: Option<&PromptNote>) {
        let (lines, uids) = persistence::load_chat_with_uids(id);
        self.show_chat(Some(id), lines, note);
        self.line_uids = uids;
    }

    /// Put back the session's chat (`id`), about `note`.
    pub(crate) fn restore(&mut self, id: i64, note: Option<String>, cx: &mut Context<Self>) {
        let note = note.and_then(|uid| note_for_prompt(&uid, cx));
        self.show_saved(id, note.as_ref());
        cx.notify();
    }

    /// Delete a saved chat; if it's the one showing, the chat empties.
    /// The open chat can't be deleted while its reply streams.
    pub fn delete_chat(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.current_chat == Some(id) {
            if self.agent_streaming {
                return;
            }
            self.show_chat(None, Vec::new(), None);
        }
        if let Err(e) = persistence::delete_chat(id) {
            eprintln!("delete chat {id}: {e}");
        }
        if let Some(shared) = crate::shared::get(cx) {
            shared.update(cx, |sh, cx| { cx.notify(); sh.chats = persistence::list_chats() });
        }
        cx.notify();
    }

    /// Switch to `to`, named `name`: the HTTP history is cleared so one AI
    /// never gets the other's.
    pub fn switch_to(&mut self, to: Provider, name: &str, cx: &mut Context<Self>) {
        crate::app::switch_provider(&mut self.provider, to, name, &mut self.ollama_history, &mut self.agent_log, self.cut);
        self.history_for = None;
        cx.notify();
    }
}

/// One turn of the AI on this Mac, on its own thread: the model chosen,
/// or the only one it has; the app's tools as for Ollama, through the same
/// checks (`mcp::dispatch_pub`).
fn local_turn(
    msg: &str,
    host: &str,
    model: &str,
    history: &mut Vec<serde_json::Value>,
    dispatch: impl Fn(&str, &serde_json::Value) -> Result<String, String>,
    tx: &async_channel::Sender<crate::local_ai::stream::LocalEvent>,
) {
    use crate::local_ai::stream::{Asking, LocalEvent, Limits, run_turn, tools_from};
    let model = match crate::local_ai::model_to_use(model, &crate::local_ai::models(host).unwrap_or_default()) {
        Some(m) => m,
        None => {
            history.push(serde_json::json!({ "role": "user", "content": msg }));
            let _ = tx.send_blocking(LocalEvent::Error("No model is chosen. Load one in the program, then choose it in Settings \u{2192} AI.".into()));
            let _ = tx.send_blocking(LocalEvent::Done(std::mem::take(history)));
            return;
        }
    };
    let tools = tools_from(crate::mcp::tool_specs_pub());
    let asking = Asking { base: host, model: &model, tools: &tools, limits: Limits::default() };
    run_turn(msg, asking, history, dispatch, tx);
}

/// `first` and every event already waiting after it, in order.
pub(crate) fn waiting<T>(first: T, rx: &async_channel::Receiver<T>) -> Vec<T> {
    let mut all = vec![first];
    while let Ok(ev) = rx.try_recv() {
        all.push(ev);
    }
    all
}

/// A typed turn's working folder: the app's own, empty one
/// (`claude_bin::run_folder`).
pub(crate) fn turn_dir() -> std::path::PathBuf {
    crate::claude_bin::run_folder()
}

/// How a typed turn starts Claude Code: one prompt, streamed back, with
/// only the app's own tools (`claude_bin::only_our_tools`).
pub(crate) fn claude_command(claude: &std::path::Path, prompt: &str, mcp_config: &std::path::Path, dir: &std::path::Path, web: crate::web_pages::Web) -> std::process::Command {
    let mut cmd = std::process::Command::new(claude);
    cmd.arg("-p")
        .arg(prompt)
        .args(["--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        // Claude Code keeps no copy of the turn (claude-no-copy.md).
        .arg("--no-session-persistence")
        .current_dir(dir)
        // `claude -p` reads a stdin that isn't a terminal before it starts.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::claude_bin::only_our_tools(&mut cmd, mcp_config, web);
    cmd
}

/// What a run is sent: the prompt, with the chat's earlier turns.
pub(crate) struct Prompts {
    pub(crate) fresh: String,
    /// The panel's chat turn they're for: its calls carry it.
    pub(crate) turn: Option<u64>,
}

/// Start `claude` on its own thread, with the prompt.
/// (Tests give their own `find`: never the real `claude`.)
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn run_claude(
    find: impl FnOnce() -> Option<std::path::PathBuf> + Send + 'static,
    dir: std::path::PathBuf,
    Prompts { fresh, turn }: Prompts,
    child_handle: ChildHandle,
    web: crate::web_pages::Web,
) -> async_channel::Receiver<RunEvent> {
    let (tx, rx) = async_channel::unbounded::<RunEvent>();
    let mcp_config = persistence::mcp_config_path();
    std::thread::spawn(move || {
        use std::io::{BufRead, Read};
        // From the Dock the PATH has no ~/.local/bin: look where a shell would.
        let Some(claude) = find() else {
            let _ = tx.send_blocking(RunEvent::Err(crate::claude_bin::not_found_message()));
            let _ = tx.send_blocking(RunEvent::Done);
            return;
        };
        // The one run.
        let run = |prompt: &str| {
            let mut cmd = claude_command(&claude, prompt, &mcp_config, &dir, web);
            // Its calls come back through its MCP server with the turn.
            if let Some(t) = turn {
                crate::mcp_bridge::for_turn(&mut cmd, t);
            }
            let _ = std::fs::create_dir_all(&dir);
            crate::timing::mark("claude.spawn");
            let mut child = match child_handle.start(&mut cmd) {
                // Stopped before it started: nothing is sent.
                None => return,
                Some(Ok(c)) => c,
                Some(Err(e)) => {
                    let _ = tx.send_blocking(RunEvent::Err(format!("Couldn't start Claude Code ({}): {e}", claude.display())));
                    return;
                }
            };
            // Drained alongside stdout, so a full pipe can't stall it.
            let stderr = child.stderr.take().map(|mut e| {
                std::thread::spawn(move || {
                    let mut s = String::new();
                    let _ = e.read_to_string(&mut s);
                    s
                })
            });
            let mut got_result = false;
            // What the stream's fields say (claude-bare-ready.md).
            let mut health = crate::claude_health::Health::default();
            let mut stopped = false;
            let health_event = |h: &crate::claude_health::Health| RunEvent::Health { state: h.state(), structured: h.structured() };
            if let Some(out) = child.stdout.take() {
                let mut first = true;
                for line in std::io::BufReader::new(out).lines() {
                    if std::mem::take(&mut first) {
                        crate::timing::mark("claude.first_line");
                    }
                    let Ok(line) = line else { break };
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                        health.see(&v);
                        // Init says our server won't load: not a turn without the tools.
                        if health.stop_now() {
                            let _ = tx.send_blocking(health_event(&health));
                            let _ = tx.send_blocking(RunEvent::Err(crate::claude_health::TOOLS_DIDNT_LOAD.into()));
                            stopped = true;
                            break;
                        }
                    }
                    let Some(ev) = agent_panel::parse_stream_line(&line) else { continue };
                    if matches!(ev, ClaudeEvent::Result { .. }) {
                        if tx.send_blocking(health_event(&health)).is_err() {
                            break;
                        }
                        got_result = true;
                    }
                    if tx.send_blocking(RunEvent::Claude(ev)).is_err() {
                        break;
                    }
                }
            }
            if stopped {
                let _ = child.kill();
                let _ = child_handle.wait(&mut child);
                return;
            }
            let status = child_handle.wait(&mut child);
            let ok = status.as_ref().is_ok_and(|s| s.success());
            if !ok && !got_result {
                let err = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
                let err = err.trim();
                let _ = tx.send_blocking(health_event(&health));
                let _ = tx.send_blocking(RunEvent::Err(if err.is_empty() {
                    "`claude` exited without a reply".into()
                } else {
                    format!("claude: {err}")
                }));
            }
        };
        run(&fresh);
        let _ = tx.send_blocking(RunEvent::Done);
    });
    rx
}

/// The chat's line after `stop`.
pub const STOPPED: &str = "Stopped by you.";
/// Under a turn that never ended: the app quit (crashed, killed) while it
/// was answering (`persistence::close_cut_turns`).
pub const CUT_OFF: &str = "Cut off when Robora quit unexpectedly.";
/// A reply streaming without a paragraph's end is saved this often.
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// After a turn that read a file he handed over and changed notes:
/// before their titles.
pub const CHANGED_IN_TURN: &str = "Changed in this turn: ";

/// How long a stopped `claude` has to exit after SIGTERM before it gets
/// SIGKILL. It usually goes within a few tenths of a second; two seconds
/// lets a slow one close its connections, and is short enough that nothing
/// is seen to go on after Stop. (What it sends meanwhile is refused:
/// `mcp_bridge::stop_turn`.)
pub(crate) const KILL_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// The same when the app quits, waited for on the quitting thread: short
/// enough not to be noticed, and nothing is left running once the app has
/// gone.
pub(crate) const QUIT_WAIT: std::time::Duration = std::time::Duration::from_millis(250);
/// `QUIT_WAIT`; a test of a `claude` that does go on SIGTERM gives it
/// longer, so a busy machine doesn't turn its exit into a kill.
pub(crate) fn quit_wait() -> std::time::Duration {
    #[cfg(test)]
    if let Some(wait) = TEST_QUIT_WAIT.with(|w| w.get()) {
        return wait;
    }
    QUIT_WAIT
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_QUIT_WAIT: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

/// How often a child is looked at while it's waited for.
const REAP_EVERY: std::time::Duration = std::time::Duration::from_millis(10);

/// One run's `claude`: its process id while it runs, set as it's started
/// and cleared as it's reaped, under one lock (`wait`), so `kill` never
/// signals a process that isn't ours any more. Each run has its own:
/// killed before its process started, it never starts.
#[derive(Clone, Default)]
pub(crate) struct ChildHandle(std::sync::Arc<std::sync::Mutex<Running>>);

#[derive(Default)]
struct Running {
    pid: Option<u32>,
    killed: bool,
    /// A child was started here (and, with no `pid`, has gone).
    started: bool,
    /// Tests: the signals sent, in order.
    #[cfg(test)]
    sent: Vec<i32>,
}

impl Running {
    /// `sig` to the child, if it's still ours: started and not reaped yet.
    /// Whether there was one.
    fn signal(&mut self, sig: i32) -> bool {
        let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) else { return false };
        // SAFETY: a plain signal to a process id. `pid` is a child we
        // started and haven't reaped: it's cleared under this lock by the
        // same call that reaps it (`ChildHandle::reap`), so the id can't
        // have gone to another process.
        unsafe {
            libc::kill(pid, sig);
        }
        #[cfg(test)]
        self.sent.push(sig);
        true
    }
}

impl ChildHandle {
    fn lock(&self) -> std::sync::MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts `cmd`, unless it was killed already (`None`). Held while it
    /// starts, so a `kill` comes before it (nothing starts) or after it
    /// (it's signalled), never between. The child is then waited for
    /// through `wait` or `reap`, never on its own: that's what keeps a
    /// signal from following its reaping.
    pub(crate) fn start(&self, cmd: &mut std::process::Command) -> Option<std::io::Result<std::process::Child>> {
        let mut g = self.lock();
        if g.killed {
            return None;
        }
        Some(cmd.spawn().inspect(|c| {
            g.pid = Some(c.id());
            g.started = true;
        }))
    }

    /// `pid` has exited: forgotten.
    pub(crate) fn clear(&self, pid: u32) {
        let mut g = self.lock();
        if g.pid == Some(pid) {
            g.pid = None;
        }
    }

    pub(crate) fn killed(&self) -> bool {
        self.lock().killed
    }

    /// Whether `child` (started here) has exited: reaped and forgotten in
    /// one step under the lock, so no signal can follow its reaping.
    pub(crate) fn reap(&self, child: &mut std::process::Child) -> std::io::Result<Option<std::process::ExitStatus>> {
        let mut g = self.lock();
        let status = child.try_wait()?;
        if status.is_some() && g.pid == Some(child.id()) {
            g.pid = None;
        }
        Ok(status)
    }

    /// Waits for `child` (started here) to exit, as `reap` does it: the
    /// only way its run waits for it, so `kill` is never late.
    pub(crate) fn wait(&self, child: &mut std::process::Child) -> std::io::Result<std::process::ExitStatus> {
        loop {
            match self.reap(child) {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => std::thread::sleep(REAP_EVERY),
                Err(e) => {
                    self.clear(child.id());
                    return Err(e);
                }
            }
        }
    }

    /// Whether a child started here hasn't been reaped yet.
    fn running(&self) -> bool {
        self.lock().pid.is_some()
    }

    /// Nothing runs here and nothing will: its child has gone, or it was
    /// killed before one started.
    pub(crate) fn over(&self) -> bool {
        let g = self.lock();
        g.pid.is_none() && (g.started || g.killed)
    }

    /// Stop: SIGTERM to the running child, if there is one, and none
    /// starts after it; SIGKILL after `KILL_WAIT` if it's still there. Its
    /// MCP server (`--mcp-server`) exits when its stdin closes, which
    /// either end of `claude` does.
    pub(crate) fn kill(&self) {
        self.kill_within(KILL_WAIT);
    }

    /// `kill`, with `wait` between the two signals. The wait is on a thread
    /// of its own, which ends as soon as the child has been reaped.
    pub(crate) fn kill_within(&self, wait: std::time::Duration) {
        let mut g = self.lock();
        let first = !std::mem::replace(&mut g.killed, true);
        if !first || !g.signal(libc::SIGTERM) {
            return;
        }
        drop(g);
        let me = self.clone();
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + wait;
            while me.running() {
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    me.lock().signal(libc::SIGKILL);
                    return;
                }
                std::thread::sleep(left.min(REAP_EVERY * 5));
            }
        });
    }

    /// The app quits: as `kill` for each of `all`, but waited for here (at
    /// most `wait` for all of them together), as no thread outlives the
    /// app. One that hasn't started yet never does. Back at once when
    /// nothing runs.
    pub(crate) fn kill_all_before_quit(all: &[ChildHandle], wait: std::time::Duration) {
        for h in all {
            let mut g = h.lock();
            // Stopped a moment ago: it has had its SIGTERM.
            if !std::mem::replace(&mut g.killed, true) {
                g.signal(libc::SIGTERM);
            }
        }
        let until = std::time::Instant::now() + wait;
        while all.iter().any(ChildHandle::running) {
            if std::time::Instant::now() >= until {
                for h in all {
                    h.lock().signal(libc::SIGKILL);
                }
                return;
            }
            std::thread::sleep(REAP_EVERY);
        }
    }

    /// `kill_all_before_quit`, for this one.
    #[cfg(test)]
    pub(crate) fn kill_before_quit(&self, wait: std::time::Duration) {
        Self::kill_all_before_quit(std::slice::from_ref(self), wait);
    }

    /// Tests: the signals sent, in order.
    #[cfg(test)]
    pub(crate) fn signals(&self) -> Vec<i32> {
        self.lock().sent.clone()
    }
}

/// A hash of a chat's lines, to tell whether it changed since it was saved.
pub(crate) fn chat_fingerprint(lines: &[Line]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for l in lines {
        let (kind, text) = match l {
            Line::User(t) => (0u8, t),
            Line::Assistant(t) => (1, t),
            Line::System(t) => (2, t),
            Line::Error(t) => (3, t),
        };
        kind.hash(&mut h);
        text.hash(&mut h);
    }
    h.finish()
}

#[cfg(test)]
#[path = "chat_sync_save_tests.rs"]
mod chat_sync_save_tests;

#[cfg(test)]
#[path = "stream_batch_tests.rs"]
mod stream_batch_tests;

#[cfg(test)]
#[path = "reply_streams_tests.rs"]
mod reply_streams_tests;

#[cfg(test)]
#[path = "done_at_result_tests.rs"]
mod done_at_result_tests;

#[cfg(test)]
#[path = "no_copy_tests.rs"]
mod no_copy_tests;

#[cfg(test)]
#[path = "reply_label_tests.rs"]
mod reply_label_tests;

#[cfg(all(test, feature = "openrouter"))]
#[path = "openrouter_chat_tests.rs"]
mod openrouter_chat_tests;
