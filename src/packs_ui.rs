//! Packs on the Mac (`docs/design/packs-in-the-apps.md`, mocks in
//! `docs/design/packs/`). Step 1: signing in, from the account chip.
//!
//! Who's signed in is the app's (`Shared::account`), so every window
//! agrees; the sheet open in a window is that window's (`Workspace::packs`).
//! Every call to the server runs on the background executor, with nothing
//! borrowed; the result comes back through `Shared` or the window.

use crate::account_client::{self, AccountState};
use crate::app::Workspace;
use crate::design::menu::MenuItem;
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer, color, dialog, shape};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_engine::account::TokenStore;
use learning_skills_net::account::{AccountApi, HttpAccount};
use std::sync::Arc;

/// Where sign-in goes: the server, its API and the Keychain. Set once at
/// launch (`init`); tests put a fake one in its place.
#[derive(Clone)]
pub struct Backend {
    pub server: Option<String>,
    pub api: Arc<dyn AccountApi>,
    pub tokens: Arc<dyn TokenStore>,
    /// The packs calls; only used when `server` is set.
    pub packs: Arc<dyn learning_skills_net::packs::PacksApi>,
}

impl Global for Backend {}

pub fn init(cx: &mut App) {
    let server = account_client::server();
    let api: Arc<dyn AccountApi> = Arc::new(HttpAccount::new(server.as_deref().unwrap_or("https://packs.invalid")));
    let packs: Arc<dyn learning_skills_net::packs::PacksApi> = Arc::new(learning_skills_net::packs::HttpPacks::new(server.as_deref().unwrap_or("https://packs.invalid")));
    cx.set_global(Backend { server, api, tokens: crate::keychain::store(), packs });
    crate::packs_view::init(cx);
    crate::packs_download::init(cx);
    crate::packs_publish::init(cx);
    crate::packs_mine::init(cx);
}

pub(crate) fn backend(cx: &App) -> Option<Backend> {
    cx.try_global::<Backend>().cloned()
}

/// Who's signed in at launch, for `Shared`: one read of the Keychain.
pub fn initial_account(cx: &App) -> AccountState {
    match backend(cx) {
        Some(b) => account_client::load(b.tokens.as_ref(), b.server.as_deref()),
        None => AccountState::NotOnline,
    }
}

/// Who's signed in now.
pub fn account(cx: &App) -> AccountState {
    crate::shared::get(cx).map(|s| s.read(cx).account.clone()).unwrap_or(AccountState::NotOnline)
}

pub(crate) fn set_account(state: AccountState, cx: &mut App) {
    if let Some(s) = crate::shared::get(cx) {
        s.update(cx, |s, cx| {
            s.account = state;
            cx.notify();
        });
    }
}

/// The sheet open in a window, if any.
#[derive(Default)]
pub struct PacksState {
    pub(crate) sign_in: Option<SignIn>,
    /// Find packs, in its large card, while open.
    find: Option<(Entity<crate::packs_view::PacksView>, Subscription)>,
    /// Download…'s sheet, while it asks where.
    pub(crate) download: Option<crate::packs_download::DownloadSheet>,
    /// "Downloaded to …", while it shows; and how many there have been.
    pub(crate) toast: Option<crate::packs_download::Toast>,
    pub(crate) toasts: u64,
    /// Publish…'s sheet, while open; and what was typed, put aside by Show.
    pub(crate) publish: Option<crate::packs_publish::PublishSheet>,
    pub(crate) publish_draft: Option<crate::packs_publish::PublishSheet>,
    /// My packs, while open.
    pub(crate) mine: Option<crate::packs_mine::MyPacks>,
}

#[cfg(test)]
impl PacksState {
    pub fn sign_in_error(&self) -> Option<String> {
        self.sign_in.as_ref()?.error.clone()
    }
    pub fn sign_in_busy(&self) -> bool {
        self.sign_in.as_ref().is_some_and(|s| s.busy)
    }
}

impl PacksState {
    /// The open Find packs view, if any.
    pub fn find_view(&self) -> Option<Entity<crate::packs_view::PacksView>> {
        self.find.as_ref().map(|(v, _)| v.clone())
    }
}

enum Step {
    Email,
    Code { email: String },
}

pub(crate) struct SignIn {
    /// The first-launch page rather than the sheet: Skip instead of
    /// Cancel, and closing it, either way, ends it for good.
    page: bool,
    step: Step,
    field: Entity<TextField>,
    pub(crate) error: Option<String>,
    /// A call to the server, or Google's window, is under way.
    pub(crate) busy: bool,
    /// Focus the field at the next render: the page opens before the
    /// window's first render, which focuses the editor.
    focus_soon: std::cell::Cell<bool>,
    _events: Subscription,
}

/// The account menu's own lines: who's signed in first, then Sign in…
/// or Sign out. `close` closes the menu.
pub fn account_header(cx: &App) -> String {
    account(cx).menu_header()
}

pub fn account_items(close: fn(&mut Workspace, &mut Window, &mut Context<Workspace>), cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    match account(cx) {
        AccountState::SignedIn { .. } => vec![
            crate::packs_mine::menu_item(close, cx),
            MenuItem::new("account-menu-sign-out", "Sign Out")
                .icon("log-out")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close(ws, window, cx);
                    sign_out(cx);
                }))
                .into_any_element(),
        ],
        AccountState::SignedOut => vec![
            MenuItem::new("account-menu-sign-in", "Sign In\u{2026}")
                .icon("log-in")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close(ws, window, cx);
                    ws.open_sign_in(window, cx);
                }))
                .into_any_element(),
        ],
        AccountState::NotOnline | AccountState::Unknown => {
            vec![MenuItem::new("account-menu-sign-in", "Sign In\u{2026}").icon("log-in").hint("Packs aren\u{2019}t online yet").disabled(true).into_any_element()]
        }
    }
}

/// The chip's second line.
pub fn plan_line(cx: &App) -> &'static str {
    account(cx).plan_line()
}

fn sign_out(cx: &mut App) {
    let Some(b) = backend(cx) else { return };
    cx.spawn(async move |cx| {
        let state = cx.background_executor().spawn(async move { account_client::sign_out(b.api.as_ref(), b.tokens.as_ref()) }).await;
        cx.update(|cx| set_account(state, cx));
    })
    .detach();
}

/// `meta`: "ask" for a library made at this launch's first run (set with
/// the welcome notes); "done" once the page was skipped or signed in.
/// A library opened before this page existed has neither, and isn't
/// asked.
pub const FIRST_RUN_KEY: &str = "signin.first_run";

/// Set by the real launch only, and taken by its first window: tests and
/// New Window never ask.
struct AskAtLaunch;

impl Global for AskAtLaunch {}

pub fn ask_at_launch(cx: &mut App) {
    cx.set_global(AskAtLaunch);
}

/// The launch window: the first-launch page, if this library asks.
pub fn first_run(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if cx.try_global::<AskAtLaunch>().is_none() {
        return;
    }
    cx.remove_global::<AskAtLaunch>();
    if crate::persistence::read_meta(FIRST_RUN_KEY).as_deref() == Some("ask") {
        ws.start_sign_in(true, window, cx);
    }
}

fn online(cx: &App) -> bool {
    backend(cx).is_some_and(|b| b.server.is_some())
}

const EMAIL_PLACEHOLDER: &str = "you@example.org";
const CODE_PLACEHOLDER: &str = "8-digit code";

impl Workspace {
    /// The sign-in sheet, at its first step, the email field focused.
    pub fn open_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(account(cx), AccountState::SignedOut) {
            return;
        }
        self.start_sign_in(false, window, cx);
    }

    /// The sheet, or (`page`) the first-launch page: it shows even when
    /// accounts aren't online, then with Skip only.
    fn start_sign_in(&mut self, page: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| TextField::new(cx).placeholder(EMAIL_PLACEHOLDER));
        let events = cx.subscribe_in(&field, window, |ws, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit { .. } => ws.sign_in_next(cx),
            TextFieldEvent::Cancel => ws.close_sign_in(window, cx),
            TextFieldEvent::Changed => {
                if let Some(s) = ws.packs.sign_in.as_mut() {
                    s.error = None;
                }
                cx.notify();
            }
        });
        if online(cx) {
            window.focus(&field.focus_handle(cx), cx);
        }
        crate::google_sign_in::ask(cx);
        self.packs.sign_in = Some(SignIn { page, step: Step::Email, field, error: None, busy: false, focus_soon: std::cell::Cell::new(page), _events: events });
        cx.notify();
    }

    /// Close the sheet; on the page, Skip: either way it's never asked
    /// again.
    pub fn close_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.packs.sign_in.take() {
            if s.page {
                crate::persistence::write_meta(FIRST_RUN_KEY, "done");
            }
            self.refocus_editor(window, cx);
        }
        cx.notify();
    }

    /// Continue (the email) or Sign in (the code).
    fn sign_in_next(&mut self, cx: &mut Context<Self>) {
        if !online(cx) {
            return;
        }
        let Some(s) = self.packs.sign_in.as_mut() else { return };
        if s.busy {
            return;
        }
        let typed = s.field.read(cx).text().to_string();
        match &s.step {
            Step::Email => match account_client::check_email(&typed) {
                Ok(email) => self.send_code(email, cx),
                Err(e) => s.error = Some(e),
            },
            Step::Code { email } => match account_client::check_code(&typed) {
                Ok(code) => {
                    let email = email.clone();
                    self.check_code(email, code, cx)
                }
                Err(e) => s.error = Some(e),
            },
        }
        cx.notify();
    }

    /// Email a code; then the sheet asks for it.
    fn send_code(&mut self, email: String, cx: &mut Context<Self>) {
        let (Some(b), Some(s)) = (backend(cx), self.packs.sign_in.as_mut()) else { return };
        s.busy = true;
        s.error = None;
        let to = email.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { account_client::start(b.api.as_ref(), &to) }).await;
            let _ = this.update(cx, |ws, cx| {
                let Some(s) = ws.packs.sign_in.as_mut() else { return };
                s.busy = false;
                match r {
                    Ok(()) => {
                        s.step = Step::Code { email };
                        s.field.update(cx, |f, cx| {
                            f.set_text("", cx);
                            f.set_placeholder(CODE_PLACEHOLDER, cx);
                        });
                    }
                    Err(e) => s.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn check_code(&mut self, email: String, code: String, cx: &mut Context<Self>) {
        let (Some(b), Some(s)) = (backend(cx), self.packs.sign_in.as_mut()) else { return };
        let Some(server) = b.server.clone() else { return };
        s.busy = true;
        s.error = None;
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { account_client::verify(b.api.as_ref(), b.tokens.as_ref(), &server, &email, &code) }).await;
            match r {
                Ok(state) => {
                    // Every window, even if this one closed meanwhile.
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

    /// Back to the email ("Use a different email").
    fn sign_in_restart(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.packs.sign_in.as_mut() else { return };
        let email = match &s.step {
            Step::Code { email } => email.clone(),
            Step::Email => return,
        };
        s.step = Step::Email;
        s.error = None;
        s.field.update(cx, |f, cx| {
            f.set_text(&email, cx);
            f.set_placeholder(EMAIL_PLACEHOLDER, cx);
        });
        cx.notify();
    }

    /// "Send a new code".
    fn sign_in_resend(&mut self, cx: &mut Context<Self>) {
        let Some(email) = self.packs.sign_in.as_ref().and_then(|s| match &s.step {
            Step::Code { email } if !s.busy => Some(email.clone()),
            _ => None,
        }) else {
            return;
        };
        self.send_code(email, cx);
    }
}

/// The open sheet, over the window.
impl Workspace {
    /// Find packs: open its card, or bring the search back to the front.
    pub fn open_find_packs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.packs.find.is_none() {
            let api = backend(cx).and_then(|b| b.server.is_some().then_some(b.packs));
            let view = cx.new(|cx| crate::packs_view::PacksView::new(api, window, cx));
            let sub = cx.subscribe_in(&view, window, |ws, _, ev: &crate::packs_view::PacksEvent, window, cx| match ev {
                crate::packs_view::PacksEvent::Close => ws.close_find_packs(window, cx),
                crate::packs_view::PacksEvent::Download(d) => ws.open_download((**d).clone(), window, cx),
            });
            self.packs.find = Some((view, sub));
        }
        if let Some(v) = self.packs.find_view() {
            let field = v.read(cx).query_field().clone();
            window.focus(&field.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub fn close_find_packs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.packs.find.take().is_some() {
            self.refocus_editor(window, cx);
            cx.notify();
        }
    }
}

/// The large card: as wide as the window allows, up to 980.
fn find_card(view: Size<Pixels>, v: Entity<crate::packs_view::PacksView>) -> AnyElement {
    let (vw, vh) = (f32::from(view.width), f32::from(view.height));
    dialog::card("packs-card", view).w(px(980f32.min(vw - 48.).max(0.))).h(px((vh - 96.).max(0.))).max_h(px((vh - 96.).max(0.))).child(v).into_any_element()
}

pub fn render(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let find = ws.packs.find_view().map(|v| {
        dialog::backdrop()
            .pt(px(48.))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_find_packs(window, cx)))
            .child(find_card(window.viewport_size(), v))
            .into_any_element()
    });
    // Over one another, in this order.
    let mut layers: Vec<AnyElement> = find.into_iter().collect();
    layers.extend(crate::packs_mine::render(ws, window, cx));
    layers.extend(crate::packs_download::render_sheet(ws, window, cx));
    layers.extend(crate::packs_publish::render_sheet(ws, window, cx));
    layers.extend(crate::packs_download::render_toast(ws, cx));
    layers.extend(render_sign_in(ws, window, cx));
    match layers.len() {
        0 => None,
        1 => layers.pop(),
        _ => Some(div().absolute().inset_0().children(layers).into_any_element()),
    }
}

fn render_sign_in(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let s = ws.packs.sign_in.as_ref()?;
    if s.focus_soon.replace(false) && online(cx) {
        let f = s.field.focus_handle(cx);
        window.focus(&f, cx);
    }
    let view = window.viewport_size();
    let page = s.page;
    // Continue with Google, when the server offers it (Apple, later).
    let google = (matches!(s.step, Step::Email) && crate::google_sign_in::client(cx).is_some()).then(|| {
        let or = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(shape::ui_caption()))
            .text_color(color::muted_foreground())
            .child(div().flex_1().h(px(1.)).bg(color::border()))
            .child("or")
            .child(div().flex_1().h(px(1.)).bg(color::border()));
        [crate::google_sign_in::button(s.busy, cx).into_any_element(), or.into_any_element()]
    });
    let skip = || button("first-run-skip", "Skip for Now", false, true, cx.listener(|ws, _, window, cx| ws.close_sign_in(window, cx)));
    if page && !online(cx) {
        let card = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child("Accounts aren\u{2019}t online yet"))
            .child(
                div()
                    .id("first-run-not-online")
                    .debug_selector(|| "first-run-not-online".into())
                    .text_size(px(shape::ui_text()))
                    .text_color(color::muted_foreground())
                    .child("When they are, you can sign in from your name at the bottom of the sidebar to publish and download notes. Nothing else needs an account."),
            )
            .child(div().flex().child(button("first-run-skip", "Skip for Now", true, true, cx.listener(|ws, _, window, cx| ws.close_sign_in(window, cx))).flex_1().flex().justify_center()));
        return Some(first_run_page(card.into_any_element(), &["Notes, study, iPhone sync and the AI all work without an account."]));
    }
    let on_code = matches!(s.step, Step::Code { .. });
    let (title, lead, button_label) = match &s.step {
        Step::Email => ("Sign in", "Sign in to publish notes and download other people\u{2019}s. Your notes stay on this Mac either way.".to_string(), "Continue"),
        Step::Code { email } => ("Check your email", format!("We sent an 8-digit code to {email}. It works for 10 minutes."), "Sign in"),
    };
    let typed = s.field.read(cx).text().to_string();
    let ready = !s.busy
        && match s.step {
            Step::Email => account_client::check_email(&typed).is_ok(),
            Step::Code { .. } => account_client::check_code(&typed).is_ok(),
        };
    let link = |id: &'static str, label: &'static str, f: fn(&mut Workspace, &mut Context<Workspace>)| {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .text_size(px(shape::ui_caption()))
            .text_color(color::muted_foreground())
            .cursor_control()
            .hover(|d| d.text_color(color::foreground()))
            .on_click(cx.listener(move |ws, _, _, cx| f(ws, cx)))
            .child(label)
    };
    // The one focus ring while it has the keys.
    let focused = crate::design::text_field::has_keys(&s.field, window, cx);
    let next = button("sign-in-next", if s.busy { "\u{2026}" } else { button_label }, true, ready, cx.listener(|ws, _, _, cx| ws.sign_in_next(cx)));
    // On the page: Skip | Continue, each half the row. On the sheet:
    // Cancel and Continue at the right.
    let buttons = if page {
        div().pt(px(4.)).flex().gap(px(8.)).child(skip().flex_1().flex().justify_center()).child(next.flex_1().flex().justify_center())
    } else {
        div()
            .pt(px(4.))
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(button("sign-in-cancel", "Cancel", false, true, cx.listener(|ws, _, window, cx| ws.close_sign_in(window, cx))))
            .child(next)
    };
    let form = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child(lead))
        .children(google.into_iter().flatten())
        .when(!on_code, |d| d.child(div().text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).child("Your email gets a code. No password.")))
        .child(
            div()
                .id("sign-in-field")
                .debug_selector(|| "sign-in-field".into())
                .rounded(px(shape::radius()))
                .bg(color::field())
                .px(px(10.))
                .py(px(7.))
                .border_1()
                .border_color(color::field_edge(color::border()))
                .map(|d| crate::design::text_field::ring(d, focused))
                .when(focused, |d| d.child(div().debug_selector(|| "sign-in-field-focused".into()).absolute().size_0()))
                .text_size(px(shape::ui_text()))
                .flex()
                .child(s.field.clone()),
        )
        .children(s.error.clone().map(|e| {
            div().id("sign-in-error").debug_selector(|| "sign-in-error".into()).text_size(px(shape::ui_caption())).text_color(color::destructive()).child(e)
        }))
        .when(on_code, |d| {
            d.child(
                div()
                    .flex()
                    .gap(px(16.))
                    .child(link("sign-in-other-email", "Use a different email", |ws, cx| ws.sign_in_restart(cx)))
                    .child(link("sign-in-resend", "Send a new code", |ws, cx| ws.sign_in_resend(cx))),
            )
        })
        .child(buttons);
    if page {
        return Some(first_run_page(
            form.into_any_element(),
            &["Notes, study, iPhone sync and the AI all work without an account.", "You can sign in later from your name at the bottom of the sidebar."],
        ));
    }
    Some(
        dialog::backdrop()
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_sign_in(window, cx)))
            .child(dialog::alert_card("sign-in-card", view).p(px(20.)).child(form))
            .into_any_element(),
    )
}

/// The app's icon, in colour: the brand's own, for this look. The Mac
/// app's own copies (`assets/`); the website keeps its own (`site/`).
fn app_icon() -> Arc<Image> {
    static LIGHT: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let (cell, bytes): (_, &[u8]) = if crate::theme::dark() { (&DARK, include_bytes!("../assets/icon-dark.svg")) } else { (&LIGHT, include_bytes!("../assets/icon.svg")) };
    cell.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()))).clone()
}

/// The first-launch page (mocks firstrun-1 to 5): over the whole window,
/// the icon, the tagline and its line, `card`, then the `footer` lines.
fn first_run_page(card: AnyElement, footer: &[&'static str]) -> AnyElement {
    div()
        .id("first-run")
        .debug_selector(|| "first-run".into())
        .absolute()
        .inset_0()
        .occlude()
        .bg(color::background())
        .text_color(color::foreground())
        .flex()
        .flex_col()
        .items_center()
        // In the middle of the window, as in the mocks.
        .justify_center()
        .pb(px(24.))
        .child(img(app_icon()).id("first-run-icon").debug_selector(|| "first-run-icon".into()).size(px(64.)))
        .child(
            div()
                .id("first-run-tagline")
                .debug_selector(|| "first-run-tagline".into())
                .mt(px(20.))
                .text_size(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .child("Learn for yourself, not for the test."),
        )
        .child(div().mt(px(8.)).text_size(px(15.)).text_color(color::muted_foreground()).child("Write what you learn in your own words, and come back to it."))
        .child(
            dialog::surface("first-run-card").mt(px(24.)).w(px(400.)).p(px(20.)).child(card),
        )
        .child(
            div()
                .id("first-run-footer")
                .debug_selector(|| "first-run-footer".into())
                .mt(px(20.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .text_size(px(shape::ui_caption()))
                .text_color(color::muted_foreground())
                .children(footer.iter().map(|l| div().child(*l))),
        )
        .into_any_element()
}

fn button(id: &'static str, label: &'static str, primary: bool, enabled: bool, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let kind = if primary { crate::design::button::Kind::Primary } else { crate::design::button::Kind::Secondary };
    crate::design::button::button(id, label, kind, enabled).when(enabled, |d| d.on_click(on_click))
}

#[cfg(test)]
#[path = "packs_ui_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "first_run_tests.rs"]
mod first_run_tests;
