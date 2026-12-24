use super::*;
use learning_skills_core::Library;

fn lib() -> (Library, Vec<DocId>) {
    let mut l = Library::new();
    let ids = ["A", "B", "C", "D"].iter().map(|t| l.create_note(t.to_string(), None).unwrap()).collect();
    (l, ids)
}

fn tab(id: DocId, history: &[DocId], cursor: usize) -> Tab {
    Tab { id, history: history.to_vec(), cursor }
}

/// Two panes side by side, B's history going back to A.
fn two_panes(ids: &[DocId]) -> WindowState {
    WindowState {
        place: Some(WindowPlace { x: 10., y: 20., w: 1200., h: 800., fullscreen: false, display: Some("screen-1".into()) }),
        sidebar_open: true,
        sidebar_width: 260.,
        subtree_open: false,
        right_width: 300.,
        agent_open: true,
        agent_width: 380.,
        layout: Node::Split { ratio: 0.6, a: Box::new(Node::Leaf(0)), b: Box::new(Node::Leaf(3)) },
        focused: 3,
        panes: vec![
            (0, PaneTabs { tabs: vec![tab(ids[0], &[ids[0]], 0), tab(ids[1], &[ids[0], ids[1]], 1)], active: 1 }),
            (3, PaneTabs { tabs: vec![tab(ids[2], &[ids[2]], 0)], active: 0 }),
        ],
    }
}

#[test]
fn every_window_comes_back_as_it_was_kept() {
    let (lib, ids) = lib();
    let one = two_panes(&ids);
    let mut other = two_panes(&ids);
    other.layout = Node::Leaf(0);
    other.focused = 0;
    other.panes.truncate(1);
    other.place = None;
    let kept = to_meta(&[one.clone(), other.clone()]);
    assert_eq!(from_meta(&kept, &lib), vec![one, other]);
}

#[test]
fn a_note_gone_since_leaves_its_tab_and_every_history() {
    let (mut lib, ids) = lib();
    let kept = to_meta(&[two_panes(&ids)]);
    lib.remove(ids[0]);
    let w = &from_meta(&kept, &lib)[0];
    let left = &w.panes[0].1;
    assert_eq!(left.tabs, vec![tab(ids[1], &[ids[1]], 0)], "A's tab gone, and A out of B's history");
    assert_eq!(left.active, 0, "B still the shown one");
}

#[test]
fn a_pane_with_nothing_left_goes_and_its_neighbour_takes_the_room() {
    let (mut lib, ids) = lib();
    let kept = to_meta(&[two_panes(&ids)]);
    lib.remove(ids[2]);
    let w = &from_meta(&kept, &lib)[0];
    assert_eq!(w.layout, Node::Leaf(0));
    assert_eq!(w.focused, 0, "the focus moves to a pane that's there");
    assert_eq!(w.panes.len(), 1);
}

#[test]
fn a_window_with_nothing_left_is_dropped() {
    let (mut lib, ids) = lib();
    let mut w = two_panes(&ids);
    w.layout = Node::Leaf(3);
    w.panes.remove(0);
    let kept = to_meta(&[w, two_panes(&ids)]);
    lib.remove(ids[2]);
    let back = from_meta(&kept, &lib);
    assert_eq!(back.len(), 1, "the window on C alone is gone; the other stays");
}

#[test]
fn what_cant_be_read_restores_nothing() {
    let (lib, ids) = lib();
    for bad in ["", "nope", "{}", "[1, 2]", r#"[{"layout": 0}]"#, r#"[{"layout": {"ratio": 0.5, "a": 0, "b": 0}, "panes": []}]"#] {
        assert!(from_meta(bad, &lib).is_empty(), "{bad:?}");
    }
    // A layout naming a pane twice is a broken one.
    let mut w = two_panes(&ids);
    w.layout = Node::Split { ratio: 0.5, a: Box::new(Node::Leaf(0)), b: Box::new(Node::Leaf(0)) };
    assert!(from_meta(&to_meta(&[w]), &lib).is_empty());
    // A ratio past the limits is brought back inside them.
    let mut w = two_panes(&ids);
    w.layout = Node::Split { ratio: 0.99, a: Box::new(Node::Leaf(0)), b: Box::new(Node::Leaf(3)) };
    let back = from_meta(&to_meta(&[w]), &lib);
    assert!(matches!(back[0].layout, Node::Split { ratio, .. } if ratio == RATIO_MAX));
}

#[test]
fn a_deep_layout_or_a_long_list_is_cut_short() {
    let (lib, ids) = lib();
    let mut deep = String::from("0");
    for _ in 0..40 {
        deep = format!(r#"{{"ratio": 0.5, "a": {deep}, "b": 3}}"#);
    }
    let v = format!(r#"[{{"layout": {deep}, "focused": 0, "panes": []}}]"#);
    assert!(from_meta(&v, &lib).is_empty());
    let many = vec![two_panes(&ids); MAX_WINDOWS + 5];
    assert_eq!(from_meta(&to_meta(&many), &lib).len(), MAX_WINDOWS);
}
