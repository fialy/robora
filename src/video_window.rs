//! The video window: a YouTube link clicked in a note, played by YouTube's
//! own player (`learning_skills_video`) with a strip of the app's buttons
//! under it, one for each step of shadowing, each with a key: play and
//! pause (Space), back a little (8, 5, 2), hear the line again (A, `video_line`), record yourself
//! (R), hear that (L), the line and then that (C). Under them the tries at
//! the line it's at (`tries`): their numbers, and the chosen one's
//! waveform. One thing sounds or records at a time: a step ends
//! the one before it. A recording goes into the note the link was clicked
//! in, under the link (`record_under`).
//! Nothing is ever drawn over the player (YouTube's rule).
//!
//! A window of the app's, but none of the note windows (`Workspace`): it
//! isn't kept for the next launch, and it goes when the last of them does,
//! so the app still quits then. There is one; another link plays in it.

use crate::app::{CloseTab, CloseWindow, Workspace};
use crate::design::{color, shape};
use crate::editor::render::AudioAction;
use crate::editor::tries_block::{WAVE_H, dots};
use crate::recording::ToggleRecording;
use crate::tries::{self, Lines};
use crate::video_line::{Do, Line};
use crate::video_look::{self, Mark, Moves, Tone, Words};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use learning_skills_core::{BlockId, BlockKind, DocId};
use learning_skills_video::Video;
use std::time::{Duration, Instant};

/// 16:9 at first, as YouTube recommends, and never below the 480 × 270 it
/// recommends (wider, for the strip's buttons), nor with the strip at its
/// tallest.
const VIDEO: (f32, f32) = (1024., 576.);
const VIDEO_LEAST: (f32, f32) = (608., 342.);
/// The strip under it, with its buttons in one row; in a narrow window
/// they take two, and the tries too.
const STRIP_H: f32 = 128.;
const STRIP_MOST: f32 = 228.;
/// Two rows of numbers; more scroll.
const NUMBERS_H: f32 = 52.;
const LEAST: (f32, f32) = (VIDEO_LEAST.0, 270. + STRIP_MOST);
/// How often what plays is looked at (a line stops at its end this
/// closely); it draws only when what's shown changed.
const LOOK: Duration = Duration::from_millis(50);
/// How long "Try 6 saved" stays.
const SAVED: Duration = Duration::from_millis(1400);
/// The looks each bar of the live level stands for.
const PER_BAR: u32 = 2;
/// As many of those as the widest window shows, and more.
const BARS: usize = 1200;
/// The longest a recording waits for the video to have paused.
const PAUSED_BY: Duration = Duration::from_secs(1);

actions!(
    video,
    [
        /// Space: the video plays, or pauses.
        PlayOrPause,
        /// 8: eight seconds back, and it plays.
        Back8,
        /// 5: five seconds back.
        Back5,
        /// 2: two seconds back.
        Back2,
        /// A: the line again.
        HearLine,
        /// R: record, or stop.
        RecordTake,
        /// L: the chosen try, or the last recording, plays, or pauses.
        HearTake,
        /// C: the line, then the chosen try.
        Compare
    ]
);

/// Around the window's keys while nothing is typed in the page: only this
/// window has it, so notes never see them.
const KEYS: &str = "VideoKeys";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("space", PlayOrPause, Some(KEYS)),
        KeyBinding::new("8", Back8, Some(KEYS)),
        KeyBinding::new("5", Back5, Some(KEYS)),
        KeyBinding::new("2", Back2, Some(KEYS)),
        KeyBinding::new("a", HearLine, Some(KEYS)),
        KeyBinding::new("r", RecordTake, Some(KEYS)),
        KeyBinding::new("l", HearTake, Some(KEYS)),
        KeyBinding::new("c", Compare, Some(KEYS)),
    ]);
}

/// Where the link was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub note: DocId,
    /// The block it's in, if known.
    pub link: Option<BlockId>,
}

/// What shows the video. (Tests: a fake, never the web.)
pub(crate) trait Screen {
    fn load(&self, v: &Video);
    fn play(&self);
    fn pause(&self);
    fn seek(&self, s: f32);
    /// Whether it plays, and the seconds it's in.
    fn now(&self) -> (bool, f32);
    /// Whether keys go into a text field in its page.
    fn typing(&self) -> bool;
    /// Only `load` brings it back.
    fn died(&self) -> bool;
}

#[cfg(target_os = "macos")]
impl Screen for learning_skills_video::Player {
    fn load(&self, v: &Video) {
        learning_skills_video::Player::load(self, v)
    }
    fn play(&self) {
        learning_skills_video::Player::play(self)
    }
    fn pause(&self) {
        learning_skills_video::Player::pause(self)
    }
    fn seek(&self, s: f32) {
        learning_skills_video::Player::seek(self, s)
    }
    fn now(&self) -> (bool, f32) {
        learning_skills_video::Player::now(self)
    }
    fn typing(&self) -> bool {
        learning_skills_video::Player::typing(self)
    }
    fn died(&self) -> bool {
        learning_skills_video::Player::died(self)
    }
}

/// The player, and its place in the window.
#[cfg(all(target_os = "macos", not(test)))]
fn screen(window: &mut Window, cx: &mut App) -> Option<(Box<dyn Screen>, Option<NativeView>)> {
    let player = learning_skills_video::Player::new(objc2::MainThreadMarker::new()?);
    // SAFETY: a live NSView, in no other view; from here on only GPUI
    // places it.
    let view = unsafe { NativeView::new(player.view(), window, cx) }.ok()?;
    Some((Box::new(player), Some(view)))
}

#[cfg(all(not(target_os = "macos"), not(test)))]
fn screen(_: &mut Window, _: &mut App) -> Option<(Box<dyn Screen>, Option<NativeView>)> {
    None
}

/// Whether the key being handled is held down: it does nothing more.
#[cfg(all(target_os = "macos", not(test)))]
fn held() -> bool {
    objc2::MainThreadMarker::new().is_some_and(learning_skills_video::key_is_held)
}

#[cfg(all(not(target_os = "macos"), not(test)))]
fn held() -> bool {
    false
}

#[cfg(test)]
use tests::{held, screen};

pub struct VideoWindow {
    video: Video,
    from: Option<Place>,
    /// Before `view`: silent first, then out of the window.
    screen: Option<Box<dyn Screen>>,
    view: Option<NativeView>,
    focus: FocusHandle,
    line: Line,
    /// The lines met since this link was clicked.
    lines: Lines,
    /// The try chosen last: shown and played while it's one of its line's.
    chosen: Option<BlockId>,
    /// The line plays, and then this try.
    compare: Option<Then>,
    /// The try the line was last compared with: it's part of that still.
    compared: Option<BlockId>,
    /// What moves in the strip.
    moves: Moves,
    /// A recording runs: since when, its loudness so far, and now.
    heard: Option<Heard>,
    /// The try saved last, and when.
    saved: Option<(u32, Instant)>,
    /// A new try's waveform grows, once it's read.
    grows: Option<(BlockId, Option<Instant>)>,
    /// Where the waveform is drawn.
    wave_at: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// The waveform is held: the try, where it's drawn, its length.
    scrub: Option<(BlockId, Bounds<Pixels>, f32)>,
    /// Every number is shown for this line.
    all: Option<u32>,
    shown: Shown,
    /// The recording started here that runs, or was the last to.
    made: Option<BlockId>,
    /// Record was pressed: the video is being paused first.
    starting: Option<Task<()>>,
    /// Why something didn't work, until the next press.
    notice: Option<String>,
    _look: Task<()>,
}

/// Compare with Line: the try to play after the line.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Then {
    take: BlockId,
    /// The line has ended: the looks the video may take to pause.
    ended: Option<u32>,
}

/// How loud a recording is, as it runs (0 to 1).
struct Heard {
    since: Instant,
    bars: Vec<f32>,
    looks: u32,
    /// Smoothed, for the ring; `None`: it can't be told.
    now: Option<f32>,
}

/// The one thing that sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sounds {
    Nothing,
    Video,
    Line,
    Take,
    Compare,
}

/// What the strip shows, as last looked at.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    playing: bool,
    /// There's a line to hear again, and whether it plays now.
    can_again: bool,
    again: bool,
    /// Keys go into the page.
    typing: bool,
    /// A recording runs, here or in a note: its seconds.
    recording: Option<u32>,
    /// The try that is, if it's one.
    recorded: Option<u32>,
    /// The take Play Recording plays, and whether it sounds.
    take: Option<BlockId>,
    take_plays: bool,
    /// The line and then the try: either sounds.
    compares: bool,
    /// The try that was just saved, while it's said.
    saved: Option<u32>,
    /// The line the video is at, its tries, and the one chosen (`take`,
    /// by its place): where it is, how long, and its file.
    line: Option<u32>,
    tries: Vec<(BlockId, u32)>,
    at: usize,
    pos: f32,
    len: f32,
    file: Option<std::path::PathBuf>,
    /// The note recordings go into, while it's there.
    note: Option<String>,
}

/// Play `video` in the video window, opened if it isn't. `from`: the note
/// its link is in, if it was in one.
pub fn play(video: Video, from: Option<Place>, cx: &mut App) {
    // After this update: a window can't open, or be reached, from within
    // another's.
    cx.defer(move |cx| {
        if let Some(open) = find(cx) {
            let _ = open.update(cx, |v, window, cx| {
                v.show(video, from, window, cx);
                window.activate_window();
            });
            return;
        }
        let bounds = Bounds::centered(None, size(px(VIDEO.0), px(VIDEO.1 + STRIP_H)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(LEAST.0), px(LEAST.1))),
            titlebar: Some(TitlebarOptions { title: Some(crate::sandbox::title("YouTube").into()), ..Default::default() }),
            app_id: Some(crate::APP_ID.into()),
            ..Default::default()
        };
        cx.open_window(opts, move |window, cx| cx.new(|cx| VideoWindow::new(video, from, window, cx))).detach_and_log_err(cx);
    });
}

fn find(cx: &App) -> Option<WindowHandle<VideoWindow>> {
    cx.windows().into_iter().find_map(|w| w.downcast::<VideoWindow>())
}

/// The microphone is about to be used from a note window: the video is
/// paused. (Never from the video window itself, which is being updated.)
pub(crate) fn hush(cx: &mut App) {
    if let Some(open) = find(cx) {
        let _ = open.update(cx, |v, _, _| {
            v.pause_video();
            v.compared = None;
        });
    }
}

/// A note window closed: with none left the video window goes too, and the
/// app with it (`main::quit_mode`).
pub(crate) fn close_without_a_note_window(cx: &mut App) {
    cx.defer(|cx| {
        if cx.windows().into_iter().any(|w| w.downcast::<Workspace>().is_some()) {
            return;
        }
        if let Some(open) = find(cx) {
            let _ = open.update(cx, |_, window, _| window.remove_window());
        }
    });
}

impl VideoWindow {
    fn new(video: Video, from: Option<Place>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (screen, view) = screen(window, cx).unzip();
        let view = view.flatten();
        if let Some(view) = &view {
            view.set_background(black(), cx);
            // Before the page sees them: it can keep any key.
            view.reserve_action::<CloseTab>();
            view.reserve_action::<CloseWindow>();
            view.reserve_action::<ToggleRecording>();
            // Only the app hears these: the player has a Space and
            // numbers of its own.
            view.reserve_action::<Back8>();
            view.reserve_action::<Back5>();
            view.reserve_action::<Back2>();
            view.reserve_action::<PlayOrPause>();
            view.reserve_action::<HearLine>();
            view.reserve_action::<RecordTake>();
            view.reserve_action::<HearTake>();
            view.reserve_action::<Compare>();
        }
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if this.update(cx, |v, cx| v.look(cx)).is_err() {
                    return;
                }
            }
        });
        let mut v = Self { video: video.clone(), from, screen, view, focus: cx.focus_handle(), line: Line::default(), lines: Lines::default(), chosen: None, compare: None, compared: None, moves: Moves::default(), heard: None, saved: None, grows: None, wave_at: Default::default(), scrub: None, all: None, shown: Shown::default(), made: None, starting: None, notice: None, _look: look };
        v.show(video, from, window, cx);
        // Closed while it records: the take is finished and kept. What
        // plays here stops.
        let me = cx.entity_id();
        cx.on_release(move |v, cx| {
            v.finish_own(cx);
            if let Some(shared) = crate::shared::get(cx) {
                crate::clip::drop_clips_of(&shared, me, None, cx);
            }
        })
        .detach();
        v
    }

    fn show(&mut self, video: Video, from: Option<Place>, window: &mut Window, cx: &mut Context<Self>) {
        // Before the next video sounds: the microphone would hear it.
        self.finish_own(cx);
        (self.starting, self.saved, self.compared) = (None, None, None);
        if self.from != from {
            (self.made, self.chosen) = (None, None);
        }
        if self.from != from || self.video.id() != video.id() {
            self.lines = Lines::default();
        }
        if let Some(s) = &self.screen {
            s.load(&video);
        }
        (self.video, self.from, self.notice, self.line) = (video, from, None, Line::default());
        self.quiet_take(cx);
        // The player has the keys: space, the arrows.
        let keys = self.view.as_ref().map_or_else(|| self.focus.clone(), |v| v.focus_handle(cx));
        window.focus(&keys, cx);
        // Right from its first frame: a covered window isn't drawn again.
        self.look(cx);
        cx.notify();
    }

    /// The recording started here, if it still runs, ends and is kept.
    fn finish_own(&self, cx: &mut App) {
        // Not Record Again into it, from its note: only Stop ends that.
        let runs = crate::shared::get(cx).and_then(|sh| sh.read(cx).recording.as_ref().filter(|r| !r.is_retake()).map(|r| r.block()));
        if runs.is_some() && runs == self.made {
            stop_recording(cx);
        }
    }

    /// Whether a recording runs, here or in a note.
    fn records(cx: &App) -> bool {
        crate::shared::get(cx).is_some_and(|sh| sh.read(cx).recording.is_some())
    }

    /// The take that plays here stops; it starts over the next time.
    fn quiet_take(&self, cx: &mut Context<Self>) {
        if let Some(shared) = crate::shared::get(cx) {
            crate::clip::drop_clips_of(&shared, cx.entity_id(), None, cx);
        }
    }

    /// A note's Record Again runs: only its own Stop may end it, as it
    /// takes the earlier take's place. Says so.
    fn waits_for_retake(&mut self, cx: &mut Context<Self>) -> bool {
        let waits = crate::shared::get(cx).is_some_and(|sh| sh.read(cx).recording.as_ref().is_some_and(|r| r.is_retake()));
        if waits {
            self.notice = Some("You\u{2019}re recording again in a note. Stop that recording first.".into());
            cx.notify();
        }
        waits
    }

    /// Before the video sounds: what records is finished and kept, and
    /// nothing else sounds.
    fn make_way(&mut self, cx: &mut Context<Self>) {
        (self.compare, self.compared) = (None, None);
        (self.notice, self.starting) = (None, None);
        if Self::records(cx) {
            stop_recording(cx);
        }
        self.quiet_take(cx);
        in_a_note_window(cx, |ws, cx| ws.pause_clips(cx));
        cx.notify();
    }

    fn pause_video(&mut self) {
        self.compare = None;
        self.line.stop_again();
        if let Some(s) = &self.screen {
            s.pause();
        }
    }

    /// Follows the player, and draws again when what's shown has changed.
    fn look(&mut self, cx: &mut Context<Self>) {
        let (playing, at) = self.screen.as_ref().map_or((false, 0.), |s| s.now());
        let (started, what) = self.line.saw(playing, at);
        let busy = || crate::shared::get(cx).is_some_and(|sh| sh.read(cx).recording.is_some() || crate::clip::any_sounds(sh.read(cx)));
        if started && busy() {
            // By the player's own button.
            if self.waits_for_retake(cx) { self.pause_video() } else { self.make_way(cx) }
        }
        self.tell(what);
        self.follow_compare(playing, what, cx);
        let mut now = Shown {
            playing: playing || self.line.is_going(),
            can_again: self.line.can_again(),
            again: self.line.is_again(),
            typing: self.screen.as_ref().is_some_and(|s| s.typing()),
            ..Default::default()
        };
        if let Some(shared) = crate::shared::get(cx) {
            let sh = shared.read(cx);
            now.recording = sh.recording.as_ref().map(|r| r.time().max(0.) as u32);
            now.recorded = sh.recording.as_ref().and_then(|r| r.at_line());
            if let Some(from) = self.from
                && let Some(d) = sh.library.get(from.note)
            {
                now.note = Some(learning_skills_core::links::shown_title(&d.title.text));
                let tries = crate::recording::tries_under(&d.blocks, from.link);
                if let Some(line) = self.line.here() {
                    let name = self.lines.name(line, &tries.lines());
                    (now.line, now.tries) = (Some(name), tries.at(name));
                    // Met as it is once it has ended.
                    if !playing && !now.tries.is_empty() {
                        self.lines.learn(name, line);
                    }
                }
                let chosen = now.tries.iter().position(|(id, _)| Some(*id) == self.chosen);
                now.at = chosen.unwrap_or(now.tries.len().saturating_sub(1));
                now.take = now.tries.get(now.at).map(|(id, _)| *id).or_else(|| crate::recording::last_take(&d.blocks, from.link, self.made));
                if let Some(b) = d.blocks.iter().find(|b| Some(b.id) == now.take)
                    && let BlockKind::Audio { src, duration_s } = &b.kind
                {
                    (now.len, now.file) = (*duration_s, crate::recording::clip_file(src));
                    let view = crate::clip::view(sh, from.note, b.id);
                    (now.take_plays, now.pos) = (view.moving, view.at);
                }
            }
            // A take that's gone from the note doesn't play on.
            crate::clip::drop_clips_of(&shared, cx.entity_id(), now.take, cx);
        }
        now.compares = self.compare.is_some() || (now.take_plays && now.take == self.compared);
        self.follow_recording(&now, cx);
        let time = cx.background_executor().now();
        self.saved = self.saved.filter(|(_, at)| time.saturating_duration_since(*at) < SAVED);
        now.saved = self.saved.map(|(n, _)| n);
        if now != self.shown {
            self.shown = now;
            cx.notify();
        }
    }

    /// How loud what records is; and once a try is saved, its number and
    /// its waveform come in.
    fn follow_recording(&mut self, now: &Shown, cx: &mut Context<Self>) {
        let time = cx.background_executor().now();
        if now.recording.is_some() {
            self.saved = None;
            let level = crate::shared::get(cx).and_then(|sh| sh.read(cx).recording.as_ref()?.level()).map(video_look::loudness);
            let h = self.heard.get_or_insert_with(|| Heard { since: time, bars: Vec::new(), looks: 0, now: None });
            h.now = level.map(|l| l.max(h.now.unwrap_or(0.) * 0.8));
            if let Some(l) = level {
                if h.looks.is_multiple_of(PER_BAR) {
                    if h.bars.len() == BARS {
                        h.bars.remove(0);
                    }
                    h.bars.push(l);
                } else if let Some(b) = h.bars.last_mut() {
                    *b = b.max(l);
                }
            }
            h.looks += 1;
            cx.notify();
            return;
        }
        self.heard = None;
        if let Some(n) = self.shown.recorded
            && let Some((id, _)) = now.tries.iter().find(|(id, m)| *m == n && Some(*id) == self.made)
        {
            self.saved = Some((n, time));
            self.grows = Some((*id, None));
            self.moves.land(id.0, time);
        }
    }

    fn tell(&self, what: Option<Do>) {
        let Some(s) = &self.screen else { return };
        match what {
            Some(Do::PlayFrom(at)) => {
                s.seek(at);
                s.play();
            }
            Some(Do::PauseAt(at)) => {
                s.pause();
                s.seek(at);
            }
            None => {}
        }
    }

    fn play_or_pause(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.screen else { return };
        if s.now().0 || self.line.is_going() {
            self.notice = None;
            self.pause_video();
        } else if !self.waits_for_retake(cx) {
            self.make_way(cx);
            self.line.play();
            let Some(s) = &self.screen else { return };
            if s.died() { s.load(&self.video) } else { s.play() }
        }
        self.look(cx);
        cx.notify();
    }

    fn back(&mut self, by: f32, cx: &mut Context<Self>) {
        if self.screen.as_ref().is_none_or(|s| s.died()) || self.waits_for_retake(cx) {
            return;
        }
        self.make_way(cx);
        let what = self.line.back(by);
        self.tell(Some(what));
        self.look(cx);
    }

    fn hear_line(&mut self, cx: &mut Context<Self>) {
        if !self.line.can_again() || self.waits_for_retake(cx) {
            return;
        }
        self.make_way(cx);
        let what = self.line.again();
        self.tell(what);
        self.look(cx);
    }

    /// Record, or stop the recording that runs (there is only ever one).
    /// The video is paused first, so the microphone doesn't hear it.
    fn record_or_stop(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
        if Self::records(cx) {
            stop_recording(cx);
            return self.look(cx);
        }
        let Some(from) = self.from.filter(|_| self.starting.is_none()) else { return };
        // The line as it is now: it may move while this waits.
        let line = self.line.here();
        self.pause_video();
        self.quiet_take(cx);
        self.starting = Some(cx.spawn(async move |this, cx| {
            let step = Duration::from_millis(50);
            let mut waited = Duration::ZERO;
            while waited < PAUSED_BY && this.read_with(cx, |v, _| v.screen.as_ref().is_some_and(|s| s.now().0)).unwrap_or(false) {
                cx.background_executor().timer(step).await;
                waited += step;
            }
            let _ = this.update(cx, |v, cx| {
                v.starting = None;
                // The pause is seen before the recording is: it's no start.
                v.look(cx);
                let name = line.map(|l| (l, v.lines.name(l, &v.tries_there(cx))));
                match in_a_note_window(cx, |ws, cx| ws.record_under(from.note, from.link, name.map(|(_, n)| n), cx)) {
                    Some(Ok(block)) => {
                        (v.made, v.chosen) = (Some(block), Some(block));
                        if let Some((line, name)) = name {
                            v.lines.learn(name, line);
                        }
                    }
                    Some(Err(why)) => v.notice = Some(why),
                    None => {}
                }
                v.look(cx);
                cx.notify();
            });
        }));
    }

    /// The lines with tries under the link.
    fn tries_there(&self, cx: &App) -> Vec<u32> {
        let doc = self.from.and_then(|f| Some((f, crate::shared::get(cx)?)));
        doc.and_then(|(f, sh)| Some(crate::recording::tries_under(&sh.read(cx).library.get(f.note)?.blocks, f.link).lines())).unwrap_or_default()
    }

    /// The chosen try, or the last take, plays, or pauses. One that's
    /// being recorded is finished, and plays.
    fn hear_take(&mut self, cx: &mut Context<Self>) {
        if self.ready_to_hear(cx)
            && let Some(take) = self.shown.take
        {
            self.play_take(take, AudioAction::Toggle(take), cx);
        }
    }

    /// A number was pressed: that try is chosen, and plays from its start.
    fn hear_try(&mut self, take: BlockId, cx: &mut Context<Self>) {
        if self.ready_to_hear(cx) {
            self.chosen = Some(take);
            self.look(cx);
            self.play_take(take, AudioAction::Play(take), cx);
        }
    }

    /// Before a take sounds: what records is finished. Whether it may.
    fn ready_to_hear(&mut self, cx: &mut Context<Self>) -> bool {
        if self.waits_for_retake(cx) {
            return false;
        }
        (self.notice, self.starting, self.compared) = (None, None, None);
        cx.notify();
        if Self::records(cx) {
            stop_recording(cx);
            self.look(cx);
        }
        true
    }

    /// `action` on `take`, the video paused.
    fn play_take(&mut self, take: BlockId, action: AudioAction, cx: &mut Context<Self>) {
        let Some(from) = self.from else { return };
        self.pause_video();
        let me = cx.entity_id();
        if let Some(Err(why)) = in_a_note_window(cx, |ws, cx| ws.take_action(me, from.note, take, action, cx)) {
            self.notice = Some(why);
        }
        self.look(cx);
    }

    /// Whether there's a line and a try at it, to hear one after the other.
    fn can_compare(&self) -> bool {
        self.shown.can_again && !self.shown.tries.is_empty() && self.shown.file.is_some()
    }

    /// The line again, up to its end, and then the chosen try.
    fn compare_with_line(&mut self, cx: &mut Context<Self>) {
        // One that's being recorded is finished, and is the one.
        if Self::records(cx) && !self.ready_to_hear(cx) {
            return;
        }
        if !self.can_compare() || self.waits_for_retake(cx) {
            return;
        }
        let Some(take) = self.shown.take else { return };
        self.hear_line(cx);
        if self.line.is_again() {
            (self.compare, self.compared) = (Some(Then { take, ended: None }), Some(take));
            self.shown.compares = true;
        }
        cx.notify();
    }

    /// The line has ended and the video is silent: the try plays. If the
    /// line didn't get to its end, it doesn't.
    fn follow_compare(&mut self, playing: bool, what: Option<Do>, cx: &mut Context<Self>) {
        let Some(then) = self.compare else { return };
        let now = match then.ended {
            None if matches!(what, Some(Do::PauseAt(_))) => Some(Then { ended: Some(20), ..then }),
            None => self.line.is_again().then_some(then),
            Some(0) => None,
            Some(n) if playing => Some(Then { ended: Some(n - 1), ..then }),
            Some(_) => None,
        };
        if now != self.compare {
            self.compare = now;
            cx.notify();
        }
        // It never sounds with the video: one that doesn't pause is left.
        if then.ended.is_some() && now.is_none() && !playing {
            self.play_take(then.take, AudioAction::Play(then.take), cx);
        }
    }

    /// The held waveform, at `x`; `done`: let go there.
    fn scrub_to(&mut self, x: Pixels, done: bool, cx: &mut Context<Self>) {
        let (Some((take, bar, len)), Some(from)) = (self.scrub, self.from) else { return };
        if done {
            self.scrub = None;
        }
        let to = (x - bar.left()) / bar.size.width.max(px(1.)) * len;
        let me = cx.entity_id();
        in_a_note_window(cx, |ws, cx| ws.take_action(me, from.note, take, AudioAction::Seek { block: take, to, done }, cx));
        self.look(cx);
        cx.notify();
    }

    /// A step's button. Its box never moves, only what's drawn in it.
    fn step(&mut self, id: &'static str, w: Words, tone: Tone, can: bool, run: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>) -> Stateful<Div> {
        let look = self.moves.button(id, tone, can, cx.background_executor().now());
        let ring = (tone == Tone::Red).then(|| video_look::ring(self.heard.as_ref().and_then(|h| h.now)));
        let press = |on: bool| move |v: &mut Self, cx: &mut Context<Self>| { v.moves.press(id, on); cx.notify(); };
        let (down, up, out) = (press(true), press(false), press(false));
        video_look::button(id, w, look, ring, can)
            .on_hover(cx.listener(move |v, on: &bool, _, cx| {
                v.moves.hover(id, *on);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| down(v, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(move |v, _, _, cx| up(v, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |v, _, _, cx| out(v, cx)))
            .when(can, |b| b.on_click(cx.listener(move |v, _, _, cx| run(v, cx))))
    }

    /// The tries at the line, the chosen one's waveform, and Compare. While
    /// one is recorded: its number, and how loud it is.
    fn tries_row(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Shown { line, tries, at, take, pos, len, file, recording, recorded, .. } = self.shown.clone();
        let time = cx.background_executor().now();
        let muted = |s: String| div().flex_none().text_color(color::muted_foreground()).child(s);
        let every = self.all.is_some() && self.all == line;
        let mut numbers: Vec<AnyElement> = Vec::new();
        for k in tries::shortened(tries.len(), at, every) {
            let Some(k) = k else {
                numbers.push(
                    dots(tries[0].0)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.all = line;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                continue;
            };
            let (id, n) = tries[k];
            // Only the one being recorded is filled meanwhile.
            let chosen = k == at && recording.is_none();
            let (below, solid) = self.moves.landing(id.0, time);
            numbers.push(
                video_look::numeral(n, chosen.then(|| (color::primary(), color::primary_foreground())))
                    .id(("try", id.0 as usize))
                    .debug_selector(move || format!("try-{}", id.0))
                    .aria_label(format!("Try {n}"))
                    .top(px(below))
                    .opacity(solid)
                    .cursor_pointer()
                    .when(!chosen, |d| d.hover(|s| s.bg(video_look::wash()).text_color(color::foreground())))
                    .on_click(cx.listener(move |v, _, _, cx| v.hear_try(id, cx)))
                    .into_any_element(),
            );
        }
        if let (Some(n), Some(h)) = (recorded, &self.heard) {
            let solid = video_look::pulse(time.saturating_duration_since(h.since));
            let coming = video_look::numeral(n, Some((color::delete_fill(), color::delete_fill_foreground())));
            numbers.push(coming.debug_selector(|| "video-coming".into()).opacity(solid).into_any_element());
        }
        let none = numbers.is_empty();
        let numbers = div()
            .id("video-tries")
            .debug_selector(|| "video-tries".into())
            .flex()
            .flex_wrap()
            .min_w_0()
            .max_h(px(NUMBERS_H))
            // Cut off only where there may be more than fit: a number that
            // lands comes from below.
            .when(numbers.len() > 9, |d| d.overflow_y_scroll())
            .gap(px(4.))
            .children(numbers)
            .when(none, |d| d.child(muted("None yet".into())));
        let there = file.is_some() && !tries.is_empty() && recording.is_none();
        let place = self.wave_at.clone();
        let pressed = place.clone();
        let peaks = file.filter(|_| there).and_then(|f| crate::wave::of(&f, cx));
        let grown = self.grown(take, peaks.is_some(), time);
        let sound = match &self.heard {
            Some(h) => crate::wave::live(h.bars.clone()).into_any_element(),
            None => crate::wave::wave(peaks, if there && len > 0. { pos / len } else { 0. }, there, grown).into_any_element(),
        };
        let wave = div()
            .id("video-wave")
            .debug_selector(|| "video-wave".into())
            .relative()
            .flex_1()
            .min_w(px(120.))
            .h(px(WAVE_H))
            .child(canvas(move |b, _, _| place.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(sound)
            .when_some(take.filter(|_| there), |d, take| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                        v.scrub = Some((take, pressed.get(), len));
                        v.scrub_to(ev.position.x, false, cx);
                    }),
                )
            });
        let clock = match recording {
            Some(s) => crate::clip::clock(s as f32),
            None if tries.is_empty() => String::new(),
            None => crate::clip::time_text(pos, len),
        };
        let can = self.can_compare();
        let words = Words { label: "Compare with Line", widest: "Compare with Line", key: "C", mark: Mark::Bars };
        let tone = if self.shown.sounds() == Sounds::Compare { Tone::On } else { Tone::Plain };
        let compare = self.step("video-compare", words, tone, can, Self::compare_with_line, cx);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.))
            .gap_y(px(6.))
            .child(div().flex().items_center().gap(px(8.)).min_w_0().child(muted("Tries at this line".into())).child(numbers))
            .child(div().flex().flex_1().min_w(px(380.)).items_center().gap(px(10.)).child(wave).child(muted(clock)).child(compare))
    }

    /// The seconds since the new try's waveform began to grow; `None`: it
    /// stands. It begins once it's read.
    fn grown(&mut self, take: Option<BlockId>, read: bool, time: Instant) -> Option<f32> {
        let (id, since) = self.grows.as_mut()?;
        if Some(*id) != take || crate::design::motion::reduced() {
            self.grows = None;
            return None;
        }
        if !read {
            return None;
        }
        let t = time.saturating_duration_since(*since.get_or_insert(time)).as_secs_f32();
        if t > crate::wave::growing(self.wave_at.get().size.width.into()) {
            self.grows = None;
            return None;
        }
        self.moves.going = true;
        Some(t)
    }
}

impl Shown {
    fn sounds(&self) -> Sounds {
        match () {
            _ if self.recording.is_some() => Sounds::Nothing,
            _ if self.compares => Sounds::Compare,
            _ if self.again => Sounds::Line,
            _ if self.take_plays => Sounds::Take,
            _ if self.playing => Sounds::Video,
            _ => Sounds::Nothing,
        }
    }
}

/// While the waveform is held: the mouse anywhere in the window.
fn follow(v: Entity<VideoWindow>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let me = v.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    // Let go where it wasn't seen: there, then.
                    me.update(cx, |v, cx| v.scrub_to(ev.position.x, ev.pressed_button != Some(MouseButton::Left), cx));
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                    v.update(cx, |v, cx| v.scrub_to(ev.position.x, true, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Run `f` in a note window: recordings are written, and played, through
/// one, and every other follows it.
fn in_a_note_window<R>(cx: &mut App, f: impl FnOnce(&mut Workspace, &mut Context<Workspace>) -> R) -> Option<R> {
    let w = crate::mcp_bridge::call_window(cx)?;
    w.update(cx, |ws, _, cx| f(ws, cx)).ok()
}

fn stop_recording(cx: &mut App) {
    in_a_note_window(cx, |ws, cx| {
        ws.end_recording(cx);
        cx.notify();
    });
}

impl Focusable for VideoWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for VideoWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let url = self.video.watch_url();
        self.moves.going = false;
        let row = self.tries_row(cx);
        let sounds = self.shown.sounds();
        let Shown { playing, can_again, again, typing, recording, recorded, take, take_plays, saved, tries, at, note, .. } = self.shown.clone();
        let tried = tries.get(at).map(|(_, n)| *n);
        let line = match (&self.notice, recording, &note) {
            (Some(why), ..) => why.clone(),
            (None, Some(s), _) => {
                let time = crate::clip::clock(s as f32);
                recorded.map_or_else(|| format!("Recording {time}"), |n| format!("Recording try {n}, {time}"))
            }
            _ if let (Some(_), Some(n)) = (self.compare, tried) => format!("The line, then try {n}"),
            _ if let Some(n) = tried.filter(|_| take_plays) => format!("Try {n} is playing"),
            _ if take_plays => "Your recording is playing".into(),
            _ if again => "The line is playing again".into(),
            (None, None, Some(title)) if let Some(n) = saved => format!("Try {n} saved in \u{201C}{title}\u{201D}"),
            // Why Hear Line Again and Compare can't be pressed yet.
            (None, None, Some(title)) if !can_again => format!("Play a line, then pause. Recordings go into \u{201C}{title}\u{201D}"),
            (None, None, Some(title)) => format!("Recordings go into \u{201C}{title}\u{201D}"),
            (None, None, None) if self.from.is_some() => "The note with this link was deleted.".into(),
            _ => String::new(),
        };
        let can_play = self.screen.is_some();
        let can_record = recording.is_some() || (note.is_some() && self.starting.is_none());
        let can_hear = take.is_some() || (recording.is_some() && self.made.is_some());
        let tone = |s: Sounds| if sounds == s { Tone::On } else { Tone::Plain };
        let mark = |on: bool| Mark::Icon(if on { "pause" } else { "play" });
        let (record, red, dot) = if recording.is_some() { ("Stop", Tone::Red, Mark::Square) } else { ("Record", Tone::Plain, Mark::Dot) };
        let words = |label, widest, key, mark| Words { label, widest, key, mark };
        let back = |label, key| Words { label, widest: label, key, mark: Mark::None };
        let steps = [
            self.step("video-play", words(if playing { "Pause Video" } else { "Play Video" }, "Pause Video", "Space", mark(playing)), tone(Sounds::Video), can_play, Self::play_or_pause, cx),
            self.step("video-back-8", back("Back 8 s", "8"), Tone::Plain, can_play, |v, cx| v.back(8., cx), cx),
            self.step("video-back-5", back("Back 5 s", "5"), Tone::Plain, can_play, |v, cx| v.back(5., cx), cx),
            self.step("video-back-2", back("Back 2 s", "2"), Tone::Plain, can_play, |v, cx| v.back(2., cx), cx),
            self.step("video-again", words("Hear Line Again", "Hear Line Again", "A", Mark::Icon("rotate-ccw")), tone(Sounds::Line), can_again, Self::hear_line, cx),
            self.step("video-record", words(record, "Record", "R", dot), red, can_record, Self::record_or_stop, cx),
            self.step("video-take", words(if take_plays { "Pause Recording" } else { "Play Recording" }, "Pause Recording", "L", mark(take_plays)), tone(Sounds::Take), can_hear, Self::hear_take, cx),
        ];
        let (edge, ground) = self.moves.strip(recording.is_some(), cx.background_executor().now());
        if self.moves.going {
            window.request_animation_frame();
        }
        div()
            // The app's own keys, as they're set, for the few handled here.
            .key_context(if typing { "Workspace".to_string() } else { format!("Workspace {KEYS}") }.as_str())
            .track_focus(&self.focus)
            .on_action(|_: &CloseTab, window, _| window.remove_window())
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|v, _: &ToggleRecording, _, cx| v.pressed(cx, Self::record_or_stop)))
            .on_action(cx.listener(|v, _: &PlayOrPause, _, cx| v.pressed(cx, Self::play_or_pause)))
            .on_action(cx.listener(|v, _: &Back8, _, cx| v.pressed(cx, |v, cx| v.back(8., cx))))
            .on_action(cx.listener(|v, _: &Back5, _, cx| v.pressed(cx, |v, cx| v.back(5., cx))))
            .on_action(cx.listener(|v, _: &Back2, _, cx| v.pressed(cx, |v, cx| v.back(2., cx))))
            .on_action(cx.listener(|v, _: &HearLine, _, cx| v.pressed(cx, Self::hear_line)))
            .on_action(cx.listener(|v, _: &RecordTake, _, cx| v.pressed(cx, Self::record_or_stop)))
            .on_action(cx.listener(|v, _: &HearTake, _, cx| v.pressed(cx, Self::hear_take)))
            .on_action(cx.listener(|v, _: &Compare, _, cx| v.pressed(cx, Self::compare_with_line)))
            .when(self.scrub.is_some(), |d| d.child(follow(cx.entity())))
            .size_full()
            .flex()
            .flex_col()
            .bg(color::background())
            .child(div().flex_1().min_h_0().bg(black()).when_some(self.view.clone(), |d, v| d.child(v)))
            .child(
                div()
                    .flex_none()
                    .min_h(px(STRIP_H))
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(8.))
                    .border_t(px(3.))
                    .border_color(edge)
                    .bg(ground)
                    .text_size(px(shape::ui_text()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_center()
                            .gap(px(8.))
                            .children(steps),
                    )
                    .child(row)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(shape::ui_small()))
                            .text_color(color::muted_foreground())
                            .when(recording.is_some(), |d| d.child(div().flex_none().size(px(8.)).rounded_full().bg(color::destructive())))
                            .child(
                                div()
                                    .id("video-line")
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(recording.is_some() || self.notice.is_some(), |d| d.text_color(color::foreground()))
                                    .child(line),
                            )
                            .child(
                                div()
                                    .id("video-browser")
                                    .debug_selector(|| "video-browser".into())
                                    .flex_none()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(color::foreground()))
                                    .child("Open in Browser")
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        // Not both at once.
                                        v.pause_video();
                                        cx.open_url(&url);
                                    })),
                            ),
                    ),
            )
    }
}

impl VideoWindow {
    /// A key: once each time it's pressed, however long it's held.
    fn pressed(&mut self, cx: &mut Context<Self>, step: fn(&mut Self, &mut Context<Self>)) {
        if !held() {
            step(self, cx);
        }
    }
}

#[cfg(test)]
#[path = "video_window_tests.rs"]
pub(crate) mod tests;
