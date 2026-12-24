use super::*;
use learning_skills_core::BlockId;
use std::sync::atomic::{AtomicUsize, Ordering};

fn temp_db(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("lsa-engine-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db").to_string_lossy().into_owned()
}

fn engine(name: &str) -> Engine {
    Engine::open(temp_db(name), "Test phone".into()).unwrap()
}

#[test]
fn notes_are_created_edited_moved_and_deleted_in_tree_order() {
    let e = engine("tree");
    let a = e.create_note(None, "A".into()).unwrap();
    let b = e.create_note(None, "B".into()).unwrap();
    let a1 = e.create_note(Some(a.clone()), "A1".into()).unwrap();
    let rows = e.tree().unwrap();
    let titles: Vec<(String, u32)> = rows.iter().map(|r| (r.title.clone(), r.depth)).collect();
    assert_eq!(titles, [("A".to_string(), 0), ("A1".into(), 1), ("B".into(), 0)]);
    assert!(rows[0].has_children);
    assert_eq!(rows[1].parent_uid.as_deref(), Some(a.as_str()));

    e.move_note(b.clone(), None, Some(a.clone())).unwrap();
    e.move_note(a1.clone(), Some(b.clone()), None).unwrap();
    e.rename(a.clone(), "A!".into()).unwrap();
    let titles: Vec<String> = e.tree().unwrap().into_iter().map(|r| r.title).collect();
    assert_eq!(titles, ["B", "A1", "A!"]);
    assert!(e.move_note(b.clone(), Some(a1.clone()), None).is_err(), "not into itself");

    e.delete(b.clone()).unwrap();
    assert_eq!(e.tree().unwrap().len(), 1);
    assert!(matches!(e.note(a1), Err(EngineError::NotFound)));
}

#[test]
fn markdown_in_and_out_with_views() {
    let e = engine("md");
    let n = e.create_note(None, "Note".into()).unwrap();
    let md = "# Head\n\nSome **bold** and [a link](https://x.y).\n\n1. one\n2. two\n\n- [x] done\n";
    e.set_markdown(n.clone(), md.into()).unwrap();
    assert!(e.can_edit_as_markdown(n.clone()).unwrap());
    // Written back in the writer's own form; saving that changes nothing.
    let out = e.markdown(n.clone()).unwrap();
    assert!(out.contains("Some **bold** and [a link](https://x.y)."), "{out}");
    let blocks = e.note(n.clone()).unwrap().blocks;
    e.set_markdown(n.clone(), out).unwrap();
    assert_eq!(e.note(n.clone()).unwrap().blocks, blocks);
    let v = e.note(n.clone()).unwrap();
    assert_eq!(v.title, "Note");
    let kinds: Vec<BlockKindView> = v.blocks.iter().map(|b| b.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            BlockKindView::Heading { level: 1 },
            BlockKindView::Paragraph,
            BlockKindView::Ordered { number: 1 },
            BlockKindView::Ordered { number: 2 },
            BlockKindView::Todo { done: true },
        ]
    );
    let runs = &v.blocks[1].runs;
    assert!(runs.iter().any(|r| r.text == "bold" && r.bold));
    assert!(runs.iter().any(|r| r.link.as_deref() == Some("https://x.y")));
    // Reopened: the same.
    drop(e);
}

#[test]
fn a_note_markdown_would_change_is_not_editable_as_markdown() {
    let path = temp_db("lossy");
    let e = Engine::open(path.clone(), "P".into()).unwrap();
    let n = e.create_note(None, "Colored".into()).unwrap();
    // A coloured run: Markdown can't hold it.
    {
        let mut s = e.state.lock().unwrap();
        let id = s.id(&n).unwrap();
        let mut b = Block::new(BlockId(77), BlockKind::Text);
        b.text = RichText::plain("red");
        b.text.runs[0].marks.color = Some(learning_skills_core::Color(0xff0000));
        s.lib.get_mut(id).unwrap().blocks = vec![b];
        s.lib.mark_dirty(id);
        s.save().unwrap();
    }
    assert!(!e.can_edit_as_markdown(n.clone()).unwrap());
    e.set_markdown(n.clone(), "plain".into()).unwrap();
    assert!(e.can_edit_as_markdown(n).unwrap());
}

#[test]
fn changing_one_paragraph_of_fifty_changes_only_that_block() {
    let e = engine("ids");
    let n = e.create_note(None, "Long".into()).unwrap();
    let paras: Vec<String> = (0..50).map(|i| format!("Paragraph number {i}.")).collect();
    e.set_markdown(n.clone(), paras.join("\n\n")).unwrap();
    let before: Vec<(u64, String)> =
        e.note(n.clone()).unwrap().blocks.iter().map(|b| (b.id, b.runs.iter().map(|r| r.text.clone()).collect())).collect();
    assert_eq!(before.len(), 50);
    let mut edited = paras.clone();
    edited[17] = "Paragraph number 17, edited on the phone.".into();
    e.set_markdown(n.clone(), edited.join("\n\n")).unwrap();
    let after: Vec<(u64, String)> =
        e.note(n.clone()).unwrap().blocks.iter().map(|b| (b.id, b.runs.iter().map(|r| r.text.clone()).collect())).collect();
    let diff: Vec<usize> = (0..50).filter(|&i| before[i] != after[i]).collect();
    assert_eq!(diff, [17]);
    assert_eq!(before[17].0, after[17].0, "the edited paragraph keeps its id");

    // A paragraph added in the middle and one removed: the others keep theirs.
    let mut changed = paras.clone();
    changed.insert(10, "A new one.".into());
    changed.remove(40);
    e.set_markdown(n.clone(), changed.join("\n\n")).unwrap();
    let now = e.note(n.clone()).unwrap().blocks;
    let old_ids: HashMap<String, u64> = before.iter().map(|(id, t)| (t.clone(), *id)).collect();
    for b in &now {
        let t: String = b.runs.iter().map(|r| r.text.clone()).collect();
        match old_ids.get(&t) {
            Some(id) => assert_eq!(*id, b.id, "{t}"),
            None => assert!(t == "A new one." || t.contains("edited"), "{t}"),
        }
    }
    let ids: std::collections::HashSet<u64> = now.iter().map(|b| b.id).collect();
    assert_eq!(ids.len(), now.len(), "ids stay unique");
    // The same Markdown again: nothing changes.
    let before_pending: i64 = e.state.lock().unwrap().conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap();
    e.set_markdown(n.clone(), changed.join("\n\n")).unwrap();
    let after_pending: i64 = e.state.lock().unwrap().conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap();
    assert_eq!(before_pending, after_pending);
}

#[test]
fn search_finds_titles_and_text() {
    let e = engine("search");
    let a = e.create_note(None, "Groceries".into()).unwrap();
    let b = e.create_note(None, "Ideas".into()).unwrap();
    e.set_markdown(b.clone(), "buy groceries later".into()).unwrap();
    let hits: Vec<String> = e.search("groceries".into()).unwrap().into_iter().map(|r| r.uid).collect();
    assert_eq!(hits, [a, b]);
    assert!(e.search("nothing-like-this".into()).unwrap().is_empty());
}

/// The phone's and Neovim's search reads a table's cells and the blocks
/// under blocks, as the Mac's does.
#[test]
fn search_finds_words_in_cells_and_nested_blocks() {
    let e = engine("search-nested");
    let t = e.create_note(None, "Zoo".into()).unwrap();
    e.set_markdown(t.clone(), "Above.\n\n| name | kind |\n| --- | --- |\n| the quokka | rare |".into()).unwrap();
    let n = e.create_note(None, "Animals".into()).unwrap();
    e.set_markdown(n.clone(), "parent".into()).unwrap();
    {
        // Blocks under a block, as a note read from the store can have.
        let mut s = e.state.lock().unwrap();
        let id = s.id(&n).unwrap();
        let mut kid = learning_skills_core::Block::new(learning_skills_core::BlockId(77), learning_skills_core::BlockKind::Text);
        kid.text = learning_skills_core::RichText::plain("a deep zebracorn");
        s.lib.get_mut(id).unwrap().blocks[0].children.push(kid);
    }
    let uids = |q: &str| e.search(q.into()).unwrap().into_iter().map(|r| r.uid).collect::<Vec<_>>();
    assert_eq!(uids("quokka"), [t]);
    assert_eq!(uids("zebracorn"), [n]);
}

struct Heard {
    changed: AtomicUsize,
    conflicts: AtomicUsize,
    ready: Mutex<Vec<String>>,
}

impl EngineListener for Heard {
    fn on_notes_changed(&self, uids: Vec<String>) {
        self.changed.fetch_add(uids.len(), Ordering::SeqCst);
    }
    fn on_conflict(&self, _uid: String, _block_id: u64) {
        self.conflicts.fetch_add(1, Ordering::SeqCst);
    }
    fn on_asset_ready(&self, name: String) {
        self.ready.lock().unwrap().push(name);
    }
}

#[test]
fn pairs_and_syncs_with_a_mac_hub_over_http() {
    // The Mac: a library with one note, its hub on 127.0.0.1.
    let mac_path = temp_db("mac");
    let mac = learning_skills_store::open_at(std::path::Path::new(&mac_path)).unwrap();
    let mut lib = Library::new();
    let m = lib.add_for_tests("From the Mac", None);
    lib.get_mut(m).unwrap().blocks = from_markdown("one\n\ntwo");
    lib.mark_dirty(m);
    save_changes_in(&mac, &mut lib, 1).unwrap();
    write_meta_in(&mac, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&mac, None).unwrap();
    let mut o = learning_skills_net::Options::new(mac_path.clone().into(), "Mac", "hub-x", &log::library_id(&mac));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = learning_skills_net::HubServer::start(o).unwrap();
    let mac_t = learning_skills_hub::LocalTransport { hub: server.hub() };
    learning_skills_sync::sync_once(&mac, &mac_t).unwrap();

    let phone = engine("phone");
    let heard = Arc::new(Heard { changed: AtomicUsize::new(0), conflicts: AtomicUsize::new(0), ready: Mutex::new(Vec::new()) });
    phone.set_listener(heard.clone());
    let host = "127.0.0.1".to_string();
    assert_eq!(phone.hello(host.clone(), server.port).unwrap().hub_id, "hub-x");
    assert!(matches!(phone.pair(host.clone(), server.port, "999999".into()), Err(EngineError::Other { .. })));
    let p = phone.pair(host.clone(), server.port, server.new_code()).unwrap();
    assert!(phone.is_paired().unwrap());
    let r = phone.sync_once(host.clone(), server.port, p.token.clone(), true, 800).unwrap();
    assert!(r.pulled >= 1);
    assert_eq!(phone.pending().unwrap().count, 0);
    assert!(heard.changed.load(Ordering::SeqCst) >= 1);
    let note = phone.tree().unwrap().into_iter().find(|n| n.title == "From the Mac").unwrap();
    assert_eq!(phone.markdown(note.uid.clone()).unwrap().trim_end(), "one\n\ntwo");

    // The same paragraph edited on both: both kept, the phone told.
    phone.set_markdown(note.uid.clone(), "one, on the phone\n\ntwo\n".into()).unwrap();
    let p1 = phone.pending().unwrap();
    assert_eq!(p1.count, 1);
    assert!(p1.oldest_age_secs.is_some());
    {
        let mut lib = read_library(&mac).unwrap();
        let d = lib.get_mut(m).unwrap();
        d.blocks[0].text = RichText::plain("one, on the Mac");
        lib.mark_dirty(m);
        save_changes_in(&mac, &mut lib, 2).unwrap();
    }
    learning_skills_sync::sync_once(&mac, &mac_t).unwrap();
    let r = phone.sync_once(host.clone(), server.port, p.token.clone(), true, 800).unwrap();
    assert_eq!(r.conflicts, 1);
    assert_eq!(heard.conflicts.load(Ordering::SeqCst), 1);
    learning_skills_sync::sync_once(&mac, &mac_t).unwrap();
    let texts: Vec<String> = read_library(&mac).unwrap().get(m).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect();
    assert_eq!(texts, ["one, on the phone", "↳ also edited on Mac: one, on the Mac", "two"]);

    // A wrong token.
    assert!(matches!(phone.sync_once(host, server.port, "nope".into(), true, 800), Err(EngineError::Unauthorized)));
}

#[test]
fn a_panic_comes_back_as_an_error() {
    let r: Result<(), EngineError> = guard(|| panic!("boom"));
    assert!(matches!(r, Err(EngineError::Other { message }) if message.contains("boom")));
}

/// A real 4×2 PNG, colour `c`.
fn png(c: u8) -> Vec<u8> {
    let mut out = Vec::new();
    // A PNG made by hand would need zlib; the hub crate's tiny one, recoloured by trailing bytes.
    out.extend_from_slice(learning_skills_hub::testing::TINY_PNG);
    out.extend_from_slice(&[c; 4]);
    out
}

/// The whole note saved again from an editor's Markdown (the phone,
/// Neovim): its recording is still the same block.
#[test]
fn a_recording_survives_the_whole_note_being_saved() {
    let e = engine("recording");
    let n = e.create_note(None, "SYNC TEST recording".into()).unwrap();
    let mut clip = Block::new(BlockId(777), BlockKind::Audio { src: "/Users/me/audio/a.m4a".into(), duration_s: 83.45978 });
    clip.text = learning_skills_core::RichText::plain("Lecture 3 (part 1)");
    {
        let mut s = e.state.lock().unwrap();
        let id = s.id(&n).unwrap();
        s.lib.get_mut(id).unwrap().blocks = vec![clip.clone()];
        s.lib.mark_dirty(id);
        s.save().unwrap();
    }
    assert!(e.can_edit_as_markdown(n.clone()).unwrap());
    let md = e.markdown(n.clone()).unwrap();
    e.set_markdown(n.clone(), format!("A new first line.\n\n{md}")).unwrap();
    let mut s = e.state.lock().unwrap();
    let id = s.id(&n).unwrap();
    assert_eq!(s.lib.get(id).unwrap().blocks[1], clip);
    // Words hidden in it, more than a name: Markdown shows them below it, so the note isn't
    // the same one after a round trip.
    s.lib.get_mut(id).unwrap().blocks[1].text = learning_skills_core::RichText::plain("my notes\nmore");
    drop(s);
    assert!(!e.can_edit_as_markdown(n).unwrap());
}

/// The phone shows a recording by its name (the block's own text), and
/// "Audio clip" when it has none, or more than a name in it.
#[test]
fn a_recording_shows_its_name() {
    let e = engine("recording-name");
    let n = e.create_note(None, "SYNC TEST recording name".into()).unwrap();
    let clip = |id: u64, text: &str| {
        let mut b = Block::new(BlockId(id), BlockKind::Audio { src: "a.m4a".into(), duration_s: 3. });
        b.text = learning_skills_core::RichText::plain(text);
        b
    };
    {
        let mut s = e.state.lock().unwrap();
        let id = s.id(&n).unwrap();
        s.lib.get_mut(id).unwrap().blocks = vec![clip(1, "Lecture 3 (part 1)"), clip(2, ""), clip(3, "my notes\nmore")];
    }
    let v = e.note(n).unwrap();
    let labels: Vec<_> = v.blocks.iter().map(|b| b.kind.clone()).collect();
    let rec = |l: &str| BlockKindView::Recording { name: l.into(), duration_s: 3., file: None, waiting: Some(crate::RECORDING_ON_THE_WAY.into()) };
    // Core's rule (`clip_shown`): its name; with none, "Recording" (no
    // file date); text an older version let in, as it is.
    assert_eq!(labels, [rec("Lecture 3 (part 1)"), rec("Recording"), rec("my notes\nmore")]);
}

fn image_of(v: &NoteView, i: usize) -> (String, Option<String>) {
    match &v.blocks[i].kind {
        BlockKindView::Image { src, local_path, .. } => (src.clone(), local_path.clone()),
        k => panic!("block {i} is {k:?}"),
    }
}

#[test]
fn a_photo_is_added_after_a_block_and_shown_from_its_file() {
    let e = engine("photo");
    let n = e.create_note(None, "SYNC TEST photo".into()).unwrap();
    e.set_markdown(n.clone(), "first\n\nsecond\n".into()).unwrap();
    let first = e.note(n.clone()).unwrap().blocks[0].id;
    let id = e.add_picture(n.clone(), Some(first), png(1), "png".into(), Some("IMG_0001".into())).unwrap();
    let v = e.note(n.clone()).unwrap();
    assert_eq!(v.blocks.len(), 3);
    assert_eq!(v.blocks[1].id, id, "right after the first block");
    let (src, local) = image_of(&v, 1);
    assert!(src.ends_with("-IMG_0001.png"), "{src}");
    let local = local.expect("shown from its file");
    assert_eq!(std::fs::read(&local).unwrap(), png(1));
    assert!(local.contains("/assets/"), "{local}");
    assert_eq!(e.asset_status().unwrap(), AssetStatus { missing: 0, waiting_to_upload: 1 });
    // At the end; and refused like any picture.
    e.add_picture(n.clone(), None, png(2), "png".into(), None).unwrap();
    assert_eq!(e.note(n.clone()).unwrap().blocks.len(), 4);
    assert!(e.add_picture(n.clone(), None, b"text".to_vec(), "png".into(), None).is_err());
    assert_eq!(e.note(n.clone()).unwrap().blocks.len(), 4);
    // Web pictures and missing ones have no file.
    e.set_markdown(n.clone(), "![](https://example.com/a.png)\n\n![](0badf00d-gone.png)\n".into()).unwrap();
    let v = e.note(n).unwrap();
    assert_eq!(image_of(&v, 0), ("https://example.com/a.png".into(), None));
    assert_eq!(image_of(&v, 1), ("0badf00d-gone.png".into(), None));
    assert_eq!(e.asset_status().unwrap().missing, 1);
}

/// The SVG helper's stand-in for a test hub: the test's own drawing, here.
use learning_skills_pictures::svg::in_process::InProcess as InProcessSvg;

#[test]
fn pictures_go_up_and_come_down_over_http() {
    let mac_path = temp_db("mac-pics");
    let mac_dir = std::path::Path::new(&mac_path).parent().unwrap().to_path_buf();
    let mac = learning_skills_store::open_at(std::path::Path::new(&mac_path)).unwrap();
    std::fs::create_dir_all(mac_dir.join("assets")).unwrap();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><rect width="100" height="100"/></svg>"#;
    std::fs::write(mac_dir.join("assets/1b2c3d4e5f60.svg"), svg).unwrap();
    let mut lib = Library::new();
    let m = lib.add_for_tests("SYNC TEST drawing", None);
    lib.get_mut(m).unwrap().blocks = from_markdown("![](1b2c3d4e5f60.svg)");
    lib.mark_dirty(m);
    save_changes_in(&mac, &mut lib, 1).unwrap();
    log::enable_sync(&mac, None).unwrap();
    let mut o = learning_skills_net::Options::new(mac_path.clone().into(), "Mac", "hub-p", &log::library_id(&mac));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    // The hub's SVG helper (2c) is this program started again, which a
    // test binary can't be: the drawing here, in the test.
    o.svg = Arc::new(InProcessSvg);
    let server = learning_skills_net::HubServer::start(o).unwrap();
    let mac_t = learning_skills_hub::LocalTransport { hub: server.hub() };
    learning_skills_sync::sync_once(&mac, &mac_t).unwrap();

    let phone = engine("phone-pics");
    let heard = Arc::new(Heard { changed: AtomicUsize::new(0), conflicts: AtomicUsize::new(0), ready: Mutex::new(Vec::new()) });
    phone.set_listener(heard.clone());
    let host = "127.0.0.1".to_string();
    let p = phone.pair(host.clone(), server.port, server.new_code()).unwrap();
    // Off Wi-Fi: the note, not its picture.
    phone.sync_once(host.clone(), server.port, p.token.clone(), false, 800).unwrap();
    let uid = phone.tree().unwrap().into_iter().find(|n| n.title == "SYNC TEST drawing").unwrap().uid;
    assert_eq!(image_of(&phone.note(uid.clone()).unwrap(), 0).1, None, "on the way");
    assert_eq!(phone.asset_status().unwrap(), AssetStatus { missing: 1, waiting_to_upload: 0 });
    // On Wi-Fi: the SVG and its drawing; the open note hears.
    let r = phone.sync_once(host.clone(), server.port, p.token.clone(), true, 800).unwrap();
    assert_eq!(r.pictures_down, 1);
    assert_eq!(*heard.ready.lock().unwrap(), vec!["1b2c3d4e5f60.svg".to_string()]);
    let (_, local) = image_of(&phone.note(uid.clone()).unwrap(), 0);
    let local = local.expect("drawn");
    assert!(local.ends_with("/assets/1b2c3d4e5f60.svg.png"), "{local}");
    let drawn = std::fs::read(&local).unwrap();
    assert_eq!(&drawn[..8], b"\x89PNG\r\n\x1a\n");
    // Up: a photo made on the phone lands in the Mac's folder.
    let name = {
        let id = phone.add_picture(uid.clone(), None, png(3), "png".into(), Some("IMG_7".into())).unwrap();
        let v = phone.note(uid.clone()).unwrap();
        let i = v.blocks.iter().position(|b| b.id == id).unwrap();
        image_of(&v, i).0
    };
    let r = phone.sync_once(host.clone(), server.port, p.token.clone(), false, 800).unwrap();
    assert_eq!(r.pictures_up, 1);
    assert_eq!(std::fs::read(mac_dir.join("assets").join(&name)).unwrap(), png(3));
    assert_eq!(phone.asset_status().unwrap(), AssetStatus { missing: 0, waiting_to_upload: 0 });
}

/// The hub's SVG helper refusing the SVGs marked `<!--refuse-->`, as it
/// does a file that the phone's check (no usvg, 2c) takes and it can't.
struct RefusingSvg;

impl learning_skills_pictures::helper::SvgPictures for RefusingSvg {
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), learning_skills_pictures::helper::HelperError> {
        if bytes.windows(13).any(|w| w == b"<!--refuse-->") {
            return Err(learning_skills_pictures::helper::HelperError::Bad("crashed".into()));
        }
        InProcessSvg.size(bytes)
    }
    fn render(&self, bytes: &[u8], width: u32) -> Result<image::RgbaImage, learning_skills_pictures::helper::HelperError> {
        InProcessSvg.render(bytes, width)
    }
}

/// An SVG the phone took and the hub refuses (`400 not_a_picture`) doesn't
/// hold up the phone's sync: its notes and other pictures go up, the
/// refusal is said plainly (not "offline"), and the next round goes on.
#[test]
fn an_svg_the_hub_refuses_doesnt_hold_up_the_phones_sync() {
    use learning_skills_pictures::helper::SvgPictures as _;
    let mac_path = temp_db("mac-refuse");
    let mac_dir = std::path::Path::new(&mac_path).parent().unwrap().to_path_buf();
    let mac = learning_skills_store::open_at(std::path::Path::new(&mac_path)).unwrap();
    std::fs::create_dir_all(mac_dir.join("assets")).unwrap();
    log::enable_sync(&mac, None).unwrap();
    let mut o = learning_skills_net::Options::new(mac_path.clone().into(), "Mac", "hub-r", &log::library_id(&mac));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.svg = Arc::new(RefusingSvg);
    let server = learning_skills_net::HubServer::start(o).unwrap();
    let mac_t = learning_skills_hub::LocalTransport { hub: server.hub() };

    let phone = engine("phone-refuse");
    let host = "127.0.0.1".to_string();
    let p = phone.pair(host.clone(), server.port, server.new_code()).unwrap();
    let uid = phone.create_note(None, "SYNC TEST refused drawing".into()).unwrap();
    // Taken by the phone's check: well-formed, an <svg> outside.
    let bad = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><!--refuse--><rect width="5" height="5"/></svg>"#;
    phone.add_picture(uid.clone(), None, bad.to_vec(), "svg".into(), Some("loop".into())).unwrap();
    phone.add_picture(uid.clone(), None, png(5), "png".into(), Some("IMG_8".into())).unwrap();
    let r = phone.sync_once(host.clone(), server.port, p.token.clone(), false, 800).expect("not offline");
    assert!(r.pushed > 0, "the note went up: {r:?}");
    assert_eq!((r.pictures_up, r.pictures_failed), (1, 1), "{r:?}");
    let f = phone.picture_failures().unwrap();
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].name.ends_with(".svg") && f[0].reason == "This file isn't a picture.", "{f:?}");
    assert_eq!(f[0].note_title.as_deref(), Some("SYNC TEST refused drawing"));
    // The Mac has the note and the photo, not the refused SVG.
    learning_skills_sync::sync_once(&mac, &mac_t).unwrap();
    let names: Vec<String> = std::fs::read_dir(mac_dir.join("assets")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(names.iter().any(|n| n.ends_with("IMG_8.png")) && !names.iter().any(|n| n.ends_with(".svg")), "{names:?}");
    // The next round: a new edit still goes up past the refused file.
    phone.set_markdown(uid.clone(), "after the refusal\n".into()).unwrap();
    let r = phone.sync_once(host, server.port, p.token, false, 800).expect("not offline");
    assert!(r.pushed > 0, "{r:?}");
    assert_eq!(r.pictures_failed, 1);
    assert!(RefusingSvg.size(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#).is_ok());
}

#[test]
fn backlinks_resolve_slugs_and_device_settings() {
    let e = engine("links");
    let a = e.create_note(None, "Alpha".into()).unwrap();
    let b = e.create_note(None, "Beta".into()).unwrap();
    let row = e.tree().unwrap().into_iter().find(|r| r.uid == a).unwrap();
    assert_eq!(row.slug.len(), 36, "a UUID");
    assert_eq!(e.note(a.clone()).unwrap().slug, row.slug);
    e.set_markdown(b.clone(), format!("see [[{}]]\n\nand [[Alpha]] again\n\nnothing here\n", row.slug)).unwrap();
    let bl = e.backlinks(a.clone()).unwrap();
    assert_eq!(bl.len(), 2);
    assert_eq!((bl[0].uid.as_str(), bl[0].title.as_str()), (b.as_str(), "Beta"));
    assert!(bl[0].line.starts_with("see "));
    assert!(e.backlinks(b.clone()).unwrap().is_empty());
    assert_eq!(e.resolve(row.slug.clone()).unwrap(), Some(a.clone()));
    assert_eq!(e.resolve("alpha".into()).unwrap(), Some(a.clone()), "a title as written");
    assert_eq!(e.resolve("nope".into()).unwrap(), None);
    assert!(matches!(e.backlinks("nope".into()), Err(EngineError::NotFound)));

    assert_eq!(e.device_setting("hub".into()).unwrap(), None);
    e.set_device_setting("hub".into(), "127.0.0.1:1".into()).unwrap();
    assert_eq!(e.device_setting("hub".into()).unwrap().as_deref(), Some("127.0.0.1:1"));
    // Not in the sync state's keys, and not a change to sync.
    e.with(|s| {
        assert_eq!(learning_skills_store::read_meta_in(&s.conn, "hub"), None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_editor_save_merges_with_a_change_made_since() {
    let e = engine("since");
    let n = e.create_note(None, "Merge".into()).unwrap();
    e.set_markdown(n.clone(), "one\n\ntwo\n\nthree\n".into()).unwrap();
    let base = e.editor_markdown(n.clone()).unwrap();
    // Meanwhile a sync brings an edit of the first paragraph...
    e.set_markdown(n.clone(), "one, from the Mac\n\ntwo\n\nthree\n".into()).unwrap();
    // ...and the editor saves its edit of the last one.
    let twins = e.set_markdown_since(n.clone(), "one\n\ntwo\n\nthree, from Neovim\n".into(), Some(base.clone())).unwrap();
    assert!(twins.is_empty());
    assert_eq!(e.markdown(n.clone()).unwrap().trim(), "one, from the Mac\n\ntwo\n\nthree, from Neovim");

    // Both edit the same paragraph: both versions stay, theirs below.
    let base = e.editor_markdown(n.clone()).unwrap();
    e.set_markdown(n.clone(), "one, from the Mac\n\ntwo (Mac)\n\nthree, from Neovim\n".into()).unwrap();
    let twins = e
        .set_markdown_since(n.clone(), "one, from the Mac\n\ntwo (Neovim)\n\nthree, from Neovim\n".into(), Some(base))
        .unwrap();
    assert_eq!(twins.len(), 1);
    let md = e.markdown(n.clone()).unwrap();
    let (ours, theirs) = (md.find("two (Neovim)").unwrap(), md.find("also edited on").unwrap());
    assert!(ours < theirs && md.contains("two (Mac)"), "{md}");
    let ids: Vec<u64> = e.note(n.clone()).unwrap().blocks.iter().map(|b| b.id).collect();
    assert!(ids.contains(&twins[0]));
    // Still editable as Markdown, and saving it as shown changes nothing.
    assert!(e.can_edit_as_markdown(n.clone()).unwrap());
    let before = e.pending().unwrap().count;
    let shown = e.editor_markdown(n.clone()).unwrap();
    e.set_markdown_since(n.clone(), shown.clone(), Some(shown)).unwrap();
    assert_eq!(e.pending().unwrap().count, before);

    // Nothing changed since: a plain save.
    let base = e.editor_markdown(n.clone()).unwrap();
    assert!(e.set_markdown_since(n.clone(), "just this\n".into(), Some(base)).unwrap().is_empty());
    assert_eq!(e.markdown(n).unwrap().trim(), "just this");
}

#[test]
fn an_editor_sees_pictures_by_path_and_saves_them_by_name() {
    let path = temp_db("pics-path");
    let e = Engine::open(path.clone(), "P".into()).unwrap();
    let n = e.create_note(None, "Pics".into()).unwrap();
    e.set_markdown(n.clone(), "![a cat](cat.png)\n\n![web](https://x.y/a.png)\n".into()).unwrap();
    let shown = e.editor_markdown(n.clone()).unwrap();
    let dir = std::path::Path::new(&path).parent().unwrap().join("assets").join("cat.png");
    assert!(shown.contains(&format!("![a cat]({})", dir.display())), "{shown}");
    assert!(shown.contains("](https://x.y/a.png)"));
    let blocks = e.note(n.clone()).unwrap().blocks;
    e.set_markdown_since(n.clone(), shown.clone(), Some(shown)).unwrap();
    assert_eq!(e.note(n.clone()).unwrap().blocks, blocks, "saved back unchanged");
    assert!(e.markdown(n).unwrap().contains("![a cat](cat.png)"));
}

/// A note "one / <block> / three" whose middle block is stored with its
/// text in two runs of the same style (as a sync's "also edited" block
/// is: the marker is a run of its own), all saved.
fn note_with_split_block(e: &Engine, text: &str, split_at: usize, bold: bool) -> String {
    let n = e.create_note(None, "Split".into()).unwrap();
    e.set_markdown(n.clone(), format!("one\n\n{text}\n\nthree\n")).unwrap();
    let mut s = e.state.lock().unwrap();
    let id = s.id(&n).unwrap();
    let d = s.lib.get_mut(id).unwrap();
    let b = &mut d.blocks[1];
    b.text = RichText::plain(text);
    let mut first = b.text.runs[0].clone();
    first.len = split_at;
    first.marks.bold = bold;
    let mut second = first.clone();
    second.len = text.len() - split_at;
    b.text.runs = vec![first, second];
    s.lib.mark_dirty(id);
    s.save().unwrap();
    drop(s);
    n
}

/// What a sync would do: the first paragraph changed, the rest (and its
/// runs) kept as stored.
fn sync_edits_first_paragraph(e: &Engine, n: &str) {
    let mut s = e.state.lock().unwrap();
    let id = s.id(n).unwrap();
    s.lib.get_mut(id).unwrap().blocks[0].text = RichText::plain("one, from the Mac");
    s.lib.mark_dirty(id);
    s.save().unwrap();
}

#[test]
fn editing_an_also_edited_block_after_a_sync_adds_no_new_one() {
    let e = engine("twin-edit");
    let twin = "↳ also edited on Mac: two";
    let n = note_with_split_block(&e, twin, "↳ also edited on Mac: ".len(), false);
    let base = e.editor_markdown(n.clone()).unwrap();
    sync_edits_first_paragraph(&e, &n);
    let ours = base.replace(twin, "two, as I want it");
    let twins = e.set_markdown_since(n.clone(), ours, Some(base)).unwrap();
    assert!(twins.is_empty(), "no conflict: nobody else changed it");
    assert_eq!(e.markdown(n).unwrap().trim(), "one, from the Mac\n\ntwo, as I want it\n\nthree");
}

#[test]
fn a_deleted_also_edited_block_stays_deleted() {
    let e = engine("twin-delete");
    let twin = "↳ also edited on Mac: two";
    let n = note_with_split_block(&e, twin, "↳ also edited on Mac: ".len(), false);
    let base = e.editor_markdown(n.clone()).unwrap();
    sync_edits_first_paragraph(&e, &n);
    let ours = base.replace(&format!("{twin}\n\n"), "");
    assert!(!ours.contains("also edited"));
    let twins = e.set_markdown_since(n.clone(), ours, Some(base)).unwrap();
    assert!(twins.is_empty());
    assert_eq!(e.markdown(n).unwrap().trim(), "one, from the Mac\n\nthree");
}

#[test]
fn a_block_with_split_runs_nobody_changed_isnt_seen_as_changed() {
    let e = engine("split-bold");
    let n = note_with_split_block(&e, "hello world", 5, true);
    let base = e.editor_markdown(n.clone()).unwrap();
    assert!(base.contains("**hello world**"), "{base}");
    sync_edits_first_paragraph(&e, &n);
    let ours = base.replace("**hello world**", "**hello there**");
    let twins = e.set_markdown_since(n.clone(), ours, Some(base)).unwrap();
    assert!(twins.is_empty(), "only ours changed it");
    assert_eq!(e.markdown(n).unwrap().trim(), "one, from the Mac\n\n**hello there**\n\nthree");
}

#[test]
fn a_study_session_records_each_note_once_and_keeps_its_clock() {
    let e = engine("study");
    assert!(e.study_current().unwrap().is_none());
    assert!(!e.study_visit("nope".into()).unwrap(), "no session: nothing recorded");
    let a = e.create_note(None, "Graphs".into()).unwrap();
    let b = e.create_note(None, "Trees".into()).unwrap();
    let s = e.study_start("Study · Dec 19, 17:00".into()).unwrap();
    assert_eq!((s.name.as_str(), s.ended, s.paused_at, s.items), ("Study · Dec 19, 17:00", None, None, 0));
    assert!(e.study_visit(a.clone()).unwrap());
    assert!(!e.study_visit(a.clone()).unwrap(), "once per session");
    assert!(e.study_visit(b.clone()).unwrap());
    // Starting again carries on with the same session.
    assert_eq!(e.study_start("another".into()).unwrap().id, s.id);
    let paused = e.study_pause().unwrap();
    assert!(paused.paused_at.is_some());
    // Visits still count while paused, as in the app.
    let c = e.create_note(None, "Heaps".into()).unwrap();
    assert!(e.study_visit(c).unwrap());
    assert!(e.study_resume().unwrap().paused_at.is_none());
    let done = e.study_stop().unwrap();
    assert!(done.ended.is_some() && done.items == 3);
    assert!(e.study_current().unwrap().is_none());
    assert!(e.study_pause().is_err(), "nothing to pause");
    // Listed, with the visits in order and their notes found by slug.
    let all = e.study_sessions().unwrap();
    assert_eq!(all.len(), 1);
    let items = e.study_items(all[0].id).unwrap();
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Graphs", "Trees", "Heaps"]);
    assert_eq!(items[0].uid.as_deref(), Some(a.as_str()));
    assert_eq!(items[0].key, e.note(a).unwrap().slug);
}

#[test]
fn a_study_session_left_open_too_long_ends_at_its_last_visit() {
    let e = engine("study-stale");
    let n = e.create_note(None, "Old".into()).unwrap();
    let slug = e.note(n).unwrap().slug;
    let t = learning_skills_store::now() - 13 * 3600;
    {
        let s = e.state.lock().unwrap();
        let id = learning_skills_store::study::start_session_in(&s.conn, "yesterday", t).unwrap();
        learning_skills_store::study::add_study_item_in(&s.conn, id, t + 600, "note", &slug, "Old").unwrap();
    }
    assert!(e.study_current().unwrap().is_none(), "over");
    let all = e.study_sessions().unwrap();
    assert_eq!((all[0].ended, all[0].studied_secs), (Some(t + 600), 600));
    // A new one starts fresh.
    assert_ne!(e.study_start("today".into()).unwrap().id, all[0].id);
}

#[test]
fn a_paused_session_clock_stops_where_the_pause_began() {
    let e = engine("study-pause");
    let t = learning_skills_store::now() - 100;
    {
        let s = e.state.lock().unwrap();
        let id = learning_skills_store::study::start_session_in(&s.conn, "s", t).unwrap();
        learning_skills_store::study::pause_session_in(&s.conn, id, t + 40).unwrap();
    }
    let cur = e.study_current().unwrap().unwrap();
    assert_eq!((cur.paused_at, cur.studied_secs), (Some(t + 40), 40));
}

#[test]
fn a_blank_note_is_deleted_and_one_with_anything_in_it_is_kept() {
    let e = engine("blank");
    e.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-blank"))?)).unwrap();
    let blank = e.create_note(None, "".into()).unwrap();
    assert!(e.delete_if_blank(blank.clone()).unwrap());
    assert!(matches!(e.note(blank.clone()), Err(EngineError::NotFound)));
    let deletes: i64 = e
        .with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'deleted' AND uid = ?", [&blank], |r| r.get(0))?))
        .unwrap();
    assert_eq!(deletes, 1, "the delete is a change to sync");
    assert!(!e.delete_if_blank(blank).unwrap(), "gone already");

    let typed = e.create_note(None, "".into()).unwrap();
    e.set_markdown(typed.clone(), "x".into()).unwrap();
    let titled = e.create_note(None, "Groceries".into()).unwrap();
    let parent = e.create_note(None, "".into()).unwrap();
    e.create_note(Some(parent.clone()), "".into()).unwrap();
    for uid in [typed, titled, parent] {
        assert!(!e.delete_if_blank(uid.clone()).unwrap());
        assert!(e.note(uid).is_ok(), "kept");
    }
}

/// `modified_at` is in seconds: wait past one so edits are ordered.
fn next_second() {
    std::thread::sleep(std::time::Duration::from_millis(1100));
}

#[test]
fn most_recent_note_is_none_without_notes() {
    let e = engine("recent-none");
    assert_eq!(e.most_recent_note().unwrap(), None);
}

#[test]
fn most_recent_note_is_the_last_one_edited() {
    let e = engine("recent-edit");
    let a = e.create_note(None, "A".into()).unwrap();
    next_second();
    let b = e.create_note(None, "B".into()).unwrap();
    assert_eq!(e.most_recent_note().unwrap().as_deref(), Some(b.as_str()), "the newest note");
    next_second();
    e.set_markdown(a.clone(), "A changed.".into()).unwrap();
    assert_eq!(e.most_recent_note().unwrap().as_deref(), Some(a.as_str()), "an edit makes it the most recent");
    next_second();
    e.rename(b.clone(), "B!".into()).unwrap();
    assert_eq!(e.most_recent_note().unwrap().as_deref(), Some(b.as_str()), "a rename counts");
}

#[test]
fn most_recent_note_is_never_a_deleted_one() {
    let e = engine("recent-deleted");
    let a = e.create_note(None, "A".into()).unwrap();
    next_second();
    let b = e.create_note(None, "B".into()).unwrap();
    e.delete(b).unwrap();
    assert_eq!(e.most_recent_note().unwrap().as_deref(), Some(a.as_str()));
    e.delete(a).unwrap();
    assert_eq!(e.most_recent_note().unwrap(), None);
}

/// A picture from the app that can't be kept is refused before anything
/// changes: an extension we don't take, one over the size limit. A long
/// name (here 300 CJK characters, 900 bytes) is cut so the picture still
/// shows from its file.
#[test]
fn a_picture_with_a_bad_extension_or_too_big_is_refused_and_a_long_name_is_cut() {
    let e = engine("photo-refusals");
    let n = e.create_note(None, "SYNC TEST photo refusals".into()).unwrap();
    let blocks = || e.note(n.clone()).unwrap().blocks.len();
    let before = blocks();
    for ext in ["exe", "", "png/../x", "PNG\u{0}"] {
        assert!(e.add_picture(n.clone(), None, png(1), ext.into(), None).is_err(), "{ext:?}");
    }
    let big = vec![0u8; learning_skills_store::assets::MAX_BYTES as usize + 1];
    assert!(e.add_picture(n.clone(), None, big, "png".into(), None).is_err(), "over 20 MiB");
    assert_eq!(blocks(), before, "nothing added");
    assert_eq!(e.asset_status().unwrap().waiting_to_upload, 0);
    let long = "写".repeat(300);
    e.add_picture(n.clone(), None, png(4), "png".into(), Some(long)).unwrap();
    let v = e.note(n.clone()).unwrap();
    let (src, local) = image_of(&v, v.blocks.len() - 1);
    assert!(learning_skills_store::assets::valid_name(&src).is_ok(), "{src}");
    assert!(local.is_some(), "shown from its file");
}

/// What the iPhone and Neovim send is capped at the entry (boundary audit
/// gap 14): over its cap, a value is refused in plain words, before
/// anything changes or goes out. A note's Markdown may be far over the
/// hub's 2 MiB (it stays here and syncs as TooBig); 16 MiB guards memory.
#[test]
fn strings_over_their_caps_are_refused_at_the_entry() {
    let e = engine("caps");
    let n = e.create_note(None, "SYNC TEST caps".into()).unwrap();
    e.set_markdown(n.clone(), "kept\n".into()).unwrap();
    let kept = e.markdown(n.clone()).unwrap();
    let too_long = |r: Result<(), EngineError>, want: &str| match r {
        Err(EngineError::Other { message }) => assert_eq!(message, want),
        r => panic!("{want}: {r:?}"),
    };
    let note = "This note is too long to save (over 16 MB).";
    let big = "a".repeat((16 << 20) + 1);
    too_long(e.set_markdown(n.clone(), big.clone()), note);
    too_long(e.set_markdown_since(n.clone(), big.clone(), None).map(|_| ()), note);
    too_long(e.set_markdown_since(n.clone(), "x".into(), Some(big)).map(|_| ()), note);
    let title = "t".repeat((4 << 10) + 1);
    too_long(e.create_note(None, title.clone()).map(|_| ()), "The title is too long.");
    too_long(e.rename(n.clone(), title.clone()), "The title is too long.");
    too_long(e.search(title.clone()).map(|_| ()), "The search is too long.");
    too_long(e.resolve(title.clone()).map(|_| ()), "The link is too long.");
    too_long(e.study_start(title.clone()).map(|_| ()), "The session's name is too long.");
    let host = "h".repeat(2049);
    too_long(e.hello(host.clone(), 80).map(|_| ()), "The address is too long.");
    too_long(e.pair(host.clone(), 80, "123456".into()).map(|_| ()), "The address is too long.");
    too_long(e.pair("127.0.0.1".into(), 1, "1".repeat(65)).map(|_| ()), "The code is too long.");
    too_long(e.sync_once(host.clone(), 80, "t".into(), true, 400).map(|_| ()), "The address is too long.");
    too_long(e.sync_once("127.0.0.1".into(), 1, "t".repeat(1025), true, 400).map(|_| ()), "The token is too long.");
    too_long(e.upgrade_to_tls(host, 80, "t".into()).map(|_| ()), "The address is too long.");
    too_long(e.add_picture(n.clone(), None, vec![1], "p".repeat(17), None).map(|_| ()), "The picture's type is too long.");
    too_long(e.add_picture(n.clone(), None, vec![1], "png".into(), Some(title)).map(|_| ()), "The picture's name is too long.");
    too_long(e.pack_picture(vec![], "f".repeat(201)).map(|_| ()), "The picture's name is too long.");
    // Nothing changed.
    assert_eq!(e.markdown(n.clone()).unwrap(), kept);
    assert_eq!(e.note(n).unwrap().title, "SYNC TEST caps");
    assert_eq!(e.tree().unwrap().len(), 1);
    // Just at the caps, it's taken.
    let n2 = e.create_note(None, "t".repeat(4 << 10)).unwrap();
    e.set_markdown(n2, "a".repeat(16 << 20)).unwrap();
}

/// The engine opens with at most a 200-byte device name (the hub's cap)
/// and a 4 KiB path.
#[test]
fn a_device_name_or_path_over_its_cap_is_refused_at_open() {
    let name = "n".repeat(201);
    match Engine::open(temp_db("caps-open"), name) {
        Err(EngineError::Other { message }) => assert_eq!(message, "The device's name is too long."),
        r => panic!("{:?}", r.map(|_| ())),
    }
    match Engine::open(format!("/tmp/{}", "p".repeat(4096)), "Phone".into()) {
        Err(EngineError::Other { message }) => assert_eq!(message, "The library's path is too long."),
        r => panic!("{:?}", r.map(|_| ())),
    }
}

/// Code is highlighted up to 2 MiB; the rest is shown plain (it returns
/// no error to refuse with). A language name over 64 bytes is no language.
#[cfg(feature = "highlight")]
#[test]
fn highlighting_stops_at_2_mib_and_a_long_language_is_plain() {
    let line = "fn x() { let y = 1; }\n";
    let text = line.repeat((3 << 20) / line.len());
    let spans = crate::highlight_code(&text, Some("rust"), true);
    assert!(!spans.is_empty());
    assert!(spans.iter().all(|s| (s.end as usize) <= 2 << 20), "{:?}", spans.last());
    assert!(crate::highlight_code(line, Some(&"r".repeat(65)), true).is_empty());
    assert!(!crate::highlight_code(line, Some("rust"), true).is_empty());
}

/// A note with a block under a paragraph: Markdown can't show it, so it
/// isn't editable as Markdown, and a Markdown save is refused (Neovim and
/// the phone check first; this holds even for a caller that doesn't).
/// Nothing changes.
#[test]
fn a_note_with_blocks_markdown_leaves_out_refuses_a_markdown_save() {
    let e = engine("nested-refused");
    let n = e.create_note(None, "Nested".into()).unwrap();
    let before = {
        let mut s = e.state.lock().unwrap();
        let id = s.id(&n).unwrap();
        let mut p = Block::new(BlockId(77), BlockKind::Text);
        p.text = RichText::plain("a paragraph");
        let mut k = Block::new(BlockId(78), BlockKind::Text);
        k.text = RichText::plain("under the paragraph");
        p.children.push(k);
        s.lib.get_mut(id).unwrap().blocks = vec![p];
        s.lib.mark_dirty(id);
        s.save().unwrap();
        s.lib.get(id).unwrap().blocks.clone()
    };
    assert!(!e.can_edit_as_markdown(n.clone()).unwrap());
    let md = e.editor_markdown(n.clone()).unwrap();
    for base in [None, Some(md.clone())] {
        match e.set_markdown_since(n.clone(), md.clone(), base) {
            Err(EngineError::Other { message }) => assert_eq!(message, crate::NOT_WHOLE_MARKDOWN),
            other => panic!("not refused: {other:?}"),
        }
    }
    let s = e.state.lock().unwrap();
    assert_eq!(s.lib.get(s.id(&n).unwrap()).unwrap().blocks, before, "nothing changed");
}

/// A block save over 16 MB is refused at the entry, as a whole note's is
/// (boundary audit gap 14), with nothing changed. The iPhone keeps the
/// typing open on a refused save (b2's fix), so nothing is lost there.
#[test]
fn a_block_save_over_its_cap_is_refused_with_nothing_changed() {
    let e = engine("block-caps");
    let n = e.create_note(None, "SYNC TEST block caps".into()).unwrap();
    e.set_markdown(n.clone(), "kept\n".into()).unwrap();
    let kept = e.markdown(n.clone()).unwrap();
    let block = crate::blocks_tests::ids(&e, &n)[0];
    let want = "This note is too long to save (over 16 MB).";
    let too_long = |r: Result<(), EngineError>| match r {
        Err(EngineError::Other { message }) => assert_eq!(message, want),
        r => panic!("{r:?}"),
    };
    let big = "a".repeat((16 << 20) + 1);
    too_long(e.set_block_markdown(n.clone(), block, big.clone(), None).map(|_| ()));
    too_long(e.set_block_markdown(n.clone(), block, "x".into(), Some(big.clone())).map(|_| ()));
    too_long(e.insert_block_after(n.clone(), Some(block), big.clone()).map(|_| ()));
    too_long(e.insert_block_after(n.clone(), None, big.clone()).map(|_| ()));
    // The iPhone's typing saves runs: their text and links, all told.
    let run = |text: &str, link: Option<&str>| Run { text: text.into(), bold: false, italic: false, code: false, strike: false, link: link.map(str::to_string), web: false };
    let half = "a".repeat(8 << 20);
    too_long(e.set_block_runs(n.clone(), block, vec![run(&big, None)], None).map(|_| ()));
    too_long(e.set_block_runs(n.clone(), block, vec![run(&half, None), run(&half, None), run("a", None)], None).map(|_| ()));
    too_long(e.set_block_runs(n.clone(), block, vec![run("x", Some(&big))], None).map(|_| ()));
    too_long(e.set_block_runs(n.clone(), block, vec![run("x", None)], Some(vec![run(&big, None)])).map(|_| ()));
    let mut ed = e.open_block_edit(n.clone(), block).unwrap();
    ed.replace(0, 0, &big);
    too_long(e.save_block_edit(&mut ed).map(|_| ()));
    assert_eq!(e.markdown(n.clone()).unwrap(), kept, "nothing changed");
    // Just at the cap, it's taken.
    e.set_block_markdown(n, block, "a".repeat(16 << 20), None).unwrap();
}

/// The phone's search rows: the same notes in the same order as `search`,
/// each with where it is (its parents only: empty at the top, so the
/// phone never shows the title twice) and the line that matched.
#[test]
fn search_hits_are_searchs_notes_with_their_path_and_line() {
    let e = engine("search-hits");
    let top = e.create_note(None, "SYNC TEST Places".into()).unwrap();
    let kitchen = e.create_note(Some(top.clone()), "SYNC TEST Kitchen".into()).unwrap();
    e.set_markdown(kitchen.clone(), "Shelves.\n\nbuy groceries later\n".into()).unwrap();
    let list = e.create_note(None, "SYNC TEST Groceries".into()).unwrap();
    e.set_markdown(list.clone(), "groceries: milk, bread\n".into()).unwrap();
    let rows: Vec<String> = e.search("groceries".into()).unwrap().into_iter().map(|r| r.uid).collect();
    let hits = e.search_hits("groceries".into()).unwrap();
    assert_eq!(hits.iter().map(|h| h.uid.clone()).collect::<Vec<_>>(), rows);
    assert_eq!(rows.len(), 2);
    for h in &hits {
        assert!(h.snippet.to_lowercase().contains("groceries"), "{h:?}");
    }
    let l = hits.iter().find(|h| h.uid == list).unwrap();
    assert_eq!((l.title.as_str(), l.path.as_str()), ("SYNC TEST Groceries", ""), "a top-level note has no path");
    let k = hits.iter().find(|h| h.uid == kitchen).unwrap();
    assert_eq!((k.title.as_str(), k.path.as_str()), ("SYNC TEST Kitchen", "SYNC TEST Places"));
    assert!(k.snippet.contains("buy groceries later"), "{k:?}");
    assert!(e.search_hits("nothing-like-this".into()).unwrap().is_empty());
    // Capped as `search` is.
    assert!(matches!(e.search_hits("t".repeat((4 << 10) + 1)), Err(EngineError::Other { .. })));
}

/// A session another device owns, synced here: read-only on this device.
fn others_session(e: &Engine) -> i64 {
    e.with(|s| {
        learning_skills_store::study::apply_session_started(&s.conn, "uid-from-mac", "SYNC TEST the Mac's", 1_700_000_000, "mac-device", "Mac")?;
        Ok(s.conn.query_row("SELECT id FROM study_sessions WHERE uid = 'uid-from-mac'", [], |r| r.get(0))?)
    })
    .unwrap()
}

/// Renaming a session: trimmed, never empty, at most the title cap; only
/// this device's own sessions, as on the Mac.
#[test]
fn a_study_session_is_renamed_within_its_limits_and_only_here() {
    let e = engine("study-rename");
    let s = e.study_start("SYNC TEST first".into()).unwrap();
    let r = e.study_rename(s.id, "  SYNC TEST renamed  ".into()).unwrap();
    assert_eq!((r.id, r.name.as_str()), (s.id, "SYNC TEST renamed"));
    assert_eq!(e.study_sessions().unwrap()[0].name, "SYNC TEST renamed");
    let refused = |r: Result<SessionView, EngineError>, want: &str| match r {
        Err(EngineError::Other { message }) => assert_eq!(message, want),
        r => panic!("{want}: {r:?}"),
    };
    refused(e.study_rename(s.id, "   ".into()), "The session's name can't be empty.");
    refused(e.study_rename(s.id, "t".repeat((4 << 10) + 1)), "The session's name is too long.");
    let theirs = others_session(&e);
    refused(e.study_rename(theirs, "SYNC TEST mine now".into()), "This session is from Mac, so it can only be changed there.");
    assert!(matches!(e.study_rename(9_999, "x".into()), Err(EngineError::NotFound)));
    let names: Vec<String> = e.study_sessions().unwrap().into_iter().map(|v| v.name).collect();
    assert!(names.contains(&"SYNC TEST the Mac's".to_string()) && names.contains(&"SYNC TEST renamed".to_string()), "{names:?}");
}

/// Deleting a session and its visits, on this device only; another
/// device's session stays.
#[test]
fn a_study_session_is_deleted_here_only_and_never_another_devices() {
    let e = engine("study-delete");
    let n = e.create_note(None, "SYNC TEST seen".into()).unwrap();
    let s = e.study_start("SYNC TEST to delete".into()).unwrap();
    assert!(e.study_visit(n).unwrap());
    e.study_delete(s.id).unwrap();
    assert!(e.study_current().unwrap().is_none(), "the open one, deleted, is no longer open");
    assert!(e.study_items(s.id).unwrap().is_empty());
    let theirs = others_session(&e);
    match e.study_delete(theirs) {
        Err(EngineError::Other { message }) => assert_eq!(message, "This session is from Mac, so it can only be changed there."),
        r => panic!("{r:?}"),
    }
    assert_eq!(e.study_sessions().unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), [theirs]);
    assert!(matches!(e.study_delete(9_999), Err(EngineError::NotFound)));
}

/// A session started with no name gets the engine's, so the Mac, Neovim
/// and the phone all name it the same ("Study · Dec 9, 07:05").
#[test]
fn a_session_started_with_no_name_gets_the_engines_name() {
    let e = engine("study-name");
    let s = e.study_start("   ".into()).unwrap();
    assert_eq!(s.name, learning_skills_store::study::session_name(s.started));
    assert!(s.name.starts_with("Study \u{00b7} "), "{}", s.name);
    e.study_stop().unwrap();
    assert_eq!(e.study_start(" SYNC TEST mine ".into()).unwrap().name, "SYNC TEST mine", "a given name is kept");
}

/// Puts `blocks` in note `n` as they are (ids included).
fn set_blocks(e: &Engine, n: &str, blocks: Vec<Block>) {
    let mut s = e.state.lock().unwrap();
    let id = s.id(n).unwrap();
    s.lib.get_mut(id).unwrap().blocks = blocks;
    s.lib.mark_dirty(id);
    s.save().unwrap();
}

fn block_ids(e: &Engine, n: &str) -> Vec<BlockId> {
    let s = e.state.lock().unwrap();
    s.lib.get(s.id(n).unwrap()).unwrap().blocks.iter().map(|b| b.id).collect()
}

fn text(id: u64, s: &str) -> Block {
    let mut b = Block::new(BlockId(id), BlockKind::Text);
    b.text = RichText::plain(s);
    b
}

/// A new note as the editor leaves it, its one empty paragraph: Markdown
/// writes it as nothing, and that loses nothing (it carries nothing).
#[test]
fn a_note_with_only_its_empty_paragraph_is_editable_as_markdown() {
    let e = engine("lossless-new");
    let n = e.create_note(None, "New".into()).unwrap();
    set_blocks(&e, &n, vec![text(11, "")]);
    assert!(e.can_edit_as_markdown(n).unwrap());
}

#[test]
fn text_then_an_empty_paragraph_is_editable_as_markdown() {
    let e = engine("lossless-trailing");
    let n = e.create_note(None, "Trailing".into()).unwrap();
    set_blocks(&e, &n, vec![text(11, "words"), text(12, ""), text(13, "more"), text(14, "")]);
    assert!(e.can_edit_as_markdown(n).unwrap());
}

/// An empty paragraph something links to (its anchor) isn't left out:
/// Markdown holds it (" ^a1b2c3"), so it comes back with its anchor and
/// its id.
#[test]
fn an_empty_paragraph_with_an_anchor_keeps_it_through_markdown() {
    let e = engine("lossless-anchor");
    let n = e.create_note(None, "Anchor".into()).unwrap();
    let mut anchored = text(12, "");
    anchored.anchor = Some("a1b2c3".into());
    set_blocks(&e, &n, vec![text(11, "words"), anchored]);
    assert!(e.can_edit_as_markdown(n.clone()).unwrap());
    let md = e.markdown(n.clone()).unwrap();
    e.set_markdown(n.clone(), md).unwrap();
    let s = e.state.lock().unwrap();
    let blocks = &s.lib.get(s.id(&n).unwrap()).unwrap().blocks;
    assert_eq!(blocks.iter().map(|b| (b.id, b.anchor.clone())).collect::<Vec<_>>(), [(BlockId(11), None), (BlockId(12), Some("a1b2c3".into()))]);
}

/// An empty paragraph with blocks under it, or a colour: Markdown would
/// lose that.
#[test]
fn an_empty_paragraph_that_carries_something_is_not_editable_as_markdown() {
    let e = engine("lossless-carries");
    let n = e.create_note(None, "Carries".into()).unwrap();
    let mut parent = text(12, "");
    parent.children = vec![text(13, "under it")];
    set_blocks(&e, &n, vec![text(11, "words"), parent]);
    assert!(!e.can_edit_as_markdown(n.clone()).unwrap());

    let mut coloured = text(12, "");
    coloured.bg = Some(learning_skills_core::Color(0xffee00));
    set_blocks(&e, &n, vec![text(11, "words"), coloured]);
    assert!(!e.can_edit_as_markdown(n).unwrap());
}

/// The phone's Edit as Markdown, round trip: every block with something
/// in it keeps its id; the empty ones go.
#[test]
fn editing_as_markdown_keeps_every_non_empty_blocks_id() {
    let e = engine("lossless-ids");
    let n = e.create_note(None, "Ids".into()).unwrap();
    set_blocks(&e, &n, vec![text(11, "one"), text(12, ""), text(13, "two"), text(14, ""), text(15, "three")]);
    assert!(e.can_edit_as_markdown(n.clone()).unwrap());
    let md = e.markdown(n.clone()).unwrap();
    e.set_markdown(n.clone(), md).unwrap();
    assert_eq!(block_ids(&e, &n), [BlockId(11), BlockId(13), BlockId(15)]);
}

/// A pairing's result holds the device's token: its debug form never
/// prints it (a panic or a log line carrying one stays safe).
#[test]
fn a_pairing_result_never_prints_its_token() {
    let token = "SECRET-token-abc123".to_string();
    let a = crate::PairResult { token: token.clone(), hub_id: "hub".into() };
    let b = crate::PairLinkResult { token: token.clone(), hub_id: "hub".into(), hub_name: "Mac".into(), host: "127.0.0.1".into(), port: 1 };
    for shown in [format!("{a:?}"), format!("{b:?}"), format!("{a:#?}"), format!("{b:#?}")] {
        assert!(!shown.contains(&token), "{shown}");
        assert!(shown.contains("hub"), "the rest is still there: {shown}");
    }
}

/// swift-api-gaps.md §2: Duplicate.
mod duplicate {
    use super::*;
    use crate::blocks_tests::{engine, pair};

    fn all_ids(e: &Engine, uid: &str) -> Vec<u64> {
        e.with(|s| {
            let doc = s.lib.get(s.id(uid)?).unwrap();
            let mut out = Vec::new();
            fn walk(b: &[Block], out: &mut Vec<u64>) {
                for b in b {
                    out.push(b.id.0);
                    if let BlockKind::Table(t) = &b.kind {
                        out.extend(t.rows.iter().flatten().map(|c| c.id.0));
                    }
                    walk(&b.children, out);
                }
            }
            walk(&doc.blocks, &mut out);
            Ok(out)
        })
        .unwrap()
    }

    /// The copy reads as its original does (decision 60), in the six
    /// cases the Mac pins too (`a_copy_reads_as_its_original_in_each_case`),
    /// so the Mac and the phone can't differ.
    #[test]
    fn a_copy_reads_as_its_original_in_each_case() {
        use crate::ai_levels::AiLevelChoice as C;
        type Setup = fn(&Engine, &str, &str);
        let cases: [(&str, Setup, C); 6] = [
            ("locked itself", |e, _, n| drop(e.set_ai_level(n.into(), C::Locked).unwrap()), C::Locked),
            ("under a locked parent, no mark of its own", |e, p, _| drop(e.set_ai_level(p.into(), C::Locked).unwrap()), C::Locked),
            ("hands off", |e, _, n| drop(e.set_ai_level(n.into(), C::HandsOff).unwrap()), C::HandsOff),
            (
                "hands off, then locked",
                |e, _, n| {
                    e.set_ai_level(n.into(), C::HandsOff).unwrap();
                    e.set_ai_level(n.into(), C::Locked).unwrap();
                },
                C::Locked,
            ),
            (
                "its own unlock under a locked parent: the copy has no mark, so it inherits the lock",
                |e, p, n| {
                    e.set_ai_level(p.into(), C::Locked).unwrap();
                    e.set_ai_level(n.into(), C::None).unwrap();
                },
                C::Locked,
            ),
            (
                "its own hands off under a locked parent reads locked (lock-holds-below.md), and so does the copy",
                |e, p, n| {
                    e.set_ai_level(n.into(), C::HandsOff).unwrap();
                    e.set_ai_level(p.into(), C::Locked).unwrap();
                },
                C::Locked,
            ),
        ];
        for (i, (what, setup, want)) in cases.into_iter().enumerate() {
            let e = engine(&format!("dup-level-{i}"));
            let p = e.create_note(None, "SYNC TEST parent".into()).unwrap();
            let n = e.create_note(Some(p.clone()), "SYNC TEST note".into()).unwrap();
            setup(&e, &p, &n);
            let copy = e.duplicate_note(n.clone()).unwrap();
            assert_eq!(e.ai_level(copy.clone()).unwrap().level, want, "{}: {what}", i + 1);
            assert!(e.children(Some(p.clone())).unwrap().iter().any(|r| r.uid == copy), "{what}: under the same parent");
        }
    }

    #[test]
    fn the_copy_has_the_text_the_title_the_parent_and_new_ids() {
        let e = engine("dup");
        let p = e.create_note(None, "SYNC TEST parent".into()).unwrap();
        let n = e.create_note(Some(p.clone()), "SYNC TEST note".into()).unwrap();
        e.set_markdown(n.clone(), "one\n\n- two\n  - three\n\n| a | b |\n|---|---|\n| c | d |\n".into()).unwrap();
        let kid = e.create_note(Some(n.clone()), "SYNC TEST under it".into()).unwrap();
        let copy = e.duplicate_note(n.clone()).unwrap();
        assert_ne!(copy, n);
        assert_eq!(e.editor_markdown(copy.clone()).unwrap(), e.editor_markdown(n.clone()).unwrap());
        let rows = e.children(Some(p.clone())).unwrap();
        let row = rows.iter().find(|r| r.uid == copy).expect("under the same parent");
        assert_eq!(row.title, "SYNC TEST note (copy)");
        assert_eq!(rows.last().unwrap().uid, copy, "at the end, as the Mac places it");
        assert_eq!(row.child_count, 0, "only the note, not {kid}");
        let (old, new) = (all_ids(&e, &n), all_ids(&e, &copy));
        assert_eq!(old.len(), new.len());
        assert!(new.iter().all(|i| !old.contains(i) && *i <= i64::MAX as u64), "new 63-bit ids");
    }

    #[test]
    fn a_copy_of_a_locked_note_is_locked() {
        let e = engine("dup-locked");
        let n = e.create_note(None, "SYNC TEST locked".into()).unwrap();
        let open = e.create_note(None, "SYNC TEST open".into()).unwrap();
        e.set_ai_level(n.clone(), crate::ai_levels::AiLevelChoice::Locked).unwrap();
        let copy = e.duplicate_note(n).unwrap();
        assert!(e.agent().read_note(copy.clone()).is_err());
        assert_eq!(e.ai_level(copy).unwrap().level, crate::ai_levels::AiLevelChoice::Locked);
        let copy = e.duplicate_note(open).unwrap();
        assert!(e.agent().read_note(copy).is_ok(), "an open note's copy is open");
    }

    #[test]
    fn a_copy_of_a_hands_off_note_is_hands_off() {
        let e = engine("dup-hands-off");
        let n = e.create_note(None, "SYNC TEST hands off".into()).unwrap();
        e.set_ai_level(n.clone(), crate::ai_levels::AiLevelChoice::HandsOff).unwrap();
        let copy = e.duplicate_note(n).unwrap();
        assert_eq!(e.ai_level(copy).unwrap().level, crate::ai_levels::AiLevelChoice::HandsOff);
    }

    #[test]
    fn a_title_at_the_cap_is_shortened_so_the_copy_fits() {
        let e = engine("dup-cap");
        // Multi-byte characters right up to the cap: cut at a character.
        let long: String = "é".repeat(caps::TITLE / 2);
        assert_eq!(long.len(), caps::TITLE);
        let n = e.create_note(None, long.clone()).unwrap();
        let copy = e.duplicate_note(n).unwrap();
        let title = e.tree().unwrap().into_iter().find(|r| r.uid == copy).unwrap().title;
        assert!(title.len() <= caps::TITLE && title.ends_with(" (copy)"), "{}", title.len());
        assert!(long.starts_with(title.trim_end_matches(" (copy)")));
        e.rename(copy, title).expect("a title the engine takes");
    }

    #[test]
    fn the_copy_syncs_as_an_ordinary_new_note() {
        let (phone, mac, pt, uid) = pair();
        let copy = phone.duplicate_note(uid.clone()).unwrap();
        phone.sync_via(&pt, true, 800).unwrap();
        mac.sync();
        assert_eq!(mac.texts(&copy), mac.texts(&uid));
    }

    #[test]
    fn an_unknown_note_is_not_found() {
        let e = engine("dup-unknown");
        assert!(matches!(e.duplicate_note("nope".into()), Err(EngineError::NotFound)));
    }
}
