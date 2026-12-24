//! The note → HTML page for PDF (export-pdf.md): nothing from the note
//! becomes markup, and the page can reach nothing.

use super::*;
use crate::format::markdown::from_markdown;
use crate::{Document, RichText};

fn doc(title: &str, md: &str) -> Document {
    Document { title: RichText::plain(title), blocks: from_markdown(md), ..Document::default() }
}

fn page(d: &Document) -> String {
    to_html(d, &HtmlOptions { here: "Note.pdf", note_href: &|l| Some(format!("{}.pdf", l.note)), picture: &|_| None })
}

const TAGS: &[&str] = &[
    "!DOCTYPE", "html", "head", "meta", "title", "style", "body", "h1", "h2", "h3", "h4", "h5", "h6", "p", "ul", "ol",
    "li", "blockquote", "div", "pre", "code", "span", "b", "i", "u", "s", "a", "table", "thead", "tbody", "tr", "th",
    "td", "figure", "img", "hr",
];

/// Every tag on the page is one this writer makes, with only its own
/// attributes, and every href and src is one the page may have. Escaped
/// note text has no `<` or `>`, so this sees only real tags.
fn only_own_markup(html: &str) {
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        let end = rest[at..].find('>').expect("an unclosed tag") + at;
        let tag = &rest[at + 1..end];
        rest = &rest[end + 1..];
        let tag = tag.strip_prefix('/').unwrap_or(tag);
        let name = tag.split_whitespace().next().unwrap_or("");
        assert!(TAGS.contains(&name), "a tag not of ours: <{tag}>");
        // name="value" pairs; values never hold a raw `"`.
        let mut attrs = tag[name.len()..].trim();
        if name == "!DOCTYPE" {
            continue;
        }
        while !attrs.is_empty() {
            let (k, v) = attrs.split_once("=\"").unwrap_or_else(|| panic!("not name=\"value\": <{tag}>"));
            let close = v.find('"').unwrap();
            let (k, v) = (k.trim(), &v[..close]);
            attrs = v.len().checked_add(close + 1).map(|_| attrs[k.len() + 2 + close + 1..].trim()).unwrap();
            match k {
                "href" => assert!(
                    v.starts_with("http://") || v.starts_with("https://") || v.starts_with("mailto:") || v.starts_with('#')
                        || !v.split('#').next().unwrap().contains(':'),
                    "an href that reaches out: {v}"
                ),
                "src" => assert!(v.starts_with("data:image/"), "a src that isn't a data picture: {v}"),
                "style" => assert!(
                    v.starts_with("color:#") || v.starts_with("text-align:") || v.starts_with("width:"),
                    "a style of the note's: {v}"
                ),
                "decoding" => assert_eq!(v, "sync", "decoding={v}"),
                "alt" | "id" | "class" | "http-equiv" | "content" | "charset" => {}
                _ => panic!("an attribute not of ours: {k} in <{tag}>"),
            }
            let lower = v.to_ascii_lowercase();
            assert!(!lower.contains("javascript:") && !lower.contains("file:"), "{k}={v}");
        }
    }
}

#[test]
fn a_hostile_note_makes_no_markup_of_its_own() {
    let md = concat!(
        "\"><img src=x onerror=alert(1)> and <script>alert(2)</script>\n\n",
        "<iframe src=\"http://127.0.0.1/x\"></iframe>\n\n",
        "[one](javascript:alert(1)) [two](JAVASCRIPT:alert(1)) [three](data:text/html,<script>x</script>) ",
        "[four](file:///etc/passwd) [five](vbscript:x) [six]( javascript:x)\n\n",
        "![\" onerror=\"alert(3)](x.png)\n\n",
        "```\"><script>alert(4)</script>\n</code></pre><script>alert(5)</script>\n```\n\n",
        "| <b onclick=x>h</b> | ' \" & |\n|---|---|\n| <img src=x> | [[\"><script>|x</script>]] |\n",
    );
    let html = page(&doc("<script>alert(0)</script>\"'&", md));
    only_own_markup(&html);
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("&lt;script&gt;alert(0)&lt;/script&gt;&quot;&#39;&amp;"), "the title is kept, as text");
    assert!(html.contains("onerror=alert(1)&gt;"), "the text is kept, as text");
}

#[test]
fn the_policy_comes_first_and_allows_nothing_outside() {
    let html = page(&doc("Title words", "Body words"));
    let csp = html.find("Content-Security-Policy").expect("a CSP");
    let head = html.find("<head>").unwrap();
    assert!(head < csp, "inside the head");
    assert!(csp < html.find("<meta charset").unwrap(), "before the charset");
    assert!(csp < html.find("<title>").unwrap(), "before the title");
    assert!(csp < html.find("Title words").unwrap() && csp < html.find("Body words").unwrap(), "before the note");
    for d in ["default-src 'none'", "img-src data:", "base-uri 'none'", "form-action 'none'"] {
        assert!(CSP.contains(d), "{d}");
    }
    assert!(!CSP.contains("script-src") && !CSP.contains("connect-src"), "nothing else allowed back in");
}

#[test]
fn only_web_and_mail_addresses_are_links() {
    for ok in ["https://example.com/a?b=c&d", "http://x.org", "HTTPS://X.ORG", "mailto:a@b.c"] {
        assert_eq!(safe_web_href(ok), Some(ok), "{ok}");
    }
    for no in [
        "javascript:alert(1)", "JaVaScRiPt:x", " javascript:x", " https://example.com", "https://example.com ", "java\tscript:x", "data:text/html,x", "file:///etc",
        "vbscript:x", "https:x", "//evil.example", "rel/path.pdf", "", "http://a b",
    ] {
        assert_eq!(safe_web_href(no), None, "{no:?}");
    }
    let html = page(&doc("", "[a](https://example.com/?q=1&r=\"2\")"));
    assert!(html.contains("<a href=\"https://example.com/?q=1&amp;r=&quot;2&quot;\">a</a>"), "{html}");
}

#[test]
fn note_links_go_where_the_export_says_or_stay_text() {
    let d = doc("", "See [[other|Other]], [[gone|Gone]], [[evil|Evil]], [[abs|Abs]] and [[#^ab12cd|here]].\n\nTarget ^ab12cd");
    let html = to_html(
        &d,
        &HtmlOptions {
            here: "Note.pdf",
            note_href: &|l| match l.note.as_str() {
                "other" => Some("Sub/Other.pdf".into()),
                "evil" => Some("javascript:alert(1)".into()),
                "abs" => Some("/etc/passwd".into()),
                _ => None,
            },
            picture: &|_| None,
        },
    );
    only_own_markup(&html);
    assert!(html.contains("<a href=\"Sub/Other.pdf\">Other</a>"), "{html}");
    assert!(html.contains("Gone") && !html.contains("Gone</a>"), "outside the export: text");
    assert!(!html.contains("Evil</a>") && !html.contains("Abs</a>"), "an unsafe href from the caller: text");
    assert!(html.contains("<a href=\"#a-ab12cd\">here</a>"), "{html}");
    assert!(html.contains("<p id=\"a-ab12cd\">Target</p>"), "{html}");
}

#[test]
fn pictures_are_data_or_named_never_fetched() {
    let d = doc("", "![dot](dot.png)\n\n![web](https://example.com/p.png)\n\n![bad](bad.png)\n\n![](gone.png)");
    let asked = std::cell::RefCell::new(Vec::new());
    let html = to_html(
        &d,
        &HtmlOptions {
            here: "Note.pdf",
            note_href: &|_| None,
            picture: &|src| {
                asked.borrow_mut().push(src.to_string());
                match src {
                    "dot.png" => Some("data:image/png;base64,AAAA".into()),
                    "bad.png" => Some("file:///etc/passwd".into()),
                    _ => None,
                }
            },
        },
    );
    only_own_markup(&html);
    // Decoded before it's drawn: a print taken while a large photo is
    // still decoding leaves it out (export-pdf.md step 5).
    assert!(html.contains("<img src=\"data:image/png;base64,AAAA\" alt=\"dot\" decoding=\"sync\">"), "{html}");
    assert!(html.contains("[web] <a href=\"https://example.com/p.png\">https://example.com/p.png</a>"), "{html}");
    assert!(html.contains("[bad]") && html.contains("[Picture]"), "{html}");
    assert_eq!(html.matches("<img").count(), 1);
}

#[cfg(feature = "highlight")]
#[test]
fn code_keeps_its_colours() {
    let html = page(&doc("", "```rust\nfn main() { let s = \"<x>\"; }\n```"));
    assert!(html.contains("<pre><code><span style=\"color:#"), "{html}");
    assert!(html.contains("&lt;x&gt;"), "{html}");
    assert!(html.matches("<span style=\"color:#").count() > 2, "more than one colour");
}

#[test]
fn lists_nest_and_tables_have_their_header() {
    let html = page(&doc("", "- a\n  - b\n- c\n\n1. one\n\n- [x] done\n\n| H1 | H2 |\n|:--|--:|\n| x | y |"));
    assert!(html.contains("<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul><ol><li>one</li></ol>"), "{html}");
    assert!(html.contains("<ul class=\"todo\"><li>\u{2611} done</li></ul>"), "{html}");
    assert!(html.contains("<thead><tr><th>H1</th><th style=\"text-align:right\">H2</th></tr></thead>"), "{html}");
    assert!(html.contains("<tbody><tr><td>x</td><td style=\"text-align:right\">y</td></tr></tbody>"), "{html}");
}

#[test]
fn a_link_to_another_note_stays_inside_the_export() {
    let ok = |h: &str, here: &str| safe_export_href(h, here);
    assert!(ok("Other.pdf", "Note.pdf"));
    assert!(ok("Sub/Other.pdf#a-ab12cd", "Note.pdf"));
    assert!(ok("../Other.pdf", "Sub/Note.pdf"), "up to a sibling of its folder");
    assert!(ok("../../A/B.pdf", "X/Y/Note.pdf"));
    for (h, here) in [
        ("../Other.pdf", "Note.pdf"),
        ("../../Other.pdf", "Sub/Note.pdf"),
        ("Sub/../../Other.pdf", "Sub/Note.pdf"),
        ("%2e%2e/Other.pdf", "Sub/Note.pdf"),
        ("%2E%2E/Other.pdf", "Sub/Note.pdf"),
        ("..%2fOther.pdf", "Sub/Note.pdf"),
        ("./Other.pdf", "Note.pdf"),
        ("Sub//Other.pdf", "Note.pdf"),
        ("..", "Sub/Note.pdf"),
        ("../", "Sub/Note.pdf"),
        ("/etc/passwd", "Note.pdf"),
        ("..\\Other.pdf", "Sub/Note.pdf"),
        ("file:Other.pdf", "Note.pdf"),
        ("#a-x", "Note.pdf"),
    ] {
        assert!(!ok(h, here), "{h} from {here}");
    }
    // And on the page: the link is text.
    let d = doc("", "[[up|Up]] and [[in|In]]");
    let html = to_html(
        &d,
        &HtmlOptions {
            here: "Sub/Note.pdf",
            note_href: &|l| Some(if l.note == "up" { "../../Out.pdf".into() } else { "../In.pdf".into() }),
            picture: &|_| None,
        },
    );
    assert!(html.contains("<a href=\"../In.pdf\">In</a>") && !html.contains("Up</a>"), "{html}");
}

#[test]
fn a_drawing_comes_drawn_not_as_svg() {
    let d = doc("", "![a](a.svg)\n\n![b](b.png)");
    let html = to_html(
        &d,
        &HtmlOptions {
            here: "Note.pdf",
            note_href: &|_| None,
            picture: &|src| Some(if src == "a.svg" { "data:image/svg+xml;base64,PHN2Zy8+".into() } else { "data:image/png;base64,AAAA".into() }),
        },
    );
    assert!(!html.contains("svg+xml") && html.contains("[a]"), "{html}");
    assert_eq!(html.matches("<img").count(), 1);
}

#[test]
fn only_raster_data_pictures_are_taken() {
    for ok in ["data:image/png;base64,AAAA", "data:image/jpeg;base64,AA", "data:image/gif,AA", "data:image/webp;base64,AA"] {
        assert!(is_data_picture(ok), "{ok}");
    }
    for no in [
        "data:image/svg+xml;base64,PHN2Zy8+", "data:image/svg+xml,<svg/>", "data:image/pngx;base64,AA",
        "data:image/png;charset=x,AA", "data:text/html;base64,AA", "data:image/png;base64,A A", "https://x/p.png",
    ] {
        assert!(!is_data_picture(no), "{no}");
    }
}

#[test]
fn a_repeated_heading_gets_its_own_id_and_links_go_to_the_first() {
    let html = page(&doc("", "## Notes\n\ntext\n\n## Notes\n\n## notes\n\n[[#Notes|back]]"));
    assert!(html.contains("<h2 id=\"h-notes\">Notes</h2>"), "{html}");
    assert!(html.contains("<h2 id=\"h-notes-2\">Notes</h2>") && html.contains("<h2 id=\"h-notes-3\">notes</h2>"), "{html}");
    assert!(html.contains("<a href=\"#h-notes\">back</a>"), "{html}");
}

/// A picture taller than a page is scaled to fit one page, its shape
/// kept, never cut across two (export-pdf.md step 5, seen on the
/// every-kind note). The page is one point per CSS pixel; 640 fits A4's
/// 729 and Letter's 679 points of content (`vh` isn't one page in print).
#[test]
fn a_picture_never_runs_past_one_page() {
    let html = page(&doc("Pictures", "Words."));
    let img = html.split("img{").nth(1).and_then(|r| r.split('}').next()).expect("a picture rule");
    for rule in ["max-width:100%", "max-height:640px", "object-fit:contain", "break-inside:avoid"] {
        assert!(img.contains(rule), "img{{{img}}} lacks {rule}");
    }
}

/// A long table's header is asked to repeat on each page it runs onto
/// (export-pdf.md step 5). WebKit's print doesn't do it yet (WebKit bug
/// 17205): the header prints on the first page only, so no PDF test.
#[test]
fn a_table_header_is_asked_to_repeat_on_each_page() {
    let html = page(&doc("Table", "| H |\n|---|\n| x |"));
    let thead = html.split("thead{").nth(1).and_then(|r| r.split('}').next()).expect("a header rule");
    assert!(thead.contains("display:table-header-group"), "thead{{{thead}}}");
}

/// Fills (code, callouts, a table's header) print: WebKit leaves
/// backgrounds out of a print unless the page asks.
#[test]
fn fills_are_printed() {
    let html = page(&doc("Fills", "Words."));
    assert!(html.contains("*{-webkit-print-color-adjust:exact;print-color-adjust:exact}"), "fills left out of the print");
}
