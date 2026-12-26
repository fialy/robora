//! A page saved from claude.ai, in a window of its own: a link to it in a
//! note opens the copy in `pages/<its id>/` of the data folder; without a
//! copy the link goes to the browser, as every other one does. A page the
//! assistant made (`mcp::add_page_in`) is kept and opened the same way; its
//! link is its name there.
//!
//! The page is not trusted (`learning_skills_lesson`): it can't reach the
//! notes, the files or the internet, but for its fonts. The one thing it
//! can ask for is an answer from Claude, and before its first question
//! Robora asks the person, in a sheet the page can't draw or press.
//!
//! None of the note windows (`Workspace`): it isn't kept for the next
//! launch, and it goes when the last of them does.

use crate::app::{CloseTab, CloseWindow, Workspace};
use crate::chat::ChildHandle;
use crate::design::button::{Kind, button};
use crate::design::{color, shape};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use learning_skills_lesson::{Asker, Keeping, Refusal, Saved, Step};
use std::time::Duration;

const SIZE: (f32, f32) = (1160., 820.);
const LEAST: (f32, f32) = (420., 420.);
/// How often what's typed is kept: also how much a quit can lose.
const KEEP: Duration = Duration::from_millis(100);
/// The saved pages, in the data folder.
pub(crate) const PAGES: &str = "pages";

pub(crate) const NO: &str = "Don\u{2019}t Send";
pub(crate) const YES: &str = "Send to Claude";
const NOT_KEPT: &str = "What you write here isn\u{2019}t being kept. Copy it before you close this window.";
const GONE: &str = "The page stopped. What you wrote was kept.";
const USED_UP: &str = "This page has asked Claude as often as it may. Close the window and open the page again to go on.";

type Answer = Result<serde_json::Value, Refusal>;

/// A question from the page. Dropped, it's refused.
pub(crate) struct Question {
    prompt: String,
    reply: Box<dyn FnOnce(Answer)>,
}

/// What shows the page. (Tests: a fake, never the web.)
pub(crate) trait Screen {
    fn load(&self);
    /// Keeps what's typed, if it changed.
    fn keep(&self);
    fn keeping(&self) -> Keeping;
    /// Only `load` brings it back.
    fn died(&self) -> bool;
    /// Asks the person, over the page: `done` with whether they said yes.
    fn confirm(&self, title: &str, detail: &str, done: Box<dyn FnOnce(bool)>);
}

#[cfg(target_os = "macos")]
impl Screen for learning_skills_lesson::Page {
    fn load(&self) {
        learning_skills_lesson::Page::load(self)
    }
    fn keep(&self) {
        learning_skills_lesson::Page::keep(self)
    }
    fn keeping(&self) -> Keeping {
        learning_skills_lesson::Page::keeping(self)
    }
    fn died(&self) -> bool {
        learning_skills_lesson::Page::died(self)
    }
    fn confirm(&self, title: &str, detail: &str, done: Box<dyn FnOnce(bool)>) {
        learning_skills_lesson::Page::confirm(self, title, detail, NO, YES, done)
    }
}

type Asks = async_channel::Sender<Question>;

/// The page, and its place in the window.
#[cfg(all(target_os = "macos", not(test)))]
fn screen(saved: &Saved, asks: Asks, window: &mut Window, cx: &mut App) -> Option<(Box<dyn Screen>, Option<NativeView>)> {
    let page = learning_skills_lesson::Page::new(objc2::MainThreadMarker::new()?, saved.clone(), move |mut ask| {
        let prompt = std::mem::take(&mut ask.prompt);
        let _ = asks.try_send(Question { prompt, reply: Box::new(move |a| ask.answer(a)) });
    })?;
    // SAFETY: a live NSView, in no other view; from here on only GPUI
    // places it.
    let view = unsafe { NativeView::new(page.view(), window, cx) }.ok()?;
    Some((Box::new(page), Some(view)))
}

#[cfg(all(not(target_os = "macos"), not(test)))]
fn screen(_: &Saved, _: Asks, _: &mut Window, _: &mut App) -> Option<(Box<dyn Screen>, Option<NativeView>)> {
    None
}

/// Whether this Mac can open a page safely (macOS 14 and later).
#[cfg(all(target_os = "macos", not(test)))]
pub(crate) fn can_open() -> bool {
    learning_skills_lesson::can_open()
}

#[cfg(all(not(target_os = "macos"), not(test)))]
pub(crate) fn can_open() -> bool {
    false
}

#[cfg(test)]
use tests::screen;
#[cfg(test)]
pub(crate) use tests::can_open;

pub struct PageWindow {
    saved: Saved,
    title: String,
    /// Before `view`: kept first, then out of the window.
    screen: Option<Box<dyn Screen>>,
    view: Option<NativeView>,
    focus: FocusHandle,
    asker: Asker,
    /// The question that waits for the person, or for Claude.
    under_way: Option<Task<()>>,
    /// The `claude` that answers it.
    child: ChildHandle,
    notice: Option<&'static str>,
    _keep: Task<()>,
    _asks: Task<()>,
    /// Tests: the questions that would have been sent.
    #[cfg(test)]
    sent: Vec<(String, async_channel::Sender<Answer>)>,
}

/// A click on a page the assistant made that isn't here.
pub(crate) const ELSEWHERE: &str = "This page can\u{2019}t be opened here. It\u{2019}s kept only on the Mac it was made on.";

/// Opens the copy of the page `link` leads to, if there is one: whether
/// it did.
pub(crate) fn open_saved(link: &str, cx: &mut App) -> bool {
    let ours = learning_skills_lesson::name_in_link(link).is_some() || learning_skills_lesson::is_made(link);
    if !ours || !can_open() {
        return false;
    }
    let Some(saved) = Saved::find(&crate::persistence::app_dir().join(PAGES), link) else { return false };
    // After this update: a window can't open, or be reached, from within
    // another's.
    cx.defer(move |cx| open(saved, cx));
    true
}

fn open(saved: Saved, cx: &mut App) {
    for w in windows(cx) {
        let here = w.update(cx, |v, window, _| {
            let same = v.saved == saved;
            if same {
                window.activate_window();
            }
            same
        });
        if here.is_ok_and(|same| same) {
            return;
        }
    }
    let html = saved.html().unwrap_or_default();
    let title = learning_skills_lesson::title(&String::from_utf8_lossy(&html)).unwrap_or_else(|| "Saved page".into());
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(SIZE.0), px(SIZE.1)), cx))),
        window_min_size: Some(size(px(LEAST.0), px(LEAST.1))),
        titlebar: Some(TitlebarOptions { title: Some(crate::sandbox::title(&title).into()), ..Default::default() }),
        app_id: Some(crate::APP_ID.into()),
        ..Default::default()
    };
    let opened = cx.open_window(opts, |window, cx| cx.new(|cx| PageWindow::new(saved, title, window, cx)));
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            eprintln!("the page's window: {e}");
        }
    })
    .detach();
}

fn windows(cx: &App) -> Vec<WindowHandle<PageWindow>> {
    cx.windows().into_iter().filter_map(|w| w.downcast()).collect()
}

/// A note window closed: with none left the pages go too, and the app
/// with them (`main::quit_mode`).
pub(crate) fn close_without_a_note_window(cx: &mut App) {
    cx.defer(|cx| {
        if cx.windows().into_iter().any(|w| w.downcast::<Workspace>().is_some()) {
            return;
        }
        for w in windows(cx) {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
    });
}

impl PageWindow {
    fn new(saved: Saved, title: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::bounded(4);
        let (screen, view) = screen(&saved, tx, window, cx).unzip();
        let view = view.flatten();
        let focus = cx.focus_handle();
        if let Some(view) = &view {
            view.set_background(color::background(), cx);
            // Before the page sees them: it can keep any key.
            view.reserve_action::<CloseTab>();
            view.reserve_action::<CloseWindow>();
            view.reserve_action::<crate::Quit>();
        }
        let keys = view.as_ref().map_or_else(|| focus.clone(), |v| v.focus_handle(cx));
        window.focus(&keys, cx);
        let keep = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(KEEP).await;
                if this.update(cx, |v, cx| v.look(cx)).is_err() {
                    return;
                }
            }
        });
        let asks = cx.spawn(async move |this, cx| {
            while let Ok(q) = rx.recv().await {
                if this.update(cx, |v, cx| v.asked(q, cx)).is_err() {
                    return;
                }
            }
        });
        cx.on_release(|v, _| v.child.kill()).detach();
        cx.on_app_quit(|v, _| {
            ChildHandle::kill_all_before_quit(std::slice::from_ref(&v.child), crate::chat::quit_wait());
            async {}
        })
        .detach();
        Self {
            saved,
            title,
            screen,
            view,
            focus,
            asker: Asker::default(),
            under_way: None,
            child: ChildHandle::default(),
            notice: None,
            _keep: keep,
            _asks: asks,
            #[cfg(test)]
            sent: Vec::new(),
        }
    }

    /// Keeps what's typed, and says so when that doesn't work.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.screen else { return };
        s.keep();
        let now = if s.died() {
            Some(GONE)
        } else if s.keeping() == Keeping::No {
            Some(NOT_KEPT)
        } else {
            self.asker.is_used_up().then_some(USED_UP)
        };
        if now != self.notice {
            self.notice = now;
            cx.notify();
        }
    }

    fn asked(&mut self, q: Question, cx: &mut Context<Self>) {
        match self.asker.asked(&q.prompt) {
            Step::Refuse(why) => (q.reply)(Err(why)),
            Step::Send => self.send(q, cx),
            Step::AskPerson => self.ask_person(q, cx),
        }
    }

    /// Not `window.prompt`: there Space is its last button, the Yes, and
    /// the page picks the moment.
    fn ask_person(&mut self, q: Question, cx: &mut Context<Self>) {
        let Some(screen) = &self.screen else { return };
        let title = format!("Let \u{201c}{}\u{201d} ask Claude?", self.title);
        let detail = "What you wrote in this page, and the page\u{2019}s own question about it, go to Claude through your Claude Code. Each question uses your Claude plan.\n\nThis holds until you close the page\u{2019}s window. To be asked again, open it again.";
        let since = cx.background_executor().now();
        let (tx, answer) = async_channel::bounded(1);
        screen.confirm(&title, detail, Box::new(move |yes| {
            let _ = tx.try_send(yes);
        }));
        self.under_way = Some(cx.spawn(async move |this, cx| {
            let yes = answer.recv().await == Ok(true);
            let _ = this.update(cx, |v, cx| {
                let after = cx.background_executor().now().saturating_duration_since(since);
                match v.asker.answered(yes, after) {
                    Step::Send => v.send(q, cx),
                    Step::AskPerson => v.ask_person(q, cx),
                    Step::Refuse(why) => (q.reply)(Err(why)),
                }
            });
        }));
    }

    fn send(&mut self, q: Question, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::bounded(1);
        let Question { prompt, reply } = q;
        self.child = ChildHandle::default();
        #[cfg(test)]
        self.sent.push((prompt, tx));
        // Never a real call in tests.
        #[cfg(not(test))]
        {
            let child = self.child.clone();
            std::thread::spawn(move || tx.send_blocking(crate::page_claude::ask(&prompt, &child)));
        }
        self.under_way = Some(cx.spawn(async move |this, cx| {
            let answer = rx.recv().await.unwrap_or(Err(Refusal::Failed));
            let _ = this.update(cx, |v, _| v.asker.over());
            reply(answer);
        }));
    }
}

impl Render for PageWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = if self.screen.is_none() { Some("This page couldn\u{2019}t be opened.") } else { self.notice };
        div()
            // The app's own keys, as they're set, for the few handled here.
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(|_: &CloseTab, window, _| window.remove_window())
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .bg(color::background())
            .when_some(notice, |d, words| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(14.))
                        .py(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .border_b_1()
                        .border_color(color::border())
                        .text_size(px(shape::ui_text()))
                        .text_color(color::foreground())
                        .child(div().flex_1().min_w_0().child(words))
                        .when(words == GONE, |d| {
                            d.child(button("page-reload", "Open Again", Kind::Secondary, true).on_click(cx.listener(|v, _, _, cx| {
                                if let Some(s) = &v.screen {
                                    s.load();
                                }
                                v.look(cx);
                            })))
                        }),
                )
            })
            .child(div().flex_1().min_h_0().when_some(self.view.clone(), |d, v| d.child(v)))
    }
}

#[cfg(test)]
#[path = "page_window_tests.rs"]
mod tests;
