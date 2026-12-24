//! 8a's chat ops on the wire (docs/tasks/ios-chat.md, "the ops on the
//! wire"): today's envelope, `v` 1.

use super::*;

/// The types an older build (before 8a) reads.
pub const BEFORE_CHATS: &[&str] = &["NoteCreated", "NoteMoved", "NoteRenamed", "NoteBodySet", "NoteDeleted", "SessionStarted", "SessionUpdated", "ItemVisited"];

pub fn ops() -> Vec<Op> {
    vec![
        Op::ChatCreated { uid: "c1".into(), created: 1_766_260_000_000 },
        Op::ChatLineAdded {
            uid: "l1".into(),
            chat_uid: "c1".into(),
            kind: "assistant".into(),
            text: "SYNC TEST naïve café ✓ 🌳".into(),
            ts: 1_766_260_000_123,
            provider: "claude".into(),
            part: 1,
            parts: 1,
        },
        Op::ChatRenamed { uid: "c1".into(), title: "SYNC TEST trees".into() },
        Op::ChatDeleted { uid: "c1".into(), lines: 12 },
    ]
}

fn change(op: Op) -> Change {
    Change::new("x1".into(), "dev".into(), "Mac".into(), "1766260000000.0.dev".into(), "lib".into(), op)
}

#[test]
fn each_op_round_trips_byte_for_byte_in_todays_envelope() {
    for op in ops() {
        let c = change(op.clone());
        let json = c.to_json();
        let back = Change::from_json(&json).expect("reads back");
        assert_eq!(back, c);
        assert_eq!(back.to_json(), json, "byte for byte");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["v"], 1, "v stays 1");
        assert!(CHAT_TYPES.contains(&v["op"]["type"].as_str().unwrap()));
        assert!(KNOWN_TYPES.contains(&v["op"]["type"].as_str().unwrap()));
        assert!(op.is_chat());
        assert_eq!(c.uid, "c1", "named by its chat, so a chat's changes stay in order");
    }
    assert!(!Op::NoteDeleted { uid: "n".into() }.is_chat());
}

/// The wire format as written in 68d409e.
#[test]
fn the_json_is_as_written_up() {
    let line = serde_json::to_value(&ops()[1]).unwrap();
    assert_eq!(
        line,
        serde_json::json!({"type":"ChatLineAdded","uid":"l1","chat_uid":"c1","kind":"assistant","text":"SYNC TEST naïve café ✓ 🌳","ts":1_766_260_000_123_i64,"provider":"claude","part":1,"parts":1})
    );
    assert_eq!(serde_json::to_value(&ops()[0]).unwrap(), serde_json::json!({"type":"ChatCreated","uid":"c1","created":1_766_260_000_000_i64}));
    assert_eq!(serde_json::to_value(&ops()[2]).unwrap(), serde_json::json!({"type":"ChatRenamed","uid":"c1","title":"SYNC TEST trees"}));
    assert_eq!(serde_json::to_value(&ops()[3]).unwrap(), serde_json::json!({"type":"ChatDeleted","uid":"c1","lines":12}));
}

/// A delete says how many of the chat's lines it saw (the amendment the
/// owner said yes to): one without `lines` isn't a change this build reads.
#[test]
fn a_delete_without_its_line_count_is_bad() {
    let mut v: serde_json::Value = serde_json::from_str(&change(ops()[3].clone()).to_json()).unwrap();
    v["op"].as_object_mut().unwrap().remove("lines");
    assert_eq!(Change::parse(&v.to_string()), Parsed::Bad);
}

#[test]
fn an_older_build_reads_each_as_unknown() {
    for op in ops() {
        let json = change(op).to_json();
        let ty = serde_json::from_str::<serde_json::Value>(&json).unwrap()["op"]["type"].as_str().unwrap().to_string();
        assert_eq!(Change::parse_reading(&json, BEFORE_CHATS), Parsed::Unknown(ty.clone()), "{ty}");
        assert!(matches!(Change::parse(&json), Parsed::Known(_)), "{ty}: this build reads it");
    }
    // A note change is unchanged for the older build.
    let note = change(Op::NoteRenamed { uid: "n".into(), title: "t".into() }).to_json();
    assert!(matches!(Change::parse_reading(&note, BEFORE_CHATS), Parsed::Known(_)));
}

#[test]
fn the_limits_are_checked() {
    let line = |kind: &str, provider: &str, part: u32, parts: u32, text: String| Op::ChatLineAdded { uid: "l".into(), chat_uid: "c".into(), kind: kind.into(), text, ts: 1, provider: provider.into(), part, parts };
    assert!(line("user", "ollama", 1, 1, "hi".into()).check().is_ok());
    assert!(line("user", "key", 3, 3, "é".repeat(CHAT_PART_MAX / 2)).check().is_ok(), "256 KB exactly");
    assert!(line("user", "credits", 1, 1, "x".repeat(CHAT_PART_MAX + 1)).check().is_err(), "over 256 KB");
    assert!(line("tool", "claude", 1, 1, "x".into()).check().is_err(), "kind");
    assert!(line("user", "gpt", 1, 1, "x".into()).check().is_err(), "provider");
    assert!(line("user", "claude", 0, 1, "x".into()).check().is_err(), "part 0");
    assert!(line("user", "claude", 2, 1, "x".into()).check().is_err(), "part past parts");
    assert!(line("user", "claude", 1, 0, "x".into()).check().is_err(), "no parts");
    assert!(Op::ChatRenamed { uid: "c".into(), title: "é".repeat(CHAT_TITLE_MAX) }.check().is_ok(), "200 characters");
    assert!(Op::ChatRenamed { uid: "c".into(), title: "é".repeat(CHAT_TITLE_MAX + 1) }.check().is_err());
}

/// A chat with another AI on this Mac (desktop's 2n) syncs too, marked
/// "local" (the owner's answer (c), 2026-12-22); any other provider is
/// still refused.
#[test]
fn a_line_from_an_ai_on_this_mac_is_local() {
    let line = |provider: &str| Op::ChatLineAdded { uid: "l".into(), chat_uid: "c".into(), kind: "assistant".into(), text: "SYNC TEST".into(), ts: 1, provider: provider.into(), part: 1, parts: 1 };
    assert_eq!(line("local").check(), Ok(()));
    assert!(line("elsewhere").check().is_err());
}
