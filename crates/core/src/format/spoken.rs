//! What's said aloud of an AI reply to a spoken question
//! (ai-control-voice.md, step 2): its first paragraph, at most
//! `MAX_SENTENCES` sentences, read as words (no Markdown, no URLs, no
//! code, tables or pictures), and `THE_REST` when anything was left out.
//! The panel always shows the whole reply.
//!
//! Fed as the reply streams, so speech starts at the first sentence: a
//! sentence is said once it's followed by more text, or its paragraph or
//! the reply has ended.

use crate::block::{Block, BlockKind};
use crate::format::markdown::from_markdown;
use crate::text::RichText;

/// The most sentences said of a reply.
pub const MAX_SENTENCES: usize = 3;

/// Said last when the reply has more than what was said.
pub const THE_REST: &str = "The rest is in the panel.";

/// `THE_REST` in the reply's language (a BCP-47 tag), and the language
/// it's said in: Dutch or English; anything else, English.
pub fn the_rest_in(language: Option<&str>) -> (&'static str, &'static str) {
    let base = language.and_then(|l| l.split(['-', '_']).next()).map(str::to_lowercase);
    match base.as_deref() {
        Some("nl") => ("De rest staat in het paneel.", "nl"),
        _ => (THE_REST, "en"),
    }
}

/// A quiz turn is said whole up to this many characters (a guard: the
/// AI is asked to keep its turns short).
pub const QUIZ_CHARS: usize = 400;

/// A reply's spoken start, fed as the reply streams.
#[derive(Debug, Default)]
pub struct SpokenReply {
    /// Said whole, up to this many characters (a quiz turn); None: the
    /// first paragraph.
    whole: Option<usize>,
    /// Sentences of this part (since the last tool call) said so far.
    said: usize,
    /// This part's first paragraph is over (or its cap reached): nothing
    /// more to say until it finishes, so its text isn't read again.
    settled: bool,
    finished: bool,
}

impl SpokenReply {
    /// A reply said whole, up to `max_chars` characters (a quiz turn).
    pub fn whole(max_chars: usize) -> Self {
        SpokenReply { whole: Some(max_chars), ..SpokenReply::default() }
    }

    fn plan(&self, text: &str, end: bool) -> Plan {
        match self.whole {
            Some(max) => plan_whole(text, end, max),
            None => plan(text, end),
        }
    }

    /// The reply's text so far (since the last tool call): the sentences
    /// that became complete since the last call.
    pub fn update(&mut self, text: &str) -> Vec<String> {
        if self.settled || self.finished {
            return Vec::new();
        }
        let p = self.plan(text, false);
        self.settled = match self.whole {
            Some(_) => p.closed,
            None => p.closed || p.sentences.len() >= MAX_SENTENCES,
        };
        self.take(p.sentences)
    }

    /// A tool call, after `text` (since the last one): what's left of
    /// that text's paragraph is said now, and what comes after the call
    /// is a fresh start, with its own first paragraph.
    pub fn tool_call(&mut self, text: &str) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        let out = self.take(self.plan(text, true).sentences);
        self.said = 0;
        self.settled = false;
        out
    }

    /// The reply ended with `text` (since the last tool call): the rest
    /// of what's said, and `THE_REST` if anything was left out.
    pub fn finish(&mut self, text: &str) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let p = self.plan(text, true);
        let more = p.more;
        let mut out = self.take(p.sentences);
        if more {
            out.push(THE_REST.to_string());
        }
        out
    }

    fn take(&mut self, sentences: Vec<String>) -> Vec<String> {
        let new: Vec<String> = sentences.into_iter().skip(self.said).collect();
        self.said += new.len();
        new
    }
}

/// What's to be said of `text`, so far.
struct Plan {
    /// The complete sentences, at most `MAX_SENTENCES`.
    sentences: Vec<String>,
    /// The first paragraph is over: something follows it, or `end`.
    closed: bool,
    /// Something wasn't said: more sentences, or anything besides a
    /// heading before or after the paragraph (only known at the end).
    more: bool,
}

fn plan(text: &str, end: bool) -> Plan {
    let mut blocks = Vec::new();
    flatten(from_markdown(text), &mut blocks);
    // Content not said before the paragraph: code, a table, a picture.
    let mut skipped = false;
    let Some(start) = blocks.iter().position(|b| match words_of(b) {
        Some(w) if !w.is_empty() => true,
        _ => {
            skipped |= !is_blank(b) && !matches!(b.kind, BlockKind::Heading { .. });
            false
        }
    }) else {
        return Plan { sentences: Vec::new(), closed: end, more: end && skipped };
    };
    // A list is said item by item; anything else, one paragraph.
    let mut stop = start + 1;
    if is_list(&blocks[start].kind) {
        while stop < blocks.len() && is_list(&blocks[stop].kind) {
            stop += 1;
        }
    }
    let after_blank = blocks[stop..].iter().all(is_blank);
    let closed = end || !after_blank;
    let pieces: Vec<String> = blocks[start..stop].iter().filter_map(words_of).filter(|w| !w.is_empty()).collect();
    let mut sentences = Vec::new();
    let mut all = 0;
    for (i, piece) in pieces.iter().enumerate() {
        let whole = closed || i + 1 < pieces.len();
        let (done, rest) = split_sentences(piece);
        for s in done.into_iter().chain(whole.then_some(rest).filter(|r| !r.is_empty())) {
            all += 1;
            if sentences.len() < MAX_SENTENCES {
                sentences.push(s);
            }
        }
    }
    let more = all > MAX_SENTENCES || (end && (skipped || !after_blank));
    Plan { sentences, closed, more }
}

/// A quiz turn: every paragraph and list, in order, up to `max` characters
/// (the first sentence always). `closed` here means the guard was reached.
fn plan_whole(text: &str, end: bool, max: usize) -> Plan {
    let mut blocks = Vec::new();
    flatten(from_markdown(text), &mut blocks);
    let last = blocks.iter().rposition(|b| !is_blank(b));
    let skipped = blocks.iter().any(|b| words_of(b).is_none() && !matches!(b.kind, BlockKind::Heading { .. } | BlockKind::Columns));
    let mut sentences: Vec<String> = Vec::new();
    let mut chars = 0;
    let mut capped = false;
    'blocks: for (i, b) in blocks.iter().enumerate() {
        let Some(w) = words_of(b).filter(|w| !w.is_empty()) else { continue };
        let whole = end || last.is_some_and(|l| i < l);
        let (done, rest) = split_sentences(&w);
        for s in done.into_iter().chain(whole.then_some(rest).filter(|r| !r.is_empty())) {
            let n = s.chars().count();
            if !sentences.is_empty() && chars + n > max {
                capped = true;
                break 'blocks;
            }
            chars += n;
            sentences.push(s);
        }
    }
    Plan { sentences, closed: capped, more: capped || (end && skipped) }
}

fn flatten(blocks: Vec<Block>, out: &mut Vec<Block>) {
    for mut b in blocks {
        let children = std::mem::take(&mut b.children);
        out.push(b);
        flatten(children, out);
    }
}

fn is_list(k: &BlockKind) -> bool {
    matches!(k, BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. })
}

/// No text and nothing else: an empty paragraph or list item.
fn is_blank(b: &Block) -> bool {
    words_of(b).is_some_and(|w| w.is_empty()) || matches!(b.kind, BlockKind::Columns)
}

/// A block's words as said, or None for what's never said (headings,
/// code, tables, pictures, files, clips, dividers).
fn words_of(b: &Block) -> Option<String> {
    match b.kind {
        BlockKind::Text | BlockKind::Quote | BlockKind::Callout | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } => Some(words(&b.text)),
        _ => None,
    }
}

/// Rich text as words: embedded objects (equations, note chips) left out,
/// a link's words kept, URLs written out dropped, Markdown marks the
/// reader left (an unclosed `**`, a backtick) taken out, and whitespace
/// made single spaces.
fn words(t: &RichText) -> String {
    let mut s = String::new();
    for (range, marks) in t.spans() {
        let mut w = &t.text[range];
        // A link to a note's heading or block: the note's name only.
        if marks.link.as_deref().is_some_and(|l| l.starts_with("note:")) {
            w = w.split('#').next().unwrap_or(w);
        }
        if marks.inline.is_none() {
            s.push_str(w);
        }
    }
    let s = s.replace("**", "").replace(['`', '*'], "");
    s.split_whitespace()
        .filter(|w| {
            let w = w.trim_start_matches(['(', '<', '[', '"', '\'']);
            !(w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www."))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const ENDS: &[char] = &['.', '!', '?', '…', '。', '！', '？'];
const WIDE_ENDS: &[char] = &['。', '！', '？'];
const CLOSERS: &[char] = &['"', '\'', '”', '’', ')', ']', '»', '」', '』'];
const ABBREVIATIONS: &[&str] = &["mr", "mrs", "ms", "dr", "prof", "st", "vs", "cf", "approx", "fig", "eg", "ie"];

/// `s` cut into its complete sentences, and what's left after the last
/// one (a sentence still being written, or one with no end mark). A
/// sentence ends at an end mark (and any closing quotes or brackets)
/// followed by a space, or right after a wide end mark (`。`), but not
/// after an abbreviation ("e.g.", "Dr.") or a lone letter.
fn split_sentences(s: &str) -> (Vec<String>, String) {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = Vec::new();
    let mut from = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        if !ENDS.contains(&c) {
            i += 1;
            continue;
        }
        let mut k = i + 1;
        while k < chars.len() && ENDS.contains(&chars[k].1) {
            k += 1;
        }
        while k < chars.len() && CLOSERS.contains(&chars[k].1) {
            k += 1;
        }
        // At the very end the next character isn't known yet.
        let boundary = k < chars.len()
            && (WIDE_ENDS.contains(&c) || (chars[k].1.is_whitespace() && !(c == '.' && abbreviation(&s[from..chars[i].0]))));
        if boundary {
            let end = chars[k].0;
            let sentence = s[from..end].trim();
            if !sentence.is_empty() {
                out.push(sentence.to_string());
            }
            from = end;
        }
        i = k;
    }
    (out, s[from..].trim().to_string())
}

/// The word just before a full stop is an abbreviation.
fn abbreviation(before: &str) -> bool {
    let word = before.rsplit(char::is_whitespace).next().unwrap_or("");
    let word = word.trim_start_matches(['(', '"', '\'', '“', '‘']);
    let mut letters = word.chars();
    let lone_letter = matches!((letters.next(), letters.next()), (Some(c), None) if c.is_alphabetic());
    lone_letter || word.contains('.') || ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

#[cfg(test)]
#[path = "spoken_tests.rs"]
mod tests;
