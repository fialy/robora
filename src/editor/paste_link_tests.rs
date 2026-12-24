//! A pasted `[[…]]` lands as a link wherever a plain paste would.

use super::{LinkIndex, NoteLink, set_index};
use learning_skills_core::{Block, BlockId, BlockKind, Library};
use learning_skills_core::RichText;

fn lib() -> Library {
    let mut l = Library::new();
    for title in ["Rust", "Other"] {
        l.add_for_tests(title, None);
    }
    l
}

/// A pasted `[[…]]` with no caret (a note not clicked into yet), or
/// with the caret on a picture: a link showing the title, where a plain
/// paste would land, in one undo step.
#[gpui::test]
fn a_link_pasted_with_no_caret_or_on_a_picture_is_a_link(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext;
    let _dir = crate::persistence::TestDir::new("paste-link-no-caret");
    let l = lib();
    let rust = l.roots().iter().copied().find(|&id| l.get(id).unwrap().title.text == "Rust").unwrap();
    let slug = l.slug(rust).unwrap().to_string();
    set_index(LinkIndex::build(&l, None));
    let mut above = Block::new(BlockId(1), BlockKind::Text);
    above.text = RichText::plain("Above.");
    let pic = Block::new(BlockId(2), BlockKind::Image { src: "x.png".into(), alt: None, width: None });
    let doc = learning_skills_core::Document { blocks: vec![above, pic], ..Default::default() };
    let ed = cx.new(|cx| crate::editor::Editor::with_doc(cx, doc));
    let link_block = |ed: &crate::editor::Editor| {
        let i = ed.core.doc.blocks.iter().position(|b| b.text.runs.iter().any(|r| r.marks.link.is_some()))?;
        let b = &ed.core.doc.blocks[i];
        Some((i, b.text.text.clone(), b.text.runs.iter().find_map(|r| r.marks.link.clone())?))
    };
    let want = |i| Some((i, "Rust".to_string(), NoteLink::note(&slug).url()));
    for text in ["[[Rust]]", &format!("[[{slug}]]")] {
        ed.update(cx, |ed, _| {
            ed.core.sel = None;
            assert!(ed.paste_link(text), "{text}: taken as a link");
            assert_eq!(link_block(ed), want(2), "{text}: at the note's end, after the picture");
            assert!(ed.core.undo());
            assert_eq!(ed.core.doc.blocks.len(), 2, "one undo step takes it all back");
            // The caret on the picture: a new paragraph after it.
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: BlockId(2), offset: 0 }));
            assert!(ed.paste_link(text));
            assert_eq!(link_block(ed), want(2), "{text}: after the picture");
            assert!(ed.core.undo());
        });
    }
    // A word selected: the link takes its place, as before.
    ed.update(cx, |ed, _| {
        let (a, b) = (learning_skills_core::editor::Pos { block: BlockId(1), offset: 0 }, learning_skills_core::editor::Pos { block: BlockId(1), offset: 5 });
        ed.core.sel = Some(learning_skills_core::editor::Sel { anchor: a, caret: b });
        assert!(ed.paste_link("[[Rust]]"));
        assert_eq!(ed.core.doc.blocks[0].text.text, "Rust.");
        assert_eq!(link_block(ed).map(|(i, _, url)| (i, url)), want(0).map(|(i, _, url)| (i, url)));
    });
    set_index(LinkIndex::default());
}

