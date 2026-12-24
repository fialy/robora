//! A File block (vault-attachments.md, "Decided"): a row with the kind,
//! the name and the size. A click opens it as `store::files::open` says,
//! checked at that moment: in the Mac's default app, in TextEdit for text
//! and code (never run), or only shown in the Finder.

use super::Editor;
use crate::design::{Pointer, color};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::BlockId;
use learning_skills_store::files::{self, Open};

/// The row for File block `id`, its file `path` (a name in
/// `assets/files/`) shown as `name`.
pub(super) fn file_row(id: BlockId, path: &str, name: &str, cx: &mut Context<Editor>) -> AnyElement {
    let assets = crate::persistence::assets_dir();
    let here = files::path_in(&assets, path);
    let size = here.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| files::size_text(m.len()));
    let shown = if name.trim().is_empty() { path.to_string() } else { name.to_string() };
    let kind = files::kind_word(path);
    let path = path.to_string();
    div()
        .id(("file-row", id.0 as usize))
        .debug_selector(move || format!("file-row-{}", id.0))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(color::border())
        .text_size(px(crate::design::shape::ui_text()))
        .cursor_control()
        .hover(|d| d.bg(color::muted()))
        .child(div().flex_none().text_color(color::muted_foreground()).child(kind))
        .child(div().flex_1().min_w_0().truncate().text_color(color::foreground()).child(shown))
        .child(
            div()
                .flex_none()
                .text_color(color::muted_foreground())
                .child(size.unwrap_or_else(|| "Not on this Mac".into())),
        )
        .when(here.is_none(), |d| d.opacity(0.7))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |ed, _, _, cx| {
            let what = files::open(&crate::persistence::assets_dir(), &path);
            if let Open::Refused(why) = &what {
                ed.show_notice(format!("Couldn't open the file: {why}"), cx);
            }
            run(&what);
        }))
        .into_any_element()
}

/// What `open` would be run with, if anything.
pub(crate) fn command(what: &Open) -> Option<Vec<String>> {
    let s = |p: &std::path::Path| p.to_string_lossy().to_string();
    match what {
        Open::Default(p) => Some(vec![s(p)]),
        Open::TextEditor(p) => Some(vec!["-a".into(), "TextEdit".into(), s(p)]),
        Open::FinderOnly(p) => Some(vec!["-R".into(), s(p)]),
        Open::Refused(_) => None,
    }
}

#[cfg(test)]
thread_local! {
    /// The `open` commands a test's clicks would have run.
    pub(crate) static OPENED: std::cell::RefCell<Vec<Vec<String>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn run(what: &Open) {
    let Some(args) = command(what) else { return };
    #[cfg(test)]
    OPENED.with(|o| o.borrow_mut().push(args));
    #[cfg(not(test))]
    {
        let _ = std::process::Command::new("open").args(&args).spawn();
    }
}
