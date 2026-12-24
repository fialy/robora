//! The app's data, with one owner for all windows (`docs/design/windows.md`
//! §1): the library and what goes with it live here, in an `Entity` held in
//! a GPUI global, and every `Workspace` keeps a handle to it.

use crate::{persistence, study};
use gpui::{App, AppContext, Entity, Global};
use learning_skills_core::{DocId, Library};
use std::collections::{HashMap, HashSet};

/// The data every window shares.
pub struct Shared {
    pub library: Library,
    /// Notes made with "New note" in this session: one left blank is
    /// removed when you leave it (`drop_if_left_blank`).
    pub made_here: HashSet<DocId>,
    /// Notes deleted here in this session, and what each was under: where
    /// a window or pane that showed one goes (`next_after_gone`).
    pub was_under: HashMap<DocId, DocId>,
    /// Study sessions migrated from the plugin. Loaded once per launch.
    pub study: study::StudyLog,
    /// The study session running or paused now, if any.
    pub active_session: Option<study::ActiveSession>,
    /// The session the Mac's sleep paused (its id): the wake resumes only
    /// that one, once, and only if it's still paused. A new launch knows
    /// of none, so a session left so starts paused.
    pub sleep_paused: Option<i64>,
    /// Saved chats, most recently updated first (the sidebar's Chats tab).
    pub chats: Vec<persistence::ChatSummary>,
    /// The hub phones sync with, while it's on (`phone`).
    pub phone_hub: Option<crate::phone::PhoneHub>,
    /// Pinned docs, in user-chosen order. Rendered as a separate section
    /// above the main tree.
    pub pinned: Vec<DocId>,
    /// Which docs are collapsed in the sidebar (children hidden).
    pub collapsed: HashSet<DocId>,
    /// Which docs are folded in the right (subtree) panel; separate from
    /// the sidebar's. Saved in meta as `subtree.collapsed`.
    pub subtree_collapsed: HashSet<DocId>,
    /// The app's one AI chat (windows.md §5), with its running turn.
    pub chat: Entity<crate::chat::Chat>,
    /// The recording into a note that's running, if any: the app's, so it
    /// ends well whatever is open (`recording`).
    pub recording: Option<crate::recording::Running>,
    /// Recordings that play or are paused in the middle (`clip`), and the
    /// clock that runs while one plays or records.
    pub clips: Vec<crate::clip::Clip>,
    pub clip_clock: Option<gpui::Task<()>>,
    /// The window that was active last: where the AI's calls go while
    /// the app is in the background (ai-control.md §1, windows.md §6).
    pub last_active: Option<gpui::AnyWindowHandle>,
    /// Who's signed in, for packs (`packs_ui`): every window shows the same.
    pub account: crate::account_client::AccountState,
}

struct AppShared(Entity<Shared>);

impl Global for AppShared {}

/// The app's one `Shared`: the one made already, or (the first time) the
/// one `make` builds.
pub fn get_or_init(cx: &mut App, make: impl FnOnce(&mut App) -> Shared) -> Entity<Shared> {
    if let Some(AppShared(shared)) = cx.try_global::<AppShared>() {
        return shared.clone();
    }
    let shared = make(cx);
    let entity = cx.new(|_| shared);
    cx.set_global(AppShared(entity.clone()));
    entity
}

/// The app's one `Shared`, once the first window has made it.
pub fn get(cx: &App) -> Option<Entity<Shared>> {
    cx.try_global::<AppShared>().map(|AppShared(shared)| shared.clone())
}

/// Run `f` on every window's workspace except `me`'s (windows.md §1.1),
/// the only loop over windows. Two traps are avoided: a window already on
/// the stack (the caller's, inside its own window update) is skipped, as
/// `update_window` reports it instead of panicking as a read would; and
/// `me` is skipped before it's touched, since updating the workspace
/// that's running this would panic too.
pub fn for_other_windows(
    cx: &mut App,
    me: gpui::EntityId,
    mut f: impl FnMut(&mut crate::app::Workspace, &mut gpui::Window, &mut gpui::Context<crate::app::Workspace>),
) {
    for handle in cx.windows() {
        let _ = cx.update_window(handle, |root, window, cx| {
            if root.entity_id() == me {
                return;
            }
            if let Ok(ws) = root.downcast::<crate::app::Workspace>() {
                ws.update(cx, |ws, cx| f(ws, window, cx));
            }
        });
    }
}
