//! Apple's on-device speech model (SpeechAnalyzer, voice step 5b): after
//! a mic starts on the older recognizer, and the language's model can be
//! downloaded, a card asks "Download …? It stays on this Mac." with
//! Download and Not now. Nothing is downloaded before Download; then its
//! progress shows, with Cancel. Not now: not asked again for that
//! language while the app runs.

use learning_skills_speech::{DownloadEvent, ModelStatus};

/// The card's state, in a window.
#[derive(Default)]
pub(crate) struct ModelOffer {
    pub(crate) state: Option<(String, State)>,
}

pub(crate) enum State {
    Asking,
    Downloading { fraction: f64, handle: Download },
    Done,
    Failed,
}

/// A download, to cancel.
pub(crate) struct Download {
    #[cfg(not(test))]
    inner: learning_skills_speech::ModelDownload,
}

impl Download {
    fn start(locale: &str) -> Option<(Self, async_channel::Receiver<DownloadEvent>)> {
        #[cfg(test)]
        {
            let (tx, rx) = async_channel::unbounded();
            FAKE_DOWNLOAD.with(|d| *d.borrow_mut() = Some((tx, locale.to_string())));
            FAKE_CANCELLED.with(|c| c.set(false));
            Some((Self {}, rx))
        }
        #[cfg(not(test))]
        learning_skills_speech::ModelDownload::start(locale).ok().map(|(inner, rx)| (Self { inner }, rx))
    }

    fn cancel(&self) {
        #[cfg(test)]
        FAKE_CANCELLED.with(|c| c.set(true));
        #[cfg(not(test))]
        self.inner.cancel();
    }
}

/// The model's state for `locale`, answered once.
fn status(locale: &str) -> async_channel::Receiver<ModelStatus> {
    #[cfg(test)]
    {
        let _ = locale;
        let (tx, rx) = async_channel::bounded(1);
        let _ = tx.try_send(FAKE_STATUS.with(|s| s.get()));
        rx
    }
    #[cfg(not(test))]
    learning_skills_speech::refresh_model_status(locale)
}

/// What the card says; None when it isn't shown.
pub(crate) fn offer_text(o: &ModelOffer) -> Option<String> {
    let (tag, state) = o.state.as_ref()?;
    let name = crate::settings::language_name(tag);
    Some(match state {
        State::Asking => format!("Download Apple\u{2019}s speech model for {name}? It stays on this Mac."),
        State::Downloading { fraction, .. } => format!("Downloading Apple\u{2019}s speech model for {name}\u{2026} {}%", (fraction * 100.0).round() as u32),
        State::Done => format!("The speech model for {name} is on this Mac. The mic uses it from the next time."),
        State::Failed => format!("The speech model for {name} couldn\u{2019}t be downloaded. The mic goes on as before."),
    })
}

#[cfg(test)]
thread_local! {
    pub static FAKE_STATUS: std::cell::Cell<ModelStatus> = const { std::cell::Cell::new(ModelStatus::Unavailable) };
    /// The download started: its sender, and its language.
    pub static FAKE_DOWNLOAD: std::cell::RefCell<Option<(async_channel::Sender<DownloadEvent>, String)>> = const { std::cell::RefCell::new(None) };
    pub static FAKE_CANCELLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// The languages "Not Now" was said to, while the app runs.
    pub static DECLINED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl crate::app::Workspace {
    /// A mic started (`listen`) in `locale`, on the older recognizer
    /// unless `analyzer`: ask whether the model can be downloaded.
    pub(crate) fn offer_speech_model(&mut self, locale: String, analyzer: bool, cx: &mut gpui::Context<Self>) {
        if analyzer || self.speech_model.state.is_some() || DECLINED.with(|d| d.borrow().contains(&locale)) {
            return;
        }
        let rx = status(&locale);
        cx.spawn(async move |this, cx| {
            if rx.recv().await == Ok(ModelStatus::NotInstalled) {
                let _ = this.update(cx, |ws, cx| {
                    if ws.speech_model.state.is_none() {
                        ws.speech_model.state = Some((locale, State::Asking));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// Download: now, with its progress.
    fn download_speech_model(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((tag, State::Asking)) = &self.speech_model.state else { return };
        let tag = tag.clone();
        let Some((handle, rx)) = Download::start(&tag) else {
            self.speech_model.state = Some((tag, State::Failed));
            cx.notify();
            return;
        };
        self.speech_model.state = Some((tag, State::Downloading { fraction: 0.0, handle }));
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                let end = !matches!(e, DownloadEvent::Progress(_));
                let _ = this.update(cx, |ws, cx| {
                    let Some((tag, state)) = ws.speech_model.state.take() else { return };
                    ws.speech_model.state = match (e, state) {
                        (DownloadEvent::Progress(f), State::Downloading { handle, .. }) => Some((tag, State::Downloading { fraction: f, handle })),
                        (DownloadEvent::Done, _) => Some((tag, State::Done)),
                        (DownloadEvent::Failed(_), _) => Some((tag, State::Failed)),
                        (DownloadEvent::Cancelled, _) => None,
                        (_, other) => Some((tag, other)),
                    };
                    cx.notify();
                });
                if end {
                    break;
                }
            }
        })
        .detach();
    }

    fn not_now_speech_model(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some((tag, _)) = self.speech_model.state.take() {
            DECLINED.with(|d| d.borrow_mut().push(tag));
        }
        cx.notify();
    }

    fn cancel_speech_model(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some((_, State::Downloading { handle, .. })) = &self.speech_model.state {
            handle.cancel();
        }
        cx.notify();
    }
}

/// The card, while there's something to say.
pub(crate) fn card(ws: &crate::app::Workspace, cx: &mut gpui::Context<crate::app::Workspace>) -> Option<gpui::AnyElement> {
    use crate::design::{color, shadow, shape};
    use gpui::prelude::FluentBuilder;
    use gpui::*;
    let text = offer_text(&ws.speech_model)?;
    let (_, state) = ws.speech_model.state.as_ref()?;
    type Act = fn(&mut crate::app::Workspace, &mut Context<crate::app::Workspace>);
    let button = |id: &'static str, label: &'static str, primary: bool, act: Act| {
        use crate::design::button::{Kind, button};
        button(id, label, if primary { Kind::Primary } else { Kind::Secondary }, true).on_click(cx.listener(move |ws, _, _, cx| act(ws, cx)))
    };
    let buttons: Vec<Stateful<Div>> = match state {
        State::Asking => vec![
            button("speech-model-not-now", "Not Now", false, |ws, cx| ws.not_now_speech_model(cx)),
            button("speech-model-download", "Download", true, |ws, cx| ws.download_speech_model(cx)),
        ],
        State::Downloading { .. } => vec![button("speech-model-cancel", "Cancel", false, |ws, cx| ws.cancel_speech_model(cx))],
        State::Done | State::Failed => vec![button("speech-model-ok", "OK", true, |ws, cx| {
            ws.speech_model.state = None;
            cx.notify();
        })],
    };
    let fraction = match state {
        State::Downloading { fraction, .. } => Some(*fraction as f32),
        _ => None,
    };
    let body = div()
        .id("speech-model")
        .debug_selector(|| "speech-model".into())
        .occlude()
        .w(px(340.))
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .rounded(px(shape::radius()))
        .bg(color::popover())
        .border_1()
        .border_color(color::border())
        .shadow(shadow::frame())
        .text_size(px(shape::ui_text()))
        .text_color(color::foreground())
        .child(text)
        .when_some(fraction, |d, f| {
            d.child(div().h(px(4.)).w_full().rounded(px(2.)).bg(color::border()).child(div().h_full().w(relative(f.clamp(0.0, 1.0))).rounded(px(2.)).bg(color::accent())))
        })
        .child(div().flex().justify_end().gap(px(8.)).children(buttons));
    Some(div().absolute().bottom(px(16.)).right(px(16.)).child(body).into_any_element())
}

#[cfg(test)]
#[path = "speech_model_tests.rs"]
mod tests;
