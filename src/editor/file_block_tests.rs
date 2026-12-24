//! A File block's row (vault-attachments.md): its name and size, and a
//! click opens it only as `store::files::open` allows, checked then.

use super::file_block::OPENED;
use crate::editor::Editor;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const ROW: BlockId = BlockId(5);

/// An editor on a note with a File block for `path` (in `assets/files/`
/// of a data folder of its own, holding `bytes` unless `None`).
fn open<'a>(cx: &'a mut TestAppContext, dir: &str, path: &str, bytes: Option<&[u8]>) -> (crate::persistence::TestDir, Entity<Editor>, &'a mut VisualTestContext) {
    let d = crate::persistence::TestDir::new(dir);
    if let Some(b) = bytes {
        let files = crate::persistence::assets_dir().join(learning_skills_store::files::DIR);
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join(path), b).unwrap();
    }
    OPENED.with(|o| o.borrow_mut().clear());
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut p = Block::new(BlockId(1), BlockKind::Text);
    p.text = RichText::plain("Before.");
    let f = Block::new(ROW, BlockKind::File { path: path.into(), name: "SYNC TEST talk".into() });
    let doc = Document { blocks: vec![p, f], ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.run_until_parked();
    (d, ed, cx)
}

fn click_row(cx: &mut VisualTestContext) {
    let r = cx.debug_bounds("file-row-5").expect("the row is drawn");
    cx.simulate_click(r.center(), Modifiers::none());
    cx.run_until_parked();
}

fn opened() -> Vec<Vec<String>> {
    OPENED.with(|o| o.borrow().clone())
}

#[gpui::test]
fn a_pdf_opens_in_the_default_app(cx: &mut TestAppContext) {
    let (_d, _ed, cx) = open(cx, "file-row-pdf", "ab12cd34-talk.pdf", Some(b"%PDF-1.7"));
    click_row(cx);
    let o = opened();
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].len(), 1, "open <path>, nothing else: {o:?}");
    assert!(o[0][0].ends_with("/assets/files/ab12cd34-talk.pdf"), "{o:?}");
}

#[gpui::test]
fn code_opens_in_textedit_never_its_default_handler(cx: &mut TestAppContext) {
    let (_d, _ed, cx) = open(cx, "file-row-lua", "ab12cd34-init.lua", Some(b"os.execute('x')"));
    click_row(cx);
    let o = opened();
    assert_eq!(&o[0][..2], ["-a", "TextEdit"]);
}

#[gpui::test]
fn a_file_that_isnt_what_its_name_says_is_only_shown_in_the_finder(cx: &mut TestAppContext) {
    let (_d, _ed, cx) = open(cx, "file-row-fake", "ab12cd34-talk.pdf", Some(b"#!/bin/sh\n"));
    click_row(cx);
    assert_eq!(opened()[0][0], "-R");
}

#[gpui::test]
fn a_missing_file_says_so_and_opens_nothing(cx: &mut TestAppContext) {
    let (_d, ed, cx) = open(cx, "file-row-gone", "ab12cd34-talk.pdf", None);
    click_row(cx);
    assert!(opened().is_empty());
    let notice = ed.read_with(cx, |ed, _| ed.notice.clone());
    assert!(notice.is_some_and(|n| n.starts_with("Couldn't open the file")), "says why");
}

/// A name from a synced note that tries to leave the folder opens nothing.
#[gpui::test]
fn a_path_out_of_the_folder_opens_nothing(cx: &mut TestAppContext) {
    let (_d, _ed, cx) = open(cx, "file-row-escape", "../library.db", None);
    click_row(cx);
    assert!(opened().is_empty());
}
