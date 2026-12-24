//! A change: one thing done to one note, as it travels between devices.
//! JSON, versioned (`"v": 1`). Notes are named by their `uid` (never the
//! local row id), parents too.
//!
//! A note's body travels as its block rows (`body_rows`): the exact rows
//! the `blocks` table stores, as a JSON array, so it round-trips with
//! nothing lost. (The per-note XML `docs/FORMAT.md` mentions is no longer
//! how bodies are stored.)

use serde::{Deserialize, Serialize};

/// The payload format version this build writes and reads.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub v: u32,
    /// A UUIDv7, unique for every change.
    pub id: String,
    /// The device that made it (`meta.device_id`), and its name (for "also
    /// edited on <device>").
    pub device: String,
    #[serde(default)]
    pub device_name: String,
    /// The note it's about, and for a body change the version it was made
    /// over: in clear, outside `op`, so the hub can check a body change
    /// against the note's current version even once `op` is encrypted.
    pub uid: String,
    #[serde(default)]
    pub base_rev: Option<i64>,
    /// Its hybrid logical clock time (`hlc::Hlc` as text).
    pub hlc: String,
    pub library_id: String,
    /// "none" for now; end-to-end encryption would name its scheme here.
    pub enc: String,
    pub op: Op,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Op {
    NoteCreated {
        uid: String,
        parent_uid: Option<String>,
        order_key: String,
        title: String,
        slug: String,
        body: String,
    },
    NoteMoved {
        uid: String,
        parent_uid: Option<String>,
        order_key: String,
    },
    NoteRenamed {
        uid: String,
        title: String,
    },
    /// A new body, made over version `base_rev` of it. The hub takes it
    /// only if that's still the note's current version (and the note's
    /// version goes up by one); otherwise it refuses it as stale, and the
    /// device merges with what it missed and pushes the merged body.
    NoteBodySet {
        uid: String,
        base_rev: i64,
        body: String,
    },
    NoteDeleted {
        uid: String,
    },
    /// A study session started on the device that made this change, which
    /// owns it: only that device changes it later.
    SessionStarted {
        uid: String,
        name: String,
        started: i64,
    },
    /// A study session's whole state, as of `rev`: the owning device's
    /// count of its changes. A device takes it only if `rev` is newer than
    /// what it has, so an old or repeated one changes nothing.
    SessionUpdated {
        uid: String,
        rev: i64,
        name: String,
        ended: Option<i64>,
        paused_ms: i64,
        paused_at: Option<i64>,
    },
    /// A note (`kind` "note", `key` its slug) or file visited in session
    /// `session_uid`. `uid` is the visit's own id: applied twice, it's
    /// still one visit.
    ItemVisited {
        uid: String,
        session_uid: String,
        ts: i64,
        kind: String,
        key: String,
        label: String,
    },
    /// Synced chats (8a, `docs/tasks/ios-chat.md` "the ops on the wire").
    /// A chat begun here (`created` in ms).
    ChatCreated {
        uid: String,
        created: i64,
    },
    /// A final line of chat `chat_uid`; a line over `CHAT_PART_MAX` goes
    /// as `parts` ops under one line `uid`, `part` 1..=`parts`.
    ChatLineAdded {
        uid: String,
        chat_uid: String,
        kind: String,
        text: String,
        ts: i64,
        provider: String,
        part: u32,
        parts: u32,
    },
    /// Only when the user renames a chat.
    ChatRenamed {
        uid: String,
        title: String,
    },
    /// `lines`: how many of the chat's whole lines the deleting device
    /// had. The hub refuses it as stale if it stores more (the owner's
    /// yes to the amendment in ios-chat.md), so a delete never hides a
    /// line it didn't see.
    ChatDeleted {
        uid: String,
        lines: u32,
    },
    /// AI access (0a, `docs/design/ai-locks-sync.md` §2): note `uid` gets
    /// mark `mark` at `level` ("none", "hands_off" or "locked"), and the
    /// marks in `covers` (those the device saw on it) are covered.
    NoteAiAccessSet {
        uid: String,
        mark: String,
        level: String,
        covers: Vec<String>,
    },
}

/// A chat line's part, at most (bytes of UTF-8).
pub const CHAT_PART_MAX: usize = 256 * 1024;
/// A line you send, at most (bytes of UTF-8): what the phone's engine
/// takes (`send_line`) and the relay takes (`MESSAGE_MAX`), one number so
/// a line one accepts the other never refuses.
pub const CHAT_SEND_MAX: usize = 32 * 1024;
/// A chat's title, at most (characters).
pub const CHAT_TITLE_MAX: usize = 200;
/// What a chat line can be.
pub const CHAT_LINE_KINDS: &[&str] = &["user", "assistant", "system", "error"];
/// Who answered.
pub const CHAT_PROVIDERS: &[&str] = &["claude", "ollama", "key", "credits", "local"];

/// Every `Op` type this build reads (the `type` field of its JSON).
pub const KNOWN_TYPES: &[&str] = &[
    "NoteCreated",
    "NoteMoved",
    "NoteRenamed",
    "NoteBodySet",
    "NoteDeleted",
    "SessionStarted",
    "SessionUpdated",
    "ItemVisited",
    "ChatCreated",
    "ChatLineAdded",
    "ChatRenamed",
    "ChatDeleted",
    "NoteAiAccessSet",
];

/// The chat ops' types: pushed only to a hub that reads them (`hello`'s
/// `"chats": 1`).
pub const CHAT_TYPES: &[&str] = &["ChatCreated", "ChatLineAdded", "ChatRenamed", "ChatDeleted"];

/// The AI-access op's types: pushed only to a hub that reads them
/// (`hello`'s `"ai_access": 1`).
pub const AI_ACCESS_TYPES: &[&str] = &["NoteAiAccessSet"];

/// A payload as this build reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Known(Box<Change>),
    /// A change from a newer build: a `type` this one doesn't know, or a
    /// newer `v`. Sync stops here, without moving past it, until the app
    /// is updated. Holds what to name (the type, or `v<n>`).
    Unknown(String),
    /// Not a change this build can read: a known type with fields it
    /// can't parse, or not a change at all. Sync stops here too.
    Bad,
}

impl Op {
    pub fn uid(&self) -> &str {
        match self {
            Op::NoteCreated { uid, .. }
            | Op::NoteMoved { uid, .. }
            | Op::NoteRenamed { uid, .. }
            | Op::NoteBodySet { uid, .. }
            | Op::NoteDeleted { uid }
            | Op::SessionStarted { uid, .. }
            | Op::SessionUpdated { uid, .. }
            | Op::ChatCreated { uid, .. }
            | Op::ChatRenamed { uid, .. }
            | Op::ChatDeleted { uid, .. }
            | Op::NoteAiAccessSet { uid, .. } => uid,
            // Named by its session, so a session's changes stay in order.
            Op::ItemVisited { session_uid, .. } => session_uid,
            // Named by its chat, likewise.
            Op::ChatLineAdded { chat_uid, .. } => chat_uid,
        }
    }

    /// Short name, stored with a pending change.
    pub fn kind(&self) -> &'static str {
        match self {
            Op::NoteCreated { .. } => "created",
            Op::NoteMoved { .. } => "moved",
            Op::NoteRenamed { .. } => "renamed",
            Op::NoteBodySet { .. } => "body",
            Op::NoteDeleted { .. } => "deleted",
            Op::SessionStarted { .. } => "session",
            Op::SessionUpdated { .. } => "session_updated",
            Op::ItemVisited { .. } => "visited",
            Op::ChatCreated { .. } => "chat_created",
            Op::ChatLineAdded { .. } => "chat_line",
            Op::ChatRenamed { .. } => "chat_renamed",
            Op::ChatDeleted { .. } => "chat_deleted",
            Op::NoteAiAccessSet { .. } => "ai_access",
        }
    }

    /// A chat op.
    pub fn is_chat(&self) -> bool {
        matches!(self, Op::ChatCreated { .. } | Op::ChatLineAdded { .. } | Op::ChatRenamed { .. } | Op::ChatDeleted { .. })
    }

    /// An AI-access op (0a).
    pub fn is_ai_access(&self) -> bool {
        matches!(self, Op::NoteAiAccessSet { .. })
    }

    /// A chat or AI-access op's values within their limits (the hub checks every one;
    /// other ops: always fine here).
    pub fn check(&self) -> Result<(), String> {
        match self {
            Op::ChatLineAdded { kind, text, provider, part, parts, .. } => {
                if !CHAT_LINE_KINDS.contains(&kind.as_str()) {
                    return Err(format!("unknown line kind {kind:?}"));
                }
                if !CHAT_PROVIDERS.contains(&provider.as_str()) {
                    return Err(format!("unknown provider {provider:?}"));
                }
                if *parts == 0 || *part == 0 || part > parts {
                    return Err(format!("part {part} of {parts}"));
                }
                if text.len() > CHAT_PART_MAX {
                    return Err("a part over 256 KB".into());
                }
                Ok(())
            }
            Op::ChatRenamed { title, .. } if title.chars().count() > CHAT_TITLE_MAX => Err("a title over 200 characters".into()),
            Op::NoteAiAccessSet { uid, mark, level, covers } => {
                use crate::ai_marks::{AI_COVERS_MAX, AI_MARK_MAX, AiLevel};
                if AiLevel::from_key(level).is_none() {
                    return Err(format!("unknown AI level {level:?}"));
                }
                if covers.len() > AI_COVERS_MAX {
                    return Err(format!("over {AI_COVERS_MAX} covers"));
                }
                let bad = |s: &String| s.is_empty() || s.len() > AI_MARK_MAX;
                if bad(mark) || bad(uid) || covers.iter().any(bad) {
                    return Err("a mark or note uid empty or over 64 bytes".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl Change {
    pub fn new(id: String, device: String, device_name: String, hlc: String, library_id: String, op: Op) -> Change {
        let base_rev = match &op {
            Op::NoteBodySet { base_rev, .. } => Some(*base_rev),
            _ => None,
        };
        Change { v: VERSION, id, device, device_name, uid: op.uid().to_string(), base_rev, hlc, library_id, enc: "none".into(), op }
    }

    /// Set the version a body change is made over (envelope and op).
    /// The note body version this change was made over (a body change, or
    /// a delete: the hub checks both against the current one).
    pub fn set_base_rev(&mut self, rev: i64) {
        match &mut self.op {
            Op::NoteBodySet { base_rev, .. } => {
                *base_rev = rev;
                self.base_rev = Some(rev);
            }
            Op::NoteDeleted { .. } => self.base_rev = Some(rev),
            _ => {}
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a change serializes")
    }

    /// `None` for a payload this build can't read (a newer version, or
    /// not a change at all).
    pub fn from_json(s: &str) -> Option<Change> {
        let c: Change = serde_json::from_str(s).ok()?;
        (c.v == VERSION).then_some(c)
    }

    /// Read a payload, telling a change from a newer build (`Unknown`)
    /// apart from one that isn't a change (`Bad`).
    pub fn parse(s: &str) -> Parsed {
        Change::parse_reading(s, KNOWN_TYPES)
    }

    /// As a build that reads only the types in `known` would (`parse`;
    /// tests use an older list to stand for an older build).
    pub fn parse_reading(s: &str, known: &[&str]) -> Parsed {
        if let Some(c) = Change::from_json(s) {
            let ty = serde_json::to_value(&c.op).ok().and_then(|v| v["type"].as_str().map(String::from)).unwrap_or_default();
            if !known.contains(&ty.as_str()) {
                return Parsed::Unknown(ty);
            }
            return Parsed::Known(Box::new(c));
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(s) else { return Parsed::Bad };
        let (Some(ver), Some(ty)) = (v.get("v").and_then(|x| x.as_u64()), v.pointer("/op/type").and_then(|x| x.as_str())) else {
            return Parsed::Bad;
        };
        if ver > VERSION as u64 {
            Parsed::Unknown(format!("v{ver}"))
        } else if ver == VERSION as u64 && !known.contains(&ty) {
            Parsed::Unknown(ty.to_string())
        } else {
            Parsed::Bad
        }
    }
}

/// FNV-1a, 64-bit, as hex: a body's fingerprint. Stable across builds and
/// platforms (unlike `std`'s hasher).
pub fn hash(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
#[path = "chat_ops_tests.rs"]
mod chat_ops_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_round_trips_and_names_its_op() {
        let c = Change::new(
            "0192".into(),
            "d".into(),
            "Mac".into(),
            "1.2.d".into(),
            "lib".into(),
            Op::NoteBodySet { uid: "u".into(), base_rev: 3, body: "[]".into() },
        );
        assert_eq!((c.uid.as_str(), c.base_rev), ("u", Some(3)));
        let json = c.to_json();
        assert!(json.contains("\"type\":\"NoteBodySet\""), "{json}");
        assert!(json.contains("\"v\":1"));
        assert_eq!(Change::from_json(&json), Some(c));
        assert_eq!(Change::from_json(&json.replace("\"v\":1", "\"v\":2")), None);
        assert_eq!(Change::from_json("not json"), None);
    }

    #[test]
    fn a_change_from_a_newer_build_is_unknown_not_bad() {
        let c = Change::new("1".into(), "d".into(), "Mac".into(), "1.2.d".into(), "lib".into(), Op::NoteRenamed { uid: "u".into(), title: "t".into() });
        let json = c.to_json();
        assert_eq!(Change::parse(&json), Parsed::Known(Box::new(c)));
        let future = json.replace("\"NoteRenamed\"", "\"FlashcardAdded\"");
        assert_eq!(Change::parse(&future), Parsed::Unknown("FlashcardAdded".into()));
        assert_eq!(Change::parse(&json.replace("\"v\":1", "\"v\":2")), Parsed::Unknown("v2".into()));
        // A known type that doesn't read is broken, not newer.
        assert_eq!(Change::parse(&json.replace("\"title\"", "\"titel\"")), Parsed::Bad);
        assert_eq!(Change::parse("not json"), Parsed::Bad);
        assert_eq!(Change::parse("{\"v\":1}"), Parsed::Bad);
    }

    #[test]
    fn every_op_type_is_known() {
        let ops = [
            Op::NoteCreated { uid: "u".into(), parent_uid: None, order_key: "a".into(), title: "t".into(), slug: "s".into(), body: "[]".into() },
            Op::NoteMoved { uid: "u".into(), parent_uid: None, order_key: "a".into() },
            Op::NoteRenamed { uid: "u".into(), title: "t".into() },
            Op::NoteBodySet { uid: "u".into(), base_rev: 0, body: "[]".into() },
            Op::NoteDeleted { uid: "u".into() },
            Op::SessionStarted { uid: "s".into(), name: "n".into(), started: 1 },
            Op::SessionUpdated { uid: "s".into(), rev: 1, name: "n".into(), ended: None, paused_ms: 0, paused_at: None },
            Op::ItemVisited { uid: "i".into(), session_uid: "s".into(), ts: 1, kind: "note".into(), key: "k".into(), label: "l".into() },
            Op::NoteAiAccessSet { uid: "u".into(), mark: "m".into(), level: "locked".into(), covers: vec!["m0".into()] },
        ];
        let ops: Vec<Op> = ops.into_iter().chain(super::chat_ops_tests::ops()).collect();
        assert_eq!(ops.len(), KNOWN_TYPES.len());
        for op in ops {
            let c = Change::new("1".into(), "d".into(), "Mac".into(), "1.2.d".into(), "lib".into(), op);
            assert!(matches!(Change::parse(&c.to_json()), Parsed::Known(_)), "{}", c.to_json());
        }
    }

    #[test]
    fn hash_is_fixed() {
        assert_eq!(hash(""), "cbf29ce484222325");
        assert_ne!(hash("a"), hash("b"));
    }
}
