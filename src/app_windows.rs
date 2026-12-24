//! Every window kept and brought back (windows.md §3), on `window_list`.
//!
//! Any window's change to what it shows (`save_session`) or where it is
//! (`window_moved`) asks for the list to be written about a second later,
//! from no window's update, so every window can be read. Quitting writes it
//! at once, with every window. A window closed while others stay leaves
//! the list; the last window closed stays in it (the app quits with it).

use super::Workspace;
use crate::persistence;
use crate::window_list::{self, PaneTabs, WindowState};
use gpui::{App, AppContext as _, Context, EntityId, Task, TaskExt as _, Window};
use std::cell::{Cell, RefCell};

thread_local! {
    /// The list as last written, so an unchanged one isn't written again.
    static WRITTEN: RefCell<Option<String>> = const { RefCell::new(None) };
    static PENDING: RefCell<Option<Task<()>>> = const { RefCell::new(None) };
    /// The app is quitting: the windows closing now stay in the list.
    static QUITTING: Cell<bool> = const { Cell::new(false) };
}

/// Write the list about a second from now (again from now if asked again).
pub(crate) fn save_soon(cx: &App) {
    if QUITTING.get() {
        return;
    }
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
        cx.update(|cx| save_now(None, cx));
    });
    PENDING.with(|p| *p.borrow_mut() = Some(task));
}

/// Write the list now: every window's state, `me` (in an update, so not
/// reachable through its window) included when given. Never an empty list.
fn save_now(me: Option<(EntityId, &Workspace)>, cx: &mut App) {
    let mut all: Vec<(EntityId, WindowState)> = Vec::new();
    if let Some((id, ws)) = me {
        all.push((id, ws.window_state(cx)));
    }
    let skip = me.map(|(id, _)| id);
    for handle in cx.windows() {
        let _ = cx.update_window(handle, |root, _, cx| {
            if Some(root.entity_id()) == skip {
                return;
            }
            if let Ok(ws) = root.downcast::<Workspace>() {
                let state = ws.read(cx).window_state(cx);
                all.push((ws.entity_id(), state));
            }
        });
    }
    if all.is_empty() {
        return;
    }
    // In the order the windows were made: the first is the one the app
    // opens with.
    all.sort_by_key(|(id, _)| *id);
    let states: Vec<WindowState> = all.into_iter().map(|(_, s)| s).take(window_list::MAX_WINDOWS).collect();
    let text = window_list::to_meta(&states);
    if WRITTEN.with(|w| w.borrow().as_deref() == Some(text.as_str())) {
        return;
    }
    persistence::write_meta(window_list::KEY, &text);
    WRITTEN.with(|w| *w.borrow_mut() = Some(text));
}

/// ⌘Q: every window, as it is now.
pub(crate) fn quitting(me: EntityId, ws: &Workspace, cx: &mut App) {
    if !QUITTING.replace(true) {
        PENDING.with(|p| p.borrow_mut().take());
    }
    save_now(Some((me, ws)), cx);
}

/// Window `me` closed. With others still open it leaves the list: its
/// `save_session` asked for the list, written once it's gone. The last one
/// stays, as the app quits with it: written now, with what changed in it
/// this last second.
pub(crate) fn closed(me: EntityId, ws: &Workspace, cx: &mut App) {
    if QUITTING.get() {
        return;
    }
    let mut others = false;
    crate::shared::for_other_windows(cx, me, |_, _, _| others = true);
    if !others {
        save_now(Some((me, ws)), cx);
    }
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    QUITTING.set(false);
    WRITTEN.with(|w| *w.borrow_mut() = None);
    PENDING.with(|p| p.borrow_mut().take());
}

impl Workspace {
    /// This window as kept: its place, panels, panes and their tabs.
    pub(crate) fn window_state(&self, cx: &App) -> WindowState {
        let lib = &self.shared.read(cx).library;
        // The focused pane's tabs, with its note and history as they are now.
        let mut shown = self.tabs.clone();
        shown.store_active(self.current, &self.nav_history, self.nav_cursor, lib);
        let tabs_of = |t: &crate::tabs::Tabs| PaneTabs { tabs: t.tabs().to_vec(), active: t.active() };
        let panes = self
            .panes
            .layout
            .leaves()
            .into_iter()
            .filter_map(|id| {
                if id == self.panes.focused {
                    Some((id, tabs_of(&shown)))
                } else {
                    self.panes.parked.get(&id).map(|p| (id, tabs_of(&p.tabs)))
                }
            })
            .collect();
        WindowState {
            place: self.session.window.clone(),
            sidebar_open: self.sidebar_open,
            sidebar_width: self.sidebar_width,
            subtree_open: self.subtree_open,
            right_width: self.right_width,
            agent_open: self.agent_open,
            agent_width: self.agent_width,
            layout: self.panes.layout.clone(),
            focused: self.panes.focused,
            panes,
        }
    }

    /// A window brought back at launch: `state`'s panels, panes and tabs,
    /// each pane showing its shown tab's note.
    pub(crate) fn apply_window_state(&mut self, state: WindowState, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = state.sidebar_open;
        self.subtree_open = state.subtree_open;
        self.agent_open = state.agent_open;
        if state.sidebar_width > 0. {
            self.sidebar_width = state.sidebar_width;
        }
        if state.right_width > 0. {
            self.right_width = state.right_width;
        }
        if state.agent_width > 0. {
            self.agent_width = state.agent_width;
        }
        let restored = |p: PaneTabs, ws: &Workspace, cx: &App| crate::tabs::Tabs::restored(p.tabs, p.active, &ws.shared.read(cx).library);
        for (id, p) in state.panes {
            let Some(tabs) = restored(p, self, cx) else { continue };
            if id == state.focused {
                self.tabs = tabs;
                self.show_active_tab(window, cx);
                continue;
            }
            let Some(tab) = tabs.active_tab().cloned() else { continue };
            let mut pane = self.new_pane(tab.id, cx);
            pane.nav_history = tab.history;
            pane.nav_cursor = tab.cursor;
            pane.tabs = tabs;
            self.panes.parked.insert(id, pane);
        }
        self.panes.restore(state.layout, state.focused);
        self.save_session(cx);
        cx.notify();
    }

    /// At launch, in the window the app opens with: the first window kept
    /// is brought back here, and the others each in a window of its own.
    /// Nothing kept (or nothing left to show): as before.
    pub(crate) fn bring_back_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kept) = persistence::read_meta(window_list::KEY) else { return };
        let mut states = window_list::from_meta(&kept, &self.shared.read(cx).library).into_iter();
        let Some(first) = states.next() else { return };
        self.apply_window_state(first, window, cx);
        let rest: Vec<WindowState> = states.collect();
        if rest.is_empty() {
            return;
        }
        // Once this window is made: a window can't open inside another's
        // making.
        cx.defer(move |cx| {
            for state in rest {
                let opts = gpui::WindowOptions { focus: false, ..crate::window_options_for(state.place.clone(), cx) };
                cx.open_window(opts, move |window, cx| cx.new(|cx| Workspace::restored_in(state, window, cx)))
                    .detach_and_log_err(cx);
            }
        });
    }

    /// A window brought back after the first: `state` on its own window.
    pub(crate) fn restored_in(state: WindowState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = state.panes.iter().find(|(id, _)| *id == state.focused).and_then(|(_, p)| p.tabs.get(p.active)).map(|t| t.id);
        let mut ws = Self::new_window_in(first, window, cx);
        ws.apply_window_state(state, window, cx);
        ws
    }
}

#[cfg(test)]
#[path = "app_windows_tests.rs"]
mod tests;
