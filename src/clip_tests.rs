//! Playing a recording (docs/tasks/recordings.md, part 3): play, pause,
//! the bar, the keys, one at a time. Nothing sounds here: a fake player.

use super::{ClipView, Glide, Sound, clock, time_text};
use crate::app::Workspace;
use crate::editor::clip_block::tests::last;
use crate::recording::tests::{B, RECORDED, click, edit, flush, guard, note, notice, open, start, stop};
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

/// One player: its file, where it is, and whether it plays.
struct Fake {
    file: String,
    at: Cell<f32>,
    plays: Cell<bool>,
}

struct Handle(Rc<Fake>);

thread_local! {
    /// Every player made, in order.
    static MADE: RefCell<Vec<Rc<Fake>>> = const { RefCell::new(Vec::new()) };
}

impl Sound for Handle {
    fn time(&self) -> f32 {
        self.0.at.get()
    }
    fn seek(&self, at: f32) {
        self.0.at.set(at);
    }
    fn playing(&self) -> bool {
        self.0.plays.get()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.plays.set(false);
    }
}

thread_local! {
    /// Every path the player was asked to open, in order.
    pub static PLAYED: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn sound(path: &Path, at: f32) -> Result<Box<dyn Sound>, String> {
    PLAYED.with_borrow_mut(|p| p.push(path.to_path_buf()));
    if std::fs::read(path).unwrap() == b"broken" {
        return Err("SYNC TEST".into());
    }
    let f = Rc::new(Fake { file: path.file_stem().unwrap().to_string_lossy().into(), at: Cell::new(at), plays: Cell::new(true) });
    MADE.with_borrow_mut(|m| m.push(f.clone()));
    Ok(Box::new(Handle(f)))
}

/// What sounds now: each file, and where it is.
pub fn sounding() -> Vec<(String, f32)> {
    MADE.with_borrow(|m| m.iter().filter(|f| f.plays.get()).map(|f| (f.file.clone(), f.at.get())).collect())
}

/// `s` seconds pass, for the player as for the app.
pub fn wait(s: f32, cx: &mut VisualTestContext) {
    let steps = (s * 20.).round() as usize;
    for _ in 0..steps {
        MADE.with_borrow(|m| {
            for f in m.iter().filter(|f| f.plays.get()) {
                f.at.set(f.at.get() + 0.05);
                if f.at.get() > LEN {
                    f.at.set(0.);
                    f.plays.set(false);
                }
            }
        });
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
}

pub const LEN: f32 = 20.;
/// The recordings in a note made here.
pub const ONE: BlockId = BlockId(601);
pub const TWO: BlockId = BlockId(602);

/// A note with two recordings of `LEN` seconds, "<title> 601" and "… 602",
/// between two paragraphs. Shown.
fn clips(ws: &Entity<Workspace>, title: &str, cx: &mut VisualTestContext) -> DocId {
    let n = note(ws, title, cx);
    edit(ws, cx, |core| {
        for (i, id) in [ONE, TWO].into_iter().enumerate() {
            let path = crate::persistence::app_dir().join("audio").join(format!("{title} {}.m4a", id.0));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"SYNC TEST").unwrap();
            let mut b = Block::new(id, BlockKind::Audio { src: path.to_string_lossy().into(), duration_s: LEN });
            b.text = RichText::plain(format!("Lecture {}", i + 1));
            core.doc.blocks.insert(1 + i, b);
        }
        core.touch();
    });
    flush(ws, cx);
    n
}

pub fn sel(name: &str, b: BlockId) -> &'static str {
    Box::leak(format!("{name}-{}", b.0).into_boxed_str())
}

fn play(b: BlockId) -> &'static str {
    sel("audio-play", b)
}

/// `part` of the way along `b`'s bar.
fn on_bar(b: BlockId, part: f32, cx: &mut VisualTestContext) -> Point<Pixels> {
    let r = cx.debug_bounds(sel("audio-bar", b)).expect("a bar");
    point(r.left() + r.size.width * part, r.center().y)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.12
}

pub fn setup<'a>(name: &'static str, cx: &'a mut TestAppContext) -> (impl Sized, Entity<Workspace>, DocId, &'a mut VisualTestContext) {
    let g = guard(name);
    MADE.with_borrow_mut(Vec::clear);
    let (ws, cx) = open(cx);
    let n = clips(&ws, "a", cx);
    (g, ws, n, cx)
}

fn select(ws: &Entity<Workspace>, b: BlockId, cx: &mut VisualTestContext) {
    let pill = cx.debug_bounds(sel("audio-pill", b)).unwrap();
    // Its padding: not the button, nor the bar.
    cx.simulate_click(pill.origin + point(px(4.), px(4.)), Modifiers::none());
    cx.run_until_parked();
    let caret = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.unwrap());
    assert!(caret.is_collapsed() && caret.caret.block == b && last(b).lit, "selected");
    // A second press doesn't select a word of its name.
    cx.simulate_event(gpui::MouseDownEvent { position: pill.origin + point(px(4.), px(4.)), modifiers: Modifiers::none(), button: MouseButton::Left, click_count: 2, first_mouse: false });
    cx.simulate_mouse_up(pill.origin + point(px(4.), px(4.)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.unwrap().is_collapsed()));
}

#[test]
fn times() {
    assert_eq!([clock(0.), clock(7.9), clock(92.), clock(3723.)], ["0:00", "0:07", "1:32", "1:02:03"]);
    assert_eq!(time_text(7.2, 91.6), "0:07 / 1:32");
    assert_eq!(time_text(92., 91.6), "1:32 / 1:32");
    assert_eq!(clock(-1.), "0:00");
}

/// The bar is where the sound is, whenever the app started, and it never
/// starts over before the next drawing. And it's seen: GPUI draws nothing
/// of a move that starts out of sight, and the line and the knob vanished
/// while a recording played (the owner, build 561).
#[test]
fn the_bar_glides_with_the_sound_and_starts_in_sight() {
    let w = 390.0_f32;
    for elapsed in [2., 3.3, 7.99, 8., 13.5, 15.9, 16., 47.3, 1000.7, 90_000.4, 1_000_000.6] {
        for len in [2.0_f32, 5., 20.9, 92., 3600.] {
            for part in [0., 0.01, 0.5, 0.99, 1.] {
                let (x, speed) = (w * part, w / len);
                let ran = Duration::from_secs_f64(elapsed);
                let g = Glide::new(speed, ran).expect("it glides");
                // Its start, which GPUI clips by, and its place then, as
                // GPUI reckons it.
                let (start, end) = g.places(x);
                let x_at = |later: f64| {
                    let into = (ran + Duration::from_secs_f64(later)).as_nanos() % g.period.as_nanos();
                    start + (end - start) * (into as f32 / g.period.as_nanos() as f32)
                };
                assert!((0. ..=w).contains(&start), "{elapsed} {len} {part}: the knob starts at {start}");
                assert!(crate::editor::clip_block::line_end(start) >= 1., "{elapsed} {len} {part}: the line has nothing in sight");
                for later in [0., 0.005, 0.5, 1.1, 1.9] {
                    let want = x + speed * later as f32;
                    assert!((x_at(later) - want).abs() < 0.6, "{elapsed} {len} {part} +{later}: {} not {want}", x_at(later));
                }
            }
        }
    }
    // Just started: no move, and no wrong one.
    for elapsed in [0., 0.4, 1.9] {
        assert_eq!(Glide::new(10., Duration::from_secs_f32(elapsed)), None);
    }
}

#[gpui::test]
fn play_pause_and_go_on_there(cx: &mut TestAppContext) {
    let (_g, _ws, _n, cx) = setup("pause", cx);
    assert_eq!(last(ONE).view, ClipView::default());
    click(play(ONE), cx);
    assert_eq!(sounding(), [("a 601".into(), 0.)]);
    assert!(last(ONE).view.playing && last(ONE).view.moving);
    wait(7.2, cx);
    assert_eq!(last(ONE).view.at as u32, 7, "the time follows");
    click(play(ONE), cx);
    assert_eq!(sounding(), []);
    let v = last(ONE).view;
    assert!(!v.playing && !v.moving && near(v.at, 7.2), "{v:?}");
    wait(3., cx);
    click(play(ONE), cx);
    assert!(near(sounding()[0].1, 7.2), "on from there");
    // The end: back at the start, and silent.
    wait(14., cx);
    assert_eq!((sounding(), last(ONE).view), (vec![], ClipView::default()));
    click(play(ONE), cx);
    assert_eq!(sounding(), [("a 601".into(), 0.)], "from the start again");
}

/// Once a second while it plays, and never when nothing does.
#[gpui::test]
fn it_draws_once_a_second_and_not_at_all_when_silent(cx: &mut TestAppContext) {
    let (_g, _ws, _n, cx) = setup("draws", cx);
    let drawn = |cx: &mut VisualTestContext, s: f32| {
        let was = last(ONE).times;
        wait(s, cx);
        last(ONE).times - was
    };
    drawn(cx, 10.);
    assert_eq!(drawn(cx, 10.), 0, "before");
    click(play(ONE), cx);
    let n = drawn(cx, 10.);
    assert!((9..=11).contains(&n), "drawn {n} times in 10 s");
    // The bar moves without asking for frames. (The first were asked for
    // when the note opened.)
    cx.update(|window, cx| window.simulate_next_frame(cx));
    let mut asked = 0;
    for _ in 0..40 {
        wait(0.05, cx);
        asked += cx.update(|window, cx| window.simulate_next_frame(cx));
    }
    assert_eq!(asked, 0);
    click(play(ONE), cx);
    assert_eq!(drawn(cx, 10.), 0, "paused");
    click(play(ONE), cx);
    drawn(cx, 9.);
    assert_eq!((sounding(), drawn(cx, 10.)), (vec![], 0), "ended");
}

#[gpui::test]
fn one_plays_at_a_time_in_all_windows(cx: &mut TestAppContext) {
    let mut second = cx.clone();
    let (_g, a, n, acx) = setup("one", cx);
    click(play(ONE), acx);
    wait(3., acx);
    click(play(TWO), acx);
    assert_eq!(sounding(), [("a 602".into(), 0.)]);
    assert!(near(last(ONE).view.at, 3.), "the other goes on there later");
    wait(2., acx);
    let (b, bcx) = open(&mut second);
    clips(&b, "b", bcx);
    click(play(ONE), bcx);
    acx.run_until_parked();
    assert_eq!(sounding(), [("b 601".into(), 0.)], "also in another window");
    // The same note in both: both show it, and either pauses it.
    b.update_in(bcx, |ws, window, cx| ws.open(n, window, cx));
    bcx.run_until_parked();
    assert_eq!(sounding(), [], "its note closed");
    click(play(TWO), bcx);
    acx.run_until_parked();
    assert!(near(sounding()[0].1, 2.));
    let view = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).clips.iter().find(|(b, _)| *b == TWO).unwrap().1.playing);
    assert!(view(&a, acx) && view(&b, bcx), "both show it");
    click(play(TWO), acx);
    assert_eq!(sounding(), []);
}

/// Click and drag: playing and paused, past both ends, let go outside.
#[gpui::test]
fn the_bar_goes_where_it_is_dragged(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("drag", cx);
    let before = ws.read_with(cx, |ws, cx| {
        let c = &ws.editor.read(cx).core;
        (c.sel, c.revision(), c.can_undo())
    });
    let to = on_bar(ONE, 0.5, cx);
    cx.simulate_click(to, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(sounding(), [], "a click on a silent one plays nothing");
    assert!(near(last(ONE).view.at, 10.));
    // Dragged, still silent; above the block, then past both ends.
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::none());
    for (p, at) in [(point(on_bar(ONE, 0.25, cx).x, px(2.)), 5.), (point(px(1.), px(2.)), 0.), (point(px(5000.), px(900.)), LEN)] {
        cx.simulate_mouse_move(p, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert!(near(last(ONE).view.at, at), "{at}: {:?}", last(ONE).view);
    }
    let to_15 = point(on_bar(ONE, 0.75, cx).x, px(2.));
    cx.simulate_mouse_up(to_15, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(near(last(ONE).view.at, 15.) && sounding().is_empty());
    let after = point(on_bar(ONE, 0.1, cx).x, px(2.));
    cx.simulate_mouse_move(after, None, Modifiers::none());
    cx.run_until_parked();
    assert!(near(last(ONE).view.at, 15.), "let go is let go");
    // Playing: it waits while held, and plays on from there.
    click(play(ONE), cx);
    let to = on_bar(ONE, 0.2, cx);
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(sounding(), []);
    wait(3., cx);
    let v = last(ONE).view;
    assert!(near(v.at, 4.) && v.playing && !v.moving, "held: {v:?}");
    let to_8 = on_bar(ONE, 0.4, cx);
    cx.simulate_mouse_up(to_8, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(near(sounding()[0].1, 8.));
    // Let go at the end: done, back at the start.
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(px(5000.), px(2.)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!((sounding(), last(ONE).view), (vec![], ClipView::default()));
    let now = ws.read_with(cx, |ws, cx| {
        let c = &ws.editor.read(cx).core;
        (c.sel, c.revision(), c.can_undo())
    });
    assert_eq!(now, before, "nothing selected, no undo step, the note unchanged");
}

/// Selected: Space, ← and →. In Vim's Normal mode the keys are Vim's.
#[gpui::test]
fn the_keys(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("keys", cx);
    cx.simulate_input(" ");
    assert_eq!(sounding(), [], "not selected: a space");
    select(&ws, ONE, cx);
    let text = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.clone());
    let was = text(cx);
    cx.simulate_input(" ");
    cx.run_until_parked();
    assert_eq!(sounding().len(), 1);
    wait(1., cx);
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert!(near(sounding()[0].1, 6.));
    cx.simulate_keystrokes("left left");
    cx.run_until_parked();
    assert!(near(sounding()[0].1, 0.), "never before the start");
    cx.simulate_input(" ");
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert!(sounding().is_empty() && near(last(ONE).view.at, 5.), "paused too");
    assert_eq!(text(cx), was);
    // Down and up step on and off it, from the text above and below.
    edit(&ws, cx, |core| core.sel = Some(Sel::caret(Pos { block: BlockId(500), offset: 3 })));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(last(ONE).lit, "down from the text");
    edit(&ws, cx, |core| core.sel = Some(Sel::caret(Pos { block: B, offset: 0 })));
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert!(last(TWO).lit, "up from the text");
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(last(TWO).lit && !last(ONE).lit);
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert!(last(ONE).lit);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.set_vim(true, false, cx)));
    cx.simulate_input(" ");
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert!(sounding().is_empty() && near(last(ONE).view.at, 5.), "Vim's Normal mode");
    assert_eq!(text(cx), was);
}

/// Deleted, or its note closed: it stops. The AI writing the note again
/// leaves it playing: it's the same block.
#[gpui::test]
fn it_stops_with_its_block_and_its_note(cx: &mut TestAppContext) {
    let (_g, ws, n, cx) = setup("stops", cx);
    click(play(ONE), cx);
    wait(2., cx);
    let md = ws.read_with(cx, |ws, cx| learning_skills_core::format::markdown::to_markdown(ws.lib(cx).get(n).unwrap()));
    let (reply, _answer) = std::sync::mpsc::channel();
    let args = serde_json::json!({ "id_or_slug": n.0.to_string(), "markdown": format!("New first line.\n\n{md}") });
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("write_note", args, reply), cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.text.clone()), "New first line.");
    wait(1., cx);
    assert!(near(sounding()[0].1, 3.), "the AI wrote the note");
    edit(&ws, cx, |core| {
        core.doc.blocks.retain(|b| b.id != ONE);
        core.touch();
    });
    assert_eq!(sounding(), [], "its block deleted");
    click(play(TWO), cx);
    wait(2., cx);
    let other = note(&ws, "SYNC TEST other", cx);
    assert_eq!(sounding(), [], "its note closed");
    ws.update_in(cx, |ws, window, cx| ws.open(n, window, cx));
    cx.run_until_parked();
    assert_eq!(last(TWO).view, ClipView::default(), "from the start next time");
    // In a pane of its own; closed, it stops.
    ws.update_in(cx, |ws, window, cx| ws.split_with(other, crate::app::panes::Side::Right, window, cx));
    cx.run_until_parked();
    click(play(TWO), cx);
    wait(1., cx);
    assert_eq!(sounding().len(), 1, "with another pane beside it");
    ws.update_in(cx, |ws, window, cx| {
        assert_eq!(ws.current, Some(n));
        ws.close_focused_pane(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(sounding(), [], "its pane closed");
    // The note in two panes: the one it was started in counts.
    ws.update_in(cx, |ws, window, cx| {
        ws.open(n, window, cx);
        ws.split_with(n, crate::app::panes::Side::Right, window, cx);
    });
    cx.run_until_parked();
    let toggle = crate::editor::render::AudioAction::Toggle(TWO);
    ws.update(cx, |ws, cx| ws.audio_action(&toggle, cx));
    assert_eq!(sounding().len(), 1);
    ws.update_in(cx, |ws, window, cx| ws.open(other, window, cx));
    cx.run_until_parked();
    assert_eq!(sounding(), [], "still open in the other pane");
}

#[gpui::test]
fn closing_its_window_stops_it(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("window", cx);
    click(play(ONE), cx);
    drop(ws);
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(sounding(), []);
}

/// The microphone: a recording, and dictation, Live and a quiz (`listen`).
#[gpui::test]
fn the_microphone_pauses_it(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("mic", cx);
    click(play(ONE), cx);
    wait(2., cx);
    ws.update(cx, |ws, cx| _ = ws.listen(cx));
    cx.run_until_parked();
    assert!(sounding().is_empty() && near(last(ONE).view.at, 2.));
    click(play(ONE), cx);
    start(&ws, B, cx);
    assert!(sounding().is_empty() && near(last(ONE).view.at, 2.));
}

/// No file here: no button, and it says why. One that can't be played.
#[gpui::test]
fn no_file_and_a_broken_one(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("broken", cx);
    let audio = crate::persistence::app_dir().join("audio");
    std::fs::remove_file(audio.join("a 601.m4a")).unwrap();
    std::fs::write(audio.join("a 602.m4a"), b"broken").unwrap();
    ws.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(!last(ONE).there && last(TWO).there);
    assert!(cx.debug_bounds(sel("audio-bar", ONE)).is_none());
    click(play(ONE), cx);
    select(&ws, ONE, cx);
    cx.simulate_input(" ");
    cx.run_until_parked();
    assert_eq!(sounding(), []);
    click(play(TWO), cx);
    assert_eq!(notice(&ws, cx), "This recording couldn\u{2019}t be played.");
    assert_eq!(last(TWO).view, ClipView::default());
}

/// The recorder's own time, once a second. Only Stop stops it.
#[gpui::test]
fn while_it_records(cx: &mut TestAppContext) {
    let (_g, ws, _n, cx) = setup("records", cx);
    RECORDED.set(0.);
    start(&ws, B, cx);
    assert_eq!(last(B).recording, Some(0.));
    RECORDED.set(41.95);
    wait(1.1, cx);
    RECORDED.set(42.4);
    let was = last(B).times;
    wait(5., cx);
    assert_eq!(last(B).recording, Some(42.4), "the recorder's, not a count");
    let n = last(B).times - was;
    assert!((4..=9).contains(&n), "drawn {n} times in 5 s");
    let pill = cx.debug_bounds(sel("audio-pill", B)).unwrap();
    for part in [0.02, 0.2, 0.5] {
        cx.simulate_click(point(pill.left() + pill.size.width * part, pill.center().y), Modifiers::none());
        cx.run_until_parked();
    }
    assert!(last(B).recording.is_some(), "a click beside the button");
    click(stop(B), cx);
    assert!(last(B).recording.is_none() && last(B).there, "its play button at once");
    let was = last(B).times;
    wait(5., cx);
    assert_eq!(last(B).times, was);
}
