//! Pictures in an AI reply. Nothing a reply holds makes a network call by
//! being shown (docs/tasks/ai-panel-text.md, part 1): a reply, which a web
//! page or a note can steer, could otherwise send text to any address in
//! a picture's URL. So a web picture there is a link, never fetched,
//! whatever "Load pictures from the web" says; and only a plain file name
//! in `assets/` is drawn (`image::file_of`). Notes don't change.

use crate::editor::image;
use learning_skills_core::text::{Marks, Run};
use learning_skills_core::{Block, BlockId, BlockKind, RichText};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// `blocks` (a reply's) with their pictures made safe to show.
pub(crate) fn only_safe_pictures(blocks: &mut [Block]) {
    for b in blocks {
        only_safe_pictures(&mut b.children);
        let BlockKind::Image { src, alt, .. } = &b.kind else { continue };
        let alt = alt.clone().filter(|a| !a.trim().is_empty());
        let text = if image::is_remote(src) {
            // Its alt text, or the address, as a link the browser opens.
            let words = alt.unwrap_or_else(|| src.trim().to_string());
            let link = Marks { link: Some(src.trim().to_string()), ..Marks::default() };
            RichText { runs: vec![Run { len: words.len(), marks: link }], text: words }
        } else if image::file_of(src).is_some() {
            continue;
        } else {
            // A path with folders, `..` or from the root: no file of ours.
            RichText::plain(alt.unwrap_or_default())
        };
        b.kind = BlockKind::Text;
        b.text = text;
    }
}

// ---- SVGs drawn in a reply (part 3) ----

/// At most this many SVGs are drawn in one reply; the rest stay code.
pub(crate) const MAX_REPLY_SVGS: usize = 10;

/// Where a reply's SVGs are kept to be drawn: this user's temporary
/// folder, outside the library, one folder per running app (by process
/// id, so two apps never empty each other's); those of apps that are gone
/// are removed at start. Never a picture
/// of the library's (`file_of` takes only a plain name in `assets/`),
/// never synced, and a reply can't name it: its own pictures are made safe
/// (`only_safe_pictures`) before these are added. Tests: inside their own
/// test folder.
pub(crate) fn reply_svgs_dir() -> PathBuf {
    // Resolved (macOS's temporary folder is reached through a link), so a
    // drawing's path is the one `drawn_file` resolves it to.
    let parent = parent_dir();
    let _ = std::fs::create_dir_all(&parent);
    parent.canonicalize().unwrap_or(parent).join(format!("{REPLY_SVGS}{}", std::process::id()))
}

/// `src` if it's an SVG this app drew for a reply: a `<name>.svg` file
/// directly in `reply_svgs_dir`, resolved (a link there can't lead out),
/// as that resolved path.
/// Anything else is no drawing of ours (`image::resolve`).
pub(crate) fn drawn_file(src: &str) -> Option<PathBuf> {
    let p = Path::new(src);
    if p.extension().and_then(|e| e.to_str()) != Some("svg") {
        return None;
    }
    let dir = reply_svgs_dir().canonicalize().ok()?;
    let real = p.canonicalize().ok()?;
    // The resolved path: the file checked is the file read.
    (real.parent() == Some(dir.as_path()) && real.is_file()).then_some(real)
}

fn parent_dir() -> PathBuf {
    #[cfg(test)]
    return crate::persistence::assets_dir();
    #[cfg(not(test))]
    std::env::temp_dir()
}

/// The folders' names, before the process id: how a drawn reply SVG is
/// told apart (`drawn_hash`).
const REPLY_SVGS: &str = "robora-reply-svgs-";

/// The folders in `parent` of apps no longer running (their process id
/// answers no signal), removed; this app's and other running apps' stay.
fn remove_gone(parent: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else { return };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(REPLY_SVGS)).and_then(|p| p.parse::<i32>().ok()) else { continue };
        // SAFETY: signal 0 only asks whether the process exists.
        let alive = pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM));
        if !alive {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

static CLEARED: std::sync::Once = std::sync::Once::new();

/// At launch: the folders of apps that are gone (a crash leaves its own)
/// removed, once a run, also when this run never draws a reply.
pub(crate) fn sweep_at_launch() {
    CLEARED.call_once(|| remove_gone(&parent_dir()));
}

/// At quit: this app's own folder goes; other running apps' stay.
pub(crate) fn remove_ours() {
    let _ = std::fs::remove_dir_all(reply_svgs_dir());
}

/// This app's folder, the gone apps' removed once a run, before the first
/// reply is drawn.
fn fresh_dir() -> PathBuf {
    sweep_at_launch();
    reply_svgs_dir()
}

thread_local! {
    /// The SVGs the helper called bad (by hash), until the app quits: shown
    /// as code. And those already asked, so each is asked once.
    static BAD: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static ASKED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// Each drawing's source, by hash: what a copy of it gives.
    static DRAWN: RefCell<std::collections::HashMap<String, String>> = RefCell::new(Default::default());
    /// The drawings (by hash) whose code is shown under them ("Show Source").
    static SOURCES: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// Bumped when one is found bad or its source shown or hidden, so the
    /// replies are drawn again.
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Changes when what a reply's SVGs look like may have changed.
pub(crate) fn generation() -> u64 {
    GENERATION.get()
}

/// Whether the code of the drawing `hash` is shown under it.
pub(crate) fn source_shown(hash: &str) -> bool {
    SOURCES.with_borrow(|s| s.contains(hash))
}

/// "Show Source" / "Hide Source" under the drawing `hash`.
pub(crate) fn toggle_source(hash: &str) {
    SOURCES.with_borrow_mut(|s| {
        if !s.remove(hash) {
            s.insert(hash.to_string());
        }
    });
    GENERATION.set(GENERATION.get() + 1);
}

/// `text` on its way to the clipboard, with each drawn reply SVG's
/// picture (`![](…/robora-reply-svgs-<pid>/<hash>.svg)`) as its ```svg
/// source: a copy never gives the temporary file's path, which names the
/// user's folder. Anything else is as it was.
pub(crate) fn for_copy(text: String) -> String {
    if !text.contains(REPLY_SVGS) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find("![") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        // Only `![alt](path)` as one piece: the alt holds no `[`, `]` or
        // line end, `](` comes straight after it, and the path holds no
        // `)` or line end. Anything else is the user's text, kept.
        let picture = (|| {
            let open = tail.find(']')?;
            let path_at = open + 2;
            if tail.get(open..path_at)? != "](" || tail[2..open].contains(['\n', '[']) {
                return None;
            }
            let close = tail[path_at..].find([')', '\n'])? + path_at;
            if tail.as_bytes()[close] != b')' {
                return None;
            }
            let hash = drawn_hash(std::path::Path::new(&tail[path_at..close]))?;
            Some((close + 1, hash))
        })();
        match picture {
            Some((len, hash)) => {
                // Its source; a file this run didn't draw: nothing of it.
                if let Some(src) = DRAWN.with_borrow(|d| d.get(&hash).cloned()) {
                    out.push_str(&format!("```svg\n{src}\n```"));
                }
                rest = &tail[len..];
            }
            None => {
                out.push_str("![");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The hash a drawn reply SVG's file is named by, if `path` is one (by
/// its folder's name: asked for every picture a reply view draws, so it
/// reads nothing).
pub(crate) fn drawn_hash(path: &Path) -> Option<String> {
    let folder = path.parent()?.file_name()?.to_str()?;
    let named = path.is_absolute() && folder.strip_prefix(REPLY_SVGS).is_some_and(|p| p.parse::<u32>().is_ok()) && path.extension()? == "svg";
    named.then(|| path.file_stem()?.to_str().map(str::to_string)).flatten()
}

/// The reply's ```svg blocks drawn as pictures, once it has ended (`done`):
/// at most `MAX_REPLY_SVGS`, each at most 2 MB and an SVG the app takes;
/// the rest, and those the helper called bad, stay code with a short line
/// under them. One whose source is shown has its code under the picture
/// too ("Show Source"). Returns the drawn files the helper hasn't been
/// asked about yet (`check_drawn`).
pub(crate) fn draw_svgs(blocks: &mut Vec<Block>, done: bool) -> Vec<PathBuf> {
    let mut seen = 0;
    let mut new = Vec::new();
    if done {
        draw_in(blocks, &mut seen, &mut new);
    }
    new
}

fn draw_in(blocks: &mut Vec<Block>, seen: &mut usize, new: &mut Vec<PathBuf>) {
    let mut i = 0;
    while i < blocks.len() {
        draw_in(&mut blocks[i].children, seen, new);
        let is_svg = matches!(&blocks[i].kind, BlockKind::Code { lang: Some(l) } if l.trim().eq_ignore_ascii_case("svg"));
        if !is_svg {
            i += 1;
            continue;
        }
        *seen += 1;
        let source = blocks[i].text.text.clone();
        // SHA-256, whole: no crafted SVG can share another's file, its
        // bad mark or its Show Source.
        let hash = learning_skills_store::assets::sha256_hex(source.as_bytes());
        let why = if *seen > MAX_REPLY_SVGS {
            Some(format!("Not drawn: more than {MAX_REPLY_SVGS} drawings in one reply."))
        } else if source.len() as u64 > learning_skills_pictures::svg::MAX_SVG_BYTES {
            Some("Not drawn: it's over 2 MB.".into())
        } else if learning_skills_pictures::svg::check(source.as_bytes()).is_err() {
            Some("Not drawn: this isn't an SVG the app takes.".into())
        } else if BAD.with_borrow(|b| b.contains(&hash)) {
            Some("Not drawn: this drawing couldn't be drawn.".into())
        } else {
            None
        };
        if let Some(why) = why {
            let mut line = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Text);
            line.text = RichText::plain(why);
            blocks.insert(i + 1, line);
            i += 2;
            continue;
        }
        let dir = fresh_dir();
        let file = dir.join(format!("{hash}.svg"));
        if !file.is_file() && (std::fs::create_dir_all(&dir).is_err() || std::fs::write(&file, &source).is_err()) {
            // Not written: shown as code, as before.
            i += 1;
            continue;
        }
        if !ASKED.with_borrow(|a| a.contains(&hash)) {
            new.push(file.clone());
        }
        DRAWN.with_borrow_mut(|d| d.entry(hash.clone()).or_insert_with(|| source.clone()).len());
        let code = blocks[i].clone();
        // The same id each time it's drawn, so a click on it stays its own.
        blocks[i].kind = BlockKind::Image { src: file.to_string_lossy().into_owned(), alt: None, width: None };
        blocks[i].text = RichText::default();
        if source_shown(&hash) {
            let mut code = code;
            code.id = BlockId(code.id.0 ^ 1);
            blocks.insert(i + 1, code);
            i += 1;
        }
        i += 1;
    }
}

/// Asks the helper, off the main thread, whether each newly drawn SVG is
/// one it can draw; a bad one is remembered and the replies drawn again,
/// with it as code. The helper away says nothing: it's drawn when back.
pub(crate) fn check_drawn(files: Vec<PathBuf>, cx: &mut gpui::App) {
    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| drawn_hash(f).is_some_and(|h| ASKED.with_borrow_mut(|a| a.insert(h))))
        .collect();
    if files.is_empty() {
        return;
    }
    cx.spawn(async move |cx| {
        let bad = cx
            .background_executor()
            .spawn(async move { files.into_iter().filter(|f| matches!(image::read_size(f), Some(None))).collect::<Vec<_>>() })
            .await;
        if bad.is_empty() {
            return;
        }
        BAD.with_borrow_mut(|b| b.extend(bad.iter().filter_map(|f| drawn_hash(f))));
        GENERATION.set(GENERATION.get() + 1);
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

#[cfg(test)]
#[path = "reply_pictures_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "reply_svg_tests.rs"]
mod svg_tests;
