//! Vim's leader in the app (vim-leader-keys.md, step 1): Space in Normal
//! mode waits `LEADER_TIMEOUT` for the next key, through GPUI's test
//! clock; a finished sequence does its table row's command.

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::editor::vim::LEADER_TIMEOUT;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Pos, RichText, Sel};
use std::time::Duration;

/// A window on "SYNC TEST A" in Vim's Normal mode, the caret at its
/// start.
pub(crate) fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (crate::persistence::TestDir, Entity<Workspace>, DocId, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    let a = ws.update_in(cx, |ws, window, cx| {
        let a = ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let a = lib.create_note("SYNC TEST A", None).unwrap();
            let mut first = Block::new(BlockId(500), BlockKind::Text);
            first.text = RichText::plain("SYNC TEST");
            lib.get_mut(a).unwrap().blocks = vec![first];
            crate::persistence::save_changes(lib);
            a
        });
        ws.open(a, window, cx);
        a
    });
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.set_vim(true, false, cx);
            ed.core.sel = Some(Sel::caret(Pos { block: BlockId(500), offset: 0 }));
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    (dir, ws, a, cx)
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.unwrap().caret.offset)
}

fn wait(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// A Space with nothing after it waits, then is Vim's step right.
#[gpui::test]
fn a_lone_space_steps_right_when_the_leader_gives_up(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-lone-space");
    assert_eq!(LEADER_TIMEOUT, Duration::from_millis(300));
    cx.simulate_keystrokes("space");
    wait(290, cx);
    assert_eq!(caret(&ws, cx), 0, "still waiting for a leader key");
    wait(20, cx);
    assert_eq!(caret(&ws, cx), 1, "a step right");
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).vim.pending().is_empty()));
}

/// Each key restarts the wait: Space, z, c a little apart, all within the
/// wait of the key before, is `␣zc`, a new note under this one.
#[gpui::test]
fn each_key_restarts_the_leaders_wait(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "leader-restarts");
    cx.simulate_keystrokes("space");
    wait(200, cx);
    cx.simulate_keystrokes("z");
    wait(200, cx);
    cx.simulate_keystrokes("c");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).children(a).len()), 1, "a child of A was made");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(a).unwrap().blocks[0].text.text.clone()), "SYNC TEST", "A untouched on the way");
}

/// Too slow: Space, then `z` after the wait, is a step right and then
/// Vim's own `z` waiting for `zz` / `zt`.
#[gpui::test]
fn a_key_after_the_wait_is_vims_own(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "leader-too-slow");
    cx.simulate_keystrokes("space");
    wait(400, cx);
    cx.simulate_keystrokes("z c");
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), 1);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).children(a).len()), 0, "no child made");
}

/// A row that runs one of the app's commands runs it from the catalog, as
/// its menu item would.
#[gpui::test]
fn a_leader_row_runs_its_command_from_the_catalog(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-run");
    let was = ws.read_with(cx, |ws, _| ws.sidebar_open);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |_, cx| cx.emit(crate::editor::EditorEvent::Run { id: "panel.sidebar", arg: None })));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), !was, "the sidebar shown or hidden");
}

/// ␣r shows or hides the right panel, as ⌘] does (his ask on build 884).
#[gpui::test]
fn space_r_shows_and_hides_the_right_panel(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-r");
    let open = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.subtree_open);
    let was = open(&ws, cx);
    for want in [!was, was, !was] {
        cx.simulate_keystrokes("space r");
        cx.run_until_parked();
        assert_eq!(open(&ws, cx), want);
        ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    }
}

/// His Neovim's leader keys that map to commands the app has (step 2),
/// each a row of core's table, and each a command the catalog takes as
/// the row gives it.
#[test]
fn his_leader_keys_are_rows_the_catalog_takes() {
    use learning_skills_core::editor::vim::{LEADER_KEYS, LeaderDo};
    // A command id and its number; `None`: a row that does nothing.
    type Does = Option<(&'static str, Option<u32>)>;
    let want: &[(&str, Does)] = &[
        ("e", Some(("panel.sidebar", None))),
        ("r", Some(("panel.subtree", None))),
        ("fo", Some(("focus.sidebar", None))),
        ("1", Some(("tab.go", Some(1)))),
        ("2", Some(("tab.go", Some(2)))),
        ("3", Some(("tab.go", Some(3)))),
        ("q", Some(("tab.close_keep_window", None))),
        ("w", None),
        ("sg", Some(("search.open", None))),
        (" ", Some(("tab.switch_picker", None))),
        ("ar", Some(("panel.outline", None))),
        ("ft", Some(("focus.tabs", None))),
        ("s.", Some(("search.recent", None))),
        ("sf", Some(("search.titles", None))),
        ("sw", Some(("search.word", None))),
        ("sr", Some(("search.open", None))),
        ("ff", Some(("sidebar.reveal_open", None))),
        ("v", Some(("pane.open_right", None))),
        ("zp", Some(("ai.ask_about", None))),
        ("zm", Some(("note.move_picker", None))),
        ("zD", Some(("note.delete", None))),
        ("zo", Some(("search.open", None))),
        ("zs", Some(("search.open", None))),
        ("zn", Some(("note.new", None))),
        ("za", Some(("focus.agent", None))),
        ("zt", Some(("panel.sidebar", None))),
    ];
    for (keys, does) in want {
        let row = LEADER_KEYS.iter().find(|k| k.keys == *keys).unwrap_or_else(|| panic!("no row for \u{2423}{keys}"));
        let got = match row.does {
            LeaderDo::Run { id, arg } => Some((id, arg)),
            LeaderDo::Nothing => None,
            LeaderDo::View(v) => panic!("\u{2423}{keys} is a view command ({v:?})"),
        };
        assert_eq!(got, *does, "\u{2423}{keys}");
        assert!(!row.title.is_empty(), "\u{2423}{keys} has a title for the list");
    }
    for k in LEADER_KEYS {
        if let LeaderDo::Run { id, arg } = k.does {
            let args = arg.map_or(serde_json::json!({}), |n| serde_json::json!({ "n": n }));
            assert!(crate::app::commands::check(id, &args, crate::app::commands::By::User).is_ok(), "\u{2423}{}: {id} {args}", k.keys);
        }
    }
}

/// A row runs its command through the keys: `␣e` the sidebar, `␣2` the
/// second tab, `␣zn` a new note; `␣w` does nothing at all.
#[gpui::test]
fn leader_rows_do_their_commands_from_the_keys(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-rows");
    let was = ws.read_with(cx, |ws, _| ws.sidebar_open);
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), !was, "␣e");

    let notes = ws.read_with(cx, |ws, cx| ws.lib(cx).len());
    cx.simulate_keystrokes("space w");
    wait(400, cx);
    assert_eq!(caret(&ws, cx), 0, "␣w: no step right, nothing typed");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).len()), notes);

    ws.update_in(cx, |ws, window, cx| {
        let b = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST B", None).unwrap());
        ws.open_in_new_tab(b, true, window, cx);
    });
    ws.update_in(cx, |ws, window, cx| ws.run_command("tab.go", &serde_json::json!({ "n": 1 }), crate::app::commands::By::User, window, cx)).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.active()), 0);
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.tabs().len()), 2);
    cx.simulate_keystrokes("space 2");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.active()), 1, "␣2: the second tab");

    ws.update_in(cx, |ws, window, cx| ws.run_command("tab.go", &serde_json::json!({ "n": 1 }), crate::app::commands::By::User, window, cx)).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    let notes = ws.read_with(cx, |ws, cx| ws.lib(cx).len());
    cx.simulate_keystrokes("space z n");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).len()), notes + 1, "␣zn: a new note");
}

fn query(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (bool, String, bool) {
    ws.read_with(cx, |ws, cx| (ws.search.open, ws.search.query(cx), ws.search.titles_only))
}

fn close_search(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update_in(cx, crate::search_overlay::close_search);
    cx.run_until_parked();
}

/// `␣sf` searches titles only, `␣sg` titles and text again, `␣sw` the word
/// under the cursor, `␣s.` the recent notes (an empty query), `␣sr` the
/// last query again.
#[gpui::test]
fn leader_search_rows(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-search");
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let w = lib.create_note("SYNC TEST Werk", None).unwrap();
            let mut b = Block::new(BlockId(900), BlockKind::Text);
            b.text = RichText::plain("matrices");
            lib.get_mut(w).unwrap().blocks = vec![b];
            lib.create_note("SYNC TEST Matrices", None).unwrap();
        })
    });
    cx.simulate_keystrokes("space s f");
    cx.run_until_parked();
    ws.update(cx, |ws, cx| crate::search_overlay::set_query(ws, "matrices", cx));
    let titles: Vec<String> = ws.read_with(cx, |ws, _| ws.search.results.iter().map(|h| h.title.clone()).collect());
    assert_eq!(titles, ["SYNC TEST Matrices"], "␣sf: titles only");
    assert!(query(&ws, cx).2);
    close_search(&ws, cx);

    cx.simulate_keystrokes("space s r");
    cx.run_until_parked();
    assert_eq!(query(&ws, cx), (true, "matrices".into(), false), "␣sr: the last query, titles and text");
    assert_eq!(ws.read_with(cx, |ws, _| ws.search.results.len()), 2);
    close_search(&ws, cx);

    cx.simulate_keystrokes("space s w");
    cx.run_until_parked();
    assert_eq!(query(&ws, cx), (true, "SYNC".into(), false), "␣sw: the word under the cursor");
    close_search(&ws, cx);

    cx.simulate_keystrokes("space s .");
    cx.run_until_parked();
    assert_eq!(query(&ws, cx), (true, String::new(), false), "␣s.: the recent notes");
}

/// `␣ff` shows the open note in the sidebar, `␣v` opens it to the right,
/// `␣zp` asks the AI about it, `␣zm` opens Move to…, and `␣zD` deletes it
/// only after asking.
#[gpui::test]
fn leader_note_rows(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "leader-note");
    let (b, b1) = ws.update_in(cx, |ws, window, cx| {
        let (b, b1) = ws.shared.update(cx, |sh, _| {
            let b = sh.library.create_note("SYNC TEST B", Some(a)).unwrap();
            let b1 = sh.library.create_note("SYNC TEST B1", Some(b)).unwrap();
            sh.collapsed.insert(a);
            sh.collapsed.insert(b);
            (b, b1)
        });
        ws.sidebar_open = false;
        ws.open(b1, window, cx);
        ws.refocus_editor(window, cx);
        (b, b1)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("space f f");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.sidebar_open), "␣ff: the sidebar open");
    assert!(ws.read_with(cx, |ws, cx| !ws.shared.read(cx).collapsed.contains(&a) && !ws.shared.read(cx).collapsed.contains(&b)), "its parents unfolded");

    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("space z m");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.move_picker.is_some()), "␣zm: Move to…");
    ws.update(cx, |ws, cx| {
        ws.move_picker = None;
        cx.notify();
    });

    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("space z p");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.agent_open && ws.asking_about.len() == 1), "␣zp: a chip for the note, in the AI panel");

    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("space z D");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "␣zD asks first");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(b1).is_some()), "Cancel keeps it");
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("space z D");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(b1).is_none()), "Delete deletes it");

    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    let panes = ws.read_with(cx, |ws, _| ws.panes.count());
    cx.simulate_keystrokes("space v");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.count()), panes + 1, "␣v: a pane to the right");
}

/// ⌥← and ⌥→ with the keys in the sidebar make it narrower and wider.
#[gpui::test]
fn alt_arrows_resize_the_sidebar_that_has_the_keys(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-resize");
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.sidebar_width = 260.;
        cx.notify();
    });
    cx.simulate_keystrokes("cmd-alt-l");
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-right");
    let wider = ws.read_with(cx, |ws, _| ws.sidebar_width);
    assert!(wider > 260., "wider: {wider}");
    cx.simulate_keystrokes("alt-left alt-left");
    let narrower = ws.read_with(cx, |ws, _| ws.sidebar_width);
    assert!(narrower < 260., "narrower: {narrower}");
    // In the note, ⌥← and ⌥→ are left as they were.
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("alt-right");
    assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_width), narrower);
}

/// ␣q closes the tab, never the window or the app (coordination,
/// 2026-12-22, after 884 quit on it): with one tab left, nothing closes
/// and it says why. ⌘W keeps closing the window on the last tab.
#[gpui::test]
fn space_q_closes_the_tab_but_never_the_window(cx: &mut TestAppContext) {
    let (_dir, ws, _, cx) = open(cx, "leader-q");
    ws.update_in(cx, |ws, window, cx| {
        let b = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST B", None).unwrap());
        ws.open_in_new_tab(b, true, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    let windows = cx.windows().len();
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.tabs().len()), 2);
    cx.simulate_keystrokes("space q");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.tabs().len()), 1, "␣q closed a tab");
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("space q");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows, "the last tab: the window stays");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.tabs().len()), 1);
    assert_eq!(
        ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone()).as_deref(),
        Some("The last tab stays open: \u{2318}W closes the window")
    );
}
