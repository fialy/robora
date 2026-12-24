//! Keys that changed (shortcuts-rework.md, step 4), said for one release.
//! The key that was Back goes nowhere and says where Back is now. A key
//! that still works but does something else (the one that showed the
//! sidebar now goes back) says so the first few times it's pressed.
//! So do the arrows that walked the sidebar and now move through the
//! note tree (step 5). Nothing is stored: the counts are in memory, per
//! launch. (Step 17 of the plan removes this file.)

use crate::app::{NavBack, NavForward, ToggleSidebar, ToggleSubtree, TreeChild, TreeNext, TreeParent, TreePrevious, Workspace};
use gpui::{Action, App, Context, Global, KeystrokeEvent, Keystroke, Window};

/// How many presses per launch say that a key changed.
pub const TIMES: usize = 3;

/// The presses that have said so, this launch: Back's and Forward's
/// keys, and the note tree's arrows.
#[derive(Default)]
struct Said([usize; 2]);

impl Global for Said {}

/// Watches the keys pressed, for the ones that changed.
pub fn init(cx: &mut App) {
    cx.observe_keystrokes(pressed).detach();
}

/// What `key` says when it has just run `action` and used to do
/// something else: what it is now, and where the old command went (its
/// key read from the bindings); and which count it adds to.
fn changed(action: &dyn Action, key: &Keystroke, cx: &App) -> Option<(usize, String)> {
    let pressed = crate::shortcuts::mac(key);
    let now = |a: &dyn Action| crate::shortcuts::key_of(a, cx);
    let a = action.as_any();
    if a.is::<NavBack>() {
        Some((0, format!("{pressed} is Back now. The sidebar is {}.", now(&ToggleSidebar)?)))
    } else if a.is::<NavForward>() {
        Some((0, format!("{pressed} is Forward now. The notes under this one are {}.", now(&ToggleSubtree)?)))
    } else if (a.is::<TreeParent>() || a.is::<TreeChild>() || a.is::<TreePrevious>() || a.is::<TreeNext>()) && key.modifiers.alt {
        // The arrows that walked the sidebar; the tree's older keys
        // (with Control) do what they always did.
        let held = crate::shortcuts::mac(&Keystroke { modifiers: key.modifiers, ..Default::default() });
        Some((1, format!("{held} arrows move through the note tree now.")))
    } else {
        None
    }
}

/// After a key ran its action: the first `TIMES` presses of a changed
/// key add its notice in that window. Not while a notice that says
/// something was lost shows or waits (`loss_showing_or_waiting`).
fn pressed(ev: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let Some((which, words)) = ev.action.as_deref().and_then(|a| changed(a, &ev.keystroke, cx)) else { return };
    if cx.default_global::<Said>().0[which] >= TIMES {
        return;
    }
    let Some(Some(ws)) = window.root::<Workspace>() else { return };
    // Never over a notice that says something was lost: this one is
    // left unsaid, and the press isn't counted.
    if ws.read(cx).editor.read(cx).loss_showing_or_waiting() {
        return;
    }
    cx.default_global::<Said>().0[which] += 1;
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.show_notice(words, cx)));
}

impl Workspace {
    /// The key that was Back: the open note stays, and a notice names
    /// Back's key.
    pub(crate) fn back_key_moved(&mut self, cx: &mut Context<Self>) {
        let Some(key) = crate::shortcuts::key_of(&NavBack, cx) else { return };
        // Never over a notice that says something was lost.
        if self.editor.read(cx).loss_showing_or_waiting() {
            return;
        }
        self.editor.update(cx, |ed, cx| ed.show_notice(format!("Back is now {key}"), cx));
    }
}

#[cfg(test)]
mod tests {
    use crate::app::Workspace;
    use crate::leader_keys_tests::open;
    use crate::shortcuts_tests::drawn;
    use crate::test_keys::{press, press_command};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use learning_skills_core::{BlockId, DocId, Pos, Sel};

    fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text())
    }

    fn forget_notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.notice = None));
    }

    /// A then B opened in the one tab, the keys in the note.
    fn a_then_b(ws: &Entity<Workspace>, a: DocId, cx: &mut VisualTestContext) -> DocId {
        let b = ws.update_in(cx, |ws, window, cx| {
            let b = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST B", Some(a)).unwrap());
            ws.open(b, window, cx);
            ws.refocus_editor(window, cx);
            b
        });
        cx.run_until_parked();
        b
    }

    fn current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
        ws.read_with(cx, |ws, _| ws.current)
    }

    /// Each new key is bound to its one action in its own context and to
    /// nothing else anywhere, so it shadows nothing and nothing shadows
    /// it (gpui: the deepest context wins, then the last bound).
    #[gpui::test]
    fn each_new_key_is_bound_once_to_its_own_action(cx: &mut TestAppContext) {
        let (_dir, _ws, _, cx) = open(cx, "moved-keys-bound");
        fn bound(keys: &'static str, cx: &mut VisualTestContext) -> Vec<(String, String)> {
            let stroke = gpui::Keystroke::parse(keys).unwrap();
            let mut all: Vec<(String, String)> = cx.update(|_, cx| {
                cx.all_bindings_for_input(&[stroke]).into_iter().map(|b| (b.action().name().to_string(), b.predicate().map(|p| p.to_string()).unwrap_or_default())).collect()
            });
            all.sort();
            all
        }
        let own = |action: &str, contexts: &[&str]| -> Vec<(String, String)> { contexts.iter().map(|c| (action.to_string(), c.to_string())).collect() };
        assert_eq!(bound("cmd-i", cx), own("editor::Italic", &["Editor", crate::editor::vim::CONTEXT]), "Italic, in a note, with and without Vim");
        assert_eq!(bound("cmd-[", cx), own("workspace::NavBack", &["Workspace"]));
        assert_eq!(bound("cmd-]", cx), own("workspace::NavForward", &["Workspace"]));
        assert_eq!(bound("cmd-shift-l", cx), own("workspace::ToggleSidebar", &["Workspace"]));
        assert_eq!(bound("cmd-shift-r", cx), own("workspace::ToggleSubtree", &["Workspace"]));
        assert_eq!(bound("cmd-o", cx), own("workspace::BackKeyMoved", &["Workspace"]), "the old Back says where Back went");
        // The keys beside them stay what they were.
        assert_eq!(bound("cmd-l", cx), own("editor::AskAboutSelection", &["Editor", crate::editor::vim::CONTEXT]));
        assert_eq!(bound("cmd-alt-l", cx), own("workspace::FocusSidebar", &["Workspace"]));
        assert_eq!(bound("cmd-alt-r", cx), own("workspace::FocusRightPanel", &["Workspace"]));
        assert_eq!(bound("cmd-shift-i", cx), own("workspace::ToggleLive", &["Workspace"]));
        assert_eq!(bound("ctrl-o", cx), own("vim::CtrlO", &[crate::editor::vim::CONTEXT]), "Vim's own back");
        assert_eq!(bound("ctrl-i", cx), own("vim::CtrlI", &[crate::editor::vim::CONTEXT]), "Vim's own forward");
        cx.update(|_, cx| {
            let key = |id: &str| crate::shortcuts::key_of_command(id, None, cx).map(|k| k.to_string());
            assert_eq!(key("nav.back"), drawn("cmd-["));
            assert_eq!(key("nav.forward"), drawn("cmd-]"));
            assert_eq!(key("panel.sidebar"), drawn("cmd-shift-l"));
            assert_eq!(key("panel.subtree"), drawn("cmd-shift-r"));
        });
    }

    #[gpui::test]
    fn italics_key_makes_the_selection_italic_with_and_without_vim(cx: &mut TestAppContext) {
        let (_dir, ws, _, cx) = open(cx, "moved-keys-italic");
        assert_eq!(cx.update(|_, cx| crate::shortcuts::key_of(&crate::editor::Italic, cx)).map(|k| k.to_string()), drawn("cmd-i"));
        for vim in [false, true] {
            ws.update_in(cx, |ws, window, cx| {
                ws.editor.update(cx, |ed, cx| {
                    ed.set_vim(vim, false, cx);
                    let caret = Pos { block: BlockId(500), offset: if vim { 0 } else { 4 } };
                    ed.core.sel = Some(Sel { anchor: Pos { block: BlockId(500), offset: 0 }, caret });
                });
                ws.refocus_editor(window, cx);
            });
            cx.run_until_parked();
            if vim {
                // The same four letters, selected in Visual.
                cx.simulate_keystrokes("v l l l");
                cx.run_until_parked();
            }
            let italic = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
                let text = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.clone());
                (text.all_marks(0..4, |m| m.italic), text.all_marks(4..9, |m| !m.italic))
            };
            let before = ws.read_with(cx, |ws, _| ws.current);
            press(cx, &crate::editor::Italic);
            assert_eq!(italic(&ws, cx), (true, true), "vim {vim}: the selection is italic, and nothing else");
            assert_eq!(ws.read_with(cx, |ws, _| ws.current), before, "vim {vim}: it goes nowhere");
            press(cx, &crate::editor::Italic);
            assert_eq!(italic(&ws, cx).0, false, "vim {vim}: and off again");
        }
    }

    #[gpui::test]
    fn backs_and_forwards_keys_go_back_and_forward(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-nav");
        let b = a_then_b(&ws, a, cx);
        assert_eq!(current(&ws, cx), Some(b));
        press_command(cx, "nav.back");
        assert_eq!(current(&ws, cx), Some(a), "back: A");
        press_command(cx, "nav.forward");
        assert_eq!(current(&ws, cx), Some(b), "forward: B");
        // The keys themselves, as he presses them.
        cx.simulate_keystrokes("cmd-[");
        cx.run_until_parked();
        assert_eq!(current(&ws, cx), Some(a), "\u{201C}cmd-[\u{201D}: back");
        cx.simulate_keystrokes("cmd-]");
        cx.run_until_parked();
        assert_eq!(current(&ws, cx), Some(b), "\u{201C}cmd-]\u{201D}: forward");
    }

    /// The old Back key (the physical key: this test is about it).
    #[gpui::test]
    fn the_old_back_key_says_where_back_is_and_goes_nowhere(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-old-back");
        cx.update(|_, cx| super::init(cx));
        let b = a_then_b(&ws, a, cx);
        let sidebar = ws.read_with(cx, |ws, _| ws.sidebar_open);
        for _ in 0..5 {
            forget_notice(&ws, cx);
            cx.simulate_keystrokes("cmd-o");
            cx.run_until_parked();
            assert_eq!(notice(&ws, cx), Some(format!("Back is now {}", drawn("cmd-[").unwrap())), "every press says it");
            assert_eq!(current(&ws, cx), Some(b), "the open note stays");
        }
        assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), sidebar);
        // It follows Back's key.
        cx.update(|_, cx| {
            cx.clear_key_bindings();
            cx.bind_keys([
                gpui::KeyBinding::new("cmd-o", crate::app::BackKeyMoved, Some("Workspace")),
                gpui::KeyBinding::new("cmd-shift-y", crate::app::NavBack, Some("Workspace")),
            ]);
        });
        forget_notice(&ws, cx);
        cx.simulate_keystrokes("cmd-o");
        cx.run_until_parked();
        assert_eq!(notice(&ws, cx), Some(format!("Back is now {}", drawn("cmd-shift-y").unwrap())));
    }

    /// The keys that changed what they do say so three times a launch
    /// (the physical keys: this test is about them).
    #[gpui::test]
    fn a_changed_key_says_so_three_times_then_no_more(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-three");
        cx.update(|_, cx| super::init(cx));
        let b = a_then_b(&ws, a, cx);
        let key = |keys: &'static str| drawn(keys).unwrap();
        let back = format!("{} is Back now. The sidebar is {}.", key("cmd-["), key("cmd-shift-l"));
        let forward = format!("{} is Forward now. The notes under this one are {}.", key("cmd-]"), key("cmd-shift-r"));
        let sidebar = ws.read_with(cx, |ws, _| ws.sidebar_open);
        for (n, (keys, at, says)) in [("cmd-[", a, Some(&back)), ("cmd-]", b, Some(&forward)), ("cmd-[", a, Some(&back)), ("cmd-]", b, None), ("cmd-[", a, None)].into_iter().enumerate() {
            forget_notice(&ws, cx);
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            assert_eq!(current(&ws, cx), Some(at), "press {}: {keys} still goes", n + 1);
            assert_eq!(notice(&ws, cx), says.cloned(), "press {}: {keys}", n + 1);
        }
        assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), sidebar, "the sidebar isn't touched by them");
        // The new sidebar key says nothing, and neither does a click's Back.
        press_command(cx, "panel.sidebar");
        assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), !sidebar);
        assert_eq!(notice(&ws, cx), None);
    }

    const LOSS: &str = "SYNC TEST lost its title to another device";

    /// A sync round's notice that something was lost, showing.
    fn show_loss(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
        forget_notice(ws, cx);
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.queue_loss(LOSS.to_string(), None, Vec::new(), cx)));
        assert_eq!(notice(ws, cx).as_deref(), Some(LOSS));
    }

    /// A notice that says something was lost (a sync round's) is never
    /// replaced by a changed key's: the key still does its work, says
    /// nothing, and that press isn't one of the three.
    #[gpui::test]
    fn backs_key_never_replaces_a_loss_notice(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-loss");
        cx.update(|_, cx| super::init(cx));
        let b = a_then_b(&ws, a, cx);
        show_loss(&ws, cx);
        cx.simulate_keystrokes("cmd-[");
        cx.run_until_parked();
        assert_eq!(current(&ws, cx), Some(a), "Back still happened");
        assert_eq!(notice(&ws, cx).as_deref(), Some(LOSS), "the loss is still showing");
        assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts()).is_empty(), "and nothing waits behind it");
        // A loss waiting behind another notice is not pushed back either.
        forget_notice(&ws, cx);
        ws.update(cx, |ws, cx| {
            ws.editor.update(cx, |ed, cx| {
                ed.queue_notice("SYNC TEST plain".to_string(), cx);
                ed.queue_loss(LOSS.to_string(), None, Vec::new(), cx);
            })
        });
        cx.simulate_keystrokes("cmd-]");
        cx.run_until_parked();
        assert_eq!(current(&ws, cx), Some(b), "Forward still happened");
        assert_eq!(notice(&ws, cx).as_deref(), Some("SYNC TEST plain"), "what shows stays");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts()), [LOSS], "the loss is next");
        // Neither press was one of the three: with nothing showing,
        // the keys say their change as before, three times.
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.forget_waiting()));
        let key = |keys: &'static str| drawn(keys).unwrap();
        let back = format!("{} is Back now. The sidebar is {}.", key("cmd-["), key("cmd-shift-l"));
        let forward = format!("{} is Forward now. The notes under this one are {}.", key("cmd-]"), key("cmd-shift-r"));
        for (n, (keys, says)) in [("cmd-[", Some(&back)), ("cmd-]", Some(&forward)), ("cmd-[", Some(&back)), ("cmd-]", None)].into_iter().enumerate() {
            forget_notice(&ws, cx);
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            assert_eq!(notice(&ws, cx), says.cloned(), "press {}: {keys}", n + 1);
        }
    }

    /// The key that was Back, the same: the loss stays; with nothing
    /// showing it says where Back is, as before.
    #[gpui::test]
    fn the_old_back_key_never_replaces_a_loss_notice(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-loss-old-back");
        cx.update(|_, cx| super::init(cx));
        let b = a_then_b(&ws, a, cx);
        show_loss(&ws, cx);
        cx.simulate_keystrokes("cmd-o");
        cx.run_until_parked();
        assert_eq!(notice(&ws, cx).as_deref(), Some(LOSS), "the loss is still showing");
        assert_eq!(current(&ws, cx), Some(b), "the open note stays");
        forget_notice(&ws, cx);
        cx.simulate_keystrokes("cmd-o");
        cx.run_until_parked();
        assert_eq!(notice(&ws, cx), Some(format!("Back is now {}", drawn("cmd-[").unwrap())));
    }

    /// And a note tree arrow: it moves, the loss stays, and the press
    /// isn't one of the three.
    #[gpui::test]
    fn a_tree_arrow_never_replaces_a_loss_notice(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-loss-arrow");
        cx.update(|_, cx| super::init(cx));
        let b = a_then_b(&ws, a, cx);
        show_loss(&ws, cx);
        cx.simulate_keystrokes("cmd-alt-up");
        cx.run_until_parked();
        assert_eq!(current(&ws, cx), Some(a), "the arrow still moved: B's parent");
        assert_eq!(notice(&ws, cx).as_deref(), Some(LOSS), "the loss is still showing");
        for n in 0..4 {
            forget_notice(&ws, cx);
            cx.simulate_keystrokes(if n % 2 == 0 { "cmd-alt-down" } else { "cmd-alt-up" });
            cx.run_until_parked();
            assert_eq!(current(&ws, cx), Some(if n % 2 == 0 { b } else { a }));
            assert_eq!(notice(&ws, cx).is_some_and(|n| n.contains("arrows move through the note tree now")), n < 3, "arrow press {}: {:?}", n + 1, notice(&ws, cx));
        }
    }

    /// A fresh launch counts from nothing: the count isn't stored.
    #[gpui::test]
    fn the_count_is_per_launch(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "moved-keys-launch");
        cx.update(|_, cx| super::init(cx));
        a_then_b(&ws, a, cx);
        cx.simulate_keystrokes("cmd-[");
        cx.run_until_parked();
        assert!(notice(&ws, cx).is_some_and(|n| n.contains("is Back now")), "{:?}", notice(&ws, cx));
        assert!(!include_str!("moved_keys.rs").contains(concat!("write_", "meta")), "nothing stored");
    }
}
