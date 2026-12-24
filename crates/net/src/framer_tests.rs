use super::*;

fn framer() -> Framer {
    Framer::new(BodyLimits::default(), None)
}

/// The total alone: a window too long to matter.
fn total_only() -> Framer {
    Framer::new(BodyLimits { window: Duration::from_secs(24 * 3600), ..BodyLimits::default() }, None)
}

/// A framer for a device at `ip`: the front's, which tells the hub who
/// sent each request.
fn framer_for(ip: &str) -> Framer {
    Framer::new(BodyLimits::default(), Some(ip.parse().unwrap()))
}

/// `r` with the front's own `x-lsk-peer` line right after its request line.
fn with_peer(r: &[u8], ip: &str) -> Vec<u8> {
    let end = r.windows(2).position(|w| w == b"\r\n").unwrap() + 2;
    [&r[..end], format!("x-lsk-peer: {ip}\r\n").as_bytes(), &r[end..]].concat()
}

/// All of `data` fed at once: what's passed on, or the refusal.
fn feed_all(data: &[u8]) -> Result<Vec<u8>, Refusal> {
    framer().feed(data, Instant::now())
}

const PUSH: &[u8] = b"POST /v1/changes HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhello";
const CHUNKED: &[u8] = b"POST /v1/changes HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n5;x=1\r\nhello\r\n3\r\nabc\r\n0\r\n\r\n";
const GET: &[u8] = b"GET /v1/hello HTTP/1.1\r\nHost: x\r\n\r\n";

#[test]
fn a_request_passes_on_unchanged() {
    for r in [PUSH, CHUNKED, GET] {
        assert_eq!(feed_all(r).as_deref(), Ok(r), "{}", String::from_utf8_lossy(r));
    }
    let mut f = framer();
    assert_eq!(f.feed(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", Instant::now()).unwrap().len(), 52);
    assert!(f.between(), "an empty trailer ends the body");
}

/// Split at every byte boundary (and fed one byte at a time), each
/// request still comes out whole, in order, and the framer ends between
/// requests.
#[test]
fn a_request_split_anywhere_still_gets_through() {
    for r in [PUSH, CHUNKED, GET] {
        for cut in 0..=r.len() {
            let mut f = framer();
            let mut out = f.feed(&r[..cut], Instant::now()).unwrap();
            out.extend(f.feed(&r[cut..], Instant::now()).unwrap());
            assert_eq!(out, r, "cut at {cut}");
            assert!(f.between(), "cut at {cut}");
        }
        let mut f = framer();
        let out: Vec<u8> = r.iter().flat_map(|b| f.feed(&[*b], Instant::now()).unwrap()).collect();
        assert_eq!(out, r);
        assert!(f.between());
    }
}

/// Kept alive: after one request's body, the next begins at the very
/// next byte, also when both come in one write.
#[test]
fn two_requests_in_one_write() {
    let mut both = PUSH.to_vec();
    both.extend_from_slice(CHUNKED);
    both.extend_from_slice(GET);
    let mut f = framer();
    assert_eq!(f.feed(&both, Instant::now()).unwrap(), both);
    assert!(f.between());
    // A body's length is kept exactly: one byte more is the next head.
    let mut f = framer();
    let mut extra = PUSH.to_vec();
    extra.extend_from_slice(b"G");
    assert_eq!(f.feed(&extra, Instant::now()).unwrap(), PUSH);
    assert!(f.in_head(), "the G is the next request's");
}

#[test]
fn what_could_make_front_and_hub_disagree_is_refused() {
    let cases: &[(&str, &[u8])] = &[
        ("length and chunks", b"POST / HTTP/1.1\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n"),
        ("chunks and length", b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n"),
        ("two lengths", b"POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\n"),
        ("a signed length", b"POST / HTTP/1.1\r\nContent-Length: +5\r\n\r\n"),
        ("a length with a comma", b"POST / HTTP/1.1\r\nContent-Length: 5, 5\r\n\r\n"),
        ("an empty length", b"POST / HTTP/1.1\r\nContent-Length: \r\n\r\n"),
        ("a hex length", b"POST / HTTP/1.1\r\nContent-Length: 0x5\r\n\r\n"),
        ("gzip", b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n"),
        ("gzip, chunked", b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip, chunked\r\n\r\n"),
        ("chunked twice", b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n\r\n"),
        ("chunked with junk", b"POST / HTTP/1.1\r\nTransfer-Encoding: chunkedx\r\n\r\n"),
        ("a folded line", b"POST / HTTP/1.1\r\nHost: x\r\n Content-Length: 5\r\n\r\n"),
        ("a folded line, tab", b"POST / HTTP/1.1\r\nHost: x\r\n\tContent-Length: 5\r\n\r\n"),
        ("a lone LF", b"POST / HTTP/1.1\r\nHost: x\nContent-Length: 5\r\n\r\n"),
        ("a lone CR", b"POST / HTTP/1.1\r\nHost: x\rContent-Length: 5\r\n\r\n"),
        ("no colon", b"POST / HTTP/1.1\r\nContent-Length 5\r\n\r\n"),
        ("a space before the colon", b"POST / HTTP/1.1\r\nContent-Length : 5\r\n\r\n"),
        ("a tab before the colon", b"POST / HTTP/1.1\r\nTransfer-Encoding\t: chunked\r\n\r\n"),
        ("a control byte in a name", b"POST / HTTP/1.1\r\nX-A\x01b: 1\r\nContent-Length: 5\r\n\r\n"),
        ("an empty name", b"POST / HTTP/1.1\r\n: 1\r\nContent-Length: 5\r\n\r\n"),
        ("a space inside a name", b"POST / HTTP/1.1\r\nContent Length: 5\r\n\r\n"),
    ];
    for (what, head) in cases {
        assert!(feed_all(head).is_err(), "{what}");
    }
    // Nothing of a refused head is passed on, however it's split.
    let mut f = framer();
    let bad = cases[0].1;
    assert_eq!(f.feed(&bad[..bad.len() - 1], Instant::now()).unwrap(), b"");
    assert!(f.feed(&bad[bad.len() - 1..], Instant::now()).is_err());
}

/// The hub (tiny_http) reads no trailer: after the last chunk, only the
/// empty line. Any trailer field is refused, however it's split.
#[test]
fn a_trailer_field_is_refused() {
    let head = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n";
    for trailer in [&b"0\r\nX-T: 1\r\n\r\n"[..], b"0\r\nXGET: /v1/hello HTTP/1.1\r\nHost: x\r\n\r\n", b"0\r\n\n", b"0\r\nX"] {
        let mut f = framer();
        f.feed(head, Instant::now()).unwrap();
        assert!(f.feed(trailer, Instant::now()).is_err(), "{:?}", String::from_utf8_lossy(trailer));
        let mut f = framer();
        f.feed(head, Instant::now()).unwrap();
        let refused = trailer.iter().any(|b| f.feed(&[*b], Instant::now()).is_err());
        assert!(refused, "byte by byte: {:?}", String::from_utf8_lossy(trailer));
    }
}

#[test]
fn a_head_over_16_kib_is_refused() {
    let mut head = b"GET / HTTP/1.1\r\nX-Big: ".to_vec();
    head.resize(HEAD_MAX + 10, b'a');
    let mut f = framer();
    assert!(f.feed(&head, Instant::now()).is_err(), "with no end in sight");
    // Exactly at the limit, it's fine.
    let mut ok = b"GET / HTTP/1.1\r\nX-Big: ".to_vec();
    ok.resize(HEAD_MAX - 4, b'a');
    ok.extend_from_slice(b"\r\n\r\n");
    assert_eq!(feed_all(&ok).map(|o| o.len()), Ok(HEAD_MAX));
}

#[test]
fn a_bad_chunk_size_line_is_refused() {
    let head = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n";
    for (what, chunk) in [
        ("not hex", &b"5g\r\nhello\r\n0\r\n\r\n"[..]),
        ("empty", b"\r\nhello\r\n0\r\n\r\n"),
        ("signed", b"+5\r\nhello\r\n0\r\n\r\n"),
        ("too long", b"00000000000000005\r\nhello\r\n0\r\n\r\n"),
        ("a long extension", b"5;aaaaaaaaaaaaaaaaaaaa\r\nhello\r\n0\r\n\r\n"),
        ("a CR inside the line", b"5;\rb\r\nhello\r\n0\r\n\r\n"),
        ("a CR after the size", b"5\r\rhello\r\n0\r\n\r\n"),
        ("an LF inside the line", b"5;\nb\r\nhello\r\n0\r\n\r\n"),
        ("data longer than its size", b"3\r\nhello\r\n0\r\n\r\n"),
    ] {
        let mut f = framer();
        let passed = f.feed(head, Instant::now()).unwrap();
        assert_eq!(passed, head, "the head itself is fine");
        assert!(f.feed(chunk, Instant::now()).is_err(), "{what}");
    }
}

/// The body's time in all: from the end of its head, 30 s plus a second
/// per 64 KiB it says (no longer at most 10 minutes: a 200 MiB recording
/// over weak Wi-Fi took longer, and was cut every round); chunks get 30
/// s; none between requests.
#[test]
fn a_body_is_due_at_its_time() {
    let t = Instant::now();
    let mut f = total_only();
    assert_eq!(f.due(), None);
    f.feed(b"POST / HTTP/1.1\r\nContent-Length: 2097152\r\n\r\n", t).unwrap();
    assert_eq!(f.due(), Some(t + Duration::from_secs(30 + 32)));
    f.feed(&vec![0u8; 2 << 20], t).unwrap();
    assert_eq!(f.due(), None, "in, and nothing more due");
    // The longest any route takes (the door refuses more): 30 s plus its
    // seconds, under the 10 minutes, which no body the hub takes reaches.
    let longest = crate::MAX_ANNOUNCED_BODY;
    f.feed(format!("POST / HTTP/1.1\r\nContent-Length: {longest}\r\n\r\n").as_bytes(), t).unwrap();
    assert_eq!(f.due(), Some(t + Duration::from_secs(30 + longest / (64 << 10))));
    let mut f = framer();
    assert!(f.feed(format!("POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n", longest + 1).as_bytes(), t).is_err(), "longer: refused at the door");
    let mut f = total_only();
    f.feed(b"POST / HTTP/1.1\r\nContent-Length: 124000000\r\n\r\n", t).unwrap();
    assert_eq!(f.due(), Some(t + Duration::from_secs(30 + 124000000 / (64 << 10))));
    // The longest body any route takes has its time at that rate.
    assert_eq!(BodyLimits::default().max, Duration::from_secs(30 + crate::MAX_ANNOUNCED_BODY / (64 << 10)));
    let mut f = total_only();
    f.feed(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n", t).unwrap();
    assert_eq!(f.due(), Some(t + Duration::from_secs(30)));
    let mut f = framer();
    f.feed(GET, t).unwrap();
    assert_eq!(f.due(), None, "a GET has no body");
}

/// The hub learns who sent a request only from the front: an
/// `x-lsk-peer` line a device sends is refused, in any case, twice, or
/// folded, however it's split, and nothing of its head is passed on.
#[test]
fn a_devices_own_peer_line_is_refused_however_its_split() {
    let forged: &[&[u8]] = &[
        b"GET /v1/hello HTTP/1.1\r\nx-lsk-peer: 10.0.0.9\r\n\r\n",
        b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-LSK-PEER: 10.0.0.9\r\n\r\n",
        b"GET /v1/hello HTTP/1.1\r\nX-Lsk-Peer: 10.0.0.9\r\nx-lsk-peer: 10.0.0.9\r\n\r\n",
        b"GET /v1/hello HTTP/1.1\r\nx-lsk-peer:\r\n\r\n",
        b"GET /v1/hello HTTP/1.1\r\nHost: x\r\n x-lsk-peer: 10.0.0.9\r\n\r\n",
        b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-Other: 1\r\n\tx-lsk-peer: 10.0.0.9\r\n\r\n",
        b"POST /v1/changes HTTP/1.1\r\nContent-Length: 2\r\nx-lsk-PEER: ::1\r\n\r\n{}",
    ];
    for r in forged {
        let what = String::from_utf8_lossy(r);
        for f in [framer(), framer_for("192.168.1.20")] {
            let mut f = f;
            assert!(f.feed(r, Instant::now()).is_err(), "{what}");
        }
        for cut in 0..=r.len() {
            let mut f = framer_for("192.168.1.20");
            let first = f.feed(&r[..cut], Instant::now());
            let second = first.as_ref().ok().map(|_| f.feed(&r[cut..], Instant::now()));
            let passed: Vec<u8> = first.iter().chain(second.iter().flatten()).flatten().copied().collect();
            assert!(first.is_err() || second.is_some_and(|s| s.is_err()), "cut at {cut}: {what}");
            assert!(passed.is_empty(), "cut at {cut}: {what}: nothing passed on");
        }
        let mut f = framer_for("192.168.1.20");
        assert!(r.iter().any(|b| f.feed(&[*b], Instant::now()).is_err()), "byte by byte: {what}");
    }
    // A forged one behind a fine request, in the same write: the first
    // goes on (with the real peer), the second is refused.
    let mut f = framer_for("192.168.1.20");
    let mut both = GET.to_vec();
    both.extend_from_slice(forged[0]);
    assert!(f.feed(&both, Instant::now()).is_err());
    let mut f = framer_for("192.168.1.20");
    assert_eq!(f.feed(GET, Instant::now()).unwrap(), with_peer(GET, "192.168.1.20"));
    assert!(f.feed(forged[0], Instant::now()).is_err());
}

/// The front's own line: once, right after the request line, the real
/// peer, for every request on the connection, however it's split. The
/// rest passes on unchanged.
#[test]
fn the_peer_line_is_the_real_peer_once_however_its_split() {
    for ip in ["192.168.1.20", "fe80::1", "::ffff:10.0.0.7"] {
        let want = if ip == "::ffff:10.0.0.7" { "10.0.0.7" } else { ip };
        for r in [PUSH, CHUNKED, GET] {
            let expect = with_peer(r, want);
            for cut in 0..=r.len() {
                let mut f = framer_for(ip);
                let mut out = f.feed(&r[..cut], Instant::now()).unwrap();
                out.extend(f.feed(&r[cut..], Instant::now()).unwrap());
                assert_eq!(out, expect, "{ip}, cut at {cut}");
                assert!(f.between());
            }
            let mut f = framer_for(ip);
            let out: Vec<u8> = r.iter().flat_map(|b| f.feed(&[*b], Instant::now()).unwrap()).collect();
            assert_eq!(out, expect, "{ip}, byte by byte");
        }
        let mut f = framer_for(ip);
        let all = [PUSH, CHUNKED, GET].concat();
        let expect = [with_peer(PUSH, want), with_peer(CHUNKED, want), with_peer(GET, want)].concat();
        assert_eq!(f.feed(&all, Instant::now()).unwrap(), expect, "{ip}: each request on the connection");
        let text = String::from_utf8(expect).unwrap();
        assert_eq!(text.matches("x-lsk-peer").count(), 3);
    }
    // No peer known: nothing added, and the head stays a request.
    assert_eq!(feed_all(GET).as_deref(), Ok(GET));
    assert!(feed_all(b"\r\n\r\n").is_err(), "no request line to put it after");
}

const RECORDING_HEAD: &[u8] = b"PUT /v1/assets/a.m4a HTTP/1.1\r\nContent-Length: 209715200\r\n\r\n";

/// A body that brings nothing for a window (30 s) is due then: not at its
/// total (some 54 minutes for 200 MiB).
#[test]
fn a_body_that_stalls_is_due_after_one_window() {
    let t = Instant::now();
    let mut f = framer();
    f.feed(RECORDING_HEAD, t).unwrap();
    assert_eq!(f.due(), Some(t + Duration::from_secs(30)));
    // Less than 64 KiB in the window: the window doesn't move.
    f.feed(&[0u8; 1000], t + Duration::from_secs(20)).unwrap();
    assert_eq!(f.due(), Some(t + Duration::from_secs(30)));
}

/// Just over the rate, window after window: never due before its total.
#[test]
fn a_body_trickling_just_over_the_rate_goes_on() {
    let t = Instant::now();
    let mut f = framer();
    f.feed(RECORDING_HEAD, t).unwrap();
    let part = vec![0u8; 64 << 10];
    for i in 1..=40u64 {
        let now = t + Duration::from_secs(29 * i);
        assert!(f.due().unwrap() > now, "due before window {i}");
        f.feed(&part, now).unwrap();
        assert_eq!(f.due(), Some(now + Duration::from_secs(30)), "window {i}");
    }
}

/// A 200 MiB recording at some 200 KB/s (17 minutes) is never cut: the
/// old total of 10 minutes cut it every round.
#[test]
fn a_long_recording_over_slow_wifi_is_not_cut() {
    let t = Instant::now();
    let mut f = framer();
    f.feed(RECORDING_HEAD, t).unwrap();
    let part = vec![0u8; 200 << 10];
    let mut sent = 0u64;
    let mut s = 0u64;
    while sent < 200 << 20 {
        s += 1;
        let now = t + Duration::from_secs(s);
        assert!(f.due().is_some_and(|d| d > now), "cut at {s} s, {sent} bytes in");
        let n = part.len().min((200 << 20) - sent as usize);
        f.feed(&part[..n], now).unwrap();
        sent += n as u64;
    }
    assert!(s > 600, "{s} s");
    assert_eq!(f.due(), None, "all in");
}

/// Fast, then nothing: due one window after the last of it, not at the
/// total.
#[test]
fn a_body_that_starts_fast_then_stalls_is_due_after_one_window() {
    let t = Instant::now();
    let mut f = framer();
    f.feed(RECORDING_HEAD, t).unwrap();
    let part = vec![0u8; 1 << 20];
    for i in 0..50 {
        f.feed(&part, t + Duration::from_millis(20 * i)).unwrap();
    }
    let last = t + Duration::from_millis(20 * 49);
    assert_eq!(f.due(), Some(last + Duration::from_secs(30)));
}
