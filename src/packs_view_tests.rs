//! Find packs and a pack's preview (`packs_view`), in a whole `Workspace`
//! on a temporary library, against a fake server: never the network.

use super::{PacksView, downloads, licence_line};
use crate::app::Workspace;
use crate::packs_ui::Backend;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_net::packs::{
    Detail, Downloaded, FirstNote, Found, NoteRef, PackError, PacksApi, Published, Search, Sort, Summary,
};
use std::sync::{Arc, Mutex};

fn summary(i: usize, title: &str) -> Summary {
    Summary {
        id: format!("pk_{:032x}", i),
        title: title.into(),
        description: format!("About {title}."),
        subject: "maths".into(),
        exam: Some("GCSE".into()),
        language: "en".into(),
        author: "Ana R.".into(),
        licence: "CC-BY-4.0".into(),
        version: 3,
        updated_at: 1_797_000_000,
        downloads: 1234,
    }
}

fn detail(s: &Summary) -> Detail {
    let notes: Vec<NoteRef> = (1..=5)
        .map(|i| NoteRef { key: format!("p{i}"), parent: (i > 1).then(|| "p1".to_string()), title: if i == 1 { s.title.clone() } else { format!("Note {i}") } })
        .collect();
    Detail {
        id: s.id.clone(),
        version: 3,
        versions: vec![1, 2, 3],
        title: s.title.clone(),
        description: s.description.clone(),
        subject: "maths".into(),
        exam: Some("GCSE".into()),
        language: "en".into(),
        tags: vec!["algebra".into()],
        licence: "CC-BY-4.0".into(),
        author: "Ana R.".into(),
        sha256: "a".repeat(64),
        bytes: 1000,
        pictures: 2,
        first_notes: vec![
            FirstNote { key: "p1".into(), title: s.title.clone(), markdown: "Start here.\n\nSee [[p2]].\n".into() },
            FirstNote { key: "p2".into(), title: "Note 2".into(), markdown: "# Brackets\n\nMultiply every term.\n".into() },
        ],
        notes,
        downloads: 1234,
        created_at: 1_790_000_000,
        updated_at: 1_797_000_000,
        listed: true,
        downloads_by_version: None,
    }
}

#[derive(Default)]
struct Fake {
    searches: Mutex<Vec<Search>>,
    details: Mutex<Vec<String>>,
    /// The next answer to anything, if not the usual.
    fail: Mutex<Option<PackError>>,
}

impl Fake {
    fn searches(&self) -> Vec<Search> {
        self.searches.lock().unwrap().clone()
    }
    fn failing(&self) -> Option<PackError> {
        self.fail.lock().unwrap().take()
    }
}

impl PacksApi for Fake {
    fn search(&self, s: &Search) -> Result<Found, PackError> {
        self.searches.lock().unwrap().push(s.clone());
        if let Some(e) = self.failing() {
            return Err(e);
        }
        let all = [summary(1, "GCSE Maths: Algebra basics"), summary(2, "Quadratics, slowly"), summary(3, "Photosynthesis")];
        let words = s.text.to_lowercase();
        let packs = all.into_iter().filter(|p| words.is_empty() || p.title.to_lowercase().contains(&words)).collect();
        Ok(Found { packs, page: 1, more: false })
    }
    fn detail(&self, id: &str, _: Option<&str>) -> Result<Detail, PackError> {
        self.details.lock().unwrap().push(id.to_string());
        if let Some(e) = self.failing() {
            return Err(e);
        }
        Ok(detail(&summary(1, "GCSE Maths: Algebra basics")))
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
    fn mine(&self, _: &str) -> Result<Vec<learning_skills_net::packs::MyPack>, PackError> {
        Ok(vec![])
    }
    fn report(&self, _: &str, _: &str, _: &str, _: &str) -> Result<(), PackError> {
        Err(PackError::NotFound)
    }
}

/// A workspace whose packs go to `fake`, or (`online` false) nowhere.
fn open<'a>(cx: &'a mut TestAppContext, online: bool) -> (Entity<Workspace>, Arc<Fake>, &'a mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let fake = Arc::new(Fake::default());
    let f = fake.clone();
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        let tokens = Arc::new(crate::account_client::MemoryTokens::default());
        let api = Arc::new(learning_skills_net::account::HttpAccount::new("https://packs.invalid"));
        cx.set_global(Backend { server: online.then(|| "https://api.example.test".to_string()), api, tokens, packs: f });
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, fake, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn find_packs(cx: &mut VisualTestContext) {
    cx.dispatch_action(crate::app::FindPacks);
    cx.run_until_parked();
}

fn view(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<PacksView> {
    ws.read_with(cx, |ws, _| ws.packs.find_view().expect("Find packs is open"))
}

fn titles(v: &Entity<PacksView>, cx: &mut VisualTestContext) -> Vec<String> {
    v.read_with(cx, |v, _| v.result_titles())
}

/// Past the typing pause, and the answer in.
fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
}

#[gpui::test]
fn with_no_server_find_packs_says_so_and_asks_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-find-offline-build");
    let (ws, fake, cx) = open(cx, false);
    find_packs(cx);
    assert!(cx.debug_bounds("packs-card").is_some());
    let v = view(&ws, cx);
    assert_eq!(v.read_with(cx, |v, _| v.notice()).as_deref(), Some("Packs aren\u{2019}t online yet."));
    assert!(fake.searches().is_empty());
}

#[gpui::test]
fn find_packs_searches_as_you_type_and_filters_by_subject_and_sort(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-find");
    let (ws, fake, cx) = open(cx, true);
    find_packs(cx);
    let v = view(&ws, cx);
    // Opening lists what's there.
    assert_eq!(fake.searches(), [Search::default()]);
    assert_eq!(titles(&v, cx), ["GCSE Maths: Algebra basics", "Quadratics, slowly", "Photosynthesis"]);
    assert!(cx.debug_bounds("packs-row-0").is_some());

    // Typing waits for a pause, then searches once.
    cx.simulate_input("quad");
    cx.run_until_parked();
    assert_eq!(fake.searches().len(), 1, "not on every key");
    settle(cx);
    assert_eq!(fake.searches().len(), 2);
    assert_eq!(fake.searches()[1].text, "quad");
    assert_eq!(titles(&v, cx), ["Quadratics, slowly"]);

    click(cx, "packs-subject-maths");
    assert_eq!(fake.searches().last().unwrap().subject.as_deref(), Some("maths"));
    click(cx, "packs-sort-downloads");
    let last = fake.searches().last().unwrap().clone();
    assert_eq!((last.text.as_str(), last.subject.as_deref(), last.sort), ("quad", Some("maths"), Sort::Downloads));
    click(cx, "packs-subject-all");
    assert_eq!(fake.searches().last().unwrap().subject, None);

    // Typing goes on in the field after a chip: nothing found says so.
    cx.simulate_input("zzz");
    settle(cx);
    assert_eq!(fake.searches().last().unwrap().text, "quadzzz");
    settle(cx);
    assert!(v.read_with(cx, |v, _| v.notice()).is_some_and(|n| n.starts_with("No packs match")));
}

#[gpui::test]
fn offline_says_your_notes_are_fine_and_try_again_searches_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-find-offline");
    let (ws, fake, cx) = open(cx, true);
    *fake.fail.lock().unwrap() = Some(PackError::Offline);
    find_packs(cx);
    let v = view(&ws, cx);
    assert_eq!(v.read_with(cx, |v, _| v.notice()).as_deref(), Some("Can't reach the server. Your notes are fine; try again when you're online."));
    assert!(titles(&v, cx).is_empty());
    click(cx, "packs-retry");
    assert_eq!(fake.searches().len(), 2);
    assert_eq!(titles(&v, cx).len(), 3);
    assert_eq!(v.read_with(cx, |v, _| v.notice()), None);
}

#[gpui::test]
fn a_pack_opens_read_only_with_its_notes_and_back_keeps_the_search(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-preview");
    let (ws, fake, cx) = open(cx, true);
    find_packs(cx);
    cx.simulate_input("algebra");
    settle(cx);
    click(cx, "packs-row-0");
    assert_eq!(fake.details.lock().unwrap().as_slice(), [format!("pk_{:032x}", 1)]);
    let v = view(&ws, cx);
    assert!(cx.debug_bounds("packs-preview").is_some());
    assert!(cx.debug_bounds("packs-download").is_some());
    // The first note's text, with its link shown as the linked note's title.
    assert_eq!(v.read_with(cx, |v, _| v.shown_note_text()).as_deref(), Some("Start here.\nSee Note 2."));
    click(cx, "packs-note-1");
    assert_eq!(v.read_with(cx, |v, _| v.shown_note_text()).as_deref(), Some("Brackets\nMultiply every term."));
    // A note whose text the server doesn't send before download.
    click(cx, "packs-note-4");
    assert_eq!(v.read_with(cx, |v, _| v.shown_note_text()), None);
    assert!(cx.debug_bounds("packs-note-later").is_some());

    click(cx, "packs-back");
    assert!(cx.debug_bounds("packs-preview").is_none());
    assert_eq!(titles(&v, cx), ["GCSE Maths: Algebra basics"]);
    assert_eq!(v.read_with(cx, |v, cx| v.query_text(cx)), "algebra");
}

#[gpui::test]
fn a_pack_removed_meanwhile_says_so(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-preview-gone");
    let (ws, fake, cx) = open(cx, true);
    find_packs(cx);
    *fake.fail.lock().unwrap() = Some(PackError::Gone("This pack was removed by its author.".into()));
    click(cx, "packs-row-0");
    let v = view(&ws, cx);
    assert_eq!(v.read_with(cx, |v, _| v.notice()).as_deref(), Some("This pack was removed by its author. Copies people downloaded are theirs to keep."));
    assert!(cx.debug_bounds("packs-download").is_none());
}

#[gpui::test]
fn escape_closes_find_packs(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-escape");
    let (ws, _, cx) = open(cx, true);
    find_packs(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("packs-card").is_none());
    assert!(ws.read_with(cx, |ws, _| ws.packs.find_view().is_none()));
}

#[test]
fn counts_and_licences_read_as_people_say_them() {
    assert_eq!([downloads(0), downloads(999), downloads(1000), downloads(1234), downloads(12_345), downloads(2_000_000)], ["0", "999", "1k", "1.2k", "12.3k", "2M"]);
    assert!(licence_line("CC-BY-4.0").contains("credit"));
    assert!(licence_line("personal-use").contains("own study"));
    assert_eq!(licence_line("something new"), "");
}

/// The server's refusals: a sentence written for people passes through;
/// a code or technical text gets the app's words, the raw text only behind
/// Copy Details (brand round 3, packs).
#[test]
fn the_servers_refusals_read_as_sentences() {
    use learning_skills_net::packs::PackError as E;
    const UPDATE: &str = "The server didn't take this. Check for an app update, then try again.";
    // (a) a pack the server couldn't read
    let bad_pack = E::Refused { code: "bad_pack".into(), message: "this pack can't be read: not a pack we can take: no notes".into() };
    assert_eq!(super::message(&bad_pack), UPDATE);
    assert!(super::details(&bad_pack).is_some_and(|d| d.contains("no notes")));
    // (c) someone else's pack
    let not_yours = E::NotYours("only its author can publish a new version".into());
    assert_eq!(super::message(&not_yours), "Only the pack's author can do that. Sign in with the account that published it.");
    assert_eq!(super::details(&not_yours), None);
    // (f) no message at all
    let bare = E::Refused { code: String::new(), message: "the server said no (418)".into() };
    assert_eq!(super::message(&bare), UPDATE);
    assert!(super::details(&bare).is_some_and(|d| d.contains("418")));
    // A sentence for people, under a code the app doesn't know: as it is.
    let said = E::Refused { code: "paused".into(), message: "Publishing is paused until 6 pm. Your notes are fine.".into() };
    assert_eq!(super::message(&said), "Publishing is paused until 6 pm. Your notes are fine.");
    assert_eq!(super::details(&said), None);
}
