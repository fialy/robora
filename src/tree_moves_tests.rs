//! Moving through the note tree with keys (`tree-moves.md`), on a made-up
//! tree: A (A1, A2 (A2a), A3), B. ⌃⌘↑ ↓ ← → in and out of Vim, ␣zk ␣zj,
//! from a table cell, the notices, and Back.

use crate::app::Workspace;
use crate::test_keys::press_command;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{BlockKind, DocId, Pos, Sel};

struct Tree {
    a: DocId,
    a1: DocId,
    a2: DocId,
    a2a: DocId,
    a3: DocId,
    b: DocId,
}

fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (crate::persistence::TestDir, Entity<Workspace>, Tree, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    let t = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let mut note = |title: &str, parent: Option<DocId>, md: &str| {
                let id = lib.create_note(format!("SYNC TEST {title}"), parent).unwrap();
                lib.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown(md);
                id
            };
            let a = note("A", None, "In A.");
            let a1 = note("A1", Some(a), "In A1.");
            let a2 = note("A2", Some(a), "| x | y |\n|---|---|\n| 1 | 2 |\n");
            let a2a = note("A2a", Some(a2), "In A2a.");
            let a3 = note("A3", Some(a), "In A3.");
            let b = note("B", None, "In B.");
            crate::persistence::save_changes(lib);
            Tree { a, a1, a2, a2a, a3, b }
        })
    });
    (dir, ws, t, cx)
}

fn go(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.open(id, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
}

fn current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, _| ws.current)
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone())
}

fn keys(k: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(k);
    cx.run_until_parked();
}

fn vim(ws: &Entity<Workspace>, on: bool, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.editor.update(cx, |ed, cx| ed.set_vim(on, false, cx));
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
}

/// ⌃⌘↑: up one level; at the top it stays, with a quiet notice.
#[gpui::test]
fn up_to_the_parent(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-parent");
    go(&ws, t.a2a, cx);
    press_command(cx, "tree.parent");
    assert_eq!(current(&ws, cx), Some(t.a2));
    press_command(cx, "tree.parent");
    assert_eq!(current(&ws, cx), Some(t.a));
    press_command(cx, "tree.parent");
    assert_eq!(current(&ws, cx), Some(t.a), "already at the top: stays");
    assert_eq!(notice(&ws, cx).as_deref(), Some("Already at the top"));
}

/// ⌃⌘↓: the first child, or the one last visited under this note; a note
/// with none stays, with a notice.
#[gpui::test]
fn into_a_child(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-child");
    go(&ws, t.a, cx);
    press_command(cx, "tree.child");
    assert_eq!(current(&ws, cx), Some(t.a1), "the first child");
    go(&ws, t.a3, cx);
    press_command(cx, "tree.parent");
    assert_eq!(current(&ws, cx), Some(t.a));
    press_command(cx, "tree.child");
    assert_eq!(current(&ws, cx), Some(t.a3), "back into the one last visited");
    go(&ws, t.b, cx);
    press_command(cx, "tree.child");
    assert_eq!(current(&ws, cx), Some(t.b), "no children: stays");
    assert_eq!(notice(&ws, cx).as_deref(), Some("No notes under this one"));
}

/// ⌃⌘→ and ⌃⌘←: as Vim's ]n and [n.
#[gpui::test]
fn next_and_previous_match_vims(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-siblings");
    for (from, forward) in [(t.a1, true), (t.a2, true), (t.a3, true), (t.a2, false), (t.a1, false), (t.b, false), (t.a2a, true)] {
        go(&ws, from, cx);
        press_command(cx, if forward { "tree.next" } else { "tree.previous" });
        let want = ws.read_with(cx, |ws, cx| learning_skills_core::tree_nav::step(ws.lib(cx), from, forward));
        assert_eq!(current(&ws, cx), want, "from {from:?}, forward {forward}");
        vim(&ws, true, cx);
        go(&ws, from, cx);
        keys(if forward { "] n" } else { "[ n" }, cx);
        assert_eq!(current(&ws, cx), want, "Vim's, from {from:?}");
        vim(&ws, false, cx);
    }
}

/// In Vim Normal: the ⌃⌘ arrows too, and ␣zk ␣zj.
#[gpui::test]
fn in_vim_the_arrows_and_the_leader_keys(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-vim");
    go(&ws, t.a2a, cx);
    vim(&ws, true, cx);
    press_command(cx, "tree.parent");
    assert_eq!(current(&ws, cx), Some(t.a2));
    keys("space z k", cx);
    assert_eq!(current(&ws, cx), Some(t.a));
    keys("space z j", cx);
    assert_eq!(current(&ws, cx), Some(t.a2), "the last visited child");
    press_command(cx, "tree.child");
    assert_eq!(current(&ws, cx), Some(t.a2a));
    press_command(cx, "tree.previous");
    let want = ws.read_with(cx, |ws, cx| learning_skills_core::tree_nav::step(ws.lib(cx), t.a2a, false));
    assert_eq!(current(&ws, cx), want);
}

/// The notices through the leader keys: the editor's own key runs the
/// move, and the notice goes back into the editor afterwards (build 998:
/// an update of an entity from inside its own update panics).
#[gpui::test]
fn the_leader_keys_show_their_notices(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-vim-notices");
    go(&ws, t.a, cx);
    vim(&ws, true, cx);
    keys("space z k", cx);
    assert_eq!(current(&ws, cx), Some(t.a));
    assert_eq!(notice(&ws, cx).as_deref(), Some("Already at the top"));
    go(&ws, t.a2a, cx);
    keys("space z j", cx);
    assert_eq!(current(&ws, cx), Some(t.a2a));
    assert_eq!(notice(&ws, cx).as_deref(), Some("No notes under this one"));
}

/// From a table cell, with the caret in it.
#[gpui::test]
fn from_a_table_cell(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-table");
    for on in [false, true] {
        go(&ws, t.a2, cx);
        vim(&ws, on, cx);
        let cell = ws.read_with(cx, |ws, cx| {
            let b = &ws.editor.read(cx).core.doc.blocks[0];
            match &b.kind {
                BlockKind::Table(tb) => tb.rows[1][0].id,
                k => panic!("a table first: {k:?}"),
            }
        });
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.sel = Some(Sel::caret(Pos { block: cell, offset: 0 }))));
        press_command(cx, "tree.parent");
        assert_eq!(current(&ws, cx), Some(t.a), "from a cell, Vim {on}");
        vim(&ws, false, cx);
    }
}

/// Each move joins Back and Forward: Back returns to where it started.
#[gpui::test]
fn back_returns_to_where_it_started(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-history");
    go(&ws, t.a2a, cx);
    press_command(cx, "tree.parent");
    press_command(cx, "tree.parent");
    assert_eq!(current(&ws, cx), Some(t.a));
    ws.update_in(cx, |ws, window, cx| ws.nav_back(window, cx));
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(t.a2));
    ws.update_in(cx, |ws, window, cx| ws.nav_back(window, cx));
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(t.a2a));
    let _ = (t.a1, t.a3);
}

/// The tree's keys are the ⌥⌘ arrows (the ones shown), each bound to
/// its one tree move and to nothing else anywhere, so nothing shadows
/// them: the sidebar's walk gave them up. The older ⌃⌘ arrows still
/// work, and the walk's commands stay, without keys.
#[gpui::test]
fn the_tree_is_on_the_option_command_arrows_and_the_old_keys_still_work(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-option-arrows");
    fn bound(keys: &'static str, cx: &mut VisualTestContext) -> Vec<(String, String)> {
        let stroke = gpui::Keystroke::parse(keys).unwrap();
        cx.update(|_, cx| cx.all_bindings_for_input(&[stroke]).into_iter().map(|b| (b.action().name().to_string(), b.predicate().map(|p| p.to_string()).unwrap_or_default())).collect())
    }
    for (arrow, id, action) in [("up", "tree.parent", "workspace::TreeParent"), ("down", "tree.child", "workspace::TreeChild"), ("left", "tree.previous", "workspace::TreePrevious"), ("right", "tree.next", "workspace::TreeNext")] {
        let (new, old): (&'static str, &'static str) = (format!("cmd-alt-{arrow}").leak(), format!("ctrl-cmd-{arrow}").leak());
        for keys in [new, old] {
            assert_eq!(bound(keys, cx), [(action.to_string(), "Workspace".to_string())], "{keys}");
        }
        assert_eq!(cx.update(|_, cx| crate::shortcuts::key_of_command(id, None, cx)).map(|k| k.to_string()), crate::shortcuts_tests::drawn(new), "{id}: the key shown");
    }
    for id in ["sidebar.previous", "sidebar.next", "sidebar.fold", "sidebar.unfold"] {
        assert!(crate::app::commands::command(id).is_some(), "{id} is still a command");
        assert_eq!(cx.update(|_, cx| crate::shortcuts::key_of_command(id, None, cx)), None, "{id} has no key");
    }
    // The keys themselves (this test is about them): through the tree.
    go(&ws, t.a2a, cx);
    keys("cmd-alt-up", cx);
    assert_eq!(current(&ws, cx), Some(t.a2), "cmd-alt-up: the parent");
    keys("ctrl-cmd-up", cx);
    assert_eq!(current(&ws, cx), Some(t.a), "the old key: the parent");
    keys("ctrl-cmd-down", cx);
    assert_eq!(current(&ws, cx), Some(t.a2), "the old key: back into the child");
    keys("cmd-alt-right", cx);
    assert_eq!(current(&ws, cx), Some(t.a3), "cmd-alt-right: the next note");
    keys("cmd-alt-left", cx);
    assert_eq!(current(&ws, cx), Some(t.a2));
    keys("cmd-alt-down", cx);
    assert_eq!(current(&ws, cx), Some(t.a2a));
}

/// ⌥⌘↑ no longer walks the sidebar. At the top of the tree it has
/// nowhere to go: the highlighted row and the open note are the same
/// before and after (the walk went on to the row above). Lower down it
/// opens the parent, not the row above.
#[gpui::test]
fn the_option_command_arrows_no_longer_walk_the_sidebar(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-not-the-walk");
    let highlight = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.sidebar_highlight);
    let walk_up = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| ws.run_command("sidebar.previous", &serde_json::json!({}), crate::app::commands::By::User, window, cx)).unwrap();
        cx.run_until_parked();
    };
    // What the walk does, still there as a command: from A, and from
    // A3, to the row above.
    go(&ws, t.a, cx);
    walk_up(&ws, cx);
    assert!(current(&ws, cx) != Some(t.a) && highlight(&ws, cx) == current(&ws, cx), "the walk: off A, the highlight with it");
    go(&ws, t.a3, cx);
    walk_up(&ws, cx);
    let above = current(&ws, cx);
    assert!(above.is_some() && above != Some(t.a) && above != Some(t.a3), "the walk: the row above A3");
    // The key: at the top, nothing moves.
    go(&ws, t.a, cx);
    let before = highlight(&ws, cx);
    assert_eq!(before, Some(t.a));
    keys("cmd-alt-up", cx);
    assert_eq!(highlight(&ws, cx), before, "the highlighted row is the same before and after");
    assert_eq!(current(&ws, cx), Some(t.a));
    assert_eq!(notice(&ws, cx).as_deref(), Some("Already at the top"), "the tree's own notice");
    // Lower down: the parent, where the walk went to the row above.
    go(&ws, t.a3, cx);
    keys("cmd-alt-up", cx);
    assert_eq!(current(&ws, cx), Some(t.a), "the parent, not the row above");
}

/// The first three ⌥⌘ arrows of a launch say what they do now; the
/// fourth says nothing, and the old ⌃⌘ arrows never do.
#[gpui::test]
fn the_new_arrows_say_so_three_times_then_no_more(cx: &mut TestAppContext) {
    let (_dir, ws, t, cx) = open(cx, "tree-arrows-notice");
    cx.update(|_, cx| crate::moved_keys::init(cx));
    go(&ws, t.a2, cx);
    let forget = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.notice = None));
    let says = "\u{2325}\u{2318} arrows move through the note tree now.".to_string();
    for (n, (pressed, at, said)) in [
        ("ctrl-cmd-right", t.a3, false),
        ("cmd-alt-left", t.a2, true),
        ("cmd-alt-right", t.a3, true),
        ("ctrl-cmd-left", t.a2, false),
        ("cmd-alt-down", t.a2a, true),
        ("cmd-alt-up", t.a2, false),
        ("cmd-alt-right", t.a3, false),
    ]
    .into_iter()
    .enumerate()
    {
        forget(&ws, cx);
        keys(pressed, cx);
        assert_eq!(current(&ws, cx), Some(at), "press {}: {pressed} still moves", n + 1);
        assert_eq!(notice(&ws, cx), said.then(|| says.clone()), "press {}: {pressed}", n + 1);
    }
    // Its own count: Back's key still says its piece.
    forget(&ws, cx);
    keys("cmd-[", cx);
    assert!(notice(&ws, cx).is_some_and(|n| n.contains("is Back now")), "{:?}", notice(&ws, cx));
}

/// The Shortcuts page: one "Note tree" group with the ⌥⌘ arrows (and the
/// older ⌃⌘ ones beside them), ␣zk ␣zj and Vim's ]n [n ]N [N.
#[gpui::test]
fn one_note_tree_group_on_the_shortcuts_page(cx: &mut TestAppContext) {
    let (_dir, _ws, _t, cx) = open(cx, "tree-shortcuts");
    let rows = cx.update(|_, cx| crate::shortcuts::rows(cx));
    let tree: Vec<String> = rows.iter().filter(|r| r.group == crate::shortcuts::Group::NoteTree).map(|r| r.keys.join(" ")).collect();
    for want in ["\u{2325}\u{2318}\u{2191} \u{2303}\u{2318}\u{2191}", "\u{2325}\u{2318}\u{2193} \u{2303}\u{2318}\u{2193}", "\u{2325}\u{2318}\u{2190} \u{2303}\u{2318}\u{2190}", "\u{2325}\u{2318}\u{2192} \u{2303}\u{2318}\u{2192}", "\u{2423} z k", "\u{2423} z j", "] n", "[ n"] {
        assert!(tree.iter().any(|k| k == want), "{want} in {tree:?}");
    }
    assert_eq!(crate::shortcuts::Group::NoteTree.title(), "Note tree");
}
