//! The AI panel's composer: a right-click (or Control-click) opens Cut,
//! Copy, Paste and Select All (right-click-menus.md), each doing what its
//! key does.

use crate::app::Workspace;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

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
    (crate::persistence::TestDir::new(&format!("composer-menu-{name}")), look)
}

fn menu(cx: &mut VisualTestContext, control: bool) {
    let p = cx.debug_bounds("agent-field-box").expect("the composer").center();
    let (button, mods) = if control { (MouseButton::Left, Modifiers::control()) } else { (MouseButton::Right, Modifiers::none()) };
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_mouse_down(p, button, mods);
    cx.simulate_mouse_up(p, button, mods);
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let b = cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} is shown"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn text(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.agent_text(cx))
}

/// Select All, then Copy: his words on the clipboard.
#[gpui::test]
fn select_all_then_copy_from_the_composer_s_menu(cx: &mut TestAppContext) {
    let _g = guard("copy");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.set_agent_text("What links here?", cx));
    cx.run_until_parked();
    menu(cx, false);
    for item in ["field-menu-cut", "field-menu-copy", "field-menu-paste", "field-menu-select-all"] {
        assert!(cx.debug_bounds(item).is_some(), "{item}");
    }
    click(cx, "field-menu-select-all");
    assert!(cx.debug_bounds("field-menu-copy").is_none(), "an item closes the menu");
    menu(cx, true);
    click(cx, "field-menu-copy");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("What links here?"));
    assert_eq!(text(&ws, cx), "What links here?");
}

/// Cut takes the words out to the clipboard; Paste puts them back.
#[gpui::test]
fn cut_and_paste_from_the_composer_s_menu(cx: &mut TestAppContext) {
    let _g = guard("cut");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.set_agent_text("Summarise this note", cx));
    cx.run_until_parked();
    menu(cx, false);
    click(cx, "field-menu-select-all");
    menu(cx, false);
    click(cx, "field-menu-cut");
    assert_eq!(text(&ws, cx), "");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("Summarise this note"));
    menu(cx, false);
    click(cx, "field-menu-paste");
    assert_eq!(text(&ws, cx), "Summarise this note");
}

/// Esc closes it, and typing goes on in the composer.
#[gpui::test]
fn escape_closes_the_composer_s_menu(cx: &mut TestAppContext) {
    let _g = guard("esc");
    let (ws, cx) = open(cx);
    menu(cx, false);
    assert!(cx.debug_bounds("field-menu-paste").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("field-menu-paste").is_none());
    cx.simulate_input("Hi");
    assert_eq!(text(&ws, cx), "Hi");
}

/// The menu's keys are the text field's own, read from its bindings.
#[gpui::test]
fn the_field_menu_shows_the_keys_that_are_bound(cx: &mut TestAppContext) {
    use crate::design::menu::hint_shown;
    use crate::design::text_field::{Copy, Cut, Paste, SelectAll};
    use crate::shortcuts_tests::drawn;
    let _g = guard("keys");
    let (_ws, cx) = open(cx);
    menu(cx, false);
    let key = |cx: &mut VisualTestContext, a: &dyn gpui::Action| cx.update(|_, cx| crate::shortcuts::key_of(a, cx)).map(|k| k.to_string());
    for (id, action) in [("field-menu-cut", &Cut as &dyn gpui::Action), ("field-menu-copy", &Copy), ("field-menu-paste", &Paste), ("field-menu-select-all", &SelectAll)] {
        let bound = key(cx, action);
        assert!(bound.is_some(), "{id} has a key");
        assert_eq!(hint_shown(id), Some(bound), "{id}");
    }
    click(cx, "field-menu-select-all");
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        cx.bind_keys([gpui::KeyBinding::new("ctrl-alt-x", Cut, Some("TextField"))]);
    });
    menu(cx, false);
    assert_eq!(hint_shown("field-menu-cut"), Some(drawn("ctrl-alt-x")), "the key bound now");
    assert_eq!(hint_shown("field-menu-copy"), Some(None), "no key bound: no hint");
}
