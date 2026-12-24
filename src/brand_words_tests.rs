//! Brand round 3 (`brand.md`'s voice): a notice says what happened in
//! plain words, then one thing to do; the raw error goes to Copy Details.

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ws, cx)
}

fn guard(name: &str) -> impl Sized {
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("brand-words-{name}")), look)
}

/// An Ollama turn that failed with a raw error: the panel shows the plain
/// line, and its Copy Details has the raw one.
#[gpui::test]
fn an_ollama_failure_shows_plain_words_and_keeps_the_raw_error(cx: &mut TestAppContext) {
    use crate::ollama::OllamaEvent::{Done, ErrorWithDetails};
    let _g = guard("ollama");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Ollama));
    let (tx, rx) = async_channel::unbounded();
    tx.send_blocking(ErrorWithDetails("Couldn't reach Ollama. Check that it's running, then send your message again.".into(), "io: connection reset".into())).unwrap();
    tx.send_blocking(Done(Vec::new())).unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.chat.update(cx, |c, _| c.fake_ollama.push_back(rx));
        ws.set_agent_text("scales", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let (line, details) = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        let i = c.agent_log.iter().rposition(|l| matches!(l, crate::agent_panel::Line::Error(_))).expect("an error line");
        let crate::agent_panel::Line::Error(t) = &c.agent_log[i] else { unreachable!() };
        (t.clone(), c.error_details.get(&i).cloned())
    });
    assert_eq!(line, "Couldn't reach Ollama. Check that it's running, then send your message again.");
    assert!(details.expect("Copy Details").contains("io: connection reset"));
}

/// One name for the lock: a sentence that names it says "locked from AI",
/// as its menu item does; "the assistant" is for what it does, never the
/// lock's name ("AI" in names and menus, "the assistant" in sentences).
#[test]
fn the_lock_is_called_by_its_name_in_sentences() {
    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.to_string_lossy().ends_with("tests.rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut found = Vec::new();
    for f in files {
        for (i, line) in std::fs::read_to_string(&f).unwrap().lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("//") {
                continue;
            }
            if ["locked from the assistant", "hidden from the assistant"].iter().any(|w| line.contains(w)) {
                found.push(format!("{}:{}: {t}", f.display(), i + 1));
            }
        }
    }
    assert!(found.is_empty(), "the lock by another name:\n{}", found.join("\n"));
}
