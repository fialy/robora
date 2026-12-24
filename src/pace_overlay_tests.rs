//! With "Smooth glide ends" on, a trackpad glide over a card drawn over
//! the note (Settings, search, Deleted Notes, the move and tab pickers) is the
//! card's, never the note's: the note behind doesn't move. Found
//! measuring Settings on 1118 (scroll-views-settle.md). Beside the note,
//! the AI panel scrolls itself. Made-up notes, a test folder.

use crate::app::Workspace;
use crate::design::pace::TEST_PHASES;
use crate::design::pace::glide::GLIDE;
use gpui::{Entity, Modifiers, Point, Pixels, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, RichText};
use std::time::Duration;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    crate::design::pace::set_on(true);
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.simulate_resize(size(px(1100.), px(700.)));
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST long", None).unwrap();
            sh.library.get_mut(id).unwrap().blocks = (0..300u64)
                .map(|i| {
                    let mut b = Block::new(BlockId(9000 + i), BlockKind::Text);
                    b.text = RichText::plain(format!("SYNC TEST line {i}, a paragraph long enough to be a line of a note."));
                    b
                })
                .collect();
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
    frame(cx);
    (ws, cx)
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn note_top(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> f32 {
    ws.read_with(cx, |ws, cx| -f32::from(ws.editor.read(cx).list.scroll_px_offset_for_scrollbar().y))
}

/// His glide at `at`, with its phases, a frame every 1/120 s.
fn glide(at: Point<Pixels>, cx: &mut VisualTestContext) {
    let (mut elapsed, mut next, mut ms) = (0f32, 0usize, 0f32);
    while ms <= GLIDE.last().unwrap().0 + 400. {
        while next < GLIDE.len() && GLIDE[next].0 <= ms {
            let (t, dy, ph, mo) = GLIDE[next];
            if t > elapsed {
                cx.executor().advance_clock(Duration::from_secs_f32((t - elapsed) / 1000.));
                elapsed = t;
            }
            TEST_PHASES.set(Some((ph as usize, mo as usize)));
            let touch_phase = if ph == 8 { TouchPhase::Ended } else { TouchPhase::Moved };
            cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), modifiers: Modifiers::none(), touch_phase, ..Default::default() });
            TEST_PHASES.set(None);
            next += 1;
        }
        if ms > elapsed {
            cx.executor().advance_clock(Duration::from_secs_f32((ms - elapsed) / 1000.));
            elapsed = ms;
        }
        frame(cx);
        ms += 1000. / 120.;
    }
}

const MIDDLE: Point<Pixels> = Point { x: px(550.), y: px(350.) };

/// Over Settings: Settings scrolls, the note behind doesn't.
#[gpui::test]
fn a_glide_over_settings_scrolls_settings_not_the_note(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pace-over-settings");
    let (ws, cx) = open(cx);
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Shortcuts), window, cx));
    frame(cx);
    let (note, pane) = (note_top(&ws, cx), ws.read_with(cx, |ws, _| crate::settings_overlay::scroll_of(&ws.settings).offset().y));
    assert!(ws.read_with(cx, |ws, _| crate::settings_overlay::scroll_of(&ws.settings).bounds().contains(&MIDDLE)), "the glide is over Settings' pane");
    glide(MIDDLE, cx);
    let moved = f32::from(pane - ws.read_with(cx, |ws, _| crate::settings_overlay::scroll_of(&ws.settings).offset().y));
    assert_eq!(note_top(&ws, cx), note, "the note behind didn't move");
    assert!(moved > 1000., "Settings scrolled by the glide ({moved} pt)");
}

/// Over Deleted Notes, the search and the move picker: the note behind
/// doesn't move.
#[gpui::test]
fn a_glide_over_a_card_never_moves_the_note_behind(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pace-over-cards");
    let (ws, cx) = open(cx);
    let mut moved = Vec::new();
    for card in ["Deleted Notes", "search", "Move to", "tabs"] {
        match card {
            "Deleted Notes" => cx.dispatch_action(crate::trash_panel::OpenDeletedNotes),
            "tabs" => {
                // Two tabs, the long note's in front.
                ws.update_in(cx, |ws, window, cx| {
                    let other = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST other", None).unwrap());
                    ws.open_in_new_tab(other, true, window, cx);
                    ws.open_tab_picker(window, cx);
                });
                frame(cx);
                assert!(ws.read_with(cx, |ws, _| ws.tab_picker.is_some()), "the tab picker is open");
            }
            "search" => ws.update_in(cx, |ws, window, cx| ws.open_search(window, cx)),
            _ => ws.update_in(cx, |ws, window, cx| {
                let id = ws.current.unwrap();
                ws.open_move(id, crate::sidebar::Slot::Tree, window, cx)
            }),
        }
        frame(cx);
        let note = note_top(&ws, cx);
        glide(MIDDLE, cx);
        moved.push((card, note_top(&ws, cx) - note));
        cx.simulate_keystrokes("escape");
        frame(cx);
    }
    assert!(moved.iter().all(|(_, m)| *m == 0.), "the note behind moved: {moved:?}");
}

/// With no card, the note takes the glide, as on 1118.
#[gpui::test]
fn with_no_card_the_note_takes_the_glide(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pace-over-note");
    let (ws, cx) = open(cx);
    let note = note_top(&ws, cx);
    glide(MIDDLE, cx);
    assert!(note_top(&ws, cx) > note + 1000., "the note scrolled");
}

/// Beside the note, the AI panel scrolls itself, and the note stays.
#[gpui::test]
fn the_ai_panel_beside_the_note_scrolls_itself(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pace-beside-panel");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        ws.chat.update(cx, |c, cx| {
            _ = c.new_chat(cx);
            for i in 0..40 {
                c.push(crate::agent_panel::Line::User(format!("SYNC TEST question {i}")), cx);
                c.push(crate::agent_panel::Line::Assistant("Made-up words for a reply, long enough to wrap in the panel. ".repeat(4)), cx);
            }
        });
        cx.notify();
    });
    frame(cx);
    ws.update(cx, |ws, cx| {
        ws.agent_follow = false;
        ws.agent_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    });
    frame(cx);
    let at = cx.debug_bounds("agent-scroll").expect("the panel").center();
    let note = note_top(&ws, cx);
    glide(at, cx);
    assert_eq!(note_top(&ws, cx), note, "the note didn't move");
    assert!(ws.read_with(cx, |ws, _| -f32::from(ws.agent_scroll.offset().y)) > 500., "the panel scrolled");
}
