//! Many pictures at once (`docs/tasks/big-pastes.md` part 3): stored in
//! the background, then put in together, in their order, as one undo
//! step, where they were pasted, in the note they were pasted in, even
//! if he has typed, switched notes or closed the pane since.
//!
//! The workspace owns the job, not the editor: a closed pane's editor is
//! gone, the workspace isn't. One job runs at a time, so two pastes never
//! interleave. A window closed with its workspace drops its jobs: the
//! pictures already stored stay in `assets/`, and nothing more happens.

use crate::app::Workspace;
use crate::persistence;
use gpui::{AppContext, Context, EntityId, Task};
use learning_skills_core::{BlockId, BlockKind, Core, DocId, PastePlace};
use std::collections::VecDeque;
use std::path::PathBuf;

/// One paste waiting or being stored.
pub(crate) struct Job {
    note: DocId,
    place: PastePlace,
    paths: Vec<PathBuf>,
    /// The editor pasted in, and its revision then.
    editor: EntityId,
    rev: u64,
}

#[derive(Default)]
pub(crate) struct Jobs {
    waiting: VecDeque<Job>,
    running: Option<Task<()>>,
}

/// Each file stored in `assets`: its picture, or why not (its name and
/// the reason).
/// The pictures stored, and the ones that couldn't be: each file's name
/// and the raw error.
fn store_all(assets: &std::path::Path, paths: &[PathBuf]) -> (Vec<BlockKind>, Vec<(String, String)>) {
    let mut kinds = Vec::new();
    let mut bad = Vec::new();
    for p in paths {
        match learning_skills_store::assets::store_file_in(assets, p) {
            Ok(src) => kinds.push(BlockKind::Image { src, alt: None, width: None }),
            Err(e) => {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                bad.push((name, e.to_string()));
            }
        }
    }
    (kinds, bad)
}

/// The notice for pictures that couldn't be added: their names and what to
/// do; the raw errors for Copy Details only.
pub(crate) fn failed_notice(bad: &[(String, String)]) -> (String, String) {
    let shown = match bad {
        [(name, _)] => format!("Couldn't add {name}. Try adding it again."),
        _ => {
            let names: Vec<&str> = bad.iter().map(|(n, _)| n.as_str()).collect();
            format!("Couldn't add {} pictures: {}. Try adding them again.", bad.len(), names.join(", "))
        }
    };
    let raw: Vec<String> = bad.iter().map(|(n, e)| format!("{n}: {e}")).collect();
    (shown, crate::feedback::details("Adding pictures", &raw.join("\n")))
}

/// The notice when the note went before its pictures arrived.
pub(crate) fn note_gone(n: usize) -> String {
    if n == 1 {
        "The note was deleted, so the picture wasn't added.".into()
    } else {
        format!("The note was deleted, so the {n} pictures weren't added.")
    }
}

impl Workspace {
    /// The open note's editor asked for `paths` to be stored and put in at
    /// `place`.
    pub(crate) fn store_pictures(&mut self, paths: Vec<PathBuf>, place: PastePlace, rev: u64, cx: &mut Context<Self>) {
        let Some(note) = self.current else { return };
        let editor = self.editor.entity_id();
        self.picture_jobs.waiting.push_back(Job { note, place, paths, editor, rev });
        self.next_picture_job(cx);
    }

    /// The next job, if none is running.
    fn next_picture_job(&mut self, cx: &mut Context<Self>) {
        if self.picture_jobs.running.is_some() {
            return;
        }
        let Some(job) = self.picture_jobs.waiting.pop_front() else { return };
        // Found here, on the main thread: in tests the folder is the test's.
        let assets = persistence::assets_dir();
        let paths = job.paths.clone();
        self.picture_jobs.running = Some(cx.spawn(async move |ws, cx| {
            let (kinds, bad) = cx.background_spawn(async move { store_all(&assets, &paths) }).await;
            let _ = ws.update(cx, |ws, cx| {
                ws.picture_jobs.running = None;
                ws.pictures_stored(job, kinds, bad, cx);
                ws.next_picture_job(cx);
            });
        }));
    }

    /// A job's pictures, stored: into the note's editor here or in another
    /// window, else into the library as an edit is saved.
    fn pictures_stored(&mut self, job: Job, kinds: Vec<BlockKind>, bad: Vec<(String, String)>, cx: &mut Context<Self>) {
        if !bad.is_empty() {
            let (msg, details) = failed_notice(&bad);
            self.editor.update(cx, |ed, cx| ed.show_notice_with_details(msg, details, cx));
        }
        if kinds.is_empty() {
            return;
        }
        if !self.lib(cx).contains(job.note) {
            let msg = note_gone(kinds.len());
            self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
            return;
        }
        let mut last = self.put_in_pane(&job, kinds.clone(), cx);
        if last.is_none()
            && let Some(me) = self.me
        {
            crate::shared::for_other_windows(cx, me, |ws, _, cx| {
                if last.is_none() {
                    last = ws.put_in_pane(&job, kinds.clone(), cx);
                }
            });
        }
        if last.is_none() {
            // Shown nowhere: into the library, saved as an edit is (its
            // change logged, so it syncs), the ids the core gave them kept.
            let (note, place) = (job.note, job.place);
            last = self.shared.update(cx, |sh, cx| {
                let doc = sh.library.get(note).cloned()?;
                let mut core = Core::new(doc);
                let last = core.insert_blocks_at_place(place, kinds, false);
                sh.library.set_doc(note, core.doc);
                persistence::save_note(&mut sh.library, note);
                cx.notify();
                last
            });
        }
        // A paste waiting for the same place goes after these, never
        // between or before them (the place's block may even be gone: an
        // empty line the first took).
        if let Some(last) = last {
            for w in self.picture_jobs.waiting.iter_mut().filter(|w| w.note == job.note && w.place == job.place) {
                w.place = PastePlace::After(last);
            }
        }
    }

    /// Into the pane of this window showing the job's note, if one does:
    /// an edit of its editor, saved as his are (other panes and windows
    /// take it then). The last picture's id.
    fn put_in_pane(&mut self, job: &Job, kinds: Vec<BlockKind>, cx: &mut Context<Self>) -> Option<BlockId> {
        let editor = if self.current == Some(job.note) {
            self.editor.entity_id()
        } else {
            self.panes.parked.values().find(|p| p.current == Some(job.note))?.editor.entity_id()
        };
        let (place, pasted_in, rev) = (job.place, job.editor, job.rev);
        let mut last = None;
        self.in_pane_of(editor, cx, |ws, cx| {
            let caret = ws.editor.entity_id() == pasted_in && ws.editor.read(cx).core.revision() == rev;
            last = ws.editor.update(cx, |ed, cx| ed.put_pictures(place, kinds, caret, cx));
        });
        last
    }
}

#[cfg(test)]
#[path = "paste_pictures_tests.rs"]
mod tests;
