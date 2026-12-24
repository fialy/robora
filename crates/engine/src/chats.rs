//! The phone's chats: the Chats tab and the AI sheet (shapes:
//! builder4's draft v2, 2026-12-22, agreed with builder-ios). The chats
//! are the ones chat sync (8a) brings in, and the ones made here. The
//! engine sorts and groups; Swift only draws.

use crate::{Engine, EngineError};
use learning_skills_store::chat as ch;
use rusqlite::OptionalExtension;

/// One heading in the Chats tab, with its chats, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSection {
    /// "Today", "Yesterday", "Previous 7 days" or "Older": the Mac's
    /// words (`src/sidebar.rs`, `ChatGroup`).
    pub title: String,
    pub chats: Vec<ChatRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatRow {
    /// The chat's synced id.
    pub uid: String,
    pub title: String,
    /// Its last change, Unix milliseconds.
    pub updated_ms: i64,
}

/// One chat, as the AI sheet shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatView {
    pub uid: String,
    pub title: String,
    pub items: Vec<ChatItem>,
    /// Your last line has nothing after it yet.
    pub waiting: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChatItem {
    /// Your line, in your own words (what the Mac adds about the notes
    /// it was asked about is left out).
    You { text: String },
    /// The steps between your line and the reply: "· 3 steps ▸".
    Steps { steps: Vec<ChatStep> },
    /// The assistant's answer, in Markdown.
    Reply { text: String },
    /// A quiet line.
    Notice { text: String },
    /// A turn that failed, in plain words.
    Error { text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatStep {
    /// Plain words: "Read a note".
    pub label: String,
    /// The tool's name.
    pub tool: String,
}

/// How the Mac stores a step: a system line, this, then the tool's name
/// (`src/live_steps.rs`, `TOOL_PREFIX` and `stored_line`).
const STEP_PREFIX: &str = "\u{2192} ";

const EMPTY_LINE: &str = "There's nothing to send: type a question first.";
const EMPTY_TITLE: &str = "A chat needs a name.";
const TOO_LONG: &str = "That's too long to send: keep it under 32 KB, or put the long part in a note.";

const BAD_OFFSET: &str = "The phone's time zone looks wrong: check the date and time in Settings.";

/// The furthest a real time zone is from UTC: 14 hours.
const OFFSET_MAX: i32 = 14 * 3600;

/// The most a line from the phone may be, in bytes: the relay's limit too
/// (`CHAT_SEND_MAX`), so a line taken here is never refused there.
pub(crate) const LINE_MAX: usize = learning_skills_store::change::CHAT_SEND_MAX;

/// A step's plain words. The Mac's live labels name the note too; what's
/// stored names only the tool, so these say what kind of thing it did.
pub(crate) fn step_label(tool: &str) -> String {
    match tool {
        "read_note" | "get_note" => "Read a note".into(),
        "search" | "search_notes" => "Searched your notes".into(),
        "list_notes" => "Looked through your notes".into(),
        "backlinks" => "Looked at what links here".into(),
        "current_note" | "get_context" => "Looked at the open note".into(),
        "create_note" | "add_child" => "Made a note".into(),
        "write_note" | "edit_note" => "Changed a note".into(),
        "append_to_note" => "Added to a note".into(),
        "web_search" => "Searched the web".into(),
        "web_fetch" => "Read a web page".into(),
        _ => format!("Used {tool}"),
    }
}

/// A chat's stored lines as the sheet shows them, and whether a reply is
/// still on its way. Steps in a row are one item.
pub(crate) fn items_of(lines: &[ch::ChatLine]) -> (Vec<ChatItem>, bool) {
    let mut items: Vec<ChatItem> = Vec::new();
    for l in lines {
        let item = match l.kind.as_str() {
            "user" => ChatItem::You { text: ch::own_words(&l.text).to_string() },
            "assistant" => ChatItem::Reply { text: l.text.clone() },
            "error" => ChatItem::Error { text: l.text.clone() },
            _ => match l.text.strip_prefix(STEP_PREFIX) {
                Some(tool) => {
                    let step = ChatStep { label: step_label(tool.trim()), tool: tool.trim().to_string() };
                    if let Some(ChatItem::Steps { steps }) = items.last_mut() {
                        steps.push(step);
                        continue;
                    }
                    ChatItem::Steps { steps: vec![step] }
                }
                None => ChatItem::Notice { text: l.text.clone() },
            },
        };
        items.push(item);
    }
    let waiting = lines.last().is_some_and(|l| l.kind == "user");
    (items, waiting)
}

/// The Mac's day rule (`src/sidebar.rs`, `chat_group`): by the local day,
/// today (or a clock set back), yesterday, 2-7 days ago, older.
pub(crate) fn sections_of(rows: Vec<(String, String, i64)>, now_s: i64, utc_offset_s: i32) -> Vec<ChatSection> {
    const TITLES: [&str; 4] = ["Today", "Yesterday", "Previous 7 days", "Older"];
    let day = |t: i64| (t + utc_offset_s as i64).div_euclid(86_400);
    let today = day(now_s);
    let mut out: Vec<ChatSection> = TITLES.iter().map(|t| ChatSection { title: (*t).into(), chats: Vec::new() }).collect();
    for (uid, title, updated_s) in rows {
        let group = match today - day(updated_s) {
            ..=0 => 0,
            1 => 1,
            2..=7 => 2,
            _ => 3,
        };
        out[group].chats.push(ChatRow { uid, title, updated_ms: updated_s.saturating_mul(1000) });
    }
    out.retain(|s| !s.chats.is_empty());
    out
}

pub(crate) fn id_of(conn: &rusqlite::Connection, uid: &str) -> Result<i64, EngineError> {
    if !ch::chats_synced(conn) {
        return Err(EngineError::NotFound);
    }
    conn.query_row("SELECT id FROM chats WHERE uid = ? AND deleted = 0", [uid], |r| r.get(0)).optional()?.ok_or(EngineError::NotFound)
}

pub(crate) fn view_of(conn: &rusqlite::Connection, id: i64) -> Result<ChatView, EngineError> {
    let (uid, title): (String, String) = conn.query_row("SELECT uid, title FROM chats WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let (items, waiting) = items_of(&ch::load_chat_in(conn, id)?);
    Ok(ChatView { uid, title, items, waiting })
}

impl Engine {
    /// The Chats tab: every chat, by the phone's own day
    /// (`utc_offset_s`), newest first; sections with none are left out.
    pub fn chats(&self, utc_offset_s: i32) -> Result<Vec<ChatSection>, EngineError> {
        if !(-OFFSET_MAX..=OFFSET_MAX).contains(&utc_offset_s) {
            return Err(EngineError::Other { message: BAD_OFFSET.into() });
        }
        self.with(|s| {
            if !ch::chats_synced(&s.conn) {
                return Ok(Vec::new());
            }
            let rows: Vec<(String, String, i64)> = s
                .conn
                .prepare("SELECT uid, title, updated FROM chats WHERE deleted = 0 AND uid IS NOT NULL ORDER BY updated DESC, id DESC")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            Ok(sections_of(rows, learning_skills_store::now(), utc_offset_s))
        })
    }

    /// One chat, for the AI sheet.
    pub fn open_chat(&self, uid: String) -> Result<ChatView, EngineError> {
        self.with(|s| view_of(&s.conn, id_of(&s.conn, &uid)?))
    }

    /// Your line, saved and queued for sync, then the chat as it stands.
    /// `uid` none starts a chat, named after its first line. The reply
    /// comes later (the turn is a step of its own).
    pub fn send_line(&self, uid: Option<String>, text: String) -> Result<ChatView, EngineError> {
        if text.trim().is_empty() {
            return Err(EngineError::Other { message: EMPTY_LINE.into() });
        }
        if text.len() > LINE_MAX {
            return Err(EngineError::Other { message: TOO_LONG.into() });
        }
        self.with(|s| {
            // A phone's first chat: the tables, converted for sync (on a
            // library with no chats, after its backup).
            if !ch::prepare_chat_sync(&s.conn) {
                return Err(EngineError::Other { message: "The chats couldn't be set up for sync; nothing was sent.".into() });
            }
            let (id, title, mut lines) = match &uid {
                Some(u) => {
                    let id = id_of(&s.conn, u)?;
                    let title: String = s.conn.query_row("SELECT title FROM chats WHERE id = ?", [id], |r| r.get(0))?;
                    (Some(id), title, ch::load_chat_lines_in(&s.conn, id)?)
                }
                None => (None, String::new(), Vec::new()),
            };
            lines.push((None, ch::ChatLine::new("user", &text)));
            let title = if title.is_empty() { ch::chat_title(&lines.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>()) } else { title };
            let sending = ch::Sending { open_from: None, providers: &[] };
            let (id, _) = ch::save_and_send_chat_in(&mut s.conn, id, &title, &lines, &[], learning_skills_store::now(), &sending)?;
            view_of(&s.conn, id)
        })
    }

    /// Rename a chat, synced; cut to `CHAT_TITLE_MAX` characters, as a
    /// rename syncs.
    pub fn rename_chat(&self, uid: String, title: String) -> Result<(), EngineError> {
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(learning_skills_store::change::CHAT_TITLE_MAX).collect();
        if title.is_empty() {
            return Err(EngineError::Other { message: EMPTY_TITLE.into() });
        }
        self.with(|s| {
            let id = id_of(&s.conn, &uid)?;
            Ok(ch::rename_chat_in(&s.conn, id, &title)?)
        })
    }

    /// Delete a chat, synced with the number of lines it saw.
    pub fn delete_chat(&self, uid: String) -> Result<(), EngineError> {
        self.with(|s| {
            let id = id_of(&s.conn, &uid)?;
            Ok(ch::delete_chat_in(&mut s.conn, id)?)
        })
    }
}

#[cfg(test)]
#[path = "chats_tests.rs"]
mod tests;
