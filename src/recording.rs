//! A recording into a note (docs/design/ios-recording.md). It belongs to
//! the app, not to a window: when it ends it's written into its own note,
//! through the library, whatever is open. While it runs, its note, block
//! and file name are kept on this Mac (`meta`, never synced), so what a
//! crash cut off is found again at the next launch (`recover`).

use crate::app::Workspace;
use crate::persistence;
use crate::tries::{self, Group, Numbered, Tries, Try};
use gpui::{App, AppContext as _, Context};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, editor::end_recording};
use std::path::{Path, PathBuf};

gpui::actions!(
    recording,
    [
        /// Start or Stop Recording (the owner, on 1019): one key for both.
        ToggleRecording
    ]
);

/// The recording that runs: "<note> <block> <file name>", and " again"
/// after it for Record Again (a take into a recording already there).
const KEY: &str = "recording.running";

/// The name the recording that runs gets when it's a try: "<block> <name>".
const NAME_KEY: &str = "recording.name";

/// A line for the next launch: a re-take that was cut off is kept below.
const NOTICE_KEY: &str = "recording.notice";

/// That line's words.
pub const INTERRUPTED: &str = "A recording was interrupted; its new take is kept below the earlier one.";

/// How a take goes into its block (`write`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Put {
    /// A first take, into the empty recording.
    First,
    /// Record Again ended with Stop: in its place, its name as it was.
    Replace,
}

/// Where a cut-off re-take went (`place_below`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Placed {
    /// Right after its recording.
    Below,
    /// Its recording was gone: at the note's end.
    AtEnd,
    /// The note has this take already (a second recovery): nothing.
    Already,
    /// Its note was gone: in no note, its file kept.
    NoNote,
}

/// A cut-off re-take of recording `block` into `note` in the library, as
/// a recording block of its own, saved: right after that recording, or at
/// the note's end if it's gone. It's named after that recording (or
/// `old_name`, or its file) + " (new take)". The block, to show the same in
/// every pane.
fn place_below(lib: &mut Library, note: DocId, block: BlockId, path: &Path, kind: &BlockKind, old_name: Option<&str>) -> (Placed, Option<learning_skills_core::Block>) {
    let Some(d) = lib.get(note) else { return (Placed::NoNote, None) };
    // Anywhere in the note, a list's or a quote's blocks too.
    fn has_take(bs: &[learning_skills_core::Block], kind: &BlockKind) -> bool {
        bs.iter().any(|b| b.kind == *kind || has_take(&b.children, kind))
    }
    if has_take(&d.blocks, kind) {
        persistence::write_meta(KEY, "");
        return (Placed::Already, None);
    }
    let above = d.blocks.iter().position(|b| b.id == block && matches!(b.kind, BlockKind::Audio { .. }) && !b.kind.is_recording());
    let base = match above.map(|i| &d.blocks[i]) {
        Some(b @ learning_skills_core::Block { kind: BlockKind::Audio { src, .. }, .. }) => crate::clip_name::shown(b, src),
        _ => old_name.map(str::to_string).unwrap_or_else(|| crate::clip_name::of_file(path)),
    };
    let mut b = learning_skills_core::Block::new(BlockId(learning_skills_core::block::random_block_id()), kind.clone());
    while d.blocks.iter().any(|x| x.id == b.id) {
        b.id = BlockId(learning_skills_core::block::random_block_id());
    }
    b.text = learning_skills_core::RichText::plain(format!("{base} (new take)"));
    if let Some(d) = lib.get_mut(note) {
        match above {
            Some(i) => d.blocks.insert(i + 1, b.clone()),
            None => d.blocks.push(b.clone()),
        }
        d.modified_at = persistence::now();
    }
    persistence::save_note(lib, note);
    if !lib.is_dirty(note) {
        persistence::write_meta(KEY, "");
    }
    (if above.is_some() { Placed::Below } else { Placed::AtEnd }, Some(b))
}

/// The line for the next launch after a cut-off re-take went `placed`.
fn leave_notice(placed: Placed, path: &Path) {
    let msg = match placed {
        Placed::Below | Placed::AtEnd => INTERRUPTED.to_string(),
        Placed::NoNote => format!(
            "A recording was interrupted and its note is gone; the take is kept in audio/ as {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        Placed::Already => return,
    };
    persistence::write_meta(NOTICE_KEY, &msg);
}

/// The line left for this launch, if any, taken.
pub fn take_notice() -> Option<String> {
    let msg = persistence::read_meta(NOTICE_KEY).filter(|s| !s.is_empty())?;
    persistence::write_meta(NOTICE_KEY, "");
    Some(msg)
}

/// The recording that runs.
pub struct Running {
    note: DocId,
    block: BlockId,
    path: PathBuf,
    take: Box<dyn Take>,
    /// Record Again: the take the block keeps until this one ends, and
    /// keeps if it can't be played.
    replaces: Option<BlockKind>,
    /// Record Again: that recording's name as shown when it started (for a
    /// take cut off once the recording is gone).
    old_name: String,
    /// The try it is, and is called after: at a video's line, from its
    /// window, or of an idea (Record Another Try).
    tried: Option<Numbered>,
    /// Record Another Try: the recording it was asked for at.
    beside: Option<BlockId>,
}

/// A recording from the microphone, running.
pub trait Take {
    /// Ends it, its file finished: its length in seconds.
    fn stop(self: Box<Self>) -> f32;
    /// How long it has recorded, in seconds.
    fn time(&self) -> f32;
    /// How loud it is now, in dB.
    fn level(&self) -> Option<f32>;
}

impl Running {
    pub fn note(&self) -> DocId {
        self.note
    }

    pub fn block(&self) -> BlockId {
        self.block
    }

    /// Record Again's: only Stop may put it in place of the take before.
    pub fn is_retake(&self) -> bool {
        self.replaces.is_some()
    }

    pub fn time(&self) -> f32 {
        self.take.time()
    }

    pub fn level(&self) -> Option<f32> {
        self.take.level()
    }

    /// Its number, at a video's line.
    pub fn at_line(&self) -> Option<u32> {
        self.tried.as_ref().filter(|t| matches!(t.group, Group::Line(_))).map(|t| t.n)
    }
}

/// The takes under `link` in a note's `blocks`: the recordings right after
/// the block that holds it. Empty at the note's end when the link's block
/// is gone, or isn't known.
fn takes_under(blocks: &[Block], link: Option<BlockId>) -> std::ops::Range<usize> {
    let Some(i) = link_at(blocks, link) else { return blocks.len()..blocks.len() };
    let n = blocks[i + 1..].iter().take_while(|b| matches!(b.kind, BlockKind::Audio { .. })).count();
    i + 1..i + 1 + n
}

/// The block that holds `link`.
fn link_at(blocks: &[Block], link: Option<BlockId>) -> Option<usize> {
    fn holds(b: &Block, id: BlockId) -> bool {
        b.id == id || b.children.iter().any(|c| holds(c, id))
    }
    link.and_then(|id| blocks.iter().position(|b| holds(b, id)))
}

/// The tries under `link`, also after words written between them: up to
/// the next video's link. Without its block, those at the note's end.
pub(crate) fn tries_under(blocks: &[Block], link: Option<BlockId>) -> Tries {
    let end = takes_under(blocks, link).end;
    let r = match link_at(blocks, link) {
        Some(i) => i + 1..blocks[i + 1..].iter().position(has_video).map_or(blocks.len(), |n| i + 1 + n),
        None => blocks.len() - blocks.iter().rev().take_while(|b| matches!(b.kind, BlockKind::Audio { .. })).count()..blocks.len(),
    };
    Tries::new(blocks, r, end)
}

/// Whether a YouTube link is in `b`.
fn has_video(b: &Block) -> bool {
    let video = |url: &str| learning_skills_video::youtube(url).is_some();
    let in_text = |t: &learning_skills_core::RichText| {
        t.spans().any(|(_, m)| m.link.as_deref().is_some_and(video)) || learning_skills_core::links::web_addresses(t).into_iter().any(|r| video(&t.text[r]))
    };
    let in_cells = matches!(&b.kind, BlockKind::Table(t) if t.rows.iter().flatten().any(|c| in_text(&c.text)));
    in_text(&b.text) || in_cells || b.children.iter().any(has_video)
}

/// Whether `b` is a recording that can be played (not one still running).
fn has_take(b: &Block) -> bool {
    matches!(&b.kind, BlockKind::Audio { src, .. } if !src.is_empty()) && !b.kind.is_recording()
}

/// The take to play back under `link`: `made`, the last one made there, if
/// the note still has it, else the last one there.
pub(crate) fn last_take(blocks: &[Block], link: Option<BlockId>, made: Option<BlockId>) -> Option<BlockId> {
    let made = made.filter(|id| blocks.iter().any(|b| b.id == *id && has_take(b)));
    made.or_else(|| blocks[takes_under(blocks, link)].iter().rfind(|b| has_take(b)).map(|b| b.id))
}

impl Take for learning_skills_speech::Recorder {
    fn stop(self: Box<Self>) -> f32 {
        learning_skills_speech::Recorder::stop(*self)
    }

    fn time(&self) -> f32 {
        learning_skills_speech::Recorder::time(self)
    }

    fn level(&self) -> Option<f32> {
        learning_skills_speech::Recorder::level(self)
    }
}

/// Start recording into `path`. (Tests: a fake, never the microphone.)
#[cfg(not(test))]
fn record(path: &Path) -> Result<Box<dyn Take>, String> {
    learning_skills_speech::Recorder::start(path).map(|r| Box::new(r) as Box<dyn Take>).map_err(|e| format!("{e:?}"))
}

/// Whether the app may use the microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mic {
    Yes,
    /// macOS asks the person now.
    Asking,
    No,
}

/// Asked before a recording from the video window: without permission
/// macOS records silence, and says nothing.
#[cfg(all(target_os = "macos", not(test)))]
fn microphone() -> Mic {
    use objc2::{msg_send, runtime::{AnyClass, Bool}};
    let Some(device) = AnyClass::get(c"AVCaptureDevice") else { return Mic::Yes };
    // `AVMediaTypeAudio`.
    let audio = objc2_foundation::NSString::from_str("soun");
    // SAFETY: AVCaptureDevice's own class methods, with their types.
    // `AVAuthorizationStatus`: 0 not asked yet, 3 allowed.
    let status: isize = unsafe { msg_send![device, authorizationStatusForMediaType: &*audio] };
    match status {
        3 => Mic::Yes,
        0 => {
            let answered = block2::RcBlock::new(|_: Bool| {});
            let _: () = unsafe { msg_send![device, requestAccessForMediaType: &*audio, completionHandler: &*answered] };
            Mic::Asking
        }
        _ => Mic::No,
    }
}

#[cfg(all(not(target_os = "macos"), not(test)))]
fn microphone() -> Mic {
    Mic::Yes
}

/// How long the clip at `path` is; `None` when it can't be played.
#[cfg(not(test))]
fn clip_length(path: &Path) -> Option<f32> {
    learning_skills_speech::clip_length(path)
}

#[cfg(test)]
use tests::{clip_length, microphone, record};

fn audio_dir() -> PathBuf {
    persistence::app_dir().join("audio")
}

/// A recording block's file: its `src`'s file name (a bare name, or an
/// old absolute path's last part) in this Mac's `audio/` folder, resolved
/// (a link there can't lead out), as that resolved path: what's opened is
/// what was checked (`learning_skills_store::audio::resolve`). Clips are
/// still told apart by the block's `src` as written. Nothing outside
/// `audio/` is ever played, shown or copied.
pub(crate) fn clip_file(src: &str) -> Option<PathBuf> {
    learning_skills_store::audio::resolve(&audio_dir(), src)
}

/// A recording's block names its file by its bare name inside `audio/`,
/// the same on every device (the owner, 2026-12-22), never this Mac's path.
fn kind(path: &Path, duration_s: f32) -> BlockKind {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    BlockKind::Audio { src: name, duration_s }
}

/// `block` of `note` in the library has its recording, saved. What was
/// kept for a crash goes only after that. Whether it went in. (A cut-off
/// re-take: `place_below`.)
fn write(lib: &mut Library, note: DocId, block: BlockId, kind: &BlockKind, name: &str, put: Put) -> bool {
    let again = put != Put::First;
    let waits = lib.get(note).is_some_and(|d| {
        d.blocks.iter().any(|b| {
            b.id == block
                && if again { matches!(b.kind, BlockKind::Audio { .. }) && !b.kind.is_recording() && b.kind != *kind } else { b.kind.is_recording() }
        })
    });
    if waits && let Some(d) = lib.get_mut(note) {
        match put {
            Put::First => {
                end_recording(&mut d.blocks, block, kind, name);
            }
            Put::Replace => {
                if let Some(b) = d.blocks.iter_mut().find(|b| b.id == block) {
                    b.kind = kind.clone();
                }
            }
        }
        d.modified_at = persistence::now();
    }
    persistence::save_note(lib, note);
    if !lib.is_dirty(note) {
        persistence::write_meta(KEY, "");
    }
    waits
}

/// At launch: a recording the last run didn't end (it crashed) goes into
/// its note, if its file can be played. If not, the file stays where it is
/// and the block is drawn as interrupted.
pub fn recover(lib: &mut Library) {
    let Some(kept) = persistence::read_meta(KEY).filter(|s| !s.is_empty()) else { return };
    let found = parse(&kept).and_then(|(note, block, file, again)| {
        let dir = audio_dir().canonicalize().ok()?;
        let path = dir.join(file).canonicalize().ok().filter(|p| p.parent() == Some(&dir))?;
        Some((note, block, clip_length(&path)?))
            .map(|(note, block, len)| (note, block, kind(&audio_dir().join(file), len), crate::clip_name::of_file(&path), again, path))
    });
    match found {
        // A re-take never replaces unless Stop ended it: it goes below.
        Some((note, block, kind, _, true, path)) => {
            let (placed, _) = place_below(lib, note, block, &path, &kind, None);
            if placed == Placed::NoNote {
                persistence::write_meta(KEY, "");
            }
            leave_notice(placed, &path);
        }
        Some((note, block, kind, name, false, _)) => {
            // A try is still called one; only a try's name is taken.
            let kept = persistence::read_meta(NAME_KEY).unwrap_or_default();
            let tried = kept.split_once(' ').filter(|(b, _)| *b == block.0.to_string()).and_then(|(_, n)| Numbered::parse(n));
            let name = tried.map_or(name, |t| t.name());
            write(lib, note, block, &kind, &name, Put::First);
        }
        None => persistence::write_meta(KEY, ""),
    }
}

/// `KEY`'s value; the file only as one plain name. Whether it was Record
/// Again's (a record from before it has no " again": a first take).
fn parse(kept: &str) -> Option<(DocId, BlockId, &str, bool)> {
    let mut parts = kept.splitn(4, ' ');
    let note = DocId(parts.next()?.parse().ok()?);
    let block = BlockId(parts.next()?.parse().ok()?);
    let file = parts.next()?;
    let again = match parts.next() {
        None => false,
        Some("again") => true,
        Some(_) => return None,
    };
    let plain = !file.starts_with('.') && file.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    (plain && file.ends_with(".m4a")).then_some((note, block, file, again))
}

impl Workspace {
    /// Start or Stop Recording, from its key or the Edit menu: stops the
    /// recording that runs, from anywhere in the window; else starts one
    /// in the open note at the caret, as "/" › Audio recording does, only
    /// with the keys in the note or the right panel (a field elsewhere,
    /// search or the AI's prompt, starts nothing).
    pub(crate) fn toggle_recording(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        use gpui::Focusable as _;
        if self.sh(cx).recording.is_some() {
            self.end_recording(cx);
            cx.notify();
            return;
        }
        let in_note = self.editor.read(cx).focus_handle(cx).contains_focused(window, cx);
        let in_right = self.panel_keys == Some(crate::app::PanelKeys::Subtree);
        if !(in_note || in_right) {
            return;
        }
        if self.current.is_none() {
            return;
        }
        // The editor puts the block in; the next frame starts the
        // recorder, as for "/" (`pending_record`).
        self.editor.update(cx, |ed, cx| ed.record_at_caret(cx));
        cx.notify();
    }

    /// Record into `block` of the note shown, already an empty recording.
    /// When that can't be, the block is a paragraph again, and a line says
    /// why.
    pub(crate) fn start_recording(&mut self, block: BlockId, cx: &mut Context<Self>) {
        let Some(note) = self.current else { return };
        if let Some(r) = &self.sh(cx).recording {
            let title = self.lib(cx).get(r.note).map(|d| d.title.text.clone()).unwrap_or_default();
            let title = learning_skills_core::links::shown_title(&title);
            let msg = format!("Already recording in \u{201C}{title}\u{201D}. Stop that recording first.");
            self.no_recording(block, cx);
            self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
            return;
        }
        let file = format!("{}.m4a", uuid::Uuid::new_v4());
        let path = audio_dir().join(&file);
        self.pause_clips(cx);
        crate::video_window::hush(cx);
        match record(&path) {
            Ok(take) => {
                // So he can write notes at once.
                self.editor.update(cx, |ed, cx| {
                    ed.core.caret_below(block);
                    cx.notify();
                });
                // In the library first: from here on, a block that isn't
                // there was deleted (`end_recording_if_gone`).
                self.flush_current(cx);
                persistence::write_meta(KEY, &format!("{} {} {file}", note.0, block.0));
                self.shared.update(cx, |sh, cx| {
                    sh.recording = Some(Running { note, block, path, take, replaces: None, old_name: String::new(), tried: None, beside: None });
                    cx.notify();
                });
                crate::clip::run(&self.shared.clone(), cx);
            }
            Err(e) => {
                self.no_recording(block, cx);
                let msg = "The recording couldn\u{2019}t start. Check that Robora may use the microphone, in System Settings \u{203A} Privacy & Security.";
                self.editor.update(cx, |ed, cx| ed.show_notice_with_details(msg.into(), e, cx));
            }
        }
    }

    /// From the video window: record into a new recording under `link` in
    /// `note`, after the takes already there (`takes_under`), whatever
    /// note is open. `line`: the line (`tries::Lines`) it's a try at: it's
    /// the next one, right after that line's others. The new block; `Err`
    /// says why it didn't start, and then nothing has changed.
    pub(crate) fn record_under(&mut self, note: DocId, link: Option<BlockId>, line: Option<u32>, cx: &mut Context<Self>) -> Result<BlockId, String> {
        if self.sh(cx).recording.is_some() {
            return Err("Already recording. Stop that recording first.".into());
        }
        if self.lib(cx).get(note).is_none() {
            return Err("The note with this link was deleted.".into());
        }
        match microphone() {
            Mic::Yes => {}
            Mic::Asking => return Err("Allow the microphone, then press Record again.".into()),
            Mic::No => return Err("Robora may not use the microphone. Turn it on in System Settings \u{203A} Privacy & Security \u{203A} Microphone.".into()),
        }
        let file = format!("{}.m4a", uuid::Uuid::new_v4());
        let path = audio_dir().join(&file);
        self.pause_clips(cx);
        let take = record(&path).map_err(|e| {
            eprintln!("learning-skills-app: a recording didn't start: {e}");
            "The recording couldn\u{2019}t start. Check the microphone in System Settings \u{203A} Sound.".to_string()
        })?;
        // As a change from outside the editors: what's typed is in the
        // library first, and every pane that shows the note follows.
        let shown = self.save_before_ai(cx);
        let block = self.shared.update(cx, |sh, cx| {
            let d = sh.library.get_mut(note)?;
            let mut b = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Audio { src: String::new(), duration_s: 0.0 });
            while d.blocks.iter().any(|x| x.id == b.id) {
                b.id = BlockId(learning_skills_core::block::random_block_id());
            }
            let id = b.id;
            let tries = tries_under(&d.blocks, link);
            let tried = line.map(|l| tries.next(l)).map(|Try { line, n }| Numbered { group: Group::Line(line), n });
            let at = tries.place(line);
            d.blocks.insert(at, b);
            d.modified_at = persistence::now();
            persistence::save_note(&mut sh.library, note);
            persistence::write_meta(KEY, &format!("{} {} {file}", note.0, id.0));
            persistence::write_meta(NAME_KEY, &tried.as_ref().map_or_else(String::new, |t| format!("{} {}", id.0, t.name())));
            sh.recording = Some(Running { note, block: id, path, take, replaces: None, old_name: String::new(), tried, beside: None });
            cx.notify();
            Some(id)
        });
        self.show_ai_edits(shown, cx);
        crate::clip::run(&self.shared.clone(), cx);
        block.ok_or_else(|| "The note with this link was deleted.".into())
    }

    /// Record Again: a new take into `block` of the note shown, a
    /// recording already, in its place (record-again.md). The block keeps
    /// its take until this one ends; when it can't start, nothing changes.
    /// No file is ever removed.
    pub(crate) fn record_again(&mut self, block: BlockId, cx: &mut Context<Self>) {
        let Some(note) = self.current else { return };
        if let Some(r) = &self.sh(cx).recording {
            let title = self.lib(cx).get(r.note).map(|d| d.title.text.clone()).unwrap_or_default();
            let title = learning_skills_core::links::shown_title(&title);
            let msg = format!("Already recording in \u{201C}{title}\u{201D}. Stop that recording first.");
            self.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
            return;
        }
        let old = self.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == block).and_then(|b| match &b.kind {
            BlockKind::Audio { src, .. } if !src.is_empty() => Some((b.kind.clone(), crate::clip_name::shown(b, src))),
            _ => None,
        });
        let Some((old, old_name)) = old else { return };
        let file = format!("{}.m4a", uuid::Uuid::new_v4());
        let path = audio_dir().join(&file);
        // Its own playback too: it's off while it records.
        self.pause_clips(cx);
        crate::video_window::hush(cx);
        match record(&path) {
            Ok(take) => {
                self.flush_current(cx);
                persistence::write_meta(KEY, &format!("{} {} {file} again", note.0, block.0));
                self.shared.update(cx, |sh, cx| {
                    sh.recording = Some(Running { note, block, path, take, replaces: Some(old), old_name, tried: None, beside: None });
                    cx.notify();
                });
                crate::clip::run(&self.shared.clone(), cx);
            }
            Err(e) => {
                let msg = "The recording couldn\u{2019}t start. Check that Robora may use the microphone, in System Settings \u{203A} Privacy & Security.";
                self.editor.update(cx, |ed, cx| ed.show_notice_with_details(msg.into(), e, cx));
            }
        }
    }

    /// Record Another Try, at recording `block` of the note shown: a new
    /// recording right after it (after its group, when it's a try already),
    /// numbered with it. An ordinary recording becomes try 1, in the same
    /// undo step. When it can't start, nothing changes.
    pub(crate) fn another_try(&mut self, block: BlockId, cx: &mut Context<Self>) {
        let Some(note) = self.current else { return };
        let say = |ws: &mut Self, msg: String, cx: &mut Context<Self>| ws.editor.update(cx, |ed, cx| ed.show_notice(msg, cx));
        if let Some(r) = &self.sh(cx).recording {
            let title = self.lib(cx).get(r.note).map(|d| d.title.text.clone()).unwrap_or_default();
            let title = learning_skills_core::links::shown_title(&title);
            return say(self, format!("Already recording in \u{201C}{title}\u{201D}. Stop that recording first."), cx);
        }
        self.editor.update(cx, |ed, cx| _ = ed.save_clip_name(cx));
        let plan = {
            let blocks = &self.editor.read(cx).core.doc.blocks;
            let Some(i) = blocks.iter().position(|b| b.id == block && has_take(b)) else { return };
            let BlockKind::Audio { src, .. } = &blocks[i].kind else { return };
            tries::another(blocks, i, &crate::clip_name::shown(&blocks[i], src)).map(|a| (a, blocks[i].depth))
        };
        let (plan, depth) = match plan {
            Ok(p) => p,
            Err(why) => return say(self, why.into(), cx),
        };
        match microphone() {
            Mic::Yes => {}
            Mic::Asking => return say(self, "Allow the microphone, then press Record Another Try again.".into(), cx),
            Mic::No => return say(self, "Robora may not use the microphone. Turn it on in System Settings \u{203A} Privacy & Security \u{203A} Microphone.".into(), cx),
        }
        let file = format!("{}.m4a", uuid::Uuid::new_v4());
        let path = audio_dir().join(&file);
        self.pause_clips(cx);
        crate::video_window::hush(cx);
        let take = match record(&path) {
            Ok(take) => take,
            Err(e) => {
                let msg = "The recording couldn\u{2019}t start. Check the microphone in System Settings \u{203A} Sound.";
                return self.editor.update(cx, |ed, cx| ed.show_notice_with_details(msg.into(), e, cx));
            }
        };
        let id = self.editor.update(cx, |ed, cx| {
            ed.core.reset_coalesce();
            ed.core.checkpoint();
            let id = ed.core.fresh_id();
            let new = Block { depth, ..Block::new(id, BlockKind::Audio { src: String::new(), duration_s: 0.0 }) };
            if let Some(name) = plan.first
                && let Some(b) = ed.core.doc.blocks.iter_mut().find(|b| b.id == block)
            {
                b.text = learning_skills_core::RichText::plain(name);
            }
            ed.core.doc.blocks.insert(plan.at, new);
            cx.notify();
            id
        });
        // In the library first, as `start_recording`.
        self.flush_current(cx);
        persistence::write_meta(KEY, &format!("{} {} {file}", note.0, id.0));
        persistence::write_meta(NAME_KEY, &format!("{} {}", id.0, plan.tried.name()));
        self.shared.update(cx, |sh, cx| {
            sh.recording = Some(Running { note, block: id, path, take, replaces: None, old_name: String::new(), tried: Some(plan.tried), beside: Some(block) });
            cx.notify();
        });
        crate::clip::run(&self.shared.clone(), cx);
    }

    fn no_recording(&mut self, block: BlockId, cx: &mut Context<Self>) {
        self.editor.update(cx, |ed, _| ed.core.end_recording(block, &BlockKind::Text, ""));
        self.save_current(cx);
    }

    /// The block being recorded into, if it's in `note`.
    pub(crate) fn recording_in(&self, note: Option<DocId>, cx: &App) -> Option<BlockId> {
        self.sh(cx).recording.as_ref().filter(|r| Some(r.note) == note).map(|r| r.block)
    }

    /// Each pane's editor knows which of its blocks is recorded into, and
    /// where its recordings are.
    pub(crate) fn mark_recording(&mut self, cx: &mut Context<Self>) {
        let panes = std::iter::once((self.current, self.editor.clone())).chain(self.panes.parked.values().map(|p| (p.current, p.editor.clone())));
        for (note, editor) in panes.collect::<Vec<_>>() {
            let block = self.recording_in(note, cx);
            let clips = self.clip_views(note, cx);
            let recorded_s = block.and_then(|_| self.sh(cx).recording.as_ref()).map_or(0., Running::time);
            // Drawn right after this: no frame of its own.
            editor.update(cx, |ed, _| {
                ed.follow_clips(clips);
                ed.recorded_s = recorded_s;
            });
            if editor.read(cx).recording != block {
                editor.update(cx, |ed, cx| {
                    ed.recording = block;
                    cx.notify();
                });
            }
        }
    }

    /// Stop the recording that runs, into its own note. Every view of the
    /// note follows, its undo steps too. Whether one ran, and its file.
    pub(crate) fn end_recording(&mut self, cx: &mut App) -> Option<PathBuf> {
        let Running { note, block, path, take, replaces, tried, beside, .. } = self.shared.update(cx, |sh, _| sh.recording.take())?;
        let kind = kind(&path, take.stop());
        if let Some(old) = replaces {
            self.retake_ended(note, block, &path, &old, kind, cx);
            return Some(path);
        }
        // As the note is now: a pane may have what the library hasn't yet.
        let name = tried.as_ref().map_or_else(
            || crate::clip_name::of_file(&path),
            |t| {
                let mut panes = std::iter::once((self.current, &self.editor)).chain(self.panes.parked.values().map(|p| (p.current, &p.editor)));
                let blocks = match panes.find(|(n, _)| *n == Some(note)) {
                    Some((_, ed)) => Some(&ed.read(cx).core.doc.blocks),
                    None => self.sh(cx).library.get(note).map(|d| &d.blocks),
                };
                blocks.map_or(t.clone(), |b| tries::settled(b, beside, t.clone())).name()
            },
        );
        // The AI's undo has the note as it was, too.
        for t in crate::ai_journal::journal().entries.iter_mut().flat_map(|e| &mut e.notes).filter(|t| t.id == note) {
            for d in t.before.iter_mut().chain(&mut t.after) {
                end_recording(&mut d.blocks, block, &kind, &name);
            }
        }
        crate::ai_journal::keep_touching(note);
        self.recording_ended_in(note, block, &kind, &name, cx);
        self.shared.update(cx, |sh, cx| {
            write(&mut sh.library, note, block, &kind, &name, Put::First);
            cx.notify();
        });
        // Other windows at the end of this update: one of them may be the
        // window it runs in (`hand_to_other_windows`).
        if let Some(me) = self.me {
            cx.defer(move |cx| crate::shared::for_other_windows(cx, me, |ws, _, cx| ws.recording_ended_in(note, block, &kind, &name, cx)));
        }
        Some(path)
    }

    /// Record Again's take ended: one that plays goes into its block in
    /// every pane that shows the note (an undo step in each) and in the
    /// library, and in the AI's undo steps that have the take before; one
    /// that can't be played (or is empty) changes nothing, and a line says
    /// so. Its file stays either way, and so does the take before.
    fn retake_ended(&mut self, note: DocId, block: BlockId, path: &Path, old: &BlockKind, kind: BlockKind, cx: &mut App) {
        if clip_length(path).is_none() {
            persistence::write_meta(KEY, "");
            let msg = "The new take couldn\u{2019}t be played, so the earlier one is kept.";
            let file = format!("Its file is kept in audio/ as {}", path.file_name().unwrap_or_default().to_string_lossy());
            self.editor.update(cx, |ed, cx| ed.show_notice_with_details(msg.into(), file, cx));
            return;
        }
        // An AI undo of an earlier edit keeps the new take.
        for t in crate::ai_journal::journal().entries.iter_mut().flat_map(|e| &mut e.notes).filter(|t| t.id == note) {
            for d in t.before.iter_mut().chain(&mut t.after) {
                if let Some(b) = d.blocks.iter_mut().find(|b| b.id == block && b.kind == *old) {
                    b.kind = kind.clone();
                }
            }
        }
        crate::ai_journal::keep_touching(note);
        let me = self.me;
        let shown = kind.clone();
        self.retake_in(note, block, &kind, cx);
        self.shared.update(cx, |sh, cx| {
            write(&mut sh.library, note, block, &kind, "", Put::Replace);
            cx.notify();
        });
        if let Some(me) = me {
            cx.defer(move |cx| crate::shared::for_other_windows(cx, me, |ws, _, cx| ws.retake_in(note, block, &shown, cx)));
        }
    }

    /// The panes here that show `note`: Record Again's take in `block`.
    fn retake_in(&mut self, note: DocId, block: BlockId, kind: &BlockKind, cx: &mut App) {
        let mut put = |editor: &gpui::Entity<crate::editor::Editor>, synced: &mut u64| {
            editor.update(cx, |ed, cx| {
                let clean = ed.core.revision() == *synced;
                if ed.core.retake(block, kind) && clean {
                    *synced = ed.core.revision();
                }
                cx.notify();
            })
        };
        if self.current == Some(note) {
            put(&self.editor, &mut self.synced_rev);
        }
        for p in self.panes.parked.values_mut().filter(|p| p.current == Some(note)) {
            put(&p.editor, &mut p.synced_rev);
        }
    }

    /// The panes here that show `note`: their note and undo steps. A pane
    /// with an edit not yet in the library still saves it after this.
    fn recording_ended_in(&mut self, note: DocId, block: BlockId, kind: &BlockKind, name: &str, cx: &mut App) {
        let mut end = |editor: &gpui::Entity<crate::editor::Editor>, synced: &mut u64| {
            editor.update(cx, |ed, cx| {
                let clean = ed.core.revision() == *synced;
                if ed.core.end_recording(block, kind, name) && clean {
                    *synced = ed.core.revision();
                }
                if Numbered::parse(name).is_some() {
                    ed.try_saved(block);
                }
                cx.notify();
            })
        };
        if self.current == Some(note) {
            end(&self.editor, &mut self.synced_rev);
        }
        for p in self.panes.parked.values_mut().filter(|p| p.current == Some(note)) {
            end(&p.editor, &mut p.synced_rev);
        }
    }

    /// Its note or its block was deleted: it stops. The file is kept, and
    /// a line says where. (⌘Z brings the block back with it.)
    pub(crate) fn end_recording_if_gone(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.sh(cx).recording else { return };
        let what = match self.lib(cx).get(r.note) {
            // Record Again's block keeps its take while it runs.
            Some(d) if d.blocks.iter().any(|b| b.id == r.block && (b.kind.is_recording() || (r.replaces.is_some() && matches!(b.kind, BlockKind::Audio { .. })))) => return,
            Some(_) => "its place in the note",
            None => "its note",
        };
        let Some(path) = self.end_recording(cx) else { return };
        let msg = format!("The recording stopped: {what} was deleted. It\u{2019}s kept as {}", shown(&path));
        // In the window you're in.
        let last = self.sh(cx).last_active;
        let me = cx.weak_entity();
        cx.defer(move |cx| {
            let ws = last
                .and_then(|w| cx.update_window(w, |root, _, _| root.downcast::<Workspace>().ok()).ok().flatten())
                .or_else(|| me.upgrade());
            if let Some(ws) = ws {
                ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice(msg, cx)));
            }
        });
    }

    /// This window closed. With others open the recording goes on.
    pub(crate) fn end_recording_with_last_window(&mut self, cx: &mut App) {
        let Some(me) = self.me else { return };
        let mut others = false;
        crate::shared::for_other_windows(cx, me, |_, _, _| others = true);
        if !others {
            self.end_recording_interrupted(cx);
        }
    }

    /// The app quits, or its last window closes, while it runs: a first
    /// take ends as Stop would end it. Record Again's never replaces: a
    /// take that plays goes below the recording, whose own take stays, and
    /// the next launch says so. One that doesn't play changes nothing. Its
    /// file stays either way.
    pub(crate) fn end_recording_interrupted(&mut self, cx: &mut App) {
        if self.sh(cx).recording.as_ref().is_none_or(|r| r.replaces.is_none()) {
            self.end_recording(cx);
            return;
        }
        let Some(Running { note, block, path, take, old_name, .. }) = self.shared.update(cx, |sh, _| sh.recording.take()) else { return };
        let kind = kind(&path, take.stop());
        if clip_length(&path).is_none() {
            persistence::write_meta(KEY, "");
            return;
        }
        // The library first, then the same block in every pane, so none
        // saves the note without it after.
        let (placed, below) = self.shared.update(cx, |sh, _| place_below(&mut sh.library, note, block, &path, &kind, Some(&old_name)));
        if placed == Placed::NoNote {
            persistence::write_meta(KEY, "");
        }
        leave_notice(placed, &path);
        let Some(below) = below else { return };
        let at_end = placed == Placed::AtEnd;
        // The AI's undo keeps it too (the last window closed: the app runs on).
        for t in crate::ai_journal::journal().entries.iter_mut().flat_map(|e| &mut e.notes).filter(|t| t.id == note) {
            for d in t.before.iter_mut().chain(&mut t.after) {
                if d.blocks.iter().any(|b| b.id == below.id) {
                    continue;
                }
                match d.blocks.iter().position(|b| b.id == block) {
                    Some(i) => d.blocks.insert(i + 1, below.clone()),
                    None => d.blocks.push(below.clone()),
                }
            }
        }
        crate::ai_journal::keep_touching(note);
        let mut put = |editor: &gpui::Entity<crate::editor::Editor>, synced: &mut u64| {
            editor.update(cx, |ed, cx| {
                let clean = ed.core.revision() == *synced;
                let done = if at_end { ed.core.add_take_at_end(&below) } else { ed.core.add_take_below(block, &below) };
                if done && clean {
                    *synced = ed.core.revision();
                }
                cx.notify();
            })
        };
        if self.current == Some(note) {
            put(&self.editor, &mut self.synced_rev);
        }
        for p in self.panes.parked.values_mut().filter(|p| p.current == Some(note)) {
            put(&p.editor, &mut p.synced_rev);
        }
    }
}

/// `path` with the home folder as "~".
fn shown(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
#[path = "recording_tests.rs"]
pub(crate) mod tests;
