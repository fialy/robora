//! A doc row dragged in the sidebar (its tree or Pinned) or in the subtree
//! panel: one drag for both, so a row picked up in either drops in either.
//! A press arms it; past `DRAG_THRESHOLD` it lifts. Each frame finds the
//! drop under the pointer (`project_drag`, on core's `tree_drop`), scrolls
//! a list whose edge the pointer is near, and opens a folded row rested on
//! for `DWELL`. The line or wash and the dragged row's ghost are drawn over
//! everything (`drag_overlay`); the release commits through
//! `Workspace::move_doc_to`.
//!
//! The panels give their measured areas (`Zones`) and their lists' scroll
//! handles; a release outside both cancels, as Escape does.
//!
//! The editor takes the same drag (windows-tabs-splits.md, "drag a note
//! into the editor"): over a pane it opens the note there, in a new tab,
//! or in a new split on the edge it's let go near (`panes::edge_side`);
//! over the tab bar, as a tab at that spot. Those never move the note.

use crate::app::Workspace;
use crate::design::{alpha, color, icon};
use crate::sidebar::{CHEVRON_BOX, GROUP_GAP, ICON_GAP, INDENT_UNIT, PITCH, ROW_GAP, ROW_H, ROW_ICON, ROW_PAD, ROW_R, SB_X, Slot, TEXT};

/// A panel's row geometry: inset from its sides, padding before the
/// chevron, corner radius.
fn geometry(panel: Slot) -> (f32, f32, f32) {
    match panel {
        Slot::Subtree => (crate::subtree::ROW_X, crate::subtree::ROW_PAD, crate::subtree::ROW_R),
        Slot::Tree | Slot::Pinned => (SB_X, ROW_PAD, ROW_R),
    }
}
use gpui::*;
use learning_skills_core::DocId;
use learning_skills_core::tree_drop::{self, DropAt, Hit, Landing, Mark, Row};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How far a pressed row must travel before it drags: a press that moves
/// less is a click.
const DRAG_THRESHOLD: f32 = 4.;
/// How far the editor's drop wash sits inside the pane or tab bar.
const EDITOR_WASH_INSET: f32 = 4.;
/// How long a dragged row rests on a folded note before it opens (Quiet's
/// `DWELL`).
const DWELL: Duration = Duration::from_millis(450);
/// The band at a list's top and bottom edge that scrolls it, and its
/// fastest speed per frame (at the very edge).
const SCROLL_EDGE: f32 = 32.;
const SCROLL_MAX: f32 = 14.;
/// The drop line, and the dot at its left end.
const LINE_W: f32 = 2.;
const LINE_DOT: f32 = 6.;
/// The dragged row's title under the pointer.
const GHOST_OPACITY: f32 = 0.9;
/// Where the ghost sits from the pointer, so it doesn't hide the line.
const GHOST_DX: f32 = 12.;
const GHOST_MAX_W: f32 = 220.;

/// A press on a doc row, and the drag it becomes once it moves past
/// `DRAG_THRESHOLD`. Held on `Workspace::row_drag` from the press until the
/// release (or Escape).
#[derive(Debug, Clone)]
pub struct RowDrag {
    pub id: DocId,
    /// The list it was picked up from.
    pub from: Slot,
    /// Where the press was, and where the pointer is now (window coords).
    pub press: Point<Pixels>,
    pub pos: Point<Pixels>,
    /// The row's depth when picked up: sideways travel from `press` asks
    /// for a depth relative to it in the same list (a pinned row: 0).
    pub start_depth: usize,
    /// Past the threshold. Until then the press is still a click.
    pub started: bool,
    /// Where a release now would land; `None`: nowhere (it would cancel).
    pub at: Option<DragTarget>,
    /// The folded note the pointer rests on, and since when (`DWELL`).
    pub hover_since: Option<(DocId, Instant)>,
}

/// A drop: among a panel's rows (`Slot::Tree` or `Slot::Subtree`, with how
/// it shows), onto the subtree panel's header (into its root, last), or
/// into Pinned at an index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragTarget {
    Rows { panel: Slot, hit: Hit },
    Header(DocId),
    Pin(usize),
    /// Open it in pane `pane`: in a new tab, or (`split`) in a new pane on
    /// that side of it.
    Pane { pane: crate::app::panes::PaneId, split: Option<crate::app::panes::Side> },
    /// Open it as a tab in pane `pane`'s tab bar, at gap `at` (0 to the
    /// tab count).
    TabAt { pane: crate::app::panes::PaneId, at: usize },
    /// The AI panel: a chip for it, as Ask About This Note makes.
    Ai,
}

type Area = Rc<Cell<Option<Bounds<Pixels>>>>;
/// Each pane's bounds as last painted.
type PaneAreas = Rc<std::cell::RefCell<Vec<(crate::app::panes::PaneId, Bounds<Pixels>)>>>;

/// Where the panels were last painted, each measured as it paints
/// (`measure`); cleared each frame, so a closed panel has none.
#[derive(Default, Clone)]
pub struct Zones {
    /// The sidebar's Notes tab: Pinned, the tree, "New note".
    pub notes: Area,
    pub pinned: Area,
    /// The subtree panel, and its header (the root's own drop).
    pub subtree: Area,
    pub subtree_header: Area,
    /// The editor's panes, and each pane's tab bar (with one pane, the
    /// title bar's tab area, under that pane's id).
    pub panes: PaneAreas,
    pub tab_bars: PaneAreas,
    /// The AI panel, which takes a note (or a file) dropped on it.
    pub ai: Area,
}

impl Zones {
    pub fn clear(&self) {
        for a in [&self.notes, &self.pinned, &self.subtree, &self.subtree_header, &self.ai] {
            a.set(None);
        }
        self.panes.borrow_mut().clear();
        self.tab_bars.borrow_mut().clear();
    }
    fn over(&self, pos: Point<Pixels>) -> bool {
        [&self.notes, &self.subtree, &self.ai].iter().any(|a| a.get().is_some_and(|b| b.contains(&pos)))
            || self.panes.borrow().iter().any(|(_, b)| b.contains(&pos))
            || self.tab_bars.borrow().iter().any(|(_, b)| b.contains(&pos))
    }

    /// The tab bar under `pos`: its pane, and its bounds.
    pub(crate) fn tab_bar_at(&self, pos: Point<Pixels>) -> Option<(crate::app::panes::PaneId, Bounds<Pixels>)> {
        self.tab_bars.borrow().iter().copied().find(|(_, b)| b.contains(&pos))
    }

    /// The pane under `pos`, and its bounds.
    fn pane_at(&self, pos: Point<Pixels>) -> Option<(crate::app::panes::PaneId, Bounds<Pixels>)> {
        self.panes.borrow().iter().copied().find(|(_, b)| b.contains(&pos))
    }
}

/// Records its parent's bounds into `area` as it paints: put it last in a
/// `.relative()` element.
pub(crate) fn measure(area: &Area) -> impl IntoElement {
    let area = area.clone();
    canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {}).absolute().inset_0()
}

/// A panel that rows drag in: the pointer's moves over it, and the release
/// (over it: drop; elsewhere: cancel, unless another panel takes it).
pub(crate) fn track(el: Stateful<Div>, cx: &mut Context<Workspace>) -> Stateful<Div> {
    el.on_mouse_move(cx.listener(|ws, ev: &MouseMoveEvent, window, cx| ws.row_drag_moved(ev, window, cx)))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, ev: &MouseUpEvent, window, cx| {
                if let Some(d) = ws.row_drag.as_mut() {
                    d.pos = ev.position;
                }
                ws.finish_row_drag(true, window, cx)
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|ws, ev: &MouseUpEvent, window, cx| {
                // Over the other panel: its own mouse-up drops it there.
                if !ws.drop_zones.over(ev.position) {
                    ws.finish_row_drag(false, window, cx);
                }
            }),
        )
}

/// A panel's rows, as the drop math reads them.
struct Panel {
    scroll: ScrollHandle,
    rows: Vec<Row>,
    root: Option<DocId>,
}

fn panel(ws: &Workspace, slot: Slot, cx: &App) -> Option<Panel> {
    match slot {
        Slot::Subtree => {
            let root = ws.current?;
            Some(Panel {
                scroll: ws.subtree_list_scroll.0.borrow().base_handle.clone(),
                rows: crate::subtree::flat_descendants(ws.lib(cx), &ws.sh(cx).subtree_collapsed, root),
                root: Some(root),
            })
        }
        Slot::Tree | Slot::Pinned => Some(Panel {
            scroll: ws.sidebar_list_scroll.0.borrow().base_handle.clone(),
            rows: crate::sidebar::flat_rows(ws, cx),
            root: None,
        }),
    }
}

fn scroll_of(ws: &Workspace, slot: Slot) -> ScrollHandle {
    match slot {
        Slot::Subtree => ws.subtree_list_scroll.0.borrow().base_handle.clone(),
        Slot::Tree | Slot::Pinned => ws.sidebar_list_scroll.0.borrow().base_handle.clone(),
    }
}

/// Scroll `scroll` when `pos` is near its top or bottom edge: faster the
/// nearer; past the bottom (over "New note") at full speed, so the end of
/// a long list is in reach.
fn edge_scroll(scroll: &ScrollHandle, pos: Point<Pixels>, window: &mut Window) {
    let list = scroll.bounds();
    let (x, y) = (f32::from(pos.x), f32::from(pos.y));
    let (top, bottom) = (f32::from(list.top()), f32::from(list.bottom()));
    if x < f32::from(list.left()) || x > f32::from(list.right()) {
        return;
    }
    let near = if y >= top && y < top + SCROLL_EDGE {
        -(1. - (y - top) / SCROLL_EDGE)
    } else if y > bottom - SCROLL_EDGE && y < bottom + SCROLL_EDGE {
        ((y - (bottom - SCROLL_EDGE)) / SCROLL_EDGE).min(1.)
    } else {
        return;
    };
    let off = scroll.offset();
    let max = f32::from(scroll.max_offset().y);
    let to = (f32::from(off.y) - near * SCROLL_MAX).clamp(-max, 0.);
    if to != f32::from(off.y) {
        scroll.set_offset(point(off.x, px(to)));
        window.request_animation_frame();
    }
}

/// Each frame of a drag (from `Workspace::render`, and at the release): the
/// edge scroll, the drop under the pointer, a folded row opened after
/// `DWELL`. Per frame, not per move, so a list scrolling under a still
/// pointer keeps the target right.
pub(crate) fn project_drag(ws: &mut Workspace, window: &mut Window, cx: &mut App) {
    let Some(d) = ws.row_drag.as_ref().filter(|d| d.started) else { return };
    let (id, from, pos, press, start_depth) = (d.id, d.from, d.pos, d.press, d.start_depth);
    let zones = ws.drop_zones.clone();
    let inside = |a: &Area| a.get().is_some_and(|b| b.contains(&pos));
    let over = if inside(&zones.notes) {
        Some(Slot::Tree)
    } else if inside(&zones.subtree) {
        Some(Slot::Subtree)
    } else {
        None
    };
    let (x, y) = (f32::from(pos.x), f32::from(pos.y));
    if over.is_none() && inside(&zones.ai) {
        if let Some(d) = ws.row_drag.as_mut() {
            d.at = Some(DragTarget::Ai);
            d.hover_since = None;
        }
        return;
    }
    if over.is_none() {
        // Over the editor: where it would open. Never a tree move.
        let at = editor_target(ws, &zones, pos);
        if let Some(d) = ws.row_drag.as_mut() {
            d.at = at;
            d.hover_since = None;
        }
        return;
    }
    let at = over.and_then(|slot| {
        let p = panel(ws, slot, cx)?;
        edge_scroll(&p.scroll, pos, window);
        let list = p.scroll.bounds();
        if slot == Slot::Tree
            && let Some(b) = zones.pinned.get()
            && y >= f32::from(b.top()) - PITCH / 2.
            && y <= f32::from(b.bottom()) + GROUP_GAP
        {
            let pinned = crate::sidebar::shown_pinned(ws, cx);
            let i = ((y - f32::from(b.top())) / PITCH).round().clamp(0., pinned.len() as f32) as usize;
            // Right before or after where it's pinned already: where it is.
            let stays = pinned.iter().position(|&p| p == id).is_some_and(|c| i == c || i == c + 1);
            return (!stays).then_some(DragTarget::Pin(i));
        }
        if slot == Slot::Subtree
            && let (Some(root), Some(h)) = (p.root, zones.subtree_header.get())
            && h.contains(&pos)
        {
            let ok = matches!(tree_drop::resolve(ws.lib(cx), id, DropAt::Into(root)), Landing::Move { .. });
            return ok.then_some(DragTarget::Header(root));
        }
        if y < f32::from(list.top()) {
            return None;
        }
        let in_list = y - f32::from(list.top()) - f32::from(p.scroll.offset().y);
        // In the list it came from, sideways travel asks for a depth
        // relative to the row's own (a pinned row's: the top level); in the
        // other panel, the pointer's x does.
        let same = (from == Slot::Subtree) == (slot == Slot::Subtree);
        let desired = if same {
            let start = if from == Slot::Pinned { 0 } else { start_depth };
            (start as f32 + (x - f32::from(press.x)) / INDENT_UNIT).round()
        } else {
            let (inset, pad, _) = geometry(slot);
            ((x - f32::from(list.left()) - inset - pad - CHEVRON_BOX) / INDENT_UNIT).floor()
        }
        .max(0.) as usize;
        let hit = tree_drop::hit(&p.rows, in_list, PITCH, desired, p.root);
        matches!(tree_drop::resolve(ws.lib(cx), id, hit.at), Landing::Move { .. })
            .then_some(DragTarget::Rows { panel: slot, hit })
    });

    // A folded note with children under the pointer opens after `DWELL`,
    // in the fold set of the panel it shows in.
    let folded = match at {
        Some(DragTarget::Rows { panel, hit: Hit { at: DropAt::Into(t), mark: Mark::Row(_) } })
            if !ws.lib(cx).children(t).is_empty() =>
        {
            let set = if panel == Slot::Subtree { &ws.sh(cx).subtree_collapsed } else { &ws.sh(cx).collapsed };
            set.contains(&t).then_some((panel, t))
        }
        _ => None,
    };
    let since = ws.row_drag.as_ref().and_then(|d| d.hover_since);
    let hover_since = match (folded, since) {
        (Some((panel, t)), Some((h, when))) if h == t => {
            if when.elapsed() >= DWELL {
                if panel == Slot::Subtree {
                    ws.shared.update(cx, |s, cx| { cx.notify(); s.subtree_collapsed.remove(&t) });
                    ws.persist_subtree_collapsed(cx);
                } else {
                    ws.shared.update(cx, |s, cx| { cx.notify(); s.collapsed.remove(&t) });
                    ws.persist_collapsed(cx);
                }
                None
            } else {
                window.request_animation_frame();
                Some((h, when))
            }
        }
        (Some((_, t)), _) => {
            window.request_animation_frame();
            Some((t, Instant::now()))
        }
        (None, _) => None,
    };
    if let Some(d) = ws.row_drag.as_mut() {
        d.at = at;
        d.hover_since = hover_since;
    }
}

/// A tab bar `bar` wide as drawn for `pane`: the strip's left edge (window
/// x), how far it's scrolled, each tab's width, and the count.
fn tab_strip(ws: &Workspace, pane: crate::app::panes::PaneId, bar: Bounds<Pixels>) -> (f32, f32, f32, usize) {
    let (n, strip_w, scrolled) = ws.tab_strip_of(pane);
    let (w, _) = crate::tabs::widths(n, crate::tabs::strip_avail(strip_w));
    let left = f32::from(bar.left()) + crate::app::TAB_AREA_PAD;
    (left, scrolled, w, n)
}

/// A drop at `pos` on `pane`'s tab bar `bar`: the gap it goes in.
pub(crate) fn tab_gap_at(ws: &Workspace, pane: crate::app::panes::PaneId, bar: Bounds<Pixels>, pos: Point<Pixels>) -> usize {
    let (left, scrolled, w, n) = tab_strip(ws, pane, bar);
    crate::tabs::drop_index(f32::from(pos.x) - left + scrolled, n, w)
}

/// Where `pane`'s tab bar was last drawn: the title bar's area, or its own
/// row (`measure` for the panes).
pub(crate) fn measure_tab_bar(zones: &Zones, pane: crate::app::panes::PaneId) -> impl IntoElement {
    let bars = zones.tab_bars.clone();
    canvas(move |b, _, _| bars.borrow_mut().push((pane, b)), |_, _, _, _| {}).absolute().inset_0()
}

/// Over the tab bar: the gap nearest the pointer. Over a pane: its outer
/// quarter on either side splits; the rest opens a tab.
fn editor_target(ws: &Workspace, zones: &Zones, pos: Point<Pixels>) -> Option<DragTarget> {
    if let Some((pane, bar)) = zones.tab_bar_at(pos) {
        return Some(DragTarget::TabAt { pane, at: tab_gap_at(ws, pane, bar, pos) });
    }
    let (pane, b) = zones.pane_at(pos)?;
    let split = crate::app::panes::edge_side(f32::from(pos.x), f32::from(b.left()), f32::from(b.size.width));
    Some(DragTarget::Pane { pane, split })
}

/// Where a drag over the editor would go: the pane it would open in, or
/// the half a new split would take (a wash), or the gap in a tab row (an
/// upright bar). `selector`: for tests.
fn editor_mark(ws: &Workspace, at: DragTarget, selector: Option<&'static str>) -> Option<AnyElement> {
    let float = |at: Point<Pixels>, el: Div| {
        let el = match selector {
            Some(s) => el.debug_selector(move || s.into()),
            None => el,
        };
        deferred(anchored().position(at).child(el)).with_priority(1).into_any_element()
    };
    match at {
        DragTarget::Pane { pane, split } => {
            use crate::app::panes::Side;
            let b = ws.drop_zones.panes.borrow().iter().find(|(p, _)| *p == pane).map(|(_, b)| *b)?;
            let half = size(b.size.width / 2., b.size.height);
            let area = match split {
                None => b,
                Some(Side::Left) => Bounds::new(b.origin, half),
                Some(Side::Right) => Bounds::new(point(b.left() + half.width, b.top()), half),
            };
            let area = area.dilate(px(-EDITOR_WASH_INSET));
            Some(float(
                area.origin,
                div()
                    .w(area.size.width)
                    .h(area.size.height)
                    .rounded(px(ROW_R))
                    .bg(color::sidebar_drop_slot())
                    .border_1()
                    .border_color(alpha(color::primary(), 0.5)),
            ))
        }
        DragTarget::TabAt { pane, at: i } => {
            let bar = ws.drop_zones.tab_bars.borrow().iter().find(|(p, _)| *p == pane).map(|(_, b)| *b)?;
            let (left, scrolled, w, _) = tab_strip(ws, pane, bar);
            let x = left - scrolled + crate::tabs::tab_x(i, w) - crate::tabs::TAB_GAP / 2.;
            let h = bar.size.height - px(2. * EDITOR_WASH_INSET);
            Some(float(
                point(px(x - LINE_W / 2.), bar.top() + px(EDITOR_WASH_INSET)),
                div().w(px(LINE_W)).h(h).rounded_full().bg(color::primary()),
            ))
        }
        _ => None,
    }
}

/// Where a dragged tab would go at `pos`, as its drop would do it: none
/// over its own pane's middle, or its only tab over its own pane's edge.
pub(crate) fn tab_drag_target(ws: &Workspace, d: &crate::app::TabDrag, pos: Point<Pixels>) -> Option<DragTarget> {
    if ws.drop_zones.ai.get().is_some_and(|b| b.contains(&pos)) {
        return Some(DragTarget::Ai);
    }
    let t = editor_target(ws, &ws.drop_zones, pos)?;
    match t {
        DragTarget::Pane { pane, split: None } if pane == d.pane => None,
        DragTarget::Pane { pane, split: Some(_) } if pane == d.pane && ws.tab_strip_of(pane).0 <= 1 => None,
        t => Some(t),
    }
}

/// Whether a drop on the AI panel now would take something: a dragged
/// note row or tab over it, or files from the Finder (`files_over_ai`,
/// only while that drag lasts).
pub(crate) fn ai_drop_shown(ws: &Workspace, cx: &App) -> bool {
    let row = ws.row_drag.as_ref().is_some_and(|d| d.started && d.at == Some(DragTarget::Ai));
    let drag = cx.has_active_drag() && (ws.tab_drop == Some(DragTarget::Ai) || ws.files_over_ai);
    row || drag
}

/// While a tab drags: where it would go (a gap bar or a wash).
pub(crate) fn tab_drag_overlay(ws: &Workspace, cx: &App) -> Option<AnyElement> {
    if !cx.has_active_drag() {
        return None;
    }
    editor_mark(ws, ws.tab_drop?, Some("tab-drop-mark"))
}

/// While a row drags: the drop line (or the wash on the row or header it
/// would go into) and the dragged row's ghost under the pointer, in window
/// coordinates from the panels' measured bounds and scroll. Drawn at the
/// window's level, so either panel's clipping can't touch them.
pub(crate) fn drag_overlay(ws: &Workspace, cx: &App) -> Vec<AnyElement> {
    let Some(d) = ws.row_drag.as_ref().filter(|d| d.started) else { return Vec::new() };
    let mut out = Vec::new();
    let float = |at: Point<Pixels>, el: Div| deferred(anchored().position(at).child(el)).with_priority(1).into_any_element();
    let wash = |b: Bounds<Pixels>, radius: f32| {
        float(
            b.origin,
            div()
                .w(b.size.width)
                .h(b.size.height)
                .rounded(px(radius))
                .bg(color::sidebar_drop_slot())
                .border_1()
                .border_color(alpha(color::primary(), 0.5)),
        )
    };
    // The line from the icon column of a row at `depth`, to the row's end.
    let line = |row_x: Pixels, row_w: Pixels, gap_y: Pixels, depth: usize, pad: f32| {
        let x = row_x + px(pad + depth as f32 * INDENT_UNIT + CHEVRON_BOX);
        let w = (row_x + row_w - x).max(px(LINE_DOT));
        let dot = div()
            .flex_none()
            .size(px(LINE_DOT))
            .rounded_full()
            .border(px(LINE_W))
            .border_color(color::primary())
            .bg(color::background());
        let bar = div().flex_1().h(px(LINE_W)).bg(color::primary());
        float(
            point(x - px(LINE_DOT / 2.), gap_y - px(LINE_DOT / 2.)),
            div().w(w).h(px(LINE_DOT)).flex().items_center().child(dot).child(bar),
        )
    };
    match d.at {
        Some(DragTarget::Rows { panel, hit }) => {
            let scroll = scroll_of(ws, panel);
            let list = scroll.bounds();
            let (inset, pad, radius) = geometry(panel);
            let row_x = list.left() + px(inset);
            let row_w = list.size.width - px(2. * inset);
            let rows_top = list.top() + scroll.offset().y;
            // On screen only: the list clips its rows.
            let shown = |y: Pixels| y >= list.top() - px(LINE_DOT) && y <= list.bottom() + px(LINE_DOT);
            match hit.mark {
                Mark::Line { gap, depth } => {
                    // Centred on the 1pt gap between the rows.
                    let y = rows_top + px(gap as f32 * PITCH - ROW_GAP / 2.);
                    if shown(y) {
                        out.push(line(row_x, row_w, y, depth, pad));
                    }
                }
                Mark::Row(i) => {
                    let y = rows_top + px(i as f32 * PITCH);
                    if shown(y) && shown(y + px(ROW_H)) {
                        out.push(wash(Bounds::new(point(row_x, y), size(row_w, px(ROW_H))), radius));
                    }
                }
            }
        }
        Some(DragTarget::Header(_)) => {
            if let Some(b) = ws.drop_zones.subtree_header.get() {
                out.push(wash(b, crate::subtree::ROW_R));
            }
        }
        Some(DragTarget::Pin(i)) => {
            if let Some(b) = ws.drop_zones.pinned.get() {
                let row_x = b.left() + px(SB_X);
                out.push(line(row_x, b.size.width - px(2. * SB_X), b.top() + px(i as f32 * PITCH - ROW_GAP / 2.), 0, ROW_PAD));
            }
        }
        Some(t @ (DragTarget::Pane { .. } | DragTarget::TabAt { .. })) => out.extend(editor_mark(ws, t, Some("row-drop-mark"))),
        // The panel draws its own wash (`ai_drop_shown`).
        Some(DragTarget::Ai) | None => {}
    }
    let title = ws
        .lib(cx)
        .get(d.id)
        .map(|doc| learning_skills_core::format::markdown::strip_markdown(&doc.title.text))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Untitled".into());
    out.push(
        deferred(
            anchored().position(point(d.pos.x + px(GHOST_DX), d.pos.y - px(ROW_H / 2.))).child(
                div()
                    .h(px(ROW_H))
                    .max_w(px(GHOST_MAX_W))
                    .px(px(ROW_PAD + 4.))
                    .flex()
                    .items_center()
                    .gap(px(ICON_GAP))
                    .rounded(px(ROW_R))
                    .bg(color::popover())
                    .shadow(crate::design::shadow::dialog())
                    .opacity(GHOST_OPACITY)
                    .text_size(px(TEXT))
                    .text_color(color::sidebar_text_on())
                    .child(icon("file-text", ROW_ICON, color::sidebar_text()))
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title)),
            ),
        )
        .with_priority(2)
        .into_any_element(),
    );
    out
}

impl Workspace {
    /// A press on a doc row arms a drag; it lifts once the pointer moves.
    /// Not while a rename or a row menu is open: the press is theirs.
    pub(crate) fn arm_row_drag(&mut self, id: DocId, from: Slot, at: Point<Pixels>, depth: usize) {
        if self.renaming.is_some() || self.row_menu.is_some() {
            return;
        }
        self.row_drag = Some(RowDrag {
            id,
            from,
            press: at,
            pos: at,
            start_depth: depth,
            started: false,
            at: None,
            hover_since: None,
        });
    }

    /// The pointer moved over a panel: a pressed row lifts once it has
    /// moved `DRAG_THRESHOLD`, and a drag follows it.
    pub fn row_drag_moved(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.row_drag.is_none() {
            return;
        }
        // Released outside the window: no mouse-up came here.
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_row_drag(false, window, cx);
            return;
        }
        let Some(d) = self.row_drag.as_mut() else { return };
        d.pos = ev.position;
        if !d.started {
            let moved = ev.position - d.press;
            let (dx, dy) = (f32::from(moved.x), f32::from(moved.y));
            if (dx * dx + dy * dy).sqrt() <= DRAG_THRESHOLD {
                return;
            }
            d.started = true;
            // No row is hovered while it drags (their titles stay whole).
            self.sidebar_hovered = None;
            self.row_menu = None;
            // The keys, for Escape (`Workspace`'s root handles it).
            window.focus(&self.row_drag_focus, cx);
        }
        cx.notify();
    }

    /// The press or drag ends: a drag drops where its target shows (`drop`)
    /// or cancels; a press that never moved was a click, which the row
    /// handles itself.
    pub fn finish_row_drag(&mut self, drop: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The target where it's let go, not as of the last frame: a quick
        // flick can move and release between two frames.
        if drop {
            project_drag(self, window, cx);
        }
        let Some(d) = self.row_drag.take() else { return };
        if !d.started {
            return;
        }
        if self.row_drag_focus.is_focused(window) {
            self.refocus_editor(window, cx);
        }
        if drop {
            match d.at {
                Some(DragTarget::Rows { panel, hit }) => {
                    self.move_doc_to(d.id, hit.at, panel, cx);
                }
                Some(DragTarget::Header(root)) => {
                    self.move_doc_to(d.id, DropAt::Into(root), Slot::Subtree, cx);
                }
                Some(DragTarget::Pin(i)) => self.pin_at(d.id, i, cx),
                Some(DragTarget::Pane { pane, split }) => {
                    if pane != self.panes.focused {
                        self.focus_pane(pane, window, cx);
                    }
                    match split {
                        Some(side) => self.split_with(d.id, side, window, cx),
                        None => self.open_in_new_tab(d.id, false, window, cx),
                    }
                }
                Some(DragTarget::TabAt { pane, at }) => {
                    if pane != self.panes.focused {
                        self.focus_pane(pane, window, cx);
                    }
                    self.open_tab_at(d.id, at, window, cx)
                }
                // Refused (a locked note) as Ask About This Note is.
                Some(DragTarget::Ai) => self.ask_about(d.id, window, cx),
                // Nowhere it can go: nothing moves.
                None => {}
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "ai_drop_tests.rs"]
mod ai_drop_tests;
