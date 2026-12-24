//! The spoken quiz (ai-control-voice.md, step 3): the AI asks about the
//! open note and its child notes out loud, one short question at a time;
//! you answer out loud, hands-free; it grades each answer (`study.grade`,
//! kept on this Mac only), says how you did, and asks the next.
//!
//! - Started by you only (`study.quiz_voice`): the mic opens by itself
//!   only inside a quiz you started.
//! - Half-duplex: the mic is closed while the AI speaks, so it never hears
//!   itself, even on the Mac's speakers.
//! - It ends after the set number of answers (Settings › AI), when your
//!   whole answer is a stop phrase ("stop", "klaar"…), with ⌘. or Esc,
//!   or after three silences in a row.
//! - The tally shows in the AI panel only.

use crate::app::Workspace;
use learning_skills_core::DocId;
use learning_skills_store::quiz::Grade;

/// How a quiz's first line starts in the chat; the note's title follows.
pub const SHOWN: &str = "Quiz me out loud on ";

/// Said as the whole answer, they end the quiz (English and Dutch).
pub const STOP_PHRASES: &[&str] = &["stop", "that's enough", "klaar", "stoppen", "genoeg", "ophouden"];

/// A pause this long after the last words heard ends the answer.
pub const ANSWER_PAUSE: std::time::Duration = std::time::Duration::from_millis(1500);

/// How often the quiz looks whether it's your turn.
pub const TICK: std::time::Duration = std::time::Duration::from_millis(250);

/// This many silences in a row ("No speech detected") end the quiz.
// Used by the real mic only (tests stand in for it).
#[cfg_attr(test, allow(dead_code))]
pub const MAX_SILENCES: u8 = 3;

const NO_NOTE: &str = "Open a note to be quizzed on it.";
/// Why a locked note gets no quiz.
pub const LOCKED: &str = "This note is locked from AI";

/// The open note `id` is locked from the assistant (or what it may see
/// can't be read, which counts as locked).
pub(crate) fn locked(id: DocId) -> bool {
    crate::ai_lock::access().map_or(true, |a| !a.visible(id))
}

/// Whether `answer`, as a whole (case, spaces and punctuation aside), is a
/// stop phrase: "Stop." ends the quiz, "the bus stop" is an answer.
pub fn is_stop_phrase(answer: &str) -> bool {
    let plain = |s: &str| -> String {
        let kept: String = s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect();
        kept.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let a = plain(answer);
    !a.is_empty() && STOP_PHRASES.iter().any(|p| plain(p) == a)
}

/// The answers so far, as graded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub got_it: usize,
    pub partly: usize,
    pub missed: usize,
}

impl Tally {
    pub fn add(&mut self, g: Grade) {
        match g {
            Grade::GotIt => self.got_it += 1,
            Grade::Partly => self.partly += 1,
            Grade::Missed => self.missed += 1,
        }
    }

    /// "2 got it, 1 partly, 0 missed".
    pub fn line(&self) -> String {
        format!("{} got it, {} partly, {} missed", self.got_it, self.partly, self.missed)
    }
}

/// A quiz under way, in the one chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Quiz {
    /// The note's uid (its slug) and title.
    pub note: String,
    pub title: String,
    /// How many questions; None: until you stop.
    pub length: Option<usize>,
    /// Answers sent so far.
    pub answers: usize,
    pub tally: Tally,
}

impl Quiz {
    pub fn new(note: String, title: String, length: Option<usize>) -> Quiz {
        Quiz { note, title, length, answers: 0, tally: Tally::default() }
    }

    /// The last answer has been given.
    pub fn done(&self) -> bool {
        self.length.is_some_and(|n| self.answers >= n)
    }
}

/// The message that starts a quiz, as the model gets it.
pub fn start_prompt(title: &str, length: Option<usize>) -> String {
    let how_many = match length {
        Some(n) => format!("Ask {n} questions in all; after grading the last answer, give a one-line summary and ask nothing more."),
        None => "Keep asking until I say stop.".to_string(),
    };
    format!(
        "Quiz me out loud on the note \u{201C}{title}\u{201D} (the open note) and its child notes, not linked notes. \
         Ask one short question at a time, then stop and wait for my spoken answer. \
         After each answer: first call run_command with id study.grade and args {{\"question\": the question, \"result\": \"got_it\", \"partly\" or \"missed\"}}; \
         then say in one short sentence how I did, with a one-line explanation if I missed something; then ask the next question. \
         {how_many} Everything you write is read aloud: plain short sentences, no lists, tables, code or headings."
    )
}

/// An answer, as the model gets it: which one it is, and what to do.
pub fn answer_prompt(answer: &str, n: usize, length: Option<usize>) -> String {
    let what = match length {
        Some(len) if n >= len => format!("That was answer {n} of {len}, the last: grade it with study.grade, say how I did, then give a one-line summary of the quiz and ask nothing more."),
        Some(len) => format!("That was answer {n} of {len}: grade it with study.grade, say how I did, then ask the next question."),
        None => format!("That was answer {n}: grade it with study.grade, say how I did, then ask the next question."),
    };
    format!("{answer}\n\n({what})")
}

/// The window's ear in a quiz: listening for your answer or not.
#[derive(Default)]
pub struct Ear {
    pub(crate) on: bool,
    rec: Option<learning_skills_speech::Recognizer>,
    /// When words were last heard, for the pause that ends an answer.
    pub(crate) last_heard: Option<std::time::Instant>,
    /// Silences in a row.
    silences: u8,
    /// Bumped by each quiz: an older quiz's turn-taking loop ends.
    quizzes: u64,
}

impl Ear {
    pub fn close(&mut self) {
        self.on = false;
        self.rec = None;
        self.last_heard = None;
    }
}

impl Workspace {
    /// Quiz Me Out Loud from a menu: note `id` is opened, then quizzed on.
    /// If a quiz can't start now, it says why and opens nothing.
    pub(crate) fn quiz_on(&mut self, id: DocId, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if self.chat.read(cx).quiz.is_some() {
            return;
        }
        if let Some(why) = self.no_quiz_on(Some(id), cx) {
            return self.editor.update(cx, |ed, cx| ed.show_notice(why, cx));
        }
        self.open(id, window, cx);
        if self.current != Some(id) {
            return;
        }
        // The microphone opens by itself in a quiz: its panel shows.
        if !self.agent_open {
            self.agent_open = true;
            self.check_helper(cx);
        }
        self.start_quiz(cx);
    }

    /// Why a quiz on `id` can't start now, if it can't.
    fn no_quiz_on(&self, id: Option<DocId>, cx: &gpui::App) -> Option<String> {
        if self.chat.read(cx).busy() {
            return Some(format!("{}.", crate::app::commands::stop_first(cx)));
        }
        if self.live_on {
            return Some("Stop Live first.".into());
        }
        match id {
            None => Some(NO_NOTE.into()),
            Some(id) => locked(id).then(|| format!("{LOCKED}.")),
        }
    }

    /// "Quiz me out loud": on the open note, in the one chat.
    pub(crate) fn start_quiz(&mut self, cx: &mut gpui::Context<Self>) {
        if self.chat.read(cx).quiz.is_some() {
            return;
        }
        if let Some(why) = self.no_quiz_on(self.current, cx) {
            return self.editor.update(cx, |ed, cx| ed.show_notice(why, cx));
        }
        let (Some(id), Some(uid)) = (self.current, self.current_uid(cx)) else {
            return self.editor.update(cx, |ed, cx| ed.show_notice(NO_NOTE.into(), cx));
        };
        let title = learning_skills_core::links::shown_title(&self.lib(cx).get(id).map(|d| d.title.text.clone()).unwrap_or_default());
        let title = if title.trim().is_empty() { "Untitled".to_string() } else { title };
        let screen = self.on_screen(cx);
        self.stop_speaking(cx);
        self.quiz_ear.close();
        self.dictated = None;
        let quiz = Quiz::new(uid, title, crate::settings::quiz_length().questions());
        if self.chat.update(cx, |c, cx| c.start_quiz(quiz, screen, cx)).is_err() {
            return;
        }
        self.follow_the_reply(cx);
        self.quiz_ear.quizzes += 1;
        let this_quiz = self.quiz_ear.quizzes;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let go = this.update(cx, |ws, cx| ws.quiz_ear.quizzes == this_quiz && ws.quiz_tick(cx)).unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// The quiz's turn-taking, every `TICK`: listen when the AI is done
    /// speaking, end when the last answer's reply has been said. False
    /// once there's no quiz.
    pub(crate) fn quiz_tick(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let (on, busy, speaking, done) = {
            let c = self.chat.read(cx);
            (c.quiz.is_some(), c.busy(), c.voice.speaking(), c.quiz.as_ref().is_some_and(Quiz::done))
        };
        if !on {
            self.quiz_ear.close();
            cx.notify();
            return false;
        }
        if self.quiz_ear.on {
            // You stopped talking: that's the answer.
            if self.quiz_ear.last_heard.is_some_and(|at| at.elapsed() >= ANSWER_PAUSE) {
                let heard = self.take_agent_text(cx);
                self.quiz_heard(heard, cx);
            }
            return true;
        }
        // Half-duplex: never while it thinks or speaks.
        if busy || speaking {
            return true;
        }
        if done {
            self.chat.update(cx, |c, cx| c.end_quiz("Quiz done", cx));
            cx.notify();
            return false;
        }
        self.quiz_listen(cx);
        cx.notify();
        true
    }

    /// Open the mic for an answer.
    fn quiz_listen(&mut self, cx: &mut gpui::Context<Self>) {
        self.quiz_ear.on = true;
        self.quiz_ear.last_heard = None;
        // Tests: what it hears is given to `quiz_heard`.
        #[cfg(not(test))]
        self.quiz_open_mic(cx);
        #[cfg(test)]
        let _ = cx;
    }

    /// The mic itself, as Live's: words heard go in the composer; a pause
    /// (`quiz_tick`) or the recognizer's end makes them the answer.
    #[cfg(not(test))]
    fn quiz_open_mic(&mut self, cx: &mut gpui::Context<Self>) {
        let (rec, rx) = match self.listen(cx) {
            Ok(pair) => pair,
            Err(e) => {
                self.quiz_ear.close();
                self.chat.update(cx, |c, cx| {
                    c.end_quiz("Quiz stopped", cx);
                    c.push_error(&e.plain, "Quiz microphone", e.details, cx);
                });
                return;
            }
        };
        self.quiz_ear.rec = Some(rec);
        cx.spawn(async move |this, cx| {
            while let Ok(t) = rx.recv().await {
                let go = this
                    .update(cx, |ws, cx| {
                        if !ws.quiz_ear.on {
                            return false;
                        }
                        if t.text.starts_with("(recognition error:") {
                            if !t.is_final {
                                return true;
                            }
                            let heard = ws.take_agent_text(cx);
                            if !heard.trim().is_empty() {
                                ws.quiz_heard(heard, cx);
                            } else {
                                ws.quiz_ear.close();
                                ws.quiz_ear.silences += 1;
                                if ws.quiz_ear.silences >= MAX_SILENCES {
                                    ws.chat.update(cx, |c, cx| c.end_quiz("No answer heard, so the quiz ended", cx));
                                }
                            }
                            cx.notify();
                            return false;
                        }
                        if t.is_final {
                            ws.quiz_heard(t.text.clone(), cx);
                            return false;
                        }
                        ws.set_agent_text(&t.text, cx);
                        ws.quiz_ear.last_heard = Some(std::time::Instant::now());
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

    /// An answer heard (or typed and sent in a quiz): a stop phrase ends
    /// the quiz, anything else goes to the AI.
    pub(crate) fn quiz_heard(&mut self, answer: String, cx: &mut gpui::Context<Self>) {
        self.quiz_ear.close();
        self.set_agent_text("", cx);
        let answer = answer.trim().to_string();
        if answer.is_empty() || self.chat.read(cx).quiz.is_none() {
            cx.notify();
            return;
        }
        self.quiz_ear.silences = 0;
        if is_stop_phrase(&answer) {
            self.chat.update(cx, |c, cx| c.end_quiz("Quiz stopped", cx));
            cx.notify();
            return;
        }
        let screen = self.on_screen(cx);
        let _ = self.chat.update(cx, |c, cx| c.answer_quiz(answer, screen, cx));
        self.follow_the_reply(cx);
        cx.notify();
    }
}

/// "Quiz Me Out Loud" for note `id`, in the note's ⋯ menu, its row's and
/// its tab's: off for a locked note and while a quiz runs. `close` closes
/// the menu it's in.
pub(crate) fn menu_item(
    ws: &Workspace,
    elem: &'static str,
    id: DocId,
    close: impl Fn(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>) + 'static,
    cx: &mut gpui::Context<Workspace>,
) -> crate::design::menu::MenuItem {
    let off = locked(id) || ws.chat.read(cx).quiz.is_some();
    crate::design::menu::MenuItem::new(elem, "Quiz Me Out Loud").icon("graduation-cap").disabled(off).on_click(cx.listener(move |ws, _, window, cx| {
        close(ws, window, cx);
        ws.quiz_on(id, window, cx);
    }))
}

/// Above the composer while a quiz runs: the note, the question count,
/// the tally, and whose turn it is.
pub(crate) fn strip(ws: &Workspace, cx: &mut gpui::Context<Workspace>) -> Option<gpui::AnyElement> {
    use crate::design::color;
    use gpui::*;
    let c = ws.chat.read(cx);
    let q = c.quiz.as_ref()?;
    let of = match q.length {
        Some(n) => format!("{} of {n}", (q.answers + 1).min(n)),
        None => format!("{}", q.answers + 1),
    };
    let turn = if ws.quiz_ear.on {
        "Listening\u{2026}"
    } else if c.voice.speaking() {
        "Speaking\u{2026}"
    } else {
        "Thinking\u{2026}"
    };
    let line = format!("Quiz on \u{201C}{}\u{201D} \u{00B7} question {of} \u{00B7} {} \u{00B7} {turn}", q.title, q.tally.line());
    Some(
        div()
            .id("quiz-strip")
            .debug_selector(|| "quiz-strip".into())
            .flex_none()
            .mx(px(12.))
            .mb(px(6.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(color::muted())
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::muted_foreground())
            .child(line)
            .into_any_element(),
    )
}

#[cfg(test)]
#[path = "quiz_tests.rs"]
mod tests;
