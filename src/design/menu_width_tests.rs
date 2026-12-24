//! A menu is as wide as its longest row, from 224 up to `MAX_W`, and never
//! wider than the window.

use super::{EDGE, MAX_W, MenuItem, Popover};
use gpui::prelude::*;
use gpui::{Bounds, Context, IntoElement, Pixels, Render, TestAppContext, VisualTestContext, Window, anchored, deferred, div, point, px, size};

struct Host {
    x: f32,
    width: Option<f32>,
    rows: Vec<(&'static str, Option<&'static str>)>,
    sub: Vec<&'static str>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.iter().enumerate().map(|(i, (label, hint))| {
            let row = MenuItem::new(("w-row", i), *label).icon("lock");
            match hint {
                Some(h) => row.hint(*h),
                None => row,
            }
        });
        let sub: Vec<_> = self.sub.iter().enumerate().map(|(i, l)| MenuItem::new(("w-sub", i), *l).into_any_element()).collect();
        let menu = Popover::new("w-menu")
            .debug_selector(|| "w-menu".into())
            .when_some(self.width, |d, w| d.w(px(w)))
            .children(rows)
            .when(!sub.is_empty(), |d| d.child(MenuItem::new("w-more", "More").submenu(sub)));
        div().size_full().child(deferred(anchored().position(point(px(self.x), px(20.))).snap_to_window_with_margin(px(EDGE)).child(menu)))
    }
}

fn open<'a>(host: Host, window: f32, cx: &'a mut TestAppContext) -> &'a mut VisualTestContext {
    cx.update(super::init);
    let (_, cx) = cx.add_window_view(|_, _| host);
    cx.simulate_resize(size(px(window), px(500.)));
    cx.run_until_parked();
    cx
}

fn menu(rows: &[(&'static str, Option<&'static str>)]) -> Host {
    Host { x: 40., width: None, rows: rows.to_vec(), sub: vec![] }
}

fn at(id: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is drawn"))
}

/// The width of `text` in a menu's row.
fn text_width(text: &'static str, cx: &mut VisualTestContext) -> Pixels {
    cx.update(|window, _| {
        let run = gpui::TextRun { len: text.len(), font: window.text_style().font(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        window.text_system().shape_line(text.into(), px(crate::design::shape::menu_text()), &[run], None).width
    })
}

const LOCK: &str = "Lock This and Everything Under It";
const OFFLINE: &str = "Packs aren\u{2019}t online yet";

#[gpui::test]
fn short_rows_keep_the_usual_width(cx: &mut TestAppContext) {
    let cx = open(menu(&[("Cut", None), ("Copy", Some("\u{2318}C"))]), 900., cx);
    assert_eq!(at("w-menu", cx).size.width, px(224.));
}

#[gpui::test]
fn a_long_row_is_read_whole(cx: &mut TestAppContext) {
    let cx = open(menu(&[("Cut", None), (LOCK, None), ("Publish\u{2026}", Some(OFFLINE))]), 900., cx);
    let w = at("w-menu", cx).size.width;
    assert!(w > px(224.) && w <= px(MAX_W), "{w}");
    for (id, text) in [("w-row-1-label", LOCK), ("w-row-2-label", "Publish\u{2026}")] {
        let (label, needs) = (at(id, cx).size.width, text_width(text, cx));
        assert!(label >= needs, "{id}: {label} for {needs}");
    }
    // Every row as wide as the menu: the whole of it lights.
    let rows = [at("w-row-0", cx), at("w-row-1", cx), at("w-row-2", cx)];
    assert!(rows.iter().all(|r| r.size.width == rows[0].size.width && r.size.width == w - px(16.)), "{rows:?} in {w}");
}

/// A name with no end (a model's) is still cut, and in a small window the
/// menu stays inside it.
#[gpui::test]
fn never_wider_than_the_most_or_the_window(cx: &mut TestAppContext) {
    let endless = "A name that goes on and on and on, longer than anyone would ever want a menu to be wide";
    let cx = open(menu(&[(endless, None)]), 900., cx);
    assert_eq!(at("w-menu", cx).size.width, px(MAX_W));
    cx.simulate_resize(size(px(260.), px(500.)));
    cx.run_until_parked();
    let m = at("w-menu", cx);
    assert!(m.left() >= px(EDGE) && m.right() <= px(260. - EDGE), "{m:?}");
}

#[gpui::test]
fn a_width_of_its_own_stays(cx: &mut TestAppContext) {
    let cx = open(Host { width: Some(200.), ..menu(&[(LOCK, None)]) }, 900., cx);
    assert_eq!(at("w-menu", cx).size.width, px(200.));
}

/// A wide submenu that doesn't fit on the right goes to the left, clear of
/// its parent.
#[gpui::test]
fn a_wide_submenu_never_covers_its_parent(cx: &mut TestAppContext) {
    let cx = open(Host { x: 380., sub: vec![LOCK], ..menu(&[("Cut", None)]) }, 860., cx);
    cx.simulate_keystrokes("up right");
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (m, s) = (at("w-menu", cx), at("w-more-submenu", cx));
    assert!(s.size.width > px(224.), "{s:?}");
    // (It hangs 4pt over the edge, on either side.)
    assert!(s.right() <= m.left() + px(4.) || s.left() >= m.right() - px(4.), "{s:?} over {m:?}");
}
