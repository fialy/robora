//! A picture's right-click (right-click-menus.md, "The editor: a picture"):
//! Open · Copy Image · Save As… · Copy Image Address (web pictures) · Show
//! in Finder · Replace… · Size ▸ · Edit Alt Text… · — · Delete.
//!
//! Size uses the width a drag sets already, as one undo step and no format
//! change: Small, Medium and Large are fixed widths (shown no wider than
//! the column), Full Width is the column's width now, Original Size clears
//! the width (the file's own size, capped at the column).

use super::Editor;
use super::image;
use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
use gpui::*;
use learning_skills_core::{BlockId, BlockKind};

/// Size ▸'s fixed widths, in points: (id, label, width).
pub(super) const SIZES: [(&str, &str, f32); 3] = [("small", "Small", 240.), ("medium", "Medium", 400.), ("large", "Large", 560.)];

/// The size a width shows as, for the tick: a preset, Full Width (within
/// 1 pt of the column), Original Size (none), or none of them (a drag).
pub(super) fn current_size(width: Option<f32>, column: f32) -> Option<&'static str> {
    let Some(w) = width else { return Some("original") };
    if column > 0. && (w - column).abs() <= 1. {
        return Some("full");
    }
    SIZES.iter().find(|(_, _, s)| (w - s).abs() < 0.5).map(|(id, _, _)| *id)
}

/// The name Save As… suggests for the picture `src` (`ext`: its file's
/// extension): the name it came with, without the stored prefix
/// (`<8 hex>-name.ext`); for a pasted one (`<uuid>.ext`), its alt text, or
/// "<note title> picture.ext" (numbered, `nth`, when the note has `many`);
/// for a web one, the address's last part if that's a picture's name.
pub(super) fn save_as_name(src: &str, ext: &str, alt: Option<&str>, title: &str, nth: usize, many: bool) -> String {
    use learning_skills_store::assets::clean_name;
    let own = if image::is_remote(src) {
        let path = src.split(['?', '#']).next().unwrap_or("");
        path.rsplit('/').next().filter(|n| image::is_picture_name(std::path::Path::new(n))).map(String::from)
    } else {
        stored_name(src)
    };
    if let Some(n) = own.map(|n| clean_name(&n)).filter(|n| !n.is_empty()) {
        return n;
    }
    let alt: String = alt.map(clean_name).unwrap_or_default().chars().take(60).collect::<String>().trim_end().to_string();
    if !alt.is_empty() {
        return format!("{alt}.{ext}");
    }
    let title = clean_name(title);
    let title = if title.is_empty() { "Untitled".to_string() } else { title };
    if many { format!("{title} picture {nth}.{ext}") } else { format!("{title} picture.{ext}") }
}

/// What VoiceOver says for the picture `src`: its alt text, else
/// "Picture, <its name>" (the name it came with, as Save As… suggests it),
/// else "Picture" (a pasted one).
pub(crate) fn picture_label(src: &str, alt: Option<&str>) -> String {
    if let Some(alt) = alt.map(str::trim).filter(|a| !a.is_empty()) {
        return alt.to_string();
    }
    let name = if image::is_remote(src) {
        src.split(['?', '#']).next().unwrap_or("").rsplit('/').next().filter(|n| image::is_picture_name(std::path::Path::new(n))).map(String::from)
    } else {
        stored_name(src)
    };
    match name {
        Some(n) => format!("Picture, {n}"),
        None => "Picture".into(),
    }
}

/// A stored file's own name: `<8 hex>-name.ext` gives `name.ext`; a
/// pasted picture's `<uuid>.ext` has none.
fn stored_name(src: &str) -> Option<String> {
    let (head, rest) = src.split_once('-')?;
    (head.len() == 8 && head.bytes().all(|b| b.is_ascii_hexdigit()) && !rest.is_empty() && uuid::Uuid::parse_str(src.rsplit_once('.').map_or(src, |(s, _)| s)).is_err())
        .then(|| rest.to_string())
}

thread_local! {
    /// The folder the last Save As… went to, this session.
    static SAVE_DIR: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

impl Editor {
    /// The picture `id`'s src and width, if it's (still) a picture.
    fn picture(&self, id: BlockId) -> Option<(String, Option<f32>)> {
        self.core.doc.blocks.iter().find(|b| b.id == id).and_then(|b| match &b.kind {
            BlockKind::Image { src, width, .. } => Some((src.clone(), *width)),
            _ => None,
        })
    }

    /// The picture under `p`, from where pictures were last drawn.
    pub(super) fn picture_at(&self, p: Point<Pixels>) -> Option<BlockId> {
        let boxes = self.images.boxes.borrow();
        boxes.iter().find(|(id, b)| b.contains(&p) && self.picture(**id).is_some()).map(|(id, _)| *id)
    }

    fn set_picture_width(&mut self, id: BlockId, width: Option<f32>, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        self.core.set_image_width(id, width);
        cx.notify();
    }

    /// Save As…: the save panel, at the last folder used (else
    /// Downloads), then a byte-for-byte copy of the picture's file.
    fn save_picture_as(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == id) else { return };
        let BlockKind::Image { src, alt, .. } = &b.kind else { return };
        let Some(file) = image::file_of(src) else { return };
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
        let pictures: Vec<BlockId> = self.core.doc.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Image { .. })).map(|b| b.id).collect();
        let nth = pictures.iter().position(|p| *p == id).map_or(1, |i| i + 1);
        let name = save_as_name(src, &ext, alt.as_deref(), &self.core.doc.title.text, nth, pictures.len() > 1);
        self.save_copy_as(file, &name, "picture", cx);
    }

    /// The save panel, suggesting `name`, then a copy of `file` there. A
    /// `what` in the message if that fails.
    pub(super) fn save_copy_as(&mut self, file: std::path::PathBuf, name: &str, what: &'static str, cx: &mut Context<Self>) {
        let dir = SAVE_DIR.with(|d| d.borrow().clone()).unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Downloads"));
        let rx = cx.prompt_for_new_path(&dir, Some(name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(to))) = rx.await else { return };
            // Onto itself: it's there already, and a copy would empty it.
            if to.canonicalize().is_ok_and(|t| file.canonicalize().is_ok_and(|f| f == t)) {
                return;
            }
            let dest = to.clone();
            match cx.background_executor().spawn(async move { std::fs::copy(&file, &dest) }).await {
                Ok(_) => SAVE_DIR.with(|d| *d.borrow_mut() = to.parent().map(std::path::Path::to_path_buf)),
                Err(e) => {
                    let (msg, details) = save_failed(what, &e);
                    let _ = this.update(cx, |ed, cx| ed.show_notice_with_details(msg, details, cx));
                }
            }
        })
        .detach();
    }

    /// Replace…: the open panel, one picture file.
    fn replace_picture(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Replace".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let _ = this.update(cx, |ed, cx| ed.replace_picture_with(id, path, cx));
            }
        })
        .detach();
    }

    /// The picture `id` shows `path` instead (stored in assets as an
    /// inserted picture is): its alt text kept, a set width kept but no
    /// wider than the new picture at 1x, one undo step. The old file stays
    /// in assets, as with Delete.
    pub(super) fn replace_picture_with(&mut self, id: BlockId, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some((_, width)) = self.picture(id) else { return };
        if !image::is_picture_name(path) {
            self.show_notice("Couldn't replace the picture: that isn't a picture file".to_string(), cx);
            return;
        }
        match image::store_file(path) {
            Ok(src) => {
                let own = ::image::image_dimensions(path).ok().map(|(w, _)| w as f32);
                let width = width.map(|w| own.map_or(w, |o| w.min(o)));
                self.core.set_image_src(id, src, width);
                cx.notify();
            }
            // As it was; the raw error only in Copy Details.
            Err(e) => self.show_notice_with_details(
                "Couldn't replace the picture, so it's as it was. Try another file.".into(),
                crate::feedback::details("Replacing a picture", &e.to_string()),
                cx,
            ),
        }
    }

    fn delete_picture(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        let Some(at) = self.core.doc.blocks.iter().position(|b| b.id == id) else { return };
        // The file stays in assets: other notes or devices may use it.
        if self.core.remove_block(at).is_some() {
            let next = self.core.doc.blocks.get(at).or(at.checked_sub(1).and_then(|i| self.core.doc.blocks.get(i))).map(|b| b.id);
            self.core.sel = next.map(|b| learning_skills_core::Sel::caret(learning_skills_core::Pos { block: b, offset: 0 }));
        }
        cx.notify();
    }

    /// The picture's menu, at `at`.
    pub(super) fn picture_menu(&self, id: BlockId, at: Point<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (src, width) = self.picture(id)?;
        let file = image::file_of(&src);
        let web = image::is_remote(&src);
        let with_file = |key: &'static str, label: &'static str, f: fn(&std::path::Path, &mut App), cx: &mut Context<Self>| {
            let file = file.clone();
            MenuItem::new(key, label).disabled(file.is_none()).on_click(cx.listener(move |ed, _, _, cx| {
                ed.close_context_menu(cx);
                if let Some(p) = &file {
                    f(p, cx);
                }
            }))
        };
        let mut pop = Popover::new(("editor-context-menu", self.spell.menus))
            .on_dismiss(cx.listener(|ed, _: &(), _, cx| ed.close_context_menu(cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(with_file("ctx-pic-open", "Open", |p, _| image::open_file(p), cx))
            .child(with_file(
                "ctx-pic-copy",
                "Copy Image",
                |p, cx| {
                    let (Some(format), Ok(bytes)) = (image::clipboard_format(p), std::fs::read(p)) else { return };
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(format, bytes)));
                },
                cx,
            ))
            .child(
                MenuItem::new("ctx-pic-save", "Save As\u{2026}")
                    .disabled(file.is_none())
                    .on_click(cx.listener(move |ed, _, _, cx| ed.save_picture_as(id, cx))),
            );
        if web {
            let url = src.clone();
            pop = pop.child(MenuItem::new("ctx-pic-address", "Copy Image Address").on_click(cx.listener(move |ed, _, _, cx| {
                ed.close_context_menu(cx);
                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
            })));
        }
        pop = pop
            .child(with_file("ctx-pic-finder", "Show in Finder", |p, _| image::reveal(p), cx))
            .child(MenuItem::new("ctx-pic-replace", "Replace\u{2026}").on_click(cx.listener(move |ed, _, _, cx| ed.replace_picture(id, cx))));
        // Size ▸, the current one ticked.
        let column = self.images.column.get();
        let now = current_size(width, column);
        let size = |key: &'static str, label: &'static str, w: Option<f32>, cx: &mut Context<Self>| {
            MenuItem::new(SharedString::from(format!("ctx-pic-size-{key}")), label)
                .checked(now == Some(key))
                .on_click(cx.listener(move |ed, _, _, cx| ed.set_picture_width(id, w, cx)))
                .into_any_element()
        };
        let mut sizes: Vec<AnyElement> = SIZES.iter().map(|&(key, label, w)| size(key, label, Some(w), cx)).collect();
        sizes.push(size("full", "Full Width", (column > 0.).then_some(column), cx));
        sizes.push(size("original", "Original Size", None, cx));
        pop = pop
            .child(MenuItem::new("ctx-pic-size", "Size").submenu(sizes))
            .child(MenuItem::new("ctx-pic-alt", "Edit Alt Text\u{2026}").on_click(cx.listener(move |ed, _, window, cx| ed.edit_alt_text(id, window, cx))))
            .child(MenuSeparator::new())
            .child(MenuItem::new("ctx-pic-delete", "Delete").destructive(true).on_click(cx.listener(move |ed, _, _, cx| ed.delete_picture(id, cx))));
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(EDGE)).child(pop)).with_priority(1).into_any_element())
    }
}

/// Save As… couldn't write: what to do, and the raw error for Copy Details.
pub(super) fn save_failed(what: &str, e: &std::io::Error) -> (String, String) {
    (format!("Couldn't save the {what}. Choose another folder, then try again."), crate::feedback::details(&format!("Saving a {what}"), &e.to_string()))
}
