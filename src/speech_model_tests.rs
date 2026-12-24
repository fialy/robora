//! The SpeechAnalyzer model: offered after a mic starts on the older
//! recognizer, downloaded only after Download, with its progress and
//! Cancel. macOS is stood in for (`FAKE_STATUS`, `FAKE_DOWNLOAD`).

use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_speech::{DownloadEvent, ModelStatus};

fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("model-{name}"))
}

fn open(cx: &mut TestAppContext, status: ModelStatus) -> (Entity<crate::app::Workspace>, &mut VisualTestContext) {
    FAKE_STATUS.with(|s| s.set(status));
    FAKE_DOWNLOAD.with(|d| *d.borrow_mut() = None);
    DECLINED.with(|d| d.borrow_mut().clear());
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    crate::persistence::write_meta(crate::settings::SPEECH_LANGUAGE_KEY, "en-GB");
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn mic(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.stop_dictation(cx);
        ws.start_dictation(cx);
    });
    cx.run_until_parked();
}

fn shown(cx: &mut VisualTestContext, id: &'static str) -> bool {
    cx.debug_bounds(id).is_some()
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn started() -> bool {
    FAKE_DOWNLOAD.with(|d| d.borrow().is_some())
}

fn send(e: DownloadEvent) {
    FAKE_DOWNLOAD.with(|d| d.borrow().as_ref().expect("a download").0.try_send(e).unwrap());
}

#[gpui::test]
fn offered_after_a_mic_starts_and_never_downloaded_unasked(cx: &mut TestAppContext) {
    let _g = guard("offer");
    let (ws, cx) = open(cx, ModelStatus::NotInstalled);
    assert!(!shown(cx, "speech-model"), "nothing before a mic");
    mic(&ws, cx);
    assert!(shown(cx, "speech-model"));
    assert_eq!(
        ws.read_with(cx, |ws, _| offer_text(&ws.speech_model)),
        Some("Download Apple\u{2019}s speech model for English (UK)? It stays on this Mac.".to_string())
    );
    assert!(shown(cx, "speech-model-download") && shown(cx, "speech-model-not-now"));
    assert!(!started(), "asked, not downloaded");
}

#[gpui::test]
fn not_offered_when_installed_or_unavailable(cx: &mut TestAppContext) {
    let _g = guard("none");
    let (ws, cx) = open(cx, ModelStatus::Installed);
    mic(&ws, cx);
    assert!(!shown(cx, "speech-model"));
    FAKE_STATUS.with(|s| s.set(ModelStatus::Unavailable));
    mic(&ws, cx);
    assert!(!shown(cx, "speech-model"));
}

#[gpui::test]
fn not_now_is_not_asked_again_while_the_app_runs(cx: &mut TestAppContext) {
    let _g = guard("not-now");
    let (ws, cx) = open(cx, ModelStatus::NotInstalled);
    mic(&ws, cx);
    click(cx, "speech-model-not-now");
    assert!(!shown(cx, "speech-model"));
    mic(&ws, cx);
    assert!(!shown(cx, "speech-model"), "the same language: not again");
    assert!(!started());
    crate::persistence::write_meta(crate::settings::SPEECH_LANGUAGE_KEY, "en-US");
    mic(&ws, cx);
    assert!(shown(cx, "speech-model"), "another language: asked");
}

#[gpui::test]
fn download_shows_its_progress_and_can_be_cancelled(cx: &mut TestAppContext) {
    let _g = guard("cancel");
    let (ws, cx) = open(cx, ModelStatus::NotInstalled);
    mic(&ws, cx);
    click(cx, "speech-model-download");
    assert!(started(), "Download: it starts");
    assert_eq!(FAKE_DOWNLOAD.with(|d| d.borrow().as_ref().unwrap().1.clone()), "en-GB");
    send(DownloadEvent::Progress(0.42));
    cx.run_until_parked();
    assert_eq!(
        ws.read_with(cx, |ws, _| offer_text(&ws.speech_model)),
        Some("Downloading Apple\u{2019}s speech model for English (UK)\u{2026} 42%".to_string())
    );
    assert!(shown(cx, "speech-model-cancel") && !shown(cx, "speech-model-download"));
    click(cx, "speech-model-cancel");
    assert!(FAKE_CANCELLED.with(|c| c.get()), "Cancel: the download is told");
    send(DownloadEvent::Cancelled);
    cx.run_until_parked();
    assert!(!shown(cx, "speech-model"));
}

#[gpui::test]
fn done_or_failed_says_so(cx: &mut TestAppContext) {
    let _g = guard("done");
    let (ws, cx) = open(cx, ModelStatus::NotInstalled);
    mic(&ws, cx);
    click(cx, "speech-model-download");
    send(DownloadEvent::Done);
    cx.run_until_parked();
    assert_eq!(
        ws.read_with(cx, |ws, _| offer_text(&ws.speech_model)),
        Some("The speech model for English (UK) is on this Mac. The mic uses it from the next time.".to_string())
    );
    click(cx, "speech-model-ok");
    assert!(!shown(cx, "speech-model"));
    // Again, and it fails.
    crate::persistence::write_meta(crate::settings::SPEECH_LANGUAGE_KEY, "en-US");
    mic(&ws, cx);
    click(cx, "speech-model-download");
    send(DownloadEvent::Failed("network".into()));
    cx.run_until_parked();
    assert_eq!(
        ws.read_with(cx, |ws, _| offer_text(&ws.speech_model)),
        Some("The speech model for English (US) couldn\u{2019}t be downloaded. The mic goes on as before.".to_string())
    );
    click(cx, "speech-model-ok");
    assert!(!shown(cx, "speech-model"));
}
