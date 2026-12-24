//! The first scroll after the AI adds an SVG to the open note
//! (`docs/tasks/ai-svg-scroll-stutter.md`). The note is made up: 60
//! blocks with four PNGs, opened and scrolled through once so it's warm;
//! then an edit as the AI's reaches the editor (`set_doc_as_edit`, what
//! `show_ai_edit` calls). The SVG helper is a stand-in that takes
//! `HELPER_MS` for each answer, as the real one's round trip does.
//!
//! The bench, not a check:
//!
//! ```text
//! cargo test --bin learning-skills-app -- --ignored --nocapture svg_edit_bench
//! LSKILLS_BENCH_NO_PARK=1 cargo test … (frames don't wait for background work)
//! ```

use super::Editor;
use gpui::{AppContext, Entity, IntoElement, ListOffset, TestAppContext, VisualTestContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const HELPER_MS: u64 = 40;
const SVG_NAME: &str = "5a5a5a5a5a5a.svg";
/// Where the edit puts the SVG: block 30, row 31.
const AT: usize = 30;

/// A stand-in helper: every SVG is 840 × 440; each answer takes
/// `HELPER_MS`. It counts what it was asked.
#[derive(Default)]
struct Slow {
    sizes: AtomicUsize,
    renders: AtomicUsize,
}

impl SvgPictures for Slow {
    fn size(&self, _: &[u8]) -> Result<(u32, u32), HelperError> {
        self.sizes.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(HELPER_MS));
        Ok((840, 440))
    }
    fn render(&self, _: &[u8], width: u32) -> Result<image::RgbaImage, HelperError> {
        self.renders.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(HELPER_MS));
        Ok(image::RgbaImage::new(width, (width * 440 / 840).max(1)))
    }
}

fn png_name(i: usize) -> String {
    format!("{:012x}.png", 0xabc000 + i)
}

/// 60 blocks: paragraphs of one to seven lines, a heading every 12th, and
/// a PNG at 10, 25, 40 and 55.
fn note() -> Document {
    let blocks = (0..60)
        .map(|i| {
            let id = BlockId(1000 + i as u64);
            if [10, 25, 40, 55].contains(&i) {
                return Block::new(id, BlockKind::Image { src: png_name(i), width: None, alt: None });
            }
            let kind = if i % 12 == 0 { BlockKind::Heading { level: 2 } } else { BlockKind::Text };
            let mut b = Block::new(id, kind);
            b.text = RichText::plain("A sentence of a made-up note about matrices. ".repeat(1 + i % 7));
            b
        })
        .collect();
    Document { blocks, ..Document::default() }
}

/// The note's whole height as the list knows it now.
fn content(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    editor.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height + ed.list.max_offset_for_scrollbar().y))
}

fn top(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> ListOffset {
    editor.read_with(cx, |ed, _| ed.list.logical_scroll_top())
}

/// The made-up note's pictures in a test folder, the stand-in helper set.
struct Setup {
    _dir: crate::persistence::TestDir,
    helper: Arc<Slow>,
    svg: std::path::PathBuf,
}

impl Drop for Setup {
    fn drop(&mut self) {
        crate::svg::set_pictures_for_tests(None);
    }
}

fn setup(name: &str) -> Setup {
    let dir = crate::persistence::TestDir::new(name);
    let assets = crate::persistence::assets_dir();
    std::fs::create_dir_all(&assets).unwrap();
    for i in [10, 25, 40, 55] {
        image::RgbaImage::from_pixel(1200, 800, image::Rgba([120, 40, 90, 255])).save(assets.join(png_name(i))).unwrap();
    }
    let svg = assets.join(SVG_NAME);
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="840" height="440"><rect width="840" height="440"/></svg>"#).unwrap();
    let helper = Arc::new(Slow::default());
    crate::svg::set_pictures_for_tests(Some(helper.clone()));
    Setup { _dir: dir, helper, svg }
}

/// Draws the editor at 900 × 700; the time it took, in milliseconds. When
/// `park`, what that started in the background is done after.
fn draw(editor: &Entity<Editor>, cx: &mut VisualTestContext, park: bool) -> f64 {
    let e = editor.clone();
    let t = Instant::now();
    cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
    let ms = t.elapsed().as_secs_f64() * 1000.;
    if park {
        cx.run_until_parked();
    }
    ms
}

/// The note open, scrolled through once and back to the top, every size
/// known: its whole height then.
fn warm(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext, f32) {
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, note())));
    draw(&editor, cx, true);
    for _ in 0..200 {
        let was = top(&editor, cx);
        editor.update(cx, |ed, _| ed.list.scroll_by(px(400.)));
        draw(&editor, cx, true);
        if top(&editor, cx) == was {
            break;
        }
    }
    editor.update(cx, |ed, _| ed.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) }));
    draw(&editor, cx, true);
    draw(&editor, cx, true);
    let h = content(&editor, cx);
    (editor, cx, h)
}

/// The AI's edit: `block` put in at `AT`, as `show_ai_edit` hands it over.
fn ai_edit(editor: &Entity<Editor>, cx: &mut VisualTestContext, block: Block) {
    let mut doc = editor.read_with(cx, |ed, _| ed.core.doc.clone());
    doc.blocks.insert(AT, block);
    editor.update(cx, |ed, cx| assert!(ed.set_doc_as_edit(doc, cx)));
}

fn svg_block() -> Block {
    Block::new(BlockId(9_999), BlockKind::Image { src: SVG_NAME.into(), width: None, alt: None })
}

/// Scrolls 120 pt a frame until row `past` is above the window or the
/// note's end: each frame's time and the note's height after it.
fn scroll_past(editor: &Entity<Editor>, cx: &mut VisualTestContext, past: usize, park: bool) -> Vec<(f64, f32)> {
    let mut frames = Vec::new();
    for _ in 0..400 {
        let was = top(editor, cx);
        editor.update(cx, |ed, _| ed.list.scroll_by(px(120.)));
        let ms = draw(editor, cx, park);
        frames.push((ms, content(editor, cx)));
        let now = top(editor, cx);
        if now == was || now.item_ix > past {
            break;
        }
    }
    frames
}

/// Before it's drawn, the new SVG's row counts as a picture, not as
/// nothing: the note is longer by a picture's row at once.
#[gpui::test]
fn a_new_svg_counts_before_its_row_is_drawn(cx: &mut TestAppContext) {
    let _s = setup("ai-svg-counts");
    let (editor, cx, warm) = warm(cx);
    ai_edit(&editor, cx, svg_block());
    // Its size not back yet: the frame doesn't wait for the background.
    draw(&editor, cx, false);
    let now = content(&editor, cx);
    let unknown = super::picture_sizes::UNKNOWN_ROW;
    assert!(now >= warm + unknown - 1., "the note was {warm:.0} pt, {now:.0} right after the SVG came (it should count {unknown} more)");
}

/// Once the size is known (the edit asked for it), the note's length holds
/// on the first scroll past the picture, to the point: no jump when its
/// row is drawn.
#[gpui::test]
fn the_notes_length_holds_from_the_edit_to_past_the_picture(cx: &mut TestAppContext) {
    let _s = setup("ai-svg-holds");
    let (editor, cx, _) = warm(cx);
    ai_edit(&editor, cx, svg_block());
    draw(&editor, cx, true);
    let then = content(&editor, cx);
    for (i, (_, h)) in scroll_past(&editor, cx, AT + 1, true).into_iter().enumerate() {
        assert!((h - then).abs() <= 1., "frame {i} of the first scroll: the note is {h:.1} pt, {then:.1} after the edit");
    }
}

/// While the new SVG's size is asked in the background, a frame with it in
/// view doesn't wait for the helper on the main thread.
#[gpui::test]
fn the_first_scroll_doesnt_wait_for_the_new_svgs_size(cx: &mut TestAppContext) {
    let s = setup("ai-svg-no-wait");
    let (editor, cx, _) = warm(cx);
    super::image::MAIN_READS.with(|r| r.borrow_mut().clear());
    ai_edit(&editor, cx, svg_block());
    draw(&editor, cx, false);
    scroll_past(&editor, cx, AT + 1, false);
    let waited = super::image::MAIN_READS.with(|r| r.borrow().iter().filter(|p| **p == s.svg).count());
    assert_eq!(waited, 0, "frames waited on the main thread for the new SVG's size {waited} times");
    // It's asked for, and drawn, in the background once that's let run.
    cx.run_until_parked();
    draw(&editor, cx, true);
    assert!(s.helper.sizes.load(Ordering::SeqCst) >= 1, "its size was never asked");
}

/// Once its size came, the new SVG is drawn in the background before it
/// scrolls into view: the frame it first shows in finds it ready.
#[gpui::test]
fn the_new_svg_is_drawn_before_it_scrolls_into_view(cx: &mut TestAppContext) {
    let s = setup("ai-svg-warm");
    let (editor, cx, _) = warm(cx);
    ai_edit(&editor, cx, svg_block());
    draw(&editor, cx, true);
    draw(&editor, cx, true);
    // Still at the top: the picture is a few screens down.
    assert!(top(&editor, cx).item_ix < AT - 10);
    assert!(s.helper.renders.load(Ordering::SeqCst) >= 1, "the new SVG wasn't drawn ahead of the scroll");
}

/// An AI edit that adds one paragraph off screen keeps every other row's
/// height: the note grows by that row's estimate only, no row counts with
/// a guess again.
#[gpui::test]
fn an_ai_edit_adding_a_block_keeps_the_other_rows_heights(cx: &mut TestAppContext) {
    let _s = setup("ai-svg-one-block");
    let (editor, cx, warm) = warm(cx);
    let mut b = Block::new(BlockId(9_998), BlockKind::Text);
    b.text = RichText::plain("A new sentence the assistant wrote. ".repeat(4));
    let column = editor.read_with(cx, |ed, _| ed.picture_column());
    let added = super::row_hint_of(&b, column);
    ai_edit(&editor, cx, b);
    draw(&editor, cx, false);
    let now = content(&editor, cx);
    assert!((now - (warm + added)).abs() <= 1., "the note was {warm:.0} pt and grew to {now:.0}; one {added} pt row was added");
}

#[gpui::test]
#[ignore = "a bench: run it by name with --ignored --nocapture"]
fn svg_edit_bench(cx: &mut TestAppContext) {
    let s = setup("svg-edit-bench");
    let no_park = std::env::var("LSKILLS_BENCH_NO_PARK").is_ok();
    let (editor, cx, warm) = warm(cx);
    let count_before = editor.read_with(cx, |ed, _| ed.list.item_count());
    let (sizes0, renders0) = (s.helper.sizes.load(Ordering::SeqCst), s.helper.renders.load(Ordering::SeqCst));
    let t = Instant::now();
    ai_edit(&editor, cx, svg_block());
    let edit_ms = t.elapsed().as_secs_f64() * 1000.;
    let first = draw(&editor, cx, !no_park);
    let after_edit = content(&editor, cx);
    let count_after = editor.read_with(cx, |ed, _| ed.list.item_count());
    let frames = scroll_past(&editor, cx, usize::MAX, !no_park);
    let unparked_end = content(&editor, cx);
    cx.run_until_parked();
    draw(&editor, cx, true);
    let end = content(&editor, cx);

    let changes = frames.windows(2).filter(|w| (w[0].1 - w[1].1).abs() > 1.).count() + usize::from((frames[0].1 - after_edit).abs() > 1.);
    let mut times: Vec<f64> = frames.iter().map(|f| f.0).collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
    let worst = frames.iter().enumerate().max_by(|a, b| a.1.0.total_cmp(&b.1.0)).unwrap();
    eprintln!("svg_edit_bench (helper {HELPER_MS} ms an answer; frames {} for background work):", if no_park { "don't wait" } else { "wait" });
    eprintln!("  rows: {count_before} before the edit, {count_after} after (an SVG row added)");
    eprintln!("  the edit itself: {edit_ms:.2} ms; the first frame after it: {first:.2} ms");
    eprintln!("  the note's height: {warm:.0} pt warm, {after_edit:.0} right after the edit, {unparked_end:.0} at the end of the first scroll, {end:.0} once everything came in");
    eprintln!("  first scroll: {} frames, median {median:.2} ms, p95 {p95:.2} ms, worst {:.2} ms (frame {})", frames.len(), worst.1.0, worst.0);
    eprintln!("  the height changed in {changes} frames of the first scroll");
    for (i, (ms, h)) in frames.iter().enumerate() {
        if *ms > 2. * median || i > 0 && (frames[i - 1].1 - h).abs() > 1. {
            eprintln!("    frame {i}: {ms:.2} ms, height {h:.0}");
        }
    }
    eprintln!(
        "  helper asked during the edit and scroll: {} sizes, {} drawings",
        s.helper.sizes.load(Ordering::SeqCst) - sizes0,
        s.helper.renders.load(Ordering::SeqCst) - renders0
    );
}
