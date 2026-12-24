//! The engine every device but the Mac runs: the phone (through
//! `crates/ffi`, UniFFI) and Neovim (through `lskills-nvim`). One `Engine`
//! per library: it holds the database and the notes in memory behind a
//! mutex, and every method blocks, so callers use it from background
//! tasks. Commands go in; what changed comes back from the calls and, for
//! sync, through the listener.
//!
//! The phone edits a note as Markdown, and only a note Markdown can hold
//! without losing anything (`can_edit_as_markdown`). Saving Markdown keeps
//! the blocks' ids (`keep_ids`), so a one-paragraph edit is a one-block
//! change for the three-way merge.
//!
//! No panic crosses the boundary: each call catches one and returns
//! `EngineError::Other`.

// A test-only call never reaches an app: a release build with it on stops
// here (the phone's xcframework and Neovim's module are release builds).
#[cfg(all(feature = "test-files", not(debug_assertions)))]
compile_error!("the `test-files` feature is for tests only, never a release build");

pub mod account;
#[cfg(test)]
mod test_ports;
pub mod agent;
pub mod ai_levels;
pub mod chats;
pub mod mac_ai;
mod block_edit;
mod blocks;
pub mod drawers;
mod ids;
pub mod packs;
mod study;
pub mod trash;
pub use study::{SessionView, StudyItemView};
pub use packs::{PackFinding, PackImported, PackLeftOut, PackLicence, PackMeta, PackNote, PackPicture, PackPreview, pack_licences, pack_subjects};
pub use block_edit::{BlockEdit, Mark};
pub use blocks::{BackspaceDone, BlockKindChoice, NOT_A_TABLE, SeenBlock, SplitDone, TableView};
pub use ai_levels::{AiLevelChoice, AiLevelView};
/// The round-trip check the phone's Markdown editing uses (for the
/// corpus example).
pub use ids::{keep_ids, lossless, normalized};

/// Why a Markdown save of a note is refused: it has blocks Markdown can't
/// show (`markdown::leaves_blocks_out`), which the save would remove.
pub const NOT_WHOLE_MARKDOWN: &str = "This note has blocks only the app can edit.";

#[cfg(feature = "highlight")]
pub use learning_skills_core::highlight::CodeSpan;

/// A code block's syntax colours, for the phone: offsets in UTF-16 units
/// (see `CodeSpan`), empty for plain text. Needs no engine (and takes no
/// lock), so it can run off the main thread. Only the first 2 MiB is
/// coloured, the rest shown plain; a language name over 64 bytes is none
/// (boundary audit gap 14: it has no error to refuse with).
#[cfg(feature = "highlight")]
pub fn highlight_code(text: &str, lang: Option<&str>, dark: bool) -> Vec<CodeSpan> {
    let mut end = text.len().min(2 << 20);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    learning_skills_core::highlight::code_spans(&text[..end], lang.filter(|l| l.len() <= 64), dark)
}

use learning_skills_core::format::markdown::{from_markdown, to_markdown};
use learning_skills_core::list::ordered_numbers;
use learning_skills_core::search::{SearchIndex, run_search};
use learning_skills_core::block::random_block_id;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Document, Library, RichText, links};
use learning_skills_net::HttpTransport;
use learning_skills_store::{ai_marks, log, open_at, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{Event, FileOptions, Locked, SyncError, Transport, TransportError, sync_files, sync_notes_locked};
use rusqlite::Connection;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// An expired pairing code, in the approved words (`pairlink::EXPIRED`).
pub const CODE_EXPIRED: &str = learning_skills_net::pairlink::EXPIRED;
/// A 6-digit pairing code the Mac refused: a sentence to show as it is.
const WRONG_CODE: &str = "Wrong or expired code. Check your Mac, or ask it for a new one.";

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("no such note")]
    NotFound,
    #[error("the Mac can't be reached")]
    Offline,
    #[error("not paired, or the pairing was removed")]
    Unauthorized,
    #[error("the Mac's app is newer: update this app")]
    UpgradeRequired,
    #[error("busy; try again shortly")]
    Busy,
    /// A picture, a table, or a block whose Markdown wouldn't read back
    /// the same: shown on the phone, edited on the Mac.
    #[error("{reason}")]
    NotEditable { reason: String },
    #[error("{message}")]
    Other { message: String },
    /// A note's change is over the hub's limit (2 MiB): it stays here,
    /// to go once the note is shorter. Everything else synced.
    #[error("\u{201C}{title}\u{201D} is over 2 MB; shorten it or split it")]
    TooBig { title: String },
    /// A scanned or pasted code that isn't a Robora pairing code, or is
    /// damaged: what it is, in words.
    #[error("{message}")]
    NotOurCode { message: String },
    /// The pairing code was used, cancelled, expired, or tried too often.
    #[error("{}", CODE_EXPIRED)]
    CodeExpired,
    /// The Mac answered with a key other than the pinned one (or the one
    /// in the code): nothing was sent.
    #[error("{}", learning_skills_net::tls::IDENTITY_CHANGED)]
    MacKeyChanged,
    /// This device holds the Mac's key, and the Mac answers only on plain
    /// HTTP (its encrypted connection didn't start): nothing was sent,
    /// and it never falls back to HTTP.
    #[error("{}", MAC_NOT_ENCRYPTING)]
    MacNotEncrypting,
}

/// `EngineError::MacNotEncrypting`'s words, as the Mac's own card says it.
pub const MAC_NOT_ENCRYPTING: &str = "Your Mac isn\u{2019}t encrypting sync right now, so nothing was sent. Your changes are kept on this device. Your Mac\u{2019}s Sync card says why.";

impl From<rusqlite::Error> for EngineError {
    fn from(e: rusqlite::Error) -> Self {
        EngineError::Other { message: e.to_string() }
    }
}

/// What the iPhone and Neovim may send, at most (boundary audit gap 14):
/// refused at the entry, in plain words for the phone's screen, before
/// anything changes or goes out. A note's Markdown may be far over the
/// hub's 2 MiB (it's kept here and syncs as `TooBig`): 16 MiB guards
/// memory, not sync. Block saves too: the iPhone keeps a refused block
/// save's text open.
pub(crate) mod caps {
    pub const MARKDOWN: usize = 16 << 20;
    /// About 1000 characters in any script.
    pub const TITLE: usize = 4 << 10;
    pub const DEVICE_NAME: usize = 200;
    pub const PATH: usize = 4096;
    pub const ADDRESS: usize = 2048;
    pub const TOKEN: usize = 1024;
    pub const CODE: usize = 64;
    pub const EMAIL: usize = 254;
    pub const PLATFORM: usize = 32;
    pub const EXT: usize = 16;
    pub const FILE_NAME: usize = learning_skills_store::assets::MAX_NAME_BYTES;
}

/// `s` if it's at most `max` bytes, else "The {what} is too long."
pub(crate) fn capped(what: &str, s: &str, max: usize) -> Result<(), EngineError> {
    if s.len() > max {
        return Err(EngineError::Other { message: format!("The {what} is too long.") });
    }
    Ok(())
}

/// "<title> (copy)", within the title's cap: the title shortened at a
/// character if it must be.
fn copy_title(title: &str) -> String {
    const SUFFIX: &str = " (copy)";
    let mut end = title.len().min(caps::TITLE - SUFFIX.len());
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{SUFFIX}", &title[..end])
}

pub(crate) fn capped_markdown(md: &str) -> Result<(), EngineError> {
    capped_markdown_len(md.len())
}

/// The same cap on a block's runs: their text and links, all told.
pub(crate) fn capped_runs(runs: &[Run]) -> Result<(), EngineError> {
    let bytes: usize = runs.iter().map(|r| r.text.len() + r.link.as_ref().map_or(0, String::len)).sum();
    capped_markdown_len(bytes)
}

/// Link values from Swift that would write a broken link into the note's
/// Markdown are refused: each is written by the real writer and read
/// back, and must come back as itself (so `]]`, `|`, a line break, `<` or
/// `>` where they can't go, and cases nobody listed). A link needs a
/// target. Which schemes open is the viewer's rule, not this. A link
/// already in the stored block (`stored`) is never refused, so a block
/// the Mac wrote always saves.
/// A new link target the save would take off (`links::save_check`; a
/// `file:` URL kept only for an attachment in `assets`' files folder).
pub(crate) fn new_link_refused(assets: &std::path::Path, t: &str) -> bool {
    match links::save_check(t) {
        links::SaveCheck::Keep => false,
        links::SaveCheck::Refuse => true,
        links::SaveCheck::FileUrl(p) => !is_attachment(assets, &p),
    }
}

pub(crate) fn checked_links(runs: &[Run], stored: &RichText) -> Result<(), EngineError> {
    let kept = |l: &str| stored.runs.iter().any(|r| r.marks.link.as_deref() == Some(l));
    let reads_back = |l: &str| {
        if l.strip_prefix("note:").unwrap_or(l).trim().is_empty() {
            return false;
        }
        let mut text = RichText::default();
        text.push("x", learning_skills_core::Marks { link: Some(l.to_string()), ..Default::default() });
        let mut b = Block::new(BlockId(1), BlockKind::Text);
        b.text = text.clone();
        let md = learning_skills_core::format::markdown::to_markdown(&Document { blocks: vec![b], ..Default::default() });
        let back = learning_skills_core::format::markdown::from_markdown(&md);
        back.len() == 1 && back[0].text == text
    };
    match runs.iter().filter_map(|r| r.link.as_deref()).find(|l| !kept(l) && !reads_back(l)) {
        Some(_) => Err(EngineError::Other { message: "That link can't be saved: its target is empty or has a character a link can't hold (a bracket, a bar or a line break).".into() }),
        None => Ok(()),
    }
}

fn capped_markdown_len(bytes: usize) -> Result<(), EngineError> {
    if bytes > caps::MARKDOWN {
        return Err(EngineError::Other { message: "This note is too long to save (over 16 MB).".into() });
    }
    Ok(())
}

impl From<TransportError> for EngineError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Offline => EngineError::Offline,
            TransportError::RetryLater(_) => EngineError::Busy,
            TransportError::HubDiskFull(_) => EngineError::Other { message: MAC_DISK_FULL.into() },
            TransportError::Unauthorized => EngineError::Unauthorized,
            TransportError::UpgradeRequired => EngineError::UpgradeRequired,
            TransportError::Permanent(m) if m == learning_skills_net::tls::IDENTITY_CHANGED => EngineError::MacKeyChanged,
            TransportError::Permanent(m) => EngineError::Other { message: m },
            TransportError::TooBig(m) => EngineError::Other { message: format!("too large for the hub ({m})") },
            // Protocol 2's refusals, as today's cases until the apps have
            // their own (with the Swift switch that lists every case).
            TransportError::SignedOut => EngineError::Unauthorized,
            e @ (TransportError::OverPlan(_) | TransportError::Moved(_)) => EngineError::Other { message: e.to_string() },
        }
    }
}

/// A note in the tree, in order (each note, then its children).
#[derive(Debug, Clone, PartialEq)]
pub struct NoteRow {
    pub uid: String,
    /// What `[[links]]` name it by: a UUID, or a Luhmann id (`1a2`).
    pub slug: String,
    pub parent_uid: Option<String>,
    pub title: String,
    pub has_children: bool,
    pub depth: u32,
}

/// A search result for the phone's rows: the note, where it is (its
/// parents, " / " between; empty at the top level) and the line
/// that matched (core's `run_search`, as the Mac's ⌘K shows).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub uid: String,
    pub title: String,
    pub path: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKindView {
    Paragraph,
    Heading { level: u8 },
    Bullet,
    Ordered { number: u32 },
    Todo { done: bool },
    Quote,
    Callout,
    Code { lang: Option<String> },
    /// A picture. `src`: its name in the assets folder, or a web URL.
    /// `local_path`: a file ready to show (for an SVG, the PNG drawn for
    /// this phone); `None` while it's on the way, and for web pictures.
    Image { src: String, alt: Option<String>, width: Option<f32>, local_path: Option<String> },
    /// A recording. `name`: as the Mac shows it (its text, else
    /// "Recording"). `duration_s`: its length in seconds. `file`: the
    /// file to play, in this device's `audio/`, once it's here. `waiting`:
    /// while it isn't, why (`RECORDING_WAITS_FOR_WIFI` after a round off
    /// Wi-Fi, where no file comes down; else `RECORDING_ON_THE_WAY`).
    Recording { name: String, duration_s: f32, file: Option<String>, waiting: Option<String> },
    Divider,
    /// A table, as text for now (`runs` hold its rows, tab-separated).
    Table,
    /// Something else the phone doesn't draw yet (a file, columns).
    Other { label: String },
}

/// A recording whose file isn't here yet, and should come at the next
/// round.
pub const RECORDING_ON_THE_WAY: &str = "On the way";
/// A recording whose file isn't here, after a round off Wi-Fi: files come
/// down only on Wi-Fi.
pub const RECORDING_WAITS_FOR_WIFI: &str = "Waiting for Wi-Fi";

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
    /// A web address written out (`https://…`), found as the note is shown
    /// (core's `links::web_addresses`, the Mac's rule): drawn and opened as
    /// a link, but not one in the note. Saving runs ignores it, so the
    /// note's text stays as it is; only shown blocks have it.
    pub web: bool,
}

/// A block ready to show: flat (nested blocks follow their parent, one
/// `depth` deeper).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockView {
    pub id: u64,
    pub kind: BlockKindView,
    pub depth: u32,
    pub runs: Vec<Run>,
    /// The phone can edit it in place (`can_edit_block`).
    pub editable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoteView {
    pub uid: String,
    pub slug: String,
    pub title: String,
    pub blocks: Vec<BlockView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HubInfo {
    pub hub_id: String,
    pub name: String,
    pub protocol: u32,
}

#[derive(Clone, PartialEq)]
pub struct PairResult {
    pub token: String,
    pub hub_id: String,
}

/// Never the token (a panic or a log line carrying one stays safe).
impl std::fmt::Debug for PairResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairResult").field("hub_id", &self.hub_id).finish_non_exhaustive()
    }
}

/// What a pairing code says, read without the network (to ask "Pair
/// with <Mac>?").
#[derive(Debug, Clone, PartialEq)]
pub struct PairLinkInfo {
    pub hub_id: String,
    pub hub_name: String,
    /// By this device's clock, with a minute's slack.
    pub seconds_left: u64,
}

/// Paired by a code: the token (keep it in the Keychain, as `pair`'s),
/// and where the Mac is now. Sync with `sync_once(host, port, token, …)`;
/// the Mac's key is pinned here.
#[derive(Clone, PartialEq)]
pub struct PairLinkResult {
    pub token: String,
    pub hub_id: String,
    pub hub_name: String,
    pub host: String,
    pub port: u16,
}

/// Never the token.
impl std::fmt::Debug for PairLinkResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairLinkResult")
            .field("hub_id", &self.hub_id)
            .field("hub_name", &self.hub_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

fn link_error(e: learning_skills_net::LinkError) -> EngineError {
    use learning_skills_net::LinkError as L;
    match e {
        L::Expired => EngineError::CodeExpired,
        // Its own sentence ("from a newer version"), not the sync's
        // UpgradeRequired, which the phone shows as about syncing.
        e @ (L::Newer | L::NotOurs | L::Bad(_)) => EngineError::NotOurCode { message: e.to_string() },
    }
}

fn unix_now() -> u64 {
    learning_skills_store::now().max(0) as u64
}

/// Changes made here the Mac hasn't confirmed yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub count: u32,
    /// Seconds since the oldest was made.
    pub oldest_age_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncReport {
    pub pushed: u32,
    pub pulled: u32,
    /// Notes where a paragraph was edited here and elsewhere.
    pub conflicts: u32,
    pub pictures_up: u32,
    pub pictures_down: u32,
    /// Pictures that couldn't sync (`Engine::picture_failures` says which).
    pub pictures_failed: u32,
    /// Notes renamed here and on another device where one title was
    /// dropped (title-dropped-notice.md): one per note, in the order seen.
    pub titles_dropped: Vec<TitleDrop>,
    /// The hub went back (restored from an older backup, or its log set
    /// up again): this device reads it again from the start and sends
    /// what it lacks (hub-went-back.md). The app says so once.
    pub started_over: bool,
    /// The notes this device sent again for a hub that lost them, when
    /// such a start over finished this round.
    pub notes_sent_back: u32,
    /// File blocks' files wait for a hub that takes them: the status line
    /// says `learning_skills_sync::files::FILES_WAIT`.
    pub files_wait: bool,
    /// Chat changes the hub refused this round: they wait here, and go
    /// in a later round; the notes went.
    pub chats_refused: u32,
    /// AI-access changes (locks, hands-off, opened) the hub refused this
    /// round: they wait here, as chats do.
    pub ai_access_refused: u32,
}

/// A note renamed here and on `device`: `kept` is its title now,
/// `dropped` the other. Either may be the one typed here.
#[derive(Debug, Clone, PartialEq)]
pub struct TitleDrop {
    pub uid: String,
    pub kept: String,
    pub dropped: String,
    pub device: String,
}

/// The round's `TitleDropped` events, one per note: its last, whose `kept`
/// is the title the note has now; in the order the notes were first seen.
fn titles_dropped(events: &[Event]) -> Vec<TitleDrop> {
    let mut out: Vec<TitleDrop> = Vec::new();
    for e in events {
        if let Event::TitleDropped { uid, kept, dropped, device } = e {
            let d = TitleDrop { uid: uid.clone(), kept: kept.clone(), dropped: dropped.clone(), device: device.clone() };
            match out.iter_mut().find(|o| o.uid == *uid) {
                Some(o) => *o = d,
                None => out.push(d),
            }
        }
    }
    out
}

/// A picture that couldn't sync in the latest round that tried it, until
/// one moves it: its name, why, and the note it's in (if any).
#[derive(Debug, Clone, PartialEq)]
pub struct PictureFailure {
    pub name: String,
    pub reason: String,
    pub note_uid: Option<String>,
    pub note_title: Option<String>,
}

/// A File block's file, as the phone shows its row (file-sync.md, step 6).
#[derive(Debug, Clone, PartialEq)]
pub struct FileState {
    pub block_id: u64,
    /// The name the block shows.
    pub name: String,
    pub kind: FileKind,
    pub size_bytes: Option<u64>,
    pub state: FileStateKind,
    /// Only when it's here: the file, resolved inside `assets/files/`.
    pub path: Option<String>,
}

/// What a file is: from its content once it's here (a script named
/// `.pdf` isn't a PDF), from its name until then (the icon only; only a
/// file that's here opens).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Video,
    Audio,
    Text,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStateKind {
    OnThisDevice,
    /// The Mac has it (or will); it comes with a sync on Wi-Fi.
    OnYourMac,
    /// It comes down on Wi-Fi only, and the last sync wasn't.
    WaitingForWifi,
    /// The Mac doesn't take files yet ("Files wait for the Mac to be updated").
    MacNeedsUpdate,
    /// What came wasn't the file its name says: refused, not kept.
    Damaged,
}

/// The pictures, for Settings.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetStatus {
    /// Pictures notes show that aren't on this phone yet.
    pub missing: u32,
    /// Pictures made here the Mac hasn't got yet.
    pub waiting_to_upload: u32,
}

/// A block of another note that links to this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Backlink {
    pub uid: String,
    pub title: String,
    pub block_id: u64,
    /// The block's text, shortened.
    pub line: String,
}

/// What a sync brought, for the app to refresh.
pub trait EngineListener: Send + Sync {
    fn on_notes_changed(&self, uids: Vec<String>);
    /// A block edited both here and elsewhere: theirs was added as
    /// `block_id`, right below ours.
    fn on_conflict(&self, uid: String, block_id: u64);
    /// A picture arrived (its `src`): an open note showing it redraws.
    fn on_asset_ready(&self, name: String);
}

struct State {
    conn: Connection,
    /// The database's file (the pictures' round opens its own connection).
    db_path: PathBuf,
    /// `assets/` next to it (Application Support, not Caches: pictures
    /// work offline).
    assets: PathBuf,
    /// The note last opened: its pictures come down first.
    open_note: Option<String>,
    /// The device each note's body last came from (for "also edited on").
    last_editor: HashMap<String, String>,
    lib: Library,
    uid_of: HashMap<DocId, String>,
    id_of: HashMap<String, DocId>,
    search: SearchIndex,
    /// Turns on the Mac asked from here (`mac_ai`), by number.
    live_turns: HashMap<u64, mac_ai::LiveTurn>,
}

impl State {
    fn load(conn: Connection, db_path: PathBuf) -> Result<State, EngineError> {
        let lib = read_library(&conn)?;
        let assets = db_path.parent().unwrap_or(std::path::Path::new(".")).join("assets");
        let mut s = State {
            conn,
            db_path,
            assets,
            open_note: None,
            last_editor: HashMap::new(),
            lib,
            uid_of: HashMap::new(),
            id_of: HashMap::new(),
            search: SearchIndex::default(),
            live_turns: HashMap::new(),
        };
        s.refresh_ids()?;
        Ok(s)
    }

    fn refresh_ids(&mut self) -> rusqlite::Result<()> {
        let rows: Vec<(i64, String)> = self
            .conn
            .prepare("SELECT id, uid FROM cards")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        self.uid_of = rows.iter().map(|(id, uid)| (DocId(*id as u64), uid.clone())).collect();
        self.id_of = rows.into_iter().map(|(id, uid)| (uid, DocId(id as u64))).collect();
        Ok(())
    }

    fn id(&self, uid: &str) -> Result<DocId, EngineError> {
        self.id_of.get(uid).copied().filter(|id| self.lib.contains(*id)).ok_or(EngineError::NotFound)
    }

    fn uid(&self, id: DocId) -> String {
        self.uid_of.get(&id).cloned().unwrap_or_default()
    }

    /// A new note (`Library::create_note`), saved; its uid. Under a locked
    /// note, it's locked from the AI too, in the same transaction (0a §3):
    /// on every device, by the engine, never a moment open.
    fn create(&mut self, title: String, parent: Option<DocId>) -> Result<String, EngineError> {
        let id = self.lib.create_note(title, parent).ok_or(EngineError::NotFound)?;
        let parent_uid = parent.map(|p| self.uid(p));
        learning_skills_store::save_changes_then_in(&self.conn, &mut self.lib, learning_skills_store::now(), |conn| {
            let Some(p) = parent_uid.as_deref().filter(|p| !p.is_empty()) else { return Ok(()) };
            if ai_marks::ai_level_in(conn, p)? == ai_marks::AiLevel::Locked {
                let uid: String = conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0))?;
                ai_marks::set_ai_level_in(conn, &uid, ai_marks::AiLevel::Locked)?;
            }
            Ok(())
        })?;
        self.refresh_ids()?;
        Ok(self.uid(id))
    }

    /// Save what changed (and record it for sync), then learn new uids.
    /// Blocks from an editor's Markdown: a picture shown by its path in
    /// the assets folder is that picture's name again.
    fn parse_body(&self, md: &str) -> Vec<Block> {
        let mut blocks = from_markdown(md);
        let dir = self.assets.to_string_lossy().into_owned();
        map_images(&mut blocks, &mut |src| {
            let name = src.strip_prefix(&dir)?.strip_prefix(std::path::MAIN_SEPARATOR)?;
            (!name.is_empty() && !name.contains(['/', '\\'])).then(|| name.to_string())
        });
        blocks
    }

    fn save(&mut self) -> Result<(), EngineError> {
        self.unlink_new_unsafe()?;
        save_changes_in(&self.conn, &mut self.lib, learning_skills_store::now())?;
        Ok(self.refresh_ids()?)
    }

    /// A link new to its note, to a plainly dangerous target
    /// (`links::save_check`: javascript:, vbscript:, data:, a file: that
    /// isn't an attachment, over 64 KB), becomes its words: every write
    /// here comes through `save`. A target the note already has, as
    /// stored, stays exactly as it is, whatever it is. Synced bodies
    /// don't come this way. The Mac says so, from what
    /// `unlink_new_unsafe_in` gives back (`Workspace::say_unlinked`, and
    /// the tool's reply with the app closed); here nothing does yet
    /// (link-schemes.md: the phone's notice needs a Swift call).
    fn unlink_new_unsafe(&mut self) -> Result<(), EngineError> {
        let ids = self.lib.dirty_ids();
        unlink_new_unsafe_in(&self.conn, &mut self.lib, &self.assets, &ids)?;
        Ok(())
    }

    fn row(&self, id: DocId, depth: u32) -> NoteRow {
        let doc = self.lib.get(id).expect("listed note");
        NoteRow {
            uid: self.uid(id),
            slug: self.lib.slug(id).unwrap_or_default().to_string(),
            parent_uid: self.lib.parent(id).map(|p| self.uid(p)),
            title: title_of(doc),
            has_children: !self.lib.children(id).is_empty(),
            depth,
        }
    }
}

/// The save's link check, for the notes `ids` of `lib` as they are about
/// to be written to `conn` (`State::save` here; the Mac's own saves call
/// it too, so every app keeps the same links for the same words). What
/// it took off: each note with its targets, in order.
pub fn unlink_new_unsafe_in(conn: &Connection, lib: &mut Library, assets: &std::path::Path, ids: &[DocId]) -> rusqlite::Result<Vec<(DocId, Vec<String>)>> {
    let refused = |t: &str| new_link_refused(assets, t);
    let mut out = Vec::new();
    for &id in ids {
        let Some(doc) = lib.get(id) else { continue };
        let bad: std::collections::HashSet<String> = links::link_targets(&doc.blocks).into_iter().filter(|t| refused(t)).collect();
        if bad.is_empty() {
            continue;
        }
        let had = links::link_targets(&learning_skills_store::read_doc_blocks(conn, id.0 as i64)?);
        let new: std::collections::HashSet<String> = bad.difference(&had).cloned().collect();
        if new.is_empty() {
            continue;
        }
        if let Some(doc) = lib.get_mut(id) {
            out.push((id, links::unlink(&mut doc.blocks, &|t| new.contains(t))));
        }
    }
    Ok(out)
}

/// A `file:` URL's path that is a file in the library's files folder
/// (`store::files`' checks: one plain name, no link out of the folder).
fn is_attachment(assets: &std::path::Path, path: &str) -> bool {
    let p = std::path::Path::new(path);
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return false };
    let Some(real) = learning_skills_store::files::path_in(assets, name) else { return false };
    p.canonicalize().is_ok_and(|c| c == real)
}

/// Device settings live in `meta` under their own prefix, apart from the
/// sync state there.
fn device_key(key: &str) -> String {
    format!("device.{key}")
}

fn title_of(doc: &Document) -> String {
    let t = learning_skills_core::format::markdown::strip_markdown(&doc.title.text);
    if t.is_empty() { "Untitled".into() } else { t }
}

pub struct Engine {
    state: Mutex<State>,
    listener: Mutex<Option<Arc<dyn EngineListener>>>,
    /// Held for a whole sync round (one at a time), not by edits: the
    /// round takes `state` only between its network calls.
    syncing: Mutex<()>,
    /// Pictures that couldn't sync, by name: why (the latest reason). One
    /// that later moves leaves it. In memory: the next round finds them again.
    picture_failures: Mutex<std::collections::BTreeMap<String, String>>,
    /// Links to locked notes as `agent()` has shown them to an AI, so a
    /// note written back gets its real links (while the engine is open).
    ai_links: Mutex<learning_skills_core::ai_access::LockedLinks>,
    /// The last sync round was off Wi-Fi, so no file came down (what a
    /// recording waiting for its file says).
    off_wifi: std::sync::atomic::AtomicBool,
    /// The last sync round's hub didn't take File blocks' files.
    files_wait: std::sync::atomic::AtomicBool,
    /// The longest a sync round has held `state` (tests measure it).
    #[cfg(test)]
    longest_hold: Mutex<std::time::Duration>,
}

/// Run `f`, a panic turned into `Other`.
fn guard<T>(f: impl FnOnce() -> Result<T, EngineError>) -> Result<T, EngineError> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => {
            let message = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "internal error".into());
            Err(EngineError::Other { message: format!("internal error: {message}") })
        }
    }
}

impl Engine {
    fn with<T>(&self, f: impl FnOnce(&mut State) -> Result<T, EngineError>) -> Result<T, EngineError> {
        guard(|| {
            let mut s = self.state.lock().map_err(|_| EngineError::Other { message: "engine poisoned".into() })?;
            f(&mut s)
        })
    }
}

impl Engine {
    /// Open (or create) the library at `db_path`; this device is called
    /// `device_name` on the others.
    pub fn open(db_path: String, device_name: String) -> Result<Engine, EngineError> {
        capped("library's path", &db_path, caps::PATH)?;
        capped("device's name", &device_name, caps::DEVICE_NAME)?;
        guard(|| {
            let path = PathBuf::from(&db_path);
            let conn = open_at(&path)?;
            if !device_name.is_empty() {
                write_meta_in(&conn, log::META_DEVICE_NAME, &device_name)?;
            }
            Ok(Engine {
                state: Mutex::new(State::load(conn, path)?),
                listener: Mutex::new(None),
                syncing: Mutex::new(()),
                picture_failures: Mutex::new(Default::default()),
                ai_links: Mutex::new(Default::default()),
                off_wifi: std::sync::atomic::AtomicBool::new(false),
                files_wait: std::sync::atomic::AtomicBool::new(false),
                #[cfg(test)]
                longest_hold: Mutex::default(),
            })
        })
    }

    pub fn set_listener(&self, listener: Arc<dyn EngineListener>) {
        if let Ok(mut l) = self.listener.lock() {
            *l = Some(listener);
        }
    }

    /// Every note, in tree order.
    pub fn tree(&self) -> Result<Vec<NoteRow>, EngineError> {
        self.with(|s| {
            let mut out = Vec::new();
            fn walk(s: &State, ids: &[DocId], depth: u32, out: &mut Vec<NoteRow>) {
                for &id in ids {
                    out.push(s.row(id, depth));
                    walk(s, s.lib.children(id), depth + 1, out);
                }
            }
            walk(s, s.lib.roots(), 0, &mut out);
            Ok(out)
        })
    }

    pub fn note(&self, uid: String) -> Result<NoteView, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let doc = s.lib.get(id).ok_or(EngineError::NotFound)?;
            let slug = s.lib.slug(id).unwrap_or_default().to_string();
            let view = NoteView { uid: uid.clone(), slug, title: title_of(doc), blocks: view_blocks(&doc.blocks, &s.assets, self.off_wifi.load(std::sync::atomic::Ordering::Relaxed)) };
            s.open_note = Some(uid);
            Ok(view)
        })
    }

    /// The note's body as Markdown (its title not included).
    pub fn markdown(&self, uid: String) -> Result<String, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            Ok(body_markdown(doc))
        })
    }

    /// Whether Markdown holds this note without losing anything: the
    /// phone edits only those.
    pub fn can_edit_as_markdown(&self, uid: String) -> Result<bool, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            Ok(ids::lossless(doc))
        })
    }

    /// A new note (at the end of `parent_uid`'s children, or the top
    /// level); its uid.
    pub fn create_note(&self, parent_uid: Option<String>, title: String) -> Result<String, EngineError> {
        capped("title", &title, caps::TITLE)?;
        self.with(|s| {
            let parent = parent_uid.as_deref().map(|p| s.id(p)).transpose()?;
            s.create(title, parent)
        })
    }

    /// Duplicate: a copy of note `uid` (not the notes under it) titled
    /// "<title> (copy)", at the end of the same parent's notes, as the Mac
    /// places it; its uid. Its blocks get new random ids (the rule for new
    /// blocks). Locked from AI, or AI Hands Off, if the original reads so:
    /// a copy is never more open than its original. Pictures are named,
    /// not copied. A title at the cap is shortened (at a character) so
    /// " (copy)" fits.
    pub fn duplicate_note(&self, uid: String) -> Result<String, EngineError> {
        self.with(|s| {
            let src = s.id(&uid)?;
            let doc = s.lib.get(src).ok_or(EngineError::NotFound)?.clone();
            let parent = s.lib.parent(src);
            let level = ai_marks::levels_in(&s.conn)?.of(&uid);
            let copy = s.lib.create_note(copy_title(&doc.title.text), parent).ok_or(EngineError::NotFound)?;
            let mut blocks = doc.blocks;
            ids::fresh_ids(&[], &mut blocks);
            if let Some(d) = s.lib.get_mut(copy) {
                d.blocks = blocks;
            }
            learning_skills_store::save_changes_then_in(&s.conn, &mut s.lib, learning_skills_store::now(), |conn| {
                // Under a locked parent it reads locked already; its own
                // mark says so too, wherever it's moved later.
                if level != ai_marks::AiLevel::None {
                    let uid: String = conn.query_row("SELECT uid FROM cards WHERE id = ?", [copy.0 as i64], |r| r.get(0))?;
                    ai_marks::set_ai_level_in(conn, &uid, level)?;
                }
                Ok(())
            })?;
            s.refresh_ids()?;
            Ok(s.uid(copy))
        })
    }

    pub fn rename(&self, uid: String, title: String) -> Result<(), EngineError> {
        capped("title", &title, caps::TITLE)?;
        self.with(|s| {
            let id = s.id(&uid)?;
            s.lib.set_title(id, title);
            s.save()
        })
    }

    /// The note's body becomes `md`, its blocks keeping their ids where
    /// they're the same block (`keep_ids`).
    pub fn set_markdown(&self, uid: String, md: String) -> Result<(), EngineError> {
        self.set_markdown_since(uid, md, None).map(|_| ())
    }

    /// The body as an editor shows it: `markdown`, with each picture of
    /// the assets folder as its absolute path (so the editor can open it).
    /// `set_markdown_since` takes those paths back to names.
    pub fn editor_markdown(&self, uid: String) -> Result<String, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            let mut d = doc.clone();
            map_images(&mut d.blocks, &mut |src| {
                (!src.contains(['/', ':', '\\']) && !src.is_empty()).then(|| s.assets.join(&*src).to_string_lossy().into_owned())
            });
            Ok(body_markdown(&d))
        })
    }

    /// Save `md`, edited in an editor from `base` (the body as it showed
    /// it, from `editor_markdown`). If the note changed since (a sync
    /// brought someone's edit), the two are merged as a sync merges: per
    /// block, each side's changes kept; a block changed on both gets
    /// theirs right below ours, marked "↳ also edited on <device>". The
    /// ids of those blocks come back (empty: no conflict). Without `base`
    /// (or if nothing changed since), `md` simply replaces the body. A note
    /// with blocks Markdown leaves out is never saved this way
    /// (`NOT_WHOLE_MARKDOWN`).
    pub fn set_markdown_since(&self, uid: String, md: String, base: Option<String>) -> Result<Vec<u64>, EngineError> {
        capped_markdown(&md)?;
        capped_markdown(base.as_deref().unwrap_or_default())?;
        self.with(|s| {
            let id = s.id(&uid)?;
            let doc = s.lib.get(id).ok_or(EngineError::NotFound)?;
            // Blocks Markdown can't show weren't in what was edited: the
            // new body would remove them.
            if learning_skills_core::format::markdown::leaves_blocks_out(&doc.blocks) {
                return Err(EngineError::Other { message: NOT_WHOLE_MARKDOWN.into() });
            }
            let current = doc.blocks.clone();
            let mut ours = s.parse_body(&md);
            let mut twins = Vec::new();
            let new = match base.map(|b| s.parse_body(&b)) {
                Some(mut base) if ids::normalized(&base) != ids::normalized(&current) => {
                    // Base as the current blocks' ids, ours as base's: then
                    // the same block has the same id on all three sides.
                    ids::keep_ids(&current, &mut base);
                    ids::keep_ids(&base, &mut ours);
                    let rows = learning_skills_store::rows_of;
                    let device = s.last_editor.get(&uid).cloned().unwrap_or_else(|| "another device".into());
                    // Ours is the later side: an edit in progress.
                    let (merged, added) = learning_skills_sync::merge::merge(&rows(&base), &rows(&ours), &rows(&current), "2", "1", &device);
                    twins = added.into_iter().map(|b| b as u64).collect();
                    learning_skills_store::blocks_from_rows(merged)
                }
                _ => {
                    ids::keep_ids(&current, &mut ours);
                    ours
                }
            };
            if ids::unchanged(&current, &new) {
                return Ok(twins);
            }
            let d = s.lib.get_mut(id).ok_or(EngineError::NotFound)?;
            d.blocks = new;
            d.modified_at = learning_skills_store::now();
            s.lib.mark_dirty(id);
            s.save()?;
            Ok(twins)
        })
    }

    /// The device this note's body last came from in a sync, if any.
    pub fn last_editor(&self, uid: String) -> Result<Option<String>, EngineError> {
        self.with(|s| Ok(s.last_editor.get(&uid).cloned()))
    }

    /// Delete the note if it's blank (`Library::is_blank`: no title, no
    /// text, nothing under it); whether it was. A note that's gone
    /// already: `false`. The app calls this only for a note it made in
    /// this session, never one that came in by sync.
    pub fn delete_if_blank(&self, uid: String) -> Result<bool, EngineError> {
        self.with(|s| {
            let Ok(id) = s.id(&uid) else { return Ok(false) };
            if !s.lib.is_blank(id) {
                return Ok(false);
            }
            s.lib.remove(id);
            s.save()?;
            Ok(true)
        })
    }

    /// Delete the note and everything under it.
    pub fn delete(&self, uid: String) -> Result<(), EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            s.lib.remove(id);
            s.save()
        })
    }

    /// Move the note under `parent_uid` (`None`: the top level), before
    /// `before_uid` (`None`: last).
    pub fn move_note(&self, uid: String, parent_uid: Option<String>, before_uid: Option<String>) -> Result<(), EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let parent = parent_uid.as_deref().map(|p| s.id(p)).transpose()?;
            let siblings: Vec<DocId> = match parent {
                Some(p) => s.lib.children(p),
                None => s.lib.roots(),
            }
            .iter()
            .copied()
            .filter(|&d| d != id)
            .collect();
            let before = before_uid.as_deref().map(|b| s.id(b)).transpose()?;
            let at = before.and_then(|b| siblings.iter().position(|&d| d == b)).unwrap_or(siblings.len());
            let was_parent = s.lib.parent(id);
            let was_at = match was_parent {
                Some(p) => s.lib.children(p),
                None => s.lib.roots(),
            }
            .iter()
            .position(|&d| d == id)
            .unwrap_or(0);
            if !s.lib.move_doc(id, parent, at) {
                return Err(EngineError::Other { message: "a note can't go inside itself".into() });
            }
            // An ordinary move: it writes no AI lock (his "A", 2026-12-23,
            // moves-write-no-locks.md). What the AI may read follows the
            // note's place (`ai_marks::Levels::of`); its own marks stay.
            // If the save fails, the note goes back where it was in memory.
            let saved = save_changes_in(&s.conn, &mut s.lib, learning_skills_store::now());
            if let Err(e) = saved {
                s.lib.move_doc(id, was_parent, was_at);
                return Err(e.into());
            }
            Ok(s.refresh_ids()?)
        })
    }

    /// The blocks of other notes that link to note `uid` (by slug, or by
    /// title in old `[[Title]]` text), by note title.
    pub fn backlinks(&self, uid: String) -> Result<Vec<Backlink>, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            Ok(learning_skills_core::links::backlinks(&s.lib, id)
                .into_iter()
                .map(|b| Backlink { uid: s.uid(b.doc), title: b.title, block_id: b.block.0, line: b.line })
                .collect())
        })
    }

    /// The note a link's target means: its slug, else a title as written
    /// (case ignored). Its uid; `None` if there's no such note.
    pub fn resolve(&self, target: String) -> Result<Option<String>, EngineError> {
        capped("link", &target, caps::TITLE)?;
        self.with(|s| Ok(learning_skills_core::links::resolve(&s.lib, &target).map(|id| s.uid(id))))
    }

    /// A setting of this device's own (the last hub address that worked,
    /// say): kept in its database, never synced. `None` if unset.
    pub fn device_setting(&self, key: String) -> Result<Option<String>, EngineError> {
        self.with(|s| Ok(learning_skills_store::read_meta_in(&s.conn, &device_key(&key))))
    }

    pub fn set_device_setting(&self, key: String, value: String) -> Result<(), EngineError> {
        self.with(|s| Ok(write_meta_in(&s.conn, &device_key(&key), &value)?))
    }

    /// Notes whose title or text has every word of `query`, best first.
    pub fn search(&self, query: String) -> Result<Vec<NoteRow>, EngineError> {
        capped("search", &query, caps::TITLE)?;
        self.with(|s| {
            let State { lib, search, .. } = &mut *s;
            let hits = run_search(lib, search, &query, 60);
            Ok(hits.into_iter().map(|h| s.row(h.id, 0)).collect())
        })
    }

    /// `search`'s notes, in its order, with each one's path and the line
    /// that matched.
    pub fn search_hits(&self, query: String) -> Result<Vec<SearchHit>, EngineError> {
        capped("search", &query, caps::TITLE)?;
        self.with(|s| {
            let State { lib, search, .. } = &mut *s;
            let hits = run_search(lib, search, &query, 60);
            Ok(hits
                .into_iter()
                .map(|h| {
                    // Core's path ends at a top-level note's own title (the
                    // Mac's ⌘K shows it so); the phone's rows show the title
                    // already, so the path is the parents only.
                    let path = if s.lib.parent(h.id).is_some() { h.path } else { String::new() };
                    SearchHit { uid: s.uid(h.id), title: h.title, path, snippet: h.snippet }
                })
                .collect())
        })
    }

    /// The note edited last (here or by a sync), for opening at launch;
    /// `None` with no notes. Newest created first on a tie (`modified_at`
    /// is in seconds).
    pub fn most_recent_note(&self) -> Result<Option<String>, EngineError> {
        self.with(|s| {
            let mut q = s.conn.prepare("SELECT id FROM cards ORDER BY modified_at DESC, created_at DESC, id DESC")?;
            let ids = q.query_map([], |r| r.get::<_, i64>(0))?;
            for id in ids {
                let id = DocId(id? as u64);
                if s.lib.contains(id) {
                    let uid = s.uid(id);
                    if !uid.is_empty() {
                        return Ok(Some(uid));
                    }
                }
            }
            Ok(None)
        })
    }

    /// What's waiting to sync ("3 changes will sync when you're home").
    pub fn pending(&self) -> Result<Pending, EngineError> {
        self.with(|s| {
            let (count, oldest): (i64, Option<i64>) =
                s.conn.query_row("SELECT count(*), min(created_at) FROM pending_changes", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let now = learning_skills_store::now();
            Ok(Pending { count: count as u32, oldest_age_secs: oldest.map(|t| (now - t).max(0) as u64) })
        })
    }

    /// Whether this library was paired (its changes are recorded for sync).
    pub fn is_paired(&self) -> Result<bool, EngineError> {
        self.with(|s| Ok(log::enabled(&s.conn)))
    }

    /// Check a hub found on the network.
    pub fn hello(&self, host: String, port: u16) -> Result<HubInfo, EngineError> {
        capped("address", &host, caps::ADDRESS)?;
        guard(|| {
            let h = learning_skills_net::hello(&format!("{host}:{port}"))?;
            Ok(HubInfo { hub_id: h.hub_id, name: h.name, protocol: h.protocol })
        })
    }

    /// Pair with the code the Mac shows. Keep the token (in the Keychain)
    /// and pass it to `sync_once`.
    /// The request to the Mac is made with the engine released, so the
    /// notes stay usable while it waits.
    pub fn pair(&self, host: String, port: u16, code: String) -> Result<PairResult, EngineError> {
        capped("address", &host, caps::ADDRESS)?;
        capped("code", &code, caps::CODE)?;
        let (device_id, device_name) = self.with(|s| Ok((log::device_id(&s.conn), log::device_name(&s.conn))))?;
        let addr = format!("{host}:{port}");
        let p = guard(|| {
            learning_skills_net::pair(&addr, &code, &device_id, &device_name).map_err(|e| match e {
                TransportError::Unauthorized => EngineError::Other { message: WRONG_CODE.into() },
                e => e.into(),
            })
        })?;
        // This library is the Mac's: its changes are recorded from now. A
        // fresh pairing over plain HTTP, as the Mac takes it (its
        // re-pair trigger): an older pairing's pin, TLS port and pending
        // token go, or a new Mac or new keys would be "MacKeyChanged" on
        // every sync. It upgrades to TLS again from here (§5).
        self.with(|s| {
            log::enable_sync(&s.conn, Some(&p.library_id))?;
            // Another hub than before (a new Mac): read from its start,
            // and what it lacks goes to it (hub-went-back.md).
            learning_skills_sync::paired_with(&s.conn, &p.hub_id)?;
            for key in [META_HUB_PIN, META_HUB_TLS_PORT] {
                s.conn.execute("DELETE FROM meta WHERE key = ?", [key])?;
            }
            write_meta_in(&s.conn, META_HUB_NEXT_TOKEN, "")?;
            Ok(())
        })?;
        Ok(PairResult { token: p.token, hub_id: p.hub_id })
    }

    /// Read a scanned or pasted pairing code, without the network.
    pub fn pairing_link_info(&self, link: String) -> Result<PairLinkInfo, EngineError> {
        let now = unix_now();
        let l = learning_skills_net::PairLink::parse(&link, now).map_err(link_error)?;
        let seconds_left = l.seconds_left(now);
        Ok(PairLinkInfo { hub_id: l.hub_id, hub_name: l.name, seconds_left })
    }

    /// Pair with a code from the Mac (its QR code, or the link pasted):
    /// over TLS pinned to the Mac's key in the code, before anything is
    /// sent; then the key is pinned here for every sync. The network runs
    /// with the engine released.
    pub fn pair_with_link(&self, link: String) -> Result<PairLinkResult, EngineError> {
        let l = learning_skills_net::PairLink::parse(&link, unix_now()).map_err(link_error)?;
        let (device_id, device_name) = self.with(|s| Ok((log::device_id(&s.conn), log::device_name(&s.conn))))?;
        let p = guard(|| {
            learning_skills_net::pair_with_link(&l, &device_id, &device_name).map_err(|e| match e {
                TransportError::Unauthorized => EngineError::CodeExpired,
                e => e.into(),
            })
        })?;
        self.with(|s| {
            log::enable_sync(&s.conn, Some(&p.library_id))?;
            learning_skills_sync::paired_with(&s.conn, &p.hub_id)?;
            write_meta_in(&s.conn, META_HUB_PIN, &l.pin.to_text())?;
            write_meta_in(&s.conn, META_HUB_TLS_PORT, &l.port.to_string())?;
            // A new pairing: no upgrade's token pending any more.
            write_meta_in(&s.conn, META_HUB_NEXT_TOKEN, "")?;
            Ok(())
        })?;
        Ok(PairLinkResult { token: p.token, hub_id: p.hub_id, hub_name: l.name, host: l.host, port: l.port })
    }

    /// A picture (from the camera or the photo library, already JPEG or
    /// PNG) added to note `uid` right after block `after_block` (at the
    /// end when `None` or not found): stored in the assets folder, waiting
    /// to upload. The new block's id.
    pub fn add_picture(&self, uid: String, after_block: Option<u64>, bytes: Vec<u8>, ext: String, name: Option<String>) -> Result<u64, EngineError> {
        capped("picture's type", &ext, caps::EXT)?;
        capped("picture's name", name.as_deref().unwrap_or_default(), caps::TITLE)?;
        self.with(|s| {
            let id = s.id(&uid)?;
            let src = learning_skills_store::assets::add(&s.conn, &bytes, &ext, name.as_deref())
                .map_err(|e| EngineError::Other { message: format!("can't add the picture: {e}") })?;
            let block = Block::new(BlockId(random_block_id()), BlockKind::Image { src, alt: None, width: None });
            let block_id = block.id.0;
            let doc = s.lib.get_mut(id).ok_or(EngineError::NotFound)?;
            if let Some(rest) = insert_after(&mut doc.blocks, after_block, block) {
                doc.blocks.push(rest);
            }
            doc.modified_at = learning_skills_store::now();
            s.lib.mark_dirty(id);
            s.save()?;
            Ok(block_id)
        })
    }

    /// Pictures on the way and waiting to upload, for Settings.
    /// The pictures that couldn't sync, with the note each is in: names
    /// and reasons only.
    pub fn picture_failures(&self) -> Result<Vec<PictureFailure>, EngineError> {
        let failed: Vec<(String, String)> = self.picture_failures.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(n, r)| (n.clone(), r.clone())).collect();
        if failed.is_empty() {
            return Ok(Vec::new());
        }
        self.with(|s| {
            // Which note shows each, in tree order (the first one found).
            let mut found: std::collections::HashMap<String, DocId> = std::collections::HashMap::new();
            fn walk(s: &State, ids: &[DocId], found: &mut std::collections::HashMap<String, DocId>) {
                for &id in ids {
                    if let Some(d) = s.lib.get(id) {
                        for r in learning_skills_store::assets::refs(&d.blocks) {
                            found.entry(r).or_insert(id);
                        }
                    }
                    walk(s, s.lib.children(id), found);
                }
            }
            walk(s, s.lib.roots(), &mut found);
            Ok(failed
                .into_iter()
                .map(|(name, reason)| {
                    // A drawing (`x.svg.png`) is shown by its SVG's note.
                    let id = found.get(&name).or_else(|| name.strip_suffix(".png").and_then(|svg| found.get(svg))).copied();
                    PictureFailure {
                        note_uid: id.map(|id| s.uid(id)),
                        note_title: id.and_then(|id| s.lib.get(id)).map(|d| d.title.text.trim().to_string()),
                        name,
                        reason,
                    }
                })
                .collect())
        })
    }

    /// Tests only (`test-files`): a File block for `bytes`, shown as
    /// `name`, after block `after_block` (`None`: at the end), its file
    /// checked and kept as a file from the Mac's importer is. Its id.
    #[cfg(feature = "test-files")]
    pub fn add_file_for_tests(&self, uid: String, after_block: Option<u64>, bytes: Vec<u8>, name: String) -> Result<u64, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let path = learning_skills_store::files::add(&s.conn, &bytes, &name).map_err(|message| EngineError::Other { message })?;
            let block = Block::new(BlockId(random_block_id()), BlockKind::File { path, name });
            let block_id = block.id.0;
            let doc = s.lib.get_mut(id).ok_or(EngineError::NotFound)?;
            let at = after_block.and_then(|a| doc.blocks.iter().position(|b| b.id.0 == a)).map_or(doc.blocks.len(), |i| i + 1);
            doc.blocks.insert(at, block);
            s.lib.mark_dirty(id);
            s.save()?;
            Ok(block_id)
        })
    }

    /// Each File block of note `uid`, in order: what it is, and whether
    /// it's here or why it hasn't come (file-sync.md, step 6).
    pub fn file_states(&self, uid: String) -> Result<Vec<FileState>, EngineError> {
        use learning_skills_store::files;
        fn walk<'a>(blocks: &'a [Block], out: &mut Vec<(u64, &'a str, &'a str)>) {
            for b in blocks {
                if let BlockKind::File { path, name } = &b.kind {
                    out.push((b.id.0, path, name));
                }
                walk(&b.children, out);
            }
        }
        let failed: std::collections::BTreeSet<String> = self.picture_failures.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
        let (off_wifi, files_wait) = (self.off_wifi.load(std::sync::atomic::Ordering::Relaxed), self.files_wait.load(std::sync::atomic::Ordering::Relaxed));
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            let mut blocks = Vec::new();
            walk(&doc.blocks, &mut blocks);
            let mut out = Vec::with_capacity(blocks.len());
            for (block_id, bare, shown) in blocks {
                let wire = format!("{}{bare}", files::WIRE_PREFIX);
                let here = files::arrived(&s.conn, bare).then(|| files::path_in(&s.assets, bare)).flatten();
                let (state, kind, size_bytes, path) = match here {
                    Some(p) => {
                        let mut head = [0u8; 4096];
                        let n = std::fs::File::open(&p).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
                        let size = std::fs::metadata(&p).ok().map(|m| m.len());
                        (FileStateKind::OnThisDevice, kind_of_content(bare, files::sniff(&head[..n])), size, Some(p.to_string_lossy().into_owned()))
                    }
                    None => {
                        let state = if failed.contains(&wire) {
                            FileStateKind::Damaged
                        } else if files_wait {
                            FileStateKind::MacNeedsUpdate
                        } else if off_wifi {
                            FileStateKind::WaitingForWifi
                        } else {
                            FileStateKind::OnYourMac
                        };
                        let size = learning_skills_store::assets::get(&s.conn, &wire)?.and_then(|a| a.size).and_then(|n| u64::try_from(n).ok());
                        (state, kind_of_name(bare), size, None)
                    }
                };
                out.push(FileState { block_id, name: shown.to_string(), kind, size_bytes, state, path });
            }
            Ok(out)
        })
    }

    pub fn asset_status(&self) -> Result<AssetStatus, EngineError> {
        self.with(|s| {
            let (missing, waiting_to_upload) = learning_skills_store::assets::status(&s.conn)?;
            Ok(AssetStatus { missing, waiting_to_upload })
        })
    }

    /// One round with the Mac: push what changed here, pull and apply
    /// what changed there; then the pictures: up always, down only
    /// `on_wifi`, SVGs drawn `svg_width` pixels wide (twice the screen's).
    /// The pictures' part doesn't hold the engine (the notes stay usable
    /// while a big photo moves). The listener hears what changed.
    /// Once the Mac's key is pinned here, only over TLS to it, on the
    /// stored TLS port: never plain HTTP again, and another key stops the
    /// round before anything is sent.
    pub fn sync_once(&self, host: String, port: u16, token: String, on_wifi: bool, svg_width: u32) -> Result<SyncReport, EngineError> {
        capped("address", &host, caps::ADDRESS)?;
        capped("token", &token, caps::TOKEN)?;
        let pinned = self.with(|s| hub_pin(&s.conn))?;
        let t = match pinned {
            Some((pin, tls_port)) => HttpTransport::pinned(&format!("{host}:{tls_port}"), &token, &pin),
            None => HttpTransport::new(&format!("{host}:{port}"), &token),
        };
        let report = match self.sync_via(&t, on_wifi, svg_width) {
            // Pinned, and the TLS port doesn't answer: ask the hello (it
            // carries no token, and nothing else goes over HTTP; the
            // engine isn't held). No TLS there: say so. TLS on another
            // port (the Mac restarted and its port was taken): one more
            // round, pinned to the same key, so another key there gets
            // nothing, not even the token; the port is kept only once that
            // round has worked. Once per sync, whatever the hello says.
            Err(EngineError::Offline) if pinned.is_some() => {
                let Some((pin, stored)) = pinned else { return Err(EngineError::Offline) };
                let moved = match learning_skills_net::hello(&format!("{host}:{port}")).map(|h| h.tls_port) {
                    Ok(None) => return Err(EngineError::MacNotEncrypting),
                    Ok(Some(p)) if p != stored => p,
                    _ => return Err(EngineError::Offline),
                };
                let report = self.sync_via(&HttpTransport::pinned(&format!("{host}:{moved}"), &token, &pin), on_wifi, svg_width)?;
                self.with(|s| Ok(write_meta_in(&s.conn, META_HUB_TLS_PORT, &moved.to_string())?))?;
                report
            }
            r => r?,
        };
        // The upgrade's new token, used: the hub has dropped the old one.
        let used = learning_skills_net::token_hash(&token);
        self.with(|s| {
            if learning_skills_store::read_meta_in(&s.conn, META_HUB_NEXT_TOKEN).as_deref() == Some(used.as_str()) {
                write_meta_in(&s.conn, META_HUB_NEXT_TOKEN, "")?;
            }
            Ok(())
        })?;
        Ok(report)
    }

    /// Move a device paired over HTTP to TLS, with no code (hub-tls.md
    /// §5): the Mac's key confirmed by a proof only the paired hub can make,
    /// then pinned, and a new token. `Some(token)`: keep it (in place of
    /// the old one, in the Keychain) and sync with it; the old one works
    /// over TLS until the new one is first used. `None`: nothing to do
    /// (already upgraded, or the Mac has no TLS yet). Call it before
    /// syncing; the network runs with the engine released.
    ///
    /// If the app lost the new token (it quit before saving it), it calls
    /// this again with the old one and gets another: the one it lost never
    /// works.
    pub fn upgrade_to_tls(&self, host: String, port: u16, token: String) -> Result<Option<String>, EngineError> {
        capped("address", &host, caps::ADDRESS)?;
        capped("token", &token, caps::TOKEN)?;
        let (pinned, pending, device_id) = self.with(|s| {
            let pending = learning_skills_store::read_meta_in(&s.conn, META_HUB_NEXT_TOKEN).filter(|h| !h.is_empty());
            Ok((hub_pin(&s.conn)?, pending, log::device_id(&s.conn)))
        })?;
        let given = learning_skills_net::token_hash(&token);
        let new = match (pinned, pending) {
            (None, _) => {
                let Some(up) = guard(|| Ok(learning_skills_net::upgrade(&host, port, &token, &device_id)?))? else { return Ok(None) };
                self.with(|s| {
                    write_meta_in(&s.conn, META_HUB_PIN, &up.pin.to_text())?;
                    write_meta_in(&s.conn, META_HUB_TLS_PORT, &up.tls_port.to_string())?;
                    Ok(())
                })?;
                up.token
            }
            // Still the old token: the new one was lost. Another, pinned.
            (Some((pin, tls_port)), Some(pending)) if pending != given => guard(|| Ok(learning_skills_net::rotate(&host, tls_port, &token, &pin)?))?,
            _ => return Ok(None),
        };
        self.with(|s| Ok(write_meta_in(&s.conn, META_HUB_NEXT_TOKEN, &learning_skills_net::token_hash(&new))?))?;
        Ok(Some(new))
    }

    /// Whether this device holds the Mac's key: it syncs only over TLS
    /// to that key. A damaged record of it is an error, not `false`.
    pub fn hub_pinned(&self) -> Result<bool, EngineError> {
        self.with(|s| Ok(hub_pin(&s.conn)?.is_some()))
    }
}

/// Where the Mac's key and TLS port are kept, beside the sync state.
/// Swift's and Lua's settings go under `device.`, so they can't reach them.
const META_HUB_PIN: &str = "hub.pin";
const META_HUB_TLS_PORT: &str = "hub.tls_port";
/// While an upgrade's new token hasn't been used yet: its hash (never the
/// token). Empty when there's none.
const META_HUB_NEXT_TOKEN: &str = "hub.next_token_hash";

/// The pinned key and TLS port, if any. A stored pin or port that doesn't
/// read is an error, not "no pin": a pinned device never falls back to
/// plain HTTP.
fn hub_pin(conn: &rusqlite::Connection) -> Result<Option<(learning_skills_net::Pin, u16)>, EngineError> {
    let (pin, port) = (learning_skills_store::read_meta_in(conn, META_HUB_PIN), learning_skills_store::read_meta_in(conn, META_HUB_TLS_PORT));
    if pin.is_none() && port.is_none() {
        return Ok(None);
    }
    let bad = || EngineError::Other { message: "this device's record of the Mac's key is damaged: pair again".into() };
    let pin = pin.as_deref().and_then(learning_skills_net::Pin::from_text).ok_or_else(bad)?;
    let port = port.and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0).ok_or_else(bad)?;
    Ok(Some((pin, port)))
}

#[cfg(test)]
impl Engine {
    /// Pin the Mac's key and TLS port by hand. Pairing will do it (QR,
    /// hub-tls.md §2); until then only tests can.
    pub(crate) fn pin_hub_for_tests(&self, pin: &learning_skills_net::Pin, tls_port: u16) {
        self.with(|s| {
            write_meta_in(&s.conn, META_HUB_PIN, &pin.to_text())?;
            write_meta_in(&s.conn, META_HUB_TLS_PORT, &tls_port.to_string())?;
            Ok(())
        })
        .unwrap();
    }
}

/// What a round says when it stopped for lack of space, here or on the
/// Mac's own hub (the Mac's app says the same).
pub const DISK_FULL: &str = "Your disk is full, so syncing stopped. Nothing was lost; it goes on once there\u{2019}s space.";

/// The Mac's disk is full: its hub said so (`TransportError::HubDiskFull`).
/// This device's changes are all kept (hub-disk-full.md).
pub const MAC_DISK_FULL: &str = "Your Mac\u{2019}s disk is full, so syncing stopped. Nothing was lost: your changes are kept here, and syncing goes on once the Mac has space.";

#[cfg(test)]
thread_local! {
    /// Tests: the pictures' writes find the disk full.
    pub(crate) static FULL_FOR_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn no_space(_: &std::path::Path, _: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(28))
}

/// Measures one hold of `state` by a sync round, when dropped.
#[cfg(test)]
pub(crate) struct Hold<'a>(&'a Engine, std::time::Instant);

#[cfg(test)]
impl Drop for Hold<'_> {
    fn drop(&mut self) {
        let took = self.1.elapsed();
        if let Ok(mut l) = self.0.longest_hold.lock() {
            *l = (*l).max(took);
        }
    }
}

#[cfg(test)]
impl Engine {
    fn hold(&self) -> Hold<'_> {
        Hold(self, std::time::Instant::now())
    }

    /// The longest a sync round held the engine since the last call.
    pub(crate) fn take_longest_hold(&self) -> std::time::Duration {
        std::mem::take(&mut *self.longest_hold.lock().unwrap())
    }
}

/// The engine's database as a sync round sees it: held step by step,
/// never across a network call.
struct Held<'a>(&'a Engine);

fn poisoned() -> SyncError {
    SyncError::Caller("engine poisoned".into())
}

impl Locked for Held<'_> {
    fn run<R>(&self, f: impl FnOnce(&Connection) -> Result<R, SyncError>) -> Result<R, SyncError> {
        let s = self.0.state.lock().map_err(|_| poisoned())?;
        #[cfg(test)]
        let _hold = self.0.hold();
        f(&s.conn)
    }

    /// A batch applied: the notes in memory become what's stored, before
    /// any edit here can save over it.
    fn run_apply(&self, f: impl FnOnce(&Connection) -> Result<Vec<Event>, SyncError>) -> Result<Vec<Event>, SyncError> {
        let mut s = self.0.state.lock().map_err(|_| poisoned())?;
        #[cfg(test)]
        let _hold = self.0.hold();
        let events = f(&s.conn)?;
        let mut changed: Vec<&str> = Vec::new();
        for e in &events {
            match e {
                Event::BodyFrom { uid, device } => {
                    s.last_editor.insert(uid.clone(), device.clone());
                }
                Event::NotesChanged(uids) => changed.extend(uids.iter().map(String::as_str)),
                Event::Restored { uid } | Event::Conflict { uid, .. } | Event::TitleDropped { uid, .. } => changed.push(uid),
                // Sessions are read from the database each time; a merge's
                // losses come with its note's change (NotesChanged).
                Event::AssetReady { .. }
                | Event::StudyChanged
                | Event::ChatsCut { .. }
                | Event::MergeLost { .. }
                | Event::PlaceDropped { .. }
                | Event::ChatTitleDropped { .. }
                | Event::NotesOpened { .. } => {}
            }
        }
        if !changed.is_empty() {
            // Only the notes the batch changed are read again; the rest
            // keep their blocks (the tree is read whole). Every call here
            // saves before it returns, so normally nothing is unsaved; after
            // a failed save (a full disk) the whole library is read.
            let ids: std::collections::HashSet<DocId> = changed.iter().filter_map(|u| s.id_of.get(*u).copied()).collect();
            let old = std::mem::take(&mut s.lib);
            s.lib = learning_skills_store::read_library_reusing(&s.conn, old, &ids).map_err(SyncError::from)?;
            s.refresh_ids()?;
        }
        Ok(events)
    }
}

impl Engine {
    /// `sync_once` over any transport (a fake hub in tests).
    pub fn sync_via(&self, t: &dyn Transport, on_wifi: bool, svg_width: u32) -> Result<SyncReport, EngineError> {
        self.off_wifi.store(!on_wifi, std::sync::atomic::Ordering::Relaxed);
        let sync_err = |e: SyncError| match e {
            // The Mac's disk, not this device's: before the arm below.
            SyncError::Transport(TransportError::HubDiskFull(_)) => EngineError::Other { message: MAC_DISK_FULL.into() },
            e if learning_skills_sync::is_disk_full(&e) => EngineError::Other { message: DISK_FULL.into() },
            SyncError::Transport(t) => EngineError::from(t),
            // The Swift API's error for "update this app".
            SyncError::UpdateNeeded(_) => EngineError::UpgradeRequired,
            e => EngineError::Other { message: e.to_string() },
        };
        let _round = guard(|| self.syncing.lock().map_err(|_| EngineError::Other { message: "engine poisoned".into() }))?;
        // The notes: the engine held only between network calls, so
        // edits made meanwhile save at once (and go next round).
        let r = guard(|| sync_notes_locked(&Held(self), t).map_err(sync_err))?;
        let too_big = r.too_big.clone();
        let dropped = titles_dropped(&r.events);
        let (started_over, notes_sent_back) = (r.started_over.is_some(), r.restated as u32);
        let mut changed = Vec::new();
        let mut conflicts = Vec::new();
        for e in r.events {
            match e {
                Event::NotesChanged(uids) => changed.extend(uids),
                // Also reported (`titles_dropped`), and a changed note.
                Event::Restored { uid } | Event::TitleDropped { uid, .. } => changed.push(uid),
                Event::Conflict { uid, block, .. } => conflicts.push((uid, block as u64)),
                // The phone shows a merge's losses later (losses-said.md).
                Event::AssetReady { .. }
                | Event::BodyFrom { .. }
                | Event::StudyChanged
                | Event::ChatsCut { .. }
                | Event::MergeLost { .. }
                | Event::PlaceDropped { .. }
                | Event::ChatTitleDropped { .. }
                | Event::NotesOpened { .. } => {}
            }
        }
        let notes: std::collections::BTreeSet<&String> = conflicts.iter().map(|c| &c.0).collect();
        let mut report = SyncReport {
            pushed: r.pushed as u32,
            pulled: r.pulled as u32,
            conflicts: notes.len() as u32,
            pictures_up: 0,
            pictures_down: 0,
            pictures_failed: 0,
            titles_dropped: dropped,
            started_over,
            notes_sent_back,
            files_wait: false,
            chats_refused: r.chats_refused as u32,
            ai_access_refused: r.ai_access_refused as u32,
        };
        // The open note's pictures first.
        let (db_path, first) = self.with(|s| {
            let first = s
                .open_note
                .as_ref()
                .and_then(|u| s.id(u).ok())
                .and_then(|id| s.lib.get(id))
                .map(|d| learning_skills_store::assets::refs(&d.blocks))
                .unwrap_or_default();
            Ok((s.db_path.clone(), first))
        })?;
        // Outside the lock: a listener may call back in.
        let listener = self.listener.lock().ok().and_then(|l| l.clone());
        if let Some(l) = &listener {
            if !changed.is_empty() {
                changed.sort();
                changed.dedup();
                l.on_notes_changed(changed);
            }
            for (uid, block) in conflicts {
                l.on_conflict(uid, block);
            }
        }
        // The pictures, on a connection of their own.
        let files = guard(|| {
            let conn = Connection::open(&db_path)?;
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            // The hub is asked whether it takes recordings only when one
            // waits; a hub that can't say is taken for one that doesn't.
            let recordings = learning_skills_sync::files::recordings_waiting(&conn)? && t.takes_recordings().unwrap_or(false);
            // The same for File blocks' files (`"files": 1`).
            let files = learning_skills_sync::files::files_waiting(&conn)? && t.takes_files().unwrap_or(false);
            let o = FileOptions { pull: on_wifi, svg_width: svg_width.clamp(200, 4096), first, recordings, files, ..FileOptions::default() };
            #[cfg(test)]
            let o = FileOptions { write_file: if FULL_FOR_TESTS.with(|f| f.get()) { no_space } else { o.write_file }, ..o };
            sync_files(&conn, t, &o).map_err(sync_err)
        })?;
        report.pictures_up = files.pushed as u32;
        report.files_wait = files.files_wait;
        self.files_wait.store(files.files_wait, std::sync::atomic::Ordering::Relaxed);
        report.pictures_down = files.ready.len() as u32;
        report.pictures_failed = {
            let mut f = self.picture_failures.lock().unwrap_or_else(|e| e.into_inner());
            for name in files.uploaded.iter().chain(&files.ready) {
                f.remove(name);
            }
            for (name, problem) in files.failed {
                f.insert(name, picture_reason(&problem));
            }
            f.len() as u32
        };
        if let Some(l) = &listener {
            for name in files.ready {
                l.on_asset_ready(name);
            }
        }
        // No space for a picture: the notes went, the pictures wait.
        if files.disk_full {
            return Err(EngineError::Other { message: DISK_FULL.into() });
        }
        // No space on the Mac for a picture: the same, in its words.
        if matches!(files.stopped, Some(TransportError::HubDiskFull(_))) {
            return Err(EngineError::Other { message: MAC_DISK_FULL.into() });
        }
        // A note too big for the hub: everything else synced, and this
        // says which note waits (by its title).
        if let Some(uid) = too_big.first() {
            let title = self.with(|s| Ok(s.id(uid).ok().and_then(|id| s.lib.get(id)).map(|d| d.title.text.trim().to_string())))?;
            let title = title.filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled".into());
            return Err(EngineError::TooBig { title });
        }
        Ok(report)
    }
}

/// Put `block` right after the block `after` (found at any depth); given
/// back if there's no such block (or `after` is `None`).
fn insert_after(blocks: &mut Vec<Block>, after: Option<u64>, block: Block) -> Option<Block> {
    let Some(after) = after else { return Some(block) };
    if let Some(i) = blocks.iter().position(|b| b.id.0 == after) {
        let mut block = block;
        block.depth = blocks[i].depth;
        blocks.insert(i + 1, block);
        return None;
    }
    let mut block = block;
    for b in blocks.iter_mut() {
        // Given back: not under this block, try the next.
        block = insert_after(&mut b.children, Some(after), block)?;
    }
    Some(block)
}

/// The file to show for picture `src`: for an SVG, the PNG drawn for this
/// phone next to it; else the file, once it's here.
fn local_path(assets: &std::path::Path, src: &str) -> Option<String> {
    use learning_skills_store::assets::{is_svg_ext, path_in};
    let ext = src.rsplit_once('.').map_or("", |(_, e)| e);
    let shown = if is_svg_ext(ext) { learning_skills_sync::files::svg_png_name(src) } else { src.to_string() };
    path_in(assets, &shown).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

/// The body as Markdown: the note without its title.
/// Each picture's `src` that `f` gives a new one for, nested ones too.
fn map_images(blocks: &mut [Block], f: &mut dyn FnMut(&str) -> Option<String>) {
    for b in blocks {
        if let BlockKind::Image { src, .. } = &mut b.kind
            && let Some(new) = f(src)
        {
            *src = new;
        }
        map_images(&mut b.children, f);
    }
}

pub fn body_markdown(doc: &Document) -> String {
    let mut d = doc.clone();
    d.title = RichText::default();
    to_markdown(&d)
}

/// A file's kind by what's in it; an ISO media file by its name too
/// (M4A is sound, MP4 and MOV are films).
fn kind_of_content(name: &str, c: learning_skills_store::files::Content) -> FileKind {
    use learning_skills_store::files::Content;
    match c {
        Content::Pdf => FileKind::Pdf,
        Content::Media if name.to_ascii_lowercase().ends_with(".m4a") => FileKind::Audio,
        Content::Media => FileKind::Video,
        Content::Ogg => FileKind::Audio,
        Content::Text => FileKind::Text,
        Content::Picture | Content::Other => FileKind::Other,
    }
}

/// A file's kind by its name, until it's here.
fn kind_of_name(name: &str) -> FileKind {
    match learning_skills_store::files::kind_word(name) {
        "PDF" => FileKind::Pdf,
        "Video" => FileKind::Video,
        "Audio" => FileKind::Audio,
        "Text" | "Code" => FileKind::Text,
        _ => FileKind::Other,
    }
}

fn view_blocks(blocks: &[Block], assets: &std::path::Path, off_wifi: bool) -> Vec<BlockView> {
    let mut out = Vec::new();
    // Recordings are kept in `audio/`, beside `assets/`.
    let audio = assets.parent().map(|p| p.join("audio")).unwrap_or_default();
    let waiting = if off_wifi { RECORDING_WAITS_FOR_WIFI } else { RECORDING_ON_THE_WAY };
    let walk_with = (assets, audio.as_path(), waiting);
    fn walk(blocks: &[Block], nest: u32, w: (&std::path::Path, &std::path::Path, &str), out: &mut Vec<BlockView>) {
        let (assets, audio, waiting) = w;
        let numbers = ordered_numbers(blocks);
        for (b, n) in blocks.iter().zip(numbers) {
            let kind = match &b.kind {
                BlockKind::Text => BlockKindView::Paragraph,
                BlockKind::Heading { level } => BlockKindView::Heading { level: *level },
                BlockKind::Bullet => BlockKindView::Bullet,
                BlockKind::Ordered => BlockKindView::Ordered { number: n.unwrap_or(1) },
                BlockKind::Todo { done } => BlockKindView::Todo { done: *done },
                BlockKind::Quote => BlockKindView::Quote,
                BlockKind::Callout => BlockKindView::Callout,
                BlockKind::Code { lang } => BlockKindView::Code { lang: lang.clone() },
                BlockKind::Image { src, alt, width } => {
                    BlockKindView::Image { src: src.clone(), alt: alt.clone(), width: *width, local_path: local_path(assets, src) }
                }
                BlockKind::Divider => BlockKindView::Divider,
                BlockKind::Table(_) => BlockKindView::Table,
                BlockKind::File { name, .. } => BlockKindView::Other { label: format!("File: {name}") },
                // Its name, as on the Mac (core's `clip_shown`, without the
                // file's date); its file, by its name only (an older Mac's
                // absolute path is never opened), once it's in `audio/`.
                BlockKind::Audio { src, duration_s } => {
                    let file = learning_skills_store::audio::resolve(audio, src).map(|p| p.to_string_lossy().into_owned());
                    let waiting = file.is_none().then(|| waiting.to_string());
                    BlockKindView::Recording { name: learning_skills_core::clip_shown(b, None, 0), duration_s: *duration_s, file, waiting }
                }
                BlockKind::Columns => BlockKindView::Other { label: "Columns".into() },
            };
            let runs = match &b.kind {
                BlockKind::Table(t) => {
                    let text = t
                        .rows
                        .iter()
                        .map(|r| r.iter().map(|c| c.text.text.as_str()).collect::<Vec<_>>().join("\t"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    vec![Run { text, bold: false, italic: false, code: false, strike: false, link: None, web: false }]
                }
                _ => shown_runs(&b.text),
            };
            out.push(BlockView { id: b.id.0, kind, depth: nest + b.depth as u32, runs, editable: blocks::shown_editable(b) });
            walk(&b.children, nest + 1, w, out);
        }
    }
    walk(blocks, 0, walk_with, &mut out);
    out
}

fn runs_of(t: &RichText) -> Vec<Run> {
    let mut out = Vec::new();
    let mut at = 0;
    for r in &t.runs {
        let end = (at + r.len).min(t.text.len());
        let text = t.text.get(at..end).unwrap_or_default().to_string();
        at = end;
        if text.is_empty() {
            continue;
        }
        let m = &r.marks;
        out.push(Run { text, bold: m.bold, italic: m.italic, code: m.code, strike: m.strike, link: m.link.clone(), web: false });
    }
    // Text past the runs (or no runs at all): plain.
    if at < t.text.len() {
        out.push(Run { text: t.text[at..].to_string(), bold: false, italic: false, code: false, strike: false, link: None, web: false });
    }
    out
}

/// The runs as shown: `runs_of`, split where a web address written out
/// starts and ends, those pieces marked `web`.
fn shown_runs(t: &RichText) -> Vec<Run> {
    let found = learning_skills_core::links::web_addresses(t);
    let runs = runs_of(t);
    if found.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + 2 * found.len());
    let mut at = 0;
    for r in runs {
        let end = at + r.text.len();
        // Cut points inside this run: each address's start and end.
        let mut cuts: Vec<usize> = found.iter().flat_map(|a| [a.start, a.end]).filter(|&c| c > at && c < end).collect();
        cuts.push(end);
        let mut from = at;
        for to in cuts {
            let web = found.iter().any(|a| a.start <= from && to <= a.end);
            out.push(Run { text: r.text[from - at..to - at].to_string(), web, ..r.clone() });
            from = to;
        }
        at = end;
    }
    out
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod blocks_tests;
#[cfg(test)]
mod split_block_tests;
#[cfg(test)]
mod link_check_tests;
#[cfg(test)]
mod block_edit_tests;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod clock_carry_tests;
#[cfg(test)]
mod link_save_tests;
#[cfg(test)]
#[path = "ai_levels_tests.rs"]
mod ai_levels_tests;
#[cfg(test)]
#[path = "ai_inherit_tests.rs"]
mod ai_inherit_tests;
#[cfg(test)]
#[path = "sync_refused_tests.rs"]
mod sync_refused_tests;

#[cfg(test)]
#[path = "ai_sync_tests.rs"]
mod ai_sync_tests;
#[cfg(test)]
mod library_id_tests;
#[cfg(test)]
mod account_tests;
#[cfg(test)]
mod packs_tests;
#[cfg(test)]
mod drawers_tests;

/// Why a picture couldn't sync, in the words every app shows (never the
/// hub's own text).
pub(crate) fn picture_reason(p: &learning_skills_sync::files::PictureProblem) -> String {
    use learning_skills_sync::files::PictureProblem;
    match p {
        PictureProblem::TooBig { size, limit } => {
            let (mut s, l) = (file_size(*size, 0), file_size(*limit, 0));
            if s == l && size > limit {
                s = file_size(*size, 1);
            }
            format!("Too big: {s}. The limit is {l}.")
        }
        PictureProblem::NotAPicture => "This file isn't a picture.".into(),
        PictureProblem::NotARecording => "This file isn't a recording this app can play.".into(),
        PictureProblem::Changed => "The file changed while it was sending. It will try again.".into(),
        PictureProblem::Damaged => "A picture on this device changed or is damaged, so it wasn't sent.".into(),
        PictureProblem::NotDownloaded(_) => "It couldn't be downloaded. It will try again.".into(),
        PictureProblem::Other(_) => "It couldn't be sent. It will try again.".into(),
    }
}

/// "31 MB", "1.5 MB", "3 KB": binary units, as the limits are set; one
/// decimal under 10 MB, or when two sizes would otherwise read the same.
fn file_size(bytes: u64, decimals: usize) -> String {
    let (v, unit) = if bytes >= 1 << 20 { (bytes as f64 / (1u64 << 20) as f64, "MB") } else { ((bytes as f64 / 1024.0).max(1.0), "KB") };
    let decimals = if unit == "MB" && v < 10.0 { decimals.max(1) } else { decimals };
    let shown = format!("{v:.decimals$}");
    let shown = if decimals == 0 { shown } else { shown.trim_end_matches('0').trim_end_matches('.').to_string() };
    format!("{shown} {unit}")
}
