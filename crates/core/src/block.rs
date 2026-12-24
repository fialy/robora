//! Structural units of a document. Only kinds for which `nests()` is true can
//! have children; the rest keep `children` empty.

use crate::text::RichText;
// `Table` / `TableCell` re-use `RichText` for inline content, so their
// definitions live at the end of this file beside the other block types.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BlockId(pub u64);

/// A random block id: 63 bits (it's stored in SQLite's signed INTEGER),
/// never 0. Each call differs: the process's random hasher keys, mixed
/// with a counter and the time.
pub fn random_block_id() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    thread_local! {
        static KEYS: std::collections::hash_map::RandomState = std::collections::hash_map::RandomState::new();
    }
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    loop {
        let mut h = KEYS.with(|k| k.build_hasher());
        h.write_u64(n);
        h.write_u64(t);
        let id = h.finish() & (i64::MAX as u64);
        if id != 0 {
            return id;
        }
    }
}

/// Every block (children too) a new random id, no two the same: blocks
/// copied into another note (Duplicate) are new blocks there, so they get
/// new ids, as every new block does. Anchors stay: links name a block by
/// its anchor (or heading) in a given note, never by its id, so links in
/// the copy to its own blocks (`[[#^a]]`) still find them.
pub fn give_new_ids(blocks: &mut [Block]) {
    fn walk(b: &mut Block, given: &mut std::collections::HashSet<u64>) {
        b.id = loop {
            let id = random_block_id();
            if given.insert(id) {
                break BlockId(id);
            }
        };
        for c in &mut b.children {
            walk(c, given);
        }
    }
    let mut given = std::collections::HashSet::new();
    for b in blocks {
        walk(b, &mut given);
    }
}

#[cfg(test)]
#[test]
fn copied_blocks_get_new_ids_and_keep_the_rest() {
    let mut quote = Block::new(BlockId(1), BlockKind::Quote);
    quote.anchor = Some("q1".into());
    quote.children = vec![Block::new(BlockId(2), BlockKind::Text), Block::new(BlockId(3), BlockKind::Text)];
    let src = vec![quote, Block::new(BlockId(4), BlockKind::Text)];
    let mut copy = src.clone();
    give_new_ids(&mut copy);
    fn ids(v: &[Block], out: &mut Vec<u64>) {
        for b in v {
            out.push(b.id.0);
            ids(&b.children, out);
        }
    }
    let (mut a, mut b) = (Vec::new(), Vec::new());
    ids(&src, &mut a);
    ids(&copy, &mut b);
    assert_eq!(b.len(), 4, "children too");
    assert!(b.iter().all(|id| !a.contains(id) && *id != 0 && *id <= i64::MAX as u64), "{a:?} {b:?}");
    let mut u = b.clone();
    u.sort();
    u.dedup();
    assert_eq!(u.len(), 4, "no two the same");
    assert_eq!(copy[0].anchor.as_deref(), Some("q1"), "the anchor stays");
    let strip = |v: &mut Vec<Block>| {
        for x in v.iter_mut() {
            x.id = BlockId(0);
            for c in &mut x.children {
                c.id = BlockId(0);
            }
        }
    };
    let (mut s2, mut c2) = (src.clone(), copy.clone());
    strip(&mut s2);
    strip(&mut c2);
    assert_eq!(s2, c2, "everything but the ids is the same");
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub id: BlockId,
    pub kind: BlockKind,
    pub text: RichText,
    pub align: Align,
    pub bg: Option<Color>,
    pub children: Vec<Block>,
    pub folded: bool,
    /// Visual indent depth, 0..16. Tab/Shift+Tab bump this; the view pads
    /// its left edge by `depth * UNIT`. Keeps the editor's flat block list
    /// simple while matching the UX of true tree nesting.
    pub depth: u8,
    /// The block's id for links to it (`[[note#^anchor]]`): made only
    /// when something links here, unique within its note. It stays with
    /// the block through edits and moves (a split keeps it in the first
    /// half) and goes with it.
    pub anchor: Option<String>,
}

impl Block {
    pub fn new(id: BlockId, kind: BlockKind) -> Self {
        Self {
            id,
            kind,
            text: RichText::default(),
            align: Align::Left,
            bg: None,
            children: Vec::new(),
            folded: false,
            depth: 0,
            anchor: None,
        }
    }
}

pub const MAX_INDENT_DEPTH: u8 = 16;

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    Text,
    Heading { level: u8 },
    Bullet,
    Ordered,
    Todo { done: bool },
    Code { lang: Option<String> },
    Quote,
    Callout,
    Table(Table),
    /// A picture. `src` is relative to the library's assets folder (or an
    /// absolute path); `width` is the shown width in points, `None` for the
    /// picture's natural size (never wider than the text column).
    Image { src: String, alt: Option<String>, width: Option<f32> },
    File { path: String, name: String },
    /// A recorded clip. `src` is its file's bare name inside the library's
    /// `audio/` folder (an older block's absolute path is read by its file
    /// name: `learning_skills_store::audio::file_name`).
    /// `duration_s` is the length in seconds (0 if not yet known).
    Audio { src: String, duration_s: f32 },
    Columns,
    /// A horizontal rule (`---`). No text of its own.
    Divider,
}

impl BlockKind {
    /// Whether this block may contain child blocks. Quotes, callouts and
    /// column groups nest; headings, paragraphs and leaves do not.
    pub fn nests(&self) -> bool {
        matches!(self, Self::Quote | Self::Callout | Self::Columns)
    }

    /// A block with no text of its own that the caret steps onto as a
    /// whole (a divider, a picture, a recording): ⌫ / ⌦ remove it (not a
    /// recording that runs), typing or Enter starts a paragraph after it.
    pub fn is_atomic(&self) -> bool {
        matches!(self, Self::Divider | Self::Image { .. } | Self::Audio { .. })
    }

    /// A recording without its file: still running, or cut off.
    pub fn is_recording(&self) -> bool {
        matches!(self, Self::Audio { src, .. } if src.is_empty())
    }
}

/// The longest name of a recording, in characters.
pub const CLIP_NAME_MAX: usize = 100;

/// `s` as a recording's name: one line, trimmed, at most
/// `CLIP_NAME_MAX` characters. Empty: no name of its own.
pub fn clean_clip_name(s: &str) -> String {
    // Line and paragraph separators end a line, too.
    let gap = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    let line = s.split(|c: char| c.is_whitespace() || gap(c)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    line.chars().take(CLIP_NAME_MAX).collect::<String>().trim_end().to_string()
}

/// A recording as every app shows it: its name (its own text; words an
/// older version let in, in full), else "Recording, 21 Dec 2026, 11:05"
/// from when its file was made (`made`: seconds since 1970, `None` when the
/// file isn't on this device), else "Recording". `offset`: the local time
/// zone's seconds east of UTC. Only shown, never written into the note.
pub fn clip_shown(b: &Block, made: Option<i64>, offset: i32) -> String {
    if !b.text.text.trim().is_empty() {
        return b.text.text.clone();
    }
    match made.filter(|t| *t >= 0) {
        Some(t) => clean_clip_name(&format!("Recording, {}", english_date(t + i64::from(offset)))),
        None => "Recording".into(),
    }
}

/// "21 Dec 2026, 11:05" for `t` seconds since 1970 (already local).
fn english_date(t: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day} {} {year}, {:02}:{:02}", MONTHS[(month - 1) as usize], secs / 3600, secs % 3600 / 60)
}

impl Block {
    /// A recording's name: its own text. `None` without one, and when the
    /// text can't be a name: words an older version let in.
    pub fn clip_name(&self) -> Option<&str> {
        let t = &self.text;
        let named = matches!(self.kind, BlockKind::Audio { .. })
            && !t.is_empty()
            && t.spans().all(|(_, m)| *m == crate::Marks::default())
            && clean_clip_name(&t.text) == t.text;
        named.then_some(t.text.as_str())
    }

    /// Words an older version let into a recording, more than a name.
    pub fn hidden_words(&self) -> bool {
        matches!(self.kind, BlockKind::Audio { .. }) && !self.text.is_empty() && self.clip_name().is_none()
    }
}

/// Take out the solid block at `i`, a recording's name with it. Words
/// that are no name (`hidden_words`) stay, as a paragraph.
pub fn remove_atomic(blocks: &mut Vec<Block>, i: usize) {
    if !blocks[i].hidden_words() {
        blocks.remove(i);
    } else {
        blocks[i].kind = BlockKind::Text;
    }
}

/// What Backspace at the very start of a block does: the editors' one
/// rule (the desktop's `Core::backspace`, and the engine's
/// `backspace_at_start` for the iPhone and Neovim).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartBackspace {
    /// The divider, picture or finished recording just above goes (this text doesn't merge
    /// into it).
    RemovePrevious,
    /// A heading, list item, todo, quote or code block becomes a plain
    /// paragraph first, its text kept ("undo the Markdown shortcut").
    ToText,
    /// A paragraph joins the end of the block above.
    Join,
    /// The first block, or one under a recording that runs: nothing.
    Nothing,
}

/// Backspace at the start of a block of `kind`, `previous` the kind of the
/// block above it (`None`: it's the first).
pub fn backspace_at_start(kind: &BlockKind, previous: Option<&BlockKind>) -> StartBackspace {
    // No key ends a recording that runs.
    let running = previous.is_some_and(BlockKind::is_recording);
    if !running && previous.is_some_and(BlockKind::is_atomic) {
        return StartBackspace::RemovePrevious;
    }
    if !matches!(kind, BlockKind::Text) {
        return StartBackspace::ToText;
    }
    if running || previous.is_none() {
        return StartBackspace::Nothing;
    }
    StartBackspace::Join
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Packed ARGB. `0xff_rr_gg_bb` is opaque RGB; alpha 0 is transparent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

/// A GFM pipe-table: the first row is the header (drawn as one unless
/// `header` is off), `col_aligns` has one entry per column, and every row
/// has `col_aligns.len()` cells. No colspan/rowspan — kept deliberately
/// simpler than Quiet.md's `Table`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub col_aligns: Vec<Align>,
    pub rows: Vec<Vec<TableCell>>,
    /// The first row is a header row (Markdown always writes one).
    pub header: bool,
    /// Column widths in points, set by dragging a column's edge; `None`:
    /// from the content. Not in Markdown.
    pub widths: Option<Vec<f32>>,
}

impl Default for Table {
    fn default() -> Self {
        Table { col_aligns: Vec::new(), rows: Vec::new(), header: true, widths: None }
    }
}

/// One cell: its text, and an id for the caret while the note is open
/// (`Pos { block: cell.id, .. }`), given by the editor (`Core`); not
/// stored, and not part of what makes two cells equal.
#[derive(Debug, Clone, Default)]
pub struct TableCell {
    pub text: RichText,
    pub id: BlockId,
}

impl PartialEq for TableCell {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Table {
    pub fn cols(&self) -> usize {
        self.col_aligns.len()
    }

    /// A table of `rows` × `cols` empty cells, left aligned.
    pub fn empty(rows: usize, cols: usize) -> Self {
        Table { col_aligns: vec![Align::Left; cols], rows: vec![vec![TableCell::default(); cols]; rows], ..Table::default() }
    }

    /// Every row as long as `col_aligns`, padded with empty cells.
    pub fn square_up(&mut self) {
        let cols = self.cols();
        for r in &mut self.rows {
            r.resize_with(cols, TableCell::default);
        }
        if let Some(w) = &mut self.widths {
            w.resize(cols, 120.);
        }
    }
}

impl TableCell {
    pub fn plain(s: impl Into<String>) -> Self {
        Self { text: RichText::plain(s), id: BlockId(0) }
    }

    pub fn new(text: RichText) -> Self {
        Self { text, id: BlockId(0) }
    }
}

#[cfg(test)]
mod start_backspace_tests {
    use super::*;

    #[test]
    fn backspace_at_a_blocks_start() {
        use StartBackspace::*;
        let text = BlockKind::Text;
        for kind in [
            BlockKind::Heading { level: 2 },
            BlockKind::Bullet,
            BlockKind::Ordered,
            BlockKind::Todo { done: true },
            BlockKind::Quote,
            BlockKind::Code { lang: Some("rust".into()) },
        ] {
            assert_eq!(backspace_at_start(&kind, Some(&text)), ToText, "{kind:?}");
            assert_eq!(backspace_at_start(&kind, None), ToText, "{kind:?} first");
        }
        assert_eq!(backspace_at_start(&text, Some(&BlockKind::Bullet)), Join);
        assert_eq!(backspace_at_start(&text, Some(&text)), Join);
        assert_eq!(backspace_at_start(&text, None), Nothing);
        assert_eq!(backspace_at_start(&BlockKind::Bullet, Some(&BlockKind::Divider)), RemovePrevious);
        assert_eq!(backspace_at_start(&text, Some(&BlockKind::Divider)), RemovePrevious);
    }
}

#[cfg(test)]
mod clip_shown_tests {
    use super::*;
    use crate::RichText;

    fn clip(text: &str) -> Block {
        Block { text: RichText::plain(text), ..Block::new(BlockId(1), BlockKind::Audio { src: "a.m4a".into(), duration_s: 3. }) }
    }

    /// 2026-12-21 10:05:00 UTC.
    const MADE: i64 = 1_797_847_500;

    #[test]
    fn a_named_recording_shows_its_name() {
        assert_eq!(clip_shown(&clip("Lecture 3"), Some(MADE), 3600), "Lecture 3");
        // Words an older version let in show in full, as on the Mac.
        assert_eq!(clip_shown(&clip("**loud** words"), Some(MADE), 0), "**loud** words");
    }

    #[test]
    fn one_without_a_name_is_called_after_its_files_date_in_local_time() {
        assert_eq!(clip_shown(&clip(""), Some(MADE), 0), "Recording, 21 Dec 2026, 10:05");
        assert_eq!(clip_shown(&clip("  "), Some(MADE), 3600), "Recording, 21 Dec 2026, 11:05", "Amsterdam, winter");
        // Across midnight and a year's end, both ways.
        assert_eq!(clip_shown(&clip(""), Some(1_798_761_540), 3600), "Recording, 1 Jan 2027, 00:59");
        assert_eq!(clip_shown(&clip(""), Some(1_798_761_540), -8 * 3600), "Recording, 31 Dec 2026, 15:59");
        assert_eq!(clip_shown(&clip(""), Some(951_782_400), 0), "Recording, 29 Feb 2000, 00:00", "a leap day");
    }

    #[test]
    fn with_no_file_or_no_date_it_is_just_recording() {
        assert_eq!(clip_shown(&clip(""), None, 3600), "Recording");
        assert_eq!(clip_shown(&clip(""), Some(-1), 0), "Recording", "a date before 1970 isn't a file's");
    }
}
