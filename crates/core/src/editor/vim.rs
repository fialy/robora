//! Adapted from Quiet.md, Copyright (c) 2026 s1dashu, MIT
//!
//! Vim mode's state machine: modes, the count, a pending operator or
//! prefix, the register and `.`. No GUI here: keys arrive as [`VimKey`]s,
//! the text changes only through [`Core`] (each change behind a
//! checkpoint, an Insert session as one undo group), and what needs the
//! layout (moving by laid-out rows, half a screen) goes back to the editor
//! as a [`ViewCmd`].
//!
//! Positions are worked out on a flat view of the note ([`Flat`]): the
//! blocks' texts joined by `\n`, pictures and dividers as empty lines. So
//! a "line" is a block, or the text between two `\n`s inside one (a
//! paragraph with line breaks, a code block), and motions run across
//! blocks as they do across lines in Vim.

use super::sel::{clamp_boundary, step_back, step_forward};
use super::{Core, Pos, Sel};
use crate::{Block, BlockId, BlockKind, RichText};

/// Counts past this are cut down (a stray `99999x` mustn't hang the app).
const MAX_COUNT: usize = 9999;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    /// `v`: by character, both ends included.
    Visual,
    /// `V`: whole lines.
    VisualLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
}

impl Op {
    fn key(self) -> char {
        match self {
            Op::Delete => 'd',
            Op::Change => 'c',
            Op::Yank => 'y',
            Op::Indent => '>',
            Op::Outdent => '<',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindKind {
    /// `f`
    To,
    /// `t`
    Till,
    /// `F`
    BackTo,
    /// `T`
    BackTill,
}

impl FindKind {
    fn reversed(self) -> Self {
        match self {
            FindKind::To => FindKind::BackTo,
            FindKind::Till => FindKind::BackTill,
            FindKind::BackTo => FindKind::To,
            FindKind::BackTill => FindKind::Till,
        }
    }
}

/// A key that waits for the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prefix {
    G,
    Z,
    Find(FindKind),
    Replace,
    /// `i` / `a` after an operator or in Visual.
    Object { inner: bool },
    /// Space in Normal, nothing else pending: the app's own commands
    /// (`LEADER_KEYS`), with what's been typed after it so far.
    Leader { typed: [u8; LEADER_MAX], len: u8 },
    /// `]` (`forward`) or `[` in Normal, nothing else pending: `n` / `N`
    /// for a sibling note. After an operator they're a text object's.
    Bracket { forward: bool },
}

/// A key, as the editor hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VimKey {
    /// The key's name (`escape`, `enter`, `backspace`, `left`, a letter).
    pub key: String,
    /// The character it types, if any.
    pub ch: Option<char>,
    pub ctrl: bool,
}

impl VimKey {
    pub fn ch(c: char) -> Self {
        VimKey { key: c.to_string(), ch: Some(c), ctrl: false }
    }

    pub fn named(name: &str) -> Self {
        VimKey { key: name.to_string(), ch: None, ctrl: false }
    }

    pub fn ctrl(c: char) -> Self {
        VimKey { key: c.to_string(), ch: Some(c), ctrl: true }
    }

    fn as_char(&self) -> Option<char> {
        if self.ctrl { None } else { self.ch }
    }

    fn is_char(&self, c: char) -> bool {
        self.as_char() == Some(c)
    }

    fn is_ctrl(&self, c: char) -> bool {
        self.ctrl && self.ch == Some(c)
    }

    /// A named key's name (`down`, `enter`); `None` for one that types.
    fn name(&self) -> Option<&str> {
        if self.ch.is_none() { Some(&self.key) } else { None }
    }

    fn is_esc(&self) -> bool {
        self.key == "escape" || (self.ctrl && self.ch == Some('['))
    }

    /// Keys written as in Vim's docs: `dw`, `3j`, `<Esc>`, `<C-r>`,
    /// `<CR>`, `<BS>`, `<Left>`. For tests and replays.
    pub fn parse(seq: &str) -> Vec<VimKey> {
        let mut out = vec![];
        let mut rest = seq;
        while let Some(c) = rest.chars().next() {
            if c == '<'
                && let Some(end) = rest.find('>')
                && end > 1
            {
                let name = &rest[1..end];
                let key = match name {
                    "Esc" => Some(VimKey::named("escape")),
                    "CR" | "Enter" => Some(VimKey::named("enter")),
                    "BS" => Some(VimKey::named("backspace")),
                    "Left" => Some(VimKey::named("left")),
                    "Right" => Some(VimKey::named("right")),
                    "Up" => Some(VimKey::named("up")),
                    "Down" => Some(VimKey::named("down")),
                    "lt" => Some(VimKey::ch('<')),
                    n if n.len() == 3 && n.starts_with("C-") => n.chars().nth(2).map(VimKey::ctrl),
                    _ => None,
                };
                if let Some(k) = key {
                    out.push(k);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            out.push(VimKey::ch(c));
            rest = &rest[c.len_utf8()..];
        }
        out
    }
}

/// The most keys after Space in a leader sequence.
const LEADER_MAX: usize = 3;

/// How long the leader waits for its next key: his Neovim's `timeoutlen`.
/// Then a Space alone is Vim's Space (a step right), and a sequence not
/// finished is dropped. The editor keeps the time (`leader_waiting`).
pub const LEADER_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(300);

/// What a leader sequence does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaderDo {
    /// Something of the view's own.
    View(ViewCmd),
    /// One of the app's commands, by its id in the app's catalog (the
    /// menus' and the assistant's), with a number for those that take one.
    Run { id: &'static str, arg: Option<u32> },
    /// Taken, and nothing done (`␣w`: the app saves by itself).
    Nothing,
}

/// A leader sequence: Space, then `keys`, in Normal mode.
#[derive(Debug)]
pub struct LeaderKey {
    pub keys: &'static str,
    /// What it does, for the list of leader keys.
    pub title: &'static str,
    pub does: LeaderDo,
}

/// Every leader sequence: the one place they're defined (the parser and
/// the list the app shows both read it). None may be the start of
/// another, so a finished one runs at once.
pub const LEADER_KEYS: &[LeaderKey] = &[
    leader("e", "Show or hide the sidebar", "panel.sidebar", None),
    leader("r", "Show or hide the right panel", "panel.subtree", None),
    leader("fo", "Go to the sidebar", "focus.sidebar", None),
    leader("ft", "Go to the tabs", "focus.tabs", None),
    leader("ff", "Show this note in the sidebar", "sidebar.reveal_open", None),
    leader("v", "Open this note to the right", "pane.open_right", None),
    leader("1", "Go to tab 1", "tab.go", Some(1)),
    leader("2", "Go to tab 2", "tab.go", Some(2)),
    leader("3", "Go to tab 3", "tab.go", Some(3)),
    leader("q", "Close the tab (never the window)", "tab.close_keep_window", None),
    leader(" ", "Switch to an open tab", "tab.switch_picker", None),
    LeaderKey { keys: "w", title: "Nothing: notes save by themselves", does: LeaderDo::Nothing },
    leader("sg", "Search notes", "search.open", None),
    leader("s.", "Recent notes", "search.recent", None),
    leader("sf", "Search titles only", "search.titles", None),
    leader("sw", "Search for the word under the cursor", "search.word", None),
    leader("sr", "Search again, with the last query", "search.open", None),
    leader("zo", "Search notes", "search.open", None),
    leader("zs", "Search notes", "search.open", None),
    leader("zn", "New note", "note.new", None),
    LeaderKey { keys: "zc", title: "New note under this one", does: LeaderDo::View(ViewCmd::NewChild) },
    leader("za", "Go to the AI panel", "focus.agent", None),
    leader("ar", "Show the outline, or the notes under this one", "panel.outline", None),
    leader("zt", "Show or hide the sidebar", "panel.sidebar", None),
    leader("zp", "Ask the AI about this note, or the selection", "ai.ask_about", None),
    leader("zm", "Move this note to\u{2026}", "note.move_picker", None),
    leader("zD", "Delete this note (asks first)", "note.delete", None),
    leader("zk", "Go to the parent note", "tree.parent", None),
    leader("zj", "Go into a child note", "tree.child", None),
    LeaderKey { keys: "zl", title: "Copy a link to this block", does: LeaderDo::View(ViewCmd::CopyBlockLink) },
];

const fn leader(keys: &'static str, title: &'static str, id: &'static str, arg: Option<u32>) -> LeaderKey {
    LeaderKey { keys, title, does: LeaderDo::Run { id, arg } }
}

/// What the editor does with the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewCmd {
    /// `j` / `k`: the cursor `count` laid-out rows down or up, keeping
    /// its column (the editor's goal x).
    Rows { count: usize, down: bool },
    /// `ctrl-d` / `ctrl-u`: half a screen, the cursor kept in view.
    HalfPage { down: bool },
    /// `ctrl-f` / `ctrl-b`: a whole screen (less two lines), the same way.
    Page { down: bool },
    /// Enter on a link, `gx`, `gd`: follow the link under the cursor, in
    /// this pane. `notes_only`: `gd`, a web link stays.
    FollowLink { notes_only: bool },
    /// `ctrl-e` / `ctrl-y`: the text `count` lines up or down; the cursor
    /// moves only to stay in view.
    ScrollLines { count: usize, down: bool },
    /// `ctrl-o` / `ctrl-i`: the previous / next note.
    History { forward: bool },
    /// `<space>zc`: a new note under this one, opened.
    NewChild,
    /// `<space>zl`: a link to the cursor's block on the clipboard (the
    /// block gets an anchor if it has none).
    CopyBlockLink,
    /// A leader sequence for one of the app's commands (`LeaderDo::Run`).
    Run { id: &'static str, arg: Option<u32> },
    /// `]n` `[n`: the next or previous note at this level or higher;
    /// `]N` `[N` (`edge`): the last or first sibling (`tree_nav`).
    Sibling { forward: bool, edge: bool },
    /// `zz` `zt` `zb`: scroll so the cursor's row is centred, at the top,
    /// at the bottom.
    ScrollCursor(Place),
    /// `H` `M` `L`: the cursor to the top, middle, bottom row on screen.
    ScreenRow(Place),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Top,
    Middle,
    Bottom,
}

/// What a key did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Vim took the key (the editor does nothing else with it).
    pub consumed: bool,
    /// The note's text changed.
    pub changed: bool,
    pub view: Option<ViewCmd>,
    /// Yanked or deleted text, for the system clipboard.
    pub clipboard: Option<String>,
}

impl Outcome {
    fn ignored() -> Self {
        Outcome::default()
    }
    fn took(changed: bool) -> Self {
        Outcome { consumed: true, changed, ..Outcome::default() }
    }
}

/// The unnamed register.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Register {
    /// As plain text (what goes to the clipboard); linewise ends in `\n`.
    pub text: String,
    pub linewise: bool,
    /// Linewise: the lines as blocks, kinds and marks kept (a list item
    /// pastes as a list item).
    pub blocks: Vec<Block>,
    /// Linewise lines from inside one code block: they paste as lines
    /// when the cursor is in a code block.
    pub code_lines: bool,
}

/// A key typed in Insert, for `.`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Text(String),
    Enter,
    Backspace,
}

/// The last change, for `.`: the keys that made it, and what an Insert it
/// opened typed.
#[derive(Clone, Debug, Default)]
struct Change {
    keys: Vec<VimKey>,
    typed: Vec<Typed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Down,
    Up,
    WordStart(bool),
    WordBack(bool),
    WordEnd(bool),
    /// `cw` on a word: to the end of this word, then `e` for the rest.
    ChangeWord(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    Top,
    Bottom,
    PrevBlock,
    NextBlock,
    /// `[[` `]]`: the previous or next heading's start.
    PrevHeading,
    NextHeading,
    /// The kind, the character, and whether it's `;` / `,` (a `t` right
    /// before its character then goes on to the next one).
    Find(FindKind, char, bool),
    Match,
    /// `n` (`true`: the search's own direction) / `N`, and after `/` `?`
    /// `*` `#`.
    Search(bool),
}

/// A search: `/` `?`, or `*` `#` (whole words).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    pub query: String,
    pub forward: bool,
    pub whole_word: bool,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where `query` matches in `s` (whole words only, for `*` `#`).
fn matches_in(s: &str, query: &str, whole_word: bool) -> Vec<usize> {
    if query.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = s[from..].find(query) {
        let at = from + i;
        let end = at + query.len();
        let ok = !whole_word
            || (s[..at].chars().next_back().is_none_or(|c| !is_word_char(c))
                && s[end..].chars().next().is_none_or(|c| !is_word_char(c)));
        if ok {
            out.push(at);
        }
        from = at + query[..].chars().next().map_or(1, |c| c.len_utf8());
        if out.len() >= 100_000 {
            break;
        }
    }
    out
}

/// How soon the `k` of `jk` must follow the `j`: his Neovim's
/// `timeoutlen`, 300 ms.
pub const JK_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(300);

#[derive(Default)]
pub struct VimState {
    /// The setting is on (off: every key goes past Vim).
    pub on: bool,
    /// When the last text typed in Insert ended in a `j` (for `jk`).
    j_at: Option<std::time::Instant>,
    /// Counts the leader's keys: a wait the editor started ends only if
    /// no key came since (`expire_leader`).
    leader_step: u64,
    pub mode: Mode,
    count: Option<usize>,
    /// The operator waiting for a motion, and the count typed before it.
    op: Option<(Op, Option<usize>)>,
    prefix: Option<Prefix>,
    pub register: Register,
    last_find: Option<(FindKind, char)>,
    /// The column (in characters) `j` / `k` keep without a layout;
    /// `usize::MAX` after `$`.
    goal: Option<usize>,
    /// `$` was the last horizontal move: `j` / `k` stick to line ends.
    pub at_line_end: bool,
    /// The keys of the command being typed, and of the last change.
    keys: Vec<VimKey>,
    last_change: Option<Change>,
    /// In Insert: the keys that opened it, what's typed, and its count.
    insert: Option<(Vec<VimKey>, Vec<Typed>, usize)>,
    replaying: bool,
    /// The key just handled was `u`, `ctrl-r` or `.`: not a change `.`
    /// repeats.
    not_a_change: bool,
    /// Visual's fixed end and its moving one (the cursor).
    anchor: Option<Pos>,
    head: Option<Pos>,
    last_visual: Option<(Pos, Pos, Mode)>,
    /// `/` or `?` being typed: the direction and the query so far.
    cmdline: Option<(bool, String)>,
    pub last_search: Option<Search>,
    /// The matches are shown (a search ran; Esc hides them).
    pub highlight: bool,
}

// ---- the flat view ----

/// Whether blocks of `kind` have text the cursor moves in.
fn texty(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Text
            | BlockKind::Heading { .. }
            | BlockKind::Bullet
            | BlockKind::Ordered
            | BlockKind::Todo { .. }
            | BlockKind::Code { .. }
            | BlockKind::Quote
            | BlockKind::Callout
    )
}

/// Whether `p` is on a link: a link mark's text, or a web address written
/// out (not in a code block).
fn on_link(core: &Core, p: Pos) -> bool {
    let Some(text) = core.text_of(p.block) else { return false };
    let at = p.offset;
    if text.spans().any(|(r, m)| r.start <= at && at < r.end && m.link.is_some()) {
        return true;
    }
    let code = core.doc.blocks.iter().any(|b| b.id == p.block && matches!(b.kind, BlockKind::Code { .. }));
    !code && crate::links::web_addresses(text).iter().any(|r| r.contains(&at))
}

/// The note as one string: the blocks' texts joined by `\n`, a block
/// without text (a picture, a divider, a table) as an empty line.
pub(crate) struct Flat {
    pub text: String,
    starts: Vec<usize>,
    ids: Vec<BlockId>,
    /// Which blocks are headings (`[[` `]]`).
    headings: Vec<bool>,
}

impl Flat {
    pub fn new(core: &Core) -> Flat {
        // In a table cell: just the cell (motions stay in it).
        if let Some(s) = core.sel
            && core.cell_at(s.caret.block).is_some()
            && let Some(t) = core.text_of(s.caret.block)
        {
            return Flat { text: t.text.clone(), starts: vec![0], ids: vec![s.caret.block], headings: vec![false] };
        }
        Flat::note(core)
    }

    /// The whole note, even with the caret in a table cell (its table is
    /// one empty line).
    pub fn note(core: &Core) -> Flat {
        let mut text = String::new();
        let (mut starts, mut ids, mut headings) = (vec![], vec![], vec![]);
        for (i, b) in core.doc.blocks.iter().enumerate() {
            if i > 0 {
                text.push('\n');
            }
            starts.push(text.len());
            ids.push(b.id);
            headings.push(matches!(b.kind, BlockKind::Heading { .. }));
            if texty(&b.kind) {
                text.push_str(&b.text.text);
            }
        }
        Flat { text, starts, ids, headings }
    }

    fn block_at(&self, f: usize) -> usize {
        self.starts.partition_point(|&s| s <= f).saturating_sub(1)
    }

    fn block_start(&self, bi: usize) -> usize {
        self.starts[bi]
    }

    fn block_end(&self, bi: usize) -> usize {
        self.starts.get(bi + 1).map_or(self.text.len(), |s| s - 1)
    }

    fn pos(&self, f: usize) -> Pos {
        let bi = self.block_at(f);
        let offset = f.min(self.block_end(bi)) - self.starts[bi];
        Pos { block: self.ids[bi], offset }
    }

    fn at(&self, p: Pos) -> usize {
        let Some(bi) = self.ids.iter().position(|&i| i == p.block) else { return 0 };
        let f = (self.starts[bi] + p.offset).min(self.block_end(bi));
        clamp_boundary(&self.text, f)
    }
}

/// What a search looks through, in the note's order: each block's text,
/// and a table's cells row by row, each by its own id, as blocks are; with
/// the index of the block each is in.
fn searched(core: &Core) -> Vec<(usize, BlockId, &str)> {
    let mut out = vec![];
    for (i, b) in core.doc.blocks.iter().enumerate() {
        match &b.kind {
            BlockKind::Table(t) => out.extend(t.rows.iter().flatten().map(|c| (i, c.id, c.text.text.as_str()))),
            k if texty(k) => out.push((i, b.id, b.text.text.as_str())),
            _ => {}
        }
    }
    out
}

/// A cursor on a table (its line in `Flat`) goes into its cells: the
/// first row coming from above (`was`: the block it was in), the last
/// from below.
fn into_table(core: &mut Core, was: Option<usize>) {
    if let Some(s) = core.sel
        && let Some(i) = core.block_index(s.caret.block)
        && let Some(t) = core.table_at(i)
    {
        let from_below = was.is_some_and(|w| w > i);
        let row = if from_below { t.rows.len().saturating_sub(1) } else { 0 };
        core.caret_into(i, row, 0);
    }
}

fn ch(s: &str, f: usize) -> Option<char> {
    s.get(f..).and_then(|r| r.chars().next())
}

fn line_start(s: &str, f: usize) -> usize {
    s[..f].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(s: &str, f: usize) -> usize {
    s[f..].find('\n').map_or(s.len(), |i| f + i)
}

fn line_no(s: &str, f: usize) -> usize {
    s.as_bytes()[..f].iter().filter(|&&b| b == b'\n').count()
}

fn line_count(s: &str) -> usize {
    s.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1
}

/// Where line `n` (from 0) starts.
fn line_at(s: &str, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    s.match_indices('\n').nth(n - 1).map_or(s.len(), |(i, _)| i + 1)
}

/// The start of the line's last character (its start when it's empty).
fn last_char(s: &str, f: usize) -> usize {
    let (a, b) = (line_start(s, f), line_end(s, f));
    if b > a { step_back(s, b) } else { a }
}

fn first_non_blank(s: &str, f: usize) -> usize {
    let (a, b) = (line_start(s, f), line_end(s, f));
    a + s[a..b].find(|c: char| c != ' ' && c != '\t').unwrap_or(b - a)
}

/// Where the cursor may be in Normal: on a character, not past the line's
/// end (an empty line: its start).
fn normal_at(s: &str, f: usize) -> usize {
    let f = clamp_boundary(s, f.min(s.len()));
    if f == line_end(s, f) && f > line_start(s, f) { step_back(s, f) } else { f }
}

fn is_empty_line(s: &str, f: usize) -> bool {
    (f == 0 || s.as_bytes()[f - 1] == b'\n') && (f == s.len() || s.as_bytes()[f] == b'\n')
}

/// 0 blank, 1 word, 2 punctuation; `big`: anything not blank is a word.
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn class_at(s: &str, f: usize, big: bool) -> u8 {
    ch(s, f).map_or(0, |c| class(c, big))
}

/// `w`: the start of the next word; an empty line counts as one.
fn next_word(s: &str, f: usize, big: bool) -> usize {
    let n = s.len();
    if f >= n {
        return n;
    }
    let c0 = class_at(s, f, big);
    let mut j = f;
    if c0 != 0 {
        while j < n && class_at(s, j, big) == c0 {
            j = step_forward(s, j);
        }
    }
    while j < n && class_at(s, j, big) == 0 {
        if s.as_bytes()[j] == b'\n' && is_empty_line(s, j + 1) {
            return j + 1;
        }
        j = step_forward(s, j);
    }
    j
}

/// `e`: the end of this word or the next.
fn word_end(s: &str, f: usize, big: bool) -> usize {
    let n = s.len();
    let mut j = step_forward(s, f);
    while j < n && class_at(s, j, big) == 0 {
        j = step_forward(s, j);
    }
    if j >= n {
        return if n > 0 { step_back(s, n) } else { 0 };
    }
    let c = class_at(s, j, big);
    loop {
        let k = step_forward(s, j);
        if k < n && class_at(s, k, big) == c {
            j = k;
        } else {
            return j;
        }
    }
}

/// `b`: the start of this word or the one before; an empty line counts.
fn prev_word(s: &str, f: usize, big: bool) -> usize {
    if f == 0 {
        return 0;
    }
    let mut j = step_back(s, f);
    while j > 0 && class_at(s, j, big) == 0 {
        if is_empty_line(s, j) {
            return j;
        }
        j = step_back(s, j);
    }
    let c = class_at(s, j, big);
    if c == 0 {
        return j;
    }
    while j > 0 {
        let k = step_back(s, j);
        if class_at(s, k, big) == c {
            j = k;
        } else {
            break;
        }
    }
    j
}

fn find_in_line(s: &str, f: usize, kind: FindKind, c: char, count: usize, again: bool) -> Option<usize> {
    let (a, b) = (line_start(s, f), line_end(s, f));
    let mut seen = 0;
    match kind {
        FindKind::To | FindKind::Till => {
            let mut j = step_forward(s, f);
            // `t` again right before the character: past it (as `;` does).
            if again && kind == FindKind::Till && ch(s, j) == Some(c) && j < b {
                j = step_forward(s, j);
            }
            while j < b {
                if ch(s, j) == Some(c) {
                    seen += 1;
                    if seen == count {
                        return Some(if kind == FindKind::Till { step_back(s, j) } else { j });
                    }
                }
                j = step_forward(s, j);
            }
            None
        }
        FindKind::BackTo | FindKind::BackTill => {
            let mut j = f;
            if again && kind == FindKind::BackTill && j > a && ch(s, step_back(s, j)) == Some(c) {
                j = step_back(s, j);
            }
            while j > a {
                j = step_back(s, j);
                if ch(s, j) == Some(c) {
                    seen += 1;
                    if seen == count {
                        return Some(if kind == FindKind::BackTill { step_forward(s, j) } else { j });
                    }
                }
            }
            None
        }
    }
}

/// `%`: the bracket matching the first one at or after the cursor on its
/// line, inside the same block.
fn matching_bracket(fl: &Flat, f: usize) -> Option<usize> {
    let s = &fl.text;
    let bi = fl.block_at(f);
    let (bs, be) = (fl.block_start(bi), fl.block_end(bi));
    let le = line_end(s, f);
    let pairs = [('(', ')'), ('[', ']'), ('{', '}')];
    let mut j = f;
    let (at, c) = loop {
        if j >= le {
            return None;
        }
        let c = ch(s, j)?;
        if pairs.iter().any(|&(o, cl)| c == o || c == cl) {
            break (j, c);
        }
        j = step_forward(s, j);
    };
    let (open, close, forward) = pairs
        .iter()
        .find_map(|&(o, cl)| if c == o { Some((o, cl, true)) } else if c == cl { Some((o, cl, false)) } else { None })?;
    let mut depth = 0i32;
    if forward {
        let mut k = at;
        while k < be {
            let x = ch(s, k)?;
            if x == open {
                depth += 1;
            } else if x == close {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            k = step_forward(s, k);
        }
    } else {
        let mut k = step_forward(s, at);
        while k > bs {
            k = step_back(s, k);
            let x = ch(s, k)?;
            if x == close {
                depth += 1;
            } else if x == open {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
        }
    }
    None
}

/// A text object: `iw` `aw` `iW` `aW`, quotes, brackets, `ip` `ap` (a
/// paragraph is a block). Flat range, and whether it's whole lines.
fn text_object(fl: &Flat, f: usize, c: char, inner: bool) -> Option<(usize, usize, bool)> {
    let s = &fl.text;
    match c {
        'w' | 'W' => {
            let big = c == 'W';
            let (ls, le) = (line_start(s, f), line_end(s, f));
            if ls == le {
                return Some((ls, le, false));
            }
            let cl = class_at(s, f, big);
            let run = |from: usize, cl: u8| {
                let mut a = from;
                while a > ls && class_at(s, step_back(s, a), big) == cl {
                    a = step_back(s, a);
                }
                let mut b = from;
                while b < le && class_at(s, b, big) == cl {
                    b = step_forward(s, b);
                }
                (a, b)
            };
            let (a, b) = run(f, cl);
            if inner {
                return Some((a, b, false));
            }
            if cl == 0 {
                // on blanks: the blanks and the word after them
                if b < le {
                    let (_, b2) = run(b, class_at(s, b, big));
                    return Some((a, b2, false));
                }
                return Some((a, b, false));
            }
            // the word and the blanks after it (or, at the line's end, before it)
            let mut z = b;
            while z < le && class_at(s, z, big) == 0 {
                z = step_forward(s, z);
            }
            if z > b {
                return Some((a, z, false));
            }
            let mut y = a;
            while y > ls && class_at(s, step_back(s, y), big) == 0 {
                y = step_back(s, y);
            }
            Some((y, b, false))
        }
        '"' | '\'' | '`' => {
            let (ls, le) = (line_start(s, f), line_end(s, f));
            let line = &s[ls..le];
            let rel = f - ls;
            let qs: Vec<usize> = line.match_indices(c).map(|(i, _)| i).collect();
            // the pair around the cursor, else the first pair after it
            let pair = qs.chunks_exact(2).find(|p| p[0] <= rel && rel <= p[1]).or_else(|| qs.chunks_exact(2).find(|p| p[0] > rel))?;
            let (o, cl) = (ls + pair[0], ls + pair[1]);
            if inner {
                Some((o + 1, cl, false))
            } else {
                let mut z = cl + 1;
                while z < le && matches!(ch(s, z), Some(' ' | '\t')) {
                    z += 1;
                }
                Some((o, z, false))
            }
        }
        '(' | ')' | 'b' | '[' | ']' | '{' | '}' | 'B' | '<' | '>' => {
            let (open, close) = match c {
                '(' | ')' | 'b' => ('(', ')'),
                '[' | ']' => ('[', ']'),
                '<' | '>' => ('<', '>'),
                _ => ('{', '}'),
            };
            let bi = fl.block_at(f);
            let (bs, be) = (fl.block_start(bi), fl.block_end(bi));
            // the nearest unclosed `open` at or before the cursor
            let mut depth = 0i32;
            let mut k = step_forward(s, f).min(be);
            let o = loop {
                if k <= bs {
                    return None;
                }
                k = step_back(s, k);
                match ch(s, k)? {
                    x if x == close && k != f => depth += 1,
                    x if x == open => {
                        if depth == 0 {
                            break k;
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
            };
            let mut depth = 0i32;
            let mut k = o;
            let cl = loop {
                if k >= be {
                    return None;
                }
                match ch(s, k)? {
                    x if x == open => depth += 1,
                    x if x == close => {
                        depth -= 1;
                        if depth == 0 {
                            break k;
                        }
                    }
                    _ => {}
                }
                k = step_forward(s, k);
            };
            if inner { Some((o + 1, cl, false)) } else { Some((o, cl + 1, false)) }
        }
        'p' => {
            let bi = fl.block_at(f);
            let (a, b) = (fl.block_start(bi), fl.block_end(bi));
            if inner {
                Some((a, b, true))
            } else {
                // and the (empty) block after it, if there is one
                let nb = bi + 1;
                if nb < fl.starts.len() && fl.block_start(nb) == fl.block_end(nb) {
                    Some((a, fl.block_end(nb), true))
                } else {
                    Some((a, b, true))
                }
            }
        }
        _ => None,
    }
}

/// `*` / `#`: the word under the cursor, or the first one after it on
/// its line.
fn word_from(s: &str, f: usize) -> Option<(usize, String)> {
    let le = line_end(s, f);
    let mut j = f;
    while j < le && !ch(s, j).is_some_and(is_word_char) {
        j = step_forward(s, j);
    }
    if j >= le {
        return None;
    }
    let ls = line_start(s, f);
    let mut a = j;
    while a > ls && ch(s, step_back(s, a)).is_some_and(is_word_char) {
        a = step_back(s, a);
    }
    let mut b = j;
    while b < le && ch(s, b).is_some_and(is_word_char) {
        b = step_forward(s, b);
    }
    Some((a, s[a..b].to_string()))
}

/// Fresh ids for a block (and anything nested in it) about to be pasted.
fn renumber(core: &mut Core, b: &mut Block) {
    b.id = core.fresh_id();
    // A copy isn't the block links point at.
    b.anchor = None;
    // Its cells get ids of their own.
    if let BlockKind::Table(t) = &mut b.kind {
        for c in t.rows.iter_mut().flatten() {
            c.id = core.fresh_id();
        }
    }
    for c in &mut b.children {
        renumber(core, c);
    }
}

impl VimState {
    pub fn is_visual(&self) -> bool {
        matches!(self.mode, Mode::Visual | Mode::VisualLine)
    }

    /// Outside Insert, keys are commands: the editor takes no text then.
    pub fn takes_text(&self) -> bool {
        !self.on || self.mode == Mode::Insert
    }

    /// The cursor: Visual's moving end, else the caret.
    pub fn cursor(&self, core: &Core) -> Option<Pos> {
        if self.is_visual() { self.head } else { core.sel.map(|s| s.caret) }
    }

    /// The cursor moved by the editor (a row down, a click): in Visual the
    /// moving end, else the caret, kept on a character.
    pub fn set_cursor(&mut self, core: &mut Core, p: Pos) {
        if self.is_visual() {
            self.head = Some(p);
            self.show_visual(core);
        } else {
            let was = core.sel.and_then(|s| core.order_key(s.caret)).map(|w| w.0);
            core.sel = Some(Sel::caret(p));
            into_table(core, was);
            if self.on && self.mode == Mode::Normal {
                self.clamp(core);
            }
        }
    }

    /// What's pending, for the badge: `2d`, `f`, `gc`.
    pub fn pending(&self) -> String {
        let mut s = String::new();
        if let Some((fwd, q)) = &self.cmdline {
            if let Some((op, n)) = self.op {
                if let Some(n) = n {
                    s.push_str(&n.to_string());
                }
                s.push(op.key());
            }
            s.push(if *fwd { '/' } else { '?' });
            s.push_str(q);
            return s;
        }
        if let Some((op, n)) = self.op {
            if let Some(n) = n {
                s.push_str(&n.to_string());
            }
            s.push(op.key());
        }
        if let Some(n) = self.count {
            s.push_str(&n.to_string());
        }
        match self.prefix {
            Some(Prefix::G) => s.push('g'),
            Some(Prefix::Z) => s.push('z'),
            Some(Prefix::Leader { typed, len }) => {
                s.push('\u{2423}');
                s.extend(typed[..len as usize].iter().map(|&b| b as char));
            }
            Some(Prefix::Bracket { forward }) => s.push(if forward { ']' } else { '[' }),
            Some(Prefix::Replace) => s.push('r'),
            Some(Prefix::Object { inner }) => s.push(if inner { 'i' } else { 'a' }),
            Some(Prefix::Find(k)) => s.push(match k {
                FindKind::To => 'f',
                FindKind::Till => 't',
                FindKind::BackTo => 'F',
                FindKind::BackTill => 'T',
            }),
            None => {}
        }
        s
    }

    /// `NORMAL`, `INSERT · 2d`…
    pub fn badge(&self) -> String {
        let m = match self.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
        };
        let p = self.pending();
        if p.is_empty() { m.to_string() } else { format!("{m} \u{b7} {p}") }
    }

    fn clear_pending(&mut self) {
        self.count = None;
        self.op = None;
        self.prefix = None;
        self.cmdline = None;
    }

    fn is_pending(&self) -> bool {
        self.count.is_some() || self.op.is_some() || self.prefix.is_some() || self.cmdline.is_some()
    }

    /// The query being typed after `/` `?`, if any (for the badge).
    pub fn typing_search(&self) -> bool {
        self.cmdline.is_some()
    }

    /// The search matches to show, block by block (while `/` is typed,
    /// those of the query so far).
    pub fn search_hits(&self, core: &Core) -> Vec<(BlockId, std::ops::Range<usize>)> {
        let (query, whole) = match (&self.cmdline, &self.last_search) {
            (Some((_, q)), _) if !q.is_empty() => (q.as_str(), false),
            (None, Some(s)) if self.highlight => (s.query.as_str(), s.whole_word),
            _ => return vec![],
        };
        let mut out = vec![];
        for (_, id, text) in searched(core) {
            for at in matches_in(text, query, whole) {
                out.push((id, at..at + query.len()));
                if out.len() >= 10_000 {
                    return out;
                }
            }
        }
        out
    }

    /// `n` / `N` (and `/`, `?` done) without an operator or Visual: the
    /// next match over the note's texts, a table's cells among them, so
    /// it can land in a cell. `None`: no search, or no match.
    fn search_into_cells(&self, core: &Core, cur: Pos, same: bool, count: usize) -> Option<Pos> {
        let search = self.last_search.as_ref()?;
        let forward = search.forward == same;
        let texts = searched(core);
        // Where the cursor is, as (text, offset). On a block with no text
        // of its own (a divider, a picture, a table's own line): just
        // before the first text after it, so n goes on and N goes back.
        let mut t = match texts.iter().position(|(_, id, _)| *id == cur.block) {
            Some(k) => (k as i64, cur.offset as i64),
            None => {
                let i = core.block_index(cur.block)?;
                (texts.iter().filter(|(b, _, _)| *b < i).count() as i64, -1)
            }
        };
        let hits: Vec<(i64, i64)> = texts.iter().enumerate().flat_map(|(k, (_, _, s))| matches_in(s, &search.query, search.whole_word).into_iter().map(move |o| (k as i64, o as i64))).collect();
        let (first, last) = (*hits.first()?, *hits.last()?);
        for _ in 0..count.min(hits.len()) {
            t = if forward {
                hits.iter().copied().find(|&h| h > t).unwrap_or(first)
            } else {
                hits.iter().copied().rev().find(|&h| h < t).unwrap_or(last)
            };
        }
        Some(Pos { block: texts[t.0 as usize].1, offset: t.1 as usize })
    }

    /// Vim turned on, or the note changed under it: Normal, nothing
    /// pending, the caret on a character.
    pub fn reset(&mut self, core: &mut Core) {
        core.end_group();
        self.clear_pending();
        self.keys.clear();
        self.insert = None;
        self.anchor = None;
        self.head = None;
        self.goal = None;
        self.at_line_end = false;
        self.mode = Mode::Normal;
        if self.on {
            if let Some(s) = core.sel {
                core.sel = Some(Sel::caret(s.caret));
            }
            self.clamp(core);
        }
    }

    /// The caret kept on a character (Normal).
    fn clamp(&self, core: &mut Core) {
        let Some(sel) = core.sel else { return };
        if core.text_of(sel.caret.block).is_none() {
            core.sel = core.doc.blocks.first().map(|b| Sel::caret(Pos { block: b.id, offset: 0 }));
            return;
        }
        let fl = Flat::new(core);
        let f = normal_at(&fl.text, fl.at(sel.caret));
        core.sel = Some(Sel::caret(fl.pos(f)));
    }

    fn count1(&self) -> usize {
        self.count.unwrap_or(1)
    }

    /// The count for a motion after an operator: the two multiplied.
    fn motion_count(&self) -> usize {
        let before = self.op.and_then(|(_, n)| n).unwrap_or(1);
        (before * self.count1()).min(MAX_COUNT)
    }

    // ---- Insert ----

    /// Text typed in Insert (for `.`).
    pub fn typed_text(&mut self, text: &str) {
        if let Some((_, typed, _)) = self.insert.as_mut() {
            match typed.last_mut() {
                Some(Typed::Text(t)) => t.push_str(text),
                _ => typed.push(Typed::Text(text.to_string())),
            }
        }
    }

    /// `jk` in Insert is Esc: `text` is the `k`, typed right after a `j`
    /// typed in this Insert, within `JK_TIMEOUT` of it. The `j` is taken
    /// back (from the text and from what `.` repeats) and Insert ends;
    /// `true` then, and the `k` isn't typed. Called with each text typed
    /// in Insert, at `now`: the caller's clock, as core has none.
    pub fn jk_escape(&mut self, core: &mut Core, text: &str, now: std::time::Instant) -> bool {
        if !self.on || self.mode != Mode::Insert {
            return false;
        }
        let j_at = std::mem::replace(&mut self.j_at, text.ends_with('j').then_some(now));
        if text != "k" || !j_at.is_some_and(|j| now.saturating_duration_since(j) <= JK_TIMEOUT) {
            return false;
        }
        let Some(sel) = core.sel.filter(|s| s.is_collapsed()) else { return false };
        let after_j = core
            .text_of(sel.caret.block)
            .is_some_and(|t| t.text.get(..sel.caret.offset).is_some_and(|s| s.ends_with('j')));
        let Some((_, typed, _)) = self.insert.as_mut() else { return false };
        let Some(Typed::Text(t)) = typed.last_mut().filter(|_| after_j) else { return false };
        if !t.ends_with('j') {
            return false;
        }
        t.pop();
        if t.is_empty() {
            typed.pop();
        }
        core.backspace();
        self.leave_insert(core);
        true
    }

    /// Enter or Backspace in Insert (for `.`).
    pub fn typed_key(&mut self, key: Typed) {
        if let Some((_, typed, _)) = self.insert.as_mut() {
            typed.push(key);
        }
    }

    /// The caret moved in Insert (an arrow, a click): what's typed next is
    /// a new undo step, and what `.` repeats starts there.
    pub fn insert_moved(&mut self, core: &mut Core) {
        if self.mode != Mode::Insert {
            return;
        }
        core.end_group();
        core.begin_group();
        if let Some((keys, typed, n)) = self.insert.as_mut() {
            *keys = vec![VimKey::ch('i')];
            typed.clear();
            *n = 1;
        }
    }

    /// Into Insert at `at`, as one undo group with whatever opened it.
    fn begin_insert(&mut self, core: &mut Core, at: Option<Pos>) {
        core.begin_group();
        if let Some(p) = at {
            core.sel = Some(Sel::caret(p));
        }
        self.mode = Mode::Insert;
        let keys = std::mem::take(&mut self.keys);
        let n = self.count1();
        self.insert = Some((keys, vec![], n));
    }

    fn leave_insert(&mut self, core: &mut Core) {
        if let Some((keys, typed, n)) = self.insert.take() {
            // `3ix<Esc>`: the text two more times.
            for _ in 1..n.min(MAX_COUNT) {
                replay_typed(core, &typed);
            }
            if !self.replaying && !keys.is_empty() {
                self.last_change = Some(Change { keys, typed });
            }
        }
        core.end_group();
        self.mode = Mode::Normal;
        // The caret steps back onto the character typed last.
        if let Some(sel) = core.sel {
            let fl = Flat::new(core);
            let f = fl.at(sel.caret);
            let f = if f > line_start(&fl.text, f) { step_back(&fl.text, f) } else { f };
            core.sel = Some(Sel::caret(fl.pos(f)));
        }
        self.clamp(core);
    }

    // ---- Visual ----

    /// A mouse selection: Visual over it (the moving end on the last
    /// character it covers). A click (nothing selected): Normal.
    pub fn from_selection(&mut self, core: &mut Core) {
        if !self.on || self.mode == Mode::Insert {
            return;
        }
        // In a table cell there's no Visual: the selection stays as it is.
        if core.caret_cell().is_some() {
            if self.is_visual() {
                self.mode = Mode::Normal;
                self.anchor = None;
                self.head = None;
            }
            return;
        }
        let Some(sel) = core.sel else { return };
        if sel.is_collapsed() {
            if self.is_visual() {
                // out of Visual, the caret where the click put it
                if let (Some(a), Some(h)) = (self.anchor, self.head) {
                    self.last_visual = Some((a, h, self.mode));
                }
                self.mode = Mode::Normal;
                self.anchor = None;
                self.head = None;
            }
            self.clear_pending();
            self.clamp(core);
            return;
        }
        let fl = Flat::new(core);
        let (a, c) = (fl.at(sel.anchor), fl.at(sel.caret));
        let head = if c > a { step_back(&fl.text, c) } else { c };
        self.mode = Mode::Visual;
        self.anchor = Some(sel.anchor);
        self.head = Some(fl.pos(head));
        self.show_visual(core);
    }

    fn enter_visual(&mut self, core: &mut Core, mode: Mode) {
        let Some(c) = core.sel.map(|s| s.caret) else { return };
        self.mode = mode;
        self.anchor = Some(c);
        self.head = Some(c);
        self.show_visual(core);
    }

    /// Back to Normal, the caret where the moving end was (Escape, `v`, or
    /// a command that took the selection: ⌘L, ␣zp).
    pub fn leave_visual(&mut self, core: &mut Core) {
        if let (Some(a), Some(h)) = (self.anchor, self.head) {
            self.last_visual = Some((a, h, self.mode));
            core.sel = Some(Sel::caret(h));
        }
        self.mode = Mode::Normal;
        self.anchor = None;
        self.head = None;
        self.clamp(core);
    }

    /// Visual's range as flat offsets `[a, b)`, and whether it's lines.
    fn visual_range(&self, fl: &Flat) -> Option<(usize, usize, bool)> {
        let (a, h) = (fl.at(self.anchor?), fl.at(self.head?));
        let (x, y) = if a <= h { (a, h) } else { (h, a) };
        let s = &fl.text;
        if self.mode == Mode::VisualLine {
            Some((line_start(s, x), line_end(s, y), true))
        } else {
            let end = if y < s.len() && !is_empty_line(s, y) { step_forward(s, y) } else { (y + 1).min(s.len()) };
            Some((x, end.max(x), false))
        }
    }

    /// Visual's range drawn as the selection.
    fn show_visual(&self, core: &mut Core) {
        let fl = Flat::new(core);
        let Some((x, y, _)) = self.visual_range(&fl) else { return };
        let (a, h) = (fl.at(self.anchor.unwrap()), fl.at(self.head.unwrap()));
        core.sel = Some(if h >= a {
            Sel { anchor: fl.pos(x), caret: fl.pos(y) }
        } else {
            Sel { anchor: fl.pos(y), caret: fl.pos(x) }
        });
    }

    // ---- keys ----

    /// One key. Not consumed: the editor handles it as it would without
    /// Vim (in Insert, every key but Esc).
    pub fn handle_key(&mut self, core: &mut Core, key: VimKey) -> Outcome {
        if !self.on {
            return Outcome::ignored();
        }
        if core.doc.blocks.is_empty() {
            let id = core.fresh_id();
            core.doc.blocks.push(Block::new(id, BlockKind::Text));
            core.touch();
        }
        if core.sel.is_none() || core.sel.is_some_and(|s| core.text_of(s.caret.block).is_none()) {
            let id = core.doc.blocks[0].id;
            core.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        }
        if self.mode == Mode::Insert {
            if key.is_esc() {
                self.leave_insert(core);
                return Outcome::took(true);
            }
            return Outcome::ignored();
        }
        let started = !self.is_pending();
        if started {
            self.keys.clear();
        }
        self.keys.push(key.clone());
        self.not_a_change = false;
        let before = core.revision();
        let was = core.sel.and_then(|s| core.order_key(s.caret));
        let mut out = match core.caret_cell() {
            Some(at) => self.cell_key(core, at, key),
            None => self.key(core, key),
        };
        if !self.is_visual() {
            into_table(core, was.map(|w| w.0));
        }
        if out.consumed && core.revision() != before {
            out.changed = true;
        }
        let pending = self.is_pending();
        if !pending {
            if out.changed && self.mode != Mode::Insert && !self.replaying && !self.not_a_change {
                self.last_change = Some(Change { keys: std::mem::take(&mut self.keys), typed: vec![] });
            }
            self.keys.clear();
        }
        if out.consumed && self.is_visual() {
            self.show_visual(core);
        }
        out
    }

    /// A key with the cursor in a table cell. Motions and character
    /// edits work in the cell (`Flat` is just the cell); `j` / `k` go to
    /// the row below / above (out of the table past its first or last),
    /// `o` / `O` add a row below / above and type in it. What works on
    /// whole lines or blocks (`dd`, `p` of lines, `J`, `>`, Visual, `g`)
    /// does nothing here.
    fn cell_key(&mut self, core: &mut Core, at: super::CellAt, key: VimKey) -> Outcome {
        let idle = self.op.is_none() && self.prefix.is_none() && self.cmdline.is_none();
        if idle && !self.is_visual() {
            let name = key.name();
            // Enter on a link in a cell: follow it, as outside a table.
            if name == Some("enter") && self.count.is_none() && core.sel.is_some_and(|s| on_link(core, s.caret)) {
                return Outcome { consumed: true, view: Some(ViewCmd::FollowLink { notes_only: false }), ..Outcome::default() };
            }
            let down = key.is_char('j') || name == Some("down") || name == Some("enter") || key.is_ctrl('n');
            let up = key.is_char('k') || name == Some("up") || key.is_ctrl('p');
            if down || up {
                let n = self.count1().min(MAX_COUNT);
                self.count = None;
                for _ in 0..n {
                    let Some(sel) = core.sel else { break };
                    let Some(a) = core.cell_at(sel.caret.block) else { break };
                    match core.cell_step_vertical(a, sel.caret.offset, down) {
                        Some(p) => core.sel = Some(Sel::caret(p)),
                        None => break,
                    }
                    if core.caret_cell().is_none() {
                        break;
                    }
                }
                self.not_a_change = true;
                self.clamp(core);
                return Outcome::took(false);
            }
            if key.is_char('o') || key.is_char('O') {
                self.count = None;
                let row = if key.is_char('o') { at.row + 1 } else { at.row };
                self.begin_insert(core, None);
                core.table_insert_row(at.table, row);
                core.caret_into(at.table, row, at.col);
                return Outcome::took(true);
            }
        }
        if self.prefix.is_some() || self.cmdline.is_some() || key.is_esc() {
            return self.key(core, key);
        }
        let ok = match key.as_char() {
            Some(c) => {
                let motions = "0123456789hlwbeWBE^$fFtT;,";
                let edits = "xXiaIAsDCuP p";
                let op = self.op.map(|(o, _)| o);
                if let Some(o) = op {
                    // After an operator: a motion or a text object, not
                    // the operator again (that's whole lines).
                    let again = matches!((o, c), (Op::Delete, 'd') | (Op::Change, 'c') | (Op::Yank, 'y'));
                    !again && (motions.contains(c) || c == 'i' || c == 'a')
                } else {
                    // Note-wide motions and the screen keys leave the cell,
                    // as in Vim (gg, G, { }, [[ ]], n N, / ?, * #, H M L).
                    let note_wide = "gG{}[]nN/?*#HML";
                    motions.contains(c)
                        || note_wide.contains(c)
                        || (edits.contains(c) && !((c == 'p' || c == 'P') && self.register.linewise))
                        || matches!(c, 'd' | 'c' | 'y' | 'z')
                }
            }
            None => ['r', 'e', 'y', 'd', 'u', 'f', 'b', 'o', 'i'].iter().any(|&c| key.is_ctrl(c)) || matches!(key.name(), Some("left" | "right" | "backspace")),
        };
        if ok {
            self.key(core, key)
        } else {
            self.clear_pending();
            Outcome::took(false)
        }
    }

    fn key(&mut self, core: &mut Core, key: VimKey) -> Outcome {
        if self.cmdline.is_some() {
            return self.cmdline_key(core, key);
        }
        if key.is_esc() {
            if !self.is_pending() && !self.is_visual() {
                self.highlight = false;
            }
            self.clear_pending();
            if self.is_visual() {
                self.leave_visual(core);
            }
            return Outcome::took(false);
        }
        if let Some(p) = self.prefix.take() {
            return self.prefixed(core, p, key);
        }
        if key.ctrl {
            let out = match key.ch {
                Some('r') => {
                    self.not_a_change = true;
                    for _ in 0..self.count1() {
                        core.redo();
                    }
                    self.clamp(core);
                    Outcome::took(true)
                }
                Some('d') => Outcome { consumed: true, view: Some(ViewCmd::HalfPage { down: true }), ..Outcome::default() },
                Some('u') => Outcome { consumed: true, view: Some(ViewCmd::HalfPage { down: false }), ..Outcome::default() },
                Some(c @ ('f' | 'b')) => Outcome { consumed: true, view: Some(ViewCmd::Page { down: c == 'f' }), ..Outcome::default() },
                Some(c @ ('e' | 'y')) => Outcome { consumed: true, view: Some(ViewCmd::ScrollLines { count: self.count1(), down: c == 'e' }), ..Outcome::default() },
                Some('o') => Outcome { consumed: true, view: Some(ViewCmd::History { forward: false }), ..Outcome::default() },
                Some('i') => Outcome { consumed: true, view: Some(ViewCmd::History { forward: true }), ..Outcome::default() },
                _ => Outcome::ignored(),
            };
            self.clear_pending();
            return out;
        }
        let c = match (key.ch, key.key.as_str()) {
            (Some(c), _) => c,
            (None, "left" | "backspace") => 'h',
            (None, "right") => 'l',
            (None, "up") => 'k',
            (None, "down") => 'j',
            // Enter on a link, in Normal with nothing waiting: follow it. With
            // a count it's a motion, as in Vim (3↵ moves three lines).
            (None, "enter") if !self.is_visual() && !self.is_pending() && self.cursor(core).is_some_and(|p| on_link(core, p)) => {
                self.clear_pending();
                return Outcome { consumed: true, view: Some(ViewCmd::FollowLink { notes_only: false }), ..Outcome::default() };
            }
            (None, "enter") => '+',
            _ => {
                self.clear_pending();
                return Outcome::ignored();
            }
        };
        // a count
        if c.is_ascii_digit() && (c != '0' || self.count.is_some()) {
            let d = c as usize - '0' as usize;
            self.count = Some((self.count.unwrap_or(0) * 10 + d).min(MAX_COUNT));
            return Outcome::took(false);
        }
        match c {
            '/' | '?' => {
                self.cmdline = Some((c == '/', String::new()));
                return Outcome::took(false);
            }
            '*' | '#' => {
                let fl = Flat::new(core);
                let Some(f) = self.cursor(core).map(|p| fl.at(p)) else { return Outcome::took(false) };
                let Some((start, word)) = word_from(&fl.text, f) else {
                    self.clear_pending();
                    return Outcome::took(false);
                };
                // From the word's start, so the next match isn't this word.
                if self.op.is_none() {
                    let p = fl.pos(start);
                    if self.is_visual() { self.head = Some(p) } else { core.sel = Some(Sel::caret(p)) }
                }
                self.last_search = Some(Search { query: word, forward: c == '*', whole_word: true });
                return self.motion(core, Motion::Search(true));
            }
            _ => {}
        }
        if self.is_visual() {
            return self.visual_key(core, c);
        }
        self.normal_key(core, c)
    }

    /// A key while `/` or `?` is typed: Enter searches (an empty query:
    /// the last one again), Esc gives up, Backspace on nothing too.
    fn cmdline_key(&mut self, core: &mut Core, key: VimKey) -> Outcome {
        if key.is_esc() {
            self.clear_pending();
            return Outcome::took(false);
        }
        let Some((forward, query)) = self.cmdline.as_mut() else { return Outcome::took(false) };
        match (key.ch, key.key.as_str()) {
            (None, "enter") => {
                let (forward, query) = (*forward, std::mem::take(query));
                self.cmdline = None;
                let query = if query.is_empty() {
                    match &self.last_search {
                        Some(s) => s.query.clone(),
                        None => {
                            self.clear_pending();
                            return Outcome::took(false);
                        }
                    }
                } else {
                    query
                };
                self.last_search = Some(Search { query, forward, whole_word: false });
                self.motion(core, Motion::Search(true))
            }
            (None, "backspace") => {
                if query.pop().is_none() {
                    self.clear_pending();
                }
                Outcome::took(false)
            }
            (Some(c), _) if !key.ctrl => {
                query.push(c);
                Outcome::took(false)
            }
            _ => Outcome::took(false),
        }
    }

    fn prefixed(&mut self, core: &mut Core, p: Prefix, key: VimKey) -> Outcome {
        let Some(c) = key.ch.filter(|_| !key.ctrl) else {
            self.clear_pending();
            return Outcome::took(false);
        };
        match p {
            Prefix::G => match c {
                'g' => self.motion(core, Motion::Top),
                'x' | 'd' => {
                    self.clear_pending();
                    Outcome { consumed: true, view: Some(ViewCmd::FollowLink { notes_only: c == 'd' }), ..Outcome::default() }
                }
                'v' => {
                    self.clear_pending();
                    if let Some((a, h, m)) = self.last_visual {
                        let ok = core.block_index(a.block).is_some() && core.block_index(h.block).is_some();
                        if ok {
                            self.mode = m;
                            self.anchor = Some(a);
                            self.head = Some(h);
                            self.show_visual(core);
                        }
                    }
                    Outcome::took(false)
                }
                _ => {
                    self.clear_pending();
                    Outcome::took(false)
                }
            },
            Prefix::Z => {
                let place = match c {
                    'z' => Some(Place::Middle),
                    't' => Some(Place::Top),
                    'b' => Some(Place::Bottom),
                    _ => None,
                };
                self.clear_pending();
                Outcome { consumed: true, view: place.map(ViewCmd::ScrollCursor), ..Outcome::default() }
            }
            Prefix::Leader { mut typed, len } => {
                let len = len as usize;
                if !c.is_ascii() || len >= LEADER_MAX {
                    self.clear_pending();
                    return Outcome::took(false);
                }
                typed[len] = c as u8;
                let so_far = std::str::from_utf8(&typed[..=len]).unwrap_or_default();
                if let Some(k) = LEADER_KEYS.iter().find(|k| k.keys == so_far) {
                    self.clear_pending();
                    let view = match k.does {
                        LeaderDo::View(v) => Some(v),
                        LeaderDo::Run { id, arg } => Some(ViewCmd::Run { id, arg }),
                        LeaderDo::Nothing => None,
                    };
                    return Outcome { consumed: true, view, ..Outcome::default() };
                }
                if LEADER_KEYS.iter().any(|k| k.keys.starts_with(so_far)) {
                    return self.wait_leader(typed, len + 1);
                }
                // Not a leader sequence: dropped, as after an unknown `z` key.
                self.clear_pending();
                Outcome::took(false)
            }
            // `]]` `[[`: the next or previous heading.
            Prefix::Bracket { forward } if c == if forward { ']' } else { '[' } => self.motion(core, if forward { Motion::NextHeading } else { Motion::PrevHeading }),
            Prefix::Bracket { forward } if c == 'n' || c == 'N' => {
                self.clear_pending();
                Outcome { consumed: true, view: Some(ViewCmd::Sibling { forward, edge: c == 'N' }), ..Outcome::default() }
            }
            // `]` or `[` then another key: dropped, as after an unknown `z` key.
            Prefix::Bracket { .. } => {
                self.clear_pending();
                Outcome::took(false)
            }
            Prefix::Find(k) => {
                self.last_find = Some((k, c));
                self.motion(core, Motion::Find(k, c, false))
            }
            Prefix::Replace => {
                let n = self.count1();
                self.clear_pending();
                Outcome::took(self.replace_chars(core, c, n))
            }
            Prefix::Object { inner } => {
                let fl = Flat::new(core);
                let Some(f) = self.cursor(core).map(|p| fl.at(p)) else { return Outcome::took(false) };
                let obj = text_object(&fl, f, c, inner);
                if self.is_visual() {
                    self.clear_pending();
                    if let Some((a, b, lines)) = obj {
                        if lines {
                            self.mode = Mode::VisualLine;
                        }
                        self.anchor = Some(fl.pos(a));
                        let end = if b > a { step_back(&fl.text, b) } else { a };
                        self.head = Some(fl.pos(end));
                    }
                    return Outcome::took(false);
                }
                let Some((op, _)) = self.op else {
                    self.clear_pending();
                    return Outcome::took(false);
                };
                self.clear_pending();
                match obj {
                    Some((a, b, lines)) => {
                        let changed = if lines {
                            self.apply_lines(core, &fl, op, line_no(&fl.text, a), line_no(&fl.text, b))
                        } else {
                            self.apply_chars(core, &fl, op, a, b)
                        };
                        self.finish_op(core, op, changed)
                    }
                    None => Outcome::took(false),
                }
            }
        }
    }

    fn normal_key(&mut self, core: &mut Core, c: char) -> Outcome {
        let n = self.count1();
        // An operator waits: its doubled key (`dd`), an object, or a motion.
        if let Some((op, _)) = self.op {
            if c == op.key() || (op == Op::Change && c == 'c') {
                let count = self.motion_count();
                self.clear_pending();
                let fl = Flat::new(core);
                let f = fl.at(core.sel.unwrap().caret);
                let l1 = line_no(&fl.text, f);
                let l2 = (l1 + count - 1).min(line_count(&fl.text) - 1);
                let changed = self.apply_lines(core, &fl, op, l1, l2);
                return self.finish_op(core, op, changed);
            }
            if c == 'i' || c == 'a' {
                self.prefix = Some(Prefix::Object { inner: c == 'i' });
                return Outcome::took(false);
            }
        }
        // Space with nothing pending leads the app's commands (`<space>zc`);
        // after a count or an operator it's still a step right.
        if c == ' ' && !self.is_pending() {
            return self.wait_leader([0; LEADER_MAX], 0);
        }
        // `]n` `[n` `]N` `[N`: the plugin's sibling notes.
        if (c == ']' || c == '[') && !self.is_pending() {
            return self.wait(Prefix::Bracket { forward: c == ']' });
        }
        if let Some(m) = self.motion_for(c) {
            return self.motion(core, m);
        }
        match c {
            'g' => self.wait(Prefix::G),
            'z' => self.wait(Prefix::Z),
            'f' => self.wait(Prefix::Find(FindKind::To)),
            't' => self.wait(Prefix::Find(FindKind::Till)),
            'F' => self.wait(Prefix::Find(FindKind::BackTo)),
            'T' => self.wait(Prefix::Find(FindKind::BackTill)),
            'r' if self.op.is_none() => self.wait(Prefix::Replace),
            'd' | 'c' | 'y' | '>' | '<' if self.op.is_none() => {
                let op = match c {
                    'd' => Op::Delete,
                    'c' => Op::Change,
                    'y' => Op::Yank,
                    '>' => Op::Indent,
                    _ => Op::Outdent,
                };
                self.op = Some((op, self.count.take()));
                Outcome::took(false)
            }
            _ if self.op.is_some() => {
                // not a motion: the operator's off
                self.clear_pending();
                Outcome::took(false)
            }
            'i' | 'a' | 'I' | 'A' | 'o' | 'O' => {
                let fl = Flat::new(core);
                let f = fl.at(core.sel.unwrap().caret);
                let s = &fl.text;
                match c {
                    'i' => self.begin_insert(core, None),
                    'a' => {
                        let at = if f < line_end(s, f) { step_forward(s, f) } else { f };
                        self.begin_insert(core, Some(fl.pos(at)));
                    }
                    'I' => self.begin_insert(core, Some(fl.pos(first_non_blank(s, f)))),
                    'A' => self.begin_insert(core, Some(fl.pos(line_end(s, f)))),
                    _ => {
                        core.begin_group();
                        self.open_line(core, &fl, f, c == 'o');
                        self.begin_insert(core, None);
                    }
                }
                self.count = None;
                Outcome::took(false)
            }
            'x' | 'X' | 's' => {
                let fl = Flat::new(core);
                let f = fl.at(core.sel.unwrap().caret);
                let s = &fl.text;
                let (ls, le) = (line_start(s, f), line_end(s, f));
                let (mut a, mut b) = (f, f);
                for _ in 0..n {
                    if c == 'X' {
                        if a > ls {
                            a = step_back(s, a);
                        }
                    } else if b < le {
                        b = step_forward(s, b);
                    }
                }
                self.count = None;
                if c == 's' {
                    return self.op_chars(core, &fl, Op::Change, a, b);
                }
                if a == b {
                    return Outcome::took(false);
                }
                self.op_chars(core, &fl, Op::Delete, a, b)
            }
            'S' => {
                self.op = Some((Op::Change, None));
                self.normal_key(core, 'c')
            }
            'D' | 'C' | 'Y' => {
                let op = match c {
                    'D' => Op::Delete,
                    'C' => Op::Change,
                    _ => Op::Yank,
                };
                self.op = Some((op, None));
                self.motion(core, Motion::LineEnd)
            }
            'p' | 'P' => {
                self.count = None;
                Outcome::took(self.paste(core, c == 'p', n))
            }
            'J' => {
                self.count = None;
                let mut changed = false;
                core.checkpoint();
                for _ in 0..n.max(2) - 1 {
                    changed |= join_once(core);
                }
                if !changed {
                    core.undo_drop_last();
                }
                self.clamp(core);
                Outcome::took(changed)
            }
            '~' => {
                self.count = None;
                Outcome::took(self.toggle_case(core, n))
            }
            'u' => {
                self.count = None;
                self.not_a_change = true;
                for _ in 0..n {
                    core.undo();
                }
                self.clamp(core);
                Outcome::took(true)
            }
            '.' => {
                let count = self.count.take();
                let changed = self.repeat(core, count);
                self.not_a_change = true;
                Outcome::took(changed)
            }
            'v' => {
                self.count = None;
                self.enter_visual(core, Mode::Visual);
                Outcome::took(false)
            }
            'V' => {
                self.count = None;
                self.enter_visual(core, Mode::VisualLine);
                Outcome::took(false)
            }
            'H' | 'M' | 'L' => {
                self.count = None;
                let place = match c {
                    'H' => Place::Top,
                    'M' => Place::Middle,
                    _ => Place::Bottom,
                };
                Outcome { consumed: true, view: Some(ViewCmd::ScreenRow(place)), ..Outcome::default() }
            }
            _ => {
                self.count = None;
                Outcome::took(false)
            }
        }
    }

    fn wait(&mut self, p: Prefix) -> Outcome {
        self.prefix = Some(p);
        Outcome::took(false)
    }

    /// The word under the cursor, or the next on its line (as `*` takes
    /// it), for a search.
    pub fn word_under_cursor(&self, core: &Core) -> Option<String> {
        let fl = Flat::new(core);
        let f = fl.at(self.cursor(core)?);
        word_from(&fl.text, f).map(|(_, w)| w)
    }

    /// The leader waits for its next key, its wait started again.
    fn wait_leader(&mut self, typed: [u8; LEADER_MAX], len: usize) -> Outcome {
        self.leader_step += 1;
        self.wait(Prefix::Leader { typed, len: len as u8 })
    }

    /// The leader is waiting: this wait's number, for `expire_leader`. The
    /// editor ends it `LEADER_TIMEOUT` after the last key.
    pub fn leader_waiting(&self) -> Option<u64> {
        matches!(self.prefix, Some(Prefix::Leader { .. })).then_some(self.leader_step)
    }

    /// The leader's wait `step` is over. If no key came since: a Space alone
    /// is Vim's Space (a step right); what was typed after it is dropped.
    /// Not consumed if another key came first (its own wait goes on).
    pub fn expire_leader(&mut self, core: &mut Core, step: u64) -> Outcome {
        let Some(Prefix::Leader { len, .. }) = self.prefix else { return Outcome::ignored() };
        if step != self.leader_step {
            return Outcome::ignored();
        }
        self.clear_pending();
        self.keys.clear();
        if len == 0 {
            let out = self.motion(core, Motion::Right);
            if self.is_visual() {
                self.show_visual(core);
            }
            return out;
        }
        Outcome::took(false)
    }

    fn motion_for(&self, c: char) -> Option<Motion> {
        Some(match c {
            'h' => Motion::Left,
            'l' | ' ' => Motion::Right,
            'j' | '+' => Motion::Down,
            'k' | '-' => Motion::Up,
            'w' => Motion::WordStart(false),
            'W' => Motion::WordStart(true),
            'b' => Motion::WordBack(false),
            'B' => Motion::WordBack(true),
            'e' => Motion::WordEnd(false),
            'E' => Motion::WordEnd(true),
            '0' => Motion::LineStart,
            '^' => Motion::FirstNonBlank,
            '$' => Motion::LineEnd,
            'G' => Motion::Bottom,
            '{' => Motion::PrevBlock,
            '}' => Motion::NextBlock,
            '%' => Motion::Match,
            'n' => {
                self.last_search.as_ref()?;
                Motion::Search(true)
            }
            'N' => {
                self.last_search.as_ref()?;
                Motion::Search(false)
            }
            ';' | ',' => {
                let (k, ch) = self.last_find?;
                Motion::Find(if c == ',' { k.reversed() } else { k }, ch, true)
            }
            _ => return None,
        })
    }

    /// Where motion `m` goes from `f`, and how an operator takes it.
    fn target(&self, fl: &Flat, f: usize, m: Motion, count: usize, with_op: bool) -> Option<(usize, Kind)> {
        let s = &fl.text;
        let n = count.max(1);
        Some(match m {
            Motion::Left => {
                let ls = line_start(s, f);
                let mut t = f;
                for _ in 0..n {
                    if t > ls {
                        t = step_back(s, t);
                    }
                }
                (t, Kind::Exclusive)
            }
            Motion::Right => {
                let limit = if with_op { line_end(s, f) } else { last_char(s, f) };
                let mut t = f;
                for _ in 0..n {
                    if t < limit {
                        t = step_forward(s, t);
                    }
                }
                (t, Kind::Exclusive)
            }
            Motion::Down | Motion::Up => {
                let l = line_no(s, f);
                let last = line_count(s) - 1;
                let to = if m == Motion::Down { (l + n).min(last) } else { l.saturating_sub(n) };
                if to == l && with_op && n > 0 && (m == Motion::Down && l == last || m == Motion::Up && l == 0) {
                    return None;
                }
                (line_at(s, to), Kind::Linewise)
            }
            Motion::WordStart(big) => {
                let mut t = f;
                for i in 0..n {
                    let next = next_word(s, t, big);
                    // `dw` on a line's last word stops at the line's end.
                    if with_op && i == n - 1 && line_no(s, next) > line_no(s, t) {
                        t = line_end(s, t).max(t);
                        if t == f {
                            t = next;
                        }
                        break;
                    }
                    t = next;
                }
                (t, Kind::Exclusive)
            }
            Motion::WordEnd(big) => {
                let mut t = f;
                for _ in 0..n {
                    t = word_end(s, t, big);
                }
                (t, Kind::Inclusive)
            }
            Motion::ChangeWord(big) => {
                let c = class_at(s, f, big);
                let mut t = f;
                loop {
                    let k = step_forward(s, t);
                    if k < s.len() && class_at(s, k, big) == c {
                        t = k;
                    } else {
                        break;
                    }
                }
                for _ in 1..n {
                    t = word_end(s, t, big);
                }
                (t, Kind::Inclusive)
            }
            Motion::WordBack(big) => {
                let mut t = f;
                for _ in 0..n {
                    t = prev_word(s, t, big);
                }
                (t, Kind::Exclusive)
            }
            Motion::LineStart => (line_start(s, f), Kind::Exclusive),
            Motion::FirstNonBlank => (first_non_blank(s, f), Kind::Exclusive),
            Motion::LineEnd => {
                let l = (line_no(s, f) + n - 1).min(line_count(s) - 1);
                (line_end(s, line_at(s, l)), Kind::Exclusive)
            }
            Motion::Top => {
                let l = self.count.map_or(0, |c| c.saturating_sub(1)).min(line_count(s) - 1);
                (first_non_blank(s, line_at(s, l)), Kind::Linewise)
            }
            Motion::Bottom => {
                let l = self.count.map_or(line_count(s) - 1, |c| c.saturating_sub(1)).min(line_count(s) - 1);
                (first_non_blank(s, line_at(s, l)), Kind::Linewise)
            }
            Motion::NextBlock => {
                let mut bi = fl.block_at(f);
                let mut t = f;
                for _ in 0..n {
                    if bi + 1 < fl.starts.len() {
                        bi += 1;
                        t = fl.block_start(bi);
                    } else {
                        t = s.len();
                        break;
                    }
                }
                (t, Kind::Exclusive)
            }
            Motion::NextHeading => {
                let mut bi = fl.block_at(f);
                for _ in 0..n {
                    bi = (bi + 1..fl.starts.len()).find(|&i| fl.headings[i])?;
                }
                (fl.block_start(bi), Kind::Exclusive)
            }
            Motion::PrevHeading => {
                let mut t = f;
                for _ in 0..n {
                    let bi = fl.block_at(t);
                    // Inside a heading: its start first.
                    let bi = if fl.headings[bi] && t > fl.block_start(bi) { bi } else { (0..bi).rev().find(|&i| fl.headings[i])? };
                    t = fl.block_start(bi);
                }
                (t, Kind::Exclusive)
            }
            Motion::PrevBlock => {
                let mut t = f;
                for _ in 0..n {
                    let bi = fl.block_at(t);
                    t = if t > fl.block_start(bi) || bi == 0 { fl.block_start(bi) } else { fl.block_start(bi - 1) };
                }
                (t, Kind::Exclusive)
            }
            Motion::Find(k, c, again) => {
                let t = find_in_line(s, f, k, c, n, again)?;
                let kind = if matches!(k, FindKind::To | FindKind::Till) { Kind::Inclusive } else { Kind::Exclusive };
                (t, kind)
            }
            Motion::Match => (matching_bracket(fl, f)?, Kind::Inclusive),
            Motion::Search(same) => {
                let search = self.last_search.as_ref()?;
                let forward = search.forward == same;
                let hits = matches_in(s, &search.query, search.whole_word);
                if hits.is_empty() {
                    return None;
                }
                let mut t = f;
                for _ in 0..n.min(hits.len()) {
                    t = if forward {
                        // the first after the cursor, round to the top
                        hits.iter().copied().find(|&h| h > t).unwrap_or(hits[0])
                    } else {
                        hits.iter().copied().rev().find(|&h| h < t).unwrap_or(*hits.last().unwrap())
                    };
                }
                (t, Kind::Exclusive)
            }
        })
    }

    fn motion(&mut self, core: &mut Core, m: Motion) -> Outcome {
        let count = self.motion_count();
        let op = self.op.map(|(o, _)| o);
        let Some(cur) = self.cursor(core) else { return Outcome::took(false) };
        // From a table cell, the note-wide motions (gg, G, { }, [[ ]], n N)
        // go over the whole note, from the table, as in Vim. The others,
        // and any with an operator, stay in the cell.
        // A search without an operator or Visual looks in cells too.
        if let Motion::Search(same) = m
            && op.is_none()
            && !self.is_visual()
        {
            self.clear_pending();
            self.highlight = true;
            if let Some(p) = self.search_into_cells(core, cur, same, count) {
                self.at_line_end = false;
                self.goal = None;
                core.sel = Some(Sel::caret(p));
                self.clamp(core);
            }
            return Outcome::took(false);
        }
        let note_wide = matches!(
            m,
            Motion::Top | Motion::Bottom | Motion::PrevBlock | Motion::NextBlock | Motion::PrevHeading | Motion::NextHeading | Motion::Search(_)
        );
        let (fl, f) = match core.cell_at(cur.block) {
            Some(c) if note_wide && op.is_none() => {
                let fl = Flat::note(core);
                let f = fl.at(Pos { block: core.doc.blocks[c.table].id, offset: 0 });
                (fl, f)
            }
            _ => {
                let fl = Flat::new(core);
                let f = fl.at(cur);
                (fl, f)
            }
        };
        // `j` / `k` without an operator: by laid-out rows (the editor).
        if op.is_none() && matches!(m, Motion::Down | Motion::Up) {
            self.clear_pending();
            return Outcome { consumed: true, view: Some(ViewCmd::Rows { count, down: m == Motion::Down }), ..Outcome::default() };
        }
        // `cw` on a word changes to its end, as `ce`.
        let m = match (op, m) {
            (Some(Op::Change), Motion::WordStart(big)) if class_at(&fl.text, f, big) != 0 => Motion::ChangeWord(big),
            _ => m,
        };
        let target = self.target(&fl, f, m, count, op.is_some());
        self.clear_pending();
        if matches!(m, Motion::Search(_)) {
            self.highlight = true;
        }
        let Some((t, kind)) = target else { return Outcome::took(false) };
        match op {
            None => {
                self.at_line_end = m == Motion::LineEnd;
                self.goal = if self.at_line_end { Some(usize::MAX) } else { None };
                let t = normal_at(&fl.text, t);
                if self.is_visual() {
                    self.head = Some(fl.pos(t));
                } else {
                    core.sel = Some(Sel::caret(fl.pos(t)));
                }
                Outcome::took(false)
            }
            Some(op) => {
                let s = &fl.text;
                let changed = match kind {
                    Kind::Linewise => {
                        let (a, b) = (line_no(s, f.min(t)), line_no(s, f.max(t)));
                        self.apply_lines(core, &fl, op, a, b)
                    }
                    Kind::Exclusive | Kind::Inclusive => {
                        let (a, mut b) = (f.min(t), f.max(t));
                        if kind == Kind::Inclusive && b < s.len() {
                            b = step_forward(s, b);
                        }
                        self.apply_chars(core, &fl, op, a, b)
                    }
                };
                self.finish_op(core, op, changed)
            }
        }
    }

    fn finish_op(&mut self, core: &mut Core, op: Op, changed: bool) -> Outcome {
        let clipboard = matches!(op, Op::Delete | Op::Change | Op::Yank).then(|| self.register.text.clone());
        if self.mode != Mode::Insert {
            self.clamp(core);
        }
        Outcome { consumed: true, changed, view: None, clipboard: clipboard.filter(|_| changed || op == Op::Yank) }
    }

    fn op_chars(&mut self, core: &mut Core, fl: &Flat, op: Op, a: usize, b: usize) -> Outcome {
        let changed = self.apply_chars(core, fl, op, a, b);
        self.finish_op(core, op, changed)
    }

    /// Operator `op` on the characters `[a, b)`.
    fn apply_chars(&mut self, core: &mut Core, fl: &Flat, op: Op, a: usize, b: usize) -> bool {
        let s = &fl.text;
        let (pa, pb) = (fl.pos(a), fl.pos(b));
        match op {
            Op::Yank => {
                self.register = Register { text: s[a..b].to_string(), ..Register::default() };
                core.sel = Some(Sel::caret(pa));
                false
            }
            Op::Delete | Op::Change => {
                if op == Op::Change {
                    core.begin_group();
                }
                if a < b {
                    self.register = Register { text: s[a..b].to_string(), ..Register::default() };
                    core.reset_coalesce();
                    core.checkpoint();
                    let at = core.apply_delete_range(Sel { anchor: pa, caret: pb });
                    core.sel = Some(Sel::caret(at));
                }
                if op == Op::Change {
                    self.begin_insert(core, None);
                }
                a < b
            }
            Op::Indent | Op::Outdent => self.apply_lines(core, fl, op, line_no(s, a), line_no(s, b.max(a))),
        }
    }

    /// Operator `op` on lines `l1..=l2`.
    fn apply_lines(&mut self, core: &mut Core, fl: &Flat, op: Op, l1: usize, l2: usize) -> bool {
        let s = &fl.text;
        let (a, b) = (line_at(s, l1), line_end(s, line_at(s, l2)));
        match op {
            Op::Yank => {
                self.register = self.lines_register(core, fl, l1, l2);
                core.sel = Some(Sel::caret(fl.pos(a)));
                false
            }
            Op::Delete => {
                self.register = self.lines_register(core, fl, l1, l2);
                core.reset_coalesce();
                core.checkpoint();
                delete_lines(core, fl, l1, l2);
                let nf = Flat::new(core);
                let l = l1.min(line_count(&nf.text) - 1);
                core.sel = Some(Sel::caret(nf.pos(first_non_blank(&nf.text, line_at(&nf.text, l)))));
                true
            }
            Op::Change => {
                self.register = self.lines_register(core, fl, l1, l2);
                core.begin_group();
                if l2 > l1 {
                    delete_lines(core, fl, l1 + 1, l2);
                }
                // the first line emptied (its block's kind stays)
                let nf = Flat::new(core);
                let ls = line_at(&nf.text, l1);
                let le = line_end(&nf.text, ls);
                let (pa, pb) = (nf.pos(ls), nf.pos(le));
                if le > ls {
                    core.checkpoint();
                    core.apply_delete_range(Sel { anchor: pa, caret: pb });
                }
                self.begin_insert(core, Some(pa));
                b > a || l2 > l1
            }
            Op::Indent | Op::Outdent => {
                let caret = core.sel;
                core.sel = Some(Sel { anchor: fl.pos(a), caret: fl.pos(b) });
                let before = core.revision();
                for _ in 0..self.count1() {
                    if op == Op::Indent { core.indent() } else { core.outdent() }
                }
                core.sel = caret;
                core.revision() != before
            }
        }
    }

    /// Lines `l1..=l2` as a linewise register: whole blocks as they are,
    /// lines from inside a block as a block of their own of its kind.
    fn lines_register(&self, core: &Core, fl: &Flat, l1: usize, l2: usize) -> Register {
        let s = &fl.text;
        let (a, b) = (line_at(s, l1), line_end(s, line_at(s, l2)));
        let (b1, b2) = (fl.block_at(a), fl.block_at(b));
        let mut blocks = vec![];
        let mut code_lines = false;
        for bi in b1..=b2 {
            let block = &core.doc.blocks[bi];
            let (bs, be) = (fl.block_start(bi), fl.block_end(bi));
            let (x, y) = (a.max(bs), b.min(be));
            if x == bs && y == be {
                blocks.push(block.clone());
            } else {
                let mut part = block.clone();
                part.text = block.text.slice(x - bs..y - bs);
                code_lines = b1 == b2 && matches!(block.kind, BlockKind::Code { .. });
                blocks.push(part);
            }
        }
        Register { text: format!("{}\n", &s[a..b]), linewise: true, blocks, code_lines }
    }

    // ---- simple changes ----

    fn replace_chars(&mut self, core: &mut Core, c: char, n: usize) -> bool {
        let fl = Flat::new(core);
        let f = fl.at(core.sel.unwrap().caret);
        let s = &fl.text;
        let le = line_end(s, f);
        let mut ends = vec![];
        let mut j = f;
        for _ in 0..n {
            if j >= le {
                return false;
            }
            let k = step_forward(s, j);
            ends.push((j, k));
            j = k;
        }
        core.reset_coalesce();
        core.checkpoint();
        let mut last = f;
        // from the back, so earlier offsets stay put
        for (x, y) in ends.into_iter().rev() {
            let (px, py) = (fl.pos(x), fl.pos(y));
            if let Some(i) = core.block_index(px.block) {
                let t = &mut core.doc.blocks[i].text;
                let marks = t.marks_at(px.offset);
                let mut r = RichText::default();
                r.push(&c.to_string(), marks);
                t.replace(px.offset..py.offset, &r);
            }
            last = last.max(x);
        }
        // on the last replaced character
        let nf = Flat::new(core);
        let shift = (n - 1) * c.len_utf8();
        let f_last = (f + shift).min(nf.text.len());
        let _ = last;
        core.sel = Some(Sel::caret(nf.pos(clamp_boundary(&nf.text, f_last))));
        true
    }

    fn toggle_case(&mut self, core: &mut Core, n: usize) -> bool {
        let fl = Flat::new(core);
        let f = fl.at(core.sel.unwrap().caret);
        let le = line_end(&fl.text, f);
        let mut b = f;
        for _ in 0..n {
            if b < le {
                b = step_forward(&fl.text, b);
            }
        }
        if b == f {
            return false;
        }
        let changed = self.change_case(core, &fl, f, b, None);
        let nf = Flat::new(core);
        let after = (b + nf.text.len()).saturating_sub(fl.text.len());
        core.sel = Some(Sel::caret(nf.pos(normal_at(&nf.text, after))));
        changed
    }

    /// Flip (`None`), lower (`Some(false)`) or raise the case of `[a, b)`.
    fn change_case(&mut self, core: &mut Core, fl: &Flat, a: usize, b: usize, upper: Option<bool>) -> bool {
        let src = &fl.text[a..b];
        let flipped: String = src
            .chars()
            .flat_map(|c| -> Vec<char> {
                let up = match upper {
                    Some(u) => u,
                    None => !c.is_uppercase(),
                };
                if up { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
            })
            .collect();
        if flipped == src {
            return false;
        }
        core.reset_coalesce();
        core.checkpoint();
        // block by block, from the back
        let (b1, b2) = (fl.block_at(a), fl.block_at(b));
        for bi in (b1..=b2).rev() {
            let (bs, be) = (fl.block_start(bi), fl.block_end(bi));
            let (x, y) = (a.max(bs), b.min(be));
            if x >= y || !texty(&core.doc.blocks[bi].kind) {
                continue;
            }
            let part = &fl.text[x..y];
            let new: String = part
                .chars()
                .flat_map(|c| -> Vec<char> {
                    let up = upper.unwrap_or(!c.is_uppercase());
                    if up { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
                })
                .collect();
            let t = &mut core.doc.blocks[bi].text;
            // keep each character's marks: replace character by character
            let mut off = x - bs;
            let mut out = RichText::default();
            let mut src_chars = part.char_indices().peekable();
            let mut new_chars = new.chars();
            while let Some((i, c)) = src_chars.next() {
                let m = t.marks_at(x - bs + i + 1);
                let mapped: String = if new.chars().count() == part.chars().count() {
                    new_chars.next().map(String::from).unwrap_or_default()
                } else {
                    let up = upper.unwrap_or(!c.is_uppercase());
                    if up { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
                };
                out.push(&mapped, m);
            }
            t.replace(off..y - bs, &out);
            off += 0;
            let _ = off;
        }
        true
    }

    fn open_line(&mut self, core: &mut Core, fl: &Flat, f: usize, below: bool) {
        let bi = fl.block_at(f);
        let block = &core.doc.blocks[bi];
        let id = block.id;
        if matches!(block.kind, BlockKind::Code { .. }) {
            // a new line inside the code block
            let s = &fl.text;
            let at = if below { line_end(s, f) } else { line_start(s, f) };
            let p = fl.pos(at);
            core.checkpoint();
            core.sel = Some(Sel::caret(p));
            core.insert_at_caret("\n");
            if !below {
                core.sel = Some(Sel::caret(p));
            }
            return;
        }
        // What Return would make: a list goes on (a to-do unticked);
        // next to anything else, a plain paragraph.
        let kind = match &block.kind {
            BlockKind::Todo { .. } => BlockKind::Todo { done: false },
            k @ (BlockKind::Bullet | BlockKind::Ordered) => k.clone(),
            _ => BlockKind::Text,
        };
        let depth = block.depth;
        core.checkpoint();
        let new = core.fresh_id();
        let mut b = Block::new(new, kind);
        b.depth = depth;
        let at = if below { bi + 1 } else { bi };
        core.doc.blocks.insert(at, b);
        let _ = id;
        core.sel = Some(Sel::caret(Pos { block: new, offset: 0 }));
    }

    /// Put the register `n` times: after the cursor (`p`) or before it.
    fn paste(&mut self, core: &mut Core, after: bool, n: usize) -> bool {
        let reg = self.register.clone();
        if reg.text.is_empty() && reg.blocks.is_empty() {
            return false;
        }
        let fl = Flat::new(core);
        let Some(caret) = core.sel.map(|s| s.caret) else { return false };
        let f = fl.at(caret);
        let s = &fl.text;
        let n = n.min(100);
        if reg.linewise {
            let bi = fl.block_at(f);
            let in_code = matches!(core.doc.blocks[bi].kind, BlockKind::Code { .. });
            core.reset_coalesce();
            core.checkpoint();
            if reg.code_lines && in_code {
                let lines = reg.text.strip_suffix('\n').unwrap_or(&reg.text);
                let mut text = String::new();
                for i in 0..n {
                    if i > 0 {
                        text.push('\n');
                    }
                    text.push_str(lines);
                }
                let (at, ins) = if after { (line_end(s, f), format!("\n{text}")) } else { (line_start(s, f), format!("{text}\n")) };
                let p = fl.pos(at);
                core.sel = Some(Sel::caret(p));
                core.insert_at_caret(&ins);
                let first = if after { at + 1 } else { at };
                let nf = Flat::new(core);
                core.sel = Some(Sel::caret(nf.pos(first_non_blank(&nf.text, first))));
                return true;
            }
            let blocks: Vec<Block> = if reg.blocks.is_empty() {
                reg.text
                    .strip_suffix('\n')
                    .unwrap_or(&reg.text)
                    .split('\n')
                    .map(|l| {
                        let mut b = Block::new(BlockId(0), BlockKind::Text);
                        b.text = RichText::plain(l);
                        b
                    })
                    .collect()
            } else {
                reg.blocks.clone()
            };
            let mut at = if after { bi + 1 } else { bi };
            let mut first = None;
            for _ in 0..n {
                for b in &blocks {
                    let mut b = b.clone();
                    renumber(core, &mut b);
                    first.get_or_insert(b.id);
                    core.doc.blocks.insert(at, b);
                    at += 1;
                }
            }
            if let Some(id) = first {
                let nf = Flat::new(core);
                let p = nf.at(Pos { block: id, offset: 0 });
                core.sel = Some(Sel::caret(nf.pos(first_non_blank(&nf.text, p))));
            }
            return true;
        }
        // by characters
        let at = if after && f < line_end(s, f) { step_forward(s, f) } else { f };
        let text = reg.text.repeat(n);
        core.sel = Some(Sel::caret(fl.pos(at)));
        if text.contains('\n') {
            core.paste(&text);
            core.sel = Some(Sel::caret(fl.pos(at)));
            self.clamp(core);
            return true;
        }
        core.reset_coalesce();
        core.checkpoint();
        let p = fl.pos(at);
        // atomic blocks: Core's own paste puts a paragraph after them
        if core.block_index(p.block).is_some_and(|i| !texty(&core.doc.blocks[i].kind)) {
            core.paste(&text);
            return true;
        }
        core.insert_at_caret(&text);
        let end = at + text.len();
        let nf = Flat::new(core);
        core.sel = Some(Sel::caret(nf.pos(step_back(&nf.text, end))));
        true
    }

    /// `.`: the last change again (with `count` instead of its own).
    fn repeat(&mut self, core: &mut Core, count: Option<usize>) -> bool {
        let Some(change) = self.last_change.clone() else { return false };
        let mut keys = change.keys.clone();
        if let Some(n) = count {
            // drop its own count, put the new one first
            let digits = keys.iter().take_while(|k| k.ch.is_some_and(|c| c.is_ascii_digit() && c != '0') || (k.ch == Some('0') && false)).count();
            keys.drain(..digits);
            let mut with: Vec<VimKey> = n.to_string().chars().map(VimKey::ch).collect();
            with.extend(keys);
            keys = with;
        }
        self.replaying = true;
        let before = core.revision();
        for k in keys {
            self.handle_key(core, k);
        }
        if self.mode == Mode::Insert {
            replay_typed(core, &change.typed);
            self.handle_key(core, VimKey::named("escape"));
        }
        self.replaying = false;
        self.keys.clear();
        core.revision() != before
    }

    // ---- Visual ----

    fn visual_key(&mut self, core: &mut Core, c: char) -> Outcome {
        // Space leads here too, as his Neovim's Visual-mode leader maps do
        // (␣zp asks about the selection): the selection stays for the
        // command. Alone, once the wait is over, it's still a step right.
        if c == ' ' && !self.is_pending() {
            return self.wait_leader([0; LEADER_MAX], 0);
        }
        if let Some(m) = self.motion_for(c) {
            return self.motion(core, m);
        }
        let fl = Flat::new(core);
        let Some((a, b, lines)) = self.visual_range(&fl) else { return Outcome::took(false) };
        let n = self.count1();
        let leave = |me: &mut Self, _core: &mut Core| {
            if let (Some(a), Some(h)) = (me.anchor, me.head) {
                me.last_visual = Some((a, h, me.mode));
            }
            me.mode = Mode::Normal;
            me.anchor = None;
            me.head = None;
        };
        let op = match c {
            'd' | 'x' | 'X' | 'D' => Some(Op::Delete),
            'c' | 's' | 'S' | 'C' => Some(Op::Change),
            'y' | 'Y' => Some(Op::Yank),
            '>' => Some(Op::Indent),
            '<' => Some(Op::Outdent),
            _ => None,
        };
        if let Some(op) = op {
            self.clear_pending();
            let whole = lines || matches!(c, 'X' | 'D' | 'S' | 'C' | 'Y');
            leave(self, core);
            let changed = if whole {
                let s = &fl.text;
                self.apply_lines(core, &fl, op, line_no(s, a), line_no(s, b))
            } else {
                self.apply_chars(core, &fl, op, a, b)
            };
            if op == Op::Indent || op == Op::Outdent {
                core.sel = Some(Sel::caret(fl.pos(line_start(&fl.text, a))));
                // `count>` indents count times
                let _ = n;
            }
            return self.finish_op(core, op, changed);
        }
        match c {
            'o' => {
                std::mem::swap(&mut self.anchor, &mut self.head);
                Outcome::took(false)
            }
            'v' | 'V' => {
                let want = if c == 'v' { Mode::Visual } else { Mode::VisualLine };
                if self.mode == want {
                    self.leave_visual(core);
                } else {
                    self.mode = want;
                }
                self.count = None;
                Outcome::took(false)
            }
            'g' => self.wait(Prefix::G),
            'f' => self.wait(Prefix::Find(FindKind::To)),
            't' => self.wait(Prefix::Find(FindKind::Till)),
            'F' => self.wait(Prefix::Find(FindKind::BackTo)),
            'T' => self.wait(Prefix::Find(FindKind::BackTill)),
            'i' | 'a' => self.wait(Prefix::Object { inner: c == 'i' }),
            '~' | 'u' | 'U' => {
                self.count = None;
                let upper = match c {
                    'u' => Some(false),
                    'U' => Some(true),
                    _ => None,
                };
                leave(self, core);
                let changed = self.change_case(core, &fl, a, b, upper);
                core.sel = Some(Sel::caret(fl.pos(a)));
                self.clamp(core);
                Outcome::took(changed)
            }
            'p' | 'P' => {
                // `p` puts the register in place of the selection, and the
                // register then holds what was replaced; `P` keeps it (as
                // in Neovim).
                self.count = None;
                let st = &fl.text;
                let replaced = if lines {
                    self.lines_register(core, &fl, line_no(st, a), line_no(st, b))
                } else {
                    Register { text: st[a..b].to_string(), ..Register::default() }
                };
                let mut reg = self.register.clone();
                if reg.text.is_empty() && reg.blocks.is_empty() {
                    return Outcome::took(false);
                }
                leave(self, core);
                core.begin_group();
                if lines {
                    if !reg.linewise {
                        reg = Register { text: format!("{}\n", reg.text), linewise: true, blocks: vec![], code_lines: false };
                    }
                    let (l1, l2) = (line_no(st, a), line_no(st, b));
                    let whole = l1 == 0 && l2 == line_count(st) - 1;
                    core.checkpoint();
                    delete_lines(core, &fl, l1, l2);
                    let nf = Flat::new(core);
                    let after = !whole && l1 >= line_count(&nf.text);
                    let l = l1.min(line_count(&nf.text) - 1);
                    core.sel = Some(Sel::caret(nf.pos(line_at(&nf.text, l))));
                    self.register = reg.clone();
                    self.paste(core, after, n);
                    if whole {
                        // the empty block `delete_lines` left behind
                        if let Some(last) = core.doc.blocks.last()
                            && last.text.text.is_empty()
                            && core.doc.blocks.len() > 1
                        {
                            core.doc.blocks.pop();
                        }
                    }
                } else {
                    core.checkpoint();
                    let at = core.apply_delete_range(Sel { anchor: fl.pos(a), caret: fl.pos(b) });
                    core.sel = Some(Sel::caret(at));
                    self.register = reg.clone();
                    self.paste(core, false, n);
                }
                core.end_group();
                self.register = if c == 'p' { replaced } else { reg };
                self.clamp(core);
                Outcome { consumed: true, changed: true, clipboard: (c == 'p').then(|| self.register.text.clone()), view: None }
            }
            'J' => {
                self.count = None;
                let s = &fl.text;
                let joins = (line_no(s, b) - line_no(s, a)).max(1);
                leave(self, core);
                core.sel = Some(Sel::caret(fl.pos(a)));
                core.checkpoint();
                let mut changed = false;
                for _ in 0..joins {
                    changed |= join_once(core);
                }
                if !changed {
                    core.undo_drop_last();
                }
                self.clamp(core);
                Outcome::took(changed)
            }
            'r' => self.wait(Prefix::Replace),
            _ => {
                self.count = None;
                Outcome::took(false)
            }
        }
    }

    /// `j` / `k` without a layout (tests, a note not laid out yet): by
    /// lines, keeping the column.
    pub fn rows_without_layout(&mut self, core: &mut Core, count: usize, down: bool) {
        let fl = Flat::new(core);
        let Some(cur) = self.cursor(core) else { return };
        let s = &fl.text;
        let f = fl.at(cur);
        let col = s[line_start(s, f)..f].chars().count();
        let goal = *self.goal.get_or_insert(col);
        let l = line_no(s, f);
        let to = if down { (l + count).min(line_count(s) - 1) } else { l.saturating_sub(count) };
        let ls = line_at(s, to);
        let le = line_end(s, ls);
        let mut t = ls;
        let mut i = 0;
        while i < goal && t < le {
            t = step_forward(s, t);
            i += 1;
        }
        let t = normal_at(s, t);
        self.set_cursor(core, fl.pos(t));
    }

    /// After the editor moved the cursor by rows: the kept column stays;
    /// any other move forgets it.
    pub fn moved_sideways(&mut self) {
        self.goal = None;
        self.at_line_end = false;
    }

    /// The system clipboard changed (another app copied): `p` puts that.
    pub fn sync_clipboard(&mut self, text: Option<String>) {
        let Some(text) = text else { return };
        if text.is_empty() || text == self.register.text {
            return;
        }
        let linewise = text.ends_with('\n');
        self.register = Register { text, linewise, blocks: vec![], code_lines: false };
    }
}

/// What an Insert typed, again (`.`, a count).
fn replay_typed(core: &mut Core, typed: &[Typed]) {
    for t in typed {
        match t {
            Typed::Text(s) => core.insert(s),
            Typed::Enter => core.split(),
            Typed::Backspace => core.backspace(),
        }
    }
}

/// `J` once at the caret: the next line (inside the block) or the next
/// block's text joins this line, with one space between.
fn join_once(core: &mut Core) -> bool {
    let fl = Flat::new(core);
    let Some(caret) = core.sel.map(|s| s.caret) else { return false };
    let f = fl.at(caret);
    let s = &fl.text;
    let bi = fl.block_at(f);
    let le = line_end(s, f);
    if le >= s.len() {
        return false;
    }
    let bs = fl.block_start(bi);
    let block_len = fl.block_end(bi) - bs;
    if le < fl.block_end(bi) {
        // a line break inside the block
        let mut z = le + 1;
        while z < s.len() && matches!(s.as_bytes()[z], b' ' | b'\t') && z < fl.block_end(bi) {
            z += 1;
        }
        let gap = if le > line_start(s, f) && z < line_end(s, z) && s.as_bytes()[le - 1] != b' ' { " " } else { "" };
        let t = &mut core.doc.blocks[bi].text;
        let marks = t.marks_at(le - bs);
        let mut r = RichText::default();
        r.push(gap, marks);
        t.replace(le - bs..z - bs, &r);
        core.sel = Some(Sel::caret(Pos { block: core.doc.blocks[bi].id, offset: le - bs }));
        return true;
    }
    let nb = bi + 1;
    if !texty(&core.doc.blocks[bi].kind) || !texty(&core.doc.blocks[nb].kind) {
        return false;
    }
    let next = core.doc.blocks.remove(nb);
    let mut tail = next.text.clone();
    let lead = tail.text.len() - tail.text.trim_start_matches([' ', '\t']).len();
    tail.delete(0..lead);
    let t = &mut core.doc.blocks[bi].text;
    let gap = !t.text.is_empty() && !tail.text.is_empty() && !t.text.ends_with(' ');
    if gap {
        let m = t.marks_at(block_len);
        t.push(" ", m);
    }
    t.append(&tail);
    core.sel = Some(Sel::caret(Pos { block: core.doc.blocks[bi].id, offset: block_len }));
    true
}

/// Lines `l1..=l2` out: blocks they cover whole go, and inside a block
/// the lines and one line break. Never leaves the note without a block.
fn delete_lines(core: &mut Core, fl: &Flat, l1: usize, l2: usize) {
    let s = &fl.text;
    let (a, b) = (line_at(s, l1), line_end(s, line_at(s, l2)));
    let (b1, b2) = (fl.block_at(a), fl.block_at(b));
    for bi in (b1..=b2).rev() {
        let (bs, be) = (fl.block_start(bi), fl.block_end(bi));
        let (x, y) = (a.max(bs), b.min(be));
        if x == bs && y == be {
            core.doc.blocks.remove(bi);
            continue;
        }
        let t = &mut core.doc.blocks[bi].text;
        let (x, y) = (x - bs, y - bs);
        // with the break after the lines, or (the block's last lines) the one before
        let r = if y < t.text.len() { x..y + 1 } else { x.saturating_sub(1)..y };
        t.delete(r);
    }
    if core.doc.blocks.is_empty() {
        let id = core.fresh_id();
        core.doc.blocks.push(Block::new(id, BlockKind::Text));
    }
    core.touch();
}

impl Core {
    /// Drop the undo step just made by a change that changed nothing.
    pub(crate) fn undo_drop_last(&mut self) {
        if !self.in_group() {
            self.undo.pop();
        }
    }
}
