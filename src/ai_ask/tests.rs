use super::*;
use gpui::{Entity, Modifiers, Render, TestAppContext, VisualTestContext, Window, size};
use serde_json::json;

/// There's one question for the whole app: tests that open one take turns.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A test's turn at the app's one question (the bridge's tests park too).
pub(crate) fn turn() -> std::sync::MutexGuard<'static, ()> {
    let g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    *pending() = None;
    g
}

fn parked(tool: &str, q: &str) -> (u64, mpsc::Receiver<Result<Vec<Value>, String>>) {
    let (tx, rx) = mpsc::channel();
    let id = park(tool, json!({ "id_or_slug": "1" }), q.into(), tx).expect("parked");
    (id, rx)
}

#[test]
fn yes_does_the_call_and_sends_its_result() {
    let _t = turn();
    let (id, rx) = parked("delete_note", "Delete \u{201C}A\u{201D}?");
    assert!(asking());
    assert_eq!(question(), Some((id, "Delete \u{201C}A\u{201D}?".to_string(), true)));
    let mut done = None;
    assert!(settle(id, Answer::Yes, |tool, args| {
        done = Some((tool.to_string(), args.clone()));
        Ok(vec![json!("deleted")])
    }));
    assert_eq!(done, Some(("delete_note".to_string(), json!({ "id_or_slug": "1" }))));
    assert_eq!(rx.recv().unwrap(), Ok(vec![json!("deleted")]));
    assert!(!asking(), "answered: the card goes");
}

#[test]
fn keep_and_no_answer_do_nothing() {
    let _t = turn();
    for (a, want) in [(Answer::Keep, KEPT), (Answer::TimedOut, NO_ANSWER)] {
        let (id, rx) = parked("write_note", "Let the assistant change \u{201C}A\u{201D}?");
        assert!(settle(id, a, |_, _| panic!("{a:?} must not apply the call")));
        assert_eq!(rx.recv().unwrap(), Ok(said(want)), "the user's answer, not an error");
        assert!(!asking());
    }
}

#[test]
fn a_late_answer_or_time_out_does_nothing() {
    let _t = turn();
    let (id, rx) = parked("delete_note", "Delete?");
    assert!(settle(id, Answer::Keep, |_, _| unreachable!()));
    assert_eq!(rx.recv().unwrap(), Ok(said(KEPT)));
    // The time-out comes after: nothing left to answer, no second reply.
    assert!(!settle(id, Answer::TimedOut, |_, _| unreachable!()));
    assert!(rx.try_recv().is_err());
    // A new question isn't answered by the old one's time-out.
    let (id2, rx2) = parked("delete_note", "Delete B?");
    assert!(!settle(id, Answer::TimedOut, |_, _| unreachable!()));
    assert!(asking());
    assert!(settle(id2, Answer::Keep, |_, _| unreachable!()));
    assert_eq!(rx2.recv().unwrap(), Ok(said(KEPT)));
}

#[test]
fn a_second_question_while_one_is_open_waits() {
    let _t = turn();
    let (id, _rx) = parked("delete_note", "Delete A?");
    let (tx, rx) = mpsc::channel();
    assert_eq!(park("delete_note", json!({}), "Delete B?".into(), tx), None);
    assert_eq!(rx.recv().unwrap(), Err(crate::mcp::WAITING.to_string()));
    assert_eq!(question().map(|q| q.0), Some(id), "the first one is still the one asked");
    settle(id, Answer::Keep, |_, _| unreachable!());
}

// ---- the card, in a window ----

struct Host {
    applied: Vec<String>,
    renders: usize,
}

impl AskHost for Host {
    fn apply_answered(&mut self, tool: &str, _: &Value, _: &mut Window, _: &mut Context<Self>) -> Result<Vec<Value>, String> {
        self.applied.push(tool.into());
        Ok(vec![json!("done")])
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        div().size_full().children(card(cx))
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    let (h, cx) = cx.add_window_view(|_, _| Host { applied: Vec::new(), renders: 0 });
    cx.simulate_resize(size(px(400.), px(300.)));
    cx.run_until_parked();
    (h, cx)
}

fn click(cx: &mut VisualTestContext, s: &'static str) {
    let b = cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_cards_delete_button_does_the_call(cx: &mut TestAppContext) {
    let _t = turn();
    let (rx_id, rx) = parked("delete_note", "Delete \u{201C}A\u{201D}? This can't be undone.");
    let _ = rx_id;
    let (h, cx) = window(cx);
    assert!(cx.debug_bounds("ai-ask-card").is_some());
    click(cx, "ai-ask-yes");
    assert_eq!(h.read_with(cx, |h, _| h.applied.clone()), ["delete_note"]);
    assert_eq!(rx.recv().unwrap(), Ok(vec![json!("done")]));
    assert!(!asking());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ai-ask-card").is_none(), "the card goes");
}

#[gpui::test]
fn the_cards_keep_button_does_nothing(cx: &mut TestAppContext) {
    let _t = turn();
    let (_, rx) = parked("delete_note", "Delete \u{201C}A\u{201D}?");
    let (h, cx) = window(cx);
    click(cx, "ai-ask-keep");
    assert!(h.read_with(cx, |h, _| h.applied.is_empty()));
    assert_eq!(rx.recv().unwrap(), Ok(said(KEPT)));
    assert!(cx.debug_bounds("ai-ask-card").is_none());
}

#[gpui::test]
fn no_question_no_card(cx: &mut TestAppContext) {
    let _t = turn();
    let (_, cx) = window(cx);
    assert!(cx.debug_bounds("ai-ask-card").is_none());
}

#[gpui::test]
fn the_card_shows_and_goes_at_once_from_outside_the_window(cx: &mut TestAppContext) {
    let _t = turn();
    cx.update(init);
    let (h, cx) = window(cx);
    // The app is in the background (another app is in front).
    cx.deactivate_window();
    let before = h.read_with(cx, |h, _| h.renders);
    // The question comes from the bridge's side: no window is updated or
    // told. (GPUI's test scheduler allows no other threads.)
    let (tx, rx) = mpsc::channel();
    let id = park("delete_note", json!({}), "Delete A?".into(), tx).unwrap();
    cx.run_until_parked();
    assert!(h.read_with(cx, |h, _| h.renders) > before, "the window redrew when the question came");
    assert!(cx.debug_bounds("ai-ask-card").is_some(), "the card is there without a mouse move");
    // Only the card: the app stays in the background.
    assert_eq!(cx.update(|_, cx| cx.active_window()), None, "a question never brings the app forward");
    // It times out: the card goes at once too.
    time_out(id);
    cx.run_until_parked();
    assert!(cx.debug_bounds("ai-ask-card").is_none());
    assert_eq!(rx.recv().unwrap(), Ok(said(NO_ANSWER)));
    // The redraw task belongs to this test's app: taken down here, on its
    // own thread, so no later test wakes it.
    REDRAW.lock().unwrap().take();
    cx.run_until_parked();
}

/// Allow and Keep are the same kind: a permission question doesn't push
/// him towards yes (the researcher, 2026-12-22). Delete stays red.
#[test]
fn allow_and_keep_look_the_same() {
    use crate::design::button::Kind;
    let (no, yes) = super::kinds(false);
    assert_eq!(no, yes, "Allow isn't filled while Keep is outlined");
    assert_eq!(super::kinds(true), (Kind::Secondary, Kind::Destructive));
}
