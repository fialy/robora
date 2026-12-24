//! Copying and selecting in the AI panel (ai-panel-text.md, part 2): his
//! message drawn so it can be selected, its copy button, and the short
//! right-click menu on a reply and on a message.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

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
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ws, cx)
}

fn guard(name: &str) -> impl Sized {
    // The look first, and let go last: the folder goes while it's held.
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("msg-menu-{name}")), look)
}

/// He asks `ask`; the reply `md` comes, and ends unless `streaming`.
/// Gives the sender, to go on with a reply that streams.
fn ask(ws: &Entity<Workspace>, ask: &str, md: &str, streaming: bool, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(ask, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(md.into()))).unwrap();
    if !streaming {
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: md.into(), is_error: false, session: None, resume_failed: false })).unwrap();
    }
    settle(cx);
    tx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..5 {
        cx.executor().advance_clock(std::time::Duration::from_millis(120));
        cx.run_until_parked();
    }
}

fn last(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len() - 1)
}

fn view(ws: &Entity<Workspace>, i: usize, cx: &mut VisualTestContext) -> Entity<crate::editor::Editor> {
    ws.read_with(cx, |ws, _| ws.reply_views.get(&i).expect("drawn by an editor").editor.clone())
}

/// The middle of bytes `r` of line `i`'s first block, in the window.
fn at(ws: &Entity<Workspace>, i: usize, r: std::ops::Range<usize>, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let ed = view(ws, i, cx);
    ed.read_with(cx, |ed, _| {
        let id = ed.core.doc.blocks[0].id;
        ed.text_cache.borrow().get(&id).expect("laid out").rects_for(r)[0].center()
    })
}

fn right_click(cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>) {
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let b = cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} is shown"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.text())
}

/// A drag over a word of the reply, then over one of his message, and ⌘C
/// each time: that word on the clipboard.
#[gpui::test]
fn a_drag_selects_in_a_reply_and_in_his_message(cx: &mut TestAppContext) {
    let _g = guard("drag");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", false, cx);
    let reply = last(&ws, cx);
    for (i, r, word) in [(reply, 6..10, "beta"), (reply - 1, 5..7, "me")] {
        let ed = view(&ws, i, cx);
        let (from, to) = ed.read_with(cx, |ed, _| {
            let id = ed.core.doc.blocks[0].id;
            let c = ed.text_cache.borrow();
            let rect = c.get(&id).expect("laid out").rects_for(r.clone())[0];
            (point(rect.origin.x + px(0.5), rect.center().y), point(rect.origin.x + rect.size.width - px(0.5), rect.center().y))
        });
        cx.simulate_mouse_move(from, None, Modifiers::none());
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(clipboard(cx).as_deref(), Some(word), "line {i}");
    }
}

/// His message is drawn as he typed it: `**` stays `**`.
#[gpui::test]
fn his_message_is_not_read_as_markdown(cx: &mut TestAppContext) {
    let _g = guard("plain");
    let (ws, cx) = open(cx);
    ask(&ws, "Is **this** bold?\nAnd # this?", "No.", false, cx);
    let i = last(&ws, cx) - 1;
    let ed = view(&ws, i, cx);
    let blocks = ed.read_with(cx, |ed, _| ed.core.doc.blocks.clone());
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].text.text, "Is **this** bold?\nAnd # this?");
    assert!(blocks[0].text.runs.iter().all(|r| !r.marks.bold));
}

/// The copy button under his message: his own words, without the line
/// naming other notes; then a check.
#[gpui::test]
fn the_copy_button_under_his_message_copies_his_words(cx: &mut TestAppContext) {
    let _g = guard("button");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        let line = learning_skills_store::chat::about_line("Other note", "What links here?");
        ws.chat.update(cx, |c, _| c.agent_log.push(Line::User(line)));
        cx.notify();
    });
    cx.run_until_parked();
    let i = last(&ws, cx);
    click(cx, Box::leak(format!("agent-copy-message-{i}").into_boxed_str()));
    assert_eq!(clipboard(cx).as_deref(), Some("What links here?"));
    assert_eq!(ws.read_with(cx, |ws, _| ws.copied_reply), Some(i), "the check");
}

/// On a reply: Copy, Copy Message and Select All; nothing that edits.
/// Select All, then Copy: the text as shown; Copy Message: the Markdown.
#[gpui::test]
fn the_menu_on_a_reply_and_on_his_message(cx: &mut TestAppContext) {
    let _g = guard("menu");
    let (ws, cx) = open(cx);
    ask(&ws, "Say it **twice**.", "**Alpha** beta.", false, cx);
    let reply = last(&ws, cx);
    for (i, shown, whole) in [(reply, "Alpha beta.", "**Alpha** beta."), (reply - 1, "Say it **twice**.", "Say it **twice**.")] {
        let p = at(&ws, i, 0..2, cx);
        right_click(cx, p);
        for item in ["msg-copy", "msg-copy-all", "msg-select-all"] {
            assert!(cx.debug_bounds(item).is_some(), "{item} on line {i}");
        }
        for item in ["ctx-cut", "ctx-paste", "ctx-format", "msg-link-open", "spell-learn"] {
            assert!(cx.debug_bounds(item).is_none(), "no {item} on line {i}");
        }
        click(cx, "msg-select-all");
        assert!(cx.debug_bounds("msg-copy-all").is_none(), "the menu closed");
        right_click(cx, p);
        click(cx, "msg-copy");
        assert_eq!(clipboard(cx).as_deref(), Some(shown), "Copy, line {i}");
        right_click(cx, p);
        click(cx, "msg-copy-all");
        assert_eq!(clipboard(cx).as_deref(), Some(whole), "Copy Message, line {i}");
    }
}

/// On a link in a reply: Open and Copy Link Address, as in a note.
#[gpui::test]
fn on_a_link_open_and_copy_link_address(cx: &mut TestAppContext) {
    let _g = guard("link");
    let (ws, cx) = open(cx);
    ask(&ws, "Where?", "See [the site](https://example.org/x) now.", false, cx);
    let i = last(&ws, cx);
    let p = at(&ws, i, 8..12, cx);
    right_click(cx, p);
    click(cx, "msg-link-copy");
    assert_eq!(clipboard(cx).as_deref(), Some("https://example.org/x"));
    right_click(cx, p);
    click(cx, "msg-link-open");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.org/x"));
    // Off the link: no link rows.
    let p = at(&ws, i, 0..2, cx);
    right_click(cx, p);
    assert!(cx.debug_bounds("msg-link-open").is_none());
}

/// A right-click while the reply streams: the menu stays open as the
/// reply grows, and the reply goes on.
#[gpui::test]
fn a_right_click_while_a_reply_streams(cx: &mut TestAppContext) {
    let _g = guard("streams");
    let (ws, cx) = open(cx);
    let tx = ask(&ws, "Tell me.", "Part one", true, cx);
    let i = last(&ws, cx);
    let p = at(&ws, i, 0..2, cx);
    right_click(cx, p);
    assert!(cx.debug_bounds("msg-copy-all").is_some());
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(" and part two".into()))).unwrap();
    settle(cx);
    assert!(cx.debug_bounds("msg-copy-all").is_some(), "still open");
    let source = ws.read_with(cx, |ws, _| ws.reply_views.get(&i).map(|v| v.editor.clone()));
    let text = source.unwrap().read_with(cx, |ed, _| ed.core.doc.blocks[0].text.text.clone());
    assert!(text.starts_with("Part one and part two"), "{text:?}");
    let done = "Part one and part two".to_string();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: done.clone(), is_error: false, session: None, resume_failed: false })).unwrap();
    settle(cx);
    click(cx, "msg-copy-all");
    assert_eq!(clipboard(cx), Some(done));
}

/// A drag across bytes `r` of line `i`'s first block: the keys and a
/// selection in that message (a plain click puts the keys in the field,
/// ai-panel-click-focus.md).
fn drag_over(ws: &Entity<Workspace>, i: usize, r: std::ops::Range<usize>, cx: &mut VisualTestContext) {
    let ed = view(ws, i, cx);
    let (from, to) = ed.read_with(cx, |ed, _| {
        let id = ed.core.doc.blocks[0].id;
        let rect = ed.text_cache.borrow().get(&id).expect("laid out").rects_for(r)[0];
        (point(rect.origin.x + px(0.5), rect.center().y), point(rect.origin.x + rect.size.width - px(0.5), rect.center().y))
    });
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

/// ⇧F10 opens it from the keys (in the reply after a drag); Escape closes
/// it.
#[gpui::test]
fn shift_f10_opens_it_and_escape_closes_it(cx: &mut TestAppContext) {
    let _g = guard("keys");
    let (ws, cx) = open(cx);
    ask(&ws, "Hi.", "Hello there.", false, cx);
    let i = last(&ws, cx);
    drag_over(&ws, i, 0..2, cx);
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(cx.debug_bounds("msg-copy-all").is_some(), "open");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("msg-copy-all").is_none(), "closed");
    // ⌘A in it (after a drag), then ⌘C: the whole reply as shown.
    drag_over(&ws, i, 0..2, cx);
    cx.simulate_keystrokes("cmd-a cmd-c");
    assert_eq!(clipboard(cx).as_deref(), Some("Hello there."));
}

/// The composer keeps its own behaviour: no message menu there.
#[gpui::test]
fn the_composer_has_no_message_menu(cx: &mut TestAppContext) {
    let _g = guard("composer");
    let (_ws, cx) = open(cx);
    let b = cx.debug_bounds("agent-composer").expect("the composer");
    right_click(cx, b.center());
    assert!(cx.debug_bounds("msg-copy-all").is_none());
}

/// Selected into (a drag) while it streams, the reply grows (its selection goes):
/// ⇧F10 still opens the menu, at its first line.
#[gpui::test]
fn shift_f10_in_a_reply_that_grew(cx: &mut TestAppContext) {
    let _g = guard("keys-grew");
    let (ws, cx) = open(cx);
    let tx = ask(&ws, "Tell me.", "Part one", true, cx);
    let i = last(&ws, cx);
    drag_over(&ws, i, 0..2, cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(" and two".into()))).unwrap();
    settle(cx);
    assert_eq!(view(&ws, i, cx).read_with(cx, |ed, _| ed.core.sel), None, "nothing selected now");
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(cx.debug_bounds("msg-copy-all").is_some(), "open");
}

/// His message's text is drawn in the bubble's colour, as before it could
/// be selected; a reply's in the page's (they differ in the Default look).
#[gpui::test]
fn his_message_keeps_the_bubble_colour(cx: &mut TestAppContext) {
    let _g = guard("colour");
    for dark in [false, true] {
        // After the Workspace has read the library's own look.
        let (ws, cx) = open(cx);
        crate::theme::set_theme(crate::theme::Theme::Default);
        crate::theme::set_dark(dark);
        assert_ne!(crate::design::color::foreground(), crate::design::color::page_text());
        ask(&ws, "Which colour?", "This one.", false, cx);
        let reply = last(&ws, cx);
        for (i, want) in [(reply - 1, crate::design::color::foreground()), (reply, crate::design::color::page_text())] {
            let id = view(&ws, i, cx).read_with(cx, |ed, _| ed.core.doc.blocks[0].id);
            let got = crate::editor::render::DRAWN_IN.with_borrow(|m| m.get(&id).copied());
            assert_eq!(got, Some(want), "line {i}, dark {dark}");
        }
    }
    crate::theme::set_dark(false);
}

/// A finished reply's menu: Insert into Note puts it in the open note at
/// the caret, through the AI's own `edit.insert_at_cursor`, shown and
/// saved. His own message, and a reply still coming, have no such item.
#[gpui::test]
fn insert_into_note_puts_a_reply_at_the_caret(cx: &mut TestAppContext) {
    let _g = guard("insert");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.expect("a note is open"));
    let args = serde_json::json!({ "id_or_slug": id.0.to_string(), "markdown": "Hello world" });
    let r = ws.update(cx, |ws, cx| ws.apply_tool_call("write_note", &args, crate::mcp::Asked::No, cx));
    assert!(matches!(r, Ok(crate::mcp::Outcome::Done(_))));
    cx.run_until_parked();
    ask(&ws, "A word?", "big", false, cx);
    let reply = last(&ws, cx);

    // No caret in the note: the command's sentence, as a notice.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.sel = None));
    let q = at(&ws, reply, 0..3, cx);
    right_click(cx, q);
    click(cx, "msg-insert");
    let notice = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("There's no cursor in the note; nothing was changed."));
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: b, offset: 6 }));
        })
    });

    let p = at(&ws, reply - 1, 0..1, cx);
    right_click(cx, p);
    assert!(cx.debug_bounds("msg-insert").is_none(), "not on his message");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    let q = at(&ws, reply, 0..3, cx);
    right_click(cx, q);
    click(cx, "msg-insert");
    let (shown, saved) = ws.read_with(cx, |ws, cx| {
        (ws.editor.read(cx).core.doc.blocks[0].text.text.clone(), ws.lib(cx).get(id).unwrap().blocks[0].text.text.clone())
    });
    assert_eq!((shown.as_str(), saved.as_str()), ("Hello bigworld", "Hello bigworld"), "shown and saved");

    let _tx = ask(&ws, "More?", "coming", true, cx);
    let streaming = last(&ws, cx);
    let r = at(&ws, streaming, 0..3, cx);
    right_click(cx, r);
    assert!(cx.debug_bounds("msg-copy-all").is_some(), "its menu is open");
    assert!(cx.debug_bounds("msg-insert").is_none(), "not while it's still coming");
}

// Insert a selected part of a reply into the note
// (docs/tasks/insert-selection-into-note.md).

use learning_skills_core::editor::{Pos, Sel};

/// The open note, written to `md`, with the caret at the end of its block
/// `at`.
fn note_with(ws: &Entity<Workspace>, md: &str, at: usize, cx: &mut VisualTestContext) -> learning_skills_core::DocId {
    let id = ws.read_with(cx, |ws, _| ws.current.expect("a note is open"));
    let args = serde_json::json!({ "id_or_slug": id.0.to_string(), "markdown": md });
    let r = ws.update(cx, |ws, cx| ws.apply_tool_call("write_note", &args, crate::mcp::Asked::No, cx));
    assert!(matches!(r, Ok(crate::mcp::Outcome::Done(_))), "{r:?}");
    cx.run_until_parked();
    caret_at_end(ws, at, cx);
    id
}

fn caret_at_end(ws: &Entity<Workspace>, at: usize, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = &ed.core.doc.blocks[at];
            ed.core.sel = Some(Sel::caret(Pos { block: b.id, offset: b.text.text.len() }));
        })
    });
}

fn note_md(ws: &Entity<Workspace>, id: learning_skills_core::DocId, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| learning_skills_core::format::markdown::to_markdown(ws.lib(cx).get(id).unwrap()))
}

/// In reply `i`'s view: bytes `r` of its block `b` (to bytes `r2` of
/// block `b2`) selected.
fn select(ws: &Entity<Workspace>, i: usize, (b, from): (usize, usize), (b2, to): (usize, usize), cx: &mut VisualTestContext) {
    view(ws, i, cx).update(cx, |ed, cx| {
        let (x, y) = (ed.core.doc.blocks[b].id, ed.core.doc.blocks[b2].id);
        ed.core.sel = Some(Sel { anchor: Pos { block: x, offset: from }, caret: Pos { block: y, offset: to } });
        cx.notify();
    });
    cx.run_until_parked();
}

/// Right-click on reply `i` (on its first word), then its insert item.
fn insert_from(ws: &Entity<Workspace>, i: usize, cx: &mut VisualTestContext) {
    let p = at(ws, i, 0..1, cx);
    right_click(cx, p);
    click(cx, "msg-insert");
}

fn note_notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone())
}

const REPLY: &str = "One **two** three.\n\nSecond para.";

/// 1. Part of a paragraph, bold kept; the rest of the reply stays out.
#[gpui::test]
fn a_selected_part_goes_in_with_its_marks(cx: &mut TestAppContext) {
    let _g = guard("insel-part");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    select(&ws, reply, (0, 4), (0, 13), cx);
    let p = at(&ws, reply, 0..1, cx);
    right_click(cx, p);
    assert_eq!(view(&ws, reply, cx).read_with(cx, |ed, _| ed.insert_item()), ("Insert Selection into Note", true));
    click(cx, "msg-insert");
    let md = note_md(&ws, id, cx);
    assert!(md.contains("SYNC TEST start**two** three"), "{md}");
    assert!(!md.contains("One") && !md.contains("Second"), "{md}");
    assert_eq!(note_notice(&ws, cx).as_deref(), Some("Inserted at the cursor."));
}

/// 2. A whole second paragraph: exactly it, as its own block.
#[gpui::test]
fn a_whole_paragraph_goes_in_as_its_block(cx: &mut TestAppContext) {
    let _g = guard("insel-para");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start\n\nSYNC TEST end", 0, cx);
    // An empty paragraph after the first, the caret in it.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.split()));
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    select(&ws, reply, (1, 0), (1, 12), cx);
    insert_from(&ws, reply, cx);
    let blocks: Vec<String> = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect());
    assert_eq!(blocks, ["SYNC TEST start", "Second para.", "SYNC TEST end"], "{}", note_md(&ws, id, cx));
}

/// 3. No selection: "Insert into Note", the whole reply, as before.
#[gpui::test]
fn without_a_selection_the_whole_reply_goes_in(cx: &mut TestAppContext) {
    let _g = guard("insel-whole");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    view(&ws, reply, cx).update(cx, |ed, _| ed.core.sel = None);
    let p = at(&ws, reply, 0..1, cx);
    right_click(cx, p);
    assert_eq!(view(&ws, reply, cx).read_with(cx, |ed, _| ed.insert_item()), ("Insert into Note", true));
    click(cx, "msg-insert");
    let md = note_md(&ws, id, cx);
    assert!(md.contains("One **two** three.") && md.contains("Second para."), "{md}");
}

/// 4. No note open: greyed, with its reason.
#[gpui::test]
fn with_no_note_open_the_item_is_greyed(cx: &mut TestAppContext) {
    let _g = guard("insel-none");
    let (ws, cx) = open(cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.current = None;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.current.is_none()));
    select(&ws, reply, (0, 4), (0, 13), cx);
    let p = at(&ws, reply, 0..1, cx);
    right_click(cx, p);
    assert_eq!(view(&ws, reply, cx).read_with(cx, |ed, _| ed.insert_item()), ("Insert Selection into Note", false));
    assert_eq!(crate::editor::INSERT_NEEDS_NOTE, "Open a note first");
}

/// 5 and 11. One ⌘Z in the note takes exactly it back; with the keys in
/// the panel ⌘Z leaves the note.
#[gpui::test]
fn one_undo_in_the_note_and_none_from_the_panel(cx: &mut TestAppContext) {
    let _g = guard("insel-undo");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    let before = note_md(&ws, id, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    select(&ws, reply, (0, 4), (0, 13), cx);
    insert_from(&ws, reply, cx);
    let after = note_md(&ws, id, cx);
    assert_ne!(after, before);
    // The keys are in the panel still, the selection kept.
    assert!(view(&ws, reply, cx).read_with(cx, |ed, _| ed.core.sel.is_some_and(|s| !s.is_collapsed())), "the selection stays");
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(note_md(&ws, id, cx), after, "⌘Z in the panel leaves the note");
    ws.update_in(cx, |ws, window, cx| window.focus(&gpui::Focusable::focus_handle(ws.editor.read(cx), cx), cx));
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.save_current(cx));
    assert_eq!(note_md(&ws, id, cx), before, "one ⌘Z in the note");
}

/// 6 and 12. Into a note locked from AI: it goes in, nothing goes to the
/// AI, and the next turn still has the note withheld.
#[gpui::test]
fn into_a_locked_note_and_the_next_turn_withholds_it(cx: &mut TestAppContext) {
    let _g = guard("insel-locked");
    let (ws, cx) = open(cx);
    // Words only the note holds: never in a prompt once it's locked.
    let id = note_with(&ws, "SYNC TEST start NOTE-ONLY-WORDS", 0, cx);
    ask(&ws, "Say it?", "INSERTED-WORDS here.", false, cx);
    let reply = last(&ws, cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[id], true).unwrap());
    caret_at_end(&ws, 0, cx);
    let sent = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len());
    select(&ws, reply, (0, 0), (0, 14), cx);
    insert_from(&ws, reply, cx);
    assert!(note_md(&ws, id, cx).contains("INSERTED-WORDS"));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len()), sent, "nothing to the AI");
    ask(&ws, "And now?", "ok", false, cx);
    let prompt = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap_or_default());
    assert_eq!(prompt.matches("NOTE-ONLY-WORDS").count(), 0, "the locked note never goes: {prompt}");
    assert!(prompt.contains(crate::ai_lock::LOCKED_OPEN), "{prompt}");
    // The reply itself is in the history where a prompt carries it; the
    // locked note never adds its copy.
    assert!(prompt.matches("INSERTED-WORDS").count() <= 1, "only the reply itself, never the note: {prompt}");
}

/// 7. The caret's paragraph gone since (a sync): at the note's end, said.
#[gpui::test]
fn a_stale_caret_inserts_at_the_end(cx: &mut TestAppContext) {
    let _g = guard("insel-stale");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST one\n\nSYNC TEST two", 0, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    // As a sync would: the caret's block taken away under it.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| _ = ed.core.doc.blocks.remove(0)));
    select(&ws, reply, (1, 0), (1, 12), cx);
    insert_from(&ws, reply, cx);
    let blocks: Vec<String> = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect());
    assert_eq!(blocks.last().map(String::as_str), Some("Second para."), "{blocks:?}");
    assert_eq!(note_notice(&ws, cx).as_deref(), Some("Inserted at the end: the cursor\u{2019}s paragraph changed."));
}

/// 8. Two panes, the second focused: into its note only.
#[gpui::test]
fn into_the_focused_panes_note(cx: &mut TestAppContext) {
    let _g = guard("insel-panes");
    let (ws, cx) = open(cx);
    let first = note_with(&ws, "SYNC TEST first", 0, cx);
    let second = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST second", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.split_with(second, crate::app::panes::Side::Right, window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(second));
    note_with(&ws, "SYNC TEST second body", 0, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    select(&ws, reply, (0, 4), (0, 13), cx);
    insert_from(&ws, reply, cx);
    assert!(note_md(&ws, second, cx).contains("**two** three"));
    assert!(!note_md(&ws, first, cx).contains("two"));
}

/// 9. Taken when the menu opens: changed afterwards, what goes in is
/// what was selected then.
#[gpui::test]
fn what_goes_in_is_taken_when_the_menu_opens(cx: &mut TestAppContext) {
    let _g = guard("insel-taken");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    select(&ws, reply, (0, 4), (0, 13), cx);
    let p = at(&ws, reply, 0..1, cx);
    right_click(cx, p);
    // Before the click: another part selected.
    view(&ws, reply, cx).update(cx, |ed, _| {
        let b = ed.core.doc.blocks[1].id;
        ed.core.sel = Some(Sel { anchor: Pos { block: b, offset: 0 }, caret: Pos { block: b, offset: 6 } });
    });
    click(cx, "msg-insert");
    let md = note_md(&ws, id, cx);
    assert!(md.contains("**two** three") && !md.contains("Second"), "{md}");
}

/// 10. AI-made picture names and placeholders at the boundary: a name
/// outside `assets/` is no picture, its alt kept as words; a locked
/// note's placeholder is plain words; a picture in `assets/` stays one.
#[gpui::test]
fn picture_names_and_placeholders_are_checked(cx: &mut TestAppContext) {
    let _g = guard("insel-boundary");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    let assets = crate::persistence::assets_dir();
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("pic.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let md = "Up by [[link not shown 1]].\n\n![alpha](../../x.png)\n\n![beta](/etc/x.png)\n\n![gamma](pic.png)";
    ask(&ws, "Say it?", md, false, cx);
    let reply = last(&ws, cx);
    view(&ws, reply, cx).update(cx, |ed, _| ed.core.select_all());
    insert_from(&ws, reply, cx);
    let doc = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().clone());
    let pictures: Vec<String> = doc.blocks.iter().filter_map(|b| match &b.kind {
        learning_skills_core::BlockKind::Image { src, .. } => Some(src.clone()),
        _ => None,
    }).collect();
    let out = note_md(&ws, id, cx);
    assert_eq!(pictures, ["pic.png"], "{out}");
    assert!(!out.contains("x.png") && !out.contains("../") && !out.contains("/etc"), "{out}");
    assert!(out.contains("alpha") && out.contains("beta"), "the alt words kept: {out}");
    assert!(out.contains("a link not shown") && !out.contains("[[link not shown"), "{out}");
}

/// A locked note made with an old, guessable slug (`1a2`).
fn locked_old_slug(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> learning_skills_core::DocId {
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.add_with_slug("SYNC TEST SECRET TITLE", None, "1a2").unwrap();
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[id], true).unwrap());
    id
}

/// A reply naming a locked note's old slug, put into a note the AI reads:
/// the locked note's title isn't written there (the reviewer's point 1).
#[gpui::test]
fn a_reply_never_writes_a_locked_notes_title(cx: &mut TestAppContext) {
    let _g = guard("insel-title");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    locked_old_slug(&ws, cx);
    ask(&ws, "Which?", "See [[1a2]] there.", false, cx);
    let reply = last(&ws, cx);
    caret_at_end(&ws, 0, cx);
    view(&ws, reply, cx).update(cx, |ed, _| ed.core.sel = None);
    insert_from(&ws, reply, cx);
    let doc = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().clone());
    let words: String = doc.blocks.iter().map(|b| b.text.text.clone()).collect();
    assert!(words.contains("See"), "{words}");
    assert!(!words.contains("SECRET"), "{words}");
}

/// From a table's cell into the next paragraph: the table whole and the
/// words selected, never nothing (the reviewer's point 2).
#[gpui::test]
fn a_selection_from_a_cell_takes_its_table(cx: &mut TestAppContext) {
    let _g = guard("insel-cell");
    let (ws, cx) = open(cx);
    let id = note_with(&ws, "SYNC TEST start", 0, cx);
    ask(&ws, "A table?", "| a | b |\n|---|---|\n| one | two |\n\nAfter words.", false, cx);
    let reply = last(&ws, cx);
    view(&ws, reply, cx).update(cx, |ed, cx| {
        let cell = ed.core.cell_id(0, 1, 0).expect("a cell");
        let after = ed.core.doc.blocks[1].id;
        ed.core.sel = Some(Sel { anchor: Pos { block: cell, offset: 1 }, caret: Pos { block: after, offset: 5 } });
        cx.notify();
    });
    // On the paragraph's words.
    let p = view(&ws, reply, cx).read_with(cx, |ed, _| {
        let id = ed.core.doc.blocks[1].id;
        ed.text_cache.borrow().get(&id).expect("laid out").rects_for(0..1)[0].center()
    });
    right_click(cx, p);
    assert_eq!(view(&ws, reply, cx).read_with(cx, |ed, _| ed.insert_item()), ("Insert Selection into Note", true));
    click(cx, "msg-insert");
    let md = note_md(&ws, id, cx);
    assert!(md.contains("| one | two |") && md.contains("After") && !md.contains("words."), "{md}");
}

/// A selection that gave nothing: greyed with its reason, never the whole
/// reply in its place.
#[gpui::test]
fn an_empty_selection_part_is_greyed(cx: &mut TestAppContext) {
    let _g = guard("insel-empty");
    let (ws, cx) = open(cx);
    note_with(&ws, "SYNC TEST start", 0, cx);
    ask(&ws, "Say it?", REPLY, false, cx);
    let reply = last(&ws, cx);
    view(&ws, reply, cx).update(cx, |ed, _| {
        ed.insert_note_open = true;
        ed.insert_taken = Some(String::new());
    });
    assert_eq!(view(&ws, reply, cx).read_with(cx, |ed, _| ed.insert_item()), ("Insert Selection into Note", false));
}
