//! Signing in from the account chip, in a whole `Workspace` on a
//! temporary library, against a fake server and a store in memory: never
//! the network or the Keychain.

use super::Backend;
use crate::account_client::{AccountState, MemoryTokens};
use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_engine::account::TokenStore;
use learning_skills_net::account::{AccountApi, DeviceInfo, SignedIn, Verify};
use learning_skills_sync::TransportError;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "secret-token-made-for-this-test";

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    offline: Mutex<bool>,
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn log(&self, s: String) -> Result<(), TransportError> {
        self.calls.lock().unwrap().push(s);
        if *self.offline.lock().unwrap() { Err(TransportError::Offline) } else { Ok(()) }
    }
}

impl AccountApi for Fake {
    fn start(&self, email: &str) -> Result<(), TransportError> {
        self.log(format!("start {email}"))
    }
    fn verify(&self, v: &Verify) -> Result<SignedIn, TransportError> {
        self.log(format!("verify {} {}", v.email, v.code))?;
        if v.code != "12345678" {
            return Err(TransportError::Unauthorized);
        }
        Ok(SignedIn { device_token: TOKEN.into(), user_id: "u".into(), library_id: "l".into(), server_id: "s".into() })
    }
    fn devices(&self, _: &str) -> Result<Vec<DeviceInfo>, TransportError> {
        Ok(vec![])
    }
    fn remove_device(&self, token: &str, _: &str) -> Result<(), TransportError> {
        self.log(format!("remove {token}"))
    }
}

/// A workspace whose sign-in goes to `fake` (`server`: none is "not
/// online"), signed out.
fn open<'a>(cx: &'a mut TestAppContext, server: Option<&str>) -> (Entity<Workspace>, Arc<Fake>, Arc<MemoryTokens>, &'a mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let (fake, tokens) = (Arc::new(Fake::default()), Arc::new(MemoryTokens::default()));
    let (f, t, server) = (fake.clone(), tokens.clone(), server.map(str::to_string));
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        cx.set_global(Backend { server, api: f, tokens: t, packs: Arc::new(learning_skills_net::packs::HttpPacks::new("https://packs.invalid")) });
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.sidebar_tab = crate::sidebar::SidebarTab::Notes;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, fake, tokens, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn state(cx: &mut VisualTestContext) -> AccountState {
    cx.update(|_, cx| super::account(cx))
}

fn error(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, _| ws.packs.sign_in.as_ref().and_then(|s| s.error.clone()))
}

#[gpui::test]
fn with_no_server_sign_in_waits_and_the_chip_says_local(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-not-online");
    let (ws, fake, _, cx) = open(cx, None);
    assert_eq!(state(cx), AccountState::NotOnline);
    click(cx, "account-chip");
    click(cx, "account-menu-sign-in");
    assert!(cx.debug_bounds("account-menu").is_some(), "a disabled item: the menu stays");
    assert!(cx.debug_bounds("sign-in-card").is_none());
    assert!(ws.read_with(cx, |ws, _| ws.packs.sign_in.is_none()));
    assert!(fake.calls().is_empty());
}

#[gpui::test]
fn an_email_code_signs_in_and_sign_out_forgets_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-sign-in");
    let (ws, fake, tokens, cx) = open(cx, Some("https://api.example.test"));
    assert_eq!(state(cx), AccountState::SignedOut);

    click(cx, "account-chip");
    click(cx, "account-menu-sign-in");
    assert!(cx.debug_bounds("sign-in-card").is_some(), "the sheet opens");
    assert!(cx.debug_bounds("account-menu").is_none(), "the menu closed");

    // Not an address: said here, nothing sent.
    cx.simulate_input("sam");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(error(&ws, cx).is_some_and(|e| e.contains("email address")));
    assert!(fake.calls().is_empty());

    cx.simulate_input("@example.org");
    click(cx, "sign-in-next");
    assert_eq!(fake.calls(), ["start sam@example.org"]);
    assert!(cx.debug_bounds("sign-in-resend").is_some(), "the code step");

    // A wrong code says so and stays.
    cx.simulate_input("87654321");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(error(&ws, cx).is_some_and(|e| e.contains("isn't right")), "{:?}", error(&ws, cx));
    assert_eq!(state(cx), AccountState::SignedOut);
    assert_eq!(tokens.get(), None);

    // Typing clears the error; the right code signs in and closes.
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("1234 5678");
    click(cx, "sign-in-next");
    assert_eq!(state(cx), AccountState::SignedIn { email: "sam@example.org".into() });
    assert!(cx.debug_bounds("sign-in-card").is_none(), "the sheet closed");
    assert!(tokens.get().unwrap().contains(TOKEN), "the token is in the store");

    // The menu names the account and offers Sign out; the window's text
    // never holds the token.
    click(cx, "account-chip");
    assert!(cx.debug_bounds("account-menu-sign-in").is_none());
    click(cx, "account-menu-sign-out");
    assert_eq!(state(cx), AccountState::SignedOut);
    assert_eq!(fake.calls().last().unwrap(), &format!("remove {TOKEN}"));
    assert_eq!(tokens.get(), None);
}

#[gpui::test]
fn offline_the_sheet_says_your_notes_are_fine_and_escape_closes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-sign-in-offline");
    let (ws, fake, _, cx) = open(cx, Some("https://api.example.test"));
    *fake.offline.lock().unwrap() = true;
    click(cx, "account-chip");
    click(cx, "account-menu-sign-in");
    cx.simulate_input("sam@example.org");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(error(&ws, cx).as_deref(), Some("Can't reach the server. Your notes are fine; try again when you're online."));
    assert!(cx.debug_bounds("sign-in-error").is_some(), "shown on the sheet");
    assert!(cx.debug_bounds("sign-in-resend").is_none(), "still the email step");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("sign-in-card").is_none());
}

/// The first-launch page's icon is the app's own file (`assets/`), so the
/// app builds without the website's folder. While that folder is here, the
/// two copies are the same picture.
#[test]
fn the_apps_icon_is_its_own_copy_and_matches_the_sites() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(root.join("src/packs_ui.rs")).unwrap();
    assert!(!source.contains(concat!("\"../", "site/")), "packs_ui.rs embeds a file from site/");
    for name in ["icon.svg", "icon-dark.svg"] {
        let ours = std::fs::read(root.join("assets").join(name)).unwrap_or_else(|e| panic!("assets/{name}: {e}"));
        assert!(ours.starts_with(b"<svg"), "assets/{name} is an SVG");
        let theirs = root.join("site").join(name);
        if theirs.exists() {
            assert!(std::fs::read(&theirs).unwrap() == ours, "assets/{name} and site/{name} differ: copy site/{name} over assets/{name}");
        }
    }
}
