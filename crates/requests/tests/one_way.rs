use learning_skills_requests::{Fetch, sending};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// A server that answers every request with `{}`.
fn server() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        }
    });
    url
}

/// The real panic comes about once in 700 cut-off replies. This one comes
/// at the same moment each time: the answer is there, and `ureq` panics.
#[test]
fn a_panic_while_sending_is_a_network_error() {
    let url = server();
    let bad = ureq::AgentBuilder::new()
        .middleware(|r: ureq::Request, next: ureq::MiddlewareNext| -> Result<ureq::Response, ureq::Error> {
            next.handle(r)?;
            assert!(sending(), "the crash log is told it's caught");
            panic!("failed to read exact buffer length from stream")
        })
        .build();
    let all = [
        bad.get(&url).fetch(),
        bad.post(&url).fetch_json(serde_json::json!({ "a": 1 })),
        bad.put(&url).fetch_bytes(b"x"),
        bad.post(&url).fetch_form(&[("a", "b")]),
    ];
    for r in all {
        match r {
            Err(ureq::Error::Transport(t)) => assert_eq!(t.kind(), ureq::ErrorKind::Io),
            other => panic!("{other:?}"),
        }
        assert!(!sending());
    }
    // Any other answer is `ureq`'s own.
    assert_eq!(ureq::get(&url).fetch().unwrap().into_string().unwrap(), "{}");
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// Every request goes through `Fetch`: `ureq`'s own ways to send one are
/// in no other source file.
#[test]
fn every_request_is_sent_from_here() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    for e in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        if e.file_name() != "requests" && e.path().join("src").is_dir() {
            rust_files(&e.path().join("src"), &mut files);
        }
    }
    assert!(files.len() > 100, "the sources are found");
    let ways = [".call()", ".send_json(", ".send_bytes(", ".send_form(", ".send_string(", "Request::call", "Request::send"];
    let mut found = Vec::new();
    for f in files.iter().filter(|f| !f.file_stem().unwrap().to_string_lossy().ends_with("tests")) {
        for (i, line) in std::fs::read_to_string(f).unwrap().lines().enumerate() {
            if ways.iter().any(|w| line.contains(w)) {
                found.push(format!("{}:{}: {}", f.display(), i + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "send with learning_skills_requests::Fetch instead:\n{}", found.join("\n"));
}

/// A socket of its own, outside `Fetch`, only where it's named here and
/// why. Every other web request goes through `Fetch`.
#[test]
fn own_sockets_only_where_named() {
    let named = [
        // The hub's TLS front: it relays to the hub on this Mac, and wakes
        // its own accept loop to stop.
        "crates/net/src/tls.rs",
        // Another AI on this Mac: Stop has to close the connection in
        // every phase, also before the first header, which `ureq` can't.
        // Loopback only, one method, one path (local-ai.md §2).
        "src/local_ai_stream.rs",
        // The Mac's address on the local network, for pairing: a UDP
        // socket is pointed outward and asked its own address; nothing is
        // sent.
        "src/phone.rs",
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    for e in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        if e.file_name() != "requests" && e.path().join("src").is_dir() {
            rust_files(&e.path().join("src"), &mut files);
        }
    }
    let mut found = Vec::new();
    for f in files.iter().filter(|f| !f.file_stem().unwrap().to_string_lossy().ends_with("tests")) {
        let rel = f.strip_prefix(&root).unwrap_or(f).to_string_lossy().replace('\\', "/");
        let rel = rel.trim_start_matches("./").to_string();
        let text = std::fs::read_to_string(f).unwrap();
        // A file's own test module (`#[cfg(test)] mod tests { … }`) is a
        // test, as a `*_tests.rs` file is: what the app runs is above it.
        let text = text.find("#[cfg(test)]\nmod tests {").map_or(text.as_str(), |i| &text[..i]);
        if (text.contains("TcpStream::connect") || text.contains("UdpSocket")) && !named.contains(&rel.as_str()) {
            found.push(rel);
        }
    }
    assert!(found.is_empty(), "a socket of its own outside the named files:\n{}", found.join("\n"));
}
