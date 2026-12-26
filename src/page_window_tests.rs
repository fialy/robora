//! The saved page's window: opened by its link only, one for each page;
//! and its questions: the person first, and nothing sent on a No. The web
//! view and Claude are stand-ins.

use super::*;
use core::prelude::v1::test;
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LINK: &str = "https://claude.ai/artifact/madeUpPage1";

type Sheet = (String, String, Box<dyn FnOnce(bool)>);

thread_local! {
    static ASKS: RefCell<Option<Asks>> = const { RefCell::new(None) };
    static SHEET: RefCell<Option<Sheet>> = const { RefCell::new(None) };
    static KEPT: Cell<usize> = const { Cell::new(0) };
    static KEEPING: Cell<Keeping> = const { Cell::new(Keeping::Yes) };
    static DIED: Cell<bool> = const { Cell::new(false) };
}

struct Fake;

impl Screen for Fake {
    fn load(&self) {
        DIED.set(false);
    }
    fn keep(&self) {
        KEPT.set(KEPT.get() + 1);
    }
    fn keeping(&self) -> Keeping {
        KEEPING.get()
    }
    fn died(&self) -> bool {
        DIED.get()
    }
    fn confirm(&self, title: &str, detail: &str, done: Box<dyn FnOnce(bool)>) {
        SHEET.set(Some((title.into(), detail.into(), done)));
    }
}

pub(crate) fn can_open() -> bool {
    true
}

pub(super) fn screen(_: &Saved, asks: Asks, _: &mut Window, _: &mut App) -> Option<(Box<dyn Screen>, Option<NativeView>)> {
    ASKS.set(Some(asks));
    Some((Box::new(Fake), None))
}

/// A data folder with a made-up page saved in it.
fn folder(name: &str) -> crate::persistence::TestDir {
    let d = crate::persistence::TestDir::new(&format!("page-{name}"));
    let page = crate::persistence::app_dir().join("pages/madeUpPage1");
    std::fs::create_dir_all(&page).unwrap();
    std::fs::write(page.join("page.html"), "<title>Made up</title>").unwrap();
    KEEPING.set(Keeping::Yes);
    DIED.set(false);
    KEPT.set(0);
    SHEET.set(None);
    d
}

fn opened(cx: &mut TestAppContext) -> (WindowHandle<PageWindow>, VisualTestContext) {
    assert!(cx.update(|cx| open_saved(LINK, cx)));
    cx.run_until_parked();
    let w = cx.update(|cx| windows(cx)[0]);
    (w, VisualTestContext::from_window(w.into(), cx))
}

fn pass(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// Whether Robora's own question is open.
fn asking() -> bool {
    SHEET.with_borrow(Option::is_some)
}

fn answer(yes: bool, cx: &mut VisualTestContext) {
    SHEET.take().unwrap().2(yes);
    cx.run_until_parked();
}

type Got = Rc<RefCell<Vec<Answer>>>;

/// The page asks `prompt`.
fn ask(prompt: &str, got: &Got, cx: &mut VisualTestContext) {
    let got = got.clone();
    let q = Question { prompt: prompt.into(), reply: Box::new(move |a| got.borrow_mut().push(a)) };
    ASKS.with_borrow(|a| a.as_ref().unwrap().try_send(q).ok().unwrap());
    cx.run_until_parked();
}

fn sent(w: WindowHandle<PageWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    w.update(cx, |v, _, _| v.sent.iter().map(|s| s.0.clone()).collect()).unwrap()
}

#[gpui::test]
fn only_a_link_with_a_saved_copy_opens_here_and_once(cx: &mut TestAppContext) {
    let _d = folder("open");
    for link in ["https://claude.ai/artifact/notSaved99", "https://example.com/artifact/madeUpPage1", "https://claude.ai/artifact/../pages"] {
        assert!(!cx.update(|cx| open_saved(link, cx)), "{link}");
    }
    let (w, mut cx) = opened(cx);
    assert_eq!(w.update(&mut cx, |v, _, _| v.title.clone()).unwrap(), "Made up");
    assert!(cx.update(|_, cx| open_saved(LINK, cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| windows(cx).len()), 1, "the same window again");
}

#[gpui::test]
fn a_no_sends_nothing_and_holds(cx: &mut TestAppContext) {
    let _d = folder("no");
    let (w, mut cx) = opened(cx);
    let got = Got::default();
    ask("what I wrote", &got, &mut cx);
    SHEET.with_borrow(|s| {
        let (title, detail, _) = s.as_ref().expect("Robora asks first");
        assert!(title.contains("Made up") && detail.contains("Claude plan") && detail.contains("What you wrote"));
    });
    assert!(sent(w, &mut cx).is_empty() && got.borrow().is_empty());
    pass(2000, &mut cx);
    answer(false, &mut cx);
    ask("again", &got, &mut cx);
    assert!(!asking(), "it isn't asked again");
    assert_eq!(*got.borrow(), [Err(Refusal::NotGranted), Err(Refusal::NotGranted)]);
    assert!(sent(w, &mut cx).is_empty());
}

#[gpui::test]
fn a_yes_sends_the_question_and_its_answer_goes_back(cx: &mut TestAppContext) {
    let _d = folder("yes");
    let (w, mut cx) = opened(cx);
    let got = Got::default();
    ask("one", &got, &mut cx);
    // At once: a click or a key meant for the page.
    answer(true, &mut cx);
    assert!(sent(w, &mut cx).is_empty() && asking(), "asked again");
    pass(2000, &mut cx);
    answer(true, &mut cx);
    assert_eq!(sent(w, &mut cx), ["one"]);
    ask("meanwhile", &got, &mut cx);
    assert_eq!(*got.borrow(), [Err(Refusal::RateLimited)], "one at a time");
    let tx = w.update(&mut cx, |v, _, _| v.sent[0].1.clone()).unwrap();
    tx.try_send(Ok(json!({"have": "x"}))).unwrap();
    cx.run_until_parked();
    assert_eq!(got.borrow()[1], Ok(json!({"have": "x"})));
    ask("two", &got, &mut cx);
    assert!(!asking());
    assert_eq!(sent(w, &mut cx), ["one", "two"]);
}

#[gpui::test]
fn closed_while_it_asks_the_call_ends_and_a_new_window_asks_first(cx: &mut TestAppContext) {
    let _d = folder("close");
    let (w, mut cx) = opened(cx);
    let got = Got::default();
    ask("one", &got, &mut cx);
    pass(2000, &mut cx);
    answer(true, &mut cx);
    let child = w.update(&mut cx, |v, _, _| v.child.clone()).unwrap();
    w.update(&mut cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    assert!(child.killed());
    let (w, mut cx) = opened(&mut cx);
    ask("two", &got, &mut cx);
    assert!(asking() && sent(w, &mut cx).is_empty());
}

#[gpui::test]
fn what_is_typed_is_kept_often_and_a_failure_is_said(cx: &mut TestAppContext) {
    let _d = folder("keep");
    let (w, mut cx) = opened(cx);
    let notice = |cx: &mut VisualTestContext| w.update(cx, |v, _, _| v.notice).unwrap();
    pass(100, &mut cx);
    assert!(KEPT.get() > 0);
    assert_eq!(notice(&mut cx), None);
    KEEPING.set(Keeping::No);
    pass(100, &mut cx);
    assert_eq!(notice(&mut cx), Some(NOT_KEPT));
    KEEPING.set(Keeping::Yes);
    DIED.set(true);
    pass(100, &mut cx);
    assert_eq!(notice(&mut cx), Some(GONE));
}

#[gpui::test]
fn the_pages_go_with_the_last_note_window(cx: &mut TestAppContext) {
    let _d = folder("last");
    let (_w, mut cx) = opened(cx);
    cx.update(|_, cx| close_without_a_note_window(cx));
    cx.run_until_parked();
    assert!(cx.cx.update(|cx| windows(cx).is_empty()));
}

#[gpui::test]
fn a_page_the_assistant_made_opens_by_its_name(cx: &mut TestAppContext) {
    let _d = folder("made");
    let pages = crate::persistence::app_dir().join(PAGES);
    let (link, _) = Saved::make(&pages, "A ball", "<!DOCTYPE html></html>", "0123456789abcdef").unwrap();
    assert!(!cx.update(|cx| open_saved("a-ball-fedcba9876543210.html", cx)), "not here");
    assert!(cx.update(|cx| open_saved(&link, cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| windows(cx).len()), 1);
}
