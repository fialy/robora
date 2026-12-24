//! 2c (c2): an SVG the assistant looks at (`view_image`) or has just added
//! (`add_svg`'s reply) is drawn by the SVG helper on the caller's thread,
//! after the app has answered: never on the app's main thread, which
//! applies the call.

use super::*;
use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;

/// A stand-in helper: `bad` refuses every file; otherwise a 30×10 picture.
/// Every call's thread is kept.
struct Fake {
    bad: bool,
    gone: bool,
    threads: Mutex<Vec<ThreadId>>,
    /// The threads it drew on (`render`).
    drew: Mutex<Vec<ThreadId>>,
}

impl Fake {
    fn answer<T>(&self, ok: T) -> Result<T, HelperError> {
        self.threads.lock().unwrap().push(std::thread::current().id());
        if self.gone {
            Err(HelperError::Unavailable("it couldn't start".into()))
        } else if self.bad {
            Err(HelperError::Bad("it crashed the helper".into()))
        } else {
            Ok(ok)
        }
    }
}

impl SvgPictures for Fake {
    fn size(&self, _: &[u8]) -> Result<(u32, u32), HelperError> {
        self.answer((30, 10))
    }
    fn render(&self, _: &[u8], width: u32) -> Result<image::RgbaImage, HelperError> {
        self.drew.lock().unwrap().push(std::thread::current().id());
        self.answer(image::RgbaImage::new(width, (width / 3).max(1)))
    }
}

/// A stand-in for the app's main thread: applies each call to a library
/// with one note showing `drawing.svg`, the same fake helper set there
/// too, so a drawing made there would be seen. Its thread id.
fn app(f: Arc<Fake>, dir: std::path::PathBuf) -> (async_channel::Sender<Call>, ThreadId) {
    let (tx, rx) = async_channel::unbounded::<Call>();
    let (id_tx, id_rx) = mpsc::channel();
    std::thread::spawn(move || {
        crate::svg::set_pictures_for_tests(Some(f));
        crate::persistence::use_test_dir(&dir);
        let assets = crate::persistence::assets_dir();
        id_tx.send(std::thread::current().id()).unwrap();
        let mut lib = Library::new();
        let n = lib.add_for_tests("SYNC TEST drawing", None);
        lib.get_mut(n).unwrap().blocks = from_markdown("![](0123456789ab.svg)");
        while let Ok(call) = rx.recv_blocking() {
            let cx = crate::mcp::Ctx { assets: &assets, web_ok: false };
            let out = crate::mcp::apply(&mut lib, &cx, &Default::default(), &call.tool, &call.args);
            let _ = call.reply.send(out);
        }
    });
    (tx, id_rx.recv().unwrap())
}

fn setup(bad: bool, gone: bool) -> (Arc<Fake>, async_channel::Sender<Call>, ThreadId, crate::persistence::TestDir) {
    // A folder of its own each time: tests with the same flags run at once.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = crate::persistence::TestDir::new(&format!("svg-view-{bad}-{gone}-{n}"));
    let assets = dir.0.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("0123456789ab.svg"), SVG).unwrap();
    let f = Arc::new(Fake { bad, gone, threads: Mutex::new(Vec::new()), drew: Mutex::new(Vec::new()) });
    crate::svg::set_pictures_for_tests(Some(f.clone()));
    let (tx, main) = app(f.clone(), dir.0.clone());
    (f, tx, main, dir)
}

fn view() -> Value {
    json!({ "id_or_slug": "1" })
}

/// Two tests with the same flags (`view_image`'s and `add_svg`'s) ran in
/// one folder: one's cleanup deleted the other's drawing under it, and
/// the drawing wasn't shown (seen under load). Each setup has its own.
#[test]
fn each_setup_has_a_folder_of_its_own() {
    let (_f, _tx, _main, a) = setup(false, false);
    let (_g, _ty, _main2, b) = setup(false, false);
    assert_ne!(a.0, b.0);
    crate::svg::set_pictures_for_tests(None);
}

/// `view_image` from the app's own AI panel: drawn, and only here.
#[test]
fn view_image_is_drawn_off_the_apps_main_thread() {
    let (f, tx, main, _dir) = setup(false, false);
    let out = ask(&tx, "view_image".into(), view()).unwrap();
    let text = Value::Array(out.clone()).to_string();
    assert!(out.iter().any(|p| p["type"] == "image" && p["mimeType"] == "image/png"), "{text}");
    assert!(text.contains("[30×10, shown at") || text.contains("[30×10]") || text.contains("30×10"), "{text}");
    let threads = f.threads.lock().unwrap().clone();
    assert!(!threads.is_empty(), "the helper drew it");
    assert!(!threads.contains(&main), "never on the app's main thread");
    assert!(threads.iter().all(|&t| t == std::thread::current().id()), "on the caller's thread");
    crate::svg::set_pictures_for_tests(None);
}

/// A drawing the helper refuses is a plain error for the AI; nothing
/// undrawn is passed on.
#[test]
fn a_bad_drawing_viewed_is_a_plain_error() {
    let (f, tx, main, _dir) = setup(true, false);
    let out = ask(&tx, "view_image".into(), view()).unwrap();
    let text = Value::Array(out.clone()).to_string();
    assert!(text.contains("can't be shown") && text.contains("crashed"), "{text}");
    assert!(out.iter().all(|p| p["type"] == "text"), "only words: {text}");
    assert!(!f.threads.lock().unwrap().contains(&main));
    crate::svg::set_pictures_for_tests(None);
}

/// The helper gone: "try again", not "bad".
#[test]
fn a_drawing_viewed_while_the_helper_is_gone_is_try_again() {
    let (_f, tx, _main, _dir) = setup(false, true);
    let out = ask(&tx, "view_image".into(), view()).unwrap();
    let text = Value::Array(out).to_string();
    assert!(text.contains("try again") && !text.contains("not a picture"), "{text}");
    crate::svg::set_pictures_for_tests(None);
}

/// `add_svg`'s "this is how it looks" is drawn here too, after the app
/// has taken the drawing.
#[test]
fn add_svgs_reply_is_drawn_off_the_apps_main_thread() {
    let (f, tx, main, _dir) = setup(false, false);
    let out = ask(&tx, "add_svg".into(), json!({ "note": "1", "svg": SVG })).unwrap();
    let text = Value::Array(out.clone()).to_string();
    assert!(text.contains("This is how it looks"), "{text}");
    assert!(out.iter().any(|p| p["type"] == "image"), "{text}");
    assert!(!f.drew.lock().unwrap().is_empty(), "the helper drew it");
    assert!(!f.drew.lock().unwrap().contains(&main), "never drawn on the app's main thread");
    assert!(!f.threads.lock().unwrap().contains(&main), "never on the app's main thread");
    crate::svg::set_pictures_for_tests(None);
}

/// A part to draw that names a file outside the library's pictures (one
/// made elsewhere, say): refused in words, never read nor drawn.
#[test]
fn only_the_librarys_svgs_are_drawn() {
    let dir = crate::persistence::TestDir::new("svg-view-outside");
    let assets = crate::persistence::assets_dir();
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(dir.0.join("x.svg"), SVG).unwrap();
    std::fs::write(assets.join("0123456789ab.svg"), SVG).unwrap();
    std::fs::write(assets.join("0123456789ab.txt"), SVG).unwrap();
    let f = Arc::new(Fake { bad: false, gone: false, threads: Mutex::new(Vec::new()), drew: Mutex::new(Vec::new()) });
    crate::svg::set_pictures_for_tests(Some(f.clone()));
    let part = |p: String| json!({ "type": "lskills-svg-to-draw", "path": p, "label": "Picture" });
    for p in ["/etc/hosts".to_string(), format!("{}/../x.svg", assets.display()), assets.join("0123456789ab.txt").display().to_string()] {
        let out = crate::mcp::draw_svgs(vec![part(p.clone())]);
        let text = Value::Array(out.clone()).to_string();
        assert!(out.iter().all(|o| o["type"] == "text") && text.contains("can't be shown"), "{p}: {text}");
        assert!(f.threads.lock().unwrap().is_empty(), "{p}: never given to the helper");
    }
    // The library's own: drawn.
    let out = crate::mcp::draw_svgs(vec![part(assets.join("0123456789ab.svg").display().to_string())]);
    assert!(out.iter().any(|o| o["type"] == "image"), "{out:?}");
    crate::svg::set_pictures_for_tests(None);
}

/// The helper warmed once a run, after the first window is drawn, off the
/// main thread: the first SVG finds it warm. One that can't start shows
/// nothing and isn't warmed again, however long the app runs.
mod warm {
    use learning_skills_pictures::helper::{HelperError, SvgPictures};
    use std::sync::Mutex;
    use std::sync::Arc;

    #[derive(Default)]
    struct Counting {
        warms: Mutex<u32>,
        warm_on_first_ask: Mutex<Option<bool>>,
    }

    impl SvgPictures for Counting {
        fn warm(&self) {
            *self.warms.lock().unwrap() += 1;
        }
        fn size(&self, _: &[u8]) -> Result<(u32, u32), HelperError> {
            let warm = *self.warms.lock().unwrap() > 0;
            self.warm_on_first_ask.lock().unwrap().get_or_insert(warm);
            Err(HelperError::Unavailable("a stand-in".into()))
        }
        fn render(&self, _: &[u8], _: u32) -> Result<::image::RgbaImage, HelperError> {
            Err(HelperError::Unavailable("a stand-in".into()))
        }
    }

    #[gpui::test]
    fn the_helper_is_warmed_once_after_launch_and_off_the_main_thread(cx: &mut gpui::TestAppContext) {
        let f = Arc::new(Counting::default());
        crate::svg::set_pictures_for_tests(Some(f.clone()));
        cx.update(|cx| crate::svg::warm_after_launch(cx));
        // The call only books it (the test's executor runs background
        // work on its own thread, so this is what can be seen here).
        assert_eq!(*f.warms.lock().unwrap(), 0, "not in the call: in the background");
        cx.run_until_parked();
        assert_eq!(*f.warms.lock().unwrap(), 1);
        // Another window, a minute later: not again.
        cx.update(|cx| crate::svg::warm_after_launch(cx));
        cx.executor().advance_clock(std::time::Duration::from_secs(60));
        cx.run_until_parked();
        assert_eq!(*f.warms.lock().unwrap(), 1, "once a run, never in a loop");
        let _ = f.size(b"<svg/>");
        assert_eq!(*f.warm_on_first_ask.lock().unwrap(), Some(true), "the first SVG found it warmed");
        crate::svg::set_pictures_for_tests(None);
    }
}
