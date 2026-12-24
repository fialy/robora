//! Export as PDF, the app's side (export-pdf.md, step 4): the plan in
//! `Links::Pdf` (core), each note's page as HTML with its pictures as
//! data, each page printed by WebKit (`learning_skills_pdf`) into a
//! private folder, then written into the export by the Markdown export's
//! own writer (`export_md`, with the pages' bytes as `Run::content`).
//!
//! - Pictures are read by the copies' rules (`export_md::source_for` and
//!   `read_source`): only the app's own `assets/`, never through a link,
//!   within their kind's size. Web pictures are never fetched. SVGs are
//!   drawn by the SVG helper, never on the main thread, and go in as PNG.
//! - A page holds at most `NOTE_BUDGET` of pictures, each at most
//!   `MAX_SIDE` on its long side; past that a picture is its stand-in line,
//!   and counted for the summary.
//! - The private folder is new each time and this user's alone; it goes
//!   whatever happens. A page that fails stops the export, and the writer
//!   takes back what it made. Nothing here is logged.

use learning_skills_core::DocId;
use learning_skills_core::format::export::{self, ASSETS, Ask, Links, Plan, Refused};
use learning_skills_core::format::html::{self, HtmlOptions};
use std::path::{Path, PathBuf};

/// A picture's long side on a page, at most (pixels): print width.
pub const MAX_SIDE: u32 = 2000;

/// The pictures one page holds, at most (bytes of data on the page).
pub const NOTE_BUDGET: usize = 32 << 20;

/// The largest picture decoded (each side), and the memory decoding takes.
const DECODE_SIDE: u32 = 20_000;
const DECODE_ALLOC: u64 = 512 << 20;

/// Pictures for pages: read, checked, scaled, as data.
pub struct Pictures {
    assets: PathBuf,
    audio: PathBuf,
    /// This page's limit, and what it has used.
    pub budget: usize,
    used: usize,
    /// Pictures left out for the limit, over the whole export.
    pub left_out: usize,
}

impl Pictures {
    pub fn new(assets: PathBuf, audio: PathBuf) -> Pictures {
        Pictures { assets, audio, budget: NOTE_BUDGET, used: 0, left_out: 0 }
    }

    /// A new page: its limit starts again.
    pub fn next_page(&mut self) {
        self.used = 0;
    }

    /// The picture at `src` (the plan's checked source, an inline `data:`
    /// picture, or a web address) as a data URI for the page; `None` for a
    /// web picture, one that isn't the app's or can't be read, and one past
    /// the page's limit (counted).
    pub fn data_uri(&mut self, src: &str) -> Option<String> {
        let uri = if src.starts_with("data:") {
            src.to_string()
        } else {
            // Checked again here, as the copies are: the canonical path,
            // inside `assets/`.
            let kind = learning_skills_core::BlockKind::Image { src: src.to_string(), alt: None, width: None };
            let source = crate::export_md::source_for(&kind, &self.assets, &self.audio)?;
            let bytes = crate::export_md::read_source(Path::new(&source.from)).ok()?;
            let svg = Path::new(&source.from).extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
            let (mime, data) = if svg { drawing(&bytes)? } else { raster(bytes)? };
            use base64::Engine as _;
            format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(data))
        };
        if self.used + uri.len() > self.budget {
            self.left_out += 1;
            return None;
        }
        self.used += uri.len();
        Some(uri)
    }
}

/// A picture file, as it is if it's small enough and a kind a page shows,
/// else scaled to `MAX_SIDE` (JPEG, or PNG if it's see-through).
fn raster(bytes: Vec<u8>) -> Option<(&'static str, Vec<u8>)> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(DECODE_SIDE);
    limits.max_image_height = Some(DECODE_SIDE);
    limits.max_alloc = Some(DECODE_ALLOC);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?;
    let format = reader.format()?;
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let mime = match format {
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Gif => Some("image/gif"),
        image::ImageFormat::WebP => Some("image/webp"),
        _ => None,
    };
    if let Some(mime) = mime.filter(|_| img.width() <= MAX_SIDE && img.height() <= MAX_SIDE) {
        return Some((mime, bytes));
    }
    let small = img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    let mut out = Vec::new();
    if small.color().has_alpha() {
        small.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(("image/png", out))
    } else {
        let rgb = image::DynamicImage::ImageRgb8(small.to_rgb8());
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&rgb).ok()?;
        Some(("image/jpeg", out))
    }
}

/// An SVG drawn by the SVG helper on white, at twice its size, at most
/// `MAX_SIDE`: a PNG. Never the SVG itself on the page.
fn drawing(svg: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    let pics = crate::svg::pictures();
    let (ow, oh) = pics.size(svg).ok()?;
    let long = ow.max(oh).saturating_mul(2).clamp(1, MAX_SIDE);
    let width = ((long as f32) * ow as f32 / ow.max(oh).max(1) as f32).round().max(1.) as u32;
    let rgb = crate::svg::on_white(&pics.render(svg, width).ok()?);
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(rgb).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(("image/png", out))
}

/// The plan of a PDF export: `Links::Pdf`, pictures by `source_for`.
pub fn plan_for(
    lib: &learning_skills_core::Library,
    root: DocId,
    with_children: bool,
    locked: &dyn Fn(DocId) -> bool,
    assets: &Path,
    audio: &Path,
) -> Result<Plan, Refused> {
    let uid = |_| None;
    let source = |k: &learning_skills_core::BlockKind| crate::export_md::source_for(k, assets, audio);
    export::plan(&Ask { lib, root, with_children, links: Links::Pdf, include_locked: false, locked, uid: &uid, source: &source, assets: ASSETS })
}

/// One page to print.
pub struct Page {
    pub html: String,
}

/// The plan's pages, made one at a time when each is to be printed (so
/// only one page's pictures are held): links to the other PDFs relative
/// to it (`here` is its path in the export), pictures as data. Off the
/// main thread (SVGs are drawn here).
pub struct PageMaker {
    pics: Pictures,
}

impl PageMaker {
    pub fn new(assets: &Path, audio: &Path) -> PageMaker {
        PageMaker { pics: Pictures::new(assets.to_path_buf(), audio.to_path_buf()) }
    }

    /// Note `i` of the plan as its page.
    pub fn page(&mut self, plan: &Plan, i: usize) -> Page {
        let note_href = |l: &learning_skills_core::links::NoteLink| -> Option<String> {
            Some(match html::fragment(l) {
                Some(f) => format!("{}#{f}", l.note),
                None => l.note.clone(),
            })
        };
        self.pics.next_page();
        let pics = std::cell::RefCell::new(&mut self.pics);
        let picture = |src: &str| pics.borrow_mut().data_uri(src);
        let here = plan.files.get(i).map(|f| f.path.as_str()).unwrap_or("");
        let html = plan.docs.get(i).map(|doc| html::to_html(doc, &HtmlOptions { here, note_href: &note_href, picture: &picture })).unwrap_or_default();
        Page { html }
    }

    /// The pictures left out of their pages so far.
    pub fn left_out(&self) -> usize {
        self.pics.left_out
    }
}

#[cfg(test)]
fn pages(plan: &Plan, assets: &Path, audio: &Path) -> Vec<Page> {
    let mut maker = PageMaker::new(assets, audio);
    (0..plan.files.len()).map(|i| maker.page(plan, i)).collect()
}

/// A PDF export as it runs: its pages printed so far, of how many, and
/// Stop. Shared by the run and the bar that shows it.
pub struct Progress {
    of: usize,
    done: std::sync::atomic::AtomicUsize,
    stop: std::sync::atomic::AtomicBool,
}

impl Progress {
    pub fn new(of: usize) -> Progress {
        Progress { of, done: 0.into(), stop: false.into() }
    }

    /// Stop pressed: the run ends at the next page, or within the write.
    pub fn stop(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The pages printed.
    pub fn done(&self) -> usize {
        self.done.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// One more page printed.
    pub fn step(&self) {
        self.done.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// The bar's words: the page being made, of how many.
    pub fn words(&self) -> String {
        format!("Exporting {} of {}\u{2026}", (self.done() + 1).min(self.of.max(1)), self.of)
    }
}

/// The bar while a PDF export runs, at the window's foot: its words and
/// Stop.
pub(crate) fn bar(ws: &crate::app::Workspace, cx: &mut gpui::Context<crate::app::Workspace>) -> Option<gpui::AnyElement> {
    use crate::design::{color, shadow};
    use gpui::*;
    let progress = ws.pdf_export.clone()?;
    let words = if progress.stopped() { "Stopping\u{2026}".to_string() } else { progress.words() };
    let stop = div()
        .id("pdf-export-stop")
        .debug_selector(|| "pdf-export-stop".into())
        .px(px(8.))
        .rounded(px(999.))
        .cursor_pointer()
        .hover(|s| s.bg(color::accent()))
        .child("Stop")
        .on_click(cx.listener(move |_, _, _, cx| {
            progress.stop();
            cx.notify();
        }));
    let body = div()
        .id("pdf-export-bar")
        .debug_selector(|| "pdf-export-bar".into())
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(4.))
        .rounded(px(999.))
        .bg(color::popover())
        .shadow(shadow::frame())
        .text_size(px(crate::design::shape::ui_small()))
        .text_color(color::foreground())
        .child(words)
        .child(stop);
    Some(div().absolute().bottom(px(24.)).left_0().right_0().flex().justify_center().child(body).into_any_element())
}

/// What a page that couldn't be made says: which, of how many, and why.
pub fn page_failed(i: usize, of: usize, e: &str) -> String {
    format!("Page {} of {of} couldn\u{2019}t be made: {e}", i + 1)
}

/// After the last page: written into the export (`write_printed_with`), unless
/// Stop is pressed first or within the write, which takes back what it
/// made. `None`: stopped. The private folder goes either way.
pub fn finish(plan: &Plan, dir: &Path, picked: &Path, with_children: bool, progress: &Progress) -> Result<Option<crate::export_md::Summary>, String> {
    finish_with(plan, dir, picked, with_children, progress, &|| {})
}

/// `finish`, with `asked` told each time the writer asks whether to go
/// on (tests press Stop there).
fn finish_with(plan: &Plan, dir: &Path, picked: &Path, with_children: bool, progress: &Progress, asked: &dyn Fn()) -> Result<Option<crate::export_md::Summary>, String> {
    if progress.stopped() {
        let _ = std::fs::remove_dir_all(dir);
        return Ok(None);
    }
    let go_on = || {
        asked();
        if progress.stopped() { Err(std::io::Error::from(std::io::ErrorKind::Interrupted)) } else { Ok(()) }
    };
    match write_printed_with(plan, dir, picked, with_children, &go_on) {
        Ok(s) => Ok(Some(s)),
        Err(_) if progress.stopped() => Ok(None),
        Err(e) => Err(e),
    }
}

/// A new folder in `parent`, this user's alone (0700), for one export's
/// pages; never one that's there.
pub fn private_dir(parent: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    for _ in 0..100 {
        let at = parent.join(format!("lskills-pdf-{}", uuid::Uuid::new_v4().simple()));
        match std::fs::DirBuilder::new().mode(0o700).create(&at) {
            Ok(()) => return Ok(at),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no private folder"))
}

/// Page `i`'s file in the private folder.
pub fn printed(dir: &Path, i: usize) -> PathBuf {
    dir.join(format!("{i}.pdf"))
}

/// The printed pages written into the export, by the Markdown export's
/// writer: a tree into a new folder in `picked` (with its summary), one
/// note to the dialog's file. The private folder goes either way.
fn write_printed_with(plan: &Plan, dir: &Path, picked: &Path, with_children: bool, go_on: &dyn Fn() -> std::io::Result<()>) -> Result<crate::export_md::Summary, String> {
    let content = |i: usize| std::fs::read(printed(dir, i));
    let run = crate::export_md::Run { go_on, content: Some(&content), summary: Some((Links::Pdf, crate::persistence::now())), ..Default::default() };
    let done = if with_children { crate::export_md::write_tree_with(plan, picked, &run) } else { crate::export_md::write_one_with(plan, picked, &run) };
    let _ = std::fs::remove_dir_all(dir);
    done.map_err(|e| e.to_string())
}

/// A page printer, one page at a time (WebKit's is driven by the app's
/// loop instead; this one is for tests).
#[cfg(test)]
pub trait Printer {
    fn print(&self, i: usize, html: &str, out: &Path) -> Result<(), String>;
}

/// The run as the app's loop does it, with a printer that blocks: each
/// page made when its turn comes, printed into a new private folder in
/// `temp`, counted; then written (`finish`). Stop ends it at the next
/// page; a page that fails says which. Either way nothing is left
/// anywhere. `None`: stopped.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn run_export(
    plan: &Plan,
    picked: &Path,
    with_children: bool,
    printer: &dyn Printer,
    temp: &Path,
    progress: &Progress,
    assets: &Path,
    audio: &Path,
) -> Result<Option<crate::export_md::Summary>, String> {
    let dir = private_dir(temp).map_err(|e| e.to_string())?;
    let mut maker = PageMaker::new(assets, audio);
    let of = plan.files.len();
    for i in 0..of {
        if progress.stopped() {
            let _ = std::fs::remove_dir_all(&dir);
            return Ok(None);
        }
        let page = maker.page(plan, i);
        if let Err(e) = printer.print(i, &page.html, &printed(&dir, i)) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(page_failed(i, of, &e));
        }
        progress.step();
    }
    finish(plan, &dir, picked, with_children, progress)
}

/// Said when a PDF export is asked for while one runs in this window.
pub const ALREADY: &str = "A PDF export is already running.";

/// The line under the locked question, for PDFs.
pub const READABLE: &str = "Exported PDFs can be read by any app or assistant that can read the folder.";

/// How often a page's printing is looked at.
const POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// The summary's line for pictures left out of their page.
pub fn left_out_line(n: usize) -> Option<String> {
    let mb = NOTE_BUDGET >> 20;
    match n {
        0 => None,
        1 => Some(format!("1 picture was left out of its page: a page holds at most {mb} MB of pictures.")),
        n => Some(format!("{n} pictures were left out of their pages: a page holds at most {mb} MB of pictures.")),
    }
}

impl crate::app::Workspace {
    /// The bar for this run, unless another runs: then `false`, and the
    /// other's bar and Stop stay.
    pub(crate) fn start_pdf_export(&mut self, progress: std::sync::Arc<Progress>, cx: &mut gpui::Context<Self>) -> bool {
        if self.pdf_export.is_some() {
            return false;
        }
        self.pdf_export = Some(progress);
        cx.notify();
        true
    }

    /// The bar goes, if it's still this run's.
    pub(crate) fn end_pdf_export(&mut self, progress: &std::sync::Arc<Progress>, cx: &mut gpui::Context<Self>) {
        if self.pdf_export.as_ref().is_some_and(|p| std::sync::Arc::ptr_eq(p, progress)) {
            self.pdf_export = None;
            cx.notify();
        }
    }
}

#[cfg(target_os = "macos")]
impl crate::app::Workspace {
    /// Export as PDF: the locked question (as the Markdown export's), the
    /// dialog, then the pages made off the main thread, printed one at a
    /// time on it, and written off it; a summary on screen.
    pub(crate) fn export_pdf(&mut self, id: DocId, with_children: bool, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        use crate::export_md_menu::{self as md, INCLUDE, LAST_DIR, LEAVE_OUT, UNREADABLE};
        use gpui::{PathPromptOptions, PromptButton, PromptLevel};
        if self.pdf_export.is_some() {
            drop(window.prompt(PromptLevel::Info, ALREADY, None, &[PromptButton::ok("OK")], cx));
            return;
        }
        let Some(snap) = md::snapshot(self, id, with_children, cx) else {
            drop(window.prompt(PromptLevel::Warning, UNREADABLE, None, &[PromptButton::ok("OK")], cx));
            return;
        };
        let in_export = md::notes_in(self.lib(cx), id, with_children);
        let locked_n = in_export.iter().filter(|n| snap.locked.contains(n)).count();
        let root_locked = snap.locked.contains(&id);
        let name = self.lib(cx).get(id).map(|d| export::file_name(&d.title.text)).unwrap_or_default();
        cx.spawn_in(window, async move |this, cx| {
            let fail = |this: &gpui::WeakEntity<Self>, cx: &mut gpui::AsyncWindowContext, e: String| {
                let _ = this.update_in(cx, |_, window, cx| drop(window.prompt(PromptLevel::Warning, "The note couldn\u{2019}t be exported.", Some(&e), &[PromptButton::ok("OK")], cx)));
            };
            let mut include_locked = false;
            if locked_n > 0 {
                let (q, buttons) = md::locked_question(root_locked, locked_n);
                let Ok(asked) = this.update_in(cx, |_, window, cx| window.prompt(PromptLevel::Warning, &q, Some(READABLE), &buttons, cx)) else { return };
                let Ok(a) = asked.await else { return };
                match buttons.get(a).map(|b| b.label().to_string()) {
                    Some(l) if l == INCLUDE => include_locked = true,
                    Some(l) if l == LEAVE_OUT => {}
                    _ => return,
                }
            }
            let dir = LAST_DIR.with(|d| d.borrow().clone()).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Downloads"));
            let picked = if with_children {
                let Ok(rx) = this.update(cx, |_, cx| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Export".into()) })) else { return };
                match rx.await {
                    Ok(Ok(Some(p))) => p.into_iter().next(),
                    _ => None,
                }
            } else {
                let Ok(rx) = this.update(cx, |_, cx| cx.prompt_for_new_path(&dir, Some(&format!("{name}.pdf")))) else { return };
                match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                }
            };
            let Some(picked) = picked else { return };
            let Ok(now) = this.update(cx, |ws, cx| md::Now::take(ws.lib(cx), &snap, id, with_children, include_locked)) else { return };
            let (assets, audio) = (snap.assets.clone(), snap.audio.clone());
            // The plan off this thread, from the snapshot: no library lock
            // is held from here on.
            let (a2, b2) = (assets.clone(), audio.clone());
            let made = cx
                .background_executor()
                .spawn(async move {
                    let locked = |n| now.locked.contains(&n);
                    plan_for(&now.lib, id, with_children, &locked, &a2, &b2).map_err(|r| match r {
                        Refused::Locked => "It\u{2019}s locked from the AI.".to_string(),
                        Refused::NoNote => "It isn\u{2019}t there any more.".to_string(),
                    })
                })
                .await;
            let mut plan = match made {
                Ok(p) => p,
                Err(e) => return fail(&this, cx, e),
            };
            let temp = match private_dir(&std::env::temp_dir()) {
                Ok(t) => t,
                Err(e) => return fail(&this, cx, e.to_string()),
            };
            // The bar, "Exporting n of N…" with Stop, while it runs.
            let of = plan.files.len();
            let progress = std::sync::Arc::new(Progress::new(of));
            // One at a time: another may have started while this one's
            // dialogs were open.
            let shown = progress.clone();
            let Ok(ours) = this.update(cx, |ws, cx| ws.start_pdf_export(shown, cx)) else {
                let _ = std::fs::remove_dir_all(&temp);
                return;
            };
            if !ours {
                let _ = std::fs::remove_dir_all(&temp);
                let _ = this.update_in(cx, |_, window, cx| drop(window.prompt(PromptLevel::Info, ALREADY, None, &[PromptButton::ok("OK")], cx)));
                return;
            }
            let mine = progress.clone();
            let end = move |this: &gpui::WeakEntity<Self>, cx: &mut gpui::AsyncWindowContext| {
                let _ = this.update(cx, |ws, cx| ws.end_pdf_export(&mine, cx));
            };
            // One page at a time: made off this thread when its turn comes,
            // then printed on this (the main) thread, looked at by a timer
            // so WebKit never blocks it. Stop is looked at between pages
            // and while one prints.
            let paper = learning_skills_pdf::paper_here();
            let mut maker = Some(PageMaker::new(&assets, &audio));
            for i in 0..of {
                if progress.stopped() {
                    let _ = std::fs::remove_dir_all(&temp);
                    return end(&this, cx);
                }
                let (m, p) = (maker.take().expect("the maker"), std::mem::take(&mut plan));
                let (m, p, page) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut m = m;
                        let page = m.page(&p, i);
                        (m, p, page)
                    })
                    .await;
                (maker, plan) = (Some(m), p);
                let Some(mtm) = objc2::MainThreadMarker::new() else {
                    let _ = std::fs::remove_dir_all(&temp);
                    end(&this, cx);
                    return fail(&this, cx, "not on the main thread".into());
                };
                let mut job = learning_skills_pdf::Job::start(mtm, &page.html, &printed(&temp, i), paper);
                let step = loop {
                    cx.background_executor().timer(POLL).await;
                    if progress.stopped() {
                        break None;
                    }
                    match job.poll() {
                        learning_skills_pdf::Step::Working => continue,
                        other => break Some(other),
                    }
                };
                drop(job);
                match step {
                    None => {
                        let _ = std::fs::remove_dir_all(&temp);
                        return end(&this, cx);
                    }
                    Some(learning_skills_pdf::Step::Failed(e)) => {
                        let _ = std::fs::remove_dir_all(&temp);
                        end(&this, cx);
                        return fail(&this, cx, page_failed(i, of, &e));
                    }
                    Some(_) => {}
                }
                progress.step();
                let _ = this.update(cx, |_, cx| cx.notify());
            }
            let left_out = maker.as_ref().map_or(0, PageMaker::left_out);
            let (to, told) = (picked.clone(), progress.clone());
            let written = cx.background_executor().spawn(async move { finish(&plan, &temp, &to, with_children, &told).map(|s| s.map(|s| (s, plan))) }).await;
            end(&this, cx);
            let written = match written {
                Ok(None) => return,
                Ok(Some(w)) => Ok(w),
                Err(e) => Err(e),
            };
            let _ = this.update_in(cx, |_, window, cx| match written {
                Ok((summary, plan)) => {
                    LAST_DIR.with(|d| *d.borrow_mut() = if with_children { Some(picked) } else { picked.parent().map(Path::to_path_buf) });
                    let done = md::Done { summary, plan };
                    let (title, detail) = md::summary(&done);
                    let detail = match (detail, left_out_line(left_out)) {
                        (Some(d), Some(l)) => Some(format!("{l}\n\n{d}")),
                        (d, l) => d.or(l),
                    };
                    let at = done.summary.at.clone();
                    let answer = window.prompt(PromptLevel::Info, &title, detail.as_deref(), &[PromptButton::new("Show in Finder"), PromptButton::ok("OK")], cx);
                    cx.spawn(async move |_, cx| {
                        if answer.await == Ok(0) {
                            cx.update(|cx| cx.reveal_path(&at));
                        }
                    })
                    .detach();
                }
                Err(e) => drop(window.prompt(PromptLevel::Warning, "The note couldn\u{2019}t be exported.", Some(&e), &[PromptButton::ok("OK")], cx)),
            });
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "export_pdf_tests.rs"]
mod tests;
