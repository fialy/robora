//! The study clock pauses while the Mac sleeps (2r): the two calls the
//! system makes (`system_sleep`, `system_wake`) made by the test, in a
//! whole `Workspace` on a temporary library.

use crate::app::Workspace;
use gpui::{AppContext, Entity, TestAppContext, VisualTestContext};

fn guard(name: &str) -> impl Sized {
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("sleep-{name}")), look)
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// The session now: its id, and whether it's paused.
fn session(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(i64, bool)> {
    ws.read_with(cx, |ws, cx| ws.shared.read(cx).active_session.as_ref().map(|a| (a.id, a.paused_at.is_some())))
}

fn sleep(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.system_sleep(cx));
}

fn wake(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.system_wake(cx));
}

/// A running session pauses when the Mac sleeps and goes on when it wakes.
#[gpui::test]
fn a_running_session_pauses_for_sleep_and_resumes(cx: &mut TestAppContext) {
    let _g = guard("runs");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.start_session(cx));
    let id = session(&ws, cx).unwrap().0;
    sleep(&ws, cx);
    assert_eq!(session(&ws, cx), Some((id, true)), "paused while asleep");
    assert!(crate::persistence::open_session().unwrap().paused_at.is_some(), "and saved so");
    wake(&ws, cx);
    assert_eq!(session(&ws, cx), Some((id, false)), "running again");
}

/// One he paused himself stays paused, through sleep and wake.
#[gpui::test]
fn his_own_pause_stays(cx: &mut TestAppContext) {
    let _g = guard("own");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.start_session(cx);
        ws.pause_session(cx);
    });
    sleep(&ws, cx);
    wake(&ws, cx);
    assert_eq!(session(&ws, cx).map(|s| s.1), Some(true));
}

/// Ended or replaced while asleep: nothing resumes.
#[gpui::test]
fn ended_or_replaced_meanwhile_nothing_resumes(cx: &mut TestAppContext) {
    let _g = guard("replaced");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.start_session(cx));
    sleep(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.end_session(cx);
        ws.start_session(cx);
        ws.pause_session(cx);
    });
    wake(&ws, cx);
    assert_eq!(session(&ws, cx).map(|s| s.1), Some(true), "the new one, paused by him, stays so");
    // Ended and none since: nothing to resume, nothing started.
    ws.update(cx, |ws, cx| ws.end_session(cx));
    sleep(&ws, cx);
    wake(&ws, cx);
    assert_eq!(session(&ws, cx), None);
}

/// The app gone when the Mac wakes: the session was saved paused, so it
/// starts that way, and a wake in the new launch doesn't resume it.
#[gpui::test]
fn after_a_new_launch_it_stays_paused(cx: &mut TestAppContext) {
    let _g = guard("launch");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.start_session(cx));
    sleep(&ws, cx);
    // A new launch knows nothing of what sleep did.
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.sleep_paused = None));
    assert!(crate::persistence::open_session().unwrap().paused_at.is_some(), "it starts paused");
    wake(&ws, cx);
    assert_eq!(session(&ws, cx).map(|s| s.1), Some(true));
}

/// Two windows: both hear the sleep and the wake; it pauses and resumes
/// once, and a pause of his between the two wakes stays.
#[gpui::test]
fn two_windows_act_once(cx: &mut TestAppContext) {
    let _g = guard("two");
    let (ws, cx) = open(cx);
    let mut second = cx.clone();
    let other = second.update(|window, cx| cx.new(|cx| Workspace::new_window_in(None, window, cx)));
    ws.update(cx, |ws, cx| ws.start_session(cx));
    sleep(&ws, cx);
    other.update(&mut second, |ws, cx| ws.system_sleep(cx));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.shared.read(cx).sleep_paused), session(&ws, cx).map(|s| s.0), "noted once, by the first");
    wake(&ws, cx);
    assert_eq!(session(&ws, cx).map(|s| s.1), Some(false));
    ws.update(cx, |ws, cx| ws.pause_session(cx));
    other.update(&mut second, |ws, cx| ws.system_wake(cx));
    assert_eq!(session(&ws, cx).map(|s| s.1), Some(true), "his pause after the first wake stays");
}
