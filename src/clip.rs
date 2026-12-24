//! Playing a note's recordings (docs/tasks/recordings.md, part 3). They're
//! the app's, not a window's: one plays at a time. A paused one is only a
//! place to go on from (`Clip::at`); it has no player. Each belongs to the
//! pane it was started in, and goes when that pane no longer shows it.
//!
//! While one plays or records, one clock (`run`) wakes when the second
//! shown changes; otherwise there's none. The bar moves in the scene
//! (`Glide`, as `ai_mark`), without drawing the window for it.

use crate::app::Workspace;
use crate::editor::render::AudioAction;
use crate::shared::Shared;
use gpui::{App, Context, Entity, EntityId, TimedTransformation, Transformation, point, px};
use learning_skills_core::{BlockId, BlockKind, DocId};
use std::time::Duration;

/// Closer to the end than this is the end.
const END: f32 = 0.05;

/// A clip that sounds. (Tests: a fake.)
pub trait Sound {
    /// Where it is, in seconds.
    fn time(&self) -> f32;
    fn seek(&self, at: f32);
    /// False once it has ended.
    fn playing(&self) -> bool;
}

impl Sound for learning_skills_speech::Player {
    fn time(&self) -> f32 {
        learning_skills_speech::Player::time(self)
    }

    fn seek(&self, at: f32) {
        learning_skills_speech::Player::seek(self, at)
    }

    fn playing(&self) -> bool {
        learning_skills_speech::Player::playing(self)
    }
}

#[cfg(not(test))]
fn sound(path: &std::path::Path, at: f32) -> Result<Box<dyn Sound>, String> {
    learning_skills_speech::Player::play(path, at).map(|p| Box::new(p) as Box<dyn Sound>).map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
use tests::sound;

/// A recording that plays, or was left somewhere in the middle.
pub struct Clip {
    note: DocId,
    block: BlockId,
    /// The block's `src`, which tells clips apart.
    src: String,
    /// The file it plays: `src` as `recording::clip_file` checked it.
    file: std::path::PathBuf,
    len: f32,
    /// The pane and window it was started in.
    editor: EntityId,
    window: EntityId,
    /// Where it goes on, while it doesn't sound.
    at: f32,
    sound: Option<Box<dyn Sound>>,
    /// Its bar is held, and it played before: it plays on after.
    held: bool,
}

impl Clip {
    fn now(&self) -> f32 {
        self.sound.as_ref().map_or(self.at, |s| s.time()).clamp(0., self.len)
    }

    fn pause(&mut self) {
        self.at = self.now();
        self.sound = None;
        self.held = false;
    }

    /// From `at` on; from the start when that's the end.
    fn play(&mut self) -> Result<(), String> {
        if self.at >= self.len - END {
            self.at = 0.;
        }
        self.sound = Some(sound(&self.file, self.at)?);
        Ok(())
    }

    /// To `to`, sounding or not; at the end a sounding one is done.
    fn jump(&mut self, to: f32) {
        let to = to.clamp(0., self.len);
        match &self.sound {
            Some(_) if to >= self.len - END => (self.sound, self.at) = (None, 0.),
            Some(s) => s.seek(to),
            None => self.at = to,
        }
    }
}

/// How a recording's block is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClipView {
    pub at: f32,
    /// The button pauses it.
    pub playing: bool,
    /// The bar moves by itself.
    pub moving: bool,
}

/// "0:07", "1:02:03".
pub fn clock(s: f32) -> String {
    let s = s.max(0.) as u32;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "0:07 / 1:32", the length to the nearest second.
pub fn time_text(at: f32, len: f32) -> String {
    let len = len.round();
    format!("{} / {}", clock(at.min(len)), clock(len))
}

/// How long the second `t` is in still shows, and a little more: the
/// player's time and the timer's drift apart, and too early would draw
/// the same second twice.
fn to_next_second(t: f32) -> f32 {
    1. - t.max(0.).fract() + 0.03
}

/// When the clock must wake; `None` when nothing plays or records.
fn next_wake(sh: &Shared) -> Option<Duration> {
    let plays = sh.clips.iter().find(|c| c.sound.is_some()).map(|c| {
        let t = c.now();
        to_next_second(t).min(c.len - t + END).max(0.05)
    });
    let records = sh.recording.as_ref().map(|r| to_next_second(r.time()));
    plays.into_iter().chain(records).reduce(f32::min).map(Duration::from_secs_f32)
}

/// Start the clock, if it's needed.
pub fn run(shared: &Entity<Shared>, cx: &mut App) {
    shared.update(cx, |sh, cx| {
        sh.clip_clock = next_wake(sh).is_some().then(|| {
            cx.spawn(async move |sh, cx| {
                while let Ok(Some(wait)) = sh.read_with(cx, |sh, _| next_wake(sh)) {
                    cx.background_executor().timer(wait).await;
                    let Some(sh) = sh.upgrade() else { return };
                    cx.update(|cx| tick(&sh, cx));
                }
            })
        });
    });
}

/// A second has passed: the windows that show what plays or records are
/// drawn again. What has ended is back at its start.
fn tick(shared: &Entity<Shared>, cx: &mut App) {
    let notes = shared.update(cx, |sh, _| {
        let mut notes: Vec<DocId> = sh.recording.iter().map(|r| r.note()).collect();
        for c in sh.clips.iter_mut().filter(|c| c.sound.is_some()) {
            notes.push(c.note);
            if c.sound.as_ref().is_some_and(|s| !s.playing()) {
                (c.sound, c.at) = (None, 0.);
            }
        }
        notes
    });
    crate::shared::for_other_windows(cx, shared.entity_id(), |ws, _, cx| {
        ws.drop_gone_clips(cx);
        ws.redraw_for(&notes, cx);
    });
}

impl Workspace {
    fn redraw_for(&self, notes: &[DocId], cx: &mut Context<Self>) {
        let shown = std::iter::once(self.current).chain(self.panes.parked.values().map(|p| p.current));
        if shown.flatten().any(|n| notes.contains(&n)) {
            cx.notify();
        }
    }

    /// The recordings of `note` changed: every window that shows it.
    fn clips_changed(&mut self, notes: Vec<DocId>, cx: &mut Context<Self>) {
        run(&self.shared.clone(), cx);
        self.redraw_for(&notes, cx);
        if let Some(me) = self.me {
            cx.defer(move |cx| crate::shared::for_other_windows(cx, me, |ws, _, cx| ws.redraw_for(&notes, cx)));
        }
    }

    /// What was pressed on a recording in the pane in front (`in_pane_of`).
    pub(crate) fn audio_action(&mut self, action: &AudioAction, cx: &mut Context<Self>) {
        let block = match *action {
            AudioAction::StopRecording(block) => {
                if self.recording_in(self.current, cx) == Some(block) {
                    self.end_recording(cx);
                }
                return;
            }
            AudioAction::RecordAgain(block) => return self.record_again(block, cx),
            AudioAction::Toggle(b) | AudioAction::Skip(b, _) | AudioAction::Seek { block: b, .. } => b,
        };
        // Record Again runs into it: it doesn't play meanwhile.
        if self.recording_in(self.current, cx) == Some(block) {
            return;
        }
        let Some(note) = self.current else { return };
        let Some((src, file, len)) = self.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == block).and_then(|b| match &b.kind {
            BlockKind::Audio { src, duration_s } => Some((src.clone(), crate::recording::clip_file(src)?, *duration_s)),
            _ => None,
        }) else {
            return;
        };
        let (editor, window) = (self.editor.entity_id(), cx.entity_id());
        let (notes, failed) = self.shared.update(cx, |sh, _| {
            let mut c = match sh.clips.iter().position(|c| c.note == note && c.block == block) {
                // Checked again just now: it plays what was checked.
                Some(i) => Clip { file, ..sh.clips.remove(i) },
                None => Clip { note, block, src, file, len, editor, window, at: 0., sound: None, held: false },
            };
            let mut start = false;
            match *action {
                AudioAction::Toggle(_) if c.sound.is_some() || c.held => c.pause(),
                AudioAction::Toggle(_) => start = true,
                AudioAction::Skip(_, by) => c.jump(c.now() + by),
                AudioAction::Seek { to, done, .. } => {
                    if c.sound.is_some() {
                        c.pause();
                        c.held = true;
                    }
                    c.jump(to);
                    start = done && std::mem::take(&mut c.held);
                    if start && c.at >= c.len - END {
                        (start, c.at) = (false, 0.);
                    }
                }
                AudioAction::StopRecording(_) | AudioAction::RecordAgain(_) => {}
            }
            let mut notes = vec![note];
            let mut failed = None;
            if start {
                for other in sh.clips.iter_mut().filter(|c| c.sound.is_some()) {
                    other.pause();
                    notes.push(other.note);
                }
                (c.editor, c.window) = (editor, window);
                failed = c.play().err();
            }
            if c.sound.is_some() || c.held || c.at > 0. {
                sh.clips.push(c);
            }
            (notes, failed)
        });
        if let Some(e) = failed {
            self.editor.update(cx, |ed, cx| ed.show_notice_with_details("This recording couldn\u{2019}t be played.".into(), e, cx));
        }
        self.clips_changed(notes, cx);
    }

    /// The microphone is about to be used: what plays is paused.
    pub(crate) fn pause_clips(&mut self, cx: &mut Context<Self>) {
        let notes: Vec<DocId> = self.shared.update(cx, |sh, _| {
            let plays = sh.clips.iter_mut().filter(|c| c.sound.is_some() || c.held);
            plays.map(|c| {
                c.pause();
                c.note
            })
            .collect()
        });
        if !notes.is_empty() {
            self.clips_changed(notes, cx);
        }
    }

    /// A recording whose block was deleted, or whose pane shows another
    /// note now, stops.
    pub(crate) fn drop_gone_clips(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        if !self.sh(cx).clips.iter().any(|c| c.window == me) {
            return;
        }
        let gone: Vec<(DocId, BlockId)> = {
            let there = |c: &Clip| {
                let mut panes = std::iter::once((self.current, &self.editor)).chain(self.panes.parked.values().map(|p| (p.current, &p.editor)));
                panes.any(|(note, ed)| {
                    note == Some(c.note)
                        && ed.entity_id() == c.editor
                        && ed.read(cx).core.doc.blocks.iter().any(|b| b.id == c.block && matches!(&b.kind, BlockKind::Audio { src, .. } if *src == c.src))
                })
            };
            self.sh(cx).clips.iter().filter(|c| c.window == me && !there(c)).map(|c| (c.note, c.block)).collect()
        };
        if !gone.is_empty() {
            self.shared.update(cx, |sh, _| sh.clips.retain(|c| !gone.contains(&(c.note, c.block))));
            // Another window may show the same note.
            self.clips_changed(gone.into_iter().map(|(n, _)| n).collect(), cx);
        }
    }

    /// This window closed: what plays in it stops.
    pub(crate) fn drop_window_clips(&mut self, cx: &mut App) {
        let me = self.me;
        self.shared.update(cx, |sh, _| sh.clips.retain(|c| Some(c.window) != me));
    }

    /// `note`'s recordings, as their blocks are drawn.
    pub(crate) fn clip_views(&self, note: Option<DocId>, cx: &App) -> Vec<(BlockId, ClipView)> {
        let clips = self.sh(cx).clips.iter().filter(|c| Some(c.note) == note);
        clips.map(|c| (c.block, ClipView { at: c.now(), playing: c.sound.is_some() || c.held, moving: c.sound.is_some() })).collect()
    }
}

/// A steady move in the scene. GPUI counts every one from the app's start
/// (`elapsed`), and it draws nothing at all of one whose place at its
/// period's START is out of sight. So a period starts now, at the place
/// it's at now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    pub period: Duration,
    /// Points from where it is now to where it is at the period's end.
    pub to: f32,
}

/// It goes on this long without a drawing; one comes within a second.
const GLIDE: Duration = Duration::from_secs(8);

impl Glide {
    /// `speed` points a second. None just after the app started, when there
    /// isn't a period long enough: the bar moves with each drawing then.
    pub fn new(speed: f32, elapsed: Duration) -> Option<Self> {
        if elapsed < Duration::from_secs(2) {
            return None;
        }
        // A whole number of periods ends now.
        let periods = (elapsed.as_nanos() / GLIDE.as_nanos()).max(1);
        let period = Duration::from_nanos((elapsed.as_nanos() / periods) as u64);
        Some(Self { period, to: speed * period.as_secs_f32() })
    }

    /// Where it starts and ends, with `x` where it is now.
    fn places(self, x: f32) -> (f32, f32) {
        (x, x + self.to)
    }

    /// The move, from `x`; drawn no oftener than it moves a pixel.
    pub fn timed(self, x: f32, scale: f32) -> TimedTransformation {
        let at = |x: f32| Transformation::translate(point(px(x), px(0.)));
        let (start, end) = self.places(x);
        let speed = (end - start) / self.period.as_secs_f32();
        TimedTransformation::new(self.period).from(at(start)).to(at(end)).with_max_fps((speed * scale).clamp(1., 30.))
    }
}

#[cfg(test)]
#[path = "clip_tests.rs"]
pub(crate) mod tests;
