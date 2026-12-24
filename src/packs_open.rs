//! "Open in Robora" (`docs/design/public-notes.md` §9): a pack page's
//! `robora://pack/<id>` link opens the pack in Find packs, ready for
//! Download…. The link is checked here, at the boundary
//! (`learning_skills_packs::pack_from_link`: the scheme, `pack/`, and an
//! id of exactly `pk_` and 32 lower-case hex digits); anything else is
//! ignored. The download itself goes through Download…'s checked zip.
//!
//! macOS hands the links to the app (GPUI's `on_open_urls`, registered in
//! the Info.plist), off the app's own context: they come through a
//! channel to the window in front.

use crate::app::Workspace;
use gpui::*;

/// Start taking links: call before `run`. `start` is called inside it.
pub fn listen(app: &Application) -> async_channel::Receiver<Vec<String>> {
    let (tx, rx) = async_channel::unbounded();
    app.on_open_urls(move |urls| {
        let _ = tx.send_blocking(urls);
    });
    rx
}

/// Hand each link that comes to the window in front.
pub fn start(rx: async_channel::Receiver<Vec<String>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(urls) = rx.recv().await {
            cx.update(|cx| {
                for url in urls {
                    let Some(w) = crate::mcp_bridge::call_window(cx) else { continue };
                    let _ = w.update(cx, |ws, window, cx| {
                        open_link(ws, &url, window, cx);
                        window.activate_window();
                    });
                }
            });
        }
    })
    .detach();
}

/// Open `link`'s pack in Find packs. False for anything not a pack link.
pub fn open_link(ws: &mut Workspace, link: &str, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    let Some(id) = learning_skills_packs::pack_from_link(link) else { return false };
    ws.open_find_packs(window, cx);
    if let Some(v) = ws.packs.find_view() {
        v.update(cx, |v, cx| v.open_pack_id(id, window, cx));
    }
    true
}

#[cfg(test)]
#[path = "packs_open_tests.rs"]
mod tests;
