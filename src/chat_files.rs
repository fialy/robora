//! The chat's side of handing the AI files (`docs/design/ai-read-files.md`):
//! files taken in off the main thread, a PDF counted the same way, the
//! list sent with his next message and a neutral "(with N files)" in his
//! line, and the list emptied with another chat, a lock's cut or a quit.
//! The panel's chips, drop, paperclip and paste call these.

use crate::attachments::{self, Attachments, Kind};
use crate::chat::Chat;
use gpui::{AppContext, Context};
use learning_skills_core::DocId;
use std::path::PathBuf;

impl Chat {
    /// This chat's list, made on first use.
    pub(crate) fn files(&mut self) -> Result<&mut Attachments, String> {
        if self.attachments.is_none() {
            let root = crate::persistence::app_dir().join(attachments::FOLDER);
            self.attachments = Some(Attachments::new(&root).map_err(|_| attachments::CANT_OPEN.to_string())?);
        }
        Ok(self.attachments.as_mut().expect("just made"))
    }

    /// Hand over the files at `paths` (dropped, picked or pasted), each
    /// read once off the main thread; `from_note`: given from that note.
    /// A refusal is kept in `file_refusals` for the chips to say.
    pub(crate) fn hand_over_paths(&mut self, paths: Vec<PathBuf>, from_note: Option<DocId>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for path in paths {
                let read = cx
                    .background_spawn(async move {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        attachments::open_once(&path).map(|bytes| (name, bytes))
                    })
                    .await;
                let more = this.update(cx, |c, cx| {
                    match read {
                        Ok((name, bytes)) => {
                            c.hand_over_bytes(&name, &bytes, from_note, cx);
                        }
                        Err(e) => c.file_refusals.push(e.to_string()),
                    }
                    cx.notify();
                });
                if more.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Hand over `bytes` as `name` (a pasted picture, or a file read):
    /// its number, or `None` with why in `file_refusals`. A PDF is
    /// counted off the main thread, and taken off again if it can't be read.
    pub(crate) fn hand_over_bytes(&mut self, name: &str, bytes: &[u8], from_note: Option<DocId>, cx: &mut Context<Self>) -> Option<usize> {
        let added = self.files().and_then(|l| l.hand_over_bytes(name, bytes, from_note));
        let n = match added {
            Ok(n) => n,
            Err(e) => {
                self.file_refusals.push(e);
                return None;
            }
        };
        let file = self.attachments.as_ref().and_then(|l| l.get(n).ok()).cloned()?;
        if file.kind == Kind::Pdf {
            let copy = file.copy().to_path_buf();
            cx.spawn(async move |this, cx| {
                let pages = cx.background_spawn(async move { attachments::pdf_pages(&copy) }).await;
                let _ = this.update(cx, |c, cx| {
                    if let Some(l) = c.attachments.as_mut() {
                        match pages {
                            Ok(p) => l.set_pages(n, p),
                            Err(e) => {
                                l.remove(n);
                                c.file_refusals.push(e);
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        Some(n)
    }

    /// The ×: file `n` and its copy go.
    pub(crate) fn remove_file(&mut self, n: usize) {
        if let Some(l) = self.attachments.as_mut() {
            l.remove(n);
        }
    }

    /// Another chat, a lock's cut: the files and their copies go.
    pub(crate) fn drop_files(&mut self) {
        if let Some(l) = self.attachments.as_mut() {
            l.clear();
        }
        self.file_refusals.clear();
    }

    /// `(shown, model)` for a message: with files waiting, the list goes
    /// before what the model gets, and "(with N files)" after his line.
    pub(crate) fn with_files(&self, shown: String, model: String) -> (String, String) {
        match self.attachments.as_ref().and_then(|l| l.outgoing()) {
            Some((list, marker)) => (format!("{shown}\n\n{marker}"), format!("{list}\n\n{model}")),
            None => (shown, model),
        }
    }

    /// The message went: what was waiting went with it.
    pub(crate) fn files_sent(&mut self) {
        if let Some(l) = self.attachments.as_mut() {
            l.mark_sent();
        }
    }
}

#[cfg(test)]
#[path = "chat_files_tests.rs"]
mod tests;
