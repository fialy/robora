//! Spoken replies (ai-control-voice.md, step 2): a question you asked out
//! loud gets the start of its answer said back, in Apple's system voice
//! on this Mac (`learning_skills_speech::Speaker`). What's said comes from
//! `learning_skills_core::format::spoken`; the panel shows all of it.
//!
//! - Only for a spoken message: dictated with the mic and sent as it was,
//!   or with up to `SMALL_FIX` characters changed (`is_spoken`), and only
//!   while "Speak replies to spoken questions" is on. Not in Live.
//! - The model is asked to begin with a short answer (`SPOKEN_HINT`).
//! - In the reply's language when a voice is installed for it; the
//!   closing line in Dutch or English (`the_rest_in`).
//! - Stopped by ⌘. and Esc (`Chat::stop`), the mic (barge-in), a new
//!   message, and another chat.

use learning_skills_core::format::spoken::SpokenReply;

/// What the model is told, after a spoken message.
pub const SPOKEN_HINT: &str = "(I asked this out loud, and the start of your reply is read to me. Begin with a direct answer in one or two short, plain sentences, then give any detail.)";

/// A dictated message with at most this many characters changed before
/// it's sent still counts as spoken: people fix a letter.
pub const SMALL_FIX: usize = 3;

/// Whether the message `sent` was spoken: the dictation's text
/// (`dictated`) sent with at most `SMALL_FIX` characters changed.
pub fn is_spoken(dictated: Option<&str>, sent: &str) -> bool {
    let Some(dictated) = dictated else { return false };
    let (a, b): (Vec<char>, Vec<char>) = (dictated.trim().chars().collect(), sent.trim().chars().collect());
    !b.is_empty() && edits_within(&a, &b, SMALL_FIX)
}

/// Whether `a` becomes `b` with at most `max` characters added, taken
/// out or changed (Levenshtein, given up once it's past `max`).
fn edits_within(a: &[char], b: &[char], max: usize) -> bool {
    if a.len().abs_diff(b.len()) > max {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(here + 1);
            prev = here;
        }
        if row.iter().min().is_some_and(|&m| m > max) {
            return false;
        }
    }
    row[b.len()] <= max
}

/// What says text aloud: the system's voice, or the tests' recorder.
pub trait Speak {
    fn say(&mut self, text: &str, language: Option<&str>);
    fn stop(&mut self);
    /// Still saying something (queued sentences included).
    fn is_speaking(&self) -> bool;
    /// The language `text` is in ("en", "nl"), if it can be told.
    fn language_of(&self, text: &str) -> Option<String>;
}

/// The app's voice: one, for the one chat.
pub struct Voice {
    speaker: Box<dyn Speak>,
    /// The spoken turn's reply, while one is said.
    turn: Option<Turn>,
    /// Something was said since the last stop.
    spoke: bool,
    /// What was heard, in tests: "say en: …" and "stop".
    #[cfg(test)]
    pub(crate) heard: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Voice {
    pub fn new() -> Self {
        #[cfg(test)]
        {
            let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            Voice { speaker: Box::new(Recorder(heard.clone())), turn: None, spoke: false, heard }
        }
        #[cfg(not(test))]
        Voice { speaker: Box::new(SystemVoice(None)), turn: None, spoke: false }
    }

    /// Saying something now, or about to (a spoken turn is under way).
    pub fn speaking(&self) -> bool {
        self.turn.is_some() || (self.spoke && self.speaker.is_speaking())
    }

    /// A spoken turn starts: anything still being said stops. `whole`:
    /// said whole up to that many characters (a quiz turn), else its start.
    pub fn begin(&mut self, whole: Option<usize>) {
        self.stop();
        let reply = whole.map_or_else(SpokenReply::default, SpokenReply::whole);
        self.turn = Some(Turn { reply, language: None });
    }

    /// Stop speaking, and say nothing more of this turn. Whether anything
    /// was being said.
    pub fn stop(&mut self) -> bool {
        let was = self.speaking();
        self.turn = None;
        if self.spoke {
            self.speaker.stop();
            self.spoke = false;
        }
        was
    }

    /// The reply's text so far, since the last tool call.
    pub fn text(&mut self, segment: &str) {
        if let Some(t) = &mut self.turn {
            let said = t.reply.update(segment);
            self.say(said);
        }
    }

    /// A tool call came after `segment`.
    pub fn tool(&mut self, segment: &str) {
        if let Some(t) = &mut self.turn {
            let said = t.reply.tool_call(segment);
            self.say(said);
        }
    }

    /// The reply ended with `segment` (since the last tool call; empty if
    /// it ended on one).
    pub fn finish(&mut self, segment: &str) {
        if let Some(mut t) = self.turn.take() {
            let said = t.reply.finish(segment);
            self.turn = Some(t);
            self.say(said);
            // What's queued goes on being said.
            self.turn = None;
        }
    }

    /// Say `sentences` of the turn: in its language, told from the first
    /// sentence it can be told from; the closing line in that language
    /// when it's written in it (Dutch, English), else in English.
    fn say(&mut self, sentences: Vec<String>) {
        let Some(t) = &mut self.turn else { return };
        for s in sentences {
            if s == learning_skills_core::format::spoken::THE_REST {
                let (line, language) = learning_skills_core::format::spoken::the_rest_in(t.language.as_deref());
                self.speaker.say(line, Some(language));
            } else {
                if t.language.is_none() {
                    t.language = self.speaker.language_of(&s);
                }
                self.speaker.say(&s, t.language.as_deref());
            }
            self.spoke = true;
        }
    }
}

impl Default for Voice {
    fn default() -> Self {
        Voice::new()
    }
}

/// Apple's voice, made when first needed.
#[cfg_attr(test, allow(dead_code))]
struct SystemVoice(Option<learning_skills_speech::Speaker>);

impl Speak for SystemVoice {
    fn say(&mut self, text: &str, language: Option<&str>) {
        if self.0.is_none() {
            self.0 = learning_skills_speech::Speaker::new().ok();
        }
        if let Some(s) = &self.0 {
            s.speak(text, language);
        }
    }

    fn stop(&mut self) {
        if let Some(s) = &self.0 {
            s.stop();
        }
    }

    fn is_speaking(&self) -> bool {
        self.0.as_ref().is_some_and(|s| s.is_speaking())
    }

    fn language_of(&self, text: &str) -> Option<String> {
        learning_skills_speech::language_of(text)
    }
}

/// Tests: what would be said, written down. Dutch is told by a few
/// words, English otherwise.
#[cfg(test)]
struct Recorder(std::rc::Rc<std::cell::RefCell<Vec<String>>>);

#[cfg(test)]
impl Speak for Recorder {
    fn say(&mut self, text: &str, language: Option<&str>) {
        self.0.borrow_mut().push(format!("say {}: {text}", language.unwrap_or("-")));
    }

    fn stop(&mut self) {
        self.0.borrow_mut().push("stop".into());
    }

    fn is_speaking(&self) -> bool {
        self.0.borrow().last().is_some_and(|l| l.starts_with("say"))
    }

    fn language_of(&self, text: &str) -> Option<String> {
        let dutch = ["een ", "het ", "Ja", " is ook"].iter().any(|w| text.contains(w));
        let french = text.contains(" est un");
        Some(if dutch { "nl" } else if french { "fr" } else { "en" }.into())
    }
}

/// A spoken turn's reply, and the language it's said in (told from its
/// first sentence).
#[derive(Default)]
struct Turn {
    reply: SpokenReply,
    language: Option<String>,
}

#[cfg(test)]
#[path = "spoken_tests.rs"]
mod tests;
