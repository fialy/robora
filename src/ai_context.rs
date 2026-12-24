//! `get_context` (`docs/design/ai-control.md` §1): what "this" means to
//! the AI, from one window. Plain data in, JSON out, so it's tested
//! without a window.
//!
//! A locked note never shows: open, it's only "a locked note is open"
//! (no title, slug or selection); in the tabs, "a locked note"; a link to
//! one in the selection, "locked note".

use learning_skills_core::ai_access::AiAccess;
use learning_skills_core::editor::Core;
use learning_skills_core::{DocId, Library};
use serde_json::{Value, json};

/// The selection's text, at most (bytes): past it, cut and said so.
pub const MAX_SELECTION: usize = 16 << 10;

/// What a window shows, gathered by the app.
pub struct View<'a> {
    pub current: Option<DocId>,
    /// The editor's note (the open one).
    pub core: &'a Core,
    pub tabs: Vec<DocId>,
    pub active_tab: usize,
    pub sidebar: Option<&'static str>,
    pub subtree: bool,
    pub agent: bool,
}

pub const LOCKED_OPEN: &str = "a locked note is open";
pub const LOCKED_TAB: &str = "a locked note";

pub fn context(lib: &Library, access: &AiAccess, v: &View) -> Value {
    let title = |id: DocId| learning_skills_core::links::shown_title(&lib.get(id).map(|d| d.title.text.clone()).unwrap_or_default());
    let note = match v.current {
        None => Value::Null,
        Some(id) if !access.visible(id) => json!(LOCKED_OPEN),
        Some(id) => json!({
            "id": id.0,
            "slug": lib.slug(id),
            "title": title(id),
            "hands_off": access.is_hands_off(id),
        }),
    };
    let selection = match v.current {
        Some(id) if access.visible(id) => selection(lib, access, v.core),
        _ => Value::Null,
    };
    let tabs: Vec<Value> = v
        .tabs
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let active = i == v.active_tab;
            if access.visible(id) {
                json!({ "id": id.0, "title": title(id), "active": active })
            } else {
                json!({ "title": LOCKED_TAB, "active": active })
            }
        })
        .collect();
    json!({
        "note": note,
        "selection": selection,
        "tabs": tabs,
        "panels": { "sidebar": v.sidebar, "subtree": v.subtree, "agent": v.agent },
        "trust": trust_name(access.trust),
    })
}

/// The selection's text in the short form sent with each message, at
/// most (bytes).
pub const SHORT_SELECTION: usize = 2 << 10;

/// `context`, short, on one line: sent with each message the user sends
/// (`compose_prompt`), so the AI rarely needs to call get_context. The
/// same rules for locked notes; the selection's text cut sooner.
pub fn on_screen(lib: &Library, access: &AiAccess, v: &View) -> String {
    let mut c = context(lib, access, v);
    if let Some(t) = c["selection"]["text"].as_str()
        && t.len() > SHORT_SELECTION
    {
        let cut = t.floor_char_boundary(SHORT_SELECTION);
        let more = t[cut..].chars().count();
        c["selection"]["text"] = json!(format!("{}… (cut here: {more} more characters; get_context has more)", &t[..cut]));
    }
    c.to_string()
}

/// The trust level, as the AI reads it (Settings › AI, "What the
/// assistant may change").
fn trust_name(t: learning_skills_core::ai_access::Trust) -> &'static str {
    use learning_skills_core::ai_access::Trust;
    match t {
        Trust::ReadOnly => "read_only",
        Trust::AskEach => "ask_each_time",
        Trust::EditsAllowed => "edits_allowed",
    }
}

/// The cursor's block and the selected text and blocks (ids as strings:
/// they're 63-bit, past what JSON numbers keep exactly).
fn selection(lib: &Library, access: &AiAccess, core: &Core) -> Value {
    let Some(sel) = core.sel else { return Value::Null };
    let cursor = json!({ "block": sel.caret.block.0.to_string(), "offset": sel.caret.offset });
    if sel.is_collapsed() {
        return json!({ "cursor": cursor, "text": "", "blocks": [] });
    }
    let (start, end) = core.ordered(sel);
    let blocks = &core.doc.blocks;
    let (si, ei) = (blocks.iter().position(|b| b.id == start.block), blocks.iter().position(|b| b.id == end.block));
    let mut parts: Vec<(learning_skills_core::BlockId, std::ops::Range<usize>)> = Vec::new();
    match (si, ei) {
        (Some(si), Some(ei)) => {
            for (i, b) in blocks.iter().enumerate().take(ei + 1).skip(si) {
                let from = if i == si { start.offset } else { 0 };
                let to = if i == ei { end.offset } else { b.text.text.len() };
                parts.push((b.id, from..to));
            }
        }
        // In one table cell.
        _ if start.block == end.block => parts.push((start.block, start.offset..end.offset)),
        _ => {}
    }
    let mut text = String::new();
    for (n, (id, r)) in parts.iter().enumerate() {
        let Some(t) = core.text_of(*id) else { continue };
        let r = r.start.min(t.text.len())..r.end.min(t.text.len());
        if n > 0 {
            text.push('\n');
        }
        text.push_str(&access.plain_text_in(lib, t, r));
    }
    if text.len() > MAX_SELECTION {
        let cut = text.floor_char_boundary(MAX_SELECTION);
        let more = text[cut..].chars().count();
        text.truncate(cut);
        text.push_str(&format!("… (cut here: {more} more characters; read_note has the whole note)"));
    }
    json!({
        "cursor": cursor,
        "text": text,
        "blocks": parts.iter().map(|(id, _)| id.0.to_string()).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests;
