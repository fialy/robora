//! Web addresses written out in a text.

use super::web_addresses;
use crate::RichText;

fn found(text: &str) -> Vec<String> {
    let t = RichText::plain(text);
    web_addresses(&t).into_iter().map(|r| t.text[r].to_string()).collect()
}

#[test]
fn addresses_in_a_text() {
    assert_eq!(found("See https://example.com and http://a.nl/b?c=d#e today"), ["https://example.com", "http://a.nl/b?c=d#e"]);
    assert_eq!(found("https://example.com"), ["https://example.com"]);
    assert_eq!(found("HTTPS://Example.com/A"), ["HTTPS://Example.com/A"]);
    assert_eq!(found("one\nhttps://a.b\ttwo"), ["https://a.b"]);
    assert_eq!(found("http://localhost:8080/x"), ["http://localhost:8080/x"]);
    // One in another, as web archives have them, is one address.
    assert_eq!(found("https://archive.example/1/https://a.b/c."), ["https://archive.example/1/https://a.b/c"]);
    // Letters of other alphabets around it and in it.
    assert_eq!(found("zie\u{a0}https://b\u{fc}cher.example/\u{e9}t\u{e9}\u{3000}ok"), ["https://b\u{fc}cher.example/\u{e9}t\u{e9}"]);
}

#[test]
fn closing_punctuation_is_not_part_of_it() {
    for after in [".", ",", ";", ":", "!", "?", "...", "\u{2026}", "\"", "'", "\u{201d}", "\u{2019}", "\u{bb}", ")", "]", "}", ").", ")\u{201d},", "**", ">"] {
        assert_eq!(found(&format!("(see https://a.b/c{after} More")), ["https://a.b/c"], "{after}");
    }
    // A bracket of its own stays.
    assert_eq!(found("https://en.wikipedia.org/wiki/Rust_(film)."), ["https://en.wikipedia.org/wiki/Rust_(film)"]);
    assert_eq!(found("(https://en.wikipedia.org/wiki/Rust_(film))"), ["https://en.wikipedia.org/wiki/Rust_(film)"]);
    assert_eq!(found("https://a.b/c/ and https://a.b/?q=x&y=1"), ["https://a.b/c/", "https://a.b/?q=x&y=1"]);
    assert_eq!(found("[words](https://a.b/c)"), ["https://a.b/c"]);
}

#[test]
fn only_whole_web_addresses() {
    for text in ["https://", "https:// a", "https://.", "https:///x", "http://)", "://a.b", "ftp://a.b", "file:///etc/hosts", "javascript://a.b", "xhttps://a.b", "1http://a.b", "www.example.com", "example.com", "mailto:a@b.c", "https:/a.b"] {
        assert_eq!(found(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn not_in_code_nor_in_a_link() {
    let text = "a https://a.b/c d https://e.f g";
    let mut t = RichText::plain(text);
    t.update_marks(2..15, |m| m.code = true);
    assert_eq!(web_addresses(&t), [18..29]);
    t.update_marks(18..29, |m| m.link = Some("https://other.example".into()));
    assert!(web_addresses(&t).is_empty());
    // Partly a link: nothing next to it either.
    let mut t = RichText::plain("https://a.b/c/d");
    t.update_marks(12..13, |m| m.link = Some("note:x".into()));
    assert!(web_addresses(&t).is_empty());
    // Bold or not, it's one address.
    let mut t = RichText::plain("https://a.b/c/d");
    t.update_marks(8..11, |m| m.bold = true);
    assert_eq!(web_addresses(&t), [0..15]);
}

/// Every end is a char's edge and they're in order, whatever the text.
#[test]
fn ranges_are_whole_characters() {
    for text in ["\u{1f600}https://\u{1f600}.b\u{2026}\u{1f600}", "\u{201c}https://a.b\u{201d}\u{201c}https://c.d\u{201d}", "https://a.bhttps://c.d"] {
        let t = RichText::plain(text);
        let r = web_addresses(&t);
        assert!(r.iter().all(|r| t.text.get(r.clone()).is_some()), "{text}: {r:?}");
        assert!(r.windows(2).all(|w| w[0].end <= w[1].start), "{text}: {r:?}");
    }
    assert_eq!(found("\u{201c}https://a.b\u{201d}\u{201c}https://c.d\u{201d}"), ["https://a.b", "https://c.d"]);
}

/// A character that turns the text around can't hide where it goes.
#[test]
fn an_invisible_character_ends_it() {
    assert_eq!(found("https://a.b/\u{202e}moc.elgoog"), ["https://a.b/"]);
    assert_eq!(found("https://a.b\u{200b}c"), ["https://a.b"]);
}

/// Long rows of brackets and half addresses, as a pasted text could have.
/// (Before each part was looked at only once, this took seconds.)
#[test]
fn long_texts_that_ask_for_much_work() {
    let n = 50_000;
    let cases = [
        ("closing brackets", format!("https://a{}", ")".repeat(n)), 1),
        ("own brackets", format!("https://a{}{}", "(".repeat(n), ")".repeat(n)), 1),
        ("no host", "https://.".repeat(n / 9), 0),
        ("many addresses", "https://a.b ".repeat(n / 12), n / 12),
    ];
    for (name, text, count) in cases {
        let t = RichText::plain(text);
        let r = web_addresses(&t);
        assert_eq!(r.len(), count, "{name}");
        let first = match name {
            "own brackets" => t.text.len(),
            "many addresses" => 11,
            _ => 9,
        };
        assert!(r.first().is_none_or(|r| *r == (0..first)), "{name}: {:?}", r.first());
    }
    // In code, each one starting anew; and one in each of many runs.
    let mut t = RichText::plain("https://a.".repeat(n / 10));
    t.update_marks(0..t.text.len(), |m| m.code = true);
    let mut runs = RichText::plain("https://a.b ".repeat(n / 12));
    for i in 0..n / 12 {
        runs.update_marks(i * 12..i * 12 + 3, |m| m.bold = true);
    }
    for (name, t, count) in [("in code", t, 0), ("many runs", runs, n / 12)] {
        assert_eq!(web_addresses(&t).len(), count, "{name}");
    }
}
