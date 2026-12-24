//! A click in the AI panel puts the keys in its field
//! (ai-panel-click-focus.md), on a temporary library only.

use crate::agent_panel::ClaudeEvent;
use crate::app::{Provider, Workspace};
use crate::chat::RunEvent;
use gpui::{Entity, Focusable, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ws, cx)
}

fn guard(name: &str) -> impl Sized {
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("agent-click-{name}")), look)
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..5 {
        cx.executor().advance_clock(std::time::Duration::from_millis(120));
        cx.run_until_parked();
    }
}

/// He asks `ask` and the reply `md` comes and ends.
fn ask(ws: &Entity<Workspace>, ask: &str, md: &str, cx: &mut VisualTestContext) {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(ask, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(md.into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: md.into(), is_error: false, session: None, resume_failed: false })).unwrap();
    settle(cx);
}

/// The keys back in the note's editor, and `typed` in the field.
fn keys_in_the_note_with(ws: &Entity<Workspace>, typed: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(typed, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    assert!(!field_has_keys(ws, cx));
}

fn field_has_keys(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| ws.read(cx).agent_field.focus_handle(cx).is_focused(window))
}

fn editor_has_keys(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| ws.read(cx).editor.read(cx).focus.is_focused(window))
}

fn field_text(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.agent_text(cx))
}

fn last(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.len() - 1)
}

/// Bytes `r` of line `i`'s first block: their left and right ends.
fn ends(ws: &Entity<Workspace>, i: usize, r: std::ops::Range<usize>, cx: &mut VisualTestContext) -> (Point<Pixels>, Point<Pixels>) {
    let ed = ws.read_with(cx, |ws, _| ws.reply_views.get(&i).expect("drawn by an editor").editor.clone());
    ed.read_with(cx, |ed, _| {
        let id = ed.core.doc.blocks[0].id;
        let rect = ed.text_cache.borrow().get(&id).expect("laid out").rects_for(r)[0];
        (point(rect.origin.x + px(0.5), rect.center().y), point(rect.origin.x + rect.size.width - px(0.5), rect.center().y))
    })
}

fn press(cx: &mut VisualTestContext, at: Point<Pixels>, to: Point<Pixels>, button: MouseButton) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, button, Modifiers::none());
    if to != at {
        cx.simulate_mouse_move(to, Some(button), Modifiers::none());
    }
    cx.simulate_mouse_up(to, button, Modifiers::none());
    cx.run_until_parked();
}

fn click_at(cx: &mut VisualTestContext, at: Point<Pixels>) {
    press(cx, at, at, MouseButton::Left);
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> gpui::Bounds<Pixels> {
    cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} is shown"))
}

/// A click on a message's text, on the panel's empty space, and on the
/// header's blank part each put the keys in the field, the caret after
/// what's typed (the next key goes at the end), the text kept.
#[gpui::test]
fn a_click_in_the_messages_or_empty_space_puts_the_keys_in_the_field(cx: &mut TestAppContext) {
    let _g = guard("plain");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", cx);
    let reply = last(&ws, cx);
    let word = ends(&ws, reply, 6..10, cx).0;
    let scroll = bounds(cx, "agent-scroll");
    let empty = point(scroll.center().x, scroll.origin.y + scroll.size.height - px(12.));
    let header = cx.debug_bounds("ai-chat-title").map(|b| point(b.origin.x + b.size.width + px(2.), b.center().y));
    let mut places = vec![("a message", word), ("empty space", empty)];
    places.extend(header.map(|h| ("the header", h)));
    for (what, at) in places {
        keys_in_the_note_with(&ws, "half a thought", cx);
        click_at(cx, at);
        assert!(field_has_keys(&ws, cx), "{what}: the keys in the field");
        cx.simulate_input("!");
        assert_eq!(field_text(&ws, cx), "half a thought!", "{what}: at the end, nothing lost");
    }
}

/// A drag across a message selects it and keeps it; the keys stay; ⌘C
/// copies it.
#[gpui::test]
fn a_drag_in_a_message_selects_and_keeps_the_keys(cx: &mut TestAppContext) {
    let _g = guard("drag");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", cx);
    keys_in_the_note_with(&ws, "", cx);
    let (from, to) = ends(&ws, last(&ws, cx), 6..10, cx);
    press(cx, from, to, MouseButton::Left);
    assert!(!field_has_keys(&ws, cx), "a drag isn't a click");
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("beta"));
    // A plain click elsewhere in it afterwards: the selection goes with
    // that click, and the keys come to the field.
    let at = ends(&ws, last(&ws, cx), 0..5, cx).0;
    click_at(cx, at);
    assert!(field_has_keys(&ws, cx));
}

/// The copy button copies and the keys stay where they were; nothing is
/// typed in the field.
#[gpui::test]
fn the_copy_button_copies_and_leaves_the_keys(cx: &mut TestAppContext) {
    let _g = guard("copy");
    let (ws, cx) = open(cx);
    ask(&ws, "Say hello.", "Hello there.", cx);
    keys_in_the_note_with(&ws, "kept", cx);
    // His message's copy button (shown on hover).
    let b = bounds(cx, "agent-copy-message-0");
    click_at(cx, b.center());
    assert!(!field_has_keys(&ws, cx), "a control's click");
    assert_eq!(field_text(&ws, cx), "kept");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("Say hello."));
}

/// A model picked in the model menu: the keys to the field. While a menu
/// is open, a click in the panel is the menu's.
#[gpui::test]
fn picking_a_model_puts_the_keys_in_the_field_and_an_open_menu_keeps_them(cx: &mut TestAppContext) {
    let _g = guard("menus");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", cx);
    keys_in_the_note_with(&ws, "draft", cx);
    let chip = bounds(cx, "ai-model-chip");
    click_at(cx, chip.center());
    assert!(ws.read_with(cx, |ws, _| ws.ai_header.models_menu.is_some()), "the menu opens");
    assert!(!field_has_keys(&ws, cx), "the menu's for now");
    let word = ends(&ws, last(&ws, cx), 0..5, cx).0;
    click_at(cx, word);
    assert!(!field_has_keys(&ws, cx), "a click while it's open closes it, no more");
    ws.update_in(cx, |ws, window, cx| ws.pick_model(Provider::Claude, None, window, cx));
    cx.run_until_parked();
    assert!(field_has_keys(&ws, cx), "picked: the keys in the field");
    assert_eq!(field_text(&ws, cx), "draft");
}

/// A right-click opens its menu and the keys stay.
#[gpui::test]
fn a_right_click_leaves_the_keys(cx: &mut TestAppContext) {
    let _g = guard("right");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", cx);
    keys_in_the_note_with(&ws, "", cx);
    let at = ends(&ws, last(&ws, cx), 6..10, cx).0;
    press(cx, at, at, MouseButton::Right);
    assert!(!field_has_keys(&ws, cx));
}

/// Ask About Selection still leaves the caret in the note.
#[gpui::test]
fn ask_about_selection_still_leaves_the_caret_in_the_note(cx: &mut TestAppContext) {
    use learning_skills_core::{Pos, Sel};
    let _g = guard("ask");
    let (ws, cx) = open(cx);
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST ask", None).unwrap();
            let mut b = learning_skills_core::Block::new(learning_skills_core::BlockId(7), learning_skills_core::BlockKind::Text);
            b.text = learning_skills_core::RichText::plain("Boil the water first.");
            sh.library.get_mut(id).unwrap().blocks = vec![b];
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| {
        ws.editor.update(cx, |ed, cx| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.set_sel(Sel { anchor: Pos { block, offset: 5 }, caret: Pos { block, offset: 14 } });
            cx.notify();
        });
        let f = ws.editor.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_keystrokes("cmd-l");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| !ws.asking_about.is_empty()), "asked about");
    assert!(editor_has_keys(&ws, cx) && !field_has_keys(&ws, cx), "the caret stays in the note");
}

/// With Vim keys on, a click leaves the field taking the keys as typed
/// (it has no Normal mode: it's insert mode).
#[gpui::test]
fn with_vim_keys_on_a_click_lets_him_type_at_once(cx: &mut TestAppContext) {
    let _g = guard("vim");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", cx);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.set_vim(true, false, cx)));
    keys_in_the_note_with(&ws, "", cx);
    let at = ends(&ws, last(&ws, cx), 0..5, cx).0;
    click_at(cx, at);
    assert!(field_has_keys(&ws, cx));
    cx.simulate_input("jx");
    assert_eq!(field_text(&ws, cx), "jx", "typed, not read as commands");
}

/// The composer is ringed while its field has the keys, and not after.
#[gpui::test]
fn the_composer_is_ringed_while_the_field_has_the_keys(cx: &mut TestAppContext) {
    let _g = guard("ring");
    let (ws, cx) = open(cx);
    let ringed = |_: &mut VisualTestContext| crate::agent_panel::RINGED.with(|r| r.get());
    keys_in_the_note_with(&ws, "", cx);
    assert!(!ringed(cx));
    let scroll = bounds(cx, "agent-scroll");
    click_at(cx, scroll.center());
    assert!(field_has_keys(&ws, cx) && ringed(cx), "ringed with the keys");
    keys_in_the_note_with(&ws, "", cx);
    assert!(!ringed(cx), "not after");
}

/// The field's own text: the left end of its box, where "hello" starts.
fn field_start(cx: &mut VisualTestContext) -> Point<Pixels> {
    let b = bounds(cx, "agent-field-box");
    point(b.origin.x + px(6.), b.center().y)
}

fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    for n in 1..=2 {
        cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::none(), click_count: n, first_mouse: false });
        cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::none(), click_count: n });
    }
    cx.run_until_parked();
}

fn field_selection(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.agent_field.read(cx).selected_text().to_string())
}

/// A click in the field's own text puts the caret there, not at the end,
/// with the keys in the field or not before.
#[gpui::test]
fn a_click_in_the_field_keeps_the_caret_where_it_lands(cx: &mut TestAppContext) {
    let _g = guard("in-field");
    let (ws, cx) = open(cx);
    for had_keys in [false, true] {
        keys_in_the_note_with(&ws, "hello world", cx);
        if had_keys {
            ws.update_in(cx, |ws, window, cx| ws.agent_keys_to_field(window, cx));
            cx.run_until_parked();
        }
        let at = field_start(cx);
        click_at(cx, at);
        assert!(field_has_keys(&ws, cx));
        cx.simulate_input("X");
        assert_eq!(field_text(&ws, cx), "Xhello world", "had the keys: {had_keys}");
    }
}

/// A double-click on a word in the field keeps the word selected.
#[gpui::test]
fn a_double_click_in_the_field_keeps_the_word_selected(cx: &mut TestAppContext) {
    let _g = guard("in-field-double");
    let (ws, cx) = open(cx);
    keys_in_the_note_with(&ws, "hello world", cx);
    let at = field_start(cx);
    double_click(cx, at);
    assert_eq!(field_selection(&ws, cx), "hello");
}

/// A double-click on a word in a message: the word selected there, the
/// keys not in the field, ⌘C copies it.
#[gpui::test]
fn a_double_click_in_a_message_selects_the_word(cx: &mut TestAppContext) {
    let _g = guard("double");
    let (ws, cx) = open(cx);
    ask(&ws, "Show me some words.", "Alpha beta gamma.", cx);
    keys_in_the_note_with(&ws, "", cx);
    let (from, to) = ends(&ws, last(&ws, cx), 6..10, cx);
    double_click(cx, point((from.x + to.x) / 2., from.y));
    assert!(!field_has_keys(&ws, cx));
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("beta"));
}

/// A link's sign left by a click with no release here (a link opened
/// from the keys) doesn't eat the next plain click.
#[gpui::test]
fn a_stale_link_sign_doesnt_eat_the_next_click(cx: &mut TestAppContext) {
    let _g = guard("link-stale");
    let (ws, cx) = open(cx);
    keys_in_the_note_with(&ws, "", cx);
    super::link_opened();
    let scroll = bounds(cx, "agent-scroll");
    click_at(cx, scroll.center());
    assert!(field_has_keys(&ws, cx));
}
