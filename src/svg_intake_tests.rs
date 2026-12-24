//! 2c (c): a drawing the assistant adds (`add_svg`) is measured by the
//! SVG helper before it's taken, on the caller's thread: never on the
//! app's main thread, and before the library's lock is taken.

use super::*;
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;

/// A stand-in helper answering `answer`, counting the calls and the
/// threads they came on.
struct Fake {
    answer: Result<(u32, u32), HelperError>,
    calls: AtomicUsize,
    thread: std::sync::Mutex<Option<std::thread::ThreadId>>,
}

impl SvgPictures for Fake {
    fn size(&self, _: &[u8]) -> Result<(u32, u32), HelperError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.thread.lock().unwrap() = Some(std::thread::current().id());
        self.answer.clone()
    }
    fn render(&self, _: &[u8], _: u32) -> Result<image::RgbaImage, HelperError> {
        unreachable!("not drawn on the way in")
    }
}

fn fake(answer: Result<(u32, u32), HelperError>) -> Arc<Fake> {
    let f = Arc::new(Fake { answer, calls: AtomicUsize::new(0), thread: Default::default() });
    crate::svg::set_pictures_for_tests(Some(f.clone()));
    f
}

fn add(svg: &str) -> Value {
    json!({ "note": "1", "svg": svg })
}

/// A bad drawing never reaches the app: refused on the caller's thread.
#[test]
fn a_bad_drawing_is_refused_before_it_reaches_the_app() {
    let f = fake(Err(HelperError::Bad("it crashed the helper".into())));
    let (tx, rx) = async_channel::unbounded::<Call>();
    let e = ask(&tx, "add_svg".into(), add(SVG)).unwrap_err();
    assert!(e.contains("wasn't taken") && e.contains("crashed"), "{e}");
    assert!(rx.try_recv().is_err(), "nothing sent to the app");
    assert_eq!(f.calls.load(Ordering::SeqCst), 1);
    assert_eq!(*f.thread.lock().unwrap(), Some(std::thread::current().id()), "on the caller's thread");
    crate::svg::set_pictures_for_tests(None);
}

/// The helper couldn't start: "try again", not "bad", and nothing sent.
#[test]
fn a_drawing_while_the_helper_is_gone_is_try_again() {
    fake(Err(HelperError::Unavailable("it couldn't start".into())));
    let (tx, rx) = async_channel::unbounded::<Call>();
    let e = ask(&tx, "add_svg".into(), add(SVG)).unwrap_err();
    assert!(e.contains("try again"), "{e}");
    assert!(!e.contains("not a picture"), "{e}");
    assert!(rx.try_recv().is_err());
    crate::svg::set_pictures_for_tests(None);
}

/// A good one goes on to the app, measured once; other tools never ask.
#[test]
fn a_good_drawing_goes_on_and_other_tools_dont_ask() {
    let f = fake(Ok((30, 10)));
    let (tx, rx) = async_channel::unbounded::<Call>();
    let app = std::thread::spawn(move || {
        let c = rx.recv_blocking().unwrap();
        let tool = c.tool.clone();
        c.reply.send(Ok(vec![])).unwrap();
        let c = rx.recv_blocking().unwrap();
        c.reply.send(Ok(vec![])).unwrap();
        (tool, c.tool)
    });
    assert!(ask(&tx, "add_svg".into(), add(SVG)).is_ok());
    assert!(ask(&tx, "read_note".into(), json!({ "id_or_slug": "1" })).is_ok());
    assert_eq!(app.join().unwrap(), ("add_svg".to_string(), "read_note".to_string()));
    assert_eq!(f.calls.load(Ordering::SeqCst), 1, "only add_svg asks the helper");
    crate::svg::set_pictures_for_tests(None);
}

/// With the app closed (`direct`), the drawing is measured before the
/// library's lock is taken: a bad one never opens the library.
#[test]
fn with_the_app_closed_a_bad_drawing_never_opens_the_library() {
    let dir = crate::persistence::TestDir::new("svg-intake");
    crate::persistence::use_test_dir(&dir.0);
    fake(Err(HelperError::Bad("it took longer than 10 s".into())));
    let e = crate::mcp::direct("add_svg", &add(SVG)).unwrap_err();
    assert!(e.contains("wasn't taken"), "{e}");
    assert!(!crate::persistence::db_path().exists(), "the library wasn't opened (nor made)");
    crate::svg::set_pictures_for_tests(None);
}
