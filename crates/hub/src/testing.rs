//! For tests: a `FakeHub` (an in-memory `Hub`), its pictures, and a
//! transport that misbehaves on purpose.

use crate::{Hub, SharedHub};
use learning_skills_store::assets;
use learning_skills_store::change::Change;
use learning_skills_sync::{Fetched, PullResult, PushResult, Transport, TransportError};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The fake hub's pictures, by name; shared by the devices' transports.
pub type FakeFiles = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A real 1×1 PNG: the fake hub's "drawing" of any SVG.
pub const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF,
    0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60,
    0x82,
];

/// An in-memory hub.
pub fn fake_hub(library: &str) -> SharedHub {
    Arc::new(Mutex::new(Hub::in_memory(library)))
}

/// Faults to inject, each for the next call that can show it.
#[derive(Clone, Debug, Default)]
pub struct Faults {
    /// Refuse every call: no network.
    pub offline: bool,
    /// The hub stores the push, then the answer is lost.
    pub drop_push_answer: bool,
    /// A pull hands some changes out twice.
    pub duplicate: bool,
    /// A pull's batch arrives out of order.
    pub shuffle: bool,
    /// Every pull's batch arrives out of order, until cleared.
    pub keep_shuffling: bool,
    /// The next upload is cut off halfway: the hub gets half the bytes.
    pub cut_upload: bool,
    /// The next download is cut off halfway.
    pub cut_download: bool,
}

pub struct FakeTransport {
    pub hub: SharedHub,
    pub faults: RefCell<Faults>,
    /// The hub's pictures (give devices of one hub the same).
    pub files: FakeFiles,
    /// Picture requests made (uploads and downloads).
    pub asset_calls: RefCell<usize>,
    /// Its hello says it reads AI-access changes, as the hub this build
    /// runs does (`LocalTransport`). Off: an older hub, which gets none.
    pub ai_access: std::cell::Cell<bool>,
    /// Its hello says it reads chat changes (8a). Off by default, as
    /// before: the tests that need chats to go turn it on.
    pub chats: std::cell::Cell<bool>,
    /// Its hello says it takes recordings (off: an older hub).
    pub recordings: Cell<bool>,
    /// Times it was asked whether it takes recordings.
    pub recordings_asked: Cell<usize>,
    /// Whether its hello says it takes File blocks' files (off by default,
    /// as an older hub).
    pub takes_files: Cell<bool>,
    seed: RefCell<u64>,
}

impl FakeTransport {
    pub fn new(hub: SharedHub) -> FakeTransport {
        FakeTransport::with_files(hub, FakeFiles::default())
    }

    pub fn with_files(hub: SharedHub, files: FakeFiles) -> FakeTransport {
        FakeTransport {
            hub,
            faults: RefCell::new(Faults::default()),
            files,
            asset_calls: RefCell::new(0),
            ai_access: std::cell::Cell::new(true),
            chats: std::cell::Cell::new(false),
            recordings: Cell::new(false),
            recordings_asked: Cell::new(0),
            takes_files: Cell::new(false),
            seed: RefCell::new(0x9E3779B97F4A7C15),
        }
    }

    fn rand(&self) -> u64 {
        let mut s = self.seed.borrow_mut();
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }
}

impl Transport for FakeTransport {
    fn reads_chats(&self) -> Result<bool, TransportError> {
        if self.faults.borrow().offline {
            return Err(TransportError::Offline);
        }
        Ok(self.chats.get())
    }

    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        if self.faults.borrow().offline {
            return Err(TransportError::Offline);
        }
        Ok(self.ai_access.get())
    }

    fn takes_recordings(&self) -> Result<bool, TransportError> {
        self.recordings_asked.set(self.recordings_asked.get() + 1);
        if self.faults.borrow().offline {
            return Err(TransportError::Offline);
        }
        Ok(self.recordings.get())
    }

    fn takes_files(&self) -> Result<bool, TransportError> {
        if self.faults.borrow().offline {
            return Err(TransportError::Offline);
        }
        Ok(self.takes_files.get())
    }

    /// As the real hub: a File block's file (`files/…`) has its kind,
    /// size, content and hash (which its name starts with) checked; the
    /// same file again is fine, other bytes under its name refused. Cut
    /// part way: refused by its hash, nothing kept. Pictures and
    /// recordings go as before, by `put_asset`.
    fn put_file(&self, name: &str, path: &std::path::Path, sha256: &str) -> Result<(), TransportError> {
        let Some(bare) = learning_skills_store::files::from_wire(name) else {
            let bytes = std::fs::read(path).map_err(|e| TransportError::Permanent(e.to_string()))?;
            return self.put_asset(name, &bytes, sha256);
        };
        *self.asset_calls.borrow_mut() += 1;
        let (offline, cut) = {
            let mut f = self.faults.borrow_mut();
            (f.offline, std::mem::take(&mut f.cut_upload))
        };
        if offline {
            return Err(TransportError::Offline);
        }
        if !self.takes_files.get() {
            return Err(TransportError::Permanent("this hub takes no files".into()));
        }
        let bytes = std::fs::read(path).map_err(|e| TransportError::Permanent(e.to_string()))?;
        let got = if cut { &bytes[..bytes.len() / 2] } else { &bytes[..] };
        if assets::sha256_hex(got) != sha256 {
            return Err(TransportError::Permanent("the bytes don't match X-Sha256 (cut off?)".into()));
        }
        learning_skills_store::files::check_upload(bare, got).map_err(|e| TransportError::Permanent(e.into()))?;
        let mut files = self.files.lock().unwrap();
        match files.get(name) {
            Some(have) if have.as_slice() != got => Err(TransportError::Permanent("another file has this name".into())),
            Some(_) => Ok(()),
            None => {
                files.insert(name.to_string(), got.to_vec());
                Ok(())
            }
        }
    }

    /// A File block's file as stored, with the hash of the whole; cut
    /// part way, the device's check refuses what came. Pictures and
    /// recordings as before, by `get_asset`.
    fn get_into(&self, name: &str, out: &mut dyn std::io::Write, max: u64) -> Result<Option<String>, TransportError> {
        if learning_skills_store::files::from_wire(name).is_none() {
            let Some(f) = self.get_asset(name, None)? else { return Ok(None) };
            if f.bytes.len() as u64 > max {
                return Err(TransportError::TooBig(format!("at most {max} bytes")));
            }
            out.write_all(&f.bytes).map_err(|e| TransportError::Permanent(e.to_string()))?;
            return Ok(Some(f.sha256));
        }
        *self.asset_calls.borrow_mut() += 1;
        let (offline, cut) = {
            let mut f = self.faults.borrow_mut();
            (f.offline, std::mem::take(&mut f.cut_download))
        };
        if offline {
            return Err(TransportError::Offline);
        }
        if !self.takes_files.get() {
            return Err(TransportError::Permanent("this hub takes no files".into()));
        }
        let Some(bytes) = self.files.lock().unwrap().get(name).cloned() else { return Ok(None) };
        if bytes.len() as u64 > max {
            return Err(TransportError::TooBig(format!("at most {max} bytes")));
        }
        let sha256 = assets::sha256_hex(&bytes);
        let sent = if cut { &bytes[..bytes.len() / 2] } else { &bytes[..] };
        out.write_all(sent).map_err(|e| TransportError::Permanent(e.to_string()))?;
        Ok(Some(sha256))
    }

    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        let mut f = self.faults.borrow_mut();
        if f.offline {
            return Err(TransportError::Offline);
        }
        let r = self.hub.lock().unwrap().push(changes).map_err(TransportError::Permanent)?;
        if std::mem::take(&mut f.drop_push_answer) {
            return Err(TransportError::Offline);
        }
        Ok(r)
    }

    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.pull_from(&learning_skills_sync::Cursor { after, ..Default::default() }, limit)
    }

    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        let (offline, dup, shuffle) = {
            let mut f = self.faults.borrow_mut();
            (f.offline, std::mem::take(&mut f.duplicate), std::mem::take(&mut f.shuffle) || f.keep_shuffling)
        };
        if offline {
            return Err(TransportError::Offline);
        }
        let mut r = self.hub.lock().unwrap().pull_from(from, limit).map_err(TransportError::Permanent)?;
        if dup && !r.changes.is_empty() {
            let extra: Vec<_> = r.changes.iter().step_by(2).cloned().collect();
            r.changes.extend(extra);
        }
        if shuffle {
            let n = r.changes.len();
            for i in (1..n).rev() {
                let j = (self.rand() % (i as u64 + 1)) as usize;
                r.changes.swap(i, j);
            }
        }
        Ok(r)
    }
    /// As the real hub: the hash, the format and the size checked; the
    /// same picture again is fine, another under its name refused.
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        *self.asset_calls.borrow_mut() += 1;
        let (offline, cut) = {
            let mut f = self.faults.borrow_mut();
            (f.offline, std::mem::take(&mut f.cut_upload))
        };
        if offline {
            return Err(TransportError::Offline);
        }
        let got = if cut { &bytes[..bytes.len() / 2] } else { bytes };
        assets::valid_file_name(name).map_err(TransportError::Permanent)?;
        if assets::sha256_hex(got) != sha256 {
            return Err(TransportError::Permanent("the bytes don't match X-Sha256 (cut off?)".into()));
        }
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
        if got.len() as u64 > assets::max_bytes(&ext) {
            return Err(TransportError::TooBig(format!("at most {} bytes", assets::max_bytes(&ext))));
        }
        assets::check_file_as(got, &ext).map_err(|e| TransportError::Permanent(e.to_string()))?;
        let mut files = self.files.lock().unwrap();
        match files.get(name) {
            Some(have) if have.as_slice() != got => Err(TransportError::Permanent("another picture has this name".into())),
            Some(_) => Ok(()),
            None => {
                files.insert(name.to_string(), got.to_vec());
                Ok(())
            }
        }
    }

    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        *self.asset_calls.borrow_mut() += 1;
        let (offline, cut) = {
            let mut f = self.faults.borrow_mut();
            (f.offline, std::mem::take(&mut f.cut_download))
        };
        if offline {
            return Err(TransportError::Offline);
        }
        let Some(bytes) = self.files.lock().unwrap().get(name).cloned() else { return Ok(None) };
        let bytes = if png_width.is_some() && assets::is_svg_ext(name.rsplit_once('.').map_or("", |(_, e)| e)) { TINY_PNG.to_vec() } else { bytes };
        let sha256 = assets::sha256_hex(&bytes);
        let bytes = if cut { bytes[..bytes.len() / 2].to_vec() } else { bytes };
        Ok(Some(Fetched { bytes, sha256 }))
    }
}

/// A hub's storage that panics in the middle of a push once `trip` is
/// set: after the push's first change is written, before it ends (the
/// recovery tests, hub-poisoned-lock). Each trip panics once.
pub struct Tripwire {
    pub inner: Box<dyn crate::Storage>,
    pub trip: Arc<std::sync::atomic::AtomicBool>,
}

impl crate::Storage for Tripwire {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String> {
        self.inner.has(user, library, change_id)
    }
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String> {
        self.inner.rev(user, library, uid)
    }
    fn append(&mut self, user: &str, library: &str, change: &Change, rev: Option<i64>) -> Result<(), String> {
        self.inner.append(user, library, change, rev)
    }
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        self.inner.read(user, library, after, limit, max_bytes)
    }
    fn seq_of(&self, user: &str, library: &str, change_id: &str) -> Result<Option<u64>, String> {
        self.inner.seq_of(user, library, change_id)
    }
    fn first_from(&self, user: &str, library: &str, seq: u64) -> Result<Option<(u64, String)>, String> {
        self.inner.first_from(user, library, seq)
    }
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn crate::Storage) -> Result<PushResult, String>) -> Result<PushResult, String> {
        let trip = self.trip.clone();
        self.inner.atomically(&mut |s| f(&mut Tripping { s, trip: &trip }))
    }
}

struct Tripping<'a> {
    s: &'a mut dyn crate::Storage,
    trip: &'a std::sync::atomic::AtomicBool,
}

impl crate::Storage for Tripping<'_> {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String> {
        self.s.has(user, library, change_id)
    }
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String> {
        self.s.rev(user, library, uid)
    }
    fn append(&mut self, user: &str, library: &str, change: &Change, rev: Option<i64>) -> Result<(), String> {
        self.s.append(user, library, change, rev)?;
        if self.trip.swap(false, std::sync::atomic::Ordering::SeqCst) {
            panic!("a push that panics half-way (test)");
        }
        Ok(())
    }
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        self.s.read(user, library, after, limit, max_bytes)
    }
    fn seq_of(&self, user: &str, library: &str, change_id: &str) -> Result<Option<u64>, String> {
        self.s.seq_of(user, library, change_id)
    }
    fn first_from(&self, user: &str, library: &str, seq: u64) -> Result<Option<(u64, String)>, String> {
        self.s.first_from(user, library, seq)
    }
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn crate::Storage) -> Result<PushResult, String>) -> Result<PushResult, String> {
        self.s.atomically(f)
    }
}
