//! The old vault's pictures and recordings, brought into this Mac's
//! library (`learning_skills_store::vault_import`; vault-attachments.md).
//!
//! **Only in a throwaway run or a test** until he has seen the numbers and
//! said go: `run` refuses the real library. A throwaway run starts it with
//! `LSKILLS_IMPORT_VAULT=<made-up vault>`.
//!
//! What wasn't brought over is kept for Settings › About's "Couldn't
//! bring over" list (in the library's `meta`, on this Mac only). Its file
//! names are shown there and nowhere else: never logged.

use crate::persistence;
use learning_skills_core::{DocId, Library};
use learning_skills_store::vault_import::{self, NotBrought, Options, Report, Vault, Why};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The only program the import runs: macOS's own audio converter, which
/// reads Ogg Opus (no install, never ffmpeg).
pub const AFCONVERT: &str = "/usr/bin/afconvert";
/// The largest opus converted: the file limit (file-sync.md).
pub const OPUS_MAX: u64 = 50 << 20;
/// The largest recording kept: what a recording may be to sync (200 MiB,
/// decided-while-away #8; b3's `assets::MAX_RECORDING_BYTES`, to be used
/// instead once b3 is merged).
pub const RECORDING_MAX: u64 = 200 * 1024 * 1024;
/// A conversion still running after this is stopped.
const CONVERT_WAIT: Duration = Duration::from_secs(60);

/// The meta key of the "Couldn't bring over" list.
const LEFT_KEY: &str = "vault_import.left";

/// Where the files no vault note names are copied (his answer): a plain
/// folder in the app's data folder, to browse in the Finder.
pub fn folder() -> PathBuf {
    persistence::app_dir().join("from-old-vault")
}

/// One line of the "Couldn't bring over" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// The note it's in (`None`: a vault file to copy, not a reference).
    pub note: Option<u64>,
    pub target: String,
    pub why: String,
}

fn why_words(w: &Why) -> String {
    match w {
        Why::Ambiguous(n) => format!("{n} files in the vault have this name"),
        Why::Missing => "No such file in the vault".into(),
        Why::Refused(r) => format!("Couldn't be taken: {r}"),
    }
}

/// Whether the import may run here: only on a throwaway run's or a test's
/// own data, never the real library (until his go).
fn allowed() -> bool {
    cfg!(test) || crate::sandbox::folder().is_some()
}

/// The vault at `vault` brought into `lib`, saved, and its list kept.
pub fn run(lib: &mut Library, vault: &Path) -> Result<Report, String> {
    if !allowed() {
        return Err("only in a throwaway run until he says go".into());
    }
    let conn = persistence::open().map_err(|e| e.to_string())?;
    let v = Vault::scan(vault).map_err(|e| e.to_string())?;
    let audio = persistence::app_dir().join("audio");
    let mut store_audio = |p: &Path| -> Result<(String, f32), String> {
        std::fs::create_dir_all(&audio).map_err(|e| e.to_string())?;
        store_recording(p, &audio, RECORDING_MAX)
    };
    let opts = Options { opus: vault_import::Opus::Audio, unnamed_to: Some(folder()) };
    let report = vault_import::import(&conn, lib, &v, &opts, &mut store_audio);
    drop(conn);
    persistence::save_changes(lib);
    keep_left(&report.not_brought);
    Ok(report)
}

/// `afconvert`'s command for `from` (Ogg Opus) to an AAC m4a at `to`.
pub fn opus_command(from: &Path, to: &Path) -> Result<(PathBuf, Vec<String>), String> {
    let text = |p: &Path| p.to_str().map(str::to_string).ok_or_else(|| "its name isn\u{2019}t plain text".to_string());
    Ok((PathBuf::from(AFCONVERT), vec!["-f".into(), "m4af".into(), "-d".into(), "aac".into(), text(from)?, text(to)?]))
}

/// A vault recording into the app's `audio` folder as an m4a, at most
/// `max` bytes (else it waits, with the reason, and nothing is kept):
/// - **m4a:** copied;
/// - **opus:** converted, a lossy re-encode. Run as the PDF helper is
///   (`pdf::run`: no environment, no stdin, limited, stopped after a
///   minute), from at most 50 MB.
///
/// Either is written under a temp name and renamed only once it's a whole
/// m4a with a length. The vault's file stays as it was.
pub fn store_recording(from: &Path, audio: &Path, max: u64) -> Result<(String, f32), String> {
    let size = std::fs::metadata(from).map_err(|_| "it couldn\u{2019}t be read".to_string())?.len();
    let opus = from.extension().is_some_and(|e| e.eq_ignore_ascii_case("opus"));
    if size > if opus { OPUS_MAX } else { max } {
        return Err(too_big(if opus { OPUS_MAX } else { max }));
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let part = audio.join(format!(".{id}.part.m4a"));
    let to = audio.join(format!("{id}.m4a"));
    let ran = if opus {
        opus_command(from, &part).and_then(|(program, args)| crate::pdf::run(&program, &args, CONVERT_WAIT).map(|_| ()).map_err(|_| "it couldn\u{2019}t be converted".to_string()))
    } else {
        std::fs::copy(from, &part).map(|_| ()).map_err(|_| "it couldn\u{2019}t be copied".to_string())
    };
    let len = settle(ran, &part, &to, max)?;
    Ok((to.to_string_lossy().to_string(), len))
}

fn too_big(max: u64) -> String {
    format!("over {} MB, too big to sync", max / (1024 * 1024))
}

/// After a copy or conversion into `part`: renamed to `to` only if it ran
/// and left a whole m4a with a length, of at most `max` bytes (its
/// length); otherwise `part` is removed, whatever was written, and `to`
/// never appears.
pub(crate) fn settle(ran: Result<(), String>, part: &Path, to: &Path, max: u64) -> Result<f32, String> {
    let done = ran.and_then(|()| {
        if std::fs::metadata(part).map_or(0, |m| m.len()) > max {
            return Err(too_big(max));
        }
        let mut head = [0u8; 8];
        let whole = std::fs::File::open(part).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head[4..] == b"ftyp";
        let len = learning_skills_speech::clip_length(part).filter(|_| whole).ok_or_else(|| "it isn\u{2019}t a whole recording".to_string())?;
        std::fs::rename(part, to).map_err(|e| e.to_string())?;
        Ok(len)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(part);
    }
    done
}

fn keep_left(not: &[NotBrought]) {
    let left: Vec<serde_json::Value> = not.iter().map(|n| serde_json::json!({ "note": n.note.map(|d| d.0), "target": n.target, "why": why_words(&n.why) })).collect();
    persistence::write_meta(LEFT_KEY, &serde_json::Value::Array(left).to_string());
}

/// The "Couldn't bring over" list, as the last run left it.
pub fn left() -> Vec<Left> {
    let Some(serde_json::Value::Array(items)) = persistence::read_meta(LEFT_KEY).and_then(|s| serde_json::from_str(&s).ok()) else { return Vec::new() };
    items
        .iter()
        .filter_map(|v| Some(Left { note: v["note"].as_u64(), target: v["target"].as_str()?.to_string(), why: v["why"].as_str()?.to_string() }))
        .collect()
}

/// A note's id in the list, as the library knows it.
pub fn note_of(l: &Left) -> Option<DocId> {
    l.note.map(DocId)
}

/// The throwaway run's `LSKILLS_IMPORT_VAULT`, if set (never read
/// outside one).
pub fn asked() -> Option<PathBuf> {
    crate::sandbox::folder()?;
    std::env::var_os("LSKILLS_IMPORT_VAULT").map(PathBuf::from)
}

#[cfg(test)]
#[path = "vault_import_tests.rs"]
mod tests;
