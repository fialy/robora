//! Submenus (`MenuItem::submenu`): they open on → or after the pointer
//! rests (`SUBMENU_DELAY`), keep their row lit, flip left at the window's
//! edge, close alone on ← or Esc, and take typing.

use super::{MenuItem, Popover, SUBMENU_DELAY};
use gpui::prelude::*;
use gpui::{
    Bounds, Context, Entity, IntoElement, Modifiers, Pixels, Render, TestAppContext, VisualTestContext, Window, anchored, deferred,
    div, point, px,
};
use std::time::Duration;

struct Host {
    open: bool,
    x: f32,
    picked: Vec<&'static str>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pick = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            MenuItem::new(id, label).on_click(cx.listener(move |h, _, _, cx| {
                h.picked.push(id);
                h.open = false;
                cx.notify();
            }))
        };
        let menu = self.open.then(|| {
            let sub = [pick("t-bold", "Bold", cx).into_any_element(), pick("t-italic", "Italic", cx).into_any_element()];
            deferred(
                anchored().position(point(px(self.x), px(20.))).child(
                    Popover::new("t-menu")
                        .debug_selector(|| "t-menu".into())
                        .on_dismiss(cx.listener(|h, _: &(), _, cx| {
                            h.open = false;
                            cx.notify();
                        }))
                        .child(pick("t-cut", "Cut", cx))
                        .child(MenuItem::new("t-format", "Format").submenu(sub))
                        .child(pick("t-after", "After", cx)),
                ),
            )
        });
        div().size_full().children(menu)
    }
}

fn open_at(cx: &mut TestAppContext, x: Option<f32>) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(super::init);
    let (host, cx) = cx.add_window_view(|_, _| Host { open: true, x: 40., picked: vec![] });
    cx.update(|window, _| window.activate_window());
    if let Some(x) = x {
        let w = f32::from(cx.update(|window, _| window.viewport_size().width));
        host.update(cx, |h, cx| {
            h.x = w - x;
            cx.notify();
        });
    }
    cx.run_until_parked();
    (host, cx)
}

fn b(cx: &mut VisualTestContext, id: &'static str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(id)
}

fn sub_open(cx: &mut VisualTestContext) -> bool {
    b(cx, "t-format-submenu").is_some()
}

fn hover(cx: &mut VisualTestContext, id: &'static str) {
    let p = b(cx, id).unwrap_or_else(|| panic!("{id} is shown")).center();
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.run_until_parked();
}

fn wait(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// Resting on the row opens it, but only after the delay.
#[gpui::test]
fn the_pointer_opens_it_after_a_moment(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    hover(cx, "t-format");
    assert!(!sub_open(cx), "not at once");
    wait(cx, SUBMENU_DELAY.as_millis() as u64 - 50);
    assert!(!sub_open(cx), "not before the delay");
    wait(cx, 60);
    assert!(sub_open(cx), "open after it");
}

/// Passing over the row on the way somewhere else doesn't open it.
#[gpui::test]
fn passing_over_it_does_not_open_it(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    hover(cx, "t-format");
    wait(cx, 50);
    hover(cx, "t-after");
    wait(cx, 300);
    assert!(!sub_open(cx));
}

/// Its row stays lit while the pointer is in the submenu.
#[gpui::test]
fn its_row_stays_lit_while_it_is_open(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    hover(cx, "t-format");
    wait(cx, 200);
    hover(cx, "t-italic");
    assert!(b(cx, "t-italic-lit").is_some(), "the submenu's row is lit");
    assert!(b(cx, "t-format-lit").is_some(), "and so is its parent row");
}

/// To the right of its row, or to the left when there's no room, and
/// always inside the window.
#[gpui::test]
fn it_opens_right_or_flips_left(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    hover(cx, "t-format");
    wait(cx, 200);
    let (row, sub) = (b(cx, "t-format").unwrap(), b(cx, "t-format-submenu").unwrap());
    assert!(sub.left() >= row.right(), "on the right: {row:?} {sub:?}");
}

#[gpui::test]
fn at_the_right_edge_it_flips_left(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, Some(240.));
    hover(cx, "t-format");
    wait(cx, 200);
    let w = cx.update(|window, _| window.viewport_size().width);
    let (row, sub) = (b(cx, "t-format").unwrap(), b(cx, "t-format-submenu").unwrap());
    assert!(sub.right() <= row.left(), "on the left: {row:?} {sub:?}");
    assert!(sub.left() >= px(0.) && sub.right() <= w, "inside the window");
}

/// → opens it with its first row lit; the arrows and Return work in it.
#[gpui::test]
fn the_keys_open_it_and_pick_in_it(cx: &mut TestAppContext) {
    let (host, cx) = open_at(cx, None);
    cx.simulate_keystrokes("down down");
    assert!(b(cx, "t-format-lit").is_some());
    cx.simulate_keystrokes("right");
    assert!(sub_open(cx));
    assert!(b(cx, "t-bold-lit").is_some(), "its first row is lit");
    cx.simulate_keystrokes("down enter");
    assert_eq!(host.read_with(cx, |h, _| h.picked.clone()), ["t-italic"]);
}

/// ← and Esc close only the submenu; Esc again closes the menu.
#[gpui::test]
fn left_and_escape_close_only_the_submenu(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    cx.simulate_keystrokes("down down right");
    assert!(sub_open(cx));
    cx.simulate_keystrokes("left");
    assert!(!sub_open(cx), "← closed it");
    assert!(b(cx, "t-menu").is_some() && b(cx, "t-format-lit").is_some(), "the menu stays, its row lit");
    cx.simulate_keystrokes("right");
    assert!(sub_open(cx));
    cx.simulate_keystrokes("escape");
    assert!(!sub_open(cx) && b(cx, "t-menu").is_some(), "Esc closed just the submenu");
    cx.simulate_keystrokes("escape");
    assert!(b(cx, "t-menu").is_none(), "Esc again closed the menu");
}

/// A click in the submenu picks; a click outside closes both.
#[gpui::test]
fn a_click_in_it_picks_and_outside_closes_both(cx: &mut TestAppContext) {
    let (host, cx) = open_at(cx, None);
    hover(cx, "t-format");
    wait(cx, 200);
    let p = b(cx, "t-bold").unwrap().center();
    cx.simulate_click(p, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.read_with(cx, |h, _| h.picked.clone()), ["t-bold"]);
    host.update(cx, |h, cx| {
        h.open = true;
        cx.notify();
    });
    cx.run_until_parked();
    hover(cx, "t-format");
    wait(cx, 200);
    assert!(sub_open(cx));
    let far = cx.update(|window, _| window.viewport_size());
    cx.simulate_click(point(far.width - px(4.), far.height - px(4.)), Modifiers::none());
    cx.run_until_parked();
    assert!(b(cx, "t-menu").is_none() && !sub_open(cx), "both closed");
}

/// Typing jumps to a row in the submenu while it's open.
#[gpui::test]
fn typing_works_in_it(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    cx.simulate_keystrokes("down down right");
    cx.simulate_keystrokes("i");
    assert!(b(cx, "t-italic-lit").is_some(), "Italic is lit");
    assert!(b(cx, "t-format-lit").is_some(), "the parent row didn't move");
}

/// Opened again, it starts with nothing lit (by the pointer) or its
/// first row (by →), not where it was left.
#[gpui::test]
fn opened_again_it_starts_afresh(cx: &mut TestAppContext) {
    let (_, cx) = open_at(cx, None);
    cx.simulate_keystrokes("down down right down");
    assert!(b(cx, "t-italic-lit").is_some());
    cx.simulate_keystrokes("left right");
    assert!(b(cx, "t-bold-lit").is_some() && b(cx, "t-italic-lit").is_none(), "→ again: the first row");
}
