//! The breadcrumb over the note (`docs/design/breadcrumb.md`): every
//! parent kept while it can be, as Obsidian does. As the room gets
//! smaller:
//!
//! 1. it all fits: every name whole;
//! 2. names get shorter, each with its own "…", the longest first, down
//!    to about 9 letters (`MIN_NAME`); the open note's too, but not below
//!    half the strip;
//! 3. the middle goes behind one "…" button, from next to the first
//!    parent; the first parent, the direct parent and the note stay;
//! 4. the first parent goes too: `… / Parent / This note`;
//! 5. narrower than "…", 40 pt of the parent and 80 pt of the note: the
//!    note alone after "…".
//!
//! [`fit`] works it out from measured widths ([`text_width`]); the rest
//! draws it. The "…" opens a list of what it hides.

use crate::app::Workspace;
use crate::design::tooltip::Tipped;
use crate::design::{Pointer, color};
use crate::ui::TitleBarExt;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::DocId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A parent's name is shortened to this (about 9 letters), or its whole
/// length if that's less, before any parent goes behind "…".
pub const MIN_NAME: f32 = 64.;
/// Once parents go behind "…", the note may get this narrow.
pub const MIN_NOTE: f32 = 80.;
/// At the very narrowest, the direct parent this narrow.
pub const MIN_DIRECT: f32 = 40.;
/// A crumb's own padding, both sides (`px(6.)` each).
pub const PAD: f32 = 12.;
/// The gap between any two pieces of the row.
const GAP: f32 = 2.;
/// A separator's padding, both sides (`px(4.)` each).
const SEP_PAD: f32 = 8.;
/// The lock or hands-off mark after a name, and its margin.
const MARK_W: f32 = 16.;

/// A piece of the breadcrumb as drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    /// Name `i` of the chain (the note is the last), its text `w` wide;
    /// `cut` when that's less than its whole width.
    Name { i: usize, w: f32, cut: bool },
    /// The "…" button.
    More,
}

/// What shows, and what's behind "…" (indices into the chain, top first).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fit {
    pub pieces: Vec<Piece>,
    pub hidden: Vec<usize>,
}

impl Fit {
    /// The row's width, as `fit` counts it.
    #[cfg(test)]
    pub fn width(&self, sep: f32, more: f32) -> f32 {
        let m = self.pieces.len();
        let own: f32 = self.pieces.iter().map(|p| match p {
            Piece::Name { w, .. } => w + PAD,
            Piece::More => more + PAD,
        }).sum();
        own + m.saturating_sub(1) as f32 * (sep + SEP_PAD + 2. * GAP)
    }
}

/// One way to show it: the names shown, where "…" goes (if it does),
/// what it hides, and each shown name's least width.
type Try = (Vec<usize>, Option<usize>, Vec<usize>, Vec<f32>);

/// The breadcrumb for names `full` points wide (their text; the open
/// note last) in `room`: what shows, how wide. `sep` and `more` are the
/// widths of "/" and "…".
pub fn fit(full: &[f32], room: f32, sep: f32, more: f32) -> Fit {
    let Some(note) = full.len().checked_sub(1) else { return Fit::default() };
    let parents = note;
    let note_half = full[note].min(room / 2.);
    let note_low = full[note].min(MIN_NOTE);
    let name = |i: usize| full[i].min(MIN_NAME);
    // Every way to show it, the fullest first: (pieces' names, "…" after
    // the first piece or first of all, hidden, each name's least).
    let mut tries: Vec<Try> = Vec::new();
    // 1 and 2: all of it, shortened if need be.
    let all: Vec<usize> = (0..=note).collect();
    let floors = all.iter().map(|&i| if i == note { note_half } else { name(i) }).collect();
    tries.push((all, None, Vec::new(), floors));
    // 3: the middle behind "…", from next to the first parent.
    for k in 1..parents.saturating_sub(1) {
        let shown: Vec<usize> = std::iter::once(0).chain(1 + k..=note).collect();
        let floors = shown.iter().map(|&i| if i == note { note_low } else { name(i) }).collect();
        tries.push((shown, Some(1), (1..=k).collect(), floors));
    }
    // 4: only the direct parent and the note (after "…" if there's more).
    if parents >= 1 {
        let direct = parents - 1;
        let more = (parents >= 2).then_some(0);
        tries.push((vec![direct, note], more, (0..direct).collect(), vec![full[direct].min(MIN_DIRECT), note_low]));
    }
    for (shown, more_at, hidden, floors) in tries {
        let m = shown.len() + usize::from(more_at.is_some());
        let chrome = shown.len() as f32 * PAD + if more_at.is_some() { more + PAD } else { 0. } + (m - 1) as f32 * (sep + SEP_PAD + 2. * GAP);
        let wide: Vec<f32> = shown.iter().map(|&i| full[i]).collect();
        if let Some(ws) = water_fill(&wide, &floors, room - chrome) {
            let mut pieces: Vec<Piece> = shown.iter().zip(ws).map(|(&i, w)| Piece::Name { i, w, cut: w < full[i] - 0.5 }).collect();
            if let Some(at) = more_at {
                pieces.insert(at, Piece::More);
            }
            return Fit { pieces, hidden };
        }
    }
    // 5: the note alone, after "…" if it has parents, as wide as is left.
    let (pieces, hidden): (Vec<Piece>, Vec<usize>) = if parents == 0 {
        let w = full[note].min((room - PAD).max(0.));
        (vec![Piece::Name { i: note, w, cut: w < full[note] - 0.5 }], Vec::new())
    } else {
        let w = full[note].min((room - PAD - more - PAD - sep - SEP_PAD - 2. * GAP).max(0.));
        (vec![Piece::More, Piece::Name { i: note, w, cut: w < full[note] - 0.5 }], (0..parents).collect())
    };
    Fit { pieces, hidden }
}

/// Widths for names `full` wide, none below its `floor`, together at
/// most `room`: whole if they fit, else the longest shortened first (one
/// level they're all cut to). `None` when even the floors don't fit.
fn water_fill(full: &[f32], floor: &[f32], room: f32) -> Option<Vec<f32>> {
    if floor.iter().sum::<f32>() > room + 0.01 {
        return None;
    }
    if full.iter().sum::<f32>() <= room {
        return Some(full.to_vec());
    }
    let at = |level: f32| full.iter().zip(floor).map(|(f, lo)| f.min(level).max(*lo)).collect::<Vec<f32>>();
    let (mut lo, mut hi) = (0f32, full.iter().cloned().fold(0., f32::max));
    for _ in 0..40 {
        let mid = (lo + hi) / 2.;
        if at(mid).iter().sum::<f32>() <= room { lo = mid } else { hi = mid }
    }
    Some(at(lo))
}

thread_local! {
    /// Its own text system, so widths are measured while the header is
    /// built (no window there), and the widths it found.
    static MEASURE: RefCell<Option<Rc<WindowTextSystem>>> = const { RefCell::new(None) };
    static WIDTHS: RefCell<HashMap<(String, bool, u32), f32>> = RefCell::new(HashMap::new());
}

/// `text`'s width in the breadcrumb's type, measured once for each name,
/// weight and size.
pub fn text_width(text: &str, semibold: bool, size: f32, cx: &App) -> f32 {
    let key = (text.to_string(), semibold, size.to_bits());
    if let Some(w) = WIDTHS.with_borrow(|m| m.get(&key).copied()) {
        return w;
    }
    let ts = MEASURE.with_borrow_mut(|t| t.get_or_insert_with(|| Rc::new(WindowTextSystem::new(cx.text_system().clone()))).clone());
    let mut font = TextStyle::default().font();
    font.weight = if semibold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    let run = TextRun { len: text.len(), font, color: color::foreground(), background_color: None, underline: None, strikethrough: None };
    // Whole points up: laid out, each piece takes its width rounded up.
    let w = f32::from(ts.shape_line(text.to_string().into(), px(size), &[run], None).width).ceil();
    WIDTHS.with_borrow_mut(|m| {
        // Names come and go; a library's worth stays small.
        if m.len() > 4096 {
            m.clear();
        }
        m.insert(key, w);
    });
    w
}

/// A chain's titles, as the sidebar shows them.
pub fn titles(ws: &Workspace, chain: &[DocId], cx: &App) -> Vec<String> {
    chain
        .iter()
        .map(|&id| {
            ws.lib(cx)
                .get(id)
                .map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Untitled".into())
        })
        .collect()
}

/// What the breadcrumb shows now, for the room the last frame had.
pub fn layout(ws: &Workspace, chain: &[DocId], titles: &[String], cx: &App) -> Fit {
    let size = crate::design::shape::ui_text();
    let last = chain.len().saturating_sub(1);
    let full: Vec<f32> = chain
        .iter()
        .zip(titles)
        .enumerate()
        .map(|(i, (&id, t))| {
            let mark = if crate::ai_lock_ui::badge(ws, id).is_some() { MARK_W } else { 0. };
            text_width(t, i == last, size, cx) + mark
        })
        .collect();
    let small = crate::design::shape::ui_small();
    fit(&full, ws.crumb_w.get(), text_width("/", false, small, cx), text_width("\u{2026}", false, size, cx))
}

/// The breadcrumb's row: names muted, the open note bold, "/" between,
/// "…" a button for what it hides.
pub fn crumbs(ws: &Workspace, cx: &mut Context<Workspace>) -> Div {
    let chain = ws.breadcrumb(cx);
    let titles = titles(ws, &chain, cx);
    let fit = layout(ws, &chain, &titles, cx);
    let last_i = chain.len().saturating_sub(1);
    let sep = || {
        div()
            .flex_none()
            .px(px(4.))
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::muted_foreground())
            .child("/")
    };
    let mut row = div().flex().min_w_0().max_w_full().items_center().gap(px(GAP)).overflow_hidden();
    let hidden: Vec<DocId> = fit.hidden.iter().map(|&i| chain[i]).collect();
    for (n, piece) in fit.pieces.iter().enumerate() {
        if n > 0 {
            row = row.child(sep());
        }
        row = row.child(match *piece {
            Piece::More => more_button(hidden.len(), cx),
            Piece::Name { i, w, cut } => {
                let id = chain[i];
                let title = titles[i].clone();
                let is_last = i == last_i;
                let seg = div()
                    .id(("crumb", id.0 as usize))
                    .debug_selector(move || format!("crumb-{}", id.0))
                    .no_drag()
                    .flex_none()
                    .px(px(PAD / 2.))
                    .py(px(2.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .rounded(px(crate::design::shape::radius_small()))
                    .text_size(px(crate::design::shape::ui_text()))
                    // Cut: as wide as it was given, the whole name on hover.
                    .when(cut, |d| d.w(px(w + PAD)).tip_keeping_name(title.clone(), None));
                // Right-click and Control-click: the crumb's menu.
                let seg = crate::context_menu::on_row(seg, crate::sidebar::RowKey::Crumb(id), cx);
                let label = crate::ai_lock_ui::row_title(ws, id, title);
                // Tests tell a cut name by its label.
                let label = if cut { div().min_w_0().overflow_hidden().text_ellipsis().debug_selector(move || format!("crumb-cut-{}", id.0)).child(label).into_any_element() } else { label };
                if is_last {
                    seg.font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(label).into_any_element()
                } else {
                    seg.text_color(color::muted_foreground())
                        .cursor_control()
                        .hover(|d| d.bg(color::sidebar_hover()).text_color(color::foreground()))
                        .child(label)
                        .on_click(cx.listener(move |ws, _, window, cx| ws.open(id, window, cx)))
                        .into_any_element()
                }
            }
        });
    }
    let hidden_titles: Vec<String> = fit.hidden.iter().map(|&i| titles[i].clone()).collect();
    row.children(more_list(ws, &hidden, &hidden_titles, cx))
}

/// "…": a click lists what it hides.
fn more_button(count: usize, cx: &mut Context<Workspace>) -> AnyElement {
    let spoken = if count == 1 { "1 more parent".to_string() } else { format!("{count} more parents") };
    div()
        .id("crumb-more")
        .debug_selector(|| "crumb-more".into())
        .no_drag()
        .flex_none()
        .px(px(PAD / 2.))
        .py(px(2.))
        .rounded(px(crate::design::shape::radius_small()))
        .text_size(px(crate::design::shape::ui_text()))
        .text_color(color::muted_foreground())
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()).text_color(color::foreground()))
        .aria_label(spoken)
        .child("\u{2026}")
        .on_click(cx.listener(|ws, _, window, cx| {
            ws.crumb_more = Some(window.mouse_position());
            cx.notify();
        }))
        .into_any_element()
}

/// The list "…" opened: the hidden parents from the top down, each a step
/// further in. A click opens one; the right-click menu works there too.
fn more_list(ws: &Workspace, hidden: &[DocId], titles: &[String], cx: &mut Context<Workspace>) -> Option<AnyElement> {
    use crate::design::menu::{EDGE, MenuItem, Popover};
    let at = ws.crumb_more?;
    if hidden.is_empty() {
        return None;
    }
    let rows = hidden.iter().zip(titles).enumerate().map(|(depth, (&id, title))| {
        let item = MenuItem::new(("crumb-more-item", id.0 as usize), title.clone())
            .indent(depth)
            .when_some(lock_icon(ws, id), |m, i| m.icon(i))
            .on_click(cx.listener(move |ws, _, window, cx| {
                ws.crumb_more = None;
                ws.open(id, window, cx);
                cx.notify();
            }));
        let row = div().id(("crumb-more-row", id.0 as usize)).debug_selector(move || format!("crumb-more-{}", id.0)).child(item);
        crate::context_menu::on_row(row, crate::sidebar::RowKey::Crumb(id), cx).into_any_element()
    });
    let menu = Popover::new("crumb-more-menu")
        .on_dismiss(cx.listener(|ws, _: &(), _, cx| {
            ws.crumb_more = None;
            cx.notify();
        }))
        .children(rows);
    Some(deferred(anchored().position(point(at.x, at.y + px(14.))).snap_to_window_with_margin(px(EDGE)).child(menu)).with_priority(2).into_any_element())
}

/// The mark the sidebar puts after a locked or hands-off note, as the
/// list row's icon.
fn lock_icon(ws: &Workspace, id: DocId) -> Option<&'static str> {
    crate::ai_lock_ui::badge(ws, id)?;
    Some(if crate::quiz::locked(id) { "lock" } else { "pencil-off" })
}

#[cfg(test)]
#[path = "breadcrumb_tests.rs"]
mod tests;
