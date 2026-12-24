//! Pictures let go of their memory (picture-memory.md): at most a limit
//! besides what's on screen and preloaded in any window, fewer once none
//! is shown for a while, and back when wanted, without a fade. Bytes and
//! decodes are counted; nothing is timed.

use super::Editor;
use super::image::{self, DECODES, Limits, TEST_LIMITS};
use gpui::{AppContext, Entity, IntoElement, ParentElement, Styled, TestAppContext, VisualTestContext, div, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};
use std::path::PathBuf;
use std::time::Duration;

const W: f32 = 900.;
const H: f32 = 700.;

fn assets() -> PathBuf {
    let d = crate::persistence::assets_dir();
    assert!(!d.to_string_lossy().contains("Application Support"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// `n` one-colour PNGs of `w` × `h`, named `{prefix}{i}.png`.
fn pngs(prefix: &str, n: usize, w: u32, h: u32) -> Vec<PathBuf> {
    let img = ::image::RgbaImage::from_pixel(w, h, ::image::Rgba([200, 30, 30, 255]));
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), ::image::ImageFormat::Png).unwrap();
    (0..n)
        .map(|i| {
            let p = assets().join(format!("{prefix}{i}.png"));
            std::fs::write(&p, &bytes).unwrap();
            p
        })
        .collect()
}

/// A note: a line, then each picture, each after a line.
fn note(prefix: &str, n: usize) -> Document {
    let mut blocks = Vec::new();
    for i in 0..n {
        let mut t = Block::new(BlockId(10_000 + i as u64), BlockKind::Text);
        t.text = RichText::plain(format!("Line {i}."));
        blocks.push(t);
        blocks.push(Block::new(BlockId(1 + i as u64), BlockKind::Image { src: format!("{prefix}{i}.png"), alt: None, width: None }));
    }
    Document { blocks, ..Document::default() }
}

fn window(cx: &mut TestAppContext) -> &mut VisualTestContext {
    let cx = cx.add_empty_window();
    cx.simulate_resize(size(px(W), px(H)));
    cx
}

fn editor(doc: Document, cx: &mut VisualTestContext) -> Entity<Editor> {
    cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc)))
}

/// One frame, then what it started finishes.
fn frame(views: &[Entity<Editor>], cx: &mut VisualTestContext) {
    let views = views.to_vec();
    cx.draw(point(px(0.), px(0.)), size(px(W), px(H)), move |_, _| {
        div().size_full().flex().children(views.iter().map(|v| div().flex_1().h_full().child(v.clone()))).into_any_element()
    });
    cx.run_until_parked();
}

/// A few frames, so sizes come and pictures decode.
fn settle(views: &[Entity<Editor>], cx: &mut VisualTestContext) {
    for _ in 0..4 {
        frame(views, cx);
    }
}

/// Down to the end, `by` points a frame, checking after each frame.
fn scroll_down(ed: &Entity<Editor>, others: &[Entity<Editor>], by: f32, cx: &mut VisualTestContext, mut each: impl FnMut(&mut VisualTestContext)) {
    let mut views = vec![ed.clone()];
    views.extend_from_slice(others);
    let mut last = -1.;
    let mut still = 0;
    while still < 3 {
        ed.update(cx, |ed, _| ed.list.scroll_by(px(by)));
        settle(&views, cx);
        each(cx);
        let top = ed.read_with(cx, |ed, _| f32::from(ed.list.scroll_px_offset_for_scrollbar().y));
        still = if (top - last).abs() < 0.5 { still + 1 } else { 0 };
        last = top;
    }
}

fn to_top(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    ed.update(cx, |ed, _| ed.list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) }));
    settle(std::slice::from_ref(ed), cx);
}

fn held(prefix: &str) -> Vec<usize> {
    let mut v: Vec<usize> = image::held_paths()
        .iter()
        .filter_map(|p| p.file_name()?.to_str()?.strip_prefix(prefix)?.strip_suffix(".png")?.parse().ok())
        .collect();
    v.sort();
    v
}

fn decodes(p: &PathBuf) -> usize {
    DECODES.with_borrow(|d| d.get(p).copied().unwrap_or(0))
}

/// 400 × 300, decoded as it is: 480,000 bytes.
const ONE: u64 = 400 * 300 * 4;

fn limits(keep: u64, idle: u64, after: Duration) {
    TEST_LIMITS.set(Some(Limits { keep, idle, after }));
}

/// 300 pictures with room for 8: never more held than that (or than
/// what's on screen and preloaded, if that's more), and those let go are
/// the ones wanted longest ago, the top of the note.
#[gpui::test]
fn three_hundred_pictures_stay_under_the_limit(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-limit");
    limits(8 * ONE, 0, Duration::from_secs(10));
    let files = pngs("a", 300, 400, 300);
    let cx = window(cx);
    let ed = editor(note("a", 300), cx);
    settle(std::slice::from_ref(&ed), cx);
    let mut most = 0;
    scroll_down(&ed, &[], 600., cx, |_| {
        let n = held("a").len();
        most = most.max(n);
        assert!(image::held_bytes() <= 8 * ONE, "{n} held");
    });
    assert!(most >= 5, "pictures were held on the way ({most})");
    let kept = held("a");
    assert!(kept.iter().all(|&i| i >= 290), "the end of the note is kept: {kept:?}");
    assert!(decodes(&files[299]) == 1 && decodes(&files[0]) == 1, "each decoded once on the way down");
}

/// A second window, idle, keeps the pictures it shows while the first
/// scrolls through 300; so does a second pane in the same window.
#[gpui::test]
fn an_idle_window_and_a_second_pane_keep_theirs(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-windows");
    limits(4 * ONE, 0, Duration::from_secs(10));
    pngs("a", 300, 400, 300);
    pngs("b", 3, 400, 300);
    pngs("c", 3, 400, 300);
    let mut second = cx.clone();
    let other = window(&mut second);
    let idle = editor(note("b", 3), other);
    settle(std::slice::from_ref(&idle), other);
    assert_eq!(held("b"), [0, 1, 2]);
    let cx = window(cx);
    let ed = editor(note("a", 300), cx);
    let pane = editor(note("c", 3), cx);
    settle(&[ed.clone(), pane.clone()], cx);
    scroll_down(&ed, &[pane.clone()], 600., cx, |_| {
        assert_eq!(held("b"), [0, 1, 2], "the idle window's");
        assert_eq!(held("c"), [0, 1, 2], "the other pane's");
    });
    // The idle window closed: its pictures may go.
    other.update(|window, _| window.remove_window());
    drop(idle);
    cx.run_until_parked();
    scroll_down(&ed, &[pane.clone()], -600., cx, |_| {});
    assert!(held("b").is_empty(), "let go once its window closed: {:?}", held("b"));
}

/// In view and preloaded, together over the limit: they all stay, and
/// none is decoded twice over 20 frames.
#[gpui::test]
fn in_view_over_the_limit_goes_round_in_no_circles(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-circles");
    limits(1, 0, Duration::from_secs(10));
    let files = pngs("a", 12, 400, 300);
    let cx = window(cx);
    let ed = editor(note("a", 12), cx);
    for _ in 0..20 {
        frame(std::slice::from_ref(&ed), cx);
    }
    let shown = held("a");
    assert!(shown.len() >= 2, "{shown:?}");
    for f in &files {
        assert!(decodes(f) <= 1, "{} decoded {} times", f.display(), decodes(f));
    }
}

/// Back up the note: the first picture is there again, decoded once
/// more, with no fade.
#[gpui::test]
fn a_picture_let_go_comes_back_without_a_fade(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-back");
    limits(4 * ONE, 0, Duration::from_secs(10));
    let files = pngs("a", 60, 400, 300);
    let cx = window(cx);
    let ed = editor(note("a", 60), cx);
    settle(std::slice::from_ref(&ed), cx);
    let first = image::appeared(&files[0]).expect("it faded in once");
    scroll_down(&ed, &[], 600., cx, |_| {});
    assert!(!held("a").contains(&0), "let go");
    to_top(&ed, cx);
    assert!(held("a").contains(&0), "back");
    assert_eq!(decodes(&files[0]), 2, "decoded once more");
    assert_eq!(image::appeared(&files[0]), Some(first), "no second fade");
}

/// No picture on screen: after the delay, down to the low limit; one
/// shown again before that stops it.
#[gpui::test]
fn with_no_picture_shown_fewer_are_kept_after_a_while(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-idle");
    limits(100 * ONE, 2 * ONE, Duration::from_secs(10));
    pngs("a", 10, 400, 300);
    let cx = window(cx);
    let ed = editor(note("a", 10), cx);
    settle(std::slice::from_ref(&ed), cx);
    scroll_down(&ed, &[], 600., cx, |_| {});
    let all = held("a").len();
    assert_eq!(all, 10);
    let plain = |cx: &mut VisualTestContext| {
        ed.update(cx, |ed, cx| ed.replace_doc(Document { blocks: vec![Block::new(BlockId(7), BlockKind::Text)], ..Document::default() }, cx));
        settle(std::slice::from_ref(&ed), cx);
    };
    let pictures = |cx: &mut VisualTestContext| {
        ed.update(cx, |ed, cx| ed.replace_doc(note("a", 10), cx));
        settle(std::slice::from_ref(&ed), cx);
    };
    // Shown again before the delay: nothing goes.
    plain(cx);
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    pictures(cx);
    cx.executor().advance_clock(Duration::from_secs(20));
    cx.run_until_parked();
    assert_eq!(held("a").len(), all, "the timer stopped");
    // None shown for the delay: down to two.
    plain(cx);
    cx.executor().advance_clock(Duration::from_secs(9));
    cx.run_until_parked();
    assert_eq!(held("a").len(), all, "not yet");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(image::held_bytes() <= 2 * ONE, "{} bytes", image::held_bytes());
}

/// Another width replaces the one held, and so does the file changed on
/// disk; the bytes counted are the new ones only.
#[gpui::test]
fn a_new_width_or_a_changed_file_replaces_the_old(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-width");
    limits(100 * ONE, 0, Duration::from_secs(10));
    let files = pngs("a", 1, 1600, 1200);
    let cx = window(cx);
    let ed = editor(note("a", 1), cx);
    settle(std::slice::from_ref(&ed), cx);
    let wide = image::held_at(&files[0]).expect("held");
    let bytes = |w: u32| w as u64 * (w as u64 * 3 / 4) * 4;
    assert_eq!(image::held_bytes(), bytes(wide));
    ed.update(cx, |ed, cx| {
        if let BlockKind::Image { width, .. } = &mut ed.core.doc.blocks[1].kind {
            *width = Some(150.);
        }
        cx.notify();
    });
    settle(std::slice::from_ref(&ed), cx);
    let narrow = image::held_at(&files[0]).expect("held");
    assert!(narrow < wide, "{narrow} against {wide}");
    assert_eq!(image::held_bytes(), bytes(narrow), "only the new width counts");
    // The file changed: decoded again, counted once.
    std::thread::sleep(Duration::from_millis(20));
    pngs("a", 1, 800, 600);
    settle(std::slice::from_ref(&ed), cx);
    settle(std::slice::from_ref(&ed), cx);
    assert_eq!(image::held_paths().len(), 1);
    assert!(decodes(&files[0]) >= 3, "decoded again for the new file");
    let w = image::held_at(&files[0]).unwrap();
    assert_eq!(image::held_bytes(), bytes(w.min(800)));
}

/// A few frames with the views one above the other, each the window's
/// full width (side by side, both would be decoded at one width). The
/// tests' pictures are wide and short, so half the height doesn't
/// narrow them.
fn settle_stacked(views: &[Entity<Editor>], cx: &mut VisualTestContext) {
    for _ in 0..4 {
        let views = views.to_vec();
        cx.draw(point(px(0.), px(0.)), size(px(W), px(H)), move |_, _| {
            div().size_full().flex().flex_col().children(views.iter().map(|v| div().flex_1().w_full().child(v.clone()))).into_any_element()
        });
        cx.run_until_parked();
    }
}

/// The same note, its picture shown `width` points wide (narrower than
/// the column).
fn narrow_note(prefix: &str, width: f32) -> Document {
    let mut doc = note(prefix, 1);
    if let BlockKind::Image { width: w, .. } = &mut doc.blocks[1].kind {
        *w = Some(width);
    }
    doc
}

/// Two views showing one picture at two widths (a link preview over its
/// note): decoded for each once, not again and again as each asks for
/// its own width.
#[gpui::test]
fn two_views_at_two_widths_decode_once_each_and_settle(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-two-widths");
    limits(100 * ONE, 0, Duration::from_secs(10));
    let files = pngs("b", 1, 1600, 400);
    let cx = window(cx);
    let wide = editor(note("b", 1), cx);
    let narrow = editor(narrow_note("b", 150.), cx);
    let both = [wide.clone(), narrow.clone()];
    settle_stacked(&both, cx);
    let after = decodes(&files[0]);
    assert!(after <= 2, "{after} decodes to settle");
    for _ in 0..5 {
        settle_stacked(&both, cx);
    }
    assert_eq!(decodes(&files[0]), after, "no more decodes once both are shown");
}

/// A narrower view of a picture another view shows wider draws the wider
/// copy, scaled down: nothing decoded for it, one copy held.
#[gpui::test]
fn a_narrower_view_draws_the_wider_copy(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-narrower-reuses");
    limits(100 * ONE, 0, Duration::from_secs(10));
    let files = pngs("c", 1, 1600, 400);
    let cx = window(cx);
    let wide = editor(note("c", 1), cx);
    settle_stacked(std::slice::from_ref(&wide), cx);
    let (once, held) = (decodes(&files[0]), image::held_at(&files[0]).expect("held"));
    assert_eq!(once, 1);
    let narrow = editor(narrow_note("c", 150.), cx);
    settle_stacked(&[wide.clone(), narrow.clone()], cx);
    assert_eq!(decodes(&files[0]), 1, "the narrower view decoded nothing");
    assert_eq!(image::held_at(&files[0]), Some(held), "the wide copy is kept");
    assert_eq!(image::held_paths().len(), 1);
}

/// A wider view of a picture another view shows narrower decodes its own
/// width, which replaces the narrow copy: one copy, the wider.
#[gpui::test]
fn a_wider_view_decodes_its_own_width_and_replaces_the_narrow(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pics-wider-replaces");
    limits(100 * ONE, 0, Duration::from_secs(10));
    let files = pngs("d", 1, 1600, 400);
    let cx = window(cx);
    let narrow = editor(narrow_note("d", 150.), cx);
    settle_stacked(std::slice::from_ref(&narrow), cx);
    let small = image::held_at(&files[0]).expect("held");
    let wide = editor(note("d", 1), cx);
    settle_stacked(&[narrow.clone(), wide.clone()], cx);
    let big = image::held_at(&files[0]).expect("held");
    assert!(big > small, "{big} against {small}");
    assert_eq!(decodes(&files[0]), 2);
    let bytes = |w: u32| w as u64 * (w as u64 / 4) * 4;
    assert_eq!(image::held_bytes(), bytes(big), "one copy, the wider");
}
