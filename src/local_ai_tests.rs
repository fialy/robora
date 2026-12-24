//! Another AI on this Mac, part 1 (local-ai.md §1): the typed address, and
//! the one way to ask it, which reaches only this Mac. Fake servers on
//! 127.0.0.1 with free ports (never 1234, 8080, 9931 or 11434).

use super::{MAX_ANSWER, check_address, get, loopback, models, read_answer};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A server answering every request with `answer`; how many it got.
fn server(answer: &'static str) -> (u16, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let got = Arc::new(AtomicUsize::new(0));
    let n = got.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            n.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = s.write_all(answer.as_bytes());
        }
    });
    (port, got)
}

fn json(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

#[test]
fn the_three_names_of_this_mac_are_taken() {
    for (typed, kept) in [
        ("http://localhost:1234", "http://localhost:1234"),
        ("http://127.0.0.1:9931/v1", "http://127.0.0.1:9931"),
        ("http://[::1]:8080/", "http://[::1]:8080"),
        ("  http://localhost:1234/v1/  ", "http://localhost:1234"),
        ("http://localhost", "http://localhost"),
    ] {
        assert_eq!(check_address(typed).as_deref(), Ok(kept), "{typed}");
    }
}

#[test]
fn every_other_form_is_refused_in_plain_words() {
    let https = "doesn\u{2019}t use https";
    let user = "user name";
    let marks = "?, # or \\";
    let host = "Only a program on this Mac";
    let port = "The port is a number";
    let path = "ends at the port, or at /v1";
    for (typed, words) in [
        ("https://localhost:1234", https),
        ("http://user@localhost:1234", user),
        ("http://user:pw@localhost:1234", user),
        ("http://localhost:1234?x=1", marks),
        ("http://localhost:1234#top", marks),
        ("http://evil.com?@localhost", marks),
        ("http://evil.com\\@localhost", marks),
        ("http://example.com:1234", host),
        ("http://0.0.0.0:1234", host),
        ("http://studio.local:1234", host),
        ("http://localhost.example.com:1234", host),
        ("http://localhostx:1234", host),
        ("http://127.1:1234", host),
        ("http://2130706433:1234", host),
        ("http://127.0.0.2:1234", host),
        ("http://[::ffff:127.0.0.1]:1234", host),
        ("http://localhost:99999", port),
        ("http://localhost:12a", port),
        ("http://localhost:+80", port),
        ("http://localhost:1234/api", path),
        ("localhost:1234", "Start the address with http://"),
        ("", "Start the address with http://"),
    ] {
        let e = check_address(typed).expect_err(typed);
        assert!(e.contains(words) && e.ends_with('.'), "{typed}: {e}");
    }
}

/// The models, from `/v1/models`.
#[test]
fn the_models_are_listed() {
    let (port, got) = server(Box::leak(json(r#"{"object":"list","data":[{"id":"qwen3-8b","object":"model"},{"id":"gemma-3"}]}"#).into_boxed_str()));
    assert_eq!(models(&format!("http://127.0.0.1:{port}")).unwrap(), ["qwen3-8b", "gemma-3"]);
    assert_eq!(got.load(Ordering::SeqCst), 1);
}

/// A redirect isn't followed: the other server gets nothing.
#[test]
fn a_redirect_goes_nowhere() {
    let (other, got_other) = server("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
    let redirect: &'static str = Box::leak(format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{other}/v1/models\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_boxed_str());
    let (port, _) = server(redirect);
    let e = get(&format!("http://127.0.0.1:{port}"), "/models").expect_err("a redirect is an error");
    assert!(e.contains("redirect"), "{e}");
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(got_other.load(Ordering::SeqCst), 0);
}

/// A bad address that got into the settings anyway: nothing goes out.
#[test]
fn a_bad_saved_address_sends_nothing() {
    let (port, got) = server("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
    for saved in [format!("http://127.1:{port}"), format!("https://127.0.0.1:{port}"), format!("http://127.0.0.1:{port}/x")] {
        assert!(get(&saved, "/models").is_err(), "{saved}");
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(got.load(Ordering::SeqCst), 0);
}

/// Run by `a_proxy_in_the_environment_is_not_used` in a child process,
/// with HTTP_PROXY and ALL_PROXY set: the program is asked directly.
#[test]
#[ignore]
fn asks_directly_with_a_proxy_set() {
    let Ok(port) = std::env::var("LSK_LOCAL_AI_PORT") else { return };
    assert!(std::env::var("HTTP_PROXY").is_ok() && std::env::var("ALL_PROXY").is_ok());
    assert_eq!(models(&format!("http://127.0.0.1:{port}")).unwrap(), ["m"]);
}

#[test]
fn a_proxy_in_the_environment_is_not_used() {
    let (port, got) = server(Box::leak(json(r#"{"data":[{"id":"m"}]}"#).into_boxed_str()));
    let (proxy, got_proxy) = server("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "local_ai::tests::asks_directly_with_a_proxy_set", "--ignored", "--nocapture"])
        .env("LSK_LOCAL_AI_PORT", port.to_string())
        .env("HTTP_PROXY", format!("http://127.0.0.1:{proxy}"))
        .env("http_proxy", format!("http://127.0.0.1:{proxy}"))
        .env("ALL_PROXY", format!("http://127.0.0.1:{proxy}"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
    assert_eq!(got.load(Ordering::SeqCst), 1, "the program was asked");
    assert_eq!(got_proxy.load(Ordering::SeqCst), 0, "the proxy wasn't");
}

/// An endless line, and an endless answer, stop at their limits.
#[test]
/// (A streamed answer's lines: `stream::tests::a_long_line_or_a_long_answer_stops`.)
fn endless_answers_stop() {
    let e = read_answer(std::io::repeat(b'{').take((MAX_ANSWER * 2) as u64)).expect_err("a body too long");
    assert!(e.contains("too long"), "{e}");
    assert_eq!(read_answer(&b"{\"a\":1}"[..]).unwrap(), "{\"a\":1}");
}

/// The agent's own resolver: this Mac's addresses only, no DNS.
#[test]
fn names_resolve_only_to_this_mac() {
    assert_eq!(loopback("localhost:5").unwrap().len(), 2);
    assert!(loopback("127.0.0.1:5").unwrap().iter().all(|a| a.ip().is_loopback()));
    assert!(loopback("[::1]:5").unwrap().iter().all(|a| a.ip().is_loopback()));
    for n in ["example.com:80", "localhost.example.com:80", "10.0.0.2:80", "0.0.0.0:80", "127.0.0.2:80", "localhost"] {
        assert!(loopback(n).is_err(), "{n}");
    }
}

/// Every way the program can fail to answer says what happened, then one
/// thing to check: closed at once, an answer that isn't HTTP, and nothing
/// listening.
#[test]
fn a_failure_to_answer_says_what_to_check() {
    const ASK: &str = "Is the program running, with its server on?";
    let (closes, _) = server("");
    let (garbles, _) = server("not http at all\r\n\r\n");
    let free = crate::test_ports::refused_port();
    for port in [closes, garbles, free] {
        let e = get(&format!("http://127.0.0.1:{port}"), "/models").expect_err("no answer");
        assert!(e.ends_with(ASK), "port {port}: {e}");
        assert!(e.contains(&format!("127.0.0.1:{port}")), "{e}");
    }
}
