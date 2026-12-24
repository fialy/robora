//! Export as Markdown, from the sidebar row's menu (export-markdown.md):
//! the questions, the dialog, then the plan and the writing off the main
//! thread, and a summary on screen. Nothing here is logged.
//!
//! The questions are the app's own prompts: the links (Obsidian's or
//! standard, the last choice first), then, only when something in the
//! export is locked from the AI, whether to include it.

use crate::app::Workspace;
use gpui::{Context, PathPromptOptions, PromptButton, PromptLevel, Window};
use learning_skills_core::DocId;
use learning_skills_core::format::export::{self, ASSETS, Ask, Links, Plan, Refused};
use std::path::{Path, PathBuf};

/// The links last chosen (`wiki` or `standard`): this Mac's own.
pub const LINKS_KEY: &str = "export.links";

thread_local! {
    /// The last folder exported to, this run.
    pub(crate) static LAST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

const OBSIDIAN: &str = "Obsidian Links";
const STANDARD: &str = "Standard Links";
pub const LEAVE_OUT: &str = "Leave Them Out";
pub const INCLUDE: &str = "Include Them";
pub const DONT_EXPORT: &str = "Don\u{2019}t Export";
/// The line under the locked question (row 35).
pub const PLAIN_TEXT: &str = "Exported files are plain text: any app or assistant that can read the folder can read them.";
pub const UNREADABLE: &str = "The list of notes locked from the AI couldn\u{2019}t be read, so nothing was exported.";

/// The row menu's two items: one note, and (with children) the note and
/// every note under it.
pub(crate) fn menu_items(
    ws: &Workspace,
    id: DocId,
    close: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + Clone + 'static,
    cx: &mut Context<Workspace>,
) -> Vec<crate::design::menu::MenuItem> {
    use crate::design::menu::MenuItem;
    let has_children = !ws.lib(cx).children(id).is_empty();
    let c1 = close.clone();
    let mut items = vec![MenuItem::new("row-menu-export", "Export as Markdown\u{2026}").icon("download").on_click(cx.listener(move |ws, _, window, cx| {
        c1(ws, window, cx);
        ws.export_markdown(id, false, window, cx);
    }))];
    if has_children {
        let c2 = close.clone();
        items.push(MenuItem::new("row-menu-export-tree", "Export with Notes Under It\u{2026}").icon("download").on_click(cx.listener(move |ws, _, window, cx| {
            c2(ws, window, cx);
            ws.export_markdown(id, true, window, cx);
        })));
    }
    let c3 = close.clone();
    items.push(MenuItem::new("row-menu-export-pdf", "Export as PDF\u{2026}").icon("download").on_click(cx.listener(move |ws, _, window, cx| {
        c3(ws, window, cx);
        ws.export_pdf(id, false, window, cx);
    })));
    if has_children {
        items.push(MenuItem::new("row-menu-export-pdf-tree", "Export with Notes Under It as PDF\u{2026}").icon("download").on_click(cx.listener(move |ws, _, window, cx| {
            close(ws, window, cx);
            ws.export_pdf(id, true, window, cx);
        })));
    }
    items
}

/// What the export takes from the app besides the library, read on the
/// main thread when it starts.
pub(crate) struct Snapshot {
    pub(crate) locked: std::collections::HashSet<DocId>,
    uids: std::collections::HashMap<DocId, String>,
    pub(crate) assets: PathBuf,
    pub(crate) audio: PathBuf,
}

impl Workspace {
    /// The questions, the dialog, then the export.
    pub(crate) fn export_markdown(&mut self, id: DocId, with_children: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = snapshot(self, id, with_children, cx) else {
            drop(window.prompt(PromptLevel::Warning, UNREADABLE, None, &[PromptButton::ok("OK")], cx));
            return;
        };
        let wiki_first = crate::persistence::read_meta(LINKS_KEY).as_deref() != Some("standard");
        let buttons = if wiki_first {
            [PromptButton::ok(OBSIDIAN), PromptButton::new(STANDARD), PromptButton::cancel("Cancel")]
        } else {
            [PromptButton::ok(STANDARD), PromptButton::new(OBSIDIAN), PromptButton::cancel("Cancel")]
        };
        let what = if with_children { "this note and the notes under it" } else { "this note" };
        let links = window.prompt(
            PromptLevel::Info,
            &format!("Export {what} as Markdown"),
            Some("Obsidian links work when the exported folder is opened as a vault in Obsidian. Standard links work in any Markdown app."),
            &buttons,
            cx,
        );
        let in_export = notes_in(self.lib(cx), id, with_children);
        let locked_n = in_export.iter().filter(|n| snap.locked.contains(n)).count();
        let root_locked = snap.locked.contains(&id);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = links.await else { return };
            let chosen = match (answer, wiki_first) {
                (0, true) | (1, false) => Links::Wiki,
                (1, true) | (0, false) => Links::Standard,
                _ => return,
            };
            crate::persistence::write_meta(LINKS_KEY, if chosen == Links::Wiki { "wiki" } else { "standard" });
            // Something locked from the AI: asked, the plain-text line
            // under it; left out unless he says otherwise.
            let mut include_locked = false;
            if locked_n > 0 {
                let (q, buttons) = locked_question(root_locked, locked_n);
                let Ok(asked) = this.update_in(cx, |_, window, cx| window.prompt(PromptLevel::Warning, &q, Some(PLAIN_TEXT), &buttons, cx)) else { return };
                let Ok(a) = asked.await else { return };
                match buttons.get(a).map(|b| b.label().to_string()) {
                    Some(l) if l == INCLUDE => include_locked = true,
                    Some(l) if l == LEAVE_OUT => {}
                    _ => return,
                }
            }
            let dir = LAST_DIR.with(|d| d.borrow().clone()).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Downloads"));
            let Ok(name) = this.update(cx, |ws, cx| ws.lib(cx).get(id).map(|d| export::file_name(&d.title.text)).unwrap_or_default()) else { return };
            let picked = if with_children {
                let Ok(rx) = this.update(cx, |_, cx| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Export".into()) })) else { return };
                match rx.await {
                    Ok(Ok(Some(p))) => p.into_iter().next(),
                    _ => None,
                }
            } else {
                let Ok(rx) = this.update(cx, |_, cx| cx.prompt_for_new_path(&dir, Some(&format!("{name}.md")))) else { return };
                match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                }
            };
            let Some(picked) = picked else { return };
            // The plan from the library as it is now (a read, on this
            // thread); the files written on another.
            // The library as it is now, copied (a big tree's plan takes
            // too long for this thread); the plan and the files on another.
            let Ok(now) = this.update(cx, |ws, cx| Now::take(ws.lib(cx), &snap, id, with_children, include_locked)) else { return };
            let done = cx.background_executor().spawn(async move { write(&now, &snap, id, with_children, chosen, &picked).map(|r| (r, picked)) }).await;
            let _ = this.update_in(cx, |_, window, cx| match done {
                Ok((done, picked)) => {
                    LAST_DIR.with(|d| *d.borrow_mut() = if with_children { Some(picked) } else { picked.parent().map(Path::to_path_buf) });
                    let (title, detail) = summary(&done);
                    let at = done.summary.at.clone();
                    let answer = window.prompt(PromptLevel::Info, &title, detail.as_deref(), &[PromptButton::new("Show in Finder"), PromptButton::ok("OK")], cx);
                    cx.spawn(async move |_, cx| {
                        if answer.await == Ok(0) {
                            cx.update(|cx| cx.reveal_path(&at));
                        }
                    })
                    .detach();
                }
                Err(e) => {
                    drop(window.prompt(PromptLevel::Warning, "The note couldn\u{2019}t be exported.", Some(&e), &[PromptButton::ok("OK")], cx));
                }
            });
        })
        .detach();
    }
}

/// The question when something in the export is locked from the AI.
/// No key exports it: Return presses the first button, and GPUI's Mac
/// alert puts the focus (Space, with Full Keyboard Access) on the last
/// button that isn't cancel-type. So Include Them is never first or
/// last; Cancel is last as a plain button, which NSAlert still gives
/// Escape by its title.
pub(crate) fn locked_question(root_locked: bool, n: usize) -> (String, Vec<PromptButton>) {
    if root_locked {
        ("This note is locked from the AI. Export it anyway?".into(), vec![PromptButton::ok(DONT_EXPORT), PromptButton::new(INCLUDE), PromptButton::new("Cancel")])
    } else {
        (
            format!("{n} {} locked from the AI. Leave them out, with the notes under them?", if n == 1 { "note here is" } else { "notes here are" }),
            vec![PromptButton::ok(LEAVE_OUT), PromptButton::new(INCLUDE), PromptButton::new("Cancel")],
        )
    }
}

/// The library, its locks and uids, and the app's folders, as they are
/// now. `None` when the lock list can't be read: nothing is exported.
pub(crate) fn snapshot(ws: &Workspace, id: DocId, with_children: bool, cx: &Context<Workspace>) -> Option<Snapshot> {
    let access = crate::ai_lock::access().ok()?;
    let notes = notes_in(ws.lib(cx), id, with_children);
    let locked = notes.iter().copied().filter(|&n| access.is_locked(n)).collect();
    let mut uids = std::collections::HashMap::new();
    crate::persistence::with_conn(|c| {
        for &n in &notes {
            if let Ok(u) = c.query_row("SELECT uid FROM cards WHERE id = ?", [n.0 as i64], |r| r.get::<_, String>(0)) {
                uids.insert(n, u);
            }
        }
    });
    let app = crate::persistence::app_dir();
    Some(Snapshot { locked, uids, assets: crate::persistence::assets_dir(), audio: app.join("audio") })
}

/// `id`, and with children every note under it.
pub(crate) fn notes_in(lib: &learning_skills_core::Library, id: DocId, with_children: bool) -> Vec<DocId> {
    let mut out = vec![id];
    if with_children {
        let mut stack: Vec<DocId> = lib.children(id).to_vec();
        while let Some(n) = stack.pop() {
            stack.extend(lib.children(n).iter().copied());
            out.push(n);
        }
    }
    out
}

/// What was written, with the plan's counts for the summary.
pub(crate) struct Done {
    pub summary: crate::export_md::Summary,
    pub plan: Plan,
}

/// The library and its locks as they are once the folder is picked, for
/// the plan on another thread.
pub(crate) struct Now {
    /// Every note's id, slug, place and title (links find notes by
    /// those), and the whole of the notes exported.
    pub(crate) lib: learning_skills_core::Library,
    /// What's left out.
    pub(crate) locked: std::collections::HashSet<DocId>,
}

impl Now {
    pub(crate) fn take(lib: &learning_skills_core::Library, snap: &Snapshot, id: DocId, with_children: bool, include_locked: bool) -> Now {
        // "Include Them" was about the notes counted when he was asked: a
        // note locked since (or with the list unreadable now) is left out
        // either way.
        let access = crate::ai_lock::access().ok();
        let now = |n| access.as_ref().is_none_or(|a| a.is_locked(n));
        let exported: std::collections::HashSet<DocId> = notes_in(lib, id, with_children).into_iter().collect();
        let mut copy = learning_skills_core::Library::new();
        let mut locked = std::collections::HashSet::new();
        // Parents before children, in the tree's order. Only notes in the
        // tree are copied: a link `resolve` could follow outside it (none
        // known) becomes plain text on the copy, which errs safe.
        let mut stack: Vec<(DocId, Option<DocId>)> = lib.roots().iter().rev().map(|&r| (r, None)).collect();
        while let Some((n, parent)) = stack.pop() {
            let (Some(doc), Some(slug)) = (lib.get(n), lib.slug(n)) else { continue };
            if copy.insert_with_id(n, "", parent, slug).is_none() {
                continue;
            }
            if exported.contains(&n) {
                copy.set_doc(n, doc.clone());
            } else if let Some(d) = copy.get_mut(n) {
                d.title = doc.title.clone();
            }
            if if include_locked { !snap.locked.contains(&n) && now(n) } else { snap.locked.contains(&n) || now(n) } {
                locked.insert(n);
            }
            stack.extend(lib.children(n).iter().rev().map(|&c| (c, Some(n))));
        }
        Now { lib: copy, locked }
    }
}

/// The plan, then the files: off the main thread.
fn write(now: &Now, snap: &Snapshot, id: DocId, with_children: bool, links: Links, picked: &Path) -> Result<Done, String> {
    let assets = if with_children { ASSETS.to_string() } else { crate::export_md::free_assets_name(picked) };
    let locked = |n| now.locked.contains(&n);
    let uid = |n| snap.uids.get(&n).cloned();
    let source = |k: &learning_skills_core::BlockKind| crate::export_md::source_for(k, &snap.assets, &snap.audio);
    let plan = export::plan(&Ask { lib: &now.lib, root: id, with_children, links, include_locked: false, locked: &locked, uid: &uid, source: &source, assets: &assets }).map_err(|r| match r {
        Refused::Locked => "It\u{2019}s locked from the AI.".to_string(),
        Refused::NoNote => "It isn\u{2019}t there any more.".to_string(),
    })?;
    // A Cancel while it runs comes with step 4's "Exporting…".
    let run = crate::export_md::Run { go_on: &|| Ok(()), summary: Some((links, crate::persistence::now())), ..Default::default() };
    let summary = if with_children { crate::export_md::write_tree_with(&plan, picked, &run) } else { crate::export_md::write_one_with(&plan, picked, &run) }.map_err(|e| e.to_string())?;
    Ok(Done { summary, plan })
}

/// The summary's title and its lines, on screen only: counts, the copies'
/// names, and the notes' files in the tree's order. Never a path outside
/// the export, and never logged.
pub(crate) fn summary(done: &Done) -> (String, Option<String>) {
    let s = &done.summary;
    let p = &done.plan;
    let notes = if s.files == 1 { "1 note".to_string() } else { format!("{} notes", s.files) };
    let files = match s.copied {
        0 => String::new(),
        1 => " and 1 file".into(),
        n => format!(" and {n} files"),
    };
    let title = format!("Exported {notes}{files}.");
    let mut lines = Vec::new();
    if p.locked_left_out > 0 {
        let under = match p.under_locked_left_out {
            0 => String::new(),
            1 => ", with 1 note under it".into(),
            n => format!(", with {n} notes under them"),
        };
        lines.push(format!(
            "{} locked from the AI {} left out{under}.",
            if p.locked_left_out == 1 { "1 note".to_string() } else { format!("{} notes", p.locked_left_out) },
            if p.locked_left_out == 1 { "was" } else { "were" }
        ));
    }
    if !p.not_copied.is_empty() {
        let n = p.not_copied.len();
        lines.push(format!("{n} {} outside the app\u{2019}s own folders, so {} copied: the notes name {} \u{201C}(not exported)\u{201D}.", if n == 1 { "file is" } else { "files are" }, if n == 1 { "it wasn\u{2019}t" } else { "they weren\u{2019}t" }, if n == 1 { "it" } else { "them" }));
    }
    if !s.not_copied.is_empty() {
        lines.push(format!("{} couldn\u{2019}t be copied: {}.", if s.not_copied.len() == 1 { "1 file" } else { "Some files" }, s.not_copied.join(", ")));
    }
    if p.files.len() > 1 {
        lines.push(format!("The notes, in the order of your tree:\n{}", p.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join("\n")));
    }
    (title, (!lines.is_empty()).then(|| lines.join("\n\n")))
}

#[cfg(test)]
#[path = "export_md_menu_tests.rs"]
mod tests;
