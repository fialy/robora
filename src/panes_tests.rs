use super::*;

#[test]
fn a_split_puts_the_new_pane_on_its_side_at_half() {
    let mut n = Node::Leaf(0);
    assert!(n.split(0, 1, Side::Right));
    assert_eq!(n.leaves(), vec![0, 1]);
    assert!(n.split(0, 2, Side::Left));
    assert_eq!(n.leaves(), vec![2, 0, 1]);
    assert_eq!(n.ratio_at(&[]).copied(), Some(0.5));
    assert!(!n.split(9, 3, Side::Right), "no such pane");
}

#[test]
fn removing_a_pane_lets_its_sibling_take_the_room() {
    let mut n = Node::Leaf(0);
    n.split(0, 1, Side::Right);
    n.split(1, 2, Side::Right);
    *n.ratio_at(&[]).unwrap() = 0.3;
    assert!(n.remove(1));
    assert_eq!(n.leaves(), vec![0, 2]);
    assert_eq!(n.ratio_at(&[]).copied(), Some(0.3), "the outer split keeps its ratio");
    assert!(n.remove(0));
    assert_eq!(n, Node::Leaf(2));
    assert!(!n.remove(2), "the last pane stays");
}

#[test]
fn the_pane_to_the_right() {
    let mut n = Node::Leaf(0);
    n.split(0, 1, Side::Right);
    assert_eq!(n.right_of(0), Some(1));
    assert_eq!(n.right_of(1), None);
}

#[test]
fn a_divider_keeps_to_its_limits() {
    // 1000pt: 320pt a side is 0.32–0.68.
    assert_eq!(drag_ratio(500., 0., 1000.), 0.5);
    assert_eq!(drag_ratio(100., 0., 1000.), 0.32);
    assert_eq!(drag_ratio(900., 0., 1000.), 0.68);
    // 2000pt: 0.2–0.8 is the tighter limit.
    assert_eq!(drag_ratio(100., 0., 2000.), 0.2);
    assert_eq!(drag_ratio(1990., 0., 2000.), 0.8);
    // Too narrow for two minimum panes: half, and the window isn't widened.
    assert_eq!(drag_ratio(100., 0., 500.), 0.5);
    // Measured from the split's own left edge.
    assert_eq!(drag_ratio(700., 200., 1000.), 0.5);
}

/// Field names of `struct name` in `src` (the lines between its `{` and
/// the `}` that closes it, one field a line).
fn fields(src: &str, name: &str) -> Vec<String> {
    let start = src.find(&format!("pub struct {name} {{")).unwrap_or_else(|| panic!("struct {name}"));
    let body = &src[start..];
    let body = &body[body.find('{').unwrap() + 1..body.find("\n}").unwrap()];
    body.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//") && !l.starts_with('#') && l.contains(':'))
        .filter_map(|l| {
            let l = l.trim_start_matches("pub(crate) ").trim_start_matches("pub ");
            let colon = l.find(':')?;
            // `name: Type`, not a type's `a::b` going on from the line before.
            if l[colon..].starts_with("::") {
                return None;
            }
            let name = l[..colon].trim();
            name.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()).then(|| name.to_string())
        })
        .collect()
}

/// Every Workspace field is either a pane's (in `Pane`, and swapped) or
/// the window's (listed here). A new field must be sorted into one, or
/// a pane would show another pane's state.
#[test]
fn every_workspace_field_is_sorted() {
    let app = include_str!("app.rs");
    let panes = include_str!("panes.rs");
    let pane = fields(panes, "Pane");
    let swap_body = &panes[panes.find("fn swap_pane").unwrap()..panes.find("/// Which side").unwrap()];
    for f in &pane {
        assert!(swap_body.contains(&format!("swap(&mut self.{f}, &mut p.{f})")), "`{f}` is a pane's but isn't swapped");
    }
    const WINDOW: &[&str] = &[
        "library_error", "tab_drop", "files_over_ai", "title_strips", "shared", "renaming", "rename_slot", "naming_new", "rename_field", "sidebar_open", "subtree_open",
        "agent_open", "helper", "assistants_found", "helper_task", "update_offer", "update_task", "sidebar_tab", "expanded_session",
        "study_tick", "session_renaming", "agent_field", "chat", "chat_seen", "chat_shown", "chat_provider",
        "agent_scroll", "agent_pace", "edit_fold_focus", "agent_follow", "save_seen", "save_retry", "activity_open", "ai_header", "agent_seen_len", "reply_views", "reply_wake", "copied_reply", "agent_press",
        "copied_task", "agent_width", "agent_drag", "chat_renaming", "dictation", "dictation_prefix", "dictated", "quiz_ear", "ptt", "speech_model", "live_on", "asking_about", "about_lit", "about_scroll", "pending_ask_selection", "picture_jobs", "pending_menu", "pending_open_pack", "pending_restore", "own_window", "last_import", "trash_rows", "trash_panel",
        "live_session", "live_recognizer", "live_last_partial", "live_gen", "live_utterance", "live_pause", "live_ending", "recording", "sidebar_highlight", "subtree_highlight", "tab_highlight", "panel_keys", "panel_focus", "panel_key_row",
        // The window has one right panel and one `panel_focus`: `subtree_rows` is keyed by the listed note
        // (so it follows `current` through a swap by itself), `panel_keys_by_click` goes with `panel_keys`.
        "subtree_rows", "panel_keys_by_click",
        "sidebar_width", "sidebar_drag", "right_width", "right_drag", "divider_hover", "row_menu", "account_menu_w", "row_menu_buttons", "row_menu_focus",
        "sidebar_hovered", "pinned_folded", "row_drag", "row_drag_focus", "sidebar_list_scroll",
        "subtree_list_scroll", "drop_zones", "move_picker", "last_move", "tab_picker", "subtree_outline", "outline_highlight", "outline_scroll", "phone_panel", "writes_session", "me", "window_title",
        "search_new_tab", "tabs_written", "menus_shown", "search", "settings", "camera", "focused_once", "session",
        "session_writer", "session_task", "window_task", "panes", "packs", "pdf_export",
    ];
    let mut unsorted = Vec::new();
    for f in fields(app, "Workspace") {
        let is_pane = pane.contains(&f);
        let is_window = WINDOW.contains(&f.as_str());
        assert!(!(is_pane && is_window), "`{f}` is listed as both");
        if !is_pane && !is_window {
            unsorted.push(f);
        }
    }
    assert!(unsorted.is_empty(), "sort these into `Pane` (and swap_pane) or WINDOW: {unsorted:?}");
}

// ---- in a window ----

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, VisualTestContext};
use learning_skills_core::editor::{Pos, Sel};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    cx.debug_bounds(Box::leak(selector.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The open note, and another one.
fn two_notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId) {
    ws.read_with(cx, |ws, cx| {
        let first = ws.current.expect("a note");
        let lib = ws.lib(cx);
        let other = lib.children(first).first().copied().or_else(|| lib.roots().iter().copied().find(|&r| r != first));
        (first, other.expect("a second note"))
    })
}

fn type_at_start(editor: &Entity<Editor>, cx: &mut VisualTestContext, text: &str) {
    editor.update(cx, |ed, cx| {
        let block = ed.core.doc.blocks[0].id;
        ed.core.sel = Some(Sel::caret(Pos { block, offset: 0 }));
        ed.core.insert(text);
        cx.notify();
    });
    cx.run_until_parked();
}

fn on_disk(id: DocId) -> String {
    crate::persistence::load().expect("the temporary library").get(id).unwrap().blocks[0].text.text.clone()
}

fn press(cx: &mut VisualTestContext, at: Point<Pixels>, n: usize) {
    let modifiers = Modifiers::none();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: n, first_mouse: false });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: n });
    cx.run_until_parked();
}

#[gpui::test]
fn open_to_the_right_shows_the_note_in_a_new_pane_on_the_right(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-open-right");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.layout.leaves(), vec![0, 1]);
        assert_eq!(ws.panes.focused, 1, "the new pane is focused");
        assert_eq!(ws.current, Some(other));
        assert_eq!(ws.panes.parked[&0].current, Some(first), "the first pane keeps its note");
    });
    let (left, right) = (bounds(cx, "pane-0"), bounds(cx, "pane-1"));
    assert!(right.origin.x > left.origin.x + left.size.width - gpui::px(1.), "side by side, the new one right");
    // Open to the Right again uses that pane, and makes no third.
    ws.update_in(cx, |ws, window, cx| {
        ws.focus_pane(0, window, cx);
        ws.open_to_the_right(first, window, cx);
    });
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.count(), 2);
        assert_eq!((ws.panes.focused, ws.current), (1, Some(first)));
    });
}

#[gpui::test]
fn a_press_in_the_other_pane_focuses_it_and_the_top_row_follows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-focus");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let at = bounds(cx, "pane-0").center();
    press(cx, at, 1);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.focused, 0, "a press focuses the pane");
        assert_eq!(ws.current, Some(first));
        assert_eq!(ws.tabs.tabs()[ws.tabs.active()].id, first, "the top row shows its tabs");
        assert_eq!(ws.sidebar_highlight, Some(first), "and the sidebar follows");
    });
}

#[gpui::test]
fn typing_in_a_pane_that_isnt_focused_saves_its_own_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-parked-typing");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let left = ws.read_with(cx, |ws, _| ws.panes.parked[&0].editor.clone());
    let other_before = on_disk(other);
    type_at_start(&left, cx, "Left pane. ");
    assert!(on_disk(first).starts_with("Left pane. "), "the left pane's note is saved");
    assert_eq!(on_disk(other), other_before, "and the focused pane's isn't touched");
}

#[gpui::test]
fn the_same_note_in_two_panes_stays_in_step(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-same-note");
    let (ws, cx) = open(cx);
    let (first, _) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(first, window, cx));
    cx.run_until_parked();
    let (right, left) = ws.read_with(cx, |ws, _| (ws.editor.clone(), ws.panes.parked[&0].editor.clone()));
    type_at_start(&right, cx, "R1 ");
    assert!(left.read_with(cx, |ed, _| ed.core.doc.blocks[0].text.text.starts_with("R1 ")), "the other pane shows it");
    type_at_start(&left, cx, "L1 ");
    assert!(right.read_with(cx, |ed, _| ed.core.doc.blocks[0].text.text.starts_with("L1 R1 ")), "and back");
    assert!(on_disk(first).starts_with("L1 R1 "), "both kept: {:?}", on_disk(first));
}

#[gpui::test]
fn closing_a_panes_last_tab_closes_the_pane_not_the_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-close");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.run_action(&super::super::CloseTab, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.count(), 1, "the pane went");
        assert!(ws.panes.parked.is_empty());
        assert_eq!(ws.current, Some(first), "its neighbour has the room and the focus");
    });
    assert!(cx.debug_bounds("pane-0").is_some(), "the window is still open");
}

#[gpui::test]
fn the_divider_drags_within_its_limits_and_a_double_click_halves_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-divider");
    let (ws, cx) = open(cx);
    let (_, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let d = bounds(cx, "pane-divider-1").center();
    let modifiers = Modifiers::none();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: d, modifiers, click_count: 1, first_mouse: false });
    cx.run_until_parked();
    let far_left = gpui::point(gpui::px(0.), d.y);
    cx.simulate_event(MouseMoveEvent { position: far_left, modifiers, pressed_button: Some(MouseButton::Left) });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: far_left, modifiers, click_count: 1 });
    cx.run_until_parked();
    let r = ws.update(cx, |ws, _| *ws.panes.layout.ratio_at(&[]).unwrap());
    assert!(r < 0.5 && r >= RATIO_MIN, "dragged left, kept to its limit: {r}");
    let left = bounds(cx, "pane-0");
    assert!(left.size.width >= gpui::px(PANE_MIN_W - 1.), "the left pane keeps its minimum: {:?}", left.size.width);
    let d = bounds(cx, "pane-divider-1").center();
    press(cx, d, 2);
    assert_eq!(ws.update(cx, |ws, _| *ws.panes.layout.ratio_at(&[]).unwrap()), 0.5, "a double-click halves it");
    assert!(ws.read_with(cx, |ws, _| ws.panes.drag.is_none()));
}

/// A sync round that changed the note in a pane that isn't focused: that
/// pane shows the new text too, so its next edit can't save the old text
/// over it.
#[gpui::test]
fn after_a_round_a_pane_that_isnt_focused_shows_the_changed_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-round");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let mut disk = crate::persistence::load().expect("the temporary library");
    let mut doc = disk.get(first).cloned().unwrap();
    doc.blocks[0].text = learning_skills_core::RichText::plain("Changed on the iPhone.");
    disk.set_doc(first, doc);
    crate::persistence::save_changes(&mut disk);
    let round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![(first, "iPhone".into())], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false };
    ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    let left = ws.read_with(cx, |ws, _| ws.panes.parked[&0].editor.clone());
    assert_eq!(left.read_with(cx, |ed, _| ed.core.doc.blocks[0].text.text.clone()), "Changed on the iPhone.");
    type_at_start(&left, cx, "Then typed. ");
    assert_eq!(on_disk(first), "Then typed. Changed on the iPhone.", "the round's text kept");
}

/// An edit in one window reaches a pane that isn't focused in another.
#[gpui::test]
fn an_edit_in_another_window_reaches_a_pane_that_isnt_focused(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-other-window");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    bcx.run_until_parked();
    let (first, other) = two_notes(&a, acx);
    // B: `first` on the left, parked; `other` focused on the right.
    b.update_in(bcx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    bcx.run_until_parked();
    let editor = a.read_with(acx, |ws, _| ws.editor.clone());
    type_at_start(&editor, acx, "From A. ");
    bcx.run_until_parked();
    let left = b.read_with(bcx, |ws, _| ws.panes.parked[&0].editor.clone());
    assert!(left.read_with(bcx, |ed, _| ed.core.doc.blocks[0].text.text.starts_with("From A. ")));
    assert_eq!(b.read_with(bcx, |ws, _| ws.panes.parked[&0].current), Some(first));
}

/// A note deleted while a pane that isn't focused, or another window,
/// shows it: they move to another note, rather than keep a note whose
/// typing would go nowhere.
#[gpui::test]
fn a_note_deleted_elsewhere_leaves_every_pane_and_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-deleted");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    bcx.run_until_parked();
    let (first, other) = two_notes(&a, acx);
    // A: `other` parked on the left, `first` focused on the right. B: `other`.
    a.update_in(acx, |ws, window, cx| {
        ws.open(other, window, cx);
        ws.open_to_the_right(first, window, cx);
    });
    b.update_in(bcx, |ws, window, cx| ws.open(other, window, cx));
    acx.run_until_parked();
    bcx.run_until_parked();
    a.update_in(acx, |ws, window, cx| ws.delete_doc_now(other, Some(1), window, cx));
    acx.run_until_parked();
    bcx.run_until_parked();
    assert!(a.read_with(acx, |ws, cx| !ws.lib(cx).contains(other)), "deleted");
    let parked = a.read_with(acx, |ws, _| ws.panes.parked[&0].current);
    assert!(parked.is_some() && parked != Some(other), "A's other pane moved on: {parked:?}");
    let shown = b.read_with(bcx, |ws, _| ws.current);
    assert!(shown.is_some() && shown != Some(other), "and so did B: {shown:?}");
}

// ---- a note dragged from the sidebar into the editor ----

/// Every note's parent and place among its siblings: the tree.
fn tree(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(DocId, Option<DocId>, Vec<DocId>)> {
    ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut out = vec![];
        let mut todo: Vec<DocId> = lib.roots().to_vec();
        while let Some(id) = todo.pop() {
            todo.extend(lib.children(id).iter().copied());
            out.push((id, lib.parent(id), lib.children(id).to_vec()));
        }
        out.push((DocId(0), None, lib.roots().to_vec()));
        out
    })
}

/// A row drawn in the sidebar (a root, or under the first) that isn't in `not`.
fn a_row(ws: &Entity<Workspace>, cx: &mut VisualTestContext, not: &[DocId]) -> DocId {
    let roots = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let first = lib.roots()[0];
        lib.roots().iter().chain(lib.children(first)).copied().collect::<Vec<_>>()
    });
    roots.into_iter().find(|r| !not.contains(r) && cx.debug_bounds(Box::leak(format!("doc-row-{}", r.0).into_boxed_str())).is_some()).expect("a row")
}

/// Press row `id`, move past the threshold, then to `to`: a started drag.
fn lift_to(cx: &mut VisualTestContext, id: DocId, to: Point<Pixels>) {
    let at = bounds(cx, &format!("doc-row-{}", id.0)).center();
    let modifiers = Modifiers::none();
    let held = Some(MouseButton::Left);
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: at + gpui::point(gpui::px(12.), gpui::px(0.)), modifiers, pressed_button: held });
    cx.run_until_parked();
    cx.simulate_event(MouseMoveEvent { position: to, modifiers, pressed_button: held });
    cx.run_until_parked();
}

fn release(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
}

fn drag_to(cx: &mut VisualTestContext, id: DocId, to: Point<Pixels>) {
    lift_to(cx, id, to);
    release(cx, to);
}

/// In pane `b`, at a share of its width.
fn across(b: Bounds<Pixels>, share: f32) -> Point<Pixels> {
    gpui::point(b.left() + b.size.width * share, b.center().y)
}

#[test]
fn a_panes_outer_quarters_split_and_its_middle_opens_a_tab() {
    assert_eq!(edge_side(10., 0., 400.), Some(Side::Left));
    assert_eq!(edge_side(99., 0., 400.), Some(Side::Left));
    assert_eq!(edge_side(101., 0., 400.), None);
    assert_eq!(edge_side(299., 0., 400.), None);
    assert_eq!(edge_side(301., 0., 400.), Some(Side::Right));
}

#[test]
fn a_drop_on_the_tab_bar_goes_in_the_nearest_gap() {
    use crate::tabs::{TAB_GAP, drop_index};
    let w = 100.;
    assert_eq!(drop_index(-30., 3, w), 0);
    assert_eq!(drop_index(40., 3, w), 0);
    assert_eq!(drop_index(60., 3, w), 1);
    assert_eq!(drop_index(2. * (w + TAB_GAP) + 10., 3, w), 2);
    assert_eq!(drop_index(10_000., 3, w), 3, "past the last: at the end");
}

#[test]
fn a_tab_put_before_the_shown_one_keeps_it_shown() {
    let mut lib = learning_skills_core::Library::new();
    let ids: Vec<DocId> = ["A", "B", "C"].iter().map(|t| lib.create_note(t.to_string(), None).unwrap()).collect();
    let mut tabs = crate::tabs::Tabs::new(Some(ids[0]));
    tabs.open(ids[1]);
    tabs.activate(1);
    assert_eq!(tabs.open_at(ids[2], 0), 0);
    assert_eq!(tabs.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![ids[2], ids[0], ids[1]]);
    assert_eq!(tabs.tabs()[tabs.active()].id, ids[1], "B still the shown one");
    assert_eq!(tabs.open_at(ids[0], 3), 1, "a note with a tab keeps it");
    assert_eq!(tabs.len(), 3);
}

#[gpui::test]
fn a_note_dropped_in_a_panes_middle_opens_in_a_new_tab_there(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("drop-middle");
    let (ws, cx) = open(cx);
    let shown = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let note = a_row(&ws, cx, &[shown]);
    let before = tree(&ws, cx);
    let to = across(bounds(cx, "pane-0"), 0.5);
    drag_to(cx, note, to);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.count(), 1, "no split");
        assert_eq!(ws.current, Some(note), "it shows");
        assert!(ws.tabs.index_of(shown).is_some() && ws.tabs.index_of(note).is_some(), "in a new tab, the old one kept");
        assert!(ws.row_drag.is_none());
    });
    assert_eq!(tree(&ws, cx), before, "the tree is as it was");
}

#[gpui::test]
fn a_note_dropped_on_a_panes_edge_opens_in_a_split_on_that_side(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("drop-edge");
    let (ws, cx) = open(cx);
    let shown = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let note = a_row(&ws, cx, &[shown]);
    let before = tree(&ws, cx);
    let to = across(bounds(cx, "pane-0"), 0.95);
    drag_to(cx, note, to);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.layout.leaves(), vec![0, 1], "a split on the right");
        assert_eq!((ws.panes.focused, ws.current), (1, Some(note)));
        assert_eq!(ws.panes.parked[&0].current, Some(shown));
    });
    // And on the left edge of the right pane: a split on its left.
    let other = a_row(&ws, cx, &[note, shown]);
    let to = across(bounds(cx, "pane-1"), 0.05);
    drag_to(cx, other, to);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.layout.leaves(), vec![0, 2, 1], "the new pane left of the one it was dropped on");
        assert_eq!((ws.panes.focused, ws.current), (2, Some(other)));
    });
    assert_eq!(tree(&ws, cx), before, "the tree is as it was");
}

#[gpui::test]
fn a_note_dropped_in_the_other_pane_opens_there_and_focuses_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("drop-other-pane");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let note = a_row(&ws, cx, &[first, other]);
    let to = across(bounds(cx, "pane-0"), 0.5);
    drag_to(cx, note, to);
    ws.read_with(cx, |ws, _| {
        assert_eq!((ws.panes.focused, ws.current), (0, Some(note)), "in the left pane");
        assert!(ws.tabs.index_of(first).is_some(), "its old tab kept");
        assert_eq!(ws.panes.parked[&1].current, Some(other), "the right pane untouched");
    });
}

#[gpui::test]
fn a_note_dropped_on_the_tab_bar_goes_in_at_that_spot(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("drop-tab-bar");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    // Two tabs, so the bar shows: [first, other], `other` shown.
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(other, false, window, cx));
    cx.run_until_parked();
    let note = a_row(&ws, cx, &[first, other]);
    let before = tree(&ws, cx);
    let bar = bounds(cx, "tab-area");
    // Just inside the strip's start: before the first tab.
    drag_to(cx, note, gpui::point(bar.left() + gpui::px(crate::app::TAB_AREA_PAD + 4.), bar.center().y));
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.tabs.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![note, first, other]);
        assert_eq!(ws.current, Some(note));
        assert_eq!(ws.panes.count(), 1);
    });
    assert_eq!(tree(&ws, cx), before, "the tree is as it was");
}

#[gpui::test]
fn escape_over_the_editor_cancels_and_changes_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("drop-escape");
    let (ws, cx) = open(cx);
    let shown = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let note = a_row(&ws, cx, &[shown]);
    let before = tree(&ws, cx);
    let to = across(bounds(cx, "pane-0"), 0.95);
    lift_to(cx, note, to);
    assert!(
        ws.read_with(cx, |ws, _| matches!(ws.row_drag.as_ref().and_then(|d| d.at), Some(crate::tree_drag::DragTarget::Pane { split: Some(Side::Right), .. }))),
        "the right edge shows as the target"
    );
    cx.simulate_keystrokes("escape");
    release(cx, to);
    ws.read_with(cx, |ws, _| {
        assert!(ws.row_drag.is_none());
        assert_eq!(ws.panes.count(), 1);
        assert_eq!(ws.current, Some(shown));
        assert_eq!(ws.tabs.len(), 1);
    });
    assert_eq!(tree(&ws, cx), before);
}

#[gpui::test]
fn a_drop_in_the_tree_still_only_moves(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("drop-tree");
    let (ws, cx) = open(cx);
    let shown = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let note = a_row(&ws, cx, &[shown]);
    let target = a_row(&ws, cx, &[note, shown]);
    // Onto the middle of another root row: into it.
    let onto = bounds(cx, &format!("doc-row-{}", target.0)).center();
    drag_to(cx, note, onto);
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.lib(cx).parent(note), Some(target), "moved into it");
        assert_eq!(ws.panes.count(), 1, "no pane");
        assert_eq!(ws.current, Some(shown), "nothing opened");
        assert_eq!(ws.tabs.len(), 1);
    });
}

// ---- ⌥-click: Open to the Right (windows.md §9.5) ----

#[test]
fn option_opens_to_the_right_and_command_in_the_background() {
    use crate::editor::LinkOpen;
    let m = |alt, platform| Modifiers { alt, platform, ..Modifiers::none() };
    assert_eq!(LinkOpen::from_modifiers(m(false, false)), LinkOpen::Here);
    assert_eq!(LinkOpen::from_modifiers(m(false, true)), LinkOpen::Background);
    assert_eq!(LinkOpen::from_modifiers(m(true, false)), LinkOpen::ToTheRight);
    assert_eq!(LinkOpen::from_modifiers(m(true, true)), LinkOpen::ToTheRight, "⌥ first");
}

#[gpui::test]
fn option_click_on_a_row_opens_it_to_the_right(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("alt-click-row");
    let (ws, cx) = open(cx);
    let shown = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let note = a_row(&ws, cx, &[shown]);
    let at = bounds(cx, &format!("doc-row-{}", note.0)).center();
    let modifiers = Modifiers { alt: true, ..Modifiers::none() };
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 });
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.layout.leaves(), vec![0, 1]);
        assert_eq!((ws.panes.focused, ws.current), (1, Some(note)));
        assert_eq!(ws.panes.parked[&0].current, Some(shown), "the first pane keeps its note");
    });
}

#[gpui::test]
fn option_click_on_a_link_opens_it_to_the_right(cx: &mut TestAppContext) {
    use crate::editor::LinkOpen;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("alt-click-link");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    let slug = ws.read_with(cx, |ws, cx| ws.lib(cx).slug(other).unwrap().to_string());
    ws.update_in(cx, |ws, window, cx| ws.open_link(&slug, LinkOpen::ToTheRight, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!((ws.panes.count(), ws.current), (2, Some(other)), "in a pane on the right");
        assert_eq!(ws.panes.parked[&0].current, Some(first));
    });
    // A plain click still opens here, in the focused pane.
    ws.update_in(cx, |ws, window, cx| {
        ws.focus_pane(0, window, cx);
        ws.open_link(&slug, LinkOpen::Here, window, cx);
    });
    ws.read_with(cx, |ws, _| assert_eq!((ws.panes.count(), ws.panes.focused, ws.current), (2, 0, Some(other))));
}

// ---- each pane a tab group (pane-tab-bars.md) ----

#[test]
fn a_tab_taken_out_keeps_its_history_and_goes_in_where_dropped() {
    let mut lib = learning_skills_core::Library::new();
    let ids: Vec<DocId> = ["A", "B", "C"].iter().map(|t| lib.create_note(t.to_string(), None).unwrap()).collect();
    let mut tabs = crate::tabs::Tabs::new(Some(ids[0]));
    tabs.open(ids[1]);
    tabs.activate(1);
    tabs.open(ids[2]);
    tabs.activate(2);
    let taken = tabs.take(2).expect("a tab");
    assert_eq!(taken.id, ids[2]);
    assert_eq!(tabs.tabs()[tabs.active()].id, ids[1], "its left neighbour shows");
    assert!(tabs.reopen(&lib).is_none(), "a move isn't a close: nothing to reopen");
    let mut other = crate::tabs::Tabs::new(Some(ids[0]));
    assert_eq!(other.insert(taken.clone(), 0), 0);
    assert_eq!(other.tabs()[0], taken, "with its history");
    assert_eq!(other.insert(crate::tabs::Tab::on(ids[2]), 5), 0, "a note with a tab keeps it");
    // The last tab can be taken (its pane then goes).
    let mut one = crate::tabs::Tabs::new(Some(ids[0]));
    assert!(one.take(0).is_some() && one.len() == 0);
    // In its own row: moved to a gap, and still the shown one.
    let mut row = crate::tabs::Tabs::new(Some(ids[0]));
    row.open(ids[1]);
    row.activate(1);
    row.open(ids[2]);
    row.activate(0);
    assert_eq!(row.move_to(0, 3), 2, "to the end");
    assert_eq!(row.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![ids[1], ids[2], ids[0]]);
    assert_eq!(row.tabs()[row.active()].id, ids[0], "still shown");
    assert_eq!(row.move_to(2, 1), 1, "back between the others");
    assert_eq!(row.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![ids[1], ids[0], ids[2]]);
    assert_eq!(row.tabs()[row.active()].id, ids[0]);
}

/// Two panes: `first` alone on the left; `other`, then `third` (shown),
/// on the right.
fn two_groups(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId, DocId) {
    let (first, other) = two_notes(ws, cx);
    let third = a_row(ws, cx, &[first, other]);
    ws.update_in(cx, |ws, window, cx| {
        ws.open_to_the_right(other, window, cx);
        ws.open_in_new_tab(third, false, window, cx);
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| assert_eq!((ws.panes.focused, ws.tabs.len(), ws.current), (1, 2, Some(third))));
    (first, other, third)
}

fn pane_tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext, pane: PaneId) -> Vec<DocId> {
    ws.read_with(cx, |ws, _| {
        let tabs = if pane == ws.panes.focused { &ws.tabs } else { &ws.panes.parked[&pane].tabs };
        tabs.tabs().iter().map(|t| t.id).collect()
    })
}

/// Press tab `selector`, move past the threshold, then to `to`, and let go.
fn drag_tab(cx: &mut VisualTestContext, selector: &str, to: Point<Pixels>) {
    let at = bounds(cx, selector).center();
    let modifiers = Modifiers::none();
    let held = Some(MouseButton::Left);
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: at + gpui::point(gpui::px(12.), gpui::px(4.)), modifiers, pressed_button: held });
    cx.run_until_parked();
    cx.simulate_event(MouseMoveEvent { position: to, modifiers, pressed_button: held });
    cx.run_until_parked();
    release(cx, to);
}

/// Just inside the start of pane `pane`'s tab row: before its first tab.
fn row_start(cx: &mut VisualTestContext, pane: PaneId) -> Point<Pixels> {
    let b = bounds(cx, &format!("pane-tabs-{pane}"));
    gpui::point(b.left() + gpui::px(super::super::TAB_AREA_PAD + 3.), b.center().y)
}

#[gpui::test]
fn each_pane_has_its_own_tab_row_and_one_pane_keeps_the_title_bars(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-rows");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(other, false, window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tab-1").is_some(), "one pane: its tabs in the title bar");
    assert!(cx.debug_bounds("pane-tabs-0").is_none() && cx.debug_bounds("pane-close-0").is_none(), "and no row of its own");
    ws.update_in(cx, |ws, window, cx| {
        ws.switch_tab(0, window, cx);
        ws.open_to_the_right(other, window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("tab-0").is_none(), "two panes: the title bar has none");
    for sel in ["tab-0-0", "tab-0-1", "tab-1-0", "pane-close-0", "pane-close-1"] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel} is drawn");
    }
    assert!(cx.debug_bounds("tab-1-1").is_none(), "the right pane has its one tab");
    // One row for the app: each group's strip in the title bar, above its
    // own column, and no second row in the pane.
    let bar = bounds(cx, "title-bar");
    for p in [0, 1] {
        let (row, pane) = (bounds(cx, &format!("pane-tabs-{p}")), bounds(cx, &format!("pane-{p}")));
        assert!(row.top() >= bar.top() && row.bottom() <= bar.bottom() + gpui::px(0.5), "pane {p}'s strip in the title row: {row:?} in {bar:?}");
        assert!(row.left() >= pane.left() - gpui::px(0.5) && row.right() <= pane.right() + gpui::px(0.5), "above its own column: {row:?} over {pane:?}");
        assert!(pane.top() >= bar.bottom() - gpui::px(0.5), "the pane starts under the title bar");
    }
    let (left, right) = (bounds(cx, "pane-tabs-0"), bounds(cx, "pane-tabs-1"));
    assert!(left.right() <= right.left(), "side by side");
    let close = bounds(cx, "pane-close-1");
    assert!(close.right() <= right.right() && close.left() > right.center().x, "its x at the right end of its own strip");
    let column = bounds(cx, "pane-0");
    assert!((left.right() - column.right()).abs() < gpui::px(1.), "the left strip ends where its column does");
    assert!(right.right() <= bounds(cx, "toggle-phone").left(), "the last ends before the toggles");
    assert_eq!(pane_tabs(&ws, cx, 0), vec![first, other]);
}

#[gpui::test]
fn the_panes_close_button_closes_that_pane_only_with_its_edits_saved(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-close-button");
    let (ws, cx) = open(cx);
    let (first, other, third) = two_groups(&ws, cx);
    let right = ws.read_with(cx, |ws, _| ws.editor.clone());
    // Typed, and the × at once.
    right.update(cx, |ed, cx| {
        let block = ed.core.doc.blocks[0].id;
        ed.core.sel = Some(Sel::caret(Pos { block, offset: 0 }));
        ed.core.insert("Kept. ");
        cx.notify();
    });
    let at = bounds(cx, "pane-close-1").center();
    press(cx, at, 1);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.count(), 1, "the pane went");
        assert_eq!(ws.current, Some(first), "the left pane has the room and the focus");
        assert_eq!(ws.tabs.len(), 1, "its own tabs only");
    });
    assert!(on_disk(third).starts_with("Kept. "), "what was typed is saved: {:?}", on_disk(third));
    let _ = other;
}

#[gpui::test]
fn a_tab_dragged_to_the_other_panes_row_moves_there(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-tab-move");
    let (ws, cx) = open(cx);
    let (first, other, third) = two_groups(&ws, cx);
    let to = row_start(cx, 0);
    drag_tab(cx, "tab-1-1", to);
    assert_eq!(pane_tabs(&ws, cx, 0), vec![third, first], "in at the gap it was dropped in");
    assert_eq!(pane_tabs(&ws, cx, 1), vec![other], "and out of the right pane");
    ws.read_with(cx, |ws, _| {
        assert_eq!((ws.panes.focused, ws.current), (0, Some(third)), "shown where it went");
        assert_eq!(ws.panes.parked[&1].current, Some(other), "the right pane shows what's left");
    });
    // The right pane's last tab moved: the pane goes.
    let to = row_start(cx, 0);
    drag_tab(cx, "tab-1-0", to);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.count(), 1, "an empty group goes away");
        assert_eq!(ws.current, Some(other));
    });
    assert_eq!(pane_tabs(&ws, cx, 0), vec![other, third, first]);
}

#[gpui::test]
fn a_tab_dragged_onto_a_panes_edge_splits_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-tab-edge");
    let (ws, cx) = open(cx);
    let (first, other, third) = two_groups(&ws, cx);
    let to = across(bounds(cx, "pane-0"), 0.05);
    drag_tab(cx, "tab-1-1", to);
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.layout.leaves(), vec![2, 0, 1], "a new pane left of the left one");
        assert_eq!((ws.panes.focused, ws.current), (2, Some(third)));
    });
    assert_eq!(pane_tabs(&ws, cx, 1), vec![other], "out of where it was");
    assert_eq!(pane_tabs(&ws, cx, 0), vec![first]);
}

#[gpui::test]
fn a_tab_dragged_along_its_own_row_moves_to_that_gap(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-tab-reorder");
    let (ws, cx) = open(cx);
    let (_, other, third) = two_groups(&ws, cx);
    let to = row_start(cx, 1);
    drag_tab(cx, "tab-1-1", to);
    assert_eq!(pane_tabs(&ws, cx, 1), vec![third, other]);
    ws.read_with(cx, |ws, _| assert_eq!((ws.panes.count(), ws.current), (2, Some(third))));
}

#[gpui::test]
fn a_sidebar_note_dropped_on_the_right_panes_row_opens_there_at_the_gap(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-row-drop");
    let (ws, cx) = open(cx);
    let (first, other, third) = two_groups(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.focus_pane(0, window, cx));
    cx.run_until_parked();
    let note = a_row(&ws, cx, &[first, other, third]);
    let to = row_start(cx, 1);
    drag_to(cx, note, to);
    assert_eq!(pane_tabs(&ws, cx, 1), vec![note, other, third], "first in the right pane's row");
    ws.read_with(cx, |ws, _| assert_eq!((ws.panes.focused, ws.current), (1, Some(note))));
    assert_eq!(pane_tabs(&ws, cx, 0), vec![first], "the left pane untouched");
}

/// Press tab `selector` and move it, past the threshold, to `to`: held.
fn hold_tab_at(cx: &mut VisualTestContext, selector: &str, to: Point<Pixels>) {
    let at = bounds(cx, selector).center();
    let modifiers = Modifiers::none();
    let held = Some(MouseButton::Left);
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: at + gpui::point(gpui::px(12.), gpui::px(4.)), modifiers, pressed_button: held });
    cx.run_until_parked();
    cx.simulate_event(MouseMoveEvent { position: to, modifiers, pressed_button: held });
    cx.run_until_parked();
}

#[gpui::test]
fn a_dragged_tab_shows_where_it_would_go(cx: &mut TestAppContext) {
    use crate::tree_drag::DragTarget;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-tab-marks");
    let (ws, cx) = open(cx);
    let (_, _, _) = two_groups(&ws, cx);
    let target = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tab_drop);
    // Over the left pane's row: the gap bar there.
    let to = row_start(cx, 0);
    hold_tab_at(cx, "tab-1-1", to);
    assert!(matches!(target(&ws, cx), Some(DragTarget::TabAt { pane: 0, at: 0 })), "{:?}", target(&ws, cx));
    assert!(cx.debug_bounds("tab-drop-mark").is_some(), "the bar is drawn");
    // Over the left pane's edge: the half a split would take.
    let to = across(bounds(cx, "pane-0"), 0.05);
    cx.simulate_event(MouseMoveEvent { position: to, modifiers: Modifiers::none(), pressed_button: Some(MouseButton::Left) });
    cx.run_until_parked();
    assert!(matches!(target(&ws, cx), Some(DragTarget::Pane { pane: 0, split: Some(Side::Left) })), "{:?}", target(&ws, cx));
    assert!(cx.debug_bounds("tab-drop-mark").is_some(), "the wash is drawn");
    // Over its own pane's middle: nothing would happen, so nothing shows.
    let to = across(bounds(cx, "pane-1"), 0.5);
    cx.simulate_event(MouseMoveEvent { position: to, modifiers: Modifiers::none(), pressed_button: Some(MouseButton::Left) });
    cx.run_until_parked();
    assert!(target(&ws, cx).is_none() && cx.debug_bounds("tab-drop-mark").is_none(), "{:?}", target(&ws, cx));
    // Let go: no mark left behind.
    release(cx, to);
    assert!(target(&ws, cx).is_none() && cx.debug_bounds("tab-drop-mark").is_none());
}

#[gpui::test]
fn a_sidebar_note_held_over_the_editor_shows_where_it_would_go(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("row-drag-marks");
    let (ws, cx) = open(cx);
    let shown = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let note = a_row(&ws, cx, &[shown]);
    let to = across(bounds(cx, "pane-0"), 0.95);
    lift_to(cx, note, to);
    assert!(cx.debug_bounds("row-drop-mark").is_some(), "the half a split would take is washed");
    release(cx, to);
    assert!(cx.debug_bounds("row-drop-mark").is_none());
}

/// The AI's button moves into its header when the panel opens
/// (ai-button-in-its-header.md, owner 2026-12-24; before, it stayed put).
/// The other toggles keep their right-most place: they close up.
#[gpui::test]
fn the_ai_header_sits_in_the_title_row_above_its_panel_and_the_ai_button_moves_into_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-strip");
    let (ws, cx) = open(cx);
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
    let closed = ["toggle-phone", "toggle-live", "toggle-agent", "toggle-subtree"].map(|t| bounds(cx, t));
    ws.update_in(cx, |ws, window, cx| ws.toggle_agent(window, cx));
    cx.run_until_parked();
    let (door, strip, history) = (bounds(cx, "toggle-agent"), bounds(cx, "ai-strip"), bounds(cx, "ai-history"));
    assert!(door.left() >= strip.left() && door.right() <= history.left(), "the AI's button is in its header, left of the history: {door:?} {history:?} in {strip:?}");
    // The right panel's button stays; Live and the iPhone take the AI's and Live's old places.
    let open = ["toggle-phone", "toggle-live", "toggle-subtree"].map(|t| bounds(cx, t));
    assert!(near(open[2].right(), closed[3].right()), "the right-most toggle doesn't move: {:?} then {:?}", closed[3], open[2]);
    assert!(near(open[1].right(), closed[2].right()) && near(open[0].right(), closed[1].right()), "the others close up: {closed:?} then {open:?}");
    let (bar, title, panel) = (bounds(cx, "title-bar"), bounds(cx, "ai-chat-title"), bounds(cx, "agent-panel"));
    assert!(title.top() >= bar.top() && title.bottom() <= bar.bottom(), "the chat title is in the title row: {title:?} in {bar:?}");
    assert!(title.left() >= panel.left() && title.right() <= panel.right(), "above the panel's own column: {title:?} over {panel:?}");
    assert!(title.right() <= open[0].left(), "and left of the toggles");
}

// ---- the tab row's +: a new note (plus-new-note.md) ----

/// A group's +, the other group focused: one new top-level note, in a new
/// tab of that group, with the caret in its title. The other group is
/// unchanged.
#[gpui::test]
fn a_groups_plus_makes_a_new_note_in_a_new_tab_there(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("plus-new-note");
    let (ws, cx) = open(cx);
    let (_, other) = two_notes(&ws, cx);
    let left = ws.read_with(cx, |ws, _| ws.panes.focused);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let (right, roots, left_tabs, right_tabs) = ws.read_with(cx, |ws, cx| {
        let right = ws.panes.focused;
        assert_ne!(right, left);
        (right, ws.lib(cx).roots().len(), ws.panes.parked[&left].tabs.len(), ws.tabs.len())
    });
    let at = bounds(cx, &format!("tab-new-{left}")).center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| {
        assert!(gpui::Focusable::focus_handle(ws.rename_field.read(cx), cx).is_focused(window), "the keys in the title");
        assert_eq!(ws.panes.focused, left, "its own group");
        let note = ws.current.expect("a note shown");
        assert_eq!(ws.lib(cx).roots().len(), roots + 1, "one new note");
        assert!(ws.lib(cx).roots().contains(&note), "at the top level");
        assert_eq!(ws.tabs.len(), left_tabs + 1, "in a new tab");
        assert_eq!(ws.tabs.active_tab().map(|t| t.id), Some(note));
        assert_eq!(ws.renaming, Some(note), "the caret in its title");
        assert_eq!(ws.panes.parked[&right].tabs.len(), right_tabs, "the other group is unchanged");
    });
}

/// ⌘T is still the search, for a new tab.
#[gpui::test]
fn cmd_t_still_opens_the_search(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("plus-cmd-t");
    let (ws, cx) = open(cx);
    cx.simulate_keystrokes("cmd-t");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.search.open), "the search is open");
}

/// The sidebar's top row is search alone, across it: no + on Notes or Chats.
#[gpui::test]
fn the_sidebar_top_row_is_only_search(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("plus-sidebar");
    let (ws, cx) = open(cx);
    for tab in [crate::sidebar::SidebarTab::Notes, crate::sidebar::SidebarTab::Chats] {
        ws.update(cx, |ws, cx| {
            ws.sidebar_open = true;
            ws.sidebar_tab = tab;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("sidebar-new-doc").is_none() && cx.debug_bounds("sidebar-new-chat").is_none(), "no + on {tab:?}");
        let search = bounds(cx, "sidebar-search-bar");
        let w = ws.read_with(cx, |ws, _| ws.sidebar_width);
        // The row's side margins only (SB_X each side).
        assert!(f32::from(search.size.width) >= w - 2. * crate::sidebar::SB_X - 1., "search spans the row on {tab:?}: {search:?} in {w}");
    }
}

/// A + note left blank isn't kept: it goes, with its tab, as soon as you
/// leave it for another tab, or close its tab.
#[gpui::test]
fn a_blank_new_note_goes_when_you_leave_or_close_its_tab(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("plus-blank-close");
    let (ws, cx) = open(cx);
    let (first, _) = two_notes(&ws, cx);
    let pane = ws.read_with(cx, |ws, _| ws.panes.focused);
    let new_blank = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let id = ws.update_in(cx, |ws, window, cx| {
            let id = ws.new_note_tab(pane, window, cx);
            ws.cancel_rename(window, cx);
            id
        });
        cx.run_until_parked();
        id
    };
    // Left for another tab.
    let blank = new_blank(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        let i = ws.tabs.index_of(first).unwrap();
        ws.switch_tab(i, window, cx);
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.lib(cx).contains(blank), "the blank note went as you left it");
        assert!(ws.tabs.index_of(blank).is_none(), "and its tab");
    });
    // Its tab closed.
    let blank = new_blank(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        let i = ws.tabs.index_of(blank).unwrap();
        ws.close_tab(i, window, cx);
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.lib(cx).contains(blank), "the blank note went with its tab");
        assert!(ws.lib(cx).contains(first));
    });
}

/// …and when another note replaces it in its tab.
#[gpui::test]
fn a_blank_new_note_goes_when_another_replaces_it_in_its_tab(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("plus-blank-replace");
    let (ws, cx) = open(cx);
    let (first, _) = two_notes(&ws, cx);
    let pane = ws.read_with(cx, |ws, _| ws.panes.focused);
    let blank = ws.update_in(cx, |ws, window, cx| {
        let id = ws.new_note_tab(pane, window, cx);
        ws.cancel_rename(window, cx);
        id
    });
    cx.run_until_parked();
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    ws.update_in(cx, |ws, window, cx| ws.open_inner(first, true, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.lib(cx).contains(blank), "the blank note went");
        assert_eq!(ws.tabs.len(), tabs, "its tab now shows the other note");
    });
}

/// A second + while the group shows a blank new note: no other note, the
/// caret back in its title.
#[gpui::test]
fn a_second_plus_on_a_blank_new_note_only_focuses_its_title(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("plus-twice");
    let (ws, cx) = open(cx);
    let pane = ws.read_with(cx, |ws, _| ws.panes.focused);
    let blank = ws.update_in(cx, |ws, window, cx| {
        let id = ws.new_note_tab(pane, window, cx);
        ws.cancel_rename(window, cx);
        id
    });
    cx.run_until_parked();
    let (notes, tabs) = ws.read_with(cx, |ws, cx| (ws.lib(cx).len(), ws.tabs.len()));
    let at = bounds(cx, &format!("tab-new-{pane}")).center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.lib(cx).len(), notes, "no second note");
        assert_eq!(ws.tabs.len(), tabs, "no second tab");
        assert_eq!(ws.current, Some(blank));
        assert_eq!(ws.renaming, Some(blank), "the caret in its title");
    });
}

// ---- each group's title (desktop-polish-1.md #1) ----

/// Two groups on different notes: each draws its own note's title, and
/// focusing the other group changes neither.
#[gpui::test]
fn each_group_shows_its_own_notes_title(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-titles");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    let left = ws.read_with(cx, |ws, _| ws.panes.focused);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let title = |cx: &mut VisualTestContext, id: DocId| cx.debug_bounds(Box::leak(format!("editor-title-{}", id.0).into_boxed_str()));
    let check = |cx: &mut VisualTestContext, when: &str| {
        let (a, b) = (title(cx, first).unwrap_or_else(|| panic!("{when}: the left group's title")), title(cx, other).unwrap_or_else(|| panic!("{when}: the right group's title")));
        assert!(a.right() <= b.left(), "{when}: the first note's title is in the left group, the other's in the right: {a:?} {b:?}");
    };
    check(cx, "the right group focused");
    ws.update_in(cx, |ws, window, cx| ws.focus_pane(left, window, cx));
    cx.run_until_parked();
    check(cx, "the left group focused");
}

/// A click on the other group's title focuses that group and renames its
/// own note.
#[gpui::test]
fn clicking_the_other_groups_title_renames_its_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pane-title-rename");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    let left = ws.read_with(cx, |ws, _| ws.panes.focused);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let at = bounds(cx, &format!("editor-title-{}", first.0)).center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.focused, left, "its group has the focus");
        assert_eq!(ws.renaming, Some(first), "its own note is renamed");
    });
}

// ---- the active tab stays in view (desktop-polish-1.md #2) ----

use gpui::px;

/// `n` tabs on different notes in the focused group.
fn many_tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext, n: usize) {
    // Every note, roots and their descendants.
    let ids: Vec<DocId> = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut all = lib.roots().to_vec();
        let mut i = 0;
        while i < all.len() {
            all.extend(lib.children(all[i]).iter().copied());
            i += 1;
        }
        all
    });
    let open_now = ws.read_with(cx, |ws, _| ws.current);
    let mut ids = ids.into_iter().filter(|&id| open_now != Some(id));
    // Notes of its own once those run out; one made here and left blank
    // is dropped, so these count as found, not made here.
    while ws.read_with(cx, |ws, _| ws.tabs.len()) < n {
        let id = ids.next().unwrap_or_else(|| {
            ws.update(cx, |ws, cx| {
                let id = ws.new_note(None, None, cx);
                ws.shared.update(cx, |sh, _| sh.made_here.remove(&id));
                id
            })
        });
        ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(id, false, window, cx));
        cx.run_until_parked();
    }
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), n);
}

/// The active tab's bounds lie inside its strip's.
fn active_in_view(ws: &Entity<Workspace>, cx: &mut VisualTestContext, when: &str) {
    let active = ws.read_with(cx, |ws, _| ws.tabs.active());
    let pane = ws.read_with(cx, |ws, _| ws.panes.focused);
    let strip = bounds(cx, &format!("tab-strip-{pane}"));
    let tab = cx
        .debug_bounds(Box::leak(format!("tab-{pane}-{active}").into_boxed_str()))
        .or_else(|| cx.debug_bounds(Box::leak(format!("tab-{active}").into_boxed_str())))
        .unwrap_or_else(|| panic!("{when}: the active tab is drawn"));
    assert!(
        tab.left() >= strip.left() - px(0.5) && tab.right() <= strip.right() + px(0.5),
        "{when}: the active tab ({active}) is inside the strip: tab {tab:?}, strip {strip:?}"
    );
}

/// 8 tabs in a narrow window, the 6th made active, then the window made
/// narrower: the active tab is in full view each time.
#[gpui::test]
fn the_active_tab_stays_in_view_in_a_narrow_row(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("tabs-in-view");
    let (ws, cx) = open(cx);
    cx.simulate_resize(gpui::size(px(760.), px(600.)));
    cx.run_until_parked();
    many_tabs(&ws, cx, 8);
    active_in_view(&ws, cx, "the last tab opened");
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(5, window, cx));
    cx.run_until_parked();
    active_in_view(&ws, cx, "the 6th made active");
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(0, window, cx));
    cx.run_until_parked();
    active_in_view(&ws, cx, "the 1st made active");
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(5, window, cx));
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(px(620.), px(600.)));
    cx.run_until_parked();
    active_in_view(&ws, cx, "after a resize");
}

/// The same in a group of two, in its own row.
#[gpui::test]
fn the_active_tab_stays_in_view_in_a_groups_own_row(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("tabs-in-view-group");
    let (ws, cx) = open(cx);
    cx.simulate_resize(gpui::size(px(1100.), px(600.)));
    let (_, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    many_tabs(&ws, cx, 8);
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(5, window, cx));
    cx.run_until_parked();
    active_in_view(&ws, cx, "the 6th made active in the right group");
}

// ---- the title row's columns line up with the panels (desktop-polish-1.md #0b) ----

/// Over each open side panel, the title row's part has the same edges as
/// the panel below: the AI strip over the AI panel, the panels' part
/// over the AI panel and the right column together, ending at the window's
/// edge.
fn columns_line_up(cx: &mut VisualTestContext, agent: bool, right: bool, when: &str) {
    let window_w = cx.update(|window, _| window.viewport_size().width);
    let part = bounds(cx, "title-panels");
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
    assert!(near(part.right(), window_w), "{when}: the title row's panels end at the window's edge: {part:?} in {window_w:?}");
    if agent {
        let (strip, panel) = (bounds(cx, "ai-strip"), bounds(cx, "agent-panel"));
        // Its left line is the note's edge; its right one (drawn only with
        // the right panel open, the toggles over the AI panel otherwise)
        // is the right column's.
        assert!(near(strip.left(), panel.left()), "{when}: the AI strip {strip:?} starts at the AI panel {panel:?}");
        if right {
            assert!(near(strip.right(), panel.right()), "{when}: the AI strip {strip:?} ends with the AI panel {panel:?}");
        }
        assert!(near(part.left(), panel.left()), "{when}: the panels' part starts at the AI panel: {part:?} {panel:?}");
    }
    if right {
        let col = bounds(cx, "right-column");
        assert!(near(col.right(), window_w), "{when}: the right column ends at the window's edge");
        if !agent {
            assert!(near(part.left(), col.left()), "{when}: the panels' part starts at the right column: {part:?} {col:?}");
        } else {
            let strip = bounds(cx, "ai-strip");
            assert!(near(strip.right(), col.left()), "{when}: the AI strip ends where the right column starts: {strip:?} {col:?}");
        }
    }
}

fn set_panels(ws: &Entity<Workspace>, cx: &mut VisualTestContext, agent: bool, right: bool, sidebar: bool) {
    ws.update_in(cx, |ws, window, cx| {
        if ws.agent_open != agent {
            ws.toggle_agent(window, cx);
        }
        if ws.subtree_open != right {
            ws.toggle_subtree(window, cx);
        }
        if ws.sidebar_open != sidebar {
            ws.toggle_sidebar(window, cx);
        }
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_title_rows_columns_line_up_with_the_panels(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("title-columns");
    let (ws, cx) = open(cx);
    cx.simulate_resize(gpui::size(px(1400.), px(800.)));
    cx.run_until_parked();
    for groups in [1, 2] {
        if groups == 2 {
            let (_, other) = two_notes(&ws, cx);
            ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
            cx.run_until_parked();
        }
        for sidebar in [true, false] {
            for (agent, right) in [(true, false), (false, true), (true, true)] {
                set_panels(&ws, cx, agent, right, sidebar);
                let when = format!("{groups} group(s), sidebar {sidebar}, AI {agent}, right {right}");
                columns_line_up(cx, agent, right, &when);
            }
        }
    }
    cx.simulate_resize(gpui::size(px(1150.), px(800.)));
    cx.run_until_parked();
    columns_line_up(cx, true, true, "after a resize");
}

// ---- room between the traffic lights and the sidebar toggle ----

/// Sidebar closed, the toggle waits `LIGHTS_GAP` after the green button
/// (the lights start at `lights_at().x`; three of them, 20pt apart, 14pt
/// wide). Open, it sits at the sidebar's right end, further off, at any
/// sidebar width.
#[gpui::test]
fn the_sidebar_toggle_keeps_off_the_traffic_lights(cx: &mut TestAppContext) {
    use crate::app::{LIGHTS_GAP, SIDEBAR_MIN_W};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("toggle-gap");
    let (ws, cx) = open(cx);
    cx.simulate_resize(gpui::size(px(1400.), px(800.)));
    cx.run_until_parked();
    let lights_end = crate::focus::lights_at().x + px(2. * 20. + 14.);
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
    // 8pt more than the 6pt it was. Measured against the number itself,
    // so a change to the constant is a change here too.
    const WANT: f32 = 14.;

    set_panels(&ws, cx, false, false, false);
    let toggle = bounds(cx, "toggle-sidebar");
    assert!(near(toggle.left() - lights_end, px(WANT)), "closed: {toggle:?} after the lights' end {lights_end:?}");
    let note = bounds(cx, "tab-area");
    assert!(near(note.left(), toggle.right()), "closed: the note's part follows the toggle: {note:?} {toggle:?}");

    for w in [SIDEBAR_MIN_W, 260.] {
        ws.update(cx, |ws, cx| {
            ws.sidebar_width = w;
            cx.notify();
        });
        set_panels(&ws, cx, false, false, true);
        let toggle = bounds(cx, "toggle-sidebar");
        assert!(near(toggle.right(), px(w - crate::sidebar::SB_X)), "open at {w}: the toggle ends on the search field's edge: {toggle:?}");
        assert!(toggle.left() - lights_end >= px(WANT), "open at {w}: {toggle:?} keeps off the lights' end {lights_end:?}");
    }
    assert_eq!(LIGHTS_GAP, WANT);
}

// ---- the AI composer stays inside its panel ----

/// At several window widths, with the right panel open and closed, the
/// composer (and its send button) end inside the AI panel and the window.
#[gpui::test]
fn the_ai_composer_stays_inside_its_panel(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-composer");
    let (ws, cx) = open(cx);
    for w in [1920., 1440., 1100.] {
        cx.simulate_resize(gpui::size(px(w), px(1000.)));
        cx.run_until_parked();
        for right in [false, true] {
            set_panels(&ws, cx, true, right, true);
            let (panel, composer) = (bounds(cx, "agent-panel"), bounds(cx, "agent-composer"));
            let when = format!("window {w}, right panel {right}");
            assert!(panel.right() <= px(w) + px(0.5), "{when}: the AI panel {panel:?} is inside the window");
            assert!(
                composer.left() >= panel.left() && composer.right() <= panel.right(),
                "{when}: the composer {composer:?} is inside the AI panel {panel:?}"
            );
            let send = bounds(cx, "agent-send");
            assert!(send.right() <= composer.right(), "{when}: the send button {send:?} is inside the composer {composer:?}");
        }
    }
    // A local model with a long name, in the panel at its narrowest.
    ws.update_in(cx, |ws, window, cx| {
        ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Ollama);
        ws.ai_header.model = "hf.co/unsloth/Qwen2.5-Coder-32B-Instruct-GGUF:Q4_K_M".into();
        ws.set_agent_width(crate::agent_panel::AGENT_MIN_W, window, false);
        cx.notify();
    });
    cx.run_until_parked();
    let (panel, composer) = (bounds(cx, "agent-panel"), bounds(cx, "agent-composer"));
    assert!(composer.right() <= panel.right(), "a long model name: the composer {composer:?} is inside the AI panel {panel:?}");
    let send = bounds(cx, "agent-send");
    assert!(send.left() >= panel.left() && send.right() <= composer.right(), "the send button {send:?} is inside the composer {composer:?}");
}

/// Each group's right-click ends with the AI lock rows for its own note:
/// Lock from AI picked in the left group locks the left note, and in the
/// right group the right one.
#[gpui::test]
fn each_groups_right_click_locks_its_own_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("panes-ai-lock-menu");
    let (ws, cx) = open(cx);
    let (first, other) = two_notes(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(other, window, cx));
    cx.run_until_parked();
    let left = ws.read_with(cx, |ws, _| ws.panes.parked[&0].editor.clone());
    let right = ws.read_with(cx, |ws, _| ws.editor.clone());
    let locked = || {
        let mut out = std::collections::HashSet::new();
        crate::persistence::with_conn(|c| out = crate::ai_lock_ui::locked_in(c));
        out
    };
    for (editor, note, name) in [(left, first, "left"), (right, other, "right")] {
        type_at_start(&editor, cx, "Lockword ");
        let at = editor.read_with(cx, |ed, _| {
            let block = ed.core.doc.blocks[0].id;
            ed.text_cache.borrow().get(&block).expect("laid out").rects_for(1..3)[0].center()
        });
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_event(MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
        cx.simulate_event(MouseUpEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1 });
        cx.run_until_parked();
        let lock = bounds(cx, "ctx-ai-lock").center();
        cx.simulate_mouse_move(lock, None, Modifiers::none());
        press(cx, lock, 1);
        assert!(locked().contains(&note), "{name}: its own note is locked");
        assert!(cx.debug_bounds("ctx-ai-lock").is_none(), "{name}: the menu closed");
    }
    assert_eq!(locked(), std::collections::HashSet::from([first, other]));
}
