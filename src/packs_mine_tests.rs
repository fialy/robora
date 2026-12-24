//! My packs: the account's own packs, with versions and downloads, Open
//! its page, Publish an update…, and Unpublish…. In a whole `Workspace`
//! on a temporary library, against a fake server: never the network or
//! the Keychain.

use crate::account_client::{AccountState, MemoryTokens};
use crate::app::Workspace;
use crate::packs_ui::Backend;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use learning_skills_engine::account::TokenStore;
use learning_skills_net::packs::{Detail, Downloaded, Found, MyPack, PackError, PacksApi, Published, Search};
use learning_skills_packs::Pack;
use std::sync::{Arc, Mutex};

const SERVER: &str = "https://api.example.test";
const ALGEBRA: &str = "pk_0000000000000000000000000000000a";
const VERBS: &str = "pk_0000000000000000000000000000000b";
const NEW: &str = "pk_0000000000000000000000000000000c";
/// 20 December 2026, 15:30 UTC.
const DAY: i64 = 1_797_724_800 + 15 * 3600 + 30 * 60;

#[derive(Default)]
struct Fake {
    packs: Mutex<Vec<MyPack>>,
    /// The next answer to My packs or Unpublish, if not success.
    fail: Mutex<Option<PackError>>,
    /// Every call: "mine tok", "unpublish tok id", "publish tok into".
    calls: Mutex<Vec<String>>,
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn failing(&self) -> Option<PackError> {
        self.fail.lock().unwrap().take()
    }
}

impl PacksApi for Fake {
    fn search(&self, _: &Search) -> Result<Found, PackError> {
        Ok(Found { packs: vec![], page: 1, more: false })
    }
    fn detail(&self, _: &str, _: Option<&str>) -> Result<Detail, PackError> {
        Err(PackError::NotFound)
    }
    fn download(&self, _: &str, _: u32, _: Option<&str>) -> Result<Downloaded, PackError> {
        Err(PackError::NotFound)
    }
    fn publish(&self, token: &str, into: Option<&str>, zip: &[u8], sha256: &str) -> Result<Published, PackError> {
        Pack::from_zip(zip, &crate::svg::PackSvgs(crate::svg::pictures())).expect("the zip sent is a pack");
        self.calls.lock().unwrap().push(format!("publish {token} {}", into.unwrap_or("-")));
        let mut packs = self.packs.lock().unwrap();
        if into.is_none() {
            // A new pack.
            let title = Pack::from_zip(zip, &crate::svg::PackSvgs(crate::svg::pictures())).unwrap().manifest.meta.title;
            packs.insert(0, MyPack { id: NEW.into(), title, version: 1, created_at: DAY, updated_at: DAY, listed: false, listed_from: DAY, downloads: 0, downloads_latest: 0 });
            return Ok(Published { id: NEW.into(), version: 1, sha256: sha256.into() });
        }
        let p = packs.iter_mut().find(|p| Some(p.id.as_str()) == into).expect("an update of a known pack");
        p.version += 1;
        Ok(Published { id: p.id.clone(), version: p.version, sha256: sha256.into() })
    }
    fn unpublish(&self, token: &str, id: &str) -> Result<(), PackError> {
        self.calls.lock().unwrap().push(format!("unpublish {token} {id}"));
        if let Some(e) = self.failing() {
            return Err(e);
        }
        self.packs.lock().unwrap().retain(|p| p.id != id);
        Ok(())
    }
    fn mine(&self, token: &str) -> Result<Vec<MyPack>, PackError> {
        self.calls.lock().unwrap().push(format!("mine {token}"));
        if let Some(e) = self.failing() {
            return Err(e);
        }
        Ok(self.packs.lock().unwrap().clone())
    }
    fn report(&self, _: &str, _: &str, _: &str, _: &str) -> Result<(), PackError> {
        Err(PackError::NotFound)
    }
}

fn algebra() -> MyPack {
    MyPack {
        id: ALGEBRA.into(),
        title: "Algebra notes".into(),
        version: 2,
        created_at: DAY - 5 * 86_400,
        updated_at: DAY,
        listed: true,
        listed_from: DAY - 86_400,
        downloads: 1214,
        downloads_latest: 1050,
    }
}

fn verbs() -> MyPack {
    MyPack {
        id: VERBS.into(),
        title: "Spanish verbs I always forget".into(),
        version: 1,
        created_at: DAY - 2 * 86_400,
        updated_at: DAY - 2 * 86_400,
        listed: false,
        listed_from: DAY + 5 * 86_400,
        downloads: 37,
        downloads_latest: 37,
    }
}

struct Opened<'a> {
    ws: Entity<Workspace>,
    fake: Arc<Fake>,
    tokens: Arc<MemoryTokens>,
    cx: &'a mut VisualTestContext,
    /// "Algebra notes", published from this Mac as ALGEBRA.
    root: DocId,
}

fn open(cx: &mut TestAppContext, packs: Vec<MyPack>) -> Opened<'_> {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let fake = Arc::new(Fake::default());
    *fake.packs.lock().unwrap() = packs;
    let (f, tokens) = (fake.clone(), Arc::new(MemoryTokens::default()));
    let t = tokens.clone();
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        let saved = serde_json::json!({ "v": 1, "server": SERVER, "email": "sam@example.org", "device_id": "d1", "token": "tok-mine" });
        t.set(&saved.to_string()).unwrap();
        let api = Arc::new(learning_skills_net::account::HttpAccount::new("https://packs.invalid"));
        cx.set_global(Backend { server: Some(SERVER.to_string()), api, tokens: t, packs: f });
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    let root = ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.create_note("Algebra notes", None).unwrap()));
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| crate::persistence::save_changes(&mut sh.library)));
    Opened { ws, fake, tokens, cx, root }
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let sel: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(Box::leak(selector.to_string().into_boxed_str())).is_some()
}

fn inside(cx: &mut VisualTestContext, card: &str, selectors: &[&str]) {
    let c = cx.debug_bounds(Box::leak(card.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{card} isn't drawn"));
    for s in selectors {
        let b = cx.debug_bounds(Box::leak(s.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{s} isn't drawn"));
        assert!(b.left() >= c.left() && b.right() <= c.right() && b.top() >= c.top() && b.bottom() <= c.bottom(), "{s} at {b:?} is outside {card} {c:?}");
    }
}

/// What a row says, line by line.
fn row(o: &mut Opened, i: usize) -> Vec<String> {
    o.ws.read_with(o.cx, |ws, _| ws.packs.my_pack_lines(i))
}

fn notice(o: &mut Opened) -> Option<String> {
    o.ws.read_with(o.cx, |ws, _| ws.packs.my_packs_notice())
}

fn open_from_the_menu(o: &mut Opened) {
    click(o.cx, "account-chip");
    click(o.cx, "account-menu-my-packs");
}

#[gpui::test]
fn the_account_menu_opens_my_packs_with_versions_and_downloads(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs");
    let mut o = open(cx, vec![algebra(), verbs()]);
    open_from_the_menu(&mut o);
    assert!(drawn(o.cx, "my-packs-card"));
    assert_eq!(o.fake.calls(), ["mine tok-mine"]);
    assert_eq!(
        row(&mut o, 0),
        ["Algebra notes", "Public", "version 2 \u{b7} updated 20 December 2026", "1,214 downloads \u{b7} 1,050 on the latest version"]
    );
    assert_eq!(row(&mut o, 1), ["Spanish verbs I always forget", "Link only", "version 1 \u{b7} published 18 December 2026", "37 downloads"]);
    // A link-only pack: the line that says what that means.
    assert!(drawn(o.cx, "my-packs-link-only"));
    inside(o.cx, "my-packs-card", &["my-pack-update-0", "my-pack-unpublish-0", "my-pack-page-0", "my-pack-unpublish-1", "my-packs-close"]);
    // × closes it.
    click(o.cx, "my-packs-close");
    assert!(!drawn(o.cx, "my-packs-card"));
}

#[gpui::test]
fn signed_out_the_menu_has_no_my_packs(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-signed-out");
    let o = open(cx, vec![]);
    o.tokens.clear().unwrap();
    o.cx.update(|_, cx| crate::packs_ui::set_account(AccountState::SignedOut, cx));
    click(o.cx, "account-chip");
    assert!(drawn(o.cx, "account-menu-sign-in"));
    assert!(!drawn(o.cx, "account-menu-my-packs"));
}

#[gpui::test]
fn none_yet_says_where_publish_is(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-none");
    let mut o = open(cx, vec![]);
    open_from_the_menu(&mut o);
    assert!(drawn(o.cx, "my-packs-none"));
    assert!(!drawn(o.cx, "my-pack-0"));
    assert!(!drawn(o.cx, "my-packs-link-only"));
}

#[gpui::test]
fn offline_says_so_and_try_again_loads(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-offline");
    let mut o = open(cx, vec![verbs()]);
    *o.fake.fail.lock().unwrap() = Some(PackError::Offline);
    open_from_the_menu(&mut o);
    assert_eq!(notice(&mut o).as_deref(), Some("Can\u{2019}t reach the server. Your notes are fine; try again when you\u{2019}re online."));
    assert!(!drawn(o.cx, "my-pack-0"));
    click(o.cx, "my-packs-retry");
    assert_eq!(notice(&mut o), None);
    assert_eq!(row(&mut o, 0)[0], "Spanish verbs I always forget");
}

#[gpui::test]
fn unpublish_asks_first_then_the_pack_is_gone(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-unpublish");
    let mut o = open(cx, vec![algebra(), verbs()]);
    open_from_the_menu(&mut o);
    // Cancel: nothing sent.
    click(o.cx, "my-pack-unpublish-0");
    assert!(drawn(o.cx, "my-packs-confirm"));
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.packs.my_packs_confirm_title()), Some("Unpublish \u{201C}Algebra notes\u{201D}?".to_string()));
    inside(o.cx, "my-packs-confirm", &["my-packs-confirm-cancel", "my-packs-confirm-go"]);
    click(o.cx, "my-packs-confirm-cancel");
    assert!(!drawn(o.cx, "my-packs-confirm"));
    assert!(!o.fake.calls().iter().any(|c| c.starts_with("unpublish")));
    // Unpublish: sent with the token, the row gone, said in a toast.
    click(o.cx, "my-pack-unpublish-0");
    click(o.cx, "my-packs-confirm-go");
    assert!(o.fake.calls().contains(&format!("unpublish tok-mine {ALGEBRA}")));
    assert!(!drawn(o.cx, "my-packs-confirm"));
    assert_eq!(row(&mut o, 0)[0], "Spanish verbs I always forget");
    assert!(!drawn(o.cx, "my-pack-1"));
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.packs.toast_text()), Some("Unpublished \u{201C}Algebra notes\u{201D}.".to_string()));
    // The notes it came from don't change.
    assert!(o.ws.read_with(o.cx, |ws, cx| ws.lib(cx).contains(o.root)));
}

#[gpui::test]
fn a_refused_unpublish_keeps_the_pack_and_says_why(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-unpublish-refused");
    let mut o = open(cx, vec![algebra()]);
    open_from_the_menu(&mut o);
    *o.fake.fail.lock().unwrap() = Some(PackError::Busy);
    click(o.cx, "my-pack-unpublish-0");
    click(o.cx, "my-packs-confirm-go");
    assert_eq!(notice(&mut o).as_deref(), Some("The pack server is busy. Nothing was changed. Try again in a minute."));
    assert_eq!(row(&mut o, 0)[0], "Algebra notes");
}

#[gpui::test]
fn signed_out_by_the_server_says_sign_in_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-signed-out-by-server");
    let mut o = open(cx, vec![algebra()]);
    *o.fake.fail.lock().unwrap() = Some(PackError::SignedOut);
    open_from_the_menu(&mut o);
    assert_eq!(notice(&mut o).as_deref(), Some("Sign in again to see your packs. Your sign-in on this Mac ended."));
    assert_eq!(o.ws.read_with(o.cx, |_, cx| crate::packs_ui::account(cx)), AccountState::SignedOut);
    assert_eq!(o.tokens.get(), None);
    click(o.cx, "my-packs-sign-in");
    assert!(drawn(o.cx, "sign-in-card"));
}

#[gpui::test]
fn publish_an_update_reopens_publish_for_the_same_notes_and_sends_a_new_version(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-update");
    let mut o = open(cx, vec![algebra(), verbs()]);
    // Algebra was published from this Mac; Spanish verbs wasn't.
    let root = o.root;
    crate::packs_publish::remember_published(ALGEBRA, root, &learning_skills_packs::Meta {
        title: "Algebra notes".into(),
        description: "What I keep getting wrong.".into(),
        subject: "maths".into(),
        exam: Some("GCSE".into()),
        language: "en".into(),
        tags: vec!["algebra".into()],
        licence: "CC-BY-SA-4.0".into(),
        author: "Sam".into(),
    });
    crate::persistence::write_meta(crate::packs_publish::AUTHOR_KEY, "Sam");
    open_from_the_menu(&mut o);

    // Not from this Mac: no update from here, and it says why.
    let (on, off) = o.ws.read_with(o.cx, |ws, cx| (ws.packs.my_pack_can_update(0, ws.lib(cx)), ws.packs.my_pack_can_update(1, ws.lib(cx))));
    assert!(on && !off);
    assert!(drawn(o.cx, "my-pack-elsewhere-1"));
    click(o.cx, "my-pack-update-1");
    assert!(drawn(o.cx, "my-packs-card"), "nothing happened");

    // From this Mac: Publish… again, for those notes, with what was sent last.
    click(o.cx, "my-pack-update-0");
    assert!(!drawn(o.cx, "my-packs-card"));
    assert!(drawn(o.cx, "publish-sheet"));
    let (title, description, tags, update) = o.ws.read_with(o.cx, |ws, cx| {
        let f = |n: &str| ws.packs.publish_field(n).unwrap().read(cx).text().to_string();
        (f("title"), f("description"), f("tags"), ws.packs.publish_update_of())
    });
    assert_eq!((title.as_str(), description.as_str(), tags.as_str()), ("Algebra notes", "What I keep getting wrong.", "algebra"));
    assert_eq!(update.as_deref(), Some(ALGEBRA));
    click(o.cx, "publish-continue");
    click(o.cx, "publish-permission");
    click(o.cx, "publish-go");
    assert!(o.fake.calls().contains(&format!("publish tok-mine {ALGEBRA}")), "{:?}", o.fake.calls());
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.packs.toast_text()), Some("Published version 3 of \u{201C}Algebra notes\u{201D}.".to_string()));
}

#[gpui::test]
fn a_pack_published_from_this_mac_can_be_updated_from_my_packs(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-published-here");
    let mut o = open(cx, vec![verbs()]);
    crate::persistence::write_meta(crate::packs_publish::AUTHOR_KEY, "Sam");
    let root = o.root;
    // Published with Publish…, as anyone would.
    o.ws.update_in(o.cx, |ws, window, cx| ws.open_publish(root, window, cx));
    click(o.cx, "publish-subject-maths");
    click(o.cx, "publish-continue");
    click(o.cx, "publish-permission");
    click(o.cx, "publish-go");
    assert!(o.fake.calls().contains(&"publish tok-mine -".to_string()));
    open_from_the_menu(&mut o);
    assert_eq!(row(&mut o, 0)[0], "Algebra notes");
    assert!(o.ws.read_with(o.cx, |ws, cx| ws.packs.my_pack_can_update(0, ws.lib(cx))), "this Mac knows its notes");
    assert!(!drawn(o.cx, "my-pack-elsewhere-0"));
    click(o.cx, "my-pack-update-0");
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.packs.publish_update_of()).as_deref(), Some(NEW));
    // What was sent last comes back: the subject chosen then.
    assert!(o.ws.read_with(o.cx, |ws, _| ws.packs.publish_subject()) == Some("maths".to_string()));
}

#[gpui::test]
fn open_its_page_opens_the_packs_web_page(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("my-packs-page");
    let mut o = open(cx, vec![algebra()]);
    open_from_the_menu(&mut o);
    assert_eq!(o.ws.read_with(o.cx, |ws, cx| ws.packs.my_pack_page(0, cx)), Some(format!("{SERVER}/p/{ALGEBRA}")));
}

#[test]
fn every_icon_the_packs_screens_name_is_one_the_app_has() {
    use gpui::AssetSource;
    // Read from the files, so an icon named later is checked too.
    let mut names = std::collections::BTreeSet::new();
    for f in ["packs_ui.rs", "packs_view.rs", "packs_download.rs", "packs_publish.rs", "packs_mine.rs"] {
        let src = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(f)).unwrap();
        for part in src.split("icon(\"").skip(1) {
            names.insert(part.split('"').next().unwrap().to_string());
        }
    }
    assert!(names.contains("package") && names.contains("upload"), "{names:?}");
    for n in names {
        let path = format!("icons/{n}.svg");
        assert!(crate::design::icons::Assets.load(&path).unwrap().is_some(), "{path} isn't in the app's icons");
    }
}
