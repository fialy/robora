//! The side panels' dividers, the same on both sides: dragged (tracking
//! the pointer off the strip), within the same limits, remembered, and a
//! double-click back to the default.

use crate::app::{SIDEBAR_MAX_W, SIDEBAR_MIN_W, SIDEBAR_W, Workspace};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

fn open<'a>(cx: &'a mut TestAppContext) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    ws.update_in(cx, |ws, window, cx| {
        let n = ws.shared.update(cx, |sh, _| {
            let n = sh.library.create_note("SYNC TEST divider", None).unwrap();
            sh.library.create_note("SYNC TEST divider child", Some(n)).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            n
        });
        ws.subtree_open = true;
        ws.open(n, window, cx);
    });
    cx.run_until_parked();
    (ws, cx)
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> gpui::Bounds<gpui::Pixels> {
    cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} drawn"))
}

/// The panel's width, and its divider's name and direction (1: dragging
/// right widens).
struct Side {
    panel: &'static str,
    strip: &'static str,
    key: &'static str,
    wider: f32,
    /// Its width in a window's saved state.
    saved: fn(&crate::window_list::WindowState) -> f32,
    set: fn(&mut crate::window_list::WindowState, f32),
}

const LEFT: Side = Side { panel: "sidebar", strip: "sidebar-resize", key: "sidebar.width", wider: 1., saved: |s| s.sidebar_width, set: |s, w| s.sidebar_width = w };
const RIGHT: Side = Side { panel: "right-column", strip: "right-resize", key: "right.width", wider: -1., saved: |s| s.right_width, set: |s, w| s.right_width = w };

fn width(cx: &mut VisualTestContext, s: &Side) -> f32 {
    f32::from(bounds(cx, s.panel).size.width)
}

/// Drags the divider by `dx` (negative: to the left, the panel wider).
fn drag(cx: &mut VisualTestContext, s: &Side, dx: f32) {
    let at = bounds(cx, s.strip).center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    // In a few steps, faster than the strip can follow: the pointer is
    // off it for most of the drag, and let go off it.
    let steps = 4;
    for i in 1..=steps {
        let to = point(at.x + px(dx * i as f32 / steps as f32), at.y);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    }
    let end = point(at.x + px(dx), at.y);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn check(cx: &mut TestAppContext, s: &Side) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new(s.key);
    let (_ws, cx) = open(cx);
    cx.simulate_resize(gpui::size(px(1600.), px(900.)));
    cx.run_until_parked();
    let w = |cx: &mut VisualTestContext| width(cx, s);
    assert_eq!(w(cx), SIDEBAR_W, "{}: the default at first", s.panel);
    drag(cx, s, 60. * s.wider);
    assert!((w(cx) - (SIDEBAR_W + 60.)).abs() < 1., "{}: 60 wider: {}", s.panel, w(cx));
    drag(cx, s, -30. * s.wider);
    assert!((w(cx) - (SIDEBAR_W + 30.)).abs() < 1., "{}: 30 back: {}", s.panel, w(cx));
    drag(cx, s, 1000. * s.wider);
    assert_eq!(w(cx), SIDEBAR_MAX_W, "{}: no wider than the most", s.panel);
    drag(cx, s, -1000. * s.wider);
    assert_eq!(w(cx), SIDEBAR_MIN_W, "{}: no narrower than the least", s.panel);
    drag(cx, s, 50. * s.wider);
    let kept = w(cx);
    assert_eq!(crate::persistence::read_meta(s.key).as_deref(), Some(format!("{kept}").as_str()), "{}: saved on release", s.panel);
    // A new window (as when the app starts again) has it as it was left.
    let (ws2, cx2) = cx.add_window_view(Workspace::new_in);
    cx2.simulate_resize(gpui::size(px(1600.), px(900.)));
    cx2.run_until_parked();
    ws2.update_in(cx2, |ws, _, cx| {
        ws.subtree_open = true;
        cx.notify();
    });
    cx2.run_until_parked();
    assert_eq!(width(cx2, s), kept, "{}: remembered", s.panel);
    // A double-click: back to the default, and saved.
    let at = bounds(cx2, s.strip).center();
    cx2.simulate_mouse_move(at, None, Modifiers::none());
    cx2.simulate_click(at, Modifiers::none());
    cx2.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::none(), click_count: 2, first_mouse: false });
    cx2.simulate_event(gpui::MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::none(), click_count: 2 });
    cx2.run_until_parked();
    assert_eq!(width(cx2, s), SIDEBAR_W, "{}: a double-click puts it back", s.panel);
    assert_eq!(crate::persistence::read_meta(s.key).as_deref(), Some(format!("{SIDEBAR_W}").as_str()), "{}: and saves that", s.panel);
    // Per window: a window's saved state keeps its own width, and a
    // window brought back with it has that, whatever the app-wide one.
    drag(cx2, s, 70. * s.wider);
    let mut state = cx2.read(|cx| ws2.read(cx).window_state(cx));
    assert_eq!((s.saved)(&state), SIDEBAR_W + 70., "{}: in the window's state", s.panel);
    (s.set)(&mut state, 333.);
    let (ws3, cx3) = cx2.add_window_view(Workspace::new_in);
    ws3.update_in(cx3, |ws, window, cx| {
        ws.apply_window_state(state, window, cx);
        ws.subtree_open = true;
        cx.notify();
    });
    cx3.simulate_resize(gpui::size(px(1600.), px(900.)));
    cx3.run_until_parked();
    assert_eq!(width(cx3, s), 333., "{}: the window brought back has its own width", s.panel);
}

#[gpui::test]
fn the_left_divider_drags_off_its_strip_keeps_its_limits_and_is_remembered(cx: &mut TestAppContext) {
    check(cx, &LEFT);
}

#[gpui::test]
fn the_right_divider_drags_off_its_strip_keeps_its_limits_and_is_remembered(cx: &mut TestAppContext) {
    check(cx, &RIGHT);
}

/// The owner, on 1029: "the dragging don't colour when hovering like the
/// ai chat panel". All three dividers light the same line, hovered or
/// dragged, at once, with the same grab width; nothing at rest.
#[gpui::test]
fn every_divider_lights_on_hover_and_while_dragged(cx: &mut TestAppContext) {
    let _held = crate::persistence::held_test_dir("divider-hover");
    let (ws, cx) = open(cx);
    ws.update_in(cx, |ws, window, cx| ws.toggle_agent(window, cx));
    cx.run_until_parked();
    // The note's middle: away from every divider.
    let away = {
        let (l, r) = (bounds(cx, "sidebar-resize"), bounds(cx, "right-resize"));
        point((l.right() + r.left()) / 2., l.center().y)
    };
    for id in ["sidebar-resize", "right-resize", "agent-resize"] {
        let lit = |cx: &mut VisualTestContext| {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            cx.debug_bounds(Box::leak(format!("{id}-lit").into_boxed_str())).is_some()
        };
        let strip = bounds(cx, id);
        assert_eq!(f32::from(strip.size.width), crate::divider::HIT_W, "{id}: the same grab width");
        cx.simulate_mouse_move(away, None, Modifiers::none());
        assert!(!lit(cx), "{id}: nothing at rest");
        cx.simulate_mouse_move(strip.center(), None, Modifiers::none());
        assert!(lit(cx), "{id}: lit when hovered");
        cx.simulate_mouse_down(strip.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(away, Some(MouseButton::Left), Modifiers::none());
        assert!(lit(cx), "{id}: lit while dragged, the pointer off it");
        cx.simulate_mouse_up(away, MouseButton::Left, Modifiers::none());
        // The AI panel's edge followed the pointer: off somewhere else.
        let rest = bounds(cx, "sidebar").center();
        cx.simulate_mouse_move(rest, None, Modifiers::none());
        assert!(!lit(cx), "{id}: off once let go and the pointer gone");
    }
}
