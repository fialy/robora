//! The assistant asks before it deletes (or, at "Ask each time", before
//! any change): `docs/design/ai-control.md` §3. A call that needs a yes is
//! parked here with its reply; the AI panel shows the question as a card
//! with two buttons; the answer (or no answer in time) sends the reply.
//!
//! There's one chat for the whole app (`docs/design/windows.md` §5), so
//! there's one question at a time for the whole app: every window's AI
//! panel draws the same card, and answering in one clears it in all.

use gpui::{AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, px};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use crate::design::{color, shape};

pub const KEPT: &str = "The user kept it; nothing was changed.";
pub const NO_ANSWER: &str = "The user didn't answer; nothing was changed.";
/// Within the bridge's 60 s, so the reply gets back to the AI.
pub const ANSWER_WAIT: Duration = Duration::from_secs(50);

pub type Reply = mpsc::Sender<Result<Vec<Value>, String>>;

/// The parked call.
pub struct Pending {
    pub id: u64,
    pub tool: String,
    pub args: Value,
    pub question: String,
    reply: Reply,
    /// The turn of the call parked: a yes's change carries it.
    turn: Option<u64>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);
/// Redraws every window when the question comes or goes, from whichever
/// thread that happens on (`init`); true when a question came.
static REDRAW: Mutex<Option<async_channel::Sender<bool>>> = Mutex::new(None);

/// At launch: a task on the main thread that redraws every window each
/// time the question changes, so the card shows (and goes) at once, not
/// at the next mouse move. A new question never brings the app forward,
/// takes the focus or opens anything: if the app isn't in front, its Dock
/// icon bounces once.
pub fn init(cx: &mut App) {
    let (tx, rx) = async_channel::unbounded::<bool>();
    *REDRAW.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    cx.spawn(async move |cx| {
        while let Ok(came) = rx.recv().await {
            cx.update(|cx| {
                cx.refresh_windows();
                if came && let Some(w) = cx.windows().first() {
                    // Once, informational; nothing when a window is key.
                    let _ = w.update(cx, |_, window, _| window.request_attention());
                }
            });
        }
    })
    .detach();
}

fn redraw(came: bool) {
    if let Some(tx) = REDRAW.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.try_send(came);
    }
}

/// A tool's reply that isn't an error: the user's answer.
fn said(text: &str) -> Vec<Value> {
    vec![serde_json::json!({ "type": "text", "text": text })]
}

fn pending() -> std::sync::MutexGuard<'static, Option<Pending>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A question is open.
pub fn asking() -> bool {
    pending().is_some()
}

/// The open question, for the card: (its id, the words, whether it's a
/// delete).
pub fn question() -> Option<(u64, String, bool)> {
    pending().as_ref().map(|p| (p.id, p.question.clone(), p.tool == "delete_note"))
}

/// Park a call until the user answers; its id. One already open (the
/// bridge doesn't let a second through): the new one waits, refused.
pub fn park(tool: &str, args: Value, question: String, reply: Reply) -> Option<u64> {
    let mut p = pending();
    if p.is_some() {
        let _ = reply.send(Err(crate::mcp::WAITING.into()));
        return None;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    *p = Some(Pending { id, tool: tool.into(), args, question, reply, turn: crate::ai_journal::applying_turn() });
    drop(p);
    redraw(true);
    Some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    Keep,
    TimedOut,
    /// The reply that asked is over, or may not go on (a search).
    Over,
}

/// Answer question `id`: on yes, `apply` does the call (checked again
/// there: a note may have been locked meanwhile) and its result goes
/// back; otherwise nothing is done. False if `id` isn't the open one any
/// more (answered already, or timed out).
pub fn settle(id: u64, answer: Answer, apply: impl FnOnce(&str, &Value) -> Result<Vec<Value>, String>) -> bool {
    let p = {
        let mut p = pending();
        if p.as_ref().is_none_or(|p| p.id != id) {
            return false;
        }
        p.take().expect("checked")
    };
    redraw(false);
    // Keeping it, or not answering, is the user's answer, not a failure.
    let search = p.tool == crate::web_pages::TOOL;
    let _turn = crate::ai_journal::Applying::new(p.turn);
    // Its turn was stopped while the card was open (it's closed then,
    // `close_for_turn`; this is for a yes on its way): nothing is done.
    let stopped = answer == Answer::Yes && p.turn.is_some_and(crate::mcp_bridge::turn_stopped);
    let res = match answer {
        Answer::Yes if stopped => Err(crate::mcp_bridge::STOPPED.into()),
        Answer::Yes => apply(&p.tool, &p.args),
        no if search => Ok(crate::web_pages::no_search(no)),
        Answer::Keep => Ok(said(KEPT)),
        Answer::TimedOut | Answer::Over => Ok(said(NO_ANSWER)),
    };
    // Kept: in the activity list (a yes is there as the change it made).
    if answer != Answer::Yes || stopped {
        let how = match answer {
            Answer::Yes => "stopped, so it wasn't made",
            Answer::Keep if search => "you said no",
            Answer::TimedOut if search => "no answer, so it wasn't made",
            Answer::Over => "stopped, so it wasn't made",
            Answer::Keep => "you kept it",
            _ => "no answer, so it was kept",
        };
        let what = if search { &p.question } else { first_sentence(&p.question) };
        crate::ai_journal::keep(crate::ai_journal::Entry::note(format!("Asked: {what} \u{2014} {how}")), true);
    }
    let _ = p.reply.send(res);
    true
}

/// Turn `turn` was stopped: a question of its still open is closed, kept
/// (nothing done), on the Mac's card and the phone's.
pub(crate) fn close_for_turn(turn: u64) {
    // A search stopped is "stopped, so it wasn't made", not his "no".
    let open = pending().as_ref().filter(|p| p.turn == Some(turn)).map(|p| (p.id, p.tool == crate::web_pages::TOOL));
    if let Some((id, search)) = open {
        let answer = if search { Answer::Over } else { Answer::Keep };
        settle(id, answer, |_, _| unreachable!("only a yes applies"));
    }
}

/// A question's first sentence ("Delete “Old”?"), without what follows
/// ("This can't be undone.").
fn first_sentence(q: &str) -> &str {
    match q.find(['?', '.']) {
        Some(i) => &q[..=i],
        None => q,
    }
}

/// What the card needs from the view it's in: the app's `Workspace`, or a
/// host in a test.
pub trait AskHost: Sized + 'static {
    /// Apply the call the user said yes to.
    fn apply_answered(&mut self, tool: &str, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Vec<Value>, String>;
}

impl AskHost for crate::app::Workspace {
    fn apply_answered(&mut self, tool: &str, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Vec<Value>, String> {
        // Where a yes is applied, whoever settled it: never for a stopped
        // turn (`settle` holds the question's turn while this runs).
        if crate::ai_journal::applying_turn().is_some_and(crate::mcp_bridge::turn_stopped) {
            return Err(crate::mcp_bridge::STOPPED.into());
        }
        if tool == crate::web_pages::TOOL {
            return Ok(self.chat.read(cx).search_allowed(args));
        }
        match self.apply_call(tool, args, crate::mcp::Asked::Yes, window, cx)? {
            crate::mcp::Outcome::Done(parts) => Ok(parts),
            crate::mcp::Outcome::Ask(_) => Err("It couldn't be confirmed; nothing was changed.".into()),
        }
    }
}

/// Answer from a click (every window redraws: each shows the card).
fn answer<H: AskHost>(h: &mut H, id: u64, a: Answer, window: &mut Window, cx: &mut Context<H>) {
    settle(id, a, |tool, args| h.apply_answered(tool, args, window, cx));
    cx.refresh_windows();
}

/// Waited too long: the call is kept (not done).
pub fn time_out(id: u64) {
    settle(id, Answer::TimedOut, |_, _| unreachable!("only a yes applies"));
}

/// A question about a web search is open.
pub fn searching() -> bool {
    pending().as_ref().is_some_and(|p| p.tool == crate::web_pages::TOOL)
}

/// The search he's asked about isn't made, whatever he answers later.
pub fn drop_search() {
    let id = pending().as_ref().filter(|p| p.tool == crate::web_pages::TOOL).map(|p| p.id);
    if let Some(id) = id {
        settle(id, Answer::Over, |_, _| unreachable!("only a yes applies"));
    }
}

/// The card's two buttons' kinds: (the no, the yes). A permission
/// question keeps both choices plain, as macOS's own prompts do: a
/// brand-filled Allow next to an outlined Keep would nudge him to say yes
/// to the AI changing his note. Only a delete is marked, in red.
pub(crate) fn kinds(delete: bool) -> (crate::design::button::Kind, crate::design::button::Kind) {
    use crate::design::button::Kind;
    (Kind::Secondary, if delete { Kind::Destructive } else { Kind::Secondary })
}

/// The card above the AI panel's composer, while a question is open.
pub fn card<H: AskHost>(cx: &mut Context<H>) -> Option<AnyElement> {
    let (id, q, delete) = question()?;
    let (no, yes) = if searching() { ("Don't Search", "Search") } else { ("Keep", if delete { "Delete" } else { "Allow" }) };
    let (no_kind, yes_kind) = kinds(delete);
    let button = |sel: &'static str, label: &'static str, strong: bool| {
        crate::design::button::button(sel, label, if strong { yes_kind } else { no_kind }, true)
    };
    Some(
        div()
            .debug_selector(|| "ai-ask-card".into())
            .mx(px(12.))
            .mb(px(8.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(shape::radius()))
            .border_1()
            .border_color(color::border())
            .bg(color::card())
            .child(div().text_size(px(shape::ui_text())).text_color(color::foreground()).child(q))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("ai-ask-keep", no, false).on_click(cx.listener(move |h: &mut H, _, window, cx| answer(h, id, Answer::Keep, window, cx))))
                    .child(
                        button("ai-ask-yes", yes, true)
                            .on_click(cx.listener(move |h: &mut H, _, window, cx| answer(h, id, Answer::Yes, window, cx))),
                    ),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
pub(crate) mod tests;
