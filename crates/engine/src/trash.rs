//! The trash (`docs/design/trash.md`): deleted notes listed from their
//! tombstones, restored with their uid, slug and blocks, emptied on this
//! device only. The store does the work (`learning_skills_store::trash`).

use crate::{Engine, EngineError};
use learning_skills_store::trash::{self, RestoreError};
pub use learning_skills_store::trash::Emptied;

/// A note in the trash.
#[derive(Debug, Clone, PartialEq)]
pub struct TrashedNote {
    pub uid: String,
    pub title: String,
    /// Its parent when it was deleted: trashed too, gone, or `None` at
    /// the top level. A restore puts it back there if that note is here.
    pub parent_uid: Option<String>,
    /// When it was deleted (ms since 1970).
    pub deleted_at_ms: u64,
    /// The clock of its delete: what `empty_trash` was shown.
    pub deleted_hlc: String,
}

/// The words for "Empty Trash" (trash.md §4): it never promises the text
/// is gone.
pub const EMPTY_TRASH_DETAIL: &str =
    "Removes these from the list. Their text stays on this device for as long as another device might still send a late edit.";

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Engine {
    /// Notes deleted in the last 30 days (here or on another device), the
    /// latest first.
    pub fn trashed_notes(&self) -> Result<Vec<TrashedNote>, EngineError> {
        self.with(|s| {
            Ok(trash::trashed(&s.conn, now_ms())?
                .into_iter()
                .map(|t| TrashedNote { uid: t.uid, title: t.title, parent_uid: t.parent_uid, deleted_at_ms: t.deleted_ms, deleted_hlc: t.deleted_hlc })
                .collect())
        })
    }

    /// Bring `uid` back, with every note under it still in the trash.
    /// Returns the uids brought back, parents first.
    pub fn restore_note(&self, uid: String) -> Result<Vec<String>, EngineError> {
        self.with(|s| {
            // One transaction: a failure part-way leaves the trash as it was.
            let tx = s.conn.unchecked_transaction()?;
            let back = match trash::restore(&tx, &uid, now_ms()) {
                Ok(back) => back,
                Err(RestoreError::NotTrashed) => return Err(EngineError::NotFound),
                Err(RestoreError::Db(e)) => return Err(e.into()),
                Err(e) => return Err(EngineError::Other { message: e.to_string() }),
            };
            tx.commit()?;
            // The restored notes are new here: read in, the rest reused.
            let old = std::mem::take(&mut s.lib);
            s.lib = learning_skills_store::read_library_reusing(&s.conn, old, &Default::default())?;
            s.refresh_ids()?;
            Ok(back)
        })
    }

    /// "Empty Trash": the notes `shown` (as listed when it was pressed)
    /// aren't listed any more. If the list changed meanwhile, nothing is
    /// hidden: `Emptied::Changed`. Only this device; nothing is sent and no
    /// text is removed (`EMPTY_TRASH_DETAIL`).
    pub fn empty_trash(&self, shown: &[TrashedNote]) -> Result<Emptied, EngineError> {
        let rows: Vec<(String, String)> = shown.iter().map(|t| (t.uid.clone(), t.deleted_hlc.clone())).collect();
        self.with(|s| Ok(trash::empty(&s.conn, &rows)?))
    }
}
