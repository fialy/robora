//! The tries at a line, drawn as one group, with every key and menu still
//! working on their own blocks.

use crate::app::Workspace;
use crate::clip::tests::{LEN, sel, sounding, wait};
use crate::recording::tests::{B, click, crash, deny, edit, flush, guard, note, notice, open, stop};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};

const LINK: BlockId = BlockId(500);

/// The link, tries 1 to `a` at 0:42 (blocks 601…), 1 to `b` at 1:15
/// (701…), and a paragraph.
fn tries(ws: &Entity<Workspace>, a: u32, b: u32, cx: &mut VisualTestContext) -> DocId {
    let n = note(ws, "SYNC TEST video", cx);
    let dir = crate::persistence::app_dir().join("audio");
    std::fs::create_dir_all(&dir).unwrap();
    edit(ws, cx, |core| {
        let all = (1..=a).map(|n| (600 + n, 42, n)).chain((1..=b).map(|n| (700 + n, 75, n)));
        for (i, (id, line, n)) in all.enumerate() {
            let src = format!("t{id}.m4a");
            std::fs::write(dir.join(&src), b"SYNC TEST").unwrap();
            let mut b = Block::new(BlockId(id.into()), BlockKind::Audio { src, duration_s: LEN });
            b.text = RichText::plain(crate::tries::Try { line, n }.name());
            core.doc.blocks.insert(1 + i, b);
        }
        core.touch();
    });
    flush(ws, cx);
    n
}

fn ids(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<u64> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().map(|b| b.id.0).collect())
}

fn put_caret(ws: &Entity<Workspace>, id: u64, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    edit(ws, cx, |core| core.set_sel(Sel::caret(Pos { block: BlockId(id), offset: 0 })));
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> u64 {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.unwrap().caret.block.0)
}

/// The try the group with `id` shows.
fn shows(ws: &Entity<Workspace>, id: u64, cx: &mut VisualTestContext) -> u64 {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).seen_as(BlockId(id)).0)
}

fn at(name: &str, id: u64) -> &'static str {
    sel(name, BlockId(id))
}

#[gpui::test]
fn each_line_is_one_group_and_no_box(cx: &mut TestAppContext) {
    let _g = guard("tries-group");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 2, cx);
    let (one, two) = (cx.debug_bounds(at("tries", 601)).unwrap(), cx.debug_bounds(at("tries", 701)).unwrap());
    assert!(two.top() >= one.bottom(), "the second line below the first");
    for id in [601, 602, 603, 701, 702] {
        assert!(cx.debug_bounds(at("audio-pill", id)).is_none(), "{id}: not a recording's box");
        assert!(cx.debug_bounds(at("try", id)).is_some(), "{id}: its number");
    }
    assert!(two.bottom() - one.top() < px(260.), "the others take no room: {one:?} {two:?}");
    assert_eq!((shows(&ws, 601, cx), shows(&ws, 701, cx)), (603, 702), "the latest");
    // The numbers, and all in it, within the group.
    for what in ["audio-play-603", "audio-bar-603", "audio-time-603", "tries-both-601", "try-601"] {
        let b = cx.debug_bounds(what).unwrap_or_else(|| panic!("{what}"));
        assert!(b.left() >= one.left() && b.right() <= one.right() && b.bottom() <= one.bottom(), "{what}: {b:?}");
    }
}

/// An ordinary recording, and one renamed, look as they did.
#[gpui::test]
fn a_renamed_try_is_a_recording_again(cx: &mut TestAppContext) {
    let _g = guard("tries-renamed");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 0, cx);
    edit(&ws, cx, |core| assert!(core.rename_clip(BlockId(602), "My best")));
    assert!(cx.debug_bounds(at("audio-pill", 602)).is_some());
    assert!(cx.debug_bounds(at("tries", 601)).is_some() && cx.debug_bounds(at("tries", 603)).is_some());
    assert_eq!(ids(&ws, cx), [500, 601, 602, 603, 501], "nothing moved");
}

#[gpui::test]
fn a_number_chooses_and_plays_its_try(cx: &mut TestAppContext) {
    let _g = guard("tries-number");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 0, cx);
    click(at("try", 602), cx);
    assert_eq!((shows(&ws, 601, cx), sounding()), (602, vec![("t602".into(), 0.)]));
    wait(1., cx);
    click(at("try", 601), cx);
    assert_eq!((shows(&ws, 601, cx), sounding()), (601, vec![("t601".into(), 0.)]), "one at a time");
    click(at("audio-play", 601), cx);
    assert!(sounding().is_empty(), "paused");
    wait(1., cx);
    assert_eq!(shows(&ws, 601, cx), 601, "it stays the one");
    // The waveform: a press goes there.
    let bar = cx.debug_bounds(at("audio-bar", 601)).unwrap();
    cx.simulate_click(point(bar.left() + bar.size.width * 0.5, bar.center().y), Modifiers::none());
    click(at("audio-play", 601), cx);
    let s = sounding();
    assert!(s.len() == 1 && (s[0].1 - LEN / 2.).abs() < 0.2, "{s:?}");
}

#[gpui::test]
fn first_then_latest(cx: &mut TestAppContext) {
    let _g = guard("tries-both");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 0, cx);
    let both = at("tries-both", 601);
    click(both, cx);
    assert_eq!((shows(&ws, 601, cx), sounding()), (601, vec![("t601".into(), 0.)]));
    wait(LEN + 0.5, cx);
    assert_eq!((shows(&ws, 601, cx), sounding().len()), (603, 1));
    assert_eq!(sounding()[0].0, "t603");
    wait(LEN + 0.5, cx);
    assert!(sounding().is_empty(), "and that's all");
    // Paused in the first, the latest doesn't start by itself.
    click(both, cx);
    wait(1., cx);
    click(at("audio-play", 601), cx);
    wait(LEN + 1., cx);
    assert!(sounding().is_empty());
    // The latest deleted meanwhile: it isn't played.
    click(both, cx);
    edit(&ws, cx, |core| assert!(core.remove_clip(BlockId(603))));
    flush(&ws, cx);
    wait(LEN + 1., cx);
    assert!(sounding().is_empty());
}

/// ↑ and ↓ go from try to try; Delete takes out the one shown, one at a
/// time, and Undo brings it back in its place.
#[gpui::test]
fn the_keys_work_on_the_try_shown(cx: &mut TestAppContext) {
    let _g = guard("tries-keys");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 0, cx);
    put_caret(&ws, 500, cx);
    for want in [601, 602, 603, 501] {
        cx.simulate_keystrokes("down");
        assert_eq!(caret(&ws, cx), want);
        if want != 501 {
            assert_eq!(shows(&ws, 601, cx), want);
        }
    }
    // Just after the group, whichever try it shows: first it's selected.
    click(at("try", 601), cx);
    assert_eq!((caret(&ws, cx), shows(&ws, 603, cx)), (501, 601), "a number doesn't take the caret from the text");
    cx.simulate_keystrokes("backspace");
    assert_eq!((ids(&ws, cx).len(), caret(&ws, cx), shows(&ws, 601, cx)), (5, 603, 603), "nothing deleted yet");
    cx.simulate_keystrokes("up");
    assert_eq!(shows(&ws, 601, cx), 602);
    cx.simulate_keystrokes("backspace");
    assert_eq!(ids(&ws, cx), [500, 601, 603, 501], "only the one shown");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ids(&ws, cx), [500, 601, 602, 603, 501]);
    // Just before it.
    edit(&ws, cx, |core| core.set_sel(Sel::caret(Pos { block: LINK, offset: 9 })));
    cx.simulate_keystrokes("delete");
    assert_eq!((ids(&ws, cx).len(), shows(&ws, 603, cx)), (5, 601));
    cx.simulate_keystrokes("delete");
    assert_eq!(ids(&ws, cx), [500, 602, 603, 501]);
    // Space plays the one with the caret; with it there, a number takes it.
    cx.simulate_keystrokes("space");
    assert_eq!(sounding().len(), 1);
    click(at("try", 603), cx);
    assert_eq!(caret(&ws, cx), 603, "so Delete takes what's seen");
}

/// The caret on another try: what plays by itself doesn't change what
/// Delete takes out.
#[gpui::test]
fn the_caret_says_which_is_shown(cx: &mut TestAppContext) {
    let _g = guard("tries-caret");
    let (ws, cx) = open(cx);
    tries(&ws, 4, 0, cx);
    put_caret(&ws, 602, cx);
    click(at("tries-both", 601), cx);
    assert_eq!((caret(&ws, cx), shows(&ws, 601, cx)), (601, 601), "it goes along");
    cx.simulate_keystrokes("down down");
    assert_eq!(shows(&ws, 601, cx), 603);
    wait(LEN + 0.5, cx);
    assert_eq!(sounding()[0].0, "t604");
    assert_eq!((caret(&ws, cx), shows(&ws, 601, cx)), (603, 603));
}

/// A click and the menu are the shown try's; the menu names it.
#[gpui::test]
fn clicks_and_the_menu(cx: &mut TestAppContext) {
    let _g = guard("tries-menu");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 0, cx);
    click(at("try", 602), cx);
    let g = cx.debug_bounds(at("tries", 601)).unwrap();
    let empty = point(g.right() - px(60.), g.top() + px(4.));
    cx.simulate_click(empty, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), 602);
    cx.simulate_mouse_down(empty, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(empty, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    click("ctx-clip-delete", cx);
    assert_eq!(ids(&ws, cx), [500, 601, 603, 501]);
}

/// What's selected across the group is what's cut out; copying has them
/// all; the grip takes the whole group.
#[gpui::test]
fn selecting_copying_and_dragging(cx: &mut TestAppContext) {
    let _g = guard("tries-select");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 1, cx);
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        assert_eq!(ed.drag_ids(BlockId(601)), [601, 602, 603].map(BlockId));
        assert_eq!(ed.drag_ids(B), [B]);
    });
    edit(&ws, cx, |core| {
        core.set_sel(Sel { anchor: Pos { block: BlockId(602), offset: 0 }, caret: Pos { block: B, offset: 0 } });
        let text = core.selected_text(core.sel.unwrap());
        assert!(["0:42, try 2", "0:42, try 3", "1:15, try 1"].iter().all(|t| text.contains(t)) && !text.contains("0:42, try 1"), "{text}");
    });
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("backspace");
    let left = ids(&ws, cx);
    assert!(left.starts_with(&[500, 601]) && !left.contains(&603) && !left.contains(&701), "{left:?}");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ids(&ws, cx), [500, 601, 602, 603, 701, 501]);
    edit(&ws, cx, |core| assert!(core.move_blocks(&[601, 602, 603].map(BlockId), None)));
    assert_eq!(ids(&ws, cx), [500, 701, 501, 601, 602, 603]);
}

#[gpui::test]
fn twelve_tries_are_shortened_until_asked(cx: &mut TestAppContext) {
    let _g = guard("tries-many");
    let (ws, cx) = open(cx);
    tries(&ws, 12, 0, cx);
    let drawn = |cx: &mut VisualTestContext| (601..=612).filter(|i| cx.debug_bounds(at("try", *i)).is_some()).collect::<Vec<_>>();
    assert_eq!(drawn(cx), [601, 609, 610, 611, 612]);
    click(at("tries-all", 601), cx);
    assert_eq!(drawn(cx), (601..=612).collect::<Vec<_>>());
}

/// A file on another device: a plain line, no play, and the rest works.
#[gpui::test]
fn one_without_its_file(cx: &mut TestAppContext) {
    let _g = guard("tries-no-file");
    let (ws, cx) = open(cx);
    tries(&ws, 2, 0, cx);
    std::fs::remove_file(crate::persistence::app_dir().join("audio/t602.m4a")).unwrap();
    edit(&ws, cx, |_| {});
    click(at("audio-play", 602), cx);
    click(at("audio-bar", 602), cx);
    assert!(sounding().is_empty());
    assert!(cx.debug_bounds(at("tries-both", 601)).is_none());
    click(at("try", 601), cx);
    assert_eq!(sounding().len(), 1);
}

/// On a picture, a divider or a renamed try beside a group, Delete is
/// that block's, never a try's.
#[gpui::test]
fn what_is_selected_beside_a_group_is_what_goes(cx: &mut TestAppContext) {
    let _g = guard("tries-beside");
    let (ws, cx) = open(cx);
    for (key, at) in [("backspace", 4), ("delete", 1)] {
        for kind in [BlockKind::Divider, BlockKind::Audio { src: "mine.m4a".into(), duration_s: 3. }] {
            tries(&ws, 3, 0, cx);
            edit(&ws, cx, |core| {
                core.doc.blocks.insert(at, Block::new(BlockId(900), kind.clone()));
                core.touch();
            });
            put_caret(&ws, 900, cx);
            cx.simulate_keystrokes(key);
            assert_eq!(ids(&ws, cx), [500, 601, 602, 603, 501], "{key} {kind:?}");
        }
    }
}

/// In Vim: `dd` takes the try shown; a number clicked in Visual ends it.
#[gpui::test]
fn vim_deletes_the_try_shown(cx: &mut TestAppContext) {
    let _g = guard("tries-vim");
    let (ws, cx) = open(cx);
    tries(&ws, 4, 0, cx);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.set_vim(true, false, cx)));
    put_caret(&ws, 602, cx);
    cx.simulate_keystrokes("shift-v");
    click(at("try", 603), cx);
    assert_eq!(shows(&ws, 601, cx), 603);
    cx.simulate_keystrokes("d d");
    assert_eq!(ids(&ws, cx), [500, 601, 602, 604, 501]);
    assert_eq!(shows(&ws, 601, cx), caret(&ws, cx));
}

/// Every try in the selection is seen, however many there are.
#[gpui::test]
fn a_selection_shows_all_its_numbers(cx: &mut TestAppContext) {
    let _g = guard("tries-selected");
    let (ws, cx) = open(cx);
    tries(&ws, 10, 0, cx);
    assert!(cx.debug_bounds(at("try", 603)).is_none());
    edit(&ws, cx, |core| core.set_sel(Sel { anchor: Pos { block: BlockId(601), offset: 0 }, caret: Pos { block: BlockId(604), offset: 0 } }));
    assert!((601..=610).all(|i| cx.debug_bounds(at("try", i)).is_some()));
}

/// A number clicked while a try's name is being changed: the name is
/// saved, and the keys are the note's.
#[gpui::test]
fn a_number_ends_a_rename(cx: &mut TestAppContext) {
    let _g = guard("tries-rename-click");
    let (ws, cx) = open(cx);
    tries(&ws, 3, 0, cx);
    put_caret(&ws, 602, cx);
    ws.update_in(cx, |ws, window, cx| ws.editor.update(cx, |ed, cx| ed.rename_clip(BlockId(602), window, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds(at("audio-rename", 602)).is_some());
    cx.simulate_input("Best");
    click(at("try", 601), cx);
    let name = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[2].text.text.clone());
    assert_eq!((name.as_str(), ws.read_with(cx, |ws, cx| ws.editor.read(cx).clip_edit.is_none())), ("Best", true));
    assert!(ws.update_in(cx, |ws, window, cx| ws.editor.read(cx).focus.is_focused(window)));
}

// ---- Record Another Try ----

/// Two ordinary recordings side by side, 601 "Rivers" and 602 "Rivers",
/// between two paragraphs.
fn plain(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    let n = tries(ws, 2, 0, cx);
    edit(ws, cx, |core| {
        for b in &mut core.doc.blocks[1..3] {
            b.text = RichText::plain("Rivers");
        }
        core.touch();
    });
    flush(ws, cx);
    n
}

fn names(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Audio { .. })).map(|b| b.text.text.clone()).collect())
}

/// Presses it at `id`; the new recording's block, which runs.
fn another(ws: &Entity<Workspace>, id: u64, cx: &mut VisualTestContext) -> BlockId {
    click(at("audio-another", id), cx);
    ws.read_with(cx, |ws, cx| ws.recording_in(ws.current, cx)).expect("it records")
}

#[gpui::test]
fn another_try_on_an_ordinary_recording(cx: &mut TestAppContext) {
    let _g = guard("idea");
    let (ws, cx) = open(cx);
    let n = plain(&ws, cx);
    assert!(cx.debug_bounds(at("tries", 601)).is_none(), "neighbours with one name stay two");
    let new = another(&ws, 601, cx);
    assert_eq!(names(&ws, cx), ["Rivers \u{b7} try 1", "", "Rivers"]);
    click(stop(new), cx);
    assert_eq!(names(&ws, cx), ["Rivers \u{b7} try 1", "Rivers \u{b7} try 2", "Rivers"]);
    assert_eq!(shows(&ws, 601, cx), new.0, "the new one is the one shown");
    assert!(cx.debug_bounds(at("audio-pill", 602)).is_some(), "the other one is as it was");
    // The next is 3, from whichever try is shown.
    click(at("try", 601), cx);
    let third = another(&ws, 601, cx);
    click(stop(third), cx);
    assert_eq!(names(&ws, cx), ["Rivers \u{b7} try 1", "Rivers \u{b7} try 2", "Rivers \u{b7} try 3", "Rivers"]);
    assert_eq!(shows(&ws, 601, cx), third.0);
    // Its neighbour's tries are a group of their own.
    let theirs = another(&ws, 602, cx);
    click(stop(theirs), cx);
    assert_eq!(names(&ws, cx)[3..], ["Rivers (2) \u{b7} try 1", "Rivers (2) \u{b7} try 2"]);
    assert!(cx.debug_bounds(at("tries", 601)).is_some() && cx.debug_bounds(at("tries", 602)).is_some());
    // As saved: all in the note, each its own file.
    flush(&ws, cx);
    let lib = crate::persistence::open_library().unwrap();
    let files: std::collections::HashSet<_> = lib.get(n).unwrap().blocks.iter().filter_map(|b| match &b.kind { BlockKind::Audio { src, .. } => Some(src.clone()), _ => None }).collect();
    assert_eq!(files.len(), 5);
}

/// One undo step: the try goes and the first has its name back; redo
/// brings the finished try.
#[gpui::test]
fn undo_takes_the_try_and_the_number(cx: &mut TestAppContext) {
    let _g = guard("idea-undo");
    let (ws, cx) = open(cx);
    plain(&ws, cx);
    put_caret(&ws, 501, cx);
    cx.simulate_input("ab");
    let new = another(&ws, 601, cx);
    click(stop(new), cx);
    cx.simulate_input("cd");
    let words = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.last().unwrap().text.text.clone());
    cx.simulate_keystrokes("cmd-z");
    assert_eq!((words(&ws, cx).as_str(), names(&ws, cx).len()), ("ab", 3), "what was typed after goes first");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!((words(&ws, cx).as_str(), names(&ws, cx)), ("ab", vec!["Rivers".to_string(), "Rivers".into()]));
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(names(&ws, cx), ["Rivers \u{b7} try 1", "Rivers \u{b7} try 2", "Rivers"]);
}

/// Deleted while it records, or undone: it stops, and its file is kept.
#[gpui::test]
fn undone_while_it_records(cx: &mut TestAppContext) {
    let _g = guard("idea-undo-running");
    let (ws, cx) = open(cx);
    plain(&ws, cx);
    another(&ws, 601, cx);
    put_caret(&ws, 501, cx);
    cx.simulate_keystrokes("cmd-z");
    flush(&ws, cx);
    assert_eq!(names(&ws, cx), ["Rivers", "Rivers"]);
    assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).recording.is_none()));
    assert!(notice(&ws, cx).contains("kept as"));
}

/// No microphone, or one that runs already: nothing changes, and it says so.
#[gpui::test]
fn another_try_that_cant_start_changes_nothing(cx: &mut TestAppContext) {
    let _g = guard("idea-refused");
    let (ws, cx) = open(cx);
    plain(&ws, cx);
    let new = another(&ws, 601, cx);
    click(at("audio-another", 602), cx);
    assert!(notice(&ws, cx).starts_with("Already recording"));
    assert_eq!(names(&ws, cx), ["Rivers \u{b7} try 1", "", "Rivers"]);
    click(stop(new), cx);
    let was = names(&ws, cx);
    deny();
    click(at("audio-another", 602), cx);
    assert_eq!(names(&ws, cx), was);
    assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).recording.is_none()));
}

/// Its name is all its tries': changed in one step, also while one
/// records, and never into another group's.
#[gpui::test]
fn a_renamed_idea_stays_one_group(cx: &mut TestAppContext) {
    let _g = guard("idea-rename");
    let (ws, cx) = open(cx);
    plain(&ws, cx);
    let two = another(&ws, 601, cx);
    click(stop(two), cx);
    let rename = |id: BlockId, to: &str, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| ws.editor.update(cx, |ed, cx| ed.rename_clip(id, window, cx)));
        cx.run_until_parked();
        cx.simulate_input(to);
        cx.simulate_keystrokes("enter");
    };
    rename(two, "Lakes", cx);
    assert_eq!(names(&ws, cx), ["Lakes \u{b7} try 1", "Lakes \u{b7} try 2", "Rivers"]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(names(&ws, cx)[..2], ["Rivers \u{b7} try 1", "Rivers \u{b7} try 2"], "one step");
    let three = another(&ws, two.0, cx);
    rename(two, "Seas", cx);
    click(stop(three), cx);
    assert_eq!(names(&ws, cx), ["Seas \u{b7} try 1", "Seas \u{b7} try 2", "Seas \u{b7} try 3", "Rivers"]);
    let other = another(&ws, 602, cx);
    click(stop(other), cx);
    rename(other, "Seas", cx);
    assert_eq!(names(&ws, cx)[3..], ["Seas (2) \u{b7} try 1", "Seas (2) \u{b7} try 2"]);
}

/// Words between its tries: a name left as it was changes nothing.
#[gpui::test]
fn a_split_idea_left_as_it_was(cx: &mut TestAppContext) {
    let _g = guard("idea-split");
    let (ws, cx) = open(cx);
    plain(&ws, cx);
    let two = another(&ws, 601, cx);
    click(stop(two), cx);
    edit(&ws, cx, |core| assert!(core.move_blocks(&[two], None)));
    let was = names(&ws, cx);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| assert!(!ed.put_clip_name(two, "Rivers ", cx))));
    assert_eq!(names(&ws, cx), was);
}

/// A crash while one records: at the next launch it's in its group, under
/// its number.
#[gpui::test]
fn a_cut_off_try_is_recovered_in_its_group(cx: &mut TestAppContext) {
    let _g = guard("idea-crash");
    let (ws, cx) = open(cx);
    let n = plain(&ws, cx);
    let new = another(&ws, 601, cx);
    crash(ws.clone(), b"SYNC TEST", cx);
    let mut lib = crate::persistence::open_library().unwrap();
    crate::recording::recover(&mut lib);
    let blocks = &lib.get(n).unwrap().blocks;
    assert_eq!(blocks[1..3].iter().map(|b| (b.id, b.text.text.as_str())).collect::<Vec<_>>(), [(BlockId(601), "Rivers \u{b7} try 1"), (new, "Rivers \u{b7} try 2")]);
    assert_eq!(crate::tries::group_at(blocks, 2, None), Some(1..3));
}

/// Keys, Vim, dragging and the menu, as for a line's tries.
#[gpui::test]
fn an_ideas_tries_work_as_a_lines(cx: &mut TestAppContext) {
    let _g = guard("idea-keys");
    let (ws, cx) = open(cx);
    plain(&ws, cx);
    let new = another(&ws, 601, cx);
    click(stop(new), cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).drag_ids(BlockId(601))), [BlockId(601), new]);
    click(at("tries-both", 601), cx);
    assert_eq!(sounding(), [("t601".into(), 0.)]);
    click(at("audio-play", 601), cx);
    put_caret(&ws, new.0, cx);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.set_vim(true, false, cx)));
    cx.simulate_keystrokes("d d");
    assert_eq!(names(&ws, cx), ["Rivers \u{b7} try 1", "Rivers"], "only the one shown");
    cx.simulate_keystrokes("u");
    assert_eq!(names(&ws, cx).len(), 3);
    // Not offered on a video's line: that's recorded in its window.
    edit(&ws, cx, |core| assert!(core.rename_clip(BlockId(602), "Line at 0:42, try 1")));
    assert!(cx.debug_bounds(at("audio-another", 602)).is_none() && cx.debug_bounds(at("tries", 602)).is_some());
}
