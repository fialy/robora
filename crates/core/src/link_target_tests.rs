//! Which link targets open, and how (link-schemes.md).

use super::{MAX_TARGET, Target, safe_target, target};

#[test]
fn web_mail_and_phone_open_in_any_case() {
    for t in ["https://example.com/a", "HTTPS://EXAMPLE.COM", "http://example.org", "HtTp://x.y", "mailto:a@example.com", "MAILTO:a@example.com", "tel:+15550100", "TEL:+15550100", "  https://example.com  "] {
        assert_eq!(target(t), Target::System, "{t}");
        assert!(safe_target(t), "{t}");
    }
}

#[test]
fn note_links_and_a_bare_hash_open_as_note_links() {
    assert_eq!(target("note:abc-123"), Target::Note("abc-123".into()));
    assert_eq!(target("NOTE:abc-123#^blk1"), Target::Note("abc-123#^blk1".into()));
    assert_eq!(target("note:abc#Far heading"), Target::Note("abc#Far heading".into()));
    // In the same note.
    assert_eq!(target("#Heading"), Target::Note("#Heading".into()));
    assert_eq!(target("#^blk1"), Target::Note("#^blk1".into()));
    assert!(safe_target("#Heading") && safe_target("note:x"));
}

#[test]
fn other_schemes_are_refused_whatever_their_case() {
    for t in ["javascript:alert(1)", "JaVaScRiPt:alert(1)", "vbscript:x", "data:text/html,<b>x</b>", "foo:bar", "app:x", "obsidian://open?vault=v", "zotero://select/x", "x-devonthink-item://1", "robora://pack/abc", "ftp://example.com/x", " javascript:alert(1)"] {
        assert_eq!(target(t), Target::Refused, "{t}");
        assert!(!safe_target(t), "{t}");
    }
}

#[test]
fn a_file_url_is_only_a_path_to_check() {
    assert_eq!(target("file:///Users/x/files/report.pdf"), Target::FileUrl("/Users/x/files/report.pdf".into()));
    assert_eq!(target("FILE://localhost/a/My%20Report.pdf"), Target::FileUrl("/a/My Report.pdf".into()));
    assert_eq!(target(" file:///Applications/Calculator.app"), Target::FileUrl("/Applications/Calculator.app".into()));
    // Not a local path: refused.
    assert_eq!(target("file://server/share/x.pdf"), Target::Refused);
    assert_eq!(target("file:x.pdf"), Target::Refused);
    assert!(!safe_target("file:///Applications/Calculator.app"));
}

#[test]
fn a_bare_name_is_only_a_name_to_look_for() {
    assert_eq!(target("report.pdf"), Target::File("report.pdf".into()));
    // A dotted target is never guessed into a web address.
    assert_eq!(target("example.com"), Target::File("example.com".into()));
    assert!(!safe_target("example.com"));
    for t in ["../x.pdf", "a/b.pdf", "/etc/hosts", "..", ".hidden", "a\\b"] {
        assert_eq!(target(t), Target::Refused, "{t}");
    }
}

#[test]
fn a_control_character_anywhere_is_refused() {
    for t in ["https://a.example/\nx", "https://a.example/\tx", "http://a\u{0}b", "mailto:a@example.com\u{7f}", "note:x\u{1b}"] {
        assert_eq!(target(t), Target::Refused, "{t:?}");
    }
}

#[test]
fn an_empty_target_does_nothing_and_a_long_one_is_refused() {
    assert_eq!(target(""), Target::Nothing);
    assert_eq!(target("   "), Target::Nothing);
    let long = format!("https://example.com/{}", "a".repeat(MAX_TARGET + 1 - "https://example.com/".len()));
    assert_eq!(long.len(), MAX_TARGET + 1);
    assert_eq!(target(&long), Target::Refused);
    assert_eq!(target(&long[..MAX_TARGET]), Target::System);
}
