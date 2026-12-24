//! A `[[slug]]` link the AI writes shows the linked note's title as its
//! words; never a locked note's (an old `1a2` slug can be guessed), on
//! every write path and in Live.

use crate::app::Workspace;
use crate::mcp::{Asked, Outcome};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use serde_json::{Value, json};

const SECRET: &str = "SYNC TEST SECRET TITLE";
const SAID: &str = "See [[1a2]] there.";

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    (ws, cx)
}

/// A readable note, open, with the caret at its end, and a note locked
/// from AI under the slug `1a2`. With `locked` false, it isn't locked.
fn notes(ws: &Entity<Workspace>, locked: bool, cx: &mut VisualTestContext) -> DocId {
    let (open, secret) = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let open = sh.library.create_note("SYNC TEST open", None).unwrap();
            let secret = sh.library.add_with_slug(SECRET, None, "1a2").unwrap();
            crate::persistence::save_changes(&mut sh.library);
            (open, secret)
        })
    });
    if locked {
        crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[secret], true).unwrap());
    }
    ws.update_in(cx, |ws, window, cx| ws.open(open, window, cx));
    cx.run_until_parked();
    let args = json!({ "id_or_slug": open.0.to_string(), "markdown": "SYNC TEST start" });
    call(ws, "write_note", &args, cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = &ed.core.doc.blocks[0];
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: b.id, offset: b.text.text.len() }));
        })
    });
    open
}

fn call(ws: &Entity<Workspace>, tool: &str, args: &Value, cx: &mut VisualTestContext) {
    let r = ws.update(cx, |ws, cx| ws.apply_tool_call(tool, args, Asked::Yes, cx));
    assert!(matches!(r, Ok(Outcome::Done(_))), "{tool}: {r:?}");
    cx.run_until_parked();
}

/// A call as Claude's comes, through the bridge: answered, and done.
fn bridged(tool: &str, args: Value, cx: &mut VisualTestContext) {
    let (reply, got) = std::sync::mpsc::channel();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(tool, args, reply), cx));
    cx.run_until_parked();
    let r = got.try_recv().expect("answered");
    assert!(r.is_ok(), "{tool}: {r:?}");
}

/// Every block's words of note `id`, as saved.
fn words(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> String {
    ws.update(cx, |ws, cx| ws.save_current(cx));
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n"))
}

/// The written words: the slug's, never the locked title; and with the
/// note not locked, its title, as before.
fn check(ws: &Entity<Workspace>, id: DocId, locked: bool, cx: &mut VisualTestContext) {
    let w = words(ws, id, cx);
    assert!(w.contains("See ") && w.contains(" there."), "{w}");
    if locked {
        assert!(!w.contains("SECRET"), "{w}");
        assert!(w.contains("1a2"), "the words as the AI wrote them: {w}");
    } else {
        assert!(w.contains(SECRET), "a note it may see shows its title: {w}");
    }
}

fn guard(name: &str) -> impl Sized + use<> {
    crate::persistence::held_test_dir(&format!("titles-{name}"))
}

fn insert_at_the_cursor_case(cx: &mut TestAppContext, locked: bool) {
    let _g = guard(&format!("cursor-{locked}"));
    let (ws, cx) = open(cx);
    let id = notes(&ws, locked, cx);
    // A command needs the window: through the bridge, as Claude's call.
    bridged("run_command", json!({ "id": "edit.insert_at_cursor", "args": { "markdown": SAID } }), cx);
    check(&ws, id, locked, cx);
}

#[gpui::test]
fn insert_at_the_cursor_locked(cx: &mut TestAppContext) {
    insert_at_the_cursor_case(cx, true);
}

#[gpui::test]
fn insert_at_the_cursor_seen(cx: &mut TestAppContext) {
    insert_at_the_cursor_case(cx, false);
}

fn write_note_case(cx: &mut TestAppContext, locked: bool) {
    let _g = guard(&format!("write-{locked}"));
    let (ws, cx) = open(cx);
    let id = notes(&ws, locked, cx);
    call(&ws, "write_note", &json!({ "id_or_slug": id.0.to_string(), "markdown": SAID }), cx);
    check(&ws, id, locked, cx);
}

#[gpui::test]
fn write_note_locked(cx: &mut TestAppContext) {
    write_note_case(cx, true);
}

#[gpui::test]
fn write_note_seen(cx: &mut TestAppContext) {
    write_note_case(cx, false);
}

fn append_and_replace_case(cx: &mut TestAppContext, locked: bool) {
    let _g = guard(&format!("append-{locked}"));
    let (ws, cx) = open(cx);
    let id = notes(&ws, locked, cx);
    call(&ws, "append_to_note", &json!({ "id_or_slug": id.0.to_string(), "markdown": SAID }), cx);
    check(&ws, id, locked, cx);
    let first = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks[0].id.0);
    call(&ws, "replace_block", &json!({ "id_or_slug": id.0.to_string(), "block": first, "markdown": SAID }), cx);
    let w = words(&ws, id, cx);
    assert!(w.starts_with("See "), "replaced: {w}");
    check(&ws, id, locked, cx);
}

#[gpui::test]
fn append_and_replace_locked(cx: &mut TestAppContext) {
    append_and_replace_case(cx, true);
}

#[gpui::test]
fn append_and_replace_seen(cx: &mut TestAppContext) {
    append_and_replace_case(cx, false);
}

fn create_note_case(cx: &mut TestAppContext, locked: bool) {
    let _g = guard(&format!("create-{locked}"));
    let (ws, cx) = open(cx);
    notes(&ws, locked, cx);
    call(&ws, "create_note", &json!({ "title": "SYNC TEST made", "markdown": SAID }), cx);
    let made = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        lib.roots().iter().copied().find(|&id| lib.get(id).is_some_and(|d| d.title.text == "SYNC TEST made")).expect("made")
    });
    check(&ws, made, locked, cx);
}

#[gpui::test]
fn create_note_locked(cx: &mut TestAppContext) {
    create_note_case(cx, true);
}

#[gpui::test]
fn create_note_seen(cx: &mut TestAppContext) {
    create_note_case(cx, false);
}

/// Live: its writes come through the bridge while it runs, the same.
#[gpui::test]
fn in_live(cx: &mut TestAppContext) {
    let _g = guard("live");
    let (ws, cx) = open(cx);
    let id = notes(&ws, true, cx);
    let (_tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.agent_streaming = true);
        ws.spawn_live_claude_pump(rx, cx);
    });
    bridged("append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": SAID }), cx);
    check(&ws, id, true, cx);
}
