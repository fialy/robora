//! The Markdown reader and writer against each other: reading what the
//! writer wrote gives the same blocks back.

use learning_skills_core::format::markdown::{from_markdown, to_markdown};
use learning_skills_core::{Block, BlockKind, Document, Marks, RichText};

const FIXTURE: &str = include_str!("fixtures/all-markdown.md");

fn doc(blocks: Vec<Block>) -> Document {
    Document { blocks, ..Document::default() }
}

/// What the round trip must keep: kind, depth, text and marks. Not a
/// picture's width: the writer writes `![alt](src)`, which has none, so a
/// `![[name.png|300]]` comes back at its natural size.
fn shape(blocks: &[Block]) -> Vec<(BlockKind, u8, String, Vec<(String, Marks)>)> {
    blocks
        .iter()
        .map(|b| {
            let runs = b.text.spans().map(|(r, m)| (b.text.text[r].to_string(), m.clone())).collect();
            let kind = match &b.kind {
                BlockKind::Image { src, alt, .. } => BlockKind::Image { src: src.clone(), alt: alt.clone(), width: None },
                k => k.clone(),
            };
            (kind, b.depth, b.text.text.clone(), runs)
        })
        .collect()
}

fn find<'a>(blocks: &'a [Block], needle: &str) -> &'a Block {
    blocks
        .iter()
        .find(|b| b.text.text.contains(needle))
        .unwrap_or_else(|| panic!("no block contains {needle:?}"))
}

/// The marks on the first occurrence of `piece` in `rt` (it must lie in
/// one run).
fn marks_of(rt: &RichText, piece: &str) -> Marks {
    let at = rt.text.find(piece).unwrap_or_else(|| panic!("{piece:?} not in {:?}", rt.text));
    rt.spans()
        .find(|(r, _)| r.start <= at && at + piece.len() <= r.end)
        .map(|(_, m)| m.clone())
        .unwrap_or_else(|| panic!("{piece:?} spans runs in {:?}", rt.text))
}

#[test]
fn fixture_round_trips() {
    let first = from_markdown(FIXTURE);
    let written = to_markdown(&doc(first.clone()));
    let second = from_markdown(&written);
    let (a, b) = (shape(&first), shape(&second));
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(x, y, "block {i} differs; written:\n{written}");
    }
    assert_eq!(a.len(), b.len(), "block count differs; written:\n{written}");
    // And writing again changes nothing.
    assert_eq!(to_markdown(&doc(second)), written);
}

#[test]
fn fixture_reads_as_expected() {
    let b = from_markdown(FIXTURE);
    let p = find(&b, "A paragraph with");
    assert!(marks_of(&p.text, "bold").bold);
    assert!(marks_of(&p.text, "italic").italic);
    assert!(marks_of(&p.text, "strike").strike);
    assert!(marks_of(&p.text, "code").code);
    let bi = marks_of(&p.text, "bold\nitalic");
    assert!(bi.bold && bi.italic);
    let inner = marks_of(&p.text, "inside");
    assert!(inner.bold && !inner.italic);
    // Inside the link: the link mark, with bold and code nested in it.
    let link = Some("https://example.com/a_b".to_string());
    let lbold = p.text.spans().find(|(r, m)| m.bold && m.link.is_some() && &p.text.text[r.clone()] == "bold").map(|(_, m)| m.clone());
    assert_eq!(lbold.map(|m| m.link), Some(link.clone()));
    let lcode = p.text.spans().find(|(r, m)| m.code && &p.text.text[r.clone()] == "code" && m.link.is_some());
    assert!(lcode.is_some(), "code inside the link");

    // Line breaks are kept (Obsidian's way), in paragraphs and items.
    let wrapped = find(&b, "hard-wrapped");
    assert_eq!(wrapped.text.text, "This paragraph is hard-wrapped\nacross three lines in the source\nand keeps its three lines.");
    let hard = find(&b, "A hard break");
    assert_eq!(hard.text.text, "A hard break ends this line\nand this one starts the next.");
    let item = find(&b, "a done todo");
    assert_eq!(item.kind, BlockKind::Todo { done: true });
    assert_eq!(item.text.text, "a done todo\nthat wraps onto a second line");

    let esc = find(&b, "Escapes:");
    assert!(esc.text.text.contains("*not italic*, 1. not a list, # not a heading, [not a\nlink]"));
    assert!(esc.text.text.contains("entities & © #."));
    assert!(esc.text.spans().all(|(_, m)| !m.italic && m.link.is_none()));

    let img = find(&b, "Images stay");
    assert!(img.text.text.contains("![a cat](cat.png)"));
    assert!(img.text.text.contains("<b>html</b>"));
    let pictures: Vec<&BlockKind> = b.iter().map(|x| &x.kind).filter(|k| matches!(k, BlockKind::Image { .. })).collect();
    assert_eq!(
        pictures,
        [
            &BlockKind::Image { src: "dog.png".into(), alt: Some("a dog".into()), width: None },
            &BlockKind::Image { src: "Photo 1.JPG".into(), alt: None, width: Some(300.) },
        ]
    );
    assert_eq!(find(&b, "![[Some note]]").kind, BlockKind::Text);

    let zh = find(&b, "中文");
    assert!(marks_of(&zh.text, "粗体").bold);
    assert!(zh.text.text.contains("🎉") && zh.text.text.contains("👩‍💻"));

    let callout = find(&b, "[!note]");
    assert_eq!(callout.kind, BlockKind::Quote);
    assert_eq!(callout.text.text, "[!note]\nA callout stays a quote.");

    let code = b.iter().find(|x| matches!(&x.kind, BlockKind::Code { lang: Some(l) } if l == "rust")).unwrap();
    assert_eq!(code.text.text, "fn main() {\n    let s = \"**not bold**\";\n}");
    let indented = find(&b, "indented code");
    assert_eq!(indented.kind, BlockKind::Code { lang: None });
    assert_eq!(indented.text.text, "indented code\nkeeps its lines");

    let table = b.iter().find_map(|x| match &x.kind {
        BlockKind::Table(t) => Some(t),
        _ => None,
    });
    let t = table.expect("a table");
    assert_eq!(t.rows.len(), 3);
    assert!(marks_of(&t.rows[0][1].text, "Bold").bold);
    assert!(marks_of(&t.rows[1][0].text, "it").italic);
    assert!(marks_of(&t.rows[1][1].text, "code").code);
    assert_eq!(marks_of(&t.rows[2][0].text, "l").link.as_deref(), Some("https://x.y"));
    assert!(marks_of(&t.rows[2][1].text, "gone").strike);

    assert_eq!(b.iter().filter(|x| x.kind == BlockKind::Divider).count(), 3);
}

#[test]
fn nested_list_depths() {
    let b = from_markdown(FIXTURE);
    let start = b.iter().position(|x| x.text.text == "top bullet").unwrap();
    let got: Vec<(BlockKind, u8, &str)> =
        b[start..start + 9].iter().map(|x| (x.kind.clone(), x.depth, x.text.text.as_str())).collect();
    use BlockKind::*;
    assert_eq!(
        got,
        vec![
            (Bullet, 0, "top bullet"),
            (Bullet, 1, "second-level bullet"),
            (Ordered, 2, "third-level number"),
            (Ordered, 2, "another number"),
            (Todo { done: false }, 1, "a todo under the bullet"),
            (Todo { done: true }, 1, "a done todo\nthat wraps onto a second line"),
            (Ordered, 0, "numbered top"),
            (Bullet, 1, "bullet under a number"),
            (Todo { done: false }, 2, "todo at level three"),
        ]
    );
}

#[test]
fn item_paragraphs_go_one_level_deeper() {
    let b = from_markdown("- item\n\n  more about it\n\n  - child\n");
    let got: Vec<(BlockKind, u8, &str)> = b.iter().map(|x| (x.kind.clone(), x.depth, x.text.text.as_str())).collect();
    assert_eq!(
        got,
        vec![(BlockKind::Bullet, 0, "item"), (BlockKind::Text, 1, "more about it"), (BlockKind::Bullet, 1, "child")]
    );
    // And it writes back the same way.
    assert_eq!(from_markdown(&to_markdown(&doc(b.clone()))).len(), 3);
}

#[test]
fn three_line_quote_is_one_block() {
    let b = from_markdown("> one\n> two\n> three\n");
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].kind, BlockKind::Quote);
    assert_eq!(b[0].text.text, "one\ntwo\nthree");
    // Paragraphs in a quote are lines of the one block too.
    let b = from_markdown("> one\n>\n> two\n");
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].text.text, "one\ntwo");
    let mut q = Block::new(learning_skills_core::BlockId(1), BlockKind::Quote);
    q.text = RichText::plain("one\n\nthree");
    assert_eq!(to_markdown(&doc(vec![q])), "> one\n>\n> three\n\n");
}

#[test]
fn a_three_line_paragraph_keeps_its_lines() {
    let b = from_markdown("one\ntwo\nthree\n");
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].text.text, "one\ntwo\nthree");
    // Written back as plain newlines, and read the same again.
    let md = to_markdown(&doc(b.clone()));
    assert_eq!(md, "one\ntwo\nthree\n\n");
    assert_eq!(shape(&from_markdown(&md)), shape(&b));
}

#[test]
fn a_blank_line_still_separates_paragraphs() {
    let b = from_markdown("one\ntwo\n\nthree\n");
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].text.text, "one\ntwo");
    assert_eq!(b[1].text.text, "three");
    // An empty line inside a paragraph can't be a blank line: `\`.
    let mut p = Block::new(learning_skills_core::BlockId(1), BlockKind::Text);
    p.text = RichText::plain("one\n\nthree");
    let md = to_markdown(&doc(vec![p.clone()]));
    assert_eq!(md, "one\n\\\nthree\n\n");
    assert_eq!(shape(&from_markdown(&md)), shape(&[p]));
}

#[test]
fn soft_and_hard_breaks_are_both_newlines() {
    let b = from_markdown("one  \ntwo\\\nthree\nfour\n");
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].text.text, "one\ntwo\nthree\nfour");
    assert_eq!(to_markdown(&doc(b)), "one\ntwo\nthree\nfour\n\n");
}

#[test]
fn line_breaks_in_items_and_quotes_are_kept() {
    let b = from_markdown("- one\n  two\n1. three\n   four\n- [ ] five\n  six\n\n> seven\neight\n");
    let texts: Vec<&str> = b.iter().map(|x| x.text.text.as_str()).collect();
    assert_eq!(texts, ["one\ntwo", "three\nfour", "five\nsix", "seven\neight"]);
    let again = from_markdown(&to_markdown(&doc(b.clone())));
    assert_eq!(shape(&again), shape(&b));
}

#[test]
fn a_line_that_looks_like_syntax_stays_text() {
    // Each would start a heading, list, quote or rule after a newline.
    let mut p = Block::new(learning_skills_core::BlockId(1), BlockKind::Text);
    p.text = RichText::plain("a\n# b\n- c\n1. d\n> e\n---\n===");
    let md = to_markdown(&doc(vec![p.clone()]));
    assert_eq!(shape(&from_markdown(&md)), shape(&[p]), "written:\n{md}");
}

#[test]
fn a_setext_heading_is_still_one_line() {
    let b = from_markdown("Two\nlines\n===\n");
    assert_eq!(b[0].kind, BlockKind::Heading { level: 1 });
    assert_eq!(b[0].text.text, "Two lines");
}

#[test]
fn embed_inside_backticks_stays_code() {
    let b = from_markdown("see `![[embedded.png]]` here\n");
    assert_eq!(b[0].text.text, "see ![[embedded.png]] here");
    assert!(marks_of(&b[0].text, "![[embedded.png]]").code);
}

#[test]
fn obsidian_syntax_comes_through_unchanged() {
    for s in ["==highlight==", "![[embed]]", "![[name.png|300]]", "==some *x* text=="] {
        let line = format!("before {s} after");
        let b = from_markdown(&line);
        assert_eq!(b.len(), 1, "{s}");
        assert_eq!(b[0].text.text, line, "{s}");
        assert!(b[0].text.spans().all(|(_, m)| *m == Marks::default()), "{s} got marks");
        // Written back as is, not escaped.
        assert_eq!(to_markdown(&doc(b)), format!("{line}\n\n"), "{s}");
    }
}

/// Each form of note link: read into a link mark on what it shows, and
/// written back as it was.
#[test]
fn note_links_round_trip() {
    for (md, shown, url) in [
        ("[[131a]]", "131a", "note:131a"),
        ("[[131a|The title]]", "The title", "note:131a"),
        ("[[131a#Some heading]]", "131a#Some heading", "note:131a#Some heading"),
        ("[[131a#Some heading|there]]", "there", "note:131a#Some heading"),
        ("[[131a#^ab12cd]]", "131a#^ab12cd", "note:131a#^ab12cd"),
        ("[[131a#^ab12cd|that line]]", "that line", "note:131a#^ab12cd"),
        ("[[snake_case_name]]", "snake_case_name", "note:snake_case_name"),
        ("[[a *b* c]]", "a *b* c", "note:a *b* c"),
        ("[[café ☕|é]]", "é", "note:café ☕"),
    ] {
        let line = format!("before {md} after");
        let b = from_markdown(&line);
        assert_eq!(b.len(), 1, "{md}");
        assert_eq!(b[0].text.text, format!("before {shown} after"), "{md}");
        let m = marks_of(&b[0].text, shown);
        assert_eq!(m.link.as_deref(), Some(url), "{md}");
        assert_eq!(to_markdown(&doc(b.clone())), format!("{line}\n\n"), "{md}");
        // and read again: the same blocks
        assert_eq!(from_markdown(&to_markdown(&doc(b.clone()))), b, "{md}");
    }
    // A link in a list item, in bold, and two side by side.
    let src = "- **[[a|A]]** and [[b]][[c|C]]\n";
    let b = from_markdown(src);
    assert_eq!(b[0].text.text, "A and bC");
    assert_eq!(to_markdown(&doc(b)), src);
    // Embeds stay embeds, and `[[a]](b)` is the link a, then text.
    let b = from_markdown("![[note]] and [[a]](b)");
    assert_eq!(b[0].text.text, "![[note]] and a(b)");
    assert!(marks_of(&b[0].text, "![[note]]").link.is_none());
    let at = b[0].text.text.find("a(b)").unwrap();
    let link = b[0].text.spans().find(|(r, _)| r.start == at).map(|(_, m)| m.link.clone());
    assert_eq!(link, Some(Some("note:a".to_string())));
    // Inside code it's code.
    let b = from_markdown("see `[[x]]`");
    assert_eq!(b[0].text.text, "see [[x]]");
    assert!(marks_of(&b[0].text, "[[x]]").code);
}

#[test]
fn block_anchors_round_trip() {
    let src = "A paragraph ^ab12cd\n\n- an item ^q1w2e3\n\n## A heading ^h1h1h1\n\nline one\nline two ^nose-check-01\n\nno anchor x^2\n\n";
    let b = from_markdown(src);
    let anchors: Vec<_> = b.iter().map(|b| b.anchor.as_deref()).collect();
    assert_eq!(anchors, [Some("ab12cd"), Some("q1w2e3"), Some("h1h1h1"), Some("nose-check-01"), None]);
    assert_eq!(b[0].text.text, "A paragraph", "not part of the text");
    assert_eq!(b[3].text.text, "line one\nline two");
    assert_eq!(b[4].text.text, "no anchor x^2");
    assert_eq!(to_markdown(&doc(b)), src);
    // In code it's code.
    let b = from_markdown("```\nx ^ab12cd\n```\n");
    assert_eq!(b[0].anchor, None);
    assert_eq!(b[0].text.text, "x ^ab12cd");
}

#[test]
fn rule_is_a_divider() {
    let b = from_markdown("above\n\n---\n\nbelow\n");
    assert_eq!(b.len(), 3);
    assert_eq!(b[1].kind, BlockKind::Divider);
    assert_eq!(b[1].text.text, "");
    assert_eq!(to_markdown(&doc(b)), "above\n\n---\n\nbelow\n\n");
    // `---` under a paragraph is a setext heading, as in CommonMark.
    let b = from_markdown("title\n---\n");
    assert_eq!(b[0].kind, BlockKind::Heading { level: 2 });
}

#[test]
fn writer_escapes_and_nests_marks() {
    let mut rt = RichText::default();
    rt.push("a ", Marks::default());
    rt.push("bold ", Marks { bold: true, ..Marks::default() });
    rt.push("both", Marks { bold: true, italic: true, ..Marks::default() });
    rt.push(" x*y_z ", Marks::default());
    rt.push("a`b", Marks { code: true, ..Marks::default() });
    rt.push(" ", Marks::default());
    rt.push("go", Marks { link: Some("https://e.x".into()), bold: true, ..Marks::default() });
    let mut b = Block::new(learning_skills_core::BlockId(1), BlockKind::Text);
    b.text = rt.clone();
    let mut start = Block::new(learning_skills_core::BlockId(2), BlockKind::Text);
    start.text = RichText::plain("# not a heading, - not a list, 1. not one");
    let mut start2 = Block::new(learning_skills_core::BlockId(3), BlockKind::Text);
    start2.text = RichText::plain("> not a quote");
    let md = to_markdown(&doc(vec![b, start, start2]));
    assert_eq!(
        md,
        "a **bold *both*** x\\*y_z ``a`b`` [**go**](https://e.x)\n\n\
         \\# not a heading, - not a list, 1. not one\n\n\
         \\> not a quote\n\n"
    );
    let back = from_markdown(&md);
    assert_eq!(shape(&back[..1]), shape(&doc(vec![{
        let mut b = Block::new(learning_skills_core::BlockId(1), BlockKind::Text);
        b.text = rt;
        b
    }]).blocks));
    assert_eq!(back[1].text.text, "# not a heading, - not a list, 1. not one");
    assert_eq!(back[2].text.text, "> not a quote");
}

#[test]
fn writer_indents_nested_lists() {
    let mk = |id, kind, depth, t: &str| {
        let mut b = Block::new(learning_skills_core::BlockId(id), kind);
        b.depth = depth;
        b.text = RichText::plain(t);
        b
    };
    let blocks = vec![
        mk(1, BlockKind::Bullet, 0, "a"),
        mk(2, BlockKind::Ordered, 1, "b"),
        mk(3, BlockKind::Todo { done: true }, 2, "c"),
        mk(4, BlockKind::Bullet, 0, "d"),
    ];
    let md = to_markdown(&doc(blocks.clone()));
    assert_eq!(md, "- a\n  1. b\n     - [x] c\n- d\n");
    assert_eq!(shape(&from_markdown(&md)), shape(&blocks));
}

#[test]
fn a_paragraph_that_is_one_picture_is_an_image_block() {
    let one = |md: &str| {
        let b = from_markdown(md);
        assert_eq!(b.len(), 1, "{md}");
        b[0].kind.clone()
    };
    let pic = |src: &str, alt: Option<&str>, width: Option<f32>| BlockKind::Image {
        src: src.into(),
        alt: alt.map(Into::into),
        width,
    };
    assert_eq!(one("![a cat](cat.png)"), pic("cat.png", Some("a cat"), None));
    assert_eq!(one("  ![](shot.webp)  "), pic("shot.webp", None, None));
    assert_eq!(one("![t](<my cat.png> \"a title\")"), pic("my cat.png", Some("t"), None));
    assert_eq!(one("![x](https://img.example.com/i?id=4)"), pic("https://img.example.com/i?id=4", Some("x"), None));
    assert_eq!(one("![[name.png]]"), pic("name.png", None, None));
    assert_eq!(one("![[name.png|300]]"), pic("name.png", None, Some(300.)));
    assert_eq!(one("![[a/b c.JPEG|640x480]]"), pic("a/b c.JPEG", None, Some(640.)));
    assert_eq!(one("![[anim.GiF]]"), pic("anim.GiF", None, None));
    // An item's later paragraph keeps its depth.
    let b = from_markdown("- item\n\n  ![[pic.png]]\n");
    assert_eq!((b[1].kind.clone(), b[1].depth), (pic("pic.png", None, None), 1));
    // Not pictures: these stay text, exactly as written.
    for md in [
        "![[Some note]]",
        "![[note#^block]]",
        "![[pic.png#^x]]",
        "![[board.canvas]]",
        "![[table.base]]",
        "![[song.mp3]]",
        "![[clip.mp4]]",
        "![[pic.png|big]]",
        "![a](notes.md)",
        "See ![a](cat.png) here.",
        "![a](cat.png) ![b](dog.png)",
        "`![a](cat.png)`",
        "`![[cat.png]]`",
        "**![a](cat.png)**",
        "[![a](cat.png)](https://x.y)",
    ] {
        let b = from_markdown(md);
        assert!(b.iter().all(|x| !matches!(x.kind, BlockKind::Image { .. })), "{md} became a picture");
    }
    assert_eq!(from_markdown("![[song.mp3]]")[0].text.text, "![[song.mp3]]");
    // In code: code.
    let b = from_markdown("```\n![a](cat.png)\n```\n");
    assert_eq!(b[0].kind, BlockKind::Code { lang: None });
    // In a list item: the item, as text.
    assert_eq!(from_markdown("- ![a](cat.png)")[0].kind, BlockKind::Bullet);
}

#[test]
fn writes_pictures_as_markdown_images() {
    use learning_skills_core::{Block, BlockId, BlockKind, Document};
    let mut doc = Document::default();
    doc.blocks.push(Block::new(BlockId(1), BlockKind::Image { src: "ab12cd34-cat.png".into(), alt: Some("a cat".into()), width: Some(300.) }));
    doc.blocks.push(Block::new(BlockId(2), BlockKind::Image { src: "shot.png".into(), alt: None, width: None }));
    let md = learning_skills_core::format::markdown::to_markdown(&doc);
    assert!(md.contains("![a cat](ab12cd34-cat.png)"), "{md}");
    assert!(md.contains("![](shot.png)"), "{md}");
    // A name with a space: in angle brackets, and read back the same.
    let spaced = Document { blocks: vec![Block::new(BlockId(3), BlockKind::Image { src: "Photo 1.png".into(), alt: None, width: None })], ..Document::default() };
    let md = learning_skills_core::format::markdown::to_markdown(&spaced);
    assert!(md.contains("![](<Photo 1.png>)"), "{md}");
    assert_eq!(from_markdown(&md)[0].kind, BlockKind::Image { src: "Photo 1.png".into(), alt: None, width: None });
}

#[test]
fn an_svg_picture_round_trips() {
    let md = "Before\n\n![](x.svg)\n\n![a figure series](figures/2f9c1ab0d3e4.svg)\n\nAfter\n";
    let blocks = from_markdown(md);
    let pics: Vec<&BlockKind> = blocks.iter().map(|b| &b.kind).filter(|k| matches!(k, BlockKind::Image { .. })).collect();
    assert_eq!(
        pics,
        [
            &BlockKind::Image { src: "x.svg".into(), alt: None, width: None },
            &BlockKind::Image { src: "figures/2f9c1ab0d3e4.svg".into(), alt: Some("a figure series".into()), width: None },
        ]
    );
    let back = from_markdown(&to_markdown(&doc(blocks.clone())));
    assert_eq!(shape(&back), shape(&blocks));
    assert!(to_markdown(&doc(blocks)).contains("![](x.svg)"));
}

#[test]
fn table_cells_round_trip_pipes_breaks_and_marks() {
    use learning_skills_core::{Align, BlockId, Table, TableCell};
    let mut bold = RichText::default();
    bold.push("a", Marks::default());
    bold.push("b|c", Marks { bold: true, ..Marks::default() });
    let t = Table {
        col_aligns: vec![Align::Left, Align::Right],
        rows: vec![
            vec![TableCell::plain("x | y"), TableCell::plain("two\nlines")],
            vec![TableCell::new(bold), TableCell::plain("")],
        ],
        ..Table::default()
    };
    let blocks = vec![Block { kind: BlockKind::Table(t.clone()), ..Block::new(BlockId(1), BlockKind::Text) }];
    let md = to_markdown(&doc(blocks));
    assert!(md.contains(r"x \| y"), "{md}");
    assert!(md.contains("two<br>lines"), "{md}");
    let back = from_markdown(&md);
    let BlockKind::Table(b) = &back[0].kind else { panic!("{back:?}") };
    assert_eq!(b, &t, "{md}");
    // Written again, the same.
    assert_eq!(to_markdown(&doc(back.clone())), md);
    // `<br/>` and `<BR />` read as breaks too.
    let other = from_markdown("| a<br/>b | c<BR />d |\n|---|---|\n| e | f |\n");
    let BlockKind::Table(o) = &other[0].kind else { panic!() };
    assert_eq!(o.rows[0][0].text.text, "a\nb");
    assert_eq!(o.rows[0][1].text.text, "c\nd");
}

// ---- round-trip shapes once met in a library, here with made-up words ----

fn b() -> Marks {
    Marks { bold: true, ..Marks::default() }
}
fn i() -> Marks {
    Marks { italic: true, ..Marks::default() }
}
fn c() -> Marks {
    Marks { code: true, ..Marks::default() }
}
fn s() -> Marks {
    Marks { strike: true, ..Marks::default() }
}
fn link(u: &str) -> Marks {
    Marks { link: Some(u.into()), ..Marks::default() }
}
fn p() -> Marks {
    Marks::default()
}

fn rich(runs: &[(&str, Marks)]) -> RichText {
    let mut rt = RichText::default();
    for (t, m) in runs {
        rt.push(t, m.clone());
    }
    rt
}

fn block(kind: BlockKind, text: RichText) -> Block {
    let mut b = Block::new(learning_skills_core::BlockId(1), kind);
    b.text = text;
    b
}

/// Written and read back: the same blocks.
fn assert_round_trips(blocks: Vec<Block>) -> String {
    let md = to_markdown(&doc(blocks.clone()));
    let back = from_markdown(&md);
    assert_eq!(shape(&back), shape(&blocks), "\n{md}");
    md
}

/// A mark next to a plain space: the space is written outside the
/// delimiters (`**Ferry number:** `), where `**` can still close.
#[test]
fn a_space_after_a_mark_goes_outside_its_delimiters() {
    let cases: Vec<(Vec<(&str, Marks)>, &str)> = vec![
        (vec![("Ferry number:", b()), (" ", p()), ("%d", c()), (" or ", p()), ("%i", c()), (".", p())], "**Ferry number:** `%d` or `%i`."),
        (vec![("Gulls ", p()), ("circle", i()), (" ", p()), ("pier", c()), (" 40 at once", p())], "Gulls *circle* `pier` 40 at once"),
        (vec![("old", s()), (" ", p()), ("x", c())], "~~old~~ `x`"),
        (vec![("go", link("https://e.x")), (" ", p()), ("x", c())], "[go](https://e.x) `x`"),
        (vec![("nets ", p()), ("dry", b()), (" ", p()), ("mast", c()), (" by", p())], "nets **dry** `mast` by"),
        (vec![("Nine oars and ", b()), ("keel", Marks { bold: true, code: true, ..Marks::default() }), (" at dawn:", b()), (" ", p()), ("keel", c())], "**Nine oars and `keel` at dawn:** `keel`"),
    ];
    for (runs, want) in cases {
        let md = assert_round_trips(vec![block(BlockKind::Text, rich(&runs))]);
        assert_eq!(md, format!("{want}\n\n"));
        // The same in a list item and a heading.
        assert_round_trips(vec![block(BlockKind::Bullet, rich(&runs))]);
        assert_round_trips(vec![block(BlockKind::Heading { level: 2 }, rich(&runs))]);
    }
}

/// Marks side by side, and marks inside a word.
#[test]
fn neighbouring_marks_round_trip() {
    for runs in [
        vec![("a", b()), ("b", i())],
        vec![("a", i()), ("b", b())],
        vec![("a", b()), (" ", p()), ("b", i())],
        vec![("x", p()), ("y", b()), ("z", p())],
        vec![("un", p()), ("believ", i()), ("able", p())],
        vec![("a", s()), ("b", b())],
    ] {
        assert_round_trips(vec![block(BlockKind::Text, rich(&runs))]);
    }
}

/// A run of spaces with marks is written plain: `**a** **b**`, never
/// `** **`.
#[test]
fn a_marked_run_of_spaces_is_written_plain() {
    let md = to_markdown(&doc(vec![block(BlockKind::Text, rich(&[("a", b()), (" ", b()), ("b", i())]))]));
    assert_eq!(md, "**a** *b*\n\n");
    let md = to_markdown(&doc(vec![block(BlockKind::Text, rich(&[("a", p()), ("  ", i()), ("b", p())]))]));
    assert_eq!(md, "a  b\n\n");
}

/// Marks in table cells: the same rule.
#[test]
fn marks_next_to_spaces_in_table_cells_round_trip() {
    let src = "| Item | Purpose |\n| :--- | :--- |\n| `x` | Nine gulls *circle* `pier`, then **two:** `y` |\n";
    let blocks = from_markdown(src);
    assert!(matches!(blocks[0].kind, BlockKind::Table(_)));
    let md = to_markdown(&doc(blocks.clone()));
    assert_eq!(from_markdown(&md), blocks, "\n{md}");
    let BlockKind::Table(t) = &blocks[0].kind else { unreachable!() };
    let cell = &t.rows[1][1].text;
    assert_eq!(cell.text, "Nine gulls circle pier, then two: y");
    assert!(marks_of(cell, "circle").italic);
    assert!(marks_of(cell, "pier").code);
}

/// `[[…]]` that is plain text (an import's leftovers) stays plain text:
/// written escaped, read back the same. A real note link stays a link.
#[test]
fn plain_double_brackets_stay_text() {
    for text in [
        "Nine oars by the north pier [[4c81e0]]",
        "[[PIC_0731.jpeg]]",
        "[[7 Harbour/2001/02 February/03 Saturday#^1b7c40|ferry]]",
        "tied [[47]] up , and the tide went out",
        "a [[b]] and [[c|C]] and ![[embed]]",
    ] {
        for kind in [BlockKind::Text, BlockKind::Bullet, BlockKind::Todo { done: false }, BlockKind::Heading { level: 3 }] {
            let md = assert_round_trips(vec![block(kind.clone(), rich(&[(text, p())]))]);
            assert!(!md.contains("[[") || md.contains("![["), "{md}");
        }
        // In bold, too.
        assert_round_trips(vec![block(BlockKind::Text, rich(&[("x ", p()), (text, b())]))]);
    }
    // In a table cell.
    let mut t = learning_skills_core::Table::empty(2, 2);
    t.rows[1][0].text = RichText::plain("tied [[47]] up");
    let blocks = vec![Block::new(learning_skills_core::BlockId(1), BlockKind::Table(t))];
    let md = to_markdown(&doc(blocks.clone()));
    let back = from_markdown(&md);
    let BlockKind::Table(t2) = &back[0].kind else { panic!("{md}") };
    assert_eq!(t2.rows[1][0].text, RichText::plain("tied [[47]] up"), "\n{md}");
    // A real link next to plain brackets: the link stays a link.
    let rt = rich(&[("see ", p()), ("A", link("note:a")), (" and [[b]]", p())]);
    let md = assert_round_trips(vec![block(BlockKind::Text, rt)]);
    assert!(md.starts_with("see [[a|A]] and "), "{md}");
    // Embeds in a sentence are untouched: `![[x]]` is written as it is.
    let md = to_markdown(&doc(vec![block(BlockKind::Text, rich(&[("see ![[name.png|300]] and ![[note]]", p())]))]));
    assert_eq!(md, "see ![[name.png|300]] and ![[note]]\n\n");
}

/// Spaces between two runs with the same mark stay outside it: two bold
/// runs stay two (`**a.** **b**`), on one line or across a line break.
#[test]
fn a_plain_space_between_two_marked_runs_stays_plain() {
    for runs in [
        vec![("Low tide.", b()), (" ", p()), ("northPier", b()), (" stays dry", p())],
        vec![("Ferry leaves:", b()), (" ", p()), ("9 sharp", b()), (" (~2)", p())],
        vec![("Red Buoy", b()), ("\n", p()), ("Old Rope", b()), ("\n", p()), ("Tide", b())],
        vec![("Lighthouse", b()), ("?\n", p()), ("Gulls over the bay", b()), ("\n", p()), ("Nets", b())],
        vec![("a", i()), (" ", p()), ("b", Marks { bold: true, italic: true, ..Marks::default() }), (" ", p()), ("c", i())],
    ] {
        assert_round_trips(vec![block(BlockKind::Text, rich(&runs))]);
    }
}

/// Inline code keeps its own spaces: they are part of the code.
#[test]
fn spaces_at_the_edges_of_code_stay_code() {
    for runs in [
        vec![("x → ", p()), (" 3.14|ab  |007", c()), (". In", p())],
        vec![("tagged ", p()), ("← ", c()), (", and", p())],
        vec![("(6) ", p()), (" ", c()), ("(7)", p())],
        vec![("a ", p()), ("  ", c()), (" b", p())],
        vec![("a ", p()), (" x ", c()), (" b", p())],
    ] {
        assert_round_trips(vec![block(BlockKind::Text, rich(&runs))]);
    }
}

/// Text that ends like an anchor (` ^3b7714`) but is not the block's
/// anchor stays text: its `^` is escaped, and an escaped `^` is no anchor.
#[test]
fn text_that_looks_like_an_anchor_stays_text() {
    for (kind, text) in [
        (BlockKind::Text, "^3b7714"),
        (BlockKind::Bullet, "Nine gulls sat on the pier at dusk. ^2c914a"),
        (BlockKind::Todo { done: false }, "Ferryman  ^460b2e"),
        (BlockKind::Heading { level: 2 }, "Title ^abc"),
    ] {
        let md = assert_round_trips(vec![block(kind.clone(), rich(&[(text, p())]))]);
        assert!(md.contains("\\^"), "{md}");
        assert_eq!(from_markdown(&md)[0].anchor, None, "{md}");
    }
    // A real anchor is still written and read as one, after such text.
    let mut bl = block(BlockKind::Bullet, rich(&[("x ^abc", p())]));
    bl.anchor = Some("real1".into());
    let md = to_markdown(&doc(vec![bl]));
    let back = from_markdown(&md);
    assert_eq!(back[0].text.text, "x ^abc", "{md}");
    assert_eq!(back[0].anchor.as_deref(), Some("real1"), "{md}");
}

/// A paragraph whose text is a picture's Markdown (pasted, not made a
/// picture) stays a paragraph: its `!` is escaped, and so are its brackets.
#[test]
fn a_paragraph_that_is_picture_markdown_as_text_stays_text() {
    for text in [
        "![Gulls at dusk](https://pages.example.org/public/harbour/gulls.gif)",
        "![](https://i.example.com/vi/Qr7tZk2M_x/largepreview.jpg)",
        "![Picture.png](Picture_from_2001-02-03_04-05-06.png)",
        "![[lighthouse.png]]",
        "![[07 12RedBuoyMap.png|300]]",
    ] {
        let md = assert_round_trips(vec![block(BlockKind::Text, rich(&[(text, p())]))]);
        assert!(md.starts_with("\\!"), "{md}");
    }
    // A picture block is still written and read as a picture.
    let img = Block::new(learning_skills_core::BlockId(1), BlockKind::Image { src: "a.png".into(), alt: None, width: None });
    let md = to_markdown(&doc(vec![img]));
    assert!(matches!(from_markdown(&md)[0].kind, BlockKind::Image { .. }), "{md}");
    // Picture Markdown inside a sentence or a list item is as before.
    assert_round_trips(vec![block(BlockKind::Text, rich(&[("see ![[a.png]] here", p())]))]);
    assert_round_trips(vec![block(BlockKind::Bullet, rich(&[("![x](https://a.b/c.png)", p())]))]);
}

/// What Markdown can't keep, made the way Markdown writes it: spaces at
/// the end of a line, around a heading or a table cell, and marks on the
/// spaces at the edges of a marked stretch. After `tidy`, the blocks
/// round-trip.
#[test]
fn tidy_makes_what_markdown_cannot_keep_round_trip() {
    use learning_skills_core::format::markdown::tidy;
    let mut cells = learning_skills_core::Table::empty(2, 2);
    cells.rows[1][0].text = RichText::plain("The quick ");
    cells.rows[1][1].text = rich(&[(" adding ", p()), ("brown ", b())]);
    let mut blocks = vec![
        block(BlockKind::Heading { level: 2 }, rich(&[("Nine Oars at Dawn ", p())])),
        block(BlockKind::Heading { level: 3 }, rich(&[(" Low-tide", p())])),
        block(BlockKind::Heading { level: 2 }, rich(&[("7.2 ", b()), ("moor()", c()), (" Harbour Notes", b())])),
        block(BlockKind::Text, rich(&[("Gulls sat on the NORTH pier all day ", p())])),
        block(BlockKind::Text, rich(&[("5.", b()), (" 2 · ", p()), ("?", b()), ("\nBuoys: 14 \nnext", p())])),
        block(BlockKind::Bullet, rich(&[("\"Low tide ", i()), ("ferry", Marks { bold: true, italic: true, ..Marks::default() }), (" (", i()), ("x", Marks { italic: true, code: true, ..Marks::default() })])),
        block(BlockKind::Bullet, rich(&[("X,\u{a0}", i()), ("at sea", Marks { bold: true, italic: true, ..Marks::default() }), (", twice", p())])),
        block(BlockKind::Text, rich(&[("moor by ", p()), (" North Pier two", link("https://e.x")), (" ok", p())])),
        block(BlockKind::Todo { done: false }, rich(&[("count the nets before the ferry sails ", p())])),
        block(BlockKind::Text, rich(&[("keep ", p()), ("x ", c()), (" code spaces", p())])),
        Block::new(learning_skills_core::BlockId(9), BlockKind::Table(cells)),
    ];
    assert!(tidy(&mut blocks));
    assert_eq!(blocks[0].text.text, "Nine Oars at Dawn");
    assert_eq!(blocks[1].text.text, "Low-tide");
    assert_eq!(shape(&blocks[2..3])[0].3, vec![("7.2".into(), b()), (" ".into(), p()), ("moor()".into(), c()), (" ".into(), p()), ("Harbour Notes".into(), b())]);
    assert_eq!(blocks[3].text.text, "Gulls sat on the NORTH pier all day");
    assert_eq!(blocks[4].text.text, "5. 2 · ?\nBuoys: 14\nnext");
    assert_eq!(blocks[9].text.text, "keep x  code spaces", "code keeps its spaces");
    let BlockKind::Table(t) = &blocks[10].kind else { unreachable!() };
    assert_eq!(t.rows[1][0].text.text, "The quick");
    assert_eq!(t.rows[1][1].text.text, "adding brown");
    // Now they round-trip, and a second tidy changes nothing.
    let md = to_markdown(&doc(blocks.clone()));
    let back = from_markdown(&md);
    for (k, (x, y)) in shape(&back).iter().zip(shape(&blocks)).enumerate() {
        assert_eq!(x, &y, "block {k}\n{md}");
    }
    assert_eq!(back.len(), blocks.len(), "\n{md}");
    let BlockKind::Table(t2) = &back[10].kind else { panic!("{md}") };
    assert_eq!(&t2.rows[1], &t.rows[1]);
    assert!(!tidy(&mut blocks));
    // Text with nothing to tidy is left alone.
    let mut fine = vec![block(BlockKind::Text, rich(&[("a ", p()), ("b", b()), (" c", p())]))];
    assert!(!tidy(&mut fine));
}

/// Notes about `[[…]]` and `==`: code like `` `[[` `` next to text with
/// literal brackets, backticks and `==` makes no Obsidian span across the
/// code, and round-trips.
#[test]
fn brackets_and_equals_next_to_code_round_trip() {
    let ic = Marks { italic: true, code: true, ..Marks::default() };
    for runs in [
        vec![("Before the ferry sails ", p()), ("[[", c()), ("[[`, the crew counts nine crates and `[[` stays ashore until `tide %h%`.", p())],
        vec![("a lighthouse stands between ", p()), ("[[", c()), ("[[` and `]]", p()), ("]]", c()), (" (half-painted ", p()), (".-", c()), (").", p())],
        vec![("Harbour", b()), (" ", p()), ("===", c()), ("===` and `!==", p()), ("!==", c()), (" on Tuesdays", p())],
        vec![("(Tide: ", i()), ("==", ic.clone()), ("==` brings **seaweed** to shore, although `==", i()), ("===", ic), (" brings none.)", i())],
        vec![("so nine gulls sit on the pier near ", p()), ("==", c()), ("==` until dusk", p())],
        vec![("Tuesday: boat ", p()), ("see [[ab", c()), ("[[ab` and nine oars by the pier. `s = 5` (a small `[`). Near `see [[ab]]", p()), ("see [[ab]] and ", c()), (" twice", p())],
    ] {
        assert_round_trips(vec![block(BlockKind::Text, rich(&runs))]);
        assert_round_trips(vec![block(BlockKind::Ordered, rich(&runs))]);
    }
    // Highlights and embeds away from code are as before.
    assert_round_trips(vec![block(BlockKind::Text, rich(&[("a ==mark== and ![[e]] then ", p()), ("x", c())]))]);
}

/// Inside an ATX heading nothing at the start is block syntax: `## 1. Foo`
/// is a heading with the text `1. Foo`. So a heading is written without the
/// `\` a paragraph needs there.
#[test]
fn a_heading_that_starts_like_block_syntax_has_no_backslash() {
    for text in ["1. Red Buoy", "3) x", "- dash", "+ plus", "> quote", "# hash", "= eq"] {
        let h = block(BlockKind::Heading { level: 2 }, RichText::plain(text));
        let md = assert_round_trips(vec![h]);
        assert_eq!(md, format!("## {text}\n\n"));
    }
}

/// A paragraph keeps the escape: `1. text` there would start a list.
#[test]
fn a_paragraph_that_starts_like_a_list_keeps_its_backslash() {
    let md = assert_round_trips(vec![block(BlockKind::Text, RichText::plain("1. not a list"))]);
    assert_eq!(md, "1\\. not a list\n\n");
}

/// The escapes a heading still needs: a closing `#` run, and inline marks.
#[test]
fn heading_escapes_that_stay() {
    for (text, want) in [
        ("C#", "## C#\n\n"),
        ("ends with #", "## ends with \\#\n\n"),
        ("##", "## \\##\n\n"),
        ("a *b* _c_ [d]", "## a \\*b\\* \\_c\\_ \\[d]\n\n"),
        ("*star", "## \\*star\n\n"),
    ] {
        let md = assert_round_trips(vec![block(BlockKind::Heading { level: 2 }, RichText::plain(text))]);
        assert_eq!(md, want, "{text:?}");
    }
}

/// A note link with an alias in a table cell. The cell's `|` is written
/// `\|` (`[[a\|A]]`, as Obsidian does), and the reader takes the link's
/// target without the `\`: it was "a\".
#[test]
fn aliased_note_links_in_table_cells_round_trip() {
    let mut t = learning_skills_core::Table::empty(2, 2);
    t.rows[1][0].text = rich(&[("see ", p()), ("Halves", link("note:p2"))]);
    t.rows[1][1].text = rich(&[("there", link("note:131a#Some heading")), (" and ![[name.png|300]]", p())]);
    let blocks = vec![Block::new(learning_skills_core::BlockId(1), BlockKind::Table(t.clone()))];
    let md = to_markdown(&doc(blocks));
    assert!(md.contains(r"[[p2\|Halves]]"), "{md}");
    let back = from_markdown(&md);
    let BlockKind::Table(t2) = &back[0].kind else { panic!("{md}") };
    assert_eq!(t2.rows, t.rows, "\n{md}");
    assert_eq!(to_markdown(&doc(back)), md, "written again, the same");
    // As Obsidian writes it.
    let b = from_markdown("| A | B |\n|---|---|\n| [[a\\|Shown]] | [[b]] |\n");
    let BlockKind::Table(t3) = &b[0].kind else { panic!() };
    assert_eq!(t3.rows[1][0].text, rich(&[("Shown", link("note:a"))]));
    assert_eq!(t3.rows[1][1].text, rich(&[("b", link("note:b"))]));
}
