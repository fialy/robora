//! A device for sync tests: an in-memory store whose notes are changed
//! through the library and its real save path (so the change log fills
//! as in the app), syncing with a fake hub over a `FakeTransport`.

#![allow(dead_code)]

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, RichText};
use learning_skills_hub::SharedHub;
use learning_skills_hub::testing::{FakeFiles, FakeTransport};
use learning_skills_store::{log, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{Crash, SyncReport, sync_once, sync_once_with};
use rusqlite::{Connection, OptionalExtension, params};

pub const LIBRARY: &str = "lib-1";

pub struct Device {
    pub name: String,
    pub conn: Connection,
    pub t: FakeTransport,
    clock: i64,
    /// On disk (`on_disk`): the folder holding library.db and assets/.
    pub dir: Option<std::path::PathBuf>,
}

impl Device {
    pub fn new(hub: &SharedHub, name: &str) -> Device {
        let conn = learning_skills_store::open_in_memory().unwrap();
        write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&conn, Some(LIBRARY)).unwrap();
        Device { name: name.into(), conn, t: FakeTransport::new(hub.clone()), clock: 1000, dir: None }
    }

    /// A device whose library is a file in a folder of its own (so it has
    /// an assets folder), talking to a hub whose pictures are `files`.
    pub fn on_disk(hub: &SharedHub, files: &FakeFiles, name: &str) -> Device {
        let dir = std::env::temp_dir().join(format!(
            "lsa-sync-{}-{}-{}",
            name.replace(' ', "-"),
            std::process::id(),
            learning_skills_core::block::random_block_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = learning_skills_store::open_at(&dir.join("library.db")).unwrap();
        write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&conn, Some(LIBRARY)).unwrap();
        let t = FakeTransport::with_files(hub.clone(), files.clone());
        Device { name: name.into(), conn, t, clock: 1000, dir: Some(dir) }
    }

    pub fn assets_dir(&self) -> std::path::PathBuf {
        self.dir.as_ref().expect("on_disk").join("assets")
    }

    /// A picture block showing `src`, added at the end of note `uid`.
    pub fn add_image(&mut self, uid: &str, src: &str) {
        let mut lib = self.lib();
        let id = self.id(uid).unwrap();
        let b = Block::new(
            BlockId(learning_skills_core::block::random_block_id()),
            BlockKind::Image { src: src.into(), alt: None, width: None },
        );
        lib.get_mut(id).unwrap().blocks.push(b);
        lib.mark_dirty(id);
        self.save(lib);
    }

    pub fn lib(&self) -> Library {
        read_library(&self.conn).unwrap()
    }

    pub fn save(&mut self, mut lib: Library) {
        self.clock += 1;
        save_changes_in(&self.conn, &mut lib, self.clock).unwrap();
    }

    pub fn id(&self, uid: &str) -> Option<DocId> {
        self.conn
            .query_row("SELECT id FROM cards WHERE uid = ?", params![uid], |r| r.get::<_, i64>(0))
            .optional()
            .unwrap()
            .map(|i| DocId(i as u64))
    }

    pub fn uid(&self, id: DocId) -> String {
        self.conn.query_row("SELECT uid FROM cards WHERE id = ?", params![id.0 as i64], |r| r.get(0)).unwrap()
    }

    /// A new note (paragraphs from `text`, one per blank-line block) under
    /// `parent`; its uid.
    pub fn create(&mut self, title: &str, parent: Option<&str>, text: &str) -> String {
        let mut lib = self.lib();
        let parent = parent.and_then(|p| self.id(p));
        let slug = format!("{}-{}", title.to_lowercase().replace(' ', "-"), learning_skills_core::block::random_block_id() % 100_000);
        let id = lib.add_with_slug(title, parent, slug).unwrap();
        lib.get_mut(id).unwrap().blocks = from_markdown(text);
        lib.mark_dirty(id);
        self.save(lib);
        self.uid(id)
    }

    pub fn set_text(&mut self, uid: &str, text: &str) {
        let mut lib = self.lib();
        let id = self.id(uid).unwrap();
        lib.get_mut(id).unwrap().blocks = from_markdown(text);
        lib.mark_dirty(id);
        self.save(lib);
    }

    /// Block `i`'s text becomes `text` (`i` past the end: a new block).
    /// Returns the text it had.
    pub fn edit_block(&mut self, uid: &str, i: usize, text: &str) -> Option<String> {
        let mut lib = self.lib();
        let id = self.id(uid).unwrap();
        let doc = lib.get_mut(id).unwrap();
        let old = if i < doc.blocks.len() {
            let old = doc.blocks[i].text.text.clone();
            doc.blocks[i].text = RichText::plain(text);
            Some(old)
        } else {
            let mut b = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Text);
            b.text = RichText::plain(text);
            doc.blocks.push(b);
            None
        };
        lib.mark_dirty(id);
        self.save(lib);
        old
    }

    pub fn remove_block(&mut self, uid: &str, i: usize) -> Option<String> {
        let mut lib = self.lib();
        let id = self.id(uid).unwrap();
        let doc = lib.get_mut(id).unwrap();
        if i >= doc.blocks.len() {
            return None;
        }
        let old = doc.blocks.remove(i).text.text;
        lib.mark_dirty(id);
        self.save(lib);
        Some(old)
    }

    pub fn rename(&mut self, uid: &str, title: &str) {
        let mut lib = self.lib();
        lib.set_title(self.id(uid).unwrap(), title);
        self.save(lib);
    }

    /// Move under `parent` (`None`: top level) at `index`; false if the
    /// library refuses (into itself).
    pub fn move_to(&mut self, uid: &str, parent: Option<&str>, index: usize) -> bool {
        let mut lib = self.lib();
        let id = self.id(uid).unwrap();
        let parent = parent.map(|p| self.id(p).unwrap());
        if !lib.move_doc(id, parent, index) {
            return false;
        }
        self.save(lib);
        true
    }

    pub fn delete(&mut self, uid: &str) {
        let mut lib = self.lib();
        lib.remove(self.id(uid).unwrap());
        self.save(lib);
    }

    pub fn sync(&self) -> SyncReport {
        sync_once(&self.conn, &self.t).unwrap()
    }

    pub fn sync_crash(&self, at: Crash) {
        let _ = sync_once_with(&self.conn, &self.t, Some(at));
    }

    pub fn texts(&self, uid: &str) -> Vec<String> {
        let lib = self.lib();
        let Some(id) = self.id(uid) else { return Vec::new() };
        lib.get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect()
    }

    pub fn title(&self, uid: &str) -> Option<String> {
        self.id(uid).map(|id| self.lib().get(id).unwrap().title.text.clone())
    }

    pub fn parent(&self, uid: &str) -> Option<String> {
        let id = self.id(uid)?;
        self.lib().parent(id).map(|p| self.uid(p))
    }

    /// Every note in tree order: (depth, uid, title, block texts).
    pub fn snapshot(&self) -> Vec<(usize, String, String, Vec<String>)> {
        let lib = self.lib();
        let mut out = Vec::new();
        fn walk(d: &Device, lib: &Library, ids: &[DocId], depth: usize, out: &mut Vec<(usize, String, String, Vec<String>)>) {
            for &id in ids {
                let doc = lib.get(id).unwrap();
                out.push((depth, d.uid(id), doc.title.text.clone(), doc.blocks.iter().map(|b| b.text.text.clone()).collect()));
                walk(d, lib, lib.children(id), depth + 1, out);
            }
        }
        walk(self, &lib, lib.roots(), 0, &mut out);
        out
    }

    /// Every live note's uid.
    pub fn uids(&self) -> Vec<String> {
        self.snapshot().into_iter().map(|s| s.1).collect()
    }

    pub fn pending(&self) -> usize {
        self.conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get::<_, i64>(0)).unwrap() as usize
    }
}

/// Faults off, then every device syncs, a few rounds over.
pub fn settle(devices: &[&Device]) {
    for _ in 0..6 {
        for d in devices {
            *d.t.faults.borrow_mut() = Default::default();
            d.sync();
        }
    }
}

pub fn assert_same(devices: &[&Device]) {
    let first = devices[0].snapshot();
    for d in &devices[1..] {
        assert_eq!(d.snapshot(), first, "{} differs from {}", d.name, devices[0].name);
    }
    for d in devices {
        assert_eq!(d.pending(), 0, "{} still has changes pending", d.name);
    }
}

pub fn conn_of(d: &Device) -> &Connection {
    &d.conn
}
