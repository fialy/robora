//! Frame timing, off unless asked for.
//!
//! `LSKILLS_FRAME_LOG=1`: once a second, on stderr, the time between
//! frames, each frame's own work (the Workspace's render to the end of
//! its paint), and the named spans inside it (`editor.render`,
//! `sync_list`): min / avg / p95 / max in milliseconds. No note text.
//!
//! `LSKILLS_SCROLL_BENCH=<slug>,<slug>,…` (turns the log on too): opens
//! each note, scrolls it to the bottom and back one step a frame, prints
//! a summary per note, then quits. For measuring on a copy of the
//! library only.

use crate::app::Workspace;
use gpui::{Context, Window, px};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Frames further apart than this are idle time, not a frame interval.
const IDLE: Duration = Duration::from_millis(250);
/// The bench's step: a fast trackpad flick moves about this much a frame.
const STEP: f32 = 40.;
/// Frames to wait after opening a note, before scrolling it.
const SETTLE: u32 = 30;

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LSKILLS_FRAME_LOG").is_ok_and(|v| v == "1") || bench_slugs().is_some())
}

/// `LSKILLS_SCROLL_BENCH` is set.
pub fn bench_on() -> bool {
    bench_slugs().is_some()
}

fn bench_slugs() -> Option<Vec<String>> {
    let v = std::env::var("LSKILLS_SCROLL_BENCH").ok()?;
    let slugs: Vec<String> = v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
    (!slugs.is_empty()).then_some(slugs)
}

#[derive(Default, Clone)]
struct Series(Vec<f32>);

impl Series {
    fn push(&mut self, d: Duration) {
        self.0.push(d.as_secs_f32() * 1000.);
    }

    fn summary(&self) -> String {
        if self.0.is_empty() {
            return "-".into();
        }
        let mut v = self.0.clone();
        v.sort_by(f32::total_cmp);
        let avg = v.iter().sum::<f32>() / v.len() as f32;
        let p95 = v[((v.len() as f32 * 0.95) as usize).min(v.len() - 1)];
        format!("{:.1}/{:.1}/{:.1}/{:.1}", v[0], avg, p95, v[v.len() - 1])
    }
}

#[derive(Default)]
struct Stats {
    interval: Series,
    work: Series,
    spans: Vec<(&'static str, Series)>,
}

impl Stats {
    fn line(&self) -> String {
        let mut s = format!(
            "frames={} interval(ms min/avg/p95/max)={} work={}",
            self.interval.0.len(),
            self.interval.summary(),
            self.work.summary()
        );
        for (name, series) in &self.spans {
            s.push_str(&format!(" {name}={}", series.summary()));
        }
        s
    }

    fn span(&mut self, name: &'static str, d: Duration) {
        match self.spans.iter_mut().find(|(n, _)| *n == name) {
            Some((_, s)) => s.push(d),
            None => {
                let mut s = Series::default();
                s.push(d);
                self.spans.push((name, s));
            }
        }
    }
}

#[derive(Default)]
struct Log {
    last_start: Option<Instant>,
    start: Option<Instant>,
    second: Option<Instant>,
    /// This second's frames.
    now: Stats,
    /// The bench note's frames, while it scrolls.
    note: Option<Stats>,
}

thread_local! {
    static LOG: RefCell<Log> = RefCell::new(Log::default());
    /// The bench's top row now, for naming a slow frame.
    static BENCH_ROW: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// A frame's own work above this is named, with the bench's row.
const SLOW: Duration = Duration::from_millis(25);

/// The Workspace's render begins: a frame.
pub fn frame_start() {
    if !on() {
        return;
    }
    let t = Instant::now();
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        if let Some(prev) = l.last_start {
            let d = t - prev;
            if d < IDLE {
                l.now.interval.push(d);
                if let Some(n) = &mut l.note {
                    n.interval.push(d);
                }
            }
        }
        l.last_start = Some(t);
        l.start = Some(t);
        let second = *l.second.get_or_insert(t);
        if t - second >= Duration::from_secs(1) {
            if !l.now.interval.0.is_empty() {
                eprintln!("frame-log {}", l.now.line());
            }
            l.now = Stats::default();
            l.second = Some(t);
        }
    });
}

/// The frame's paint ended.
pub fn frame_end() {
    if !on() {
        return;
    }
    let t = Instant::now();
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        if let Some(s) = l.start.take() {
            if let Some(row) = BENCH_ROW.get().filter(|_| t - s > SLOW) {
                eprintln!("frame-log slow frame: {:.1} ms, top row {row}", (t - s).as_secs_f32() * 1000.);
            }
            l.now.work.push(t - s);
            if let Some(n) = &mut l.note {
                n.work.push(t - s);
            }
        }
    });
}

/// Times its own life as `name` (a guard: `let _t = frame_log::span(…)`).
pub struct Span(Option<(&'static str, Instant)>);

pub fn span(name: &'static str) -> Span {
    Span(on().then(|| (name, Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, t)) = self.0 {
            let d = t.elapsed();
            LOG.with(|l| {
                let mut l = l.borrow_mut();
                l.now.span(name, d);
                if let Some(n) = &mut l.note {
                    n.span(name, d);
                }
            });
        }
    }
}

// Tests only: the editors that reported a height, since the last take.
#[cfg(test)]
thread_local! {
    static REPORTED: RefCell<Vec<gpui::EntityId>> = const { RefCell::new(Vec::new()) };
}

/// Tests only: `id` reported its height this frame.
#[cfg(test)]
pub fn reported(id: gpui::EntityId) {
    REPORTED.with(|r| r.borrow_mut().push(id));
}

/// Tests only: the editors that reported, since the last take.
#[cfg(test)]
pub fn take_reported() -> Vec<gpui::EntityId> {
    REPORTED.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

thread_local! {
    /// The open note's length at the last frame, for `content_height`.
    static CONTENT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// The open note's whole height this frame (the scrollbar's thumb follows
/// it): a line when it changed by more than a point since the last frame,
/// with the bench's top row. A jump is a row drawn far from its estimate.
/// Only a note's own editor calls it (`Editor::note_view`): the AI
/// panel's messages and the search's preview are editors too, and if
/// they reported, their heights and the note's would alternate here.
pub fn content_height(h: f32) {
    if !on() {
        return;
    }
    let before = CONTENT.replace(Some(h));
    if let Some(change) = height_change(before, h) {
        let row = BENCH_ROW.get().map_or_else(|| "-".into(), |r| r.to_string());
        eprintln!("frame-log content height {h:.0} ({change:+.0}), top row {row}");
    }
}

/// How much the note's length changed, if by more than a point.
fn height_change(before: Option<f32>, now: f32) -> Option<f32> {
    before.map(|b| now - b).filter(|d| d.abs() > 1.)
}

// ---- the scroll bench ----

enum Phase {
    /// Open the note at `i`.
    Open,
    Settle(u32),
    Down { last: f32, still: u32 },
    Up,
}

struct Bench {
    slugs: Vec<String>,
    i: usize,
    phase: Phase,
}

thread_local! {
    static BENCH: RefCell<Option<Bench>> = const { RefCell::new(None) };
}

/// At start, with `LSKILLS_SCROLL_BENCH` set: the first note opens and
/// the bench runs from the next frame.
pub fn start_bench(window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(slugs) = bench_slugs() else { return };
    eprintln!("frame-log bench: {} notes, {STEP}pt a frame; {}", slugs.len(), power_mode());
    BENCH.with(|b| *b.borrow_mut() = Some(Bench { slugs, i: 0, phase: Phase::Open }));
    cx.on_next_frame(window, step);
}

fn open_current(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let slug = BENCH.with(|b| b.borrow().as_ref().and_then(|b| b.slugs.get(b.i).cloned()));
    let Some(slug) = slug else { return };
    match ws.lib(cx).id_for_slug(&slug) {
        Some(id) => ws.open(id, window, cx),
        None => eprintln!("frame-log bench: no note {slug}"),
    }
}

/// This Mac's power mode, as `pmset` has it.
fn power_mode() -> String {
    let out = std::process::Command::new("pmset").arg("-g").output().ok();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mode = text.lines().find_map(|l| {
        let l = l.trim();
        l.strip_prefix("powermode").or_else(|| l.strip_prefix("lowpowermode")).map(|v| v.trim().to_string())
    });
    match mode.as_deref() {
        Some("1") => "Low Power Mode on".into(),
        Some("0") => "Low Power Mode off".into(),
        Some(m) => format!("power mode {m}"),
        None => "power mode unknown".into(),
    }
}

fn step(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let list = ws.editor.read(cx).list.clone();
    let top = -f32::from(list.scroll_px_offset_for_scrollbar().y);
    BENCH_ROW.set(Some(list.logical_scroll_top().item_ix));
    let mut next_note = false;
    let mut done = false;
    BENCH.with(|b| {
        let mut b = b.borrow_mut();
        let Some(bench) = b.as_mut() else { return };
        match &mut bench.phase {
            Phase::Open => {
                next_note = true;
                bench.phase = Phase::Settle(SETTLE);
            }
            Phase::Settle(n) => {
                if *n == 0 {
                    list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) });
                    LOG.with(|l| l.borrow_mut().note = Some(Stats::default()));
                    bench.phase = Phase::Down { last: -1., still: 0 };
                } else {
                    *n -= 1;
                }
            }
            Phase::Down { last, still } => {
                if (top - *last).abs() < 0.5 {
                    *still += 1;
                } else {
                    *still = 0;
                }
                *last = top;
                if *still >= 3 {
                    bench.phase = Phase::Up;
                } else {
                    list.scroll_by(px(STEP));
                }
            }
            Phase::Up => {
                if top <= 0.5 {
                    let stats = LOG.with(|l| l.borrow_mut().note.take()).unwrap_or_default();
                    eprintln!("frame-log bench note {}/{} {}: {}", bench.i + 1, bench.slugs.len(), bench.slugs[bench.i], stats.line());
                    bench.i += 1;
                    if bench.i >= bench.slugs.len() {
                        done = true;
                    } else {
                        bench.phase = Phase::Open;
                    }
                } else {
                    list.scroll_by(px(-STEP));
                }
            }
        }
    });
    if done {
        eprintln!("frame-log bench: done");
        cx.quit();
        return;
    }
    if next_note {
        open_current(ws, window, cx);
    }
    ws.editor.update(cx, |_, cx| cx.notify());
    cx.on_next_frame(window, step);
}

#[cfg(test)]
#[path = "frame_log_tests.rs"]
mod note_height_tests;

#[cfg(test)]
mod tests {
    use super::Series;
    use std::time::Duration;

    /// A covered window's frames are thrown out by this line, so the
    /// window logs it when the frame log is on.
    #[test]
    fn a_covered_window_says_so_in_the_log() {
        use gpui::WindowVisibility::{Hidden, Visible};
        assert_eq!(super::visibility_line(Hidden), "frame-log visibility Hidden");
        assert_eq!(super::visibility_line(Visible), "frame-log visibility Visible");
        assert!(include_str!("app.rs").contains("crate::frame_log::watch_visibility(window, cx);"), "the window watches it");
    }

    #[test]
    fn a_series_sums_up_as_min_avg_p95_max() {
        let mut s = Series::default();
        for ms in [10, 20, 30, 40] {
            s.push(Duration::from_millis(ms));
        }
        assert_eq!(s.summary(), "10.0/25.0/40.0/40.0");
        assert_eq!(Series::default().summary(), "-");
    }

    #[test]
    fn the_notes_length_is_logged_only_when_it_changes() {
        use super::height_change;
        assert_eq!(height_change(None, 900.), None, "the first frame");
        assert_eq!(height_change(Some(900.), 900.5), None, "under a point");
        assert_eq!(height_change(Some(900.), 1672.), Some(772.), "a code row drawn");
        assert_eq!(height_change(Some(900.), 880.), Some(-20.));
    }
}

thread_local! {
    /// Frames painted per window (its id) since the last window line.
    static PAINTED: RefCell<std::collections::HashMap<u64, u32>> = RefCell::new(Default::default());
    static WINDOW_LOG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A window painted a frame.
pub fn painted(window: &gpui::Window) {
    let id = window.window_handle().window_id().as_u64();
    PAINTED.with(|p| *p.borrow_mut().entry(id).or_default() += 1);
}

/// Once a second, a line per window: the frames it painted, and what GPUI
/// and AppKit say about it (active, visible, a frame pending, the display
/// link). For finding why a window behind another doesn't redraw. No
/// titles or note text. Started once, by the first window.
/// "frame-log visibility Hidden" when the window is fully covered (macOS
/// then draws no frames for it, so a bench or a screenshot from then is
/// thrown out), "… Visible" when part of it shows again; once at the
/// start too.
pub fn watch_visibility(window: &mut Window, cx: &mut Context<Workspace>) {
    if !on() {
        return;
    }
    eprintln!("{}", visibility_line(window.visibility()));
    cx.observe_window_visibility(window, |_, v, _, _| eprintln!("{}", visibility_line(v))).detach();
}

fn visibility_line(v: gpui::WindowVisibility) -> String {
    format!("frame-log visibility {}", if v.is_visible() { "Visible" } else { "Hidden" })
}

pub fn start_window_log(cx: &mut gpui::App) {
    if !on() || WINDOW_LOG.with(|w| w.replace(true)) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| window_lines(cx));
        }
    })
    .detach();
}

fn window_lines(cx: &gpui::App) {
    let s = cx.debug_state();
    let painted = PAINTED.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for w in s["windows"].as_array().into_iter().flatten() {
        let id = w["id"].as_u64().unwrap_or(0);
        let p = &w["platform"];
        let link = &p["frame_source"];
        eprintln!(
            "frame-log window {id}: painted {} | active {} key {} | visible {} occluded-visible {} | dirty {} | link paused {} active {} woken {}",
            painted.get(&id).copied().unwrap_or(0),
            w["active"]["platform"],
            p["is_key_window"],
            w["visibility"]["platform"],
            p["occlusion_state_visible"],
            w["frame"]["dirty"],
            link["paused"],
            link["active"],
            link["woken"],
        );
    }
}
