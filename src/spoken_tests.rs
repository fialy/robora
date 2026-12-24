//! Spoken replies, in a whole `Workspace` on a temporary library, with
//! fake `claude` runs and a recorder in place of the voice (nothing is
//! heard in tests).

use super::*;
use crate::agent_panel::ClaudeEvent;
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::format::spoken::THE_REST;

#[test]
fn spoken_means_dictated_and_sent_as_it_was_or_nearly() {
    assert!(is_spoken(Some("what is a b-tree"), "what is a b-tree"));
    assert!(is_spoken(Some("what is a b-tree"), "  what is a b-tree \n"), "spaces around don't count");
    assert!(is_spoken(Some("what is a b-tre"), "What is a b-tree?"), "three characters fixed");
    assert!(!is_spoken(Some("what is a b-tre"), "What is a B-tree?!"), "four is an edit");
    assert!(!is_spoken(Some("what is a b-tree"), "explain sorting"), "something else was typed");
    assert!(!is_spoken(None, "what is a b-tree"), "typed");
    assert!(!is_spoken(Some(""), ""), "nothing");
    assert!(is_spoken(Some("café 你好"), "Café 你好!"), "characters, not bytes");
}

/// What every window test holds: the look, a temporary data folder (never
/// the real library), and the AI's turn.
fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("spoken-{name}"))
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    crate::persistence::write_meta(crate::settings::SPEAK_REPLIES_KEY, "1");
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// Send `text`, as dictated (`dictated`: what the mic heard) or typed
/// (None), to a faked `claude`: what's sent on the channel is what it
/// reads.
fn send(ws: &Entity<Workspace>, cx: &mut VisualTestContext, text: &str, dictated: Option<&str>) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.dictated = dictated.map(str::to_string);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

fn delta(tx: &async_channel::Sender<RunEvent>, cx: &mut VisualTestContext, t: &str) {
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(t.into()))).unwrap();
    cx.run_until_parked();
}

fn done(tx: &async_channel::Sender<RunEvent>, cx: &mut VisualTestContext) {
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
}

fn heard(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).voice.heard.borrow().clone())
}

fn clear(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.chat.read(cx).voice.heard.borrow_mut().clear());
}

fn last_prompt(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap_or_default())
}

#[gpui::test]
fn a_spoken_question_hears_its_answer_start_as_it_streams(cx: &mut TestAppContext) {
    let _guard = guard("a_spoken_question_hears_");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "what is a b-tree", Some("what is a b-tree"));
    assert!(last_prompt(&ws, cx).contains(SPOKEN_HINT), "asked for a short answer first");
    delta(&tx, cx, "A B-tree is a balanced tree. It");
    assert_eq!(heard(&ws, cx), ["say en: A B-tree is a balanced tree."], "the first sentence, before the reply is done");
    delta(&tx, cx, " keeps keys sorted.\n\nIn detail: more here.");
    done(&tx, cx);
    assert_eq!(heard(&ws, cx), ["say en: A B-tree is a balanced tree.", "say en: It keeps keys sorted.", &format!("say en: {THE_REST}")]);
    // The panel has all of it; the log has the message as asked.
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(matches!(&log[..], [.., crate::agent_panel::Line::User(u), crate::agent_panel::Line::Assistant(a)] if u == "what is a b-tree" && a.ends_with("more here.")));
}

#[gpui::test]
fn a_typed_or_edited_question_gets_text_only(cx: &mut TestAppContext) {
    let _guard = guard("a_typed_or_edited_questi");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "what is a b-tree", None);
    assert!(!last_prompt(&ws, cx).contains(SPOKEN_HINT));
    delta(&tx, cx, "A B-tree is a tree. Yes.");
    done(&tx, cx);
    assert!(heard(&ws, cx).is_empty(), "typed");
    let tx = send(&ws, cx, "what is a red-black tree then", Some("what is a b-tree"));
    delta(&tx, cx, "A tree. Yes.");
    done(&tx, cx);
    assert!(heard(&ws, cx).is_empty(), "dictated, then edited");
    // Dictated, one letter fixed: spoken.
    let tx = send(&ws, cx, "what is a b-tree", Some("what is a b-tre"));
    delta(&tx, cx, "A tree.");
    done(&tx, cx);
    assert_eq!(heard(&ws, cx), ["say en: A tree."]);
}

#[gpui::test]
fn the_setting_turns_it_off(cx: &mut TestAppContext) {
    let _guard = guard("the_setting_turns_it_off");
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::settings::SPEAK_REPLIES_KEY, "0");
    let tx = send(&ws, cx, "what is a b-tree", Some("what is a b-tree"));
    assert!(!last_prompt(&ws, cx).contains(SPOKEN_HINT));
    delta(&tx, cx, "A tree. Yes.");
    done(&tx, cx);
    assert!(heard(&ws, cx).is_empty());
}

#[gpui::test]
fn stopping_the_ai_stops_the_voice(cx: &mut TestAppContext) {
    let _guard = guard("stopping_the_ai_stops_th");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "what is a b-tree", Some("what is a b-tree"));
    delta(&tx, cx, "A B-tree is a tree. It is");
    ws.update(cx, |ws, cx| ws.stop_ai(cx));
    cx.run_until_parked();
    let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(" balanced. And more.".into())));
    let _ = tx.send_blocking(RunEvent::Done);
    cx.run_until_parked();
    assert_eq!(heard(&ws, cx), ["say en: A B-tree is a tree.", "stop"], "nothing more after the stop");
}

/// The reply has come, but its start is still being said: Esc stops it.
#[gpui::test]
fn esc_stops_it_after_the_reply_came(cx: &mut TestAppContext) {
    let _guard = guard("esc_stops_it_after_the_r");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "what is a b-tree", Some("what is a b-tree"));
    delta(&tx, cx, "A B-tree is a tree.");
    done(&tx, cx);
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    ws.update_in(cx, |ws, window, cx| ws.stop_ai_on_escape(window, cx));
    assert_eq!(heard(&ws, cx), ["say en: A B-tree is a tree.", "stop"]);
}

#[gpui::test]
fn the_mic_a_new_message_and_another_chat_stop_it(cx: &mut TestAppContext) {
    let _guard = guard("the_mic_a_new_message_an");
    let (ws, cx) = open(cx);
    // The mic, pressed while it speaks (barge-in).
    let tx = send(&ws, cx, "first", Some("first"));
    delta(&tx, cx, "One sentence. Two");
    ws.update(cx, |ws, cx| ws.stop_speaking(cx));
    assert_eq!(heard(&ws, cx), ["say en: One sentence.", "stop"]);
    done(&tx, cx);
    clear(&ws, cx);
    // A new message, while the last answer is still being said.
    let tx = send(&ws, cx, "second", Some("second"));
    delta(&tx, cx, "Short.");
    done(&tx, cx);
    let tx = send(&ws, cx, "third", None);
    assert_eq!(heard(&ws, cx), ["say en: Short.", "stop"]);
    done(&tx, cx);
    clear(&ws, cx);
    // Another chat.
    let tx = send(&ws, cx, "fourth", Some("fourth"));
    delta(&tx, cx, "Said.");
    done(&tx, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.new_chat(cx)));
    assert_eq!(heard(&ws, cx), ["say en: Said.", "stop"]);
}

#[gpui::test]
fn a_tool_call_starts_the_answer_over_and_tool_lines_are_never_said(cx: &mut TestAppContext) {
    let _guard = guard("a_tool_call_starts_the_a");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "find my b-tree note", Some("find my b-tree note"));
    delta(&tx, cx, "Let me look.");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__search".into()))).unwrap();
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart)).unwrap();
    delta(&tx, cx, "Found it: B-trees.");
    done(&tx, cx);
    assert_eq!(heard(&ws, cx), ["say en: Let me look.", "say en: Found it: B-trees."]);
}

#[gpui::test]
fn it_speaks_in_the_reply_s_language(cx: &mut TestAppContext) {
    let _guard = guard("it_speaks_in_the_reply_s");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "wat is een b-boom", Some("wat is een b-boom"));
    delta(&tx, cx, "Een B-boom is een boom. Hij is gebalanceerd.\n\nMeer.");
    done(&tx, cx);
    // The language is the first sentence's, the closing line's too.
    assert_eq!(heard(&ws, cx), ["say nl: Een B-boom is een boom.", "say nl: Hij is gebalanceerd.", "say nl: De rest staat in het paneel."]);
}

/// A language the closing line isn't written in: it's said in English.
#[gpui::test]
fn the_closing_line_falls_back_to_english(cx: &mut TestAppContext) {
    let _guard = guard("closing-english");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx, "qu'est-ce qu'un arbre b", Some("qu'est-ce qu'un arbre b"));
    delta(&tx, cx, "Un arbre B est un arbre.\n\nPlus.");
    done(&tx, cx);
    assert_eq!(heard(&ws, cx), ["say fr: Un arbre B est un arbre.", &format!("say en: {THE_REST}")]);
}

/// Ollama gets the short-answer line too: both providers send
/// `to_model`'s text.
#[test]
fn ollama_is_asked_for_a_short_answer_too() {
    assert_eq!(crate::chat::to_model("what is a b-tree", true), format!("what is a b-tree\n\n{SPOKEN_HINT}"));
    assert_eq!(crate::chat::to_model("what is a b-tree", false), "what is a b-tree");
}
