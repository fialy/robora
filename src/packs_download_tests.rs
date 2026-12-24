//! Download…: where the copy goes, then the pack checked, imported into
//! the library, saved, and shown. In a whole `Workspace` on a temporary
//! library, against a fake server that serves a real pack.

use crate::app::Workspace;
use crate::packs_ui::Backend;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, RichText};
use learning_skills_net::packs::{
    Detail, Downloaded, FirstNote, Found, NoteRef, PackError, PacksApi, Published, Search, Summary,
};
use learning_skills_packs::{Meta, Pack};
use std::sync::{Arc, Mutex};

const ID: &str = "pk_0000000000000000000000000000000a";

fn png() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb([200, 10, 10]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn meta(title: &str) -> Meta {
    Meta {
        title: title.into(),
        description: "Practice with fractions.".into(),
        subject: "maths".into(),
        exam: None,
        language: "en".into(),
        tags: vec![],
        licence: "CC-BY-4.0".into(),
        author: "Ana R.".into(),
    }
}

/// An author's pack: "Fractions", with "Halves" (a picture) and "Thirds"
/// under it. `extra` changes its text, so its hash.
fn pack(extra: &str) -> Pack {
    let assets = std::env::temp_dir().join(format!("lsk-app-pack-{}-{}", std::process::id(), extra.len()));
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("half.png"), png()).unwrap();
    let mut lib = Library::new();
    let root = lib.create_note("Fractions", None).unwrap();
    let halves = lib.create_note("Halves", Some(root)).unwrap();
    lib.create_note("Thirds", Some(root)).unwrap();
    let mut t = Block::new(BlockId(1), BlockKind::Text);
    t.text = RichText::plain(format!("Start here.{extra}"));
    lib.get_mut(root).unwrap().blocks = vec![t];
    let pic = Block::new(BlockId(2), BlockKind::Image { src: "half.png".into(), alt: None, width: None });
    lib.get_mut(halves).unwrap().blocks = vec![pic];
    let built = learning_skills_packs::build(&lib, root, &assets, meta("Fractions")).unwrap();
    let _ = std::fs::remove_dir_all(&assets);
    built.pack
}

fn summary() -> Summary {
    Summary {
        id: ID.into(),
        title: "Fractions".into(),
        description: "Practice with fractions.".into(),
        subject: "maths".into(),
        exam: None,
        language: "en".into(),
        author: "Ana R.".into(),
        licence: "CC-BY-4.0".into(),
        version: 3,
        updated_at: 1_797_000_000,
        downloads: 12,
    }
}

fn detail(p: &Pack) -> Detail {
    let m = &p.manifest;
    Detail {
        id: ID.into(),
        version: 3,
        versions: vec![1, 2, 3],
        title: m.meta.title.clone(),
        description: m.meta.description.clone(),
        subject: m.meta.subject.clone(),
        exam: None,
        language: "en".into(),
        tags: vec![],
        licence: m.meta.licence.clone(),
        author: m.meta.author.clone(),
        sha256: m.sha256.clone(),
        bytes: 1000,
        pictures: m.pictures.len() as u32,
        first_notes: vec![FirstNote { key: "p1".into(), title: "Fractions".into(), markdown: p.notes[0].clone() }],
        notes: m.notes.iter().map(|n| NoteRef { key: n.key.clone(), parent: n.parent.clone(), title: n.title.clone() }).collect(),
        downloads: 12,
        created_at: 1_790_000_000,
        updated_at: 1_797_000_000,
        listed: true,
        downloads_by_version: None,
    }
}

/// What the fake serves on download.
#[derive(Clone, Copy, PartialEq)]
enum Serve {
    /// The pack previewed, with its hash.
    Same,
    /// Another pack: the author published a new version meanwhile.
    Changed,
    /// The pack previewed, but the header names another hash.
    WrongHeader,
    /// Bytes that aren't a pack, under the previewed hash.
    Garbage,
    /// A pack with a crafted drawing, with its own hash.
    Crafted,
    Offline,
}

struct Fake {
    pack: Pack,
    serve: Mutex<Serve>,
    downloads: Mutex<Vec<(String, u32, Option<String>)>>,
}

impl PacksApi for Fake {
    fn search(&self, _: &Search) -> Result<Found, PackError> {
        Ok(Found { packs: vec![summary()], page: 1, more: false })
    }
    fn detail(&self, _: &str, _: Option<&str>) -> Result<Detail, PackError> {
        Ok(detail(&self.pack))
    }
    fn download(&self, id: &str, version: u32, token: Option<&str>) -> Result<Downloaded, PackError> {
        self.downloads.lock().unwrap().push((id.into(), version, token.map(str::to_string)));
        let sha = self.pack.manifest.sha256.clone();
        match *self.serve.lock().unwrap() {
            Serve::Same => Ok(Downloaded { zip: self.pack.to_zip().unwrap(), version, sha256: sha }),
            Serve::Changed => {
                let other = pack(" Now with more.");
                Ok(Downloaded { zip: other.to_zip().unwrap(), version: version + 1, sha256: other.manifest.sha256.clone() })
            }
            Serve::WrongHeader => Ok(Downloaded { zip: self.pack.to_zip().unwrap(), version, sha256: "b".repeat(64) }),
            Serve::Garbage => Ok(Downloaded { zip: b"PK not really".to_vec(), version, sha256: sha }),
            Serve::Crafted => {
                let p = with_svg(CIRCLE);
                Ok(Downloaded { zip: p.to_zip().unwrap(), version, sha256: p.manifest.sha256.clone() })
            }
            Serve::Offline => Err(PackError::Offline),
        }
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

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, Arc<Fake>, &mut VisualTestContext) {
    open_with(cx, pack(""))
}

fn open_with(cx: &mut TestAppContext, pack: Pack) -> (Entity<Workspace>, Arc<Fake>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let fake = Arc::new(Fake { pack, serve: Mutex::new(Serve::Same), downloads: Mutex::new(vec![]) });
    let f = fake.clone();
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        let tokens = Arc::new(crate::account_client::MemoryTokens::default());
        let api = Arc::new(learning_skills_net::account::HttpAccount::new("https://packs.invalid"));
        cx.set_global(Backend { server: Some("https://api.example.test".into()), api, tokens, packs: f });
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, fake, cx)
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx.debug_bounds(Box::leak(selector.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

/// Find packs, the pack, Download….
fn to_the_sheet(cx: &mut VisualTestContext) {
    cx.dispatch_action(crate::app::FindPacks);
    cx.run_until_parked();
    click(cx, "packs-row-0");
    click(cx, "packs-download");
    assert!(cx.debug_bounds("download-sheet").is_some(), "the sheet asks where");
}

fn note(ws: &Entity<Workspace>, title: &str, parent: Option<DocId>, cx: &mut VisualTestContext) -> DocId {
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.create_note(title, parent).unwrap()))
}

/// Every note, the tree walked from the top.
fn all(lib: &Library) -> Vec<DocId> {
    let mut out = Vec::new();
    let mut stack: Vec<DocId> = lib.roots().to_vec();
    while let Some(id) = stack.pop() {
        out.push(id);
        stack.extend(lib.children(id).iter().copied());
    }
    out
}

fn titled(lib: &Library, title: &str) -> Vec<DocId> {
    all(lib).into_iter().filter(|&i| lib.get(i).is_some_and(|d| d.title.text == title)).collect()
}

fn note_count(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| all(ws.lib(cx)).len())
}

fn files(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[gpui::test]
fn at_the_top_by_default_the_copy_is_made_saved_and_shown(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-top");
    let (ws, fake, cx) = open(cx);
    to_the_sheet(cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.packs.download_label()).as_deref(), Some("Download 3 notes"));
    assert_eq!(ws.read_with(cx, |ws, _| ws.packs.download_target()), Some(None), "At the top, chosen");
    click(cx, "download-go");

    // Asked once, for the version previewed, signed out: no token.
    assert_eq!(fake.downloads.lock().unwrap().as_slice(), [(ID.to_string(), 3, None)]);
    let (root, kids, attribution, current, roots) = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let root = titled(lib, "Fractions")[0];
        let kids: Vec<String> = lib.children(root).iter().map(|&k| lib.get(k).unwrap().title.text.clone()).collect();
        let last = lib.get(root).unwrap().blocks.last().unwrap().text.text.clone();
        (root, kids, last, ws.current, lib.roots().to_vec())
    });
    assert!(roots.contains(&root), "at the top");
    assert_eq!(kids, ["Halves", "Thirds"]);
    let today = learning_skills_packs::long_date(crate::persistence::now());
    assert_eq!(attribution, format!("From \u{201C}Fractions\u{201D} by Ana R., version 3. Licence: CC BY 4.0. Downloaded {today}."));
    assert_eq!(current, Some(root), "the copy is open");
    assert!(cx.debug_bounds("packs-card").is_none() && cx.debug_bounds("download-sheet").is_none());
    assert_eq!(ws.read_with(cx, |ws, _| ws.packs.toast_text()).as_deref(), Some("Downloaded to the top. 3 notes."));
    assert!(cx.debug_bounds("packs-toast").is_some());

    // Saved: the database has the copy, and its picture is in assets,
    // waiting to go to the hub.
    let saved = crate::persistence::load_at(&crate::persistence::db_path()).unwrap();
    assert_eq!(titled(&saved, "Fractions").len(), 1);
    assert_eq!(titled(&saved, "Halves").len(), 1);
    let name = fake.pack.manifest.pictures[0].file.clone();
    assert!(crate::persistence::assets_dir().join(&name).is_file(), "{name} written");
    let mut row = None;
    crate::persistence::with_conn(|c| row = learning_skills_store::assets::get(c, &name).unwrap());
    let row = row.expect("a row for the picture");
    assert!(row.have && !row.pushed, "here, not yet pushed");
}

#[gpui::test]
fn a_picked_note_gets_the_copy_and_the_way_to_it_opens(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-under");
    let (ws, _, cx) = open(cx);
    let maths = note(&ws, "Maths", None, cx);
    let algebra = note(&ws, "Algebra", Some(maths), cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.collapsed.insert(maths)));
    to_the_sheet(cx);
    // The tree starts folded: Algebra shows once Maths is opened.
    assert!(cx.debug_bounds(Box::leak(format!("download-row-{}", algebra.0).into_boxed_str())).is_none());
    click(cx, &format!("download-fold-{}", maths.0));
    click(cx, &format!("download-row-{}", algebra.0));
    assert_eq!(ws.read_with(cx, |ws, _| ws.packs.download_target()), Some(Some(algebra)));
    assert!(ws.read_with(cx, |ws, cx| ws.packs.download_where(ws.lib(cx))).is_some_and(|w| w.contains("go under Algebra")));
    click(cx, "download-go");

    let (parent, open) = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let root = titled(lib, "Fractions")[0];
        (lib.parent(root), !ws.sh(cx).collapsed.contains(&maths) && !ws.sh(cx).collapsed.contains(&algebra))
    });
    assert_eq!(parent, Some(algebra));
    assert!(open, "the sidebar shows the copy");
    assert_eq!(ws.read_with(cx, |ws, _| ws.packs.toast_text()).as_deref(), Some("Downloaded to Algebra. 3 notes."));
}

#[gpui::test]
fn a_download_that_fails_or_doesnt_check_out_writes_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-fail");
    let (ws, fake, cx) = open(cx);
    let before = note_count(&ws, cx);
    to_the_sheet(cx);
    for (serve, says) in [
        (Serve::Offline, "Can't reach the server. Your notes are fine; try again when you're online."),
        (Serve::Changed, "This pack changed while you were looking. Open it again to see the new version; nothing was added."),
        (Serve::WrongHeader, "The download didn't check out, so nothing was added. Try again."),
        (Serve::Garbage, "The download didn't check out, so nothing was added. Try again."),
    ] {
        *fake.serve.lock().unwrap() = serve;
        click(cx, "download-go");
        assert_eq!(ws.read_with(cx, |ws, _| ws.packs.download_error()).as_deref(), Some(says));
        assert!(cx.debug_bounds("download-error").is_some());
        assert!(cx.debug_bounds("download-sheet").is_some(), "still asking");
        assert_eq!(note_count(&ws, cx), before, "no note made");
        assert!(ws.read_with(cx, |ws, _| ws.packs.toast_text()).is_none());
    }
    assert_eq!(files(&crate::persistence::assets_dir()), 0, "no picture written");
    let saved = crate::persistence::load_at(&crate::persistence::db_path()).unwrap();
    assert!(titled(&saved, "Fractions").is_empty());

    // And then it works.
    *fake.serve.lock().unwrap() = Serve::Same;
    click(cx, "download-go");
    assert_eq!(note_count(&ws, cx), before + 3);
}

#[gpui::test]
fn signed_in_the_download_counts_for_the_account(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-token");
    let (_ws, fake, cx) = open(cx);
    cx.update(|_, cx| {
        let b = cx.global::<Backend>().clone();
        let saved = serde_json::json!({ "v": 1, "server": "https://api.example.test", "email": "sam@example.org", "device_id": "d1", "token": "tok-123" });
        b.tokens.set(&saved.to_string()).unwrap();
    });
    to_the_sheet(cx);
    click(cx, "download-go");
    assert_eq!(fake.downloads.lock().unwrap()[0].2.as_deref(), Some("tok-123"));
}

#[gpui::test]
fn cancel_and_escape_close_the_sheet_and_keep_the_preview(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-cancel");
    let (ws, fake, cx) = open(cx);
    let before = note_count(&ws, cx);
    to_the_sheet(cx);
    click(cx, "download-cancel");
    assert!(cx.debug_bounds("download-sheet").is_none());
    assert!(cx.debug_bounds("packs-preview").is_some());
    click(cx, "packs-download");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("download-sheet").is_none());
    assert!(cx.debug_bounds("packs-preview").is_some(), "Esc closes only the sheet");
    assert!(fake.downloads.lock().unwrap().is_empty());
    assert_eq!(note_count(&ws, cx), before);
}

/// Three clip paths in a circle: crashes usvg on any stack.
const CIRCLE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><clipPath id="a0"><rect width="10" height="10" clip-path="url(#a1)"/></clipPath><clipPath id="a1"><rect width="10" height="10" clip-path="url(#a2)"/></clipPath><clipPath id="a2"><rect width="10" height="10" clip-path="url(#a0)"/></clipPath></defs><rect width="50" height="50" clip-path="url(#a0)"/></svg>"#;
const DRAWING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="20" height="10"/></svg>"#;

/// A pack "Shapes" of one note showing `svg`.
fn with_svg(svg: &str) -> Pack {
    let assets = std::env::temp_dir().join(format!("lsk-app-pack-svg-{}-{}", std::process::id(), svg.len()));
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("d.svg"), svg).unwrap();
    let mut lib = Library::new();
    let root = lib.create_note("Shapes", None).unwrap();
    lib.get_mut(root).unwrap().blocks = vec![Block::new(BlockId(1), BlockKind::Image { src: "d.svg".into(), alt: None, width: None })];
    let built = learning_skills_packs::build(&lib, root, &assets, meta("Shapes")).unwrap();
    let _ = std::fs::remove_dir_all(&assets);
    built.pack
}

/// The Mac's SVG helper, as these tests see it: what it was asked, and
/// "bad" for the crafted drawing.
#[derive(Default)]
struct Helper {
    asked: Mutex<usize>,
}

impl learning_skills_pictures::helper::SvgPictures for Helper {
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), learning_skills_pictures::helper::HelperError> {
        *self.asked.lock().unwrap() += 1;
        if bytes == CIRCLE.as_bytes() { Err(learning_skills_pictures::helper::HelperError::Bad("it crashed the helper".into())) } else { Ok((30, 10)) }
    }
    fn render(&self, _: &[u8], width: u32) -> Result<image::RgbaImage, learning_skills_pictures::helper::HelperError> {
        Ok(image::RgbaImage::new(width, 1))
    }
}

/// Test 2: a downloaded pack with a crafted drawing is refused by the
/// Mac's helper, nothing is written, and the app goes on (with the old
/// in-process check, the drawing crashes it); test 3: an ordinary pack
/// with a drawing imports as before, the drawing written.
#[gpui::test]
fn a_pack_with_a_crafted_drawing_is_refused_and_an_ordinary_one_imports(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-svg");
    let helper = Arc::new(Helper::default());
    crate::svg::set_pictures_for_tests(Some(helper.clone()));
    let (ws, fake, cx) = open_with(cx, with_svg(DRAWING));
    let before = note_count(&ws, cx);
    to_the_sheet(cx);
    *fake.serve.lock().unwrap() = Serve::Crafted;
    click(cx, "download-go");
    assert_eq!(ws.read_with(cx, |ws, _| ws.packs.download_error()).as_deref(), Some("This pack has a drawing that can't be shown, so nothing was added."));
    assert!(*helper.asked.lock().unwrap() >= 1, "the helper was asked");
    assert_eq!(note_count(&ws, cx), before, "no note made");
    assert_eq!(files(&crate::persistence::assets_dir()), 0, "no picture written");

    *fake.serve.lock().unwrap() = Serve::Same;
    click(cx, "download-go");
    assert_eq!(note_count(&ws, cx), before + 1);
    let dir = crate::persistence::assets_dir();
    let written: Vec<Vec<u8>> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| std::fs::read(e.path()).unwrap()).collect();
    assert_eq!(written, [DRAWING.as_bytes().to_vec()]);
    crate::svg::set_pictures_for_tests(None);
}

/// Drawings that take too long to check: said so, with no "try again",
/// which wouldn't help (brand round 3, packs).
#[test]
fn drawings_too_slow_to_check_say_so() {
    assert_eq!(super::unpacked(learning_skills_packs::PackError::TooSlow), "Its drawings take too long to check, so nothing was added.");
}

/// A pack that couldn't be added: nothing changed, the disk's action only
/// for a full disk, the raw error only in Copy Details.
#[test]
fn a_pack_that_couldnt_be_added_says_what_to_do() {
    use learning_skills_packs::PackError as P;
    let (shown, details) = super::not_added(P::Io("a picture couldn't be saved: No space left on device (os error 28)".into()));
    assert_eq!(shown, "The pack couldn't be added, so nothing was changed. Check there's room on the disk, then try again.");
    assert!(details.unwrap().contains("os error 28"));
    let (shown, details) = super::not_added(P::Io("a picture couldn't be saved: Permission denied (os error 13)".into()));
    assert_eq!(shown, "The pack couldn't be added, so nothing was changed. Try again.");
    assert!(details.unwrap().contains("os error 13"));
    let (shown, details) = super::not_added(P::NoSuchNote);
    assert_eq!(shown, "That note isn't there any more. Choose another place.");
    assert_eq!(details, None);
}

/// The error's Copy Details is drawn when it has details, and copies the
/// raw error; the error alone has none.
#[gpui::test]
fn a_pack_that_couldnt_be_added_offers_copy_details(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("packs-download-details");
    let (ws, _api, cx) = open(cx);
    to_the_sheet(cx);
    let set = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, e: learning_skills_packs::PackError| {
        ws.update(cx, |ws, cx| {
            let (shown, details) = super::not_added(e);
            let s = ws.packs.download.as_mut().unwrap();
            s.error = Some(shown);
            s.error_details = details;
            cx.notify();
        });
        cx.run_until_parked();
    };
    set(&ws, cx, learning_skills_packs::PackError::NoSuchNote);
    assert!(cx.debug_bounds("download-error").is_some());
    assert!(cx.debug_bounds("download-copy-details").is_none(), "nothing behind it");
    set(&ws, cx, learning_skills_packs::PackError::Io("a picture couldn't be saved: No space left on device (os error 28)".into()));
    click(cx, "download-copy-details");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(copied.contains("os error 28"), "{copied}");
}
