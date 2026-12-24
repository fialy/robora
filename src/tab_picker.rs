//! ␣␣ in Vim's Normal mode: a card over the open tabs, as "Move to…" is
//! over the tree. The tabs in the bar's order, each with its parents; the
//! tab shown before this one picked (else the next), so ␣␣ Return flips
//! between two tabs. Typing filters by title; ↑ ↓ and Vim's list keys
//! pick (`list_keys`), Return goes to the tab, Escape closes.

use crate::app::Workspace;
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer, alpha, color, icon};
use crate::list_keys::{Does, ListKeys, Step};
use crate::sidebar::{ICON_GAP, ROW_H, ROW_ICON, ROW_R, TEXT};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::DocId;
use learning_skills_core::search::query_words;

const CARD_W: f32 = 420.;
const LIST_MAX_H: f32 = 360.;
const PAD: f32 = 12.;

pub struct TabPicker {
    field: Entity<TextField>,
    keys: ListKeys,
    /// The picked tab's note (`None`: nothing matches).
    picked: Option<DocId>,
    scroll: ScrollHandle,
    _events: Subscription,
}

/// A row: a tab's note, its title, and its parents ("Projects / Rust").
struct Row {
    id: DocId,
    title: String,
    path: Option<String>,
    current: bool,
}

fn title_of(ws: &Workspace, id: DocId, cx: &App) -> String {
    let t = ws.lib(cx).get(id).map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text)).unwrap_or_default();
    if t.is_empty() { "Untitled".into() } else { t }
}

/// The open tabs whose titles have every typed word, in the bar's order.
fn rows(ws: &Workspace, p: &TabPicker, cx: &App) -> Vec<Row> {
    let words = query_words(p.field.read(cx).query());
    let active = ws.tabs.active();
    ws.tabs
        .tabs()
        .iter()
        .enumerate()
        .filter(|(_, t)| ws.lib(cx).contains(t.id))
        .map(|(i, t)| (i, t.id, title_of(ws, t.id, cx)))
        .filter(|(_, _, title)| {
            let l = title.to_lowercase();
            words.iter().all(|w| l.contains(w.as_str()))
        })
        .map(|(i, id, title)| {
            let mut up = Vec::new();
            let mut a = ws.lib(cx).parent(id);
            while let Some(x) = a {
                up.push(title_of(ws, x, cx));
                a = ws.lib(cx).parent(x);
            }
            up.reverse();
            Row { id, title, path: (!up.is_empty()).then(|| up.join(" / ")), current: i == active }
        })
        .collect()
}

/// The rows' notes and the picked one, for the tests.
#[cfg(test)]
pub(crate) fn listed(ws: &Workspace, cx: &App) -> Option<(Vec<DocId>, Option<DocId>)> {
    let p = ws.tab_picker.as_ref()?;
    Some((rows(ws, p, cx).iter().map(|r| r.id).collect(), p.picked))
}

impl Workspace {
    /// ␣␣: the card, the tab before this one picked (closed since: the
    /// next). With one tab, a notice instead.
    pub(crate) fn open_tab_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_tabs(cx);
        let tabs = self.tabs.tabs();
        if tabs.len() < 2 {
            return self.editor.update(cx, |ed, cx| ed.show_notice("Only one tab is open".into(), cx));
        }
        let active = self.tabs.active();
        let before = self.previous_tab.filter(|&d| self.tabs.index_of(d).is_some_and(|i| i != active));
        let picked = before.or_else(|| tabs.get((active + 1) % tabs.len()).map(|t| t.id));
        let field = cx.new(|cx| TextField::new(cx).placeholder("Filter tabs\u{2026}"));
        let events = cx.subscribe_in(&field, window, |ws, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit { .. } => ws.take_tab_picked(window, cx),
            TextFieldEvent::Cancel => ws.close_tab_picker(window, cx),
            // A filter picks its first match.
            TextFieldEvent::Changed => {
                let first = ws.tab_picker.as_ref().map(|p| rows(ws, p, cx).first().map(|r| r.id));
                if let (Some(p), Some(first)) = (ws.tab_picker.as_mut(), first) {
                    p.picked = first;
                    p.scroll.scroll_to_item(0);
                }
                cx.notify();
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        let keys = ListKeys::new(&field, cx);
        let events = Subscription::join(events, keys.watch(window, cx));
        self.tab_picker = Some(TabPicker { field, keys, picked, scroll: ScrollHandle::new(), _events: events });
        cx.notify();
    }

    pub(crate) fn close_tab_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_picker.take().is_some() {
            self.refocus_editor(window, cx);
        }
        cx.notify();
    }

    /// Go to the picked tab, and close.
    fn take_tab_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tab_picker.as_ref().and_then(|p| p.picked) else { return };
        self.close_tab_picker(window, cx);
        if let Some(i) = self.tabs.index_of(id) {
            self.switch_tab(i, window, cx);
        }
    }

    fn tab_pick_step(&mut self, to: Step, cx: &mut Context<Self>) {
        let Some(p) = self.tab_picker.as_ref() else { return };
        let list = rows(self, p, cx);
        let at = p.picked.and_then(|t| list.iter().position(|r| r.id == t));
        let Some(i) = to.from(at, list.len(), &p.scroll) else { return };
        let id = list[i].id;
        if let Some(p) = self.tab_picker.as_mut() {
            p.picked = Some(id);
            p.scroll.scroll_to_item(i);
        }
        cx.notify();
    }
}

pub fn render(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let p = ws.tab_picker.as_ref()?;
    let vim = ws.editor.read(cx).vim.on;
    let does = Does { step: Workspace::tab_pick_step, take: Workspace::take_tab_picked, close: Workspace::close_tab_picker };
    let card = p.keys.card(crate::design::dialog::surface("tab-card"), vim, does, window, cx);
    let items: Vec<AnyElement> = rows(ws, p, cx)
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            let picked = p.picked == Some(r.id);
            let id = r.id;
            div()
                .id(("tab-row", i))
                .when(picked, |d| d.debug_selector(|| "tab-row-picked".into()))
                .h(px(ROW_H))
                .flex_none()
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(ROW_R))
                .text_size(px(TEXT))
                .cursor_control()
                .when(picked, |d| d.bg(color::sidebar_selected()).text_color(color::sidebar_text_on()))
                .when(!picked, |d| d.text_color(color::sidebar_text()).hover(|s| s.bg(color::sidebar_hover())))
                .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().child(icon("file-text", ROW_ICON, color::sidebar_text())))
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
                    d.child(div().flex_none().pl(px(8.)).text_size(px(crate::design::shape::ui_caption())).text_color(color::muted_foreground()).child("open now"))
                })
                .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                    if let Some(p) = ws.tab_picker.as_mut() {
                        p.picked = Some(id);
                    }
                    if ev.click_count() >= 2 {
                        ws.take_tab_picked(window, cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
        })
        .collect();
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
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_tab_picker(window, cx)))
            .child(
                card.w(px(CARD_W))
                    .child(div().px(px(PAD + 4.)).pt(px(PAD + 2.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Switch to a tab"))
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
                            .id("tab-list")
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
                                d.child(div().py(px(24.)).flex().justify_center().text_size(px(TEXT)).text_color(color::muted_foreground()).child("No matching tabs"))
                            }),
                    ),
            )
            .into_any_element(),
    )
}
