//! Scroll containers that keep to one axis, and the overlay scrollbar.
//!
//! **One axis.** In GPUI every container under the mouse takes the same
//! wheel event, and one that scrolls on one axis turns movement on the
//! other into its own. So a sideways swipe over a table in the AI panel
//! moved the panel too, and a vertical wheel moved the table. Kept to one
//! axis each, the table takes the sideways part and the panel the vertical
//! part.
//!
//! **The scrollbar** ([`bar`]) is drawn as macOS's overlay scrollbars are:
//! a thin rounded thumb, no track and no arrows, shown while the content
//! scrolls or the pointer is over its strip, faded out after a second.
//! Dragging the thumb scrolls. It's added as a sibling after the scroll
//! area and draws itself over that area's viewport, so the area's layout
//! doesn't change.
//!
//! **Sideways** ([`bar_x`]), for a table or code block wider than the
//! note: the same thumb along the bottom edge, a click in its strip
//! beside the thumb scrolls a page, and (with [`Scrollbar::fade`]) a soft
//! fade at a cut side while there's more past it.

use crate::design::{alpha, color};
use gpui::{
    App, Axis, Bounds, DispatchPhase, Edges, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    LayoutId, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, StatefulInteractiveElement,
    Style, UniformListScrollHandle, Window, fill, linear_color_stop, linear_gradient, point, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Scrolls up and down only (the AI panel).
pub fn vertical<E: StatefulInteractiveElement>(e: E) -> E {
    e.overflow_y_scroll().restrict_scroll_to_axis()
}

/// Scrolls sideways only (a wide table or code block).
pub fn sideways<E: StatefulInteractiveElement>(e: E) -> E {
    e.overflow_x_scroll().restrict_scroll_to_axis()
}

// ---- the overlay scrollbar ----

/// The thumb's width, and its distance from the edge and the ends.
pub const THUMB_W: f32 = 6.;
pub const EDGE: f32 = 3.;
/// The shortest thumb: still easy to grab in a very long note.
pub const MIN_THUMB: f32 = 24.;
/// The strip along the edge where the pointer shows the bar.
const STRIP_W: f32 = 12.;
/// Shown this long after the last scroll, then faded out over `motion::settle()`.
const SHOW: Duration = Duration::from_millis(1000);
const OPACITY: f32 = 0.5;
/// The soft fade at a sideways bar's cut side.
pub const FADE_W: f32 = 24.;

/// The thumb for a viewport `viewport` high over `content`, scrolled
/// `offset` down: its top (from the viewport's top) and height. `None`
/// when everything fits.
pub fn thumb(viewport: f32, content: f32, offset: f32) -> Option<(f32, f32)> {
    thumb_along(viewport, viewport, content, offset)
}

/// `thumb`, along a track `track` long (the viewport less the bar's
/// insets) for a viewport `view` long.
fn thumb_along(track: f32, view: f32, content: f32, offset: f32) -> Option<(f32, f32)> {
    let max = content - view;
    if max < 0.5 || track <= 2. * EDGE {
        return None;
    }
    let track = track - 2. * EDGE;
    let h = (track * view / content).max(MIN_THUMB).min(track);
    let at = (offset / max).clamp(0., 1.);
    Some((EDGE + (track - h) * at, h))
}

/// The viewport `view` less `inset` on each side.
fn inset_by(view: Bounds<Pixels>, inset: Edges<f32>) -> Bounds<Pixels> {
    let w = (f32::from(view.size.width) - inset.left - inset.right).max(0.);
    let h = (f32::from(view.size.height) - inset.top - inset.bottom).max(0.);
    Bounds::new(point(view.left() + px(inset.left), view.top() + px(inset.top)), size(px(w), px(h)))
}

/// The thumb in the window: along the right edge (`Axis::Vertical`) or
/// the bottom (`Axis::Horizontal`) of `view` less `inset`, for `content`
/// scrolled `offset` along that axis. `None` when everything fits.
pub fn thumb_bounds(axis: Axis, view: Bounds<Pixels>, inset: Edges<f32>, content: f32, offset: f32) -> Option<Bounds<Pixels>> {
    let area = inset_by(view, inset);
    match axis {
        Axis::Vertical => {
            let (top, h) = thumb_along(f32::from(area.size.height), f32::from(view.size.height), content, offset)?;
            Some(Bounds::new(point(area.right() - px(EDGE + THUMB_W), area.top() + px(top)), size(px(THUMB_W), px(h))))
        }
        Axis::Horizontal => {
            let (left, w) = thumb_along(f32::from(area.size.width), f32::from(view.size.width), content, offset)?;
            Some(Bounds::new(point(area.left() + px(left), area.bottom() - px(EDGE + THUMB_W)), size(px(w), px(THUMB_W))))
        }
    }
}

/// A click in the strip beside the thumb: a page (the viewport's length)
/// on or back, as macOS does, not past either end.
pub fn page_offset(view: f32, content: f32, offset: f32, forward: bool) -> f32 {
    let max = (content - view).max(0.);
    (if forward { offset + view } else { offset - view }).clamp(0., max)
}

/// Whether there's more to the left and to the right, scrolled `offset`
/// of `max`: where the fades show.
pub fn fades(offset: f32, max: f32) -> (bool, bool) {
    (offset > 0.5, offset < max - 0.5)
}

/// The offset after dragging the thumb `dy` points from where it was at
/// `start`: the thumb's travel spans the whole content, so a point of
/// drag is `content ÷ track` points of content (more when the thumb is at
/// its smallest).
pub fn drag_offset(viewport: f32, content: f32, start: f32, dy: f32) -> f32 {
    drag_along(viewport, viewport, content, start, dy)
}

/// `drag_offset`, along a track `track` long.
fn drag_along(track: f32, viewport: f32, content: f32, start: f32, dy: f32) -> f32 {
    let max = (content - viewport).max(0.);
    let Some((_, h)) = thumb_along(track, viewport, content, start) else { return start };
    let travel = track - 2. * EDGE - h;
    if travel <= 0. {
        return start;
    }
    (start + dy * max / travel).clamp(0., max)
}

/// What a bar scrolls: a `div`'s handle, a `uniform_list`'s, or a `list()`.
#[derive(Clone)]
pub enum Source {
    Div(ScrollHandle),
    Uniform(UniformListScrollHandle),
    List(ListState),
}

impl From<ScrollHandle> for Source {
    fn from(h: ScrollHandle) -> Self {
        Source::Div(h)
    }
}

impl From<UniformListScrollHandle> for Source {
    fn from(h: UniformListScrollHandle) -> Self {
        Source::Uniform(h)
    }
}

impl From<ListState> for Source {
    fn from(l: ListState) -> Self {
        Source::List(l)
    }
}

impl Source {
    fn div_handle(&self) -> Option<ScrollHandle> {
        match self {
            Source::Div(h) => Some(h.clone()),
            Source::Uniform(u) => Some(u.0.borrow().base_handle.clone()),
            Source::List(_) => None,
        }
    }

    /// The viewport, how far it's scrolled along `axis`, and how far it
    /// can be. A `list()` scrolls only up and down.
    fn metrics(&self, axis: Axis) -> (Bounds<Pixels>, f32, f32) {
        let along = |p: Point<Pixels>| f32::from(if axis == Axis::Horizontal { p.x } else { p.y });
        match (self, self.div_handle()) {
            (Source::List(l), _) if axis == Axis::Vertical => (
                l.viewport_bounds(),
                -f32::from(l.scroll_px_offset_for_scrollbar().y),
                f32::from(l.max_offset_for_scrollbar().y),
            ),
            (Source::List(l), _) => (l.viewport_bounds(), 0., 0.),
            (_, Some(h)) => (h.bounds(), -along(h.offset()), along(h.max_offset())),
            _ => (Bounds::default(), 0., 0.),
        }
    }

    fn set_offset(&self, axis: Axis, v: f32) {
        match (self, self.div_handle()) {
            (Source::List(l), _) if axis == Axis::Vertical => l.set_offset_from_scrollbar(point(px(0.), px(-v))),
            (_, Some(h)) => {
                let o = h.offset();
                h.set_offset(if axis == Axis::Horizontal { point(px(-v), o.y) } else { point(o.x, px(-v)) });
            }
            _ => {}
        }
    }

    fn drag(&self, started: bool) {
        if let Source::List(l) = self {
            if started { l.scrollbar_drag_started() } else { l.scrollbar_drag_ended() }
        }
    }
}

/// A drag in progress: where the pointer (along the bar) and the offset
/// started, and the content's length then (a `list()` measures more rows
/// as it scrolls).
#[derive(Clone, Copy)]
struct Drag {
    from: f32,
    from_offset: f32,
    content: f32,
}

#[derive(Default)]
struct BarState {
    /// The offset seen last frame: a change is scrolling.
    seen: Option<f32>,
    /// The last scroll, hover or drag.
    active_at: Option<Instant>,
    hovered: bool,
    /// Sideways: the pointer moved onto the block (a real move, not the
    /// block sliding under a still pointer), and is still over it.
    moved_in: bool,
    /// Sideways: the block's part on screen, as last painted.
    block: Option<Bounds<Pixels>>,
    drag: Option<Drag>,
    /// A redraw is set for when the showing ends (one at a time: the
    /// frames of a scroll don't each set one).
    wake_pending: bool,
}

/// The overlay scrollbar for `source`. Add it after the scroll area, in
/// the same parent; it takes no room.
pub fn bar(id: impl Into<ElementId>, source: impl Into<Source>) -> Scrollbar {
    Scrollbar { id: id.into(), source: source.into(), axis: Axis::Vertical, inset: Edges::default(), fade: None }
}

/// The sideways bar for `source` (a `div` scrolling sideways), along its
/// bottom edge.
pub fn bar_x(id: impl Into<ElementId>, source: impl Into<Source>) -> Scrollbar {
    Scrollbar { axis: Axis::Horizontal, ..bar(id, source) }
}

pub struct Scrollbar {
    id: ElementId,
    source: Source,
    axis: Axis,
    inset: Edges<f32>,
    fade: Option<Hsla>,
}

impl Scrollbar {
    /// The bar keeps `inset` off the viewport's sides (a table's grips and
    /// + bars stay the table's).
    pub fn inset(mut self, inset: Edges<f32>) -> Self {
        self.inset = inset;
        self
    }

    /// Sideways: a fade to `ground` at a cut side while there's more past
    /// it, between the inset top and bottom.
    pub fn fade(mut self, ground: Hsla) -> Self {
        self.fade = Some(ground);
        self
    }
}

pub struct Prepared {
    state: Rc<RefCell<BarState>>,
    viewport: Bounds<Pixels>,
    /// The bar's own part of the viewport (less the insets).
    area: Bounds<Pixels>,
    content: f32,
    offset: f32,
    max: f32,
    thumb: Option<Bounds<Pixels>>,
    strip: Hitbox,
}

thread_local! {
    /// When a note's own (vertical) bar last saw its offset change.
    static NOTE_SCROLLED_AT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// After the note's last scroll, this long before a move wakes a sideways
/// bar.
const NOTE_SCROLL_QUIET: Duration = Duration::from_millis(150);

/// The note is scrolling, or scrolled less than `NOTE_SCROLL_QUIET` ago.
fn note_scrolling() -> bool {
    NOTE_SCROLLED_AT.with(|t| t.get()).is_some_and(|at| at.elapsed() < NOTE_SCROLL_QUIET)
}

/// How visible the bar is `since` its last activity: 1, then fading to 0.
fn visibility(since: Duration) -> f32 {
    if since < SHOW {
        return 1.;
    }
    if crate::design::motion::reduced() {
        return 0.;
    }
    let t = (since - SHOW).as_secs_f32() / crate::design::motion::settle().as_secs_f32();
    if t >= 1. { 0. } else { 1. - crate::design::motion::ease_out(t) }
}

impl Element for Scrollbar {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // No room: it draws over the area's viewport.
        let mut style = Style { position: gpui::Position::Absolute, ..Style::default() };
        style.size = size(px(0.).into(), px(0.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Prepared {
        let (viewport, offset, max) = self.source.metrics(self.axis);
        let state = window.with_element_state(id.expect("the bar has an id"), |s: Option<Rc<RefCell<BarState>>>, _| {
            let s = s.unwrap_or_default();
            (s.clone(), s)
        });
        {
            let mut st = state.borrow_mut();
            if st.seen.is_some_and(|seen| (seen - offset).abs() > 0.5) {
                st.active_at = Some(Instant::now());
                if self.axis == Axis::Vertical {
                    NOTE_SCROLLED_AT.with(|t| t.set(Some(Instant::now())));
                }
            }
            st.seen = Some(offset);
        }
        let view = f32::from(if self.axis == Axis::Horizontal { viewport.size.width } else { viewport.size.height });
        let content = view + max.max(0.);
        let thumb = thumb_bounds(self.axis, viewport, self.inset, content, offset);
        let area = inset_by(viewport, self.inset);
        let strip = match self.axis {
            Axis::Vertical => Bounds::new(point(area.right() - px(STRIP_W), area.top()), size(px(STRIP_W), area.size.height)),
            Axis::Horizontal => Bounds::new(point(area.left(), area.bottom() - px(STRIP_W)), size(area.size.width, px(STRIP_W))),
        };
        let strip = window.insert_hitbox(strip, HitboxBehavior::Normal);
        Prepared { state, viewport, area, content, offset, max, thumb, strip }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        p: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = Instant::now();
        let (shown, held) = {
            let mut st = p.state.borrow_mut();
            st.hovered = p.strip.is_hovered(window);
            // A sideways bar's block: the scroll area, as far as it's on
            // screen (a table half scrolled out of the note).
            let block = p.viewport.intersect(&window.content_mask().bounds);
            st.block = Some(block);
            if self.axis == Axis::Horizontal && !block.contains(&window.mouse_position()) {
                st.moved_in = false;
            }
            // The note's bar shows while the pointer is over its strip. A
            // sideways bar while the pointer is over its block, after a real
            // move onto it: a table gliding under a still pointer as the
            // note scrolls doesn't wake it (the scroll-end stutter, build
            // 932).
            let held = if self.axis == Axis::Vertical { st.hovered } else { st.moved_in };
            if p.thumb.is_some() && (held || st.drag.is_some()) {
                st.active_at = Some(now);
            }
            let shown = match (p.thumb, st.active_at) {
                (Some(_), Some(at)) => visibility(now - at),
                _ => 0.,
            };
            (shown, held)
        };
        #[cfg(test)]
        PAINTED.with(|m| {
            let mut m = m.borrow_mut();
            match p.thumb.filter(|_| shown > 0.) {
                Some(t) => m.insert(self.id.clone(), t),
                None => m.remove(&self.id),
            };
        });
        if let Some(ground) = self.fade.filter(|_| self.axis == Axis::Horizontal) {
            let (left, right) = fades(p.offset, p.max);
            #[cfg(test)]
            FADES.with(|m| m.borrow_mut().insert(self.id.clone(), (left, right)));
            let (top, h) = (p.area.top(), p.area.size.height);
            let clear = Hsla { a: 0., ..ground };
            if left {
                let b = Bounds::new(point(p.viewport.left(), top), size(px(FADE_W), h));
                window.paint_quad(fill(b, linear_gradient(90., linear_color_stop(ground, 0.), linear_color_stop(clear, 1.))));
            }
            if right {
                let b = Bounds::new(point(p.viewport.right() - px(FADE_W), top), size(px(FADE_W), h));
                window.paint_quad(fill(b, linear_gradient(90., linear_color_stop(clear, 0.), linear_color_stop(ground, 1.))));
            }
        }
        if let Some(t) = p.thumb.filter(|_| shown > 0.) {
            let c = alpha(color::muted_foreground(), OPACITY * shown);
            window.paint_quad(fill(t, c).corner_radii(px(THUMB_W / 2.)));
            let mut st = p.state.borrow_mut();
            let at = st.active_at.unwrap_or(now);
            if shown < 1. {
                window.request_animation_frame();
            } else if !held && st.drag.is_none() && !st.wake_pending {
                // Redraw when the showing ends, to start fading (or to
                // wait again, if it scrolled meanwhile).
                st.wake_pending = true;
                let wait = SHOW.saturating_sub(now - at) + Duration::from_millis(5);
                let state = p.state.clone();
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(wait).await;
                        state.borrow_mut().wake_pending = false;
                        let _ = cx.update(|window, _| window.refresh());
                    })
                    .detach();
            }
        }
        self.listen(p, window);
    }
}

impl Scrollbar {
    fn listen(&self, p: &Prepared, window: &mut Window) {
        let axis = self.axis;
        let horizontal = axis == Axis::Horizontal;
        let along = move |p: Point<Pixels>| f32::from(if horizontal { p.x } else { p.y });
        let (view, track) = if horizontal {
            (f32::from(p.viewport.size.width), f32::from(p.area.size.width))
        } else {
            (f32::from(p.viewport.size.height), f32::from(p.area.size.height))
        };
        // Pressing the thumb (anywhere across the strip at its place)
        // starts a drag; sideways, a press beside it scrolls a page.
        {
            let (state, source, strip, thumb, content) = (p.state.clone(), self.source.clone(), p.strip.clone(), p.thumb, p.content);
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                let Some(t) = thumb else { return };
                let (start, end) = if horizontal { (t.left(), t.right()) } else { (t.top(), t.bottom()) };
                let at = along(ev.position);
                let in_strip = strip.is_hovered(window);
                let on_thumb = in_strip && at >= f32::from(start) && at <= f32::from(end);
                let mut st = state.borrow_mut();
                let visible = st.active_at.is_some_and(|at| visibility(at.elapsed()) > 0.);
                if !in_strip || !visible {
                    return;
                }
                let (_, offset, _) = source.metrics(axis);
                if !on_thumb {
                    if horizontal {
                        source.set_offset(axis, page_offset(view, content, offset, at > f32::from(end)));
                        st.active_at = Some(Instant::now());
                        cx.stop_propagation();
                        window.refresh();
                    }
                    return;
                }
                st.drag = Some(Drag { from: at, from_offset: offset, content });
                source.drag(true);
                cx.stop_propagation();
                window.refresh();
            });
        }
        {
            let (state, source) = (p.state.clone(), self.source.clone());
            let strip = p.strip.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let mut st = state.borrow_mut();
                if let Some(d) = st.drag {
                    let v = drag_along(track, view, d.content, d.from_offset, along(ev.position) - d.from);
                    source.set_offset(axis, v);
                    cx.stop_propagation();
                    window.refresh();
                } else if axis == Axis::Horizontal {
                    // Sideways: a move onto the block shows the bar, unless
                    // the note itself is scrolling (or just was): a small
                    // move during a trackpad flick doesn't count.
                    let over = st.block.is_some_and(|b| b.contains(&ev.position));
                    if over && !st.moved_in && !note_scrolling() {
                        st.moved_in = true;
                        st.active_at = Some(Instant::now());
                        window.refresh();
                    } else if !over && st.moved_in {
                        st.moved_in = false;
                        st.active_at = Some(Instant::now());
                        window.refresh();
                    }
                } else if strip.is_hovered(window) != st.hovered {
                    // Into or out of the strip: show, or start the wait to fade.
                    st.active_at = Some(Instant::now());
                    window.refresh();
                }
            });
        }
        {
            let (state, source) = (p.state.clone(), self.source.clone());
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                let mut st = state.borrow_mut();
                if st.drag.take().is_some() {
                    st.active_at = Some(Instant::now());
                    source.drag(false);
                    cx.stop_propagation();
                    window.refresh();
                }
            });
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Each bar's thumb as last painted (none while hidden), for tests.
    static PAINTED: RefCell<std::collections::HashMap<ElementId, Bounds<Pixels>>> = RefCell::default();
    /// Each sideways bar's fades as last painted: (left, right).
    static FADES: RefCell<std::collections::HashMap<ElementId, (bool, bool)>> = RefCell::default();
}

#[cfg(test)]
pub(crate) fn painted_thumb(id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    PAINTED.with(|m| m.borrow().get(&id.into()).copied())
}

#[cfg(test)]
pub(crate) fn painted_fades(id: impl Into<ElementId>) -> Option<(bool, bool)> {
    FADES.with(|m| m.borrow().get(&id.into()).copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        AppContext, Context, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Render, ScrollDelta, ScrollEvent, ScrollHandle, Styled,
        TestAppContext, Window, div, point, px, size,
    };

    /// A panel (taller than its window) whose first child is a table
    /// (wider than the panel), as a reply with a wide table in the AI panel.
    struct Panel {
        panel: ScrollHandle,
        table: ScrollHandle,
    }

    impl Render for Panel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            vertical(div().id("panel").size_full().track_scroll(&self.panel)).child(
                div().flex().flex_col().child(sideways(div().id("table").w_full().track_scroll(&self.table)).child(div().w(px(1000.)).h(px(50.)))).child(div().h(px(1000.))),
            )
        }
    }

    fn scroll(cx: &mut gpui::VisualTestContext, x: f32, y: f32) {
        cx.simulate_event(ScrollEvent { position: point(px(10.), px(10.)), delta: ScrollDelta::Pixels(point(px(x), px(y))), ..Default::default() });
    }

    #[gpui::test]
    fn a_swipe_over_a_table_moves_the_table_or_the_panel_never_both(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let (panel, table) = (ScrollHandle::new(), ScrollHandle::new());
        let (p, t) = (panel.clone(), table.clone());
        cx.draw(point(px(0.), px(0.)), size(px(200.), px(200.)), move |_, cx| cx.new(|_| Panel { panel: p, table: t }).into_any_element());

        // Sideways over the table: the table moves, the panel doesn't.
        scroll(cx, -100., 0.);
        assert_eq!(table.offset().x, px(-100.), "the table scrolls sideways");
        assert_eq!(panel.offset().y, px(0.), "the panel stays where it is");

        // Up and down over the table: the panel scrolls, the table doesn't.
        scroll(cx, 0., -100.);
        assert_eq!(panel.offset().y, px(-100.), "the panel scrolls");
        assert_eq!(table.offset().x, px(-100.), "the table stays where it is");
    }

    /// A note: its blocks in a `list()`, as the editor shows them.
    struct Note {
        list: gpui::ListState,
        table: ScrollHandle,
    }

    impl Render for Note {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let table = self.table.clone();
            gpui::list(self.list.clone(), move |i, _, _| {
                if i == 0 {
                    sideways(div().id("table").w_full().track_scroll(&table)).child(div().w(px(1000.)).h(px(50.))).into_any_element()
                } else {
                    div().h(px(100.)).into_any_element()
                }
            })
            .size_full()
        }
    }

    #[gpui::test]
    fn a_table_in_a_note_still_scrolls_sideways(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let list = gpui::ListState::new(10, gpui::ListAlignment::Top, px(100.));
        let table = ScrollHandle::new();
        let (l, t) = (list.clone(), table.clone());
        cx.draw(point(px(0.), px(0.)), size(px(200.), px(200.)), move |_, cx| cx.new(|_| Note { list: l, table: t }).into_any_element());
        scroll(cx, -100., 0.);
        assert_eq!(table.offset().x, px(-100.), "a sideways swipe scrolls the table");
        assert_eq!(list.logical_scroll_top().item_ix, 0, "the note doesn't move");
        scroll(cx, 0., -150.);
        assert_eq!(table.offset().x, px(-100.), "a vertical wheel leaves the table");
        assert!(list.logical_scroll_top().item_ix > 0 || list.logical_scroll_top().offset_in_item > px(0.), "and scrolls the note");
    }

    // ---- the overlay scrollbar ----

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[::core::prelude::v1::test]
    fn the_thumb_follows_the_offset_from_top_to_end() {
        // 200 of 1000 shown: the track is the viewport less 3pt each end.
        let track = 200. - 2. * super::EDGE;
        let h = track * 200. / 1000.;
        let (top, th) = super::thumb(200., 1000., 0.).expect("a thumb");
        assert!(close(th, h) && close(top, super::EDGE), "at the top: {top} {th}");
        let (top, _) = super::thumb(200., 1000., 400.).expect("a thumb");
        assert!(close(top, super::EDGE + (track - h) / 2.), "in the middle: {top}");
        let (top, th) = super::thumb(200., 1000., 800.).expect("a thumb");
        assert!(close(top + th, 200. - super::EDGE), "at the end: {top} {th}");
    }

    #[::core::prelude::v1::test]
    fn a_very_long_content_keeps_a_thumb_big_enough_to_grab() {
        let (top, th) = super::thumb(500., 5_000_000., 5_000_000. - 500.).expect("a thumb");
        assert!(close(th, super::MIN_THUMB));
        assert!(close(top + th, 500. - super::EDGE));
    }

    #[::core::prelude::v1::test]
    fn no_thumb_when_the_content_fits() {
        assert!(super::thumb(200., 200., 0.).is_none());
        assert!(super::thumb(200., 120., 0.).is_none());
    }

    #[::core::prelude::v1::test]
    fn a_drag_of_n_points_scrolls_n_times_content_over_track() {
        let track = 200. - 2. * super::EDGE;
        let got = super::drag_offset(200., 1000., 100., 10.);
        assert!(close(got, 100. + 10. * 1000. / track), "{got}");
        // Never past either end.
        assert!(close(super::drag_offset(200., 1000., 100., -500.), 0.));
        assert!(close(super::drag_offset(200., 1000., 100., 500.), 800.));
    }

    /// A scroll area 200 high over `content` of content, with its bar.
    struct Area {
        handle: ScrollHandle,
        content: f32,
    }

    impl Render for Area {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(vertical(div().id("area").size_full().track_scroll(&self.handle)).child(div().h(px(self.content))))
                .child(super::bar("area-bar", self.handle.clone()))
        }
    }

    /// In a window 300 × 200, drawn again as it changes.
    fn area(cx: &mut TestAppContext, content: f32) -> (ScrollHandle, &mut gpui::VisualTestContext) {
        let handle = ScrollHandle::new();
        let h = handle.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Area { handle: h, content });
        cx.simulate_resize(size(px(300.), px(200.)));
        cx.run_until_parked();
        (handle, cx)
    }

    #[gpui::test]
    fn the_bar_shows_while_scrolling_at_the_right_edge(cx: &mut TestAppContext) {
        let (handle, cx) = area(cx, 1000.);
        assert!(super::painted_thumb("area-bar").is_none(), "hidden before any scrolling");
        scroll(cx, 0., -400.);
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(-400.));
        let t = super::painted_thumb("area-bar").expect("shown while scrolling");
        assert!(close(f32::from(t.right()), 300. - super::EDGE), "3pt from the edge: {t:?}");
        assert!(close(f32::from(t.size.width), super::THUMB_W));
        let (top, th) = super::thumb(200., 1000., 400.).unwrap();
        assert!(close(f32::from(t.top()), top) && close(f32::from(t.size.height), th), "{t:?}");
    }

    #[gpui::test]
    fn dragging_the_thumb_scrolls(cx: &mut TestAppContext) {
        let (handle, cx) = area(cx, 1000.);
        scroll(cx, 0., -100.);
        cx.run_until_parked();
        let t = super::painted_thumb("area-bar").expect("shown");
        let at = t.center();
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(at.x, at.y + px(10.)), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(point(at.x, at.y + px(10.)), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let want = super::drag_offset(200., 1000., 100., 10.);
        assert!(close(-f32::from(handle.offset().y), want), "{:?} want {want}", handle.offset());
    }

    #[gpui::test]
    fn no_bar_when_the_content_fits(cx: &mut TestAppContext) {
        let (_, cx) = area(cx, 150.);
        scroll(cx, 0., -100.);
        cx.run_until_parked();
        assert!(super::painted_thumb("area-bar").is_none());
    }

    /// A note's blocks in a `list()`, with its bar.
    struct ListArea {
        list: gpui::ListState,
    }

    impl Render for ListArea {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(gpui::list(self.list.clone(), |_, _, _| div().h(px(100.)).into_any_element()).size_full())
                .child(super::bar("list-bar", self.list.clone()))
        }
    }

    #[gpui::test]
    fn a_notes_list_gets_a_thumb_from_its_measured_height(cx: &mut TestAppContext) {
        // Ten blocks of 100: 1000 high in a 200 high window.
        let list = gpui::ListState::new(10, gpui::ListAlignment::Top, px(2000.));
        let l = list.clone();
        let (_, cx) = cx.add_window_view(move |_, _| ListArea { list: l });
        cx.simulate_resize(size(px(300.), px(200.)));
        cx.run_until_parked();
        scroll(cx, 0., -400.);
        cx.run_until_parked();
        let t = super::painted_thumb("list-bar").expect("shown while scrolling");
        let (top, th) = super::thumb(200., 1000., 400.).unwrap();
        assert!(close(f32::from(t.top()), top) && close(f32::from(t.size.height), th), "{t:?} want {top} {th}");
    }

    /// The sidebar's rows: a `uniform_list`, with its bar.
    struct Rows {
        handle: gpui::UniformListScrollHandle,
    }

    impl Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    gpui::uniform_list("rows", 50, |range, _, _| range.map(|_| div().h(px(20.))).collect::<Vec<_>>())
                        .track_scroll(&self.handle)
                        .flex_1(),
                )
                .child(super::bar("rows-bar", self.handle.clone()))
        }
    }

    #[gpui::test]
    fn the_sidebars_rows_get_a_thumb(cx: &mut TestAppContext) {
        // Fifty rows of 20: 1000 high in a 200 high window.
        let handle = gpui::UniformListScrollHandle::new();
        let h = handle.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Rows { handle: h });
        cx.simulate_resize(size(px(300.), px(200.)));
        cx.run_until_parked();
        scroll(cx, 0., -400.);
        cx.run_until_parked();
        let t = super::painted_thumb("rows-bar").expect("shown while scrolling");
        let (top, th) = super::thumb(200., 1000., 400.).unwrap();
        assert!(close(f32::from(t.top()), top) && close(f32::from(t.size.height), th), "{t:?} want {top} {th}");
    }

    // ---- the sideways bar (table-scrollbar.md) ----

    #[test]
    fn a_sideways_thumb_for_a_known_width() {
        // A view 200 wide over 800 of content, the track inset 20 on the
        // left and 10 on the right (the table's grips and + bar).
        let view = gpui::Bounds::new(point(px(100.), px(50.)), size(px(200.), px(80.)));
        let inset = gpui::Edges { top: 0., right: 10., bottom: 18., left: 20. };
        let t = super::thumb_bounds(gpui::Axis::Horizontal, view, inset, 800., 0.).expect("wider than the view");
        let track = 200. - 30. - 2. * EDGE;
        assert!(close(f32::from(t.left()), 120. + EDGE), "{t:?}");
        assert!(close(f32::from(t.size.width), track * 200. / 800.), "{t:?}");
        assert!(close(f32::from(t.size.height), THUMB_W));
        assert!(close(f32::from(t.bottom()), 130. - 18. - EDGE), "along the bottom, above the inset: {t:?}");
        let end = super::thumb_bounds(gpui::Axis::Horizontal, view, inset, 800., 600.).unwrap();
        assert!(close(f32::from(end.right()), 300. - 10. - EDGE), "scrolled to the end: {end:?}");
        assert_eq!(super::thumb_bounds(gpui::Axis::Horizontal, view, inset, 200., 0.), None, "it fits");
    }

    #[test]
    fn a_click_beside_the_thumb_moves_a_page() {
        assert_eq!(super::page_offset(200., 800., 0., true), 200.);
        assert_eq!(super::page_offset(200., 800., 500., true), 600., "not past the end");
        assert_eq!(super::page_offset(200., 800., 300., false), 100.);
        assert_eq!(super::page_offset(200., 800., 100., false), 0., "not before the start");
    }

    #[test]
    fn the_fades_show_where_there_is_more() {
        assert_eq!(super::fades(0., 600.), (false, true), "at the start: more on the right");
        assert_eq!(super::fades(300., 600.), (true, true));
        assert_eq!(super::fades(600., 600.), (true, false), "at the end");
        assert_eq!(super::fades(0., 0.), (false, false), "it fits");
    }
}
