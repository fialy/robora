//! Picture sizes: read in the background when a note opens; on the main
//! thread only for a picture in view, a few milliseconds a frame.

use super::Editor;
use super::image::{BACKGROUND_READS, BUDGET, MAIN_READS};
use gpui::{AppContext, Entity, IntoElement, ListOffset, TestAppContext, VisualTestContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};
use std::path::PathBuf;
use std::time::Duration;

fn assets() -> PathBuf {
    let d = crate::persistence::assets_dir();
    assert!(!d.to_string_lossy().contains("Application Support"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A one-colour PNG in the test library's assets.
fn png(name: &str, w: u32, h: u32) -> PathBuf {
    let p = assets().join(name);
    image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255])).save(&p).unwrap();
    p
}

fn text(id: u64) -> Block {
    let mut b = Block::new(BlockId(id), BlockKind::Text);
    b.text = RichText::plain("A line of a note.");
    b
}

fn picture(id: u64, src: &str) -> Block {
    Block::new(BlockId(id), BlockKind::Image { src: src.into(), alt: None, width: None })
}

fn doc(blocks: Vec<Block>) -> Document {
    Document { blocks, ..Document::default() }
}

fn open(blocks: Vec<Block>, cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    MAIN_READS.take();
    BACKGROUND_READS.take();
    BUDGET.set(Some(Duration::from_secs(60)));
    let cx = cx.add_empty_window();
    cx.simulate_resize(size(px(900.), px(700.)));
    let ed = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc(blocks))));
    (ed, cx)
}

/// One frame of a 900 × 700 window; what runs in the background waits.
fn draw(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    let e = ed.clone();
    cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
}

fn length(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    ed.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height + ed.list.max_offset_for_scrollbar().y))
}

/// The tops of the rows in the window.
fn tops(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> std::collections::BTreeMap<u64, f32> {
    ed.read_with(cx, |ed, _| {
        let text = ed.text_cache.borrow();
        let boxes = ed.images.boxes.borrow();
        let all = text.iter().map(|(b, l)| (b.0, l.bounds)).chain(boxes.iter().map(|(b, r)| (b.0, *r)));
        all.filter(|(_, r)| r.bottom() > px(0.) && r.top() < px(700.)).map(|(b, r)| (b, f32::from(r.top()))).collect()
    })
}

fn picture_height(ed: &Entity<Editor>, id: u64, cx: &mut VisualTestContext) -> f32 {
    ed.read_with(cx, |ed, _| f32::from(ed.images.boxes.borrow().get(&BlockId(id)).expect("drawn").size.height))
}

fn scroll_to(ed: &Entity<Editor>, row: usize, by: f32, cx: &mut VisualTestContext) {
    ed.update(cx, |ed, _| ed.list.scroll_to(ListOffset { item_ix: row, offset_in_item: px(by) }));
}

/// Pictures further down are sized in the background, also when he scrolls
/// to them.
#[gpui::test]
fn a_picture_out_of_view_is_never_sized_on_the_main_thread(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-out");
    png("tall.png", 300, 900);
    png("low.png", 600, 60);
    let mut blocks: Vec<Block> = (1..=80).map(text).collect();
    blocks.insert(60, picture(101, "tall.png"));
    blocks.insert(70, picture(102, "low.png"));
    let (ed, cx) = open(blocks, cx);
    draw(&ed, cx);
    cx.run_until_parked();
    for _ in 0..100 {
        ed.update(cx, |ed, _| ed.list.scroll_by(px(40.)));
        draw(&ed, cx);
        if ed.read_with(cx, |ed, _| ed.images.boxes.borrow().contains_key(&BlockId(101))) {
            assert_eq!(picture_height(&ed, 101, cx), 900.);
        }
    }
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new());
    assert_eq!(BACKGROUND_READS.take().len(), 2, "each once");
}

/// A note that opens with pictures on its first screen looks right from
/// the first frame: nothing moves afterwards.
#[gpui::test]
fn opening_a_note_moves_nothing_after_the_first_frame(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-open");
    png("a.png", 600, 60);
    png("b.png", 300, 200);
    png("far.png", 300, 900);
    let mut blocks = vec![text(1), picture(101, "a.png"), text(2), picture(102, "b.png")];
    blocks.extend((3..=60).map(text));
    blocks.insert(50, picture(103, "far.png"));
    let (ed, cx) = open(blocks, cx);
    draw(&ed, cx);
    let first = tops(&ed, cx);
    assert!(first.len() > 6 && first.contains_key(&101) && first.contains_key(&102), "{first:?}");
    assert_eq!((picture_height(&ed, 101, cx), picture_height(&ed, 102, cx)), (60., 200.));
    let read = MAIN_READS.take();
    assert_eq!(read, [assets().join("a.png"), assets().join("b.png")], "the two in view, once");
    for _ in 0..3 {
        cx.run_until_parked();
        draw(&ed, cx);
        assert_eq!(tops(&ed, cx), first);
    }
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new());
}

/// What doesn't fit in a frame comes a little later: the picture first has
/// a box of about its row's height, and the line at the top of the window
/// stays where it is when the sizes come, also of pictures above it.
#[gpui::test]
fn over_the_budget_the_rest_comes_later(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-budget");
    png("above.png", 300, 900);
    png("in.png", 600, 60);
    let mut blocks: Vec<Block> = (1..=60).map(text).collect();
    blocks.insert(5, picture(101, "above.png"));
    blocks.insert(33, picture(102, "in.png"));
    let (ed, cx) = open(blocks, cx);
    BUDGET.set(Some(Duration::ZERO));
    scroll_to(&ed, 31, 7., cx);
    draw(&ed, cx);
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new(), "no time at all: none read");
    let before = tops(&ed, cx);
    let box_h = picture_height(&ed, 102, cx);
    assert!((200. ..=280.).contains(&box_h), "a box meanwhile: {box_h}");
    cx.run_until_parked();
    // The one in view was asked for first.
    assert_eq!(BACKGROUND_READS.take(), [assets().join("in.png"), assets().join("above.png")]);
    draw(&ed, cx);
    let after = tops(&ed, cx);
    assert_eq!(picture_height(&ed, 102, cx), 60.);
    let above_it: Vec<(&u64, &f32)> = before.iter().filter(|(b, y)| **b != 102 && **y < before[&102]).collect();
    assert!(above_it.len() >= 2, "{before:?}");
    for (b, y) in above_it {
        assert_eq!(after.get(b), Some(y), "row {b}");
    }
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new());
}

/// A picture half scrolled out at the top gets its size: the text under
/// it, which he's reading, stays.
#[gpui::test]
fn the_text_under_a_picture_at_the_top_stays(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-top");
    png("tall.png", 300, 900);
    png("low.png", 600, 160);
    for (src, h) in [("tall.png", 900.), ("low.png", 160.)] {
        let mut blocks: Vec<Block> = (1..=60).map(text).collect();
        blocks.insert(5, picture(101, src));
        let (ed, cx) = open(blocks, cx);
        BUDGET.set(Some(Duration::ZERO));
        scroll_to(&ed, 6, 150., cx);
        draw(&ed, cx);
        let before = tops(&ed, cx);
        cx.run_until_parked();
        draw(&ed, cx);
        let after = tops(&ed, cx);
        assert_eq!(picture_height(&ed, 101, cx), h);
        for (b, y) in before.iter().filter(|(b, _)| **b != 101) {
            assert_eq!(after.get(b), Some(y), "{src}: row {b}");
        }
    }
}

/// Tall and low pictures: once their sizes are in, scrolling through the
/// note doesn't change its length, so the scrollbar doesn't jump.
#[gpui::test]
fn the_notes_length_holds_once_the_sizes_are_in(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-length");
    png("tall.png", 300, 900);
    png("low.png", 600, 60);
    let mut blocks = Vec::new();
    for i in 0..20 {
        blocks.extend((1..=4).map(|k| text(i * 10 + k)));
        blocks.push(picture(i * 10 + 5, if i % 2 == 0 { "tall.png" } else { "low.png" }));
    }
    let (ed, cx) = open(blocks, cx);
    draw(&ed, cx);
    cx.run_until_parked();
    draw(&ed, cx);
    let mut seen = vec![length(&ed, cx)];
    for _ in 0..400 {
        ed.update(cx, |ed, _| ed.list.scroll_by(px(40.)));
        draw(&ed, cx);
        seen.push(length(&ed, cx));
    }
    let jump = seen.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
    assert!(jump <= 20., "a frame changed the note's length by {jump}");
    assert!(ed.read_with(cx, |ed, _| ed.list.is_scrolled_to_end()) == Some(true));
}

/// A note left and opened again: its sizes are used from the first frame,
/// nothing is read again. A file that changed is; a missing or broken one
/// isn't tried every frame.
#[gpui::test]
fn known_changed_and_missing_files(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-known");
    let far = png("far.png", 300, 900);
    let near = png("near.png", 300, 200);
    std::fs::write(assets().join("broken.png"), b"no picture").unwrap();
    let blocks = || {
        let mut b: Vec<Block> = (1..=60).map(text).collect();
        b.insert(1, picture(101, "near.png"));
        b.insert(2, picture(102, "gone.png"));
        b.insert(3, picture(103, "broken.png"));
        b.insert(50, picture(104, "far.png"));
        b
    };
    let (ed, cx) = open(blocks(), cx);
    for _ in 0..4 {
        draw(&ed, cx);
        cx.run_until_parked();
    }
    draw(&ed, cx);
    let known = length(&ed, cx);
    let once = |reads: Vec<PathBuf>, name: &str| assert_eq!(reads.iter().filter(|p| p.ends_with(name)).count(), 1, "{name}: {reads:?}");
    let main = MAIN_READS.take();
    once(main.clone(), "near.png");
    once(main.clone(), "broken.png");
    assert!(!main.contains(&far));
    once(BACKGROUND_READS.take(), "far.png");
    // Away and back.
    ed.update(cx, |ed, cx| ed.replace_doc(doc(vec![text(1)]), cx));
    draw(&ed, cx);
    cx.run_until_parked();
    ed.update(cx, |ed, cx| ed.replace_doc(doc(blocks()), cx));
    draw(&ed, cx);
    draw(&ed, cx);
    assert!((length(&ed, cx) - known).abs() <= 20., "{} was {known}", length(&ed, cx));
    cx.run_until_parked();
    draw(&ed, cx);
    assert_eq!((MAIN_READS.take(), BACKGROUND_READS.take()), (vec![], vec![]));
    // Both files change, the far one is seen when the note is opened again.
    std::thread::sleep(Duration::from_millis(20));
    png("near.png", 300, 100);
    png("far.png", 300, 500);
    draw(&ed, cx);
    assert_eq!(picture_height(&ed, 101, cx), 100.);
    assert_eq!(MAIN_READS.take(), [near]);
    ed.update(cx, |ed, cx| ed.replace_doc(doc(blocks()), cx));
    draw(&ed, cx);
    cx.run_until_parked();
    draw(&ed, cx);
    assert_eq!(BACKGROUND_READS.take(), [far]);
    assert!((known - length(&ed, cx) - 500.).abs() <= 20., "{} was {known}", length(&ed, cx));
}

/// Leaving a note drops the sizes still waiting to be read.
#[gpui::test]
fn leaving_the_note_drops_what_waits(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-leave");
    let old = png("old.png", 300, 900);
    let new = png("new.png", 300, 900);
    let note = |src: &str| {
        let mut b: Vec<Block> = (1..=60).map(text).collect();
        b.insert(50, picture(101, src));
        b
    };
    let (ed, cx) = open(note("old.png"), cx);
    draw(&ed, cx);
    ed.update(cx, |ed, cx| ed.replace_doc(doc(note("new.png")), cx));
    draw(&ed, cx);
    cx.run_until_parked();
    let read = BACKGROUND_READS.take();
    assert!(read.contains(&new) && !read.contains(&old), "{read:?}");
}

/// A picture from the web: its downloaded copy's size counts, and nothing
/// is downloaded for it. A picture added to an open note counts too.
#[gpui::test]
fn downloaded_and_added_pictures_count(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-web");
    let (here, not) = ("https://a.example/here.png", "https://a.example/not.png");
    std::fs::create_dir_all(super::image::remote_dir()).unwrap();
    let copy = super::image::remote_dir().join(format!("{}.png", super::image::url_hash(here)));
    std::fs::rename(png("copy.png", 300, 900), &copy).unwrap();
    let mut blocks: Vec<Block> = (1..=60).map(text).collect();
    blocks.insert(50, picture(101, not));
    let (ed, cx) = open(blocks.clone(), cx);
    draw(&ed, cx);
    cx.run_until_parked();
    draw(&ed, cx);
    let without = length(&ed, cx);
    blocks.insert(45, picture(102, here));
    ed.update(cx, |ed, cx| {
        ed.core.doc.blocks = blocks;
        cx.notify();
    });
    draw(&ed, cx);
    cx.run_until_parked();
    draw(&ed, cx);
    let more = length(&ed, cx) - without;
    assert!((more - 916.).abs() <= 20., "{more}");
    assert_eq!(BACKGROUND_READS.take(), [copy]);
    assert!(!super::image::fetching(not) && !super::image::fetching(here));
}

/// The same picture in two windows, and twice in a note: every row gets
/// its height, whoever asked first.
#[gpui::test]
fn a_picture_in_two_windows_and_twice_in_a_note(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-two");
    let pic = png("tall.png", 300, 900);
    let blocks = || {
        let mut b: Vec<Block> = (1..=120).map(text).collect();
        b.insert(90, picture(101, "tall.png"));
        b.insert(110, picture(102, "tall.png"));
        b
    };
    let (one, cx) = open(blocks(), cx);
    let two = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc(blocks()))));
    for ed in [&one, &two] {
        draw(ed, cx);
    }
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new());
    let before = [length(&one, cx), length(&two, cx)];
    cx.run_until_parked();
    for (ed, before) in [&one, &two].into_iter().zip(before) {
        draw(ed, cx);
        let more = length(ed, cx) - before;
        // Two pictures of 916, counted as 260 each at first.
        assert!((more - 2. * 656.).abs() <= 20., "{more}");
    }
    assert!(BACKGROUND_READS.take().iter().all(|p| *p == pic));
    // A third, opened now, knows it from the start.
    let three = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc(blocks()))));
    draw(&three, cx);
    assert!((length(&three, cx) - length(&one, cx)).abs() <= 20.);
}

/// Typing brings the caret into view while sizes come in: it ends in view,
/// whichever is first.
#[gpui::test]
fn the_caret_still_ends_in_view(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-caret");
    png("tall.png", 300, 900);
    png("low.png", 600, 60);
    for src in ["tall.png", "low.png"] {
        for frames in 0..4 {
            let copy = format!("{frames}-{src}");
            std::fs::copy(assets().join(src), assets().join(&copy)).unwrap();
            let mut blocks: Vec<Block> = (1..=80).map(text).collect();
            for (at, id) in [(5, 101), (38, 102), (42, 103), (70, 104)] {
                blocks.insert(at, picture(id, &copy));
            }
            let (ed, cx) = open(blocks, cx);
            BUDGET.set(Some(Duration::ZERO));
            // The caret is far below what's on screen.
            ed.update(cx, |ed, _| {
                ed.core.sel = Some(learning_skills_core::Sel::caret(learning_skills_core::Pos { block: BlockId(40), offset: 3 }));
                ed.reveal = Some(0);
            });
            for _ in 0..frames {
                draw(&ed, cx);
            }
            let pending = ed.read_with(cx, |ed, _| ed.reveal.is_some());
            cx.run_until_parked();
            for _ in 0..5 {
                draw(&ed, cx);
                cx.run_until_parked();
            }
            let y = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(40)).map(|l| f32::from(l.bounds.top())));
            assert!(y.is_some_and(|y| (0. ..680.).contains(&y)), "{copy}, after {frames} frames (still being brought there: {pending}): {y:?}");
        }
    }
}

/// The nearest first; and when he goes somewhere else meanwhile, what's in
/// view there goes before the rest. Each is asked for once.
#[gpui::test]
fn the_nearest_is_read_first(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-near");
    let blocks = |name: &str| {
        let mut b: Vec<Block> = (1..=300).map(text).collect();
        for (at, id) in [(1, 101), (150, 102), (210, 103), (290, 104)] {
            png(&format!("{name}{id}.png"), 300, 200);
            b.insert(at, picture(1000 + id, &format!("{name}{id}.png")));
        }
        b
    };
    let read = || -> Vec<String> { BACKGROUND_READS.take().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect() };
    let (ed, cx) = open(blocks("a"), cx);
    BUDGET.set(Some(Duration::ZERO));
    scroll_to(&ed, 100, 0., cx);
    draw(&ed, cx);
    cx.run_until_parked();
    assert_eq!(read(), ["a102.png", "a101.png", "a103.png", "a104.png"]);
    draw(&ed, cx);
    assert_eq!(super::picture_sizes::waiting(), 0, "not asked for again");
    // Asked for from the top, then off to the end before any was read.
    let (ed, cx) = (cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc(blocks("b"))))), cx);
    scroll_to(&ed, 50, 0., cx);
    draw(&ed, cx);
    scroll_to(&ed, 290, 0., cx);
    draw(&ed, cx);
    cx.run_until_parked();
    assert_eq!(read(), ["b104.png", "b101.png", "b102.png", "b103.png"]);
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new());
}

/// Drawn again and again while its file is being read, it's still read
/// once.
#[gpui::test]
fn a_file_being_read_is_not_asked_for_again(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-once");
    png("in.png", 300, 200);
    let (ed, cx) = open(vec![text(1), picture(101, "in.png"), text(2)], cx);
    BUDGET.set(Some(Duration::ZERO));
    for _ in 0..12 {
        draw(&ed, cx);
        cx.executor().tick();
    }
    assert_eq!(BACKGROUND_READS.take().len(), 1);
    assert_eq!(picture_height(&ed, 101, cx), 200.);
}

/// The rows above are counted taller than they turn out: a picture at the
/// bottom of the window still has its size in the first frame.
#[gpui::test]
fn a_picture_at_the_bottom_of_the_window_counts_as_in_view(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-bottom");
    png("in.png", 300, 200);
    let mut blocks: Vec<Block> = (1..=60).map(text).collect();
    blocks.insert(17, picture(101, "in.png"));
    let (ed, cx) = open(blocks, cx);
    draw(&ed, cx);
    let y = tops(&ed, cx)[&101];
    assert!((600. ..700.).contains(&y), "at the bottom: {y}");
    assert_eq!(picture_height(&ed, 101, cx), 200.);
}

/// What a row counts for is what it's drawn at: a photo, an SVG on its
/// card, one with a caption, one made narrower, a broken one.
#[gpui::test]
fn a_row_counts_for_its_real_height(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-rows");
    png("a.png", 1400, 300);
    std::fs::write(assets().join("b.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"/>"#).unwrap();
    std::fs::write(assets().join("c.png"), b"no picture").unwrap();
    let mut blocks = vec![picture(1, "a.png"), picture(2, "b.svg"), picture(3, "c.png"), picture(4, "a.png"), picture(5, "a.png")];
    if let BlockKind::Image { alt, .. } = &mut blocks[3].kind {
        *alt = Some("A caption".into());
    }
    if let BlockKind::Image { width, .. } = &mut blocks[4].kind {
        *width = Some(200.);
    }
    let (ed, cx) = open(blocks.clone(), cx);
    // (The column's width is known after a frame.)
    for _ in 0..3 {
        draw(&ed, cx);
        cx.run_until_parked();
    }
    ed.update(cx, |ed, _| {
        for (i, b) in blocks.iter().enumerate() {
            let drawn = f32::from(ed.list.bounds_for_item(i + 1).expect("drawn").size.height);
            let counted = super::row_estimate(b, ed.picture_column());
            assert!((drawn - counted).abs() <= 3., "picture {}: drawn {drawn}, counted {counted}", b.id.0);
        }
    });
}

/// A file saved again at the same size: nothing is drawn again for it.
#[gpui::test]
fn the_same_size_again_draws_nothing(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-same");
    let far = png("far.png", 300, 900);
    let blocks = || {
        let mut b: Vec<Block> = (1..=60).map(text).collect();
        b.insert(50, picture(101, "far.png"));
        b
    };
    let (ed, cx) = open(blocks(), cx);
    draw(&ed, cx);
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(20));
    png("far.png", 300, 900);
    BACKGROUND_READS.take();
    ed.update(cx, |ed, cx| ed.replace_doc(doc(blocks()), cx));
    draw(&ed, cx);
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let t = told.clone();
    let _sub = cx.update(|_, cx| cx.observe(&ed, move |_, _| t.set(t.get() + 1)));
    cx.run_until_parked();
    assert_eq!(BACKGROUND_READS.take(), [far]);
    assert_eq!(told.get(), 0);
}

/// A web picture's copy arrives while its row is laid out just below the
/// window: sized in the background too.
#[gpui::test]
fn a_copy_that_arrives_later_is_sized(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("size-arrives");
    super::image::set_web_pictures(false);
    let url = "https://a.example/later.png";
    let mut blocks: Vec<Block> = (1..=60).map(text).collect();
    blocks.insert(33, picture(101, url));
    let (ed, cx) = open(blocks, cx);
    draw(&ed, cx);
    cx.run_until_parked();
    std::fs::create_dir_all(super::image::remote_dir()).unwrap();
    std::fs::rename(png("copy.png", 300, 200), super::image::remote_dir().join(format!("{}.png", super::image::url_hash(url)))).unwrap();
    for _ in 0..3 {
        draw(&ed, cx);
        cx.run_until_parked();
    }
    assert_eq!(MAIN_READS.take(), Vec::<PathBuf>::new());
    assert_eq!(BACKGROUND_READS.take().len(), 1);
    assert_eq!(ed.read_with(cx, |ed, _| super::row_estimate(&ed.core.doc.blocks[33], ed.picture_column())), 216.);
    scroll_to(&ed, 25, 0., cx);
    draw(&ed, cx);
    draw(&ed, cx);
    assert_eq!(picture_height(&ed, 101, cx), 200.);
    super::image::set_web_pictures(true);
}
