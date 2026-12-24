//! What he sees of the files he hands the AI (`docs/design/ai-read-files.md`
//! §1): a chip above the composer for each file waiting for his message
//! (its name, kind and size, the long-document warning, and an ×), a
//! line for each one that wasn't taken (until he types again), the
//! button that opens the system's open panel, and dropping or pasting
//! files on the panel. All of them go to `Chat::hand_over_*`.

use crate::app::Workspace;
use crate::design::tooltip::Tipped;
use crate::design::{Pointer, color, icon, shape};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::path::PathBuf;

const CHIP: f32 = 28.;
const GAP: f32 = 4.;
/// The button's tooltip and VoiceOver label.
pub const ADD_LABEL: &str = "Add a File";
/// A picture pasted from the clipboard (a screenshot) is named this.
pub const PASTED: &str = "Pasted picture";

/// The chips and refusals above the composer, if there are any.
pub(crate) fn chips(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let c = ws.chat.read(cx);
    let files: Vec<_> = c.attachments.as_ref().map(|a| a.waiting().cloned().collect()).unwrap_or_default();
    let refusals = c.file_refusals.clone();
    if files.is_empty() && refusals.is_empty() {
        return None;
    }
    let chips: Vec<AnyElement> = files.into_iter().map(|f| chip(f, cx)).collect();
    let said: Vec<AnyElement> = refusals
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            div()
                .id(("agent-file-refused", i))
                .debug_selector(move || format!("agent-file-refused-{i}"))
                .text_size(px(shape::ui_small()))
                .text_color(color::destructive())
                .child(r)
                .into_any_element()
        })
        .collect();
    Some(
        div()
            .debug_selector(|| "agent-files".into())
            .flex()
            .flex_col()
            .gap(px(GAP))
            .when(!chips.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(GAP)).children(chips)))
            .children(said)
            .into_any_element(),
    )
}

fn chip(f: crate::attachments::Handed, cx: &mut Context<Workspace>) -> AnyElement {
    let n = f.n;
    let about = f.about();
    let warning = f.warning();
    let icon_name = match f.kind {
        crate::attachments::Kind::Picture(_) | crate::attachments::Kind::Svg => "image",
        _ => "file-text",
    };
    div()
        .id(("agent-file", n))
        .debug_selector(move || format!("agent-file-{n}"))
        .aria_label(format!("File \u{201C}{}\u{201D}, {about}", f.name))
        .max_w_full()
        .min_w_0()
        .flex_none()
        .min_h(px(CHIP))
        .pl(px(8.))
        .pr(px(4.))
        .py(px(2.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(8.))
        .bg(color::muted())
        .text_size(px(shape::ui_small()))
        .text_color(color::foreground())
        .child(div().flex_none().child(icon(icon_name, 14., color::muted_foreground())))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(f.name.clone()))
                .child(div().text_color(color::muted_foreground()).child(about))
                .children(warning.map(|w| div().debug_selector(move || format!("agent-file-warning-{n}")).text_color(color::muted_foreground()).child(w))),
        )
        .child(
            crate::design::button::icon_inline(("agent-file-remove", n), "x", color::muted_foreground(), color::sidebar_hover())
                .debug_selector(move || format!("agent-file-remove-{n}"))
                .aria_label(format!("Remove \u{201C}{}\u{201D}", f.name))
                .tip_keeping_name("Remove", None)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.chat.update(cx, |c, _| c.remove_file(n));
                    cx.notify();
                })),
        )
        .into_any_element()
}

/// The button beside the microphone: the system's open panel.
pub(crate) fn add_button(size: f32, radius: f32, icon_size: f32, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .id("agent-add-file")
        .debug_selector(|| "agent-add-file".into())
        .aria_label(ADD_LABEL)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(radius))
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .tip_keeping_name(ADD_LABEL, None)
        .child(icon("file-plus", icon_size, color::muted_foreground()))
        .on_click(cx.listener(|ws, _, _, cx| ws.pick_files(cx)))
        .into_any_element()
}

impl Workspace {
    /// The open panel; what he picks is handed over.
    pub(crate) fn pick_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Add".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |ws, cx| ws.hand_over(paths, cx));
            }
        })
        .detach();
    }

    /// Files dropped on the panel, picked or pasted.
    pub(crate) fn hand_over(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.chat.update(cx, |c, cx| {
            c.file_refusals.clear();
            c.hand_over_paths(paths, None, cx);
        });
        cx.notify();
    }

    /// ⌘V in the composer of copied files, or of a picture alone (a
    /// screenshot): handed over. A picture with text beside it (a web
    /// page's) pastes as text, as in the editor.
    pub(crate) fn paste_files(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) {
        if let Some(paths) = pasted_paths(item) {
            self.hand_over(paths, cx);
            return;
        }
        let Some(img) = pasted_picture(item) else { return };
        let ext = match img.format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
            ImageFormat::Webp => "webp",
            ImageFormat::Svg => "svg",
            _ => "png",
        };
        let name = format!("{PASTED}.{ext}");
        let bytes = img.bytes.clone();
        self.chat.update(cx, |c, cx| {
            c.file_refusals.clear();
            c.hand_over_bytes(&name, &bytes, None, cx);
        });
        cx.notify();
    }
}

/// Files copied in the Finder.
pub(crate) fn pasted_paths(item: &ClipboardItem) -> Option<Vec<PathBuf>> {
    item.entries()
        .iter()
        .find_map(|e| match e {
            ClipboardEntry::ExternalPaths(p) => Some(p.paths().to_vec()),
            _ => None,
        })
        .filter(|p| !p.is_empty())
}

/// A picture alone on the clipboard.
pub(crate) fn pasted_picture(item: &ClipboardItem) -> Option<&Image> {
    if item.text().is_some_and(|t| !t.is_empty()) {
        return None;
    }
    item.entries().iter().find_map(|e| match e {
        ClipboardEntry::Image(i) => Some(i),
        _ => None,
    })
}

#[cfg(test)]
#[path = "file_chips_tests.rs"]
mod tests;
