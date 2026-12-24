//! "Move to…" from a doc row's ⋯ menu: a centred card, as ⌘K's search
//! is, listing where the note can go. "Top level" first, then the tree,
//! foldable, with the note's ancestors open and its parent marked
//! "current"; typing filters it to a flat list of matching titles, each
//! with its path. The note itself and everything under it aren't listed:
//! it can't go into itself.
//!
//! ↑ ↓ pick, Return moves, Esc closes (the keys, Vim's too: `list_keys`); a click picks, a double click moves.
//! The move goes through `Workspace::move_doc_to`, as a drop does, and puts
//! the note last among its new siblings.

use crate::app::Workspace;
use crate::design::menu::MenuItem;
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer, alpha, color, icon};
use crate::list_keys::{Does, ListKeys, Step};
use crate::sidebar::{Slot, ICON_GAP, INDENT_UNIT, ROW_H, ROW_ICON, ROW_R, TEXT};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::DocId;
use learning_skills_core::tree_drop::DropAt;
use std::collections::HashSet;

/// The card: as wide as a sidebar and a half, rows as the sidebar's.
const CARD_W: f32 = 420.;
const LIST_MAX_H: f32 = 360.;
const PAD: f32 = 12.;
const CHEVRON_BOX: f32 = 16.;
const CHEVRON_ICON: f32 = 12.;

pub struct MovePicker {
    /// The note being moved.
    pub id: DocId,
    /// The panel it was opened from, which shows where the note lands.
    slot: Slot,
    field: Entity<TextField>,
    keys: ListKeys,
    /// Notes shown open in the tree (not the sidebar's folds).
    expanded: HashSet<DocId>,
    /// The picked row: `Some(None)` the top level; `None` nothing yet.
    target: Option<Option<DocId>>,
    scroll: ScrollHandle,
    _events: Subscription,
}

/// A row of the list: where it moves the note to (`None`: the top level).
struct Row {
    target: Option<DocId>,
    depth: usize,
    title: String,
    /// The parent path, when filtering ("Projects / Rust").
    path: Option<String>,
    kids: bool,
    open: bool,
    current: bool,
}

/// The rows' notes and which is picked, for the tests of its keys.
#[cfg(test)]
pub(crate) fn listed(ws: &Workspace, cx: &App) -> Option<(Vec<Option<DocId>>, Option<usize>, String)> {
    let p = ws.move_picker.as_ref()?;
    let list: Vec<_> = rows(ws, p, cx).iter().map(|r| r.target).collect();
    let at = p.target.and_then(|t| list.iter().position(|r| *r == t));
    Some((list, at, p.field.read(cx).query().to_string()))
}

#[cfg(test)]
pub(crate) fn field_of(ws: &Workspace) -> Entity<TextField> {
    ws.move_picker.as_ref().expect("open").field.clone()
}

fn title_of(ws: &Workspace, id: DocId, cx: &App) -> String {
    let t = ws
        .lib(cx)
        .get(id)
        .map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text))
        .unwrap_or_default();
    if t.is_empty() { "Untitled".into() } else { t }
}

/// What the picker lists now. Walks the library, but only while it's open
/// and only on its own renders and keys.
fn rows(ws: &Workspace, p: &MovePicker, cx: &App) -> Vec<Row> {
    let parent = ws.lib(cx).parent(p.id);
    let q = p.field.read(cx).query().trim().to_lowercase();
    let mut out = Vec::new();
    if q.is_empty() {
        out.push(Row {
            target: None,
            depth: 0,
            title: "Top level".into(),
            path: None,
            kids: false,
            open: false,
            current: parent.is_none(),
        });
    }
    // Depth-first, skipping the moved note's subtree.
    let mut stack: Vec<(DocId, usize)> = ws.lib(cx).roots().iter().rev().map(|&r| (r, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        if id == p.id {
            continue;
        }
        let kids: Vec<DocId> = ws.lib(cx).children(id).iter().copied().filter(|&k| k != p.id).collect();
        let open = p.expanded.contains(&id);
        let title = title_of(ws, id, cx);
        if q.is_empty() {
            out.push(Row { target: Some(id), depth, title, path: None, kids: !kids.is_empty(), open, current: parent == Some(id) });
            if !open {
                continue;
            }
        } else if title.to_lowercase().contains(&q) {
            let mut path = Vec::new();
            let mut a = ws.lib(cx).parent(id);
            while let Some(x) = a {
                path.push(title_of(ws, x, cx));
                a = ws.lib(cx).parent(x);
            }
            path.reverse();
            out.push(Row {
                target: Some(id),
                depth: 0,
                title,
                path: (!path.is_empty()).then(|| path.join(" / ")),
                kids: false,
                open: false,
                current: parent == Some(id),
            });
        }
        // Filtering: every note, open or folded.
        stack.extend(kids.into_iter().rev().map(|k| (k, depth + 1)));
    }
    out
}

/// "Move to…" in the open note's ⋯ menu and right-click menu, after New
/// Child: the row menu's picker for `id`, by the same call, so every move
/// from it goes through `move_doc_to` (the lock checks). `close` closes
/// the menu.
pub(crate) fn menu_item(
    elem: &'static str,
    id: DocId,
    close: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> MenuItem {
    MenuItem::new(elem, "Move to\u{2026}").icon("folder-input").on_click(cx.listener(move |ws, _, window, cx| {
        close(ws, window, cx);
        ws.open_move(id, Slot::Tree, window, cx);
    }))
}

impl Workspace {
    /// Open "Move to…" for `id`, its filter focused.
    pub fn open_move(&mut self, id: DocId, slot: Slot, window: &mut Window, cx: &mut Context<Self>) {
        if !self.lib(cx).contains(id) {
            return;
        }
        let field = cx.new(|cx| TextField::new(cx).placeholder("Filter\u{2026}"));
        let events = cx.subscribe_in(&field, window, |ws, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit { .. } => ws.commit_move(window, cx),
            TextFieldEvent::Cancel => ws.close_move(window, cx),
            // A filter picks its first match.
            TextFieldEvent::Changed => {
                let first = ws.move_picker.as_ref().map(|p| rows(ws, p, cx).first().map(|r| r.target));
                if let (Some(p), Some(first)) = (ws.move_picker.as_mut(), first) {
                    p.target = first;
                    p.scroll.scroll_to_item(0);
                }
                cx.notify();
            }
        });
        // The way to where it is now, open.
        let mut expanded = HashSet::new();
        let mut a = self.lib(cx).parent(id);
        while let Some(x) = a {
            expanded.insert(x);
            a = self.lib(cx).parent(x);
        }
        window.focus(&field.focus_handle(cx), cx);
        let keys = ListKeys::new(&field, cx);
        let events = Subscription::join(events, keys.watch(window, cx));
        self.move_picker = Some(MovePicker { id, slot, field, keys, expanded, target: None, scroll: ScrollHandle::new(), _events: events });
        cx.notify();
    }

    pub fn close_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.move_picker.take().is_some() {
            self.refocus_editor(window, cx);
        }
        cx.notify();
    }

    /// Move the note to the picked row (last among its children), and close.
    pub fn commit_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, slot, Some(target))) = self.move_picker.as_ref().map(|p| (p.id, p.slot, p.target)) else { return };
        let at = match target {
            Some(t) => DropAt::Into(t),
            None => DropAt::End,
        };
        self.move_doc_to(id, at, slot, cx);
        self.close_move(window, cx);
    }

    /// Another row picked (from none: the first).
    fn pick_step(&mut self, to: Step, cx: &mut Context<Self>) {
        let Some(p) = self.move_picker.as_ref() else { return };
        let list = rows(self, p, cx);
        let at = p.target.and_then(|t| list.iter().position(|r| r.target == t));
        let Some(i) = to.from(at, list.len(), &p.scroll) else { return };
        let target = list[i].target;
        if let Some(p) = self.move_picker.as_mut() {
            p.target = Some(target);
            p.scroll.scroll_to_item(i);
        }
        cx.notify();
    }
}

pub fn render(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let p = ws.move_picker.as_ref()?;
    let vim = ws.editor.read(cx).vim.on;
    let does = Does { step: Workspace::pick_step, take: Workspace::commit_move, close: Workspace::close_move };
    let card = p.keys.card(crate::design::dialog::surface("move-card"), vim, does, window, cx);
    let list = rows(ws, p, cx);
    let title = title_of(ws, p.id, cx);
    let filtering = !p.field.read(cx).query().trim().is_empty();
    let can_move = p.target.is_some();

    let items = list.into_iter().enumerate().map(|(i, r)| {
        let picked = p.target == Some(r.target);
        let target = r.target;
        let row = div()
            .id(("move-row", i))
            .when(picked, |d| d.debug_selector(|| "move-row-picked".into()))
            .h(px(ROW_H))
            .flex_none()
            .pl(px(6. + r.depth as f32 * INDENT_UNIT))
            .pr(px(8.))
            .flex()
            .items_center()
            .rounded(px(ROW_R))
            .text_size(px(TEXT))
            .cursor_control()
            .when(picked, |d| d.bg(color::sidebar_selected()).text_color(color::sidebar_text_on()))
            .when(!picked, |d| d.text_color(color::sidebar_text()).hover(|s| s.bg(color::sidebar_hover())))
            .child({
                let chevron = div().id(("move-chevron", i)).size(px(CHEVRON_BOX)).flex_none().flex().items_center().justify_center();
                match target {
                    Some(t) if r.kids && !filtering => chevron
                        .rounded(px(crate::design::shape::radius_small()))
                        .hover(|s| s.bg(color::sidebar_hover()))
                        .child(icon(if r.open { "chevron-down" } else { "chevron-right" }, CHEVRON_ICON, color::sidebar_chevron()))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(p) = ws.move_picker.as_mut()
                                && !p.expanded.remove(&t)
                            {
                                p.expanded.insert(t);
                            }
                            cx.notify();
                        })),
                    _ => chevron,
                }
            })
            .child(
                div()
                    .size(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(if target.is_none() { "folder" } else { "file-text" }, ROW_ICON, color::sidebar_text())),
            )
            .child(
                div()
                    .pl(px(ICON_GAP))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().flex_none().max_w_full().overflow_hidden().text_ellipsis().child(r.title))
                    .children(r.path.map(|path| {
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_size(px(crate::design::shape::ui_caption()))
                            .text_color(alpha(color::muted_foreground(), 0.8))
                            .child(path)
                    })),
            )
            .when(r.current, |d| {
                d.child(div().flex_none().pl(px(8.)).text_size(px(crate::design::shape::ui_caption())).text_color(color::muted_foreground()).child("current"))
            })
            .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                if let Some(p) = ws.move_picker.as_mut() {
                    p.target = Some(target);
                }
                if ev.click_count() >= 2 {
                    ws.commit_move(window, cx);
                }
                cx.notify();
            }));
        row.into_any_element()
    });
    let items: Vec<AnyElement> = items.collect();
    let empty = items.is_empty();

    Some(
        div()
            .absolute()
            .inset_0()
            .bg(color::scrim())
            // The note behind isn't under the pointer: its glide, hover
            // and clicks stay out (as Deleted Notes' backdrop).
            .occlude()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(96.))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_move(window, cx)))
            .child(
                card.w(px(CARD_W))
                    .child(
                        div()
                            .px(px(PAD + 4.))
                            .pt(px(PAD + 2.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("Move \u{201c}{title}\u{201d} to\u{2026}")),
                    )
                    .child(
                        div()
                            .mx(px(PAD))
                            .mt(px(10.))
                            .px(px(8.))
                            .py(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(crate::design::shape::radius()))
                            .bg(color::field())
                            .border_1()
                            .border_color(color::field_edge(color::border()))
                            .map(|d| crate::design::text_field::ring(d, crate::design::text_field::has_keys(&p.field, window, cx)))
                            .text_size(px(crate::design::shape::ui_text()))
                            .child(icon("search", 14., color::muted_foreground()))
                            .child(div().flex_1().min_w_0().flex().child(p.field.clone()))
                            .children(p.keys.hint(window)),
                    )
                    .child(
                        div()
                            .id("move-list")
                            .debug_selector(|| "move-list".into())
                            .track_scroll(&p.scroll)
                            .overflow_y_scroll()
                            .max_h(px(LIST_MAX_H))
                            .px(px(PAD - 4.))
                            .py(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .map(|d| p.keys.list(d))
                            .children(items)
                            .when(empty, |d| {
                                d.child(
                                    div()
                                        .py(px(24.))
                                        .flex()
                                        .justify_center()
                                        .text_size(px(TEXT))
                                        .text_color(color::muted_foreground())
                                        .child("No matching notes"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .px(px(PAD))
                            .py(px(10.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .border_t_1()
                            .border_color(color::border())
                            .child(button("move-cancel", "Cancel", false, true, cx.listener(|ws, _, window, cx| ws.close_move(window, cx))))
                            .child(button("move-ok", "Move", true, can_move, cx.listener(|ws, _, window, cx| ws.commit_move(window, cx)))),
                    ),
            )
            .into_any_element(),
    )
}

fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let kind = if primary { crate::design::button::Kind::Primary } else { crate::design::button::Kind::Secondary };
    crate::design::button::button(id, label, kind, enabled).when(enabled, |d| d.on_click(on_click))
}
