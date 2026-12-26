//! The AI's steps, live and then folded (docs/tasks/ai-live-steps.md).
//!
//! Each tool call is still stored as today's `Line::System("→ {name}")`
//! (`stored_line`, the one place that decides it). Its plain-words label
//! ("Searching for “wgpu shaders”…") is made as soon as the call's
//! arguments say it, while they stream in (`PartialArgs`), before the call
//! is made; the bridge then says that it was. Labels are kept in memory by
//! the line's index (`Chat::steps`). The panel draws what `view` says: the finished steps,
//! repeated ones grouped, folded once the answer starts, and one closed
//! line for the whole turn when it ends (a click opens and closes it);
//! edits stay visible in their place, with the journal's Undo.

use crate::agent_panel::Line;
use std::collections::{HashMap, HashSet};

/// A stored tool line starts with this.
pub const TOOL_PREFIX: &str = "\u{2192} ";

/// The kind of step, for grouping and the folded line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Search,
    Read,
    /// A web search, a web page, and a page that wasn't opened.
    Web,
    Page,
    PageMissed,
    /// A change to the library: never folded away.
    Edit,
    Other,
}

impl Kind {
    /// From a stored line's tool name (a chat opened again has no labels).
    pub fn of_tool(tool: &str) -> Kind {
        match tool {
            "search" | "list_notes" => Kind::Search,
            "WebSearch" => Kind::Web,
            "WebFetch" => Kind::Page,
            "read_note" | "get_note" | "backlinks" | "outline" => Kind::Read,
            "write_note" | "append_to_note" | "insert_after_block" | "replace_block" | "create_note" | "delete_note" | "move_note" | "rename_note" => {
                Kind::Edit
            }
            _ => Kind::Other,
        }
    }
}

/// One step's words, as the bridge saw its call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub tool: String,
    /// While it runs: "Searching for “wgpu shaders”…".
    pub live: String,
    /// Once it's done: "Searched for “wgpu shaders”".
    pub done: String,
    /// The journal entry it made (an edit's Undo).
    pub journal: Option<u64>,
    /// The turn stopped or failed while this step ran.
    pub failed: bool,
    /// Asked for, but not made yet: Claude makes a message's calls once
    /// the whole message is written. A web tool's: not finished yet.
    pub waiting: bool,
    /// A web tool's call: its id, and how it's known to be over (`ended`).
    pub call: Option<String>,
    /// It was refused or didn't work; the turn went on.
    pub missed: bool,
    /// A page's whole address, or a web search's whole text, on hover: the
    /// line may show only a part.
    pub whole: Option<String>,
    /// Why it didn't work, when the app knows: a sentence on hover.
    pub why: Option<Why>,
}

/// Why a step didn't work: one of a few fixed sentences, never the tool's
/// own error text (which can name notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The note isn't there, or it's locked from the AI: one sentence for
    /// both, so a lock is never revealed.
    NoNote,
    /// The AI may read it but not change it (hands-off, or read-only in
    /// Settings › AI).
    ReadOnly,
    Other,
}

impl Why {
    /// From a note tool's error (`Workspace::apply_call`). The text is
    /// only looked at, never kept.
    pub fn of_error(error: &str) -> Why {
        if error.starts_with("no such note") || error.starts_with("no such parent") || error == "doc gone" {
            Why::NoNote
        } else if crate::mcp::refusal_line(error).is_some() {
            Why::ReadOnly
        } else {
            Why::Other
        }
    }

    pub fn sentence(self) -> &'static str {
        match self {
            Why::NoNote => "That note isn\u{2019}t there, or it\u{2019}s locked from the AI.",
            Why::ReadOnly => "The AI may read this, but not change it.",
            Why::Other => "Something went wrong.",
        }
    }
}

/// A step's done words when it didn't work: "Read “A”" as "Couldn't read
/// “A”".
fn couldnt(tool: &str, done: &str) -> String {
    let (verb, rest) = done.split_once(' ').unwrap_or((done, ""));
    let verb = match verb {
        "Searched" => "search",
        "Read" if tool == "WebFetch" => "open",
        "Read" => "read",
        "Listed" => "list",
        "Added" => "add",
        "Wrote" => "write",
        "Made" => "make",
        "Deleted" => "delete",
        "Looked" => "look",
        "Checked" => "check",
        "Ran" => "run",
        "Used" => "use",
        _ => return done.to_string(),
    };
    format!("Couldn't {verb} {rest}").trim_end().to_string()
}

impl Step {
    /// A web tool's call is over.
    pub fn ended(&mut self, ok: bool) {
        self.waiting = false;
        if !ok {
            self.didnt_work(None);
        }
    }

    /// Its call was refused or failed; the turn goes on. Nothing was
    /// changed, so it has no Undo.
    pub fn didnt_work(&mut self, why: Option<Why>) {
        self.waiting = false;
        if !std::mem::replace(&mut self.missed, true) {
            self.done = couldnt(&self.tool, &self.done);
        }
        self.why = self.why.or(why);
        self.journal = None;
    }
}

/// Claude Code's own tools, which don't come through the bridge.
pub fn is_web(tool: &str) -> bool {
    matches!(tool, "WebSearch" | "WebFetch")
}

/// The longest text shown on hover, in characters (then "…").
const WHOLE_MAX: usize = 2000;

/// The argument that names a call of `tool` in its label (`for_call`);
/// `None`: it has none.
pub fn naming_arg(tool: &str) -> Option<&'static str> {
    match tool {
        "search" | "WebSearch" => Some("query"),
        "WebFetch" => Some("url"),
        "create_note" => Some("title"),
        "read_note" | "write_note" | "append_to_note" | "insert_after_block" | "replace_block" => Some("id_or_slug"),
        _ => None,
    }
}

/// A call's arguments as they stream in: pieces of one JSON object. Each
/// piece is looked at once, however long a note's text in it is.
#[derive(Debug, Default)]
pub struct PartialArgs {
    buf: String,
    /// Looked at up to here.
    at: usize,
    depth: usize,
    in_string: bool,
    escaped: bool,
    /// The object up to its last finished text value (not the `}`).
    whole: usize,
    /// After a `:` in the object itself: a value comes.
    value: bool,
}

impl PartialArgs {
    /// Add a piece; true if one more text value of the object is finished.
    pub fn push(&mut self, piece: &str) -> bool {
        self.buf.push_str(piece);
        let mut more = false;
        // Only ASCII matters here; a longer character's bytes match none.
        for (i, &b) in self.buf.as_bytes().iter().enumerate().skip(self.at) {
            if self.in_string {
                match b {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => {
                        self.in_string = false;
                        if self.depth == 1 && std::mem::take(&mut self.value) {
                            self.whole = i + 1;
                            more = true;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' => self.in_string = true,
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                b':' if self.depth == 1 => self.value = true,
                b',' if self.depth == 1 => self.value = false,
                _ => {}
            }
        }
        self.at = self.buf.len();
        more
    }

    /// The arguments finished so far, as an object.
    pub fn so_far(&self) -> serde_json::Value {
        serde_json::from_str(&format!("{}}}", &self.buf[..self.whole])).unwrap_or_default()
    }

    /// All of them, once the call is written.
    pub fn all(&self) -> serde_json::Value {
        serde_json::from_str(&self.buf).unwrap_or_else(|_| self.so_far())
    }
}

/// The longest query shown, in characters (then "…").
pub const QUERY_MAX: usize = 80;

/// `t`, at most `max` characters: "…" at the end says it was cut.
fn cut_at(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        return t.to_string();
    }
    let cut: String = t.chars().take(max - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The model's query, on one line, at most `QUERY_MAX` characters.
pub fn trimmed(q: &str) -> String {
    cut_at(&q.split_whitespace().collect::<Vec<_>>().join(" "), QUERY_MAX)
}

fn quoted(t: &str) -> String {
    format!("\u{201C}{t}\u{201D}")
}

/// A call's step. A locked note's title is never in it: titles come only
/// through `Activity::for_call`, which leaves them out.
pub fn for_call(tool: &str, args: &serde_json::Value, activity: &crate::chat::Activity) -> Step {
    use crate::chat::Activity;
    let title = match activity {
        Activity::Reading(t) | Activity::Writing(t) => t.clone(),
        _ => None,
    };
    let (live, done) = match tool {
        "search" => match args["query"].as_str().map(trimmed).filter(|q| !q.is_empty()) {
            Some(q) => (format!("Searching for {}\u{2026}", quoted(&q)), format!("Searched for {}", quoted(&q))),
            None => ("Searching\u{2026}".into(), "Searched".into()),
        },
        "WebSearch" => match args["query"].as_str().map(trimmed).filter(|q| !q.is_empty()) {
            Some(q) => (format!("Searching the web for {}\u{2026}", quoted(&q)), format!("Searched the web for {}", quoted(&q))),
            None => ("Searching the web\u{2026}".into(), "Searched the web".into()),
        },
        "WebFetch" => match args["url"].as_str().and_then(crate::web_pages::site) {
            Some(site) => (format!("Reading {site}\u{2026}"), format!("Read {site}")),
            None => ("Reading a web page\u{2026}".into(), "Read a web page".into()),
        },
        "list_notes" => ("Listing notes\u{2026}".into(), "Listed notes".into()),
        "read_note" => match &title {
            Some(t) => (format!("Reading {}\u{2026}", quoted(t)), format!("Read {}", quoted(t))),
            None => ("Reading a note\u{2026}".into(), "Read a note".into()),
        },
        "append_to_note" | "insert_after_block" => match &title {
            Some(t) => (format!("Adding to {}\u{2026}", quoted(t)), format!("Added to {}", quoted(t))),
            None => ("Adding to a note\u{2026}".into(), "Added to a note".into()),
        },
        "write_note" | "replace_block" => match &title {
            Some(t) => (format!("Writing {}\u{2026}", quoted(t)), format!("Wrote {}", quoted(t))),
            None => ("Writing a note\u{2026}".into(), "Wrote a note".into()),
        },
        "create_note" => match args["title"].as_str().map(trimmed).filter(|t| !t.is_empty()) {
            Some(t) => (format!("Making a note {}\u{2026}", quoted(&t)), format!("Made a note {}", quoted(&t))),
            None => ("Making a note\u{2026}".into(), "Made a note".into()),
        },
        // The file's name comes as the activity's title (`mcp_bridge::read_file`).
        crate::attachments::TOOL => match &title {
            Some(t) => (format!("Reading {}\u{2026}", quoted(t)), format!("Read {}", quoted(t))),
            None => ("Reading a file\u{2026}".into(), "Read a file".into()),
        },
        "delete_note" => ("Deleting a note\u{2026}".into(), "Deleted a note".into()),
        "view_image" => ("Looking at a picture\u{2026}".into(), "Looked at a picture".into()),
        "add_svg" => ("Adding a drawing\u{2026}".into(), "Added a drawing".into()),
        "add_page" => ("Making a page\u{2026}".into(), "Made a page".into()),
        "get_context" => ("Checking what\u{2019}s open\u{2026}".into(), "Checked what\u{2019}s open".into()),
        "list_commands" => ("Looking up commands\u{2026}".into(), "Looked up commands".into()),
        "run_command" => ("Running a command\u{2026}".into(), "Ran a command".into()),
        // No identifier ever reaches the screen: a tool without words of
        // its own is "a tool".
        _ => ("Working\u{2026}".into(), "Used a tool".into()),
    };
    let whole = is_web(tool).then(|| naming_arg(tool).and_then(|k| args[k].as_str())).flatten().map(|t| cut_at(t, WHOLE_MAX));
    Step { tool: tool.into(), live, done, whole, ..Default::default() }
}

/// What a tool call is stored as. The labels are live only until the
/// owner says yes to saving them (§11.5): this is the one switch.
pub fn stored_line(tool: &str, _step: Option<&Step>) -> Line {
    Line::System(format!("{TOOL_PREFIX}{tool}"))
}

/// A stored tool line's tool, if `l` is one.
pub fn tool_of(l: &Line) -> Option<&str> {
    match l {
        Line::System(t) => t.strip_prefix(TOOL_PREFIX),
        _ => None,
    }
}

/// One step as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Its line in the log.
    pub at: usize,
    /// The tool it called (what kind of change an edit was).
    pub tool: String,
    pub words: String,
    pub kind: Kind,
    pub failed: bool,
    /// Not made yet: "Reading “GPU basics”…", without a tick.
    pub waiting: bool,
    /// Refused, or it didn't work.
    pub missed: bool,
    pub journal: Option<u64>,
    pub whole: Option<String>,
    /// Why it didn't work, for the row's hover.
    pub why: Option<Why>,
}

/// What a run of tool lines draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// One step, done ("✓ Read “GPU basics”").
    Step(Shown),
    /// The same kind repeated: "Searched 5 times", the steps inside.
    Group { words: String, steps: Vec<Shown> },
    /// Edits next to each other, of one kind, to one note: "Added to
    /// “A” 5 times", opening to its steps (each with its own Undo), with
    /// Undo All. Kept open by its first step (`first`).
    Fold { first: usize, words: String, steps: Vec<Shown>, open: bool },
}

/// The kinds of change whose repeats fold (`fold_edits`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Added,
    Wrote,
}

fn change_of(tool: &str) -> Option<Change> {
    match tool {
        "append_to_note" | "insert_after_block" => Some(Change::Added),
        "write_note" | "replace_block" => Some(Change::Wrote),
        _ => None,
    }
}

/// In each block's rows: two or more edits next to each other, of the same
/// kind (added to, wrote), to the same note, as one `Item::Fold`. The note
/// is the journal entry's one note (`note_of`), never the title. Never
/// folded: a note made, deletes, moves and renames, a failed or waiting
/// edit, one whose note isn't known (no entry, a chat opened again, an
/// entry of several notes). `opened`: the folds opened, by first step.
/// Drawing only: the steps and their Undo are as they were.
pub fn fold_edits(blocks: &mut [Block], note_of: impl Fn(u64) -> Option<learning_skills_core::DocId>, opened: &HashSet<usize>) {
    for b in blocks {
        b.items = fold_items(std::mem::take(&mut b.items), &note_of, opened);
    }
}

fn fold_items(items: Vec<Item>, note_of: &impl Fn(u64) -> Option<learning_skills_core::DocId>, opened: &HashSet<usize>) -> Vec<Item> {
    let key = |it: &Item| match it {
        Item::Step(s) if s.kind == Kind::Edit && !s.failed && !s.missed && !s.waiting => Some((change_of(&s.tool)?, note_of(s.journal?)?)),
        _ => None,
    };
    let mut out = Vec::new();
    let mut run: Vec<Shown> = Vec::new();
    let mut run_key = None;
    let flush = |run: &mut Vec<Shown>, out: &mut Vec<Item>| {
        if run.len() >= 2 {
            let first = run[0].at;
            let words = format!("{} {} times", run[0].words, run.len());
            out.push(Item::Fold { first, words, steps: std::mem::take(run), open: opened.contains(&first) });
        } else {
            out.extend(run.drain(..).map(Item::Step));
        }
    };
    for it in items {
        let k = key(&it);
        if k.is_none() || k != run_key {
            flush(&mut run, &mut out);
            run_key = k;
        }
        match (k, it) {
            (Some(_), Item::Step(s)) => run.push(s),
            (_, it) => out.push(it),
        }
    }
    flush(&mut run, &mut out);
    out
}

/// A fold's state at its end, so nothing is hidden: "" (none undone),
/// " · 2 undone", " · undone", and " · 1 not undone" for an undo that
/// couldn't put everything back. `undone`/`partly`: of its steps.
pub fn fold_state(n: usize, undone: usize, partly: usize) -> String {
    let clean = undone.saturating_sub(partly);
    let mut s = match clean {
        0 => String::new(),
        c if c == n => " \u{00B7} undone".to_string(),
        c => format!(" \u{00B7} {c} undone"),
    };
    if partly > 0 {
        s.push_str(&format!(" \u{00B7} {partly} not undone"));
    }
    s
}

/// What VoiceOver says for an edits fold, a button: "Added to Title 5
/// times, 2 undone, closed. Shows the changes".
pub fn spoken_edit_fold(words: &str, state: &str, open: bool) -> String {
    let words = words.replace(['\u{201C}', '\u{201D}', '"'], "");
    let state = state.replace(" \u{00B7} ", ", ");
    format!("{words}{state}, {}", if open { "open. Hides the changes" } else { "closed. Shows the changes" })
}

/// "Show the AI's steps" (Settings › AI): how a running turn's steps
/// show before its answer starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// One live line: what runs now, and the count; the finished steps
    /// behind a click.
    #[default]
    OneLine,
    /// What runs now and the last two finished steps; older ones in the
    /// folded line above them.
    LastThree,
}

pub const LOOK_KEY: &str = "ai.steps";

impl Look {
    pub fn to_meta(self) -> &'static str {
        match self {
            Look::OneLine => "line",
            Look::LastThree => "three",
        }
    }

    pub fn from_meta(v: Option<&str>) -> Look {
        match v {
            Some("three") => Look::LastThree,
            _ => Look::OneLine,
        }
    }
}

thread_local! {
    static LOOK: std::cell::Cell<Look> = const { std::cell::Cell::new(Look::OneLine) };
}

/// The look chosen, for this thread's windows.
pub fn look() -> Look {
    LOOK.get()
}

pub fn set_look(l: Look) {
    LOOK.set(l);
}

/// How many finished steps stay rows outside the fold while a turn runs.
fn kept(look: Look) -> usize {
    match look {
        Look::OneLine => 0,
        Look::LastThree => 2,
    }
}

/// A step that's never folded away: an edit (with its Undo), one that
/// failed, a page not opened.
fn stays(s: &Shown) -> bool {
    s.kind == Kind::Edit || s.failed || s.missed
}

/// The live line's count, after what runs now: "· 6 steps ▸", the arrow
/// only when there are finished steps to open.
pub fn count_line(n: usize, more: bool, open: bool) -> String {
    let arrow = if !more { "" } else if open { " \u{25BE}" } else { " \u{25B8}" };
    format!("\u{00B7} {}{arrow}", count_words(n))
}

/// "6 steps", "1 step".
pub fn count_words(n: usize) -> String {
    if n == 1 { "1 step".into() } else { format!("{n} steps") }
}

/// A run of tool lines in the log, from `start` to `end` (inclusive).
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    /// The running block in the one-line look: its steps so far, every
    /// one counted. The live line beside the rings shows the count and
    /// opens the steps; the folded line isn't drawn here then.
    pub live: Option<usize>,
    /// The line that opens and closes the steps: "Searched 5 times, read 2
    /// notes".
    pub folded: Option<String>,
    /// Whether that line is open.
    pub open: bool,
    /// The line is one step's own words ("Read a note"): nothing to open,
    /// so no arrow and not a button.
    pub lone: bool,
    /// Its steps, under it, when it's open.
    pub inside: Vec<Item>,
    /// What always shows: the edits, failed steps and pages not opened;
    /// while the turn runs in the last-three look, the last two finished.
    pub items: Vec<Item>,
}

/// The folded line's words for `steps`' kinds (edits aren't in it). Up to
/// three kinds are all named; with more, the first two and how many steps
/// the rest are, so the line stays short in a narrow panel.
pub fn summary(kinds: &[Kind]) -> String {
    let count = |k| kinds.iter().filter(|&&x| x == k).count();
    let mut parts = Vec::new();
    let mut seen = Vec::new();
    for &k in kinds {
        if k == Kind::Edit || seen.contains(&k) {
            continue;
        }
        seen.push(k);
        let n = count(k);
        parts.push(match (k, n) {
            (Kind::Search, 1) => "searched once".to_string(),
            (Kind::Search, n) => format!("searched {n} times"),
            (Kind::Read, 1) => "read a note".to_string(),
            (Kind::Read, n) => format!("read {n} notes"),
            (Kind::Web, 1) => "searched the web once".to_string(),
            (Kind::Web, n) => format!("searched the web {n} times"),
            (Kind::Page, 1) => "read a web page".to_string(),
            (Kind::Page, n) => format!("read {n} web pages"),
            (Kind::PageMissed, 1) => "1 web page not opened".to_string(),
            (Kind::PageMissed, n) => format!("{n} web pages not opened"),
            (_, 1) => "used a tool".to_string(),
            (_, n) => format!("used {n} tools"),
        });
    }
    let s = if parts.len() > 3 {
        let rest: usize = seen[2..].iter().map(|&k| count(k)).sum();
        format!("{}, {} and {rest} more steps", parts[0], parts[1])
    } else {
        parts.join(", ")
    };
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

fn group_words(kind: Kind, n: usize) -> String {
    match kind {
        Kind::Search => format!("Searched {n} times"),
        Kind::Read => format!("Read {n} notes"),
        Kind::Web => format!("Searched the web {n} times"),
        Kind::Page => format!("Read {n} web pages"),
        Kind::PageMissed => format!("{n} web pages not opened"),
        Kind::Edit => format!("Made {n} changes"),
        Kind::Other => format!("Used {n} tools"),
    }
}

/// Consecutive finished steps of one kind (two or more, not edits) as a
/// group; one not made yet stands by itself.
fn grouped(steps: Vec<Shown>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut run: Vec<Shown> = Vec::new();
    let flush = |run: &mut Vec<Shown>, out: &mut Vec<Item>| {
        if run.len() >= 2 && run[0].kind != Kind::Edit && !run[0].waiting {
            out.push(Item::Group { words: group_words(run[0].kind, run.len()), steps: std::mem::take(run) });
        } else {
            out.extend(run.drain(..).map(Item::Step));
        }
    };
    for s in steps {
        if run.last().is_some_and(|l| l.kind != s.kind || l.waiting != s.waiting) {
            flush(&mut run, &mut out);
        }
        run.push(s);
    }
    flush(&mut run, &mut out);
    out
}

/// The blocks of tool lines in `log`, as they're drawn now.
/// `streaming`: a turn runs (the last one); `steps`: the labels this run
/// made; `opened`: the lines the user opened (by their block's start).
///
/// While a turn runs, a block is folded from the start: in `look`'s one
/// line, or behind the last two steps. A finished turn, however it ended,
/// has one line for all its steps, where the first was. Edits, failed
/// steps and pages not opened are never in it: each keeps its own line,
/// in its own place.
pub fn view(log: &[Line], streaming: bool, steps: &HashMap<usize, Step>, opened: &HashSet<usize>, look: Look) -> Vec<Block> {
    let mut out = Vec::new();
    let mut from = 0;
    while from < log.len() {
        let to = log[from + 1..].iter().position(|l| matches!(l, Line::User(_))).map_or(log.len(), |n| from + 1 + n);
        turn(log, from..to, streaming && to == log.len(), steps, opened, look, &mut out);
        from = to;
    }
    out
}

/// One turn's blocks: the lines `at` of `log`.
fn turn(log: &[Line], at: std::ops::Range<usize>, running: bool, steps: &HashMap<usize, Step>, opened: &HashSet<usize>, look: Look, out: &mut Vec<Block>) {
    let is_text = |l: &Line| matches!(l, Line::Assistant(t) if !t.is_empty());
    let mut blocks: Vec<std::ops::Range<usize>> = Vec::new();
    for i in at.clone().filter(|&i| tool_of(&log[i]).is_some()) {
        match blocks.last_mut() {
            Some(b) if b.end == i => b.end = i + 1,
            _ => blocks.push(i..i + 1),
        }
    }
    let Some(last) = blocks.last().cloned() else { return };
    let shown = |i: usize| {
        let tool = tool_of(&log[i]).unwrap_or_default();
        let s = steps.get(&i);
        let waiting = s.is_some_and(|s| s.waiting);
        Shown {
            at: i,
            tool: tool.to_string(),
            words: s.map(|s| if waiting { s.live.clone() } else { s.done.clone() }).unwrap_or_else(|| stored_words(tool)),
            kind: match Kind::of_tool(tool) {
                Kind::Page if s.is_some_and(|s| s.missed) => Kind::PageMissed,
                k => k,
            },
            failed: s.is_some_and(|s| s.failed),
            waiting,
            missed: s.is_some_and(|s| s.missed),
            journal: s.and_then(|s| s.journal),
            whole: s.and_then(|s| s.whole.clone()),
            why: s.and_then(|s| s.why),
        }
    };
    // One line for `hidden`, and the block's own rows (edits, failed
    // steps) under it. `closed`: no more steps come to this line (its
    // answer started, or the turn ended); then one step alone is its own
    // words, with nothing to open.
    let folded = |b: &std::ops::Range<usize>, hidden: Vec<Shown>, rows: Vec<Shown>, stopped: bool, closed: bool| {
        let kinds: Vec<Kind> = hidden.iter().map(|s| s.kind).collect();
        let lone = closed && hidden.len() == 1;
        let open = !lone && opened.contains(&b.start);
        let words = if lone { hidden[0].words.clone() } else { summary(&kinds) };
        Block {
            start: b.start,
            end: b.end - 1,
            live: None,
            folded: (!hidden.is_empty()).then(|| words + if stopped { ", then stopped" } else { "" }),
            open,
            lone,
            inside: if open { grouped(hidden) } else { Vec::new() },
            items: rows.into_iter().map(Item::Step).collect(),
        }
    };
    if running {
        for b in blocks {
            // The step running now is the placeholder's words, not a line.
            let now = b == last && log[b.end..at.end].iter().all(|l| matches!(l, Line::Assistant(t) if t.is_empty()));
            let all: Vec<Shown> = b.clone().filter(|&i| !(now && i + 1 == b.end)).map(shown).collect();
            let closed = log[b.end..at.end].iter().any(is_text);
            let keep = if closed { 0 } else { kept(look) };
            let from = all.len().saturating_sub(keep);
            let (rows, hidden): (Vec<_>, Vec<_>) = all.into_iter().enumerate().partition(|(i, s)| *i >= from || stays(s));
            let mut block = folded(&b, hidden.into_iter().map(|(_, s)| s).collect(), rows.into_iter().map(|(_, s)| s).collect(), false, closed);
            if now && look == Look::OneLine {
                block.live = Some(b.len());
            }
            out.push(block);
        }
        return;
    }
    let (edits, hidden): (Vec<Shown>, Vec<Shown>) = blocks.iter().cloned().flatten().map(shown).partition(stays);
    // An error after the answer is the run's end, not the turn's.
    let after = &log[last.end..at.end];
    let stopped = edits.iter().chain(&hidden).any(|s| s.failed)
        || log[at.clone()].iter().any(|l| matches!(l, Line::System(t) if t == crate::chat::STOPPED))
        || after.iter().any(|l| matches!(l, Line::Error(_))) && !after.iter().any(is_text);
    let first = hidden.first().map(|s| s.at);
    let mut hidden = Some(hidden);
    for b in blocks {
        let own = edits.iter().filter(|s| b.contains(&s.at)).cloned().collect();
        let here = first.filter(|i| b.contains(i)).and_then(|_| hidden.take()).unwrap_or_default();
        out.push(folded(&b, here, own, stopped, true));
    }
}

/// A step's mark in its row.
pub fn mark(s: &Shown) -> &'static str {
    if s.failed || s.missed {
        "\u{2715}"
    } else if s.waiting {
        "\u{00B7}"
    } else {
        "\u{2713}"
    }
}

/// The cross's colour (the words beside it stay muted).
pub fn cross_color() -> gpui::Hsla {
    crate::design::color::destructive()
}

/// A row's hover: a page's whole address or a web search's whole text;
/// for a step that didn't work, why.
pub fn hover(s: &Shown) -> Option<String> {
    s.whole.clone().or_else(|| s.why.filter(|_| s.missed).map(|w| w.sentence().to_string()))
}

/// What VoiceOver says for a step: its state in words (the row shows ✓
/// or ✕).
pub fn spoken_step(s: &Shown) -> String {
    // The hover's sentence, which VoiceOver has no other way to.
    if let Some(why) = s.why.filter(|_| s.missed) {
        return format!("{}. {}", s.words, why.sentence());
    }
    format!("{}, {}", s.words, if s.failed || s.missed { "failed" } else if s.waiting && matches!(s.kind, Kind::Web | Kind::Page) { "running" } else if s.waiting { "not started" } else { "done" })
}

/// What VoiceOver says for the folded line, a button: its state, and what
/// a click does.
pub fn spoken_fold(words: &str, open: bool) -> String {
    format!("{words}, {}", if open { "open. Hides the steps" } else { "closed. Shows the steps" })
}

/// What VoiceOver says for a block's closed line: a lone step's own
/// words; otherwise the fold, a button.
pub fn spoken_closed(b: &Block) -> Option<String> {
    let words = b.folded.as_ref()?;
    Some(if b.lone { words.clone() } else { spoken_fold(words, b.open) })
}

/// What VoiceOver says for a group's heading.
pub fn spoken_group(words: &str, n: usize) -> String {
    format!("{words}, {n} steps")
}

/// A stored line's words when its label wasn't kept (a chat opened again).
pub fn stored_words(tool: &str) -> String {
    for_call(tool, &serde_json::Value::Null, &crate::chat::Activity::Working).done
}

#[cfg(test)]
#[path = "live_steps_tests.rs"]
mod tests;
