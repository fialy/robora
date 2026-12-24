use super::*;
use std::fs;
use std::path::PathBuf;

/// A database file in the system temp directory (never the real library),
/// removed with any backup the migration made of it when dropped.
struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("learning-skills-store-chat-{}-{name}.db", std::process::id()));
        let t = TempDb { path };
        t.clean();
        t
    }

    fn clean(&self) {
        let _ = fs::remove_file(&self.path);
        let name = self.path.file_name().unwrap().to_string_lossy().to_string();
        if let Ok(dir) = fs::read_dir(self.path.parent().unwrap()) {
            for e in dir.flatten() {
                if e.file_name().to_string_lossy().starts_with(&format!("{name}.pre-chat-session-")) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        self.clean();
    }
}

/// A library's chats as the desktop app wrote them before they moved
/// into the store (the tables' SQL as SQLite keeps it, rows as stored, an
/// older chat without a session): the new code reads them all, exactly.
#[test]
fn reads_chats_saved_before_the_move() {
    let db = TempDb::new("before");
    {
        let c = Connection::open(&db.path).unwrap();
        c.execute_batch(
            "CREATE TABLE chats (
          id      INTEGER PRIMARY KEY,
          title   TEXT NOT NULL,
          created INTEGER NOT NULL,
          updated INTEGER NOT NULL
        , claude_session TEXT);
             CREATE TABLE chat_lines (
          chat_id INTEGER NOT NULL,
          seq     INTEGER NOT NULL,
          kind    TEXT NOT NULL,
          text    TEXT NOT NULL,
          PRIMARY KEY (chat_id, seq)
        );
             INSERT INTO chats VALUES (1, 'What is a B-tree?', 100, 400, 'sess-1');
             INSERT INTO chats VALUES (2, 'Renamed', 200, 200, NULL);
             INSERT INTO chat_lines VALUES (1, 0, 'user', 'again');
             INSERT INTO chat_lines VALUES (2, 1, 'user', '你好 🙂
  two');
             INSERT INTO chat_lines VALUES (2, 0, 'error', 'boom');",
        )
        .unwrap();
    }
    let c = Connection::open(&db.path).unwrap();
    chat_schema(&c).unwrap();
    assert_eq!(
        list_chats_in(&c).unwrap(),
        vec![
            ChatSummary { id: 1, title: "What is a B-tree?".into(), created: 100, updated: 400 },
            ChatSummary { id: 2, title: "Renamed".into(), created: 200, updated: 200 },
        ]
    );
    assert_eq!(load_chat_in(&c, 2).unwrap(), vec![ChatLine::new("error", "boom"), ChatLine::new("user", "你好 🙂\n  two")], "in seq order, byte for byte");
    assert_eq!(chat_session_in(&c, 1).as_deref(), Some("sess-1"));
    assert_eq!(chat_session_in(&c, 2), None);
    assert!(load_chat_in(&c, 9).unwrap().is_empty());
}

/// Saved, read back, renamed and deleted through the store: the same as
/// before, on any connection.
#[test]
fn a_chat_round_trips_through_the_store() {
    let mut c = Connection::open_in_memory().unwrap();
    chat_schema(&c).unwrap();
    let long = "é".repeat(100_000);
    let lines = vec![ChatLine::new("user", "Hi"), ChatLine::new("system", "\u{2192} search"), ChatLine::new("assistant", &long)];
    let id = save_chat_in(&mut c, None, "Hi", &lines, 10).unwrap();
    assert_eq!(load_chat_in(&c, id).unwrap(), lines);
    rename_chat_in(&c, id, "Greeting").unwrap();
    set_chat_session_in(&c, id, Some("s")).unwrap();
    let again = save_chat_in(&mut c, Some(id), "Greeting", &lines[..1], 20).unwrap();
    assert_eq!(again, id);
    assert_eq!(list_chats_in(&c).unwrap(), vec![ChatSummary { id, title: "Greeting".into(), created: 10, updated: 20 }]);
    assert_eq!(chat_session_in(&c, id).as_deref(), Some("s"), "saving keeps the session");
    delete_chat_in(&mut c, id).unwrap();
    assert!(list_chats_in(&c).unwrap().is_empty());
    assert!(load_chat_in(&c, id).unwrap().is_empty());
}

/// An in-memory database has no file to back up: the column is added
/// without one.
#[test]
fn the_session_column_is_added_in_memory_too() {
    let c = Connection::open_in_memory().unwrap();
    chat_schema(&c).unwrap();
    let has: i64 = c.query_row("SELECT count(*) FROM pragma_table_info('chats') WHERE name = 'claude_session'", [], |r| r.get(0)).unwrap();
    assert_eq!(has, 1);
}

#[test]
fn the_title_is_the_first_user_line_on_one_line() {
    let ls = [ChatLine::new("system", "hi"), ChatLine::new("user", "  first\n  line"), ChatLine::new("user", "second")];
    assert_eq!(chat_title(&ls), "first line");
    assert_eq!(chat_title(&[ChatLine::new("user", &"x".repeat(80))]).chars().count(), 60);
    assert_eq!(chat_title(&[ChatLine::new("assistant", "no user")]), "");
}

/// A lock cuts every chat: no session is resumed, and the lines so far
/// are counted, never to be sent again.
#[test]
fn a_cut_forgets_every_session_and_counts_the_lines() {
    let db = TempDb::new("cut");
    let mut c = Connection::open(&db.path).unwrap();
    c.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
    chat_schema(&c).unwrap();
    let line = |t: &str| ChatLine::new("user", t);
    let a = save_chat_in(&mut c, None, "a", &[line("one"), line("two")], 1).unwrap();
    let b = save_chat_in(&mut c, None, "b", &[line("one")], 2).unwrap();
    set_chat_session_in(&c, a, Some("sess-a")).unwrap();
    assert_eq!((chat_cut_in(&c, a), chat_cut_in(&c, b)), (0, 0), "never cut");
    cut_chats_in(&c).unwrap();
    assert_eq!((chat_session_in(&c, a), chat_session_in(&c, b)), (None, None));
    assert_eq!((chat_cut_in(&c, a), chat_cut_in(&c, b)), (2, 1));
    // A chat that goes on, or is new, is cut again further on.
    save_chat_in(&mut c, Some(b), "b", &[line("one"), line("two"), line("three")], 3).unwrap();
    assert_eq!(chat_cut_in(&c, b), 1);
    cut_chats_in(&c).unwrap();
    assert_eq!(chat_cut_in(&c, b), 3);
    // SQLite gives a deleted chat's number to the next one.
    delete_chat_in(&mut c, b).unwrap();
    let next = save_chat_in(&mut c, None, "next", &[line("hi")], 4).unwrap();
    assert_eq!(next, b);
    assert_eq!(chat_cut_in(&c, next), 0);
    // One not saved yet at the lock brings its own.
    set_chat_cut_in(&c, next, 1).unwrap();
    assert_eq!((chat_cut_in(&c, next), chat_cut_in(&c, a)), (1, 2));
    // Unreadable: nothing earlier is sent, in any chat.
    c.execute("UPDATE meta SET value = 'x' WHERE key = 'ai.chat_cut'", []).unwrap();
    assert_eq!(chat_cut_in(&c, a), usize::MAX);
    assert!(set_chat_cut_in(&c, next, 1).is_err(), "not written over: the others would be sent again");
    cut_chats_in(&c).unwrap();
    assert_eq!(chat_cut_in(&c, a), 2);
}

/// A saved cut never moves back (chat-cut-fixes A): the app saving its
/// older count after a cut that came by sync keeps the later one.
#[test]
fn a_saved_cut_never_moves_back() {
    let mut c = crate::open_in_memory().unwrap();
    chat_schema(&c).unwrap();
    let l = |t: &str| ChatLine::new("user", t);
    let id = save_chat_in(&mut c, None, "t", &[l("one"), l("two"), l("three")], 1).unwrap();
    set_chat_cut_in(&c, id, 1).unwrap();
    cut_chats_in(&c).unwrap();
    assert_eq!(chat_cut_in(&c, id), 3);
    set_chat_cut_in(&c, id, 1).unwrap();
    assert_eq!(chat_cut_in(&c, id), 3, "the earlier count doesn't undo the cut");
    set_chat_cut_in(&c, id, 4).unwrap();
    assert_eq!(chat_cut_in(&c, id), 4, "a later one still moves it on");
}
