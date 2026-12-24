//! Finding a hub by Bonjour, from a client built without the server's
//! advertising (`browse` alone).
//!
//! Only with `LSA_LAN_TESTS=1`, on a Mac where the test program is
//! allowed: Bonjour listens on every interface (UDP 5353), and a test
//! program doing that is a new program to macOS's firewall at each build,
//! a dialog on the owner's screen. With stealth mode on, its connections
//! at the Wi-Fi address are dropped until someone allows it. Run before a
//! merge into main (docs/QUEUE.md). The hubs listen on this machine only,
//! except the one the Wi-Fi hello needs.

use learning_skills_net::{HubServer, Options, browse};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

fn hub(name: &str, hub_id: &str, advertise: bool, bind: IpAddr) -> (HubServer, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("lsa-browse-{hub_id}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");
    let conn = learning_skills_store::open_at(&db).unwrap();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    let lib = learning_skills_store::log::library_id(&conn);
    let mut o = Options::new(db, name, hub_id, &lib);
    o.advertise = advertise;
    o.bind = bind;
    (HubServer::start(o).unwrap(), dir)
}

/// Bonjour's answers until the hub `id` is among them (a few tries).
fn found_with(id: &str) -> Vec<learning_skills_net::Found> {
    let mut found = Vec::new();
    for _ in 0..3 {
        found = browse(Duration::from_secs(3)).unwrap();
        if found.iter().any(|f| f.hub_id == id) {
            break;
        }
    }
    found
}

/// Whether to run: `LSA_LAN_TESTS=1`, said on stderr when not.
fn lan_tests() -> bool {
    let on = std::env::var("LSA_LAN_TESTS").as_deref() == Ok("1");
    if !on {
        eprintln!("skipped: set LSA_LAN_TESTS=1 for the Bonjour tests");
    }
    on
}

#[test]
fn a_hub_that_advertises_is_found_and_one_that_doesnt_isnt() {
    if !lan_tests() {
        return;
    }
    let id = format!("browse-test-{}", std::process::id());
    let quiet_id = format!("browse-quiet-{}", std::process::id());
    let here = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let (server, _d1) = hub("Browse test", &id, true, here);
    let (_quiet, _d2) = hub("Browse quiet", &quiet_id, false, here);
    let found = found_with(&id);
    let me = found.iter().find(|f| f.hub_id == id).unwrap_or_else(|| panic!("not found among {found:?}"));
    assert!(me.addr.ends_with(&format!(":{}", server.port)), "{me:?}");
    assert!(me.name.starts_with("Browse test"), "{me:?}");
    // The port it gives is the hub's (the Wi-Fi address: below).
    assert_eq!(learning_skills_net::hello(&format!("127.0.0.1:{}", server.port)).unwrap().hub_id, id);
    assert!(!found.iter().any(|f| f.hub_id == quiet_id), "advertising was off");
}

/// The address Bonjour gives works, from this Mac: its Wi-Fi address,
/// which macOS's firewall filters per program.
#[test]
fn the_address_bonjour_gives_answers() {
    if !lan_tests() {
        return;
    }
    let id = format!("browse-lan-{}", std::process::id());
    let (server, _d) = hub("Browse LAN", &id, true, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    let found = found_with(&id);
    let me = found.iter().find(|f| f.hub_id == id).unwrap_or_else(|| panic!("not found among {found:?}"));
    match learning_skills_net::hello(&me.addr) {
        Ok(h) => assert_eq!(h.hub_id, id),
        Err(e) => {
            let here = learning_skills_net::hello(&format!("127.0.0.1:{}", server.port));
            let program = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            if here.is_ok() {
                panic!("{} gave {e:?} while 127.0.0.1 answers: macOS's firewall blocks this test program ({program}); allow it in System Settings > Network > Firewall > Options", me.addr);
            }
            panic!("{}: {e:?}, and 127.0.0.1 too: {here:?}", me.addr);
        }
    }
}
