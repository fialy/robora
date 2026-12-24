//! 2c (b): the Mac's own SVG sizes and drawings come from the SVG helper,
//! never from usvg in the app; a frame never waits for the helper longer
//! than its budget; each file is asked once at a time; a bad file shows
//! the box with its name, and a helper that's away is asked again later.

use super::Editor;
use super::image::{self, BUDGET};
use gpui::{AppContext, Entity, IntoElement, TestAppContext, VisualTestContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document};
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A stand-in helper: each answer after `wait`; `answers` says how each
/// call goes (`Ok`, `Bad`, `Away`), the last one repeated. Calls counted
/// by the SVG's first bytes' file name marker.
struct Fake {
    wait: Duration,
    answers: Mutex<Vec<&'static str>>,
    sizes: Mutex<HashMap<String, usize>>,
    draws: Mutex<usize>,
}

impl Fake {
    fn new(wait: Duration, answers: &[&'static str]) -> Arc<Fake> {
        Arc::new(Fake { wait, answers: Mutex::new(answers.to_vec()), sizes: Mutex::new(HashMap::new()), draws: Mutex::new(0) })
    }
    fn next(&self) -> &'static str {
        let mut a = self.answers.lock().unwrap();
        if a.len() > 1 { a.remove(0) } else { a[0] }
    }
    fn answer<T>(&self, ok: T) -> Result<T, HelperError> {
        std::thread::sleep(self.wait);
        match self.next() {
            "Bad" => Err(HelperError::Bad("it crashed the helper".into())),
            "Away" => Err(HelperError::Unavailable("it couldn't start".into())),
            _ => Ok(ok),
        }
    }
    fn sized(&self, name: &str) -> usize {
        self.sizes.lock().unwrap().get(name).copied().unwrap_or(0)
    }
}

/// The marker in each test SVG: `<!--name-->`.
fn name_in(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.split("<!--").nth(1).and_then(|r| r.split("-->").next()).unwrap_or("").to_string()
}

impl SvgPictures for Fake {
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), HelperError> {
        *self.sizes.lock().unwrap().entry(name_in(bytes)).or_default() += 1;
        self.answer((300, 100))
    }
    fn render(&self, _: &[u8], width: u32) -> Result<::image::RgbaImage, HelperError> {
        *self.draws.lock().unwrap() += 1;
        self.answer(::image::RgbaImage::from_pixel(width.max(1), (width / 3).max(1), ::image::Rgba([0, 0, 0, 255])))
    }
}

fn svg(name: &str) -> PathBuf {
    let d = crate::persistence::assets_dir();
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(format!("{name}.svg"));
    std::fs::write(&p, format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 100"><!--{name}--><rect width="300" height="100"/></svg>"#)).unwrap();
    p
}

fn picture(id: u64, src: &str) -> Block {
    Block::new(BlockId(id), BlockKind::Image { src: src.into(), alt: None, width: None })
}

fn open<'a>(blocks: Vec<Block>, f: &Arc<Fake>, cx: &'a mut TestAppContext) -> (Entity<Editor>, &'a mut VisualTestContext) {
    crate::svg::set_pictures_for_tests(Some(f.clone()));
    BUDGET.set(Some(Duration::from_millis(8)));
    let cx = cx.add_empty_window();
    cx.simulate_resize(size(px(900.), px(700.)));
    let ed = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, Document { blocks, ..Document::default() })));
    (ed, cx)
}

fn draw(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    let e = ed.clone();
    cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
}

fn done() {
    crate::svg::set_pictures_for_tests(None);
    BUDGET.set(None);
}

/// A note of SVGs with a slow helper: the first frame is never held
/// waiting for it, and the sizes come afterwards.
#[gpui::test]
fn a_slow_helper_never_holds_a_frame(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-slow");
    let f = Fake::new(Duration::from_millis(150), &["Ok"]);
    let names = ["s1", "s2", "s3", "s4", "s5"];
    let paths: Vec<PathBuf> = names.iter().map(|n| svg(n)).collect();
    let (ed, cx) = open(names.iter().enumerate().map(|(i, n)| picture(100 + i as u64, &format!("{n}.svg"))).collect(), &f, cx);
    let t = Instant::now();
    draw(&ed, cx);
    assert!(t.elapsed() < Duration::from_millis(100), "the frame waited {:?}", t.elapsed());
    for _ in 0..50 {
        cx.run_until_parked();
        if paths.iter().all(|p| image::known(p).is_some_and(|(_, s)| s.is_some())) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        draw(&ed, cx);
    }
    for p in &paths {
        assert_eq!(image::known(p).map(|(_, s)| s), Some(Some((300, 100))), "{p:?}");
    }
    done();
}

/// With a slow helper, ten frames ask for each file once.
#[gpui::test]
fn each_file_is_asked_once_however_many_frames(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-once");
    let f = Fake::new(Duration::from_millis(100), &["Ok"]);
    let p = svg("once");
    let (ed, cx) = open(vec![picture(100, "once.svg")], &f, cx);
    for _ in 0..10 {
        draw(&ed, cx);
    }
    for _ in 0..30 {
        cx.run_until_parked();
        if image::known(&p).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        draw(&ed, cx);
    }
    assert_eq!(image::known(&p).map(|(_, s)| s), Some(Some((300, 100))));
    assert_eq!(f.sized("once"), 1);
    done();
}

/// A file the helper refuses: the box with its name, as a broken picture,
/// and it isn't asked again while the file stays the same.
#[gpui::test]
fn a_bad_svg_is_a_broken_picture_and_not_asked_again(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-bad");
    let f = Fake::new(Duration::ZERO, &["Bad"]);
    let p = svg("bad");
    let (ed, cx) = open(vec![picture(100, "bad.svg")], &f, cx);
    for _ in 0..5 {
        draw(&ed, cx);
        cx.run_until_parked();
    }
    assert_eq!(image::known(&p).map(|(_, s)| s), Some(None), "known as no picture");
    assert_eq!(f.sized("bad"), 1);
    done();
}

/// The helper away: nothing is remembered about the file, and it's
/// asked again later, when the helper is back.
#[gpui::test]
fn a_helper_away_is_asked_again(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-away");
    let f = Fake::new(Duration::ZERO, &["Away", "Ok"]);
    let p = svg("away");
    let (ed, cx) = open(vec![picture(100, "away.svg")], &f, cx);
    draw(&ed, cx);
    cx.run_until_parked();
    assert_ne!(image::known(&p).map(|(_, s)| s), Some(None), "not taken for a broken picture");
    for _ in 0..10 {
        draw(&ed, cx);
        cx.run_until_parked();
        if image::known(&p).is_some_and(|(_, s)| s.is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(image::known(&p).map(|(_, s)| s), Some(Some((300, 100))));
    assert!(f.sized("away") >= 2);
    done();
}

/// Drawn by the helper: a bad file fails (the broken box) and isn't
/// drawn again; the helper away isn't a failure and is drawn later.
#[gpui::test]
fn drawings_come_from_the_helper(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-draw");
    for (answers, failed) in [(&["Ok"][..], false), (&["Ok", "Bad"][..], true), (&["Ok", "Away", "Ok"][..], false)] {
        let f = Fake::new(Duration::ZERO, answers);
        let p = svg("drawn");
        image::forget_for_tests(&p);
        let (ed, cx) = open(vec![picture(100, "drawn.svg")], &f, cx);
        for _ in 0..6 {
            draw(&ed, cx);
            cx.run_until_parked();
        }
        assert!(*f.draws.lock().unwrap() >= 1, "{answers:?}: drawn by the helper");
        assert_eq!(image::failed_for_tests(&p), failed, "{answers:?}");
        if !failed {
            assert!(image::held_paths().contains(&p), "{answers:?}: drawn in the end");
        }
        done();
    }
}

/// No SVG is read or drawn by usvg in the editor: only the helper.
#[test]
fn the_editor_never_calls_usvg() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/editor");
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap();
        let code: String = text.split("#[cfg(test)]\nmod tests").next().unwrap().to_string();
        for bad in ["svg::size(", "svg::render(", "svg::render_on_white(", "svg::parse("] {
            assert!(!code.contains(bad), "{name} calls {bad}");
        }
    }
}

/// Frames until the picture has been asked to be drawn once (its size
/// comes first).
fn until_drawn_once(ed: &Entity<Editor>, f: &Arc<Fake>, cx: &mut VisualTestContext) {
    for _ in 0..10 {
        draw(ed, cx);
        cx.run_until_parked();
        if *f.draws.lock().unwrap() > 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never drawn");
}

/// The helper away when a picture is drawn: it's tried again by itself,
/// after 2 s, then 4 s (and so on, at most 30 s), while it's still on
/// screen, and drawn once the helper is back, without a scroll or a click.
#[gpui::test]
fn a_drawing_comes_by_itself_when_the_helper_is_back(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-back");
    // The size, then two drawings away, then the drawing.
    let f = Fake::new(Duration::ZERO, &["Ok", "Away", "Away", "Ok"]);
    let p = svg("back");
    image::forget_for_tests(&p);
    let (ed, cx) = open(vec![picture(100, "back.svg")], &f, cx);
    until_drawn_once(&ed, &f, cx);
    assert!(!image::held_paths().contains(&p));
    assert!(!image::failed_for_tests(&p), "not a broken picture");
    let draws = || *f.draws.lock().unwrap();
    assert_eq!(draws(), 1);
    cx.executor().advance_clock(Duration::from_millis(1900));
    cx.run_until_parked();
    assert_eq!(draws(), 1, "not before 2 s");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(draws(), 2, "again after 2 s");
    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
    assert_eq!(draws(), 3, "and after 4 more");
    assert!(image::held_paths().contains(&p), "drawn, by itself");
    done();
}

/// A picture no longer on screen isn't tried again.
#[gpui::test]
fn a_drawing_off_screen_isnt_tried_again(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("svg-gone");
    let f = Fake::new(Duration::ZERO, &["Ok", "Away"]);
    let p = svg("gone");
    image::forget_for_tests(&p);
    let (ed, cx) = open(vec![picture(100, "gone.svg")], &f, cx);
    until_drawn_once(&ed, &f, cx);
    assert_eq!(*f.draws.lock().unwrap(), 1);
    // Another note: the picture isn't shown any more.
    ed.update(cx, |ed, cx| ed.replace_doc(Document::default(), cx));
    draw(&ed, cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(*f.draws.lock().unwrap(), 1);
    done();
}
