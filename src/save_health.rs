//! Changes that couldn't be saved are said, kept and offered at quit
//! (`docs/tasks/mac-failed-save-said.md`). `persistence` records every
//! save's result (`save_failure`); a window says it (a notice that stays
//! until a save works, and a "Not saved" mark), retries every
//! `RETRY`, and asks before a quit that would lose them.

use crate::persistence::SaveFail;
use learning_skills_core::Library;
use std::path::Path;
use std::time::Duration;

pub const DISK_FULL_WORDS: &str =
    "Robora couldn\u{2019}t save your changes: this Mac\u{2019}s disk is full. They\u{2019}re kept while Robora stays open. Free some space; Robora keeps trying.";
pub const NOT_OPENED_WORDS: &str = "Robora couldn\u{2019}t save your changes: the library couldn\u{2019}t be opened. They\u{2019}re kept while Robora stays open.";
pub const OTHER_WORDS: &str = "Robora couldn\u{2019}t save your changes. They\u{2019}re kept while Robora stays open.";
/// A setting that couldn't be written: the page shows what's stored.
pub const SETTING_NOT_SAVED: &str = "Couldn\u{2019}t save the setting, so it\u{2019}s as it was.";
pub const SETTING_DISK_FULL: &str = "Couldn\u{2019}t save the setting: this Mac\u{2019}s disk is full. It\u{2019}s as it was.";
/// Under a typed setting that couldn't be written (the text stays typed).
pub const FIELD_NOT_SAVED: &str = "Not saved, so the setting is as it was.";

/// His words for a setting's failed write.
pub fn setting_words(kind: SaveFail) -> &'static str {
    if kind == SaveFail::DiskFull { SETTING_DISK_FULL } else { SETTING_NOT_SAVED }
}

/// When a save works again.
pub const SAVED: &str = "Saved.";
/// The mark while anything is unsaved.
pub const MARK: &str = "Not saved";

/// How often unsaved changes are tried again, besides at each edit.
pub const RETRY: Duration = Duration::from_secs(10);

pub const QUIT_QUESTION: &str = "Some changes couldn\u{2019}t be saved. Keep them as a Markdown file before quitting?";
/// Under the question: what the file holds.
pub const KEEP_DETAIL: &str = "The file holds the unsaved notes\u{2019} text as plain Markdown, each under its title.";
/// Keep with nothing to put in a file (only a deletion waits, say).
pub const NOTHING_TO_KEEP: &str = "There was nothing to put in a file, so nothing was quit.";
pub const KEEP: &str = "Keep as File\u{2026}";
pub const QUIT_WITHOUT: &str = "Quit Without Them";
pub const CANCEL: &str = "Cancel";

/// His words for a failure of `kind`.
pub fn words(kind: SaveFail) -> &'static str {
    match kind {
        SaveFail::DiskFull => DISK_FULL_WORDS,
        SaveFail::NotOpened => NOT_OPENED_WORDS,
        SaveFail::Other => OTHER_WORDS,
    }
}

/// Whether quitting now would lose something: a save failed and something
/// in `lib` is still unsaved (`clean`: `lib.is_clean()`).
pub fn must_ask_before_quitting(clean: bool) -> bool {
    !clean && crate::persistence::save_failure().is_some()
}

/// The unsaved notes as one Markdown text, each under its title. `None`
/// when nothing is unsaved.
pub fn unsaved_markdown(lib: &Library) -> Option<String> {
    // Every note, parents before children, as the tree lists them.
    let mut ids = Vec::new();
    let mut todo: Vec<_> = lib.roots().iter().rev().copied().collect();
    while let Some(id) = todo.pop() {
        ids.push(id);
        todo.extend(lib.children(id).iter().rev().copied());
    }
    let parts: Vec<String> = ids
        .into_iter()
        .filter(|&id| lib.is_dirty(id))
        .filter_map(|id| lib.get(id))
        .map(|doc| {
            // Each under its title, so the file says where it belongs.
            let md = learning_skills_core::format::markdown::to_markdown(doc);
            if doc.title.text.is_empty() { format!("# Untitled\n\n{md}") } else { md }
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n---\n\n"))
}

/// Writes `markdown` to `file`, a place he picked: never inside the
/// library's folder.
pub fn keep_as_file(file: &Path, markdown: &str) -> Result<(), String> {
    let library = crate::persistence::db_path();
    let folder = library.parent().ok_or("the library has no folder")?;
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    let parent = file.parent().ok_or("not a file")?;
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    if parent.starts_with(&folder) {
        return Err("Pick a place outside the library\u{2019}s folder.".into());
    }
    std::fs::write(file, markdown).map_err(|e| e.to_string())
}

/// ⌘Q and Quit: through a window's `before_leaving`, so anything still
/// unsaved is asked about first.
pub fn quit(cx: &mut gpui::App) {
    let first = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>());
    let Some(w) = first else {
        cx.quit();
        return;
    };
    if w.update(cx, |ws, window, cx| ws.before_leaving(window, cx, |_, cx| cx.quit())).is_err() {
        cx.quit();
    }
}
