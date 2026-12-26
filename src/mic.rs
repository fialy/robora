//! Every mic starts here (ai-control-voice.md, step 5): the composer's,
//! Live, the quiz and push-to-talk, in the language from Settings ›
//! Privacy (`settings::speech_locale`), and a failure said in plain words
//! (`failed`).

use learning_skills_speech::{Recognizer, SpeechError, Transcript};

/// Why the mic didn't start: in plain words, and the details "Copy
/// details" copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicError {
    pub plain: String,
    pub details: String,
}

impl crate::app::Workspace {
    /// Start listening, in the language from Settings; on the older
    /// recognizer, Apple's newer model may be offered (`speech_model`).
    pub(crate) fn listen(&mut self, cx: &mut gpui::Context<Self>) -> Result<(Recognizer, async_channel::Receiver<Transcript>), MicError> {
        self.pause_clips(cx);
        crate::video_window::hush(cx);
        let locale = crate::settings::speech_locale();
        let started = start(&locale);
        let analyzer = started.as_ref().is_ok_and(|(rec, _)| rec.is_analyzer());
        self.offer_speech_model(locale, analyzer, cx);
        started
    }
}

fn start(locale: &str) -> Result<(Recognizer, async_channel::Receiver<Transcript>), MicError> {
    #[cfg(test)]
    {
        LAST_LOCALE.with(|l| *l.borrow_mut() = Some(locale.to_string()));
        Err(failed(&SpeechError::Unsupported, locale))
    }
    #[cfg(not(test))]
    Recognizer::start(locale, crate::settings::dictation_on_device()).map_err(|e| failed(&e, locale))
}

/// The plain words for `e`, the language being `locale`.
pub fn failed(e: &SpeechError, locale: &str) -> MicError {
    let name = |tag: &str| crate::settings::language_name(if tag.is_empty() { locale } else { tag });
    let plain = match e {
        SpeechError::UnsupportedLanguage(tag) => {
            format!("Speech in {} can\u{2019}t be recognised on this Mac. Choose another language in Settings \u{203A} Privacy.", name(tag))
        }
        SpeechError::NotOnDevice(tag) => format!(
            "This Mac can\u{2019}t recognise {} by itself. Turn off \u{201C}Dictation on this Mac only\u{201D} in Settings \u{203A} Privacy, or choose another language.",
            name(tag)
        ),
        _ => crate::app::MIC_FAILED.into(),
    };
    MicError { plain, details: format!("{e:?}") }
}

#[cfg(test)]
thread_local! {
    /// Tests: the language the last mic asked for.
    pub static LAST_LOCALE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
#[path = "mic_tests.rs"]
mod tests;
