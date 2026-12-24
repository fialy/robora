//! Syntax colours for code blocks, shared by the desktop and the phone
//! (feature `highlight`). Grammars are syntect's own plus bat's extras via
//! two-face (Swift, x86_64 assembly, LLVM, TOML…), on syntect's pure-Rust
//! regex engine. The grammars and the two themes (OneHalf Light and Dark)
//! load once, the first time a block is highlighted, not at startup.
//!
//! `highlight` gives the theme's own foreground colours, unchanged: the
//! desktop nudges them (in GPUI's colours) until they read on its code
//! background. `code_spans` is the phone's: nudged here on plain RGB, for
//! its code background, with offsets in UTF-16 units.

use std::ops::Range;
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::Theme;
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;
use two_face::theme::EmbeddedThemeName;

/// A colour as red, green and blue.
pub type Rgb = [u8; 3];

static SET: OnceLock<SyntaxSet> = OnceLock::new();

/// Every grammar, loaded the first time.
pub fn syntaxes() -> &'static SyntaxSet {
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// Whether the grammars are loaded (a first highlight would otherwise
/// load them).
pub fn loaded() -> bool {
    SET.get().is_some()
}

/// The grammars used once already (by name). syntect compiles a grammar's
/// patterns the first time it's used: tens of milliseconds, too long for
/// a frame, so a caller on the UI thread may wait for `warm`.
static WARM: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether `lang`'s grammar has been used once (so highlighting a small
/// block in it is quick). False for plain text, or before the grammars
/// are loaded; it never loads them.
pub fn warm(lang: Option<&str>) -> bool {
    if !loaded() {
        return false;
    }
    let Some(s) = syntax_for(lang) else { return false };
    WARM.lock().map(|w| w.contains(&s.name)).unwrap_or(false)
}

/// OneHalf Dark or Light, loaded the first time.
pub fn theme(dark: bool) -> &'static Theme {
    static DARK: OnceLock<Theme> = OnceLock::new();
    static LIGHT: OnceLock<Theme> = OnceLock::new();
    let (cell, name) = if dark {
        (&DARK, EmbeddedThemeName::OneHalfDark)
    } else {
        (&LIGHT, EmbeddedThemeName::OneHalfLight)
    };
    cell.get_or_init(|| two_face::theme::extra().get(name).clone())
}

/// The token to look a block's language up by, or `None` for plain text.
/// Only the first word counts (some say `lua # this code don't work`).
pub fn lang_token(lang: Option<&str>) -> Option<String> {
    let word = lang?.split_whitespace().next()?.to_lowercase();
    let token = match word.as_str() {
        "" | "text" | "txt" | "plain" | "plaintext" | "mermaid" => return None,
        "sh" | "shell" | "bash" | "zsh" => "bash",
        "cpp" | "c++" | "metal" => "cpp",
        "asm" => "x86_64 assembly",
        "llvm" => "llvm",
        "py" | "python" => "python",
        "rs" | "rust" => "rust",
        "js" | "javascript" => "js",
        "ts" | "typescript" => "ts",
        other => other,
    };
    Some(token.to_string())
}

/// The grammar for a block's language, if we have one.
pub fn syntax_for(lang: Option<&str>) -> Option<&'static SyntaxReference> {
    let token = lang_token(lang)?;
    let ss = syntaxes();
    // Names first ("x86 assembly"), then syntect's own token lookup
    // (file extensions, then names), all case-insensitively.
    ss.syntaxes()
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(&token))
        .or_else(|| ss.find_syntax_by_token(&token))
        .filter(|s| s.name != "Plain Text")
}

/// The theme's colours of `text` as code in `lang`: byte ranges in order,
/// no gaps, no overlap, together the whole text, every end on a char
/// boundary; neighbours with the same colour are one range. `None` for
/// plain text (an unknown language, `text`, `mermaid`, none).
pub fn highlight(text: &str, lang: Option<&str>, dark: bool) -> Option<Vec<(Range<usize>, Rgb)>> {
    let syntax = syntax_for(lang)?;
    let mut h = HighlightLines::new(syntax, theme(dark));
    let mut out: Vec<(Range<usize>, Rgb)> = Vec::new();
    let mut at = 0;
    for line in LinesWithEndings::from(text) {
        let pieces = match h.highlight_line(line, syntaxes()) {
            Ok(p) => p,
            // A grammar error: the rest of the block stays one colour.
            Err(_) => break,
        };
        for (style, piece) in pieces {
            let c = style.foreground;
            push(&mut out, at..at + piece.len(), [c.r, c.g, c.b]);
            at += piece.len();
        }
    }
    // Whatever wasn't coloured (after a grammar error) is plain: the
    // theme's own foreground.
    if at < text.len() {
        let c = theme(dark).settings.foreground.unwrap_or(syntect::highlighting::Color::WHITE);
        push(&mut out, at..text.len(), [c.r, c.g, c.b]);
    }
    if let Ok(mut w) = WARM.lock()
        && !w.contains(&syntax.name)
    {
        w.push(syntax.name.clone());
    }
    Some(out)
}

/// Append a range, merged into the last one when the colour's the same.
fn push<C: PartialEq>(out: &mut Vec<(Range<usize>, C)>, r: Range<usize>, c: C) {
    if r.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.1 == c
        && last.0.end == r.start
    {
        last.0.end = r.end;
        return;
    }
    out.push((r, c));
}

// ---- the phone's ----

/// One coloured run of a code block, for the phone. `start` and `end` are
/// in **UTF-16 code units** (as Swift's `NSRange`, and `String.utf16`
/// indices, count), not bytes or characters: "é" is one unit, "😀" two.
/// `rgb` is `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeSpan {
    pub start: u32,
    pub end: u32,
    pub rgb: u32,
}

/// The phone's code block background: `.quaternary` at half opacity over
/// white or black, as the simulator draws it.
pub fn phone_background(dark: bool) -> Rgb {
    if dark { [0x13, 0x13, 0x13] } else { [0xed, 0xed, 0xed] }
}

/// `text`'s colours for the phone (see `CodeSpan`), each nudged until it
/// reads on `phone_background`. Empty for plain text.
pub fn code_spans(text: &str, lang: Option<&str>, dark: bool) -> Vec<CodeSpan> {
    let Some(spans) = highlight(text, lang, dark) else { return Vec::new() };
    let bg = phone_background(dark);
    let mut nudged: Vec<(Range<usize>, Rgb)> = Vec::new();
    for (r, c) in spans {
        push(&mut nudged, r, readable(c, bg));
    }
    // Byte offsets to UTF-16 units, walking the text once.
    let mut out = Vec::with_capacity(nudged.len());
    let (mut byte, mut unit) = (0usize, 0u32);
    let mut chars = text.char_indices().peekable();
    let mut advance_to = |to: usize| -> u32 {
        while let Some(&(i, ch)) = chars.peek() {
            if i >= to {
                break;
            }
            unit += ch.len_utf16() as u32;
            byte = i + ch.len_utf8();
            chars.next();
        }
        debug_assert!(byte == to || to == 0);
        unit
    };
    for (r, [red, green, blue]) in nudged {
        let start = advance_to(r.start);
        let end = advance_to(r.end);
        out.push(CodeSpan { start, end, rgb: (red as u32) << 16 | (green as u32) << 8 | blue as u32 });
    }
    out
}

fn luminance(c: Rgb) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
}

/// WCAG contrast between two colours (1 to 21).
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The least contrast a colour gets on the code block's background.
pub const MIN_CONTRAST: f32 = 4.5;

/// `c`, made lighter (on a dark background) or darker (on a light one) in
/// steps of 2% lightness until it has `MIN_CONTRAST` on `bg`; its hue and
/// saturation are kept. The desktop's own nudge, on plain RGB.
pub fn readable(c: Rgb, bg: Rgb) -> Rgb {
    if contrast(c, bg) >= MIN_CONTRAST {
        return c;
    }
    let lighten = luminance(bg) < 0.5;
    let (h, s, mut l) = to_hsl(c);
    let mut out = c;
    for _ in 0..40 {
        l = if lighten { (l + 0.02).min(1.) } else { (l - 0.02).max(0.) };
        out = from_hsl(h, s, l);
        if contrast(out, bg) >= MIN_CONTRAST {
            break;
        }
    }
    out
}

fn to_hsl([r, g, b]: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255., g as f32 / 255., b as f32 / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.;
    let d = max - min;
    if d == 0. {
        return (0., 0., l);
    }
    let s = if l > 0.5 { d / (2. - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    } / 6.;
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let hp = h * 6.;
    let x = c * (1. - (hp.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let m = l - c / 2.;
    let byte = |v: f32| ((v + m).clamp(0., 1.) * 255.).round() as u8;
    [byte(r), byte(g), byte(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str = "// add one\nfn add(x: u32) -> u32 {\n    x + 1\n}\n";
    const PYTHON: &str = "# add one\ndef add(x):\n    return x + 1\n";

    fn assert_covers(text: &str, spans: &[(Range<usize>, Rgb)]) {
        let mut at = 0;
        for (r, _) in spans {
            assert_eq!(r.start, at, "a gap or an overlap at {at}");
            assert!(r.end > r.start, "an empty span at {at}");
            assert!(text.is_char_boundary(r.end), "{} is inside a character", r.end);
            at = r.end;
        }
        assert_eq!(at, text.len(), "the spans cover the whole text");
    }

    fn colour_at(spans: &[(Range<usize>, Rgb)], at: usize) -> Rgb {
        spans.iter().find(|(r, _)| r.contains(&at)).expect("coloured").1
    }

    #[test]
    fn rust_and_python_are_covered_in_order_with_no_gaps() {
        for (text, lang) in [(RUST, "rust"), (PYTHON, "python")] {
            for dark in [false, true] {
                let spans = highlight(text, Some(lang), dark).expect("a grammar");
                assert_covers(text, &spans);
                assert!(spans.len() > 3, "{lang}: several colours");
            }
        }
    }

    #[test]
    fn a_keyword_has_another_colour_than_plain_text() {
        for (text, lang, keyword, plain) in [(RUST, "rust", "fn", "x +"), (PYTHON, "python", "def", "x +")] {
            for dark in [false, true] {
                let spans = highlight(text, Some(lang), dark).unwrap();
                let k = colour_at(&spans, text.find(keyword).unwrap());
                let p = colour_at(&spans, text.find(plain).unwrap());
                assert_ne!(k, p, "{lang}: `{keyword}` is coloured");
            }
        }
    }

    /// A grammar is warm once it's been used, and only that one.
    #[test]
    fn a_grammar_is_warm_after_its_first_use() {
        let _ = syntaxes();
        // Haskell: no other core test uses it.
        assert!(!warm(Some("haskell")));
        assert!(highlight("main = print 1\n", Some("haskell"), true).is_some());
        assert!(warm(Some("haskell")) && warm(Some("Haskell")));
        assert!(!warm(Some("text")) && !warm(None), "plain text is never warm");
    }

    #[test]
    fn an_unknown_language_or_plain_text_gives_no_spans() {
        assert!(highlight("anything", Some("nosuchlanguage"), true).is_none());
        assert!(highlight("graph TD; A-->B", Some("mermaid"), false).is_none());
        assert!(highlight("x", None, false).is_none());
        assert!(code_spans("anything", Some("nosuchlanguage"), true).is_empty());
        assert!(code_spans("x", None, false).is_empty());
    }

    /// UTF-16 offsets, as Swift's `NSRange` and `AttributedString` count:
    /// "é" is one unit, "😀" two (a surrogate pair), "\n" one.
    #[test]
    fn spans_count_utf16_units() {
        let text = "// é😀\nfn main() {}\n";
        let spans = code_spans(text, Some("rust"), false);
        let units = text.encode_utf16().count() as u32;
        let mut at = 0;
        for s in &spans {
            assert_eq!(s.start, at, "no gaps");
            at = s.end;
        }
        assert_eq!(at, units, "they end at the text's length in UTF-16 units ({units})");
        // "// é😀\n" is 2 + 1 + 1 + 2 + 1 = 7 units: `fn` starts there.
        let fn_at = 7;
        let fn_span = spans.iter().find(|s| s.start <= fn_at && fn_at < s.end).unwrap();
        let comment = spans.iter().find(|s| s.start == 0).unwrap();
        assert_ne!(fn_span.rgb, comment.rgb, "`fn` is a keyword, not the comment");
        assert!(fn_span.start == fn_at, "`fn` starts at unit {fn_at}, got {}", fn_span.start);
        let tf: String = String::from_utf16(&text.encode_utf16().collect::<Vec<_>>()[fn_span.start as usize..fn_span.end as usize]).unwrap();
        assert_eq!(tf, "fn");
    }

    #[test]
    fn every_colour_reads_on_the_phone_s_code_background() {
        for dark in [false, true] {
            for s in code_spans(RUST, Some("rust"), dark) {
                let c = [(s.rgb >> 16) as u8, (s.rgb >> 8) as u8, s.rgb as u8];
                assert!(contrast(c, phone_background(dark)) >= MIN_CONTRAST - 0.05, "{:06x} on {dark}", s.rgb);
            }
        }
    }
}
