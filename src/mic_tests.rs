use super::*;
use crate::settings::SpeechLanguage;

/// A stand-in for the recognizer's languages, without en-NL or nl-BE.
fn supported() -> Vec<String> {
    ["de-DE", "en-AU", "en-GB", "en-US", "fr-CA", "fr-FR", "nl-NL"].map(String::from).to_vec()
}

#[test]
fn the_language_from_settings_or_this_macs() {
    let r = |lang, system| crate::settings::resolve_locale(lang, system, &supported());
    assert_eq!(r(SpeechLanguage::EnUs, Some("nl_NL")), "en-US");
    assert_eq!(r(SpeechLanguage::EnGb, None), "en-GB");
    assert_eq!(r(SpeechLanguage::Nl, None), "nl-NL");
    assert_eq!(r(SpeechLanguage::System, Some("nl_NL")), "nl-NL", "the exact one");
    assert_eq!(r(SpeechLanguage::System, Some("en_AU")), "en-AU", "the exact one");
    assert_eq!(r(SpeechLanguage::System, Some("")), "en-US");
    assert_eq!(r(SpeechLanguage::System, None), "en-US", "unknown: English");
}

/// "Same as this Mac" never fails where a mic worked before: it takes the
/// nearest language the recognizer has.
#[test]
fn same_as_this_mac_takes_the_nearest_supported_language() {
    let r = |system, list: &[String]| crate::settings::resolve_locale(SpeechLanguage::System, Some(system), list);
    assert_eq!(r("en_NL@rg=nlzzzz", &supported()), "en-GB", "the owner's Mac: same language, en-GB first");
    assert_eq!(r("en_NL", &["en-US".to_string(), "nl-NL".to_string()]), "en-US", "or en-US");
    assert_eq!(r("nl_BE", &supported()), "nl-NL");
    assert_eq!(r("fr_BE", &supported()), "fr-FR", "the language's own country first");
    assert_eq!(r("de_CH", &["de-AT".to_string(), "en-US".to_string()]), "de-AT", "else any of the language");
    assert_eq!(r("ja_JP", &supported()), "en-US", "none of the language: en-US");
    assert_eq!(r("en_US", &["EN_us".to_string()]), "en-US", "written either way");
    assert_eq!(r("en_NL", &[]), "en-NL", "the list unknown: as macOS says");
    // An explicit choice is taken as it is; if it can't be used, the
    // mic says so in plain words.
    assert_eq!(crate::settings::resolve_locale(SpeechLanguage::EnGb, Some("nl_NL"), &["en-US".to_string()]), "en-GB");
}

#[test]
fn a_failure_is_said_in_plain_words() {
    let e = failed(&SpeechError::UnsupportedLanguage("nl-NL".into()), "nl-NL");
    assert_eq!(e.plain, "Speech in Nederlands can\u{2019}t be recognised on this Mac. Choose another language in Settings \u{203A} Privacy.");
    let e = failed(&SpeechError::NotOnDevice("en-GB".into()), "en-GB");
    assert_eq!(e.plain, "This Mac can\u{2019}t recognise English (UK) by itself. Turn off \u{201C}Dictation on this Mac only\u{201D} in Settings \u{203A} Privacy, or choose another language.");
    assert_eq!(failed(&SpeechError::NotAuthorized, "en-US").plain, crate::app::MIC_FAILED, "permission: as before");
    assert!(failed(&SpeechError::NotAuthorized, "en-US").details.contains("NotAuthorized"), "details keep the error");
    let e = failed(&SpeechError::UnsupportedLanguage("fr-CA".into()), "fr-CA");
    assert!(e.plain.contains("fr-CA"), "a language without a name: its tag");
}

/// No mic starts anywhere but `listen`, and no language is written in.
#[test]
fn every_mic_starts_through_listen() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut bad = Vec::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "mic.rs" {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            if src.contains("Recognizer::start(") || src.contains("\"en-US\"") {
                bad.push(name);
            }
        }
    }
    // Settings names the default it falls back to.
    bad.retain(|n| n != "settings.rs");
    assert!(bad.is_empty(), "a mic or a language outside mic.rs: {bad:?}");
}

fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("mic-{name}"))
}

/// The composer's mic asks for the language from Settings, and says why
/// it didn't start in plain words.
#[gpui::test]
fn the_composer_mic_listens_in_the_chosen_language(cx: &mut gpui::TestAppContext) {
    let _guard = guard("composer");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    crate::persistence::write_meta(crate::settings::SPEECH_LANGUAGE_KEY, "nl-NL");
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.start_dictation(cx));
    assert_eq!(LAST_LOCALE.with(|l| l.borrow().clone()).as_deref(), Some("nl-NL"));
    crate::persistence::write_meta(crate::settings::SPEECH_LANGUAGE_KEY, "en-GB");
    ws.update(cx, |ws, cx| ws.start_dictation(cx));
    assert_eq!(LAST_LOCALE.with(|l| l.borrow().clone()).as_deref(), Some("en-GB"));
}
