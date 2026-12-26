//! Editor view. Owns a `Core` and renders its blocks; typing, navigation,
//! selection and clipboard flow through the engine so every change is
//! snapshot-able. Click + caret positions come from a shared `LayoutCache`
//! written by each `text::RichTextElement` during paint.

pub(crate) mod image;
mod block_drag;
pub(crate) use block_drag::BlockDrag;
pub(crate) mod input;
pub(crate) mod render;
mod format_bar;
pub(crate) mod clip_block;
pub(crate) mod tries_block;
mod clip_menu;
mod picture_menu;
mod picture_sizes;
mod reading;
mod alt_text;
mod menu_key;
mod message_menu;
#[cfg(test)]
pub use message_menu::INSERT_NEEDS_NOTE;
mod slash;
pub(crate) mod thumbs;
mod spell;
mod table;
mod voice;
pub mod text;
pub mod wikilink;
pub mod vim;
pub(crate) mod link_preview;
#[cfg(test)]
mod reading_width_tests;
#[cfg(test)]
mod web_pictures_tests;
#[cfg(test)]
mod scroll_estimate_tests;
#[cfg(test)]
mod ai_svg_edit_tests;
#[cfg(test)]
mod vim_scroll_tests;
#[cfg(test)]
mod jk_timeout_tests;
#[cfg(test)]
mod look_tests;
#[cfg(test)]
mod code_block_tests;
#[cfg(test)]
mod empty_hints_tests;
#[cfg(test)]
mod slash_menu_tests;
mod file_block;
mod link_open;
#[cfg(test)]
mod link_open_tests;
#[cfg(test)]
mod file_block_tests;
#[cfg(test)]
mod slash_anywhere_tests;
#[cfg(test)]
mod tooltip_tests;
#[cfg(test)]
mod context_menu_tests;
#[cfg(test)]
mod undo_menu_tests;
#[cfg(test)]
mod link_follow_tests;
#[cfg(test)]
mod paced_scroll_tests;
#[cfg(test)]
mod scroll_after_jump_tests;
#[cfg(test)]
mod picture_menu_tests;
#[cfg(test)]
mod picture_drag_tests;
#[cfg(test)]
mod clip_menu_tests;
#[cfg(test)]
mod alt_text_tests;
#[cfg(test)]
mod web_address_tests;
#[cfg(test)]
mod spell_pause_tests;
#[cfg(test)]
mod picture_size_tests;
#[cfg(test)]
#[path = "picture_memory_tests.rs"]
mod picture_memory_tests;
#[cfg(test)]
#[path = "svg_picture_tests.rs"]
mod svg_picture_tests;
#[cfg(test)]
mod reading_tests;
#[cfg(test)]
mod table_hover_tests;
#[cfg(test)]
mod table_scroll_tests;

pub use spell::TitleSpell;

use crate::design::color;
use crate::design::text_field::{TextField, TextFieldEvent};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::editor::vim::{Mode as VimMode, Typed, VimKey, VimState};
use learning_skills_core::editor::word_at;
use learning_skills_core::{Block, BlockId, BlockKind, Core, Document, Marks, Pos, Sel};

actions!(
    editor,
    [
        Undo, Redo, Copy, Cut, Paste, PastePlain, Find, OpenContextMenu, AskAboutSelection,
        // Keys. Text itself arrives through the input method (`input.rs`).
        Enter, ShiftEnter, Backspace, Delete, DeleteWordBack, DeleteWordForward, DeleteToLineStart, Tab, ShiftTab, MoveLeft, MoveRight, MoveUp, MoveDown, SelectLeft, SelectRight, SelectUp, SelectDown, WordLeft, WordRight, SelectWordLeft, SelectWordRight, LineStart, LineEnd, SelectLineStart, SelectLineEnd, DocStart, DocEnd, SelectToDocStart, SelectToDocEnd, SelectAll, Bold, Italic, Underline, Strike, InlineCode, TurnText, TurnH1, TurnH2, TurnH3, TurnNumbered, TurnBullet, ToggleTodo, Escape, MoveBlockUp, MoveBlockDown,
    ]
);

/// The note's own rows for the right-click, from the app (`Editor::note_menu`).
pub type NoteMenu = std::rc::Rc<dyn Fn(&mut App) -> Vec<AnyElement>>;

/// The keys the editor acts on (one per key action), so `Editor::key`
/// handles them in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Enter,
    ShiftEnter,
    Backspace,
    Delete,
    DeleteWordBack,
    DeleteWordForward,
    DeleteToLineStart,
    Tab,
    ShiftTab,
    Left,
    Right,
    Up,
    Down,
    SelectLeft,
    SelectRight,
    SelectUp,
    SelectDown,
    WordLeft,
    WordRight,
    SelectWordLeft,
    SelectWordRight,
    LineStart,
    LineEnd,
    SelectLineStart,
    SelectLineEnd,
    DocStart,
    DocEnd,
    SelectToDocStart,
    SelectToDocEnd,
    SelectAll,
    Bold,
    Italic,
    Underline,
    Strike,
    InlineCode,
    TurnText,
    TurnH1,
    TurnH2,
    TurnH3,
    TurnNumbered,
    TurnBullet,
    ToggleTodo,
    Escape,
    BlockUp,
    BlockDown,
}

/// How a clicked link opens: here; with ⌘ in a tab in the background (the
/// keys stay where they were); with ⌥ in the pane to the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkOpen {
    Here,
    Background,
    ToTheRight,
}

impl LinkOpen {
    /// From the press's modifiers: ⌥ before ⌘.
    pub fn from_modifiers(m: gpui::Modifiers) -> Self {
        if m.alt {
            LinkOpen::ToTheRight
        } else if m.platform {
            LinkOpen::Background
        } else {
            LinkOpen::Here
        }
    }
}

/// A selection taken for the AI (Ask About Selection): selected cells as a
/// table block, or each selected block's part, marks and all.
#[derive(Clone, Debug, PartialEq)]
pub enum Picked {
    Cells(learning_skills_core::Block),
    /// Each block's whole text and the part selected.
    Text(Vec<(learning_skills_core::RichText, std::ops::Range<usize>)>),
}

/// Events the Editor emits to the Workspace. For now only wiki-link opens;
/// future: cursor-moved, doc-dirty, etc.
#[derive(Clone, Debug)]
pub enum EditorEvent {
    /// A link to a note was clicked: its target (`slug`, `slug#heading`,
    /// `slug#^anchor`, or a title as written in `[[…]]` text), and how it
    /// opens.
    OpenSlug { target: String, how: LinkOpen },
    /// The app's own pack link, valid (`robora://pack/<id>`): Find Packs
    /// at that pack, inside the app (link-schemes.md).
    OpenPack(String),
    /// A link to a YouTube video, in `block`: played in the app's video
    /// window (`video_window`).
    PlayVideo { video: learning_skills_video::Video, block: Option<BlockId> },
    /// A backlink was clicked: that note, at that block.
    /// With ⌘: in a tab in the background.
    OpenBacklink { doc: learning_skills_core::DocId, block: BlockId, background: bool },
    /// The notice's Undo after a delete: bring back the note with this uid.
    UndoDelete(String),
    /// ⌘Z right after an import (`md_import`): delete the notes it made.
    UndoImport(Vec<learning_skills_core::DocId>),
    /// The notice's Undo after a move you made: put it back
    /// (`Workspace::undo_move`).
    UndoMove,
    /// The `[[` popup wants a note's headings and blocks (`set_outline`).
    NeedOutline(learning_skills_core::DocId),
    /// A block of another note was linked to: give it this anchor.
    AnchorBlock { doc: learning_skills_core::DocId, block: BlockId, anchor: String },
    /// "Create note …" in the popup: make it under this note, then put a
    /// link to it over `range` of `block` (`insert_link`).
    CreateLinked { title: String, block: BlockId, range: std::ops::Range<usize> },
    /// Vim's `ctrl-o` / `ctrl-i`: the note before or after in the history.
    History { forward: bool },
    /// Vim's `<space>zc`: a new note under the open one, opened.
    NewChild,
    /// A Vim leader sequence for one of the app's commands: its catalog
    /// id, and its number (`{"n": …}`) for one that takes one.
    Run { id: &'static str, arg: Option<u32> },
    /// Vim's `]n` `[n` `]N` `[N`: a sibling note, opened (`tree_nav`).
    Sibling { forward: bool, edge: bool },
    /// A recording's block was used.
    Audio(render::AudioAction),
    /// "Copy Message" in a reply's or a message's menu: the whole of it,
    /// as the app keeps it.
    CopyMessage,
    /// "Insert into Note" in a finished reply's menu (`insertable`): the
    /// selection's Markdown taken when the menu opened, or `None` for the
    /// whole reply.
    InsertMessage(Option<String>),
    /// "Show Source" or "Hide Source" under an AI reply's drawn SVG (its
    /// hash, `reply_pictures::drawn_hash`).
    SvgSource(String),
    /// A press in the search's preview: open the note, there if it's known.
    PreviewOpen(Option<Pos>),
    /// "Ask About Selection" (⌘L, or the right-click): the selection, with
    /// its links, taken now. The workspace makes the AI's text of it.
    AskAboutSelection(Picked),
    /// Picture files pasted, dropped or picked: the workspace stores them
    /// in the background and puts them in at `place` (`paste_pictures`).
    /// `rev` is this editor's revision then: unchanged when they arrive,
    /// the caret goes after them, as a paste's does.
    StorePictures { paths: Vec<std::path::PathBuf>, place: learning_skills_core::PastePlace, rev: u64 },
    /// A right-click (or Control-click) on a backlink: its menu, at `at`.
    BacklinkMenu { doc: learning_skills_core::DocId, block: BlockId, at: Point<Pixels> },
}

/// The editor's ⌘ and ⌥ keys for Settings › Shortcuts (`shortcuts`), as
/// bound below (a test checks each one, and that none is left out).
pub(crate) const SHOWN_KEYS: &[crate::shortcuts::Shown] = {
    use crate::shortcuts::{Group, Shown};
    &[
    Shown { group: Group::Editor, name: "Undo", keys: &["cmd-z"], action: "editor::Undo", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Redo", keys: &["cmd-shift-z"], action: "editor::Redo", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Cut", keys: &["cmd-x"], action: "editor::Cut", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Copy", keys: &["cmd-c"], action: "editor::Copy", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Paste", keys: &["cmd-v"], action: "editor::Paste", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Paste as plain text", keys: &["cmd-shift-v"], action: "editor::PastePlain", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select all", keys: &["cmd-a"], action: "editor::SelectAll", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Find in the note", keys: &["cmd-f"], action: "editor::Find", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Ask About Selection", keys: &["cmd-l"], action: "editor::AskAboutSelection", context: Some("Editor") },
    Shown { group: Group::Editor, name: "The right-click menu", keys: &["shift-f10"], action: "editor::OpenContextMenu", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Bold", keys: &["cmd-b"], action: "editor::Bold", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Italic", keys: &["cmd-i"], action: "editor::Italic", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Underline", keys: &["cmd-u"], action: "editor::Underline", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Strikethrough", keys: &["cmd-shift-x"], action: "editor::Strike", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Code", keys: &["cmd-e"], action: "editor::InlineCode", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Turn into text", keys: &["cmd-alt-0"], action: "editor::TurnText", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Turn into heading 1", keys: &["cmd-alt-1"], action: "editor::TurnH1", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Turn into heading 2", keys: &["cmd-alt-2"], action: "editor::TurnH2", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Turn into heading 3", keys: &["cmd-alt-3"], action: "editor::TurnH3", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Turn into a numbered list", keys: &["cmd-shift-7", "cmd-&"], action: "editor::TurnNumbered", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Turn into a bullet list", keys: &["cmd-shift-8", "cmd-*"], action: "editor::TurnBullet", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Tick or untick a to-do", keys: &["cmd-enter"], action: "editor::ToggleTodo", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Move the block up", keys: &["alt-up"], action: "editor::MoveBlockUp", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Move the block down", keys: &["alt-down"], action: "editor::MoveBlockDown", context: Some("Editor") },
    Shown { group: Group::Editor, name: "To the note's start", keys: &["cmd-up"], action: "editor::DocStart", context: Some("Editor") },
    Shown { group: Group::Editor, name: "To the note's end", keys: &["cmd-down"], action: "editor::DocEnd", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select to the note's start", keys: &["cmd-shift-up"], action: "editor::SelectToDocStart", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select to the note's end", keys: &["cmd-shift-down"], action: "editor::SelectToDocEnd", context: Some("Editor") },
    Shown { group: Group::Editor, name: "To the line's start", keys: &["cmd-left"], action: "editor::LineStart", context: Some("Editor") },
    Shown { group: Group::Editor, name: "To the line's end", keys: &["cmd-right"], action: "editor::LineEnd", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select to the line's start", keys: &["cmd-shift-left"], action: "editor::SelectLineStart", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select to the line's end", keys: &["cmd-shift-right"], action: "editor::SelectLineEnd", context: Some("Editor") },
    Shown { group: Group::Editor, name: "A word left", keys: &["alt-left"], action: "editor::WordLeft", context: Some("Editor") },
    Shown { group: Group::Editor, name: "A word right", keys: &["alt-right"], action: "editor::WordRight", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select a word left", keys: &["alt-shift-left"], action: "editor::SelectWordLeft", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Select a word right", keys: &["alt-shift-right"], action: "editor::SelectWordRight", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Delete a word back", keys: &["alt-backspace"], action: "editor::DeleteWordBack", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Delete a word forward", keys: &["alt-delete"], action: "editor::DeleteWordForward", context: Some("Editor") },
    Shown { group: Group::Editor, name: "Delete to the line's start", keys: &["cmd-backspace"], action: "editor::DeleteToLineStart", context: Some("Editor") },
    ]
};

pub fn init(cx: &mut App) {
    // Its menus' keys (the right-click menu, a table grip's).
    crate::design::menu::init(cx);
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, Some("Editor")),
        KeyBinding::new("cmd-shift-z", Redo, Some("Editor")),
        KeyBinding::new("cmd-c", Copy, Some("Editor")),
        KeyBinding::new("cmd-x", Cut, Some("Editor")),
        KeyBinding::new("cmd-v", Paste, Some("Editor")),
        KeyBinding::new("cmd-shift-v", PastePlain, Some("Editor")),
        KeyBinding::new("cmd-f", Find, Some("Editor")),
        KeyBinding::new("shift-f10", OpenContextMenu, Some("Editor")),
        KeyBinding::new("cmd-l", AskAboutSelection, Some("Editor")),
    ]);
    // Emacs keys (⌃A ⌃E ⌃B ⌃F ⌃P ⌃N ⌃H ⌃D) as in any macOS text field.
    // ⌘⇧7 / ⌘⇧8 come in as the digit with shift or as the symbol.
    let c = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("shift-enter", ShiftEnter, c),
        KeyBinding::new("cmd-enter", ToggleTodo, c),
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("ctrl-h", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("shift-delete", Delete, c),
        KeyBinding::new("ctrl-d", Delete, c),
        KeyBinding::new("alt-backspace", DeleteWordBack, c),
        KeyBinding::new("alt-delete", DeleteWordForward, c),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", ShiftTab, c),
        KeyBinding::new("left", MoveLeft, c),
        KeyBinding::new("ctrl-b", MoveLeft, c),
        KeyBinding::new("right", MoveRight, c),
        KeyBinding::new("ctrl-f", MoveRight, c),
        KeyBinding::new("up", MoveUp, c),
        KeyBinding::new("ctrl-p", MoveUp, c),
        KeyBinding::new("down", MoveDown, c),
        KeyBinding::new("ctrl-n", MoveDown, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", LineStart, c),
        KeyBinding::new("home", LineStart, c),
        KeyBinding::new("ctrl-a", LineStart, c),
        KeyBinding::new("cmd-right", LineEnd, c),
        KeyBinding::new("end", LineEnd, c),
        KeyBinding::new("ctrl-e", LineEnd, c),
        KeyBinding::new("cmd-shift-left", SelectLineStart, c),
        KeyBinding::new("shift-home", SelectLineStart, c),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, c),
        KeyBinding::new("shift-end", SelectLineEnd, c),
        KeyBinding::new("cmd-up", DocStart, c),
        KeyBinding::new("cmd-down", DocEnd, c),
        KeyBinding::new("cmd-shift-up", SelectToDocStart, c),
        KeyBinding::new("cmd-shift-down", SelectToDocEnd, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-b", Bold, c),
        KeyBinding::new("cmd-i", Italic, c),
        KeyBinding::new("cmd-u", Underline, c),
        KeyBinding::new("cmd-shift-x", Strike, c),
        KeyBinding::new("cmd-e", InlineCode, c),
        KeyBinding::new("cmd-alt-0", TurnText, c),
        KeyBinding::new("cmd-alt-1", TurnH1, c),
        KeyBinding::new("cmd-alt-2", TurnH2, c),
        KeyBinding::new("cmd-alt-3", TurnH3, c),
        KeyBinding::new("cmd-shift-7", TurnNumbered, c),
        KeyBinding::new("cmd-&", TurnNumbered, c),
        KeyBinding::new("cmd-shift-8", TurnBullet, c),
        KeyBinding::new("cmd-*", TurnBullet, c),
        KeyBinding::new("escape", Escape, c),
        KeyBinding::new("alt-up", MoveBlockUp, c),
        KeyBinding::new("alt-down", MoveBlockDown, c),
        // Vim's Esc, also in Insert.
        KeyBinding::new("ctrl-[", Escape, c),
    ]);
    // Outside Vim's Insert: the ⌘ shortcuts (and ⌥↑ ⌥↓) as everywhere,
    // Escape, and Vim's Ctrl keys (`vim::init`). Nothing else is bound, so
    // letters, arrows, Enter and Backspace come to Vim as keys.
    let v = Some(vim::CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, v),
        KeyBinding::new("cmd-shift-z", Redo, v),
        KeyBinding::new("cmd-c", Copy, v),
        KeyBinding::new("cmd-x", Cut, v),
        KeyBinding::new("cmd-v", Paste, v),
        KeyBinding::new("cmd-shift-v", PastePlain, v),
        KeyBinding::new("cmd-f", Find, v),
        // As outside Vim: they were only bound there (his report on 884).
        KeyBinding::new("cmd-l", AskAboutSelection, v),
        KeyBinding::new("shift-f10", OpenContextMenu, v),
        KeyBinding::new("cmd-enter", ToggleTodo, v),
        KeyBinding::new("cmd-up", DocStart, v),
        KeyBinding::new("cmd-down", DocEnd, v),
        KeyBinding::new("cmd-a", SelectAll, v),
        KeyBinding::new("cmd-b", Bold, v),
        KeyBinding::new("cmd-i", Italic, v),
        KeyBinding::new("cmd-u", Underline, v),
        KeyBinding::new("cmd-shift-x", Strike, v),
        KeyBinding::new("cmd-e", InlineCode, v),
        KeyBinding::new("cmd-alt-0", TurnText, v),
        KeyBinding::new("cmd-alt-1", TurnH1, v),
        KeyBinding::new("cmd-alt-2", TurnH2, v),
        KeyBinding::new("cmd-alt-3", TurnH3, v),
        KeyBinding::new("cmd-shift-7", TurnNumbered, v),
        KeyBinding::new("cmd-&", TurnNumbered, v),
        KeyBinding::new("cmd-shift-8", TurnBullet, v),
        KeyBinding::new("cmd-*", TurnBullet, v),
        KeyBinding::new("escape", Escape, v),
        KeyBinding::new("ctrl-[", Escape, v),
        KeyBinding::new("alt-up", MoveBlockUp, v),
        KeyBinding::new("alt-down", MoveBlockDown, v),
    ]);
    vim::init(cx);
}

pub struct Editor {
    pub core: Core,
    pub focus: FocusHandle,
    pub text_cache: text::LayoutCache,
    /// Code blocks' syntax colours, per block (`code_highlights`).
    highlights: std::cell::RefCell<crate::highlight::Cache>,
    pub slash: Option<SlashState>,
    /// Where the open menu's `/` is (its block and byte offset), when it
    /// was opened by typing: its `/query` text runs from there to the
    /// caret, and a pick takes just that out (slash-anywhere.md).
    slash_at: Option<(BlockId, usize)>,
    /// Visual-column anchor for up/down caret moves. Set when the caret
    /// moves vertically, cleared on any horizontal / mouse motion so a
    /// subsequent up/down doesn't drift through wrapped rows.
    pub target_x: Option<f32>,
    /// Find-in-document state. `None` when the find box is closed.
    pub find: Option<FindState>,
    /// When a slash-menu Audio pick happens, this holds the block id so
    /// the Workspace can start a microphone session on the next render.
    pub pending_record: Option<BlockId>,
    /// An import's notes, and the note's revision just after it: ⌘Z while
    /// it's still that revision takes the import back (`md_import`).
    pub(crate) import_undo: Option<(u64, Vec<learning_skills_core::DocId>)>,
    /// The text's colour, if not the page's (`render::Look::text`).
    pub text_color: Option<fn() -> Hsla>,
    /// "Take photo" was picked: the Workspace opens the camera (it needs
    /// the window) and later calls `insert_photo`.
    pub pending_photo: bool,
    /// The block being recorded into now, if it's in this note (the
    /// Workspace says so). Any other one without a file was cut off.
    pub(crate) recording: Option<BlockId>,
    /// How long that one has recorded, and where this note's other
    /// recordings are (`clip`), as this frame draws them.
    pub(crate) recorded_s: f32,
    pub(crate) clips: Vec<(BlockId, crate::clip::ClipView)>,
    /// Which tries are shown (`tries_block`).
    tries: tries_block::Shown,
    /// A recording's bar being held.
    scrub: Option<clip_block::Scrub>,
    /// A recording's name being changed.
    pub(crate) clip_edit: Option<clip_menu::ClipEdit>,
    /// A mouse press being held (and maybe dragged); `None` otherwise.
    pub drag: Option<Drag>,
    /// Tables' widths, sideways scroll and a column edge being dragged.
    tables: table::Tables,
    /// The note's rows, laid out only where they're on screen: the title
    /// (row 0, from `header`), one row a block, and a margin at the foot.
    /// Read-only editors (agent replies) don't use it: they draw every
    /// block, and their panel scrolls them.
    pub list: ListState,
    /// The list's width when its rows last got their estimated heights
    /// (`rehint_rows`).
    hinted_width: Option<Pixels>,
    /// How many backlinks the end row's hint is for (`hint_end_row`).
    end_hinted: Option<usize>,
    /// The blocks as the list last saw them, to tell it which rows changed.
    list_blocks: Vec<Block>,
    /// The note's title row, drawn by the Workspace (row 0).
    pub header: Option<std::rc::Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>>,
    /// The note's own rows at the end of the right-click (the AI lock's),
    /// from the app, which knows which note this editor shows.
    pub note_menu: Option<NoteMenu>,
    /// A key, typing or find moved the caret: after this frame's layout,
    /// scroll so it's in view (the count: tries to bring a block that
    /// isn't laid out on screen first).
    reveal: Option<u8>,
    /// That reveal is for a Vim key in Normal or Visual mode: it keeps
    /// `VIM_SCROLLOFF_LINES` around the cursor, not `REVEAL_MARGIN`.
    reveal_scrolloff: bool,
    /// Vim scrolled by keys: after this frame's layout, the cursor is
    /// brought along.
    vim_scrolled: Option<vim::Scrolled>,
    /// This frame's drawing state, for the list's rows.
    frame: Frame,
    /// The input method's composition in progress (a dead key's accent,
    /// pinyin before it's committed): its block and range, drawn
    /// underlined. Cleared by a commit, `unmark_text`, a press, or any key
    /// that moves the caret.
    pub marked: Option<(BlockId, std::ops::Range<usize>)>,
    /// The caret, when it sits at a wrap point as the end of the row above
    /// (⌘→, or a click past a wrapped row's end) rather than the start of
    /// the row below: same offset, other row. Counts only while the caret
    /// is still there.
    at_row_end: Option<Pos>,
    /// The find box's query field, while it's open, and what listens to it.
    find_field: Option<Entity<TextField>>,
    /// Edit Alt Text…'s card, while it's open.
    pub(crate) alt_edit: Option<alt_text::AltEdit>,
    find_subs: Vec<Subscription>,
    /// Read-only (an agent reply): no caret, and nothing edits it; mouse
    /// selection, ⌘A and ⌘C still work. Compact text, no page margins.
    read_only: bool,
    /// A finished AI reply: its menu offers Insert into Note.
    pub insertable: bool,
    /// A note is open to insert into (the app sets it): otherwise the
    /// item is greyed, `INSERT_NEEDS_NOTE`.
    pub insert_note_open: bool,
    /// What the open menu's insert puts in: the selection's Markdown when
    /// the menu opened, `None` for the whole reply.
    pub(crate) insert_taken: Option<String>,
    /// A note's own editor in a pane (`Workspace::new_editor`), not a
    /// message's, the search's preview or a card's: the frame log reports
    /// only its height.
    pub(crate) note_view: bool,
    /// The note's paced scrolling (`design::pace`), shared with its wheel
    /// listener.
    pacer: std::rc::Rc<std::cell::RefCell<crate::design::pace::Pacer>>,
    /// The list's place just after the pacer last moved it.
    paced_at: Option<ListOffset>,
    /// The search's preview: read-only, but drawn as a note is, through
    /// the list, so only what's on screen is laid out (`inline` is false).
    scrolls: bool,
    /// The search's matched words, marked (`mark_words`).
    marks: std::collections::HashMap<BlockId, Vec<std::ops::Range<usize>>>,
    /// "Full width" in the note's ⋯ menu: rows run the panel's whole
    /// width (less their 32pt sides) instead of `READING_W`.
    pub(crate) full_width: bool,
    /// Where pictures were drawn this frame, and the column's width.
    images: image::Geometry,
    /// The sizes of the note's pictures were asked for (`size_pictures`).
    sizes_asked: bool,
    /// Pictures an edit just put in the note (src, the width it's shown
    /// at): their sizes asked first, and each drawn in the background as
    /// soon as its size is known, before it scrolls into view.
    new_pictures: Vec<(String, Option<f32>)>,
    /// Picture files dragged over the editor: the gap they'd go in (0:
    /// before the first block) and the line showing it, in window
    /// coordinates.
    file_drop: Option<(usize, Bounds<Pixels>)>,
    /// The block whose row the pointer is on: its grip shows.
    grip_row: Option<BlockId>,
    /// A left press on a picture's body, without a modifier, and where:
    /// a drag of the picture starts from it (`block_drag.rs`).
    picture_press: Option<(BlockId, Point<Pixels>)>,
    /// "Drag Blocks to Move Them": grips and picture drags (on unless
    /// turned off in Settings). ⌥↑ and ⌥↓ move blocks either way.
    drag_blocks: bool,
    /// Blocks being dragged by their grip (with what's under each): faded
    /// where they are until let go.
    block_drag: Option<block_drag::Moving>,
    /// Where they'd land: the gap (as `file_drop`) and its line.
    block_drop: Option<(usize, Bounds<Pixels>)>,
    /// A slash-menu Image pick: the file picker opens after the key.
    pending_pick: bool,
    /// A picture's resize handle being dragged.
    resize: Option<image::Resize>,
    /// A code block whose copy button shows its check, and the timer that
    /// puts the copy icon back.
    code_copied: Option<BlockId>,
    code_copied_task: Option<Task<()>>,
    /// A code block's language being changed: the block, its field, and
    /// where the label was clicked (the popover goes under it).
    lang_edit: Option<(BlockId, Entity<TextField>, Point<Pixels>)>,
    /// The bar over a selection (`format_bar`).
    format_bar: format_bar::State,
    lang_subs: Vec<Subscription>,
    /// The link under the pointer: its URL and where to show it.
    link_hover: Option<(String, Point<Pixels>)>,
    /// That link is a note that's there: the preview shows it, so no tip
    /// (`link_tip`).
    link_hover_note: bool,
    /// A short message (a picture that couldn't be added), shown at the
    /// bottom of the view for a few seconds.
    pub(crate) notice: Option<String>,
    /// Clicking the notice opens this note at this block.
    pub(crate) notice_open: Option<(learning_skills_core::DocId, BlockId)>,
    /// What the notice's "Copy details" copies (an error's technical text).
    pub(crate) notice_details: Option<String>,
    /// A refused link's target, behind "Copy" (link-schemes.md).
    pub(crate) notice_copy: Option<String>,
    /// A delete's Undo on the notice: the deleted note's uid.
    pub(crate) notice_undo: Option<String>,
    /// A move's Undo on the notice (note-menu-move-to.md, step 3).
    pub(crate) notice_undo_move: bool,
    /// Changes that couldn't be saved (`save_health`): the words and the
    /// raw error. While set, a "Not saved" mark shows.
    pub(crate) not_saved: Option<(String, String)>,
    /// The notice shown stays until `set_not_saved(None)`; others wait.
    notice_staying: bool,
    /// The notice showing says something was lost (`Notice::loss`).
    notice_loss: bool,
    /// The notice showing is a failed save's words between two losses,
    /// for a while only.
    notice_between: bool,
    /// Notices that came while a delete's Undo had time left: shown in
    /// order once it ends, each for its own time, so a sync round's never
    /// takes the Undo away and none is dropped.
    notice_waiting: std::collections::VecDeque<Notice>,
    notice_task: Option<Task<()>>,
    /// The shown "and n more"'s words, behind its click.
    notice_folded: Vec<String>,
    /// The notice's last moment: it's fading out.
    notice_leaving: bool,
    /// Spell checking: what was found, what waits, the right-click menu.
    spell: spell::SpellState,
    /// The title's marks and layout, shared with the Workspace that draws it.
    pub title_spell: TitleSpell,
    /// The note had the keys when it was last drawn: only then is the
    /// caret part of your place in it (`place`).
    had_focus: bool,
    /// Vim mode (off unless the setting is on): its mode, pending keys,
    /// register and `.`.
    pub vim: VimState,
    /// The `[[` popup, while it's open.
    pub wiki: Option<wikilink::WikiPopup>,
    /// Other notes' headings and blocks, as the popup asked for them.
    outlines: std::collections::HashMap<learning_skills_core::DocId, std::rc::Rc<wikilink::Outline>>,
    /// A note the popup needs the outline of: asked for on the next frame.
    outline_wanted: Option<learning_skills_core::DocId>,
    /// The notes that link here, shown at the foot.
    pub backlinks: Vec<wikilink::Backlink>,
    /// Blocks lit up for a moment, since when and for how long (a link
    /// opened at a block; the AI showing you a passage), and the app's
    /// clock at the last frame of the fade: by the executor's clock, so a
    /// test's is the test's.
    flash: Option<(Vec<BlockId>, std::time::Instant, std::time::Duration, std::time::Instant)>,
    flash_task: Option<Task<()>>,
}

/// What a press selects by, and so what a drag extends by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granularity {
    /// Single press: characters.
    Char,
    /// Double press: whole words.
    Word,
    /// Triple press: whole blocks.
    Block,
}

/// A held mouse press.
#[derive(Clone, Debug)]
pub struct Drag {
    pub granularity: Granularity,
    /// The selection the press made: the word or block a double / triple
    /// press selected stays selected however the drag goes.
    pub origin: Sel,
    /// Where the press was, to tell a click from a drag.
    pub start: Point<Pixels>,
    /// The mouse now (auto-scroll extends to it each frame).
    pub at: Point<Pixels>,
    /// The last auto-scroll step, for its frame time.
    pub scrolled: Option<std::time::Instant>,
    /// A single press on a link: opened on release, unless the mouse moved.
    link: Option<render::LinkHit>,
    /// How a link pressed opens (⌘, ⌥ or neither).
    how: LinkOpen,
    /// The mouse went more than `CLICK_SLOP` from `start`.
    pub moved: bool,
}

/// The widest the note's text runs (the title, each block, the
/// backlinks), centred in the panel: about Notion's 708pt.
pub(crate) const READING_W: f32 = 720.;
/// A row of the note at its widest: the reading width and its 32pt sides.
/// Rows are centred; the list (and its scrollbar) stays full width, so a
/// wheel anywhere over the panel scrolls it.
pub(crate) const ROW_MAX_W: f32 = READING_W + 2. * 32.;

/// The meta key for "Full width" (`"1"` on; off unless set).
pub const FULL_WIDTH_KEY: &str = "editor.full_width";
/// "Drag Blocks to Move Them" (Settings › Editor): "0" when off.
pub const BLOCK_DRAG_KEY: &str = "editor.block_drag";

/// `row` at most `ROW_MAX_W` wide, centred in the list's full width; with
/// `full`, the list's whole width.
pub(crate) fn reading_row(row: gpui::Div, full: bool) -> gpui::Div {
    div().w_full().flex().justify_center().child(row.w_full().when(!full, |r| r.max_w(px(ROW_MAX_W))))
}

/// How far a press may wander and still count as a click (a link opens).
const CLICK_SLOP: f32 = 3.;
/// The band at the scroll area's top and bottom that auto-scrolls a drag.
const SCROLL_EDGE: f32 = 20.;
/// Auto-scroll speed, in points a second.
const SCROLL_SPEED: f32 = 600.;
/// How far beyond the window the list lays rows out (Quiet's value).
const OVERDRAW: f32 = 600.;

/// About how tall block `b`'s row is, at the reading width, from its kind
/// and length: rows not drawn yet count this much, so the note's length
/// (and its scrollbar) is about right before they're drawn.
/// A picture counts with its own shape, in a column `column` points wide,
/// once its size is known.
fn row_estimate(b: &Block, column: f32) -> f32 {
    let (body_size, body_line) = (text::body_size(), text::body_line());
    // A body line holds about this many characters at the reading width.
    let per_line = READING_W / (body_size * 0.5);
    let lines = |chars: usize| (chars as f32 / per_line).ceil().max(1.);
    let pad = 12.;
    match &b.kind {
        BlockKind::Heading { .. } => 48.,
        BlockKind::Divider => 32.,
        BlockKind::Image { src, width, alt } => picture_sizes::row_height(src, *width, alt.as_deref(), column).unwrap_or(picture_sizes::UNKNOWN_ROW),
        BlockKind::Table(t) => t.rows.len() as f32 * 36. + 24.,
        BlockKind::Code { .. } => b.text.text.lines().count().max(1) as f32 * 20. + 32.,
        _ => b.text.text.split('\n').map(|l| lines(l.chars().count())).sum::<f32>() * body_line + pad,
    }
}

/// The step row estimates are rounded to: rows in the same step share
/// one height hint (see `hint_rows`).
const HINT_STEP: f32 = 20.;

/// A block's height hint: its estimate, to the nearest `HINT_STEP`.
pub(crate) fn row_hint_of(b: &Block, column: f32) -> f32 {
    ((row_estimate(b, column) / HINT_STEP).round() * HINT_STEP).max(HINT_STEP)
}

/// The hint most blocks share: what the list's other rows (the title,
/// the foot) and a note with no blocks count with.
pub(crate) fn common_hint(blocks: &[Block], column: f32) -> Pixels {
    let mut counts: Vec<(f32, usize)> = Vec::new();
    for h in blocks.iter().map(|b| row_hint_of(b, column)) {
        match counts.iter_mut().find(|(k, _)| *k == h) {
            Some((_, n)) => *n += 1,
            None => counts.push((h, 1)),
        }
    }
    // The most common; a tie goes to the smaller height.
    let best = counts.iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.total_cmp(&a.0)));
    px(best.map_or(text::body_line(), |(h, _)| *h))
}

/// Each row not drawn yet counted with its own block's hint, not one
/// height for all: gpui 0.3's List takes one height at a time
/// (`with_uniform_item_height`), and fills only rows with none. So: every
/// row gets the common hint (`common_hint`, by the caller), then each
/// other step's rows are emptied (`splice`) and given that step's height.
/// About as many passes as there are steps. A code block's row no longer
/// counts as an average paragraph until it's drawn, so the note's length
/// and the scrollbar's thumb don't jump on the first scroll. Rows already
/// drawn in another step are measured again; the scroll stays put.
fn hint_rows(list: &ListState, blocks: &[Block], column: f32) {
    let _t = crate::frame_log::span("hint_rows");
    let common = f32::from(common_hint(blocks, column));
    let mut steps: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for (i, b) in blocks.iter().enumerate() {
        let h = row_hint_of(b, column);
        if h != common {
            // Rows are blocks shifted by one (the title is row 0).
            steps.entry(h as u32).or_default().push(i + 1);
        }
    }
    if steps.is_empty() {
        return;
    }
    let top = list.logical_scroll_top();
    for (h, rows) in steps {
        for r in rows {
            list.splice(r..r + 1, 1);
        }
        let _ = list.clone().with_uniform_item_height(px(h as f32));
    }
    list.scroll_to(top);
}
/// The rows `first..` that a splice just put in (`blocks`, unmeasured,
/// with no height yet), each counted with its block's estimate; a
/// picture's to the point, as `sizes_came` gives it. `with_uniform_item_height`
/// fills only rows with no height, and keeps every other row's: one pass
/// per height, the rows of each pass after the first emptied again first.
fn hint_new_rows(list: &ListState, first: usize, blocks: &[Block], column: f32) {
    let mut steps: Vec<(f32, Vec<usize>)> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        let h = match b.kind {
            BlockKind::Image { .. } => row_estimate(b, column),
            _ => row_hint_of(b, column),
        };
        match steps.iter_mut().find(|(k, _)| *k == h) {
            Some((_, rows)) => rows.push(first + i),
            None => steps.push((h, vec![first + i])),
        }
    }
    let top = list.logical_scroll_top();
    for (n, (h, rows)) in steps.into_iter().enumerate() {
        if n > 0 {
            rows.into_iter().for_each(|r| list.splice(r..r + 1, 1));
        }
        let _ = list.clone().with_uniform_item_height(px(h));
    }
    list.scroll_to(top);
}

/// The end row's height before it's drawn, from the number of backlinks
/// (`wikilink::backlinks_section`): an empty foot, or its padding and
/// heading and a two-line entry per note.
pub(crate) fn end_row_hint(backlinks: usize) -> f32 {
    match backlinks {
        0 => 24.,
        n => 72. + 29. + 51. * n as f32,
    }
}

/// Room kept between a revealed caret and the window's top or bottom.
const REVEAL_MARGIN: f32 = 40.;

/// Lines kept between the cursor and the window's top or bottom when
/// Vim's keys move it: his Neovim's `scrolloff`. At most half the window,
/// as in Vim.
pub(crate) const VIM_SCROLLOFF_LINES: usize = 10;

/// What every row of a frame draws with, worked out once in `render`.
#[derive(Default)]
struct Frame {
    sel: Option<Sel>,
    span: Option<render::SelSpan>,
    row_end: bool,
    numbers: Vec<Option<u32>>,
    look: Option<render::Look>,
    /// Vim's search matches, by block.
    search: std::collections::HashMap<BlockId, Vec<std::ops::Range<usize>>>,
}

#[derive(Debug, Clone)]
pub struct FindState {
    pub query: String,
    /// All hits across the doc, document-order. Recomputed on every
    /// query change; cursor indexes into it.
    pub hits: Vec<Hit>,
    pub cursor: usize,
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub block: BlockId,
    pub range: std::ops::Range<usize>,
}

/// Open slash-menu state. The menu is attached to a specific block, filters
/// items by whatever the user typed after the `/`, and commits by picking
/// an item or Escape-ing out.
pub struct SlashState {
    pub block_id: BlockId,
    pub query: String,
    pub cursor: usize,
    /// The menu's most height: what the window leaves it (set as it's
    /// drawn).
    pub max_h: f32,
    /// Where it opens, from the block's line in the last frame: below it
    /// or above it (`None` before the block's been drawn: below).
    pub at: Option<slash::Place>,
    /// Its scroll, which follows the lit row.
    pub scroll: ScrollHandle,
}

impl Editor {
    pub fn with_doc(cx: &mut Context<Self>, doc: Document) -> Self {
        let sel = doc
            .blocks
            .last()
            .map(|b| Sel::caret(Pos { block: b.id, offset: b.text.text.len() }));
        let mut core = Core::new(doc);
        core.sel = sel;
        let list_blocks = core.doc.blocks.clone();
        let n_rows = list_blocks.len() + 2;
        let list = ListState::new(n_rows, ListAlignment::Top, px(OVERDRAW)).with_uniform_item_height(common_hint(&list_blocks, READING_W));
        hint_rows(&list, &list_blocks, READING_W);
        // Its pictures may go once it's gone (a pane, a tab, a window).
        let me = cx.entity_id();
        cx.on_release(move |_, cx| image::editor_gone(me, cx)).detach();
        Self {
            core,
            focus: cx.focus_handle(),
            text_cache: text::new_cache(),
            highlights: Default::default(),
            slash: None,
            slash_at: None,
            target_x: None,
            find: None,
            pending_record: None,
            import_undo: None,
            text_color: None,
            pending_photo: false,
            recording: None,
            recorded_s: 0.,
            clips: Vec::new(),
            scrub: None,
            clip_edit: None,
            tries: Default::default(),
            drag: None,
            tables: table::Tables::default(),
            list,
            hinted_width: None,
            end_hinted: None,
            list_blocks,
            header: None,
            note_menu: None,
            reveal: None,
            reveal_scrolloff: false,
            vim_scrolled: None,
            frame: Frame::default(),
            marked: None,
            at_row_end: None,
            find_field: None,
            alt_edit: None,
            find_subs: Vec::new(),
            read_only: false,
            note_view: false,
            pacer: Default::default(),
            paced_at: None,
            insertable: false,
            insert_note_open: false,
            insert_taken: None,
            scrolls: false,
            marks: Default::default(),
            full_width: false,
            images: Default::default(),
            sizes_asked: false,
            new_pictures: Vec::new(),
            file_drop: None,
            grip_row: None,
            picture_press: None,
            drag_blocks: true,
            block_drag: None,
            block_drop: None,
            pending_pick: false,
            resize: None,
            code_copied: None,
            code_copied_task: None,
            lang_edit: None,
            format_bar: Default::default(),
            lang_subs: Vec::new(),
            link_hover: None,
            link_hover_note: false,
            notice: None,
            notice_open: None,
            notice_details: None,
            notice_copy: None,
            notice_undo: None,
            notice_undo_move: false,
            not_saved: None,
            notice_staying: false,
            notice_loss: false,
            notice_between: false,
            notice_waiting: std::collections::VecDeque::new(),
            notice_task: None,
            notice_folded: Vec::new(),
            notice_leaving: false,
            spell: Default::default(),
            title_spell: Default::default(),
            had_focus: false,
            vim: VimState::default(),
            wiki: None,
            outlines: Default::default(),
            outline_wanted: None,
            backlinks: Vec::new(),
            flash: None,
            flash_task: None,
        }
    }

    /// Where block `id`'s text was drawn last.
    #[cfg(test)]
    pub(crate) fn block_bounds(&self, id: BlockId) -> Option<Bounds<Pixels>> {
        self.text_cache.borrow().get(&id).map(|l| l.bounds)
    }

    /// Your place in the note, for the session: the caret (only while the
    /// note has the keys) and the first block on screen with how far it's
    /// scrolled into it (the title on screen: the top).
    pub fn place(&self) -> crate::session::Place {
        let caret = self.core.sel.filter(|_| self.had_focus).map(|s| (s.caret.block, s.caret.offset));
        let top = self.list.logical_scroll_top();
        let scroll = top
            .item_ix
            .checked_sub(1)
            .and_then(|i| self.core.doc.blocks.get(i))
            .map(|b| (b.id, f32::from(top.offset_in_item)));
        crate::session::Place { caret, scroll }
    }

    /// Back to `place` in the note just shown (checked against it with
    /// `session::fit_place`): the caret, and the scroll position. Before
    /// the first frame is fine: the list measures rows as it draws them.
    pub fn restore_place(&mut self, place: crate::session::Place) {
        if let Some((block, offset)) = place.caret {
            self.core.sel = Some(Sel::caret(Pos { block, offset }));
        } else if let Some((block, _)) = place.scroll {
            // Read but never clicked into: the row at the top, not the
            // note's start off screen.
            self.core.sel = Some(Sel::caret(Pos { block, offset: 0 }));
        }
        if let Some((block, offset)) = place.scroll
            && let Some(ix) = self.core.doc.blocks.iter().position(|b| b.id == block)
        {
            self.list.scroll_to(ListOffset { item_ix: ix + 1, offset_in_item: px(offset) });
        }
        self.reveal = None;
    }

    /// A read-only editor showing `blocks` (an agent reply): no caret,
    /// nothing edits it, it doesn't scroll by itself (its height is its
    /// content) and it saves nothing: it isn't a library document.
    pub fn read_only(blocks: Vec<Block>, cx: &mut Context<Self>) -> Self {
        let mut ed = Self::with_doc(cx, Document { blocks, ..Document::default() });
        ed.core.sel = None;
        ed.read_only = true;
        ed
    }

    /// The search's preview: read-only as a reply is, but it scrolls by
    /// itself and lays out only the rows on screen, as a note does. A
    /// press in it opens the note (`EditorEvent::PreviewOpen`).
    pub fn preview(cx: &mut Context<Self>) -> Self {
        let mut ed = Self::read_only(Vec::new(), cx);
        ed.scrolls = true;
        ed
    }

    /// A reply: every block drawn, its panel scrolls it.
    fn inline(&self) -> bool {
        self.read_only && !self.scrolls
    }

    /// The search's words marked wherever they're found, and the first
    /// block with one scrolled to the top. None found: the top.
    pub fn mark_words(&mut self, words: &[String]) {
        self.marks.clear();
        let mut first = None;
        for (i, b) in self.core.doc.blocks.iter().enumerate() {
            // A table's cells, each by its own id, as blocks are.
            let texts: Vec<(BlockId, &str)> = match &b.kind {
                BlockKind::Table(t) => t.rows.iter().flatten().map(|c| (c.id, c.text.text.as_str())).collect(),
                _ => vec![(b.id, b.text.text.as_str())],
            };
            for (id, text) in texts {
                let found = learning_skills_core::search::match_ranges(text, words);
                if !found.is_empty() {
                    first.get_or_insert(i);
                    self.marks.insert(id, found);
                }
            }
        }
        self.sync_list();
        let to = first.map_or(ListOffset { item_ix: 0, offset_in_item: px(0.) }, |i| ListOffset { item_ix: i + 1, offset_in_item: px(-24.) });
        self.list.scroll_to(to);
    }

    /// Block or cell `id` was laid out in the last frame.
    #[cfg(test)]
    pub fn laid_out(&self, id: BlockId) -> bool {
        self.text_cache.borrow().contains_key(&id)
    }

    /// The matches the last frame painted, by block.
    #[cfg(test)]
    pub fn painted_marks(&self) -> std::collections::HashMap<BlockId, Vec<std::ops::Range<usize>>> {
        self.frame.search.clone()
    }

    #[cfg(test)]
    pub fn marks(&self) -> &std::collections::HashMap<BlockId, Vec<std::ops::Range<usize>>> {
        &self.marks
    }

    /// The pictures this editor showed aren't kept for it any more (the
    /// search closed; the editor stays).
    pub fn let_go_of_pictures(&mut self, cx: &mut Context<Self>) {
        image::editor_gone(cx.entity_id(), cx);
    }

    /// Opened from the search: the caret at the first match of its words
    /// in the body, scrolled to. Whether there was one.
    pub fn caret_to_match(&mut self, words: &[String], cx: &mut Context<Self>) -> bool {
        let Some(at) = learning_skills_core::search::first_match(&self.core.doc.title.text, &self.core.doc.blocks, words) else { return false };
        self.caret_to(at, cx);
        true
    }

    /// The note scrolled by `d` (down is over zero). Every scroll of the
    /// editor's list goes through here, never `list.scroll_by` itself:
    /// GPUI's panics ("cannot seek backward") from the room a jump leaves
    /// above its target (a row and a distance under zero into it, kept
    /// through every layout until something scrolls): for a way down
    /// shorter than the room, and for any way that ends above the note's
    /// top. The note ends where `scroll_by` means it to: `d` further
    /// down, and never above its top.
    pub(crate) fn scroll_list_by(&self, d: Pixels) {
        let at = self.list.logical_scroll_top();
        if at.offset_in_item >= px(0.) || d == px(0.) {
            self.list.scroll_by(d);
            return;
        }
        let top = -self.list.scroll_px_offset_for_scrollbar().y;
        if top + d <= px(0.) {
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        } else if d > px(0.) {
            // Down through the room by the row itself; what is left of
            // `d`, from the row's top.
            let rest = at.offset_in_item + d;
            self.list.scroll_to(ListOffset { offset_in_item: rest.min(px(0.)), ..at });
            if rest > px(0.) {
                self.list.scroll_by(rest);
            }
        } else {
            self.list.scroll_by(d);
        }
    }

    /// Before this frame's layout: the note where paced scrolling puts it,
    /// and the next frame asked for while a glide runs (none at rest).
    fn pace_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::design::pace::on() {
            self.pacer.borrow_mut().stop();
            return;
        }
        let top = -f32::from(self.list.scroll_px_offset_for_scrollbar().y);
        let max = f32::from(self.list.max_offset_for_scrollbar().y);
        let dp = 1. / window.scale_factor();
        // At the same place as the pacer left it, but a different distance
        // down the note: rows above got their real heights (a picture's
        // size came). Not a move by something else; the glide goes on.
        let put = self.pacer.borrow().put();
        if let (Some(at), Some(put)) = (self.paced_at, put)
            && self.list.logical_scroll_top() == at
            && top != put
        {
            self.pacer.borrow_mut().rebase(top - put);
        }
        let (want, more) = self.pacer.borrow_mut().frame(cx.background_executor().now(), top, max, dp);
        if let Some(want) = want {
            self.scroll_list_by(px(want - top));
        }
        self.paced_at = want.map(|_| self.list.logical_scroll_top());
        if more {
            window.request_animation_frame();
        }
    }

    /// The wheel, before the list's: a trackpad's (phases, pixels, mostly
    /// up and down, over this editor) is the pacer's, and the list doesn't
    /// scroll by it too. A note stands down while a link preview shows
    /// over it; the preview's own editor paces its own wheel. Only where
    /// the note is what's under the pointer: a card drawn over it
    /// (Settings, search, Deleted Notes, the move picker) occludes this
    /// hitbox and takes its own glide.
    fn pace_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (pacer, list, me) = (self.pacer.clone(), self.list.clone(), cx.entity().downgrade());
        let under_preview = !self.scrolls;
        let viewport = self.list.clone();
        canvas(
            move |_, window, _| window.insert_hitbox(viewport.viewport_bounds(), HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let (pacer, list, me) = (pacer.clone(), list.clone(), me.clone());
                window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    // `LSKILLS_SCROLL_TRACE`: every pixel wheel over the
                    // note, paced or not; whether the pacer took it is
                    // the next row's pacer state.
                    if crate::scroll_trace::on()
                        && let ScrollDelta::Pixels(d) = e.delta
                        && list.viewport_bounds().contains(&e.position)
                    {
                        let (ph, mo) = crate::design::pace::phases();
                        let taken = crate::design::pace::on() && (ph, mo) != (0, 0) && hitbox.should_handle_scroll(window) && !(under_preview && link_preview::showing(window, cx)) && d.x.abs() <= d.y.abs();
                        crate::scroll_trace::wheel(crate::scroll_trace::Wheel { dy: f32::from(d.y), phase: ph as u16, momentum: mo as u16, taken, view: (!under_preview) as u8 });
                    }
                    if !crate::design::pace::on() {
                        return;
                    }
                    let ScrollDelta::Pixels(d) = e.delta else {
                        pacer.borrow_mut().mouse_wheel();
                        return;
                    };
                    if !list.viewport_bounds().contains(&e.position)
                        || !hitbox.should_handle_scroll(window)
                        || (under_preview && link_preview::showing(window, cx))
                        || d.x.abs() > d.y.abs()
                    {
                        return;
                    }
                    let (ph, mo) = crate::design::pace::phases();
                    let input = crate::design::pace::Input::from_phases(ph, mo);
                    let top = -f32::from(list.scroll_px_offset_for_scrollbar().y);
                    let max = f32::from(list.max_offset_for_scrollbar().y);
                    if pacer.borrow_mut().wheel(cx.background_executor().now(), f32::from(d.y), input, top, max) {
                        cx.stop_propagation();
                        if let Some(me) = me.upgrade() {
                            me.update(cx, |_, cx| cx.notify());
                        }
                    }
                });
            },
        )
        .size_0()
    }

    /// ⌘Z or ⇧⌘Z, and Undo or Redo in the ⋯ and right-click menus: one
    /// path through the note's own history (the title's too). Nothing in a
    /// read-only view.
    pub(crate) fn history_step(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if !redo && let Some((_, notes)) = self.import_undo.take().filter(|(rev, _)| *rev == self.core.revision()) {
            cx.emit(EditorEvent::UndoImport(notes));
            return;
        }
        if redo {
            self.core.redo();
        } else {
            self.core.undo();
        }
        // In Insert, what's typed next is a step of its own.
        self.vim.insert_moved(&mut self.core);
        self.reveal = Some(0);
        cx.notify();
    }

    /// For the scroll trace: this frame's numbers (no text).
    pub(crate) fn trace_frame(&self) -> crate::scroll_trace::Frame {
        let (mode, target, put, jumps, dropped) = self.pacer.borrow().trace();
        crate::scroll_trace::Frame {
            top: -f32::from(self.list.scroll_px_offset_for_scrollbar().y),
            extent: f32::from(self.list.max_offset_for_scrollbar().y),
            mode,
            target,
            put,
            jumps,
            dropped,
            laid_out: self.text_cache.borrow().len() as u32,
            pictures: crate::scroll_trace::pictures(),
            bar: self.format_bar.put_at.get().is_some(),
            bar_x: self.format_bar.put_at.get().map_or(0., |p| f32::from(p.x)),
            bar_y: self.format_bar.put_at.get().map_or(0., |p| f32::from(p.y)),
            selecting: self.drag.is_some(),
            view: self.scrolls as u8,
            decoded: crate::scroll_trace::decoded(),
            ..Default::default()
        }
    }

    /// The caret at `pos`, kept in view (a note opened from the search's
    /// preview, at the place pressed).
    pub fn caret_to(&mut self, pos: Pos, cx: &mut Context<Self>) {
        if self.block_text(pos.block).is_some_and(|(_, t)| pos.offset <= t.len()) {
            self.core.set_sel(Sel::caret(pos));
            self.reveal = Some(0);
            cx.notify();
        }
    }

    /// A read-only editor's blocks, replaced (a reply that grew). The
    /// selection goes, as its blocks may be gone.
    pub fn set_blocks(&mut self, blocks: Vec<Block>, cx: &mut Context<Self>) {
        // A menu open on a reply that streams stays open.
        let menu = self.read_only.then(|| self.spell.menu.take()).flatten();
        self.replace_doc(Document { blocks, ..Document::default() }, cx);
        if self.read_only {
            self.core.sel = None;
            self.spell.menu = menu;
        }
    }

    /// The note changed from outside the keyboard (the AI): one undo
    /// step, so ⌘Z gives back what it replaced; the caret kept where it
    /// can be. False when nothing changed.
    pub fn set_doc_as_edit(&mut self, doc: Document, cx: &mut Context<Self>) -> bool {
        self.import_undo = None;
        if !self.core.set_doc_as_edit(doc) {
            return false;
        }
        self.vim.insert_moved(&mut self.core);
        cx.notify();
        true
    }

    /// An edit from outside the keyboard (the AI's, at the cursor), as
    /// the core makes it: one undo step.
    pub fn edit_as_step(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Core) -> Result<(), String>) -> Result<(), String> {
        if self.read_only {
            return Err("the note can't be edited here; nothing was changed".into());
        }
        f(&mut self.core)?;
        self.vim.insert_moved(&mut self.core);
        cx.notify();
        Ok(())
    }

    /// The note shown here was edited in another window: its core, with
    /// this view's own selection and scroll kept (`Core::adopt`).
    pub fn adopt(&mut self, other: &Core, cx: &mut Context<Self>) {
        self.core.adopt(other);
        // In Insert, what's typed next is a step of its own (as after undo).
        self.vim.insert_moved(&mut self.core);
        cx.notify();
    }

    pub fn replace_doc(&mut self, doc: Document, cx: &mut Context<Self>) {
        // A note shown opens at its start, never its end (his report on
        // 932); the session's place or the search's match go over it.
        let sel = doc.blocks.first().map(|b| Sel::caret(Pos { block: b.id, offset: 0 }));
        self.drop_scrub(&doc, cx);
        self.clip_edit = None;
        self.alt_edit = None;
        // An import's ⌘Z is the note it was made in's only.
        self.import_undo = None;
        self.core = Core::new(doc);
        self.core.sel = sel;
        image::forget_preloads();
        picture_sizes::forget(&cx.entity().downgrade());
        self.sizes_asked = false;
        self.new_pictures.clear();
        self.vim.reset(&mut self.core);
        self.spell_reset();
        self.slash = None;
        self.wiki = None;
        self.outlines.clear();
        self.backlinks.clear();
        self.flash = None;
        self.drag = None;
        self.tables.clear();
        self.marked = None;
        self.at_row_end = None;
        // Stale layouts for the previous doc's blocks hang around otherwise.
        self.text_cache.borrow_mut().clear();
        self.highlights.borrow_mut().clear();
        // A new note starts at its top, all rows unmeasured.
        self.list_blocks = self.core.doc.blocks.clone();
        self.list.reset_with_uniform_height(self.list_blocks.len() + 2, common_hint(&self.list_blocks, self.picture_column()));
        hint_rows(&self.list, &self.list_blocks, self.picture_column());
        self.hinted_width = None;
        self.end_hinted = None;
        self.reveal = None;
        cx.notify();
    }

    /// A key action. The find box, then the slash menu, get first say;
    /// ⌥↑/⌥↓ move the block before either. Moves clear the visual column
    /// (but ↑/↓), and the core's moves clear pending marks and coalescing.
    fn key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        // Esc while dragging blocks: the drag ends, nothing moves.
        if key == Key::Escape && self.block_drag.is_some() {
            cx.stop_active_drag(window);
            self.end_block_drag(cx);
            return;
        }
        // A field inside the editor (the title being renamed, the find
        // box, a code block's language) has the focus: keys it doesn't
        // take itself (⌘B, Tab, ⌥↑) aren't the note's.
        if !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        if self.read_only {
            // Only ⌘A; Escape goes on to whoever's next.
            match key {
                Key::SelectAll => {
                    self.core.select_all();
                    cx.notify();
                }
                Key::Escape => cx.propagate(),
                _ => {}
            }
            return;
        }
        if let Key::Left | Key::Right = key
            && let Some(id) = self.selected_clip()
        {
            let by = if key == Key::Left { -clip_block::SKIP } else { clip_block::SKIP };
            cx.emit(EditorEvent::Audio(render::AudioAction::Skip(id, by)));
            return;
        }
        self.marked = None;
        // Whatever the key does to the caret, it ends up in view (⌘A
        // selects without scrolling to the end; Escape moves nothing).
        if !matches!(key, Key::SelectAll | Key::Escape) {
            self.reveal = Some(0);
        }
        let row_end = self.caret_at_row_end();
        self.at_row_end = None;
        if matches!(key, Key::BlockUp | Key::BlockDown) {
            if key == Key::BlockUp {
                self.core.move_block_up();
            } else {
                self.core.move_block_down();
            }
            self.target_x = None;
            cx.notify();
            return;
        }
        if self.find.is_some() && self.key_find(key) {
            cx.notify();
            return;
        }
        if self.slash.is_some() && self.key_slash(key) {
            if std::mem::take(&mut self.pending_pick) {
                self.pick_images(cx);
            }
            cx.notify();
            return;
        }
        if self.wiki.is_some() && (!self.vim.on || self.vim.mode == VimMode::Insert) && self.key_wiki(key, cx) {
            cx.notify();
            return;
        }
        if self.step_onto_try(key) {
            cx.notify();
            return;
        }
        if self.vim.on && self.vim.mode == VimMode::Insert {
            match key {
                Key::Enter => self.vim.typed_key(Typed::Enter),
                Key::Backspace => self.vim.typed_key(Typed::Backspace),
                Key::Left | Key::Right | Key::Up | Key::Down | Key::WordLeft | Key::WordRight | Key::LineStart
                | Key::LineEnd | Key::DocStart | Key::DocEnd => self.vim.insert_moved(&mut self.core),
                _ => {}
            }
        }
        let mut clear_target = true;
        fn bold(m: &Marks) -> bool { m.bold }
        fn italic(m: &Marks) -> bool { m.italic }
        fn underline(m: &Marks) -> bool { m.underline }
        fn strike(m: &Marks) -> bool { m.strike }
        fn code(m: &Marks) -> bool { m.code }
        match key {
            Key::Enter => self.core.split(),
            // A line break in the block, not a new block.
            Key::ShiftEnter => self.core.line_break(),
            Key::Backspace => self.core.backspace(),
            Key::Delete => self.core.delete_forward(),
            Key::DeleteWordBack => self.core.delete_word_back(),
            Key::DeleteWordForward => self.core.delete_word_forward(),
            Key::DeleteToLineStart => match self.caret_row(row_end) {
                Some((start, _, _)) => self.core.delete_back_to(start),
                None => self.core.delete_back_to(0),
            },
            // In a table: the next or previous cell.
            Key::Tab => {
                if !self.core.cell_tab(false) {
                    self.core.indent()
                }
            }
            Key::ShiftTab => {
                if !self.core.cell_tab(true) {
                    self.core.outdent()
                }
            }
            Key::Left => self.core.move_left(),
            Key::Right => self.core.move_right(),
            Key::SelectLeft => self.core.extend_left(),
            Key::SelectRight => self.core.extend_right(),
            Key::Up | Key::Down | Key::SelectUp | Key::SelectDown => {
                clear_target = false;
                let shift = matches!(key, Key::SelectUp | Key::SelectDown);
                let dir = if matches!(key, Key::Up | Key::SelectUp) { -1 } else { 1 };
                self.move_vertical(shift, dir, row_end);
            }
            Key::WordLeft => self.core.move_word_left(),
            Key::WordRight => self.core.move_word_right(),
            Key::SelectWordLeft => self.core.extend_word_left(),
            Key::SelectWordRight => self.core.extend_word_right(),
            Key::LineStart => self.line_move(false, false, row_end),
            Key::LineEnd => self.line_move(true, false, row_end),
            Key::SelectLineStart => self.line_move(false, true, row_end),
            Key::SelectLineEnd => self.line_move(true, true, row_end),
            Key::DocStart => {
                self.core.move_doc_start();
                self.scroll_to_doc_edge(false);
            }
            Key::DocEnd => {
                self.core.move_doc_end();
                self.scroll_to_doc_edge(true);
            }
            Key::SelectToDocStart => {
                self.core.extend_doc_start();
                self.scroll_to_doc_edge(false);
            }
            Key::SelectToDocEnd => {
                self.core.extend_doc_end();
                self.scroll_to_doc_edge(true);
            }
            Key::SelectAll => self.core.select_all(),
            Key::Bold => self.core.toggle_mark(bold, |m, v| m.bold = v),
            Key::Italic => self.core.toggle_mark(italic, |m, v| m.italic = v),
            Key::Underline => self.core.toggle_mark(underline, |m, v| m.underline = v),
            Key::Strike => self.core.toggle_mark(strike, |m, v| m.strike = v),
            Key::InlineCode => self.core.toggle_mark(code, |m, v| m.code = v),
            Key::TurnText => self.core.set_kind(BlockKind::Text),
            Key::TurnH1 => self.core.set_kind(BlockKind::Heading { level: 1 }),
            Key::TurnH2 => self.core.set_kind(BlockKind::Heading { level: 2 }),
            Key::TurnH3 => self.core.set_kind(BlockKind::Heading { level: 3 }),
            Key::TurnNumbered => self.core.set_kind(BlockKind::Ordered),
            Key::TurnBullet => self.core.set_kind(BlockKind::Bullet),
            Key::ToggleTodo => self.core.toggle_todo(),
            // Vim: Insert back to Normal; outside Insert, what's pending
            // goes. Else nothing of ours to close: on to whoever's next.
            Key::Escape => {
                // The format bar hides; the selection stays.
                if self.format_bar_escape(true) {
                    cx.notify();
                    return;
                }
                // Selected cells: just the caret in the last one.
                if self.core.cells.take().is_some() {
                    cx.notify();
                    return;
                }
                let idle = self.vim.mode == VimMode::Normal && self.vim.pending().is_empty() && !self.vim.highlight;
                if self.vim.on && !idle {
                    self.run_vim(VimKey::named("escape"), window, cx);
                } else {
                    cx.propagate();
                }
                return;
            }
            Key::BlockUp | Key::BlockDown => unreachable!(),
        }
        if clear_target {
            self.target_x = None;
        }
        cx.notify();
    }

    /// The caret is at a wrap point as the end of the row above.
    fn caret_at_row_end(&self) -> bool {
        self.at_row_end.is_some() && self.core.sel.map(|s| s.caret) == self.at_row_end
    }

    /// The caret's wrapped row in the last layout: its start and end in
    /// the block (clamped to the text as it is now), and whether it ends at
    /// a wrap point. `None` before the block's first paint.
    fn caret_row(&self, at_row_end: bool) -> Option<(usize, usize, bool)> {
        let caret = self.core.sel?.caret;
        let (_, text) = self.block_text(caret.block)?;
        let cache = self.text_cache.borrow();
        let l = cache.get(&caret.block)?;
        let ri = l.row_for_caret(caret.offset, at_row_end)?;
        let r = l.rows.get(ri)?;
        let fit = |o: usize| text.floor_char_boundary(o.min(text.len()));
        Some((fit(r.range.start), fit(r.range.end), l.row_wraps(ri)))
    }

    /// ⌘← / ⌘→ (and Home / End, ⌃A / ⌃E; with ⇧ to select): the start or
    /// end of the caret's visual row. At a wrap point the end of the row
    /// stays on it (`at_row_end`). Before the first paint, the block's.
    fn line_move(&mut self, end: bool, extend: bool, row_end: bool) {
        let Some(sel) = self.core.sel else { return };
        let Some((start, stop, wraps)) = self.caret_row(row_end) else {
            match (end, extend) {
                (false, false) => self.core.move_home(),
                (true, false) => self.core.move_end(),
                (false, true) => self.core.extend_home(),
                (true, true) => self.core.extend_end(),
            }
            return;
        };
        let p = Pos { block: sel.caret.block, offset: if end { stop } else { start } };
        self.core.set_sel(if extend { Sel { anchor: sel.anchor, caret: p } } else { Sel::caret(p) });
        if end && wraps {
            self.at_row_end = Some(p);
        }
    }

    /// ⌘↑ / ⌘↓: scroll to the top or bottom, where the caret now is.
    fn scroll_to_doc_edge(&mut self, end: bool) {
        let item_ix = if end { self.list.item_count() } else { 0 };
        self.list.scroll_to(ListOffset { item_ix, offset_in_item: px(0.) });
        // Not the caret's block: the title shows at the top.
        self.reveal = None;
    }

    /// Keys while the slash menu is open: ↑/↓ move, Enter picks, Escape
    /// closes, Backspace edits the query (and the block). Others: `false`.
    fn key_slash(&mut self, key: Key) -> bool {
        let Some(state) = self.slash.as_mut() else { return false };
        match key {
            Key::Escape => {
                self.slash = None;
                true
            }
            Key::Up | Key::SelectUp => {
                let items = slash::filter(&state.query);
                if !items.is_empty() {
                    state.cursor = state.cursor.saturating_sub(1);
                }
                true
            }
            Key::Down | Key::SelectDown => {
                let items = slash::filter(&state.query);
                if !items.is_empty() {
                    state.cursor = (state.cursor + 1).min(items.len() - 1);
                }
                true
            }
            Key::Enter | Key::ShiftEnter => {
                let cursor = state.cursor;
                self.pick_slash(cursor);
                true
            }
            Key::Backspace => {
                if state.query.is_empty() {
                    // Drop one char (the `/`) from the block, close menu.
                    self.slash = None;
                    self.core.backspace();
                } else {
                    state.query.pop();
                    state.cursor = 0;
                    self.core.backspace();
                }
                true
            }
            _ => false,
        }
    }

    /// Keys while the Find box is open and the doc has the keys (the
    /// query field takes its own): Escape closes it. Others: `false`.
    fn key_find(&mut self, key: Key) -> bool {
        if key == Key::Escape {
            self.close_find();
            return true;
        }
        false
    }

    /// ⌘F: open the find box with the keys in its field; again while it's
    /// open, back into the field with the query selected.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.find_field.clone() {
            field.update(cx, |f, cx| f.select_all(cx));
            let focus = field.focus_handle(cx);
            window.focus(&focus, cx);
            return;
        }
        let field = cx.new(|cx| TextField::new(cx).placeholder("Find in doc\u{2026}"));
        let sub = cx.subscribe_in(&field, window, |ed, field, ev: &TextFieldEvent, window, cx| {
            match ev {
                TextFieldEvent::Changed => {
                    let q = field.read(cx).text().to_string();
                    if let Some(state) = ed.find.as_mut() {
                        state.query = q;
                    }
                    ed.refresh_find();
                }
                TextFieldEvent::Submit { shift } => ed.find_step(*shift),
                TextFieldEvent::Cancel => {
                    ed.close_find();
                    window.focus(&ed.focus, cx);
                }
            }
            cx.notify();
        });
        self.find = Some(FindState { query: String::new(), hits: Vec::new(), cursor: 0 });
        self.find_subs = vec![sub];
        let focus = field.focus_handle(cx);
        self.find_field = Some(field);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn close_find(&mut self) {
        self.find = None;
        self.find_field = None;
        self.find_subs.clear();
    }

    /// Enter / ⇧Enter in the find field: the next / previous hit.
    fn find_step(&mut self, back: bool) {
        let Some(state) = self.find.as_mut() else { return };
        let count = state.hits.len();
        if count == 0 {
            return;
        }
        state.cursor = if back { (state.cursor + count - 1) % count } else { (state.cursor + 1) % count };
        self.jump_to_current_hit();
    }

    // ---- mouse selection ----

    /// Block `id`'s index and text.
    /// A table cell's: its table's index, and its text.
    fn block_text(&self, id: BlockId) -> Option<(usize, &str)> {
        if let Some(found) = self.core.doc.blocks.iter().enumerate().find(|(_, b)| b.id == id) {
            return Some((found.0, found.1.text.text.as_str()));
        }
        let at = self.core.cell_at(id)?;
        Some((at.table, self.core.text_of(id)?.text.as_str()))
    }

    /// The (block, offset) under a window point: the nearest laid-out
    /// block, so margins, gaps and space above or below the text count.
    /// `bool`: at a wrapped row's end (see `at_row_end`).
    fn hit(&self, p: Point<Pixels>) -> Option<(Pos, bool)> {
        // Anywhere on a picture is the picture.
        if let Some((&block, _)) = self.images.boxes.borrow().iter().find(|(_, b)| b.contains(&p))
            && self.block_text(block).is_some()
        {
            return Some((Pos { block: self.seen_as(block), offset: 0 }, false));
        }
        // A table's cells are laid out each on its own.
        let mut ids: Vec<BlockId> = Vec::with_capacity(self.core.doc.blocks.len());
        for b in &self.core.doc.blocks {
            match &b.kind {
                BlockKind::Table(t) => ids.extend(t.rows.iter().flatten().map(|c| c.id)),
                _ => ids.push(b.id),
            }
        }
        text::hit_test(&self.text_cache, p, &ids)
            .map(|(block, offset, at_end)| (Pos { block, offset }, at_end))
    }

    /// Left press anywhere in the content: the caret goes there at once;
    /// ⇧ keeps the anchor; a double press selects the word, a triple the
    /// block. The press is held as `drag` until release.
    fn on_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The search's preview: nothing selected, the note opened there.
        if self.scrolls {
            cx.stop_propagation();
            cx.emit(EditorEvent::PreviewOpen(self.hit(ev.position).map(|(p, _)| p)));
            return;
        }
        crate::design::blink::touch(cx);
        self.format_bar.pressed = true;
        // A click elsewhere closes the language popover, unchanged.
        self.close_lang_edit();
        window.focus(&self.focus, cx);
        self.marked = None;
        let Some((pos, at_end)) = self.hit(ev.position) else { return };
        self.at_row_end = at_end.then_some(pos);
        let Some(text) = self.block_text(pos.block).map(|(_, t)| t.to_string()) else { return };
        let text = text.as_str();
        self.target_x = None;
        let block = |a: usize, b: usize| Sel {
            anchor: Pos { block: pos.block, offset: a },
            caret: Pos { block: pos.block, offset: b },
        };
        // A recording is selected whole: no words in its name.
        let solid = self.core.doc.blocks.iter().any(|b| b.id == pos.block && matches!(b.kind, BlockKind::Audio { .. }));
        let (granularity, sel) = match if solid { 1 } else { ev.click_count } {
            0 | 1 if ev.modifiers.shift => {
                let anchor = self.core.sel.map_or(pos, |s| s.anchor);
                (Granularity::Char, Sel { anchor, caret: pos })
            }
            0 | 1 => (Granularity::Char, Sel::caret(pos)),
            2 => {
                let (a, b) = word_at(text, pos.offset);
                (Granularity::Word, block(a, b))
            }
            _ => (Granularity::Block, block(0, text.len())),
        };
        let link = (ev.click_count <= 1 && !ev.modifiers.shift)
            .then(|| {
                // Only on the link's own glyphs (the owner, on 1016): a
                // click beside it, in the line's empty part, places the
                // caret as on any text. The same test as the hand's.
                let web = || self.web_address_at(ev.position).map(|(url, _)| render::LinkHit::Url(url));
                self.char_at(ev.position).and_then(|(id, at)| self.link_hit(id, at)).or_else(web)
            })
            .flatten();
        let how = LinkOpen::from_modifiers(ev.modifiers);
        self.core.set_sel(sel);
        self.vim_mouse();
        self.drag = Some(Drag {
            granularity,
            origin: sel,
            start: ev.position,
            at: ev.position,
            scrolled: None,
            link,
            how,
            moved: false,
        });
        cx.notify();
    }

    /// The mouse, held, is at `p`: move the selection's head there (by
    /// word or block for a double / triple press).
    fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        if self.tables.resize.is_some() {
            self.resize_column_to(p.x, cx);
            return;
        }
        let Some(d) = self.drag.as_mut() else { return };
        d.at = p;
        if !d.moved && f32::from((p.x - d.start.x).abs().max((p.y - d.start.y).abs())) > CLICK_SLOP {
            d.moved = true;
        }
        let (granularity, origin, moved) = (d.granularity, d.origin, d.moved);
        let Some((mut hit, mut at_end)) = self.hit(p) else { return };
        // From a table cell: text within it; into another cell of its
        // table, a rectangle of cells; outside, the text still ends in it.
        if let Some(a) = self.core.cell_at(origin.anchor.block) {
            match self.core.cell_at(hit.block) {
                Some(h) if h.table == a.table && hit.block != origin.anchor.block => {
                    if moved {
                        let before = self.core.cells;
                        self.core.select_cells_to(a.table, (a.row, a.col), (h.row, h.col));
                        if self.core.cells != before {
                            cx.notify();
                        }
                    }
                    return;
                }
                Some(h) if h.table == a.table => {}
                _ => match text::hit_test(&self.text_cache, p, &[origin.anchor.block]) {
                    Some((block, offset, end)) => {
                        hit = Pos { block, offset };
                        at_end = end;
                    }
                    None => return,
                },
            }
            if granularity != Granularity::Char {
                let Some((_, t)) = self.block_text(hit.block) else { return };
                let under = if granularity == Granularity::Word { word_at(t, hit.offset) } else { (0, t.len()) };
                let (anchor, head) = extend_by_unit(((0, origin.anchor.offset), (0, origin.caret.offset)), ((0, under.0), (0, under.1)));
                let sel = Sel { anchor: Pos { block: hit.block, offset: anchor.1 }, caret: Pos { block: hit.block, offset: head.1 } };
                if self.core.sel != Some(sel) || self.core.cells.is_some() {
                    self.core.set_sel(sel);
                    cx.notify();
                }
                return;
            }
        } else if self.core.cell_at(hit.block).is_some() {
            // From outside into a table: over it whole.
            hit = self.core.past_table(origin.anchor, hit);
            at_end = false;
            if granularity != Granularity::Char {
                let sel = Sel { anchor: origin.anchor, caret: hit };
                if self.core.sel != Some(sel) {
                    self.core.set_sel(sel);
                    self.vim_mouse();
                    cx.notify();
                }
                return;
            }
        }
        self.at_row_end = at_end.then_some(hit);
        let new = match granularity {
            Granularity::Char => Some(Sel { anchor: origin.anchor, caret: hit }),
            Granularity::Word | Granularity::Block => {
                let Some((hi, text)) = self.block_text(hit.block) else { return };
                let Some((oi, _)) = self.block_text(origin.anchor.block) else { return };
                let under = if granularity == Granularity::Word {
                    word_at(text, hit.offset)
                } else {
                    (0, text.len())
                };
                let (anchor, head) = extend_by_unit(
                    ((oi, origin.anchor.offset), (oi, origin.caret.offset)),
                    ((hi, under.0), (hi, under.1)),
                );
                let pos = |(i, offset): (usize, usize)| Pos {
                    block: self.core.doc.blocks[i].id,
                    offset,
                };
                Some(Sel { anchor: pos(anchor), caret: pos(head) })
            }
        };
        if let Some(sel) = new
            && (self.core.sel != Some(sel) || self.core.cells.is_some())
        {
            self.core.set_sel(sel);
            self.vim_mouse();
            cx.notify();
        }
    }

    /// Release (or a move without the button: it went up outside the
    /// window). A press on a link that didn't move opens it.
    fn end_drag(&mut self, p: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if self.tables.resize.is_some() {
            if let Some(p) = p {
                self.resize_column_to(p.x, cx);
            }
            self.end_column_resize(cx);
            return;
        }
        if self.drag.is_none() {
            return;
        }
        if let Some(p) = p {
            self.drag_to(p, cx);
            // A real release: the button is up.
            self.format_bar.pressed = false;
        }
        let Some(d) = self.drag.take() else { return };
        // A selection let go: the mouse's (the format bar shows in Vim's
        // Visual for it).
        self.format_bar.mouse_made = self.core.sel.is_some_and(|s| !s.is_collapsed());
        if !d.moved
            && let Some(hit) = d.link
        {
            self.follow_link(hit, d.how, cx);
        }
        cx.notify();
    }

    /// Each frame of a drag: near the scroll area's top or bottom edge,
    /// scroll that way and extend the selection to what scrolled in.
    fn autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let Some(d) = self.drag.as_mut() else { return };
        let v = self.list.viewport_bounds();
        let dir = if d.at.y < v.top() + px(SCROLL_EDGE) {
            -1.
        } else if d.at.y > v.bottom() - px(SCROLL_EDGE) {
            1.
        } else {
            0.
        };
        if dir == 0. {
            d.scrolled = None;
            return;
        }
        let now = std::time::Instant::now();
        let dt = d.scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        d.scrolled = Some(now);
        let at = d.at;
        // The list stops at its top and bottom itself.
        self.scroll_list_by(px(dir * SCROLL_SPEED * dt));
        // Last frame's layout already shows the rows scrolled in.
        self.drag_to(at, cx);
        window.request_animation_frame();
    }

    /// Visual up/down: if the current block's text wraps and we're not on
    /// the first/last row, move within the block honoring a pixel target
    /// column (`self.target_x`). Otherwise fall through to the engine's
    /// cross-block up/down, which preserves byte offset.
    fn move_vertical(&mut self, shift: bool, dir: i32, row_end: bool) {
        let Some(sel) = self.core.sel else { return };
        let block = sel.caret.block;
        let cache = self.text_cache.borrow();
        let Some(layout) = cache.get(&block) else {
            drop(cache);
            if dir < 0 {
                if shift { self.core.extend_up() } else { self.core.move_up() };
            } else if shift {
                self.core.extend_down();
            } else {
                self.core.move_down();
            }
            return;
        };
        let cur_row = layout.row_for_caret(sel.caret.offset, row_end);
        let row_count = layout.rows.len();
        let can_stay = match cur_row {
            Some(r) if dir < 0 => r > 0,
            Some(r) if dir > 0 => r + 1 < row_count,
            _ => false,
        };
        if !can_stay {
            drop(cache);
            if dir < 0 {
                if shift { self.core.extend_up() } else { self.core.move_up() };
            } else if shift {
                self.core.extend_down();
            } else {
                self.core.move_down();
            }
            return;
        }
        let r = cur_row.unwrap();
        let target_x = self.target_x.unwrap_or_else(|| {
            f32::from(layout.caret_position(sel.caret.offset, row_end).x)
        });
        let dest_row = if dir < 0 { r - 1 } else { r + 1 };
        let row = &layout.rows[dest_row];
        let probe_x = px(target_x);
        // `row.y` is from the block's top; `index_for` takes window coords.
        let probe_y = layout.bounds.top() + row.y + row.h / 2.;
        let probe = Point { x: probe_x, y: probe_y };
        let new_offset = layout.index_for(probe);
        drop(cache);
        self.target_x = Some(target_x);
        let new_pos = Pos { block, offset: new_offset };
        if shift {
            self.core.set_sel(Sel { anchor: sel.anchor, caret: new_pos });
        } else {
            self.core.set_sel(Sel::caret(new_pos));
        }
    }

    /// Handle one keystroke while the slash menu is open. Returns true if
    /// the key was consumed and the normal `on_key` dispatch should stop.
    /// Recompute hits from the current query and jump to the first one.
    fn refresh_find(&mut self) {
        let Some(state) = self.find.as_mut() else { return };
        state.hits.clear();
        state.cursor = 0;
        if state.query.is_empty() {
            return;
        }
        let q = state.query.to_lowercase();
        for b in &self.core.doc.blocks {
            let hay = b.text.text.to_lowercase();
            let mut start = 0usize;
            while let Some(i) = hay[start..].find(&q) {
                let abs = start + i;
                state.hits.push(Hit {
                    block: b.id,
                    range: abs..abs + q.len(),
                });
                start = abs + q.len().max(1);
            }
        }
        if !state.hits.is_empty() {
            self.jump_to_current_hit();
        }
    }

    fn jump_to_current_hit(&mut self) {
        let Some(state) = self.find.as_ref() else { return };
        let Some(hit) = state.hits.get(state.cursor) else { return };
        self.core.set_sel(Sel {
            anchor: Pos { block: hit.block, offset: hit.range.start },
            caret: Pos { block: hit.block, offset: hit.range.end },
        });
        self.reveal = Some(0);
    }

    /// React to a slash-menu pick. `SetKind` swaps the block kind in place
    /// (clearing the `/query` text); `StartRecording` emits a request for
    /// the Workspace to start a microphone session, since recorder state
    /// lives at the workspace level.
    /// The "/" menu's item `i` (as filtered now) picked: the menu closes
    /// and the block becomes it. Return and a click both come here.
    pub(crate) fn pick_slash(&mut self, i: usize) {
        let Some(state) = self.slash.as_ref() else { return };
        if let Some(item) = slash::filter(&state.query).get(i).copied() {
            let block_id = state.block_id;
            let typed = self.slash_at.take().filter(|(b, _)| *b == block_id).map(|(_, at)| at..at + 1 + state.query.len());
            self.slash = None;
            if let Some(typed) = typed
                && self.slash_in_text(block_id, typed, item.action)
            {
                return;
            }
            self.apply_slash(block_id, item.action);
        }
    }

    /// A `/` typed at the caret just now (`caret` after it) opens the menu
    /// in a text-like block (not code, a table or a picture), when it's at
    /// the block's start or after whitespace: "and/or", a URL or "12/22"
    /// don't (slash-anywhere.md).
    fn slash_opens_at(&self, block: BlockId, caret: usize) -> bool {
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == block) else { return false };
        let texty = matches!(
            b.kind,
            BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Quote | BlockKind::Callout
        );
        let t = &b.text.text;
        texty && caret >= 1 && t.get(caret - 1..caret) == Some("/") && t[..caret - 1].chars().last().is_none_or(char::is_whitespace)
    }

    /// The menu opened by typing closes once the caret leaves its
    /// `/query` (another block, back before the `/`, or a click away);
    /// what was typed stays as text.
    fn slash_follow_caret(&mut self) {
        let (Some(state), Some((block, at))) = (self.slash.as_ref(), self.slash_at) else { return };
        let end = at + 1 + state.query.len();
        let want = format!("/{}", state.query);
        let still = self.core.sel.is_some_and(|s| s.is_collapsed() && s.caret.block == block && s.caret.offset == end)
            && self.core.doc.blocks.iter().find(|b| b.id == block).is_some_and(|b| b.text.text.get(at..end) == Some(want.as_str()));
        if !still {
            self.slash = None;
            self.slash_at = None;
        }
    }

    /// A pick in a block with more text than its `/query` (`typed`): that
    /// text comes out and the rest stays. A kind change turns the block;
    /// an insert (a table, a code block, a picture, a recording) goes in
    /// after it. `false`: the block holds nothing else, so the pick goes
    /// as it does in an empty block.
    fn slash_in_text(&mut self, block: BlockId, typed: std::ops::Range<usize>, action: slash::SlashAction) -> bool {
        let Some(idx) = self.core.doc.blocks.iter().position(|b| b.id == block) else { return false };
        let t = &self.core.doc.blocks[idx].text.text;
        if t.get(typed.clone()).is_none() || format!("{}{}", &t[..typed.start], &t[typed.end..]).trim().is_empty() {
            return false;
        }
        // At the block's end, the whitespace before the `/` goes too: tidy
        // trims a block's end, so a kept space would change the note the
        // next time it's read. Mid-text the spacing stays as it is.
        let from = if typed.end == t.len() { t[..typed.start].trim_end().len() } else { typed.start };
        // Out as an edit: one undo step brings it back.
        self.core.set_sel(Sel { anchor: Pos { block, offset: from }, caret: Pos { block, offset: typed.end } });
        self.core.backspace();
        let after = |ed: &mut Self, kind: BlockKind| -> Option<BlockId> {
            ed.core.insert_blocks(vec![kind]);
            let id = ed.core.doc.blocks.get(idx + 1).map(|b| b.id)?;
            ed.core.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
            Some(id)
        };
        match action {
            slash::SlashAction::SetKind(BlockKind::Code { lang }) => {
                after(self, BlockKind::Code { lang: lang.clone() });
            }
            slash::SlashAction::SetKind(kind) => {
                self.core.touch();
                self.core.doc.blocks[idx].kind = kind.clone();
            }
            slash::SlashAction::Table => self.core.insert_table(3, 3),
            // The pictures go in after the caret's block, as a picked
            // file always does from a block with text.
            slash::SlashAction::PickImage => self.pending_pick = true,
            slash::SlashAction::TakePhoto => self.pending_photo = true,
            slash::SlashAction::StartRecording => {
                if let Some(id) = after(self, BlockKind::Audio { src: String::new(), duration_s: 0.0 }) {
                    cx_emit_record(self, id);
                }
            }
        }
        true
    }

    fn apply_slash(&mut self, block_id: BlockId, action: slash::SlashAction) {
        let Some(idx) = self.core.doc.blocks.iter().position(|b| b.id == block_id) else {
            return;
        };
        // Every action changes the block in place: a new revision, so it's saved.
        self.core.touch();
        match action {
            slash::SlashAction::SetKind(kind) => {
                self.core.doc.blocks[idx].kind = kind.clone();
                self.core.doc.blocks[idx].text = learning_skills_core::RichText::plain("");
                self.core.sel = Some(Sel::caret(Pos { block: block_id, offset: 0 }));
            }
            slash::SlashAction::Table => {
                self.core.doc.blocks[idx].kind = BlockKind::Text;
                self.core.doc.blocks[idx].text = learning_skills_core::RichText::plain("");
                self.core.sel = Some(Sel::caret(Pos { block: block_id, offset: 0 }));
                self.core.insert_table(3, 3);
            }
            slash::SlashAction::PickImage => {
                // An empty paragraph the pictures will take the place of.
                self.core.doc.blocks[idx].kind = BlockKind::Text;
                self.core.doc.blocks[idx].text = learning_skills_core::RichText::plain("");
                self.core.sel = Some(Sel::caret(Pos { block: block_id, offset: 0 }));
                self.pending_pick = true;
            }
            slash::SlashAction::TakePhoto => {
                // An empty paragraph the photo will take the place of.
                self.core.doc.blocks[idx].kind = BlockKind::Text;
                self.core.doc.blocks[idx].text = learning_skills_core::RichText::plain("");
                self.core.sel = Some(Sel::caret(Pos { block: block_id, offset: 0 }));
                self.pending_photo = true;
            }
            slash::SlashAction::StartRecording => {
                // Flip the block to an empty Audio placeholder so the Workspace
                // can find it by id and fill in the path on stop.
                self.core.doc.blocks[idx].kind = BlockKind::Audio {
                    src: String::new(),
                    duration_s: 0.0,
                };
                self.core.doc.blocks[idx].text = learning_skills_core::RichText::plain("");
                self.core.sel = Some(Sel::caret(Pos { block: block_id, offset: 0 }));
                // The Workspace listens for this and spins up a recorder.
                cx_emit_record(self, block_id);
            }
        }
    }
}

// ---- adding pictures ----

impl Editor {
    /// The file picker (several at once); the picked ones go in after the
    /// caret's block. GPUI's picker can't filter by extension, so it lists
    /// every file: `insert_files` skips those that aren't pictures.
    fn pick_images(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Insert".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |ed, cx| ed.insert_files(&paths, None, cx));
            }
        })
        .detach();
    }

    /// Picture files stored and inserted, in order: at gap `at`, or after
    /// the caret's block. Files that aren't pictures by name are ignored;
    /// pictures that can't be taken are named in a notice, the rest go in.
    fn insert_files(&mut self, paths: &[std::path::PathBuf], at: Option<usize>, cx: &mut Context<Self>) {
        let paths: Vec<_> = paths.iter().filter(|p| image::is_picture_name(p)).cloned().collect();
        if paths.is_empty() {
            return;
        }
        // Stored off the main thread (many large pictures took half a
        // second): the place is kept by block id meanwhile.
        let place = self.core.place_for(at);
        cx.emit(EditorEvent::StorePictures { paths, place, rev: self.core.revision() });
    }

    /// Pictures stored in the background, put in at `place` in one undo
    /// step; with `caret`, the caret after them. The last one's id.
    pub(crate) fn put_pictures(&mut self, place: learning_skills_core::PastePlace, kinds: Vec<BlockKind>, caret: bool, cx: &mut Context<Self>) -> Option<BlockId> {
        if kinds.is_empty() {
            return None;
        }
        self.slash = None;
        self.marked = None;
        let last = self.core.insert_blocks_at_place(place, kinds, caret);
        cx.notify();
        last
    }

    /// A photo from the camera (JPEG), stored and put in after the caret's
    /// block, as a picked file would be.
    pub fn insert_photo(&mut self, jpeg: &[u8], cx: &mut Context<Self>) {
        match image::store_image(jpeg, "jpg", Some("photo")) {
            Ok(src) => self.insert_pictures(vec![BlockKind::Image { src, alt: None, width: None }], None, cx),
            Err(e) => self.show_notice(format!("Couldn't add the photo: {e}"), cx),
        }
    }

    fn insert_pictures(&mut self, kinds: Vec<BlockKind>, at: Option<usize>, cx: &mut Context<Self>) {
        if kinds.is_empty() {
            return;
        }
        self.slash = None;
        self.marked = None;
        match at {
            Some(at) => self.core.insert_blocks_at(at, false, kinds),
            None => self.core.insert_blocks(kinds),
        }
        cx.notify();
    }

    /// ⌘V of a clipboard with pictures: picture files copied in the Finder
    /// (each file, not the small preview the Finder adds), else a picture
    /// itself (a screenshot). `false`: nothing of the kind, paste as text.
    fn paste_pictures(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let files: Option<Vec<std::path::PathBuf>> = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::ExternalPaths(p) => Some(p.paths().to_vec()),
            _ => None,
        });
        if let Some(files) = files.filter(|f| !f.is_empty()) {
            // Copied files: the pictures go in; other files are ignored.
            self.insert_files(&files, None, cx);
            return true;
        }
        // Text wins over a picture copied along with it (a web page's).
        if item.text().is_some_and(|t| !t.is_empty()) {
            return false;
        }
        let Some(img) = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(i) => Some(i),
            _ => None,
        }) else {
            return false;
        };
        let ext = match img.format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
            ImageFormat::Webp => "webp",
            ImageFormat::Svg => "svg",
            other => {
                self.show_notice(format!("Couldn't paste the picture: {other:?} isn't taken (png, jpg, gif, webp or svg)"), cx);
                return true;
            }
        };
        match image::store_image(&img.bytes, ext, None) {
            Ok(src) => self.insert_pictures(vec![BlockKind::Image { src, alt: None, width: None }], None, cx),
            Err(e) => self.show_notice(format!("Couldn't paste the picture: {e}"), cx),
        }
        true
    }

    /// Files dragged over the editor at `p`: the gap pictures would go in
    /// and its line, or nothing (not over the editor, or no pictures).
    fn file_drag_over(&mut self, p: Point<Pixels>, paths: &[std::path::PathBuf], inside: bool, cx: &mut Context<Self>) {
        let d = (inside && paths.iter().any(|f| image::is_picture_name(f))).then(|| self.drop_gap(p)).flatten();
        if d != self.file_drop {
            self.file_drop = d;
            cx.notify();
        }
    }

    /// The gap between blocks nearest `p` (by the middle of each block)
    /// and a 2pt line across the column there.
    fn drop_gap(&self, p: Point<Pixels>) -> Option<(usize, Bounds<Pixels>)> {
        let cache = self.text_cache.borrow();
        let boxes = self.images.boxes.borrow();
        // Only the blocks on screen are laid out (dividers have no text):
        // each with its index, so the gap is between real neighbours.
        let spans: Vec<(usize, Pixels, Pixels, Pixels, Pixels)> = self
            .core
            .doc
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let r = boxes.get(&b.id).copied().or_else(|| cache.get(&b.id).map(|l| l.bounds))?;
                Some((i, r.top(), r.bottom(), r.left(), r.right()))
            })
            .collect();
        if spans.is_empty() {
            return None;
        }
        let k = spans.iter().position(|s| p.y < (s.1 + s.2) / 2.).unwrap_or(spans.len());
        let (at, y) = if k == 0 {
            (spans[0].0, spans[0].1 - px(6.))
        } else if k == spans.len() {
            (spans[k - 1].0 + 1, spans[k - 1].2 + px(6.))
        } else {
            (spans[k].0, (spans[k - 1].2 + spans[k].1) / 2.)
        };
        // Text blocks' left and right, the column (a centred picture is
        // narrower).
        let text: Vec<_> = self.core.doc.blocks.iter().filter_map(|b| cache.get(&b.id).map(|l| l.bounds)).collect();
        let left = text.iter().map(|b| b.left()).min().unwrap_or(spans[0].3);
        let right = text.iter().map(|b| b.right()).max().unwrap_or(spans[0].4);
        Some((at, Bounds::new(point(left, y - px(1.)), size(right - left, px(2.)))))
    }

    // ---- list items and code blocks ----

    fn toggle_todo_at(&mut self, id: BlockId, cx: &mut Context<Self>) {
        if self.core.toggle_todo_at(id) {
            cx.notify();
        }
    }

    /// The copy button: the block's text on the clipboard, and a check for
    /// 1.5 s.
    fn copy_code(&mut self, id: BlockId, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.code_copied = Some(id);
        self.code_copied_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
            let _ = this.update(cx, |ed, cx| {
                ed.code_copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The language label clicked: a small field under it. Enter sets the
    /// language (empty: none), as one undo step; Escape or a click
    /// elsewhere closes it unchanged.
    fn edit_code_lang(&mut self, id: BlockId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.core.doc.blocks.iter().find(|b| b.id == id).and_then(|b| match &b.kind {
            BlockKind::Code { lang } => Some(lang.clone().unwrap_or_default()),
            _ => None,
        });
        let Some(cur) = cur else { return };
        let field = cx.new(|cx| {
            let mut f = TextField::new(cx).placeholder("Language, e.g. rust");
            f.set_text(&cur, cx);
            f
        });
        field.update(cx, |f, cx| f.select_all(cx));
        let sub = cx.subscribe_in(&field, window, move |ed, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit { .. } => {
                let lang = field.read(cx).text().to_string();
                ed.close_lang_edit();
                ed.core.set_code_lang(id, Some(&lang));
                window.focus(&ed.focus, cx);
                cx.notify();
            }
            TextFieldEvent::Cancel => {
                ed.close_lang_edit();
                window.focus(&ed.focus, cx);
                cx.notify();
            }
            TextFieldEvent::Changed => {}
        });
        let focus = field.focus_handle(cx);
        self.lang_subs = vec![sub];
        self.lang_edit = Some((id, field, at));
        window.focus(&focus, cx);
        cx.notify();
    }

    fn close_lang_edit(&mut self) {
        self.lang_edit = None;
        self.lang_subs.clear();
    }

    /// What a press at `offset` of `block` would open: a link mark there
    /// (a note link by its target), else `[[…]]` or `[…](…)` written out.
    fn link_hit(&self, block: BlockId, offset: usize) -> Option<render::LinkHit> {
        // A block's text, or a table cell's.
        let text = self.core.text_of(block)?;
        let mark = text
            .spans()
            .find(|(r, _)| r.start <= offset && offset < r.end)
            .or_else(|| text.spans().find(|(r, _)| r.end == offset && offset > 0))
            .and_then(|(_, m)| m.link.clone());
        if let Some(url) = mark {
            return Some(match learning_skills_core::links::NoteLink::from_url(&url) {
                Some(l) => render::LinkHit::Wiki(l.target()),
                None => render::LinkHit::Url(url),
            });
        }
        render::link_at(&text.text, offset)
    }

    /// The pointer moved over the text: the URL of the link under it, if
    /// any, for the tooltip. Only in the window you're using: a window in
    /// the background shows none.
    fn hover_at(&mut self, p: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let url = if self.drag.is_some() || self.resize.is_some() || !window.is_window_active() { None } else { self.link_at(p) };
        let note = url.as_deref().and_then(learning_skills_core::links::NoteLink::from_url).map(|l| l.target());
        self.preview_hovered(note, p, window, cx);
        // A note link's text names where it goes: the note's title (and
        // parent). Only a link to a note that isn't there has a tip.
        let mut found = false;
        let url = url.map(|u| match learning_skills_core::links::NoteLink::from_url(&u) {
            Some(l) => {
                let ix = wikilink::index();
                let note = if l.note.is_empty() { ix.current.and_then(|c| ix.by_id(c)) } else { ix.resolve(&l.note) };
                found = note.is_some();
                match note {
                    Some(n) if n.path.is_empty() => n.title.clone(),
                    Some(n) => format!("{} — in {}", n.title, n.path),
                    None => format!("No note \u{201c}{}\u{201d}", l.note),
                }
            }
            None => u,
        });
        let next = url.map(|u| (u, p));
        let changed = match (&self.link_hover, &next) {
            (Some((a, _)), Some((b, _))) => a != b,
            (None, None) => false,
            _ => true,
        };
        // Follows the pointer only when the link changes, so moving along
        // one link doesn't redraw the note each time.
        if changed {
            self.link_hover = next;
            self.link_hover_note = found;
            cx.notify();
        }
    }

    /// The tip under the pointer: a web link's address, or the warning on
    /// a link to a note that isn't there. A note that's there has none: the
    /// preview shows it (the owner, on 1016: "no need for that").
    pub(crate) fn link_tip(&self) -> Option<&(String, Point<Pixels>)> {
        self.link_hover.as_ref().filter(|_| !self.link_hover_note)
    }

    /// The link under `p`: its run's, or a web address written out.
    fn link_at(&self, p: Point<Pixels>) -> Option<String> {
        let (id, at) = self.char_at(p)?;
        let text = self.core.text_of(id)?;
        let mark = text.spans().find(|(run, _)| run.contains(&at)).and_then(|(_, m)| m.link.clone());
        mark.or_else(|| self.web_address_at(p).map(|(url, _)| url))
    }

    /// The pointer is over a link: the pointing hand.
    pub(crate) fn pointing_hand(&self) -> bool {
        self.link_hover.is_some()
    }

    /// Enter on a link, gx, gd (Vim): the link under the cursor, followed
    /// in this pane. `notes_only` (gd): a web link stays.
    pub(super) fn follow_link_at_cursor(&mut self, notes_only: bool, cx: &mut Context<Self>) {
        let Some(p) = self.vim.cursor(&self.core) else { return };
        let web = || {
            let code = self.core.doc.blocks.iter().any(|b| b.id == p.block && matches!(b.kind, BlockKind::Code { .. }));
            let text = self.core.text_of(p.block).filter(|_| !code)?;
            let r = learning_skills_core::links::web_addresses(text).into_iter().find(|r| r.contains(&p.offset))?;
            Some(render::LinkHit::Url(text.text[r].to_string()))
        };
        match self.link_hit(p.block, p.offset).or_else(web) {
            Some(render::LinkHit::Url(_)) if notes_only => {}
            Some(hit) => self.follow_link(hit, LinkOpen::Here, cx),
            None => {}
        }
    }

    /// The web address written out under `p`, and where it is in its text.
    /// By the character under the pointer, not the caret's place: the empty
    /// space after it is no link.
    fn web_address_at(&self, p: Point<Pixels>) -> Option<(String, std::ops::Range<usize>)> {
        let (id, at) = self.char_at(p)?;
        if self.core.doc.blocks.iter().any(|b| b.id == id && matches!(b.kind, BlockKind::Code { .. })) {
            return None;
        }
        let text = self.core.text_of(id)?;
        let r = learning_skills_core::links::web_addresses(text).into_iter().find(|r| r.contains(&at))?;
        Some((text.text[r.clone()].to_string(), r))
    }

    /// The block or table cell under `p` and where the character there
    /// starts: the one before or after the nearest caret position whose box
    /// holds `p`.
    fn char_at(&self, p: Point<Pixels>) -> Option<(BlockId, usize)> {
        let cache = self.text_cache.borrow();
        let (id, layout) = cache.iter().find(|(_, l)| l.bounds.contains(&p))?;
        let (offset, _) = layout.caret_for(p);
        let t = &self.core.text_of(*id)?.text;
        let before = t.get(..offset)?.char_indices().next_back().map(|(i, _)| i..offset);
        let after = t[offset..].chars().next().map(|c| offset..offset + c.len_utf8());
        let r = [before, after].into_iter().flatten().find(|r| layout.rects_for(r.clone()).iter().any(|b| b.contains(&p)))?;
        Some((*id, r.start))
    }

    // ---- resizing pictures ----

    fn start_resize(&mut self, r: image::Resize, cx: &mut Context<Self>) {
        // The picture is selected while it's resized.
        self.core.sel = Some(Sel::caret(Pos { block: r.id, offset: 0 }));
        self.images.live.set(Some((r.id, r.start)));
        self.resize = Some(r);
        cx.notify();
    }

    fn resize_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(r) = &self.resize else { return };
        let w = r.width_at(f32::from(x));
        if self.images.live.get() != Some((r.id, w)) {
            self.images.live.set(Some((r.id, w)));
            cx.notify();
        }
    }

    /// Released: the new width is saved, as one undo step.
    fn end_resize(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.resize.take() else { return };
        if let Some((id, w)) = self.images.live.take()
            && (w - r.start).abs() >= 0.5
        {
            self.core.set_image_width(id, Some(w.round()));
        }
        cx.notify();
    }

    /// Double click on a handle: the natural size again.
    fn reset_image_width(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.resize = None;
        self.images.live.set(None);
        self.core.set_image_width(id, None);
        cx.notify();
    }

    /// The selection for the AI with its marks: the cells as a table, or
    /// each block's part. Links to locked notes are hidden from it later,
    /// where the locks are known (`ask_about::picked_for_ai`).
    pub(crate) fn selection_picked(&self) -> Option<Picked> {
        if let Some(b) = self.core.cells_block() {
            return Some(Picked::Cells(b));
        }
        let sel = self.core.sel.filter(|s| !s.is_collapsed())?;
        let parts = self.core.selected_ranges(sel);
        parts.iter().any(|(t, r)| !t.text.get(r.clone()).unwrap_or("").trim().is_empty()).then_some(Picked::Text(parts))
    }

    /// Show `msg` at the bottom of the view for a few seconds.
    /// The selection as Ask About Selection takes it: as Copy does
    /// (selected cells as their Markdown table). `None` with nothing
    /// selected.
    pub(crate) fn selection_for_ai(&self) -> Option<String> {
        if let Some(md) = self.core.cells_markdown() {
            return Some(md);
        }
        let sel = self.core.sel.filter(|s| !s.is_collapsed())?;
        Some(self.core.selected_text(sel)).filter(|t| !t.trim().is_empty())
    }

    /// ⌘L, or the right-click's item: the selection to the app, which puts
    /// it on a chip in the AI panel. Nothing selected: nothing.
    pub(crate) fn ask_about_selection(&mut self, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(picked) = self.selection_picked() {
            cx.emit(EditorEvent::AskAboutSelection(picked));
            self.selection_taken(cx);
        }
    }

    /// A command took the selection (⌘L, ␣zp): Vim's Visual ends, as after
    /// an operator. Outside Visual, nothing.
    pub(crate) fn selection_taken(&mut self, cx: &mut Context<Self>) {
        if self.vim.is_visual() {
            self.vim.leave_visual(&mut self.core);
            cx.notify();
        }
    }

    pub(crate) fn show_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        self.post(Notice { msg, how_long: std::time::Duration::from_secs(6), open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// A notice that opens `doc` at `block` when clicked; it stays longer.
    /// (Sync rounds use `queue_notice_opening`.)
    #[cfg(test)]
    pub(crate) fn show_notice_opening(
        &mut self,
        msg: String,
        doc: learning_skills_core::DocId,
        block: BlockId,
        cx: &mut Context<Self>,
    ) {
        self.post(Notice { msg, how_long: std::time::Duration::from_secs(12), open: Some((doc, block)), details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// "Deleted “A”." with Undo (`trash_ui`), for `UNDO_FOR`. It takes the
    /// place at once, even from an earlier Undo.
    pub(crate) fn show_notice_with_undo(&mut self, msg: String, uid: String, cx: &mut Context<Self>) {
        self.post(Notice { msg, how_long: crate::trash_ui::UNDO_FOR, open: None, details: None, copy: None, undo: Some(NoticeUndo::Delete(uid)), folded: Vec::new(), loss: false }, cx);
    }

    /// "Moved “A” to “B”." with Undo, for 8 s; a new move's takes its
    /// place at once (note-menu-move-to.md, step 3).
    pub(crate) fn show_move_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        self.post(Notice { msg, how_long: std::time::Duration::from_secs(8), open: None, details: None, copy: None, undo: Some(NoticeUndo::Move), folded: Vec::new(), loss: false }, cx);
    }

    /// An error in plain words, its technical text behind "Copy details";
    /// it stays longer.
    pub(crate) fn show_notice_with_details(&mut self, msg: String, details: String, cx: &mut Context<Self>) {
        self.post(Notice { msg, how_long: std::time::Duration::from_secs(12), open: None, details: Some(details), copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// A refused link's notice, its target behind "Copy" (link-schemes.md).
    pub(super) fn show_notice_with_copy(&mut self, msg: String, copy: String, cx: &mut Context<Self>) {
        self.post(Notice { msg, how_long: std::time::Duration::from_secs(8), open: None, details: None, copy: Some(copy), undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// A plain notice for `how_long`.
    fn show_notice_for(&mut self, msg: String, how_long: std::time::Duration, cx: &mut Context<Self>) {
        self.post(Notice { msg, how_long, open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// Show `n`; one without Undo waits, in order, while a delete's Undo
    /// has time left.
    fn post(&mut self, n: Notice, cx: &mut Context<Self>) {
        // A delete's Undo can't wait: it shows over a failed save's notice
        // for its time, and that notice comes back after it.
        if self.notice_staying && n.undo.is_some() {
            self.notice_staying = false;
            self.show_now(n, cx);
            return;
        }
        // Behind a failed save's notice, everything else waits, in order.
        if self.notice_staying {
            if !self.notice_waiting.iter().any(|w| w.msg == n.msg && w.details == n.details) {
                self.notice_waiting.push_back(n);
            }
            return;
        }
        if n.undo.is_none() && (self.notice_undo.is_some() || self.notice_undo_move) && !self.notice_leaving {
            // The same plain words again (each sync round's) wait once; an
            // error with its details, or a refused link with its own
            // target, always waits.
            let again = n.details.is_none() && self.notice_waiting.back().is_some_and(|w| w.details.is_none() && w.msg == n.msg && w.open == n.open && w.copy == n.copy);
            if !again {
                self.notice_waiting.push_back(n);
            }
            return;
        }
        self.show_now(n, cx);
    }

    /// A sync round's notice: it waits behind whatever shows (any kind),
    /// in order, and is shown at once if nothing does. One that says
    /// something lost waits ahead of the rest and never folds; nor does
    /// one with a target to copy (links a save kept as words), which
    /// waits after the losses. Of the others at most `WAITING` wait, the
    /// rest counted in the last one, whose click shows what it stands for.
    fn queue(&mut self, n: Notice, cx: &mut Context<Self>) {
        // A loss doesn't wait for a save that may not come: it shows now,
        // and the failed save's notice comes back after it.
        if n.loss && self.notice_staying {
            self.notice_staying = false;
            self.show_now(n, cx);
            return;
        }
        if self.notice.is_none() {
            self.show_now(n, cx);
            return;
        }
        let again = n.details.is_none() && self.notice_waiting.back().is_some_and(|w| w.details.is_none() && w.msg == n.msg && w.open == n.open && w.copy == n.copy);
        if again {
            return;
        }
        if n.loss || n.copy.is_some() {
            let at = self.notice_waiting.iter().position(|w| !w.loss && (n.loss || w.copy.is_none())).unwrap_or(self.notice_waiting.len());
            self.notice_waiting.insert(at, n);
            return;
        }
        if self.notice_waiting.iter().filter(|w| !w.loss && w.copy.is_none()).count() < WAITING {
            self.notice_waiting.push_back(n);
            return;
        }
        // The tail (never a loss or one with a target: those wait ahead)
        // and this one become "and n more".
        let Some(tail) = self.notice_waiting.pop_back() else { return };
        let mut folded = if tail.folded.is_empty() { vec![tail.msg] } else { tail.folded };
        folded.push(n.msg);
        self.notice_waiting.push_back(Notice {
            msg: format!("and {} more changes from sync; see each note", folded.len()),
            how_long: std::time::Duration::from_secs(6),
            open: None,
            details: None,
            copy: None,
            undo: None,
            folded,
            loss: false,
        });
    }

    /// A plain notice that waits its turn (`queue`): the launch's lines,
    /// so none replaces another unseen; the tests' filler.
    pub(crate) fn queue_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        self.queue(Notice { msg, how_long: std::time::Duration::from_secs(6), open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// A sync round's notice that opens `doc` at `block` (`queue`).
    pub(crate) fn queue_notice_opening(&mut self, msg: String, doc: learning_skills_core::DocId, block: BlockId, cx: &mut Context<Self>) {
        self.queue(Notice { msg, how_long: std::time::Duration::from_secs(12), open: Some((doc, block)), details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// A sync round's notice of something lost (a title that lost by
    /// clock, a note kept as a new one), opening `open` if given: always
    /// shown on its own, ahead of the rest (`queue`).
    /// `list`, if any, is what its click shows (many lost titles).
    pub(crate) fn queue_loss(&mut self, msg: String, open: Option<(learning_skills_core::DocId, BlockId)>, list: Vec<String>, cx: &mut Context<Self>) {
        // Many lost titles: the only place they're said, so it stays until
        // he clicks it.
        let how_long = if list.is_empty() { std::time::Duration::from_secs(12) } else { std::time::Duration::MAX };
        self.queue(Notice { msg, how_long, open, details: None, copy: None, undo: None, folded: list, loss: true }, cx);
    }

    /// A notice that says something was lost is showing or waiting: a
    /// notice that can be left unsaid (a changed key's, `moved_keys`)
    /// isn't shown then, so it never replaces or delays one.
    pub(crate) fn loss_showing_or_waiting(&self) -> bool {
        (self.notice.is_some() && self.notice_loss) || self.notice_waiting.iter().any(|w| w.loss)
    }

    /// Tests: the waiting notices' words, in order.
    #[cfg(test)]
    pub(crate) fn waiting_texts(&self) -> Vec<String> {
        self.notice_waiting.iter().map(|n| n.msg.clone()).collect()
    }

    /// Tests: nothing waits any more.
    #[cfg(test)]
    pub(crate) fn forget_waiting(&mut self) {
        self.notice_waiting.clear();
    }

    /// After an Undo's restore: the waiting notices, unless the restore
    /// said something (they follow it then). While a save is failing its
    /// notice comes back instead, a waiting loss first (`notice_ended`
    /// brings the failure's back after it); the others wait behind it.
    pub(crate) fn show_waiting_if_idle(&mut self, cx: &mut Context<Self>) {
        if self.notice.is_some() {
            return;
        }
        if self.not_saved.is_some() && !self.notice_waiting.front().is_some_and(|w| w.loss) {
            self.show_not_saved(cx);
        } else {
            self.show_waiting(cx);
        }
    }

    /// The next waiting notice, if any, once the one before has gone.
    fn show_waiting(&mut self, cx: &mut Context<Self>) {
        if let Some(n) = self.notice_waiting.pop_front() {
            self.show_now(n, cx);
        }
    }

    fn show_now(&mut self, Notice { msg, how_long, open, details, copy, undo, folded, loss }: Notice, cx: &mut Context<Self>) {
        self.notice = Some(msg);
        self.notice_loss = loss;
        self.notice_between = false;
        self.notice_folded = folded;
        self.notice_open = open;
        self.notice_details = details;
        self.notice_copy = copy;
        self.notice_undo_move = matches!(undo, Some(NoticeUndo::Move));
        self.notice_undo = match undo {
            Some(NoticeUndo::Delete(uid)) => Some(uid),
            _ => None,
        };
        self.notice_leaving = false;
        if self.notice_staying {
            // A failed save's: no timer; it goes when a save works.
            self.notice_task = None;
            cx.notify();
            return;
        }
        // With fades off it goes at once at its end.
        let fade = if crate::design::motion::reduced() { std::time::Duration::ZERO } else { crate::design::motion::settle() };
        // One that stays until it's clicked has no end to wait for (and
        // no timer: `Duration::MAX` would overflow the clock).
        if how_long == std::time::Duration::MAX {
            self.notice_task = None;
            cx.notify();
            return;
        }
        self.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(how_long.saturating_sub(fade)).await;
            let _ = this.update(cx, |ed, cx| {
                ed.notice_leaving = true;
                cx.notify();
            });
            cx.background_executor().timer(fade).await;
            let _ = this.update(cx, |ed, cx| ed.notice_ended(cx));
        }));
        cx.notify();
    }

    /// The notice showing has gone (its time is up, or what it offered
    /// can't be done any more): what comes next.
    fn notice_ended(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.notice_open = None;
        self.notice_undo = None;
        self.notice_undo_move = false;
        self.notice_leaving = false;
        // While a save is failing its notice comes back; the
        // others still wait behind it, but a loss gets its turn,
        // with the failure's words between.
        if self.not_saved.is_some() {
            let was_between = self.notice_between;
            let loss_next = self.notice_waiting.front().is_some_and(|w| w.loss);
            if loss_next && was_between {
                self.show_waiting(cx);
            } else if loss_next {
                self.show_not_saved_between(cx);
            } else {
                self.show_not_saved(cx);
            }
        } else {
            self.show_waiting(cx);
        }
        cx.notify();
    }

    /// The note deleted with `uid` is back (restored from Deleted Notes):
    /// its delete's Undo notice goes, so a late press can't fail.
    pub(crate) fn restored(&mut self, uid: &str, cx: &mut Context<Self>) {
        if self.notice_undo.as_deref() == Some(uid) {
            self.notice_task = None;
            self.notice_ended(cx);
        }
    }
}

impl Editor {
    /// What couldn't be saved (`save_health`), or `None` once it all is.
    /// The first time, or with other words, its notice shows and stays;
    /// once saved, "Saved." shows and the notices that waited follow.
    pub(crate) fn set_not_saved(&mut self, now: Option<(String, String)>, cx: &mut Context<Self>) {
        match now {
            Some(w) => {
                // A loss showing (or the words between losses) keeps its
                // time; the failure's notice follows it.
                if self.notice_loss || self.notice_between {
                    self.not_saved = Some(w);
                } else if self.not_saved.as_ref() != Some(&w) || !self.notice_staying {
                    self.not_saved = Some(w.clone());
                    self.show_not_saved(cx);
                }
            }
            None => {
                if self.not_saved.take().is_some() {
                    self.notice_staying = false;
                    // A loss showing keeps its time: "Saved." waits after
                    // it and the losses waiting with it, never folded.
                    if self.notice_loss {
                        let at = self.notice_waiting.iter().position(|w| !w.loss).unwrap_or(self.notice_waiting.len());
                        self.notice_waiting.insert(at, Notice { msg: crate::save_health::SAVED.into(), how_long: std::time::Duration::from_secs(6), open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false });
                        return;
                    }
                    self.show_now(
                        Notice { msg: crate::save_health::SAVED.into(), how_long: std::time::Duration::from_secs(6), open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false },
                        cx,
                    );
                }
            }
        }
    }

    /// An answer to something he just did (Keep with nothing to keep):
    /// over a failed save's notice for its time, as a delete's Undo is;
    /// that notice comes back after it.
    pub(crate) fn show_notice_over_failure(&mut self, msg: String, cx: &mut Context<Self>) {
        self.notice_staying = false;
        self.show_now(Notice { msg, how_long: std::time::Duration::from_secs(6), open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// The failed save's words between two losses, for a while.
    fn show_not_saved_between(&mut self, cx: &mut Context<Self>) {
        let Some((msg, raw)) = self.not_saved.clone() else { return };
        self.notice_staying = false;
        self.show_now(Notice { msg, how_long: std::time::Duration::from_secs(6), open: None, details: Some(raw), copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
        self.notice_between = true;
    }

    /// The failed save's notice again (also from the mark).
    pub(crate) fn show_not_saved(&mut self, cx: &mut Context<Self>) {
        let Some((msg, raw)) = self.not_saved.clone() else { return };
        self.notice_staying = true;
        self.show_now(Notice { msg, how_long: std::time::Duration::MAX, open: None, details: Some(raw), copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
    }

    /// The "Not saved" mark, top right of the note's visible part, while
    /// anything is unsaved; a click shows the notice again.
    pub(super) fn not_saved_mark(&self, viewport: Option<Bounds<Pixels>>, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.not_saved.as_ref()?;
        let v = viewport?;
        Some(
            deferred(
                anchored().position(point(v.right() - px(96.), v.top() + px(8.))).child(
                    div()
                        .id("not-saved-mark")
                        .debug_selector(|| "not-saved-mark".into())
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(crate::design::shape::radius_small()))
                        .bg(color::background())
                        .border_1()
                        .border_color(color::destructive())
                        .text_color(color::destructive())
                        .text_size(px(crate::design::shape::ui_caption()))
                        .cursor_pointer()
                        .on_click(cx.listener(|ed, _, _, cx| ed.show_not_saved(cx)))
                        .child(crate::save_health::MARK),
                ),
            )
            .into_any_element(),
        )
    }
}

/// A notice to show: its words, how long, and what it offers.
struct Notice {
    msg: String,
    how_long: std::time::Duration,
    open: Option<(learning_skills_core::DocId, BlockId)>,
    details: Option<String>,
    /// A refused link's target, behind "Copy".
    copy: Option<String>,
    undo: Option<NoticeUndo>,
    /// "and n more": the words it stands for.
    folded: Vec<String>,
    /// It says something was lost: never folded.
    loss: bool,
}

/// What a notice's Undo undoes.
enum NoticeUndo {
    /// A delete: the note's uid.
    Delete(String),
    /// The last move you made.
    Move,
}

/// At most this many sync notices wait.
const WAITING: usize = 5;

/// Shim: we can't call `cx.emit` directly from `apply_slash` because that
/// method doesn't have `cx`. The real emission happens in `on_key_slash`
/// via the deferred-pattern — we stash a pending record request that the
/// next notify picks up. Keep it simple: use an EditorEvent.
#[cfg(test)]
impl Editor {
    /// "/" › Audio recording, in block `b`.
    pub(crate) fn record_into(&mut self, b: BlockId) {
        self.apply_slash(b, slash::SlashAction::StartRecording);
    }
}

fn cx_emit_record(ed: &mut Editor, block_id: BlockId) {
    ed.pending_record = Some(block_id);
}

impl Editor {
    /// Start or Stop Recording's start (`Workspace::toggle_recording`): an
    /// empty recording at the caret, as "/" › Audio recording puts one (an
    /// empty paragraph becomes it, else it goes in after the caret's
    /// block; at the end with no caret), the caret below it. The
    /// Workspace's next frame starts the recorder (`pending_record`).
    pub(crate) fn record_at_caret(&mut self, cx: &mut Context<Self>) {
        let caret = self.core.sel.map(|s| s.caret.block);
        let at = caret.and_then(|c| self.core.doc.blocks.iter().position(|b| b.id == c));
        // An empty paragraph becomes it, keeping its id, as "/" does.
        if let Some(i) = at {
            let b = &self.core.doc.blocks[i];
            if matches!(b.kind, BlockKind::Text) && b.text.text.is_empty() && b.children.is_empty() {
                let id = b.id;
                self.apply_slash(id, slash::SlashAction::StartRecording);
                cx.notify();
                return;
            }
        }
        // The caret in a child block (in a quote, a toggle, a column):
        // after the top-level block that holds it. No caret: at the end.
        fn holds(b: &learning_skills_core::Block, id: BlockId) -> bool {
            b.id == id || b.children.iter().any(|c| holds(c, id))
        }
        let top = at.or_else(|| caret.and_then(|c| self.core.doc.blocks.iter().position(|b| holds(b, c))));
        let place = top.map_or(self.core.doc.blocks.len(), |i| i + 1);
        if at.is_none() {
            let after = top.unwrap_or(self.core.doc.blocks.len().saturating_sub(1));
            if let Some(id) = self.core.doc.blocks.get(after).map(|b| b.id) {
                self.core.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
            }
        }
        self.core.insert_blocks(vec![BlockKind::Audio { src: String::new(), duration_s: 0.0 }]);
        let made = self.core.doc.blocks.get(place).filter(|b| matches!(b.kind, BlockKind::Audio { .. })).map(|b| b.id);
        if let Some(id) = made {
            cx_emit_record(self, id);
        }
        cx.notify();
    }
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    /// "Full width" on or off: every row runs to the new width at once
    /// (the list measures the rows it draws again each frame).
    /// Draw the note with `look` (the Editor settings) at once: its text
    /// is laid out again, the row at the top of the window kept there.
    pub fn set_look(&mut self, look: text::Look, cx: &mut Context<Self>) {
        if text::look() == look {
            return;
        }
        text::set_look(look);
        self.text_cache.borrow_mut().clear();
        self.tables.forget_widths();
        self.list.remeasure();
        self.hinted_width = None;
        cx.notify();
    }

    /// "Drag Blocks to Move Them" is on here.
    pub fn drags_blocks(&self) -> bool {
        self.drag_blocks
    }

    /// "Drag Blocks to Move Them" on or off, at once.
    pub fn set_block_drag(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.drag_blocks == on {
            return;
        }
        self.drag_blocks = on;
        self.picture_press = None;
        cx.notify();
    }

    pub fn set_full_width(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.full_width == on {
            return;
        }
        self.full_width = on;
        cx.notify();
    }

    /// Tell the list which rows changed since it last laid them out: the
    /// blocks between the unchanged start and end of the note (a row
    /// keeps its measured height while its block is the same). The row at
    /// the top of the window stays put if it changed.
    /// GPUI forgets the rows' estimated heights when the list's width
    /// changes (and at its first layout): the rows not drawn yet then
    /// count as nothing, and the scrollbar's thumb grows, shrinks and
    /// jumps as they're drawn. Here, after the layout, they get their
    /// estimates back (`hint_rows`).
    fn rehint_rows(&mut self, window: &mut Window) {
        let w = self.list.viewport_bounds().size.width;
        if w == px(0.) || self.hinted_width == Some(w) {
            return;
        }
        self.hinted_width = Some(w);
        let _ = self.list.clone().with_uniform_item_height(common_hint(&self.core.doc.blocks, self.picture_column()));
        hint_rows(&self.list, &self.core.doc.blocks, self.picture_column());
        self.end_hinted = None;
        self.hint_end_row();
        // The scrollbar is drawn before this: once more, with the hints.
        window.request_animation_frame();
    }

    /// The end row (the backlinks) counts with about its own height until
    /// it's drawn: hinted again whenever the number of backlinks changes.
    fn hint_end_row(&mut self) {
        let n = self.list.item_count();
        let want = self.backlinks.len();
        if n == 0 || self.end_hinted == Some(want) {
            return;
        }
        self.end_hinted = Some(want);
        let top = self.list.logical_scroll_top();
        self.list.splice(n - 1..n, 1);
        let _ = self.list.clone().with_uniform_item_height(px(end_row_hint(want)));
        self.list.scroll_to(top);
    }

    fn sync_list(&mut self) {
        let _t = crate::frame_log::span("sync_list");
        let blocks = &self.core.doc.blocks;
        let old = &self.list_blocks;
        if self.list.item_count() != old.len() + 2 {
            self.list.reset_with_uniform_height(blocks.len() + 2, common_hint(blocks, self.picture_column()));
            hint_rows(&self.list, blocks, self.picture_column());
            self.end_hinted = None;
            self.list_blocks = blocks.clone();
            self.sizes_asked = false;
            return;
        }
        if old == blocks {
            return;
        }
        let pre = old.iter().zip(blocks).take_while(|(a, b)| a == b).count();
        let room = old.len().min(blocks.len()) - pre;
        let suf = old.iter().rev().zip(blocks.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
        // Rows are blocks shifted by one (the title is row 0).
        let range = 1 + pre..1 + old.len() - suf;
        let count = blocks.len() - suf - pre;
        let top = self.list.logical_scroll_top();
        self.list.splice(range.clone(), count);
        if range.contains(&top.item_ix) {
            self.list.scroll_to(match count {
                0 => ListOffset { item_ix: range.start, offset_in_item: px(0.) },
                _ => ListOffset { item_ix: top.item_ix.min(range.start + count - 1), offset_in_item: top.offset_in_item },
            });
        }
        let new = &blocks[pre..blocks.len() - suf];
        let pictures: Vec<(String, Option<f32>)> = new
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Image { src, width, .. } => Some((src.clone(), *width)),
                _ => None,
            })
            .collect();
        // Rows the edit put in count with their own estimates until they're
        // drawn, as a note's rows do when it opens, not as nothing: an
        // edit off screen (the AI's) doesn't make the note grow as the
        // scroll meets it. A block typed in changes one row, in view.
        // `range.start` is block `pre`'s row (the title is row 0), as in
        // `sizes_came`.
        if count != range.len() || !pictures.is_empty() {
            hint_new_rows(&self.list, range.start, new, self.picture_column());
        }
        self.sizes_asked &= pictures.is_empty();
        self.new_pictures.extend(pictures);
        self.list_blocks = blocks.clone();
    }

    /// Row `ix` of the list: the title, a block, or the foot's margin.
    fn list_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let n = self.core.doc.blocks.len();
        if ix == 0 {
            let header = self.header.clone();
            self.update_title_marks();
            return reading_row(div()
                .pb(px(24.))
                .text_color(color::foreground())
                // The title's own presses (renaming) don't place the caret.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, cx.listener(Editor::on_title_right_press))
                .children(header.map(|h| h(window, cx))), self.full_width)
                .into_any_element();
        }
        if ix > n {
            return self.backlinks_section(cx);
        }
        let row = self.tries_at(ix - 1).filter(|r| r.start == ix - 1).unwrap_or(ix - 1..ix);
        let lit = self.core.doc.blocks.get(row).map_or(0., |b| b.iter().map(|b| self.flash_of(b.id)).fold(0., f32::max));
        let tag = if self.scrolls { "preview" } else { "editor" };
        let id = self.core.doc.blocks.get(ix - 1).map(|b| b.id);
        // A note he can change: each row's grip, on hover only.
        let grip = id.filter(|id| !self.read_only && self.drag_blocks && self.grip_row == Some(*id)).map(|id| self.block_grip(ix - 1, id, cx));
        let moving = id.is_some_and(|id| self.is_moving(id));
        reading_row(div().child(div()
            .id(("block-row", ix))
            // Tests find a row by its place in the list (the title is 0).
            .debug_selector(move || format!("{tag}-row-{ix}"))
            .relative()
            .px(px(32.))
            .text_color(color::page_text())
            .when(!self.read_only, |d| {
                d.on_hover(cx.listener(move |ed, over: &bool, _, cx| {
                    if let Some(id) = id {
                        ed.row_hovered(id, *over, cx)
                    }
                }))
            })
            .when(moving, |d| d.opacity(0.4))
            .children(grip)
            .child(
                div()
                    .rounded(px(crate::design::shape::radius_small()))
                    .when(lit > 0., |d| d.bg(crate::design::alpha(color::flash(), lit)))
                    .child(self.block_element(ix - 1, cx)),
            )), self.full_width)
            .into_any_element()
    }

    /// Block `i`, drawn with this frame's state (`Frame`).
    fn block_element(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(b) = self.core.doc.blocks.get(i) else { return div().into_any_element() };
        let f = &self.frame;
        let Some(look) = f.look else { return div().into_any_element() };
        if let BlockKind::Table(t) = &b.kind {
            return self.table_element(i, b, t, look, cx);
        }
        // Tries at one line: all in the first one's row.
        if let Some(r) = self.tries_at(i) {
            return if r.start == i { self.tries_element(r, look, cx) } else { div().into_any_element() };
        }
        let marked = self.marked.as_ref().filter(|(id, _)| *id == b.id).map(|(_, r)| r.clone());
        let row_end = f.row_end && f.sel.is_some_and(|s| s.caret.block == b.id);
        let extra = render::Extra { number: f.numbers.get(i).copied().flatten(), copied: self.code_copied == Some(b.id), recording: (self.recording == Some(b.id)).then_some(self.recorded_s), clip: self.clips.iter().find(|(id, _)| *id == b.id).map(|(_, c)| *c).unwrap_or_default(), clip_field: self.clip_edit.as_ref().filter(|e| e.id == b.id).map(|e| e.field.clone()), code_scroll: matches!(b.kind, BlockKind::Code { .. }).then(|| self.tables.scroll_handle(b.id)) };
        let geom = self.images.clone();
        let hl = self.code_highlights(b, cx);
        let wavy = self.misspelled(b.id, Some(&b.kind), &b.text);
        let hits = f.search.get(&b.id).cloned().unwrap_or_default();
        render::block(b, i, extra, f.sel, f.span, marked, row_end, self.slash.as_ref(), self.text_cache.clone(), look, &geom, hl, wavy, hits, cx)
    }

    /// A code block's syntax colours, from the cache. Highlighted now if
    /// it's small; a big block (or the first one, before the grammars are
    /// loaded) is highlighted in the background and drawn plain until
    /// then. Only blocks drawn get here: the list lays out only those on
    /// screen.
    fn code_highlights(&self, b: &Block, cx: &mut Context<Self>) -> Option<crate::highlight::Highlights> {
        use crate::highlight::{self, Lookup};
        let BlockKind::Code { lang } = &b.kind else { return None };
        // Plain text (no language, `text`, `mermaid`) costs nothing.
        highlight::lang_token(lang.as_deref())?;
        let dark = crate::theme::dark();
        let bg = color::muted();
        let text = &b.text.text;
        let key = highlight::key(text, lang.as_deref(), dark);
        let mut cache = self.highlights.borrow_mut();
        match cache.lookup(b.id.0, key) {
            Lookup::Ready(h) => return h,
            Lookup::Pending => return None,
            Lookup::Missing => {}
        }
        // Small blocks right away, once their grammar has been used: a
        // grammar's first use compiles it (tens of ms), so a language's
        // first block goes to the background like a big one.
        if text.len() <= highlight::INLINE_MAX && highlight::warm(lang.as_deref()) {
            let _t = crate::frame_log::span("highlight.sync");
            let h = highlight::highlight(text, lang.as_deref(), dark, bg).map(std::rc::Rc::new);
            cache.store(b.id.0, key, h.clone());
            return h;
        }
        cache.pending(b.id.0, key);
        let (id, text, lang) = (b.id.0, text.clone(), lang.clone());
        cx.spawn(async move |this, cx| {
            let h = cx
                .background_executor()
                .spawn(async move { highlight::highlight(&text, lang.as_deref(), dark, bg) })
                .await;
            let _ = this.update(cx, |ed, cx| {
                ed.highlights.borrow_mut().store(id, key, h.map(std::rc::Rc::new));
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Start decoding the pictures a screen above and below what's in view
    /// (the list lays out only what's on screen, give or take `OVERDRAW`),
    /// so scrolling finds them ready. Heights are guessed: a picture's from
    /// its size, a text block's from its length.
    fn preload_pictures(&self, window: &Window, me: EntityId, cx: &mut App) {
        let view = self.list.viewport_bounds();
        let vh = f32::from(view.size.height);
        if vh <= 0. {
            return;
        }
        let column = self.picture_column();
        let scale = window.scale_factor();
        let blocks = &self.core.doc.blocks;
        let top = self.list.logical_scroll_top().item_ix.saturating_sub(1).min(blocks.len());
        let guess = |b: &Block| -> f32 {
            match &b.kind {
                BlockKind::Image { .. } => row_estimate(b, column),
                _ => 28. * (1 + b.text.text.len() / 90) as f32,
            }
        };
        let mut want = |b: &Block| {
            let BlockKind::Image { src, width, .. } = &b.kind else { return };
            if image::is_remote(src) {
                return;
            }
            let p = image::resolve(src);
            let Some((_, Some((w, _)))) = image::known(&p) else { return };
            let shown = width.unwrap_or(w as f32).min(column).max(1.);
            let drawn = if image::is_svg(&p) { (shown - 24.).max(1.) } else { shown };
            image::preload(&p, image::cap(drawn, scale), me, cx);
        };
        // down: what's on screen and a screen more
        let mut y = 0.;
        for b in blocks.iter().skip(top) {
            if y > 2. * vh {
                break;
            }
            want(b);
            y += guess(b);
        }
        // up: a screen
        let mut y = 0.;
        for b in blocks[..top].iter().rev() {
            if y > vh {
                break;
            }
            want(b);
            y += guess(b);
        }
    }

    /// After a frame's layout, if a key, typing or find asked for it:
    /// scroll so the caret is in view, `REVEAL_MARGIN` from the edge. A
    /// caret in a block that isn't laid out brings the block to the top
    /// first and looks again next frame.
    fn apply_reveal(&mut self, window: &mut Window) {
        let Some(tries) = self.reveal.take() else { return };
        let Some(sel) = self.core.sel else { return };
        let view = self.list.viewport_bounds();
        if view.size.height <= px(0.) {
            return;
        }
        let p = sel.caret;
        let row_end = self.caret_at_row_end();
        let line = self.text_cache.borrow().get(&p.block).map(|l| l.line_height);
        let target = self
            .text_cache
            .borrow()
            .get(&p.block)
            .map(|l| Bounds::new(l.caret_position(p.offset, row_end), size(px(2.), l.line_height)))
            .or_else(|| self.images.boxes.borrow().get(&p.block).copied());
        let Some(t) = target else {
            if tries < 3
                && let Some(ix) = self.core.doc.blocks.iter().position(|b| b.id == p.block)
            {
                let ix = self.drawn_in(ix);
                self.list.scroll_to(ListOffset { item_ix: ix + 1, offset_in_item: px(0.) });
                self.reveal = Some(tries + 1);
                window.request_animation_frame();
            }
            return;
        };
        let scrolloff = std::mem::take(&mut self.reveal_scrolloff);
        let margin = match line.filter(|_| scrolloff) {
            // Vim: 10 lines, but at most half the window less the line.
            Some(lh) => (lh * VIM_SCROLLOFF_LINES as f32).min(((view.size.height - lh) / 2.).max(px(0.))),
            None => px(REVEAL_MARGIN).min(view.size.height / 4.),
        };
        let d = if t.top() < view.top() + margin {
            t.top() - (view.top() + margin)
        } else if t.bottom() > view.bottom() - margin {
            // A picture taller than the window: its top, not its bottom.
            (t.bottom() - (view.bottom() - margin)).min(t.top() - (view.top() + margin))
        } else {
            px(0.)
        };
        if d != px(0.) {
            self.scroll_list_by(d);
            window.request_animation_frame();
        }
    }
}


#[cfg(test)]
thread_local! {
    /// Tests: how many frames an editor has drawn (laid out, after its
    /// rows).
    pub(crate) static FRAMES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _t = crate::frame_log::span("editor.render");
        self.slash_follow_caret();
        // The pictures this frame shows and preloads, from here on.
        image::frame_begins(cx.entity_id());
        // A note and a preview (the link's, the search's) both pace.
        if self.note_view || self.scrolls {
            self.pace_frame(window, cx);
        }
        if self.note_view {
            #[cfg(test)]
            crate::frame_log::reported(cx.entity_id());
            if crate::frame_log::on() {
                crate::frame_log::content_height(f32::from(self.list.viewport_bounds().size.height + self.list.max_offset_for_scrollbar().y));
            }
        }
        self.had_focus = self.focus.is_focused(window);
        let read_only = self.read_only;
        let inline = self.inline();
        // A reply's selection shows only while it has the focus (pressing
        // in another reply moves it there).
        let vim_keys = self.vim_commands();
        let sel = self.core.sel.filter(|_| !read_only || self.focus.is_focused(window));
        let cache = self.text_cache.clone();
        // The `[[` popup: its query, and where it goes (under the `[[`, as
        // the last frame drew it).
        self.wiki_refresh();
        if let Some(w) = self.wiki.as_mut()
            && let Some(l) = cache.borrow().get(&w.block)
        {
            let p = l.caret_position(w.start, false);
            w.at = Some(point(p.x - px(4.), p.y + l.line_height + px(4.)));
        }
        if let Some(id) = self.outline_wanted.take() {
            cx.emit(EditorEvent::NeedOutline(id));
        }
        // The "/" menu: below its block's line or above it, as the last
        // frame drew it, and only as tall as there's room.
        if let Some(s) = self.slash.as_mut() {
            let line = cache.borrow().get(&s.block_id).map(|l| l.bounds);
            (s.max_h, s.at) = slash::place(&s.query, line, f32::from(window.viewport_size().height));
        }
        let wiki_popup = self.wiki_popup(cx);
        // Where the format bar goes, from the same layouts.
        self.format_bar_settle();
        let bar_anchor = self.format_bar_anchor_now();
        // Layouts are this frame's: a block scrolled away keeps none, so
        // clicks and the caret never use where it was drawn before.
        cache.borrow_mut().clear();
        self.vim_settle();
        let vim_caret = (self.vim_commands() && self.focus.is_focused(window))
            .then(|| self.vim.cursor(&self.core))
            .flatten();
        let look = render::Look { read_only, drag_blocks: !read_only && self.drag_blocks, compact: inline, scale: window.scale_factor(), vim_caret, focused: self.focus.is_focused(window), text: self.text_color };
        // Pictures record where they're drawn again this frame.
        self.images.boxes.borrow_mut().clear();
        // A block drag that ended elsewhere (let go outside the editor):
        // nothing moved, nothing faded.
        if self.block_drag.is_some() && !cx.has_active_drag() {
            self.block_drag = None;
            self.block_drop = None;
        }
        let drop_line = self.file_drop.or(self.block_drop).map(|(_, b)| b);
        let notice = self.notice.clone();
        let notice_open = self.notice_open;
        let notice_folded = (!self.notice_folded.is_empty()).then(|| self.notice_folded.join("\n"));
        let notice_details = self.notice_details.clone();
        let notice_copy = self.notice_copy.clone();
        let notice_undo = self.notice_undo.clone();
        let notice_undo_move = self.notice_undo_move;
        let notice_leaving = self.notice_leaving;
        let context_menu = self.context_menu(cx).or_else(|| self.grip_menu(cx));
        let viewport = (!inline).then(|| self.list.viewport_bounds()).filter(|v| v.size.height > px(0.));
        // Numbered items' numbers, for the whole note at once.
        let numbers = learning_skills_core::list::ordered_numbers(&self.core.doc.blocks);
        let lang_popover = self.lang_edit.as_ref().map(|(_, f, at)| (f.clone(), *at));
        let format_bar = self.format_bar(self.focus.is_focused(window), bar_anchor, viewport, cx);
        let link_tip = self.link_tip().cloned().filter(|_| !link_preview::showing(window, cx));
        // The selection in document order, by block index, for painting.
        let index_of = |id: BlockId| self.core.doc.blocks.iter().position(|b| b.id == id);
        let span = sel.filter(|s| !s.is_collapsed()).and_then(|s| {
            let (a, b) = self.core.ordered(s);
            Some((index_of(a.block)?, a.offset, index_of(b.block)?, b.offset))
        });
        let dragging = self.drag.is_some() || self.tables.resize.is_some();
        let row_end = self.caret_at_row_end();
        let entity = cx.entity();
        if !inline {
            self.sync_list();
            self.size_pictures(window, cx);
            self.preload_pictures(window, cx.entity_id(), cx);
        } else {
            self.size_pictures(window, cx);
        }
        self.hint_end_row();
        let mut search: std::collections::HashMap<BlockId, Vec<std::ops::Range<usize>>> = Default::default();
        if self.vim.on && !read_only {
            for (id, r) in self.vim.search_hits(&self.core) {
                search.entry(id).or_default().push(r);
            }
        }
        for (id, r) in &self.marks {
            search.entry(*id).or_default().extend(r.iter().cloned());
        }
        self.frame = Frame { sel, span, row_end, numbers: numbers.clone(), look: Some(look), search };
        // Outer = scroll container (bounded by parent), no flex. Inner =
        // flex-col of content. gpui wants scroll and flex layout on
        // different divs to behave reliably.
        // No scroll here — the Workspace wraps us in a scroll container.
        // Our root is a flex-col that just holds the content; the wrapping
        // scroll div handles overflow.
        div()
            .id("editor-root")
            .w_full()
            .when(!inline, |d| d.flex_1().min_h_0().size_full().flex().flex_col())
            .track_focus(&self.focus)
            .key_context(if vim_keys { vim::CONTEXT } else { "Editor" })
            .on_key_down(cx.listener(Self::vim_key_down))
            .on_action(cx.listener(|ed, _: &vim::CtrlR, w, cx| ed.run_vim(VimKey::ctrl('r'), w, cx)))
            .on_action(cx.listener(|ed, _: &vim::CtrlD, w, cx| ed.run_vim(VimKey::ctrl('d'), w, cx)))
            .on_action(cx.listener(|ed, _: &vim::CtrlU, w, cx| ed.run_vim(VimKey::ctrl('u'), w, cx)))
            .on_action(cx.listener(|ed, _: &vim::CtrlE, w, cx| ed.run_vim(VimKey::ctrl('e'), w, cx)))
            .on_action(cx.listener(|ed, _: &vim::CtrlY, w, cx| ed.run_vim(VimKey::ctrl('y'), w, cx)))
            .on_action(cx.listener(|ed, _: &vim::CtrlO, w, cx| ed.run_vim(VimKey::ctrl('o'), w, cx)))
            .on_action(cx.listener(|ed, _: &vim::CtrlI, w, cx| ed.run_vim(VimKey::ctrl('i'), w, cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.history_step(false, cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.history_step(true, cx)))
            .on_action(cx.listener(|this, _: &AskAboutSelection, _, cx| this.ask_about_selection(cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                // Selected cells: as TSV, and as a Markdown table for a
                // paste outside a table.
                if let (Some(tsv), Some(md)) = (this.core.cells_tsv(), this.core.cells_markdown()) {
                    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(tsv, md));
                    return;
                }
                let Some(sel) = this.core.sel else { return };
                if sel.is_collapsed() {
                    // A selected picture copies as its Markdown.
                    if let Some(md) = this.core.caret_block_source() {
                        cx.write_to_clipboard(ClipboardItem::new_string(crate::reply_pictures::for_copy(md)));
                    }
                    return;
                }
                // A reply's drawn SVG: its source, never its file's path.
                let text = crate::reply_pictures::for_copy(this.core.selected_text(sel));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                if this.read_only {
                    return;
                }
                if let (Some(tsv), Some(md)) = (this.core.cells_tsv(), this.core.cells_markdown()) {
                    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(tsv, md));
                    this.core.cells_clear();
                    cx.notify();
                    return;
                }
                let Some(sel) = this.core.sel else { return };
                if sel.is_collapsed() { return; }
                let text = this.core.selected_text(sel);
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.core.delete_selection();
                this.reveal = Some(0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                if this.read_only {
                    return;
                }
                let Some(item) = cx.read_from_clipboard() else { return };
                if this.paste_pictures(&item, cx) {
                    return;
                }
                let Some(mut text) = item.text() else { return };
                // Cells copied here, pasted outside a table: a table again.
                if this.core.caret_cell().is_none()
                    && let Some(md) = item.metadata().filter(|m| m.starts_with('|'))
                {
                    text = md.clone();
                }
                // `[[…]]` on its own: a link, showing the note's title.
                if !this.paste_link(&text) {
                    this.core.paste(&text);
                }
                this.reveal = Some(0);
                cx.notify();
            }))
            // ⌘⇧V: the text as it is, no Markdown read (`**` stays `**`).
            .on_action(cx.listener(|this, _: &PastePlain, _, cx| {
                if this.read_only {
                    return;
                }
                let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
                this.core.paste_plain(&text);
                this.reveal = Some(0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenContextMenu, window, cx| this.open_menu_from_keys(window, cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                if this.read_only || !this.focus.is_focused(window) {
                    cx.propagate();
                } else {
                    this.open_find(window, cx);
                }
            }))
            .on_action(cx.listener(|ed, _: &Enter, w, cx| ed.key(Key::Enter, w, cx)))
            .on_action(cx.listener(|ed, _: &ShiftEnter, w, cx| ed.key(Key::ShiftEnter, w, cx)))
            .on_action(cx.listener(|ed, _: &Backspace, w, cx| ed.key(Key::Backspace, w, cx)))
            .on_action(cx.listener(|ed, _: &Delete, w, cx| ed.key(Key::Delete, w, cx)))
            .on_action(cx.listener(|ed, _: &DeleteWordBack, w, cx| ed.key(Key::DeleteWordBack, w, cx)))
            .on_action(cx.listener(|ed, _: &DeleteWordForward, w, cx| ed.key(Key::DeleteWordForward, w, cx)))
            .on_action(cx.listener(|ed, _: &DeleteToLineStart, w, cx| ed.key(Key::DeleteToLineStart, w, cx)))
            .on_action(cx.listener(|ed, _: &Tab, w, cx| ed.key(Key::Tab, w, cx)))
            .on_action(cx.listener(|ed, _: &ShiftTab, w, cx| ed.key(Key::ShiftTab, w, cx)))
            .on_action(cx.listener(|ed, _: &MoveLeft, w, cx| ed.key(Key::Left, w, cx)))
            .on_action(cx.listener(|ed, _: &MoveRight, w, cx| ed.key(Key::Right, w, cx)))
            .on_action(cx.listener(|ed, _: &MoveUp, w, cx| ed.key(Key::Up, w, cx)))
            .on_action(cx.listener(|ed, _: &MoveDown, w, cx| ed.key(Key::Down, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectLeft, w, cx| ed.key(Key::SelectLeft, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectRight, w, cx| ed.key(Key::SelectRight, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectUp, w, cx| ed.key(Key::SelectUp, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectDown, w, cx| ed.key(Key::SelectDown, w, cx)))
            .on_action(cx.listener(|ed, _: &WordLeft, w, cx| ed.key(Key::WordLeft, w, cx)))
            .on_action(cx.listener(|ed, _: &WordRight, w, cx| ed.key(Key::WordRight, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectWordLeft, w, cx| ed.key(Key::SelectWordLeft, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectWordRight, w, cx| ed.key(Key::SelectWordRight, w, cx)))
            .on_action(cx.listener(|ed, _: &LineStart, w, cx| ed.key(Key::LineStart, w, cx)))
            .on_action(cx.listener(|ed, _: &LineEnd, w, cx| ed.key(Key::LineEnd, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectLineStart, w, cx| ed.key(Key::SelectLineStart, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectLineEnd, w, cx| ed.key(Key::SelectLineEnd, w, cx)))
            .on_action(cx.listener(|ed, _: &DocStart, w, cx| ed.key(Key::DocStart, w, cx)))
            .on_action(cx.listener(|ed, _: &DocEnd, w, cx| ed.key(Key::DocEnd, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectToDocStart, w, cx| ed.key(Key::SelectToDocStart, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectToDocEnd, w, cx| ed.key(Key::SelectToDocEnd, w, cx)))
            .on_action(cx.listener(|ed, _: &SelectAll, w, cx| ed.key(Key::SelectAll, w, cx)))
            .on_action(cx.listener(|ed, _: &Bold, w, cx| ed.key(Key::Bold, w, cx)))
            .on_action(cx.listener(|ed, _: &Italic, w, cx| ed.key(Key::Italic, w, cx)))
            .on_action(cx.listener(|ed, _: &Underline, w, cx| ed.key(Key::Underline, w, cx)))
            .on_action(cx.listener(|ed, _: &Strike, w, cx| ed.key(Key::Strike, w, cx)))
            .on_action(cx.listener(|ed, _: &InlineCode, w, cx| ed.key(Key::InlineCode, w, cx)))
            .on_action(cx.listener(|ed, _: &TurnText, w, cx| ed.key(Key::TurnText, w, cx)))
            .on_action(cx.listener(|ed, _: &TurnH1, w, cx| ed.key(Key::TurnH1, w, cx)))
            .on_action(cx.listener(|ed, _: &TurnH2, w, cx| ed.key(Key::TurnH2, w, cx)))
            .on_action(cx.listener(|ed, _: &TurnH3, w, cx| ed.key(Key::TurnH3, w, cx)))
            .on_action(cx.listener(|ed, _: &TurnNumbered, w, cx| ed.key(Key::TurnNumbered, w, cx)))
            .on_action(cx.listener(|ed, _: &TurnBullet, w, cx| ed.key(Key::TurnBullet, w, cx)))
            .on_action(cx.listener(|ed, _: &ToggleTodo, w, cx| ed.key(Key::ToggleTodo, w, cx)))
            .on_action(cx.listener(|ed, _: &Escape, w, cx| ed.key(Key::Escape, w, cx)))
            .on_action(cx.listener(|ed, _: &MoveBlockUp, w, cx| ed.key(Key::BlockUp, w, cx)))
            .on_action(cx.listener(|ed, _: &MoveBlockDown, w, cx| ed.key(Key::BlockDown, w, cx)))
            // Text comes from the platform's input method while we have
            // the focus (typing, accents, compositions, emoji, dictation).
            // Outside Vim's Insert there's no input handler: keys are
            // commands, never text.
            .when(!read_only && !vim_keys, |d| {
                d.child({
                    let focus = self.focus.clone();
                    let entity = cx.entity();
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                        },
                    )
                    .absolute()
                    .size_0()
                })
            })
            .relative()
            .children(
                self.find
                    .as_ref()
                    .zip(self.find_field.clone())
                    .map(|(state, field)| find_box(state, field)),
            )
            // A resize handle held: follow the mouse anywhere in the window.
            .when(self.resize.is_some(), |d| {
                let entity = cx.entity();
                d.cursor(CursorStyle::ResizeLeftRight).child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |ed, cx| match ev.pressed_button {
                                        Some(MouseButton::Left) => ed.resize_to(ev.position.x, cx),
                                        _ => ed.end_resize(cx),
                                    });
                                }
                            });
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                                    e.update(cx, |ed, cx| ed.end_resize(cx));
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .when(self.scrub.is_some(), |d| d.child(clip_block::follow(cx.entity())))
            // Blocks dragged by their grip: scroll near the edges each frame.
            .when(self.block_drag.is_some(), |d| {
                let me = cx.entity();
                d.child(
                    canvas(|_, _, _| {}, move |_, _, window, cx| me.update(cx, |ed, cx| ed.block_autoscroll(window, cx)))
                        .absolute()
                        .size_0(),
                )
            })
            // The scroll offset this frame is drawn at, for the format bar.
            .child({
                let (list, painted) = (self.list.clone(), self.format_bar.painted_scroll.clone());
                canvas(|_, _, _| {}, move |_, _, _, _| painted.set(Some(list.scroll_px_offset_for_scrollbar().y)))
                    .absolute()
                    .size_0()
            })
            // The button that went down in the note comes up, wherever it is.
            .when(self.format_bar.pressed, |d| {
                let e = cx.entity();
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let e = e.clone();
                            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                                    e.update(cx, |ed, cx| {
                                        ed.format_bar.pressed = false;
                                        cx.notify();
                                    });
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            // While a press is held: follow the mouse anywhere in the window
            // (and notice a release outside it), and auto-scroll each frame.
            .when(dragging, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, cx| {
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |ed, cx| match ev.pressed_button {
                                        Some(MouseButton::Left) => ed.drag_to(ev.position, cx),
                                        // The button went up somewhere we didn't see.
                                        _ => ed.end_drag(None, cx),
                                    });
                                }
                            });
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                                    e.update(cx, |ed, cx| ed.end_drag(Some(ev.position), cx));
                                }
                            });
                            entity.update(cx, |ed, cx| ed.autoscroll(window, cx));
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .child(
                div()
                    .id("editor-content")
                    .flex()
                    .flex_col()
                    .w_full()
                    .when(!inline, |d| d.flex_1().min_h_0())
                    // One press handler for all the content, margins and the
                    // gaps between blocks included.
                    .on_mouse_down(MouseButton::Left, cx.listener(Editor::on_press))
                    // The release in the note, heard even before a frame has
                    // put the window's listener for it (a quick click).
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|ed, _, _, cx| {
                            if ed.format_bar.pressed {
                                ed.format_bar.pressed = false;
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_down(MouseButton::Right, cx.listener(Editor::on_right_press))
                    // Over a link (the one the tooltip names): the pointing
                    // hand, as on the sidebar's rows; a click follows it.
                    .when(self.pointing_hand(), |d| d.cursor(CursorStyle::PointingHand))
                    // A link under the pointer shows its URL.
                    .on_mouse_move(cx.listener(|ed, ev: &MouseMoveEvent, window, cx| ed.hover_at(ev.position, window, cx)))
                    .on_hover(cx.listener(|ed, hovered: &bool, window, cx| {
                        if !*hovered && ed.link_hover.take().is_some() {
                            cx.notify();
                        }
                        if !*hovered {
                            ed.preview_left(window, cx);
                        }
                    }))
                    // The note behind scrolled: an open link preview closes.
                    .on_scroll(cx.listener(|ed, _: &gpui::ScrollEvent, window, cx| ed.preview_behind_scrolled(window, cx)))
                    // A release can arrive before the frame that registers
                    // the window-level listeners.
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|ed, ev: &MouseUpEvent, _, cx| {
                            ed.end_scrub(Some(ev.position.x), cx);
                            ed.end_drag(Some(ev.position), cx)
                        }),
                    )
                    // Picture files from the Finder: the line shows where
                    // they'll land; dropped, they go in there.
                    .when(!read_only, |d| {
                        d.on_drag_move::<ExternalPaths>(cx.listener(|ed, ev: &DragMoveEvent<ExternalPaths>, _, cx| {
                            let p = ev.event.position;
                            let paths = ev.drag(cx).paths().to_vec();
                            ed.file_drag_over(p, &paths, ev.bounds.contains(&p), cx);
                        }))
                        .on_drop(cx.listener(|ed, paths: &ExternalPaths, _, cx| {
                            let at = ed.file_drop.take().map(|(at, _)| at);
                            ed.insert_files(paths.paths(), at, cx);
                        }))
                        // Blocks by their grip: the line where they'll
                        // land; let go, they move there.
                        .on_drag_move::<BlockDrag>(cx.listener(|ed, ev: &DragMoveEvent<BlockDrag>, window, cx| {
                            let (p, bounds) = (ev.event.position, ev.bounds);
                            let drag = ev.drag(cx).clone();
                            ed.block_drag_over(&drag, p, bounds, cx);
                            // A picture held: the closed hand.
                            if drag.picture && ed.block_drag.is_some() {
                                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                            }
                        }))
                        .on_drop(cx.listener(|ed, drag: &BlockDrag, _, cx| ed.block_dropped(drag, cx)))
                    })
                    // A note: only the rows on screen are laid out.
                    .when(!inline, |d| {
                        d.child(list(self.list.clone(), cx.processor(Self::list_row)).size_full())
                            .child(crate::design::scroll::bar("note-bar", self.list.clone()))
                    })
                    // A reply: every block (its panel scrolls it).
                    .when(inline, |d| {
                        d.text_color(color::page_text())
                            .children((0..self.core.doc.blocks.len()).map(|i| self.block_element(i, cx)).collect::<Vec<_>>())
                    }),
            )
            // The note's wheel, and a preview's, paced (`design::pace`).
            .when(self.note_view || self.scrolls, |d| d.child(self.pace_listener(cx)))
            // After this frame's layout: keep the caret in view.
            .when(!inline, |d| {
                let entity = cx.entity();
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, cx| {
                            #[cfg(test)]
                            FRAMES.with(|f| f.set(f.get() + 1));
                            entity.update(cx, |ed, cx| {
                                ed.rehint_rows(window);
                                ed.vim_after_scroll(window);
                                // No picture shown anywhere: a timer, then fewer kept.
                                image::frame_done(cx);
                                ed.apply_reveal(window);
                                // The rows drawn have asked for their checks.
                                if !ed.read_only {
                                    ed.spell_kick(cx);
                                }
                            })
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .when_some(lang_popover, |d, (field, at)| {
                d.child(deferred(
                    anchored().position(point(at.x - px(160.), at.y + px(14.))).child(crate::design::motion::fade_in(
                        div()
                            .w(px(180.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(color::popover())
                            .shadow(crate::design::shadow::popover())
                            .border_1()
                            .border_color(color::border())
                            .text_size(px(crate::design::shape::ui_text()))
                            .text_color(color::foreground())
                            // Clicks inside stay in the field.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(field),
                        "lang-popover-fade",
                    )),
                ))
            })
            .when_some(link_tip, |d, (url, at)| {
                d.child(deferred(
                    anchored().position(point(at.x + px(10.), at.y + px(18.))).child(crate::design::tooltip::bubble(url)),
                ))
            })
            .when_some(drop_line, |d, line| {
                d.child(deferred(
                    anchored()
                        .position(line.origin)
                        .child(div().debug_selector(|| "drop-line".into()).w(line.size.width).h(line.size.height).rounded(px(1.)).bg(color::ring())),
                ))
            })
            .when_some(context_menu, |d, m| d.child(m))
            .children(self.alt_text_dialog(window, cx))
            .children(format_bar)
            .children(wiki_popup)
            .children(self.vim_badge(viewport))
            .children(self.not_saved_mark(viewport, cx))
            .when_some(notice, |d, msg| {
                // Bottom left of the visible part of the note.
                let at = viewport
                    .map(|v| point(v.left() + px(24.), v.bottom() - px(64.)))
                    .unwrap_or(point(px(24.), px(24.)));
                let toast = crate::design::toast(div().id("notice").debug_selector(|| "notice".into()).max_w(px(520.)))
                    .child(msg)
                    .when_some(notice_details, |d, details| {
                        d.flex().items_center().gap(px(12.)).child(
                            div()
                                .id("notice-copy-details")
                                .flex_none()
                                .text_color(color::link())
                                .cursor_pointer()
                                .child("Copy Details")
                                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(details.clone()))),
                        )
                    })
                    // A refused link: its target as text, and Copy.
                    .when_some(notice_copy, |d, target| {
                        let shown: String = if target.chars().count() > 120 { target.chars().take(119).chain(['\u{2026}']).collect() } else { target.clone() };
                        d.flex().items_center().gap(px(12.)).child(div().min_w_0().truncate().text_color(color::muted_foreground()).child(shown)).child(
                            div()
                                .id("notice-copy")
                                .debug_selector(|| "notice-copy".into())
                                .flex_none()
                                .text_color(color::link())
                                .cursor_pointer()
                                .child("Copy")
                                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(target.clone()))),
                        )
                    })
                    .when_some(notice_undo, |d, uid| {
                        d.flex().items_center().gap(px(12.)).child(
                            div()
                                .id("notice-undo")
                                .debug_selector(|| "notice-undo".into())
                                .flex_none()
                                .text_color(color::link())
                                .cursor_pointer()
                                .child("Undo")
                                .on_click(cx.listener(move |ed, _, _, cx| {
                                    ed.notice = None;
                                    ed.notice_undo = None;
                                    // The waiting notices come after the
                                    // restore (`show_waiting_if_idle`).
                                    cx.emit(EditorEvent::UndoDelete(uid.clone()));
                                    cx.notify();
                                })),
                        )
                    })
                    .when(notice_undo_move, |d| {
                        d.flex().items_center().gap(px(12.)).child(
                            div()
                                .id("notice-undo")
                                .debug_selector(|| "notice-undo".into())
                                .flex_none()
                                .text_color(color::link())
                                .cursor_pointer()
                                .child("Undo")
                                .on_click(cx.listener(|ed, _, _, cx| {
                                    ed.notice = None;
                                    ed.notice_undo_move = false;
                                    cx.emit(EditorEvent::UndoMove);
                                    cx.notify();
                                })),
                        )
                    })
                    // "and n more": a click shows what it stands for.
                    .when_some(notice_folded, |d, list| {
                        d.cursor_pointer().on_click(cx.listener(move |ed, _, _, cx| {
                            ed.show_now(Notice { msg: list.clone(), how_long: std::time::Duration::from_secs(12), open: None, details: None, copy: None, undo: None, folded: Vec::new(), loss: false }, cx);
                        }))
                    })
                    .when_some(notice_open, |d, (doc, block)| {
                        d.cursor_pointer().on_click(cx.listener(move |ed, _, _, cx| {
                            ed.notice = None;
                            ed.notice_open = None;
                            // The next one at once, not at the old timer's end.
                            ed.notice_task = None;
                            ed.notice_leaving = false;
                            ed.show_waiting(cx);
                            cx.emit(EditorEvent::OpenBacklink { doc, block, background: false });
                        }))
                    });
                // Fades in as it comes, and out as it goes.
                let toast = if notice_leaving {
                    crate::design::motion::fade_out(toast, "notice-out")
                } else {
                    crate::design::motion::settle_in(toast, "notice-in")
                };
                d.child(deferred(anchored().position(at).child(toast)))
            })
    }
}

/// Absolute-positioned find box top-right of the editor: the query field
/// (`open_find` wires its events) and the hit counter.
fn find_box(state: &FindState, field: Entity<TextField>) -> AnyElement {
    let count = state.hits.len();
    let counter = if count == 0 {
        if state.query.is_empty() {
            String::new()
        } else {
            "no matches".into()
        }
    } else {
        format!("{} of {}", state.cursor + 1, count)
    };
    div()
        .absolute()
        .top(px(8.))
        .right(px(16.))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(color::toast_surface())
        .border_1()
        .border_color(color::border())
        .text_size(px(crate::design::shape::ui_text()))
        .child(div().w(px(180.)).text_color(color::foreground()).child(field))
        .child(
            div()
                .text_size(px(crate::design::shape::ui_caption()))
                .text_color(color::muted_foreground())
                .child(counter),
        )
        .into_any_element()
}

/// A double / triple press's drag: the unit (word or block) first pressed
/// stays selected, and the selection grows outward by whole units to the
/// one under the mouse. `origin` and `under` are (start, end) positions,
/// compared in document order. Returns (anchor, head): before the first
/// unit, anchor at its end and head at the start of the one under the
/// mouse; after it, anchor at its start and head at that one's end;
/// inside it, just the first unit.
fn extend_by_unit<T: Ord + std::marker::Copy>(origin: (T, T), under: (T, T)) -> (T, T) {
    if under.0 < origin.0 {
        (origin.1, under.0)
    } else if under.1 > origin.1 {
        (origin.0, under.1)
    } else {
        origin
    }
}

#[cfg(test)]
mod tests {
    use super::extend_by_unit;
    use learning_skills_core::editor::word_at as word_bounds;

    // Positions are (block index, offset), as `drag_to` passes them.
    type P = (usize, usize);

    /// Word granularity in one line: the original word, then the word
    /// under the mouse at `offset`.
    fn word_drag(text: &str, pressed: usize, mouse: usize) -> (P, P) {
        let (a, b) = word_bounds(text, pressed);
        let (c, d) = word_bounds(text, mouse);
        extend_by_unit(((0, a), (0, b)), ((0, c), (0, d)))
    }

    #[test]
    fn word_drag_forward_keeps_the_first_word() {
        let t = "alpha beta gamma";
        // Pressed on "beta" (6..10), mouse in "gamma" (11..16).
        assert_eq!(word_drag(t, 7, 13), ((0, 6), (0, 16)));
    }

    #[test]
    fn word_drag_backward_anchors_at_the_first_words_end() {
        let t = "alpha beta gamma";
        // Pressed on "beta", mouse in "alpha" (0..5).
        assert_eq!(word_drag(t, 7, 2), ((0, 10), (0, 0)));
    }

    #[test]
    fn word_drag_inside_the_first_word_selects_just_it() {
        let t = "alpha beta gamma";
        assert_eq!(word_drag(t, 7, 9), ((0, 6), (0, 10)));
    }

    #[test]
    fn word_drag_across_blocks() {
        // Pressed on a word at 4..8 of block 2; mouse on a word in block 0
        // or block 3.
        let origin = ((2, 4), (2, 8));
        assert_eq!(extend_by_unit(origin, ((0, 10), (0, 15))), ((2, 8), (0, 10)));
        assert_eq!(extend_by_unit(origin, ((3, 0), (3, 3))), ((2, 4), (3, 3)));
    }

    #[test]
    fn block_drag_extends_by_whole_blocks() {
        // Block 1 (12 bytes) triple-pressed.
        let origin = ((1, 0), (1, 12));
        // Down into block 3 (len 7): whole of block 3.
        assert_eq!(extend_by_unit(origin, ((3, 0), (3, 7))), ((1, 0), (3, 7)));
        // Up into block 0 (len 5): from block 1's end to block 0's start.
        assert_eq!(extend_by_unit(origin, ((0, 0), (0, 5))), ((1, 12), (0, 0)));
        // Still in block 1.
        assert_eq!(extend_by_unit(origin, ((1, 0), (1, 12))), origin);
    }

    #[test]
    fn empty_block_counts_as_a_unit() {
        let origin = ((1, 0), (1, 0));
        assert_eq!(extend_by_unit(origin, ((2, 0), (2, 0))), ((1, 0), (2, 0)));
        assert_eq!(extend_by_unit(origin, ((0, 0), (0, 0))), ((1, 0), (0, 0)));
    }
}

#[cfg(test)]
#[path = "fades_tests.rs"]
mod fades_tests;

#[cfg(test)]
#[path = "picture_paths_tests.rs"]
mod picture_paths_tests;
