use super::*;

const NOW: u64 = 1_800_000_000;
const HUB: &str = "01939a7e-5c2b-7f00-8a1d-3c4e5f607182";

fn good() -> PairLink {
    PairLink {
        hub_id: HUB.into(),
        name: "Studio MacBook Air".into(),
        host: "192.168.1.20".into(),
        port: 52_001,
        secret: [0x5a; 16],
        pin: Pin([0x3f; 32]),
        expires: NOW + 300,
    }
}

fn parse(s: &str) -> Result<PairLink, LinkError> {
    PairLink::parse(s, NOW)
}

/// `good()`'s link with field `k` set to `v` (or removed, when `v` is None).
fn with(k: &str, v: Option<&str>) -> String {
    let link = good().to_link();
    let (head, query) = link.split_once('?').unwrap();
    let mut parts: Vec<String> = query.split('&').filter(|p| !p.starts_with(&format!("{k}="))).map(String::from).collect();
    if let Some(v) = v {
        parts.push(format!("{k}={v}"));
    }
    format!("{head}?{}", parts.join("&"))
}

#[test]
fn a_link_reads_back_as_made() {
    let l = good();
    let text = l.to_link();
    assert!(text.starts_with("robora://pair?v=1&"), "{text}");
    assert!(text.len() < 220, "small enough for a small QR: {} {text}", text.len());
    assert_eq!(parse(&text), Ok(l.clone()));
    // Any case of the scheme, and the fields in any order.
    let upper = text.replacen("robora://", "ROBORA://", 1);
    assert_eq!(parse(&upper), Ok(l.clone()));
    let (head, query) = text.split_once('?').unwrap();
    let mut parts: Vec<&str> = query.split('&').collect();
    parts.reverse();
    assert_eq!(parse(&format!("{head}?{}", parts.join("&"))), Ok(l));
}

#[test]
fn anything_but_a_robora_pairing_link_is_not_ours() {
    for s in [
        "",
        "https://example.com/?v=1",
        "http://192.168.1.20:52001/v1/pair",
        "robora://pack/0123456789abcdef",
        "roboraa://pair?v=1",
        "otherapp://pair?v=1&h=x",
        "just some text in a QR code",
        "WIFI:S:home;T:WPA;P:secret;;",
    ] {
        assert_eq!(parse(s), Err(LinkError::NotOurs), "{s:?}");
    }
}

#[test]
fn a_newer_version_asks_for_an_update() {
    for v in ["2", "10"] {
        assert_eq!(parse(&with("v", Some(v))), Err(LinkError::Newer), "v={v}");
    }
    for v in ["0", "01", "1.0", "", "x", "99999999999999999999"] {
        assert!(matches!(parse(&with("v", Some(v))), Err(LinkError::Bad("v"))), "v={v:?}");
    }
}

#[test]
fn each_field_is_checked() {
    let bad = |k: &'static str, v: Option<&str>| {
        let r = parse(&with(k, v));
        assert_eq!(r, Err(LinkError::Bad(k)), "{k}={v:?}");
    };
    for k in ["h", "n", "a", "s", "f", "e"] {
        bad(k, None);
    }
    // The hub id: a UUID, exactly.
    for v in ["", "hub-tls", "01939a7e5c2b7f008a1d3c4e5f607182", "01939a7e-5c2b-7f00-8a1d-3c4e5f60718", "01939a7e-5c2b-7f00-8a1d-3c4e5f60718g", "01939a7e-5c2b-7f00-8a1d-3c4e5f6071822"] {
        bad("h", Some(v));
    }
    // The name: 1 to 63 bytes once decoded, no control characters.
    for v in ["", &"x".repeat(64), &"%C3%A9".repeat(32), "Mac%0Abook", "Mac%00", "Mac%E2%80%AE", "%FF%FE"] {
        bad("n", Some(v));
    }
    // The address: host:port on this machine or the local network only.
    for v in ["", "192.168.1.20", "192.168.1.20:0", "192.168.1.20:65536", "8.8.8.8:52001", "example.com:443", "https://192.168.1.20:52001", "user@192.168.1.20:52001", "192.168.1.20:52001/x", "192.168.1.20:52001%23x", "[2001:4860::8888]:52001", "mac.local:+80"] {
        bad("a", Some(v));
    }
    // The secret: 22 characters of base64url (128 bits), one spelling.
    for v in ["", &"A".repeat(21), &"A".repeat(23), &format!("{}=", "A".repeat(21)), &format!("+{}", "A".repeat(21)), &format!("{}B", "A".repeat(21))] {
        bad("s", Some(v));
    }
    // The fingerprint: 43 characters of base64url (SHA-256), one spelling.
    for v in ["", &"A".repeat(42), &"A".repeat(44), &format!("{}/", "A".repeat(42)), &format!("{}B", "A".repeat(42))] {
        bad("f", Some(v));
    }
    // The expiry: unix seconds, 1 to 10 digits, not far ahead of now.
    for v in ["", "x", "-5", "+5", "17000000000", &(NOW + 11 * 60).to_string(), "1.5"] {
        bad("e", Some(v));
    }
}

#[test]
fn the_link_itself_is_checked() {
    let link = good().to_link();
    let not = |s: String, why: &str| assert!(parse(&s).is_err(), "{why}: {s}");
    not(format!("{link}&v=1"), "a field twice");
    not(format!("{link}&h={HUB}"), "a field twice");
    not(format!("{link}&x=1"), "an unknown field");
    not(format!("{link}#frag"), "a fragment");
    not(link.replacen("robora://pair?", "robora://pair/x?", 1), "a path");
    not(link.replacen("robora://pair?", "robora://user@pair?", 1), "a user part");
    not(link.replacen("robora://pair?", "robora://pair:8080?", 1), "a port on the host");
    not(link.replacen("robora://pair?", "robora://pairs?", 1), "another host");
    not(link.replacen("?", "", 1), "no fields");
    not(format!("{link}&{}", "n=x".repeat(200)), "over 512 bytes");
    assert_eq!(parse(&format!("{link}{}", " ".repeat(600))), Err(LinkError::NotOurs), "over 512 bytes is refused before reading");
}

#[test]
fn an_expired_link_says_so_with_a_minute_of_slack() {
    let mut l = good();
    l.expires = NOW - 30;
    assert!(parse(&l.to_link()).is_ok(), "within the slack: the Mac decides");
    l.expires = NOW - 61;
    assert_eq!(parse(&l.to_link()), Err(LinkError::Expired));
    l.expires = NOW + 10 * 60;
    assert!(parse(&l.to_link()).is_ok(), "a Mac clock a little ahead");
}

#[test]
fn ipv6_and_bonjour_names_on_the_local_network_are_addresses() {
    for (a, host, port) in [("[fe80::1]:52001", "[fe80::1]", 52_001), ("macbook.local:52001", "macbook.local", 52_001), ("10.0.0.7:1", "10.0.0.7", 1), ("127.0.0.1:9", "127.0.0.1", 9)] {
        let l = parse(&with("a", Some(a))).unwrap_or_else(|e| panic!("{a}: {e:?}"));
        assert_eq!((l.host.as_str(), l.port), (host, port), "{a}");
    }
}

/// The approved words (ui-researcher-ios, 2026-12-20): two short
/// sentences, and "try again", since a pasted link meets them too.
#[test]
fn the_errors_say_what_to_do() {
    assert_eq!(LinkError::NotOurs.to_string(), "This isn't a Robora pairing code.");
    assert_eq!(LinkError::Newer.to_string(), "This pairing code is from a newer version. Update Robora on this device.");
    assert_eq!(LinkError::Bad("s").to_string(), "This pairing code can't be read. Show a new code on your Mac, then try again.");
    assert_eq!(LinkError::Expired.to_string(), "This code has expired. Show a new code on your Mac, then try again.");
}

#[test]
fn the_secret_isnt_in_debug_output() {
    let l = good();
    let shown = format!("{l:?}");
    assert!(!shown.contains(&secret_text(&l.secret)), "{shown}");
    assert!(!shown.contains("90, 90"), "{shown}");
}
