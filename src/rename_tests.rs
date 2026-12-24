//! Renaming in place (docs/tasks/rename-in-place.md): the title becomes
//! editable where it is, with no box, all of it selected; a double-click
//! on a row starts it.

use super::Workspace;
use gpui::{
    Bounds, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext,
};
use learning_skills_core::DocId;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    cx.debug_bounds(Box::leak(selector.to_string().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// A press and release at `at`, the `n`th click in a row.
fn click(cx: &mut VisualTestContext, at: Point<Pixels>, n: usize) {
    let modifiers = Modifiers::none();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: n, first_mouse: false });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: n });
    cx.run_until_parked();
}

fn current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    ws.read_with(cx, |ws, _| ws.current.expect("a note is shown"))
}

fn field_text(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    let field = ws.read_with(cx, |ws, _| ws.rename_field.entity_id());
    format!("text-field-{field}")
}

/// The field's text starts where the row's title did (same x, same
/// vertical centre, so the same baseline), and the row keeps its height.
#[gpui::test]
fn a_row_rename_sits_where_the_title_was(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("rename-in-place");
    let (ws, cx) = open(cx);
    let id = current(&ws, cx);
    let row = bounds(cx, &format!("doc-row-{}", id.0));
    let title = bounds(cx, &format!("row-title-{}", id.0));
    let text_x = title.origin.x + gpui::px(crate::sidebar::ICON_GAP);
    ws.update_in(cx, |ws, window, cx| ws.start_rename(id, Some(crate::sidebar::Slot::Tree), window, cx));
    cx.run_until_parked();
    let sel = field_text(&ws, cx);
    let text = bounds(cx, &sel);
    let row_now = bounds(cx, &format!("doc-row-{}", id.0));
    let dx = (text.origin.x - text_x).abs();
    let dy = (text.center().y - title.center().y).abs();
    assert!(dx <= gpui::px(0.5), "same x: off by {dx:?}");
    assert!(dy <= gpui::px(0.5), "same centre: off by {dy:?}");
    assert_eq!(row_now.size.height, row.size.height, "the row keeps its height");
}

/// The field draws no fill, border, rounding or padding.
#[gpui::test]
fn the_rename_field_draws_no_box(_cx: &mut TestAppContext) {
    use gpui::Styled as _;
    let mut b = crate::sidebar::rename_box();
    let s = b.style();
    assert!(s.background.is_none(), "no fill");
    let w = &s.border_widths;
    assert!(w.top.is_none() && w.right.is_none() && w.bottom.is_none() && w.left.is_none(), "no border");
    let r = &s.corner_radii;
    assert!(r.top_left.is_none() && r.top_right.is_none() && r.bottom_left.is_none() && r.bottom_right.is_none(), "no rounding");
    let p = &s.padding;
    assert!(p.top.is_none() && p.right.is_none() && p.bottom.is_none() && p.left.is_none(), "no padding");
}

/// A rename in a row starts with the whole title selected, drawn in the
/// row's own text colour.
#[gpui::test]
fn a_row_rename_starts_with_the_title_selected_in_the_rows_colour(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("rename-selected");
    let (ws, cx) = open(cx);
    let id = current(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.start_rename(id, Some(crate::sidebar::Slot::Tree), window, cx));
    cx.run_until_parked();
    let (title, selected, drawn) = ws.read_with(cx, |ws, cx| {
        let f = ws.rename_field.read(cx);
        (ws.lib(cx).get(id).unwrap().title.text.clone(), f.selected_text().to_string(), f.drawn_color.get())
    });
    assert!(!title.is_empty());
    assert_eq!(selected, title, "all of it selected");
    assert_eq!(drawn, Some(crate::design::color::sidebar_text_on()), "the selected row's text colour");
}

/// A double-click on a note's row renames it in that row; a single click
/// only opens it.
#[gpui::test]
fn a_double_click_on_a_row_renames_it_and_a_single_click_doesnt(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("rename-double-click");
    let (ws, cx) = open(cx);
    let first = current(&ws, cx);
    // Another note with a row drawn: a root, or a child of the open one.
    let candidates = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        lib.roots().iter().chain(lib.children(first)).copied().filter(|&r| r != first).collect::<Vec<_>>()
    });
    let other = candidates
        .into_iter()
        .find(|o| cx.debug_bounds(Box::leak(format!("row-title-{}", o.0).into_boxed_str())).is_some())
        .expect("a second note's row");
    let at = bounds(cx, &format!("row-title-{}", other.0)).center();
    click(cx, at, 1);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.current, Some(other), "a single click opens it");
        assert_eq!(ws.renaming, None, "and doesn't rename");
    });
    click(cx, at, 2);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.renaming, Some(other), "a double-click renames it");
        assert_eq!(ws.rename_slot, Some(crate::sidebar::Slot::Tree), "in its row");
        assert!(ws.row_drag.as_ref().is_none_or(|d| !d.started), "no drag");
    });
}

/// The same for a chat's row in the Chats tab.
#[gpui::test]
fn a_double_click_on_a_chat_renames_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("rename-chat-double-click");
    let id = crate::persistence::save_chat(None, "SYNC TEST chat", &[crate::agent_panel::Line::User("hi".into())]).expect("saved");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.set_sidebar_tab(crate::sidebar::SidebarTab::Chats, cx);
    });
    cx.run_until_parked();
    let at = bounds(cx, &format!("chat-row-{id}")).center();
    click(cx, at, 1);
    assert_eq!(ws.read_with(cx, |ws, _| ws.chat_renaming), None, "a single click opens it");
    click(cx, at, 2);
    assert_eq!(ws.read_with(cx, |ws, _| ws.chat_renaming), Some(id), "a double-click renames it");
}

/// The same for a study session's row, which stays folded or open as it
/// was.
#[gpui::test]
fn a_double_click_on_a_study_session_renames_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("rename-session-double-click");
    let now = crate::persistence::now();
    let id = crate::persistence::start_session("SYNC TEST session", now - 600).expect("started");
    crate::persistence::end_session(id, now).expect("ended");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.set_sidebar_tab(crate::sidebar::SidebarTab::Study, cx));
    cx.run_until_parked();
    let at = bounds(cx, &format!("study-session-{id}")).center();
    click(cx, at, 1);
    let open_after_one = ws.read_with(cx, |ws, _| ws.expanded_session);
    assert_eq!(ws.read_with(cx, |ws, _| ws.session_renaming), None, "a single click doesn't rename");
    click(cx, at, 2);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.session_renaming, Some(id), "a double-click renames it");
        assert_ne!(ws.expanded_session, open_after_one, "and undoes the first click's fold");
    });
}

/// The selected title, in a selected row, stays readable: at least 4.5:1
/// for the text on the selection over the row's tint over the sidebar, in
/// every theme, light and dark.
#[test]
fn a_selected_title_in_a_selected_row_is_readable() {
    use crate::design::color;
    use crate::theme::{self, Theme};
    let _look = crate::design::theme_tests::hold_look();
    let (was_dark, was_theme) = (theme::dark(), theme::theme());
    let over = |under: gpui::Hsla, top: gpui::Hsla| {
        let mut solid = top;
        solid.a = 1.;
        crate::design::mix(under, solid, top.a)
    };
    let mut low = Vec::new();
    for t in [Theme::Default, Theme::Studio, Theme::Paper, Theme::Ink] {
        for dark in [false, true] {
            theme::set_theme(t);
            theme::set_dark(dark);
            let mut side = theme::window_surface();
            side.a = 1.;
            let fill = over(over(side, color::sidebar_selected()), color::selection());
            let c = crate::highlight::contrast(color::sidebar_text_on(), fill);
            if c < 4.5 {
                low.push(format!("{t:?} dark={dark}: {c:.2}"));
            }
        }
    }
    theme::set_theme(was_theme);
    theme::set_dark(was_dark);
    assert!(low.is_empty(), "below 4.5:1: {low:?}");
}

/// Clicking into the title (it becomes the rename field) and away again
/// doesn't move the note: the first block's top stays where it was.
#[gpui::test]
fn the_note_stays_put_when_the_title_is_clicked_into_and_left(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("title-shift");
    let (ws, cx) = open(cx);
    let id = current(&ws, cx);
    let shown = bounds(cx, "editor-row-1");
    let title = bounds(cx, &format!("editor-title-{}", id.0));
    ws.update_in(cx, |ws, window, cx| ws.start_rename(id, None, window, cx));
    cx.run_until_parked();
    let editing = bounds(cx, "editor-row-1");
    let field = bounds(cx, "rename-input");
    assert_eq!(editing.top(), shown.top(), "renaming the title moved the note: title {title:?}, field {field:?}");
    ws.update_in(cx, |ws, window, cx| ws.cancel_rename(window, cx));
    cx.run_until_parked();
    assert_eq!(bounds(cx, "editor-row-1").top(), shown.top(), "and leaving it moved it back");
}

// ---- ⌘J puts the keys in the composer (QUEUE.md, 0b.3) ----

/// Where the keys are: "composer", "title" (the rename field) or "note".
fn keys(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> &'static str {
    use gpui::Focusable as _;
    ws.update_in(cx, |ws, window, cx| {
        if ws.agent_field.focus_handle(cx).is_focused(window) {
            "composer"
        } else if ws.rename_field.focus_handle(cx).is_focused(window) {
            "title"
        } else if ws.editor.read(cx).focus.is_focused(window) {
            "note"
        } else {
            "elsewhere"
        }
    })
}

fn cmd_j(cx: &mut VisualTestContext) {
    cx.dispatch_action(super::ToggleAgent);
    cx.run_until_parked();
}

fn new_note(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (ws, cx) = open(cx);
    cx.update(|window, _| window.activate_window());
    cx.dispatch_action(super::NewDoc);
    cx.run_until_parked();
    assert_eq!(keys(&ws, cx), "title", "a new note's title has the keys");
    (ws, cx)
}

#[gpui::test]
fn cmd_j_on_a_blank_new_note_goes_to_the_composer(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("cmd-j-blank");
    let (ws, cx) = new_note(cx);
    cmd_j(cx);
    assert_eq!(keys(&ws, cx), "composer");
    cx.simulate_input("SYNC TEST hello");
    cx.run_until_parked();
    assert_eq!(ws.update(cx, |ws, cx| ws.take_agent_text(cx)), "SYNC TEST hello");
    // Again: closed, and back to the note, as before.
    cmd_j(cx);
    assert!(!ws.read_with(cx, |ws, _| ws.agent_open));
    assert_eq!(keys(&ws, cx), "note");
}

/// A title typed so far is kept.
#[gpui::test]
fn cmd_j_from_a_half_typed_title_keeps_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("cmd-j-title");
    let (ws, cx) = new_note(cx);
    cx.simulate_input("SYNC TEST title");
    cmd_j(cx);
    assert_eq!(keys(&ws, cx), "composer");
    let title = ws.read_with(cx, |ws, cx| ws.lib(cx).get(ws.current.unwrap()).unwrap().title.text.clone());
    assert_eq!(title, "SYNC TEST title");
}

#[gpui::test]
fn cmd_j_with_the_caret_in_the_notes_text(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("cmd-j-text");
    let (ws, cx) = open(cx);
    cx.update(|window, _| window.activate_window());
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    cmd_j(cx);
    assert_eq!(keys(&ws, cx), "composer");
    cmd_j(cx);
    assert_eq!(keys(&ws, cx), "note");
}

/// The panel already open: a click in the composer leaves the title for
/// it; ⌘J closes the panel, and once more opens it with the keys in it.
#[gpui::test]
fn from_the_title_to_an_open_panel(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("cmd-j-open");
    let (ws, cx) = open(cx);
    cx.update(|window, _| window.activate_window());
    // Room for the field beside the composer's buttons.
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_width(600., window, false);
        cx.notify();
    });
    cmd_j(cx);
    cx.dispatch_action(super::NewDoc);
    cx.run_until_parked();
    assert_eq!(keys(&ws, cx), "title");
    let composer = ws.read_with(cx, |ws, _| ws.agent_field.entity_id());
    let at = bounds(cx, &format!("text-field-{composer}")).center();
    click(cx, at, 1);
    assert_eq!(keys(&ws, cx), "composer", "a click in it");
    cmd_j(cx);
    assert_eq!(keys(&ws, cx), "note");
    cmd_j(cx);
    assert_eq!(keys(&ws, cx), "composer");
}

/// Return in the title still goes on in the note's text.
#[gpui::test]
fn return_in_the_title_goes_to_the_text(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("title-return");
    let (ws, cx) = new_note(cx);
    cx.simulate_input("SYNC TEST title");
    let field = ws.read_with(cx, |ws, _| ws.rename_field.clone());
    field.update(cx, |_, cx| cx.emit(crate::design::text_field::TextFieldEvent::Submit { shift: false }));
    cx.run_until_parked();
    assert_eq!(keys(&ws, cx), "note");
}

/// The owner on 1019: starting a study session, its name is ready to be
/// typed over: the field has the keys, the whole default name selected.
fn start_with_vim<'a>(cx: &'a mut TestAppContext, dir: &str) -> (Entity<Workspace>, &'a mut VisualTestContext, crate::persistence::TestDir) {
    let d = crate::persistence::TestDir::new(dir);
    let (ws, cx) = open(cx);
    // An inactive test window sends no blur, and the click-away test
    // needs the name field's blur.
    cx.update(|window, _| window.activate_window());
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| ed.set_vim(true, false, cx));
        ws.set_sidebar_tab(crate::sidebar::SidebarTab::Study, cx);
    });
    cx.run_until_parked();
    let start = bounds(cx, "study-start").center();
    click(cx, start, 1);
    (ws, cx, d)
}

fn active_name(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.sh(cx).active_session.as_ref().expect("a session runs").name.clone())
}

#[gpui::test]
fn a_new_study_session_is_named_by_typing_at_once_even_in_vim_mode(cx: &mut TestAppContext) {
    let (ws, cx, _d) = start_with_vim(cx, "study-name-typed");
    let id = ws.read_with(cx, |ws, cx| ws.sh(cx).active_session.as_ref().map(|a| a.id));
    assert_eq!(ws.read_with(cx, |ws, _| ws.session_renaming), id, "the name isn't being edited");
    bounds(cx, "rename-input");
    // Vim's keys, typed: they're the name, not commands.
    cx.simulate_keystrokes("i j k");
    cx.simulate_keystrokes("enter");
    assert_eq!(active_name(&ws, cx), "ijk");
    let stored = crate::persistence::load_study().sessions.into_iter().find(|s| Some(s.id) == id).map(|s| s.name);
    assert_eq!(stored.as_deref(), Some("ijk"), "the name isn't saved");
}

#[gpui::test]
fn escape_keeps_the_default_name_and_the_session_runs(cx: &mut TestAppContext) {
    let (ws, cx, _d) = start_with_vim(cx, "study-name-escape");
    let before = active_name(&ws, cx);
    cx.simulate_keystrokes("x escape");
    assert_eq!(active_name(&ws, cx), before);
    assert_eq!(ws.read_with(cx, |ws, _| ws.session_renaming), None);
    assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).active_session.as_ref().is_some_and(|a| a.paused_at.is_none())), "not running");
}

#[gpui::test]
fn a_click_elsewhere_keeps_the_default_name(cx: &mut TestAppContext) {
    let (ws, cx, _d) = start_with_vim(cx, "study-name-click-away");
    let before = active_name(&ws, cx);
    let note = bounds(cx, "editor-row-1").center();
    click(cx, note, 1);
    assert_eq!(keys(&ws, cx), "note");
    assert_eq!(active_name(&ws, cx), before);
    assert_eq!(ws.read_with(cx, |ws, _| ws.session_renaming), None, "still renaming after the click away");
}

/// ⌘⇧S starts one the same way.
#[gpui::test]
fn the_shortcut_starts_a_session_ready_to_name(cx: &mut TestAppContext) {
    let _d = crate::persistence::TestDir::new("study-name-shortcut");
    let (ws, cx) = open(cx);
    ws.update_in(cx, |ws, window, cx| ws.run_command("study.session", &serde_json::Value::Null, crate::app::commands::By::User, window, cx)).expect("ran");
    cx.run_until_parked();
    let id = ws.read_with(cx, |ws, cx| ws.sh(cx).active_session.as_ref().map(|a| a.id));
    assert!(id.is_some());
    assert_eq!(ws.read_with(cx, |ws, _| ws.session_renaming), id);
}
