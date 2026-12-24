//! macOS `AVSpeechSynthesizer`: Apple's system voices, on this Mac, no
//! network. And the language of a text, through `NSLinguisticTagger`.

use objc2::rc::Retained;
use objc2_avf_audio::{AVSpeechBoundary, AVSpeechSynthesisVoice, AVSpeechSynthesizer, AVSpeechUtterance};
#[allow(deprecated)]
use objc2_foundation::NSLinguisticTagger;
use objc2_foundation::NSString;

pub struct SpeakerBackend {
    synth: Retained<AVSpeechSynthesizer>,
}

impl SpeakerBackend {
    pub fn new() -> Self {
        Self { synth: unsafe { AVSpeechSynthesizer::new() } }
    }

    pub fn speak(&self, text: &str, language: Option<&str>) {
        unsafe {
            let u = AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(text));
            // No voice for the language: the system's own.
            if let Some(v) = language.and_then(voice_for) {
                u.setVoice(Some(&v));
            }
            self.synth.speakUtterance(&u);
        }
    }

    pub fn stop(&self) {
        unsafe {
            self.synth.stopSpeakingAtBoundary(AVSpeechBoundary::Immediate);
        }
    }

    pub fn is_speaking(&self) -> bool {
        unsafe { self.synth.isSpeaking() }
    }
}

/// A voice installed for `language` ("nl", "en-GB"): the system's own
/// when it speaks that language (its region kept), else the first one
/// for it, else None.
fn voice_for(language: &str) -> Option<Retained<AVSpeechSynthesisVoice>> {
    let base = language.split(['-', '_']).next().unwrap_or(language).to_lowercase();
    unsafe {
        let current = AVSpeechSynthesisVoice::currentLanguageCode().to_string();
        if current.to_lowercase().starts_with(&base)
            && let Some(v) = AVSpeechSynthesisVoice::voiceWithLanguage(Some(&NSString::from_str(&current)))
        {
            return Some(v);
        }
        if let Some(v) = AVSpeechSynthesisVoice::voiceWithLanguage(Some(&NSString::from_str(language))) {
            return Some(v);
        }
        AVSpeechSynthesisVoice::speechVoices()
            .iter()
            .find(|v| v.language().to_string().to_lowercase().split(['-', '_']).next() == Some(base.as_str()))
    }
}

pub fn has_voice(language: &str) -> bool {
    voice_for(language).is_some()
}

// Deprecated for NaturalLanguage's `NLLanguageRecognizer`, which would
// be a new dependency (`objc2-natural-language`) for this one call; this
// one still works on current macOS.
#[allow(deprecated)]
pub fn language_of(text: &str) -> Option<String> {
    NSLinguisticTagger::dominantLanguageForString(&NSString::from_str(text))
        .map(|l| l.to_string())
        .filter(|l| l != "und")
}
