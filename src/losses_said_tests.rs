//! What lost to another device by clock, said on the Mac
//! (`losses-said.md`, the Mac's part): a merge's formatting or a block's
//! place (part 1). Drawing only: nothing stored changes, and the words
//! go only to the editor's notice line.

use crate::app::Workspace;
use crate::phone::{MergeLoss, Round, merge_loss_notice};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{BlockId, DocId};

fn loss(doc: u64, first: u64, format: bool, place: bool, ours_lost: bool) -> MergeLoss {
    MergeLoss { doc: DocId(doc), first: BlockId(first), format, place, ours_lost, device: "iPhone".into() }
}

fn titled(d: DocId) -> String {
    format!("SYNC TEST note {}", d.0)
}

#[test]
fn one_notes_merge_loss_in_the_tasks_words() {
    assert_eq!(merge_loss_notice(&[], titled), None);
    let said = |l: &[MergeLoss]| merge_loss_notice(l, titled).map(|(m, ..)| m);
    assert_eq!(
        said(&[loss(4, 9, true, false, true)]).as_deref(),
        Some("Formatting in \u{201C}SYNC TEST note 4\u{201D} was also changed on iPhone. The later change was kept.")
    );
    assert_eq!(
        said(&[loss(4, 9, true, false, false)]).as_deref(),
        Some("Formatting in \u{201C}SYNC TEST note 4\u{201D} was also changed on iPhone. This Mac\u{2019}s later change was kept.")
    );
    assert_eq!(
        said(&[loss(4, 9, false, true, true)]).as_deref(),
        Some("A paragraph\u{2019}s place in \u{201C}SYNC TEST note 4\u{201D} was also changed on iPhone. The later change was kept.")
    );
    assert_eq!(
        said(&[loss(4, 9, true, true, false)]).as_deref(),
        Some("Formatting and a paragraph\u{2019}s place in \u{201C}SYNC TEST note 4\u{201D} were also changed on iPhone. This Mac\u{2019}s later change was kept.")
    );
    // The same note twice in a round (ours lost once, theirs once): neutral.
    assert_eq!(
        said(&[loss(4, 9, true, false, true), loss(4, 11, false, true, false)]).as_deref(),
        Some("Formatting and a paragraph\u{2019}s place in \u{201C}SYNC TEST note 4\u{201D} were also changed on iPhone. The later change was kept.")
    );
    // It opens the note at the first block that lost.
    assert_eq!(merge_loss_notice(&[loss(4, 9, true, false, true)], titled).map(|(_, d, b)| (d, b)), Some((DocId(4), BlockId(9))));
}

#[test]
fn several_notes_in_a_round_are_one_counted_notice() {
    let (msg, doc, block) = merge_loss_notice(&[loss(4, 9, true, false, true), loss(7, 2, false, true, false), loss(4, 10, true, false, true), loss(8, 1, true, false, true)], titled).unwrap();
    assert_eq!(msg, "3 notes were also changed on another device. The later changes were kept.");
    assert_eq!((doc, block), (DocId(4), BlockId(9)), "the first note, at its block");
}

fn open<'a>(name: &str, cx: &'a mut TestAppContext) -> (crate::persistence::TestDir, Entity<Workspace>, DocId, BlockId, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let (id, block) = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let id = s.library.create_note("SYNC TEST formats", None).unwrap();
            let blocks: Vec<_> = (0..40u64)
                .map(|i| {
                    let mut b = learning_skills_core::Block::new(BlockId(900 + i), learning_skills_core::BlockKind::Text);
                    b.text = learning_skills_core::RichText::plain(format!("Paragraph {i}."));
                    b
                })
                .collect();
            s.library.get_mut(id).unwrap().blocks = blocks;
            crate::persistence::save_changes(&mut s.library);
            (id, s.library.get(id).unwrap().blocks[30].id)
        })
    });
    (dir, ws, id, block, cx)
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text())
}

/// 9 (part 1): a round's merge loss is said once, and a click on it
/// opens the note at that block. The note is as it was.
#[gpui::test]
fn a_rounds_merge_loss_is_said_and_opens_the_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, id, block, cx) = open("losses-merge", cx);
    let before = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).cloned());
    let round = Round { merge_lost: vec![MergeLoss { doc: id, first: block, format: true, place: false, ours_lost: true, device: "SYNC TEST iPhone".into() }], ..Round::default() };
    ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx).as_deref(), Some("Formatting in \u{201C}SYNC TEST formats\u{201D} was also changed on SYNC TEST iPhone. The later change was kept."));
    let at = cx.debug_bounds("notice").expect("the notice is drawn");
    cx.simulate_click(at.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let (current, caret) = ws.read_with(cx, |ws, cx| (ws.current, ws.editor.read(cx).core.sel.map(|s| s.caret.block)));
    assert_eq!((current, caret), (Some(id), Some(block)), "the note, at the block");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).cloned()), before, "nothing stored changed");
}

/// "and n more" (pin): merge losses never fold; seven rounds' losses are
/// each said in turn, as lost titles are (notices_wait_tests).
#[gpui::test]
fn seven_merge_losses_are_all_said(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, id, block, cx) = open("losses-seven", cx);
    for i in 0..7 {
        let round = Round { merge_lost: vec![MergeLoss { doc: id, first: block, format: true, place: false, ours_lost: true, device: format!("SYNC TEST device {i}") }], ..Round::default() };
        ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    }
    cx.run_until_parked();
    let mut seen = Vec::new();
    for _ in 0..7 {
        seen.push(notice(&ws, cx).unwrap_or_default());
        cx.executor().advance_clock(std::time::Duration::from_secs(13));
        cx.run_until_parked();
    }
    let want: Vec<String> = (0..7).map(|i| format!("Formatting in \u{201C}SYNC TEST formats\u{201D} was also changed on SYNC TEST device {i}. The later change was kept.")).collect();
    assert_eq!(seen, want, "each said, none folded");
}

/// 9 (part 1), end to end: the Mac makes a paragraph italic, then the
/// phone makes the same words bold, later. The Mac's round merges, the
/// phone's later formatting is kept, and the Mac says its own lost.
#[gpui::test]
fn the_phones_later_formatting_wins_and_the_mac_says_so(cx: &mut TestAppContext) {
    use crate::phone_harness_tests::{mac_round, note_from_phone, pair_phone, stop_hub};
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("losses-harness-format");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST formats", "One two.", &ws, cx);
    // Italic here, keeping the block's id, saved.
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let doc = s.library.get_mut(id).unwrap();
            doc.blocks[0].text = learning_skills_core::format::markdown::from_markdown("*One two.*").remove(0).text;
            crate::persistence::save_changes(&mut s.library);
        })
    });
    std::thread::sleep(std::time::Duration::from_millis(5));
    // Bold on the phone, later by the clock.
    phone.engine.set_markdown(uid, "**One two.**".into()).unwrap();
    phone.sync();
    mac_round(&ws, cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some("Formatting in \u{201C}SYNC TEST formats\u{201D} was also changed on SYNC TEST iPhone. The later change was kept."));
    stop_hub(&ws, cx);
}

// ---- Part 2: a note's place that lost (`Event::PlaceDropped`).

use crate::phone::{PlaceLoss, place_loss_notice};

fn moved(doc: u64, kept: Option<u64>, dropped: Option<u64>, ours_lost: bool) -> PlaceLoss {
    PlaceLoss { doc: DocId(doc), kept_parent: kept.map(DocId), dropped_parent: dropped.map(DocId), ours_lost, device: "iPhone".into() }
}

#[test]
fn one_notes_lost_place_in_the_tasks_words() {
    let none = |_: DocId| Some(false);
    assert_eq!(place_loss_notice(&[], titled, none), None);
    let said = |l: &[PlaceLoss], locked: &dyn Fn(DocId) -> Option<bool>| place_loss_notice(l, titled, locked).map(|(m, ..)| m);
    assert_eq!(
        said(&[moved(4, Some(7), Some(8), true)], &none).as_deref(),
        Some("\u{201C}SYNC TEST note 4\u{201D} was also moved on iPhone. It\u{2019}s now under \u{201C}SYNC TEST note 7\u{201D}.")
    );
    assert_eq!(said(&[moved(4, None, Some(8), true)], &none).as_deref(), Some("\u{201C}SYNC TEST note 4\u{201D} was also moved on iPhone. It\u{2019}s now at the top."));
    assert_eq!(
        said(&[moved(4, Some(8), Some(7), false)], &none).as_deref(),
        Some("\u{201C}SYNC TEST note 4\u{201D} was also moved on iPhone. Its place from this Mac was kept.")
    );
    // 5: the place that lost was under a locked note, and the note isn't
    // locked now: one notice, the lock words first.
    let eight_locked = |d: DocId| Some(d == DocId(8));
    let (msg, doc, first) = place_loss_notice(&[moved(4, Some(7), Some(8), true)], titled, eight_locked).unwrap();
    assert_eq!(
        msg,
        "\u{201C}SYNC TEST note 4\u{201D} is no longer under a note locked from AI. The assistant can read it again. \u{201C}SYNC TEST note 4\u{201D} was also moved on iPhone. It\u{2019}s now under \u{201C}SYNC TEST note 7\u{201D}."
    );
    assert_eq!((doc, first), (DocId(4), true), "it goes first");
    // Still locked (under another locked note): no lock words.
    assert!(!said(&[moved(4, Some(7), Some(8), true)], &|d: DocId| Some(d == DocId(8) || d == DocId(4))).unwrap().contains("locked"));
    // Ours kept: it was never under theirs here, so nothing about locks.
    assert!(!said(&[moved(4, Some(8), Some(9), false)], &|d: DocId| Some(d == DocId(9))).unwrap().contains("locked"));
}

#[test]
fn several_notes_lost_places_are_one_counted_notice() {
    let (msg, doc, first) = place_loss_notice(&[moved(4, Some(7), Some(8), true), moved(5, None, Some(8), false), moved(4, Some(9), Some(7), true)], titled, |_| Some(false)).unwrap();
    assert_eq!(msg, "2 notes were also moved on another device. The later places were kept.");
    assert_eq!((doc, first), (DocId(4), false));
    let (msg, ..) = place_loss_notice(&[moved(4, Some(7), Some(8), true), moved(5, Some(7), Some(8), true)], titled, |d| Some(d == DocId(8))).unwrap();
    assert_eq!(msg, "2 notes are no longer under a note locked from AI. The assistant can read them again. 2 notes were also moved on another device. The later places were kept.");
}

/// 9 (part 2) and 5: a round's lost place under a locked note, with a
/// paragraph clash in the same round: one notice for the place, the lock
/// words first and shown first; a click opens the note.
#[gpui::test]
fn a_lost_place_under_a_lock_is_said_first_and_opens_the_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("losses-place");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let [locked, kept, note] = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let l = s.library.create_note("SYNC TEST locked", None).unwrap();
            let k = s.library.create_note("SYNC TEST kept", None).unwrap();
            let n = s.library.create_note("SYNC TEST moved", Some(k)).unwrap();
            crate::persistence::save_changes(&mut s.library);
            [l, k, n]
        })
    });
    let conn = crate::persistence::open().unwrap();
    crate::ai_lock_ui::set_in(&conn, &[locked], true).unwrap();
    let before = ws.read_with(cx, |ws, cx| (ws.lib(cx).get(note).cloned(), ws.lib(cx).parent(note)));
    let round = Round {
        conflicts: vec![(kept, "SYNC TEST kept".into(), BlockId(1), "SYNC TEST iPhone".into())],
        places: vec![PlaceLoss { doc: note, kept_parent: Some(kept), dropped_parent: Some(locked), ours_lost: true, device: "SYNC TEST iPhone".into() }],
        ..Round::default()
    };
    ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    assert_eq!(
        notice(&ws, cx).as_deref(),
        Some("\u{201C}SYNC TEST moved\u{201D} is no longer under a note locked from AI. The assistant can read it again. \u{201C}SYNC TEST moved\u{201D} was also moved on SYNC TEST iPhone. It\u{2019}s now under \u{201C}SYNC TEST kept\u{201D}.")
    );
    let waiting = ws.read_with(cx, |ws, cx| ws.editor.read(cx).waiting_texts());
    assert_eq!(waiting.len(), 1, "the clash waits, said after: {waiting:?}");
    let at = cx.debug_bounds("notice").expect("drawn");
    cx.simulate_click(at.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(note), "the note opens");
    assert_eq!(ws.read_with(cx, |ws, cx| (ws.lib(cx).get(note).cloned(), ws.lib(cx).parent(note))), before, "nothing stored changed");
}

/// 9 (part 2), end to end: the phone moves a note under one parent, then
/// the Mac moves it under another, later, before its round. The Mac's
/// round pulls the phone's earlier move: the Mac's place is kept, and
/// it's said.
#[gpui::test]
fn the_macs_later_move_wins_and_is_said(cx: &mut TestAppContext) {
    use crate::phone_harness_tests::{mac_id, mac_round, note_from_phone, pair_phone, stop_hub};
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("losses-harness-place");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let phone = pair_phone(&ws, &dir, cx);
    let (_, a) = note_from_phone(&phone, "SYNC TEST parent a", "A.", &ws, cx);
    let (b_id, _) = note_from_phone(&phone, "SYNC TEST parent b", "B.", &ws, cx);
    let (n_id, n) = note_from_phone(&phone, "SYNC TEST wanderer", "N.", &ws, cx);
    phone.engine.move_note(n.clone(), Some(a.clone()), None).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            assert!(s.library.move_doc(n_id, Some(b_id), 0));
            crate::persistence::save_changes(&mut s.library);
        })
    });
    phone.sync();
    mac_round(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(n_id)), Some(b_id), "the Mac's later place");
    assert_eq!(notice(&ws, cx).as_deref(), Some("\u{201C}SYNC TEST wanderer\u{201D} was also moved on SYNC TEST iPhone. Its place from this Mac was kept."));
    let _ = mac_id(&a);
    stop_hub(&ws, cx);
}

// ---- A lock that couldn't be read: the doubt falls the cautious way.

#[test]
fn a_lock_that_couldnt_be_read_is_said_as_a_maybe() {
    let unread = |_: DocId| None;
    let (msg, doc, first) = place_loss_notice(&[moved(4, Some(7), Some(8), true)], titled, unread).unwrap();
    assert_eq!(
        msg,
        "\u{201C}SYNC TEST note 4\u{201D} may no longer be under a note locked from AI. Check its lock in the note\u{2019}s menu. \u{201C}SYNC TEST note 4\u{201D} was also moved on iPhone. It\u{2019}s now under \u{201C}SYNC TEST note 7\u{201D}."
    );
    assert_eq!((doc, first), (DocId(4), true), "it goes first");
    // Only the note's own read failed, under a parent that reads locked.
    let (msg, ..) = place_loss_notice(&[moved(4, Some(7), Some(8), true)], titled, |d: DocId| if d == DocId(4) { None } else { Some(d == DocId(8)) }).unwrap();
    assert!(msg.starts_with("\u{201C}SYNC TEST note 4\u{201D} may no longer be under"), "{msg}");
    // A parent read as not locked: nothing to doubt.
    let (msg, _, first) = place_loss_notice(&[moved(4, Some(7), Some(8), true)], titled, |d: DocId| if d == DocId(4) { None } else { Some(false) }).unwrap();
    assert!(!msg.contains("locked") && !first, "{msg}");
    // Ours kept: never under theirs here, nothing to doubt.
    let (msg, ..) = place_loss_notice(&[moved(4, Some(8), Some(9), false)], titled, unread).unwrap();
    assert!(!msg.contains("locked"), "{msg}");
    // Several notes.
    let (msg, ..) = place_loss_notice(&[moved(4, Some(7), Some(8), true), moved(5, Some(7), Some(8), true)], titled, unread).unwrap();
    assert_eq!(msg, "2 notes may no longer be under a note locked from AI. Check their locks in each note\u{2019}s menu. 2 notes were also moved on another device. The later places were kept.");
}

/// The round's lock read failing (a busy database, say): the cautious
/// line, first in the round, never "nothing to say".
#[gpui::test]
fn a_failed_lock_read_in_a_round_says_the_cautious_line_first(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("losses-place-unread");
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    let [locked, kept, note] = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let l = s.library.create_note("SYNC TEST locked", None).unwrap();
            let k = s.library.create_note("SYNC TEST kept", None).unwrap();
            let n = s.library.create_note("SYNC TEST moved", Some(k)).unwrap();
            crate::persistence::save_changes(&mut s.library);
            [l, k, n]
        })
    });
    crate::phone::LOCK_READ_FAILS.set(true);
    let round = Round {
        conflicts: vec![(kept, "SYNC TEST kept".into(), BlockId(1), "SYNC TEST iPhone".into())],
        places: vec![PlaceLoss { doc: note, kept_parent: Some(kept), dropped_parent: Some(locked), ours_lost: true, device: "SYNC TEST iPhone".into() }],
        ..Round::default()
    };
    ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    crate::phone::LOCK_READ_FAILS.set(false);
    assert_eq!(
        notice(&ws, cx).as_deref(),
        Some("\u{201C}SYNC TEST moved\u{201D} may no longer be under a note locked from AI. Check its lock in the note\u{2019}s menu. \u{201C}SYNC TEST moved\u{201D} was also moved on SYNC TEST iPhone. It\u{2019}s now under \u{201C}SYNC TEST kept\u{201D}.")
    );
}

// ---- Part 4: a chat's name that lost (`Event::ChatTitleDropped`), said
// in the chat's own header until it's renamed again. Drawing only.

use crate::phone::ChatNameLoss;

fn panel(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (ws, cx) = crate::phone_harness_tests::open(cx);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

fn two_chats(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> [i64; 2] {
    let line = |t: &str| vec![crate::agent_panel::Line::User(t.into()), crate::agent_panel::Line::Assistant("ok".into())];
    let a = crate::persistence::save_chat(None, "SYNC TEST tunes", &line("a")).unwrap();
    let b = crate::persistence::save_chat(None, "SYNC TEST other", &line("b")).unwrap();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, cx| {
        s.chats = crate::persistence::list_chats();
        cx.notify();
    }));
    cx.run_until_parked();
    [a, b]
}

fn name_line(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    ws.read_with(cx, crate::ai_panel_header::name_lost_line).filter(|_| cx.debug_bounds("ai-chat-name-lost").is_some())
}

/// 9 (part 4), the Mac's later name kept: the open chat's header says the name that lost, until the
/// chat is renamed again; another chat's header doesn't. The stored name
/// is the kept one, as the apply left it.
#[gpui::test]
fn a_chats_lost_name_is_said_in_its_header_until_renamed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("losses-chat-name");
    let (ws, cx) = panel(cx);
    let [a, b] = two_chats(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_chat(a, window, cx));
    cx.run_until_parked();
    assert_eq!(name_line(&ws, cx), None, "nothing before");
    let round = Round { chat_names: vec![ChatNameLoss { chat: a, kept: "SYNC TEST tunes".into(), dropped: "SYNC TEST songs".into(), device: "SYNC TEST iPhone".into() }], ..Round::default() };
    ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    assert_eq!(name_line(&ws, cx).as_deref(), Some("This chat was renamed here and on SYNC TEST iPhone. The later name was kept, not \u{201C}SYNC TEST songs\u{201D}."));
    assert!(crate::persistence::list_chats().iter().any(|c| c.id == a && c.title == "SYNC TEST tunes"), "the stored name is the kept one");
    // Never to the AI: what it's given of the screen holds no dropped name.
    let seen = ws.read_with(cx, |ws, cx| ws.on_screen(cx)).unwrap_or_default();
    assert!(!seen.contains("SYNC TEST songs"), "{seen}");
    ws.update_in(cx, |ws, window, cx| ws.open_chat(b, window, cx));
    cx.run_until_parked();
    assert_eq!(name_line(&ws, cx), None, "not another chat's");
    ws.update_in(cx, |ws, window, cx| ws.open_chat(a, window, cx));
    cx.run_until_parked();
    assert!(name_line(&ws, cx).is_some(), "back on it, still said");
    crate::persistence::rename_chat(a, "SYNC TEST melodies").unwrap();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, cx| {
        s.chats = crate::persistence::list_chats();
        cx.notify();
    }));
    assert_eq!(name_line(&ws, cx), None, "renamed again: gone");
}

/// The other device's later name won, so the name that lost is this
/// Mac's own: the words don't say the other device chose it. The round's
/// list is read again, so the header shows the kept name, with the line.
#[gpui::test]
fn a_chat_name_that_won_from_elsewhere_shows_with_the_line(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("losses-chat-name-won");
    let (ws, cx) = panel(cx);
    let [a, _] = two_chats(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_chat(a, window, cx));
    cx.run_until_parked();
    // As the apply leaves it: the later name stored, the list not yet read.
    crate::persistence::rename_chat(a, "SYNC TEST from the phone").unwrap();
    let round = Round { chat_names: vec![ChatNameLoss { chat: a, kept: "SYNC TEST from the phone".into(), dropped: "SYNC TEST tunes".into(), device: "SYNC TEST iPhone".into() }], ..Round::default() };
    ws.update(cx, |ws, cx| ws.after_phone_sync(round, cx));
    cx.run_until_parked();
    let title = ws.read_with(cx, |ws, cx| ws.sh(cx).chats.iter().find(|c| c.id == a).map(|c| c.title.clone()));
    assert_eq!(title.as_deref(), Some("SYNC TEST from the phone"));
    assert_eq!(name_line(&ws, cx).as_deref(), Some("This chat was renamed here and on SYNC TEST iPhone. The later name was kept, not \u{201C}SYNC TEST tunes\u{201D}."));
}

/// A chat renamed on another device only (no clash, so the round names no
/// loss): the list is read again after the round, and shows the new name.
/// Nothing lost, so no line.
#[gpui::test]
fn a_chat_renamed_elsewhere_shows_its_new_name(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("losses-chat-renamed-elsewhere");
    let (ws, cx) = panel(cx);
    let [a, b] = two_chats(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_chat(a, window, cx));
    cx.run_until_parked();
    // As the apply leaves it: the new name stored, the list not yet read.
    crate::persistence::rename_chat(a, "SYNC TEST from the phone").unwrap();
    ws.update(cx, |ws, cx| ws.after_phone_sync(Round::default(), cx));
    cx.run_until_parked();
    let title = |id: i64, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.sh(cx).chats.iter().find(|c| c.id == id).map(|c| c.title.clone()));
    assert_eq!(title(a, cx).as_deref(), Some("SYNC TEST from the phone"));
    assert_eq!(title(b, cx).as_deref(), Some("SYNC TEST other"), "the other chat as it was");
    assert_eq!(name_line(&ws, cx), None, "nothing was lost: no line");
}

/// A round that changed no chat: the same list (titles and order), and
/// nothing told to redraw for it.
#[gpui::test]
fn a_round_that_changed_no_chat_leaves_the_list_alone(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("losses-chat-list-alone");
    let (ws, cx) = panel(cx);
    two_chats(&ws, cx);
    let before = ws.read_with(cx, |ws, cx| ws.sh(cx).chats.clone());
    assert_eq!(before.len(), 2);
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let shared = ws.read_with(cx, |ws, _| ws.shared.clone());
    let _watch = cx.update(|_, cx| {
        let told = told.clone();
        cx.observe(&shared, move |_, _| told.set(told.get() + 1))
    });
    ws.update(cx, |ws, cx| ws.after_phone_sync(Round::default(), cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.sh(cx).chats.clone()), before);
    assert_eq!(told.get(), 0, "the list wasn't stored again");
}

/// The chat open, named by the person, then a sync round whose read of
/// the chat list fails (the library can't be opened just then).
fn a_round_that_cant_read_the_chats<'a>(name: &str, cx: &'a mut TestAppContext) -> (Entity<Workspace>, &'a mut VisualTestContext, i64, impl Sized + use<>) {
    let dir = crate::persistence::TestDir::new(name);
    let (ws, cx) = panel(cx);
    let [a, _] = two_chats(&ws, cx);
    crate::persistence::rename_chat(a, "SYNC TEST my own name").unwrap();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, cx| {
        s.chats = crate::persistence::list_chats();
        cx.notify();
    }));
    ws.update_in(cx, |ws, window, cx| ws.open_chat(a, window, cx));
    cx.run_until_parked();
    crate::persistence::fail_saves_for_test(Some(crate::persistence::TestFail::Open("SYNC TEST busy".into())));
    ws.update(cx, |ws, cx| ws.after_phone_sync(Round::default(), cx));
    crate::persistence::fail_saves_for_test(None);
    cx.run_until_parked();
    (ws, cx, a, dir)
}

/// A failed read is not "no chats": the list stays as it was.
#[gpui::test]
fn a_round_whose_chat_list_read_fails_leaves_the_list_as_it_was(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, a, _dir) = a_round_that_cant_read_the_chats("losses-chat-list-unread", cx);
    let chats = ws.read_with(cx, |ws, cx| ws.sh(cx).chats.clone());
    assert_eq!(chats.len(), 2, "both chats still listed: {chats:?}");
    assert!(chats.iter().any(|c| c.id == a && c.title == "SYNC TEST my own name"), "{chats:?}");
}

/// And so the open chat, saved after it, keeps the name the person gave
/// it (the save reads the title from the list).
#[gpui::test]
fn a_save_after_a_failed_chat_list_read_keeps_the_persons_title(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, a, _dir) = a_round_that_cant_read_the_chats("losses-chat-title-kept", cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| {
        assert_eq!(c.current_chat, Some(a));
        c.agent_log.push(crate::agent_panel::Line::User("SYNC TEST one more".into()));
        c.agent_log.push(crate::agent_panel::Line::Assistant("ok".into()));
        c.save_current_chat(cx);
    }));
    cx.run_until_parked();
    let stored = crate::persistence::list_chats().into_iter().find(|c| c.id == a).map(|c| c.title);
    assert_eq!(stored.as_deref(), Some("SYNC TEST my own name"));
}
