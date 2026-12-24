//! Which new link targets a save keeps (link-schemes.md part 4).

use super::{MAX_SAVED_TARGET, SaveCheck, link_targets, save_check, unlink};
use crate::block::{Block, BlockId, BlockKind, Table, TableCell};
use crate::text::{Marks, RichText};

#[test]
fn the_four_plainly_dangerous_schemes_are_refused_in_any_case() {
    for t in ["javascript:alert(1)", "JaVaScRiPt:alert(1)", "  javascript:x", "vbscript:msgbox", "VBScript:x", "data:text/html,<b>x</b>", "DATA:x"] {
        assert_eq!(save_check(t), SaveCheck::Refuse, "{t}");
    }
}

#[test]
fn a_file_url_is_only_an_attachment_to_check() {
    assert_eq!(save_check("file:///Users/x/a.pdf"), SaveCheck::FileUrl("/Users/x/a.pdf".into()));
    assert_eq!(save_check(" FILE:///a%20b.pdf"), SaveCheck::FileUrl("/a b.pdf".into()));
    assert_eq!(save_check("file:/one-slash"), SaveCheck::Refuse);
    assert_eq!(save_check("file:///bad%zz"), SaveCheck::Refuse);
}

#[test]
fn everything_else_is_kept_even_what_a_click_refuses() {
    let long = format!("https://example.com/?q={}", "a".repeat(3000));
    for t in ["https://example.com", "mailto:a@b.c", "tel:+1", "note:abc", "#Heading", "zotero://select/x", "obsidian://open", "app:x", "example.com", "a.pdf", "", long.as_str()] {
        assert_eq!(save_check(t), SaveCheck::Keep, "{t}");
    }
}

#[test]
fn only_a_target_over_64_kb_is_too_long() {
    let at = format!("https://e.com/{}", "a".repeat(MAX_SAVED_TARGET - 14));
    assert_eq!(at.len(), MAX_SAVED_TARGET);
    assert_eq!(save_check(&at), SaveCheck::Keep);
    assert_eq!(save_check(&format!("{at}a")), SaveCheck::Refuse);
}

fn linked(words: &str, target: &str) -> RichText {
    let mut t = RichText::plain("see ");
    t.push(words, Marks { link: Some(target.into()), ..Marks::default() });
    t.push(" now", Marks::default());
    t
}

#[test]
fn unlinking_keeps_the_words_in_blocks_children_and_table_cells() {
    let mut top = Block::new(BlockId(1), BlockKind::Text);
    top.text = linked("bad", "javascript:x");
    let mut child = Block::new(BlockId(2), BlockKind::Text);
    child.text = linked("good", "https://e.com");
    top.children.push(child);
    let mut table = Table::empty(1, 1);
    table.rows[0][0] = TableCell::new(linked("cell", "data:x"));
    let t = Block::new(BlockId(3), BlockKind::Table(table));
    let mut blocks = vec![top, t];
    let gone = unlink(&mut blocks, &|t| t.starts_with("javascript:") || t.starts_with("data:"));
    assert_eq!(gone, ["javascript:x", "data:x"]);
    assert_eq!(blocks[0].text.text, "see bad now");
    assert_eq!(blocks[0].text, RichText::plain("see bad now"), "one plain run again");
    assert_eq!(blocks[0].children[0].text, linked("good", "https://e.com"), "a kept link is untouched");
    let BlockKind::Table(t) = &blocks[1].kind else { panic!() };
    assert_eq!(t.rows[0][0].text, RichText::plain("see cell now"));
    assert_eq!(link_targets(&blocks).len(), 1);
}

/// URL parsers (browsers, WebKit) drop tab, LF and CR anywhere in a URL
/// and strip leading and trailing C0 controls and spaces, so these all
/// open as script elsewhere: the scheme is read as they would read it.
#[test]
fn a_scheme_split_or_led_by_control_characters_is_still_refused() {
    for t in ["java\tscript:alert(1)", "java\nscript:alert(1)", "JAVA\nSCRIPT:x", "\u{1}javascript:x", "javascript\r:x", "JAVASCRIPT:x", " \u{1f}\tvb\nscript:x", "da\tta:text/html,x"] {
        assert_eq!(save_check(t), SaveCheck::Refuse, "{t:?}");
    }
    assert_eq!(save_check("fi\tle:///a.pdf"), SaveCheck::FileUrl("/a.pdf".into()));
    // Words with a tab in them, no scheme: kept.
    assert_eq!(save_check("a\tb"), SaveCheck::Keep);
}
