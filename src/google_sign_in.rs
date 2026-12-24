//! Continue with Google (`docs/design/server.md` §2.1b), in the sign-in
//! sheet and on the first-launch page.
//!
//! - The server says whether it offers Google, and with which client
//!   (`GET /v1/auth/providers`): asked off the main thread, once per
//!   launch; a failed ask is tried again the next time the sheet opens.
//!   Not offered, or not known: no button.
//! - The button opens Google's page in the system's web sign-in window
//!   (`web_auth`), with a fresh PKCE verifier, state and nonce
//!   (`learning_skills_net::oauth`).
//! - The code it comes back with goes to the server, with the verifier
//!   and nonce, off the main thread; the token goes into the Keychain as
//!   for an email code.

use crate::account_client;
use crate::app::Workspace;
use crate::design::{Pointer, shape};
use crate::packs_ui::{backend, set_account};
use crate::web_auth::WebAuthError;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_net::oauth::{GoogleClient, Request, Returned};
use std::sync::Arc;

#[derive(Default, Clone, PartialEq)]
enum Asked {
    #[default]
    No,
    Asking,
    Got(Option<GoogleClient>),
    Failed,
}

/// What the server offers, for every window.
#[derive(Default)]
struct Offered(Asked);

impl Global for Offered {}

/// The client to sign in with, if the server offers Google.
pub fn client(cx: &App) -> Option<GoogleClient> {
    match cx.try_global::<Offered>().map(|o| &o.0) {
        Some(Asked::Got(g)) => g.clone(),
        _ => None,
    }
}

/// Ask the server, unless it answered already or is being asked.
pub fn ask(cx: &mut App) {
    let Some(b) = backend(cx) else { return };
    if b.server.is_none() || matches!(cx.try_global::<Offered>().map(|o| &o.0), Some(Asked::Asking | Asked::Got(_))) {
        return;
    }
    cx.set_global(Offered(Asked::Asking));
    cx.spawn(async move |cx| {
        let r = cx.background_executor().spawn(async move { b.api.providers() }).await;
        cx.update(|cx| {
            cx.set_global(Offered(match r {
                Ok(p) => Asked::Got(p.google),
                Err(_) => Asked::Failed,
            }));
            cx.refresh_windows();
        });
    })
    .detach();
}

const DIDNT_FINISH: &str = "Google didn\u{2019}t finish signing you in. Try again, or use your email.";
const DIDNT_OPEN: &str = "Google\u{2019}s sign-in didn\u{2019}t open. Try again, or use your email.";

impl Workspace {
    /// Continue with Google: its page, in the system's window.
    pub(crate) fn sign_in_google(&mut self, cx: &mut Context<Self>) {
        let Some(c) = client(cx) else { return };
        let Some(s) = self.packs.sign_in.as_mut() else { return };
        if s.busy {
            return;
        }
        let req = match Request::new() {
            Ok(r) => r,
            Err(_) => {
                s.error = Some(DIDNT_OPEN.into());
                cx.notify();
                return;
            }
        };
        s.busy = true;
        s.error = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        let url = req.authorize_url(&c);
        crate::web_auth::get(cx).start(
            &url,
            c.callback_scheme(),
            Box::new(move |r| {
                let _ = tx.send_blocking(r);
            }),
        );
        cx.spawn(async move |this, cx| {
            let r = rx.recv().await.unwrap_or(Err(WebAuthError::Cancelled));
            let _ = this.update(cx, |ws, cx| ws.google_returned(r, &c, req, cx));
        })
        .detach();
    }

    fn google_returned(&mut self, r: Result<String, WebAuthError>, c: &GoogleClient, req: Request, cx: &mut Context<Self>) {
        let Some(s) = self.packs.sign_in.as_mut() else { return };
        let code = match r {
            Ok(back) => req.code_from(c, &back),
            Err(WebAuthError::Cancelled) => Err(Returned::Cancelled),
            Err(WebAuthError::Failed(_)) => {
                s.busy = false;
                s.error = Some(DIDNT_OPEN.into());
                cx.notify();
                return;
            }
        };
        let code = match code {
            Ok(code) => code,
            Err(e) => {
                s.busy = false;
                s.error = (e != Returned::Cancelled).then(|| DIDNT_FINISH.to_string());
                cx.notify();
                return;
            }
        };
        let Some(b) = backend(cx) else { return };
        let Some(server) = b.server.clone() else { return };
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { account_client::google(b.api.as_ref(), b.tokens.as_ref(), &server, &code, &req) }).await;
            match r {
                Ok(state) => {
                    cx.update(|cx| set_account(state, cx));
                    let _ = this.update_in(cx, |ws, window, cx| ws.close_sign_in(window, cx));
                }
                Err(e) => {
                    let _ = this.update(cx, |ws, cx| {
                        if let Some(s) = ws.packs.sign_in.as_mut() {
                            s.busy = false;
                            s.error = Some(e);
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
}

/// Google's "G", Google's own pixels: cut, unchanged, from the icon-only
/// square button PNGs (@4x, 80×80 at (40, 40)) in Google's sign-in
/// branding download, signin-assets.zip (THIRD_PARTY.md). Its edges are
/// blended into that button's fill, so the dark button has its own.
/// (Google's SVG can't be used: its G is an HTML gradient that the SVG
/// renderer drops.)
fn logo(dark: bool) -> Arc<Image> {
    static LIGHT: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let png = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()));
    if dark {
        DARK.get_or_init(|| png(include_bytes!("../assets/brands/google-g-dark.png"))).clone()
    } else {
        LIGHT.get_or_init(|| png(include_bytes!("../assets/brands/google-g-light.png"))).clone()
    }
}

/// The button, as Google's branding asks: its G (20 px), "Continue with
/// Google", 40 px high with 4 px corners, on white with a grey edge
/// (dark: near-black with a lighter edge). Full width, centred.
pub fn button(busy: bool, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let dark = crate::theme::dark();
    let (bg, edge, fg) = if dark { (rgb(0x131314), rgb(0x8E918F), rgb(0xE3E3E3)) } else { (rgb(0xFFFFFF), rgb(0x747775), rgb(0x1F1F1F)) };
    div()
        .id("sign-in-google")
        .debug_selector(|| "sign-in-google".into())
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .h(px(40.))
        .rounded(px(4.))
        .bg(bg)
        .border_1()
        .border_color(edge)
        .text_color(fg)
        .text_size(px(shape::ui_text()))
        .font_weight(FontWeight::MEDIUM)
        .when(busy, |d| d.opacity(0.6))
        .when(!busy, |d| d.cursor_control())
        .on_click(cx.listener(|ws, _, _, cx| ws.sign_in_google(cx)))
        .child(div().debug_selector(|| "sign-in-google-logo".into()).child(img(logo(dark)).size(px(20.))))
        .child("Continue with Google")
}

#[cfg(test)]
#[path = "google_sign_in_tests.rs"]
mod tests;
