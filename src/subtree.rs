//! The right-side subtree panel. Shows the currently selected doc as
//! the root of a rooted tree and virtualizes its descendants with
//! `uniform_list` so a deeply branched note scrolls smoothly.
//!
//! Its rows are the sidebar's (`sidebar::doc_row`, in `Slot::Subtree`):
//! the same size, ⋯ menu and rename, folded in this panel's own set
//! (`subtree_collapsed`). They drag as the sidebar's do (`tree_drag`), and
//! between the two panels; the header takes a drop into the root.

use crate::app::Workspace;
use crate::design::{Pointer, color};
use crate::sidebar::Slot;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::tree_drop::Row;
use learning_skills_core::{DocId, Library};
use std::collections::HashSet;

/// This panel's own look for its rows (the sidebar's height and indent
/// step, so a drag measures both alike): inset from the panel's sides,
/// padding before the chevron, the gap before the title, corners, text.
pub(crate) const ROW_X: f32 = 8.;
pub(crate) const ROW_PAD: f32 = 8.;
pub(crate) const TITLE_GAP: f32 = 4.;
pub(crate) const ROW_R: f32 = 6.;
pub(crate) const TEXT: f32 = 14.;

pub fn render(ws: &Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> impl IntoElement {
    let current = ws.current.and_then(|id| ws.lib(cx).get(id).map(|d| (id, d.title.text.clone())));
    let (header_label, flat) = match current {
        Some((id, title)) => {
            let stripped = learning_skills_core::format::markdown::strip_markdown(&title);
            let label = if stripped.is_empty() { "Untitled".to_string() } else { stripped };
            let flat = flat_descendants(ws.lib(cx), &ws.sh(cx).subtree_collapsed, id);
            (label, flat)
        }
        None => ("\u{2014}".to_string(), Vec::new()),
    };
    let add_target = ws.current;
    let total = flat.len();
    let flat = std::rc::Rc::new(flat);

    let panel = div()
        .id("subtree-panel")
        .debug_selector(|| "subtree-panel".into())
        // A click on a row (after the row's own), the header or below the
        // rows: the keys here, with no ring until a key is pressed.
        .on_click(cx.listener(|ws, _: &gpui::ClickEvent, window, cx| ws.clicked_in_panel(crate::app::PanelKeys::Subtree, window, cx)))
        .relative()
        .w(px(ws.right_w()))
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .pt(px(20.))
        // With no children there's no row to ring: the ring goes on the +.
        .child(header(ws, header_label, add_target, total == 0 && ws.panel_ring(crate::app::PanelKeys::Subtree), cx))
        .when(total == 0, |d| d.child(empty_state()))
        .child(
            uniform_list(
                "subtree-rows",
                total,
                cx.processor(move |ws, range: std::ops::Range<usize>, _window, cx| {
                    range
                        .map(|i| {
                            let (id, depth, has_children) = flat[i];
                            crate::sidebar::row_slot_in(crate::sidebar::doc_row(ws, id, Slot::Subtree, depth, has_children, cx), ROW_X)
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&ws.subtree_list_scroll)
            .flex_1(),
        )
        .child(crate::design::scroll::bar("subtree-bar", ws.subtree_list_scroll.clone()))
        .child(crate::tree_drag::measure(&ws.drop_zones.subtree));
    crate::tree_drag::track(panel, cx)
}

/// The rows under `root`, in tree order with their depth (its children at
/// 0) and whether they have children. The children of a folded row (this
/// panel's own fold state) are left out.
pub(crate) fn flat_descendants(lib: &Library, folded: &HashSet<DocId>, root: DocId) -> Vec<Row> {
    let mut out = Vec::new();
    for &child in lib.children(root) {
        push(lib, folded, child, 0, &mut out);
    }
    out
}

fn push(lib: &Library, folded: &HashSet<DocId>, id: DocId, depth: usize, out: &mut Vec<Row>) {
    let children = lib.children(id);
    out.push((id, depth, !children.is_empty()));
    if folded.contains(&id) {
        return;
    }
    for &child in children {
        push(lib, folded, child, depth + 1, out);
    }
}

/// The root's name, and "+" for a new child. A row dropped here goes into
/// the root, last: it's measured for `tree_drag`.
fn header(ws: &Workspace, label: String, parent: Option<DocId>, ring: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let add_enabled = parent.is_some();
    div()
        .relative()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(16.))
        .pr(px(8.))
        .mb(px(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(crate::design::shape::ui_caption()))
                .text_color(color::muted_foreground())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.to_uppercase()),
        )
        .when(add_enabled, |d| {
            d.child(
                div()
                    .id("subtree-add-child")
                    .debug_selector(|| "subtree-add-child-box".into())
                    .relative()
                    .occlude()
                    .flex_shrink_0()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(crate::design::shape::radius_small()))
                    .text_size(px(14.))
                    .text_color(color::muted_foreground())
                    .cursor_control()
                    .hover(|d| d.bg(color::accent_hover()).text_color(color::foreground()))
                    .child("+")
                    .when(ring, |d| {
                        let at = ws.panel_key_row.clone();
                        d.child(
                            div()
                                .debug_selector(|| "panel-key-row".into())
                                .absolute()
                                .inset_0()
                                .rounded(px(crate::design::shape::radius_small()))
                                .border_2()
                                .border_color(color::ring())
                                .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).size_full()),
                        )
                    })
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        if let Some(p) = parent {
                            ws.add_child_in_place(p, crate::sidebar::Slot::Subtree, window, cx);
                        }
                    })),
            )
        })
        .child(crate::tree_drag::measure(&ws.drop_zones.subtree_header))
        .into_any_element()
}

/// "No children": quiet words, never ringed (the owner, on 1019); with
/// the keys here the ring is on the header's +.
fn empty_state() -> impl IntoElement {
    div()
        .debug_selector(|| "subtree-empty".into())
        .flex_none()
        .mx(px(ROW_X))
        .pl(px(16.0 - ROW_X))
        .py(px(4.))
        .text_size(px(crate::design::shape::ui_text()))
        .text_color(color::muted_foreground())
        .child("No children")
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in `gpui::test`, which shadows `#[test]`.
    use super::flat_descendants;
    use learning_skills_core::Library;
    use std::collections::HashSet;

    #[test]
    fn folding_a_row_hides_its_descendants_and_unfolding_brings_them_back() {
        let mut lib = Library::new();
        let root = lib.add_for_tests("root", None);
        let a = lib.add_for_tests("a", Some(root));
        let a1 = lib.add_for_tests("a1", Some(a));
        let a1x = lib.add_for_tests("a1x", Some(a1));
        let b = lib.add_for_tests("b", Some(root));
        let mut folded = HashSet::new();
        let all = vec![(a, 0, true), (a1, 1, true), (a1x, 2, false), (b, 0, false)];
        assert_eq!(flat_descendants(&lib, &folded, root), all);

        // A folded row still says it has children (its chevron shows).
        folded.insert(a);
        assert_eq!(flat_descendants(&lib, &folded, root), vec![(a, 0, true), (b, 0, false)]);
        // A fold further down is remembered while its parent is folded.
        folded.insert(a1);
        assert_eq!(flat_descendants(&lib, &folded, root), vec![(a, 0, true), (b, 0, false)]);
        folded.remove(&a);
        assert_eq!(flat_descendants(&lib, &folded, root), vec![(a, 0, true), (a1, 1, true), (b, 0, false)]);
        folded.remove(&a1);
        assert_eq!(flat_descendants(&lib, &folded, root), all);
    }
}
