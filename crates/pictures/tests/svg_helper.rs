//! 2c (a): the SVG helper process and its limits. This file is its own
//! program: started with `HELPER_ARG` it's the helper, with `--fake-…` a
//! helper that misbehaves; otherwise it runs the tests below, one at a
//! time (one helper at a time, so a bad file never costs more than one
//! limit). The bad files are made here, none kept in the repo.

use learning_skills_pictures::helper::{HELPER_ARG, HelperError, Limits, SharedHelper, SvgHelper, SvgPictures, serve};
use learning_skills_pictures::svg;
use learning_skills_pictures::svg::in_process;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100">"#;

const SQUARES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 100">
  <rect x="10" y="10" width="80" height="80" fill="none" stroke="black" stroke-width="3"/>
  <circle cx="150" cy="50" r="40" fill="black"/>
  <text x="250" y="60" font-size="30" text-anchor="middle" font-family="sans-serif">?</text>
</svg>"#;

fn wrap(body: &str) -> Vec<u8> {
    format!("{HEAD}{body}</svg>").into_bytes()
}

// ---- the bad files (docs/tasks/svg-own-process.md) ----

/// `n` links in a circle by `how`, and one shape outside pointing at the
/// first.
fn circle(how: &str, n: usize) -> Vec<u8> {
    let mut b = String::from("<defs>");
    for i in 0..n {
        let next = (i + 1) % n;
        b += &match how {
            "clip-path" => format!(r#"<clipPath id="a{i}"><rect width="10" height="10" clip-path="url(#a{next})"/></clipPath>"#),
            "mask" => format!(r#"<mask id="a{i}"><rect width="10" height="10" fill="white" mask="url(#a{next})"/></mask>"#),
            "pattern" => format!(r#"<pattern id="a{i}" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="url(#a{next})"/></pattern>"#),
            _ => unreachable!(),
        };
    }
    b += "</defs>";
    b += match how {
        "clip-path" => r#"<rect width="50" height="50" clip-path="url(#a0)"/>"#,
        "mask" => r#"<rect width="50" height="50" mask="url(#a0)"/>"#,
        _ => r#"<rect width="50" height="50" fill="url(#a0)"/>"#,
    };
    wrap(&b)
}

fn fe_image(n: usize) -> Vec<u8> {
    let mut b = String::new();
    for i in 0..n {
        let next = (i + 1) % n;
        b += &format!(r##"<filter id="f{i}"><feImage xlink:href="#a{next}"/></filter><rect id="a{i}" width="10" height="10" filter="url(#f{i})"/>"##);
    }
    wrap(&b)
}

fn two_attributes() -> Vec<u8> {
    wrap(
        r#"<defs><pattern id="a" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="url(#b)"/></pattern>
        <pattern id="b" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" stroke="url(#a)"/></pattern></defs>
        <rect width="50" height="50" fill="url(#a)"/>"#,
    )
}

fn inherited() -> Vec<u8> {
    wrap(r#"<g fill="url(#a)"><pattern id="a" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10"/></pattern><rect width="50" height="50"/></g>"#)
}

fn deep(n: usize) -> Vec<u8> {
    wrap(&format!("{}<rect width=\"10\" height=\"10\"/>{}", "<g>".repeat(n), "</g>".repeat(n)))
}

fn long_chain() -> Vec<u8> {
    let mut b = String::from("<defs>");
    for k in 0..10 {
        let end = if k < 9 { format!(r##"<use xlink:href="#g{}"/>"##, k + 1) } else { r#"<path d="M0 0L5 5"/>"#.into() };
        b += &format!(r#"<g id="g{k}">{}{end}{}</g>"#, "<g>".repeat(90), "</g>".repeat(90));
    }
    for m in 0..600 {
        b += &format!(r##"<marker id="m{m}" markerWidth="10" markerHeight="10"><g marker-end="url(#m{})"><use xlink:href="#g0"/></g></marker>"##, m + 1);
    }
    b += "</defs>";
    b += r#"<path d="M0 0L50 50" marker-end="url(#m0)"/>"#;
    wrap(&b)
}

fn never_done() -> Vec<u8> {
    let sel = vec!["g"; 90].join(" ");
    wrap(&format!("<style>{sel} {{ fill: red }}</style>{}<rect width=\"10\" height=\"10\"/>{}", "<g>".repeat(90), "</g>".repeat(90)))
}

/// Just under 2 MB: 17,000 markers, each a path whose end is the next.
fn memory() -> Vec<u8> {
    let mut b = String::from("<defs>");
    for i in 0..17_000 {
        b += &format!(r##"<marker id="m{i}" markerWidth="9" markerHeight="9"><path d="M0 0L9 9" stroke="#000" marker-end="url(#m{})"/></marker>"##, i + 1);
    }
    b += "</defs>";
    b += r#"<path d="M0 0L90 90" stroke="black" marker-end="url(#m0)"/>"#;
    wrap(&b)
}

/// Small, and grows without going deep: 40 markers, each with two paths
/// ending in the next, so each level doubles the copies.
fn doubling() -> Vec<u8> {
    let mut b = String::from("<defs>");
    for i in 0..40 {
        b += &format!(r##"<marker id="m{i}" markerWidth="9" markerHeight="9"><path d="M0 0L9 9" stroke="#000" marker-end="url(#m{n})"/><path d="M9 0L0 9" stroke="#000" marker-end="url(#m{n})"/></marker>"##, n = i + 1);
    }
    b += "</defs>";
    b += r#"<path d="M0 0L90 90" stroke="black" marker-end="url(#m0)"/>"#;
    wrap(&b)
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn inside_another() -> Vec<u8> {
    let inner = base64(&circle("clip-path", 3));
    wrap(&format!(r#"<image width="100" height="100" xlink:href="data:image/svg+xml;base64,{inner}"/>"#))
}

fn by_entity() -> Vec<u8> {
    let defs = String::from_utf8(circle("clip-path", 4)).unwrap();
    let body = &defs[HEAD.len()..defs.len() - "</svg>".len()];
    format!("<!DOCTYPE svg [<!ENTITY e '{}'>]>{HEAD}&e;</svg>", body.replace('\'', "&apos;")).into_bytes()
}

// ---- the tests ----

fn quick() -> Limits {
    Limits { time: Duration::from_secs(3), ..Limits::default() }
}

fn helper_with(arg: &str, limits: Limits) -> SvgHelper {
    SvgHelper::new(std::env::current_exe().unwrap(), vec![arg.into()], limits)
}

fn helper() -> SvgHelper {
    helper_with(HELPER_ARG, quick())
}

fn bad(r: Result<impl std::fmt::Debug, HelperError>) -> String {
    match r {
        Err(HelperError::Bad(why)) => why,
        other => panic!("not refused as bad: {other:?}"),
    }
}

/// Each kind of bad file: "bad file" in time, and the next good picture
/// still draws.
fn each_bad_file_is_refused_in_time_and_the_next_good_one_draws() {
    let files: Vec<(String, Vec<u8>)> = [3, 4]
        .into_iter()
        .flat_map(|n| ["clip-path", "mask", "pattern"].map(|h| (format!("{h} circle of {n}"), circle(h, n))))
        .chain([2, 3, 4].map(|n| (format!("feImage circle of {n}"), fe_image(n))))
        .chain([
            ("a circle through two attributes".into(), two_attributes()),
            ("a pattern inside the group it fills".into(), inherited()),
            ("10,000 groups deep".into(), deep(10_000)),
            ("a long chain".into(), long_chain()),
            ("a selector never done".into(), never_done()),
            ("17,000 markers in a chain".into(), memory()),
            ("a circle in a data: picture".into(), inside_another()),
            ("a circle by an entity".into(), by_entity()),
        ])
        .collect();
    let mut h = helper();
    for (name, f) in &files {
        assert!(f.len() as u64 <= svg::MAX_SVG_BYTES, "{name}: {} bytes", f.len());
        let t = Instant::now();
        let why = bad(h.render(f, 200));
        let took = t.elapsed();
        println!("    {name}: {why} ({} ms)", took.as_millis());
        assert!(took < quick().time + Duration::from_secs(1), "{name}: {took:?}");
        let img = h.render(SQUARES.as_bytes(), 300).expect("the next good one draws");
        assert_eq!(img.dimensions(), (300, 100));
    }
}

/// 400 groups deep (a crash on a 512 KB stack): an answer either way,
/// in time.
fn four_hundred_deep_answers_in_time() {
    let mut h = helper();
    let t = Instant::now();
    let r = h.size(&deep(400));
    println!("    400 deep: {r:?} ({} ms)", t.elapsed().as_millis());
    assert!(t.elapsed() < quick().time);
}

/// A file that takes ever more memory: killed at 1 GB, before 10 s.
fn the_memory_file_is_stopped_at_the_limit() {
    let f = doubling();
    println!("    {} bytes", f.len());
    let mut h = helper_with(HELPER_ARG, Limits::default());
    let t = Instant::now();
    let why = bad(h.render(&f, 200));
    println!("    {why}, after {} ms; last seen {} MB", t.elapsed().as_millis(), h.last_memory() >> 20);
    assert!(why.contains("MB"), "{why}");
    assert!(t.elapsed() < Duration::from_secs(10));
    assert_eq!(h.size(SQUARES.as_bytes()), Ok((300, 100)));
}

/// After a crash a new helper answers; the same bad file isn't tried again.
fn after_a_crash_a_new_helper_answers_and_the_bad_file_isnt_tried_again() {
    let mut h = helper();
    let f = circle("clip-path", 3);
    bad(h.size(&f));
    assert_eq!(h.starts(), 1);
    assert_eq!(h.size(SQUARES.as_bytes()), Ok((300, 100)));
    assert_eq!(h.starts(), 2, "a new one after the crash");
    let t = Instant::now();
    bad(h.size(&f));
    assert!(t.elapsed() < Duration::from_millis(5), "remembered, not tried");
    assert_eq!(h.starts(), 2);
    assert_eq!(h.bad_files(), 1);
}

/// A helper that died while idle is started again: the next good file
/// draws, and nothing is remembered as bad.
fn a_helper_killed_while_idle_is_started_again() {
    let mut h = helper();
    assert_eq!(h.size(SQUARES.as_bytes()), Ok((300, 100)));
    let pid = h.pid().unwrap() as i32;
    // SAFETY: our own child.
    unsafe { libc_kill(pid, 9) };
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(h.size(SQUARES.as_bytes()), Ok((300, 100)));
    assert_eq!(h.starts(), 2);
    assert_eq!(h.bad_files(), 0);
}

/// A helper killed from outside while it works on a file (by SIGKILL or
/// SIGTERM, not by the parent's limits): that says nothing about the
/// file. "Try again later", and it isn't remembered as bad.
fn a_helper_killed_mid_job_doesnt_make_a_good_file_bad() {
    for signal in [9, 15] {
        let mut h = helper_with("--fake-slow", quick());
        let (tx, rx) = std::sync::mpsc::channel();
        let asking = std::thread::spawn(move || {
            let r = h.size(SQUARES.as_bytes());
            tx.send(()).unwrap();
            (r, h.bad_files())
        });
        std::thread::sleep(Duration::from_millis(400));
        let pid = child_running("--fake-slow").expect("the fake is running");
        // SAFETY: our own child.
        unsafe { libc_kill(pid, signal) };
        rx.recv_timeout(Duration::from_secs(5)).expect("answered soon after");
        let (r, bad_files) = asking.join().unwrap();
        assert!(matches!(r, Err(HelperError::Unavailable(_))), "signal {signal}: {r:?}");
        assert_eq!(bad_files, 0, "signal {signal}");
    }
}

/// A file whose helper is stopped from outside every time (the kernel's
/// memory killer, jetsam): the second time within 10 minutes it's
/// remembered as bad, so a device doesn't retry it for ever. A stop on
/// another file doesn't count towards it.
fn a_file_whose_helper_is_stopped_twice_is_bad() {
    let other = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#;
    let mut h = helper_with("--fake-slow", quick());
    let killed = |h: SvgHelper, file: &'static [u8]| {
        let asking = std::thread::spawn(move || {
            let mut h = h;
            let r = h.size(file);
            (r, h)
        });
        std::thread::sleep(Duration::from_millis(400));
        let pid = child_running("--fake-slow").expect("the fake is running");
        // SAFETY: our own child.
        unsafe { libc_kill(pid, 9) };
        asking.join().unwrap()
    };
    let (r, h2) = killed(h, SQUARES.as_bytes());
    assert!(matches!(r, Err(HelperError::Unavailable(_))), "once: {r:?}");
    let (r, h3) = killed(h2, other);
    assert!(matches!(r, Err(HelperError::Unavailable(_))), "another file: {r:?}");
    let (r, h4) = killed(h3, SQUARES.as_bytes());
    assert_eq!(r, Err(HelperError::Bad("the helper was stopped twice on this file".into())));
    assert_eq!(h4.bad_files(), 1);
    h = h4;
    assert!(matches!(h.size(SQUARES.as_bytes()), Err(HelperError::Bad(_))), "remembered, not tried again");
}

/// The pid of this process's child started with `arg`.
fn child_running(arg: &str) -> Option<i32> {
    let out = std::process::Command::new("/bin/ps").args(["-o", "pid=,ppid=,command=", "-x"]).output().ok()?;
    let me = std::process::id().to_string();
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
        let mut f = l.split_whitespace();
        let (pid, ppid) = (f.next()?, f.next()?);
        (ppid == me && l.contains(arg)).then(|| pid.parse().ok()).flatten()
    })
}

/// It stays up for the next pictures.
fn one_helper_serves_many_pictures() {
    let mut h = helper();
    for w in [10, 100, 300, 1000] {
        assert_eq!(h.render(SQUARES.as_bytes(), w).unwrap().width(), w);
    }
    assert_eq!(h.size(SQUARES.as_bytes()), Ok((300, 100)));
    assert_eq!(h.starts(), 1);
}

/// The shared helper's own time on a picture, not the wait for another
/// caller's turn: one caller holds it ~3 s with a file that never ends,
/// and the other's quick picture is timed from when its turn came.
fn the_shared_helpers_time_leaves_out_the_wait() {
    let shared = std::sync::Arc::new(SharedHelper::new(helper()));
    shared.size(SQUARES.as_bytes()).unwrap();
    let other = shared.clone();
    let slow = std::thread::spawn(move || other.size(&never_done()));
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    let (r, own) = shared.size_timed(SQUARES.as_bytes());
    let waited = t.elapsed();
    assert_eq!(r, Ok((300, 100)));
    assert!(slow.join().unwrap().is_err());
    assert!(waited > Duration::from_secs(2), "it didn't wait: {waited:?}");
    assert!(own < Duration::from_secs(1), "the wait was counted: {own:?} of {waited:?}");
}

/// A helper that can't start: unavailable, not remembered as bad.
fn a_helper_that_cant_start_isnt_a_bad_file() {
    let mut h = SvgHelper::new("/nonexistent/lskills-helper".into(), vec![], quick());
    assert!(matches!(h.size(SQUARES.as_bytes()), Err(HelperError::Unavailable(_))));
    let mut silent = helper_with("--fake-silent", Limits { start: Duration::from_millis(500), ..quick() });
    assert!(matches!(silent.size(SQUARES.as_bytes()), Err(HelperError::Unavailable(_))), "no hello: not the helper");
    assert_eq!(h.bad_files() + silent.bad_files(), 0);
}

/// Warmed at launch: the helper starts then, once; the first picture
/// finds it running. One that can't start isn't a bad file, and isn't
/// tried again until a picture asks.
fn warming_starts_the_helper_once_and_the_first_ask_finds_it() {
    let shared = SharedHelper::new(helper());
    assert_eq!(shared.starts(), 0, "nothing before");
    shared.warm();
    assert_eq!(shared.starts(), 1, "started by the warm-up");
    shared.warm();
    assert_eq!(shared.starts(), 1, "already up: not again");
    assert!(shared.size(SQUARES.as_bytes()).is_ok());
    assert_eq!(shared.starts(), 1, "the first picture found it running");
    let gone = SharedHelper::new(SvgHelper::new("/nonexistent/lskills-helper".into(), vec![], quick()));
    gone.warm();
    assert_eq!(gone.starts(), 0);
    assert!(matches!(gone.size(SQUARES.as_bytes()), Err(HelperError::Unavailable(_))), "not a bad file");
}

/// Nonsense, too much, halfway, nothing: an error, never a crash.
fn a_helper_answering_nonsense_is_an_error() {
    for fake in ["--fake-nonsense", "--fake-too-much", "--fake-halfway", "--fake-big-message", "--fake-wrong-width"] {
        let mut h = helper_with(fake, quick());
        let r = h.render(SQUARES.as_bytes(), 300);
        println!("    {fake}: {r:?}");
        bad(r.map(|i| i.dimensions()));
    }
    let mut h = helper_with("--fake-sleep", Limits { time: Duration::from_millis(500), ..quick() });
    let why = bad(h.size(SQUARES.as_bytes()));
    assert!(why.contains("longer"), "{why}");
}

/// A helper that stops reading doesn't hold up the caller: the time
/// limit counts from the request, written or not.
fn a_helper_that_stops_reading_doesnt_hold_up_the_caller() {
    let mut big = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><!--"#);
    big.push_str(&"x".repeat(1_900_000));
    big.push_str("--></svg>");
    let mut h = helper_with("--fake-deaf", Limits { time: Duration::from_millis(500), ..quick() });
    let t = Instant::now();
    let why = bad(h.size(big.as_bytes()));
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert!(why.contains("longer"), "{why}");
}

/// Drawings are byte for byte what drawing in the app gave.
fn drawings_are_the_same_as_before() {
    let mut h = helper();
    let sized = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40.5" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="teal"/></svg>"#;
    let gradient = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 50 50"><defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue" stop-opacity=".5"/></linearGradient></defs><rect width="50" height="50" fill="url(#g)"/></svg>"#;
    for (f, w) in [(SQUARES.as_bytes(), 600), (&sized[..], 240), (&gradient[..], 77)] {
        assert_eq!(h.render(f, w).unwrap(), in_process::render(f, w).unwrap());
        assert_eq!(h.size(f).ok(), in_process::size(f));
    }
    assert!(matches!(h.size(b"not svg at all"), Err(HelperError::Bad(_))), "the SVG's own refusal is a bad file");
}

/// The helper gets an empty environment and the root as its folder.
fn the_helper_gets_no_environment() {
    let mut h = helper_with("--fake-env", quick());
    let why = bad(h.size(SQUARES.as_bytes()));
    assert_eq!(why, "env=[] cwd=/");
}

/// It ends when its parent does, even in the middle of a picture.
fn the_helper_ends_with_its_parent() {
    // A parent (this program, `--fake-parent`) that starts a helper busy
    // on the never-done file, says the helper's pid, and dies.
    let mut p = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--fake-parent")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = String::new();
    p.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    p.wait().unwrap();
    let pid: i32 = out.trim().parse().expect("the helper's pid");
    std::thread::sleep(Duration::from_millis(800));
    // SAFETY: signal 0 only asks whether it exists.
    let alive = unsafe { libc_kill(pid, 0) } == 0;
    assert!(!alive, "the helper {pid} outlived its parent");
}

unsafe extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, sig: i32) -> i32;
}

// ---- fakes ----

fn read_request() -> Option<Vec<u8>> {
    let mut head = [0u8; 9];
    std::io::stdin().read_exact(&mut head).ok()?;
    let len = u32::from_le_bytes(head[5..9].try_into().unwrap()) as usize;
    let mut b = vec![0u8; len];
    std::io::stdin().read_exact(&mut b).ok()?;
    Some(b)
}

fn fake(kind: &str) {
    let mut o = std::io::stdout();
    if kind == "--fake-parent" {
        let mut h = helper();
        h.size(SQUARES.as_bytes()).unwrap();
        println!("{}", h.pid().unwrap());
        let f = never_done();
        std::thread::spawn(move || {
            let _ = h.size(&f);
        });
        std::thread::sleep(Duration::from_millis(300));
        // Gone, without stopping the helper (exit runs no destructors).
        std::process::exit(0);
    }
    if kind == "--fake-deaf" {
        o.write_all(b"LSKSVG1\n").unwrap();
        o.flush().unwrap();
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    if kind == "--fake-silent" {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    o.write_all(b"LSKSVG1\n").unwrap();
    o.flush().unwrap();
    while read_request().is_some() {
        let le = |n: u32| n.to_le_bytes();
        let answer: Vec<u8> = match kind {
            "--fake-nonsense" => b"Z".to_vec(),
            "--fake-too-much" => [&b"P"[..], &le(99_999), &le(5)].concat(),
            "--fake-halfway" => [&b"P"[..], &le(300), &le(100), &[0u8; 1000][..]].concat(),
            "--fake-big-message" => [&b"N"[..], &le(1 << 30)].concat(),
            "--fake-wrong-width" => [&b"P"[..], &le(2), &le(1), &[0u8; 8][..]].concat(),
            "--fake-env" => {
                let env: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
                let m = format!("env={env:?} cwd={}", std::env::current_dir().unwrap().display());
                [&b"N"[..], &le(m.len() as u32), m.as_bytes()].concat()
            }
            _ => {
                std::thread::sleep(Duration::from_secs(60));
                return;
            }
        };
        o.write_all(&answer).unwrap();
        o.flush().unwrap();
        if kind == "--fake-halfway" {
            std::process::exit(0);
        }
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == HELPER_ARG {
        serve();
        return;
    }
    if arg.starts_with("--fake-") {
        fake(&arg);
        return;
    }
    let tests: &[(&str, fn())] = &[
        ("drawings_are_the_same_as_before", drawings_are_the_same_as_before),
        ("one_helper_serves_many_pictures", one_helper_serves_many_pictures),
        ("the_shared_helpers_time_leaves_out_the_wait", the_shared_helpers_time_leaves_out_the_wait),
        ("a_helper_killed_while_idle_is_started_again", a_helper_killed_while_idle_is_started_again),
        ("a_helper_killed_mid_job_doesnt_make_a_good_file_bad", a_helper_killed_mid_job_doesnt_make_a_good_file_bad),
        ("a_file_whose_helper_is_stopped_twice_is_bad", a_file_whose_helper_is_stopped_twice_is_bad),
        ("each_bad_file_is_refused_in_time_and_the_next_good_one_draws", each_bad_file_is_refused_in_time_and_the_next_good_one_draws),
        ("four_hundred_deep_answers_in_time", four_hundred_deep_answers_in_time),
        ("the_memory_file_is_stopped_at_the_limit", the_memory_file_is_stopped_at_the_limit),
        ("after_a_crash_a_new_helper_answers_and_the_bad_file_isnt_tried_again", after_a_crash_a_new_helper_answers_and_the_bad_file_isnt_tried_again),
        ("a_helper_that_cant_start_isnt_a_bad_file", a_helper_that_cant_start_isnt_a_bad_file),
        ("warming_starts_the_helper_once_and_the_first_ask_finds_it", warming_starts_the_helper_once_and_the_first_ask_finds_it),
        ("a_helper_answering_nonsense_is_an_error", a_helper_answering_nonsense_is_an_error),
        ("the_helper_gets_no_environment", the_helper_gets_no_environment),
        ("a_helper_that_stops_reading_doesnt_hold_up_the_caller", a_helper_that_stops_reading_doesnt_hold_up_the_caller),
        ("the_helper_ends_with_its_parent", the_helper_ends_with_its_parent),
    ];
    let filter = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let (mut passed, mut failed) = (0, 0);
    for (name, t) in tests {
        if filter.as_ref().is_some_and(|f| !name.contains(f.as_str())) {
            continue;
        }
        println!("test {name} ...");
        match std::panic::catch_unwind(t) {
            Ok(()) => {
                passed += 1;
                println!("test {name} ... ok");
            }
            Err(_) => {
                failed += 1;
                println!("test {name} ... FAILED");
            }
        }
    }
    println!("test result: {}. {passed} passed; {failed} failed", if failed == 0 { "ok" } else { "FAILED" });
    if failed > 0 {
        std::process::exit(101);
    }
}
