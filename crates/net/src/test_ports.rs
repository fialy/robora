//! Ports for tests that need nothing listening.

use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};

/// Where the system starts handing out ports for port 0, which every
/// test's listener asks for: 49152 on macOS (`net.inet.ip.portrange.first`),
/// 32768 on Linux (`ip_local_port_range`). Below both.
const HANDED_OUT: u16 = 32768;
const FIRST: u16 = 20000;
/// Each call's own try, so callers at the same moment never get one port.
static NEXT: AtomicU32 = AtomicU32::new(0);

/// A local port nothing listens on, below the range other tests'
/// listeners are given, so none of them can take it before the
/// connection. (A port freed from that range could be, and the connection
/// then succeeded or hung.) The search starts at a place of this process's
/// own, and no two calls try the same port. The same in each crate's copy
/// (net, server, engine), in server's tests/binary.rs and in the app
/// (src/test_ports.rs).
pub fn refused_port() -> u16 {
    let span = u32::from(HANDED_OUT - FIRST);
    let start = std::process::id().wrapping_mul(7919) % span;
    (0..span)
        .map(|_| FIRST + ((start + NEXT.fetch_add(1, Ordering::Relaxed)) % span) as u16)
        .find(|p| TcpListener::bind(("127.0.0.1", *p)).is_ok())
        .expect("a free port")
}

#[test]
fn the_refused_port_is_never_one_another_test_is_given() {
    let p = refused_port();
    assert!((FIRST..HANDED_OUT).contains(&p), "{p}");
    for _ in 0..200 {
        let given = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(given >= HANDED_OUT, "{given}");
    }
}

/// No two calls are given one port: one after the other (nothing then
/// holds the first), and from two threads at once.
#[test]
fn no_two_callers_get_one_port() {
    let mut got: Vec<u16> = (0..20).map(|_| refused_port()).collect();
    let go = std::sync::Arc::new(std::sync::Barrier::new(4));
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let go = go.clone();
            std::thread::spawn(move || {
                go.wait();
                refused_port()
            })
        })
        .collect();
    got.extend(threads.into_iter().map(|t| t.join().unwrap()));
    let n = got.len();
    got.sort_unstable();
    got.dedup();
    assert_eq!(got.len(), n, "a port given twice");
}
