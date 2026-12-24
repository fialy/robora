//! A hub for tests: on 127.0.0.1, any free port, with an empty library in
//! a new temporary folder (never a real one), not advertised.
//!
//! ```text
//! cargo run -p learning_skills_net --example hub
//! cargo run -p learning_skills_net --example hub -- --clash "SYNC TEST clash"
//! ```
//!
//! Prints one line, `<port> <pairing code>`, then serves until its stdin
//! closes (the test that started it ends), and removes its folder. Each
//! line it reads meanwhile gets a new pairing code, on a line of its own;
//! except `forget <name>`, which removes the paired devices whose names
//! start with it (as the Mac's "Remove" does) and prints `forgot <n>`.
//!
//! `--tls`: it serves HTTPS too, with a throwaway key in its folder, so a
//! phone can move onto the encrypted connection.
//!
//! `--clash TITLE` (the iPhone's title-notice UI test): the hub's own
//! library, "Test hub", has a note TITLE, which the phone downloads when
//! it pairs. The hub renames it here to "TITLE (Mac)" at once, but keeps
//! that to itself until the hub holds another device's rename of the
//! note; then it pushes it. So the phone's later title meets this earlier
//! one on its next sync: kept, and the Mac's dropped
//! (title-dropped-notice.md, row 1).

use learning_skills_core::Library;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HubServer, Options};
use learning_skills_store::{log, read_library, save_changes_in};
use learning_skills_sync::{Transport, sync_once};
use std::io::Write;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let clash = args.iter().position(|a| a == "--clash").and_then(|i| args.get(i + 1)).cloned();
    let dir = std::env::temp_dir().join(format!("lskills-test-hub-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).expect("temp folder");
    let db = dir.join("library.db");
    let conn = learning_skills_store::open_at(&db).expect("library");
    learning_skills_store::write_meta_in(&conn, log::META_DEVICE_NAME, "Test hub").expect("name");
    log::enable_sync(&conn, None).expect("sync on");
    let library_id = log::library_id(&conn);
    drop(conn);
    let mut o = Options::new(db.clone(), "Test hub", "test-hub", &library_id);
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    // `--tls`: HTTPS beside HTTP, with a throwaway key in the temporary
    // folder (the iPhone's encrypted-sync UI test).
    if args.iter().any(|a| a == "--tls") {
        o.tls = Some(learning_skills_net::TlsOptions::new(dir.join("tls-key.der")));
    }
    let server = HubServer::start(o).expect("hub");
    if let Some(title) = clash {
        let uid = seed_and_rename(&db, &LocalTransport { hub: server.hub() }, &title);
        let (t, db) = (LocalTransport { hub: server.hub() }, db.clone());
        std::thread::spawn(move || push_after_theirs(&db, &t, &uid));
    }
    println!("{} {}", server.port, server.new_code());
    std::io::stdout().flush().ok();
    // Until whoever started it is done; each line read: a new code (to
    // pair one more device).
    for line in std::io::stdin().lines() {
        let Ok(line) = line else { break };
        if let Some(name) = line.strip_prefix("forget ") {
            let gone: Vec<_> = server.devices().into_iter().filter(|d| d.name.starts_with(name)).collect();
            for d in &gone {
                if let Err(e) = server.remove_device(&d.device_id) {
                    eprintln!("couldn't remove {}: {e}", d.name);
                }
            }
            println!("forgot {}", gone.len());
            std::io::stdout().flush().ok();
            continue;
        }
        println!("{}", server.new_code());
        std::io::stdout().flush().ok();
    }
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The note `title`, made and pushed to the hub; then renamed here to
/// "`title` (Mac)", not pushed. Its uid.
fn seed_and_rename(db: &Path, t: &LocalTransport, title: &str) -> String {
    let conn = learning_skills_store::open_at(db).expect("library");
    let mut lib: Library = read_library(&conn).expect("read");
    let id = lib.create_note(title, None).expect("note");
    save_changes_in(&conn, &mut lib, learning_skills_store::now()).expect("save");
    sync_once(&conn, t).expect("push the note");
    let uid: String = conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).expect("uid");
    let mut lib = read_library(&conn).expect("read");
    lib.set_title(id, format!("{title} (Mac)"));
    save_changes_in(&conn, &mut lib, learning_skills_store::now()).expect("rename here");
    uid
}

/// Once the hub holds another device's rename of `uid`, push ours (made
/// earlier), so that device's next sync meets it.
fn push_after_theirs(db: &Path, t: &LocalTransport, uid: &str) {
    let conn = learning_skills_store::open_at(db).expect("library");
    let me = log::device_id(&conn);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let Ok(pulled) = t.pull(None, 100_000) else { return };
        let theirs = pulled
            .changes
            .iter()
            .any(|p| p.change.device != me && p.change.uid == uid && matches!(p.change.op, learning_skills_store::change::Op::NoteRenamed { .. }));
        if theirs {
            let _ = sync_once(&conn, t);
            return;
        }
    }
}
