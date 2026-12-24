//! The sync rules in CLAUDE.md, checked on random scripts: three engines
//! and one hub in this process, made-up notes only. A seeded script of
//! creates, block edits and deletes (with marks), new blocks, renames,
//! moves, note deletes, offline spells, and syncs that go
//! wrong: a batch repeated or reordered, the push's answer lost, a crash
//! between apply and the cursor, the hub refusing.
//!
//! Checked after every sync:
//! - a change is marked pushed only once the hub holds it;
//! - the cursor never passes a change the device hasn't applied (or
//!   parked);
//! - a refused round marks nothing pushed and keeps the cursor;
//! - a batch out of order, or with a change twice in it, is refused
//!   whole: nothing of it applied or parked, the cursor kept;
//! - pulling everything again changes nothing and makes no new change.
//!
//! Checked once every device has synced:
//! - every device has the same tree, titles, slugs, blocks (ids, kinds,
//!   depths, text and marks);
//! - no text is lost unless a device that had it in front of it overwrote
//!   or deleted it (so an edit beats a delete, and a clash keeps both);
//! - surviving text is still in the block it was written to, or in a
//!   clash's "↳ also edited on …" block;
//! - every slug is the UUID its note was created with.
//!
//! The wide scripts (`wide_script`, `LSK_SYNC_WIDE=1` in the long run)
//! add the wider faults between the same steps, one kind per commit:
//! - more than 50 changes in one answer (a burst of new notes), and a
//!   device that stops for good after its first apply chunk, then starts
//!   again from its database.
//! - pictures and recordings (each device in its own folder, the hub's
//!   files shared), with uploads and downloads cut off halfway. At the
//!   end every picture and recording is on every device, byte for byte.
//! - the hub's disk filling part way through a round (a 507 after one
//!   write, with more than one push's worth waiting): the round says so,
//!   only what the hub took is marked pushed, the cursor stays.
//! - the connection cut at a round's first to fourth call (a push, a pull,
//!   a file), before the hub got it or after it did and only the answer
//!   was lost, and down for the rest of the round: nothing is marked
//!   pushed without the hub's answer, and the cursor stays honest.
//! - the hub stopping at one of those calls (before or after doing it) and
//!   starting again from its database file: the same rules hold, and the
//!   log, versions and seqs it had committed are all still there.
//! - the Mac removing a device for a few rounds, then pairing it again
//!   with the same library: those rounds say Unauthorized, mark nothing
//!   pushed and keep the cursor; what it made meanwhile goes after.
//! - clocks set apart by up to ±10 minutes, and one jumping back 1 to 10
//!   minutes part way: every change a device makes is stamped after every
//!   change it had applied, and one device's changes of one kind to one
//!   note reach the hub with rising stamps.
//! - the hub's file copied at one step and put back at a later one (a
//!   restore from a backup): each device starts over at its next round
//!   that reaches the hub, and the end checks above hold (no word lost).
//!   Until a device has, a round of it that fails may leave it pushed
//!   changes the hub lost and a cursor past the hub's log; the changes it
//!   sends again at their first clock (marked restated, on the device
//!   only) are left out of the two stamp checks.
//!
//! Not here yet: chat lines (a saved line isn't a change until 8a lands)
//! and AI locks (kept in `meta`, not synced).
//!
//! `cargo test -p learning_skills_engine --test sync_rules` runs a fixed
//! set of seeds. The long run:
//! `LSK_SYNC_SEED=<first> LSK_SYNC_RUNS=<scripts> LSK_SYNC_ROUNDS=<ops>
//!  cargo test --release -p learning_skills_engine --test sync_rules -- --ignored`
//! A failure prints its seed and the shortest script that still fails.

use learning_skills_engine::{Engine, NoteRow};
use learning_skills_hub::testing::{FakeFiles, FakeTransport, TINY_PNG};
use learning_skills_hub::{Hub, SharedHub, SqliteStorage};
use learning_skills_sync::{Change, Fetched, PullResult, PushResult, Transport, TransportError};
use rusqlite::{Connection, OptionalExtension, params};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const LIBRARY: &str = "lib-rules";
const DEVICES: usize = 3;
/// The change stamps' clock: each device its own, apart by these
/// milliseconds, moving on `TICK` at each of its steps. The same script
/// stamps the same, so the same side wins each clash, every run.
const CLOCK_START: u64 = 1_750_000_000_000;
const SKEW: [i64; DEVICES] = [0, 1_500, -800];
const TICK: u64 = 7;

// ----- the script --------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    Duplicate,
    Shuffle,
    LostAnswer,
    CrashBeforeCursor,
    Refused,
    OfflineSpell(u8),
    /// Wide scripts: the device stops for good after the first apply
    /// chunk (50 changes) of an answer is applied and its cursor saved,
    /// before the next; then it starts again from its database.
    CrashMidAnswer,
    /// Wide scripts: the next upload of a file is cut off halfway.
    CutUpload,
    /// Wide scripts: the next download of a file is cut off halfway.
    CutDownload,
    /// Wide scripts: the hub's disk fills after it takes one write (a
    /// push or a file) this round: every later one is a 507, nothing of
    /// it stored.
    DiskFullMidRound,
    /// Wide scripts: the connection drops at the round's `call`th call to
    /// the hub (a push, a pull, a file), and stays down for the rest of
    /// the round. `hub_did_it`: the hub got the call and did it, and only
    /// its answer was lost.
    CutConnection { call: u8, hub_did_it: bool },
    /// Wide scripts: the same cut, because the hub stopped there: it starts
    /// again from its database file (what it had committed), and the
    /// device's next call reaches the new one.
    HubRestart { call: u8, hub_did_it: bool },
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Create { dev: usize, parent: Option<usize> },
    Edit { dev: usize, note: usize, block: usize, mark: usize },
    AddBlock { dev: usize, note: usize, after: usize },
    DeleteBlock { dev: usize, note: usize, block: usize },
    Rename { dev: usize, note: usize },
    Move { dev: usize, note: usize, parent: Option<usize>, before: Option<usize> },
    Delete { dev: usize, note: usize },
    Sync { dev: usize, fault: Fault },
    /// Wide scripts: `n` new notes under one parent (or at the top)
    /// before anyone syncs, so the others pull more than one apply chunk
    /// (50 changes; a change is a note's) in one answer.
    Burst { dev: usize, parent: Option<usize>, n: usize },
    /// Wide scripts: a picture after a block of a note.
    Picture { dev: usize, note: usize, after: usize },
    /// Wide scripts: a recording after a block of a note, its file in the
    /// device's own `audio/`, waiting to go up.
    Recording { dev: usize, note: usize, after: usize },
    /// Wide scripts: the device's clock set off by `ms` (up to ±10
    /// minutes), at the start.
    Skew { dev: usize, ms: i64 },
    /// Wide scripts: the device's clock jumps back `ms`, once, part way.
    ClockBack { dev: usize, ms: u64 },
    /// Wide scripts: the Mac removes the device (its token stops working)
    /// for its next `rounds` syncs, then it's paired again with the same
    /// Mac and library. It goes on editing in between.
    Unpair { dev: usize, rounds: u8 },
    /// Wide scripts: a File block (a PDF or a text file) after a block
    /// of a note, its file in the device's `files/`, waiting to go up.
    File { dev: usize, note: usize, after: usize, text: bool },
    /// Wide scripts: for its next `rounds` syncs the device's hub says it
    /// takes no files (an older hub): they wait, then go.
    NoFiles { dev: usize, rounds: u8 },
    /// Wide scripts: a copy of the hub's file, taken now.
    HubBackup,
    /// Wide scripts: that copy put back over the hub's file, which starts
    /// again from it (a restore; hub-went-back.md).
    HubRestore,
    /// Wide scripts: a note set to an AI level on the device: 0 none
    /// (an unlock), 1 Hands Off, 2 locked (0a).
    Lock { dev: usize, note: usize, level: u8 },
    /// Wide scripts: a chat of `lines` lines (a question and its answers)
    /// saved and sent on the device (8a).
    Chat { dev: usize, lines: u8 },
}

/// xorshift64*: the same script for the same seed, on every machine.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> usize {
        (self.next() % n) as usize
    }
    fn maybe(&mut self, n: u64) -> Option<usize> {
        (self.below(4) != 0).then(|| self.below(n))
    }
}

fn script(seed: u64, len: usize) -> Vec<Op> {
    let mut r = Rng::new(seed);
    (0..len)
        .map(|_| {
            let dev = r.below(DEVICES as u64);
            match r.below(100) {
                0..14 => Op::Create { dev, parent: r.maybe(16) },
                14..38 => Op::Edit { dev, note: r.below(64), block: r.below(8), mark: r.below(5) },
                38..46 => Op::AddBlock { dev, note: r.below(64), after: r.below(8) },
                46..50 => Op::DeleteBlock { dev, note: r.below(64), block: r.below(8) },
                50..54 => Op::Rename { dev, note: r.below(64) },
                54..62 => Op::Move { dev, note: r.below(64), parent: r.maybe(64), before: r.maybe(64) },
                62..66 => Op::Delete { dev, note: r.below(64) },
                _ => {
                    let fault = match r.below(16) {
                        0 => Fault::Duplicate,
                        1 => Fault::Shuffle,
                        2 => Fault::LostAnswer,
                        3 => Fault::CrashBeforeCursor,
                        4 => Fault::Refused,
                        5 => Fault::OfflineSpell(1 + r.below(4) as u8),
                        _ => Fault::None,
                    };
                    Op::Sync { dev, fault }
                }
            }
        })
        .collect()
}

/// The same script as `script(seed)`, with the wider faults (coordination,
/// 2026-12-22) put in between its steps from a second stream, so the
/// plain scripts, and the seeds pinned to them, stay as they are.
fn wide_script(seed: u64, len: usize) -> Vec<Op> {
    let mut extra = Rng::new(seed ^ 0x5E_ED0F_FA17);
    let mut out = Vec::new();
    for op in script(seed, len) {
        out.push(op);
        let dev = extra.below(DEVICES as u64);
        match extra.below(100) {
            0..3 => out.push(Op::Burst { dev, parent: extra.maybe(16), n: 51 + extra.below(30) }),
            3..9 => out.push(Op::Sync { dev, fault: Fault::CrashMidAnswer }),
            9..13 => out.push(Op::Picture { dev, note: extra.below(64), after: extra.below(8) }),
            13..16 => out.push(Op::Recording { dev, note: extra.below(64), after: extra.below(8) }),
            16..19 => out.push(Op::Sync { dev, fault: Fault::CutUpload }),
            19..22 => out.push(Op::Sync { dev, fault: Fault::CutDownload }),
            // More than one push's worth (100 changes), so the 507 comes
            // between two of them.
            22..25 => {
                out.push(Op::Burst { dev, parent: extra.maybe(16), n: 101 + extra.below(30) });
                out.push(Op::Sync { dev, fault: Fault::DiskFullMidRound });
            }
            25..31 => {
                // Sometimes after a burst, so the cut can come between two
                // pushes, or two pulls, of one round.
                if extra.below(2) == 0 {
                    out.push(Op::Burst { dev, parent: extra.maybe(16), n: 101 + extra.below(130) });
                }
                let fault = Fault::CutConnection { call: 1 + extra.below(4) as u8, hub_did_it: extra.below(2) == 0 };
                out.push(Op::Sync { dev: extra.below(DEVICES as u64), fault });
            }
            36..39 => out.push(Op::Unpair { dev, rounds: 1 + extra.below(4) as u8 }),
            31..36 => {
                if extra.below(2) == 0 {
                    out.push(Op::Burst { dev, parent: extra.maybe(16), n: 101 + extra.below(130) });
                }
                let fault = Fault::HubRestart { call: 1 + extra.below(4) as u8, hub_did_it: extra.below(2) == 0 };
                out.push(Op::Sync { dev: extra.below(DEVICES as u64), fault });
            }
            _ => {}
        }
    }
    // The clocks, from a third stream: each set off by up to ±10 minutes
    // at the start, and one of them jumping back 1 to 10 minutes part way.
    let mut clocks = Rng::new(seed ^ 0xC10C_5E3D);
    let back = Op::ClockBack { dev: clocks.below(DEVICES as u64), ms: 60_000 + clocks.below(540_001) as u64 };
    let at = clocks.below(out.len() as u64 + 1);
    out.insert(at, back);
    for dev in (0..DEVICES).rev() {
        out.insert(0, Op::Skew { dev, ms: clocks.below(1_200_001) as i64 - 600_000 });
    }
    // A backup and its restore, from a fourth stream: the copy at one
    // step, put back at a later one.
    let mut restore = Rng::new(seed ^ 0x8E57_0BAC);
    let at = restore.below(out.len() as u64 + 1);
    out.insert(at, Op::HubBackup);
    let back = at + 1 + restore.below((out.len() - at) as u64);
    out.insert(back, Op::HubRestore);
    // File blocks, and spells of a hub that takes none, from a fifth
    // stream, so the four above (and the seeds pinned to them) stay as
    // they are.
    let mut files = Rng::new(seed ^ 0xF11E_5F11);
    for _ in 0..len / 12 {
        let dev = files.below(DEVICES as u64);
        let op = if files.below(4) == 0 {
            Op::NoFiles { dev, rounds: 1 + files.below(3) as u8 }
        } else {
            Op::File { dev, note: files.below(64), after: files.below(8), text: files.below(2) == 0 }
        };
        let at = files.below(out.len() as u64 + 1);
        out.insert(at, op);
    }
    // Locks, Hands Offs and unlocks, from a sixth stream, likewise.
    let mut locks = Rng::new(seed ^ 0xA1_10C5);
    for _ in 0..len / 10 {
        let op = Op::Lock { dev: locks.below(DEVICES as u64), note: locks.below(64), level: locks.below(3) as u8 };
        let at = locks.below(out.len() as u64 + 1);
        out.insert(at, op);
    }
    // Chats, from a seventh stream, likewise (lines a restored hub lost
    // go again, restate-chat-lines.md). `LSK_SYNC_CHATS=0` leaves them
    // out, to replay a seed found before they were in.
    let mut chats = Rng::new(seed ^ 0xC4A7_11E5);
    let n = if std::env::var("LSK_SYNC_CHATS").as_deref() == Ok("0") { 0 } else { len / 20 };
    for _ in 0..n {
        let op = Op::Chat { dev: chats.below(DEVICES as u64), lines: 2 + chats.below(3) as u8 };
        let at = chats.below(out.len() as u64 + 1);
        out.insert(at, op);
    }
    out
}

// ----- a device ----------------------------------------------------------

/// The device's database as a round sees it, stopping for good before the
/// second chunk of an answer is applied: the first is in, with its cursor.
struct StopsAfterOneChunk {
    conn: Connection,
    applied: Cell<usize>,
}

impl learning_skills_sync::Locked for StopsAfterOneChunk {
    fn run<R>(&self, f: impl FnOnce(&Connection) -> Result<R, learning_skills_sync::SyncError>) -> Result<R, learning_skills_sync::SyncError> {
        f(&self.conn)
    }
    fn run_apply(
        &self,
        f: impl FnOnce(&Connection) -> Result<Vec<learning_skills_sync::Event>, learning_skills_sync::SyncError>,
    ) -> Result<Vec<learning_skills_sync::Event>, learning_skills_sync::SyncError> {
        self.applied.set(self.applied.get() + 1);
        if self.applied.get() > 1 {
            return Err(learning_skills_sync::SyncError::Crashed);
        }
        // The apply migrates chats through a backup outside any
        // transaction (`prepare_chat_sync`, as every real caller runs it);
        // inside this one, the backup would wait on its lock for ever.
        learning_skills_store::chat::prepare_chat_sync(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let events = f(&self.conn)?;
        tx.commit()?;
        Ok(events)
    }
}

/// The fake hub's transport, refusing every call while `refuse` is set.
struct Hostile {
    inner: FakeTransport,
    refuse: Cell<bool>,
    /// Writes the hub still takes before its disk is full (a 507).
    room: Cell<Option<usize>>,
    /// `Fault::CutConnection` this round: the call it drops at, and
    /// whether the hub does that call first.
    cut: Cell<Option<(usize, bool)>>,
    /// The Mac removed this device: every call is a 401.
    unpaired: Cell<bool>,
    /// The cut is the hub stopping: it's opened again from this file.
    restart: Cell<bool>,
    hub_db: std::path::PathBuf,
    calls: Cell<usize>,
    /// Down since the cut, for the rest of the round.
    down: Cell<bool>,
    /// The call the cut dropped, once it has, and whether one of its kind
    /// had already gone through this round (the cut came between two).
    cut_at: Cell<Option<(&'static str, bool)>>,
    went: RefCell<HashSet<&'static str>>,
}

impl Hostile {
    fn check(&self) -> Result<(), TransportError> {
        if self.unpaired.get() {
            return Err(TransportError::Unauthorized);
        }
        if self.refuse.get() {
            return Err(TransportError::OverPlan("SYNC TEST: the account is full".into()));
        }
        Ok(())
    }

    /// One call over the connection: dropped at the cut (done first, if
    /// the hub got it) and refused as offline while it's down.
    fn over<T>(&self, what: &'static str, call: impl FnOnce() -> Result<T, TransportError>) -> Result<T, TransportError> {
        if self.down.get() {
            return Err(TransportError::Offline);
        }
        self.calls.set(self.calls.get() + 1);
        match self.cut.get() {
            Some((at, hub_did_it)) if at == self.calls.get() => {
                self.down.set(true);
                self.cut_at.set(Some((what, self.went.borrow().contains(what))));
                if hub_did_it {
                    let _ = call();
                }
                if self.restart.get() {
                    let storage = SqliteStorage::open(&self.hub_db).unwrap();
                    *self.inner.hub.lock().unwrap() = Hub::new(Box::new(storage), "local", LIBRARY);
                    self.down.set(false);
                }
                Err(TransportError::Offline)
            }
            _ => {
                self.went.borrow_mut().insert(what);
                call()
            }
        }
    }

    /// A write: refused whole once the disk is full.
    fn write(&self) -> Result<(), TransportError> {
        self.check()?;
        match self.room.get() {
            Some(0) => Err(TransportError::HubDiskFull(None)),
            Some(n) => {
                self.room.set(Some(n - 1));
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl Transport for Hostile {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.over("push", || {
            self.write()?;
            self.inner.push(changes)
        })
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.over("pull", || {
            self.check()?;
            self.inner.pull(after, limit)
        })
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.over("pull", || {
            self.check()?;
            self.inner.pull_from(from, limit)
        })
    }
    fn takes_recordings(&self) -> Result<bool, TransportError> {
        self.over("takes_recordings", || {
            self.check()?;
            self.inner.takes_recordings()
        })
    }
    fn reads_chats(&self) -> Result<bool, TransportError> {
        self.over("reads_chats", || {
            self.check()?;
            self.inner.reads_chats()
        })
    }
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        self.over("reads_ai_access", || {
            self.check()?;
            self.inner.reads_ai_access()
        })
    }
    fn takes_files(&self) -> Result<bool, TransportError> {
        self.over("takes_files", || {
            self.check()?;
            self.inner.takes_files()
        })
    }
    fn put_file(&self, name: &str, path: &std::path::Path, sha256: &str) -> Result<(), TransportError> {
        self.over("put_file", || {
            self.write()?;
            self.inner.put_file(name, path, sha256)
        })
    }
    fn get_into(&self, name: &str, out: &mut dyn std::io::Write, max: u64) -> Result<Option<String>, TransportError> {
        self.over("get_into", || {
            self.check()?;
            self.inner.get_into(name, out, max)
        })
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        self.over("put_asset", || {
            self.write()?;
            self.inner.put_asset(name, bytes, sha256)
        })
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.over("get_asset", || {
            self.check()?;
            self.inner.get_asset(name, png_width)
        })
    }
}

struct Device {
    name: String,
    db: std::path::PathBuf,
    engine: Engine,
    /// A second connection to its database, for what the engine doesn't
    /// show: the log and the cursor.
    side: Connection,
    t: Hostile,
    offline: u8,
    /// Syncs left before it's paired again (`Op::Unpair`).
    unpaired: u8,
    /// Syncs left before its hub takes files again (`Op::NoFiles`).
    no_files: u8,
    /// The hub was restored since its last round that went through.
    behind_restore: bool,
}

impl Device {
    /// In a folder of its own, so its `assets/` and `audio/` are its own;
    /// `files` is the hub's, the same for every device.
    fn new(hub: &SharedHub, files: &FakeFiles, dir: &std::path::Path, name: &str) -> Device {
        let hub_db = dir.join("hub.db");
        let dir = dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("library.db");
        {
            let conn = learning_skills_store::open_at(&db).unwrap();
            learning_skills_store::log::enable_sync(&conn, Some(LIBRARY)).unwrap();
        }
        let engine = Engine::open(db.to_string_lossy().into_owned(), name.into()).unwrap();
        let side = Connection::open(&db).unwrap();
        side.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        let inner = FakeTransport::with_files(hub.clone(), files.clone());
        inner.recordings.set(true);
        inner.takes_files.set(true);
        inner.chats.set(true);
        Device { name: name.into(), db, engine, side, t: Hostile {
                inner,
                refuse: Cell::new(false),
                room: Cell::new(None),
                cut: Cell::new(None),
                restart: Cell::new(false),
                unpaired: Cell::new(false),
                hub_db,
                calls: Cell::new(0),
                down: Cell::new(false),
                cut_at: Cell::new(None),
                went: RefCell::new(HashSet::new()),
            }, offline: 0, unpaired: 0, no_files: 0, behind_restore: false }
    }

    fn tree(&self) -> Vec<NoteRow> {
        self.engine.tree().unwrap()
    }

    fn cursor(&self) -> Option<String> {
        self.side
            .query_row("SELECT value FROM meta WHERE key = ?", [learning_skills_store::log::META_CURSOR], |r| r.get(0))
            .optional()
            .unwrap()
    }

    fn set_cursor(&self, c: &Option<String>) {
        let key = learning_skills_store::log::META_CURSOR;
        match c {
            Some(v) => self.side.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?, ?)", params![key, v]).unwrap(),
            None => self.side.execute("DELETE FROM meta WHERE key = ?", [key]).unwrap(),
        };
    }

    /// Ids of the changes waiting to go.
    fn waiting_ids(&self) -> BTreeSet<String> {
        self.side.prepare("SELECT change_id FROM pending_changes WHERE pushed = 0").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// Ids of the changes it has marked pushed, and how many wait.
    fn log(&self) -> (Vec<String>, usize) {
        let mut stmt = self.side.prepare("SELECT payload, pushed FROM pending_changes").unwrap();
        let rows: Vec<(String, i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        let mut pushed = vec![];
        let mut waiting = 0;
        for (payload, p) in rows {
            let c: Change = serde_json::from_str(&payload).unwrap();
            if p != 0 {
                pushed.push(c.id);
            } else {
                waiting += 1;
            }
        }
        (pushed, waiting)
    }

    /// Its changes not yet back from the hub: (id, stamp).
    /// Its changes sent again for a hub that lost them (a start over).
    fn restated(&self) -> HashSet<String> {
        let mut stmt = self.side.prepare("SELECT change_id FROM restated").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// The hub said it stored a change of ours past the cursor (a round
    /// cut short after its push): the next round pulls first.
    fn pulls_first(&self) -> bool {
        let meta = |k: &str| self.side.query_row("SELECT value FROM meta WHERE key = ?", [k], |r| r.get::<_, String>(0)).optional().unwrap();
        let cursor = meta("sync_cursor").and_then(|c| c.parse::<u64>().ok()).unwrap_or(0);
        meta("sync_acked").and_then(|a| a.split_once(' ').and_then(|(seq, _)| seq.parse::<u64>().ok())).is_some_and(|seq| seq > cursor)
    }

    /// A start over under way here (one a crash cut short).
    fn restating(&self) -> bool {
        self.side.query_row("SELECT value FROM meta WHERE key = 'sync_restating'", [], |r| r.get::<_, String>(0)).optional().unwrap().as_deref() == Some("1")
    }

    fn stamps(&self) -> Vec<(String, String)> {
        let mut stmt = self.side.prepare("SELECT change_id, hlc FROM pending_changes").unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    }

    fn handled(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for sql in ["SELECT change_id FROM applied_changes", "SELECT change_id FROM parked"] {
            let mut stmt = self.side.prepare(sql).unwrap();
            out.extend(stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap));
        }
        out
    }

    /// Its own folder (pictures in `assets/`, recordings in `audio/`).
    fn dir(&self) -> &std::path::Path {
        self.db.parent().unwrap()
    }

    /// Everything that must match on every device once all have synced.
    /// A file's path is written from `DIR`, its own folder.
    fn snapshot(&self) -> Snapshot {
        let own = self.dir().to_string_lossy().into_owned();
        let tree = self.tree();
        let notes = tree
            .iter()
            .map(|row| {
                let v = self.engine.note(row.uid.clone()).unwrap();
                let blocks = v
                    .blocks
                    .iter()
                    .map(|b| (b.id, format!("{:?} {} {:?}", b.kind, b.depth, b.runs).replace(&own, "DIR"), self.engine.block_markdown(row.uid.clone(), b.id).unwrap()))
                    .collect();
                (row.uid.clone(), blocks)
            })
            .collect();
        let tree = tree.into_iter().map(|r| (r.uid, r.slug, r.parent_uid, r.title, r.depth)).collect();
        Snapshot { tree, notes }
    }
}

type Blocks = Vec<(u64, String, String)>;

#[derive(Debug, PartialEq)]
struct Snapshot {
    tree: Vec<(String, String, Option<String>, String, u32)>,
    notes: BTreeMap<String, Blocks>,
}

/// A block's kind with the value of each field in `FILE_FIELDS` taken
/// out (`local_path: …`, `file: …`, `waiting: …`), and those values.
fn file_fields(kind: &str) -> (String, Vec<String>) {
    let mut skeleton = String::new();
    let mut values = vec![];
    let mut rest = kind;
    'outer: loop {
        for field in FILE_FIELDS {
            if let Some(i) = rest.find(field) {
                let after = &rest[i + field.len()..];
                let len = if after.starts_with("None") {
                    4
                } else if after.starts_with("Some(\"") {
                    match after.find("\")") {
                        Some(end) => end + 2,
                        None => after.len(),
                    }
                } else {
                    0
                };
                skeleton.push_str(&rest[..i + field.len()]);
                skeleton.push('?');
                values.push(after[..len].to_string());
                rest = &after[len..];
                continue 'outer;
            }
        }
        skeleton.push_str(rest);
        return (skeleton, values);
    }
}

/// Fields that say where a picture's or recording's file is, or why it
/// isn't here yet, in the order a kind's Debug writes them.
const FILE_FIELDS: [&str; 3] = ["local_path: ", "file: ", "waiting: "];

/// `after` is `before` with, at most, files that came down: a
/// `local_path` or `file` from None to Some (and then the recording's
/// `waiting` from Some to None). A file lost or moved, or any other
/// change, is a difference.
fn only_files_came(before: &Snapshot, after: &Snapshot) -> Result<(), String> {
    if before.tree != after.tree || before.notes.keys().ne(after.notes.keys()) {
        return Err(differences("before", before, "after", after));
    }
    for (uid, a) in &before.notes {
        let b = &after.notes[uid];
        if a.len() != b.len() {
            return Err(differences("before", before, "after", after));
        }
        for ((ida, ka, ma), (idb, kb, mb)) in a.iter().zip(b) {
            let (sa, va) = file_fields(ka);
            let (sb, vb) = file_fields(kb);
            if ida != idb || ma != mb || sa != sb || va.len() != vb.len() {
                return Err(format!("block {ida} of {uid} changed:\n  {ka}\n  {kb}"));
            }
            let came = sa.contains("local_path: ?") && va[0] == "None" && vb[0].starts_with("Some(")
                || sa.contains("file: ?") && va[0] == "None" && vb[0].starts_with("Some(");
            for (i, (x, y)) in va.iter().zip(&vb).enumerate() {
                // Once its file came, a recording no longer says why it waits.
                let fine = if came { i == 0 || y == "None" } else { x == y };
                if !fine {
                    return Err(format!("block {ida} of {uid}: a file was lost, moved or changed:\n  {ka}\n  {kb}"));
                }
            }
        }
    }
    Ok(())
}

/// What differs between two devices' snapshots, and nothing else.
fn differences(a_name: &str, a: &Snapshot, b_name: &str, b: &Snapshot) -> String {
    let mut out = String::new();
    for (name, x, y) in [(a_name, a, b), (b_name, b, a)] {
        for row in x.tree.iter().filter(|r| !y.tree.contains(r)) {
            out += &format!("  only {name} has the tree row {row:?}\n");
        }
    }
    let rows = |s: &Snapshot| s.tree.iter().map(|r| r.0.clone()).collect::<Vec<_>>();
    if rows(a) != rows(b) {
        out += &format!("  order on {a_name}: {:?}\n  order on {b_name}: {:?}\n", rows(a), rows(b));
    }
    for (uid, blocks) in &a.notes {
        let theirs = b.notes.get(uid);
        if theirs != Some(blocks) {
            let md = |v: &Blocks| v.iter().map(|(id, _, md)| format!("{id}: {md}")).collect::<Vec<_>>();
            out += &format!("  note {uid}:\n    {a_name}: {:?}\n    {b_name}: {:?}\n", md(blocks), theirs.map(md));
            if let Some(t) = theirs {
                for (x, y) in blocks.iter().zip(t) {
                    if x != y {
                        out += &format!("    first differing block:\n      {x:?}\n      {y:?}\n");
                        break;
                    }
                }
            }
        }
    }
    out
}

/// A real recording (`crates/store/src/testdata/tiny.m4a`), different for
/// each `n`: a `free` box after its `mdat`.
fn recording(n: u8) -> Vec<u8> {
    let mut b = include_bytes!("../../store/src/testdata/tiny.m4a").to_vec();
    b.extend_from_slice(&9u32.to_be_bytes());
    b.extend_from_slice(b"free");
    b.push(n);
    b
}

/// The files a snapshot's blocks show from a device's folder
/// (`DIR/assets/…`, `DIR/audio/…`), and those that aren't here.
fn shown_files(s: &Snapshot) -> (BTreeSet<String>, Vec<String>) {
    let mut here = BTreeSet::new();
    let mut missing = vec![];
    for (uid, blocks) in &s.notes {
        for (id, kind, _) in blocks {
            if kind.starts_with("Image") || kind.starts_with("Recording") {
                if kind.contains("local_path: None") || kind.contains("file: None") {
                    missing.push(format!("block {id} of {uid}: {kind}"));
                }
                let mut rest = kind.as_str();
                while let Some(i) = rest.find("\"DIR/") {
                    let path = &rest[i + 5..];
                    let end = path.find('"').unwrap_or(path.len());
                    here.insert(path[..end].to_string());
                    rest = &path[end..];
                }
            }
        }
    }
    (here, missing)
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric())
}

fn plain(b: &learning_skills_engine::BlockView) -> String {
    b.runs.iter().map(|r| r.text.as_str()).collect()
}

const CLASH: &str = "↳ also edited on ";

/// Every change on the hub, in its order: (id, stamp, note, kind).
fn hub_stamps(hub: &SharedHub) -> Vec<(String, String, String, &'static str)> {
    let h = hub.lock().unwrap();
    let r = h.pull(None, 1_000_000).unwrap();
    r.changes.iter().map(|p| (p.change.id.clone(), p.change.hlc.clone(), p.change.uid.clone(), p.change.op.kind())).collect()
}

fn hub_changes(hub: &SharedHub) -> Vec<(u64, String)> {
    let h = hub.lock().unwrap();
    let mut out = vec![];
    let mut after = None;
    loop {
        let r = h.pull(after, 10_000).unwrap();
        out.extend(r.changes.iter().map(|p| (p.seq, p.change.id.clone())));
        after = Some(r.next_cursor);
        if !r.has_more {
            return out;
        }
    }
}

// ----- running a script --------------------------------------------------

/// What the script wrote: each word, and the note and block it went to.
#[derive(Default)]
struct Model {
    written: HashMap<String, (String, u64)>,
    /// Words a device had in front of it when it overwrote or deleted
    /// them: these may go.
    gone: HashSet<String>,
    slugs: HashMap<String, String>,
    clashes: usize,
    edits_over_deletes: usize,
    deleted: HashSet<String>,
    /// Answers of more than one apply chunk cut after the first.
    cut_answers: usize,
    /// Rounds a full hub disk stopped after part of the push was taken.
    full_part_way: usize,
    /// Rounds the connection dropped in: the call it dropped, and whether
    /// the hub had done it.
    cuts: Vec<(&'static str, bool)>,
    /// Of those, at a push or pull after one of its kind went through.
    cuts_between: usize,
    /// Rounds the hub stopped in, and started again from its file.
    restarts: Vec<(&'static str, bool)>,
    /// Rounds refused because the Mac removed the device, and of those,
    /// ones with changes of its own waiting.
    unpaired_rounds: usize,
    unpaired_waiting: usize,
    /// Clocks that jumped back, and the widest a stamp's wall time was
    /// from the clocks' start, in milliseconds.
    clock_jumps: usize,
    widest_skew: u64,
    /// The hub put back from a copy, and rounds that went through for a
    /// device after one (it started over, if it had to).
    restores: usize,
    caught_up: usize,
    /// Pictures and recordings added, and those checked at the end.
    files: usize,
    files_checked: usize,
    /// File blocks made, ones checked on every device at the end, and
    /// spells of a hub that took no files.
    file_blocks: usize,
    file_blocks_checked: usize,
    no_files_spells: usize,
    /// AI levels set (0a).
    ai_sets: usize,
    /// Chats saved and sent (8a).
    chats: usize,
}

impl Model {
    fn forget(&mut self, text: &str) {
        self.gone.extend(words(text).filter(|w| !w.is_empty()).map(String::from));
    }
}

fn e<T>(r: Result<T, learning_skills_engine::EngineError>, what: &str) -> Result<T, String> {
    r.map_err(|err| format!("{what}: {err:?}"))
}

fn pick<T: Clone>(v: &[T], i: usize) -> Option<T> {
    (!v.is_empty()).then(|| v[i % v.len()].clone())
}

/// The note and every note under it, by the tree's order and depths.
fn subtree(tree: &[NoteRow], uid: &str) -> Vec<String> {
    let Some(i) = tree.iter().position(|r| r.uid == uid) else { return vec![] };
    let depth = tree[i].depth;
    std::iter::once(uid.to_string()).chain(tree[i + 1..].iter().take_while(|r| r.depth > depth).map(|r| r.uid.clone())).collect()
}

struct Run {
    _dir: tempfile::TempDir,
    hub: SharedHub,
    devs: Vec<Device>,
    m: Model,
    counter: usize,
    /// The note the last step touched, for `LSK_SYNC_TRACE`.
    touched: Option<String>,
    /// Each device's clock, in milliseconds.
    clocks: [u64; DEVICES],
}

impl Run {
    fn new() -> Run {
        let dir = tempfile::tempdir().unwrap();
        // On a file, as the Mac's is, so it can stop and start again.
        let storage = SqliteStorage::open(&dir.path().join("hub.db")).unwrap();
        let hub: SharedHub = std::sync::Arc::new(std::sync::Mutex::new(Hub::new(Box::new(storage), "local", LIBRARY)));
        let files = FakeFiles::default();
        let clocks = SKEW.map(|s| CLOCK_START.saturating_add_signed(s));
        let devs = ["Mac", "iPhone", "Neovim"][..DEVICES]
            .iter()
            .zip(clocks)
            .map(|(n, at)| {
                learning_skills_store::set_test_clock(Some(at));
                Device::new(&hub, &files, dir.path(), &format!("SYNC TEST {n}"))
            })
            .collect();
        Run { _dir: dir, hub, devs, m: Model::default(), counter: 0, touched: None, clocks }
    }

    /// `dev` takes a step: its clock moves on, and is the one read.
    fn clock(&mut self, dev: usize) {
        self.clocks[dev] += TICK;
        learning_skills_store::set_test_clock(Some(self.clocks[dev]));
    }

    fn word(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}{}x", self.counter)
    }

    fn apply(&mut self, op: Op) -> Result<(), String> {
        match op {
            Op::HubBackup => return self.hub_backup(),
            Op::HubRestore => return self.hub_restore(),
            _ => {}
        }
        let dev = match op {
            Op::Create { dev, .. }
            | Op::Edit { dev, .. }
            | Op::AddBlock { dev, .. }
            | Op::DeleteBlock { dev, .. }
            | Op::Rename { dev, .. }
            | Op::Move { dev, .. }
            | Op::Delete { dev, .. }
            | Op::Sync { dev, .. }
            | Op::Burst { dev, .. }
            | Op::Picture { dev, .. }
            | Op::Recording { dev, .. }
            | Op::Skew { dev, .. }
            | Op::ClockBack { dev, .. }
            | Op::Unpair { dev, .. }
            | Op::File { dev, .. }
            | Op::NoFiles { dev, .. }
            | Op::Lock { dev, .. }
            | Op::Chat { dev, .. } => dev,
            Op::HubBackup | Op::HubRestore => unreachable!("handled above"),
        };
        match op {
            Op::Sync { .. } => {}
            Op::Skew { ms, .. } => {
                self.clocks[dev] = self.clocks[dev].saturating_add_signed(ms);
                return Ok(());
            }
            Op::ClockBack { ms, .. } => {
                self.clocks[dev] = self.clocks[dev].saturating_sub(ms);
                self.m.clock_jumps += 1;
                return Ok(());
            }
            Op::Unpair { rounds, .. } => {
                self.devs[dev].unpaired = rounds;
                return Ok(());
            }
            Op::NoFiles { rounds, .. } => {
                self.devs[dev].no_files = rounds;
                self.m.no_files_spells += 1;
                return Ok(());
            }
            _ => self.clock(dev),
        }
        // Whatever its clock says, a change made here is stamped after
        // every change this device has already applied.
        let floor = self.seen_up_to(dev);
        let waiting_before: HashSet<String> = self.devs[dev].stamps().into_iter().map(|(id, _)| id).collect();
        self.step(op)?;
        if let Some(floor) = floor {
            let restated = self.devs[dev].restated();
            for (id, hlc) in self.devs[dev].stamps() {
                if !waiting_before.contains(&id) && !restated.contains(&id) && hlc <= floor {
                    return Err(format!("change {id} made on {} is stamped {hlc}, not after {floor}, a change it had already applied", self.devs[dev].name));
                }
            }
        }
        Ok(())
    }

    fn hub_db(&self) -> std::path::PathBuf {
        self._dir.path().join("hub.db")
    }

    fn hub_backup(&mut self) -> Result<(), String> {
        let to = self._dir.path().join("hub-backup.db");
        let _ = std::fs::remove_file(&to);
        Connection::open(self.hub_db()).unwrap().execute("VACUUM INTO ?", [to.to_str().unwrap()]).map_err(|e| format!("backup: {e}"))?;
        Ok(())
    }

    /// The copy put back, the hub started again from it.
    fn hub_restore(&mut self) -> Result<(), String> {
        let from = self._dir.path().join("hub-backup.db");
        if !from.exists() {
            return Ok(());
        }
        let mut h = self.hub.lock().unwrap();
        *h = Hub::in_memory(LIBRARY);
        let db = self.hub_db();
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
        }
        std::fs::copy(&from, &db).map_err(|e| format!("restore: {e}"))?;
        *h = Hub::new(Box::new(SqliteStorage::open(&db).unwrap()), "local", LIBRARY);
        drop(h);
        for d in &mut self.devs {
            d.behind_restore = true;
        }
        self.m.restores += 1;
        Ok(())
    }

    /// The latest stamp among the changes `dev` has applied.
    fn seen_up_to(&self, dev: usize) -> Option<String> {
        let handled = self.devs[dev].handled();
        hub_stamps(&self.hub).into_iter().filter(|(id, ..)| handled.contains(id)).map(|(_, hlc, ..)| hlc).max()
    }

    fn step(&mut self, op: Op) -> Result<(), String> {
        match op {
            Op::Create { dev, parent } => {
                let w = self.word("c");
                let d = &self.devs[dev];
                let p = parent.and_then(|p| pick(&d.tree(), p)).map(|r| r.uid);
                let uid = e(d.engine.create_note(p, format!("SYNC TEST {w}")), "create_note")?;
                self.touched = Some(format!("{uid} {w}"));
                let id = e(d.engine.insert_block_after(uid.clone(), None, w.clone()), "the first block")?;
                let slug = d.tree().into_iter().find(|r| r.uid == uid).ok_or("the new note isn't in the tree")?.slug;
                self.m.slugs.insert(uid.clone(), slug);
                self.m.written.insert(w, (uid, id));
            }
            Op::Edit { dev, note, block, mark } => {
                let w = self.word("e");
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                let v = e(d.engine.note(uid.clone()), "note")?;
                let Some(b) = pick(&v.blocks, block) else { return Ok(()) };
                // A picture or a recording isn't edited as text on every
                // device ("Edit this on the Mac").
                if !b.editable {
                    return Ok(());
                }
                let md = match mark {
                    0 => format!("{w} plain"),
                    1 => format!("{w} **bold**"),
                    2 => format!("*{w}* italic"),
                    3 => format!("{w} `code`"),
                    _ => format!("~~{w}~~ struck"),
                };
                let old = plain(&b);
                let ids = e(d.engine.set_block_markdown(uid.clone(), b.id, md, None), "set_block_markdown")?;
                if !ids.contains(&b.id) {
                    return Err(format!("editing block {} of {uid} on {} gave it new ids {ids:?}", b.id, d.name));
                }
                self.m.forget(&old);
                self.m.written.insert(w, (uid, b.id));
            }
            Op::AddBlock { dev, note, after } => {
                let w = self.word("a");
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                let v = e(d.engine.note(uid.clone()), "note")?;
                let after = pick(&v.blocks, after).map(|b| b.id);
                let id = e(d.engine.insert_block_after(uid.clone(), after, w.clone()), "insert_block_after")?;
                self.m.written.insert(w, (uid, id));
            }
            Op::DeleteBlock { dev, note, block } => {
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                let v = e(d.engine.note(uid.clone()), "note")?;
                let Some(b) = pick(&v.blocks, block) else { return Ok(()) };
                e(d.engine.delete_block(uid, b.id), "delete_block")?;
                self.m.forget(&plain(&b));
            }
            Op::Rename { dev, note } => {
                let w = self.word("r");
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                e(d.engine.rename(uid, format!("SYNC TEST {w}")), "rename")?;
            }
            Op::Move { dev, note, parent, before } => {
                let d = &self.devs[dev];
                let tree = d.tree();
                let Some(uid) = pick(&tree, note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                let own = subtree(&tree, &uid);
                let others: Vec<&NoteRow> = tree.iter().filter(|r| !own.contains(&r.uid)).collect();
                let p = parent.and_then(|p| pick(&others, p)).map(|r| r.uid.clone());
                let siblings: Vec<String> = others.iter().filter(|r| r.parent_uid == p).map(|r| r.uid.clone()).collect();
                let before = before.and_then(|b| pick(&siblings, b));
                e(d.engine.move_note(uid, p, before), "move_note")?;
            }
            Op::Delete { dev, note } => {
                let d = &self.devs[dev];
                let tree = d.tree();
                let Some(uid) = pick(&tree, note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                for u in subtree(&tree, &uid) {
                    let v = e(d.engine.note(u.clone()), "note")?;
                    for b in &v.blocks {
                        let t = plain(b);
                        self.m.forget(&t);
                    }
                    self.m.deleted.insert(u);
                }
                e(d.engine.delete(uid), "delete")?;
            }
            Op::Sync { dev, fault } => self.sync(dev, fault)?,
            Op::Skew { .. } | Op::ClockBack { .. } | Op::Unpair { .. } | Op::NoFiles { .. } | Op::HubBackup | Op::HubRestore => {}
            Op::Lock { dev, note, level } => {
                use learning_skills_store::ai_marks::{self, AiLevel};
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                let level = [AiLevel::None, AiLevel::HandsOff, AiLevel::Locked][level as usize];
                self.touched = Some(format!("{uid} ai {level:?}"));
                ai_marks::set_ai_level_in(&d.side, &uid, level).map_err(|e| format!("set_ai_level_in: {e}"))?;
                self.m.ai_sets += 1;
            }
            Op::Chat { dev, lines } => {
                use learning_skills_store::chat::{self, ChatLine, Sending};
                let w = self.word("chat");
                let lines: Vec<_> = (0..lines).map(|i| (None, ChatLine::new(if i == 0 { "user" } else { "assistant" }, &format!("{w} {i}")))).collect();
                self.touched = Some(format!("chat {w}"));
                let d = &mut self.devs[dev];
                // Ready to sync, as the engine makes them before a save.
                if !chat::prepare_chat_sync(&d.side) {
                    return Err("prepare_chat_sync refused".into());
                }
                chat::save_and_send_chat_in(&mut d.side, None, &format!("SYNC TEST {w}"), &lines, &[], learning_skills_store::now(), &Sending { open_from: None, providers: &[] })
                    .map_err(|e| format!("save_and_send_chat_in: {e}"))?;
                self.m.chats += 1;
            }
            Op::File { dev, note, after, text } => {
                let w = self.word("file");
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(format!("{uid} {w}"));
                let after = pick(&e(d.engine.note(uid.clone()), "note")?.blocks, after).map(|b| b.id);
                // Different bytes each time; a PDF's header, or plain text.
                let (bytes, name) = if text {
                    (format!("SYNC TEST {w}\n").into_bytes(), format!("{w}.txt"))
                } else {
                    let mut pdf = b"%PDF-1.4\n%SYNC TEST\n".to_vec();
                    pdf.extend_from_slice(w.as_bytes());
                    (pdf, format!("{w}.pdf"))
                };
                e(d.engine.add_file_for_tests(uid, after, bytes, name), "add_file_for_tests")?;
                self.m.files += 1;
                self.m.file_blocks += 1;
            }
            Op::Picture { dev, note, after } => {
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(uid.clone());
                let after = pick(&e(d.engine.note(uid.clone()), "note")?.blocks, after).map(|b| b.id);
                // A real PNG, different each time by its trailing bytes.
                self.counter += 1;
                let mut png = TINY_PNG.to_vec();
                png.extend_from_slice(&(self.counter as u64).to_be_bytes());
                e(d.engine.add_picture(uid, after, png, "png".into(), None), "add_picture")?;
                self.m.files += 1;
            }
            Op::Recording { dev, note, after } => {
                let w = self.word("rec");
                let d = &self.devs[dev];
                let Some(uid) = pick(&d.tree(), note).map(|r| r.uid) else { return Ok(()) };
                self.touched = Some(format!("{uid} {w}.m4a"));
                let after = pick(&e(d.engine.note(uid.clone()), "note")?.blocks, after).map(|b| b.id);
                // As the Mac records: the file in `audio/`, marked to go up
                // before its note is saved, then its block.
                let name = format!("{w}.m4a");
                let audio = d.dir().join("audio");
                std::fs::create_dir_all(&audio).unwrap();
                std::fs::write(audio.join(&name), recording(self.counter as u8)).unwrap();
                learning_skills_store::assets::record_added(&d.side, &name).map_err(|err| format!("record_added: {err:?}"))?;
                let id = e(d.engine.insert_block_after(uid.clone(), after, String::new()), "the recording's block")?;
                let line = learning_skills_core::format::markdown::audio_line(&name, 1.0, &w);
                let ids = e(d.engine.set_block_markdown(uid, id, line, None), "the recording's line")?;
                if ids != [id] {
                    return Err(format!("the recording's line became blocks {ids:?}, not block {id}"));
                }
                self.m.files += 1;
            }
            Op::Burst { dev, parent, n } => {
                let p = parent.and_then(|p| pick(&self.devs[dev].tree(), p)).map(|r| r.uid);
                self.touched = Some(format!("{n} notes under {p:?}"));
                for _ in 0..n {
                    let w = self.word("b");
                    let d = &self.devs[dev];
                    let uid = e(d.engine.create_note(p.clone(), format!("SYNC TEST {w}")), "a burst's note")?;
                    let id = e(d.engine.insert_block_after(uid.clone(), None, w.clone()), "a burst's block")?;
                    let slug = d.tree().into_iter().find(|r| r.uid == uid).ok_or("a burst's note isn't in the tree")?.slug;
                    self.m.slugs.insert(uid.clone(), slug);
                    self.m.written.insert(w, (uid, id));
                }
            }
        }
        Ok(())
    }

    /// One sync on `dev` with `fault`, then the per-round checks.
    fn sync(&mut self, dev: usize, fault: Fault) -> Result<(), String> {
        self.clock(dev);
        let d = &mut self.devs[dev];
        if let Fault::OfflineSpell(n) = fault {
            d.offline = n;
        }
        let offline = d.offline > 0;
        d.offline = d.offline.saturating_sub(1);
        let unpaired = d.unpaired > 0;
        d.unpaired = d.unpaired.saturating_sub(1);
        d.t.unpaired.set(unpaired);
        d.t.inner.takes_files.set(d.no_files == 0);
        d.no_files = d.no_files.saturating_sub(1);
        {
            let mut f = d.t.inner.faults.borrow_mut();
            *f = Default::default();
            f.offline = offline;
            match fault {
                Fault::Duplicate => f.duplicate = true,
                Fault::Shuffle => f.shuffle = true,
                Fault::LostAnswer => f.drop_push_answer = true,
                Fault::CutUpload => f.cut_upload = true,
                Fault::CutDownload => f.cut_download = true,
                _ => {}
            }
        }
        d.t.refuse.set(matches!(fault, Fault::Refused));
        d.t.room.set(matches!(fault, Fault::DiskFullMidRound).then_some(1));
        d.t.cut.set(match fault {
            Fault::CutConnection { call, hub_did_it } | Fault::HubRestart { call, hub_did_it } => Some((call as usize, hub_did_it)),
            _ => None,
        });
        d.t.restart.set(matches!(fault, Fault::HubRestart { .. }));
        d.t.calls.set(0);
        d.t.down.set(false);
        d.t.cut_at.set(None);
        d.t.went.borrow_mut().clear();
        // Behind a restore (or in a start over a crash cut short): the
        // round may start over, so its cursor needn't stay where it was.
        let restarting = d.behind_restore || d.restating();
        // A change of its own the hub took that no pull has read back:
        // the round pulls first (before its push), so a push that fails
        // after it may leave the cursor moved (its batches applied).
        let pulls_first = d.pulls_first();
        let cursor_before = d.cursor();
        let handled_before = d.handled();
        let (pushed_before, _) = d.log();
        let r = if matches!(fault, Fault::CrashMidAnswer) {
            // The notes' round on its own database, stopped after one chunk;
            // then the app starts again and reads what's stored.
            let w = StopsAfterOneChunk { conn: Connection::open(&d.db).unwrap(), applied: Cell::new(0) };
            w.conn.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
            let r = learning_skills_sync::sync_notes_locked(&w, &d.t);
            if w.applied.get() > 1 {
                self.m.cut_answers += 1;
            }
            drop(w);
            d.engine = Engine::open(d.db.to_string_lossy().into_owned(), d.name.clone()).unwrap();
            r.map(|x| (x.pushed, x.pulled)).map_err(|e| learning_skills_engine::EngineError::Other { message: format!("{e:?}") })
        } else {
            d.engine.sync_via(&d.t, true, 800).map(|x| (x.pushed as usize, x.pulled as usize))
        };
        if TRACE.load(std::sync::atomic::Ordering::Relaxed) {
            self.touched = Some(match &r {
                Ok((pushed, pulled)) => format!("pushed {pushed} pulled {pulled}"),
                Err(e) => format!("{e:?}"),
            });
        }
        d.t.refuse.set(false);
        d.t.unpaired.set(false);
        d.t.room.set(None);
        d.t.cut.set(None);
        d.t.down.set(false);
        let cut_at = d.t.cut_at.take();
        d.t.inner.faults.borrow_mut().offline = false;
        let behind = d.behind_restore && r.is_err();
        if d.behind_restore && r.is_ok() {
            d.behind_restore = false;
            self.m.caught_up += 1;
        }
        let d = &self.devs[dev];
        let at = |what: String| format!("sync on {} ({fault:?}): {what}", d.name);

        // It shows what its database holds.
        let shown: BTreeSet<String> = d.tree().into_iter().map(|r| r.uid).collect();
        let stored: BTreeSet<String> = d
            .side
            .prepare("SELECT uid FROM cards WHERE uid IS NOT NULL")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        if shown != stored {
            return Err(at(format!(
                "the engine shows notes its database doesn't hold, or misses some: shown only {:?}, stored only {:?}",
                shown.difference(&stored).collect::<Vec<_>>(),
                stored.difference(&shown).collect::<Vec<_>>()
            )));
        }
        // Pushed only once the hub holds it.
        let on_hub: HashMap<String, u64> = hub_changes(&self.hub).into_iter().map(|(s, id)| (id, s)).collect();
        let (pushed, _) = d.log();
        if let Some(id) = pushed.iter().find(|id| !on_hub.contains_key(*id))
            && !behind
        {
            return Err(at(format!("change {id} is marked pushed but the hub doesn't have it")));
        }
        // The cursor never passes a change it hasn't applied or parked.
        let cursor = d.cursor();
        if let Some(c) = cursor.as_deref().and_then(|c| c.parse::<u64>().ok())
            && !behind
        {
            let handled = d.handled();
            if let Some((id, seq)) = on_hub.iter().find(|(id, s)| **s <= c && !handled.contains(*id)) {
                let all = self.hub.lock().unwrap().pull(None, 100_000).unwrap().changes;
                let what = all.iter().find(|p| &p.change.id == id).map(|p| {
                    let op = serde_json::to_string(&p.change.op).unwrap_or_default();
                    format!("{} of {} from {}: {}", p.change.op.kind(), p.change.uid, p.change.device_name, &op[..op.len().min(200)])
                });
                return Err(at(format!("the cursor is at {c} but change {id} (seq {seq}) was never applied: {}", what.unwrap_or_default())));
            }
        }
        // Removed by the Mac: the round says so (the app asks to pair
        // again), nothing is marked pushed, the cursor stays, and what was
        // made meanwhile waits for the pairing.
        if unpaired && !offline {
            // (The crash round calls the sync crate directly, so its error
            // comes as text.)
            let said = match &r {
                Err(learning_skills_engine::EngineError::Unauthorized) => true,
                Err(learning_skills_engine::EngineError::Other { message }) => matches!(fault, Fault::CrashMidAnswer) && message.contains("Unauthorized"),
                _ => false,
            };
            // (A cut before the hub could answer is just offline.)
            if !said && cut_at.is_none() {
                return Err(at(format!("a round with the device removed ended with {r:?}, not Unauthorized")));
            }
            if cursor != cursor_before {
                return Err(at(format!("a round with the device removed moved the cursor from {cursor_before:?} to {cursor:?}")));
            }
            if pushed.len() > pushed_before.len() {
                return Err(at("a round with the device removed marked changes pushed".into()));
            }
            self.m.unpaired_rounds += 1;
            let (_, waiting) = d.log();
            if waiting > 0 {
                self.m.unpaired_waiting += 1;
            }
            return Ok(());
        }
        // A batch out of order, or with a change twice in it, is refused
        // whole (the hub's order is the contract): nothing of it applied,
        // the cursor where it was.
        if let (Fault::Duplicate | Fault::Shuffle, Err(e), false) = (fault, &r, offline) {
            if !format!("{e:?}").contains("out of order") {
                return Err(at(format!("a batch out of order failed with something else: {e:?}")));
            }
            if cursor != cursor_before && !restarting && !pulls_first {
                return Err(at(format!("a refused batch moved the cursor from {cursor_before:?} to {cursor:?}")));
            }
            if d.handled() != handled_before {
                return Err(at("part of a refused batch was applied or parked".into()));
            }
            return Ok(());
        }
        // The hub's disk filled part way: the round says so, what the hub
        // took is marked pushed (checked above), the rest waits, and the
        // cursor stays (nothing was pulled after the refused push).
        if let (Fault::DiskFullMidRound, Err(err), false) = (fault, &r, offline) {
            if !format!("{err:?}").contains(learning_skills_engine::MAC_DISK_FULL) {
                return Err(at(format!("a full hub disk was reported as something else: {err:?}")));
            }
            if cursor != cursor_before && !restarting && !pulls_first {
                return Err(at(format!("a round stopped by a full disk moved the cursor from {cursor_before:?} to {cursor:?}")));
            }
            if pushed.len() > pushed_before.len() {
                self.m.full_part_way += 1;
            }
            return Ok(());
        }
        if matches!(fault, Fault::Refused) || offline {
            if r.is_ok() && matches!(fault, Fault::Refused) {
                return Err(at("a refused round reported success".into()));
            }
            if cursor != cursor_before && !restarting {
                return Err(at(format!("the cursor moved from {cursor_before:?} to {cursor:?} in a round that didn't reach the hub")));
            }
            if pushed.len() > pushed_before.len() {
                return Err(at("a round that didn't reach the hub marked changes pushed".into()));
            }
            return Ok(());
        }
        // The connection dropped part way: what the hub took is marked
        // pushed only if its answer came (checked above), the cursor is
        // where the last applied answer left it (above too), and a round
        // cut during its notes says it didn't finish. The rest goes next
        // round; what the hub did without answering is taken there once.
        if let (Some((what, between)), false) = (cut_at, offline) {
            if let Fault::HubRestart { hub_did_it, .. } = fault {
                self.m.restarts.push((what, hub_did_it));
            }
            if let Fault::CutConnection { hub_did_it, .. } = fault {
                self.m.cuts.push((what, hub_did_it));
                if between && matches!(what, "push" | "pull") {
                    self.m.cuts_between += 1;
                }
            }
            if matches!(what, "push" | "pull") && r.is_ok() {
                return Err(at(format!("a round whose {what} was cut reported success")));
            }
            return Ok(());
        }
        // Stopped part way: the checks above hold; the rest of the answer
        // comes in a later round.
        if matches!(fault, Fault::LostAnswer | Fault::CrashMidAnswer) {
            return Ok(());
        }
        r.map_err(|e| at(format!("{e:?}")))?;
        if matches!(fault, Fault::CrashBeforeCursor) {
            // Applied, then the device stopped before the cursor was
            // written: the next round pulls the same batches again.
            d.set_cursor(&cursor_before);
            return Ok(());
        }
        // A repeat has no effect: everything since the last cursor again.
        // Files may still come down in the repeat (a cut download, one that
        // wasn't tried yet): whether they're here is left out of it.
        let before = d.snapshot();
        // Every change, on the hub or waiting here, by id: one that waited
        // may go in the repeat (the hub may hold it already), but none
        // is new and none is gone.
        let changes_before: BTreeSet<String> = on_hub.keys().cloned().chain(d.waiting_ids()).collect();
        d.set_cursor(&cursor_before);
        d.engine.sync_via(&d.t, true, 800).map_err(|e| at(format!("the repeat: {e:?}")))?;
        let after = d.snapshot();
        if let Err(what) = only_files_came(&before, &after) {
            return Err(at(format!("pulling the same changes again changed the library:\n{what}")));
        }
        let changes_after: BTreeSet<String> = hub_changes(&self.hub).into_iter().map(|(_, id)| id).chain(d.waiting_ids()).collect();
        if changes_after != changes_before {
            let new: Vec<&String> = changes_after.difference(&changes_before).collect();
            let gone: Vec<&String> = changes_before.difference(&changes_after).collect();
            return Err(at(format!("pulling the same changes again made {} new changes and lost {}: new {new:?}, lost {gone:?}", new.len(), gone.len())));
        }
        Ok(())
    }

    /// The hub's log for each note named in `text`, and where each
    /// device's sync record for it stands (`LSK_SYNC_HISTORY=1`).
    fn history(&self, text: &str) -> String {
        if std::env::var("LSK_SYNC_HISTORY").is_err() {
            return String::new();
        }
        let h = self.hub.lock().unwrap();
        let all = h.pull(None, 100_000).unwrap().changes;
        let mut out = String::new();
        let named = text.lines().filter(|l| l.starts_with("  only") || l.starts_with("  note"));
        let uids: BTreeSet<&str> = named.flat_map(|l| l.split(['"', ' ', ':'])).filter(|w| w.len() == 36 && w.starts_with("01")).collect();
        for uid in uids {
            out += &format!("  the hub's log for {uid}:\n");
            for p in all.iter().filter(|p| p.change.uid == uid) {
                let c = &p.change;
                let op = serde_json::to_string(&c.op).unwrap_or_default();
                out += &format!("    seq {} {} from {} at {}: {}\n", p.seq, c.op.kind(), c.device_name, c.hlc, &op[..op.len().min(160)]);
            }
            for d in &self.devs {
                let row: Option<(String, i64, String, String)> = d
                    .side
                    .query_row("SELECT slug, deleted, base_body, COALESCE(parent_uid, '') FROM note_sync WHERE uid = ?", [uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                    .optional()
                    .unwrap();
                let parked: Vec<String> = d
                    .side
                    .prepare("SELECT reason || ' ' || change_id FROM parked WHERE payload LIKE '%' || ? || '%'")
                    .unwrap()
                    .query_map([uid], |r| r.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                let pending: Vec<String> = d
                    .side
                    .prepare("SELECT kind || CASE pushed WHEN 1 THEN ' pushed' ELSE ' waiting' END FROM pending_changes WHERE uid = ? ORDER BY rowid")
                    .unwrap()
                    .query_map([uid], |r| r.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                let row = row.map(|(slug, deleted, body, parent)| (slug, deleted, body.len(), parent));
                out += &format!("    {}: note_sync (slug, deleted, body bytes, parent) {row:?}, parked {parked:?}, its log {pending:?}\n", d.name);
            }
        }
        out
    }

    /// Every device syncs, with no faults, until a whole round changes
    /// nothing; then the end checks.
    fn settle_and_check(&mut self) -> Result<(), String> {
        // Back online, and paired again.
        for d in &mut self.devs {
            d.offline = 0;
            d.unpaired = 0;
            d.no_files = 0;
        }
        let mut last = None;
        for _ in 0..8 {
            for i in 0..DEVICES {
                self.sync(i, Fault::None)?;
            }
            let now: Vec<Snapshot> = self.devs.iter().map(Device::snapshot).collect();
            if last.as_ref() == Some(&now) {
                break;
            }
            last = Some(now);
        }
        let snaps = last.unwrap();
        // AI marks (0a): every mark any device made or took is held, the
        // same, by every device, whatever the hub lost to a restore. A
        // mark missing on a device means the AI there may read a note
        // locked on another.
        let rows: Vec<_> = self.devs.iter().map(|d| ai_rows(&d.side)).collect();
        for (i, r) in rows.iter().enumerate().skip(1) {
            if *r != rows[0] {
                let only = |a: &Vec<(String, String, Option<i64>, Option<String>, String)>, b: &Vec<(String, String, Option<i64>, Option<String>, String)>| a.iter().filter(|m| !b.contains(m)).map(|m| format!("{m:?}")).collect::<Vec<_>>().join("\n  ");
                return Err(format!(
                    "the devices' AI marks differ:\n only on {}:\n  {}\n only on {}:\n  {}",
                    self.devs[0].name, only(&rows[0], r), self.devs[i].name, only(r, &rows[0])
                ));
            }
        }
        // Chats (8a): every chat, with every line, on every device.
        let chats: Vec<_> = self.devs.iter().map(|d| chat_lines(&d.side)).collect();
        for (i, c) in chats.iter().enumerate().skip(1) {
            if *c != chats[0] {
                return Err(format!("the devices' chats differ:\n {}: {:?}\n {}: {:?}", self.devs[0].name, chats[0], self.devs[i].name, c));
            }
        }
        for (i, s) in snaps.iter().enumerate().skip(1) {
            if *s != snaps[0] {
                let diff = differences(&self.devs[0].name, &snaps[0], &self.devs[i].name, s);
                return Err(format!("the devices don't agree after syncing:\n{diff}{}", self.history(&diff)));
            }
        }
        let s = &snaps[0];
        // One device's changes of one kind to one note reached the hub in
        // the order they were made, each stamped after the one before,
        // whatever its clock did. Only per kind: a body the hub refused as
        // stale stays pending with its stamp and is sent again after the
        // merge, so a later rename of the same note can go ahead of it.
        // That loses nothing: bodies and deletes are ordered by the hub's
        // version (`base_rev`), not by stamp (apply.rs, top), and titles,
        // places and study each keep a stamp of their own.
        // (`a_body_sent_again_with_an_older_stamp_still_beats_a_later_delete`)
        let mut last: HashMap<(String, String, &str), String> = HashMap::new();
        let restated: HashSet<String> = self.devs.iter().flat_map(Device::restated).collect();
        for (id, hlc, uid, kind) in hub_stamps(&self.hub) {
            if restated.contains(&id) {
                continue;
            }
            let device = hlc.splitn(3, '.').nth(2).unwrap_or_default().to_string();
            if let Some(before) = last.get(&(device.clone(), uid.clone(), kind))
                && hlc <= *before
            {
                let all = self.hub.lock().unwrap().pull(None, 1_000_000).unwrap().changes;
                let log: Vec<String> = all
                    .iter()
                    .filter(|p| p.change.uid == uid)
                    .map(|p| format!("seq {} {} {} from {}", p.seq, p.change.op.kind(), p.change.hlc, p.change.device_name))
                    .collect();
                return Err(format!("change {id} to {uid} is stamped {hlc}, not after the same device's change to it before ({before}); the hub's log for it:\n{}", log.join("\n")));
            }
            last.insert((device, uid, kind), hlc);
        }
        for (_, hlc, ..) in hub_stamps(&self.hub) {
            let wall: u64 = hlc.split('.').next().and_then(|w| w.parse().ok()).unwrap_or(CLOCK_START);
            self.m.widest_skew = self.m.widest_skew.max(wall.abs_diff(CLOCK_START));
        }
        // Every picture and recording is here on every device, the same.
        let (files, missing) = shown_files(s);
        if !missing.is_empty() {
            return Err(format!("after syncing, files aren't here: {missing:#?}"));
        }
        for rel in &files {
            let first = std::fs::read(self.devs[0].dir().join(rel)).map_err(|err| format!("{rel} on {}: {err}", self.devs[0].name))?;
            for d in &self.devs[1..] {
                let other = std::fs::read(d.dir().join(rel)).map_err(|err| format!("{rel} on {}: {err}", d.name))?;
                if other != first {
                    return Err(format!("{rel} differs on {} ({} bytes) from {} ({} bytes)", d.name, other.len(), self.devs[0].name, first.len()));
                }
            }
        }
        self.m.files_checked += files.len();
        // Every File block's file is here on every device, the same bytes
        // under the same name, and it says so (`file_states`).
        for uid in s.notes.keys() {
            let mut first: Option<Vec<(String, Vec<u8>)>> = None;
            for d in &self.devs {
                let states = d.engine.file_states(uid.clone()).map_err(|err| format!("file_states of {uid} on {}: {err:?}", d.name))?;
                let mut here = vec![];
                for f in states {
                    if f.state != learning_skills_engine::FileStateKind::OnThisDevice {
                        return Err(format!("after syncing, File block {} ({}) of {uid} on {} is {:?}, not here", f.block_id, f.name, d.name, f.state));
                    }
                    let path = f.path.ok_or_else(|| format!("File block {} of {uid} on {} has no path", f.block_id, d.name))?;
                    let bytes = std::fs::read(&path).map_err(|err| format!("{path} on {}: {err}", d.name))?;
                    let bare = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
                    here.push((bare, bytes));
                }
                match &first {
                    None => first = Some(here),
                    Some(f) if *f != here => {
                        let names = |v: &[(String, Vec<u8>)]| v.iter().map(|(n, b)| format!("{n} ({} bytes)", b.len())).collect::<Vec<_>>();
                        return Err(format!("{uid}'s files differ on {}: {:?}, against {:?} on {}", d.name, names(&here), names(f), self.devs[0].name));
                    }
                    Some(_) => {}
                }
            }
            self.m.file_blocks_checked += first.map_or(0, |f| f.len());
        }
        // Slugs: the UUID each note was created with, never another.
        let mut seen = HashSet::new();
        for (uid, slug, ..) in &s.tree {
            let uuid = slug.len() == 36 && slug.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() });
            if !uuid || !seen.insert(slug.clone()) {
                return Err(format!("note {uid} has slug {slug:?}, not a UUID of its own"));
            }
            if self.m.slugs.get(uid) != Some(slug) {
                return Err(format!("note {uid} has slug {slug:?}; it was created with {:?}", self.m.slugs.get(uid)));
            }
        }
        // Nothing lost that nobody deleted; ids kept; clashes marked.
        let mut found: HashMap<&str, Vec<(&str, u64, &str)>> = HashMap::new();
        for (uid, blocks) in &s.notes {
            for (id, _, md) in blocks {
                for w in words(md) {
                    found.entry(w).or_default().push((uid, *id, md));
                }
            }
        }
        for (w, (uid, id)) in &self.m.written {
            if self.m.gone.contains(w) {
                continue;
            }
            let Some(places) = found.get(w.as_str()) else {
                return Err(format!("{w}, written to block {id} of {uid}, is gone, and no device that had it deleted or overwrote it"));
            };
            if self.m.deleted.contains(uid) {
                self.m.edits_over_deletes += 1;
            }
            if places.iter().any(|(u, i, _)| u == uid && i == id) {
                continue;
            }
            if places.iter().any(|(.., md)| md.contains(CLASH)) {
                self.m.clashes += 1;
                continue;
            }
            return Err(format!("{w} was written to block {id} of {uid} but is now only in {places:?}"));
        }
        Ok(())
    }
}

static TRACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// None if the script keeps every rule, else what broke.
/// A step, with a panic in it (a check's own bug, say) taken as its
/// failure, so a run still prints its seed and shortest script.
fn step(f: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let what = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        Err(format!("panicked: {what}"))
    })
}

fn run(ops: &[Op]) -> Option<String> {
    let mut r = Run::new();
    let trace = TRACE.load(std::sync::atomic::Ordering::Relaxed);
    for (i, &op) in ops.iter().enumerate() {
        r.touched = None;
        let res = step(|| r.apply(op));
        if trace {
            eprintln!("trace {i}: {op:?} -> {}", r.touched.take().unwrap_or_default());
        }
        if let Err(e) = res {
            return Some(format!("step {i} ({op:?}): {e}"));
        }
    }
    step(|| r.settle_and_check()).err().map(|e| format!("at the end: {e}"))
}

#[derive(Default)]
struct Tally {
    clashes: usize,
    edits_over_deletes: usize,
    syncs: usize,
    cut_answers: usize,
    files_checked: usize,
    file_blocks_checked: usize,
    no_files_spells: usize,
    ai_sets: usize,
    chats: usize,
    full_part_way: usize,
    clock_jumps: usize,
    widest_skew: u64,
    cuts: BTreeMap<(&'static str, bool), usize>,
    cuts_between: usize,
    restarts: BTreeMap<(&'static str, bool), usize>,
    unpaired_rounds: usize,
    unpaired_waiting: usize,
    restores: usize,
    caught_up: usize,
    restated: usize,
}

fn run_counted(ops: &[Op], tally: &mut Tally) -> Option<String> {
    let mut r = Run::new();
    for (i, &op) in ops.iter().enumerate() {
        if let Err(e) = step(|| r.apply(op)) {
            return Some(format!("step {i} ({op:?}): {e}"));
        }
    }
    let end = step(|| r.settle_and_check()).err().map(|e| format!("at the end: {e}"));
    tally.clashes += r.m.clashes;
    tally.edits_over_deletes += r.m.edits_over_deletes;
    tally.cut_answers += r.m.cut_answers;
    tally.files_checked += r.m.files_checked;
    tally.file_blocks_checked += r.m.file_blocks_checked;
    tally.no_files_spells += r.m.no_files_spells;
    tally.ai_sets += r.m.ai_sets;
    tally.chats += r.m.chats;
    tally.full_part_way += r.m.full_part_way;
    tally.clock_jumps += r.m.clock_jumps;
    tally.cuts_between += r.m.cuts_between;
    tally.unpaired_rounds += r.m.unpaired_rounds;
    tally.unpaired_waiting += r.m.unpaired_waiting;
    tally.restores += r.m.restores;
    tally.caught_up += r.m.caught_up;
    tally.restated += r.devs.iter().map(|d| d.restated().len()).sum::<usize>();
    for &c in &r.m.restarts {
        *tally.restarts.entry(c).or_default() += 1;
    }
    for &c in &r.m.cuts {
        *tally.cuts.entry(c).or_default() += 1;
    }
    tally.widest_skew = tally.widest_skew.max(r.m.widest_skew);
    tally.syncs += ops.iter().filter(|o| matches!(o, Op::Sync { .. })).count();
    end
}

/// The shortest script that still fails: drop chunks, then single ops.
/// With `LSK_SYNC_LIKE` set, only a failure whose message contains it
/// counts, so a script doesn't shrink into a different failure.
fn shrink(mut ops: Vec<Op>, budget: usize) -> Vec<Op> {
    let like = std::env::var("LSK_SYNC_LIKE").ok();
    let mut tries = 0;
    let mut chunk = ops.len() / 2;
    while chunk >= 1 && tries < budget {
        let mut i = 0;
        while i < ops.len() && tries < budget {
            let mut shorter = ops.clone();
            shorter.drain(i..(i + chunk).min(ops.len()));
            tries += 1;
            if run(&shorter).is_some_and(|e| like.as_ref().is_none_or(|l| e.contains(l.as_str()))) {
                ops = shorter;
            } else {
                i += chunk;
            }
        }
        chunk /= 2;
    }
    ops
}

fn check_seeds(seeds: impl Iterator<Item = u64>, len: usize) {
    check_seeds_with(seeds, len, script);
}

fn check_seeds_with(seeds: impl Iterator<Item = u64>, len: usize, make: fn(u64, usize) -> Vec<Op>) -> Tally {
    let mut tally = Tally::default();
    let mut scripts = 0;
    for seed in seeds {
        let ops = make(seed, len);
        if let Some(e) = run_counted(&ops, &mut tally) {
            let short = shrink(shrink(ops, 3_000), 3_000);
            // `LSK_SYNC_TRACE=1`: every step of the short script, with the
            // note it touched or what its sync did.
            TRACE.store(std::env::var("LSK_SYNC_TRACE").is_ok(), std::sync::atomic::Ordering::Relaxed);
            let again = run(&short).unwrap_or_default();
            panic!(
                "seed {seed} ({len} ops) broke a sync rule: {e}\n\nshortest script ({} ops), which fails with: {again}\n{short:#?}\n\nreplay: LSK_SYNC_SEED={seed} LSK_SYNC_RUNS=1 LSK_SYNC_ROUNDS={len} cargo test -p learning_skills_engine --test sync_rules -- --ignored",
                short.len()
            );
        }
        scripts += 1;
    }
    if !tally.cuts.is_empty() {
        let cuts: Vec<String> = tally
            .cuts
            .iter()
            .map(|((what, did), n)| format!("{n} at a {what}{}", if *did { " the hub did" } else { "" }))
            .collect();
        println!("connections cut: {}; {} of them between two pushes or two pulls", cuts.join(", "), tally.cuts_between);
    }
    if !tally.restarts.is_empty() {
        let at: Vec<String> = tally
            .restarts
            .iter()
            .map(|((what, did), n)| format!("{n} at a {what}{}", if *did { " it did" } else { "" }))
            .collect();
        println!("hub restarts: {}", at.join(", "));
    }
    if tally.restores > 0 {
        println!("hub restores: {}, {} rounds through after one, {} changes sent again", tally.restores, tally.caught_up, tally.restated);
    }
    if tally.file_blocks_checked > 0 {
        println!("{} File blocks' files on every device, {} spells of a hub taking no files", tally.file_blocks_checked, tally.no_files_spells);
    }
    if tally.chats > 0 {
        println!("{} chats, every line on every device at the end", tally.chats);
    }
    if tally.ai_sets > 0 {
        println!("{} AI levels set, every mark held alike by every device at the end", tally.ai_sets);
    }
    if tally.unpaired_rounds > 0 {
        println!("{} rounds refused with the device removed, {} with its own changes waiting", tally.unpaired_rounds, tally.unpaired_waiting);
    }
    println!(
        "{scripts} scripts of {len} ops: {} syncs, {} clashes kept, {} edits kept over a delete, {} answers cut after their first chunk, {} files on every device, {} rounds stopped part way by a full hub disk, {} clocks jumped back, stamps up to {} s from the start",
        tally.syncs, tally.clashes, tally.edits_over_deletes, tally.cut_answers, tally.files_checked, tally.full_part_way, tally.clock_jumps, tally.widest_skew / 1000
    );
    tally
}

/// A check that panics (its own bug) fails its step like any check, so
/// the run prints its seed and shortest script instead of stopping.
#[test]
fn a_panic_in_a_check_fails_its_step_with_its_words() {
    let e = step(|| {
        let (before, after) = (std::hint::black_box(2usize), std::hint::black_box(1usize));
        Err(format!("{}", after - before))
    });
    assert!(e.is_err_and(|e| e.starts_with("panicked: ") && e.contains("overflow")), "a panic is a failure, with its words");
    assert_eq!(step(|| Ok(())), Ok(()));
}

/// The repeat's check lets a file come down, and nothing else: a file
/// lost or moved, or a field beside it changed, fails it.
#[test]
fn a_repeat_may_bring_files_but_never_lose_or_move_one() {
    let snap = |kind: &str| Snapshot { tree: vec![], notes: BTreeMap::from([("n".to_string(), vec![(7, kind.to_string(), "md".to_string())])]) };
    let pic = |alt: &str, path: &str| snap(&format!("Image {{ src: \"p.png\", alt: {alt}, width: None, local_path: {path} }} 0 []"));
    let rec = |file: &str, waiting: &str| snap(&format!("Recording {{ name: \"r\", duration_s: 1.0, file: {file}, waiting: {waiting} }} 0 []"));
    let here = "Some(\"DIR/assets/p.png\")";
    let ok = |a: &Snapshot, b: &Snapshot| only_files_came(a, b).is_ok();
    assert!(ok(&pic("None", "None"), &pic("None", here)), "a picture came down");
    assert!(ok(&pic("None", here), &pic("None", here)), "nothing changed");
    assert!(!ok(&pic("None", here), &pic("None", "None")), "a picture was lost");
    assert!(!ok(&pic("None", here), &pic("None", "Some(\"DIR/assets/q.png\")")), "a picture moved");
    assert!(!ok(&pic("None", "None"), &pic("Some(\"x\")", here)), "its alt changed as it came");
    let file = "Some(\"DIR/audio/r.m4a\")";
    let way = "Some(\"On the way\")";
    assert!(ok(&rec("None", way), &rec(file, "None")), "a recording came down");
    assert!(!ok(&rec(file, "None"), &rec("None", way)), "a recording was lost");
    assert!(!ok(&rec("None", way), &rec("None", "Some(\"Waiting for Wi-Fi\")")), "its words changed, no file came");
    assert!(!ok(&rec("None", way), &rec(file, way)), "it came, still saying it's on the way");
}

/// Found by the wide run (seed 20261223021): the phone's push is taken
/// but its answer lost; the Mac pulls the notes and deletes one; then the
/// hub goes back. The Mac sends that note again with the phone's own
/// first id, stamped with the Mac's device. The phone must take it as its
/// own echo, so its waiting creation goes and the Mac's delete stands
/// there too; before, it kept the note while every other device deleted it.
#[test]
fn a_creation_sent_again_by_another_device_is_our_echo_and_its_delete_stands() {
    let ops = vec![
        Op::HubBackup,
        Op::Burst { dev: 1, parent: Some(2), n: 129 },
        Op::Sync { dev: 1, fault: Fault::CutConnection { call: 1, hub_did_it: true } },
        Op::Sync { dev: 0, fault: Fault::None },
        Op::Delete { dev: 0, note: 0 },
        Op::HubRestore,
    ];
    assert_eq!(run(&ops), None);
}

/// Found by the same seed: in the repeat, the phone sends changes it
/// held back while it read the restored hub again, some of which the hub
/// already holds by id (the Mac sent them again). They're no new change
/// and none is lost; a count of changes took them as 100 gone.
#[test]
fn a_repeat_that_sends_what_the_hub_already_holds_makes_and_loses_nothing() {
    let ops = vec![
        Op::HubBackup,
        Op::Create {
        dev: 0,
        parent: None,
        },
        Op::Create {
        dev: 0,
        parent: Some(
                3,
        ),
        },
        Op::Create {
        dev: 0,
        parent: Some(
                12,
        ),
        },
        Op::Burst {
        dev: 1,
        parent: Some(
                15,
        ),
        n: 121,
        },
        Op::Sync {
        dev: 0,
        fault: Fault::CutConnection {
                call: 4,
                hub_did_it: false,
        },
        },
        Op::Sync {
        dev: 1,
        fault: Fault::CutDownload,
        },
        Op::Burst {
        dev: 1,
        parent: Some(
                2,
        ),
        n: 129,
        },
        Op::Sync {
        dev: 1,
        fault: Fault::CutConnection {
                call: 1,
                hub_did_it: true,
        },
        },
        Op::Sync {
        dev: 0,
        fault: Fault::None,
        },
        Op::Delete {
        dev: 0,
        note: 0,
        },
        Op::HubRestore,
    ];
    assert_eq!(run(&ops), None);
}

/// The Mac's body edit is refused as stale (Neovim's edit came first),
/// and Neovim then deletes the note. The Mac's body goes again after the
/// merge, stamped when the merge made it (after its first stamp: an
/// unsent body takes the clock of its last edit, 13548b6): the delete
/// didn't see that edit, so the note comes back with it, on every device.
/// With Neovim's clock ahead the body is still stamped before the delete,
/// so the edit wins with an older stamp; with the clocks alike it's
/// stamped after it. Either way the same: an edit beats a delete by what
/// the delete saw, never by clock.
#[test]
fn a_body_sent_again_with_an_older_stamp_still_beats_a_later_delete() {
    body_sent_again_beats_a_later_delete(60_000, true);
}

#[test]
fn a_body_sent_again_stamped_after_a_later_delete_still_beats_it() {
    body_sent_again_beats_a_later_delete(0, false);
}

fn body_sent_again_beats_a_later_delete(skew: i64, older: bool) {
    let (mac, neovim) = (0, 2);
    let mut r = Run::new();
    let steps = [
        Op::Skew { dev: neovim, ms: skew },
        Op::Create { dev: neovim, parent: None },
        Op::Sync { dev: neovim, fault: Fault::None },
        Op::Sync { dev: mac, fault: Fault::None },
        Op::Edit { dev: mac, note: 0, block: 0, mark: 0 },
    ];
    for op in steps {
        r.apply(op).unwrap();
    }
    let edit = format!("e{}x", r.counter);
    let (_, mac_stamp) = r.devs[mac].stamps().into_iter().next().expect("the Mac's edit waits to go");
    for op in [
        Op::Edit { dev: neovim, note: 0, block: 0, mark: 1 },
        Op::Sync { dev: neovim, fault: Fault::None },
        Op::Delete { dev: neovim, note: 0 },
        Op::Sync { dev: neovim, fault: Fault::None },
        Op::Sync { dev: mac, fault: Fault::None },
    ] {
        r.apply(op).unwrap();
    }
    let log = hub_stamps(&r.hub);
    let delete = log.iter().find(|(.., kind)| *kind == "deleted").expect("Neovim's delete is on the hub");
    let device = |hlc: &str| hlc.rsplit('.').next().map(str::to_string);
    let resent = log.iter().rev().find(|(_, hlc, _, kind)| *kind == "body" && device(hlc) == device(&mac_stamp)).expect("the Mac's edit reached the hub");
    assert!(resent.1 > mac_stamp, "stamped after its first stamp, when the merge made it: {} vs {mac_stamp}", resent.1);
    assert_eq!(resent.1 < delete.1, older, "the Mac's edit stamped before the delete: {older} ({} vs {})", resent.1, delete.1);
    let at = |x: &(String, String, String, &str)| log.iter().position(|y| y.0 == x.0).unwrap();
    assert!(at(resent) > at(delete), "the Mac's edit should reach the hub after the delete");
    r.settle_and_check().unwrap();
    for d in &r.devs {
        let tree = d.tree();
        let row = tree.first().unwrap_or_else(|| panic!("the note didn't come back on {}", d.name));
        let text: Vec<String> = d.engine.note(row.uid.clone()).unwrap().blocks.iter().map(plain).collect();
        assert!(text.iter().any(|t| t.contains(&edit)), "{} lost the Mac's edit {edit}: {text:?}", d.name);
    }
}

#[test]
fn the_sync_rules_hold_on_random_scripts() {
    check_seeds(1..=64, 120);
}

/// Seed 2161 hung at step 97: a block cleared on one device clashed with
/// an edit for the second time, and the merge's twin id walk went round
/// for good. It ends now, and the devices agree.
#[test]
fn seed_2161_a_cleared_block_clashing_again_ends() {
    check_seeds(2161..=2161, 120);
}

/// The wider faults on their own scripts: so far, more than 50 changes
/// in one answer, and a stop after its first chunk.
/// The wide seeds in a default run: the fewest from 1 at which every
/// wide fault fires.
const WIDE_SEEDS: u64 = 7;

#[test]
fn the_sync_rules_hold_with_the_wider_faults() {
    // A handful by default, so the crate's tests stay quick; all 48 with
    // `LSK_SYNC_WIDE=1` (BUILD-CHECK.md, before merges).
    let seeds = if std::env::var("LSK_SYNC_WIDE").is_ok() { 48 } else { WIDE_SEEDS };
    let t = check_seeds_with(1..=seeds, 120, wide_script);
    assert!(t.cut_answers > 0, "no answer had more than 50 changes to cut");
    assert!(t.files_checked > 0, "no picture or recording was left to check");
    assert!(t.file_blocks_checked > 0 && t.no_files_spells > 0, "no File block was left to check, or no hub took none");
    assert!(t.full_part_way > 0, "no round was stopped part way by a full hub disk");
    for need in [("push", true), ("push", false), ("pull", true), ("pull", false)] {
        assert!(t.cuts.get(&need).is_some_and(|n| *n > 0), "no connection was cut at a {need:?}");
    }
    for need in [("push", true), ("push", false), ("pull", false)] {
        assert!(t.restarts.get(&need).is_some_and(|n| *n > 0), "the hub never stopped at a {need:?}");
    }
    assert!(t.unpaired_waiting > 0, "no device was removed with changes of its own waiting");
    assert!(t.cuts_between > 0, "no connection was cut between two pushes or two pulls of one round");
    assert!(t.clock_jumps > 0 && t.widest_skew > 60_000, "the clocks weren't set apart or sent back");
    assert!(t.restores > 0 && t.caught_up > 0 && t.restated > 0, "no restore sent anything again ({} restores)", t.restores);
    // Chats with the restores (restate-chat-lines.md test 5): every
    // device ends with the same chats, lines and titles (the end check).
    assert!(t.chats > 0, "no chat was made");
}

#[test]
#[ignore]
fn the_sync_rules_hold_on_many_random_scripts() {
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let first = env("LSK_SYNC_SEED").unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let runs = env("LSK_SYNC_RUNS").unwrap_or(200);
    let len = env("LSK_SYNC_ROUNDS").unwrap_or(300) as usize;
    // `LSK_SYNC_WIDE=1`: the scripts with the wider faults.
    let wide = std::env::var("LSK_SYNC_WIDE").is_ok();
    println!("seeds {first}..{}{}", first + runs, if wide { " (wide)" } else { "" });
    check_seeds_with(first..first + runs, len, if wide { wide_script } else { script });
}

/// Found by seed 20261223021 on the wide run: the phone's two blocks, the
/// first taken by the hub with the answer cut, the Mac crashing mid-answer
/// on its pull, then the hub put back from before all of it. Pulling the
/// same changes again on the Mac must make nothing new.
#[test]
fn a_restore_after_a_crash_mid_answer_makes_nothing_new_on_a_second_pull() {
    let ops = vec![
        Op::HubBackup,
        Op::Create { dev: 0, parent: None },
        Op::Sync { dev: 0, fault: Fault::None },
        Op::Sync { dev: 1, fault: Fault::None },
        Op::AddBlock { dev: 1, note: 36, after: 0 },
        Op::Sync { dev: 1, fault: Fault::CutConnection { call: 1, hub_did_it: true } },
        Op::AddBlock { dev: 1, note: 57, after: 3 },
        Op::Sync { dev: 0, fault: Fault::CrashMidAnswer },
        Op::HubRestore,
    ];
    assert_eq!(run(&ops), None);
}

/// Runs `ops`, keeping the phone's body change that the hub took without
/// answering (after step `cut`), then the end's checks; returns the run
/// and that change's id.
fn run_keeping_the_cut_change(ops: &[Op], cut: usize) -> (Run, (String, String)) {
    let mut r = Run::new();
    let mut x = None;
    for (i, &op) in ops.iter().enumerate() {
        if let Err(e) = step(|| r.apply(op)) {
            panic!("step {i} ({op:?}): {e}");
        }
        if i == cut {
            let w: Vec<(String, String)> = r.devs[1].side.prepare("SELECT change_id, hlc FROM pending_changes WHERE pushed = 0 AND sent = 1 AND kind = 'body'").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            assert_eq!(w.len(), 1, "one body change the hub took without answering");
            x = w.into_iter().next();
        }
    }
    if let Err(e) = step(|| r.settle_and_check()) {
        panic!("at the end: {e}");
    }
    (r, x.expect("the cut change"))
}

/// After the merge into X, which the restored hub lost, the merged
/// change went under a new id, stamped after X; the Mac, which
/// applied X, and the phone each have every block once and agree; and the
/// phone took its merged change coming back as its own (nothing waits).
fn one_copy_each_and_the_phone_s_echo(r: &Run, (x, x_hlc): &(String, String)) {
    let phone_bodies: Vec<(String, String)> = {
        let h = r.hub.lock().unwrap();
        h.pull(None, 10_000).unwrap().changes.iter()
            .filter(|p| p.change.device_name == r.devs[1].name && matches!(p.change.op, learning_skills_sync::Op::NoteBodySet { .. }))
            .map(|p| (p.change.id.clone(), p.change.hlc.clone())).collect()
    };
    assert!(!phone_bodies.iter().any(|(id, _)| id == x), "the restored hub lost X: {phone_bodies:?}");
    let [(_, merged_hlc)] = phone_bodies.as_slice() else { panic!("one merged change from the phone: {phone_bodies:?}") };
    // Stamped when the merge made it, after X (an unsent body takes the
    // clock of its last edit, 13548b6); the hub's order and the Mac's
    // merge below don't go by it.
    assert!(merged_hlc > x_hlc, "the merged change is stamped after X: {merged_hlc} vs {x_hlc}");
    let applied_x: bool = r.devs[0].side.query_row("SELECT count(*) FROM applied_changes WHERE change_id = ?", [x], |r| r.get::<_, i64>(0)).unwrap() == 1;
    assert!(applied_x, "the Mac applied X");
    let mac = r.devs[0].snapshot();
    let phone = r.devs[1].snapshot();
    for (who, s) in [("Mac", &mac), ("phone", &phone)] {
        for (uid, blocks) in &s.notes {
            let mut ids: Vec<u64> = blocks.iter().map(|b| b.0).collect();
            let mut texts: Vec<&str> = blocks.iter().map(|b| b.2.as_str()).collect();
            ids.sort();
            ids.dedup();
            texts.sort();
            texts.dedup();
            assert_eq!(ids.len(), blocks.len(), "{who}: a block twice in {uid}: {blocks:?}");
            assert_eq!(texts.len(), blocks.len(), "{who}: a text twice in {uid}: {blocks:?}");
            assert_eq!(blocks.len(), 3, "{who}: the Mac's block and the phone's two in {uid}: {blocks:?}");
        }
    }
    assert_eq!(mac.notes, phone.notes, "the Mac and the phone agree");
    assert!(r.devs[1].waiting_ids().is_empty(), "the phone took its merged change back as its own: {:?}", r.devs[1].waiting_ids());
}

#[test]
fn a_merged_change_sent_again_after_a_restore_leaves_one_copy_of_each_block() {
    let ops = [
        Op::HubBackup,
        Op::Create { dev: 0, parent: None },
        Op::Sync { dev: 0, fault: Fault::None },
        Op::Sync { dev: 1, fault: Fault::None },
        Op::AddBlock { dev: 1, note: 36, after: 0 },
        Op::Sync { dev: 1, fault: Fault::CutConnection { call: 1, hub_did_it: true } },
        Op::AddBlock { dev: 1, note: 57, after: 3 },
        Op::Sync { dev: 0, fault: Fault::CrashMidAnswer },
        Op::HubRestore,
    ];
    let (r, x) = run_keeping_the_cut_change(&ops, 5);
    one_copy_each_and_the_phone_s_echo(&r, &x);
}

/// The researcher's case: the hub stored X with its answer cut, a merge
/// here renames it, then a pull brings X back under its first id, with no
/// row waiting for it any more. It's ours: applied, and nothing changes
/// (the body, what waits) or is made. Applied straight onto the phone's
/// database, Mac's change first, since a round pushes X again before it
/// pulls.
#[test]
fn our_first_id_coming_back_after_its_merge_was_renamed_changes_nothing() {
    let ops = [
        Op::Create { dev: 0, parent: None },
        Op::Sync { dev: 0, fault: Fault::None },
        Op::Sync { dev: 1, fault: Fault::None },
        Op::AddBlock { dev: 1, note: 36, after: 0 },
        Op::Sync { dev: 1, fault: Fault::CutConnection { call: 1, hub_did_it: true } },
        Op::AddBlock { dev: 1, note: 57, after: 3 },
        Op::AddBlock { dev: 0, note: 12, after: 0 },
        Op::Sync { dev: 0, fault: Fault::None },
    ];
    let mut r = Run::new();
    for (i, &op) in ops.iter().enumerate() {
        if let Err(e) = step(|| r.apply(op)) {
            panic!("step {i} ({op:?}): {e}");
        }
    }
    let phone = &r.devs[1];
    let x: String = phone.side.query_row("SELECT change_id FROM pending_changes WHERE pushed = 0 AND sent = 1 AND kind = 'body'", [], |r| r.get(0)).unwrap();
    let on_hub: Vec<learning_skills_sync::Pulled> = {
        let h = r.hub.lock().unwrap();
        h.pull(None, 10_000).unwrap().changes.iter().map(|p| learning_skills_sync::Pulled { seq: p.seq, change: p.change.clone() }).collect()
    };
    let x_back = on_hub.iter().find(|p| p.change.id == x).expect("the hub stored X").clone();
    let macs = on_hub.iter().rev().find(|p| p.change.device_name == r.devs[0].name && matches!(p.change.op, learning_skills_sync::Op::NoteBodySet { .. })).expect("the Mac's body").clone();
    let waiting = |c: &Connection| -> Vec<(String, String)> { c.prepare("SELECT change_id, payload FROM pending_changes WHERE pushed = 0 ORDER BY change_id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect() };
    let body = |c: &Connection| -> String {
        let id: i64 = c.query_row("SELECT id FROM cards", [], |r| r.get(0)).unwrap();
        learning_skills_store::log::body_rows(c, id).unwrap()
    };

    learning_skills_sync::apply_batch(&phone.side, std::slice::from_ref(&macs)).unwrap();
    let renamed = waiting(&phone.side);
    assert!(!renamed.iter().any(|(id, _)| *id == x), "the merge renamed X: {renamed:?}");
    assert_eq!(renamed.len(), 1, "one merged change waits: {renamed:?}");
    let (body_before, made_before): (String, i64) = (body(&phone.side), phone.side.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap());

    let events = learning_skills_sync::apply_batch(&phone.side, std::slice::from_ref(&x_back)).unwrap();
    assert_eq!(body(&phone.side), body_before, "X coming back changes no body");
    assert_eq!(waiting(&phone.side), renamed, "and nothing that waits");
    assert_eq!(phone.side.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get::<_, i64>(0)).unwrap(), made_before, "and makes nothing");
    assert!(events.is_empty(), "nor tells of a change: {events:?}");
    let applied: i64 = phone.side.query_row("SELECT count(*) FROM applied_changes WHERE change_id = ?", [&x], |r| r.get(0)).unwrap();
    assert_eq!(applied, 1, "it's taken as applied, so it's never applied again");
}

/// A lock the hub took, then lost to a restore from a backup taken
/// before it: the phone that set it starts over, and the lock reaches
/// the Mac, which hadn't pulled it, and Neovim, which had never synced
/// (as one paired afterwards). Otherwise the AI there reads a locked
/// note.
#[test]
fn a_lock_the_restored_hub_lost_still_reaches_the_other_devices() {
    use learning_skills_store::ai_marks::{self, AiLevel};
    let mut r = Run::new();
    for op in [Op::Create { dev: 0, parent: None }, Op::Sync { dev: 0, fault: Fault::None }, Op::Sync { dev: 1, fault: Fault::None }, Op::HubBackup] {
        r.apply(op).unwrap();
    }
    let uid = r.devs[1].tree()[0].uid.clone();
    ai_marks::set_ai_level_in(&r.devs[1].side, &uid, AiLevel::Locked).unwrap();
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    let on_hub = |r: &Run| r.hub.lock().unwrap().pull(None, 10_000).unwrap().changes.iter().filter(|p| p.change.op.is_ai_access()).count();
    assert_eq!(on_hub(&r), 1, "the hub took the lock");
    r.apply(Op::HubRestore).unwrap();
    assert_eq!(on_hub(&r), 0, "the restored hub lost it");
    for _ in 0..3 {
        for dev in [1, 0, 2] {
            r.apply(Op::Sync { dev, fault: Fault::None }).unwrap();
        }
    }
    for dev in [0, 2] {
        assert_eq!(ai_marks::ai_level_in(&r.devs[dev].side, &uid).unwrap(), AiLevel::Locked, "{} has the lock", r.devs[dev].name);
    }
}

/// Every mark a device holds, as (mark, note, level, covered by, hlc), sorted.
fn ai_rows(conn: &Connection) -> Vec<(String, String, Option<i64>, Option<String>, String)> {
    conn.prepare("SELECT mark_uid, note_uid, level, covered_by, hlc FROM ai_marks ORDER BY mark_uid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Every chat a device holds: its title and its lines' words, sorted.
fn chat_lines(conn: &Connection) -> Vec<(String, Vec<String>)> {
    use learning_skills_store::chat;
    // No table: no chat ever came or was made here.
    if conn.query_row("SELECT 1 FROM sqlite_master WHERE name = 'chats'", [], |_| Ok(())).is_err() {
        return Vec::new();
    }
    let mut out: Vec<(String, Vec<String>)> = chat::list_chats_in(conn)
        .unwrap()
        .into_iter()
        .map(|c| (c.title.clone(), chat::load_chat_in(conn, c.id).unwrap().into_iter().map(|l| format!("{}: {}", l.kind, l.text)).collect()))
        .collect();
    out.sort();
    out
}

/// Syncs every device three times over, in the order given.
fn rounds_of(r: &mut Run, order: &[usize]) {
    for _ in 0..3 {
        for &dev in order {
            r.apply(Op::Sync { dev, fault: Fault::None }).unwrap();
        }
    }
}

/// A lock-all over a Hands Off, then the hub restored from before both:
/// the Hands Off mark comes back to every device intact, as Hands Off,
/// covered by the lock, so an unlock still puts Hands Off back.
#[test]
fn a_lock_alls_covered_hands_off_survives_the_hub_going_back() {
    use learning_skills_store::ai_marks::{self, AiLevel};
    let mut r = Run::new();
    let top = r.devs[1].engine.create_note(None, "SYNC TEST top".into()).unwrap();
    let child = r.devs[1].engine.create_note(Some(top.clone()), "SYNC TEST child".into()).unwrap();
    rounds_of(&mut r, &[1, 0]);
    r.apply(Op::HubBackup).unwrap();
    let side = &r.devs[1].side;
    ai_marks::set_ai_level_in(side, &child, AiLevel::HandsOff).unwrap();
    for u in [&top, &child] {
        ai_marks::set_ai_level_in(side, u, AiLevel::Locked).unwrap();
    }
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    let before = ai_rows(&r.devs[1].side);
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let hands_off = before.iter().find(|m| m.1 == child && m.2 == Some(1)).expect("the Hands Off mark").clone();
    let lock = before.iter().find(|m| m.1 == child && m.2 == Some(2)).expect("the child's lock").0.clone();
    assert_eq!(hands_off.3.as_deref(), Some(lock.as_str()), "covered by the lock on the phone");
    for dev in [0, 2] {
        let d = &r.devs[dev];
        assert_eq!(ai_rows(&d.side), before, "{} holds the phone's marks and covers", d.name);
        assert_eq!(ai_marks::ai_level_in(&d.side, &child).unwrap(), AiLevel::Locked, "{}: the child is locked", d.name);
    }
}

/// Two devices that both hold a lock the restored hub lost both send it
/// again: every device ends with the same mark rows, each once.
#[test]
fn two_devices_sending_a_lost_lock_again_double_nothing() {
    use learning_skills_store::ai_marks::{self, AiLevel};
    let mut r = Run::new();
    for op in [Op::Create { dev: 0, parent: None }, Op::Sync { dev: 0, fault: Fault::None }, Op::Sync { dev: 1, fault: Fault::None }, Op::HubBackup] {
        r.apply(op).unwrap();
    }
    let uid = r.devs[1].tree()[0].uid.clone();
    ai_marks::set_ai_level_in(&r.devs[1].side, &uid, AiLevel::Locked).unwrap();
    rounds_of(&mut r, &[1, 0]);
    let before = ai_rows(&r.devs[1].side);
    assert_eq!(before.len(), 1);
    assert_eq!(ai_rows(&r.devs[0].side), before, "the Mac pulled the lock");
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[0, 1, 2]);
    for d in &r.devs {
        assert_eq!(ai_rows(&d.side), before, "{}: the one lock, once, as set", d.name);
    }
}

/// Chat lines the hub took reach a device that hadn't pulled them, with
/// no restore (the control for the test below).
#[test]
fn chat_lines_reach_the_other_devices() {
    chats_after(false);
}

/// Chat lines the hub took, then lost to a restore: pins whether they
/// still reach a device that hadn't pulled them (sync rule: nothing is
/// ever dropped silently).
#[test]
fn chat_lines_the_restored_hub_lost_still_reach_the_other_devices() {
    chats_after(true);
}

/// A reply sorts where it was finished (decision B, row 140): a line
/// from another device made while the reply was still being written
/// lands between the question and the answer. No line is lost, each is
/// there once with its words, and every device shows the same order as
/// the device that wrote the reply.
#[test]
fn a_reply_finished_after_another_devices_line_sorts_after_it_the_same_everywhere() {
    use learning_skills_store::chat::{self, ChatLine, Sending};
    let mut r = Run::new();
    for op in [Op::Create { dev: 0, parent: None }, Op::Sync { dev: 0, fault: Fault::None }, Op::Sync { dev: 1, fault: Fault::None }, Op::Sync { dev: 2, fault: Fault::None }] {
        r.apply(op).unwrap();
    }
    for d in &r.devs {
        assert!(chat::prepare_chat_sync(&d.side));
    }
    // Device 1 asks; its reply is saved while still being written (open).
    let (id1, uids) = chat::save_and_send_chat_in(
        &mut r.devs[1].side,
        None,
        "SYNC TEST chat",
        &[(None, ChatLine::new("user", "SYNC TEST question")), (None, ChatLine::new("assistant", "SYNC TEST answer, so far"))],
        &[],
        1_000,
        &Sending { open_from: Some(1), providers: &[] },
    )
    .unwrap();
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    // Device 0 gets the question and adds a line of its own.
    r.apply(Op::Sync { dev: 0, fault: Fault::None }).unwrap();
    let id0 = chat::list_chats_in(&r.devs[0].side).unwrap().into_iter().map(|c| c.id).next().expect("the chat reached device 0");
    let mut on0 = chat::load_chat_lines_in(&r.devs[0].side, id0).unwrap();
    on0.push((None, ChatLine::new("user", "SYNC TEST from device 0")));
    chat::save_and_send_chat_in(&mut r.devs[0].side, Some(id0), "SYNC TEST chat", &on0, &[], 2_000, &Sending { open_from: None, providers: &[] }).unwrap();
    r.apply(Op::Sync { dev: 0, fault: Fault::None }).unwrap();
    // Device 1 pulls it while the reply is still open, then finishes the reply.
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    let mut on1 = chat::load_chat_lines_in(&r.devs[1].side, id1).unwrap();
    assert_eq!(on1.len(), 3, "the pulled line arrived while the reply was open: {on1:?}");
    let reply = on1.iter_mut().find(|(u, _)| u.as_deref() == Some(uids[1].as_str())).expect("the open reply");
    reply.1 = ChatLine::new("assistant", "SYNC TEST answer, done.");
    chat::save_and_send_chat_in(&mut r.devs[1].side, Some(id1), "SYNC TEST chat", &on1, &[], 3_000, &Sending { open_from: None, providers: &[] }).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let want = vec![(
        "SYNC TEST chat".to_string(),
        vec!["user: SYNC TEST question".to_string(), "user: SYNC TEST from device 0".to_string(), "assistant: SYNC TEST answer, done.".to_string()],
    )];
    assert_eq!(chat_lines(&r.devs[1].side), want, "the reply sorts where it was finished, after the line pulled meanwhile");
    for dev in [0, 2] {
        assert_eq!(chat_lines(&r.devs[dev].side), want, "{}: the same lines, once each, in the same order", r.devs[dev].name);
    }
}

fn chats_after(restore: bool) {
    use learning_skills_store::chat::{self, ChatLine, Sending};
    let mut r = Run::new();
    for op in [Op::Create { dev: 0, parent: None }, Op::Sync { dev: 0, fault: Fault::None }, Op::Sync { dev: 1, fault: Fault::None }, Op::HubBackup] {
        r.apply(op).unwrap();
    }
    let lines = vec![(None, ChatLine::new("user", "SYNC TEST question")), (None, ChatLine::new("assistant", "SYNC TEST answer"))];
    assert!(chat::prepare_chat_sync(&r.devs[1].side), "chats ready to sync, as the engine's save makes them");
    chat::save_and_send_chat_in(&mut r.devs[1].side, None, "SYNC TEST chat", &lines, &[], 1_000, &Sending { open_from: None, providers: &[] }).unwrap();
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    let on_hub = |r: &Run| r.hub.lock().unwrap().pull(None, 10_000).unwrap().changes.iter().filter(|p| p.change.op.is_chat()).count();
    assert!(on_hub(&r) > 0, "the hub took the chat");
    if restore {
        r.apply(Op::HubRestore).unwrap();
    }
    rounds_of(&mut r, &[1, 0, 2]);
    let want = chat_lines(&r.devs[1].side);
    assert_eq!(want.len(), 1, "the phone has its chat");
    for dev in [0, 2] {
        assert_eq!(chat_lines(&r.devs[dev].side), want, "{} has the chat with both lines", r.devs[dev].name);
    }
}

// ----- chat lines after the hub went back (restate-chat-lines.md) --------

/// A run with the Mac and the phone paired, the hub backed up before any
/// chat; Neovim hasn't synced yet.
fn chat_run() -> Run {
    let mut r = Run::new();
    for op in [Op::Create { dev: 0, parent: None }, Op::Sync { dev: 0, fault: Fault::None }, Op::Sync { dev: 1, fault: Fault::None }, Op::HubBackup] {
        r.apply(op).unwrap();
    }
    r
}

/// A new chat on `dev`, saved and sent; its uid.
fn new_chat(r: &mut Run, dev: usize, title: &str, lines: &[(&str, &str)]) -> String {
    use learning_skills_store::chat::{self, ChatLine, Sending};
    let side = &mut r.devs[dev].side;
    assert!(chat::prepare_chat_sync(side));
    let lines: Vec<_> = lines.iter().map(|(k, t)| (None, ChatLine::new(k, t))).collect();
    let (id, _) = chat::save_and_send_chat_in(side, None, title, &lines, &[], 1_000, &Sending { open_from: None, providers: &[] }).unwrap();
    side.query_row("SELECT uid FROM chats WHERE id = ?", [id], |r| r.get(0)).unwrap()
}

/// Chat `uid`'s local id on `dev`.
fn chat_id(r: &Run, dev: usize, uid: &str) -> i64 {
    r.devs[dev].side.query_row("SELECT id FROM chats WHERE uid = ?", [uid], |r| r.get(0)).unwrap()
}

/// A line added on `dev` to chat `uid` (its own or pulled), saved and sent.
fn add_line(r: &mut Run, dev: usize, uid: &str, kind: &str, text: &str) {
    use learning_skills_store::chat::{self, ChatLine, Sending};
    let id = chat_id(r, dev, uid);
    let side = &mut r.devs[dev].side;
    let title: String = side.query_row("SELECT title FROM chats WHERE id = ?", [id], |r| r.get(0)).unwrap();
    let mut lines = chat::load_chat_lines_in(side, id).unwrap();
    lines.push((None, ChatLine::new(kind, text)));
    chat::save_and_send_chat_in(side, Some(id), &title, &lines, &[], 2_000, &Sending { open_from: None, providers: &[] }).unwrap();
}

/// Every line a device holds, shown or hidden: (chat uid, line uid, its
/// clock, its text), in the order its chat loads them.
fn held_lines(conn: &Connection) -> Vec<(String, String, String, String)> {
    if conn.query_row("SELECT 1 FROM sqlite_master WHERE name = 'chats'", [], |_| Ok(())).is_err() {
        return Vec::new();
    }
    conn.prepare("SELECT c.uid, l.uid, l.hlc, l.text FROM chat_lines l JOIN chats c ON c.id = l.chat_id ORDER BY c.uid, l.hlc, l.uid, l.seq")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The hub's chat changes, in its order.
fn hub_chat_ops(r: &Run) -> Vec<learning_skills_store::change::Op> {
    r.hub.lock().unwrap().pull(None, 100_000).unwrap().changes.into_iter().map(|p| p.change.op).filter(|o| o.is_chat()).collect()
}

/// 2: a chat only the Mac pulled (the phone wrote it, then is gone after
/// the hub went back) reaches Neovim, paired later, from the Mac.
#[test]
fn a_pulled_chat_the_hub_lost_reaches_a_device_paired_later() {
    let mut r = chat_run();
    new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q"), ("assistant", "SYNC TEST a")]);
    rounds_of(&mut r, &[1, 0]);
    let want = chat_lines(&r.devs[0].side);
    assert_eq!(want.len(), 1, "the Mac pulled it");
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[0, 2]);
    assert_eq!(chat_lines(&r.devs[2].side), want, "Neovim has it from the Mac");
    assert_eq!(held_lines(&r.devs[2].side), held_lines(&r.devs[0].side), "each line once, at its clock");
}

/// 3: two devices send the same lines again; each line is once
/// everywhere, and a second start over (the hub put back to a copy that
/// has them all) sends nothing more.
#[test]
fn two_devices_sending_a_lost_chat_again_double_nothing() {
    let mut r = chat_run();
    new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q"), ("assistant", "SYNC TEST a")]);
    rounds_of(&mut r, &[1, 0]);
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let want = held_lines(&r.devs[1].side);
    assert_eq!(want.len(), 2);
    for d in &r.devs {
        assert_eq!(held_lines(&d.side), want, "{}: each line once", d.name);
    }
    let lines_on_hub = |r: &Run| hub_chat_ops(r).iter().filter(|o| matches!(o, learning_skills_store::change::Op::ChatLineAdded { .. })).count();
    assert!(lines_on_hub(&r) >= 2);
    r.apply(Op::HubBackup).unwrap();
    let before = hub_chat_ops(&r).len();
    // A note after the copy, so the hub going back to it is one the
    // devices notice: they start over again, and every chat line is there.
    r.apply(Op::Create { dev: 0, parent: None }).unwrap();
    rounds_of(&mut r, &[0, 1]);
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    assert_eq!(hub_chat_ops(&r).len(), before, "the second start over sent no chat change");
    for d in &r.devs {
        assert_eq!(held_lines(&d.side), want, "{}: still once", d.name);
    }
}

/// 4: a line whose change still waits at the start over goes once; a
/// line saved and not sent isn't sent by the start over.
#[test]
fn a_line_still_waiting_at_the_start_over_goes_once() {
    use learning_skills_store::chat::{self, ChatLine};
    let mut r = chat_run();
    let uid = new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q")]);
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    add_line(&mut r, 1, &uid, "assistant", "SYNC TEST waiting");
    // Saved, not sent (a turn still under way).
    let id = chat_id(&r, 1, &uid);
    let mut lines = chat::load_chat_lines_in(&r.devs[1].side, id).unwrap();
    lines.push((None, ChatLine::new("user", "SYNC TEST unsent")));
    chat::save_chat_lines_in(&mut r.devs[1].side, Some(id), "SYNC TEST chat", &lines, &[], 3_000).unwrap();
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let texts: Vec<String> = hub_chat_ops(&r)
        .into_iter()
        .filter_map(|o| match o {
            learning_skills_store::change::Op::ChatLineAdded { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(texts.iter().filter(|t| *t == "SYNC TEST waiting").count(), 1, "once: {texts:?}");
    assert_eq!(texts.iter().filter(|t| *t == "SYNC TEST q").count(), 1, "the lost one, again: {texts:?}");
    assert!(!texts.iter().any(|t| t == "SYNC TEST unsent"), "not sent by the start over");
    for dev in [0, 2] {
        assert_eq!(held_lines(&r.devs[dev].side).len(), 2, "{}", r.devs[dev].name);
    }
}

/// 6: two devices holding different lines of one chat both start over; a
/// fresh device shows them in the same clock order as the others, and a
/// device's own line has the same clock everywhere.
#[test]
fn lines_sent_again_by_two_devices_keep_one_order_and_clock() {
    let mut r = chat_run();
    let uid = new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST 1")]);
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    r.apply(Op::Sync { dev: 0, fault: Fault::None }).unwrap();
    add_line(&mut r, 0, &uid, "user", "SYNC TEST 2 from the Mac");
    r.apply(Op::Sync { dev: 0, fault: Fault::None }).unwrap();
    add_line(&mut r, 1, &uid, "user", "SYNC TEST 3 from the phone");
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    assert_eq!(held_lines(&r.devs[1].side).len(), 3, "the phone has all three");
    assert_eq!(held_lines(&r.devs[0].side).len(), 2, "the Mac lacks the third");
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let want = held_lines(&r.devs[1].side);
    assert_eq!(want.len(), 3);
    for d in &r.devs {
        assert_eq!(held_lines(&d.side), want, "{}: the same lines, clocks and order", d.name);
    }
}

/// 7: the cut after a start over: what may go to an AI is the same.
#[test]
fn the_ai_cut_holds_after_a_start_over() {
    use learning_skills_store::chat;
    let mut r = chat_run();
    let uid = new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q"), ("assistant", "SYNC TEST a")]);
    rounds_of(&mut r, &[1, 0]);
    chat::cut_chats_in(&r.devs[0].side).unwrap();
    add_line(&mut r, 0, &uid, "user", "SYNC TEST after the cut");
    rounds_of(&mut r, &[0, 1]);
    let id = chat_id(&r, 0, &uid);
    let before = chat::lines_after_cut_in(&r.devs[0].side, id).unwrap();
    assert_eq!(before.len(), 1);
    r.apply(Op::HubRestore).unwrap();
    for order in [[1, 0, 2], [0, 1, 2], [2, 0, 1]] {
        for dev in order {
            r.apply(Op::Sync { dev, fault: Fault::None }).unwrap();
            assert_eq!(chat::lines_after_cut_in(&r.devs[0].side, id).unwrap(), before, "after {}'s round", r.devs[dev].name);
        }
    }
}

/// 8: held lines (`sent` 2, from before the conversion, and 3, kept here
/// only) are never sent again.
#[test]
fn held_lines_are_never_sent_again() {
    let mut r = chat_run();
    let uid = new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q"), ("assistant", "SYNC TEST a")]);
    rounds_of(&mut r, &[1, 0]);
    let id = chat_id(&r, 1, &uid);
    for (n, sent) in [(10, 2), (11, 3)] {
        r.devs[1]
            .side
            .execute(
                "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc, sent) VALUES (?, ?, 'user', ?, ?, '0000000000000001.000000.x', ?)",
                params![id, n, format!("SYNC TEST held {sent}"), format!("held-{sent}"), sent],
            )
            .unwrap();
    }
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let ops = hub_chat_ops(&r);
    assert!(ops.iter().any(|o| matches!(o, learning_skills_store::change::Op::ChatLineAdded { .. })), "the others went");
    assert!(!ops.iter().any(|o| matches!(o, learning_skills_store::change::Op::ChatLineAdded { uid, .. } if uid.starts_with("held-"))));
}

/// 9 and 13: a deleted chat's ops go again created, lines, then the
/// delete; a fresh device ends with it hidden and its lines held.
#[test]
fn a_deleted_chat_goes_again_with_its_delete_last() {
    use learning_skills_store::change::Op as C;
    use learning_skills_store::chat;
    let mut r = chat_run();
    let uid = new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q"), ("assistant", "SYNC TEST a")]);
    rounds_of(&mut r, &[1, 0]);
    let id = chat_id(&r, 1, &uid);
    chat::delete_chat_in(&mut r.devs[1].side, id).unwrap();
    rounds_of(&mut r, &[1, 0]);
    assert!(chat_lines(&r.devs[0].side).is_empty(), "hidden on the Mac");
    r.apply(Op::HubRestore).unwrap();
    r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
    let kinds: Vec<&str> = hub_chat_ops(&r).iter().map(|o| o.kind()).collect();
    assert_eq!(kinds, ["chat_created", "chat_renamed", "chat_line", "chat_line", "chat_deleted"], "in order");
    assert!(matches!(hub_chat_ops(&r).last(), Some(C::ChatDeleted { lines: 2, .. })));
    rounds_of(&mut r, &[1, 0, 2]);
    for d in &r.devs {
        assert!(chat_lines(&d.side).is_empty(), "{}: hidden", d.name);
        assert_eq!(held_lines(&d.side).len(), 2, "{}: its lines held", d.name);
    }
}

/// 10: a chat renamed on two devices: the later title is sent again at
/// its own clock, and wins everywhere, whichever device goes first.
#[test]
fn a_renamed_chat_keeps_one_title_after_a_start_over() {
    use learning_skills_store::chat;
    for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0]] {
        let mut r = chat_run();
        let uid = new_chat(&mut r, 1, "SYNC TEST first", &[("user", "SYNC TEST q")]);
        rounds_of(&mut r, &[1, 0]);
        chat::rename_chat_in(&r.devs[1].side, chat_id(&r, 1, &uid), "SYNC TEST phone's").unwrap();
        r.apply(Op::Sync { dev: 1, fault: Fault::None }).unwrap();
        chat::rename_chat_in(&r.devs[0].side, chat_id(&r, 0, &uid), "SYNC TEST Mac's").unwrap();
        rounds_of(&mut r, &[0, 1]);
        r.apply(Op::HubRestore).unwrap();
        rounds_of(&mut r, &order);
        for d in &r.devs {
            let title: Vec<String> = chat_lines(&d.side).into_iter().map(|(t, _)| t).collect();
            assert_eq!(title, ["SYNC TEST Mac's"], "{} after {order:?}", d.name);
        }
    }
}

/// 11: a line in parts, sent again by two devices: one whole line
/// everywhere, no part left waiting.
#[test]
fn a_line_in_parts_sent_again_by_two_devices_is_one_line() {
    let mut r = chat_run();
    let long = format!("SYNC TEST {}", "x".repeat(learning_skills_store::change::CHAT_PART_MAX + 10));
    new_chat(&mut r, 1, "SYNC TEST chat", &[("user", "SYNC TEST q"), ("assistant", &long)]);
    rounds_of(&mut r, &[1, 0]);
    r.apply(Op::HubRestore).unwrap();
    rounds_of(&mut r, &[1, 0, 2]);
    let want = held_lines(&r.devs[1].side);
    assert_eq!(want.len(), 2);
    for d in &r.devs {
        assert_eq!(held_lines(&d.side), want, "{}", d.name);
        let parts: i64 = d.side.query_row("SELECT count(*) FROM chat_line_parts", [], |r| r.get(0)).unwrap();
        assert_eq!(parts, 0, "{}: no part waits", d.name);
    }
}

/// Found by wide seed 11 with chats on (2026-12-23), shrunk to these 9
/// steps, which hold no chat: the Mac's burst, the hub backed up, a lock,
/// a note on Neovim, the Mac's rename, and the hub put back. At the end
/// Neovim's cursor is past the Mac's rename, which it never applied:
/// "the cursor moves only after its batch is applied" broken. It failed
/// the same on ecd202b, b752c9a and join-wip 6e36f07. Fixed by the hub's
/// log fingerprint (restore-cursor-check.md): the cursor names the whole
/// log read, so a log grown again in another order sends Neovim back.
#[test]
fn a_restore_after_a_rename_leaves_no_cursor_past_it() {
    let ops = vec![
        Op::Burst { dev: 0, parent: Some(12), n: 57 },
        Op::HubBackup,
        Op::Lock { dev: 0, note: 24, level: 2 },
        Op::Create { dev: 2, parent: Some(2) },
        Op::Sync { dev: 0, fault: Fault::None },
        Op::Rename { dev: 0, note: 54 },
        Op::Sync { dev: 2, fault: Fault::None },
        Op::Sync { dev: 0, fault: Fault::None },
        Op::HubRestore,
    ];
    assert_eq!(run(&ops), None);
}
