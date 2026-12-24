//! Markdown files picked in the open panel become child notes of the open
//! note (docs/tasks/import-markdown-file.md): File › Import Markdown
//! Files…, and the note's ⋯ menu.
//!
//! - **Notes** come only from `Library::create_note` (a UUID slug), their
//!   blocks from `from_markdown` with new random ids (`keep_ids` against
//!   nothing). Nothing in a file names a slug or a block id.
//! - **Pictures** a file names by a path inside its own folder are copied
//!   by `assets::store_file_in` (its size and kind checks). A URL, a path
//!   out of the folder (`..`, absolute, a link out), anything not a file,
//!   or one too big is refused and stays as its words. Nothing is fetched.
//! - **The files** are read off the main thread; the notes go in in one
//!   step. File names are shown in the summary only, never logged.
//! - **⌘Z right after** deletes them all through the delete path, so they
//!   go to Deleted Notes like any delete.

use crate::app::Workspace;
use gpui::{Context, PathPromptOptions, Window, actions};
use learning_skills_core::{Block, BlockKind, DocId, RichText};
use std::path::{Path, PathBuf};

actions!(md_import, [ImportMarkdown]);

/// The most files at once.
pub const MAX_FILES: usize = 200;
/// The largest file, in bytes.
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;

/// What the picked files made, read off the main thread.
#[derive(Debug, Default)]
pub struct Read {
    /// Each note: its title, its blocks; in the order picked.
    pub notes: Vec<(String, Vec<Block>)>,
    /// Pictures copied in.
    pub pictures: usize,
    /// Files not imported: their names, and why.
    pub files_left: Vec<(String, String)>,
    /// Pictures not brought in: the path as written, and why.
    pub pictures_left: Vec<(String, String)>,
    /// Recordings a file names that aren't this Mac's (left as their
    /// words): the path as written, and why.
    pub recordings_left: Vec<(String, String)>,
}

/// A note an import made, as it made it: ⌘Z takes it back only while
/// it's still so.
#[derive(Debug, Clone)]
pub struct Made {
    pub id: DocId,
    pub title: String,
    pub blocks: Vec<Block>,
}

/// `paths` read as notes, their pictures copied into `assets`.
pub fn read_files(paths: &[PathBuf], assets: &Path) -> Read {
    let mut r = Read::default();
    let (now, later) = paths.split_at(paths.len().min(MAX_FILES));
    for p in later {
        r.files_left.push((p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), format!("beyond the first {MAX_FILES} at once")));
    }
    for p in now {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match read_one(p, assets, &mut r) {
            Ok(note) => r.notes.push(note),
            Err(why) => r.files_left.insert(r.files_left.len() - later.len(), (name, why.into())),
        }
    }
    r
}

/// One file as a note: its title and blocks.
fn read_one(p: &Path, assets: &Path, r: &mut Read) -> Result<(String, Vec<Block>), &'static str> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "md" && ext != "markdown" {
        return Err("not a Markdown file");
    }
    let meta = std::fs::metadata(p).map_err(|_| "it couldn\u{2019}t be read")?;
    if meta.is_dir() {
        return Err("a folder");
    }
    if !meta.is_file() {
        return Err("not a file");
    }
    if meta.len() > MAX_BYTES {
        return Err("over 5 MB");
    }
    // Never more than the limit, even if it grew since it was looked at.
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(p).map_err(|_| "it couldn\u{2019}t be read")?, MAX_BYTES + 1), &mut bytes)
        .map_err(|_| "it couldn\u{2019}t be read")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("over 5 MB");
    }
    let text = String::from_utf8(bytes).map_err(|_| "not UTF-8 text")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (title, body) = title_of(text, &stem);
    let mut blocks = learning_skills_core::format::markdown::from_markdown(body);
    let dir = p.parent().unwrap_or(Path::new("."));
    pictures_in(&mut blocks, dir, assets, r);
    // New random ids: none from the file, none from the reader's count.
    learning_skills_engine::keep_ids(&[], &mut blocks);
    Ok((title, blocks))
}

/// The title: a first line "# …" (blank lines before it aside), taken out
/// of the body; otherwise the file's name.
fn title_of<'a>(text: &'a str, stem: &str) -> (String, &'a str) {
    let start = text.len() - text.trim_start_matches(['\n', '\r', ' ', '\t']).len();
    let rest = &text[start..];
    let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
    match line.trim_end().strip_prefix("# ").map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => (t.to_string(), after),
        None => (stem.to_string(), text),
    }
}

/// Each picture of `blocks` (any depth) copied in from `dir`, or refused
/// and left as its words. A recording stays only if it's one of this
/// Mac's (`recording::clip_file`); otherwise its words.
fn pictures_in(blocks: &mut [Block], dir: &Path, assets: &Path, r: &mut Read) {
    for b in blocks {
        pictures_in(&mut b.children, dir, assets, r);
        if let BlockKind::Audio { src, .. } = &b.kind {
            if crate::recording::clip_file(src).is_none() {
                let shown = if b.text.text.trim().is_empty() {
                    Path::new(src.as_str()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Recording".into())
                } else {
                    b.text.text.clone()
                };
                r.recordings_left.push((src.clone(), "not one of this Mac\u{2019}s recordings".into()));
                b.kind = BlockKind::Text;
                b.text = RichText::plain(shown);
            }
            continue;
        }
        let BlockKind::Image { src, alt, .. } = &mut b.kind else { continue };
        match copy_picture(src, dir, assets) {
            Ok(name) => {
                *src = name;
                r.pictures += 1;
            }
            Err(why) => {
                let words = alt.clone().filter(|a| !a.trim().is_empty()).unwrap_or_else(|| {
                    Path::new(src.as_str()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| src.clone())
                });
                r.pictures_left.push((src.clone(), why.into()));
                b.kind = BlockKind::Text;
                b.text = RichText::plain(words);
            }
        }
    }
}

/// The picture `src` names, from `dir`, into `assets`: its name there.
/// Only a file inside `dir` once links are followed; never fetched.
fn copy_picture(src: &str, dir: &Path, assets: &Path) -> Result<String, &'static str> {
    let lower = src.to_ascii_lowercase();
    if lower.contains("://") || lower.starts_with("data:") || lower.starts_with("//") {
        return Err("on the web");
    }
    // Written by other apps as `my%20pic.png`: read as `my pic.png`.
    let decoded = percent_decoded(src);
    let named = Path::new(&decoded);
    let at = if named.is_absolute() { named.to_path_buf() } else { dir.join(named) };
    let home = dir.canonicalize().map_err(|_| "not found")?;
    let real = at.canonicalize().map_err(|_| "not found")?;
    if !real.starts_with(&home) {
        return Err("outside the file\u{2019}s folder");
    }
    if !real.is_file() {
        return Err("not a file");
    }
    learning_skills_store::assets::store_file_in(assets, &real).map_err(|e| match e {
        learning_skills_store::assets::ImageError::TooBig(..) => "too big",
        learning_skills_store::assets::ImageError::Format(_) => "not a kind of picture the app shows",
        _ => "it couldn\u{2019}t be read",
    })
}

/// `%XX` as the byte it stands for; as written when that isn't text.
fn percent_decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// "1 note", "3 notes".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// Up to three names, then how many more.
fn some_names(left: &[(String, String)]) -> String {
    let mut s = left.iter().take(3).map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ");
    if left.len() > 3 {
        s.push_str(&format!(" and {} more", left.len() - 3));
    }
    s
}

/// The summary line, and its details (the names, in full, with why).
pub fn summary(r: &Read) -> (String, Option<String>) {
    let mut line = if r.notes.is_empty() {
        "Nothing was imported.".to_string()
    } else if r.pictures > 0 {
        format!("Imported {}, {}.", count(r.notes.len(), "note", "notes"), count(r.pictures, "picture", "pictures"))
    } else {
        format!("Imported {}.", count(r.notes.len(), "note", "notes"))
    };
    let mut details = Vec::new();
    if !r.files_left.is_empty() {
        let verb = if r.files_left.len() == 1 { "wasn\u{2019}t" } else { "weren\u{2019}t" };
        line.push_str(&format!(" {} {verb} imported: {}.", count(r.files_left.len(), "file", "files"), some_names(&r.files_left)));
        details.push("Files not imported:".to_string());
        details.extend(r.files_left.iter().map(|(n, w)| format!("{n}: {w}")));
    }
    if !r.pictures_left.is_empty() {
        let verb = if r.pictures_left.len() == 1 { "wasn\u{2019}t" } else { "weren\u{2019}t" };
        line.push_str(&format!(" {} {verb} brought in: {}.", count(r.pictures_left.len(), "picture", "pictures"), some_names(&r.pictures_left)));
        details.push("Pictures not brought in:".to_string());
        details.extend(r.pictures_left.iter().map(|(n, w)| format!("{n}: {w}")));
    }
    if !r.recordings_left.is_empty() {
        let verb = if r.recordings_left.len() == 1 { "wasn\u{2019}t" } else { "weren\u{2019}t" };
        line.push_str(&format!(" {} {verb} brought in: {}.", count(r.recordings_left.len(), "recording", "recordings"), some_names(&r.recordings_left)));
        details.push("Recordings not brought in:".to_string());
        details.extend(r.recordings_left.iter().map(|(n, w)| format!("{n}: {w}")));
    }
    (line, (!details.is_empty()).then(|| details.join("\n")))
}

impl Workspace {
    /// The open panel for Markdown files; what's picked is imported.
    pub(crate) fn pick_markdown(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Import".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |ws, cx| ws.import_markdown(paths, cx));
            }
        })
        .detach();
    }

    /// `paths` as children of the open note (none open: at the top
    /// level). Read off the main thread; the notes go in in one step.
    pub(crate) fn import_markdown(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let parent = self.current;
        let assets = crate::persistence::assets_dir();
        let read = cx.background_executor().spawn(async move { read_files(&paths, &assets) });
        cx.spawn(async move |this, cx| {
            let r = read.await;
            let _ = this.update(cx, |ws, cx| ws.add_imported(parent, r, cx));
        })
        .detach();
    }

    /// What `read_files` made, into the library under `parent` (if it's
    /// still there), in one step; the summary said; ⌘Z right after takes
    /// it back.
    fn add_imported(&mut self, parent: Option<DocId>, mut r: Read, cx: &mut Context<Self>) {
        let parent = parent.filter(|&p| self.lib(cx).contains(p));
        let notes = std::mem::take(&mut r.notes);
        let ids = self.shared.update(cx, |sh, cx| {
            cx.notify();
            let mut ids = Vec::new();
            for (title, blocks) in notes {
                let Some(id) = sh.library.create_note(&title, parent) else { continue };
                if let Some(d) = sh.library.get_mut(id) {
                    d.blocks = blocks;
                }
                sh.made_here.insert(id);
                ids.push(id);
            }
            crate::persistence::save_changes(&mut sh.library);
            ids
        });
        let lib = self.lib(cx);
        self.last_import = ids.iter().filter_map(|&id| lib.get(id).map(|d| Made { id, title: d.title.text.clone(), blocks: d.blocks.clone() })).collect();
        for &id in &ids {
            // A locked parent's children are locked as soon as they're saved.
            crate::ai_lock_ui::after_create(parent, id);
        }
        if let Some(p) = parent.filter(|_| !ids.is_empty()) {
            self.unfold_to(p, crate::sidebar::Slot::Tree, cx);
        }
        self.persist_structure(cx);
        r.notes = vec![(String::new(), Vec::new()); ids.len()];
        let (line, details) = summary(&r);
        self.editor.update(cx, |ed, cx| {
            match details {
                Some(d) => ed.show_notice_with_details(line, d, cx),
                None => ed.show_notice(line, cx),
            }
            // Never a note removed outright: with Deleted Notes off there's
            // no ⌘Z for an import.
            ed.import_undo = (!ids.is_empty() && crate::trash_ui::on()).then(|| (ed.core.revision(), ids));
        });
        cx.notify();
    }

    /// ⌘Z right after an import: its notes deleted as one step, by the
    /// delete path (`remove_notes_now`), so they're in Deleted Notes like
    /// any delete. Only those still as the import made them: one edited
    /// since (here, in another window, by sync), given notes under it, or
    /// linked to from a note outside the import stays, and the line names it.
    pub(crate) fn undo_import(&mut self, notes: Vec<DocId>, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::trash_ui::on() {
            return;
        }
        self.finish_note(cx);
        self.flush_current(cx);
        let made = std::mem::take(&mut self.last_import);
        let ours: std::collections::HashSet<DocId> = notes.iter().copied().collect();
        let lib = self.lib(cx);
        let (mut take, mut kept) = (Vec::new(), Vec::new());
        for id in notes.into_iter().filter(|&id| lib.contains(id)) {
            let d = lib.get(id);
            let as_made = made.iter().find(|m| m.id == id).is_some_and(|m| d.is_some_and(|d| d.title.text == m.title && d.blocks == m.blocks));
            let alone = lib.children(id).is_empty();
            let unlinked = learning_skills_core::links::backlinks(lib, id).iter().all(|b| ours.contains(&b.doc));
            if as_made && alone && unlinked {
                take.push(id);
            } else {
                kept.push(d.map(|d| d.title.text.clone()).unwrap_or_default());
            }
        }
        if take.is_empty() && kept.is_empty() {
            return;
        }
        if !take.is_empty() {
            self.remove_notes_now(&take, window, cx);
            self.refresh_trash_everywhere(cx);
        }
        let n = take.len();
        let mut msg = match n {
            0 => String::new(),
            1 => "1 imported note moved to Deleted Notes.".to_string(),
            n => format!("{n} imported notes moved to Deleted Notes."),
        };
        if !kept.is_empty() {
            let verb = if kept.len() == 1 { "was" } else { "were" };
            let left: Vec<(String, String)> = kept.into_iter().map(|t| (t, String::new())).collect();
            if !msg.is_empty() {
                msg.push(' ');
            }
            msg.push_str(&format!("{} {verb} changed since the import, so kept: {}.", count(left.len(), "note", "notes"), some_names(&left)));
        }
        self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
        cx.notify();
    }
}

#[cfg(test)]
#[path = "md_import_tests.rs"]
mod tests;
