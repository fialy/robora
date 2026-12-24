//! A phone for the app's tests: the Mac's real hub on 127.0.0.1
//! (`phone::test_hub`), and a real `learning_skills_engine` device paired
//! to it in this process, its library in the test's temporary folder.
//! Edit on the phone, `Phone::sync`, then `mac_round`: the Mac's own
//! round, as its sync loop runs it.
//!
//! Never the real library, never the network beyond loopback.

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{BlockKind, DocId};
use learning_skills_engine::Engine;

/// A paired phone. Its notes are `SYNC TEST …` ones.
pub(crate) struct Phone {
    pub engine: Engine,
    port: u16,
    token: String,
}

impl Phone {
    /// One of the Mac's own sync rounds with the phone: push what's
    /// pending, pull what the Mac's hub holds.
    pub fn sync(&self) {
        self.engine.sync_once("127.0.0.1".into(), self.port, self.token.clone(), true, 400).expect("the phone's round");
    }

    /// A round in which the phone's pictures don't go up (the connection
    /// drops at each upload): its notes go, their pictures wait for the
    /// next `sync`.
    pub fn sync_holding_pictures(&self) -> learning_skills_engine::SyncReport {
        let t = HoldPictures(learning_skills_net::HttpTransport::new(&format!("127.0.0.1:{}", self.port), &self.token));
        self.engine.sync_via(&t, true, 400).expect("the phone's round")
    }

    /// The phone's uid of the note titled `title`.
    pub fn uid(&self, title: &str) -> String {
        self.engine.tree().unwrap().into_iter().find(|r| r.title == title).unwrap_or_else(|| panic!("the phone has {title}")).uid
    }
}

/// The phone's transport with its picture uploads cut off (the seam for
/// a picture whose file comes a round after its block).
struct HoldPictures(learning_skills_net::HttpTransport);

impl learning_skills_sync::Transport for HoldPictures {
    fn push(&self, changes: &[learning_skills_sync::Change]) -> Result<learning_skills_sync::PushResult, learning_skills_sync::TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        self.0.pull(after, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        self.0.pull_from(from, limit)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<learning_skills_sync::Fetched>, learning_skills_sync::TransportError> {
        self.0.get_asset(name, png_width)
    }
    fn put_asset(&self, _: &str, _: &[u8], _: &str) -> Result<(), learning_skills_sync::TransportError> {
        Err(learning_skills_sync::TransportError::Offline)
    }
    fn put_file(&self, _: &str, _: &std::path::Path, _: &str) -> Result<(), learning_skills_sync::TransportError> {
        Err(learning_skills_sync::TransportError::Offline)
    }
}

/// A fresh library (the welcome notes) in a test window, with no update
/// check.
pub(crate) fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    (ws, cx)
}

/// The Mac's hub turned on (loopback, not advertised), and a phone paired
/// to it with a pairing code, as the iPhone pairs. The phone's library is
/// in `dir`, the test's temporary folder.
pub(crate) fn pair_phone(ws: &Entity<Workspace>, dir: &crate::persistence::TestDir, cx: &mut VisualTestContext) -> Phone {
    let hub = crate::phone::test_hub();
    let port = hub.server.port;
    let code = hub.server.new_code();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.phone_hub = Some(hub)));
    let folder = dir.0.join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    let engine = Engine::open(folder.join("library.db").to_string_lossy().into_owned(), "SYNC TEST iPhone".into()).expect("the phone's library");
    let token = engine.pair("127.0.0.1".into(), port, code).expect("paired").token;
    Phone { engine, port, token }
}

/// The hub stopped, at the end of a test.
pub(crate) fn stop_hub(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        if let Some(h) = ws.shared.update(cx, |s, _| s.phone_hub.take()) {
            h.server.stop();
        }
    });
}

/// One round of the Mac's sync, and what it shows after.
pub(crate) fn mac_round(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.sync_with_phones(cx));
    cx.run_until_parked();
    let error = ws.read_with(cx, |ws, cx| ws.sh(cx).phone_hub.as_ref().and_then(|h| h.error.clone()));
    assert_eq!(error, None, "the Mac's round");
}

/// The Mac's note for the phone's `uid`.
pub(crate) fn mac_id(uid: &str) -> DocId {
    let conn = crate::persistence::open().unwrap();
    let id: i64 = conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).expect("the Mac has the note");
    DocId(id as u64)
}

/// A note made on the phone, with `md` as its body, and on the Mac after a
/// round each. The Mac's id and the phone's uid.
pub(crate) fn note_from_phone(phone: &Phone, title: &str, md: &str, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, String) {
    let uid = phone.engine.create_note(None, title.into()).unwrap();
    phone.engine.set_markdown(uid.clone(), md.into()).unwrap();
    phone.sync();
    mac_round(ws, cx);
    (mac_id(&uid), uid)
}

fn open_note(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
    cx.run_until_parked();
}

fn texts(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().map(|b| b.text.text.clone()).collect())
}

/// 1 (title-dropped-notice.md, the gap 2s left): a rename on the phone,
/// then a later one here, saved. The Mac's round pulls the phone's
/// earlier title: `run_round` reports it, and the Mac's notice says it.
#[gpui::test]
fn a_title_clash_from_the_phone_reaches_the_notice(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("harness-title");
    let (ws, cx) = open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST trees", "One.", &ws, cx);
    phone.engine.rename(uid, "SYNC TEST plants".into()).unwrap();
    // Later here, by the clock, and saved before the phone's comes in.
    std::thread::sleep(std::time::Duration::from_millis(5));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            s.library.set_title(id, "SYNC TEST shrubs");
            crate::persistence::save_changes(&mut s.library);
        })
    });
    phone.sync();
    mac_round(&ws, cx);
    let notice = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text());
    assert_eq!(notice.as_deref(), Some(crate::phone::renamed_both("SYNC TEST shrubs", "SYNC TEST plants", "SYNC TEST iPhone").as_str()));
    let title = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).map(|d| d.title.text.clone()));
    assert_eq!(title.as_deref(), Some("SYNC TEST shrubs"), "ours, the later one, is kept");
    stop_hub(&ws, cx);
}

/// 2: the phone changes the note open on the Mac while the Mac's typing
/// in another paragraph isn't saved yet. After the Mac's round, the
/// editor has both.
#[gpui::test]
fn a_phone_edit_to_the_open_note_keeps_the_mac_s_typing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("harness-open-note");
    let (ws, cx) = open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST open", "First.\n\nSecond.", &ws, cx);
    open_note(&ws, id, cx);
    assert_eq!(texts(&ws, cx), ["First.", "Second."]);
    phone.engine.set_markdown(uid, "First.\n\nSecond, from the phone.".into()).unwrap();
    phone.sync();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: 6 }));
            ed.core.insert(" Typed on the Mac.");
        })
    });
    mac_round(&ws, cx);
    assert_eq!(texts(&ws, cx), ["First. Typed on the Mac.", "Second, from the phone."], "both");
    // And the Mac's typing reaches the phone.
    phone.sync();
    let md = phone.engine.markdown(phone.uid("SYNC TEST open")).unwrap();
    assert!(md.contains("First. Typed on the Mac."), "on the phone: {md}");
    stop_hub(&ws, cx);
}

/// 3: a picture added on the phone is a picture on the Mac, its file in
/// the Mac's assets folder, in the open note.
#[gpui::test]
fn a_picture_from_the_phone_shows_on_the_mac(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("harness-picture");
    let (ws, cx) = open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST picture", "Above.", &ws, cx);
    open_note(&ws, id, cx);
    let mut png = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba([200, 30, 30, 255])).write_to(&mut png, ::image::ImageFormat::Png).unwrap();
    let block = phone.engine.add_picture(uid, None, png.into_inner(), "png".into(), Some("sync-test".into())).unwrap();
    phone.sync();
    mac_round(&ws, cx);
    let src = ws.read_with(cx, |ws, cx| {
        let doc = &ws.editor.read(cx).core.doc;
        doc.blocks.iter().find(|b| b.id.0 == block).and_then(|b| match &b.kind {
            BlockKind::Image { src, .. } => Some(src.clone()),
            _ => None,
        })
    });
    let src = src.expect("the open note has the picture");
    let file = crate::editor::image::resolve(&src);
    assert!(file.starts_with(crate::persistence::assets_dir()), "in the Mac's assets: {file:?}");
    assert!(file.is_file(), "its file came: {file:?}");
    assert_eq!(::image::open(&file).unwrap().to_rgba8().get_pixel(0, 0).0, [200, 30, 30, 255], "the phone's picture");
    stop_hub(&ws, cx);
}

/// 4: the picture's block comes in one round, its file the next. The
/// first round shows the note with the picture still to come; after the
/// second, which brings only the file, the open note draws it. Today that
/// comes from the round's status notify, not `Event::AssetReady`: the
/// hub's `keep_asset` marks the file had before the round, so the round
/// finds nothing missing, and its "the Mac redraws a note waiting for
/// this picture" promises more than the code does (Later, desktop).
#[gpui::test]
fn a_picture_whose_file_comes_a_round_later_shows_when_it_comes(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("harness-picture-later");
    let (ws, cx) = open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST picture later", "Above.", &ws, cx);
    open_note(&ws, id, cx);
    let mut png = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba([30, 30, 200, 255])).write_to(&mut png, ::image::ImageFormat::Png).unwrap();
    let block = phone.engine.add_picture(uid, None, png.into_inner(), "png".into(), Some("sync-test".into())).unwrap();
    let held = phone.sync_holding_pictures();
    assert!(held.pushed > 0 && held.pictures_up == 0, "the block went, its file didn't: {held:?}");
    mac_round(&ws, cx);
    let src = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.editor.read(cx).core.doc.blocks.iter().find(|b| b.id.0 == block).and_then(|b| match &b.kind {
                BlockKind::Image { src, .. } => Some(src.clone()),
                _ => None,
            })
        })
    };
    let file = crate::editor::image::resolve(&src(cx).expect("the open note has the picture's block"));
    assert!(!file.is_file(), "its file isn't here yet: {file:?}");

    // Only the file goes now.
    let r = phone.engine.sync_once("127.0.0.1".into(), phone.port, phone.token.clone(), true, 400).expect("the phone's round");
    assert_eq!((r.pushed, r.pictures_up), (0, 1), "only the file: {r:?}");
    mac_round(&ws, cx);
    let shown = ws.update(cx, |ws, cx| ws.editor.update(cx, |_, cx| crate::editor::image::picture(&file, 400, cx)));
    assert!(!matches!(shown, crate::editor::image::Shown::Failed), "the open note draws the picture");
    assert!(file.is_file(), "its file came: {file:?}");
    assert_eq!(::image::open(&file).unwrap().to_rgba8().get_pixel(0, 0).0, [30, 30, 200, 255], "the phone's picture");
    assert!(src(cx).is_some(), "still in the open note");
    stop_hub(&ws, cx);
}
