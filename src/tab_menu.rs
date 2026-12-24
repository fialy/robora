//! A tab's right-click menu (right-click-menus.md): Close, Close Other
//! Tabs, Close Tabs to the Right, Reopen Closed Tab, Open to the Right,
//! Open in New Window, Reveal in Sidebar,
//! Quiz Me Out Loud, and the note's AI lock items, as its row's ⋯ has them. Drawn by
//! `sidebar::row_menu_overlay`, like every row menu.

use super::Workspace;
use crate::design::menu::{MenuItem, MenuSeparator, Popover};
use crate::sidebar::close_row_menu;
use gpui::{Context, ParentElement as _, Window};
use learning_skills_core::DocId;

impl Workspace {
    /// Close Other Tabs: only the tab on `id` is left, and shown.
    pub(crate) fn close_other_tabs(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_tabs(cx);
        let Some(i) = self.tabs.index_of(id) else { return };
        if self.tabs.close_others(i) {
            self.tabs_closed_shown(window, cx);
        }
    }

    /// Close Tabs to the Right of the tab on `id`; it's shown.
    pub(crate) fn close_tabs_to_the_right(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_tabs(cx);
        let Some(i) = self.tabs.index_of(id) else { return };
        if self.tabs.close_to_the_right(i) {
            self.tabs_closed_shown(window, cx);
        }
    }

    /// After tabs closed: the active one shown, the session saved, as
    /// `close_tab` does.
    fn tabs_closed_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_active_tab(window, cx);
        self.save_session(cx);
        cx.notify();
    }
}

/// The menu of the tab on `id`.
pub(crate) fn tab_menu(ws: &Workspace, id: DocId, cx: &mut Context<Workspace>) -> Option<Popover> {
    let i = ws.tabs.index_of(id)?;
    let n = ws.tabs.len();
    let lock = crate::ai_lock_ui::row_lock(ws, id, cx);
    Some(
        Popover::new(("tab-menu-pop", id.0 as usize))
            .child(
                MenuItem::new("tab-menu-close", "Close Tab").key(crate::shortcuts::key_of(&crate::app::CloseTab, cx)).disabled(!ws.tabs.closable()).on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    if let Some(i) = ws.tabs.index_of(id) {
                        ws.close_tab(i, window, cx);
                    }
                })),
            )
            .child(MenuItem::new("tab-menu-close-others", "Close Other Tabs").disabled(n <= 1).on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.close_other_tabs(id, window, cx);
            })))
            .child(MenuItem::new("tab-menu-close-right", "Close Tabs to the Right").disabled(i + 1 >= n).on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.close_tabs_to_the_right(id, window, cx);
            })))
            .child(MenuSeparator::new())
            .child(MenuItem::new("tab-menu-reopen", "Reopen Closed Tab").key(crate::shortcuts::key_of(&crate::app::ReopenClosedTab, cx)).disabled(!ws.tabs.has_closed()).on_click(cx.listener(
                |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.reopen_closed_tab(window, cx);
                },
            )))
            .child(MenuSeparator::new())
            .child(MenuItem::new("tab-menu-open-right", "Open to the Right").icon("columns-2").on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.open_to_the_right(id, window, cx);
            })))
            .child(MenuItem::new("tab-menu-new-window", "Open in New Window").icon("app-window").on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.open_in_new_window(Some(id), window, cx);
            })))
            .child(MenuItem::new("tab-menu-reveal", "Reveal in Sidebar").on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.reveal_in_sidebar(id, cx);
            })))
            .child(MenuSeparator::new())
            .child(crate::ask_about::menu_item(ws, "tab-menu-ask", id, close_row_menu, cx))
            .child(crate::quiz::menu_item(ws, "tab-menu-quiz", id, close_row_menu, cx))
            .children(crate::ai_lock_ui::row_menu_items(id, lock, close_row_menu, cx)),
    )
}
