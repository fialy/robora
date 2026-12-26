//! The video window: opened by a YouTube link, one at a time, no note
//! window; and its strip: record under the link, play it back. The player,
//! the microphone and the sound are stand-ins: never the web, never heard.

use super::{Place, Screen, Sounds, VideoWindow, find, play};
use crate::app::Workspace;
use crate::clip::tests::sounding;
use crate::editor::EditorEvent;
use crate::recording::ToggleRecording;
use crate::recording::tests::{B, guard, note, open};
use gpui::{AnyWindowHandle, App, Entity, MouseButton, NativeView, TestAppContext, VisualTestContext, Window, WindowHandle};
use learning_skills_core::{Block, BlockId, BlockKind, DocId};
use learning_skills_video::{Video, youtube};
use std::cell::{Cell, RefCell};
use std::time::Duration;

const LINK: BlockId = BlockId(500);

thread_local! {
    /// The videos loaded, in order.
    static LOADED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static PLAYING: Cell<bool> = const { Cell::new(false) };
    /// Where the video is.
    static AT: Cell<f32> = const { Cell::new(0.) };
    static TYPING: Cell<bool> = const { Cell::new(false) };
    static HELD: Cell<bool> = const { Cell::new(false) };
    /// Whether the player does what `pause` asks.
    static OBEYS: Cell<bool> = const { Cell::new(true) };
    /// The players there are.
    static SCREENS: Cell<usize> = const { Cell::new(0) };
}

struct Fake;

impl Screen for Fake {
    fn load(&self, v: &Video) {
        LOADED.with_borrow_mut(|l| l.push(v.id().to_string()));
        PLAYING.set(true);
    }
    fn play(&self) {
        PLAYING.set(true);
    }
    fn pause(&self) {
        if OBEYS.get() {
            PLAYING.set(false);
        }
    }
    fn seek(&self, s: f32) {
        AT.set(s);
    }
    fn now(&self) -> (bool, f32) {
        (PLAYING.get(), AT.get())
    }
    fn typing(&self) -> bool {
        TYPING.get()
    }
    fn died(&self) -> bool {
        false
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        PLAYING.set(false);
        SCREENS.set(SCREENS.get() - 1);
    }
}

pub(super) fn held() -> bool {
    HELD.get()
}

pub(super) fn screen(_: &mut Window, _: &mut App) -> Option<(Box<dyn Screen>, Option<NativeView>)> {
    SCREENS.set(SCREENS.get() + 1);
    Some((Box::new(Fake), None))
}

fn video(id: &str) -> Video {
    youtube(&format!("https://youtu.be/{id}")).unwrap()
}

fn fresh(name: &str) -> impl Sized + use<> {
    LOADED.with_borrow_mut(|l| l.clear());
    PLAYING.set(false);
    OBEYS.set(true);
    AT.set(0.);
    TYPING.set(false);
    HELD.set(false);
    let name = format!("video-{name}");
    guard(&name)
}

/// The link in block `LINK` of `n` clicked: the window it plays in.
fn clicked(n: DocId, cx: &mut VisualTestContext) -> WindowHandle<VideoWindow> {
    cx.update(|_, cx| play(video("jNQXAC9IVRw"), Some(Place { note: n, link: Some(LINK) }), cx));
    pass(300, cx);
    cx.update(|_, cx| find(cx)).expect("the video window")
}

fn pass(ms: u64, cx: &mut VisualTestContext) {
    for _ in 0..ms.div_ceil(50) {
        if PLAYING.get() {
            AT.set(AT.get() + 0.05);
        }
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
}

fn record(w: WindowHandle<VideoWindow>, cx: &mut VisualTestContext) {
    w.update(cx, |v, _, cx| v.record_or_stop(cx)).unwrap();
    pass(300, cx);
}

fn play_take(w: WindowHandle<VideoWindow>, cx: &mut VisualTestContext) {
    w.update(cx, |v, _, cx| v.hear_take(cx)).unwrap();
    cx.run_until_parked();
}

fn close(w: WindowHandle<VideoWindow>, cx: &mut VisualTestContext) {
    w.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
}

/// Each block of `n` in the library: its id, and for a recording whether
/// it has its file.
fn blocks(ws: &Entity<Workspace>, n: DocId, cx: &mut VisualTestContext) -> Vec<(BlockId, Option<bool>)> {
    let take = |b: &Block| match &b.kind {
        BlockKind::Audio { src, .. } => Some(!src.is_empty()),
        _ => None,
    };
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(n).unwrap().blocks.iter().map(|b| (b.id, take(b))).collect())
}

fn runs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, cx| ws.sh(cx).recording.is_some())
}

fn windows(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| cx.windows().len())
}

#[gpui::test]
fn a_link_in_a_note_opens_one_window_and_the_next_plays_in_it(cx: &mut TestAppContext) {
    let _g = fresh("one");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let editor = ws.read_with(cx, |ws, _| ws.editor.clone());
    for id in ["jNQXAC9IVRw", "M7lc1UVf-VE"] {
        editor.update(cx, |_, cx| cx.emit(EditorEvent::PlayVideo { video: video(id), block: Some(LINK) }));
        cx.run_until_parked();
        assert_eq!(windows(cx), 2, "the notes, and one video window");
    }
    assert_eq!(LOADED.with_borrow(|l| l.clone()), ["jNQXAC9IVRw", "M7lc1UVf-VE"]);
    assert_eq!(SCREENS.get(), 1, "the same player");
    let w = cx.update(|_, cx| find(cx)).unwrap();
    assert_eq!(w.read_with(cx, |v, _| v.from).unwrap(), Some(Place { note: n, link: Some(LINK) }));
}

/// Its root isn't a `Workspace`: what goes through the app's windows
/// copes, it isn't kept for the next launch, and closing it leaves the notes.
#[gpui::test]
fn it_is_no_note_window(cx: &mut TestAppContext) {
    let _g = fresh("no-note");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let kept = |cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| ws.save_session(cx));
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| ws.window_state(cx));
        cx.update(|_, cx| crate::mcp_bridge::call_window(cx).map(AnyWindowHandle::from))
    };
    let before = kept(cx);
    let w = clicked(n, cx);
    w.update(cx, |_, window, _| window.activate_window()).unwrap();
    cx.run_until_parked();
    assert_eq!(kept(cx), before, "an AI call goes to the note window");
    let mut others = 0;
    let me = ws.read_with(cx, |ws, _| ws.me.unwrap());
    cx.update(|_, cx| crate::shared::for_other_windows(cx, me, |_, _, _| others += 1));
    assert_eq!(others, 0);
    close(w, cx);
    assert_eq!((windows(cx), PLAYING.get(), SCREENS.get()), (1, false, 0), "silent and gone, the notes stay");
}

#[gpui::test]
fn close_tab_closes_it(cx: &mut TestAppContext) {
    let _g = fresh("cmd-w");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.simulate_keystrokes("cmd-w");
    vcx.run_until_parked();
    assert_eq!(windows(cx), 1, "the video's window went");
    assert!(!PLAYING.get());
}

/// So the app still quits when its last note window closes.
#[gpui::test]
fn it_goes_with_the_last_note_window(cx: &mut TestAppContext) {
    let _g = fresh("last");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    record(w, cx);
    let shared = ws.read_with(cx, |ws, _| ws.shared.clone());
    drop(ws);
    cx.update(|window, _| window.remove_window());
    cx.cx.run_until_parked();
    assert_eq!(cx.cx.update(|cx| cx.windows().len()), 0);
    assert!(shared.read_with(&cx.cx, |sh, _| sh.recording.is_none()), "its recording was finished");
}

/// Takes go right under the link's block, in order, whatever note is open.
#[gpui::test]
fn takes_go_under_the_link_in_its_own_note(cx: &mut TestAppContext) {
    let _g = fresh("under");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let other = note(&ws, "SYNC TEST another", cx);
    assert!(PLAYING.get());
    record(w, cx);
    assert!(!PLAYING.get(), "the video was paused");
    assert!(runs(&ws, cx));
    let b = blocks(&ws, n, cx);
    assert_eq!((b.len(), b[0].0, b[1].1, b[2].0), (3, LINK, Some(false), B), "{b:?}");
    let first = b[1].0;
    record(w, cx);
    assert!(!runs(&ws, cx));
    record(w, cx);
    record(w, cx);
    let b = blocks(&ws, n, cx);
    assert_eq!((b.len(), b[1], b[2].1, b[3].0), (4, (first, Some(true)), Some(true), B), "the second after the first: {b:?}");
    assert_eq!(blocks(&ws, other, cx).len(), 2, "the open note has none");
    let stored = crate::persistence::open_library().unwrap().get(n).unwrap().blocks.len();
    assert_eq!(stored, 4, "saved");
}

/// In the note that's open too: the editor shows it, and doesn't save the
/// note without it. What was just typed stays.
#[gpui::test]
fn the_open_note_shows_the_take_and_keeps_what_was_typed(cx: &mut TestAppContext) {
    let _g = fresh("shown");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    crate::recording::tests::edit(&ws, cx, |core| {
        core.doc.blocks[1].text = learning_skills_core::RichText::plain("typed");
        core.touch();
    });
    record(w, cx);
    record(w, cx);
    crate::recording::tests::flush(&ws, cx);
    let shown: Vec<_> = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().map(|b| b.id).collect());
    let kept = blocks(&ws, n, cx);
    assert_eq!(shown, kept.iter().map(|b| b.0).collect::<Vec<_>>());
    assert_eq!((kept.len(), kept[1].1), (3, Some(true)));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(n).unwrap().blocks[2].text.text.clone()), "typed");
}

#[gpui::test]
fn without_the_links_block_a_take_goes_to_the_end(cx: &mut TestAppContext) {
    let _g = fresh("end");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    note(&ws, "SYNC TEST another", cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.get_mut(n).unwrap().blocks.retain(|b| b.id != LINK)));
    record(w, cx);
    record(w, cx);
    let b = blocks(&ws, n, cx);
    assert_eq!((b.len(), b[0].0, b[1].1), (2, B, Some(true)), "{b:?}");
}

/// One recording in the whole app: the strip stops the one a note runs.
#[gpui::test]
fn one_recording_at_a_time(cx: &mut TestAppContext) {
    let _g = fresh("single");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    crate::recording::tests::start(&ws, B, cx);
    assert!(runs(&ws, cx));
    let before = blocks(&ws, n, cx);
    let refused = ws.update(cx, |ws, cx| ws.record_under(n, Some(LINK), None, cx));
    assert!(refused.is_err());
    assert_eq!(blocks(&ws, n, cx), before, "nothing added");
    record(w, cx);
    assert!(!runs(&ws, cx), "stopped, no second one started");
    assert_eq!(blocks(&ws, n, cx).len(), before.len());
}

#[gpui::test]
fn closing_it_finishes_its_own_recording_only(cx: &mut TestAppContext) {
    let _g = fresh("close");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    record(w, cx);
    close(w, cx);
    assert!(!runs(&ws, cx));
    let b = blocks(&ws, n, cx);
    assert_eq!((b.len(), b[1].1), (3, Some(true)), "the take is kept: {b:?}");
    // One started in the note goes on.
    let w = clicked(n, cx);
    crate::recording::tests::start(&ws, B, cx);
    pass(300, cx);
    close(w, cx);
    assert!(runs(&ws, cx));
    ws.update(cx, |ws, cx| ws.end_recording(cx));
}

/// Another link clicked while it records: the take is finished first.
#[gpui::test]
fn another_link_finishes_the_recording(cx: &mut TestAppContext) {
    let _g = fresh("other-link");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    record(w, cx);
    cx.update(|_, cx| play(video("M7lc1UVf-VE"), Some(Place { note: n, link: Some(B) }), cx));
    cx.run_until_parked();
    assert!(PLAYING.get() && !runs(&ws, cx), "the microphone doesn't hear the next video");
    assert_eq!(blocks(&ws, n, cx)[1].1, Some(true), "the take is kept");
    close(w, cx);
}

/// ⌃⌘R with the video window in front, as the strip's button.
#[gpui::test]
fn the_record_key_works_in_it(cx: &mut TestAppContext) {
    let _g = fresh("key");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.simulate_keystrokes("ctrl-cmd-r");
    pass(300, &mut vcx);
    assert!(runs(&ws, &mut vcx));
    vcx.dispatch_action(ToggleRecording);
    pass(300, &mut vcx);
    assert!(!runs(&ws, &mut vcx));
    assert_eq!(blocks(&ws, n, &mut vcx)[1].1, Some(true));
}

#[gpui::test]
fn the_take_and_the_video_never_play_together(cx: &mut TestAppContext) {
    let _g = fresh("back");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    play_take(w, cx);
    assert!(sounding().is_empty(), "nothing to play yet");
    record(w, cx);
    record(w, cx);
    w.update(cx, |v, _, cx| v.play_or_pause(cx)).unwrap();
    pass(300, cx);
    assert!(PLAYING.get());
    play_take(w, cx);
    assert_eq!((sounding().len(), PLAYING.get()), (1, false), "the take, not the video");
    play_take(w, cx);
    assert!(sounding().is_empty(), "paused");
    play_take(w, cx);
    pass(600, cx);
    PLAYING.set(true); // Its own play button.
    pass(300, cx);
    assert!(sounding().is_empty(), "the video, not the take");
    w.update(cx, |v, _, cx| v.play_or_pause(cx)).unwrap();
    play_take(w, cx);
    assert_eq!(sounding().len(), 1);
    close(w, cx);
    assert!(sounding().is_empty(), "closing stops it");
}

/// No microphone: said, and the note is as it was. From a chat: nowhere to
/// record into.
#[gpui::test]
fn a_recording_that_cant_start_changes_nothing(cx: &mut TestAppContext) {
    let _g = fresh("denied");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    crate::recording::tests::deny();
    record(w, cx);
    assert!(w.read_with(cx, |v, _| v.notice.clone()).unwrap().is_some_and(|n| n.contains("microphone")));
    assert_eq!(blocks(&ws, n, cx).len(), 2);
    cx.update(|_, cx| play(video("jNQXAC9IVRw"), None, cx));
    pass(300, cx);
    record(w, cx);
    assert!(!runs(&ws, cx));
}

/// What the strip shows: (the video plays, the line plays again, a
/// recording runs, a take plays).
fn state(w: WindowHandle<VideoWindow>, cx: &mut VisualTestContext) -> (bool, bool, bool, bool) {
    w.read_with(cx, |v, _| (v.shown.playing, v.shown.again, v.shown.recording.is_some(), v.shown.take_plays)).unwrap()
}

/// The whole loop by its keys, then every key in every state: only ever
/// one thing at a time, and no take lost.
#[gpui::test]
fn the_keys_go_round_the_loop(cx: &mut TestAppContext) {
    let _g = fresh("loop");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    let key = |k: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(k);
        pass(200, cx);
        state(w, cx)
    };
    let line = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| v.line.line()).unwrap();
    pass(2000, cx);
    assert_eq!(key("space", cx), (false, false, false, false), "paused");
    let l = line(cx).expect("a line");
    assert_eq!(key("r", cx), (false, false, true, false), "records");
    assert_eq!(key("r", cx), (false, false, false, false), "stopped");
    assert_eq!(key("l", cx), (false, false, false, true), "hears it");
    assert_eq!(key("a", cx), (true, true, false, false), "the line, not the take");
    pass(3000, cx);
    assert_eq!(state(w, cx), (false, false, false, false), "it stopped at its end");
    assert_eq!((line(cx), AT.get()), (Some(l), l.1));
    assert_eq!(key("r", cx), (false, false, true, false));
    assert_eq!(key("space", cx), (true, false, false, false), "saved, and on");
    assert!(sounding().is_empty());
    pass(1000, cx);
    assert!(!key("space", cx).0);
    assert_eq!(line(cx).unwrap().0, l.1, "the next line starts there");
    let mut takes = 2;
    // From each state, each key.
    for from in ["space", "a", "r", "l"] {
        for to in ["space", "a", "r", "l"] {
            let start = key(from, cx);
            takes += usize::from(start.2);
            let s = key(to, cx);
            takes += usize::from(s.2 && to == "r");
            let on = [s.0, s.2, s.3].iter().filter(|x| **x).count();
            let want = match to {
                _ if from == to && to != "a" => (false, false, false, false),
                "space" if from == "a" => (false, false, false, false),
                "space" => (true, false, false, false),
                "a" => (true, true, false, false),
                "r" => (false, false, true, false),
                _ => (false, false, false, true),
            };
            assert_eq!(s, want, "{from} then {to}");
            assert!(on <= 1);
            assert_eq!((PLAYING.get(), sounding().len()), (s.0, usize::from(s.3)), "{from} then {to}");
            // Back to nothing.
            if s.2 { key("r", cx); }
            if s.3 { key("l", cx); }
            if s.0 { key("space", cx); }
            assert_eq!(state(w, cx), (false, false, false, false));
        }
    }
    let b = blocks(&ws, n, cx);
    let kept = b.iter().filter(|b| b.1 == Some(true)).count();
    assert_eq!((kept, b.len()), (takes, takes + 2), "every take, in its own block");
}

/// Held keys, keys with ⌘, ⌃ or ⌥, and typing in the page do nothing; nor
/// do the keys in a note.
#[gpui::test]
fn the_keys_are_only_its_own_and_only_once(cx: &mut TestAppContext) {
    let _g = fresh("keys-only");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    for k in ["cmd-r", "ctrl-r", "alt-r", "alt-space", "alt-2", "alt-5", "alt-8"] {
        vcx.simulate_keystrokes(k);
        pass(200, &mut vcx);
        assert_eq!(state(w, &mut vcx), (true, false, false, false), "{k}");
    }
    HELD.set(true);
    vcx.simulate_keystrokes("space r");
    pass(200, &mut vcx);
    assert_eq!(state(w, &mut vcx), (true, false, false, false), "held");
    HELD.set(false);
    TYPING.set(true);
    pass(100, &mut vcx);
    vcx.simulate_keystrokes("space r");
    pass(200, &mut vcx);
    assert_eq!(state(w, &mut vcx), (true, false, false, false), "typed in the page");
    TYPING.set(false);
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("r l a 2 5 8 space");
    pass(200, cx);
    assert_eq!(state(w, cx), (true, false, false, false), "in the note they're letters");
}

/// ⌃⌘R in the note, the video playing: the microphone doesn't hear it.
#[gpui::test]
fn a_recording_started_in_a_note_pauses_the_video(cx: &mut TestAppContext) {
    let _g = fresh("hush");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    assert!(PLAYING.get());
    crate::recording::tests::start(&ws, B, cx);
    pass(200, cx);
    assert!(!PLAYING.get());
    assert!(runs(&ws, cx), "and it goes on");
    // Played from the player's own button: the take is finished first.
    pass(500, cx);
    PLAYING.set(true);
    pass(200, cx);
    assert!(!runs(&ws, cx));
    assert!(state(w, cx).0);
}

/// Back 2, 5 and 8: presses add up, it plays from there even if it was
/// paused, and what records or sounds is ended first.
#[gpui::test]
fn back_a_little_from_any_state(cx: &mut TestAppContext) {
    let _g = fresh("back-keys");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    let near = |s: f32| assert!((AT.get() - s).abs() < 0.3, "{} isn't {s}", AT.get());
    cx.simulate_keystrokes("5");
    near(0.);
    pass(20_000, cx);
    cx.simulate_keystrokes("space");
    pass(100, cx);
    let at = AT.get();
    cx.simulate_keystrokes("2 5 8");
    near(at - 15.);
    pass(200, cx);
    assert_eq!(state(w, cx), (true, false, false, false), "it plays");
    // While it records: finished and kept.
    cx.simulate_keystrokes("r");
    pass(200, cx);
    assert!(state(w, cx).2);
    let at = AT.get();
    cx.simulate_keystrokes("2");
    pass(100, cx);
    near(at - 2. + 0.1);
    assert_eq!(state(w, cx), (true, false, false, false));
    assert_eq!(blocks(&ws, n, cx)[1].1, Some(true));
    // While the take plays.
    cx.simulate_keystrokes("l");
    pass(100, cx);
    assert!(state(w, cx).3);
    cx.simulate_keystrokes("8");
    pass(100, cx);
    assert_eq!((state(w, cx), sounding().len()), ((true, false, false, false), 0));
}

/// Every button whole, and none over another, at the smallest size and at
/// the first one.
#[gpui::test]
fn the_buttons_fit_at_every_width(cx: &mut TestAppContext) {
    let _g = fresh("fit");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    // With as many numbers as are ever shown at once.
    pass(3000, &mut vcx);
    vcx.simulate_keystrokes("space");
    for _ in 0..12 {
        vcx.simulate_keystrokes("r");
        pass(300, &mut vcx);
        vcx.simulate_keystrokes("r");
        pass(300, &mut vcx);
    }
    let (_, line, tries) = shown_tries(w, &mut vcx);
    assert_eq!((line, tries.len()), (Some(0), 12));
    for all in [None, line] {
    w.update(&mut vcx, |v, _, cx| { v.all = all; cx.notify() }).unwrap();
    for (width, height) in [super::LEAST, (super::VIDEO.0, super::VIDEO.1 + super::STRIP_H)] {
        let size = gpui::size(gpui::px(width), gpui::px(height));
        vcx.simulate_resize(size);
        vcx.run_until_parked();
        let all = ["video-play", "video-back-8", "video-back-5", "video-back-2", "video-again", "video-record", "video-take", "video-tries", "video-wave", "video-compare", "video-browser"]
            .map(|id| (id, vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"))));
        for (i, (id, b)) in all.iter().enumerate() {
            assert!(b.left() >= gpui::px(0.) && b.right() <= size.width && b.bottom() <= size.height, "{id} at {width}: {b:?}");
            for (other, o) in &all[i + 1..] {
                assert!(!b.intersects(o), "{id} and {other} at {width}");
            }
        }
        assert!(all[0].1.top() >= gpui::px(270.), "the video keeps its least height at {width}: {:?}", all[0].1);
    }
    }
}

/// Record Again in a note, then a video: only its own Stop puts the new
/// take in place of the earlier one.
#[gpui::test]
fn a_video_never_ends_record_again(cx: &mut TestAppContext) {
    let _g = fresh("retake");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    crate::recording::tests::start(&ws, B, cx);
    ws.update(cx, |ws, cx| ws.end_recording(cx));
    cx.run_until_parked();
    let earlier = blocks(&ws, n, cx);
    ws.update(cx, |ws, cx| ws.record_again(B, cx));
    assert!(runs(&ws, cx));
    let w = clicked(n, cx);
    assert!(runs(&ws, cx) && !PLAYING.get(), "it goes on, and doesn't hear the video");
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.simulate_keystrokes("space 5 8 a l");
    pass(200, &mut vcx);
    assert!(runs(&ws, &mut vcx) && !PLAYING.get());
    assert!(w.read_with(&vcx, |v, _| v.notice.is_some()).unwrap());
    vcx.simulate_keystrokes("r");
    pass(200, &mut vcx);
    assert!(!runs(&ws, &mut vcx), "Stop does");
    assert_eq!(blocks(&ws, n, &mut vcx), earlier);
}

/// A recording played in the note: the video doesn't sound with it.
#[gpui::test]
fn a_recording_played_in_the_note_pauses_the_video(cx: &mut TestAppContext) {
    let _g = fresh("note-plays");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    crate::recording::tests::start(&ws, B, cx);
    ws.update(cx, |ws, cx| ws.end_recording(cx));
    clicked(n, cx);
    assert!(PLAYING.get());
    ws.update(cx, |ws, cx| ws.audio_action(&crate::editor::render::AudioAction::Toggle(B), cx));
    pass(200, cx);
    assert_eq!((PLAYING.get(), sounding().len()), (false, 1));
}

/// Its first frame knows the note: it said "deleted" until the first look.
#[gpui::test]
fn it_names_the_note_from_the_first_frame(cx: &mut TestAppContext) {
    let _g = fresh("first-frame");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    cx.update(|_, cx| play(video("jNQXAC9IVRw"), Some(Place { note: n, link: Some(LINK) }), cx));
    cx.run_until_parked();
    let w = cx.update(|_, cx| find(cx)).unwrap();
    assert_eq!(w.read_with(cx, |v, _| v.shown.note.clone()).unwrap().as_deref(), Some("SYNC TEST video"));
}

/// Nothing goes back by itself: Play and Record go on from where it was
/// paused, and the line again from the line's own start.
#[gpui::test]
fn no_other_step_goes_back(cx: &mut TestAppContext) {
    let _g = fresh("no-back");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    AT.set(100.);
    pass(3000, cx);
    cx.simulate_keystrokes("space");
    pass(600, cx);
    let at = AT.get();
    for k in ["r", "r", "l", "l", "space"] {
        cx.simulate_keystrokes(k);
        assert_eq!(AT.get(), at, "{k}");
        pass(if k == "space" { 0 } else { 600 }, cx);
    }
    pass(3000, cx);
    cx.simulate_keystrokes("space");
    pass(600, cx);
    cx.simulate_keystrokes("a");
    assert_eq!(AT.get(), at, "the line's own start");
}

/// What the window has for its line: the note's names of the recordings
/// under the link, the line, and its tries' numbers.
fn shown_tries(w: WindowHandle<VideoWindow>, cx: &mut VisualTestContext) -> (Option<BlockId>, Option<u32>, Vec<u32>) {
    w.read_with(cx, |v, _| (v.shown.take, v.shown.line, v.shown.tries.iter().map(|t| t.1).collect())).unwrap()
}

fn names(ws: &Entity<Workspace>, n: DocId, cx: &mut VisualTestContext) -> Vec<String> {
    let audio = |b: &&Block| matches!(b.kind, BlockKind::Audio { .. });
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(n).unwrap().blocks.iter().filter(audio).map(|b| b.text.text.clone()).collect())
}

/// A line from `from` to `to` played and paused.
fn play_line(from: f32, to: f32, cx: &mut VisualTestContext) {
    AT.set(from);
    pass(100, cx);
    cx.simulate_keystrokes("space");
    pass(((to - from) * 1000.) as u64, cx);
    cx.simulate_keystrokes("space");
    pass(700, cx);
}

fn one_try(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("r");
    pass(300, cx);
    cx.simulate_keystrokes("r");
    pass(300, cx);
}

/// Each try is called after its line and goes after that line's others,
/// also when the line is played again from a little earlier, and when the
/// window is opened again.
#[gpui::test]
fn a_try_goes_with_its_own_line(cx: &mut TestAppContext) {
    let _g = fresh("tries");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    cx.simulate_keystrokes("space");
    pass(700, cx);
    play_line(42.3, 46.3, cx);
    one_try(cx);
    cx.simulate_keystrokes("a");
    pass(5000, cx);
    one_try(cx);
    play_line(75.4, 79., cx);
    one_try(cx);
    assert_eq!(names(&ws, n, cx), ["Line at 0:42, try 1", "Line at 0:42, try 2", "Line at 1:15, try 1"]);
    // Back to the first line, begun a little before.
    play_line(41.3, 46.1, cx);
    assert_eq!(shown_tries(w, cx).1, Some(42));
    one_try(cx);
    let all = ["Line at 0:42, try 1", "Line at 0:42, try 2", "Line at 0:42, try 3", "Line at 1:15, try 1"];
    assert_eq!(names(&ws, n, cx), all);
    // The next line, right after it, is its own.
    play_line(46.2, 50., cx);
    assert_eq!(shown_tries(w, cx).2, Vec::<u32>::new());
    // On another day.
    w.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.cx.run_until_parked();
    let (_, cx) = (0, &mut VisualTestContext::from_window(ws_window(&cx.cx), &cx.cx));
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    cx.simulate_keystrokes("space");
    pass(700, cx);
    play_line(75.1, 78., cx);
    assert_eq!((shown_tries(w, cx).1, shown_tries(w, cx).2), (Some(75), vec![1]));
    // One deleted: the numbers after it stay, and go on.
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.get_mut(n).unwrap().blocks.retain(|b| b.text.text != all[1])));
    play_line(42.3, 46.3, cx);
    assert_eq!(shown_tries(w, cx).2, [1, 3]);
    one_try(cx);
    assert_eq!(names(&ws, n, cx), [all[0], all[2], "Line at 0:42, try 4", all[3]]);
    let b = blocks(&ws, n, cx);
    assert!(b[0].0 == LINK && b[5].0 == B && b[1..5].iter().all(|b| b.1 == Some(true)), "{b:?}");
}

fn ws_window(cx: &TestAppContext) -> AnyWindowHandle {
    cx.windows().into_iter().find(|w| w.downcast::<Workspace>().is_some()).unwrap()
}

/// The new try is the chosen one; a number chooses another, and L plays
/// that.
#[gpui::test]
fn the_chosen_try_is_the_one_heard(cx: &mut TestAppContext) {
    let _g = fresh("chosen");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    pass(3000, cx);
    cx.simulate_keystrokes("space");
    pass(600, cx);
    let mut made = Vec::new();
    for _ in 0..3 {
        one_try(cx);
        made.push(shown_tries(w, cx).0.unwrap());
    }
    assert_eq!(shown_tries(w, cx).2, [1, 2, 3]);
    assert!(made[0] != made[1] && made[1] != made[2]);
    w.update(cx, |v, _, cx| v.hear_try(made[0], cx)).unwrap();
    pass(200, cx);
    assert_eq!((shown_tries(w, cx).0, sounding().len(), PLAYING.get()), (Some(made[0]), 1, false));
    cx.simulate_keystrokes("l");
    assert!(sounding().is_empty());
    let heard = crate::clip::tests::PLAYED.with_borrow(|p| p.len());
    cx.simulate_keystrokes("l");
    let files = crate::clip::tests::PLAYED.with_borrow(|p| p[heard - 1..].to_vec());
    assert!(files.len() == 2 && files[0] == files[1], "the same one goes on: {files:?}");
    one_try(cx);
    assert_eq!(shown_tries(w, cx).2, [1, 2, 3, 4]);
    assert_ne!(shown_tries(w, cx).0, Some(made[0]), "the new one");
}

/// C: the line to its end, then the try, never together; any other step
/// ends it.
#[gpui::test]
fn compare_plays_the_line_and_then_the_try(cx: &mut TestAppContext) {
    let _g = fresh("compare");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    let can = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| v.can_compare()).unwrap();
    pass(3000, cx);
    cx.simulate_keystrokes("space");
    pass(600, cx);
    assert!(!can(cx), "no try yet");
    cx.simulate_keystrokes("c");
    pass(200, cx);
    assert_eq!(state(w, cx), (false, false, false, false));
    one_try(cx);
    assert!(can(cx));
    cx.simulate_keystrokes("c");
    let mut heard = (false, false);
    for _ in 0..100 {
        pass(50, cx);
        assert!(!(PLAYING.get() && !sounding().is_empty()), "together");
        assert!(sounding().is_empty() || heard.0, "the line comes first");
        heard = (heard.0 || PLAYING.get(), heard.1 || !sounding().is_empty());
    }
    assert_eq!((heard, sounding().len()), ((true, true), 1));
    cx.simulate_keystrokes("l");
    for k in ["space", "a", "r", "5", "l"] {
        cx.simulate_keystrokes("c");
        pass(300, cx);
        assert!(w.read_with(cx, |v, _| v.compare.is_some()).unwrap());
        cx.simulate_keystrokes(k);
        assert!(w.read_with(cx, |v, _| v.compare.is_none()).unwrap(), "{k}");
        if k == "a" {
            pass(5000, cx);
            assert!(sounding().is_empty(), "only the line");
        }
        pass(200, cx);
        let s = state(w, cx);
        if s.2 { cx.simulate_keystrokes("r"); }
        if s.3 { cx.simulate_keystrokes("l"); }
        if s.0 { cx.simulate_keystrokes("space"); }
        pass(600, cx);
    }
}

/// Cut off by a crash, a try is still called one.
#[gpui::test]
fn a_crash_keeps_the_trys_name(cx: &mut TestAppContext) {
    let _g = fresh("try-crash");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    ws.update(cx, |ws, cx| ws.record_under(n, Some(LINK), Some(42), cx)).unwrap();
    crate::recording::tests::crash(ws, b"SYNC TEST", cx);
    let mut lib = crate::persistence::open_library().unwrap();
    crate::recording::recover(&mut lib);
    assert_eq!(lib.get(n).unwrap().blocks[1].clip_name(), Some("Line at 0:42, try 1"));
}

/// Words written between the link and its tries, or between those: the
/// numbers go on. Another video's tries aren't this one's.
#[gpui::test]
fn words_between_tries_dont_start_them_over(cx: &mut TestAppContext) {
    let _g = fresh("words-between");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let one = |cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| ws.record_under(n, Some(LINK), Some(42), cx)).unwrap();
        ws.update(cx, |ws, cx| ws.end_recording(cx));
        cx.run_until_parked();
    };
    let put = |at: usize, id: u64, words: &str, cx: &mut VisualTestContext| {
        let b = Block { text: learning_skills_core::RichText::plain(words), ..Block::new(BlockId(id), BlockKind::Text) };
        crate::recording::tests::edit(&ws, cx, |core| {
            core.doc.blocks.insert(at, b);
            core.touch();
        });
        crate::recording::tests::flush(&ws, cx);
    };
    one(cx);
    one(cx);
    put(1, 801, "a remark", cx);
    put(3, 802, "another", cx);
    one(cx);
    let names = |cx: &mut VisualTestContext| names(&ws, n, cx).iter().map(|n| n.chars().last().unwrap()).collect::<String>();
    assert_eq!(names(cx), "123");
    // The next video's link, right under this one.
    put(1, 803, "https://youtu.be/M7lc1UVf-VE", cx);
    one(cx);
    assert_eq!(names(cx), "1123");
}

/// Record Again in the note, into a take made here: closing the window
/// doesn't put it in place of the earlier one.
#[gpui::test]
fn closing_it_leaves_record_again(cx: &mut TestAppContext) {
    let _g = fresh("close-retake");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    record(w, cx);
    record(w, cx);
    let made = blocks(&ws, n, cx)[1].0;
    ws.update(cx, |ws, cx| ws.record_again(made, cx));
    assert!(runs(&ws, cx));
    close(w, cx);
    assert!(runs(&ws, cx), "it goes on, until its own Stop");
}

/// The player's own play button, a recording playing in the note: that
/// one is paused.
#[gpui::test]
fn the_players_button_quiets_the_note(cx: &mut TestAppContext) {
    let _g = fresh("own-button");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    crate::recording::tests::start(&ws, B, cx);
    ws.update(cx, |ws, cx| ws.end_recording(cx));
    let w = clicked(n, cx);
    w.update(cx, |v, _, cx| v.play_or_pause(cx)).unwrap();
    ws.update(cx, |ws, cx| ws.audio_action(&crate::editor::render::AudioAction::Toggle(B), cx));
    pass(700, cx);
    assert_eq!((PLAYING.get(), sounding().len()), (false, 1));
    PLAYING.set(true);
    pass(200, cx);
    assert_eq!((PLAYING.get(), sounding().len()), (true, 0));
}

/// Record and Stop take the same room, as do Play and Pause: the row
/// stands still, and what's filled is the one thing that sounds.
#[gpui::test]
fn the_row_stands_still(cx: &mut TestAppContext) {
    let _g = fresh("still-row");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    let row = |cx: &mut VisualTestContext| ["video-play", "video-back-8", "video-again", "video-record", "video-take"].map(|id| cx.debug_bounds(id).unwrap());
    let sounds = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| v.shown.sounds()).unwrap();
    pass(2000, cx);
    let was = row(cx);
    assert!(was[3].size.width >= gpui::px(106.));
    assert_eq!(sounds(cx), Sounds::Video);
    let mut seen = Vec::new();
    for key in ["r", "r", "l", "a", "c"] {
        cx.simulate_keystrokes(key);
        pass(300, cx);
        assert_eq!(row(cx), was, "{key}");
        seen.push(sounds(cx));
    }
    assert_eq!(seen, [Sounds::Nothing, Sounds::Nothing, Sounds::Take, Sounds::Line, Sounds::Compare]);
    pass(3000, cx);
    assert_eq!((sounds(cx), PLAYING.get(), sounding().len()), (Sounds::Compare, false, 1), "the try is part of it");
    cx.simulate_keystrokes("l");
    pass(100, cx);
    assert_eq!(sounds(cx), Sounds::Nothing);
    cx.simulate_keystrokes("l");
    pass(100, cx);
    assert_eq!(sounds(cx), Sounds::Take, "by itself now");
    // Under the mouse, and pressed: its box stays.
    let play = was[0].center();
    cx.simulate_mouse_move(play, None, gpui::Modifiers::default());
    pass(300, cx);
    cx.simulate_mouse_down(play, MouseButton::Left, gpui::Modifiers::default());
    pass(300, cx);
    assert_eq!(row(cx), was);
    cx.simulate_mouse_up(play, MouseButton::Left, gpui::Modifiers::default());
    pass(100, cx);
    assert_eq!(sounds(cx), Sounds::Video);
}

/// The live level, the coming number, and "Try 1 saved", for a moment.
#[gpui::test]
fn recording_is_seen_and_then_said(cx: &mut TestAppContext) {
    use crate::recording::tests::LEVEL;
    let _g = fresh("live-level");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    pass(2000, cx);
    for level in [Some(-20.), None] {
        LEVEL.set(level);
        cx.simulate_keystrokes("r");
        pass(1000, cx);
        let (bars, now) = w.read_with(cx, |v, _| v.heard.as_ref().map(|h| (h.bars.clone(), h.now)).unwrap()).unwrap();
        assert_eq!((bars.is_empty(), now.is_some()), (level.is_none(), level.is_some()));
        assert!(bars.iter().all(|b| (*b - 0.75).abs() < 0.001) && bars.len() <= 12, "{bars:?}");
        assert!(cx.debug_bounds("video-coming").is_some());
        cx.simulate_keystrokes("r");
        pass(100, cx);
        assert!(cx.debug_bounds("video-coming").is_none());
        let saved = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| (v.heard.is_none(), v.shown.saved)).unwrap();
        assert_eq!(saved(cx), (true, Some(if level.is_some() { 1 } else { 2 })));
        pass(1000, cx);
        assert!(saved(cx).1.is_some());
        pass(600, cx);
        assert_eq!(saved(cx).1, None);
    }
    LEVEL.set(None);
    // Another note's link: its recording didn't go there.
    record(w, cx);
    record(w, cx);
    let of = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| v.shown.saved).unwrap();
    assert_eq!(of(cx), Some(3));
    w.update(cx, |v, window, cx| v.show(video("M7lc1UVf-VE"), None, window, cx)).unwrap();
    assert_eq!(of(cx), None);
}

/// Compared, and then played in the note: that's not Compare.
#[gpui::test]
fn played_in_the_note_it_isnt_compared(cx: &mut TestAppContext) {
    let _g = fresh("not-compared");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    pass(2000, cx);
    record(w, cx);
    record(w, cx);
    let made = blocks(&ws, n, cx)[1].0;
    w.update(cx, |v, _, cx| v.compare_with_line(cx)).unwrap();
    pass(300, cx);
    let sounds = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| v.shown.sounds()).unwrap();
    assert_eq!(sounds(cx), Sounds::Compare);
    ws.update(cx, |ws, cx| ws.audio_action(&crate::editor::render::AudioAction::Toggle(made), cx));
    pass(300, cx);
    assert_ne!(sounds(cx), Sounds::Compare);
}

/// With nothing going on, nothing is drawn again; nor are the notes while
/// it moves.
#[gpui::test]
fn it_rests(cx: &mut TestAppContext) {
    let _g = fresh("rests");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    pass(1000, cx);
    w.update(cx, |v, _, cx| v.play_or_pause(cx)).unwrap();
    record(w, cx);
    let drawn = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
    let view = w.root(cx).unwrap();
    let (a, b) = (drawn.clone(), drawn.clone());
    let _subs = cx.update(|_, cx| [
        cx.observe(&view, move |_, _| a.set((a.get().0 + 1, a.get().1))),
        cx.observe(&ws, move |_, _| b.set((b.get().0, b.get().1 + 1))),
    ]);
    pass(500, cx);
    assert!(drawn.get().0 >= 9, "the level");
    assert_eq!(drawn.get().1, 0, "the notes stay as they are");
    record(w, cx);
    pass(4000, cx);
    drawn.set((0, 0));
    pass(2000, cx);
    assert_eq!(drawn.get(), (0, 0));
    w.update(cx, |v, _, _| assert!(!v.moves.going)).unwrap();
}

/// No text comes up over its buttons; they look different, that's all.
#[gpui::test]
fn no_button_shows_a_tooltip(cx: &mut TestAppContext) {
    use crate::design::tooltip::{DELAY, forget_shown, last_shown};
    let _g = fresh("no-tips");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let w = clicked(n, cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    let cx = &mut vcx;
    pass(2000, cx);
    cx.simulate_keystrokes("r");
    pass(300, cx);
    cx.simulate_keystrokes("r");
    pass(300, cx);
    let made = blocks(&ws, n, cx)[1].0;
    let number: &'static str = Box::leak(format!("try-{}", made.0).into_boxed_str());
    for id in ["video-play", "video-back-8", "video-back-5", "video-back-2", "video-again", "video-record", "video-take", number, "video-compare", "video-browser"] {
        forget_shown();
        let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id}")).center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
        pass(DELAY.as_millis() as u64 * 3, cx);
        assert_eq!(last_shown(), None, "{id}");
    }
}

/// Beside a saved page (`page_window`): each window's keys and its closing
/// are its own, and neither outlives the last note window, so the app quits.
#[gpui::test]
fn a_saved_page_beside_it_is_left_alone(cx: &mut TestAppContext) {
    const PAGE: &str = "https://claude.ai/artifact/madeUpPage1";
    let _g = fresh("page");
    let dir = crate::persistence::app_dir().join("pages/madeUpPage1");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("page.html"), "<title>Made up</title>").unwrap();
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST video", cx);
    let made = blocks(&ws, n, cx);
    let page = |cx: &mut VisualTestContext| {
        let before = cx.update(|_, cx| cx.windows());
        assert!(cx.update(|_, cx| crate::page_window::open_saved(PAGE, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| cx.windows()).into_iter().find(|w| !before.contains(w)).expect("the page's window")
    };
    let there = |w: AnyWindowHandle, cx: &mut VisualTestContext| cx.update(|_, cx| cx.windows().contains(&w));
    // The page's keys leave the video as it is.
    let w = clicked(n, cx);
    let p = page(cx);
    let at = AT.get();
    let mut pcx = VisualTestContext::from_window(p, cx);
    pcx.simulate_keystrokes("space 8 5 2 a r l c cmd-shift-r");
    pcx.run_until_parked();
    assert!(PLAYING.get() && AT.get() >= at, "it plays on");
    assert!(!runs(&ws, cx), "nothing records");
    assert_eq!(blocks(&ws, n, cx), made);
    // Closing the page leaves the video, and the other way round.
    pcx.simulate_keystrokes("cmd-w");
    pcx.run_until_parked();
    assert!(!there(p, cx) && there(w.into(), cx) && PLAYING.get());
    let p = page(cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.simulate_keystrokes("space");
    vcx.run_until_parked();
    assert!(!PLAYING.get(), "its own key");
    vcx.simulate_keystrokes("cmd-w");
    vcx.run_until_parked();
    assert!(there(p, cx) && !there(w.into(), cx));
    // Both open, and the last note window closed.
    clicked(n, cx);
    assert_eq!(windows(cx), 3);
    let app = cx.cx.clone();
    // Nothing else holds the notes' view.
    drop(ws);
    cx.update(|window, _| window.remove_window());
    app.run_until_parked();
    assert_eq!(app.windows().len(), 0, "none left: the app quits");
}
