//! Tries: the recordings made at one line of a video, from the video
//! window, and those of one idea, added in a note with Record Another Try.
//! Which line or idea, and which try, is only in a recording's own name,
//! "Line at 0:42, try 3" or "Rivers · try 3": nothing more is stored or
//! synced. Tries of one line or idea that stand together are drawn as one
//! group (`group_at`); each stays a block, and a file, of its own.

use learning_skills_core::{Block, BlockId, BlockKind};
use std::ops::Range;

/// More than this many numbers are shortened.
const SHOWN: usize = 7;
/// The last ones kept then.
const LAST: usize = 4;
/// How far a line's start may be from where a line from another day
/// starts, for it to be that one (seconds).
const NEAR: f32 = 0.5;

/// A try's line, by the second it starts in, and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Try {
    pub line: u32,
    pub n: u32,
}

/// "Line at 0:42".
pub fn line_name(line: u32) -> String {
    format!("Line at {}", clock(line))
}

impl Try {
    /// "Line at 0:42, try 3".
    pub fn name(self) -> String {
        format!("{}, try {}", line_name(self.line), self.n)
    }

    /// Only a name exactly as `name` writes it.
    pub fn parse(name: &str) -> Option<Self> {
        let (at, n) = name.strip_prefix("Line at ")?.split_once(", try ")?;
        let mut line = 0u32;
        for part in at.split(':') {
            line = line.checked_mul(60)?.checked_add(part.parse().ok()?)?;
        }
        let t = Self { line, n: n.parse().ok().filter(|n| *n > 0)? };
        (t.name() == name).then_some(t)
    }

    /// The try `b` is: a finished recording with such a name.
    pub fn of(b: &Block) -> Option<Self> {
        b.clip_name().filter(|_| finished(b)).and_then(Self::parse)
    }
}

/// What a group's tries have in common.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Group {
    /// A video's line, by the second it starts in.
    Line(u32),
    /// An idea: the name its first recording had.
    Idea(String),
}

impl Group {
    pub fn name(&self) -> String {
        match self {
            Self::Line(l) => line_name(*l),
            Self::Idea(name) => name.clone(),
        }
    }
}

/// Between an idea's name and its try's number. Not as a person would type
/// it: two recordings someone called "Rivers, try 1" and "Rivers, try 2"
/// stay two.
const IDEA: &str = " \u{b7} try ";
/// An idea's name is this long at most: a recording's, less " · try 9999".
pub const IDEA_MAX: usize = learning_skills_core::block::CLIP_NAME_MAX - 11;

/// A try of either kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbered {
    pub group: Group,
    pub n: u32,
}

impl Numbered {
    /// "Line at 0:42, try 3", "Rivers · try 3".
    pub fn name(&self) -> String {
        match &self.group {
            Group::Line(line) => Try { line: *line, n: self.n }.name(),
            Group::Idea(name) => format!("{name}{IDEA}{}", self.n),
        }
    }

    /// Only a name exactly as `name` writes it.
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(t) = Try::parse(name) {
            return Some(Self { group: Group::Line(t.line), n: t.n });
        }
        let (idea, n) = name.rsplit_once(IDEA)?;
        let t = Self { group: Group::Idea(idea.into()), n: n.parse().ok().filter(|n| *n > 0)? };
        (!idea.trim().is_empty() && t.name() == name).then_some(t)
    }

    /// The try `b` is: a finished recording with such a name.
    pub fn of(b: &Block) -> Option<Self> {
        b.clip_name().filter(|_| finished(b)).and_then(Self::parse)
    }

    fn is_idea(&self) -> bool {
        matches!(self.group, Group::Idea(_))
    }
}

fn finished(b: &Block) -> bool {
    matches!(b.kind, BlockKind::Audio { .. }) && !b.kind.is_recording() && b.children.is_empty()
}

/// The name of the idea `b` is a try of.
pub fn idea_of(b: &Block) -> Option<String> {
    Numbered::of(b).filter(Numbered::is_idea).map(|t| t.group.name())
}

/// `name` for an idea of `blocks`: "Rivers (2)" when others there have it
/// already, so that two groups never become one. `but`: its own.
pub fn free_name(blocks: &[Block], name: &str, but: &[BlockId]) -> String {
    let taken = |name: &str| blocks.iter().any(|b| !but.contains(&b.id) && Numbered::of(b).is_some_and(|t| t.group == Group::Idea(name.into())));
    let mut free = name.to_string();
    for k in 2.. {
        if !taken(&free) {
            break;
        }
        let end = format!(" ({k})");
        let short: String = name.chars().take(IDEA_MAX - end.len()).collect();
        free = format!("{}{end}", short.trim_end());
    }
    free
}

/// What Record Another Try at `blocks[i]` does.
#[derive(Clone, Debug, PartialEq)]
pub struct Another {
    /// An ordinary recording becomes the first try: its new name.
    pub first: Option<String>,
    /// Where the new one goes, and what it's called.
    pub at: usize,
    pub tried: Numbered,
}

/// `shown`: the name `blocks[i]` shows. `Err`: why it can't be.
pub fn another(blocks: &[Block], i: usize, shown: &str) -> Result<Another, &'static str> {
    let b = &blocks[i];
    if let Some(t) = Numbered::of(b).filter(Numbered::is_idea) {
        // One above the highest there is, also of those moved away.
        let last = blocks.iter().filter_map(Numbered::of).filter(|o| o.group == t.group).map(|o| o.n).max().unwrap_or(t.n);
        let at = group_at(blocks, i, None).map_or(i + 1, |r| r.end);
        return Ok(Another { first: None, at, tried: Numbered { group: t.group, n: last.saturating_add(1) } });
    }
    if b.hidden_words() {
        return Err("Give this recording a name first, with Rename.");
    }
    if shown.chars().count() > IDEA_MAX {
        return Err("This recording\u{2019}s name is too long to number its tries. Shorten it first, with Rename.");
    }
    let group = Group::Idea(free_name(blocks, shown, &[]));
    let first = Numbered { group: group.clone(), n: 1 }.name();
    Ok(Another { first: Some(first), at: i + 1, tried: Numbered { group, n: 2 } })
}

/// What `t` is called now that it ends: the idea may have been given
/// another name while it ran. `beside`: the try it was asked for at, which
/// tells; without that one, it keeps the name it started with.
pub fn settled(blocks: &[Block], beside: Option<BlockId>, t: Numbered) -> Numbered {
    let now = beside.and_then(|id| blocks.iter().find(|b| b.id == id)).and_then(Numbered::of);
    match now.filter(|o| o.is_idea() && t.is_idea()) {
        Some(o) => Numbered { group: o.group, n: t.n },
        None => t,
    }
}

/// `crate::clip::clock` is for floats, which can't tell the seconds of
/// very long videos apart.
fn clock(s: u32) -> String {
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The group block `i` is drawn in: the tries of its line or idea right
/// before and after it. Not `but`, one that's being recorded again. An
/// idea's numbers go up: where they don't, a copy of the group begins.
pub fn group_at(blocks: &[Block], i: usize, but: Option<BlockId>) -> Option<Range<usize>> {
    let try_at = |i: usize| blocks.get(i).filter(|b| Some(b.id) != but).and_then(|b| Some((Numbered::of(b)?, b.depth)));
    let goes_on = |a: &(Numbered, u8), b: &(Numbered, u8)| (&a.0.group, a.1) == (&b.0.group, b.1) && (!a.0.is_idea() || a.0.n < b.0.n);
    let mine = try_at(i)?;
    let (mut start, mut end) = (i, i + 1);
    let mut next = mine.clone();
    while let Some(t) = start.checked_sub(1).and_then(try_at).filter(|t| goes_on(t, &next)) {
        (start, next) = (start - 1, t);
    }
    let mut last = mine;
    while let Some(t) = try_at(end).filter(|t| goes_on(&last, t)) {
        (end, last) = (end + 1, t);
    }
    Some(start..end)
}

/// The tries under a link, as the note has them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tries {
    all: Vec<(usize, BlockId, Try)>,
    end: usize,
}

impl Tries {
    /// Those in `r`. `end`: where a new line's first try goes.
    pub fn new(blocks: &[Block], r: Range<usize>, end: usize) -> Self {
        let all = r.filter_map(|i| Some((i, blocks[i].id, Try::of(&blocks[i])?))).collect();
        Self { all, end }
    }

    /// The lines there are.
    pub fn lines(&self) -> Vec<u32> {
        let mut l: Vec<u32> = self.all.iter().map(|(_, _, t)| t.line).collect();
        l.sort_unstable();
        l.dedup();
        l
    }

    /// `line`'s tries, as they stand in the note.
    pub fn at(&self, line: u32) -> Vec<(BlockId, u32)> {
        self.all.iter().filter(|(_, _, t)| t.line == line).map(|(_, id, t)| (*id, t.n)).collect()
    }

    /// The next try at `line`: one above its highest number, so a number
    /// that was deleted between others isn't given again.
    pub fn next(&self, line: u32) -> Try {
        let last = self.at(line).iter().map(|(_, n)| *n).max().unwrap_or(0);
        Try { line, n: last.saturating_add(1) }
    }

    /// Where a new recording goes: right after its line's last try; a new
    /// line's first, and one of no line, after all there are.
    pub fn place(&self, line: Option<u32>) -> usize {
        self.all.iter().rev().find(|(_, _, t)| Some(t.line) == line).map_or(self.end, |(i, ..)| i + 1)
    }
}

/// The lines met while the video window is open, from where to where, by
/// the name each has: a line is the same one when it's mostly the same
/// stretch, though it starts a little earlier or later now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines(Vec<(u32, (f32, f32))>);

impl Lines {
    /// The name (the second) of the stretch `line`. `there`: the lines
    /// that have tries in the note.
    pub fn name(&self, line: (f32, f32), there: &[u32]) -> u32 {
        let same = |a: (f32, f32)| {
            let both = a.1.min(line.1) - a.0.max(line.0);
            let either = a.1.max(line.1) - a.0.min(line.0);
            if both > 0. { both / either } else { 0. }
        };
        let own = line.0.max(0.) as u32;
        // The first it was met as stays what it's compared with: it never
        // drifts, step by step, onto the next line.
        let met = self.0.iter().map(|(name, l)| (*name, same(*l))).filter(|(_, s)| *s >= 0.5).max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((name, _)) = met {
            return name;
        }
        if there.contains(&own) || self.knows(own) {
            return own;
        }
        // From before the window was opened only the start is known.
        let off = |l: u32| (l as f32 - line.0).max(line.0 - (l as f32 + 1.)).max(0.);
        let near = there.iter().copied().filter(|l| !self.knows(*l) && off(*l) <= NEAR);
        near.min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(own)
    }

    fn knows(&self, name: u32) -> bool {
        self.0.iter().any(|(n, _)| *n == name)
    }

    /// `line` was played as `name`.
    pub fn learn(&mut self, name: u32, line: (f32, f32)) {
        if !self.knows(name) {
            self.0.push((name, line));
        }
    }
}

/// Which of `n` numbers are shown, by place, with `chosen` among them:
/// all up to seven, else the first, the chosen one and the last four.
/// `None` where some are left out.
pub fn shortened(n: usize, chosen: usize, all: bool) -> Vec<Option<usize>> {
    if all || n <= SHOWN {
        return (0..n).map(Some).collect();
    }
    let mut out = Vec::new();
    let mut next = 0;
    for i in (0..n).filter(|i| *i == 0 || *i == chosen || *i >= n - LAST) {
        match i - next {
            0 => {}
            // One left out takes as much room as the dots.
            1 => out.push(Some(next)),
            _ => out.push(None),
        }
        out.push(Some(i));
        next = i + 1;
    }
    out
}

#[cfg(test)]
#[path = "tries_tests.rs"]
pub(crate) mod tests;
