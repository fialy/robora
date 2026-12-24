//! Syntax colours for code blocks (the note's and the agent panel's).
//! Grammars are syntect's own plus bat's extras via two-face (Swift, x86_64
//! assembly, LLVM, TOML…), on syntect's pure-Rust regex engine, through
//! `learning_skills_core::highlight` (the phone uses the same). The
//! grammars and the two themes load once, the first time a code block is
//! highlighted, not at startup.
//!
//! Only foreground colours are taken from the theme: the code block keeps
//! our own background, and every colour is nudged until it reads on it
//! (OneHalf's comment greys are too faint on our backgrounds as they are).

use gpui::{Hsla, Rgba};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

// The grammars, the themes and the language lookup are shared with the
// phone (`learning_skills_core::highlight`); the colours for our own
// background, the cache and GPUI's colours stay here.
pub use learning_skills_core::highlight::{lang_token, warm};
#[cfg(test)]
use learning_skills_core::highlight::{loaded, syntax_for, syntaxes, theme};

/// Coloured byte ranges of one block's text: in order, no gaps, no
/// overlap, together the whole text, every end on a char boundary.
pub type Highlights = Rc<Vec<(Range<usize>, Hsla)>>;

/// The colours of `text` as code in `lang`, or `None` for plain text (an
/// unknown language, `text`, `mermaid`, none).
pub fn highlight(text: &str, lang: Option<&str>, dark: bool, background: Hsla) -> Option<Vec<(Range<usize>, Hsla)>> {
    let spans = learning_skills_core::highlight::highlight(text, lang, dark)?;
    let mut out: Vec<(Range<usize>, Hsla)> = Vec::new();
    for (r, [red, green, blue]) in spans {
        let c = Rgba { r: red as f32 / 255., g: green as f32 / 255., b: blue as f32 / 255., a: 1. }.into();
        push(&mut out, r, readable(c, background));
    }
    Some(out)
}

/// Append a range, merged into the last one when the colour's the same.
fn push(out: &mut Vec<(Range<usize>, Hsla)>, r: Range<usize>, c: Hsla) {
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

fn luminance(c: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = c.to_rgb();
    let f = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}

pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The least contrast a colour gets on the code block's background.
const MIN_CONTRAST: f32 = 4.5;

/// `c`, made lighter (on a dark background) or darker (on a light one)
/// until it has `MIN_CONTRAST` on `bg`; its hue is kept.
fn readable(c: Hsla, bg: Hsla) -> Hsla {
    if contrast(c, bg) >= MIN_CONTRAST {
        return c;
    }
    let lighten = luminance(bg) < 0.5;
    let mut c = c;
    for _ in 0..40 {
        c.l = if lighten { (c.l + 0.02).min(1.) } else { (c.l - 0.02).max(0.) };
        if contrast(c, bg) >= MIN_CONTRAST {
            break;
        }
    }
    c
}

/// Text up to this many bytes is highlighted while drawing; more goes to
/// the background (C++ runs at about 7 µs a byte, so this is about 5 ms).
pub const INLINE_MAX: usize = 600;

/// What a block's colours depend on: its text, language and the look.
pub fn key(text: &str, lang: Option<&str>, dark: bool) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    lang.hash(&mut h);
    dark.hash(&mut h);
    h.finish()
}

pub enum Lookup {
    /// Highlighted (`None`: plain text).
    Ready(Option<Highlights>),
    /// Being highlighted in the background: drawn plain meanwhile.
    Pending,
    Missing,
}

/// Each code block's colours, kept while its text, language and look stay
/// the same (`key`), so a frame doesn't highlight again and an edit
/// highlights only the block it changed. Lives on the UI thread.
#[derive(Default)]
pub struct Cache {
    by_block: HashMap<u64, (u64, Option<Highlights>)>,
    pending: HashMap<u64, u64>,
}

impl Cache {
    pub fn lookup(&self, block: u64, key: u64) -> Lookup {
        match self.by_block.get(&block) {
            Some((k, v)) if *k == key => Lookup::Ready(v.clone()),
            _ if self.pending.get(&block) == Some(&key) => Lookup::Pending,
            _ => Lookup::Missing,
        }
    }

    pub fn pending(&mut self, block: u64, key: u64) {
        self.pending.insert(block, key);
    }

    /// A finished highlight. One for text the block no longer has is kept
    /// too, harmlessly: its key won't match.
    pub fn store(&mut self, block: u64, key: u64, h: Option<Highlights>) {
        if self.pending.get(&block) == Some(&key) {
            self.pending.remove(&block);
        }
        self.by_block.insert(block, (key, h));
    }

    /// The colours for block `block`, highlighted now if anything about
    /// it changed since last time.
    #[cfg(test)]
    pub fn get(&mut self, block: u64, text: &str, lang: Option<&str>, dark: bool, bg: Hsla) -> Option<Highlights> {
        let key = key(text, lang, dark);
        if let Lookup::Ready(v) = self.lookup(block, key) {
            return v;
        }
        let v = highlight(text, lang, dark, bg).map(Rc::new);
        self.store(block, key, v.clone());
        v
    }

    /// Forget every block (another note is shown).
    pub fn clear(&mut self) {
        self.by_block.clear();
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bg(dark: bool) -> Hsla {
        gpui::rgb(if dark { 0x262626 } else { 0xf5f5f5 }).into()
    }

    #[test]
    fn language_names_map_to_grammars() {
        let name = |l: &str| syntax_for(Some(l)).map(|s| s.name.clone());
        for l in ["sh", "shell", "bash", "zsh"] {
            assert_eq!(name(l).as_deref(), Some("Bourne Again Shell (bash)"), "{l}");
        }
        for l in ["cpp", "c++", "metal"] {
            assert_eq!(name(l).as_deref(), Some("C++"), "{l}");
        }
        assert_eq!(name("asm").as_deref(), Some("x86_64 Assembly"));
        assert_eq!(name("llvm").as_deref(), Some("LLVM"));
        assert_eq!(name("py").as_deref(), Some("Python"));
        assert_eq!(name("rs").as_deref(), Some("Rust"));
        assert_eq!(name("js").as_deref(), Some("JavaScript"));
        assert_eq!(name("ts").as_deref(), Some("TypeScript"));
        assert_eq!(name("swift").as_deref(), Some("Swift"));
        assert_eq!(name("toml").as_deref(), Some("TOML"));
        assert_eq!(name("C").as_deref(), Some("C"));
        assert_eq!(name("lua # this code don't work").as_deref(), Some("Lua"));
        assert_eq!(name("c //my solutions so far").as_deref(), Some("C"));
        for l in ["text", "mermaid", "", "nosuchlanguage", "post"] {
            assert_eq!(name(l), None, "{l}");
        }
        assert!(syntax_for(None).is_none());
    }

    fn assert_covers(text: &str, hl: &[(Range<usize>, Hsla)]) {
        let mut at = 0;
        for (r, _) in hl {
            assert_eq!(r.start, at, "a gap or an overlap at {at}");
            assert!(r.end > r.start);
            assert!(text.is_char_boundary(r.end), "{} is inside a character", r.end);
            at = r.end;
        }
        assert_eq!(at, text.len());
    }

    #[test]
    fn runs_cover_the_whole_text_at_char_boundaries() {
        let text = "// café ☕ — ünïcode 👱🏿‍♀️\nfn main() {\n    let s = \"日本語\"; // ok\n}\n\n";
        for dark in [true, false] {
            let hl = highlight(text, Some("rust"), dark, bg(dark)).unwrap();
            assert_covers(text, &hl);
            assert!(hl.len() > 3, "several colours");
        }
        let lua = "-- héllo\nlocal x = 'ü' .. \"ß\"\nprint(x)";
        assert_covers(lua, &highlight(lua, Some("lua"), true, bg(true)).unwrap());
    }

    #[test]
    fn an_unknown_language_is_plain() {
        assert!(highlight("anything at all", Some("nosuchlanguage"), true, bg(true)).is_none());
        assert!(highlight("graph TD; A-->B", Some("mermaid"), true, bg(true)).is_none());
        assert!(highlight("x", None, true, bg(true)).is_none());
        // One plain run, as before: build_runs is given no highlights.
    }

    #[test]
    fn every_colour_reads_on_the_code_background() {
        let text = "// a comment\nfn f(x: u32) -> u32 { x + 1 } /* more */";
        for dark in [true, false] {
            for (_, c) in highlight(text, Some("rust"), dark, bg(dark)).unwrap() {
                assert!(contrast(c, bg(dark)) >= MIN_CONTRAST - 0.01, "{c:?}");
            }
        }
    }

    #[test]
    fn the_cache_highlights_again_only_when_the_block_changes() {
        let mut cache = Cache::default();
        let a = cache.get(1, "fn a() {}", Some("rust"), true, bg(true)).unwrap();
        let b = cache.get(1, "fn a() {}", Some("rust"), true, bg(true)).unwrap();
        assert!(Rc::ptr_eq(&a, &b));
        let c = cache.get(1, "fn b() {}", Some("rust"), true, bg(true)).unwrap();
        assert!(!Rc::ptr_eq(&a, &c));
        let d = cache.get(1, "fn b() {}", Some("rust"), false, bg(false)).unwrap();
        assert!(!Rc::ptr_eq(&c, &d));
    }
}

/// `LSA_BENCH_DB=<copy of library.db> cargo test --profile quick
/// highlight_timing -- --ignored --nocapture`: the biggest code blocks.
#[cfg(test)]
#[test]
#[ignore]
fn highlight_timing() {
    let Ok(path) = std::env::var("LSA_BENCH_DB") else { return };
    let conn = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut st = conn
        .prepare("SELECT doc_id, id, text, CASE WHEN attrs_json = '' THEN NULL ELSE json_extract(attrs_json, '$.lang') END \
                  FROM blocks WHERE kind = 'Code' ORDER BY length(text) DESC LIMIT 6")
        .unwrap();
    let rows: Vec<(i64, i64, String, Option<String>)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
    let t = std::time::Instant::now();
    let _ = syntaxes();
    println!("load grammars: {:?} (loaded before: {})", t.elapsed(), loaded());
    let t = std::time::Instant::now();
    let _ = theme(true);
    println!("load a theme: {:?}", t.elapsed());
    for (doc, id, text, lang) in rows {
        let dark: Hsla = gpui::rgb(0x262626).into();
        let t = std::time::Instant::now();
        let hl = highlight(&text, lang.as_deref(), true, dark);
        println!(
            "note {doc} block {id}: {} bytes, {} lines, {:?}: {:?} ({} runs)",
            text.len(),
            text.lines().count(),
            lang,
            t.elapsed(),
            hl.map_or(0, |h| h.len())
        );
    }
}


#[cfg(test)]
mod theme_colour_tests {
    use crate::design::color;
    use crate::theme::{self, Theme};

    /// How many clearly different hues `text` gets, as Rust, in each theme
    /// and look, on the code block's own fill.
    fn hues(t: Theme, dark: bool) -> usize {
        theme::set_theme(t);
        theme::set_dark(dark);
        let text = "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}";
        let hl = super::highlight(text, Some("rust"), dark, color::code_fill()).expect("rust is highlighted");
        let mut seen: Vec<f32> = Vec::new();
        for (_, c) in hl.iter() {
            if c.s > 0.25 && !seen.iter().any(|h| (h - c.h).abs() < 0.04) {
                seen.push(c.h);
            }
        }
        seen.len()
    }

    /// Code is coloured in every theme, light and dark (Heartwood had none).
    #[test]
    fn code_has_colours_in_every_theme_and_look() {
        let _look = crate::design::theme_tests::hold_look();
        let (was_t, was_d) = (theme::theme(), theme::dark());
        for t in [Theme::Paper, Theme::Studio, Theme::Ink, Theme::Default] {
            for dark in [false, true] {
                let n = hues(t, dark);
                assert!(n >= 3, "{t:?} {}: {n} colours", if dark { "dark" } else { "light" });
            }
        }
        theme::set_theme(was_t);
        theme::set_dark(was_d);
    }
}
