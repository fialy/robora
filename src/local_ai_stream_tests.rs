use super::*;
use serde_json::json;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

// ---- the parser, over bytes in memory ----

/// Gives its bytes `n` at a time, so every boundary falls inside a read.
struct Dribble {
    data: Vec<u8>,
    at: usize,
    n: usize,
}

impl Read for Dribble {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.n.min(buf.len()).min(self.data.len() - self.at);
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// The status and the body as text, or the words it ended with.
fn parse(r: impl Read) -> Result<(u16, String), String> {
    let mut r = BufReader::new(r);
    let head = read_head(&mut r).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    Body::new(r, head.framing).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok((head.status, String::from_utf8_lossy(&out).into_owned()))
}

fn parse_bytes(b: &[u8]) -> Result<(u16, String), String> {
    parse(Cursor::new(b.to_vec()))
}

const CHUNKED: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
const UNTIL_CLOSE: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";

fn chunk(data: &[u8]) -> Vec<u8> {
    let mut v = format!("{:x}\r\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend_from_slice(b"\r\n");
    v
}

#[test]
fn a_chunked_body_is_read_whole() {
    let mut b = CHUNKED.as_bytes().to_vec();
    b.extend(chunk(b"data: one\n\n"));
    b.extend(chunk("data: caf\u{e9}\n\n".as_bytes()));
    b.extend_from_slice(b"0\r\nX-Trailer: y\r\n\r\n");
    assert_eq!(parse_bytes(&b), Ok((200, "data: one\n\ndata: caf\u{e9}\n\n".into())));
    // One byte at a time: every chunk, size line and letter split across reads.
    assert_eq!(parse(Dribble { data: b.clone(), at: 0, n: 1 }), Ok((200, "data: one\n\ndata: caf\u{e9}\n\n".into())));
    // A size with an extension.
    let mut b = CHUNKED.as_bytes().to_vec();
    b.extend_from_slice(b"3;name=x\r\nabc\r\n0\r\n\r\n");
    assert_eq!(parse_bytes(&b), Ok((200, "abc".into())));
}

#[test]
fn a_bad_chunk_is_refused_in_plain_words() {
    let not_ai = "That address didn\u{2019}t answer like an AI program.";
    let too_long = "The program\u{2019}s answer is too long.";
    let broke = "The program\u{2019}s answer broke off.";
    for (rest, words) in [
        (&b"zz\r\nabc\r\n0\r\n\r\n"[..], not_ai),
        (b"\r\nabc\r\n", not_ai),
        (b"-3\r\nabc\r\n", not_ai),
        (b"fffffffffffffffff\r\nabc", not_ai),
        (b"ffffffffffffffff\r\nabc", too_long),
        (b"1000001\r\nabc", too_long),
        (b"3\nabc\r\n0\r\n\r\n", not_ai),
        (b"3\r\nabcX\r\n0\r\n\r\n", not_ai),
        (b"3\r\nabc0\r\n\r\n", not_ai),
        // Two bytes swallowed would leave a good next chunk.
        (b"3\r\nabcXY3\r\ndef\r\n0\r\n\r\n", not_ai),
        (b"3\r\nab", broke),
        (b"3\r\nabc", broke),
    ] {
        let mut b = CHUNKED.as_bytes().to_vec();
        b.extend_from_slice(rest);
        let e = parse_bytes(&b).expect_err(&String::from_utf8_lossy(rest));
        assert_eq!(e, words, "{}", String::from_utf8_lossy(rest));
    }
    // A size line with no end is cut off, not read forever.
    let mut b = CHUNKED.as_bytes().to_vec();
    b.extend(std::iter::repeat_n(b'0', 100_000));
    assert_eq!(parse_bytes(&b).unwrap_err(), not_ai);
}

#[test]
fn a_body_until_close_and_a_body_with_a_length() {
    let mut b = UNTIL_CLOSE.as_bytes().to_vec();
    b.extend_from_slice(b"data: a\n\ndata: b\n\n");
    assert_eq!(parse_bytes(&b), Ok((200, "data: a\n\ndata: b\n\n".into())));
    // Only the length is read; what comes after isn't the body.
    let b = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloEXTRA".to_vec();
    assert_eq!(parse_bytes(&b), Ok((200, "hello".into())));
    let b = b"HTTP/1.1 200 OK\r\ncontent-length:   0\r\n\r\nEXTRA".to_vec();
    assert_eq!(parse_bytes(&b), Ok((200, "".into())));
    // Shorter than it said: broken off.
    let b = b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nhello".to_vec();
    assert_eq!(parse_bytes(&b).unwrap_err(), "The program\u{2019}s answer broke off.");
    let b = b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999\r\n\r\nhello".to_vec();
    assert_eq!(parse_bytes(&b).unwrap_err(), "The program\u{2019}s answer is too long.");
    let b = b"HTTP/1.1 200 OK\r\nContent-Length: 5x\r\n\r\nhello".to_vec();
    assert_eq!(parse_bytes(&b).unwrap_err(), "That address didn\u{2019}t answer like an AI program.");
}

#[test]
fn a_long_line_or_a_long_answer_stops() {
    let words = |r: Result<(), LineError>| match r {
        Err(LineError::Words(w)) => w,
        Err(LineError::Read(e)) => panic!("{e}"),
        Ok(()) => panic!("it went on"),
    };
    let mut long = vec![b'a'; MAX_LINE + 5];
    long.push(b'\n');
    let mut seen = 0;
    let got = lines(Cursor::new(long), |_| {
        seen += 1;
        Ok(())
    });
    assert_eq!(words(got), "A line of the program\u{2019}s answer is too long.");
    assert_eq!(seen, 0, "nothing of it is passed on");
    let mut line = vec![b'a'; MAX_LINE - 1];
    line.push(b'\n');
    let many = line.repeat(MAX_ANSWER / MAX_LINE + 1);
    let mut seen = 0;
    let got = lines(Cursor::new(many), |_| {
        seen += 1;
        Ok(())
    });
    assert_eq!(words(got), "The program\u{2019}s answer is too long.");
    assert_eq!(seen, MAX_ANSWER / MAX_LINE);
}

#[test]
fn informational_answers_are_skipped() {
    let b = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec();
    assert_eq!(parse_bytes(&b), Ok((200, "ok".into())));
    let b = b"HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\nno".to_vec();
    assert_eq!(parse_bytes(&b), Ok((404, "no".into())));
}

#[test]
fn a_head_that_isnt_http_or_is_too_big_is_refused() {
    let not_ai = "That address didn\u{2019}t answer like an AI program.";
    let too_many = "The program\u{2019}s answer has too many headers.";
    for (b, words) in [
        (b"SSH-2.0-OpenSSH\r\n\r\n".to_vec(), not_ai),
        (b"HTTP/2 200\r\n\r\n".to_vec(), not_ai),
        (b"HTTP/1.1 20 OK\r\n\r\n".to_vec(), not_ai),
        (b"HTTP/1.1 700 What\r\n\r\n".to_vec(), not_ai),
        (b"HTTP/1.1 200 OK\r\nno colon here\r\n\r\n".to_vec(), not_ai),
        (b"HTTP/1.1 200 OK\r\nX: y".to_vec(), "The program\u{2019}s answer broke off."),
        (b"".to_vec(), "The program\u{2019}s answer broke off."),
    ] {
        assert_eq!(parse_bytes(&b).unwrap_err(), words, "{}", String::from_utf8_lossy(&b));
    }
    // 100 lines in all is the most: the status line, 98 headers, the end.
    let mut ok = b"HTTP/1.1 200 OK\r\n".to_vec();
    for i in 0..98 {
        ok.extend(format!("X-{i}: y\r\n").into_bytes());
    }
    ok.extend_from_slice(b"Content-Length: 0\r\n\r\n");
    assert_eq!(parse_bytes(&ok).unwrap_err(), too_many, "99 headers and the end are 101 lines");
    let mut ok = b"HTTP/1.1 200 OK\r\n".to_vec();
    for i in 0..97 {
        ok.extend(format!("X-{i}: y\r\n").into_bytes());
    }
    ok.extend_from_slice(b"Content-Length: 0\r\n\r\n");
    assert_eq!(parse_bytes(&ok), Ok((200, "".into())));
    // 16 KB of headers is the most, also on one line, also with 1xx before.
    let mut big = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
    big.extend(std::iter::repeat_n(b'a', MAX_HEAD));
    big.extend_from_slice(b"\r\n\r\n");
    assert_eq!(parse_bytes(&big).unwrap_err(), too_many);
    let mut many = Vec::new();
    for _ in 0..2000 {
        many.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    assert_eq!(parse_bytes(&many).unwrap_err(), too_many, "endless 1xx answers stop");
}

/// A fixed-seed source of made-up numbers.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Gives its bytes in made-up sizes.
struct Jitter {
    data: Vec<u8>,
    at: usize,
    rng: Rng,
}

impl Read for Jitter {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (1 + self.rng.below(40)).min(buf.len()).min(self.data.len() - self.at);
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[test]
fn made_up_answers_never_panic_or_pass_a_cap() {
    let pieces: &[&[u8]] = &[
        b"HTTP/1.1 200 OK\r\n",
        b"HTTP/1.1 100 Continue\r\n",
        b"HTTP/1.1 302 Found\r\n",
        b"Transfer-Encoding: chunked\r\n",
        b"Content-Length: 12\r\n",
        b"Content-Length: 99999999999999999999\r\n",
        b"\r\n",
        b"5\r\n",
        b"ffffffffffffffff\r\n",
        b"0\r\n",
        b"hello",
        b"data: [DONE]\n",
        b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n",
        b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"n\",\"arguments\":\"{\"}}]}}]}\n",
        b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":18446744073709551615,\"function\":{\"arguments\":\"}\"}}]}}]}\n",
        b"data: {\"error\":{\"message\":\"context length exceeded\"}}\n",
        b"data: {\"choices\":[]}\n",
        b"data: {\"choices\":null}\n",
        b"data:",
        b"\xc3",
        b"\xff\xfe",
        b"\n",
        b":",
    ];
    let mut rng = Rng(0x5eed_1234_abcd_0042);
    let mut reached_body = 0;
    for _ in 0..4000 {
        let mut data = Vec::new();
        // Mostly a head that parses, so the body's rules are tried too.
        if rng.below(10) < 7 {
            data.extend_from_slice(pieces[0]);
            for _ in 0..rng.below(3) {
                data.extend_from_slice(pieces[3 + rng.below(3)]);
            }
            data.extend_from_slice(b"\r\n");
        }
        for _ in 0..rng.below(40) {
            if rng.below(10) < 3 {
                for _ in 0..rng.below(20) {
                    data.push(rng.next() as u8);
                }
            } else {
                data.extend_from_slice(pieces[rng.below(pieces.len())]);
            }
        }
        let seed = rng.next() | 1;
        let mut r = BufReader::new(Jitter { data, at: 0, rng: Rng(seed) });
        let Ok(head) = read_head(&mut r) else { continue };
        reached_body += 1;
        let mut answer = Assembler::default();
        let mut total = 0usize;
        let _ = lines(Body::new(r, head.framing), |line| {
            assert!(line.len() <= MAX_LINE);
            total += line.len() + 1;
            assert!(total <= MAX_ANSWER);
            let _ = answer.line(line);
            Ok(())
        });
        assert!(answer.text.len() <= MAX_ANSWER);
        if let Ok(calls) = answer.calls() {
            assert!(calls.len() <= MAX_CALLS);
            assert!(calls.iter().all(|c| c.raw.len() <= MAX_LINE));
        }
    }
    assert!(reached_body > 1000, "most of them reach the body: {reached_body}");
}

// ---- putting the answer together ----

fn text(t: &str) -> String {
    format!("data: {}", json!({"choices": [{"delta": {"content": t}}]}))
}

fn call(index: u64, id: Option<&str>, name: Option<&str>, args: &str) -> String {
    let mut f = json!({ "arguments": args });
    if let Some(n) = name {
        f["name"] = json!(n);
    }
    let mut c = json!({ "index": index, "function": f });
    if let Some(i) = id {
        c["id"] = json!(i);
    }
    format!("data: {}", json!({"choices": [{"delta": {"tool_calls": [c]}}]}))
}

fn assemble(lines: &[String]) -> (Assembler, Result<(), String>) {
    let mut a = Assembler::default();
    for l in lines {
        if let Err(e) = a.line(l) {
            return (a, Err(e));
        }
    }
    (a, Ok(()))
}

#[test]
fn two_tool_calls_in_mixed_pieces_are_put_together_by_index() {
    let (a, ok) = assemble(&[
        call(0, Some("call_a"), Some("search"), ""),
        call(1, Some("call_b"), Some("read_note"), "{\"slug\""),
        call(0, None, None, "{\"query\":"),
        call(1, None, None, ":\"x1\"}"),
        call(0, None, None, "\"caf\u{e9}\"}"),
        "data: [DONE]".into(),
    ]);
    ok.unwrap();
    assert!(a.done);
    let calls = a.calls().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].id.as_str(), calls[0].name.as_str()), ("call_a", "search"));
    assert_eq!(calls[0].args, Ok(json!({"query": "caf\u{e9}"})));
    assert_eq!((calls[1].id.as_str(), calls[1].name.as_str()), ("call_b", "read_note"));
    assert_eq!(calls[1].args, Ok(json!({"slug": "x1"})));
    // No arguments at all are none.
    let (a, _) = assemble(&[call(0, Some("c"), Some("list_notes"), "")]);
    assert_eq!(a.calls().unwrap()[0].args, Ok(json!({})));
}

#[test]
fn reasoning_is_neither_shown_nor_kept() {
    let mut a = Assembler::default();
    let thinking = format!("data: {}", json!({"choices": [{"delta": {"reasoning_content": "SECRET THOUGHT"}}]}));
    assert_eq!(a.line(&thinking), Ok(None));
    assert_eq!(a.line(&text("Hi")), Ok(Some("Hi".into())));
    assert_eq!(a.text, "Hi");
    assert!(!format!("{a:?}").contains("SECRET"));
}

#[test]
fn bad_tool_calls_end_the_turn_or_go_back_to_the_model() {
    // Arguments that aren't a JSON object: the model is told, it isn't run.
    for args in ["{\"query\":", "[1,2]", "\"x\"", "nonsense"] {
        let (a, _) = assemble(&[call(0, Some("c"), Some("search"), args)]);
        let calls = a.calls().unwrap();
        assert!(calls[0].args.as_ref().is_err_and(|e| e.contains("search") && e.contains("JSON")), "{args}: {:?}", calls[0].args);
    }
    // No id, no name, no index, two calls with one index: the turn ends.
    let (a, ok) = assemble(&[call(0, None, Some("search"), "{}")]);
    ok.unwrap();
    assert!(a.calls().unwrap_err().contains("without its name or id"));
    let (a, _) = assemble(&[call(0, Some("c"), None, "{}")]);
    assert!(a.calls().unwrap_err().contains("without its name or id"));
    let no_index = format!("data: {}", json!({"choices": [{"delta": {"tool_calls": [{"id": "c", "function": {"name": "search"}}]}}]}));
    assert!(assemble(&[no_index]).1.unwrap_err().contains("without its number"));
    let (_, e) = assemble(&[call(0, Some("a"), Some("search"), ""), call(0, Some("b"), Some("search"), "")]);
    assert!(e.unwrap_err().contains("two tool calls with one number"));
    let (_, e) = assemble(&[call(0, Some("a"), Some("search"), ""), call(0, None, Some("read_note"), "")]);
    assert!(e.unwrap_err().contains("two tool calls with one number"));
    // Too many, or too long.
    let many: Vec<String> = (0..=MAX_CALLS as u64).map(|i| call(i, Some("c"), Some("n"), "{}")).collect();
    assert!(assemble(&many).1.unwrap_err().contains("too many tools"));
    let long = "x".repeat(MAX_LINE / 2 + 10);
    let (_, e) = assemble(&[call(0, Some("c"), Some("n"), &long), call(0, None, None, &long), call(0, None, None, &long)]);
    assert!(e.unwrap_err().contains("too long"));
    // A line that isn't JSON, or an error in the stream.
    assert_eq!(Assembler::default().line("data: {nope"), Err("The program\u{2019}s answer couldn\u{2019}t be read.".into()));
    let err = format!("data: {}", json!({"error": {"message": "the request exceeds the available context size"}}));
    assert!(Assembler::default().line(&err).unwrap_err().contains("longer than this model takes"));
    // Lines that aren't data are passed over.
    let mut a = Assembler::default();
    for l in [": keep-alive", "event: message", "", "data:", "data: {\"choices\":[]}", "data: {}"] {
        assert_eq!(a.line(l), Ok(None), "{l}");
    }
}

#[test]
fn the_programs_errors_in_plain_words() {
    assert_eq!(error_words(401, ""), "This program asks for a key. Robora can\u{2019}t use one yet.");
    assert_eq!(error_words(403, "{\"error\":\"x\"}"), "This program asks for a key. Robora can\u{2019}t use one yet.");
    for said in [
        r#"{"error":{"message":"This model's maximum context length is 4096 tokens"}}"#,
        r#"{"error":"the request exceeds the available context size, try increasing it"}"#,
        r#"{"error":{"message":"Trying to keep the first 9000 tokens when context the overflows"}}"#,
    ] {
        assert!(error_words(400, said).contains("Nothing was cut"), "{said}");
    }
    for said in [r#"{"error":{"message":"No models loaded. Please load a model."}}"#, r#"{"error":"model not loaded"}"#] {
        assert_eq!(error_words(400, said), "No model is loaded in the program. Load one there, then send your message again.", "{said}");
    }
    assert_eq!(error_words(500, ""), "The program answered with an error (500).");
    assert_eq!(error_words(500, "<html>oops</html>"), "The program answered with an error (500).");
    assert_eq!(error_words(500, r#"{"message":"out of memory"}"#), "The program answered with an error (500): out of memory");
    assert!(error_words(500, &format!(r#"{{"error":"{}"}}"#, "y".repeat(5000))).len() < 300, "a long message is shortened");
}

// ---- over a socket, with a fake program on 127.0.0.1 ----

enum Step {
    Send(Vec<u8>),
    Wait(u64),
    /// Send nothing more, and note when the app closes the connection.
    Hold,
}

use Step::{Hold, Send, Wait};

struct Seen {
    request: String,
    body: Value,
    closed_at: Option<Instant>,
}

/// A fake program: one script for each connection, in turn.
fn serve(scripts: Vec<Vec<Step>>) -> (String, mpsc::Receiver<Seen>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for script in scripts {
            let Ok((mut s, _)) = l.accept() else { return };
            let mut got = Vec::new();
            let mut buf = [0u8; 8192];
            let head_end = loop {
                if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break got.len(),
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            };
            let head = String::from_utf8_lossy(&got[..head_end]).to_string();
            let len: usize = head
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                .unwrap_or(0);
            while got.len() < head_end + len {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
            let body = serde_json::from_slice(&got[head_end..]).unwrap_or(Value::Null);
            let mut closed_at = None;
            for step in script {
                match step {
                    Send(b) => {
                        let _ = s.write_all(&b);
                        let _ = s.flush();
                    }
                    Wait(ms) => std::thread::sleep(Duration::from_millis(ms)),
                    Hold => {
                        s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
                        loop {
                            match s.read(&mut buf) {
                                Ok(0) => {
                                    closed_at = Some(Instant::now());
                                    break;
                                }
                                Ok(_) => {}
                                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {
                                    closed_at = Some(Instant::now());
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                    }
                }
            }
            let _ = tx.send(Seen { request: head, body, closed_at });
        }
    });
    (base, rx)
}

fn sse(lines: &[String]) -> Vec<u8> {
    let mut b = UNTIL_CLOSE.as_bytes().to_vec();
    for l in lines {
        b.extend(format!("{l}\n\n").into_bytes());
    }
    b.extend_from_slice(b"data: [DONE]\n\n");
    b
}

fn offered() -> Vec<Value> {
    tools_from(vec![json!({"name": "search", "description": "Search.", "inputSchema": {"type": "object"}})])
}

fn fast() -> Limits {
    Limits { first_word: Duration::from_secs(20), between_words: Duration::from_secs(20) }
}

struct Turn {
    events: Vec<LocalEvent>,
    ran: Vec<(String, Value)>,
}

fn turn_with(base: &str, history: &mut Vec<Value>, dispatch: impl Fn(&str, &Value) -> Result<String, String>) -> Vec<LocalEvent> {
    let (tx, rx) = async_channel::unbounded();
    let tools = offered();
    run_turn("What do my notes say?", Asking { base, model: "qwen-local", tools: &tools, limits: fast() }, history, dispatch, &tx);
    drop(tx);
    let mut events = Vec::new();
    while let Ok(e) = rx.try_recv() {
        events.push(e);
    }
    events
}

fn turn(base: &str) -> Turn {
    let ran = std::cell::RefCell::new(Vec::new());
    let events = turn_with(base, &mut Vec::new(), |name, args| {
        ran.borrow_mut().push((name.to_string(), args.clone()));
        if name == "search" { Ok(format!("found for {}", args["query"])) } else { Err(format!("Error: unknown tool {name}")) }
    });
    Turn { events, ran: ran.into_inner() }
}

fn texts(events: &[LocalEvent]) -> String {
    events.iter().filter_map(|e| if let LocalEvent::Text(t) = e { Some(t.as_str()) } else { None }).collect()
}

fn error(events: &[LocalEvent]) -> Option<&str> {
    events.iter().find_map(|e| if let LocalEvent::Error(t) = e { Some(t.as_str()) } else { None })
}

fn done(events: &[LocalEvent]) -> &[Value] {
    match events.last() {
        Some(LocalEvent::Done(h)) => h,
        other => panic!("the turn ends with Done: {other:?}"),
    }
}

#[test]
fn text_comes_in_pieces_also_cut_in_a_letter() {
    let first = format!("{}\n\n", text("Caf\u{e9} "));
    let bytes = first.as_bytes();
    let cut = first.find('\u{e9}').unwrap() + 1; // inside the é
    let mut head = CHUNKED.as_bytes().to_vec();
    head.extend(chunk(&bytes[..cut]));
    let (base, seen) = serve(vec![vec![
        Send(head),
        Wait(150),
        Send(chunk(&bytes[cut..])),
        Wait(150),
        Send(chunk(format!("{}\n\ndata: [DONE]\n\n", text("au lait")).as_bytes())),
        Send(b"0\r\n\r\n".to_vec()),
    ]]);
    let t = turn(&base);
    assert_eq!(error(&t.events), None);
    assert_eq!(texts(&t.events), "Caf\u{e9} au lait");
    assert!(t.events.iter().filter(|e| matches!(e, LocalEvent::Text(_))).count() >= 2, "it comes as it comes");
    let h = done(&t.events);
    assert_eq!(h[0], json!({"role": "user", "content": "What do my notes say?"}));
    assert_eq!(h[1], json!({"role": "assistant", "content": "Caf\u{e9} au lait"}));
    let s = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(s.request.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"), "{}", s.request);
    assert!(s.request.contains("Host: 127.0.0.1:"));
    assert_eq!(s.body["model"], "qwen-local");
    assert_eq!(s.body["stream"], true);
    assert_eq!(s.body["tools"][0]["function"]["name"], "search");
}

#[test]
fn tool_calls_run_when_the_answer_ends_and_go_back() {
    let thinking = format!("data: {}", json!({"choices": [{"delta": {"reasoning_content": "SECRET THOUGHT"}}]}));
    let (base, seen) = serve(vec![
        vec![Send(sse(&[
            thinking,
            text("Let me look."),
            call(0, Some("call_1"), Some("search"), "{\"query\""),
            call(1, Some("call_2"), Some("nope"), "{}"),
            call(0, None, None, ":\"bees\"}"),
            call(2, Some("call_3"), Some("search"), "{broken"),
        ]))],
        vec![Send(sse(&[text("Bees are in 3 notes.")]))],
    ]);
    let t = turn(&base);
    assert_eq!(error(&t.events), None);
    // Run after the answer ended, in order; the broken one and the one
    // that wasn't offered aren't run.
    assert_eq!(t.ran, vec![("search".to_string(), json!({"query": "bees"}))]);
    assert!(t.events.contains(&LocalEvent::ToolCall("search".into(), json!({"query": "bees"}))));
    assert_eq!(texts(&t.events), "Let me look.Bees are in 3 notes.");
    assert!(!format!("{:?}", t.events).contains("SECRET"));
    let _ = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    let second = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    let msgs = second.body["messages"].as_array().unwrap();
    assert!(!second.body.to_string().contains("SECRET"), "reasoning isn't sent back");
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[1]["content"], "Let me look.");
    assert_eq!(msgs[1]["tool_calls"][0], json!({"id": "call_1", "type": "function", "function": {"name": "search", "arguments": "{\"query\":\"bees\"}"}}));
    assert_eq!(msgs[2], json!({"role": "tool", "tool_call_id": "call_1", "content": "found for \"bees\""}));
    assert_eq!(msgs[3], json!({"role": "tool", "tool_call_id": "call_2", "content": "Error: there\u{2019}s no tool called nope here."}));
    assert_eq!(msgs[4]["tool_call_id"], "call_3");
    assert!(msgs[4]["content"].as_str().unwrap().contains("weren\u{2019}t a JSON object"));
    assert_eq!(done(&t.events).len(), 6, "user, assistant, 3 tool results, assistant");
}

#[test]
fn an_answer_that_ends_without_its_end_is_cut_off() {
    // The program died in the middle: no `[DONE]`, no `finish_reason`.
    let (base, _seen) = serve(vec![vec![Send(format!("{UNTIL_CLOSE}{}\n\n", text("The first half")).into_bytes())]]);
    let t = turn(&base);
    assert_eq!(texts(&t.events), "The first half");
    assert_eq!(error(&t.events), Some(CUT_OFF));
    assert_eq!(done(&t.events).len(), 1, "the cut-off answer isn't kept as said");
    // Nor are its tool calls run.
    let (base, _seen) = serve(vec![vec![Send(format!("{UNTIL_CLOSE}{}\n\n", call(0, Some("c"), Some("search"), "{}")).into_bytes())]]);
    let t = turn(&base);
    assert!(t.ran.is_empty());
    assert_eq!(error(&t.events), Some(CUT_OFF));
    // A finish_reason without `[DONE]` is an end.
    let end = format!("data: {}", json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}));
    let (base, _seen) = serve(vec![vec![Send(format!("{UNTIL_CLOSE}{}\n\n{end}\n\n", text("Whole")).into_bytes())]]);
    let t = turn(&base);
    assert_eq!(error(&t.events), None);
    assert_eq!(done(&t.events).len(), 2);
}

#[test]
fn a_tool_that_wasnt_offered_is_never_run() {
    for name in ["delete_everything", "Search", "search ", ""] {
        let (base, seen) = serve(vec![vec![Send(sse(&[call(0, Some("c"), Some(name), "{}")]))], vec![Send(sse(&[text("ok")]))]]);
        let t = turn(&base);
        if name.is_empty() {
            assert!(error(&t.events).is_some(), "no name ends the turn");
            continue;
        }
        assert!(t.ran.is_empty(), "{name:?} was run");
        assert!(!t.events.iter().any(|e| matches!(e, LocalEvent::ToolCall(..))), "{name:?} isn't shown as called");
        let _ = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        let second = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(second.body["messages"][2]["content"], format!("Error: there\u{2019}s no tool called {name} here."));
    }
}

#[test]
fn a_bad_call_ends_the_turn_and_nothing_is_run() {
    for bad in [
        vec![call(0, None, Some("search"), "{}")],
        vec![call(0, Some("a"), Some("search"), "{}"), call(0, Some("b"), Some("search"), "{}")],
    ] {
        let (base, _seen) = serve(vec![vec![Send(sse(&bad))]]);
        let t = turn(&base);
        assert!(t.ran.is_empty(), "nothing half-read is run");
        assert!(error(&t.events).is_some_and(|e| e.ends_with("so the turn was stopped.")), "{:?}", t.events);
        done(&t.events);
    }
}

#[test]
fn eight_rounds_at_most() {
    let scripts = (0..12).map(|i| vec![Send(sse(&[call(0, Some(&format!("c{i}")), Some("search"), "{\"query\":\"x\"}")]))]).collect();
    let (base, seen) = serve(scripts);
    let t = turn(&base);
    assert_eq!(error(&t.events), Some(TOO_MANY_ROUNDS));
    assert_eq!(t.ran.len(), 8);
    let mut asked = 0;
    while seen.recv_timeout(Duration::from_millis(300)).is_ok() {
        asked += 1;
    }
    assert_eq!(asked, 8);
}

#[test]
fn errors_in_plain_words() {
    // Nothing listening.
    let port = crate::test_ports::refused_port();
    let t = turn(&format!("http://127.0.0.1:{port}"));
    assert_eq!(error(&t.events), Some(format!("Nothing is listening at http://127.0.0.1:{port}. Is the program running, with its server on?").as_str()));
    done(&t.events);
    for (answer, words) in [
        ("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_string(), "This program asks for a key. Robora can\u{2019}t use one yet."),
        (
            {
                let b = r#"{"error":{"message":"No models loaded. Please load a model."}}"#;
                format!("HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\n\r\n{b}", b.len())
            },
            "No model is loaded in the program. Load one there, then send your message again.",
        ),
        (
            {
                let b = r#"{"error":"the request exceeds the available context size"}"#;
                format!("HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\n\r\n{b}", b.len())
            },
            "Your question and the notes it brings are longer than this model takes. Nothing was cut: ask about less at once, or load the model with a longer context in the program.",
        ),
        (
            format!("{UNTIL_CLOSE}data: {}\n\n", json!({"error": {"message": "context length exceeded"}})),
            "Your question and the notes it brings are longer than this model takes. Nothing was cut: ask about less at once, or load the model with a longer context in the program.",
        ),
        (format!("{UNTIL_CLOSE}data: {{nope\n\n"), "The program\u{2019}s answer couldn\u{2019}t be read."),
        ("HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\ndata: x".to_string(), "The program\u{2019}s answer broke off."),
        ("SSH-2.0-OpenSSH_9\r\n".to_string(), "That address didn\u{2019}t answer like an AI program."),
    ] {
        let (base, _seen) = serve(vec![vec![Send(answer.clone().into_bytes())]]);
        let t = turn(&base);
        assert_eq!(error(&t.events), Some(words), "{answer}");
        done(&t.events);
    }
}

#[test]
fn a_redirect_goes_nowhere_and_a_bad_address_sends_nothing() {
    let (elsewhere, elsewhere_seen) = serve(vec![vec![Send(sse(&[text("from elsewhere")]))]]);
    let (base, _seen) = serve(vec![vec![Send(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {elsewhere}/v1/chat/completions\r\nContent-Length: 0\r\n\r\n").into_bytes())]]);
    let t = turn(&base);
    assert!(error(&t.events).is_some_and(|e| e.contains("redirect")), "{:?}", t.events);
    assert!(elsewhere_seen.recv_timeout(Duration::from_millis(500)).is_err());
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    l.set_nonblocking(true).unwrap();
    for bad in [format!("http://127.1:{port}"), format!("https://127.0.0.1:{port}"), format!("http://127.0.0.1:{port}/api"), format!("http://example.com:{port}")] {
        let t = turn(&bad);
        assert!(error(&t.events).is_some(), "{bad}");
        done(&t.events);
    }
    std::thread::sleep(Duration::from_millis(200));
    assert!(l.accept().is_err(), "nothing came");
}

/// Stop, `after` into the request: the program sees the connection close
/// within a second.
fn stop_closes(script: Vec<Step>, after: Duration) {
    let (base, seen) = serve(vec![script]);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
    let got = lines.clone();
    let asking = std::thread::spawn(move || {
        post_stream(&base, b"{}", move || flag.load(Ordering::SeqCst), Limits::default(), |l| {
            got.lock().unwrap().push(l.to_string());
            Ok(())
        })
    });
    std::thread::sleep(after);
    let stopped_at = Instant::now();
    stop.store(true, Ordering::SeqCst);
    let s = seen.recv_timeout(Duration::from_secs(10)).unwrap();
    let closed = s.closed_at.expect("the program saw the connection close");
    assert!(closed.saturating_duration_since(stopped_at) < Duration::from_secs(1), "{:?}", closed - stopped_at);
    assert_eq!(asking.join().unwrap(), Err(Failure::Stopped));
}

#[test]
fn stop_before_the_answer_starts_closes_the_connection() {
    stop_closes(vec![Hold], Duration::from_millis(700));
}

#[test]
fn stop_before_the_first_word_closes_the_connection() {
    stop_closes(vec![Send(CHUNKED.as_bytes().to_vec()), Hold], Duration::from_millis(700));
}

#[test]
fn stop_in_the_middle_closes_the_connection() {
    let mut first = CHUNKED.as_bytes().to_vec();
    first.extend(chunk(format!("{}\n\n", text("Half")).as_bytes()));
    stop_closes(vec![Send(first), Hold], Duration::from_millis(700));
}

#[test]
fn stop_from_the_panel_ends_the_turn_and_between_rounds_runs_nothing_more() {
    // During the text: the panel drops its end of the channel.
    let mut first = CHUNKED.as_bytes().to_vec();
    first.extend(chunk(format!("{}\n\n", text("Half")).as_bytes()));
    let (base, seen) = serve(vec![vec![Send(first), Hold]]);
    let (tx, rx) = async_channel::unbounded();
    let asking = std::thread::spawn(move || {
        run_turn("q", Asking { base: &base, model: "m", tools: &offered(), limits: Limits::default() }, &mut Vec::new(), |_, _| Ok(String::new()), &tx);
    });
    let got = rx.recv_blocking().unwrap();
    assert_eq!(got, LocalEvent::Text("Half".into()));
    let stopped_at = Instant::now();
    drop(rx);
    let s = seen.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(s.closed_at.unwrap().saturating_duration_since(stopped_at) < Duration::from_secs(1));
    asking.join().unwrap();
    // Between rounds: stopped while a tool runs, no second request.
    let (base, seen) = serve(vec![vec![Send(sse(&[call(0, Some("c"), Some("search"), "{}"), call(1, Some("d"), Some("search"), "{}")]))], vec![Send(sse(&[text("never")]))]]);
    let (tx, rx) = async_channel::unbounded();
    let rx = std::sync::Mutex::new(Some(rx));
    let ran = std::cell::Cell::new(0);
    let asking = Asking { base: &base, model: "m", tools: &offered(), limits: fast() };
    run_turn("q", asking, &mut Vec::new(), |_, _| {
        ran.set(ran.get() + 1);
        rx.lock().unwrap().take();
        Ok(String::new())
    }, &tx);
    assert_eq!(ran.get(), 1, "the second call isn't run after Stop");
    assert!(seen.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(seen.recv_timeout(Duration::from_millis(500)).is_err(), "no second round");
    // One call: stopped while it runs, the next round doesn't even connect.
    let (base, seen) = serve(vec![vec![Send(sse(&[call(0, Some("c"), Some("search"), "{}")]))], vec![Send(sse(&[text("never")]))]]);
    let (tx, rx) = async_channel::unbounded();
    let rx = std::sync::Mutex::new(Some(rx));
    let asking = Asking { base: &base, model: "m", tools: &offered(), limits: fast() };
    run_turn("q", asking, &mut Vec::new(), |_, _| {
        rx.lock().unwrap().take();
        Ok(String::new())
    }, &tx);
    assert!(seen.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(seen.recv_timeout(Duration::from_millis(500)).is_err(), "no second round");
}

#[test]
fn nothing_coming_for_too_long_ends_it_in_words() {
    let quick = Limits { first_word: Duration::from_millis(600), between_words: Duration::from_millis(400) };
    let ask = |script: Vec<Step>| {
        let (base, _seen) = serve(vec![script]);
        let t = Instant::now();
        let got = post_stream(&base, b"{}", || false, quick, |_| Ok(()));
        (got, t.elapsed())
    };
    let (got, took) = ask(vec![Hold]);
    assert_eq!(got, Err(Failure::Words(NO_FIRST_WORD.into())));
    assert!(took < Duration::from_secs(2), "{took:?}");
    let (got, _) = ask(vec![Send(CHUNKED.as_bytes().to_vec()), Hold]);
    assert_eq!(got, Err(Failure::Words(NO_FIRST_WORD.into())), "headers aren't a word");
    let mut first = CHUNKED.as_bytes().to_vec();
    first.extend(chunk(b"data: x\n\n"));
    let (got, _) = ask(vec![Send(first), Hold]);
    assert_eq!(got, Err(Failure::Words(WENT_SILENT.into())));
    // Slow but steady has no limit: a byte every 250 ms for 2 s, past both.
    let mut steady = vec![Send(CHUNKED.as_bytes().to_vec())];
    for _ in 0..8 {
        steady.push(Wait(250));
        steady.push(Send(chunk(b"x")));
    }
    steady.push(Send(chunk(b"\n")));
    steady.push(Send(b"0\r\n\r\n".to_vec()));
    let (base, _seen) = serve(vec![steady]);
    let mut lines = Vec::new();
    let got = post_stream(&base, b"{}", || false, Limits { first_word: Duration::from_millis(600), between_words: Duration::from_millis(600) }, |l| {
        lines.push(l.to_string());
        Ok(())
    });
    assert_eq!(got, Ok(()));
    assert_eq!(lines, vec!["xxxxxxxx".to_string()]);
}

/// Run in a child process by the test below, so its stderr can be read.
#[test]
#[ignore]
fn a_turn_with_private_text_in_a_child() {
    let (base, _seen) = serve(vec![
        vec![Send(sse(&[text("SECRET-ANSWER"), call(0, Some("c"), Some("search"), "{\"query\":\"SECRET-ARGUMENT\"}")]))],
        vec![Send(format!("{UNTIL_CLOSE}data: {}\n\n", json!({"error": {"message": "SECRET-ERROR"}})).into_bytes())],
    ]);
    let mut history = vec![json!({"role": "user", "content": "SECRET-EARLIER"})];
    let events = turn_with(&base, &mut history, |_, _| Ok("SECRET-RESULT".into()));
    assert!(format!("{events:?}").contains("SECRET-ANSWER"), "the turn ran");
    assert!(error(&events).is_some_and(|e| e.contains("SECRET-ERROR")), "shown in the panel, not logged");
}

#[test]
fn nothing_of_the_text_goes_to_stderr() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "local_ai::stream::tests::a_turn_with_private_text_in_a_child", "--ignored", "--nocapture", "--test-threads=1"])
        .output()
        .unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && stdout.contains("1 passed"), "{stdout}\n{stderr}");
    assert!(!stderr.contains("SECRET") && !stdout.contains("SECRET"), "{stdout}\n{stderr}");
}
