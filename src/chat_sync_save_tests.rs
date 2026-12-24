//! 8a: the open chat saves by its lines' uids, so a line pulled from
//! another device while the chat is open and streaming here survives the
//! next local save (`learning_skills_store::chat::save_chat_lines_in`).

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_store::chat as store;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

fn send(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

fn ev(tx: &async_channel::Sender<RunEvent>, e: RunEvent, cx: &mut VisualTestContext) {
    tx.send_blocking(e).unwrap();
    cx.run_until_parked();
}

/// (uid, text) of chat `id`'s lines, as stored and shown (clock order).
fn stored(id: i64) -> Vec<(Option<String>, String)> {
    let mut out = Vec::new();
    crate::persistence::with_conn(|c| out = store::load_chat_lines_in(c, id).unwrap().into_iter().map(|(u, l)| (u, l.text)).collect());
    out
}

#[gpui::test]
fn a_line_pulled_while_the_chat_streams_survives_the_next_save(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-sync-save");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::with_conn(|c| {
        store::migrate_chat_sync(c).unwrap();
    });
    let (ws, cx) = open(cx);
    // A first turn, saved.
    let tx = send(&ws, "SYNC TEST first", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST one".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    assert_eq!(stored(id).len(), 2);
    // A second, streaming: meanwhile another device's line arrives.
    let tx = send(&ws, "SYNC TEST second", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST two, so far".into())), cx);
    // As the apply will: made just after the last line seen here, and the
    // clock here moves past it (`log::observe`).
    crate::persistence::with_conn(|c| {
        let last: String = c.query_row("SELECT MAX(hlc) FROM chat_lines WHERE chat_id = ?", [id], |r| r.get(0)).unwrap();
        let last = learning_skills_store::hlc::Hlc::parse(&last).unwrap();
        let hlc = learning_skills_store::hlc::Hlc { wall_ms: last.wall_ms, counter: last.counter + 1, device: "other".into() }.to_string();
        learning_skills_store::log::observe(c, &hlc).unwrap();
        c.execute(
            "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc) VALUES (?1, (SELECT MAX(seq) + 1 FROM chat_lines WHERE chat_id = ?1), 'assistant', 'SYNC TEST from the other device', 'from-other', ?2)",
            rusqlite::params![id, hlc],
        )
        .unwrap();
    });
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta(" and done.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let texts: Vec<String> = stored(id).into_iter().map(|(_, t)| t).collect();
    assert!(texts.contains(&"SYNC TEST from the other device".to_string()), "the pulled line survived: {texts:?}");
    assert_eq!(stored(id).iter().filter(|(u, _)| u.as_deref() == Some("from-other")).count(), 1, "once, under its uid");
    for t in ["SYNC TEST first", "SYNC TEST one", "SYNC TEST second", "SYNC TEST two, so far and done."] {
        assert!(texts.contains(&t.to_string()), "{t} kept: {texts:?}");
    }
    assert_eq!(texts.len(), 5);
    // Opened again: the chat shows it too, in clock order.
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.new_chat(cx))));
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.open_chat(id, None, cx))));
    cx.run_until_parked();
    let shown: Vec<String> = ws.read_with(cx, |ws, cx| {
        ws.chat.read(cx).agent_log.iter().map(|l| match l {
            Line::User(t) | Line::Assistant(t) | Line::System(t) | Line::Error(t) => t.clone(),
        }).collect()
    });
    assert_eq!(shown, texts);
    // A sent line sorts at its sending change's clock (decided-while-away
    // row 140, (B)): the second question went when it was asked, its reply
    // when it finished, so the line made between them sorts between them.
    assert_eq!(
        shown,
        ["SYNC TEST first", "SYNC TEST one", "SYNC TEST second", "SYNC TEST from the other device", "SYNC TEST two, so far and done."],
        "the late line between the second question and its answer"
    );
    // The same order on every device: each line this Mac sent is stored at
    // the clock its change carries, which is where another device puts
    // it, and both read in clock order.
    crate::persistence::with_conn(|c| {
        let (matched, off): (i64, i64) = c
            .query_row(
                "SELECT count(*), count(*) FILTER (WHERE l.hlc IS NOT p.hlc) FROM chat_lines l JOIN pending_changes p
                   ON json_extract(p.payload, '$.op.type') = 'ChatLineAdded' AND json_extract(p.payload, '$.op.uid') = l.uid
                 WHERE l.chat_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((matched, off), (4, 0), "every sent line stored at its change's clock");
        let sent: i64 = c
            .query_row("SELECT count(DISTINCT json_extract(payload, '$.op.uid')) FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatLineAdded'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sent, 4, "all four of this Mac's lines went");
    });
    // Another turn after opening it again: the loaded lines aren't saved
    // a second time (their uids came with them).
    let tx = send(&ws, "SYNC TEST third", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST three".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let after = stored(id);
    assert_eq!(after.len(), 7, "{after:?}");
    let uids: std::collections::HashSet<_> = after.iter().map(|(u, _)| u.clone()).collect();
    assert_eq!(uids.len(), 7, "no line twice");
}

/// A library not migrated yet saves and loads as before.
#[gpui::test]
fn an_unmigrated_library_saves_as_before(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-sync-unmigrated");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST first", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST one".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    assert_eq!(crate::persistence::load_chat(id).len(), 2);
}

/// The ops logged: (type, text) of each `ChatLineAdded`, in order.
fn sent_lines() -> Vec<(String, String)> {
    let mut out = Vec::new();
    crate::persistence::with_conn(|c| {
        out = c
            .prepare("SELECT json_extract(payload, '$.op.uid'), json_extract(payload, '$.op.text') FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatLineAdded' ORDER BY rowid")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
    });
    out
}

/// 8a, sending: a turn's question goes when it's asked; its reply goes
/// once, at its last text, when the turn ends, also when a save in the
/// middle of it had the same text. A new chat's first turn sends nothing
/// until it ends, not even the question, so no device lists it under its
/// first message mid-answer (ai-reply-saved-as-it-streams.md). Opened
/// again and continued, nothing loaded goes a second time.
#[gpui::test]
fn each_line_goes_once_when_its_turn_is_done(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-sync-send");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::with_conn(|c| {
        store::migrate_chat_sync(c).unwrap();
    });
    let (ws, cx) = open(cx);
    let tx = send(&ws, "SYNC TEST first", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST one".into())), cx);
    // Saved while it streams (as a switch to another chat does).
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    let texts = |v: Vec<(String, String)>| v.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
    assert_eq!(texts(sent_lines()), Vec::<String>::new(), "a new chat waits for its first turn's end");
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(texts(sent_lines()), ["SYNC TEST first", "SYNC TEST one"]);
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.new_chat(cx))));
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.open_chat(id, None, cx))));
    cx.run_until_parked();
    let tx = send(&ws, "SYNC TEST second", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST two".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let all = sent_lines();
    assert_eq!(texts(all.clone()), ["SYNC TEST first", "SYNC TEST one", "SYNC TEST second", "SYNC TEST two"]);
    let uids: std::collections::HashSet<_> = all.iter().map(|(u, _)| u.clone()).collect();
    assert_eq!(uids.len(), 4, "no line twice");
}

/// What a save is told: with a turn under way, the lines after its
/// question are open; who answered each line, a question its reply's.
#[gpui::test]
fn a_save_is_told_whats_open_and_who_answered(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-sync-sending");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.agent_log = vec![Line::User("q".into()), Line::Assistant("a".into()), Line::User("q2".into()), Line::Assistant("a2".into())];
            c.line_providers.insert(1, crate::app::Provider::Local);
            c.line_providers.insert(3, crate::app::Provider::Ollama);
            c.agent_streaming = true;
            assert_eq!(c.sending(), (Some(3), vec!["local", "local", "ollama", "ollama"]));
            c.agent_streaming = false;
            assert_eq!(c.sending().0, None);
            c.line_providers.clear();
            assert_eq!(c.sending().1, ["claude"; 4], "from before this run");
        })
    });
}

/// Chat sync's switch: off by default, a library opened at launch isn't
/// converted; on (`--sync-chats send`), the launch converts it after a
/// backup and sends the old chats, once.
#[gpui::test]
fn chat_sync_is_off_until_switched_on(_cx: &mut TestAppContext) {
    let d = crate::persistence::TestDir::new("chat-sync-switch");
    let db = crate::persistence::db_path();
    {
        let mut c = crate::persistence::open_at(&db).unwrap();
        store::save_chat_in(&mut c, None, "SYNC TEST old", &[learning_skills_store::chat::ChatLine::new("user", "SYNC TEST q")], 1).unwrap();
    }
    let backups = || std::fs::read_dir(&d.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".pre-chat-sync-")).count();
    crate::persistence::sync_chats_at_start(&db);
    let c = crate::persistence::open_at(&db).unwrap();
    assert!(!store::chats_synced(&c), "off: not converted");
    assert_eq!(backups(), 0, "off: no backup");
    assert_eq!(crate::persistence::sync_chats_answer("send"), Some(store::OldChats::Send));
    assert_eq!(crate::persistence::sync_chats_answer("only-new"), Some(store::OldChats::OnlyNew));
    assert_eq!(crate::persistence::sync_chats_answer("yes"), None);
    learning_skills_store::write_meta_in(&c, crate::persistence::SYNC_CHATS_KEY, "send").unwrap();
    assert_eq!(crate::persistence::sync_chats_at_start_in(&c), Ok(Some(1)));
    assert!(store::chats_synced(&c));
    assert_eq!(backups(), 1, "a backup first");
    let n: i64 = c.query_row("SELECT count(*) FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatLineAdded'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
    // The next launch: nothing more.
    assert_eq!(crate::persistence::sync_chats_at_start_in(&c), Ok(Some(0)));
    assert_eq!(backups(), 1);
    // Wired at launch, before the app starts.
    let main = include_str!("main.rs");
    let launch = &main[main.find("fn main()").unwrap()..];
    let at = launch.find("persistence::sync_chats_at_start(").expect("launch checks the switch");
    assert!(at < launch.find("gpui_platform::application()").unwrap());
}
