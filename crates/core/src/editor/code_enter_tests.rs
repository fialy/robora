//! Return in a code block: a new line in the code; Return on an empty
//! last line, or ⌘Return, leaves the block for a paragraph after it.

use super::*;
use super::tests::check_doc;

/// A note with one code block holding `text`, the caret at `at`.
fn code(text: &str, at: usize) -> (Core, BlockId) {
    let mut c = Core::empty();
    c.insert(text);
    let id = c.doc.blocks[0].id;
    c.doc.blocks[0].kind = BlockKind::Code { lang: None };
    c.set_sel(Sel::caret(Pos { block: id, offset: at }));
    (c, id)
}

#[test]
fn return_in_the_middle_of_code_is_a_new_line() {
    let (mut c, id) = code("ab", 1);
    c.split();
    assert_eq!(c.doc.blocks.len(), 1, "still one block");
    assert_eq!(c.doc.blocks[0].text.text, "a\nb");
    assert_eq!(c.sel.unwrap().caret, Pos { block: id, offset: 2 });
    assert!(matches!(c.doc.blocks[0].kind, BlockKind::Code { .. }));
    // One undo step.
    c.undo();
    assert_eq!(c.doc.blocks[0].text.text, "ab");
    check_doc(&c);
}

#[test]
fn return_at_the_end_of_code_is_a_new_line() {
    let (mut c, id) = code("ab", 2);
    c.split();
    assert_eq!(c.doc.blocks.len(), 1);
    assert_eq!(c.doc.blocks[0].text.text, "ab\n");
    assert_eq!(c.sel.unwrap().caret, Pos { block: id, offset: 3 });
    check_doc(&c);
}

#[test]
fn return_twice_at_the_end_leaves_the_code_block() {
    let (mut c, id) = code("ab", 2);
    c.split();
    c.split();
    assert_eq!(c.doc.blocks.len(), 2, "a paragraph after the code");
    assert_eq!(c.doc.blocks[0].id, id);
    assert_eq!(c.doc.blocks[0].text.text, "ab", "the empty last line is gone");
    assert!(matches!(c.doc.blocks[0].kind, BlockKind::Code { .. }));
    assert!(matches!(c.doc.blocks[1].kind, BlockKind::Text));
    assert!(c.doc.blocks[1].text.text.is_empty());
    assert_eq!(c.sel.unwrap().caret, Pos { block: c.doc.blocks[1].id, offset: 0 });
    // Undone in one step: the empty line is back.
    c.undo();
    assert_eq!(c.doc.blocks.len(), 1);
    assert_eq!(c.doc.blocks[0].text.text, "ab\n");
    check_doc(&c);
}

#[test]
fn a_code_block_in_a_list_is_left_at_its_depth() {
    let (mut c, _) = code("x\n", 2);
    c.doc.blocks[0].depth = 1;
    c.split();
    assert_eq!(c.doc.blocks.len(), 2);
    assert_eq!(c.doc.blocks[0].text.text, "x");
    assert_eq!(c.doc.blocks[1].depth, 1, "the paragraph keeps the code's depth");
    check_doc(&c);
}

#[test]
fn cmd_return_leaves_the_code_block_from_anywhere() {
    let (mut c, id) = code("let a = 1;\nlet b = 2;", 3);
    c.toggle_todo();
    assert_eq!(c.doc.blocks.len(), 2);
    assert_eq!(c.doc.blocks[0].text.text, "let a = 1;\nlet b = 2;", "the code is untouched");
    assert!(matches!(c.doc.blocks[0].kind, BlockKind::Code { .. }), "and isn't made a to-do");
    assert!(matches!(c.doc.blocks[1].kind, BlockKind::Text));
    assert_eq!(c.sel.unwrap().caret, Pos { block: c.doc.blocks[1].id, offset: 0 });
    assert_ne!(c.doc.blocks[1].id, id);
    check_doc(&c);
}

#[test]
fn return_in_a_paragraph_still_splits_it() {
    let mut c = Core::empty();
    c.insert("ab");
    let id = c.doc.blocks[0].id;
    c.set_sel(Sel::caret(Pos { block: id, offset: 1 }));
    c.split();
    assert_eq!(c.doc.blocks.len(), 2);
    assert_eq!(c.doc.blocks[0].text.text, "a");
    assert_eq!(c.doc.blocks[1].text.text, "b");
}

// ---- ``` and Return: a code block ----

/// A paragraph of `kind` typed into, as he types.
fn typed(kind: BlockKind, text: &str) -> Core {
    let mut c = Core::empty();
    c.insert("Before");
    c.split();
    c.doc.blocks[1].kind = kind;
    c.doc.blocks[1].depth = 1;
    for ch in text.chars() {
        c.insert(&ch.to_string());
    }
    c
}

#[test]
fn three_backticks_and_return_make_a_code_block() {
    for (text, lang) in [("```", None), ("```rust", Some("rust")), ("```C++", Some("C++")), ("``` js", Some("js")), ("```rust ", Some("rust"))] {
        let mut c = typed(BlockKind::Text, text);
        let id = c.doc.blocks[1].id;
        c.split();
        assert_eq!(c.doc.blocks.len(), 2, "{text}: the paragraph itself");
        let b = &c.doc.blocks[1];
        assert_eq!((b.id, b.depth, b.text.text.as_str()), (id, 1, ""), "{text}");
        assert_eq!(b.kind, BlockKind::Code { lang: lang.map(str::to_string) }, "{text}");
        assert_eq!(c.sel, Some(Sel::caret(Pos { block: id, offset: 0 })), "{text}: the caret in it");
        // What's typed next is code, and a step of its own.
        c.insert("# x");
        assert_eq!(c.doc.blocks[1].text.text, "# x");
        c.undo();
        assert!(matches!(c.doc.blocks[1].kind, BlockKind::Code { .. }), "{text}");
        // One undo: what he typed is back.
        c.undo();
        let b = &c.doc.blocks[1];
        assert_eq!((&b.kind, b.text.text.as_str()), (&BlockKind::Text, text));
        assert_eq!(c.sel, Some(Sel::caret(Pos { block: id, offset: text.len() })));
        c.redo();
        assert!(matches!(c.doc.blocks[1].kind, BlockKind::Code { .. }), "{text}: redone");
        check_doc(&c);
    }
}

/// Anything else is a paragraph, and Return splits it as always.
#[test]
fn backticks_in_other_text_stay_text() {
    for text in ["``", "````", "```two words", "```a`b", "x```", "```code```"] {
        let mut c = typed(BlockKind::Text, text);
        let was = c.doc.blocks[1].text.text.clone();
        c.split();
        assert_eq!(c.doc.blocks.len(), 3, "{text}");
        assert_eq!((&c.doc.blocks[1].kind, &c.doc.blocks[1].text.text), (&BlockKind::Text, &was), "{text}");
    }
    // The caret before the end.
    let mut c = typed(BlockKind::Text, "```rust");
    let id = c.doc.blocks[1].id;
    c.set_sel(Sel::caret(Pos { block: id, offset: 3 }));
    c.split();
    assert_eq!((c.doc.blocks.len(), c.doc.blocks[1].text.text.as_str(), c.doc.blocks[2].text.text.as_str()), (3, "```", "rust"));
}

#[test]
fn backticks_make_no_code_block_outside_a_paragraph() {
    let kinds = [BlockKind::Bullet, BlockKind::Ordered, BlockKind::Todo { done: false }, BlockKind::Quote, BlockKind::Heading { level: 2 }];
    for kind in kinds {
        let mut c = typed(kind.clone(), "```rust");
        c.split();
        assert_eq!((&c.doc.blocks[1].kind, c.doc.blocks[1].text.text.as_str(), c.doc.blocks.len()), (&kind, "```rust", 3), "{kind:?}");
    }
    // In code: a new line in it.
    let mut c = typed(BlockKind::Code { lang: None }, "```rust");
    c.split();
    assert_eq!((c.doc.blocks.len(), c.doc.blocks[1].text.text.as_str()), (2, "```rust\n"));
    // In a table's cell the table stays a table.
    let mut c = typed(BlockKind::Text, "|a|b|");
    c.split();
    c.insert("```rust");
    c.split();
    let BlockKind::Table(t) = &c.doc.blocks[1].kind else { panic!("{:?}", c.doc.blocks[1].kind) };
    assert!(t.rows.iter().flatten().any(|cell| cell.text.text == "```rust"), "{t:?}");
    assert!(c.doc.blocks.iter().all(|b| !matches!(b.kind, BlockKind::Code { .. })));
}

/// ⇧Return is only a line break.
#[test]
fn shift_return_after_backticks_is_a_line_break() {
    let mut c = typed(BlockKind::Text, "```");
    c.line_break();
    assert_eq!((&c.doc.blocks[1].kind, c.doc.blocks[1].text.text.as_str()), (&BlockKind::Text, "```\n"));
}
