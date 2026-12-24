//! Download…: a sheet in the Move to… picker's look asks where the copy
//! goes ("At the top" first and chosen), then the pack is fetched and
//! checked in the background, and imported as a copy on the main thread
//! (`docs/design/packs-in-the-apps.md` §3, mocks 3 and 4).
//!
//! The download is checked twice before anything is written: the zip
//! against the hash the server sends with it (`Pack::from_zip` checks
//! every file against the manifest), and that hash against the one the
//! preview showed. A pack that changed meanwhile isn't added: what's
//! added is only ever what was previewed.
//!
//! The import goes into `Shared.library`, the app's own, then the usual
//! save: the app stays the only writer of `library.db`. Its pictures are
//! recorded as added here, so they go to the hub.

use crate::app::Workspace;
use crate::design::{Pointer, color, dialog, icon, shape};
use crate::packs_ui::backend;
use crate::sidebar::{INDENT_UNIT, ROW_H};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{DocId, Library};
use learning_skills_net::packs::{Detail, PacksApi};
use learning_skills_packs::{Origin, Pack};
use std::collections::HashSet;
use std::time::Duration;

actions!(packs_download, [CloseDownload, StartDownload]);

const CONTEXT: &str = "PacksDownload";
/// How long the "Downloaded to …" toast stays.
const TOAST_FOR: Duration = Duration::from_secs(6);

pub fn init(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([KeyBinding::new("escape", CloseDownload, c), KeyBinding::new("enter", StartDownload, c)]);
}

pub struct DownloadSheet {
    detail: Detail,
    /// Where the copy goes: `None`, at the top.
    target: Option<DocId>,
    /// Notes shown open in the list (not the sidebar's folds).
    expanded: HashSet<DocId>,
    busy: bool,
    error: Option<String>,
    /// The raw error behind the error's Copy Details, if it has one.
    error_details: Option<String>,
    focus: FocusHandle,
}

/// "Downloaded to **Maths**. 42 notes.": before, the bold part, after.
pub struct Toast {
    before: String,
    bold: String,
    after: String,
    /// Which toast, so an old timer doesn't hide a newer one.
    n: u64,
}

impl Toast {
    #[cfg(test)]
    pub fn text(&self) -> String {
        format!("{}{}{}", self.before, self.bold, self.after)
    }
}

/// Show a toast for a few seconds, bottom right.
pub(crate) fn show_toast(ws: &mut Workspace, before: String, bold: String, after: String, cx: &mut Context<Workspace>) {
    ws.packs.toasts += 1;
    let n = ws.packs.toasts;
    ws.packs.toast = Some(Toast { before, bold, after, n });
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(TOAST_FOR).await;
        let _ = this.update(cx, |ws, cx| {
            if ws.packs.toast.as_ref().is_some_and(|t| t.n == n) {
                ws.packs.toast = None;
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

/// A row of the list: where the copy goes.
struct Row {
    target: Option<DocId>,
    depth: usize,
    title: String,
    kids: bool,
    open: bool,
}

fn title_of(lib: &Library, id: DocId) -> String {
    let t = lib.get(id).map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text)).unwrap_or_default();
    if t.is_empty() { "Untitled".into() } else { t }
}

/// "At the top", then the tree, folded but for the notes opened here.
fn rows(lib: &Library, expanded: &HashSet<DocId>) -> Vec<Row> {
    let mut out = vec![Row { target: None, depth: 0, title: "At the top".into(), kids: false, open: false }];
    let mut stack: Vec<(DocId, usize)> = lib.roots().iter().rev().map(|&r| (r, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        let kids = lib.children(id);
        let open = expanded.contains(&id);
        out.push(Row { target: Some(id), depth, title: title_of(lib, id), kids: !kids.is_empty(), open });
        if open {
            stack.extend(kids.iter().rev().map(|&k| (k, depth + 1)));
        }
    }
    out
}

/// What a downloaded pack's own check says, for the sheet.
pub(crate) fn unpacked(e: learning_skills_packs::PackError) -> String {
    use learning_skills_packs::PackError as P;
    match e {
        P::TryLater(_) => "Its drawings can't be checked just now, so nothing was added. Try again in a moment.".into(),
        P::TooManySvgs(n) => format!("This pack has {n} drawings, more than a pack may have, so nothing was added."),
        P::BadSvg { .. } => "This pack has a drawing that can't be shown, so nothing was added.".into(),
        // Trying again takes as long.
        P::TooSlow => "Its drawings take too long to check, so nothing was added.".into(),
        _ => "The download didn't check out, so nothing was added. Try again.".into(),
    }
}

/// A checked pack that couldn't be added: plain words, the disk's action
/// only for a full disk, and the raw error for Copy Details.
pub(crate) fn not_added(e: learning_skills_packs::PackError) -> (String, Option<String>) {
    if e == learning_skills_packs::PackError::NoSuchNote {
        return ("That note isn't there any more. Choose another place.".into(), None);
    }
    let raw = e.to_string();
    let full = raw.contains("No space left on device") || raw.contains("os error 28") || raw.contains("database or disk is full");
    let shown = if full {
        "The pack couldn't be added, so nothing was changed. Check there's room on the disk, then try again."
    } else {
        "The pack couldn't be added, so nothing was changed. Try again."
    };
    (shown.into(), Some(crate::feedback::details("Adding a pack", &raw)))
}

pub(crate) fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// The pack, downloaded and checked: the zip against the hash sent with
/// it, that hash against the one previewed (`want`), its SVGs by the
/// helper (`svgs`). Off the main thread.
fn fetch(api: &dyn PacksApi, tokens: &dyn learning_skills_engine::account::TokenStore, server: &str, d: (&str, u32, &str), svgs: &crate::svg::PackSvgs) -> Result<(Pack, u32), String> {
    let (id, version, want) = d;
    let token = crate::account_client::token(tokens, server);
    let got = api.download(id, version, token.as_deref()).map_err(|e| crate::packs_view::message(&e))?;
    let bad = || "The download didn't check out, so nothing was added. Try again.".to_string();
    let pack = Pack::from_zip(&got.zip, svgs).map_err(unpacked)?;
    if pack.manifest.sha256 != got.sha256 {
        return Err(bad());
    }
    if got.sha256 != want {
        return Err("This pack changed while you were looking. Open it again to see the new version; nothing was added.".into());
    }
    Ok((pack, got.version))
}

impl Workspace {
    /// Download…: ask where, "At the top" chosen.
    pub fn open_download(&mut self, detail: Detail, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.packs.download = Some(DownloadSheet { detail, target: None, expanded: HashSet::new(), busy: false, error: None, error_details: None, focus });
        cx.notify();
    }

    /// Close the sheet; the preview stays.
    pub fn close_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.packs.download.take().is_some() {
            if let Some(v) = self.packs.find_view() {
                let f = v.read(cx).focus_handle(cx);
                window.focus(&f, cx);
            }
            cx.notify();
        }
    }

    fn pick_download(&mut self, target: Option<DocId>, cx: &mut Context<Self>) {
        if let Some(s) = self.packs.download.as_mut() {
            s.target = target;
            s.error = None;
            s.error_details = None;
        }
        cx.notify();
    }

    fn fold_download(&mut self, id: DocId, cx: &mut Context<Self>) {
        if let Some(s) = self.packs.download.as_mut()
            && !s.expanded.remove(&id)
        {
            s.expanded.insert(id);
        }
        cx.notify();
    }

    /// Fetch and check in the background, then import here.
    pub fn start_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = backend(cx) else { return };
        let Some(server) = b.server.clone() else { return };
        let Some(s) = self.packs.download.as_mut() else { return };
        if s.busy {
            return;
        }
        s.busy = true;
        s.error = None;
        s.error_details = None;
        let (id, version, want) = (s.detail.id.clone(), s.detail.version, s.detail.sha256.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let svgs = crate::svg::PackSvgs(crate::svg::pictures());
            let r = cx.background_executor().spawn(async move { fetch(b.packs.as_ref(), b.tokens.as_ref(), &server, (&id, version, &want), &svgs) }).await;
            let _ = this.update_in(cx, |ws, window, cx| ws.finish_download(r, window, cx));
        })
        .detach();
    }

    fn finish_download(&mut self, r: Result<(Pack, u32), String>, window: &mut Window, cx: &mut Context<Self>) {
        // Closed meanwhile: nothing is added.
        let Some(s) = self.packs.download.as_mut() else { return };
        s.busy = false;
        let (pack, version) = match r {
            Ok(x) => x,
            Err(e) => {
                s.error = Some(e);
                s.error_details = None;
                cx.notify();
                return;
            }
        };
        let under = s.target;
        let origin = Origin { id: s.detail.id.clone(), version };
        let assets = crate::persistence::assets_dir();
        let got = self.shared.update(cx, |sh, cx| {
            cx.notify();
            learning_skills_packs::import(&mut sh.library, &pack, under, &assets, crate::persistence::now(), Some(&origin))
        });
        let got = match got {
            Ok(g) => g,
            Err(e) => {
                if let Some(s) = self.packs.download.as_mut() {
                    let (shown, details) = not_added(e);
                    s.error = Some(shown);
                    s.error_details = details;
                }
                cx.notify();
                return;
            }
        };
        // Before the save, whose pass would take them for pictures that
        // came from the hub.
        crate::persistence::with_conn(|c| {
            for name in &got.pictures {
                if let Err(e) = learning_skills_store::assets::record_added(c, name) {
                    eprintln!("learning-skills-app: a pack's picture wasn't recorded: {e}");
                }
            }
        });
        self.shared.update(cx, |sh, cx| {
            cx.notify();
            crate::persistence::save_changes(&mut sh.library)
        });

        // The way to the copy opens in the sidebar.
        let opened = self.shared.update(cx, |sh, cx| {
            cx.notify();
            let mut opened = false;
            let mut p = under;
            while let Some(q) = p {
                opened |= sh.collapsed.remove(&q);
                p = sh.library.parent(q);
            }
            opened
        });
        if opened {
            self.persist_collapsed(cx);
        }
        let place = under.map_or_else(|| "the top".to_string(), |u| title_of(self.lib(cx), u));
        self.packs.download = None;
        self.close_find_packs(window, cx);
        self.sidebar_highlight = Some(got.root);
        self.open(got.root, window, cx);

        show_toast(self, "Downloaded to ".into(), place, format!(". {}.", plural(got.notes.len(), "note")), cx);
    }
}

#[cfg(test)]
impl crate::packs_ui::PacksState {
    pub fn download_label(&self) -> Option<String> {
        self.download.as_ref().map(|s| button_label(s))
    }
    pub fn download_target(&self) -> Option<Option<DocId>> {
        self.download.as_ref().map(|s| s.target)
    }
    pub fn download_where(&self, lib: &Library) -> Option<String> {
        self.download.as_ref().map(|s| where_line(s, lib))
    }
    pub fn download_error(&self) -> Option<String> {
        self.download.as_ref().and_then(|s| s.error.clone())
    }
    pub fn toast_text(&self) -> Option<String> {
        self.toast.as_ref().map(Toast::text)
    }
}

fn button_label(s: &DownloadSheet) -> String {
    if s.busy { "Downloading\u{2026}".into() } else { format!("Download {}", plural(s.detail.notes.len(), "note")) }
}

/// "42 notes and 6 pictures go under Maths. …"
fn where_line(s: &DownloadSheet, lib: &Library) -> String {
    let what = match s.detail.pictures {
        0 => plural(s.detail.notes.len(), "note"),
        p => format!("{} and {}", plural(s.detail.notes.len(), "note"), plural(p as usize, "picture")),
    };
    let place = s.target.map_or_else(|| "at the top".to_string(), |t| format!("under {}", title_of(lib, t)));
    format!("{what} go {place}. The copy is yours: change it, move it or delete it. Links inside the pack point to your copies.")
}

/// The sheet over the Find packs card, while asking.
pub fn render_sheet(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let s = ws.packs.download.as_ref()?;
    let lib = ws.lib(cx);
    let list = rows(lib, &s.expanded);
    let line = where_line(s, lib);
    let view = window.viewport_size();
    let picked = s.target;
    let row_els: Vec<AnyElement> = list
        .into_iter()
        .map(|r| {
            let sel = match r.target {
                Some(id) => format!("download-row-{}", id.0),
                None => "download-row-top".into(),
            };
            let on = r.target == picked;
            let target = r.target;
            let chevron = r.target.filter(|_| r.kids).map(|id| {
                let fold = format!("download-fold-{}", id.0);
                div()
                    .id(SharedString::from(fold.clone()))
                    .debug_selector(move || fold.clone())
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_control()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ws, _, _, cx| ws.fold_download(id, cx)))
                    .child(icon(if r.open { "chevron-down" } else { "chevron-right" }, 12., color::muted_foreground()))
            });
            let id_sel = sel.clone();
            div()
                .id(SharedString::from(sel))
                .debug_selector(move || id_sel.clone())
                .h(px(ROW_H))
                .pl(px(8. + r.depth as f32 * INDENT_UNIT))
                .pr(px(10.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(shape::radius()))
                .text_size(px(shape::ui_text()))
                .cursor_control()
                .map(|d| if on { d.bg(color::sidebar_selected()).text_color(color::sidebar_text_on()) } else { d.hover(|h| h.bg(color::sidebar_hover())) })
                .on_click(cx.listener(move |ws, _, _, cx| ws.pick_download(target, cx)))
                .child(div().w(px(16.)).flex_none().children(chevron))
                .when(r.target.is_some(), |d| d.child(icon("file-text", 13., color::muted_foreground())))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(r.target.is_none(), |d| d.text_color(color::muted_foreground()))
                        .child(r.title),
                )
                .when(on, |d| d.child(icon("check", 13., color::foreground())))
                .into_any_element()
        })
        .collect();
    let licence = format!("Licence: {}. The credit goes into the copy\u{2019}s last paragraph.", crate::packs_view::licence_name(&s.detail.licence));
    let busy = s.busy;
    Some(
        dialog::backdrop()
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_download(window, cx)))
            .child(
                dialog::alert_card("download-sheet", view)
                    .w(px(460.))
                    .key_context(CONTEXT)
                    .track_focus(&s.focus)
                    .on_action(cx.listener(|ws, _: &CloseDownload, window, cx| ws.close_download(window, cx)))
                    .on_action(cx.listener(|ws, _: &StartDownload, window, cx| ws.start_download(window, cx)))
                    .p(px(20.))
                    .gap(px(12.))
                    .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child(format!("Download \u{201C}{}\u{201D}", s.detail.title)))
                    .child(div().text_size(px(shape::ui_text())).child("Where should your copy go?"))
                    .child(
                        div()
                            .id("download-list")
                            .max_h(px(260.))
                            .overflow_y_scroll()
                            .p(px(4.))
                            .rounded(px(shape::radius()))
                            .border_1()
                            .border_color(color::border())
                            .flex()
                            .flex_col()
                            .children(row_els),
                    )
                    .child(div().text_size(px(shape::ui_text())).child(line))
                    .when_some(s.error.clone(), |d, e| {
                        d.child(div().id("download-error").debug_selector(|| "download-error".into()).text_size(px(shape::ui_text())).text_color(color::destructive()).child(e))
                    })
                    .when_some(s.error_details.clone(), |d, details| {
                        d.child(
                            div()
                                .id("download-copy-details")
                                .debug_selector(|| "download-copy-details".into())
                                .text_size(px(shape::ui_small()))
                                .text_color(color::link())
                                .cursor_pointer()
                                .child("Copy Details")
                                .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(details.clone()))),
                        )
                    })
                    .child(div().text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).child(licence))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("download-cancel")
                                    .debug_selector(|| "download-cancel".into())
                                    .px(px(14.))
                                    .py(px(5.))
                                    .rounded(px(shape::radius()))
                                    .border_1()
                                    .border_color(color::border())
                                    .text_size(px(shape::ui_text()))
                                    .cursor_control()
                                    .hover(|h| h.bg(color::secondary_hover()))
                                    .on_click(cx.listener(|ws, _, window, cx| ws.close_download(window, cx)))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("download-go")
                                    .debug_selector(|| "download-go".into())
                                    .px(px(14.))
                                    .py(px(5.))
                                    .rounded(px(shape::radius()))
                                    .bg(color::button_primary())
                                    .text_color(color::button_primary_foreground())
                                    .text_size(px(shape::ui_text()))
                                    .when(busy, |d| d.opacity(0.5))
                                    .when(!busy, |d| d.cursor_control().on_click(cx.listener(|ws, _, window, cx| ws.start_download(window, cx))))
                                    .child(button_label(s)),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

/// The toast, bottom right, while it lasts.
pub fn render_toast(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let t = ws.packs.toast.as_ref()?;
    Some(
        div()
            .absolute()
            .bottom(px(20.))
            .right(px(20.))
            .child(
                crate::design::toast(div().id("packs-toast"))
                    .debug_selector(|| "packs-toast".into())
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .child(t.before.replace(' ', "\u{a0}"))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(t.bold.clone()))
                            .child(t.after.clone()),
                    )
                    .child(
                        div()
                            .id("packs-toast-close")
                            .cursor_control()
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.packs.toast = None;
                                cx.notify();
                            }))
                            .child(icon("x", 12., color::muted_foreground())),
                    ),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
#[path = "packs_download_tests.rs"]
mod tests;
