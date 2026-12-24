//! "Open in Robora" (robora://pack/<id>): a pack page hands the pack to
//! the app, which shows it in Find packs, ready for Download…. In a whole
//! `Workspace` on a temporary library, against a fake server.

use crate::account_client::MemoryTokens;
use crate::app::Workspace;
use crate::packs_ui::Backend;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_net::packs::{Detail, Downloaded, Found, MyPack, NoteRef, PackError, PacksApi, Published, Search};
use std::sync::{Arc, Mutex};

const SERVER: &str = "https://api.example.test";
const ID: &str = "pk_0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<String>>,
}

fn detail(id: &str) -> Detail {
    Detail {
        id: id.into(),
        version: 2,
        versions: vec![1, 2],
        title: "Fractions, slowly".into(),
        description: "Parts of a whole.".into(),
        subject: "maths".into(),
        exam: None,
        language: "en".into(),
        tags: vec![],
        licence: "CC-BY-4.0".into(),
        author: "Sam".into(),
        sha256: "a".repeat(64),
        bytes: 100,
        pictures: 0,
        notes: vec![NoteRef { key: "p1".into(), parent: None, title: "Fractions, slowly".into() }],
        first_notes: vec![],
        downloads: 3,
        created_at: 1_797_724_800,
        updated_at: 1_797_724_800,
        listed: true,
        downloads_by_version: None,
    }
}

impl PacksApi for Fake {
    fn search(&self, _: &Search) -> Result<Found, PackError> {
        self.asked.lock().unwrap().push("search".into());
        Ok(Found { packs: vec![], page: 1, more: false })
    }
    fn detail(&self, id: &str, _: Option<&str>) -> Result<Detail, PackError> {
        self.asked.lock().unwrap().push(format!("detail {id}"));
        Ok(detail(id))
    }
    fn download(&self, _: &str, _: u32, _: Option<&str>) -> Result<Downloaded, PackError> {
        Err(PackError::NotFound)
    }
    fn publish(&self, _: &str, _: Option<&str>, _: &[u8], _: &str) -> Result<Published, PackError> {
        Err(PackError::NotFound)
    }
    fn unpublish(&self, _: &str, _: &str) -> Result<(), PackError> {
        Err(PackError::NotFound)
    }
    fn mine(&self, _: &str) -> Result<Vec<MyPack>, PackError> {
        Ok(vec![])
    }
    fn report(&self, _: &str, _: &str, _: &str, _: &str) -> Result<(), PackError> {
        Err(PackError::NotFound)
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, Arc<Fake>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let fake = Arc::new(Fake::default());
    let f = fake.clone();
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        let api = Arc::new(learning_skills_net::account::HttpAccount::new("https://packs.invalid"));
        cx.set_global(Backend { server: Some(SERVER.into()), api, tokens: Arc::new(MemoryTokens::default()), packs: f });
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, fake, cx)
}

fn link(ws: &Entity<Workspace>, cx: &mut VisualTestContext, url: &str) -> bool {
    let opened = ws.update_in(cx, |ws, window, cx| crate::packs_open::open_link(ws, url, window, cx));
    cx.run_until_parked();
    opened
}

fn details(fake: &Fake) -> Vec<String> {
    fake.asked.lock().unwrap().iter().filter(|a| a.starts_with("detail")).cloned().collect()
}

#[gpui::test]
fn a_pack_link_opens_find_packs_at_that_pack(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("open-link");
    let (ws, fake, cx) = open(cx);
    assert!(link(&ws, cx, &format!("robora://pack/{ID}")));
    assert!(cx.debug_bounds("packs-card").is_some(), "Find packs is open");
    assert_eq!(details(&fake), [format!("detail {ID}")]);
    let shown = ws.read_with(cx, |ws, cx| ws.packs.find_view().unwrap().read(cx).preview_title());
    assert_eq!(shown.as_deref(), Some("Fractions, slowly"));
    // Ready for Download…, as from a search.
    assert!(cx.debug_bounds("packs-download").is_some());
}

#[gpui::test]
fn a_bad_link_opens_nothing_and_asks_the_server_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("open-link-bad");
    let (ws, fake, cx) = open(cx);
    for bad in [
        "robora://pack/pk_0123".to_string(),
        format!("robora://pack/{}", ID.to_uppercase()),
        "robora://pack/../../etc/passwd".to_string(),
        format!("robora://pack/{ID}?then=x"),
        format!("robora://note/{ID}"),
        format!("https://evil.example/{ID}"),
        format!("robora://pack/{ID}{}", "f".repeat(5000)),
    ] {
        assert!(!link(&ws, cx, &bad), "{bad}");
    }
    assert!(cx.debug_bounds("packs-card").is_none());
    assert!(fake.asked.lock().unwrap().is_empty());
}

#[gpui::test]
fn a_link_while_find_packs_is_open_shows_that_pack(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("open-link-again");
    let (ws, fake, cx) = open(cx);
    ws.update_in(cx, |ws, window, cx| ws.open_find_packs(window, cx));
    cx.run_until_parked();
    let other = "pk_ffffffffffffffffffffffffffffffff";
    assert!(link(&ws, cx, &format!("robora://pack/{other}")));
    assert_eq!(details(&fake), [format!("detail {other}")]);
    assert!(cx.debug_bounds("packs-card").is_some());
}
