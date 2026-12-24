//! A stand-in phone, for trying the Mac's hub without one. It keeps its
//! library in a scratch database (`--db <path>`, default in the temp
//! folder).
//!
//!   cargo run -p learning_skills_net --example client -- pair <host:port> <code>
//!   cargo run -p learning_skills_net --example client -- add "<title>" "<text>"
//!   cargo run -p learning_skills_net --example client -- sync
//!   cargo run -p learning_skills_net --example client -- list

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_net::{HttpTransport, hello, pair};
use learning_skills_store::{log, open_at, read_library, read_meta_in, save_changes_in, write_meta_in};
use learning_skills_sync::{Event, sync_once};
use std::path::PathBuf;

const HUB: &str = "client.hub";
const TOKEN: &str = "client.token";

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let db = match args.iter().position(|a| a == "--db") {
        Some(i) if i + 1 < args.len() => {
            let p = PathBuf::from(args.remove(i + 1));
            args.remove(i);
            p
        }
        _ => std::env::temp_dir().join("lskills-client").join("library.db"),
    };
    let conn = open_at(&db).unwrap_or_else(|e| die(&format!("can't open {}: {e}", db.display())));
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["pair", addr, code] => {
            let h = hello(addr).unwrap_or_else(|e| die(&format!("no hub at {addr}: {e}")));
            println!("found {} (hub {})", h.name, h.hub_id);
            let p = pair(addr, code, &log::device_id(&conn), "Example client").unwrap_or_else(|e| match e {
                learning_skills_sync::TransportError::Unauthorized => die("pairing failed: wrong or expired code"),
                e => die(&format!("pairing failed: {e}")),
            });
            write_meta_in(&conn, log::META_DEVICE_NAME, "Example client").unwrap();
            log::enable_sync(&conn, Some(&p.library_id)).unwrap();
            write_meta_in(&conn, HUB, addr).unwrap();
            write_meta_in(&conn, TOKEN, &p.token).unwrap();
            println!("paired; library {} in {}", p.library_id, db.display());
        }
        ["sync"] => {
            let (Some(addr), Some(token)) = (read_meta_in(&conn, HUB), read_meta_in(&conn, TOKEN)) else {
                die("not paired: run `pair <host:port> <code>` first");
            };
            let r = sync_once(&conn, &HttpTransport::new(&addr, &token)).unwrap_or_else(|e| die(&format!("sync failed: {e}")));
            println!("pushed {}, pulled {}", r.pushed, r.pulled);
            for e in r.events {
                if let Event::Conflict { uid, .. } = e {
                    println!("a paragraph was also edited elsewhere in {uid}; both versions are in the note");
                }
            }
        }
        ["add", title, text] => {
            if !log::enabled(&conn) {
                die("not paired: run `pair <host:port> <code>` first");
            }
            let mut lib = read_library(&conn).unwrap();
            let id = lib.create_note(*title, None).unwrap();
            lib.get_mut(id).unwrap().blocks = from_markdown(text);
            save_changes_in(&conn, &mut lib, learning_skills_store::now()).unwrap();
            println!("added \"{title}\"; run `sync` to send it");
        }
        ["list"] => {
            let lib = read_library(&conn).unwrap();
            fn walk(lib: &learning_skills_core::Library, ids: &[learning_skills_core::DocId], depth: usize) {
                for &id in ids {
                    println!("{}{}", "  ".repeat(depth), lib.get(id).unwrap().title.text);
                    walk(lib, lib.children(id), depth + 1);
                }
            }
            walk(&lib, lib.roots(), 0);
        }
        _ => die("usage: client [--db <path>] pair <host:port> <code> | sync | add <title> <text> | list"),
    }
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}
