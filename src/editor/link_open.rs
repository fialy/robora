//! Where a click on a link goes (link-schemes.md), for every way of
//! following one: a click, the menu's Open, and Vim's Enter and gx. Only
//! web, mail, phone and note links open, and the app's own pack links
//! inside it; an attachment only as a File
//! block opens it (`store::files::open`); anything else opens nothing and
//! says so, with the target as text and Copy.

use super::{Editor, EditorEvent, LinkOpen, render::LinkHit};
use gpui::Context;
use learning_skills_core::links::{self, Target};
use learning_skills_store::files::{self, Open};

/// What a refused link's notice says.
pub(super) const REFUSED: &str = "This link wasn\u{2019}t opened: Robora opens only web, mail and note links.";

/// What's said when a save kept new unsafe links as their words
/// (link-schemes.md part 5): one sentence for all `n` of them, the first
/// one's target following it, with Copy. `place`: where they were, when
/// that isn't the note in front.
fn kept_as_text(n: usize, place: &str) -> String {
    if n == 1 {
        format!("A link{place} that wasn\u{2019}t safe was kept as plain text:")
    } else {
        format!("{n} links{place} that weren\u{2019}t safe were kept as plain text:")
    }
}

impl Editor {
    /// A save kept the links here that `gone` knows as their words: this
    /// editor's copy loses them too, as the saved note did (its words and
    /// block ids stay). No undo step of its own: ⌘Z goes back to before
    /// the link came, never to the link and round again. True if the
    /// note here changed.
    pub(crate) fn links_kept_as_text(&mut self, gone: &dyn Fn(&str) -> bool, cx: &mut Context<Self>) -> bool {
        let changed = !links::unlink(&mut self.core.doc.blocks, gone).is_empty();
        if changed {
            self.core.touch();
            cx.notify();
        }
        changed
    }

    /// Saves kept `n` new unsafe links as their words: said in one
    /// notice (`kept_as_text`) with the first one's `target` behind Copy,
    /// in its turn after whatever shows, never in its place (`queue`).
    /// `title`: their note's, when it isn't the one in front; else
    /// `notes`, when they were in more than one.
    pub(crate) fn say_links_kept_as_text(&mut self, n: usize, title: Option<&str>, notes: usize, target: Option<String>, cx: &mut Context<Self>) {
        let place = match title {
            Some(t) => format!(" in \u{201c}{}\u{201d}", crate::ask_about::shown_title(t)),
            None if notes > 1 => format!(" in {notes} notes"),
            None => String::new(),
        };
        self.queue(super::Notice { msg: kept_as_text(n, &place), how_long: std::time::Duration::from_secs(8), open: None, details: None, copy: target, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// Follow `hit`: here, in a new tab or to the right for a note.
    pub(super) fn follow_link(&mut self, hit: LinkHit, how: LinkOpen, cx: &mut Context<Self>) {
        let url = match hit {
            LinkHit::Wiki(target) => return cx.emit(EditorEvent::OpenSlug { target, how }),
            LinkHit::Url(url) => url,
        };
        match links::target(&url) {
            Target::Nothing => {}
            Target::Note(target) => cx.emit(EditorEvent::OpenSlug { target, how }),
            Target::System => cx.open_url(url.trim()),
            Target::File(name) => self.open_attachment(&name, &url, cx),
            Target::FileUrl(path) => match in_files(&path) {
                Some(name) => self.open_attachment(&name, &url, cx),
                None => self.refuse_link(&url, cx),
            },
            // The app's own pack link, valid: inside the app, never the
            // system. Any other robora: link is refused as the rest.
            Target::Refused if learning_skills_packs::pack_from_link(url.trim()).is_some() => cx.emit(EditorEvent::OpenPack(url.trim().to_string())),
            Target::Refused => self.refuse_link(&url, cx),
        }
    }

    /// `name` in the files folder, as its File block would open it; a
    /// name that isn't one there is refused as any link.
    fn open_attachment(&mut self, name: &str, url: &str, cx: &mut Context<Self>) {
        let what = files::open(&crate::persistence::assets_dir(), name);
        if matches!(what, Open::Refused(_)) {
            return self.refuse_link(url, cx);
        }
        super::file_block::run(&what);
    }

    fn refuse_link(&mut self, url: &str, cx: &mut Context<Self>) {
        self.show_notice_with_copy(REFUSED.to_string(), url.trim().to_string(), cx);
    }
}

/// A `file:` URL's path as a name in the files folder: the file is
/// right in it, its folder resolved (`files::open` checks the file).
fn in_files(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    let name = p.file_name()?.to_str()?;
    let dir = crate::persistence::assets_dir().join(files::DIR).canonicalize().ok()?;
    (p.parent()?.canonicalize().ok()? == dir).then(|| name.to_string())
}
