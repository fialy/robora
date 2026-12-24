//! Spell checking with the system's own checker: NSSpellChecker on macOS,
//! the one TextEdit and Mail use, with its dictionaries and its automatic
//! language detection, so an English paragraph and a Dutch one are each
//! checked in their own language. Nothing is bundled; other systems get no
//! checking.
//!
//! The checker is handed *masked* text: the paragraph with what isn't prose
//! (inline code, links, URLs, `[[wiki links]]`, e-mail addresses, words
//! with digits) turned into spaces, byte for byte, so every offset it
//! reports is an offset into the paragraph itself.
//!
//! Which paragraphs are checked when, and how the marks are drawn and
//! offered, is the editor's side: `editor/spell.rs`.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a mark is for. Only spelling for now; grammar is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Spelling,
    #[allow(dead_code)]
    Grammar,
}

/// The marks found in a paragraph: byte ranges into its text.
pub type Issues = Vec<(Range<usize>, Kind)>;

/// The setting "Check spelling", saved in the library's meta.
pub const META_KEY: &str = "spelling.on";

static ON: AtomicBool = AtomicBool::new(true);

/// "Check spelling" is on (it is unless the user turned it off).
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

pub fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Most corrections the menu offers.
pub const MAX_GUESSES: usize = 5;

/// The misspelled words in `masked` (a paragraph run through [`mask`]).
/// Blocks on the system checker: call it on a background thread.
pub fn check(masked: &str) -> Issues {
    if masked.chars().filter(|c| c.is_alphabetic()).nth(1).is_none() {
        return vec![];
    }
    let mut out = backend::check(masked);
    out.retain(|(r, _)| masked.get(r.clone()).is_some_and(worth_marking));
    out
}

/// Corrections for the word at `range` of `text`, best first.
pub fn guesses(text: &str, range: Range<usize>) -> Vec<String> {
    if text.get(range.clone()).is_none() {
        return vec![];
    }
    let mut v = backend::guesses(text, range);
    v.dedup();
    v.truncate(MAX_GUESSES);
    v
}

/// At launch: ask the system checker for one word's corrections on a
/// background thread, so the first right-click on a red word doesn't wait
/// for it to load (0.4–0.65 s, measured 2026-12-21). Once per run, and
/// only with "Check spelling" on.
// Tests don't launch the app, so nothing calls it there.
#[cfg_attr(test, allow(dead_code))]
pub fn warm_up() -> Option<std::thread::JoinHandle<()>> {
    static ONCE: std::sync::Once = std::sync::Once::new();
    warm_up_with(&ONCE, on(), || {
        let _ = guesses("Teh", 0..3);
    })
}

fn warm_up_with(once: &std::sync::Once, on: bool, work: impl FnOnce() + Send + 'static) -> Option<std::thread::JoinHandle<()>> {
    if !on {
        return None;
    }
    let mut handle = None;
    once.call_once(|| handle = std::thread::Builder::new().name("spell-warm-up".into()).spawn(work).ok());
    handle
}

/// "Learn spelling": into the system's own dictionary, so every Mac app
/// knows the word from now on.
pub fn learn(word: &str) {
    backend::learn(word)
}

/// "Ignore": not marked again while the app runs.
pub fn ignore(word: &str) {
    backend::ignore(word)
}

/// Marked words left alone whatever the dictionary says: single letters,
/// acronyms in capitals, identifiers with an inner capital (camelCase,
/// iPhone, GitHub).
fn worth_marking(word: &str) -> bool {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 2 || letters.iter().all(|c| c.is_uppercase()) {
        return false;
    }
    let cs: Vec<char> = word.chars().collect();
    !cs.windows(2).any(|p| p[0].is_lowercase() && p[1].is_uppercase())
}

// ---- masking

/// `text` with `skip` (inline code and links, from the marks) and what is
/// no prose in the text itself turned into spaces, byte for byte: the
/// result is exactly as long, and every char boundary stays one.
/// Newlines stay, so the checker's sentences still end at them.
pub fn mask(text: &str, skip: &[Range<usize>]) -> String {
    let mut b = text.as_bytes().to_vec();
    for r in skip.iter().cloned().chain(not_prose(text)) {
        let (mut a, mut z) = (r.start.min(text.len()), r.end.min(text.len()));
        while !text.is_char_boundary(a) {
            a -= 1;
        }
        while !text.is_char_boundary(z) {
            z += 1;
        }
        for i in a..z {
            if b[i] != b'\n' {
                b[i] = b' ';
            }
        }
    }
    // Only whole chars were blanked, so this can't fail.
    String::from_utf8(b).unwrap_or_else(|_| " ".repeat(text.len()))
}

/// The stretches of plain `text` that aren't prose: `[[wiki links]]`,
/// `` `code` `` typed but not yet marked, URLs, paths, e-mail addresses
/// and words with digits.
fn not_prose(text: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    // [[wiki links]]
    let mut at = 0;
    while let Some(i) = text[at..].find("[[") {
        let a = at + i;
        match text[a + 2..].find("]]") {
            Some(j) => {
                out.push(a..a + 2 + j + 2);
                at = a + 2 + j + 2;
            }
            None => break,
        }
    }
    // `code`
    let ticks: Vec<usize> = text.match_indices('`').map(|(i, _)| i).collect();
    for p in ticks.chunks_exact(2) {
        out.push(p[0]..p[1] + 1);
    }
    // Whole whitespace-separated tokens: URLs, paths, addresses.
    for (a, tok) in tokens(text) {
        let t = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | ',' | ';' | ':' | '!' | '?'));
        let t = t.trim_end_matches('.');
        let lower = t.to_ascii_lowercase();
        let url = lower.contains("://") || lower.starts_with("www.") || lower.starts_with("mailto:");
        let path = t.starts_with('/') || t.starts_with("~/") || (t.contains('/') && t.contains('.'));
        let email = t
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && host.contains('.') && !host.starts_with('.'));
        // a bare domain: letters, a dot, letters (example.com, main.rs)
        let domain = t.split('.').count() > 1 && t.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-'));
        if url || path || email || domain {
            out.push(a..a + tok.len());
        }
    }
    // Words with digits (or underscores: identifiers).
    for (a, w) in words(text) {
        if w.chars().any(|c| c.is_numeric() || c == '_') {
            out.push(a..a + w.len());
        }
    }
    out
}

/// `(offset, token)` for each run of non-whitespace.
fn tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    runs(text, |c| !c.is_whitespace())
}

/// `(offset, word)` for each run of letters, digits and underscores.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    runs(text, |c| c.is_alphanumeric() || c == '_')
}

fn runs(text: &str, keep: fn(char) -> bool) -> impl Iterator<Item = (usize, &str)> {
    let mut it = text.char_indices().peekable();
    std::iter::from_fn(move || {
        while it.peek().is_some_and(|&(_, c)| !keep(c)) {
            it.next();
        }
        let &(a, _) = it.peek()?;
        let mut z = a;
        while let Some(&(i, c)) = it.peek().filter(|&&(_, c)| keep(c)) {
            z = i + c.len_utf8();
            it.next();
        }
        Some((a, &text[a..z]))
    })
}

// ---- UTF-16 offsets

/// The byte offset of every UTF-16 unit of `s`, plus one for the end: the
/// system checker speaks UTF-16 (é is one unit and two bytes, an emoji two
/// units and four bytes).
pub fn utf16_map(s: &str) -> Vec<usize> {
    let mut m = Vec::with_capacity(s.len() + 1);
    for (i, c) in s.char_indices() {
        for _ in 0..c.len_utf16() {
            m.push(i);
        }
    }
    m.push(s.len());
    m
}

/// A UTF-16 offset into the string `map` was made from, as a byte offset
/// (past the end: the end).
pub fn utf16_to_byte(map: &[usize], u: usize) -> usize {
    map.get(u).copied().unwrap_or_else(|| map.last().copied().unwrap_or(0))
}

// ---- marks while typing

fn wordy(c: char) -> bool {
    c.is_alphanumeric() || c == '\'' || c == '’' || c == '-'
}

/// The marks found for `old` where they are in `new` (the paragraph after
/// an edit), so they stay put until `new` is checked: marks before the
/// changed stretch stay, marks after it move with it, marks it touches
/// go (their word changed).
pub fn carry(old: &str, new: &str, issues: &[(Range<usize>, Kind)]) -> Issues {
    if old == new {
        return issues.to_vec();
    }
    let mut p = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(p) || !new.is_char_boundary(p) {
        p -= 1;
    }
    let room = old.len().min(new.len()) - p;
    let mut s = old.bytes().rev().zip(new.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - s) || !new.is_char_boundary(new.len() - s) {
        s -= 1;
    }
    let (old_end, new_end) = (old.len() - s, new.len() - s);
    // An edit right against a word is an edit of that word.
    let glued_after = old[p..].chars().next().is_some_and(wordy) || new[p..].chars().next().is_some_and(wordy);
    let glued_before = old[..old_end].chars().next_back().is_some_and(wordy) || new[..new_end].chars().next_back().is_some_and(wordy);
    issues
        .iter()
        .filter_map(|(r, k)| {
            if r.end < p || (r.end == p && !glued_after) {
                return Some((r.clone(), *k));
            }
            if r.start > old_end || (r.start == old_end && !glued_before) {
                let (a, z) = (r.start - old_end + new_end, r.end - old_end + new_end);
                return (z <= new.len() && new.is_char_boundary(a) && new.is_char_boundary(z)).then_some((a..z, *k));
            }
            None
        })
        .collect()
}

// ---- the system checker

#[cfg(target_os = "macos")]
mod backend {
    use super::{Issues, Kind, utf16_map, utf16_to_byte};
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSNotFound, NSOrthography, NSRange, NSString, NSTextCheckingType};
    use std::ops::Range;
    use std::sync::{Mutex, OnceLock};

    /// One call at a time: the shared checker is one object.
    static LOCK: Mutex<()> = Mutex::new(());
    /// The app's one spell document: what "Ignore" applies to.
    static TAG: OnceLock<isize> = OnceLock::new();

    /// Runs `f` with the shared checker, in an autorelease pool (calls come
    /// from background threads, which have none of their own).
    fn with<T>(f: impl FnOnce(&NSSpellChecker, isize) -> T) -> T {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        autoreleasepool(|_| {
            let sc = NSSpellChecker::sharedSpellChecker();
            let tag = *TAG.get_or_init(|| {
                // Language per paragraph, by the system's detection.
                if !sc.automaticallyIdentifiesLanguages() {
                    sc.setAutomaticallyIdentifiesLanguages(true);
                }
                NSSpellChecker::uniqueSpellDocumentTag()
            });
            f(&sc, tag)
        })
    }

    /// The languages a paragraph too short for the system to tell is
    /// checked in: a word is marked only if it's wrong in all of them.
    const UNSURE: [&str; 2] = ["en", "nl"];

    pub fn check(masked: &str) -> Issues {
        let map = utf16_map(masked);
        with(|sc, tag| {
            let s = NSString::from_str(masked);
            // No language given: the system detects the paragraph's.
            let mut orth = None;
            let found = spelling_in(sc, tag, &s, &mut orth);
            let told = orth.is_some_and(|o| o.dominantLanguage().to_string() != "und");
            let units = if told {
                found
            } else {
                // A word valid anywhere would pass ("hav" is Danish), so
                // ask each language in turn and keep what all of them mark.
                let mut keep: Option<Vec<(usize, usize)>> = None;
                for lang in UNSURE {
                    let these = spelling_as(sc, tag, &s, &dictionary_for(sc, lang));
                    keep = Some(match keep {
                        None => these,
                        Some(k) => k.into_iter().filter(|r| these.contains(r)).collect(),
                    });
                }
                keep.unwrap_or_default()
            };
            units
                .into_iter()
                .map(|(at, len)| (utf16_to_byte(&map, at), utf16_to_byte(&map, at + len)))
                .filter(|(a, z)| a < z)
                .map(|(a, z)| (a..z, Kind::Spelling))
                .collect()
        })
    }

    /// The misspellings in `s` as UTF-16 (location, length), in the
    /// language the system detects (told back in `told`).
    fn spelling_in(sc: &NSSpellChecker, tag: isize, s: &NSString, told: &mut Option<Retained<NSOrthography>>) -> Vec<(usize, usize)> {
        let found = unsafe {
            sc.checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                s,
                NSRange::new(0, s.length()),
                NSTextCheckingType::Spelling.0,
                None,
                tag,
                Some(told),
                std::ptr::null_mut(),
            )
        };
        (0..found.count())
            .map(|i| found.objectAtIndex(i))
            .filter(|r| r.resultType().contains(NSTextCheckingType::Spelling))
            .map(|r| {
                let nr = r.range();
                (nr.location, nr.length)
            })
            .collect()
    }

    /// The misspellings in `s`, as `spelling_in`, in dictionary `lang`.
    fn spelling_as(sc: &NSSpellChecker, tag: isize, s: &NSString, lang: &NSString) -> Vec<(usize, usize)> {
        let (mut out, mut at, n) = (vec![], 0usize, s.length());
        while at < n {
            let r = unsafe {
                sc.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                    s,
                    at as isize,
                    Some(lang),
                    false,
                    tag,
                    std::ptr::null_mut(),
                )
            };
            if r.location == NSNotFound as usize || r.length == 0 || r.location < at {
                break;
            }
            out.push((r.location, r.length));
            at = r.location + r.length;
        }
        out
    }

    /// The user's own dictionary for language `base` (`en_GB` when that's
    /// the English they use), else the bare code.
    fn dictionary_for(sc: &NSSpellChecker, base: &str) -> Retained<NSString> {
        let mine = sc.userPreferredLanguages();
        (0..mine.count())
            .map(|i| mine.objectAtIndex(i))
            .find(|l| {
                let l = l.to_string();
                l == base || l.starts_with(&format!("{base}_")) || l.starts_with(&format!("{base}-"))
            })
            .unwrap_or_else(|| NSString::from_str(base))
    }

    pub fn guesses(text: &str, range: Range<usize>) -> Vec<String> {
        // bytes to UTF-16 units
        let u = |b: usize| text[..b].encode_utf16().count();
        let (a, z) = (u(range.start), u(range.end));
        with(|sc, tag| {
            let s = NSString::from_str(text);
            // In the paragraph's language; one too short to tell, in the
            // first dictionary the word is wrong in.
            let mut orth = None;
            spelling_in(sc, tag, &s, &mut orth);
            let lang = orth
                .map(|o| o.dominantLanguage().to_string())
                .filter(|l| l != "und")
                .map(|l| dictionary_for(sc, &l))
                .or_else(|| {
                    UNSURE
                        .iter()
                        .map(|l| dictionary_for(sc, l))
                        .find(|d| spelling_as(sc, tag, &s, d).contains(&(a, z - a)))
                });
            let range = NSRange::new(a, z - a);
            let Some(v) = sc.guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &s, lang.as_deref(), tag) else {
                return vec![];
            };
            (0..v.count()).map(|i| v.objectAtIndex(i).to_string()).collect()
        })
    }

    /// For a failing test's message: the language the system detects for
    /// `text` ("und" when it can't tell).
    #[cfg(test)]
    pub fn detected(text: &str) -> String {
        with(|sc, tag| {
            let mut orth = None;
            spelling_in(sc, tag, &NSString::from_str(text), &mut orth);
            orth.map_or_else(|| "none".into(), |o| o.dominantLanguage().to_string())
        })
    }

    pub fn learn(word: &str) {
        with(|sc, _| sc.learnWord(&NSString::from_str(word)))
    }

    pub fn ignore(word: &str) {
        with(|sc, tag| sc.ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), tag))
    }
}

#[cfg(not(target_os = "macos"))]
mod backend {
    use super::Issues;
    use std::ops::Range;
    pub fn check(_: &str) -> Issues {
        vec![]
    }
    pub fn guesses(_: &str, _: Range<usize>) -> Vec<String> {
        vec![]
    }
    pub fn learn(_: &str) {}
    pub fn ignore(_: &str) {}
}

#[cfg(test)]
mod tests {
    use super::{Kind, carry, mask, utf16_map, utf16_to_byte};

    /// The warm-up runs its work once, off the calling thread, and not at
    /// all with "Check spelling" off.
    #[test]
    fn the_warm_up_runs_once_in_the_background_and_only_when_on() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Once};
        let runs = Arc::new(AtomicUsize::new(0));
        let here = std::thread::current().id();
        let work = |runs: &Arc<AtomicUsize>| {
            let runs = runs.clone();
            move || {
                assert_ne!(std::thread::current().id(), here, "not on the calling thread");
                runs.fetch_add(1, Ordering::SeqCst);
            }
        };
        let off = Once::new();
        assert!(super::warm_up_with(&off, false, work(&runs)).is_none(), "off: nothing");
        let once = Once::new();
        super::warm_up_with(&once, true, work(&runs)).expect("a thread").join().unwrap();
        assert!(super::warm_up_with(&once, true, work(&runs)).is_none(), "only once");
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    fn kept(m: &str, s: &str, word: &str) -> bool {
        let i = s.find(word).unwrap();
        &m[i..i + word.len()] == word
    }

    #[test]
    fn masking_blanks_code_links_and_urls_and_keeps_every_offset() {
        let s = "Zie https://example.com/x en [[Mijn notitie]], `cdoe`, main.rs, jan@voorbeeld.nl, mp3 en v2x. Teh éénhoorn 😀 end\nnext";
        // inline code from the marks
        let code = s.find("cdoe").unwrap() - 1..s.find("cdoe").unwrap() + 5;
        let m = mask(s, &[code]);
        assert_eq!(m.len(), s.len());
        for (i, c) in s.char_indices() {
            assert!(m.is_char_boundary(i), "boundary at {i} ({c:?})");
        }
        for gone in ["https", "example", "Mijn", "notitie", "cdoe", "main", "voorbeeld", "jan", "mp3", "v2x"] {
            assert!(!m.contains(gone), "{gone} still in {m:?}");
        }
        for word in ["Zie", "en", "Teh", "éénhoorn", "😀", "end", "next"] {
            assert!(kept(&m, s, word), "{word} lost in {m:?}");
        }
        assert_eq!(m.matches('\n').count(), 1);
    }

    #[test]
    fn masking_blanks_given_ranges_over_accents_whole() {
        let s = "café crème";
        // a range ending inside é is widened to the whole char
        let m = mask(s, &[0..4]);
        assert_eq!(m.len(), s.len());
        assert_eq!(&m[..5], "     ");
        assert!(m.ends_with("crème"));
    }

    #[test]
    fn utf16_offsets_become_byte_offsets_with_accents_and_emoji() {
        let s = "ë😀a é";
        let m = utf16_map(s);
        // ë: 1 unit, 2 bytes; 😀: 2 units, 4 bytes; a; space; é
        assert_eq!(m, vec![0, 2, 2, 6, 7, 8, 10]);
        assert_eq!(utf16_to_byte(&m, 3), 6); // "a"
        assert_eq!(utf16_to_byte(&m, 5), 8); // "é"
        assert_eq!(utf16_to_byte(&m, 6), 10); // the end
        assert_eq!(utf16_to_byte(&m, 99), 10);
    }

    #[test]
    fn marks_follow_an_insertion_before_them() {
        let old = "I hav a bike";
        let issues = vec![(2..5, Kind::Spelling)];
        // a word typed before it: the mark moves with its word
        let new = "Now I hav a bike";
        assert_eq!(carry(old, new, &issues), vec![(6..9, Kind::Spelling)]);
        // an accented one: bytes, not chars
        let new = "Één I hav a bike";
        assert_eq!(carry(old, new, &issues), vec![(4 + 2 + 2..4 + 2 + 5, Kind::Spelling)]);
        // typed after it, away from the word: it stays
        assert_eq!(carry(old, "I hav a bike!", &issues), issues);
        // typed into the word: it goes until checked again
        assert!(carry(old, "I have a bike", &issues).is_empty());
    }

    /// The real system checker: English and Dutch are each recognised.
    /// It's macOS's shared service, which can answer late or empty under a
    /// loaded full run: a few tries, and it fails only if every one does.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_checker_knows_english_and_dutch() {
        fn once() -> Result<(), String> {
            let at = |s: &str| super::check(&mask(s, &[])).into_iter().map(|(r, _)| s[r].to_string()).collect::<Vec<_>>();
            // On a failure, the language the system detected too: a wrong
            // language and a checker that answered empty look the same.
            let lang = |s: &str| super::backend::detected(s);
            let want = |s: &str, want: &[&str], what: &str| {
                let got = at(s);
                if got == want { Ok(()) } else { Err(format!("{what}: {got:?}, not {want:?} (detected {:?})", lang(s))) }
            };
            want("Ik heb een fiets", &[], "Dutch, right")?;
            want("I have a bike", &[], "English, right")?;
            want("Ik heb een feits", &["feits"], "Dutch, a slip")?;
            want("I hav a bike", &["hav"], "English, a slip")?;
            let s = "I hav a bike";
            if super::check(s) != vec![(2..5, Kind::Spelling)] {
                return Err(format!("unmasked: {:?} (detected {:?})", super::check(s), lang(s)));
            }
            let g = super::guesses(s, 2..5);
            if !g.iter().any(|g| g == "have") {
                return Err(format!("English guesses: {g:?} (detected {:?})", lang(s)));
            }
            let s = "Ik heb een feits";
            let g = super::guesses(s, 11..16);
            if !g.iter().any(|g| g == "fiets") {
                return Err(format!("Dutch guesses: {g:?} (detected {:?})", lang(s)));
            }
            Ok(())
        }
        let mut tries = Vec::new();
        for _ in 0..4 {
            match once() {
                Ok(()) => return,
                Err(e) => tries.push(e),
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        // Every try's reason: the same one each time, or a different one.
        panic!("the system checker, four tries:\n{}", tries.join("\n"));
    }
}

