//! Pairing a phone: a 6-digit code shown on the Mac, valid 5 minutes and
//! for 5 wrong tries; the right one gets the phone a random token. Only
//! the token's SHA-256 is kept (`paired_devices`), so a copy of the
//! database doesn't let anyone in.

use base64::Engine;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

pub const CODE_TTL: Duration = Duration::from_secs(5 * 60);
pub const MAX_TRIES: u32 = 5;

/// The table, brought up to date in one step: a failure partway leaves it
/// as it was (the next start tries again).
pub fn schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("SAVEPOINT pairing_schema")?;
    match migrate(conn) {
        Ok(()) => conn.execute_batch("RELEASE pairing_schema"),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO pairing_schema; RELEASE pairing_schema");
            Err(e)
        }
    }
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS paired_devices (
           device_id  TEXT PRIMARY KEY,
           name       TEXT NOT NULL,
           token_hash TEXT NOT NULL UNIQUE,
           paired_at  INTEGER NOT NULL,
           last_seen  INTEGER
         );
         -- The devices this hub told to start over (its log went back:
         -- hub-went-back.md), when, and when each next read it to the end.
         CREATE TABLE IF NOT EXISTS went_back (
           device_id TEXT PRIMARY KEY,
           told_at   INTEGER NOT NULL,
           done_at   INTEGER
         );",
    )?;
    // The upgrade's two-phase token rotation (hub-tls.md §5): the new
    // token's hash until its first use.
    // `tls_only`: the device has moved to TLS (by link, or upgraded): from
    // then on it's refused over plain HTTP, whichever token it shows.
    for (i, (column, ddl)) in [("next_token_hash", "ALTER TABLE paired_devices ADD COLUMN next_token_hash TEXT"), ("tls_only", "ALTER TABLE paired_devices ADD COLUMN tls_only INTEGER NOT NULL DEFAULT 0")].into_iter().enumerate() {
        #[cfg(test)]
        if FAIL_AFTER_COLUMNS.with(|f| f.get()) == Some(i) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let _ = i;
        let has: bool = conn.query_row("SELECT count(*) FROM pragma_table_info('paired_devices') WHERE name = ?", [column], |r| r.get::<_, i64>(0))? > 0;
        if !has {
            conn.execute_batch(ddl)?;
        }
    }
    // A re-pair, by any build, is a fresh pairing: plain HTTP until it
    // upgrades again, and no next token left. An older build's upsert
    // sets only name, token and paired_at, so the database does it. The
    // rotation never changes paired_at; `add` sets `tls_only` again.
    conn.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS paired_devices_repaired
         AFTER UPDATE OF paired_at ON paired_devices
         WHEN NEW.paired_at IS NOT OLD.paired_at
         BEGIN
           UPDATE paired_devices SET tls_only = 0, next_token_hash = NULL WHERE device_id = NEW.device_id;
         END;",
    )?;
    #[cfg(test)]
    if FAIL_AFTER_COLUMNS.with(|f| f.get()) == Some(2) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Tests: the migration fails before its column `n` (0-based).
    pub(crate) static FAIL_AFTER_COLUMNS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The code on screen now.
pub struct Code {
    pub code: String,
    made: Instant,
    tries: u32,
}

impl Code {
    pub fn new() -> Code {
        let mut b = [0u8; 4];
        getrandom::getrandom(&mut b).expect("random bytes");
        let n = u32::from_le_bytes(b) % 1_000_000;
        Code { code: format!("{n:06}"), made: Instant::now(), tries: 0 }
    }

    pub fn valid(&self) -> bool {
        self.made.elapsed() < CODE_TTL && self.tries < MAX_TRIES
    }

    pub fn seconds_left(&self) -> u64 {
        CODE_TTL.saturating_sub(self.made.elapsed()).as_secs()
    }

    /// Check a code a phone sent; a wrong one uses up a try.
    pub fn check(&mut self, code: &str) -> bool {
        if !self.valid() {
            return false;
        }
        // Same time whatever the input.
        let ok = code.len() == self.code.len()
            && code.bytes().zip(self.code.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
        if !ok {
            self.tries += 1;
        }
        ok
    }
}

/// A pairing link's one-time secret (hub-tls.md §2): 128 random bits,
/// good for 5 minutes, one use and 5 wrong tries. Only its SHA-256 is
/// kept, in memory: never stored, never logged.
pub struct LinkCode {
    hash: [u8; 32],
    made: Instant,
    tries: u32,
}

impl LinkCode {
    /// A new one, and its secret (to put in the link, then forget).
    pub fn new() -> (LinkCode, [u8; 16]) {
        let mut secret = [0u8; 16];
        getrandom::getrandom(&mut secret).expect("random bytes");
        (LinkCode { hash: Sha256::digest(secret).into(), made: Instant::now(), tries: 0 }, secret)
    }

    pub fn valid(&self) -> bool {
        self.made.elapsed() < CODE_TTL && self.tries < MAX_TRIES
    }

    pub fn seconds_left(&self) -> u64 {
        CODE_TTL.saturating_sub(self.made.elapsed()).as_secs()
    }

    /// Check a secret a device sent; a wrong one uses up a try. The
    /// comparison takes the same time whatever it's given.
    pub fn check(&mut self, secret: &[u8; 16]) -> bool {
        if !self.valid() {
            return false;
        }
        let h: [u8; 32] = Sha256::digest(secret).into();
        let ok = h.iter().zip(self.hash.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
        if !ok {
            self.tries += 1;
        }
        ok
    }

    #[cfg(test)]
    pub(crate) fn age_by(&mut self, d: Duration) {
        self.made -= d;
    }
}

impl Default for Code {
    fn default() -> Self {
        Code::new()
    }
}

pub fn new_token() -> String {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).expect("random bytes");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

pub fn token_hash(token: &str) -> String {
    let d = Sha256::digest(token.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Record a pairing (again, for a device that paired before: a new token,
/// the old one stops working). `tls_only` for a pairing by link: that
/// device is never served over plain HTTP.
pub fn add(conn: &Connection, device_id: &str, name: &str, token: &str, tls_only: bool) -> rusqlite::Result<()> {
    // Both statements or neither: a link pairing is never left plain.
    conn.execute_batch("SAVEPOINT pairing_add")?;
    let done = add_rows(conn, device_id, name, token, tls_only);
    match done {
        Ok(()) => conn.execute_batch("RELEASE pairing_add"),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO pairing_add; RELEASE pairing_add");
            Err(e)
        }
    }
}

fn add_rows(conn: &Connection, device_id: &str, name: &str, token: &str, tls_only: bool) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO paired_devices(device_id, name, token_hash, paired_at, tls_only) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(device_id) DO UPDATE SET name = excluded.name, token_hash = excluded.token_hash,
           paired_at = excluded.paired_at, next_token_hash = NULL, tls_only = excluded.tls_only",
        params![device_id, name, token_hash(token), learning_skills_store::now(), tls_only],
    )?;
    // After the trigger that cleared it on a re-pair.
    conn.execute("UPDATE paired_devices SET tls_only = ? WHERE device_id = ?", params![tls_only, device_id])?;
    Ok(())
}

/// The device a token belongs to (and it's seen now), `tls` if the
/// request came over TLS.
///
/// A device that has moved to TLS (`tls_only`) is refused over plain
/// HTTP. During a rotation (hub-tls.md §5) both tokens work, over TLS
/// only: the old one has crossed the Wi-Fi in the clear, and the new one
/// is never sent that way. The new one's first use, over TLS, ends the
/// rotation: the old one stops, and the device is TLS-only from then on.
pub fn check_token(conn: &Connection, token: &str, tls: bool) -> rusqlite::Result<Option<String>> {
    let h = token_hash(token);
    let found: Option<(String, Option<String>, bool)> = conn
        .query_row("SELECT device_id, next_token_hash, tls_only FROM paired_devices WHERE token_hash = ?1 OR next_token_hash = ?1", params![h], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((id, next, tls_only)) = found else { return Ok(None) };
    if !tls && (tls_only || next.is_some()) {
        return Ok(None);
    }
    if next.as_deref() == Some(h.as_str()) {
        conn.execute("UPDATE paired_devices SET token_hash = next_token_hash, next_token_hash = NULL, tls_only = 1 WHERE device_id = ?", params![id])?;
    }
    conn.execute("UPDATE paired_devices SET last_seen = ? WHERE device_id = ?", params![learning_skills_store::now(), id])?;
    Ok(Some(id))
}

/// This hub told `device_id` to start over. Told again after it had read
/// the log to the end: another restore, so the list starts again.
pub fn note_went_back(conn: &Connection, device_id: &str) -> rusqlite::Result<()> {
    let again: bool = conn.query_row("SELECT count(*) FROM went_back WHERE device_id = ? AND done_at IS NOT NULL", [device_id], |r| r.get::<_, i64>(0))? > 0;
    if again {
        conn.execute("DELETE FROM went_back", [])?;
    }
    conn.execute("INSERT OR IGNORE INTO went_back(device_id, told_at) VALUES (?, ?)", params![device_id, learning_skills_store::now()])?;
    Ok(())
}

/// `device_id` read this hub's log to its end: after a restore, it has
/// synced since, whether it was told to start over or not (its cursor can
/// be in the log again once another device has sent the lost changes
/// back, with their own ids).
pub fn note_read_to_end(conn: &Connection, device_id: &str) -> rusqlite::Result<()> {
    let now = learning_skills_store::now();
    conn.execute("UPDATE went_back SET done_at = ? WHERE device_id = ? AND done_at IS NULL", params![now, device_id])?;
    conn.execute(
        "INSERT OR IGNORE INTO went_back(device_id, told_at, done_at) SELECT ?1, min(told_at), ?2 FROM went_back HAVING count(*) > 0",
        params![device_id, now],
    )?;
    Ok(())
}

/// After a restore: since when (the first "start over" this hub told),
/// and each paired device, in pairing order.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreStatus {
    pub since: i64,
    pub devices: Vec<RestoreDevice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestoreDevice {
    pub device_id: String,
    pub name: String,
    /// It has read this hub's log to the end since (so it sent what the
    /// restore lost, if it was told to start over).
    pub synced_since: bool,
}

/// The Sync card's "Restored from a backup" (hub-went-back.md §3), or
/// `None` when no device has been told to start over (or it was
/// dismissed). The restore's own time isn't known: `since` is when the
/// first device was told.
pub fn restore_status(conn: &Connection) -> rusqlite::Result<Option<RestoreStatus>> {
    let since: Option<i64> = conn.query_row("SELECT min(told_at) FROM went_back", [], |r| r.get(0))?;
    let Some(since) = since else { return Ok(None) };
    let mut devices = Vec::new();
    for d in list(conn)? {
        let done: Option<Option<i64>> = conn.query_row("SELECT done_at FROM went_back WHERE device_id = ?", [&d.device_id], |r| r.get(0)).optional()?;
        let synced_since = done.flatten().is_some();
        devices.push(RestoreDevice { device_id: d.device_id, name: d.name, synced_since });
    }
    Ok(Some(RestoreStatus { since, devices }))
}

/// The card closed: no "Restored from a backup" until the next.
pub fn dismiss_restore_status(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM went_back", [])?;
    Ok(())
}

/// Start a rotation for `device_id`: its new token (to send it, over TLS,
/// once). Again before the new one is used: another new one, and the one
/// before stops.
pub fn rotate(conn: &Connection, device_id: &str) -> rusqlite::Result<String> {
    let token = new_token();
    conn.execute("UPDATE paired_devices SET next_token_hash = ? WHERE device_id = ?", params![token_hash(&token), device_id])?;
    Ok(token)
}

/// The SHA-256 of a device's current token, as bytes: the key of its
/// upgrade proof (`/v1/pin`).
pub fn token_key(conn: &Connection, device_id: &str) -> rusqlite::Result<Option<[u8; 32]>> {
    let hex: Option<String> = conn.query_row("SELECT token_hash FROM paired_devices WHERE device_id = ?", params![device_id], |r| r.get(0)).optional()?;
    Ok(hex.and_then(|h| {
        let bytes: Option<Vec<u8>> = (0..h.len()).step_by(2).map(|i| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect();
        bytes?.try_into().ok()
    }))
}



#[derive(Clone, Debug, PartialEq)]
pub struct PairedDevice {
    pub device_id: String,
    pub name: String,
    pub paired_at: i64,
    pub last_seen: Option<i64>,
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<PairedDevice>> {
    conn.prepare("SELECT device_id, name, paired_at, last_seen FROM paired_devices ORDER BY paired_at")?
        .query_map([], |r| Ok(PairedDevice { device_id: r.get(0)?, name: r.get(1)?, paired_at: r.get(2)?, last_seen: r.get(3)? }))?
        .collect()
}

/// Its token stops working at once.
pub fn remove(conn: &Connection, device_id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM paired_devices WHERE device_id = ?", params![device_id])?;
    Ok(())
}

#[cfg(test)]
#[path = "pairing_migration_tests.rs"]
mod migration_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_takes_five_wrong_tries_then_nothing() {
        let mut c = Code::new();
        assert_eq!(c.code.len(), 6);
        let right = c.code.clone();
        let wrong = if right == "000000" { "000001" } else { "000000" };
        for _ in 0..4 {
            assert!(!c.check(wrong));
        }
        assert!(c.check(&right));
        assert!(!c.check(wrong));
        assert!(!c.check(&right), "five wrong tries: a new code is needed");
    }

    #[test]
    fn only_the_hash_is_kept_and_removing_revokes() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn).unwrap();
        let t = new_token();
        assert_eq!(t.len(), 43);
        add(&conn, "phone", "iPhone", &t, false).unwrap();
        let stored: String = conn.query_row("SELECT token_hash FROM paired_devices", [], |r| r.get(0)).unwrap();
        assert_ne!(stored, t);
        assert_eq!(check_token(&conn, &t, false).unwrap().as_deref(), Some("phone"));
        assert_eq!(check_token(&conn, "nope", false).unwrap(), None);
        assert!(list(&conn).unwrap()[0].last_seen.is_some());
        remove(&conn, "phone").unwrap();
        assert_eq!(check_token(&conn, &t, false).unwrap(), None);
    }
}
