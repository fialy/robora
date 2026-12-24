//! Editing one block at a time (`blocks.rs`).

use super::*;
use learning_skills_core::{BlockId, BlockKind};
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use learning_skills_store::open_in_memory;

fn temp_db(name: &str) -> String {
    let d = std::env::temp_dir().join(format!(
        "lsa-engine-blocks-{name}-{}-{}",
        std::process::id(),
        learning_skills_core::block::random_block_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db").to_string_lossy().into_owned()
}

pub(crate) fn engine(name: &str) -> Engine {
    Engine::open(temp_db(name), "Phone".into()).unwrap()
}

/// A note from Markdown; its uid.
fn note(e: &Engine, md: &str) -> String {
    let uid = e.create_note(None, "SYNC TEST blocks".into()).unwrap();
    e.set_markdown(uid.clone(), md.into()).unwrap();
    uid
}

/// The note's blocks as stored (ids, kinds, texts, depths, children).
fn blocks(e: &Engine, uid: &str) -> Vec<Block> {
    e.with(|s| Ok(s.lib.get(s.id(uid)?).unwrap().blocks.clone())).unwrap()
}

pub(crate) fn ids(e: &Engine, uid: &str) -> Vec<u64> {
    blocks(e, uid).iter().map(|b| b.id.0).collect()
}

pub(crate) fn texts(e: &Engine, uid: &str) -> Vec<String> {
    blocks(e, uid).iter().map(|b| b.text.text.clone()).collect()
}

/// Replace the note's blocks as the Mac might have made them.
fn put(e: &Engine, uid: &str, bs: Vec<Block>) {
    e.with(|s| {
        let id = s.id(uid)?;
        s.lib.get_mut(id).unwrap().blocks = bs;
        s.lib.mark_dirty(id);
        s.save()
    })
    .unwrap();
}

fn block(id: u64, kind: BlockKind, text: &str, depth: u8) -> Block {
    let mut b = Block::new(BlockId(id), kind);
    b.text = RichText::plain(text);
    b.depth = depth;
    b
}

/// Body changes waiting to go (edits to a note whose last change is still
/// unsent go into that change, so `sent_all` first).
fn body_changes(e: &Engine) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'body' AND sent = 0", [], |r| r.get(0))?)).unwrap()
}

/// As if everything recorded so far had gone to the hub.
fn sent_all(e: &Engine) {
    e.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1, pushed = 1", []).map(|_| ())?)).unwrap();
}

/// Everything but block `skip`: equal (ids and content).
fn same_except(before: &[Block], after: &[Block], skip: &[u64]) {
    let keep = |bs: &[Block]| bs.iter().filter(|b| !skip.contains(&b.id.0)).cloned().collect::<Vec<_>>();
    assert_eq!(keep(before), keep(after));
}

#[test]
fn saving_the_same_markdown_leaves_the_block_as_stored() {
    let e = engine("same-md");
    let uid = note(&e, "- item\n\nnext");
    let before = blocks(&e, &uid);
    let id = before[0].id.0;
    // The same block written another way: nothing to save.
    assert_eq!(e.set_block_markdown(uid.clone(), id, "* item".into(), None).unwrap(), vec![id]);
    assert_eq!(e.set_block_markdown(uid.clone(), id, "- item\n".into(), Some("- item".into())).unwrap(), vec![id]);
    assert_eq!(blocks(&e, &uid), before);
}

#[test]
fn a_block_reads_and_writes_as_its_own_markdown() {
    let e = engine("own");
    let uid = note(&e, "# Title\n\nsome **bold** text\n\n- one\n  - nested\n- [x] done\n\n```rust\nlet x = 1;\n```\n");
    let bs = blocks(&e, &uid);
    let md: Vec<String> = bs.iter().map(|b| e.block_markdown(uid.clone(), b.id.0).unwrap()).collect();
    // Its own Markdown, without the indentation it has in the note.
    assert_eq!(md, ["# Title", "some **bold** text", "- one", "- nested", "- [x] done", "```rust\nlet x = 1;\n```"]);
    assert!(bs.iter().all(|b| e.can_edit_block(uid.clone(), b.id.0).unwrap()));

    let before = blocks(&e, &uid);
    // Paired, so edits are recorded for sync.
    e.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-own"))?)).unwrap();
    sent_all(&e);
    let changes = body_changes(&e);
    let nested = bs[3].id.0;
    let got = e.set_block_markdown(uid.clone(), nested, "- nested, *edited*".into(), None).unwrap();
    assert_eq!(got, vec![nested], "keeps its id");
    let after = blocks(&e, &uid);
    assert_eq!(after[3].text.text, "nested, edited");
    assert_eq!(after[3].depth, 1, "keeps its place in the list");
    same_except(&before, &after, &[nested]);
    assert_eq!(body_changes(&e), changes + 1, "one NoteBodySet");
    let (payload, rev): (String, i64) = e
        .with(|s| {
            let p = s.conn.query_row("SELECT payload FROM pending_changes WHERE kind = 'body' AND sent = 0", [], |r| r.get(0))?;
            Ok((p, log::NoteSync::load(&s.conn, &uid)?.map_or(-1, |n| n.rev)))
        })
        .unwrap();
    let change = learning_skills_store::change::Change::from_json(&payload).unwrap();
    assert_eq!(change.base_rev, Some(rev), "made over the note's version");
    // The same text again: nothing recorded.
    e.set_block_markdown(uid.clone(), nested, "- nested, *edited*".into(), None).unwrap();
    assert_eq!(body_changes(&e), changes + 1);
    // modified_at moved.
    let modified = e.with(|s| Ok(s.lib.get(s.id(&uid)?).unwrap().modified_at)).unwrap();
    assert!(modified > 0);
}

#[test]
fn several_blocks_replace_one_the_first_keeping_its_id() {
    let e = engine("split");
    let uid = note(&e, "a\n\nb\n\nc\n");
    let before = blocks(&e, &uid);
    let b = before[1].id.0;
    let got = e.set_block_markdown(uid.clone(), b, "b1\n\nb2\n\n- b3".into(), None).unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], b);
    assert!(!before.iter().any(|x| got[1..].contains(&x.id.0)), "new ids");
    assert_eq!(texts(&e, &uid), ["a", "b1", "b2", "b3", "c"]);
    assert_eq!(blocks(&e, &uid)[3].kind, BlockKind::Bullet);
    same_except(&before, &blocks(&e, &uid), &got);
}

#[test]
fn a_split_keeps_the_children_under_the_first_block() {
    let e = engine("children");
    let uid = note(&e, "x\n");
    let mut callout = block(10, BlockKind::Callout, "note this", 0);
    callout.children = vec![block(11, BlockKind::Text, "inside", 0), block(12, BlockKind::Bullet, "point", 0)];
    put(&e, &uid, vec![block(1, BlockKind::Text, "before", 0), callout, block(2, BlockKind::Text, "after", 0)]);
    // A callout's own Markdown reads back as a quote: not the phone's to edit.
    assert!(!e.can_edit_block(uid.clone(), 10).unwrap());
    // Its children are, one by one.
    assert_eq!(e.block_markdown(uid.clone(), 12).unwrap(), "- point");
    e.set_block_markdown(uid.clone(), 11, "inside, edited\n\nand more".into(), None).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!(bs[1].children.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>(), ["inside, edited", "and more", "point"]);
    assert_eq!(bs[1].children[0].id.0, 11);

    // A quote with children: split, the children stay with the first.
    let mut quote = block(20, BlockKind::Quote, "said", 0);
    quote.children = vec![block(21, BlockKind::Text, "kid", 0)];
    put(&e, &uid, vec![quote, block(3, BlockKind::Text, "end", 0)]);
    let got = e.set_block_markdown(uid.clone(), 20, "> said one\n\n> said two".into(), None).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!((bs[0].id.0, bs[0].text.text.as_str()), (20, "said one"));
    assert_eq!(bs[0].children.len(), 1);
    assert_eq!(bs[0].children[0].id.0, 21);
    assert_eq!((bs[1].id.0, bs[1].text.text.as_str(), bs[1].children.len()), (got[1], "said two", 0));
}

#[test]
fn empty_markdown_deletes_but_a_note_keeps_one_paragraph() {
    let e = engine("empty");
    let uid = note(&e, "a\n\nb\n");
    let [a, b] = ids(&e, &uid)[..] else { panic!() };
    assert_eq!(e.set_block_markdown(uid.clone(), a, "  \n".into(), None).unwrap(), Vec::<u64>::new());
    assert_eq!(ids(&e, &uid), [b]);
    // The last one: an empty paragraph stays (the same block, emptied).
    e.delete_block(uid.clone(), b).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!(bs.len(), 1);
    assert_eq!((bs[0].kind.clone(), bs[0].text.text.as_str()), (BlockKind::Text, ""));
    e.set_block_markdown(uid.clone(), bs[0].id.0, String::new(), None).unwrap();
    assert_eq!(blocks(&e, &uid).len(), 1);
}

#[test]
fn insert_delete_tick_and_kind_leave_the_rest_alone() {
    let e = engine("ops");
    let uid = note(&e, "a\n\n- [ ] task\n\n- item\n\nz\n");
    let before = blocks(&e, &uid);
    let [a, task, item, z] = ids(&e, &uid)[..] else { panic!() };

    // After a block, at its depth; first when `after` is None.
    let n = e.insert_block_after(uid.clone(), Some(item), "- ".into()).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!(bs[3].id.0, n);
    assert_eq!((bs[3].kind.clone(), bs[3].text.text.as_str()), (BlockKind::Bullet, ""));
    same_except(&before, &bs, &[n]);
    let top = e.insert_block_after(uid.clone(), None, "first".into()).unwrap();
    assert_eq!(ids(&e, &uid)[0], top);
    e.delete_block(uid.clone(), top).unwrap();
    e.delete_block(uid.clone(), n).unwrap();
    assert_eq!(blocks(&e, &uid), before);

    // Ticking: right away, only that block.
    e.set_todo_done(uid.clone(), task, true).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!(bs[1].kind, BlockKind::Todo { done: true });
    same_except(&before, &bs, &[task]);
    assert!(e.set_todo_done(uid.clone(), a, true).is_err(), "not a todo");
    e.set_todo_done(uid.clone(), task, false).unwrap();

    // Another kind, the text kept.
    e.set_block_kind(uid.clone(), z, BlockKindChoice::Heading { level: 2 }).unwrap();
    e.set_block_kind(uid.clone(), item, BlockKindChoice::Paragraph).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!((bs[3].kind.clone(), bs[3].text.text.as_str()), (BlockKind::Heading { level: 2 }, "z"));
    assert_eq!((bs[2].kind.clone(), bs[2].text.text.as_str()), (BlockKind::Text, "item"));
    same_except(&before, &bs, &[z, item]);
}

#[test]
fn joining_a_block_to_the_one_above() {
    let e = engine("join");
    let uid = note(&e, "**bold** start\n\nand *end*\n\n- item\n\n```\ncode\n```\n");
    let [p1, p2, item, code] = ids(&e, &uid)[..] else { panic!() };
    assert_eq!(e.join_with_previous(uid.clone(), p2).unwrap(), p1);
    assert_eq!(e.block_markdown(uid.clone(), p1).unwrap(), "**bold** startand *end*");
    assert_eq!(ids(&e, &uid), [p1, item, code]);
    // A list item joins a paragraph; code doesn't join.
    e.join_with_previous(uid.clone(), item).unwrap();
    assert_eq!(texts(&e, &uid)[0], "bold startand enditem");
    assert!(e.join_with_previous(uid.clone(), code).is_err());
    assert!(e.join_with_previous(uid.clone(), p1).is_err(), "nothing above");
}

#[test]
fn indent_and_outdent_take_the_nested_items_along() {
    let e = engine("indent");
    let uid = note(&e, "- a\n- b\n  - c\n    - c2\n- d\n");
    let depths = |e: &Engine| blocks(e, &uid).iter().map(|b| (b.text.text.clone(), b.depth)).collect::<Vec<_>>();
    let [a, b, c, _, d] = ids(&e, &uid)[..] else { panic!() };
    let before = blocks(&e, &uid);
    e.indent_block(uid.clone(), b).unwrap();
    assert_eq!(depths(&e), [("a".into(), 0), ("b".into(), 1), ("c".into(), 2), ("c2".into(), 3), ("d".into(), 0)]);
    assert_eq!(ids(&e, &uid), ids_of(&before));
    // No deeper than one under the block above.
    e.indent_block(uid.clone(), b).unwrap();
    assert_eq!(blocks(&e, &uid)[1].depth, 1);
    // The first item can't be indented.
    e.indent_block(uid.clone(), a).unwrap();
    assert_eq!(blocks(&e, &uid)[0].depth, 0);
    e.outdent_block(uid.clone(), b).unwrap();
    assert_eq!(blocks(&e, &uid), before);
    // Out from under its parent: its own items come along.
    e.outdent_block(uid.clone(), c).unwrap();
    assert_eq!(depths(&e), [("a".into(), 0), ("b".into(), 0), ("c".into(), 0), ("c2".into(), 1), ("d".into(), 0)]);
    e.outdent_block(uid.clone(), d).unwrap();
    assert_eq!(blocks(&e, &uid)[4].depth, 0, "already out");
    // Headings don't indent.
    let h = note(&e, "# h\n\n# h2\n");
    let h2 = ids(&e, &h)[1];
    e.indent_block(h.clone(), h2).unwrap();
    assert_eq!(blocks(&e, &h)[1].depth, 0);
    // Deleting a parent item: its items move up one, still valid Markdown.
    e.delete_block(uid.clone(), c).unwrap();
    assert_eq!(blocks(&e, &uid).iter().find(|x| x.text.text == "c2").unwrap().depth, 0);
}

fn ids_of(bs: &[Block]) -> Vec<u64> {
    bs.iter().map(|b| b.id.0).collect()
}

#[test]
fn moving_a_block_up_and_down() {
    let e = engine("move");
    let uid = note(&e, "a\n\nb\n\nc\n");
    let before = blocks(&e, &uid);
    let [a, b, c] = ids(&e, &uid)[..] else { panic!() };
    e.move_block(uid.clone(), c, Some(a)).unwrap();
    assert_eq!(ids(&e, &uid), [c, a, b]);
    e.move_block(uid.clone(), c, None).unwrap();
    assert_eq!(blocks(&e, &uid), before);
    e.move_block(uid.clone(), a, Some(c)).unwrap();
    assert_eq!(ids(&e, &uid), [b, a, c]);
    assert!(e.move_block(uid.clone(), a, Some(a)).is_ok(), "before itself: nothing");
    assert!(e.move_block(uid.clone(), 999, None).is_err());
}

#[test]
fn pictures_tables_and_what_doesnt_read_back_are_refused() {
    let e = engine("refuse");
    let uid = note(&e, "text\n\n![a cat](0badf00d-cat.png)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nmore\n");
    let bs = blocks(&e, &uid);
    let [t, img, table, more] = ids_of(&bs)[..] else { panic!("{bs:?}") };
    assert!(!e.can_edit_block(uid.clone(), img).unwrap());
    assert!(!e.can_edit_block(uid.clone(), table).unwrap());
    for id in [img, table] {
        assert!(matches!(e.set_block_markdown(uid.clone(), id, "x".into(), None), Err(EngineError::NotEditable { .. })));
        assert!(matches!(e.join_with_previous(uid.clone(), id), Err(EngineError::NotEditable { .. })));
        assert!(matches!(e.set_block_kind(uid.clone(), id, BlockKindChoice::Paragraph), Err(EngineError::NotEditable { .. })));
    }
    // The text around the picture: editable, the picture untouched.
    e.set_block_markdown(uid.clone(), t, "text, edited".into(), None).unwrap();
    e.set_block_markdown(uid.clone(), more, "more, edited".into(), None).unwrap();
    let after = blocks(&e, &uid);
    assert_eq!(after[1], bs[1]);
    assert_eq!(after[2], bs[2]);
    // A block whose own Markdown changes it (spaces Markdown drops).
    put(&e, &uid, vec![block(5, BlockKind::Text, "  starts with spaces", 0), block(6, BlockKind::Text, "fine", 0)]);
    assert!(!e.can_edit_block(uid.clone(), 5).unwrap());
    assert!(e.can_edit_block(uid.clone(), 6).unwrap());
    // The views say the phone may open both: a paragraph opens as runs,
    // which keep the spaces (split-next-to-a-space.md, step 2).
    let v = e.note(uid.clone()).unwrap();
    assert_eq!(v.blocks.iter().map(|b| b.editable).collect::<Vec<_>>(), [true, true]);
}

// ---- through a fake hub ----

/// The Mac: a store on the same fake hub.
pub(crate) struct Mac {
    pub(crate) conn: rusqlite::Connection,
    pub(crate) t: FakeTransport,
}

impl Mac {
    pub(crate) fn new(hub: &learning_skills_hub::SharedHub, library: &str) -> Mac {
        let conn = open_in_memory().unwrap();
        write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
        log::enable_sync(&conn, Some(library)).unwrap();
        Mac { conn, t: FakeTransport::new(hub.clone()) }
    }

    pub(crate) fn sync(&self) {
        learning_skills_sync::sync_once(&self.conn, &self.t).unwrap();
    }

    pub(crate) fn texts(&self, uid: &str) -> Vec<String> {
        let id: i64 = self.conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).unwrap();
        read_library(&self.conn).unwrap().get(DocId(id as u64)).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect()
    }

    pub(crate) fn rename(&self, uid: &str, title: &str) {
        let id: i64 = self.conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).unwrap();
        let mut lib = read_library(&self.conn).unwrap();
        lib.set_title(DocId(id as u64), title.to_string());
        save_changes_in(&self.conn, &mut lib, learning_skills_store::now()).unwrap();
    }

    /// A note made on the Mac, a long one; its uid.
    pub(crate) fn create(&self, title: &str, body: &str) -> String {
        let mut lib = read_library(&self.conn).unwrap();
        let id = lib.create_note(title, None).unwrap();
        let blocks = learning_skills_core::format::markdown::from_markdown(body);
        lib.get_mut(id).unwrap().blocks = blocks;
        lib.mark_dirty(id);
        save_changes_in(&self.conn, &mut lib, learning_skills_store::now()).unwrap();
        self.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap()
    }

    /// A picture block showing `name` at the end of note `uid`, the
    /// picture recorded as on the hub.
    pub(crate) fn with_picture(&self, uid: &str, name: &str) {
        let id: i64 = self.conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).unwrap();
        let mut lib = read_library(&self.conn).unwrap();
        let b = learning_skills_core::Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Image { src: name.into(), alt: None, width: None });
        lib.get_mut(DocId(id as u64)).unwrap().blocks.push(b);
        lib.mark_dirty(DocId(id as u64));
        save_changes_in(&self.conn, &mut lib, learning_skills_store::now()).unwrap();
    }

    pub(crate) fn edit(&self, uid: &str, i: usize, text: &str) {
        let id: i64 = self.conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).unwrap();
        let mut lib = read_library(&self.conn).unwrap();
        lib.get_mut(DocId(id as u64)).unwrap().blocks[i].text = RichText::plain(text);
        lib.mark_dirty(DocId(id as u64));
        save_changes_in(&self.conn, &mut lib, learning_skills_store::now()).unwrap();
    }
}

/// A phone engine and a Mac on one fake hub, sharing a note of six
/// paragraphs.
pub(crate) fn pair() -> (Engine, Mac, FakeTransport, String) {
    let hub = fake_hub("lib-b");
    let phone = engine("phone");
    phone.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-b"))?)).unwrap();
    let pt = FakeTransport::new(hub.clone());
    let mac = Mac::new(&hub, "lib-b");
    let uid = note(&phone, "p1\n\np2\n\np3\n\np4\n\np5\n\np6\n");
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(mac.texts(&uid), ["p1", "p2", "p3", "p4", "p5", "p6"]);
    (phone, mac, pt, uid)
}

#[test]
fn a_phone_block_edit_and_a_mac_edit_elsewhere_merge_without_conflict() {
    let (phone, mac, pt, uid) = pair();
    let b2 = ids(&phone, &uid)[1];
    phone.set_block_markdown(uid.clone(), b2, "p2 from the phone".into(), None).unwrap();
    mac.edit(&uid, 4, "p5 from the Mac");
    mac.sync();
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(r.conflicts, 0);
    mac.sync();
    let want = ["p1", "p2 from the phone", "p3", "p4", "p5 from the Mac", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    assert_eq!(mac.texts(&uid), want);
    assert_eq!(ids(&phone, &uid)[1], b2);
}

#[test]
fn the_same_block_edited_on_both_keeps_both() {
    let (phone, mac, pt, uid) = pair();
    let b2 = ids(&phone, &uid)[1];
    phone.set_block_markdown(uid.clone(), b2, "p2 phone".into(), None).unwrap();
    mac.edit(&uid, 1, "p2 Mac");
    mac.sync();
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(r.conflicts, 1);
    mac.sync();
    let want = ["p1", "p2 phone", "↳ also edited on Mac: p2 Mac", "p3", "p4", "p5", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    assert_eq!(mac.texts(&uid), want);
}

/// A sync changed the block while it was open on the phone: the phone's
/// text is saved against what it started from, and the Mac's is kept
/// right below it.
#[test]
fn a_block_saved_after_a_sync_changed_it_keeps_both() {
    let (phone, mac, pt, uid) = pair();
    let b2 = ids(&phone, &uid)[1];
    let base = phone.block_markdown(uid.clone(), b2).unwrap();
    mac.edit(&uid, 1, "p2 Mac");
    mac.edit(&uid, 4, "p5 Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(texts(&phone, &uid)[1], "p2 Mac");
    // Saved over the text it started from.
    let got = phone.set_block_markdown(uid.clone(), b2, "p2 typed on the phone".into(), Some(base.clone())).unwrap();
    assert_eq!(got[0], b2);
    assert_eq!(texts(&phone, &uid), ["p1", "p2 typed on the phone", "↳ also edited on Mac: p2 Mac", "p3", "p4", "p5 Mac", "p6"]);
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(mac.texts(&uid), texts(&phone, &uid));
    // Written another way but the same: not a change underneath.
    let b4 = ids(&phone, &uid)[4];
    phone.set_block_markdown(uid.clone(), b4, "p4 *typed*".into(), None).unwrap();
    phone.set_block_markdown(uid.clone(), b4, "p4 _typed_ more".into(), Some("p4 _typed_".into())).unwrap();
    assert_eq!(texts(&phone, &uid)[4], "p4 typed more");
    assert_eq!(texts(&phone, &uid).len(), 7);
    // Unchanged underneath: saved as usual, no extra line.
    let b5 = ids(&phone, &uid)[5];
    let base5 = phone.block_markdown(uid.clone(), b5).unwrap();
    phone.set_block_markdown(uid.clone(), b5, "p5 Mac, and phone".into(), Some(base5)).unwrap();
    assert_eq!(texts(&phone, &uid).len(), 7);
    // Not typed over (the text is what it started from): the Mac's stays.
    let b1 = ids(&phone, &uid)[0];
    mac.edit(&uid, 0, "p1 Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    phone.set_block_markdown(uid.clone(), b1, "p1".into(), Some("p1".into())).unwrap();
    assert_eq!(texts(&phone, &uid)[0], "p1 Mac");
}

#[test]
fn a_picture_next_to_an_edited_block_stays_as_it_is() {
    let (phone, mac, pt, uid) = pair();
    let b2 = ids(&phone, &uid)[1];
    let pic = phone.add_picture(uid.clone(), Some(b2), learning_skills_hub::testing::TINY_PNG.to_vec(), "png".into(), None).unwrap();
    let before = blocks(&phone, &uid).into_iter().find(|b| b.id.0 == pic).unwrap();
    phone.set_block_markdown(uid.clone(), b2, "p2, next to a picture".into(), None).unwrap();
    phone.insert_block_after(uid.clone(), Some(pic), "after the picture".into()).unwrap();
    let bs = blocks(&phone, &uid);
    assert_eq!(bs[2], before);
    assert_eq!(bs[3].text.text, "after the picture");
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(mac.texts(&uid)[1..4], ["p2, next to a picture".to_string(), String::new(), "after the picture".into()]);
}

/// A session running on the Mac reaches the phone, where it's read-only:
/// it's never the phone's open session, so the phone's start, pause, stop,
/// visits and 12-hour end never touch it.
#[test]
fn a_running_session_synced_from_another_device_is_not_this_devices_and_never_ends_here() {
    let (phone, mac, pt, uid) = pair();
    // On the Mac, started 13 hours ago and still running.
    let started = learning_skills_store::now() - 13 * 3600;
    let id = learning_skills_store::study::start_session_in(&mac.conn, "On the Mac", started).unwrap();
    let mac_uid: String = mac.conn.query_row("SELECT uid FROM study_sessions WHERE id = ?", [id], |r| r.get(0)).unwrap();
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();

    let ended_here = || -> Option<i64> {
        phone.with(|s| Ok(s.conn.query_row("SELECT ended FROM study_sessions WHERE uid = ?", [&mac_uid], |r| r.get(0))?)).unwrap()
    };
    let listed = phone.study_sessions().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].name.as_str(), listed[0].ended, listed[0].device.as_deref()), ("On the Mac", None, Some("Mac")));
    assert!(phone.study_current().unwrap().is_none(), "not the phone's open session");
    assert!(phone.study_pause().is_err() && phone.study_stop().is_err(), "nothing of the phone's to pause or stop");
    assert!(!phone.study_visit(uid.clone()).unwrap(), "a visit isn't recorded in it");
    assert_eq!(ended_here(), None, "and the 12-hour end didn't end it");

    // The phone's own session runs next to it, and stops alone.
    let own = phone.study_start("On the phone".into()).unwrap();
    assert_ne!(own.id, listed[0].id);
    assert_eq!(own.device, None);
    assert!(phone.study_visit(uid).unwrap());
    phone.study_stop().unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(ended_here(), None, "the Mac's session is still running on the phone");
    let on_mac: Option<i64> = mac.conn.query_row("SELECT ended FROM study_sessions WHERE id = ?", [id], |r| r.get(0)).unwrap();
    assert_eq!(on_mac, None, "and on the Mac");

    // A session the Mac started just now (not stale): still not the
    // phone's, and the phone's start makes its own instead of resuming it.
    let recent = learning_skills_store::study::start_session_in(&mac.conn, "Just now on the Mac", learning_skills_store::now()).unwrap();
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert!(phone.study_current().unwrap().is_none(), "the Mac's running session isn't the phone's open one");
    let started = phone.study_start("Mine".into()).unwrap();
    assert_eq!((started.name.as_str(), started.device.as_deref()), ("Mine", None), "a new session of the phone's");
    let recent_uid: String = mac.conn.query_row("SELECT uid FROM study_sessions WHERE id = ?", [recent], |r| r.get(0)).unwrap();
    let paused: Option<i64> = phone
        .with(|s| Ok(s.conn.query_row("SELECT paused_at FROM study_sessions WHERE uid = ?", [&recent_uid], |r| r.get(0))?))
        .unwrap();
    phone.study_pause().unwrap();
    let paused_after: Option<i64> = phone
        .with(|s| Ok(s.conn.query_row("SELECT paused_at FROM study_sessions WHERE uid = ?", [&recent_uid], |r| r.get(0))?))
        .unwrap();
    assert_eq!((paused, paused_after), (None, None), "the phone's pause paused its own, not the Mac's");
}

/// Backspace at a block's start, by the editors' one rule
/// (`learning_skills_core::block::backspace_at_start`): a formatted block
/// becomes a paragraph first, its text and id kept; a paragraph joins the
/// block above; the first block stays.
#[test]
fn backspace_at_a_blocks_start_makes_it_plain_text_first() {
    let e = engine("backspace-start");
    for (md, shown) in [
        ("## Head", "Head"),
        ("- two", "two"),
        ("1. two", "two"),
        ("- [x] two", "two"),
        ("> two", "two"),
        ("```\nlet x\n```", "let x"),
    ] {
        let uid = note(&e, &format!("one\n\n{md}\n"));
        let [p, b] = ids(&e, &uid)[..] else { panic!("{md}") };
        assert_eq!(e.backspace_at_start(uid.clone(), b, false).unwrap(), BackspaceDone::ToText, "{md}");
        let bs = blocks(&e, &uid);
        assert_eq!(ids(&e, &uid), [p, b], "{md}: the id stays");
        assert_eq!((bs[1].kind.clone(), bs[1].text.text.as_str()), (BlockKind::Text, shown), "{md}");
        // A second Backspace joins it to the block above.
        assert_eq!(e.backspace_at_start(uid.clone(), b, false).unwrap(), BackspaceDone::Joined { into: p }, "{md}");
        assert_eq!(texts(&e, &uid), [format!("one{shown}")], "{md}");
    }
}

#[test]
fn backspace_at_the_start_of_a_list_item_keeps_the_item_above() {
    let e = engine("backspace-list");
    let uid = note(&e, "- one\n- two\n");
    let [one, two] = ids(&e, &uid)[..] else { panic!() };
    assert_eq!(e.backspace_at_start(uid.clone(), two, false).unwrap(), BackspaceDone::ToText);
    let bs = blocks(&e, &uid);
    assert_eq!((bs[0].kind.clone(), bs[0].text.text.as_str()), (BlockKind::Bullet, "one"));
    assert_eq!((bs[1].kind.clone(), bs[1].text.text.as_str()), (BlockKind::Text, "two"));
    assert_eq!(e.backspace_at_start(uid.clone(), two, false).unwrap(), BackspaceDone::Joined { into: one });
    assert_eq!(e.block_markdown(uid.clone(), one).unwrap(), "- onetwo");
}

#[test]
fn backspace_at_the_start_of_a_paragraph() {
    let e = engine("backspace-plain");
    let uid = note(&e, "first\n\nsecond\n");
    let [p1, p2] = ids(&e, &uid)[..] else { panic!() };
    // The first block: nothing, and nothing written.
    let before = blocks(&e, &uid);
    assert_eq!(e.backspace_at_start(uid.clone(), p1, false).unwrap(), BackspaceDone::Nothing);
    assert_eq!(blocks(&e, &uid), before);
    assert_eq!(e.backspace_at_start(uid.clone(), p2, false).unwrap(), BackspaceDone::Joined { into: p1 });
    assert_eq!(texts(&e, &uid), ["firstsecond"]);
}

/// The phone doesn't save a block it emptied: `cleared` says so, and the
/// rule applies to the empty block, not to its last saved text.
#[test]
fn backspace_at_the_start_of_an_emptied_block() {
    let e = engine("backspace-empty");
    let uid = note(&e, "- one\n- typed then deleted\n");
    let [one, two] = ids(&e, &uid)[..] else { panic!() };
    assert_eq!(e.backspace_at_start(uid.clone(), two, true).unwrap(), BackspaceDone::ToText);
    assert_eq!(texts(&e, &uid), ["one", ""]);
    assert_eq!(e.backspace_at_start(uid.clone(), two, true).unwrap(), BackspaceDone::Joined { into: one });
    assert_eq!(texts(&e, &uid), ["one"]);

    // An emptied paragraph under code goes; the code stays as it is.
    let uid = note(&e, "```\nlet x\n```\n\nwas here\n");
    let [code, p] = ids(&e, &uid)[..] else { panic!() };
    assert_eq!(e.backspace_at_start(uid.clone(), p, true).unwrap(), BackspaceDone::Joined { into: code });
    assert_eq!(e.block_markdown(uid.clone(), code).unwrap(), "```\nlet x\n```");
    // Text under code doesn't join it.
    let uid = note(&e, "```\nlet x\n```\n\ntext\n");
    let p = ids(&e, &uid)[1];
    assert_eq!(e.backspace_at_start(uid.clone(), p, false).unwrap(), BackspaceDone::Nothing);
    assert_eq!(texts(&e, &uid), ["let x", "text"]);
}

#[test]
fn backspace_just_under_a_divider_removes_it() {
    let e = engine("backspace-divider");
    let uid = note(&e, "above\n\n---\n\n- below\n");
    let [a, _, b] = ids(&e, &uid)[..] else { panic!() };
    assert_eq!(e.backspace_at_start(uid.clone(), b, false).unwrap(), BackspaceDone::RemovedPrevious);
    assert_eq!(ids(&e, &uid), [a, b]);
    assert_eq!(blocks(&e, &uid)[1].kind, BlockKind::Bullet, "only the divider went");
}

/// A nested item's Backspace keeps its depth: an indented paragraph, the
/// same blocks the Mac's editor (`Core::backspace`) makes from the same
/// note.
#[test]
fn backspace_at_a_nested_items_start_keeps_its_depth_as_on_the_mac() {
    use learning_skills_core::{Core, Pos, Sel};
    let e = engine("backspace-nested");
    let uid = note(&e, "- one\n  - two\n");
    let [_, two] = ids(&e, &uid)[..] else { panic!() };
    let before = blocks(&e, &uid);
    assert_eq!(before[1].depth, 1, "the note has a nested item");

    let mut mac = Core::new(Document { blocks: before.clone(), ..Default::default() });
    mac.sel = Some(Sel::caret(Pos { block: BlockId(two), offset: 0 }));
    mac.backspace();

    assert_eq!(e.backspace_at_start(uid.clone(), two, false).unwrap(), BackspaceDone::ToText);
    let after = blocks(&e, &uid);
    let shape = |bs: &[Block]| bs.iter().map(|b| (b.id, b.kind.clone(), b.depth, b.text.text.clone())).collect::<Vec<_>>();
    assert_eq!(shape(&after), shape(&mac.doc.blocks), "the phone and the Mac disagree");
    assert_eq!((after[1].kind.clone(), after[1].depth), (BlockKind::Text, 1));
}

// Runs: the block's own text with its marks, read and saved as runs
// (`block_runs`, `set_block_runs`).

fn plain(text: &str) -> Run {
    Run { text: text.into(), bold: false, italic: false, code: false, strike: false, link: None, web: false }
}

fn web(text: &str) -> Run {
    Run { web: true, ..plain(text) }
}

fn shown(e: &Engine, uid: &str) -> Vec<Vec<Run>> {
    e.note(uid.to_string()).unwrap().blocks.into_iter().map(|b| b.runs).collect()
}

// A web address written out (core's `links::web_addresses`, as on the
// Mac): marked `web` where the note is shown, so the phone can open it.
// Only shown: the note's text stays as it is.

#[test]
fn a_web_address_written_out_is_shown_as_one() {
    let e = engine("web-shown");
    let uid = note(&e, "see https://example.org/a, then **bold http://x.io**\n");
    assert_eq!(
        shown(&e, &uid)[0],
        vec![plain("see "), web("https://example.org/a"), plain(", then "), bold("bold "), Run { web: true, ..bold("http://x.io") }],
        "the closing comma isn't part of it; a mark stays on its piece"
    );
}

#[test]
fn an_address_in_code_or_in_a_link_isnt_marked() {
    let e = engine("web-code-link");
    let uid = note(&e, "`https://a.org` and [site](https://b.org) and https\n");
    assert!(shown(&e, &uid)[0].iter().all(|r| !r.web), "{:?}", shown(&e, &uid)[0]);
}

#[test]
fn saving_the_shown_runs_leaves_the_note_as_it_was() {
    let e = engine("web-save");
    let md = "- read https://example.org/a_b?c=1 (and https://x.io).\n";
    let uid = note(&e, md);
    let before = e.markdown(uid.clone()).unwrap();
    let id = ids(&e, &uid)[0];
    let runs = shown(&e, &uid)[0].clone();
    assert!(runs.iter().any(|r| r.web), "nothing marked: {runs:?}");
    e.set_block_runs(uid.clone(), id, runs, None).unwrap();
    assert_eq!(e.markdown(uid).unwrap(), before, "a bare address became a link");
}

#[test]
fn the_runs_being_edited_are_never_marked() {
    let e = engine("web-edit");
    let uid = note(&e, "go to https://example.org now\n");
    let id = ids(&e, &uid)[0];
    assert_eq!(e.block_runs(uid, id).unwrap(), vec![plain("go to https://example.org now")]);
}

fn bold(text: &str) -> Run {
    Run { bold: true, ..plain(text) }
}

fn linked(text: &str, to: &str) -> Run {
    Run { link: Some(to.into()), ..plain(text) }
}

#[test]
fn block_runs_are_the_blocks_own_text_with_its_marks() {
    let e = engine("runs-read");
    let uid = note(&e, "- a **bold** [site](https://example.com) and [[some-note|a note]]\n  - child\n");
    let item = ids(&e, &uid)[0];
    assert_eq!(
        e.block_runs(uid.clone(), item).unwrap(),
        vec![plain("a "), bold("bold"), plain(" "), linked("site", "https://example.com"), plain(" and "), linked("a note", "note:some-note")],
        "without the item's \"- \" or its child"
    );
}

#[test]
fn set_block_runs_keeps_the_blocks_id_kind_depth_and_children() {
    let e = engine("runs-save");
    // A list nests by depth: "two" is at depth 1, "three" under it.
    let uid = note(&e, "- one\n  - two\n    - three\n");
    let two = ids(&e, &uid)[1];
    let got = e.set_block_runs(uid.clone(), two, vec![plain("two, "), bold("bold"), plain(" now")], None).unwrap();
    assert_eq!(got, vec![two]);
    let b = &blocks(&e, &uid)[1];
    assert_eq!((b.id.0, b.kind.clone(), b.depth), (two, BlockKind::Bullet, 1));
    assert_eq!(e.markdown(uid).unwrap().trim(), "- one\n  - two, **bold** now\n    - three");
    // A quote holds its children: they stay.
    let uid = note(&e, "x\n");
    let mut q = block(7001, BlockKind::Quote, "quoted", 0);
    q.children.push(block(7002, BlockKind::Text, "inside", 0));
    put(&e, &uid, vec![q.clone()]);
    let (qid, kids) = (q.id.0, q.children.clone());
    e.set_block_runs(uid.clone(), qid, vec![plain("quoted, "), bold("changed")], None).unwrap();
    let q = &blocks(&e, &uid)[0];
    assert_eq!((q.id.0, q.kind.clone(), &q.children), (qid, BlockKind::Quote, &kids));
    assert_eq!(q.text.text, "quoted, changed");
}

#[test]
fn the_same_runs_split_another_way_change_nothing() {
    let e = engine("runs-same");
    let uid = note(&e, "**hello world** and more\n");
    let id = ids(&e, &uid)[0];
    let before = blocks(&e, &uid);
    let stamp = e.with(|s| Ok(s.lib.get(s.id(&uid)?).unwrap().modified_at)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let split = vec![bold("hello "), bold("world"), plain(""), plain(" and"), plain(" more")];
    assert_eq!(e.set_block_runs(uid.clone(), id, split, None).unwrap(), vec![id]);
    assert_eq!(blocks(&e, &uid), before, "stored exactly as it was");
    assert_eq!(e.with(|s| Ok(s.lib.get(s.id(&uid)?).unwrap().modified_at)).unwrap(), stamp, "not saved again");
}

/// Runs aren't Markdown: text with no Markdown form is saved, and stays
/// editable on the phone.
#[test]
fn runs_with_no_markdown_form_are_saved_and_stay_editable() {
    let e = engine("runs-no-md");
    let uid = note(&e, "a b\n");
    let id = ids(&e, &uid)[0];
    let odd = vec![plain("a"), Run { italic: true, ..plain(" b ") }, plain("# not a heading")];
    e.set_block_runs(uid.clone(), id, odd.clone(), None).unwrap();
    assert_eq!(e.block_runs(uid.clone(), id).unwrap(), odd);
    assert_eq!(blocks(&e, &uid)[0].kind, BlockKind::Text);
}

#[test]
fn empty_runs_empty_the_block_but_keep_it() {
    let e = engine("runs-empty");
    let uid = note(&e, "one\n\ntwo\n");
    let two = ids(&e, &uid)[1];
    assert_eq!(e.set_block_runs(uid.clone(), two, vec![], None).unwrap(), vec![two]);
    assert_eq!(texts(&e, &uid), ["one", ""]);
    // Typing in a heading, a list item or a todo can empty it too.
    let uid = note(&e, "# head\n\n- item\n\n- [ ] todo\n\n> quote\n");
    for id in ids(&e, &uid) {
        assert_eq!(e.set_block_runs(uid.clone(), id, vec![], None).unwrap(), vec![id]);
        assert_eq!(e.set_block_runs(uid.clone(), id, vec![plain("back")], None).unwrap(), vec![id]);
    }
    assert_eq!(texts(&e, &uid), ["back"; 4]);
}

#[test]
fn set_block_runs_refuses_what_the_phone_cant_edit() {
    let e = engine("runs-refuse");
    let uid = note(&e, "one\n\n![a cat](cat.png)\n");
    let pic = ids(&e, &uid)[1];
    assert!(matches!(e.set_block_runs(uid.clone(), pic, vec![plain("x")], None), Err(EngineError::NotEditable { .. })));
    assert!(matches!(e.block_runs(uid.clone(), pic), Err(EngineError::NotEditable { .. })));
    // Underlined on the Mac: runs can't hold it, so neither reads nor writes.
    let one = ids(&e, &uid)[0];
    let mut bs = blocks(&e, &uid);
    bs[0].text.runs[0].marks.underline = true;
    put(&e, &uid, bs);
    assert!(matches!(e.block_runs(uid.clone(), one), Err(EngineError::NotEditable { .. })));
    assert!(matches!(e.set_block_runs(uid.clone(), one, vec![plain("x")], None), Err(EngineError::NotEditable { .. })));
    assert!(matches!(e.set_block_runs(uid.clone(), 12345, vec![plain("x")], None), Err(EngineError::NotFound)));
}

#[test]
fn set_block_runs_against_a_base_merges_three_ways() {
    let e = engine("runs-base");
    let uid = note(&e, "one\n\ntwo\n\nthree\n");
    let [_, two, three] = ids(&e, &uid)[..] else { panic!() };
    // Unchanged underneath: an ordinary save.
    let base = e.block_runs(uid.clone(), two).unwrap();
    e.set_block_runs(uid.clone(), two, vec![plain("two, "), bold("mine")], Some(base)).unwrap();
    assert_eq!(texts(&e, &uid), ["one", "two, mine", "three"]);
    // Changed underneath, and typed over: both kept, ours first.
    let base = e.block_runs(uid.clone(), three).unwrap();
    let mut bs = blocks(&e, &uid);
    bs[2].text = RichText::plain("three, from the Mac");
    put(&e, &uid, bs);
    let got = e.set_block_runs(uid.clone(), three, vec![plain("three, from the phone")], Some(base.clone())).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], three);
    assert_eq!(texts(&e, &uid), ["one", "two, mine", "three, from the phone", "↳ also edited on another device: three, from the Mac"]);
    // Changed underneath, not typed over: theirs stays.
    let base = e.block_runs(uid.clone(), two).unwrap();
    let mut bs = blocks(&e, &uid);
    bs[1].text = RichText::plain("two, from the Mac");
    put(&e, &uid, bs);
    e.set_block_runs(uid.clone(), two, base.clone(), Some(base)).unwrap();
    assert_eq!(texts(&e, &uid)[1], "two, from the Mac");
}

/// The block is open on the phone and being typed in when a sync brings
/// the Mac's edit to it: the phone's save keeps both, on both devices.
#[test]
fn a_remote_edit_to_the_block_being_typed_in_keeps_both() {
    let (phone, mac, pt, uid) = pair();
    let b2 = ids(&phone, &uid)[1];
    let opened = phone.block_runs(uid.clone(), b2).unwrap();
    // Typing: saved once as the phone goes.
    phone.set_block_runs(uid.clone(), b2, vec![plain("p2 typ")], Some(opened.clone())).unwrap();
    let typed = phone.block_runs(uid.clone(), b2).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    // Meanwhile on the Mac, and a sync round: the phone has nothing
    // unsent, so the Mac's text comes in under the open field.
    mac.edit(&uid, 1, "p2 Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(texts(&phone, &uid)[1], "p2 Mac");
    // The phone saves the next keys against what it last saved.
    let got = phone.set_block_runs(uid.clone(), b2, vec![plain("p2 typing "), bold("on")], Some(typed)).unwrap();
    assert_eq!(got[0], b2);
    assert_eq!(got.len(), 2, "the Mac's version below ours");
    assert_eq!(texts(&phone, &uid), ["p1", "p2 typing on", "↳ also edited on Mac: p2 Mac", "p3", "p4", "p5", "p6"]);
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(mac.texts(&uid), texts(&phone, &uid), "the same on both");
    assert!(mac.texts(&uid).iter().any(|x| x.contains("p2 Mac")));
}

// Several blocks at once (the iPhone's block selection). Each call is one
// `edit_blocks`, so one write; an unknown id changes nothing.

#[test]
fn copying_blocks_gives_the_macs_plain_text_and_markdown_in_note_order() {
    let e = engine("blocks-copy");
    let uid = note(&e, "# Title\n\nsome **bold** text\n\n- one\n  - two\n- three\n\n![a cat](cat.png)\n\nlast\n");
    let id = ids(&e, &uid);
    // Asked for out of order, and one twice: note order, each once.
    let picked = vec![id[5], id[1], id[3], id[1], id[4]];
    assert_eq!(e.blocks_text(uid.clone(), picked.clone()).unwrap(), "some bold text\ntwo\nthree\n![a cat](cat.png)");
    // Depths kept relative to the shallowest: "two" stays under nothing.
    assert_eq!(e.blocks_markdown(uid.clone(), picked).unwrap(), "some **bold** text\n\n- two\n- three\n\n![a cat](cat.png)");
    assert_eq!(e.blocks_markdown(uid.clone(), vec![id[2], id[3], id[4]]).unwrap(), "- one\n  - two\n- three");
    assert!(matches!(e.blocks_text(uid.clone(), vec![id[0], 999]), Err(EngineError::NotFound)));
    assert_eq!(e.blocks_text(uid, vec![]).unwrap(), "");
}

#[test]
fn deleting_blocks_takes_only_those_named_or_none() {
    let e = engine("blocks-delete");
    let uid = note(&e, "one\n\n- two\n  - nested\n\nthree\n\nfour\n");
    let id = ids(&e, &uid);
    let seen = e.block_fingerprints(uid.clone(), vec![id[4], id[1]]).unwrap();
    e.delete_blocks(uid.clone(), vec![id[4], id[1]], seen).unwrap();
    assert_eq!(texts(&e, &uid), ["one", "nested", "three"], "the nested item moves up");
    // An unknown id: nothing deleted.
    assert!(matches!(e.delete_blocks(uid.clone(), vec![id[0], 999], vec![]), Err(EngineError::NotFound)));
    assert_eq!(texts(&e, &uid).len(), 3);
    // All of them: the note keeps one empty paragraph.
    let all = ids(&e, &uid);
    let seen = e.block_fingerprints(uid.clone(), all.clone()).unwrap();
    e.delete_blocks(uid.clone(), all, seen).unwrap();
    assert_eq!(texts(&e, &uid), [""]);
}

#[test]
fn duplicating_blocks_puts_copies_after_the_last_one_with_new_ids() {
    let e = engine("blocks-dup");
    let uid = note(&e, "one\n\n- two\n  - nested\n\nthree\n");
    let id = ids(&e, &uid);
    let made = e.duplicate_blocks(uid.clone(), vec![id[3], id[0]]).unwrap();
    assert_eq!(texts(&e, &uid), ["one", "two", "nested", "three", "one", "three"]);
    assert_eq!(made, ids(&e, &uid)[4..].to_vec());
    assert!(made.iter().all(|m| !id.contains(m)), "new ids");
    // After a list item: after its nested items too, at its own depth.
    let made = e.duplicate_blocks(uid.clone(), vec![id[1]]).unwrap();
    assert_eq!(texts(&e, &uid)[..4], ["one", "two", "nested", "two"]);
    let b = &blocks(&e, &uid)[3];
    assert_eq!((b.id.0, b.kind.clone(), b.depth), (made[0], BlockKind::Bullet, 0));
}

#[test]
fn moving_blocks_keeps_their_order() {
    let e = engine("blocks-move");
    let uid = note(&e, "a\n\nb\n\nc\n\nd\n\ne\n");
    let id = ids(&e, &uid);
    // d and b, in that order asked: they arrive as b, d.
    e.move_blocks(uid.clone(), vec![id[3], id[1]], Some(id[0])).unwrap();
    assert_eq!(texts(&e, &uid), ["b", "d", "a", "c", "e"]);
    // To the end, in note order: b is above a, so b first.
    e.move_blocks(uid.clone(), vec![id[0], id[1]], None).unwrap();
    assert_eq!(texts(&e, &uid), ["d", "c", "e", "b", "a"]);
    // Down one: before the block after the next.
    e.move_blocks(uid.clone(), vec![id[3]], Some(id[4])).unwrap();
    assert_eq!(texts(&e, &uid), ["c", "d", "e", "b", "a"]);
    // Before one of themselves: nothing moves.
    e.move_blocks(uid.clone(), vec![id[2], id[3]], Some(id[3])).unwrap();
    assert_eq!(texts(&e, &uid), ["c", "d", "e", "b", "a"]);
    assert!(matches!(e.move_blocks(uid.clone(), vec![id[0]], Some(999)), Err(EngineError::NotFound)));
    assert!(matches!(e.move_blocks(uid.clone(), vec![999], None), Err(EngineError::NotFound)));
    assert_eq!(ids(&e, &uid), [id[2], id[3], id[4], id[1], id[0]], "ids kept");
}

fn shape(e: &Engine, uid: &str) -> Vec<(String, u8)> {
    blocks(e, uid).iter().map(|b| (b.text.text.clone(), b.depth)).collect()
}

fn rows(r: &[(&str, u8)]) -> Vec<(String, u8)> {
    r.iter().map(|(t, d)| (t.to_string(), *d)).collect()
}

#[test]
fn a_moved_list_item_takes_its_nested_items_along() {
    let e = engine("blocks-move-nested");
    let uid = note(&e, "top\n\n- p\n  - c1\n  - c2\n- q\n");
    let id = ids(&e, &uid);
    assert_eq!(shape(&e, &uid), rows(&[("top", 0), ("p", 0), ("c1", 1), ("c2", 1), ("q", 0)]));
    // p before top: c1 and c2 come too, still under p.
    e.move_blocks(uid.clone(), vec![id[1]], Some(id[0])).unwrap();
    assert_eq!(shape(&e, &uid), rows(&[("p", 0), ("c1", 1), ("c2", 1), ("top", 0), ("q", 0)]));
    // The row menu's one-block move, the same.
    e.move_block(uid.clone(), id[1], None).unwrap();
    assert_eq!(shape(&e, &uid), rows(&[("top", 0), ("q", 0), ("p", 0), ("c1", 1), ("c2", 1)]));
    assert_eq!(ids(&e, &uid), [id[0], id[4], id[1], id[2], id[3]], "ids kept");
}

#[test]
fn a_parent_and_its_own_child_both_ticked_move_once() {
    let e = engine("blocks-move-parent-child");
    let uid = note(&e, "top\n\n- p\n  - c1\n  - c2\n- q\n");
    let id = ids(&e, &uid);
    // p and c2 ticked (asked child first): c2 goes with p, not on its own.
    e.move_blocks(uid.clone(), vec![id[3], id[1]], Some(id[0])).unwrap();
    assert_eq!(shape(&e, &uid), rows(&[("p", 0), ("c1", 1), ("c2", 1), ("top", 0), ("q", 0)]));
    // Two items, in note order, each with its own.
    let uid = note(&e, "- a\n  - a1\n- b\n  - b1\n- z\n");
    let id = ids(&e, &uid);
    e.move_blocks(uid.clone(), vec![id[2], id[0]], None).unwrap();
    assert_eq!(shape(&e, &uid), rows(&[("z", 0), ("a", 0), ("a1", 1), ("b", 0), ("b1", 1)]));
}

#[test]
fn moving_a_block_before_its_own_nested_item_does_nothing() {
    let e = engine("blocks-move-into-itself");
    let uid = note(&e, "- p\n  - c1\n  - c2\n- q\n");
    let id = ids(&e, &uid);
    let was = shape(&e, &uid);
    e.move_blocks(uid.clone(), vec![id[0]], Some(id[2])).unwrap();
    assert_eq!(shape(&e, &uid), was);
    e.move_block(uid.clone(), id[0], Some(id[1])).unwrap();
    assert_eq!(shape(&e, &uid), was);
    assert_eq!(ids(&e, &uid), id);
}

#[test]
fn turning_blocks_into_a_kind_does_all_or_none() {
    let e = engine("blocks-kind");
    let uid = note(&e, "one\n\n# two\n\n- three\n\n![a cat](cat.png)\n");
    let id = ids(&e, &uid);
    e.set_blocks_kind(uid.clone(), vec![id[0], id[1], id[2]], BlockKindChoice::Todo).unwrap();
    assert!(blocks(&e, &uid)[..3].iter().all(|b| b.kind == BlockKind::Todo { done: false }));
    // A picture among them: nothing changes.
    let before = blocks(&e, &uid);
    assert!(matches!(e.set_blocks_kind(uid.clone(), vec![id[0], id[3]], BlockKindChoice::Quote), Err(EngineError::NotEditable { .. })));
    assert_eq!(blocks(&e, &uid), before);
}

#[test]
fn toggling_a_mark_on_blocks_adds_it_unless_all_have_it() {
    let e = engine("blocks-mark");
    let uid = note(&e, "**one**\n\ntwo\n\n```\ncode\n```\n\n![a cat](cat.png)\n");
    let id = ids(&e, &uid);
    let bold = |e: &Engine| blocks(e, &uid).iter().map(|b| b.text.all_marks(0..b.text.text.len(), |m| m.bold)).collect::<Vec<_>>();
    // Not all bold (two isn't; code and pictures don't count): all get it.
    e.toggle_mark_blocks(uid.clone(), id.clone(), Mark::Bold).unwrap();
    assert_eq!(bold(&e)[..2], [true, true]);
    assert_eq!(blocks(&e, &uid)[2].text.runs.iter().filter(|r| r.marks.bold).count(), 0, "code stays plain");
    // All bold now: it comes off.
    e.toggle_mark_blocks(uid.clone(), vec![id[0], id[1]], Mark::Bold).unwrap();
    assert_eq!(bold(&e)[..2], [false, false]);
    e.toggle_mark_blocks(uid.clone(), vec![id[1]], Mark::Italic).unwrap();
    assert!(e.block_runs(uid.clone(), id[1]).unwrap()[0].italic);
    assert!(matches!(e.toggle_mark_blocks(uid, vec![999], Mark::Bold), Err(EngineError::NotFound)));
}

// A deferred delete (the iPhone's Undo window) says what it saw: a block
// changed since, by a sync or anyone, is kept and named, not dropped.

#[test]
fn a_delete_keeps_a_block_a_sync_changed_since_it_was_seen() {
    let (phone, mac, pt, uid) = pair();
    let id = ids(&phone, &uid);
    // p2 and p3 hidden on the phone; meanwhile the Mac edits p3, and it syncs.
    let seen = phone.block_fingerprints(uid.clone(), vec![id[1], id[2]]).unwrap();
    mac.edit(&uid, 2, "p3 edited on the Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    // The Undo window ends.
    let kept = phone.delete_blocks(uid.clone(), vec![id[1], id[2]], seen).unwrap();
    assert_eq!(kept, vec![id[2]]);
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    let want = ["p1", "p3 edited on the Mac", "p4", "p5", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    assert_eq!(mac.texts(&uid), want, "kept on both");
}

#[test]
fn a_delete_of_blocks_unchanged_since_they_were_seen_deletes_them() {
    let e = engine("seen-same");
    let uid = note(&e, "one\n\ntwo\n\nthree\n");
    let id = ids(&e, &uid);
    let seen = e.block_fingerprints(uid.clone(), vec![id[2], id[0]]).unwrap();
    assert_eq!(seen.iter().map(|s| s.id).collect::<Vec<_>>(), [id[0], id[2]], "note order");
    assert_eq!(e.delete_blocks(uid.clone(), vec![id[0], id[2]], seen).unwrap(), Vec::<u64>::new());
    assert_eq!(texts(&e, &uid), ["two"]);
}

#[test]
fn a_delete_keeps_a_picture_replaced_or_a_kind_changed_since() {
    let e = engine("seen-changed");
    let uid = note(&e, "one\n\n![a cat](cat.png)\n\n- item\n\nlast\n");
    let id = ids(&e, &uid);
    let seen = e.block_fingerprints(uid.clone(), vec![id[1], id[2], id[3]]).unwrap();
    // On the Mac: the picture replaced, the item turned into a todo.
    let mut bs = blocks(&e, &uid);
    bs[1].kind = BlockKind::Image { src: "dog.png".into(), alt: Some("a cat".into()), width: None };
    bs[2].kind = BlockKind::Todo { done: false };
    put(&e, &uid, bs);
    let kept = e.delete_blocks(uid.clone(), vec![id[1], id[2], id[3]], seen).unwrap();
    assert_eq!(kept, vec![id[1], id[2]]);
    assert_eq!(ids(&e, &uid), [id[0], id[1], id[2]]);
    // Alt text alone counts too.
    let seen = e.block_fingerprints(uid.clone(), vec![id[1]]).unwrap();
    let mut bs = blocks(&e, &uid);
    bs[1].kind = BlockKind::Image { src: "dog.png".into(), alt: Some("a dog".into()), width: None };
    put(&e, &uid, bs);
    assert_eq!(e.delete_blocks(uid.clone(), vec![id[1]], seen).unwrap(), vec![id[1]]);
    // A block with no fingerprint among those seen: kept, to be safe.
    let seen = e.block_fingerprints(uid.clone(), vec![id[0]]).unwrap();
    assert_eq!(e.delete_blocks(uid.clone(), vec![id[0], id[2]], seen).unwrap(), vec![id[2]]);
    assert_eq!(ids(&e, &uid), [id[1], id[2]]);
}

/// Neovim's path: a picture whose alt has brackets and a backslash, out as
/// Markdown and back in, keeps its alt and its block id.
#[test]
fn a_pictures_alt_with_brackets_survives_markdown_with_its_id() {
    let e = engine("alt-brackets");
    let uid = note(&e, "Before.");
    let alt = r"a [b] c\d";
    e.with(|s| {
        let id = s.id(&uid)?;
        let doc = s.lib.get_mut(id).unwrap();
        doc.blocks.push(Block::new(BlockId(4242), BlockKind::Image { src: "cat.png".into(), alt: Some(alt.into()), width: None }));
        s.lib.mark_dirty(id);
        s.save()
    })
    .unwrap();
    let md = e.markdown(uid.clone()).unwrap();
    e.set_markdown(uid.clone(), md.clone()).unwrap();
    let pic = blocks(&e, &uid).into_iter().find(|b| matches!(b.kind, BlockKind::Image { .. })).expect("still a picture");
    assert_eq!(pic.id, BlockId(4242), "the same block: {md}");
    assert_eq!(pic.kind, BlockKind::Image { src: "cat.png".into(), alt: Some(alt.into()), width: None }, "{md}");
}

/// Neovim's edit path (`editor_markdown`, then `set_markdown_since` from
/// it): another block edited; a picture whose alt has brackets stays, with
/// its alt and id.
#[test]
fn a_neovim_edit_of_another_block_keeps_a_picture_whose_alt_has_brackets() {
    let e = engine("alt-brackets-nvim");
    let uid = note(&e, "Before.");
    let alt = r"a [b] c\d";
    e.with(|s| {
        let id = s.id(&uid)?;
        let doc = s.lib.get_mut(id).unwrap();
        doc.blocks.push(Block::new(BlockId(4243), BlockKind::Image { src: "cat.png".into(), alt: Some(alt.into()), width: None }));
        s.lib.mark_dirty(id);
        s.save()
    })
    .unwrap();
    let base = e.editor_markdown(uid.clone()).unwrap();
    assert!(base.contains("Before."), "{base}");
    let edited = base.replace("Before.", "Before, edited in Neovim.");
    e.set_markdown_since(uid.clone(), edited, Some(base.clone())).unwrap();
    let bs = blocks(&e, &uid);
    assert_eq!(bs[0].text.text, "Before, edited in Neovim.");
    let pic = bs.iter().find(|b| matches!(b.kind, BlockKind::Image { .. })).unwrap_or_else(|| panic!("the picture is gone: {base}"));
    assert_eq!(pic.id, BlockId(4243));
    assert_eq!(pic.kind, BlockKind::Image { src: "cat.png".into(), alt: Some(alt.into()), width: None });
}

/// A recording above the paragraph: a finished one goes, as a divider
/// does; one that runs (on the Mac) stays, and the paragraph too. Words
/// hidden in one, more than its name, are a paragraph once it's gone.
#[test]
fn backspace_just_under_a_recording() {
    use learning_skills_core::BlockId;
    let e = engine("backspace-recording");
    let made = |src: &str, hidden: &str| {
        let uid = note(&e, "above\n\nbelow\n");
        e.with(|s| {
            let id = s.id(&uid)?;
            let mut clip = Block::new(BlockId(777), BlockKind::Audio { src: src.into(), duration_s: 3. });
            clip.text = RichText::plain(hidden);
            s.lib.get_mut(id).unwrap().blocks.insert(1, clip);
            s.save()
        })
        .unwrap();
        let below = ids(&e, &uid)[2];
        (uid, below)
    };
    let (uid, below) = made("/x/a.m4a", "");
    assert_eq!(e.backspace_at_start(uid.clone(), below, false).unwrap(), BackspaceDone::RemovedPrevious);
    assert_eq!(texts(&e, &uid), ["above", "below"]);
    let (uid, below) = made("", "");
    assert_eq!(e.backspace_at_start(uid.clone(), below, false).unwrap(), BackspaceDone::Nothing);
    assert_eq!(texts(&e, &uid), ["above", "", "below"]);
    let (uid, below) = made("/x/a.m4a", "Lecture 3");
    e.backspace_at_start(uid.clone(), below, false).unwrap();
    assert_eq!(texts(&e, &uid), ["above", "below"], "its name goes with it");
    let (uid, below) = made("/x/a.m4a", "my notes\nmore");
    e.backspace_at_start(uid.clone(), below, false).unwrap();
    assert_eq!(texts(&e, &uid), ["above", "my notes\nmore", "below"]);
    assert_eq!(blocks(&e, &uid)[1].kind, BlockKind::Text);
}

/// A recording shows its name, as on the Mac; one without a name (and no
/// file here to date it), "Recording".
#[test]
fn a_recording_shows_its_name_not_audio_clip() {
    let e = engine("clip-label");
    let uid = note(&e, "above\n");
    e.with(|s| {
        let id = s.id(&uid)?;
        for (n, name) in ["Lecture 3", ""].iter().enumerate() {
            let mut clip = Block::new(BlockId(700 + n as u64), BlockKind::Audio { src: "/Users/me/audio/a.m4a".into(), duration_s: 3. });
            clip.text = RichText::plain(*name);
            s.lib.get_mut(id).unwrap().blocks.push(clip);
        }
        s.save()
    })
    .unwrap();
    let labels: Vec<_> = e.note(uid).unwrap().blocks[1..].iter().map(|b| b.kind.clone()).collect();
    let on_the_way = Some(crate::RECORDING_ON_THE_WAY.to_string());
    assert_eq!(
        labels,
        [
            BlockKindView::Recording { name: "Lecture 3".into(), duration_s: 3., file: None, waiting: on_the_way.clone() },
            BlockKindView::Recording { name: "Recording".into(), duration_s: 3., file: None, waiting: on_the_way },
        ]
    );
}

/// Every delete of several blocks says what was seen when it was chosen:
/// there's no way to call it without (`seen` isn't optional), so a block
/// changed meanwhile, by a sync or anyone, is always kept.
#[test]
fn a_delete_of_several_blocks_always_says_what_it_saw() {
    let _: fn(&Engine, String, Vec<u64>, Vec<SeenBlock>) -> Result<Vec<u64>, EngineError> = Engine::delete_blocks;
}

// Indent and Outdent in block selection (`indent_blocks`): one write, each
// ticked block moved once with its nested items, by the one-block rule.

#[test]
fn a_ticked_parent_and_its_ticked_child_are_indented_once() {
    let e = engine("indent-parent-child");
    let uid = note(&e, "- a\n- b\n  - c\n- d\n");
    let id = ids(&e, &uid);
    // b and c ticked (child first): c goes with b, not again on its own.
    assert_eq!(e.indent_blocks(uid.clone(), vec![id[2], id[1]], true).unwrap(), 2);
    assert_eq!(shape(&e, &uid), rows(&[("a", 0), ("b", 1), ("c", 2), ("d", 0)]));
    // And back: outdent the same two.
    assert_eq!(e.indent_blocks(uid.clone(), vec![id[1], id[2]], false).unwrap(), 2);
    assert_eq!(shape(&e, &uid), rows(&[("a", 0), ("b", 0), ("c", 1), ("d", 0)]));
}

#[test]
fn nothing_moves_when_none_is_a_list_item() {
    let e = engine("indent-none");
    let uid = note(&e, "# Head\n\n> quoted\n\n- a\n");
    let id = ids(&e, &uid);
    let before = blocks(&e, &uid);
    let stamp = e.with(|s| Ok(s.lib.get(s.id(&uid)?).unwrap().modified_at)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(e.indent_blocks(uid.clone(), vec![id[0], id[1]], true).unwrap(), 0);
    assert_eq!(blocks(&e, &uid), before);
    assert_eq!(e.with(|s| Ok(s.lib.get(s.id(&uid)?).unwrap().modified_at)).unwrap(), stamp, "saved with nothing changed");
}

#[test]
fn only_the_ones_that_can_move_are_counted() {
    let e = engine("indent-some");
    let uid = note(&e, "- a\n- b\n- c\n\n# Head\n");
    let id = ids(&e, &uid);
    // a is first in the note (nothing to go under); the heading isn't a
    // list item; b and c can.
    assert_eq!(e.indent_blocks(uid.clone(), vec![id[0], id[1], id[2], id[3]], true).unwrap(), 2);
    assert_eq!(shape(&e, &uid), rows(&[("a", 0), ("b", 1), ("c", 1), ("Head", 0)]));
}

#[test]
fn an_indent_keeps_the_ids_so_a_sync_sees_moves() {
    let e = engine("indent-sync");
    let uid = note(&e, "- a\n- b\n- c\n");
    let id = ids(&e, &uid);
    e.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-own"))?)).unwrap();
    sent_all(&e);
    let changes = body_changes(&e);
    e.indent_blocks(uid.clone(), vec![id[1], id[2]], true).unwrap();
    assert_eq!(ids(&e, &uid), id, "the same blocks, not deleted and made again");
    assert_eq!(body_changes(&e), changes + 1, "one change for the whole selection");
}

#[test]
fn indent_blocks_says_when_a_block_isnt_there() {
    let e = engine("indent-missing");
    let uid = note(&e, "- a\n- b\n");
    let before = blocks(&e, &uid);
    assert!(matches!(e.indent_blocks(uid.clone(), vec![ids(&e, &uid)[1], 999], true), Err(EngineError::NotFound)));
    assert_eq!(blocks(&e, &uid), before, "all or nothing");
}

#[test]
fn ticked_siblings_are_outdented_each_on_its_own() {
    let e = engine("outdent-siblings");
    let uid = note(&e, "- a\n  - b\n  - c\n");
    let id = ids(&e, &uid);
    // b out first: c, its sibling, isn't "under" b afterwards.
    assert_eq!(e.indent_blocks(uid.clone(), vec![id[1], id[2]], false).unwrap(), 2);
    assert_eq!(shape(&e, &uid), rows(&[("a", 0), ("b", 0), ("c", 0)]));
}

#[test]
fn a_parent_whose_nested_item_is_at_the_deepest_level_stays() {
    use learning_skills_core::block::MAX_INDENT_DEPTH;
    let e = engine("indent-deepest");
    let uid = note(&e, "x\n");
    // "first", then "parent" with a chain of nested items down to the
    // deepest level: indenting the parent would take the last one past it.
    let mut bs = vec![block(9000, BlockKind::Bullet, "first", 0), block(9001, BlockKind::Bullet, "parent", 0)];
    bs.extend((1..=MAX_INDENT_DEPTH).map(|d| block(9001 + d as u64, BlockKind::Bullet, "nested", d)));
    put(&e, &uid, bs);
    let before = blocks(&e, &uid);
    assert_eq!(e.indent_blocks(uid.clone(), vec![9001], true).unwrap(), 0);
    e.indent_block(uid.clone(), 9001).unwrap();
    assert_eq!(blocks(&e, &uid), before, "a nested item went past the deepest level");
}

/// Clocks are in milliseconds: one rename strictly after another.
fn later() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

/// The Mac renamed first, the phone later: the phone's stays, and the
/// report says the Mac's was dropped.
#[test]
fn an_earlier_title_from_the_mac_is_reported_as_dropped() {
    let (phone, mac, pt, uid) = pair();
    mac.rename(&uid, "Plants");
    mac.sync();
    later();
    phone.rename(uid.clone(), "Trees".into()).unwrap();
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(r.titles_dropped, [TitleDrop { uid: uid.clone(), kept: "Trees".into(), dropped: "Plants".into(), device: "Mac".into() }]);
    assert_eq!(phone.tree().unwrap().iter().find(|n| n.uid == uid).unwrap().title, "Trees");
}

/// The phone renamed first and pushed it in this round; the Mac's is
/// later: the Mac's wins, and the report says the phone's was dropped.
#[test]
fn our_title_pushed_this_round_and_dropped_is_reported() {
    let (phone, mac, pt, uid) = pair();
    phone.rename(uid.clone(), "Trees".into()).unwrap();
    later();
    mac.rename(&uid, "Plants");
    mac.sync();
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(r.titles_dropped, [TitleDrop { uid: uid.clone(), kept: "Plants".into(), dropped: "Trees".into(), device: "Mac".into() }]);
    assert_eq!(phone.tree().unwrap().iter().find(|n| n.uid == uid).unwrap().title, "Plants");
}

/// A plain rename on the Mac: nothing to say.
#[test]
fn an_ordinary_rename_reports_nothing() {
    let (phone, mac, pt, uid) = pair();
    mac.rename(&uid, "Plants");
    mac.sync();
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert!(r.titles_dropped.is_empty());
}

/// Two events for one note in a round: only the last counts, whose kept
/// title is the one the note has now (title-dropped-notice.md, step 3).
#[test]
fn only_the_last_drop_per_note_is_reported() {
    use learning_skills_sync::Event;
    let ev = |kept: &str, dropped: &str| Event::TitleDropped { uid: "n1".into(), kept: kept.into(), dropped: dropped.into(), device: "Mac".into() };
    let other = Event::TitleDropped { uid: "n2".into(), kept: "B".into(), dropped: "b".into(), device: "Mac".into() };
    let got = titles_dropped(&[ev("Trees", "Plants"), other, ev("Shrubs", "Trees")]);
    let uids: Vec<&str> = got.iter().map(|d| d.uid.as_str()).collect();
    assert_eq!(uids, ["n1", "n2"], "one per note, in the order first seen");
    assert_eq!((got[0].kept.as_str(), got[0].dropped.as_str()), ("Shrubs", "Trees"));
}

/// A block edit that changes nothing (the last block deleted again, a
/// todo ticked that was ticked) leaves nothing unsaved: otherwise the
/// next sync reads the whole library again.
#[test]
fn a_block_edit_that_changes_nothing_leaves_nothing_unsaved() {
    let e = engine("nothing");
    let uid = note(&e, "one\n");
    let only = ids(&e, &uid)[0];
    e.delete_block(uid.clone(), only).unwrap();
    e.delete_block(uid.clone(), only).unwrap();
    assert!(e.with(|s| Ok(s.lib.is_clean())).unwrap(), "deleting the empty last block again left it unsaved");
    let todo = note(&e, "- [x] done\n");
    let t = ids(&e, &todo)[0];
    e.set_todo_done(todo.clone(), t, true).unwrap();
    assert!(e.with(|s| Ok(s.lib.is_clean())).unwrap(), "ticking a ticked todo left it unsaved");
}

/// What the phone is told (split-next-to-a-space.md, step 2): a block it
/// edits as runs reads editable even when its Markdown wouldn't read back
/// (an edge space); a kind it doesn't edit as runs keeps the Markdown
/// gate; a Mac-only mark is still refused.
#[test]
fn the_view_says_editable_for_a_block_the_phone_edits_as_runs() {
    let e = engine("view-editable");
    let uid = note(&e, "x\n");
    let mut under = block(3, BlockKind::Text, "underlined", 0);
    under.text.runs[0].marks.underline = true;
    let code = block(2, BlockKind::Code { lang: None }, "x ", 0);
    let code_gate = crate::blocks::editable(&code);
    put(&e, &uid, vec![block(1, BlockKind::Text, "a b ", 0), code, under]);
    let v = e.note(uid.clone()).unwrap();
    let flags: Vec<bool> = v.blocks.iter().map(|b| b.editable).collect();
    assert_eq!(flags, [true, code_gate, false], "a b  / code \"x \" / underlined");
    assert!(!crate::blocks::editable(&blocks(&e, &uid)[0]), "the Markdown gate itself still refuses \"a b \"");
}

/// swift-api-gaps.md §3: the table view and its two actions.
mod tables {
    use super::*;

    fn table_note(e: &Engine) -> (String, u64) {
        let uid = note(e, "before\n\n| a | **b** |\n|---|---|\n| c | d |\n| e | f |\n");
        let id = ids(e, &uid)[1];
        (uid, id)
    }

    fn widths_of(e: &Engine, uid: &str, id: u64) -> Option<Vec<f32>> {
        e.table(uid.into(), id).unwrap().widths
    }

    fn set_widths(e: &Engine, uid: &str, id: u64, w: Vec<f32>) {
        e.edit_table(uid, id, |t| t.widths = Some(w)).unwrap();
    }

    #[test]
    fn the_table_reads_its_cells_header_and_widths() {
        let e = engine("tbl-read");
        let (uid, id) = table_note(&e);
        let t = e.table(uid.clone(), id).unwrap();
        assert!(t.header);
        assert_eq!(t.widths, None);
        let cells: Vec<Vec<String>> = t.rows.iter().map(|r| r.iter().map(|c| c.iter().map(|run| run.text.as_str()).collect()).collect()).collect();
        assert_eq!(cells, [["a", "b"], ["c", "d"], ["e", "f"]]);
        assert!(t.rows[0][1][0].bold);
    }

    #[test]
    fn the_header_row_goes_on_and_off_through_the_store() {
        let e = engine("tbl-header");
        let (uid, id) = table_note(&e);
        let md = e.block_markdown(uid.clone(), id).unwrap();
        e.set_table_header(uid.clone(), id, false).unwrap();
        let path = e.with(|s| Ok(s.db_path.to_string_lossy().into_owned())).unwrap();
        drop(e);
        let e = Engine::open(path.clone(), "Phone".into()).unwrap();
        assert!(!e.table(uid.clone(), id).unwrap().header, "saved");
        e.set_table_header(uid.clone(), id, false).unwrap();
        assert!(!e.table(uid.clone(), id).unwrap().header, "a value, not a toggle");
        e.set_table_header(uid.clone(), id, true).unwrap();
        drop(e);
        let e = Engine::open(path, "Phone".into()).unwrap();
        assert!(e.table(uid.clone(), id).unwrap().header);
        assert_eq!(e.block_markdown(uid, id).unwrap(), md, "the cells as they were");
    }

    #[test]
    fn distribute_keeps_the_total() {
        let e = engine("tbl-even");
        let (uid, id) = table_note(&e);
        e.distribute_table_columns(uid.clone(), id).unwrap();
        assert_eq!(widths_of(&e, &uid, id), Some(vec![120., 120.]), "the default width each, from the content");
        set_widths(&e, &uid, id, vec![100., 300.]);
        e.distribute_table_columns(uid.clone(), id).unwrap();
        assert_eq!(widths_of(&e, &uid, id), Some(vec![200., 200.]));
        set_widths(&e, &uid, id, vec![60., 60.]);
        e.distribute_table_columns(uid.clone(), id).unwrap();
        assert_eq!(widths_of(&e, &uid, id), Some(vec![80., 80.]), "never under the narrowest");
    }

    #[test]
    fn the_markdown_is_unchanged_by_either() {
        let e = engine("tbl-md");
        let (uid, id) = table_note(&e);
        let before = e.editor_markdown(uid.clone()).unwrap();
        e.set_table_header(uid.clone(), id, false).unwrap();
        e.distribute_table_columns(uid.clone(), id).unwrap();
        e.set_table_header(uid.clone(), id, true).unwrap();
        assert_eq!(e.editor_markdown(uid).unwrap(), before);
    }

    #[test]
    fn a_block_that_isnt_a_table_is_refused_and_unknown_ones_not_found() {
        let e = engine("tbl-refuse");
        let (uid, _) = table_note(&e);
        let text = ids(&e, &uid)[0];
        for r in [e.table(uid.clone(), text).map(drop), e.set_table_header(uid.clone(), text, false), e.distribute_table_columns(uid.clone(), text)] {
            assert!(matches!(&r, Err(EngineError::NotEditable { reason }) if reason == NOT_A_TABLE), "{r:?}");
        }
        assert!(matches!(e.table(uid.clone(), 999), Err(EngineError::NotFound)));
        assert!(matches!(e.set_table_header("nope".into(), text, true), Err(EngineError::NotFound)));
    }
}
