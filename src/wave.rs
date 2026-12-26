//! A recording's waveform: how loud it is along its length, read from its
//! file in the background and kept in memory only, never in the note.

use crate::design::{alpha, color};
use gpui::{App, Bounds, IntoElement, Pixels, Styled, canvas, fill, point, px, size};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The peaks kept of each.
const PEAKS: usize = 160;
/// A bar and the gap after it.
const BAR: f32 = 2.;
const STEP: f32 = 4.;
/// Past this many recordings the oldest are forgotten, all at once.
const KEPT: usize = 2000;

pub type Peaks = Arc<[f32]>;

enum Known {
    Reading,
    /// `None`: it can't be read.
    Read(Option<Peaks>),
}

thread_local! {
    static KNOWN: RefCell<HashMap<PathBuf, Known>> = RefCell::default();
}

/// The waveform of the recording at `path` (as `recording::clip_file`
/// checked it). `None` while it's being read, which starts now, and when
/// it can't be; the windows are drawn again once it's there. A file
/// never changes: each recording has its own.
pub fn of(path: &Path, cx: &mut App) -> Option<Peaks> {
    if let Some(p) = KNOWN.with_borrow(|k| {
        k.get(path).map(|k| match k {
            Known::Reading => None,
            Known::Read(p) => p.clone(),
        })
    }) {
        return p;
    }
    KNOWN.with_borrow_mut(|k| {
        if k.len() >= KEPT {
            k.clear();
        }
        k.insert(path.into(), Known::Reading)
    });
    let path = path.to_path_buf();
    let read = cx.background_executor().spawn({
        let path = path.clone();
        async move { read(&path) }
    });
    cx.spawn(async move |cx| {
        let peaks = read.await.map(Peaks::from);
        let there = peaks.is_some();
        KNOWN.with_borrow_mut(|k| k.insert(path, Known::Read(peaks)));
        if there {
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
    None
}

#[cfg(not(test))]
fn read(path: &Path) -> Option<Vec<f32>> {
    learning_skills_speech::peaks(path, PEAKS)
}

/// Tests' recordings aren't sound.
#[cfg(test)]
fn read(path: &Path) -> Option<Vec<f32>> {
    (std::fs::read(path).ok()? == b"SYNC TEST").then(|| (0..PEAKS).map(|i| i as f32 / PEAKS as f32).collect())
}

/// The bars for a waveform `w` wide: each its height, 0 to 1, against the
/// loudest (a quiet voice shows too, silence doesn't).
fn bars(peaks: &[f32], w: f32) -> Vec<f32> {
    let n = ((w + STEP - BAR) / STEP).floor().max(1.) as usize;
    let loud = peaks.iter().copied().fold(0.02, f32::max);
    (0..n)
        .map(|i| {
            let (a, b) = (i * peaks.len() / n, ((i + 1) * peaks.len()).div_ceil(n));
            peaks[a..b.min(peaks.len())].iter().copied().fold(0., f32::max) / loud
        })
        .collect()
}

/// Each bar of a new waveform grows from flat, a little after the one
/// before it (seconds).
const GROWS: f32 = 0.35;
const AFTER: f32 = 0.007;

/// How long a waveform `w` wide takes to grow.
pub fn growing(w: f32) -> f32 {
    GROWS + AFTER * w / STEP
}

/// The microphone's level as it records: a red bar for each of `loud` (0
/// to 1), from the left, and flat pale ones where there's none yet. Once
/// it's full, the latest.
pub fn live(loud: Vec<f32>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let n = ((w + STEP - BAR) / STEP).floor().max(1.) as usize;
            let loud = &loud[loud.len().saturating_sub(n)..];
            for i in 0..n {
                let (high, c) = loud.get(i).map_or((BAR, alpha(color::destructive(), 0.25)), |l| ((l * h).max(BAR), color::destructive()));
                let o = b.origin + point(px(i as f32 * STEP), px((h - high) / 2.));
                window.paint_quad(fill(Bounds::new(o, size(px(BAR), px(high))), c).corner_radii(px(1.)));
            }
        },
    )
    .size_full()
}

/// It drawn as wide and high as its box, with `part` (0 to 1) of it
/// played; a plain line without one. `there`: its file is on this Mac.
/// `grown`: the seconds since it began to grow, if it does.
pub fn wave(peaks: Option<Peaks>, part: f32, there: bool, grown: Option<f32>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let rest = alpha(color::muted_foreground(), if there { 0.4 } else { 0.25 });
            let x = part.clamp(0., 1.) * w;
            let mut bar = |at: f32, wide: f32, high: f32, c| {
                let o = b.origin + point(px(at), px((h - high) / 2.));
                window.paint_quad(fill(Bounds::new(o, size(px(wide), px(high))), c).corner_radii(px(1.)));
            };
            let Some(peaks) = peaks.filter(|p| !p.is_empty()) else {
                bar(0., w, BAR, rest);
                if x > 0. {
                    bar(0., x, BAR, color::primary());
                }
                return;
            };
            for (i, high) in bars(&peaks, w).into_iter().enumerate() {
                let at = i as f32 * STEP;
                let up = grown.map_or(1., |t| crate::design::motion::ease_out((t - i as f32 * AFTER) / GROWS));
                bar(at, BAR, (high * h * up).max(BAR), if at < x { color::primary() } else { rest });
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bars_fill_the_width_and_show_every_peak() {
        let mut peaks = vec![0.1; PEAKS];
        peaks[77] = 0.5;
        for w in [3., 60., 121., 480., 1000.] {
            let b = bars(&peaks, w);
            let wide = b.len() as f32 * STEP - (STEP - BAR);
            assert!(wide <= w.max(BAR) && w - wide < STEP, "{w}: {wide}");
            assert_eq!(b.iter().copied().fold(0., f32::max), 1., "{w}: the loudest");
            assert!(b.iter().all(|b| *b >= 0.19), "{w}");
        }
        assert!(bars(&[0.; PEAKS], 100.).iter().all(|b| *b == 0.), "silence");
    }
}
