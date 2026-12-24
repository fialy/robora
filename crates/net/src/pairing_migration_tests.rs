//! The paired-devices table of a hub made before hub-tls.md §5, brought
//! up to date: a rehearsal, on libraries these tests make, of what the
//! Mac's first start after the merge does to the real one.

use super::*;

/// The table as main has it before §5, with two devices paired over HTTP.
fn old_hub() -> (Connection, String, String) {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE paired_devices (
           device_id  TEXT PRIMARY KEY,
           name       TEXT NOT NULL,
           token_hash TEXT NOT NULL UNIQUE,
           paired_at  INTEGER NOT NULL,
           last_seen  INTEGER
         );",
    )
    .unwrap();
    let (phone, nvim) = (new_token(), new_token());
    for (id, name, t) in [("phone", "iPhone", &phone), ("nvim", "Neovim", &nvim)] {
        old_add(&conn, id, name, t);
    }
    (conn, phone, nvim)
}

// The older build's own statements, word for word (main before §5).
fn old_add(conn: &Connection, device_id: &str, name: &str, token: &str) {
    conn.execute(
        "INSERT INTO paired_devices(device_id, name, token_hash, paired_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(device_id) DO UPDATE SET name = excluded.name, token_hash = excluded.token_hash,
           paired_at = excluded.paired_at",
        params![device_id, name, token_hash(token), learning_skills_store::now()],
    )
    .unwrap();
}

fn old_check(conn: &Connection, token: &str) -> Option<String> {
    let id: Option<String> = conn
        .query_row("SELECT device_id FROM paired_devices WHERE token_hash = ?", params![token_hash(token)], |r| r.get(0))
        .optional()
        .unwrap();
    if let Some(id) = &id {
        conn.execute("UPDATE paired_devices SET last_seen = ? WHERE device_id = ?", params![learning_skills_store::now(), id]).unwrap();
    }
    id
}

fn old_list(conn: &Connection) -> Vec<(String, String)> {
    conn.prepare("SELECT device_id, name, paired_at, last_seen FROM paired_devices ORDER BY paired_at")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn old_remove(conn: &Connection, device_id: &str) {
    conn.execute("DELETE FROM paired_devices WHERE device_id = ?", params![device_id]).unwrap();
}

fn columns(conn: &Connection) -> Vec<(String, String, bool, Option<String>)> {
    conn.prepare("SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('paired_devices') ORDER BY cid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn rows(conn: &Connection) -> Vec<Vec<rusqlite::types::Value>> {
    let mut st = conn.prepare("SELECT * FROM paired_devices ORDER BY device_id").unwrap();
    let n = st.column_count();
    st.query_map([], |r| (0..n).map(|i| r.get(i)).collect()).unwrap().collect::<Result<_, _>>().unwrap()
}

#[test]
fn an_old_table_gains_the_two_columns_and_keeps_its_devices_and_tokens() {
    let (conn, phone, nvim) = old_hub();
    let before = rows(&conn);
    schema(&conn).unwrap();
    let cols = columns(&conn);
    assert_eq!(cols.len(), 7);
    assert_eq!(cols[5], ("next_token_hash".into(), "TEXT".into(), false, None));
    assert_eq!(cols[6], ("tls_only".into(), "INTEGER".into(), true, Some("0".into())));
    // The old rows, unchanged, with the new columns empty and 0.
    let after = rows(&conn);
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(&a[..5], &b[..], "the old columns, untouched");
        assert_eq!(a[5], rusqlite::types::Value::Null);
        assert_eq!(a[6], rusqlite::types::Value::Integer(0));
    }
    // The old tokens still work over plain HTTP, as today.
    assert_eq!(check_token(&conn, &phone, false).unwrap().as_deref(), Some("phone"));
    assert_eq!(check_token(&conn, &nvim, false).unwrap().as_deref(), Some("nvim"));
}

#[test]
fn running_it_twice_changes_nothing() {
    let (conn, _, _) = old_hub();
    schema(&conn).unwrap();
    let (cols, rows1) = (columns(&conn), rows(&conn));
    schema(&conn).unwrap();
    schema(&conn).unwrap();
    assert_eq!((columns(&conn), rows(&conn)), (cols, rows1));
}

#[test]
fn an_older_build_still_works_on_the_new_table() {
    let (conn, phone, _) = old_hub();
    schema(&conn).unwrap();
    // Going back to an older Mac app: its statements, on the new table.
    assert_eq!(old_check(&conn, &phone).as_deref(), Some("phone"));
    assert_eq!(old_list(&conn).len(), 2);
    let ipad = new_token();
    old_add(&conn, "ipad", "iPad", &ipad);
    assert_eq!(old_check(&conn, &ipad).as_deref(), Some("ipad"));
    old_remove(&conn, "ipad");
    assert_eq!(old_list(&conn).len(), 2);
    // And forward again: what it added reads as an HTTP device.
    let again = new_token();
    old_add(&conn, "ipad", "iPad", &again);
    schema(&conn).unwrap();
    assert_eq!(check_token(&conn, &again, false).unwrap().as_deref(), Some("ipad"));
}

#[test]
fn a_failure_partway_leaves_the_old_table_as_it_was() {
    let (conn, phone, _) = old_hub();
    let (cols, before) = (columns(&conn), rows(&conn));
    FAIL_AFTER_COLUMNS.with(|f| f.set(Some(1)));
    assert!(schema(&conn).is_err(), "the second column fails");
    FAIL_AFTER_COLUMNS.with(|f| f.set(None));
    assert_eq!((columns(&conn), rows(&conn)), (cols, before), "not half migrated");
    assert_eq!(old_check(&conn, &phone).as_deref(), Some("phone"));
    // The next start migrates it whole.
    schema(&conn).unwrap();
    assert_eq!(columns(&conn).len(), 7);
}

// The §5 caveat: a device re-paired by its 6 digits from an older build,
// after it moved to TLS. The older build's upsert sets only name, token
// and paired_at; the trigger the migration adds makes that a fresh
// pairing: plain HTTP until it upgrades again, no next token left.

fn trigger_sql(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT sql FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'paired_devices'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn state(conn: &Connection, id: &str) -> (bool, bool) {
    conn.query_row("SELECT tls_only, next_token_hash IS NOT NULL FROM paired_devices WHERE device_id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

/// The phone upgraded (§5): TLS only, on its new token, with a further
/// rotation pending (its next token). Paired a while ago.
fn upgraded() -> (Connection, String, String) {
    let (conn, _, _) = old_hub();
    schema(&conn).unwrap();
    conn.execute("UPDATE paired_devices SET paired_at = paired_at - 3600", []).unwrap();
    let token = rotate(&conn, "phone").unwrap();
    assert_eq!(check_token(&conn, &token, true).unwrap().as_deref(), Some("phone"));
    let next = rotate(&conn, "phone").unwrap();
    assert_eq!(state(&conn, "phone"), (true, true));
    assert_eq!(check_token(&conn, &token, false).unwrap(), None, "TLS only");
    (conn, token, next)
}

#[test]
fn a_device_re_paired_from_an_old_build_drops_back_to_plain_http() {
    let (conn, _, _) = upgraded();
    // A deliberate downgrade: it takes the 6-digit code in hand.
    let fresh = new_token();
    old_add(&conn, "phone", "iPhone", &fresh);
    assert_eq!(state(&conn, "phone"), (false, false));
    assert_eq!(check_token(&conn, &fresh, false).unwrap().as_deref(), Some("phone"), "served over plain HTTP again");
}

#[test]
fn a_re_pair_from_an_old_build_revokes_the_pending_next_token() {
    let (conn, token, next) = upgraded();
    old_add(&conn, "phone", "iPhone", &new_token());
    assert_eq!(check_token(&conn, &next, true).unwrap(), None, "the next token from before is gone");
    assert_eq!(check_token(&conn, &token, true).unwrap(), None, "and the token before");
}

#[test]
fn a_new_device_through_the_old_upsert_has_no_tls_and_no_next_token() {
    let (conn, _, _) = old_hub();
    schema(&conn).unwrap();
    let t = new_token();
    old_add(&conn, "ipad", "iPad", &t);
    assert_eq!(state(&conn, "ipad"), (false, false));
    assert_eq!(check_token(&conn, &t, false).unwrap().as_deref(), Some("ipad"));
}

#[test]
fn the_token_rotation_keeps_the_device_tls_only() {
    let (conn, _, next) = upgraded();
    assert_eq!(check_token(&conn, &next, true).unwrap().as_deref(), Some("phone"));
    assert_eq!(state(&conn, "phone"), (true, false));
    assert_eq!(check_token(&conn, &next, false).unwrap(), None);
}

#[test]
fn a_re_pair_by_link_on_this_build_stays_tls_only() {
    let (conn, _, next) = upgraded();
    let t = new_token();
    add(&conn, "phone", "iPhone", &t, true).unwrap();
    assert_eq!(state(&conn, "phone"), (true, false));
    assert_eq!(check_token(&conn, &t, false).unwrap(), None);
    assert_eq!(check_token(&conn, &next, true).unwrap(), None);
    // And by the 6 digits on this build: plain.
    let p = new_token();
    add(&conn, "phone", "iPhone", &p, false).unwrap();
    assert_eq!(state(&conn, "phone"), (false, false));
}

#[test]
fn the_trigger_fires_only_when_paired_at_changes() {
    let (conn, _, _) = old_hub();
    schema(&conn).unwrap();
    let sql = trigger_sql(&conn);
    assert_eq!(sql.len(), 1, "{sql:?}");
    let s = sql[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(s.contains("AFTER UPDATE OF paired_at ON paired_devices"), "{s}");
    assert!(s.contains("WHEN NEW.paired_at IS NOT OLD.paired_at"), "{s}");
    schema(&conn).unwrap();
    assert_eq!(trigger_sql(&conn).len(), 1, "once, however often it runs");
}

#[test]
fn a_failure_after_the_trigger_leaves_no_trigger() {
    let (conn, _, _) = old_hub();
    let (cols, before) = (columns(&conn), rows(&conn));
    FAIL_AFTER_COLUMNS.with(|f| f.set(Some(2)));
    assert!(schema(&conn).is_err());
    FAIL_AFTER_COLUMNS.with(|f| f.set(None));
    assert_eq!((columns(&conn), rows(&conn)), (cols, before));
    assert_eq!(trigger_sql(&conn), Vec::<String>::new(), "rolled back with the columns");
    schema(&conn).unwrap();
    assert_eq!(trigger_sql(&conn).len(), 1);
}
