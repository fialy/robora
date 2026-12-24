//! Continue with Google, in the sign-in sheet and on the first-launch
//! page: shown only when the server offers it, the system's web sign-in
//! window (faked here), then the code to the server. In a whole
//! `Workspace` on a temporary library: never the network, a browser or
//! the Keychain.

use crate::account_client::{AccountState, MemoryTokens};
use crate::app::Workspace;
use crate::packs_ui::Backend;
use crate::web_auth::{Done, WebAuth, WebAuthError};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_engine::account::TokenStore;
use learning_skills_net::account::{AccountApi, DeviceInfo, GoogleSignIn, ProviderSignedIn, SignedIn, Verify};
use learning_skills_net::oauth::{GoogleClient, Providers, Request};
use learning_skills_sync::TransportError;
use std::sync::{Arc, Mutex};

const SERVER: &str = "https://api.example.test";
const ID: &str = "123-abc.apps.googleusercontent.com";
const BACK: &str = "com.googleusercontent.apps.123-abc:/oauth2redirect";

/// One sign-in with Google, as the server got it.
#[derive(Clone, Debug)]
struct Sent {
    code: String,
    verifier: String,
    nonce: String,
    device_id: String,
    platform: String,
}

struct Fake {
    /// The answer to `providers`, in turn; the last one stays.
    offered: Mutex<Vec<Result<Providers, TransportError>>>,
    asked: Mutex<usize>,
    sent: Mutex<Vec<Sent>>,
    refuse: Mutex<Option<TransportError>>,
}

fn google_offered() -> Providers {
    Providers { google: GoogleClient::new(ID, BACK), apple: false }
}

impl Fake {
    fn new(offered: Vec<Result<Providers, TransportError>>) -> Fake {
        Fake { offered: Mutex::new(offered), asked: Mutex::new(0), sent: Mutex::new(vec![]), refuse: Mutex::new(None) }
    }
    fn asked(&self) -> usize {
        *self.asked.lock().unwrap()
    }
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
}

impl AccountApi for Fake {
    fn start(&self, _: &str) -> Result<(), TransportError> {
        Ok(())
    }
    fn verify(&self, _: &Verify) -> Result<SignedIn, TransportError> {
        Err(TransportError::Unauthorized)
    }
    fn devices(&self, _: &str) -> Result<Vec<DeviceInfo>, TransportError> {
        Ok(vec![])
    }
    fn remove_device(&self, _: &str, _: &str) -> Result<(), TransportError> {
        Ok(())
    }
    fn providers(&self) -> Result<Providers, TransportError> {
        *self.asked.lock().unwrap() += 1;
        let mut o = self.offered.lock().unwrap();
        if o.len() > 1 { o.remove(0) } else { o[0].clone() }
    }
    fn google(&self, g: &GoogleSignIn) -> Result<ProviderSignedIn, TransportError> {
        self.sent.lock().unwrap().push(Sent { code: g.code.into(), verifier: g.code_verifier.into(), nonce: g.nonce.into(), device_id: g.device_id.into(), platform: g.platform.into() });
        if let Some(e) = self.refuse.lock().unwrap().take() {
            return Err(e);
        }
        Ok(ProviderSignedIn {
            signed: SignedIn { device_token: "tok-google".into(), user_id: "u".into(), library_id: "l".into(), server_id: "s".into() },
            email: Some("reader@example.com".into()),
        })
    }
}

/// The system's web sign-in window, faked: it remembers what it was
/// asked to open, and the test says how it came back.
#[derive(Default)]
struct FakeWindow {
    opened: Mutex<Vec<(String, String)>>,
    done: Mutex<Option<Done>>,
}

impl WebAuth for FakeWindow {
    fn start(&self, url: &str, scheme: &str, done: Done) {
        self.opened.lock().unwrap().push((url.into(), scheme.into()));
        *self.done.lock().unwrap() = Some(done);
    }
}

struct Opened<'a> {
    ws: Entity<Workspace>,
    fake: Arc<Fake>,
    window: Arc<FakeWindow>,
    tokens: Arc<MemoryTokens>,
    cx: &'a mut VisualTestContext,
}

impl Opened<'_> {
    /// The window comes back with `r`.
    fn finish(&mut self, r: Result<String, WebAuthError>) {
        let done = self.window.done.lock().unwrap().take().expect("the window is open");
        done(r);
        self.cx.run_until_parked();
    }
    /// What Google's address asked for: `k`'s value (not decoded).
    fn asked(&self, k: &str) -> String {
        let (url, _) = self.window.opened.lock().unwrap().last().cloned().expect("opened");
        let q = url.split_once('?').unwrap().1;
        q.split('&').find_map(|p| p.strip_prefix(&format!("{k}=")).map(str::to_string)).unwrap_or_else(|| panic!("no {k} in {url}"))
    }
    fn error(&mut self) -> Option<String> {
        self.ws.read_with(self.cx, |ws, _| ws.packs.sign_in_error())
    }
    fn busy(&mut self) -> bool {
        self.ws.read_with(self.cx, |ws, _| ws.packs.sign_in_busy())
    }
}

fn open(cx: &mut TestAppContext, online: bool, offered: Vec<Result<Providers, TransportError>>) -> Opened<'_> {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let fake = Arc::new(Fake::new(offered));
    let window = Arc::new(FakeWindow::default());
    let tokens = Arc::new(MemoryTokens::default());
    let (f, w, t) = (fake.clone(), window.clone(), tokens.clone());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        let packs = Arc::new(learning_skills_net::packs::HttpPacks::new("https://packs.invalid"));
        cx.set_global(Backend { server: online.then(|| SERVER.to_string()), api: f, tokens: t, packs });
        crate::web_auth::set(w, cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    Opened { ws, fake, window, tokens, cx }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn sheet(o: &mut Opened) {
    o.ws.update_in(o.cx, |ws, window, cx| ws.open_sign_in(window, cx));
    o.cx.run_until_parked();
}

fn state(o: &mut Opened) -> AccountState {
    o.ws.read_with(o.cx, |_, cx| crate::packs_ui::account(cx))
}

fn shown(o: &mut Opened) -> bool {
    o.cx.debug_bounds("sign-in-google").is_some()
}

#[gpui::test]
fn not_offered_the_button_isnt_there_and_the_server_is_asked_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-not-offered");
    let mut o = open(cx, true, vec![Ok(Providers::none())]);
    sheet(&mut o);
    assert!(o.cx.debug_bounds("sign-in-card").is_some());
    assert!(!shown(&mut o));
    click(o.cx, "sign-in-cancel");
    sheet(&mut o);
    assert!(!shown(&mut o));
    assert_eq!(o.fake.asked(), 1, "once per launch");
}

#[gpui::test]
fn offline_the_server_isnt_asked(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-not-online");
    let mut o = open(cx, false, vec![Ok(google_offered())]);
    o.cx.update(|_, cx| crate::packs_ui::set_account(AccountState::SignedOut, cx));
    sheet(&mut o);
    assert!(!shown(&mut o));
    assert_eq!(o.fake.asked(), 0);
}

#[gpui::test]
fn a_failed_ask_hides_it_and_the_next_sheet_asks_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-ask-again");
    let mut o = open(cx, true, vec![Err(TransportError::Offline), Ok(google_offered())]);
    sheet(&mut o);
    assert!(!shown(&mut o));
    click(o.cx, "sign-in-cancel");
    sheet(&mut o);
    assert!(shown(&mut o));
    assert_eq!(o.fake.asked(), 2);
}

#[gpui::test]
fn continue_with_google_opens_googles_page_and_its_code_signs_in(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-signs-in");
    let mut o = open(cx, true, vec![Ok(google_offered())]);
    sheet(&mut o);
    assert!(shown(&mut o));
    // Above the email field, inside the card.
    let (card, g, field) = (o.cx.debug_bounds("sign-in-card").unwrap(), o.cx.debug_bounds("sign-in-google").unwrap(), o.cx.debug_bounds("sign-in-field").unwrap());
    assert!(g.left() >= card.left() && g.right() <= card.right() && g.bottom() <= field.top(), "{g:?} {field:?} {card:?}");
    // Google's sizes: the button 40 high, its G 20 (branding guidelines).
    let logo = o.cx.debug_bounds("sign-in-google-logo").unwrap();
    assert_eq!((f32::from(g.size.height), f32::from(logo.size.width), f32::from(logo.size.height)), (40., 20., 20.), "{g:?} {logo:?}");

    click(o.cx, "sign-in-google");
    let (url, scheme) = o.window.opened.lock().unwrap()[0].clone();
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"), "{url}");
    assert_eq!(scheme, "com.googleusercontent.apps.123-abc");
    assert_eq!(o.asked("client_id"), ID);
    assert_eq!(o.asked("code_challenge_method"), "S256");
    assert!(o.busy(), "waiting for the window");
    // A second click while it's open opens nothing more.
    click(o.cx, "sign-in-google");
    assert_eq!(o.window.opened.lock().unwrap().len(), 1);

    let st = o.asked("state");
    o.finish(Ok(format!("{BACK}?state={st}&code=4%2Fg-code&scope=email")));
    let sent = o.fake.sent();
    assert_eq!(sent.len(), 1);
    let s = &sent[0];
    assert_eq!(s.code, "4/g-code");
    assert_eq!(s.platform, "mac");
    assert!(!s.device_id.is_empty());
    // The verifier whose challenge Google got, and the nonce it was asked for.
    assert_eq!(Request { verifier: s.verifier.clone(), state: String::new(), nonce: String::new() }.challenge(), o.asked("code_challenge"));
    assert_eq!(s.nonce, o.asked("nonce"));
    assert!(!url.contains(&s.verifier), "the verifier never goes to the browser");

    assert_eq!(state(&mut o), AccountState::SignedIn { email: "reader@example.com".into() });
    assert!(o.tokens.get().unwrap().contains("tok-google"));
    assert!(o.cx.debug_bounds("sign-in-card").is_none(), "the sheet closed");
}

#[gpui::test]
fn closing_googles_window_just_goes_back_to_the_sheet(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-cancelled");
    let mut o = open(cx, true, vec![Ok(google_offered())]);
    sheet(&mut o);
    click(o.cx, "sign-in-google");
    o.finish(Err(WebAuthError::Cancelled));
    assert_eq!(o.error(), None);
    assert!(!o.busy());
    assert!(o.fake.sent().is_empty());
    assert_eq!(state(&mut o), AccountState::SignedOut);
    // Saying no on Google's page: the same.
    click(o.cx, "sign-in-google");
    let st = o.asked("state");
    o.finish(Ok(format!("{BACK}?error=access_denied&state={st}")));
    assert_eq!(o.error(), None);
    assert!(o.fake.sent().is_empty());
}

#[gpui::test]
fn an_answer_to_another_request_is_refused_and_nothing_is_sent(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-wrong-state");
    let mut o = open(cx, true, vec![Ok(google_offered())]);
    sheet(&mut o);
    click(o.cx, "sign-in-google");
    o.finish(Ok(format!("{BACK}?state=someone-elses&code=abc")));
    assert_eq!(o.error().as_deref(), Some("Google didn\u{2019}t finish signing you in. Try again, or use your email."));
    assert!(o.fake.sent().is_empty());
    assert!(!o.busy());
    // The window failing to open says so too.
    click(o.cx, "sign-in-google");
    o.finish(Err(WebAuthError::Failed("no window".into())));
    assert_eq!(o.error().as_deref(), Some("Google\u{2019}s sign-in didn\u{2019}t open. Try again, or use your email."));
}

#[gpui::test]
fn a_code_the_server_refuses_leaves_this_mac_signed_out(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-refused");
    let mut o = open(cx, true, vec![Ok(google_offered())]);
    *o.fake.refuse.lock().unwrap() = Some(TransportError::Unauthorized);
    sheet(&mut o);
    click(o.cx, "sign-in-google");
    let st = o.asked("state");
    o.finish(Ok(format!("{BACK}?state={st}&code=abc")));
    assert_eq!(o.error().as_deref(), Some("Google didn\u{2019}t confirm that sign-in. Try again, or use your email."));
    assert_eq!(state(&mut o), AccountState::SignedOut);
    assert_eq!(o.tokens.get(), None);
    assert!(o.cx.debug_bounds("sign-in-card").is_some());
}

#[gpui::test]
fn the_first_launch_page_offers_it_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("google-first-run");
    crate::persistence::write_meta(crate::packs_ui::FIRST_RUN_KEY, "ask");
    let mut o = open(cx, true, vec![Ok(google_offered())]);
    o.ws.update_in(o.cx, |ws, window, cx| {
        crate::packs_ui::ask_at_launch(cx);
        crate::packs_ui::first_run(ws, window, cx)
    });
    o.cx.run_until_parked();
    assert!(o.cx.debug_bounds("first-run").is_some());
    assert!(shown(&mut o));
    let (card, g) = (o.cx.debug_bounds("first-run-card").unwrap(), o.cx.debug_bounds("sign-in-google").unwrap());
    assert!(g.left() >= card.left() && g.right() <= card.right(), "{g:?} {card:?}");
}

/// The G is Google's own: cut, pixel for pixel, from the icon-only button
/// PNGs in Google's sign-in branding download (THIRD_PARTY.md says which
/// files). A crop, so these hashes are the crops', not the zip's files'.
/// The G drawn from memory (google-g.svg) is gone.
#[test]
fn the_g_is_googles_own() {
    use learning_skills_store::assets::sha256_hex;
    assert_eq!(sha256_hex(include_bytes!("../assets/brands/google-g-light.png")), "114d7b80704eb677a2bc6a82c8f8fcf87178f19cdf78e7c8e3b2f0851e9eebef");
    assert_eq!(sha256_hex(include_bytes!("../assets/brands/google-g-dark.png")), "d00c75d225891d6c233018137bdec057d616ed815661f56a917a036bc459a2b5");
    assert!(!std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/brands/google-g.svg")).exists());
}
