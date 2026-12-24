//! After an AI turn the library isn't read from disk again: every tool
//! call was applied to it already (the bridge, the one writer), and each
//! window showing a note a call changed shows it again at once
//! (docs/design/agent-speed.md: the full reload held the main thread for
//! 234-313 ms on a 1,600-note library, after every reply).

use crate::agent_panel::ClaudeEvent;
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn open_second(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn shown_text(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n"))
}

fn call(tool: &str, args: serde_json::Value, cx: &mut VisualTestContext) -> Result<Vec<serde_json::Value>, String> {
    let (reply, got) = std::sync::mpsc::channel();
    let tool = tool.to_string();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(tool, args, reply), cx));
    cx.run_until_parked();
    got.recv().unwrap()
}

/// A turn's transport, faked: the model's events as the panel gets them.
enum Fake {
    Claude(async_channel::Sender<RunEvent>),
    Ollama(async_channel::Sender<crate::ollama::OllamaEvent>),
}

impl Fake {
    fn queue(provider: crate::app::Provider, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Fake {
        ws.update(cx, |ws, cx| {
            ws.chat.update(cx, |c, _| {
                c.provider = provider;
                if provider == crate::app::Provider::Claude {
                    let (tx, rx) = async_channel::unbounded();
                    c.fake_runs.push_back(rx);
                    Fake::Claude(tx)
                } else {
                    let (tx, rx) = async_channel::unbounded();
                    c.fake_ollama.push_back(rx);
                    Fake::Ollama(tx)
                }
            })
        })
    }

    fn tool(&self, name: &str) {
        match self {
            Fake::Claude(_) => {}
            Fake::Ollama(tx) => tx.send_blocking(crate::ollama::OllamaEvent::ToolCall(name.into(), serde_json::Value::Null)).unwrap(),
        }
    }

    fn reply_and_end(&self, text: &str) {
        match self {
            Fake::Claude(tx) => {
                tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(text.into()))).unwrap();
                tx.send_blocking(RunEvent::Done).unwrap();
            }
            Fake::Ollama(tx) => {
                tx.send_blocking(crate::ollama::OllamaEvent::AssistantText(text.into())).unwrap();
                tx.send_blocking(crate::ollama::OllamaEvent::Done(Vec::new())).unwrap();
            }
        }
    }
}

#[gpui::test]
fn a_claude_turn_that_edits_a_note_shows_it_everywhere_without_reading_the_library_again(cx: &mut TestAppContext) {
    edits_one_note(crate::app::Provider::Claude, cx);
}

#[gpui::test]
fn an_ollama_turn_that_edits_a_note_shows_it_everywhere_without_reading_the_library_again(cx: &mut TestAppContext) {
    edits_one_note(crate::app::Provider::Ollama, cx);
}

fn edits_one_note(provider: crate::app::Provider, cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("turn-no-reload");
    let _turn = crate::ai_ask::tests::turn();
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    // A shows one note, B another; the AI edits B's.
    let first = a.read_with(acx, |ws, cx| ws.lib(cx).roots()[0]);
    let made = call("create_note", serde_json::json!({ "title": "SYNC TEST other", "markdown": "before" }), acx).unwrap();
    let v: serde_json::Value = serde_json::from_str(made[0]["text"].as_str().unwrap()).unwrap();
    let other = learning_skills_core::DocId(v["id"].as_u64().unwrap());
    for (ws, cx, id) in [(&a, &mut *acx, first), (&b, &mut *bcx, other)] {
        ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
        cx.run_until_parked();
    }
    let slug = a.read_with(acx, |ws, cx| ws.lib(cx).slug(other).unwrap().to_string());
    let fake = Fake::queue(provider, &a, acx);
    a.update_in(acx, |ws, window, cx| {
        ws.set_agent_text("Add a line to the other note.", cx);
        ws.send_agent_message(window, cx);
    });
    acx.run_until_parked();
    // A few more notes, none of which the turn touches.
    for i in 0..20 {
        call("create_note", serde_json::json!({ "title": format!("SYNC TEST bystander {i}"), "markdown": "unchanged" }), acx).unwrap();
    }
    let others = a.read_with(acx, |ws, cx| {
        let lib = ws.lib(cx);
        lib.roots().iter().copied().filter(|&id| id != other).map(|id| (id, lib.get(id).cloned())).collect::<Vec<_>>()
    });
    let loads = crate::persistence::LOADS.with(|n| n.get());
    fake.tool("write_note");
    let r = call("write_note", serde_json::json!({ "id_or_slug": slug, "markdown": "SYNC TEST the AI's line" }), acx);
    assert!(r.is_ok(), "{r:?}");
    bcx.run_until_parked();
    assert_eq!(shown_text(&b, bcx), "SYNC TEST the AI's line", "B shows the edit at once");
    fake.reply_and_end("Done.");
    acx.run_until_parked();
    bcx.run_until_parked();
    assert_eq!(crate::persistence::LOADS.with(|n| n.get()), loads, "the library wasn't read from disk again");
    a.read_with(acx, |ws, cx| {
        for (id, doc) in &others {
            assert_eq!(ws.lib(cx).get(*id).cloned(), *doc, "the other notes are as they were");
        }
    });
    assert_eq!(shown_text(&b, bcx), "SYNC TEST the AI's line");
    assert_ne!(shown_text(&a, acx), "SYNC TEST the AI's line", "A's note is untouched");
    // And it's saved: the library on disk has it.
    let disk = crate::persistence::load().unwrap();
    assert_eq!(disk.get(other).unwrap().blocks[0].text.text, "SYNC TEST the AI's line");
}

/// The window the AI deleted a note in, and every other one showing it,
/// moves to the first note.
#[gpui::test]
fn a_note_the_ai_deletes_leaves_every_window_that_showed_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("turn-delete");
    let _turn = crate::ai_ask::tests::turn();
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let made = call("create_note", serde_json::json!({ "title": "SYNC TEST to delete" }), acx).unwrap();
    let v: serde_json::Value = serde_json::from_str(made[0]["text"].as_str().unwrap()).unwrap();
    let id = learning_skills_core::DocId(v["id"].as_u64().unwrap());
    b.update_in(bcx, |ws, window, cx| ws.open(id, window, cx));
    bcx.run_until_parked();
    // Asked first, then answered yes, as the card does.
    let (reply, got) = std::sync::mpsc::channel();
    let ask = gpui::TestAppContext::update(acx, |cx| {
        crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("delete_note", serde_json::json!({ "id_or_slug": id.0.to_string() }), reply), cx)
    });
    let ask = ask.expect("a delete asks");
    a.update_in(acx, |ws, window, cx| {
        crate::ai_ask::settle(ask, crate::ai_ask::Answer::Yes, |tool, args| crate::ai_ask::AskHost::apply_answered(ws, tool, args, window, cx));
    });
    acx.run_until_parked();
    bcx.run_until_parked();
    assert!(got.recv().unwrap().is_ok());
    assert_ne!(b.read_with(bcx, |ws, _| ws.current), Some(id), "B left the deleted note");
    assert!(b.read_with(bcx, |ws, cx| ws.current.is_some_and(|c| ws.lib(cx).contains(c))));
}

/// The bridge's store work stays on the main thread (agent-speed.md,
/// phase 2, part 2): a search and a read on a library of the owner's
/// size, during a turn, each hold it under a frame's 50 ms. A search with
/// few hits walks every note: 4-12 ms optimized, 62-83 ms unoptimized, so
/// this runs in optimized builds only:
/// `cargo test --profile quick -p learning-skills-app -- turn_apply`.
#[gpui::test]
#[cfg_attr(debug_assertions, ignore = "times the main thread: optimized builds only (--profile quick)")]
fn a_search_and_a_read_during_a_turn_hold_the_main_thread_under_50_ms(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("turn-big-library");
    let _turn = crate::ai_ask::tests::turn();
    let (a, acx) = open(cx);
    let mut lib = learning_skills_core::Library::default();
    crate::speed_library::fill(&mut lib, crate::speed_library::NOTES, &dir.0.join("assets"));
    // Saved, as a library loaded from disk is: nothing dirty.
    crate::persistence::save_changes(&mut lib);
    let slug = lib.slug(lib.children(lib.roots()[7])[3]).unwrap().to_string();
    a.update(acx, |ws, cx| ws.shared.update(cx, |s, _| s.library = lib));
    let _fake = Fake::queue(crate::app::Provider::Claude, &a, acx);
    a.update_in(acx, |ws, window, cx| {
        ws.set_agent_text("Find my note about interleaving.", cx);
        ws.send_agent_message(window, cx);
    });
    acx.run_until_parked();
    for (tool, args) in [
        ("search", serde_json::json!({ "query": "interleaving note 1234" })),
        ("read_note", serde_json::json!({ "id_or_slug": slug })),
    ] {
        let (reply, got) = std::sync::mpsc::channel();
        let took = gpui::TestAppContext::update(acx, |cx| {
            let t = std::time::Instant::now();
            crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(tool.to_string(), args, reply), cx);
            t.elapsed()
        });
        assert!(got.recv().unwrap().is_ok(), "{tool}");
        eprintln!("{tool}: {took:?} on the main thread");
        assert!(took < std::time::Duration::from_millis(50), "{tool} held the main thread {took:?}");
    }
}
