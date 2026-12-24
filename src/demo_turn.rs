//! `LSKILLS_DEMO_TURN=1`: a scripted AI turn, for recording the AI
//! panel's motions and live steps. Two searches, a read, an edit, then
//! the answer streamed in, played in place of Claude Code. No network and
//! no model: the steps call the app's own tools in-process
//! (`mcp_bridge::in_app`), so the edit goes through the journal and its
//! Undo is real. So it's on only in a test run (`sandbox`, its own
//! library) with the variable set to "1": never a plain debug run, which
//! opens the real library, and never a release one.

use crate::agent_panel::ClaudeEvent;
use crate::chat::RunEvent;
use serde_json::{Value, json};
use std::time::Duration;

/// The variable that turns it on.
pub const VAR: &str = "LSKILLS_DEMO_TURN";

/// What the scripted edit adds to the note.
pub const EDIT: &str = "SYNC TEST: a line from the demo turn (Undo takes it back).";

/// The answer, streamed a word at a time.
pub const ANSWER: &str = "Here is what I found. I read the note and added one line at its end; Undo takes it back.";

/// Whether this run plays the demo turn.
pub fn on() -> bool {
    allowed(std::env::var(VAR).ok().as_deref(), crate::sandbox::on())
}

/// The variable set to "1" or "auto", in a test run (`sandbox`) only: the
/// edit lands in its own library. (Stricter than `main::no_activate`,
/// which a plain debug build also honours.)
pub fn allowed(var: Option<&str>, sandbox: bool) -> bool {
    matches!(var, Some("1" | "auto")) && sandbox
}

/// "auto": the demo is also sent once by itself, a second after the
/// window opens, so a frame-time run needs no hands. Only where it may
/// play at all, so the message it sends is always the demo's, never a
/// real model's.
pub fn auto_sends(var: Option<&str>, sandbox: bool) -> bool {
    var == Some("auto") && allowed(var, sandbox)
}

/// What the automatic run sends.
pub const AUTO_MESSAGE: &str = "SYNC TEST: the demo turn, sent by itself";

/// Sends the demo once, a second after launch, when this run asks for it.
pub fn send_after_launch(ws: &gpui::Entity<crate::app::Workspace>, window: &mut gpui::Window, cx: &mut gpui::App) {
    if !auto_sends(std::env::var(VAR).ok().as_deref(), crate::sandbox::on()) {
        return;
    }
    let ws = ws.downgrade();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = ws.update_in(cx, |ws, window, cx| {
                ws.agent_open = true;
                ws.set_agent_text(AUTO_MESSAGE, cx);
                ws.send_agent_message(window, cx);
                cx.notify();
            });
        })
        .detach();
}

/// The note the turn is about: the open one, if the AI may see it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub slug: String,
    pub title: String,
}

impl Target {
    pub fn of(note: Option<&crate::app::PromptNote>) -> Option<Target> {
        match note {
            Some(crate::ai_lock::OpenNote::Shown { slug, title, .. }) => Some(Target { slug: slug.clone(), title: title.clone() }),
            _ => None,
        }
    }
}

/// The two searches' queries: the open note's first two title words,
/// else two common ones.
pub fn queries(t: Option<&Target>) -> [String; 2] {
    let words: Vec<&str> = t.map(|t| t.title.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).collect()).unwrap_or_default();
    [words.first().copied().unwrap_or("notes").to_string(), words.get(1).copied().unwrap_or("ideas").to_string()]
}

/// The first hit's slug in a search's result (its text is JSON).
pub fn first_slug(result: &[Value]) -> Option<String> {
    result.iter().find_map(|item| {
        let hits: Value = serde_json::from_str(item.get("text")?.as_str()?).ok()?;
        Some(hits.get(0)?.get("slug")?.as_str()?.to_string())
    })
}

/// Play the turn on a thread of its own; its events as a run's. (Tests
/// never start a real run: `play_with`.)
#[cfg_attr(test, allow(dead_code))]
pub fn play(target: Option<Target>) -> async_channel::Receiver<RunEvent> {
    play_with(target, |tool, args| crate::mcp_bridge::in_app(tool, args).and_then(Result::ok), 1)
}

/// `play`, with the tools' calls made by `call` and every pause times
/// `scale` (tests: a fake and 0).
fn play_with(target: Option<Target>, call: impl Fn(&str, &Value) -> Option<Vec<Value>> + Send + 'static, scale: u64) -> async_channel::Receiver<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let pause = |ms: u64| std::thread::sleep(Duration::from_millis(ms * scale));
        // One step, as Claude makes one: the stream says the tool and its
        // arguments (which name the step), then the call reaches the app,
        // and it runs a while.
        let step = |tool: &str, args: Value| {
            let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse(format!("mcp__learning-skills-app__{tool}"))));
            let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolInput(args.to_string())));
            let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::BlockEnd));
            pause(300);
            let r = call(tool, &args);
            pause(1200);
            r
        };
        pause(600);
        let [q1, q2] = queries(target.as_ref());
        let hits = step("search", json!({ "query": q1 }));
        step("search", json!({ "query": q2 }));
        let slug = target.map(|t| t.slug).or_else(|| hits.as_deref().and_then(first_slug));
        if let Some(slug) = slug {
            step("read_note", json!({ "id_or_slug": slug }));
            step("append_to_note", json!({ "id_or_slug": slug, "markdown": EDIT }));
        }
        let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart));
        for (i, w) in ANSWER.split(' ').enumerate() {
            let piece = if i == 0 { w.to_string() } else { format!(" {w}") };
            let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(piece)));
            pause(70);
        }
        let _ = tx.send_blocking(RunEvent::Done);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a test run plays it: a plain debug run (`cargo run`) opens
    /// the real library, so it never does, and nor does a release one.
    #[test]
    fn only_a_test_run_plays_it() {
        assert!(allowed(Some("1"), true), "a test run");
        assert!(!allowed(Some("1"), false), "not a test run: debug or release alike");
        for var in [None, Some("0"), Some(""), Some("yes")] {
            assert!(!allowed(var, true), "{var:?}");
        }
    }

    /// "auto" plays the demo and sends it by itself, in a test run only;
    /// anywhere else it does neither, so it can never reach a real model.
    #[test]
    fn auto_sends_the_demo_in_a_test_run_only() {
        assert!(allowed(Some("auto"), true) && auto_sends(Some("auto"), true), "a test run: the demo, sent by itself");
        assert!(!allowed(Some("auto"), false) && !auto_sends(Some("auto"), false), "outside a test run: nothing");
        // "1" plays it when he sends; nothing sends by itself.
        assert!(allowed(Some("1"), true) && !auto_sends(Some("1"), true));
        for var in [None, Some("0"), Some(""), Some("AUTO"), Some("auto ")] {
            assert!(!auto_sends(var, true), "{var:?}");
        }
        // Whatever sends by itself plays the demo: the send never starts Claude Code.
        for var in [Some("auto"), Some("1"), None, Some("x")] {
            for sandbox in [true, false] {
                assert!(!auto_sends(var, sandbox) || allowed(var, sandbox), "{var:?} {sandbox}");
            }
        }
    }

    /// This very build (a debug one) outside a test run: off, set or not.
    #[test]
    fn a_debug_build_without_the_sandbox_marker_ignores_it() {
        assert!(cfg!(debug_assertions));
        crate::sandbox::set_test_on(false);
        assert!(!crate::sandbox::on());
        assert!(!allowed(Some("1"), crate::sandbox::on()));
        assert!(!on());
    }

    #[test]
    fn the_queries_come_from_the_open_notes_title() {
        let t = Target { slug: "s".into(), title: "GPU — shader basics".into() };
        assert_eq!(queries(Some(&t)), ["GPU", "shader"]);
        assert_eq!(queries(None), ["notes", "ideas"]);
        let one = Target { slug: "s".into(), title: "Shaders".into() };
        assert_eq!(queries(Some(&one)), ["Shaders", "ideas"]);
    }

    #[test]
    fn the_first_hits_slug() {
        let r = vec![json!({ "type": "text", "text": "[{\"id\":1,\"slug\":\"abc\",\"title\":\"T\"},{\"slug\":\"d\"}]" })];
        assert_eq!(first_slug(&r).as_deref(), Some("abc"));
        assert_eq!(first_slug(&[json!({ "type": "text", "text": "[]" })]), None);
        assert_eq!(first_slug(&[]), None);
    }

    fn events(rx: async_channel::Receiver<RunEvent>) -> Vec<String> {
        std::iter::from_fn(|| rx.recv_blocking().ok())
            .filter(|e| !matches!(e, RunEvent::Claude(ClaudeEvent::ToolInput(_) | ClaudeEvent::BlockEnd)))
            .map(|e| match e {
                RunEvent::Claude(ClaudeEvent::ToolUse(t)) => format!("tool {}", t.trim_start_matches("mcp__learning-skills-app__")),
                RunEvent::Claude(ClaudeEvent::MessageStart) => "start".into(),
                RunEvent::Claude(ClaudeEvent::Delta(_)) => "text".into(),
                RunEvent::Done => "done".into(),
                _ => "other".into(),
            })
            .collect()
    }

    /// Two searches, a read, an edit of the first hit through the app's
    /// tools, then the answer: in that order, and nothing else.
    #[test]
    fn the_turn_plays_its_steps_in_order_through_the_tools() {
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = calls.clone();
        let rx = play_with(
            None,
            move |tool, args| {
                seen.lock().unwrap().push((tool.to_string(), args.clone()));
                (tool == "search").then(|| vec![json!({ "type": "text", "text": "[{\"slug\":\"hit\"}]" })])
            },
            0,
        );
        let got = events(rx);
        let words = ANSWER.split(' ').count();
        let mut want: Vec<String> = ["tool search", "tool search", "tool read_note", "tool append_to_note", "start"].map(String::from).to_vec();
        want.extend(std::iter::repeat_n("text".to_string(), words));
        want.push("done".into());
        assert_eq!(got, want);
        let calls = calls.lock().unwrap();
        assert_eq!(calls.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["search", "search", "read_note", "append_to_note"]);
        assert_eq!(calls[0].1["query"], "notes");
        assert_eq!(calls[3].1, json!({ "id_or_slug": "hit", "markdown": EDIT }), "the edit goes to the first hit");
    }

    /// Nothing to edit (no hit, no open note): the searches, then the
    /// answer.
    #[test]
    fn with_no_note_it_only_searches() {
        let got = events(play_with(None, |_, _| None, 0));
        assert_eq!(&got[..3], ["tool search", "tool search", "start"]);
    }

    #[test]
    fn the_open_note_is_the_target_unless_locked() {
        let shown = crate::ai_lock::OpenNote::Shown { id: learning_skills_core::DocId(1), slug: "s".into(), title: "T".into(), markdown: String::new() };
        assert_eq!(Target::of(Some(&shown)), Some(Target { slug: "s".into(), title: "T".into() }));
        assert_eq!(Target::of(Some(&crate::ai_lock::OpenNote::Locked)), None);
        assert_eq!(Target::of(None), None);
    }

    #[test]
    fn the_edit_and_answer_are_marked_as_tests() {
        assert!(EDIT.starts_with("SYNC TEST"));
        assert!(!ANSWER.is_empty());
    }
}
