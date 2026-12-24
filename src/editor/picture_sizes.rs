//! How big a note's pictures are. Reading a size can mean parsing a whole
//! file (a large SVG took a 25 ms frame), so it's done in the background
//! when a note opens, nearest first. Only a picture in view whose size
//! isn't there yet is read at once, for a few milliseconds a frame
//! (`Editor::size_pictures`). Nothing is kept on disk.

use super::{Editor, image};
use gpui::{App, Context, ListOffset, WeakEntity, Window, px};
use learning_skills_core::{Block, BlockKind};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// About how long a frame may read sizes for: looked at before each file.
const BUDGET: Duration = Duration::from_millis(8);
/// Sizes come in together, as many as were read in this time.
const TOGETHER: Duration = Duration::from_millis(30);
/// The white card round an SVG.
pub const SVG_PAD: f32 = 12.;
/// A picture's row before its size is known, and the box in it.
pub const UNKNOWN_ROW: f32 = 260.;
pub const UNKNOWN_BOX: f32 = UNKNOWN_ROW - 2. * ROW_PAD;
/// Room above and below a picture in its row.
pub const ROW_PAD: f32 = 8.;

/// `time`, or what a test sets for it.
fn at_most(time: Duration) -> Duration {
    #[cfg(test)]
    return image::BUDGET.get().unwrap_or(time);
    #[cfg(not(test))]
    time
}

/// How many sizes wait to be read.
#[cfg(test)]
pub fn waiting() -> usize {
    WAITING.with(|w| w.borrow().len())
}

type Size = Option<(u32, u32)>;

struct Job {
    src: String,
    /// What was known when it was asked for.
    known: Option<(SystemTime, Size)>,
    editor: WeakEntity<Editor>,
}

thread_local! {
    static WAITING: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
    static RUNNING: Cell<bool> = const { Cell::new(false) };
    static READING: RefCell<Vec<(String, WeakEntity<Editor>)>> = const { RefCell::new(Vec::new()) };
    /// The downloaded copies of web pictures, as far as they've been met.
    static COPIES: RefCell<HashMap<String, PathBuf>> = RefCell::new(HashMap::new());
}

/// `src`'s file, without looking at the disk.
fn file(src: &str) -> Option<PathBuf> {
    if image::is_remote(src) { COPIES.with(|c| c.borrow().get(src).cloned()) } else { Some(image::resolve(src)) }
}

/// The height of a picture's row in a column `column` points wide, as far
/// as its size is known.
pub fn row_height(src: &str, width: Option<f32>, alt: Option<&str>, column: f32) -> Option<f32> {
    let path = file(src)?;
    let (_, size) = image::known(&path)?;
    // Broken: the box with its name.
    let Some((w, h)) = size else { return Some(80. + around(alt)) };
    let shown = width.unwrap_or(w as f32).min(column).max(1.);
    let pad = if image::is_svg(&path) { SVG_PAD } else { 0. };
    let drawn = (shown - 2. * pad).max(1.);
    Some(drawn * h as f32 / w as f32 + 2. * pad + around(alt))
}

/// What a picture's row has besides the picture: its padding, and a line
/// of caption.
fn around(alt: Option<&str>) -> f32 {
    let caption = if alt.is_some_and(|a| !a.is_empty()) { 6. + crate::design::shape::ui_text() * 1.6 } else { 0. };
    2. * ROW_PAD + caption
}

/// Asks for `src`'s size, `first` or behind what waits already. Not again
/// while it's being read.
fn ask(src: &str, first: bool, editor: WeakEntity<Editor>) {
    if READING.with(|r| r.borrow().iter().any(|(s, e)| s == src && *e == editor)) {
        return;
    }
    let known = file(src).and_then(|p| image::known(&p));
    WAITING.with(|w| {
        let mut w = w.borrow_mut();
        match w.iter().position(|j| j.src == src && j.editor == editor) {
            Some(_) if !first => return,
            Some(i) => drop(w.remove(i)),
            None => {}
        }
        let job = Job { src: src.to_string(), known, editor };
        if first { w.push_front(job) } else { w.push_back(job) }
    });
}

/// `src`'s size is asked for `editor` and not back yet: waiting to be
/// read, or being read.
fn being_asked(src: &str, editor: &WeakEntity<Editor>) -> bool {
    READING.with(|r| r.borrow().iter().any(|(s, e)| s == src && e == editor)) || WAITING.with(|w| w.borrow().iter().any(|j| j.src == src && j.editor == *editor))
}

/// Another note in `editor`: what waits for the last one needn't be read.
pub fn forget(editor: &WeakEntity<Editor>) {
    WAITING.with(|w| w.borrow_mut().retain(|j| &j.editor != editor));
}

/// What's waiting, read a few at a time off the main thread.
fn pump(cx: &mut App) {
    if WAITING.with(|w| w.borrow().is_empty()) || RUNNING.replace(true) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            let mut jobs: VecDeque<Job> = WAITING.with(|w| {
                let mut w = w.borrow_mut();
                let n = w.len().min(32);
                w.drain(..n).collect()
            });
            if jobs.is_empty() {
                RUNNING.set(false);
                return;
            }
            let asked: Vec<_> = jobs.iter().map(|j| (j.src.clone(), j.known)).collect();
            READING.replace(jobs.iter().map(|j| (j.src.clone(), j.editor.clone())).collect());
            #[cfg(test)]
            if let Some(d) = image::SLOW_READS.get() {
                cx.background_executor().timer(d).await;
            }
            let together = at_most(TOGETHER);
            let read = cx.background_executor().spawn(async move { read(asked, together) }).await;
            READING.take();
            let rest = jobs.split_off(read.len());
            WAITING.with(|w| {
                let mut w = w.borrow_mut();
                rest.into_iter().rev().for_each(|j| w.push_front(j));
            });
            let mut came: Vec<(WeakEntity<Editor>, HashSet<String>)> = Vec::new();
            for (job, (path, new)) in jobs.into_iter().zip(read) {
                if let Some(path) = path.filter(|_| image::is_remote(&job.src)) {
                    COPIES.with(|c| c.borrow_mut().insert(job.src.clone(), path));
                }
                let Some((path, t, size)) = new else { continue };
                image::learn(path, t, size);
                if job.known.map(|k| k.1) == Some(size) {
                    continue;
                }
                match came.iter_mut().find(|(e, _)| *e == job.editor) {
                    Some((_, s)) => drop(s.insert(job.src)),
                    None => came.push((job.editor, HashSet::from([job.src]))),
                }
            }
            cx.update(|cx| {
                for (editor, srcs) in came {
                    let _ = editor.update(cx, |ed, cx| ed.sizes_came(&srcs, cx));
                }
            });
        }
    })
    .detach();
}

type Read = (Option<PathBuf>, Option<(PathBuf, SystemTime, Size)>);

/// In the background: each picture's file, and its size if the file isn't
/// the one already known. As many as fit in `together`, at least one.
fn read(asked: Vec<(String, Option<(SystemTime, Size)>)>, together: Duration) -> Vec<Read> {
    let from = Instant::now();
    let mut out: Vec<Read> = Vec::new();
    for (src, known) in asked {
        if !out.is_empty() && from.elapsed() > together {
            break;
        }
        let path = if image::is_remote(&src) { image::cached_in(&image::remote_dir(), &src) } else { Some(image::resolve(&src)) };
        let new = path.as_ref().and_then(|p| {
            let t = image::changed(p).filter(|t| known.is_none_or(|(at, _)| at != *t))?;
            // The SVG helper away: nothing learned, asked again later.
            Some((p.clone(), t, image::read_size(p)?))
        });
        out.push((path, new));
    }
    out
}

/// The pictures in these blocks, those under other blocks too.
pub fn pictures(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for b in blocks {
        if let BlockKind::Image { src, .. } = &b.kind {
            out.push(src.clone());
        }
        out.extend(pictures(&b.children));
    }
    out
}

/// A note about to be shown (a link's preview, during its delay): its
/// pictures' sizes read now, all together in the background, so its rows
/// have their real heights when it opens and none is corrected while it
/// scrolls. Nothing waits for it: a size not back in time is read as any
/// other, when the note is drawn. Only files on this Mac (a web picture's
/// copy if it's downloaded already); nothing is fetched.
pub fn read_ahead(srcs: Vec<String>, cx: &mut App) {
    let mut asked: Vec<(String, Option<(SystemTime, Size)>)> = Vec::new();
    for src in srcs {
        if !asked.iter().any(|(s, _)| *s == src) {
            let known = file(&src).and_then(|p| image::known(&p));
            asked.push((src, known));
        }
    }
    if asked.is_empty() {
        return;
    }
    let srcs: Vec<String> = asked.iter().map(|(s, _)| s.clone()).collect();
    cx.spawn(async move |cx| {
        #[cfg(test)]
        if let Some(d) = image::SLOW_READS.get() {
            cx.background_executor().timer(d).await;
        }
        let read = cx.background_executor().spawn(async move { read(asked, Duration::MAX) }).await;
        for (src, (path, new)) in srcs.into_iter().zip(read) {
            if let Some(path) = path.filter(|_| image::is_remote(&src)) {
                COPIES.with(|c| c.borrow_mut().insert(src, path));
            }
            if let Some((path, t, size)) = new {
                image::learn(path, t, size);
            }
        }
    })
    .detach();
}

/// A picture is drawn without its size (one just downloaded or changed,
/// a little out of view): read soon.
pub fn ask_soon(src: &str, cx: &mut Context<Editor>) {
    ask(src, false, cx.entity().downgrade());
    pump(cx);
}

impl Editor {
    /// Before a frame's rows are drawn: the sizes of the pictures in view
    /// that aren't known yet, as many as fit in `BUDGET`; what doesn't fit
    /// is the next to be read in the background. After a note opened, or
    /// its pictures changed, all of them are asked for, the nearest first.
    pub(super) fn size_pictures(&mut self, window: &Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let blocks = &self.core.doc.blocks;
        let top = self.list.logical_scroll_top();
        // A reply isn't a list: all of it is drawn.
        let (first, height) = if self.inline() {
            (0, f32::MAX)
        } else {
            let h = f32::from(self.list.viewport_bounds().size.height);
            (top.item_ix.saturating_sub(1), if h > 0. { h } else { f32::from(window.viewport_size().height) })
        };
        // What an edit just put in: asked first, before what's in view.
        for (src, _) in self.new_pictures.iter().rev() {
            if file(src).is_none_or(|p| image::known(&p).is_none()) {
                ask(src, true, me.clone());
            }
        }
        let budget = at_most(BUDGET);
        let from = Instant::now();
        let mut late: Vec<&str> = Vec::new();
        let mut y = -f32::from(top.offset_in_item);
        for (i, b) in blocks.iter().enumerate().skip(first) {
            if y >= height {
                break;
            }
            if let BlockKind::Image { src, .. } = &b.kind {
                let path = if image::is_remote(src) { image::cached_in(&image::remote_dir(), src) } else { Some(image::resolve(src)) };
                if let Some(path) = path.filter(|p| image::unread(p)) {
                    let left = budget.saturating_sub(from.elapsed());
                    // Asked in the background already (an edit just put it
                    // in): the frame doesn't wait for the helper, the box
                    // shows until the size comes.
                    let asked = image::is_svg(&path) && being_asked(src, &me);
                    if asked || left.is_zero() || !image::dims_within(&path, left) {
                        late.push(src);
                    }
                    if image::is_remote(src) {
                        COPIES.with(|c| c.borrow_mut().insert(src.clone(), path));
                    }
                }
            }
            // A row not measured yet counts as less than its estimate, so
            // no picture in view is taken for one that isn't.
            let sized = matches!(&b.kind, BlockKind::Image { src, .. } if file(src).is_some_and(|p| image::known(&p).is_some()));
            let estimate = super::row_estimate(b, self.picture_column()) * if sized { 1. } else { 0.6 };
            y += self.list.bounds_for_item(i + 1).map_or(estimate, |r| f32::from(r.size.height));
        }
        late.iter().rev().for_each(|src| ask(src, true, me.clone()));
        if !std::mem::replace(&mut self.sizes_asked, true) {
            let mut all: Vec<(usize, &str)> = blocks
                .iter()
                .enumerate()
                .filter_map(|(i, b)| match &b.kind {
                    BlockKind::Image { src, .. } if !late.contains(&src.as_str()) => Some((i.abs_diff(first), src.as_str())),
                    _ => None,
                })
                .collect();
            all.sort_by_key(|(far, _)| *far);
            all.iter().for_each(|(_, src)| ask(src, false, me.clone()));
        }
        pump(cx);
        self.warm_new_pictures(window, cx);
    }

    /// Each picture an edit just put in, drawn in the background as soon
    /// as its size is known (the width it's drawn at depends on it), so it's
    /// ready when it scrolls into view. One whose file is broken or gone is
    /// let go.
    fn warm_new_pictures(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.new_pictures.is_empty() {
            return;
        }
        let (column, scale, me) = (self.picture_column(), window.scale_factor(), cx.entity_id());
        self.new_pictures.retain(|(src, width)| {
            // Only a web picture not downloaded yet has no file: let go
            // (it's asked when it's drawn, as any download).
            let Some(path) = file(src) else { return false };
            match image::known(&path) {
                None => true,
                Some((_, None)) => false,
                Some((_, Some((w, _)))) => {
                    let shown = width.unwrap_or(w as f32).min(column).max(1.);
                    let drawn = if image::is_svg(&path) { (shown - 2. * SVG_PAD).max(1.) } else { shown };
                    image::preload(&path, image::cap(drawn, scale), me, cx);
                    false
                }
            }
        });
    }

    /// The widest a picture is shown: a typical column before the first
    /// one was laid out.
    pub(super) fn picture_column(&self) -> f32 {
        match self.images.column.get() {
            c if c > 0. => c,
            _ => super::READING_W,
        }
    }

    /// The sizes of these pictures came in: their rows count with their
    /// real heights. What's in the window stays where it is.
    fn sizes_came(&mut self, srcs: &HashSet<String>, cx: &mut Context<Self>) {
        crate::scroll_trace::pictures_came(srcs.len());
        cx.notify();
        if self.inline() || self.list.item_count() != self.list_blocks.len() + 2 {
            return;
        }
        let column = self.picture_column();
        let top = self.list.logical_scroll_top();
        let mut to = top;
        // Each to the point (by its bits), not to the hints' step: the row
        // doesn't change height again when it's drawn.
        let mut steps: HashMap<u32, Vec<usize>> = HashMap::new();
        let came = |b: &Block| matches!(&b.kind, BlockKind::Image { src, .. } if srcs.contains(src));
        for (i, b) in self.list_blocks.iter().enumerate().filter(|(_, b)| came(b)) {
            steps.entry(super::row_estimate(b, column).to_bits()).or_default().push(i + 1);
            // Half scrolled out at the top: what's under it stays, so it
            // grows or shrinks upwards.
            if i + 1 == top.item_ix
                && top.offset_in_item > px(0.)
                && let Some(was) = self.images.boxes.borrow().get(&b.id)
                && let BlockKind::Image { alt, .. } = &b.kind
            {
                let taller = px(super::row_estimate(b, column) - around(alt.as_deref())) - was.size.height;
                to = ListOffset { offset_in_item: (top.offset_in_item + taller).max(px(0.)), ..top };
            }
        }
        for (h, rows) in steps {
            rows.into_iter().for_each(|r| self.list.splice(r..r + 1, 1));
            let _ = self.list.clone().with_uniform_item_height(px(f32::from_bits(h)));
        }
        self.list.scroll_to(to);
        // Where the pacer left the list moved only by this: the glide
        // carries it (`pace_frame` re-bases), not an outside move.
        if self.paced_at == Some(top) {
            self.paced_at = Some(to);
        }
    }
}
