//! Push-to-talk and the local voice commands (ai-control-voice.md,
//! step 4). Hold ⌥Space in the app and talk; let go and what you said
//! goes where Settings, AI says (`Target`): to the AI, as a spoken message,
//! or into the note at the cursor, as typed text. An utterance that's
//! wholly one of `PHRASES` runs that command here instead, with no AI and
//! no trust check (`run_command` with `By::User`).
//!
//! A mic that's on is always shown: the pill near the caret (`pill`).

use crate::app::Workspace;

/// Where push-to-talk goes. The composer's mic always talks to the AI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    Ai,
    Note,
}

impl Target {
    pub fn to_meta(self) -> &'static str {
        match self {
            Target::Ai => "ai",
            Target::Note => "note",
        }
    }

    pub fn from_meta(v: Option<&str>) -> Self {
        if v == Some("note") { Target::Note } else { Target::Ai }
    }
}

/// Where push-to-talk goes, as saved.
pub const TARGET_KEY: &str = "voice.ptt_target";

pub fn target() -> Target {
    Target::from_meta(crate::persistence::read_meta(TARGET_KEY).as_deref())
}

/// The phrases (English and Dutch), the command each runs, and the
/// notice shown when it does.
pub const PHRASES: &[(&str, &str, &str)] = &[
    ("new note", "note.new", "New note"),
    ("nieuwe notitie", "note.new", "New note"),
    ("next tab", "tab.next", "Next tab"),
    ("volgende tab", "tab.next", "Next tab"),
    ("previous tab", "tab.previous", "Previous tab"),
    ("vorige tab", "tab.previous", "Previous tab"),
    ("close tab", "tab.close", "Tab closed"),
    ("tab sluiten", "tab.close", "Tab closed"),
    ("go back", "nav.back", "Back"),
    ("terug", "nav.back", "Back"),
    ("stop", "ai.stop", "Stopped"),
    ("stoppen", "ai.stop", "Stopped"),
    ("search", "search.open", "Search"),
    ("zoeken", "search.open", "Search"),
    ("quiz me", "study.quiz_voice", "Quiz me out loud"),
    ("overhoor me", "study.quiz_voice", "Quiz me out loud"),
];

/// Undo, in dictate mode only: people fix dictation that way.
pub const UNDO_PHRASES: &[&str] = &["undo", "ongedaan maken"];

/// What an utterance is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// A command to run here, and its notice.
    Command { id: &'static str, notice: &'static str },
    /// Undo in the note (dictate mode).
    Undo,
    /// Words: to the AI or into the note.
    Text(String),
    Nothing,
}

/// `s` lowercased, with only letters, digits and single spaces: how a
/// whole utterance is compared with a phrase.
pub fn plain(s: &str) -> String {
    let kept: String = s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What `utterance` is, said with push-to-talk going to `target`: a
/// phrase only when it's the whole utterance.
pub fn heard(utterance: &str, target: Target) -> Heard {
    let p = plain(utterance);
    if p.is_empty() {
        return Heard::Nothing;
    }
    if target == Target::Note && UNDO_PHRASES.contains(&p.as_str()) {
        return Heard::Undo;
    }
    match PHRASES.iter().find(|(phrase, _, _)| *phrase == p) {
        Some(&(_, id, notice)) => Heard::Command { id, notice },
        None => Heard::Text(utterance.trim().to_string()),
    }
}

/// How long after ⌥Space is let go the recognizer's last words are
/// waited for, before what was heard so far is used.
pub const LAST_WORDS: std::time::Duration = std::time::Duration::from_millis(1500);

/// Push-to-talk, in a window.
#[derive(Default)]
pub struct Ptt {
    pub(crate) on: bool,
    pub(crate) target: Target,
    /// What's been heard so far (shown in the pill).
    pub(crate) text: String,
    /// ⌥Space was let go: the recognizer's last words end it.
    released: bool,
    rec: Option<learning_skills_speech::Recognizer>,
}

impl Workspace {
    /// ⌥Space held: the mic opens (a repeat while it's held does nothing).
    pub(crate) fn push_to_talk(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if self.ptt.on {
            return;
        }
        // You talk: it stops talking; a quiz's mic gives way.
        self.stop_speaking(cx);
        self.quiz_ear.close();
        self.ptt = Ptt { on: true, target: target(), ..Ptt::default() };
        #[cfg(not(test))]
        self.ptt_open_mic(window, cx);
        #[cfg(test)]
        let _ = window;
        cx.notify();
    }

    /// The mic itself: words heard so far go in the pill; its last ones
    /// after the key is let go end it.
    #[cfg(not(test))]
    fn ptt_open_mic(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let (rec, rx) = match self.listen(cx) {
            Ok(pair) => pair,
            Err(e) => {
                self.ptt = Ptt::default();
                self.chat.update(cx, |c, cx| c.push_error(&e.plain, "Push-to-talk", e.details, cx));
                return;
            }
        };
        self.ptt.rec = Some(rec);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(t) = rx.recv().await {
                let go = this
                    .update_in(cx, |ws, window, cx| {
                        if !ws.ptt.on {
                            return false;
                        }
                        let error = t.text.starts_with("(recognition error:");
                        if !error {
                            ws.ptt.text = t.text.clone();
                        }
                        if t.is_final {
                            ws.ptt.rec = None;
                            if ws.ptt.released {
                                let heard = std::mem::take(&mut ws.ptt.text);
                                ws.ptt_heard(heard, window, cx);
                            }
                            cx.notify();
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
    }

    /// A key let go: Space ends push-to-talk.
    pub(crate) fn push_to_talk_released(&mut self, key: &str, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if !self.ptt.on || self.ptt.released || key != "space" {
            return;
        }
        self.ptt.released = true;
        match &self.ptt.rec {
            // The recognizer's last words end it, or after `LAST_WORDS`
            // what was heard so far.
            Some(rec) => {
                rec.stop();
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(LAST_WORDS).await;
                    let _ = this.update_in(cx, |ws, window, cx| {
                        if ws.ptt.on && ws.ptt.released {
                            let heard = std::mem::take(&mut ws.ptt.text);
                            ws.ptt_heard(heard, window, cx);
                        }
                    });
                })
                .detach();
            }
            // Ended already (or the tests' stand-in): now.
            None => {
                let heard = std::mem::take(&mut self.ptt.text);
                self.ptt_heard(heard, window, cx);
            }
        }
        cx.notify();
    }

    /// Push-to-talk ended with `utterance`: a command runs, or the words
    /// go to the AI or the note.
    pub(crate) fn ptt_heard(&mut self, utterance: String, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let target = self.ptt.target;
        self.ptt = Ptt::default();
        cx.notify();
        match heard(&utterance, target) {
            Heard::Nothing => {}
            Heard::Command { id, notice } => {
                let _ = self.run_command(id, &serde_json::Value::Null, crate::app::commands::By::User, window, cx);
                self.editor.update(cx, |ed, cx| ed.show_notice(notice.into(), cx));
            }
            Heard::Undo => self.editor.update(cx, |ed, cx| ed.undo_dictated(cx)),
            Heard::Text(t) => match target {
                Target::Ai => {
                    if !self.agent_open {
                        self.toggle_agent(window, cx);
                    }
                    self.set_agent_text(&t, cx);
                    self.dictated = Some(t);
                    self.send_agent_message(window, cx);
                }
                Target::Note => {
                    if !self.editor.update(cx, |ed, cx| ed.insert_dictated(&t, cx)) {
                        self.editor.update(cx, |ed, cx| ed.show_notice("Put the cursor in the note where the words should go.".into(), cx));
                    }
                }
            },
        }
    }
}

/// What the pill says, while a mic is on: None when none is.
pub(crate) fn pill_label(ws: &Workspace, _cx: &gpui::App) -> Option<String> {
    let what = if ws.ptt.on {
        match ws.ptt.target {
            Target::Note => "Dictating\u{2026}",
            Target::Ai => "Listening for the assistant\u{2026}",
        }
    } else if ws.quiz_ear.on {
        "Listening for your answer\u{2026}"
    } else if ws.dictation.is_some() {
        "Listening\u{2026}"
    } else {
        return None;
    };
    // What's been heard, its last 60 characters.
    let heard = ws.ptt.text.trim();
    let tail: String = {
        let n = heard.chars().count();
        heard.chars().skip(n.saturating_sub(60)).collect()
    };
    Some(if tail.is_empty() { what.to_string() } else { format!("{what} {tail}") })
}

/// The pill shown while a mic is on (push-to-talk, the quiz, the
/// composer's mic): near the caret, or at the window's foot.
pub(crate) fn pill(ws: &Workspace, cx: &mut gpui::Context<Workspace>) -> Option<gpui::AnyElement> {
    use crate::design::color;
    use gpui::*;
    let label = pill_label(ws, cx)?;
    // The toasts' ground; its own round shape and size stay, a live mark.
    let body = crate::design::toast_ground(div().id("mic-pill"))
        .debug_selector(|| "mic-pill".into())
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(4.))
        .max_w(px(420.))
        .rounded(px(999.))
        .text_size(px(crate::design::shape::ui_small()))
        .text_color(color::foreground())
        .child(div().size(px(8.)).rounded(px(4.)).bg(color::destructive()))
        .child(label);
    // Near the caret when there is one; else at the window's foot.
    let el = match ws.editor.read(cx).caret_bounds() {
        Some(at) => deferred(anchored().position(point(at.origin.x, at.origin.y + at.size.height + px(6.))).snap_to_window_with_margin(px(8.)).child(body))
            .with_priority(2)
            .into_any_element(),
        None => div().absolute().bottom(px(24.)).left_0().right_0().flex().justify_center().child(body).into_any_element(),
    };
    Some(el)
}

#[cfg(test)]
#[path = "voice_commands_tests.rs"]
mod tests;
