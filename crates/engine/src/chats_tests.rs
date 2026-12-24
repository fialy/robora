//! The phone's chat calls (`chats.rs`), on temporary libraries.

use super::*;
use crate::blocks_tests::engine;
use learning_skills_store::chat::ChatLine;

fn line(kind: &str, text: &str) -> ChatLine {
    ChatLine::new(kind, text)
}

fn err(r: Result<impl std::fmt::Debug, EngineError>) -> String {
    r.unwrap_err().to_string()
}

const DAY: i64 = 86_400;

/// The Mac's day rule, by the phone's own day: a chat from 23:30 last
/// night is "Yesterday" at 00:30, and the offset moves the day.
#[test]
fn chats_are_grouped_by_the_phones_day_as_the_mac_does() {
    let now = 100 * DAY + 1800; // 00:30 UTC
    let rows = vec![
        ("a".to_string(), "Just now".to_string(), now - 60),
        ("b".into(), "Last night".into(), now - 3600),
        ("c".into(), "Three days".into(), now - 3 * DAY),
        ("d".into(), "A week".into(), now - 7 * DAY),
        ("e".into(), "A month".into(), now - 30 * DAY),
        ("f".into(), "Clock ahead".into(), now + DAY),
    ];
    let got = sections_of(rows.clone(), now, 0);
    let titles: Vec<(&str, Vec<&str>)> = got.iter().map(|s| (s.title.as_str(), s.chats.iter().map(|c| c.title.as_str()).collect())).collect();
    assert_eq!(
        titles,
        [
            ("Today", vec!["Just now", "Clock ahead"]),
            ("Yesterday", vec!["Last night"]),
            ("Previous 7 days", vec!["Three days", "A week"]),
            ("Older", vec!["A month"]),
        ]
    );
    assert_eq!(got[0].chats[0].updated_ms, (now - 60) * 1000);
    // Two hours ahead of UTC: 02:30 locally, and 23:30 UTC last night is
    // 01:30 today.
    let got = sections_of(rows, now, 7200);
    assert_eq!(got[0].chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Just now", "Last night", "Clock ahead"]);
    // Nothing in a group: no heading.
    assert!(sections_of(vec![], now, 0).is_empty());
}

/// Lines as the sheet shows them: your words, the steps in a row as one
/// item, the reply, notices and errors; waiting while your line is last.
#[test]
fn lines_become_the_sheets_items() {
    let lines = [
        line("user", &learning_skills_store::chat::about_line("SYNC TEST Physics", "Explain how sound and light waves differ, in two lines.")),
        line("system", "\u{2192} read_note"),
        line("system", "\u{2192} search"),
        line("system", "\u{2192} some_new_tool"),
        line("assistant", "Sound is a pressure wave."),
        line("system", "Locked from AI. From here on, the assistant no longer has what was said in your chats before."),
        line("user", "And light?"),
        line("error", "The Mac can't be reached."),
    ];
    let (items, waiting) = items_of(&lines);
    assert_eq!(
        items,
        [
            ChatItem::You { text: "Explain how sound and light waves differ, in two lines.".into() },
            ChatItem::Steps {
                steps: vec![
                    ChatStep { label: "Read a note".into(), tool: "read_note".into() },
                    ChatStep { label: "Searched your notes".into(), tool: "search".into() },
                    ChatStep { label: "Used some_new_tool".into(), tool: "some_new_tool".into() },
                ]
            },
            ChatItem::Reply { text: "Sound is a pressure wave.".into() },
            ChatItem::Notice { text: "Locked from AI. From here on, the assistant no longer has what was said in your chats before.".into() },
            ChatItem::You { text: "And light?".into() },
            ChatItem::Error { text: "The Mac can't be reached.".into() },
        ]
    );
    assert!(!waiting, "the error answered it");
    assert!(items_of(&lines[..1]).1, "your line last: waiting");
    assert!(!items_of(&lines[..5]).1);
    assert_eq!(items_of(&[]), (vec![], false));
}

/// A first line starts a chat, named after it, saved and queued for
/// sync; a second goes into the same chat. Empty lines and unknown
/// chats are refused, and nothing is saved for them.
#[test]
fn sending_a_line_starts_a_chat_and_adds_to_it() {
    let e = engine("chats-send");
    assert!(e.chats(0).unwrap().is_empty(), "a phone with no chats yet");
    assert_eq!(err(e.send_line(None, "  \n ".into())), EMPTY_LINE);
    let v = e.send_line(None, "SYNC TEST how do waves carry energy?".into()).unwrap();
    assert_eq!((v.title.as_str(), v.waiting), ("SYNC TEST how do waves carry energy?", true));
    assert_eq!(v.items, [ChatItem::You { text: "SYNC TEST how do waves carry energy?".into() }]);
    let v2 = e.send_line(Some(v.uid.clone()), "SYNC TEST and sound?".into()).unwrap();
    assert_eq!((v2.uid.as_str(), v2.title.as_str(), v2.items.len()), (v.uid.as_str(), v.title.as_str(), 2));
    assert_eq!(e.open_chat(v.uid.clone()).unwrap(), v2);
    let tab = e.chats(0).unwrap();
    assert_eq!((tab.len(), tab[0].title.as_str(), tab[0].chats.len()), (1, "Today", 1));
    assert_eq!(tab[0].chats[0].uid, v.uid);
    let queued: i64 = e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind LIKE 'chat%'", [], |r| r.get(0))?)).unwrap();
    assert!(queued >= 2, "queued for sync: {queued}");
    assert!(matches!(e.send_line(Some("no-such-chat".into()), "SYNC TEST x".into()), Err(EngineError::NotFound)));
    assert!(matches!(e.open_chat("no-such-chat".into()), Err(EngineError::NotFound)));
}

/// Renamed and deleted: the tab follows, both are queued for sync, and a
/// deleted chat can't be opened or added to.
#[test]
fn a_chat_is_renamed_and_deleted() {
    let e = engine("chats-rename-delete");
    let a = e.send_line(None, "SYNC TEST first".into()).unwrap().uid;
    let b = e.send_line(None, "SYNC TEST second".into()).unwrap().uid;
    assert_eq!(err(e.rename_chat(a.clone(), "   ".into())), EMPTY_TITLE);
    e.rename_chat(a.clone(), "  SYNC TEST   renamed ".into()).unwrap();
    assert_eq!(e.open_chat(a.clone()).unwrap().title, "SYNC TEST renamed");
    e.delete_chat(b.clone()).unwrap();
    let titles: Vec<String> = e.chats(0).unwrap().into_iter().flat_map(|s| s.chats).map(|c| c.title).collect();
    assert_eq!(titles, ["SYNC TEST renamed"]);
    assert!(matches!(e.open_chat(b.clone()), Err(EngineError::NotFound)));
    assert!(matches!(e.send_line(Some(b.clone()), "SYNC TEST more".into()), Err(EngineError::NotFound)));
    assert!(matches!(e.delete_chat(b), Err(EngineError::NotFound)));
    let kinds: Vec<String> = e
        .with(|s| Ok(s.conn.prepare("SELECT DISTINCT kind FROM pending_changes WHERE kind LIKE 'chat%' ORDER BY kind")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?))
        .unwrap();
    assert!(kinds.iter().any(|k| k.contains("delete")), "{kinds:?}");
    assert!(kinds.iter().any(|k| k.contains("rename")), "{kinds:?}");
}

/// A chat sent on one device shows on another after a sync, with its
/// lines; a line added there comes back.
#[test]
fn a_chat_from_another_device_shows_and_answers_back() {
    use learning_skills_hub::{LocalTransport, testing::fake_hub};
    let hub = fake_hub("chats-two");
    let (a, b) = (engine("chats-two-a"), engine("chats-two-b"));
    for e in [&a, &b] {
        e.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some("chats-two"))?)).unwrap();
    }
    let t = LocalTransport { hub };
    let uid = a.send_line(None, "SYNC TEST from the phone".into()).unwrap().uid;
    a.sync_via(&t, true, 800).unwrap();
    b.sync_via(&t, true, 800).unwrap();
    // A phone that got its chats by sync: already set up, so setting up
    // again changes nothing.
    let rows = |e: &Engine| -> (i64, i64) {
        e.with(|s| Ok(s.conn.query_row("SELECT (SELECT count(*) FROM chats), (SELECT count(*) FROM chat_lines)", [], |r| Ok((r.get(0)?, r.get(1)?)))?)).unwrap()
    };
    let had = rows(&b);
    assert_eq!(had, (1, 1));
    assert!(b.with(|s| Ok(learning_skills_store::chat::prepare_chat_sync(&s.conn))).unwrap());
    assert_eq!(rows(&b), had);
    let there = b.open_chat(uid.clone()).unwrap();
    assert_eq!((there.title.as_str(), there.items.len(), there.waiting), ("SYNC TEST from the phone", 1, true));
    b.send_line(Some(uid.clone()), "SYNC TEST from the iPad".into()).unwrap();
    b.sync_via(&t, true, 800).unwrap();
    a.sync_via(&t, true, 800).unwrap();
    let back = a.open_chat(uid).unwrap();
    assert_eq!(back.items.last(), Some(&ChatItem::You { text: "SYNC TEST from the iPad".into() }));
}

/// Values from Swift are bounded: a line past `LINE_MAX` is refused with
/// nothing saved or queued; a name is cut to the synced limit, between
/// letters.
#[test]
fn an_over_long_line_is_refused_and_a_long_name_is_cut() {
    let e = engine("chats-bounds");
    let queued = || -> i64 { e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0))?)).unwrap() };
    let before = queued();
    assert_eq!(err(e.send_line(None, "é".repeat(LINE_MAX / 2 + 1))), TOO_LONG);
    assert_eq!(err(e.send_line(None, " ".repeat(LINE_MAX + 1))), EMPTY_LINE, "blank first");
    assert_eq!(queued(), before, "nothing queued");
    assert!(e.chats(0).unwrap().is_empty(), "nothing saved");
    let uid = e.send_line(None, format!("SYNC TEST {}", "a".repeat(LINE_MAX - 10))).unwrap().uid;
    assert_eq!(err(e.send_line(Some(uid.clone()), "x".repeat(LINE_MAX + 1))), TOO_LONG);
    assert_eq!(e.open_chat(uid.clone()).unwrap().items.len(), 1);
    // The name a first line gives fits what a rename syncs, so the
    // phone's row and the other devices' agree.
    assert!(e.open_chat(uid.clone()).unwrap().title.chars().count() <= learning_skills_store::change::CHAT_TITLE_MAX);
    e.rename_chat(uid.clone(), "ü".repeat(learning_skills_store::change::CHAT_TITLE_MAX + 50)).unwrap();
    assert_eq!(e.open_chat(uid).unwrap().title, "ü".repeat(learning_skills_store::change::CHAT_TITLE_MAX));
}

/// The phone's offset from UTC comes from Swift: only a real one, at
/// most 14 hours either way.
#[test]
fn an_offset_beyond_14_hours_is_refused() {
    let e = engine("chats-offset");
    e.send_line(None, "SYNC TEST offset".into()).unwrap();
    for ok in [0, 14 * 3600, -14 * 3600, 5 * 3600 + 1800] {
        assert_eq!(e.chats(ok).unwrap().len(), 1, "{ok}");
    }
    for bad in [14 * 3600 + 1, -14 * 3600 - 1, 1_000_000_000, i32::MIN] {
        assert_eq!(err(e.chats(bad)), BAD_OFFSET, "{bad}");
    }
}

/// 2b, end to end: the phone sends a line and asks the Mac over the relay;
/// the Mac takes the line (`take_relay_line_in`) and answers. The line
/// then travels twice under one uid, from the phone and from the Mac. In
/// both orders of syncing, every device has the question once, then the
/// reply; the hub counts the line once; and a delete from the phone
/// afterwards counts exactly the two lines and isn't stale.
#[test]
fn a_relay_turn_is_one_question_and_one_reply_everywhere() {
    use learning_skills_hub::{LocalTransport, testing::fake_hub};
    use learning_skills_store::chat as cs;
    for mac_first in [true, false] {
        let lib = format!("relay-e2e-{mac_first}");
        let hub = fake_hub(&lib);
        let t = LocalTransport { hub: hub.clone() };
        let (phone, mac, third) = (engine(&format!("{lib}-phone")), engine(&format!("{lib}-mac")), engine(&format!("{lib}-third")));
        for e in [&phone, &mac, &third] {
            e.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some(&lib))?)).unwrap();
        }
        mac.with(|s| Ok(cs::prepare_chat_sync(&s.conn))).unwrap();
        // The phone: its line, saved and queued; then the relay post.
        let chat = phone.send_line(None, "SYNC TEST why is the sky blue?".into()).unwrap().uid;
        let (line, hlc): (String, String) = phone
            .with(|s| Ok(s.conn.query_row("SELECT uid, hlc FROM chat_lines ORDER BY seq LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))?))
            .unwrap();
        // The Mac: takes it, answers, saves as the app does.
        mac.with(|s| {
            let id = cs::take_relay_line_in(&mut s.conn, &chat, &line, "SYNC TEST why is the sky blue?", &hlc, learning_skills_store::now_ms())?.unwrap();
            let mut lines = cs::load_chat_lines_in(&s.conn, id)?;
            lines.push((None, cs::ChatLine::new("assistant", "Air scatters blue light the most.")));
            let title: String = s.conn.query_row("SELECT title FROM chats WHERE id = ?", [id], |r| r.get(0))?;
            let sending = cs::Sending { open_from: None, providers: &[] };
            cs::save_and_send_chat_in(&mut s.conn, Some(id), &title, &lines, &[], learning_skills_store::now(), &sending)?;
            Ok(())
        })
        .unwrap();
        let order: [&Engine; 3] = if mac_first { [&mac, &phone, &third] } else { [&phone, &mac, &third] };
        for _ in 0..2 {
            for e in order {
                e.sync_via(&t, true, 800).unwrap();
            }
        }
        let want = vec![ChatItem::You { text: "SYNC TEST why is the sky blue?".into() }, ChatItem::Reply { text: "Air scatters blue light the most.".into() }];
        for (who, e) in [("phone", &phone), ("mac", &mac), ("third", &third)] {
            let v = e.open_chat(chat.clone()).unwrap();
            assert_eq!((v.items.clone(), v.waiting), (want.clone(), false), "mac_first {mac_first}: {who}");
            let stored: i64 = e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM chat_lines", [], |r| r.get(0))?)).unwrap();
            assert_eq!(stored, 2, "mac_first {mac_first}: {who} stores the line once");
        }
        // What the hub counts a delete against: whole lines, by uid
        // (`Storage::chat_lines`). The question is there twice, as one.
        use learning_skills_sync::Transport;
        let log = t.pull(None, 1000).unwrap().changes;
        let copies = log.iter().filter(|p| matches!(&p.change.op, learning_skills_store::change::Op::ChatLineAdded { uid, .. } if *uid == line)).count();
        let lines: std::collections::HashSet<&str> = log
            .iter()
            .filter_map(|p| match &p.change.op {
                learning_skills_store::change::Op::ChatLineAdded { uid, chat_uid, .. } if *chat_uid == chat => Some(uid.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!((copies, lines.len()), (2, 2), "mac_first {mac_first}: the question twice at the hub, counted once");
        // A delete from the phone: it saw both lines, and the hub takes it.
        phone.delete_chat(chat.clone()).unwrap();
        let counted: String = phone
            .with(|s| Ok(s.conn.query_row("SELECT payload FROM pending_changes WHERE payload LIKE '%ChatDeleted%'", [], |r| r.get(0))?))
            .unwrap();
        assert!(counted.contains("\"lines\":2"), "mac_first {mac_first}: {counted}");
        phone.sync_via(&t, true, 800).unwrap();
        third.sync_via(&t, true, 800).unwrap();
        assert!(matches!(third.open_chat(chat.clone()), Err(EngineError::NotFound)), "mac_first {mac_first}: not stale, so deleted there too");
    }
}
