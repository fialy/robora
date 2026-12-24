//! Publish…: the details, the check of what will be public, then the
//! upload. In a whole `Workspace` on a temporary library, against a fake
//! server: never the network or the Keychain.

use crate::account_client::MemoryTokens;
use crate::app::Workspace;
use crate::packs_ui::Backend;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};
use learning_skills_engine::account::TokenStore;
use learning_skills_net::packs::{Detail, Downloaded, Found, PackError, PacksApi, Published, Search};
use learning_skills_packs::Pack;
use std::sync::{Arc, Mutex};

const SERVER: &str = "https://api.example.test";
const ID: &str = "pk_0000000000000000000000000000000b";

/// One publish call, as the server got it.
#[derive(Debug, Clone)]
struct Sent {
    token: String,
    into: Option<String>,
    pack: Pack,
    sha256: String,
}

#[derive(Default)]
struct Fake {
    sent: Mutex<Vec<Sent>>,
    /// The next answer to Publish, if not success.
    fail: Mutex<Option<PackError>>,
}

impl Fake {
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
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
        let pack = Pack::from_zip(zip, &crate::svg::PackSvgs(crate::svg::pictures())).expect("the zip sent is a pack");
        self.sent.lock().unwrap().push(Sent { token: token.into(), into: into.map(str::to_string), pack, sha256: sha256.into() });
        if let Some(e) = self.fail.lock().unwrap().take() {
            return Err(e);
        }
        Ok(Published { id: ID.into(), version: 1, sha256: sha256.into() })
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

struct Opened<'a> {
    ws: Entity<Workspace>,
    fake: Arc<Fake>,
    cx: &'a mut VisualTestContext,
    /// "Algebra", with "Brackets" under it.
    root: DocId,
    brackets: DocId,
}

fn open(cx: &mut TestAppContext, online: bool, signed_in: bool) -> Opened<'_> {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let fake = Arc::new(Fake::default());
    let f = fake.clone();
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        let tokens = Arc::new(MemoryTokens::default());
        if signed_in {
            let saved = serde_json::json!({ "v": 1, "server": SERVER, "email": "sam@example.org", "device_id": "d1", "token": "tok-pub" });
            tokens.set(&saved.to_string()).unwrap();
        }
        let api = Arc::new(learning_skills_net::account::HttpAccount::new("https://packs.invalid"));
        cx.set_global(Backend { server: online.then(|| SERVER.to_string()), api, tokens, packs: f });
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    let (root, brackets) = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let root = sh.library.create_note("Algebra", None).unwrap();
            let brackets = sh.library.create_note("Brackets", Some(root)).unwrap();
            sh.library.get_mut(root).unwrap().blocks = vec![text("Start with brackets.")];
            sh.library.get_mut(brackets).unwrap().blocks = vec![text("Multiply every term.")];
            (root, brackets)
        })
    });
    Opened { ws, fake, cx, root, brackets }
}

fn text(s: &str) -> Block {
    let mut b = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Text);
    b.text = RichText::plain(s);
    b
}

fn set_body(o: &mut Opened, id: DocId, s: &str) {
    o.ws.update(o.cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.get_mut(id).unwrap().blocks = vec![text(s)]));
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

/// Every one of `selectors` is drawn inside the sheet, where it can be
/// clicked (a long line once pushed a button past the card's edge).
fn inside_the_sheet(cx: &mut VisualTestContext, selectors: &[&str]) {
    let card = cx.debug_bounds("publish-sheet").expect("the sheet");
    for s in selectors {
        let b = cx.debug_bounds(Box::leak(s.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{s} isn't drawn"));
        assert!(b.left() >= card.left() && b.right() <= card.right() && b.top() >= card.top() && b.bottom() <= card.bottom(), "{s} at {b:?} is outside the sheet {card:?}");
    }
}

fn publish(o: &mut Opened) {
    let root = o.root;
    o.ws.update_in(o.cx, |ws, window, cx| ws.open_publish(root, window, cx));
    o.cx.run_until_parked();
}

fn type_in(o: &mut Opened, field: &str, s: &str) {
    let f = o.ws.read_with(o.cx, |ws, _| ws.packs.publish_field(field)).unwrap_or_else(|| panic!("no {field} field"));
    f.update(o.cx, |f, cx| f.set_text(s, cx));
    o.cx.run_until_parked();
}

fn step(o: &mut Opened) -> Option<&'static str> {
    o.ws.read_with(o.cx, |ws, _| ws.packs.publish_step())
}

fn notice(o: &mut Opened) -> Option<String> {
    o.ws.read_with(o.cx, |ws, _| ws.packs.publish_notice())
}

/// Details filled in, then to the check.
fn to_the_check(o: &mut Opened) {
    publish(o);
    type_in(o, "description", "Brackets, one idea per note.");
    if o.ws.read_with(o.cx, |ws, _| ws.packs.publish_field("author").is_some()) {
        type_in(o, "author", "Sam K.");
    }
    click(o.cx, "publish-subject-maths");
    click(o.cx, "publish-continue");
    assert_eq!(step(o), Some("check"));
}

#[gpui::test]
fn not_online_publish_isnt_offered(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-offline-build");
    let mut o = open(cx, false, false);
    publish(&mut o);
    assert_eq!(step(&mut o), None);
    assert!(!drawn(o.cx, "publish-sheet"));
}

#[gpui::test]
fn a_branch_is_published_after_the_details_and_the_check(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-happy");
    let mut o = open(cx, true, true);
    publish(&mut o);
    assert!(drawn(o.cx, "publish-sheet"));
    assert_eq!(step(&mut o), Some("details"));
    // The title comes from the note; the name is asked the first time.
    let title = o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_field("title").unwrap().read(cx).text().to_string());
    assert_eq!(title, "Algebra");
    assert!(drawn(o.cx, "publish-author"));
    inside_the_sheet(o.cx, &["publish-continue", "publish-cancel", "publish-licence-personal-use", "publish-author"]);

    // An email isn't a name: refused here, nothing built.
    type_in(&mut o, "author", "sam@example.org");
    click(o.cx, "publish-continue");
    assert_eq!(step(&mut o), Some("details"));
    assert!(notice(&mut o).is_some_and(|n| n.contains("name")), "{:?}", notice(&mut o));

    type_in(&mut o, "author", "Sam K.");
    type_in(&mut o, "description", "Brackets, one idea per note.");
    type_in(&mut o, "tags", "algebra, brackets");
    click(o.cx, "publish-subject-maths");
    click(o.cx, "publish-licence-CC-BY-SA-4.0");
    click(o.cx, "publish-continue");
    assert_eq!(step(&mut o), Some("check"));
    assert!(drawn(o.cx, "publish-notes"));
    // Not until the author says it's theirs to share.
    assert!(!o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
    click(o.cx, "publish-permission");
    assert!(o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
    inside_the_sheet(o.cx, &["publish-go", "publish-cancel", "publish-permission"]);
    click(o.cx, "publish-go");

    let sent = o.fake.sent();
    assert_eq!(sent.len(), 1);
    let s = &sent[0];
    assert_eq!((s.token.as_str(), s.into.as_deref()), ("tok-pub", None));
    assert_eq!(s.sha256, s.pack.manifest.sha256, "the hash checked is the pack's own");
    let m = &s.pack.manifest.meta;
    assert_eq!((m.title.as_str(), m.description.as_str(), m.subject.as_str(), m.licence.as_str(), m.author.as_str()), ("Algebra", "Brackets, one idea per note.", "maths", "CC-BY-SA-4.0", "Sam K."));
    assert_eq!(m.tags, ["algebra", "brackets"]);
    let titles: Vec<&str> = s.pack.manifest.notes.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, ["Algebra", "Brackets"]);

    assert!(!drawn(o.cx, "publish-sheet"), "closed");
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.packs.toast_text()).as_deref(), Some("Published \u{201C}Algebra\u{201D}. 2 notes."));
    // The name is kept, and not asked again.
    assert_eq!(crate::persistence::read_meta(super::AUTHOR_KEY).as_deref(), Some("Sam K."));
    publish(&mut o);
    assert!(!drawn(o.cx, "publish-author"));
}

#[gpui::test]
fn a_key_in_a_link_or_a_path_blocks_until_taken_out(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-blocked");
    let mut o = open(cx, true, true);
    let b = o.brackets;
    set_body(&mut o, b, "The sheet: /Users/sam/Desktop/worksheet.pdf");
    to_the_check(&mut o);
    let (blocks, warns) = o.ws.read_with(o.cx, |ws, _| ws.packs.publish_findings());
    assert_eq!(blocks, ["Brackets, line 1: a path on a computer"]);
    assert!(warns.is_empty());
    assert!(drawn(o.cx, "publish-block-0"));
    click(o.cx, "publish-permission");
    assert!(!o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)), "blocked");
    click(o.cx, "publish-go");
    assert!(o.fake.sent().is_empty(), "nothing sent");

    // Taken out, then checked again: it can go.
    set_body(&mut o, b, "The sheet is in class.");
    click(o.cx, "publish-check-again");
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.packs.publish_findings()), (vec![], vec![]));
    assert!(o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
}

#[gpui::test]
fn an_email_asks_to_be_kept_before_publishing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-warn");
    let mut o = open(cx, true, true);
    let r = o.root;
    set_body(&mut o, r, "Questions to sam.k@school.example");
    to_the_check(&mut o);
    let (blocks, warns) = o.ws.read_with(o.cx, |ws, _| ws.packs.publish_findings());
    assert!(blocks.is_empty());
    assert_eq!(warns, ["Algebra, line 1: an email address"]);
    click(o.cx, "publish-permission");
    assert!(!o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)), "not until it's kept");
    inside_the_sheet(o.cx, &["publish-keep-0", "publish-show-0"]);
    click(o.cx, "publish-keep-0");
    assert!(o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
    // Undo takes it back: not ready again.
    click(o.cx, "publish-undo-0");
    assert!(!o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
    click(o.cx, "publish-keep-0");
    click(o.cx, "publish-go");
    assert_eq!(o.fake.sent().len(), 1);
}

#[gpui::test]
fn show_opens_the_note_and_keeps_what_was_typed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-show");
    let mut o = open(cx, true, true);
    let b = o.brackets;
    set_body(&mut o, b, "Call 06-12345678 after class");
    to_the_check(&mut o);
    click(o.cx, "publish-show-0");
    assert!(!drawn(o.cx, "publish-sheet"));
    assert_eq!(o.ws.read_with(o.cx, |ws, _| ws.current), Some(b));
    publish(&mut o);
    let d = o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_field("description").unwrap().read(cx).text().to_string());
    assert_eq!(d, "Brackets, one idea per note.", "the draft is kept");
}

#[gpui::test]
fn notes_changed_after_the_check_are_checked_again_not_sent(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-changed");
    let mut o = open(cx, true, true);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    let b = o.brackets;
    set_body(&mut o, b, "Multiply every term, then simplify.");
    click(o.cx, "publish-go");
    assert!(o.fake.sent().is_empty(), "not what was checked");
    assert_eq!(step(&mut o), Some("check"));
    assert!(notice(&mut o).is_some_and(|n| n.contains("changed")));
    click(o.cx, "publish-go");
    assert_eq!(o.fake.sent().len(), 1, "the new check, then it goes");
}

#[gpui::test]
fn the_servers_refusals_say_what_to_do(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-refused");
    let mut o = open(cx, true, true);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    for (e, says, retry) in [
        (PackError::Offline, "Can't reach the server. Your notes are fine; try again when you're online.", true),
        (PackError::Busy, "The pack server is busy. Nothing was sent. Try again in a minute.", true),
        (PackError::Limit { which: "per_day".into(), message: "3 a day".into() }, "You've published the most packs for today. You can publish again tomorrow.", false),
        (PackError::Limit { which: "packs".into(), message: "20".into() }, "You have the most packs one account can have. Unpublish one to publish another.", false),
        (PackError::PrivateData("This pack holds a path on a computer: /Users/x. Take it out and publish again.".into()), "The server didn't publish this. This pack holds a path on a computer: /Users/x. Take it out and publish again.", false),
    ] {
        *o.fake.fail.lock().unwrap() = Some(e);
        click(o.cx, "publish-go");
        assert_eq!(notice(&mut o).as_deref(), Some(says));
        assert!(drawn(o.cx, "publish-sheet"), "still open");
        assert_eq!(drawn(o.cx, "publish-retry"), retry, "{says}");
        if retry {
            inside_the_sheet(o.cx, &["publish-retry", "publish-go"]);
        }
        assert!(o.ws.read_with(o.cx, |ws, _| ws.packs.toast_text()).is_none());
    }
    click(o.cx, "publish-go");
    assert!(!drawn(o.cx, "publish-sheet"), "and then it goes");
}

#[gpui::test]
fn signed_out_the_sheet_offers_sign_in_and_sends_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-signed-out");
    let mut o = open(cx, true, false);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    assert!(!o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
    assert!(drawn(o.cx, "publish-sign-in"));
    inside_the_sheet(o.cx, &["publish-sign-in"]);
    click(o.cx, "publish-sign-in");
    assert!(drawn(o.cx, "sign-in-card"), "the sign-in sheet, over Publish");
    assert!(o.fake.sent().is_empty());
}

#[gpui::test]
fn signed_out_by_the_server_says_sign_in_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-expired");
    let mut o = open(cx, true, true);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    *o.fake.fail.lock().unwrap() = Some(PackError::SignedOut);
    click(o.cx, "publish-go");
    assert_eq!(notice(&mut o).as_deref(), Some("Sign in to publish. Your sign-in on this Mac ended."));
    assert!(drawn(o.cx, "publish-sign-in"));
    // Signed out here too, so Sign in… can sign in again.
    assert_eq!(o.ws.read_with(o.cx, |_, cx| crate::packs_ui::account(cx)), crate::account_client::AccountState::SignedOut);
    click(o.cx, "publish-sign-in");
    assert!(drawn(o.cx, "sign-in-card"));
}

#[gpui::test]
fn the_row_menu_offers_publish(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-menu");
    let o = open(cx, true, true);
    let r = o.root;
    o.ws.update(o.cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.row_menu = Some(crate::sidebar::RowMenu {
            row: crate::sidebar::RowKey::Doc(r, crate::sidebar::Slot::Tree),
            pos: gpui::point(gpui::px(120.), gpui::px(120.)),
            corner: gpui::Anchor::TopLeft,
        });
        cx.notify();
    });
    o.cx.run_until_parked();
    click(o.cx, "row-menu-publish");
    assert!(drawn(o.cx, "publish-sheet"));
}

#[gpui::test]
fn a_locked_note_asks_before_it_goes_public(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-locked");
    let mut o = open(cx, true, true);
    let b = o.brackets;
    o.ws.update(o.cx, |ws, cx| ws.shared.update(cx, |sh, _| crate::persistence::save_changes(&mut sh.library)));
    // Brackets is hidden from the assistant: private by intent.
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[b], true).unwrap();
    });
    to_the_check(&mut o);
    let (blocks, warns) = o.ws.read_with(o.cx, |ws, _| ws.packs.publish_findings());
    assert!(blocks.is_empty());
    assert_eq!(warns, ["\u{201C}Brackets\u{201D} is locked from AI, so the assistant can\u{2019}t see it. Publish it anyway?"]);
    click(o.cx, "publish-permission");
    assert!(!o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)), "not until it's kept");
    inside_the_sheet(o.cx, &["publish-keep-0", "publish-show-0"]);
    click(o.cx, "publish-keep-0");
    assert!(o.ws.read_with(o.cx, |ws, cx| ws.packs.publish_ready(cx)));
    click(o.cx, "publish-go");
    assert_eq!(o.fake.sent().len(), 1);
}

/// The Mac's SVG helper, as these tests see it: what it was asked, and
/// "bad" for the crafted drawing (anything with a clip path).
#[derive(Default)]
struct Helper {
    asked: Mutex<usize>,
}

impl learning_skills_pictures::helper::SvgPictures for Helper {
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), learning_skills_pictures::helper::HelperError> {
        *self.asked.lock().unwrap() += 1;
        if String::from_utf8_lossy(bytes).contains("clip-path") { Err(learning_skills_pictures::helper::HelperError::Bad("it crashed the helper".into())) } else { Ok((30, 10)) }
    }
    fn render(&self, _: &[u8], _: u32) -> Result<image::RgbaImage, learning_skills_pictures::helper::HelperError> {
        unreachable!("publishing draws nothing")
    }
}

/// Three clip paths in a circle: crashes usvg on any stack.
const CIRCLE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><clipPath id="a0"><rect width="10" height="10" clip-path="url(#a1)"/></clipPath><clipPath id="a1"><rect width="10" height="10" clip-path="url(#a2)"/></clipPath><clipPath id="a2"><rect width="10" height="10" clip-path="url(#a0)"/></clipPath></defs><rect width="50" height="50" clip-path="url(#a0)"/></svg>"#;
const DRAWING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="20" height="10"/></svg>"#;

/// "Brackets" shows `svg` as `name` from the library's pictures.
fn with_drawing(o: &mut Opened, name: &str, svg: &str) {
    let dir = crate::persistence::assets_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), svg).unwrap();
    let b = o.brackets;
    let pic = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Image { src: name.into(), alt: None, width: None });
    o.ws.update(o.cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.get_mut(b).unwrap().blocks = vec![text("Multiply every term."), pic]));
}

/// A crafted drawing in the branch: the Mac's helper says it's bad, so
/// nothing is sent and the sheet says why; this program goes on (with
/// the old in-process check, the drawing crashes it).
#[gpui::test]
fn a_crafted_drawing_isnt_published_and_the_app_goes_on(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-crafted-svg");
    let helper = Arc::new(Helper::default());
    crate::svg::set_pictures_for_tests(Some(helper.clone()));
    let mut o = open(cx, true, true);
    with_drawing(&mut o, "loop.svg", CIRCLE);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    click(o.cx, "publish-go");
    assert!(o.fake.sent().is_empty(), "nothing sent");
    assert!(*helper.asked.lock().unwrap() >= 1, "the helper was asked");
    assert!(notice(&mut o).is_some_and(|n| n.contains("drawings can't be shown")), "{:?}", notice(&mut o));
    assert!(drawn(o.cx, "publish-sheet"), "still open");
    crate::svg::set_pictures_for_tests(None);
}

/// An ordinary drawing: checked by the helper, then published with it.
#[gpui::test]
fn an_ordinary_drawing_is_published_as_before(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-ordinary-svg");
    let helper = Arc::new(Helper::default());
    crate::svg::set_pictures_for_tests(Some(helper.clone()));
    let mut o = open(cx, true, true);
    with_drawing(&mut o, "bar.svg", DRAWING);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    click(o.cx, "publish-go");
    let sent = o.fake.sent();
    assert_eq!(sent.len(), 1, "{:?}", notice(&mut o));
    assert_eq!(sent[0].pack.pictures, [DRAWING.as_bytes().to_vec()]);
    assert!(*helper.asked.lock().unwrap() >= 1, "the helper was asked");
    crate::svg::set_pictures_for_tests(None);
}

/// A field the server would refuse, said by the sheet in plain words and
/// one thing to do, before the crate's own "not a pack we can take"
/// (brand round 3, packs).
#[test]
fn a_detail_out_of_bounds_says_what_to_change() {
    use learning_skills_packs::{MAX_DESCRIPTION, MAX_EXAM, MAX_TAG, MAX_TITLE, Meta};
    let ok = Meta {
        title: "Fractions".into(),
        description: "Practice.".into(),
        subject: "maths".into(),
        exam: None,
        language: "en".into(),
        tags: vec!["fractions".into()],
        licence: "CC-BY-4.0".into(),
        author: "Sam".into(),
    };
    assert_eq!(super::detail_problem(&ok), None);
    let with = |f: &dyn Fn(&mut Meta)| {
        let mut m = ok.clone();
        f(&mut m);
        assert!(m.check().is_err(), "the crate refuses it too");
        super::detail_problem(&m).unwrap()
    };
    assert_eq!(with(&|m| m.title = "  ".into()), "Give the pack a title.");
    assert_eq!(with(&|m| m.title = "x".repeat(MAX_TITLE + 1)), format!("Shorten the title to {MAX_TITLE} characters."));
    assert_eq!(with(&|m| m.title = "Two\nlines".into()), "Put the title on one line.");
    assert_eq!(with(&|m| m.description = "x".repeat(MAX_DESCRIPTION + 1)), format!("Shorten the description to {MAX_DESCRIPTION} characters."));
    assert_eq!(with(&|m| m.exam = Some("x".repeat(MAX_EXAM + 1))), format!("Shorten the exam to {MAX_EXAM} characters."));
    assert_eq!(with(&|m| m.tags = vec!["x".repeat(MAX_TAG + 1)]), format!("Shorten each tag to {MAX_TAG} characters."));
}

/// The pack can't be built: what happened and what to do, never the
/// crate's "there's no such note" or "the pack is too big: …".
#[test]
fn a_pack_that_cant_be_built_says_what_to_do() {
    use learning_skills_packs::{MAX_NOTES, PackError as Built};
    assert_eq!(super::build_failed(&Built::NoSuchNote, 3), "That note was deleted, so it can't be published.");
    let big = super::build_failed(&Built::TooBig(format!("{} notes (at most {MAX_NOTES})", MAX_NOTES + 5)), MAX_NOTES + 5);
    assert_eq!(big, format!("This branch has {} notes, more than a pack may have ({MAX_NOTES}). Publish a smaller branch.", MAX_NOTES + 5));
}

/// The drawings' check before sending: plain words and one thing to do.
#[test]
fn a_drawings_refusal_says_what_to_do() {
    use learning_skills_packs::{MAX_SVGS, PackError as Built};
    let words = |e: Built| match super::drawings_refused(e) {
        PackError::Refused { message, .. } => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(words(Built::TooManySvgs(MAX_SVGS + 5)), format!("This pack has {} drawings, more than a pack may have ({MAX_SVGS}). Take some out, then publish again.", MAX_SVGS + 5));
    assert_eq!(words(Built::TooSlow), "Its drawings took too long to check, so it wasn't published. Take some drawings out, then publish again.");
    assert_eq!(super::drawings_refused(Built::TryLater("busy".into())), PackError::RetryLater);
    for e in [Built::TooManySvgs(MAX_SVGS + 5), Built::TooSlow] {
        let m = words(e);
        assert!(!m.contains("SVG") && !m.contains(" we "), "{m}");
    }
}

/// A refusal in the server's technical words: the app's line, and the raw
/// text behind the notice's Copy Details.
#[gpui::test]
fn a_technical_refusal_keeps_its_words_behind_copy_details(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("publish-technical");
    let mut o = open(cx, true, true);
    to_the_check(&mut o);
    click(o.cx, "publish-permission");
    *o.fake.fail.lock().unwrap() = Some(PackError::Refused { code: "bad_pack".into(), message: "this pack can't be read: no notes".into() });
    click(o.cx, "publish-go");
    assert_eq!(notice(&mut o).as_deref(), Some("The server didn't take this. Check for an app update, then try again."));
    click(o.cx, "publish-copy-details");
    let copied = o.cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(copied.contains("no notes"), "{copied}");
}
