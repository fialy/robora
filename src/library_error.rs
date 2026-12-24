//! The screen shown instead of the notes when the library couldn't be
//! opened or read at launch. It writes, syncs and pairs nothing (the
//! library is shut: `persistence::library_error`). It offers Show in
//! Finder, Copy details, Quit (Esc, ⌘.) and Try again (Return: a fresh
//! start of the app). The strip along the top drags the window.

use crate::design::{color, dialog, shape};
use crate::ui::TitleBarExt;
use gpui::*;
use std::path::PathBuf;

pub struct LibraryErrorView {
    error: String,
    path: PathBuf,
    focus: FocusHandle,
    focused_once: bool,
    copied: bool,
    on_retry: fn(&mut App),
    on_quit: fn(&mut App),
}

impl LibraryErrorView {
    pub fn new(error: String, path: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::with_hooks(error, path, try_again, |cx| cx.quit(), cx)
    }

    /// Tests give their own Try again and Quit.
    fn with_hooks(error: String, path: PathBuf, on_retry: fn(&mut App), on_quit: fn(&mut App), cx: &mut Context<Self>) -> Self {
        Self { error, path, focus: cx.focus_handle(), focused_once: false, copied: false, on_retry, on_quit }
    }

    /// What a tester sends us: the app's and macOS's versions, the file,
    /// the error. No note content, and no user name: the home folder is
    /// written "~".
    fn details(&self) -> String {
        let home = dirs::home_dir();
        let home = home.as_deref();
        format!(
            "Robora {}\nmacOS {}\nLibrary: {}\nError: {}\n",
            env!("CARGO_PKG_VERSION"),
            macos_version(),
            tilde(&self.path, home),
            match home.and_then(|h| h.to_str()).filter(|h| h.len() > 1) {
                Some(h) => self.error.replace(h, "~"),
                None => self.error.clone(),
            }
        )
    }

    fn copy_details(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.details()));
        self.copied = true;
        cx.notify();
        // "Copied" for a moment, then the button's name again.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            let _ = this.update(cx, |v, cx| {
                v.copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let plain = !m.platform && !m.control && !m.alt && !m.shift;
        match k.key.as_str() {
            "enter" if plain => (self.on_retry)(cx),
            "escape" if plain => (self.on_quit)(cx),
            "." if m.platform && !m.control && !m.alt => (self.on_quit)(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// `path` with the home folder written "~" (whole folder names only).
fn tilde(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// `sw_vers -productVersion`, or "unknown".
pub(crate) fn macos_version() -> String {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

/// Start the app again (the library is read from scratch), then quit
/// this one. Nothing is saved on the way out: the library is shut.
fn try_again(cx: &mut App) {
    match std::env::current_exe() {
        Ok(exe) => match std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn() {
            Ok(_) => cx.quit(),
            Err(e) => eprintln!("learning-skills-app: couldn't start again: {e}"),
        },
        Err(e) => eprintln!("learning-skills-app: couldn't start again: {e}"),
    }
}

fn button(id: &'static str, label: &'static str, primary: bool) -> Stateful<Div> {
    crate::design::button::button(id, label, if primary { crate::design::button::Kind::Primary } else { crate::design::button::Kind::Secondary }, true)
}

impl Render for LibraryErrorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_once {
            self.focused_once = true;
            window.focus(&self.focus, cx);
        }
        let small = |s: String| div().text_size(px(shape::ui_small())).text_color(color::muted_foreground()).child(s);
        let path = self.path.clone();
        div()
            .id("library-error")
            .debug_selector(|| "library-error".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .relative()
            .bg(color::background())
            .flex()
            .items_center()
            .justify_center()
            // The window's title bar: drags it, a double press zooms it.
            .child(div().id("library-error-titlebar").debug_selector(|| "library-error-titlebar".into()).absolute().top_0().left_0().right_0().h(px(crate::app::HEADER_H)).title_bar())
            .child(
                dialog::alert_card("library-error-card", window.viewport_size())
                    .p(px(dialog::MARGIN))
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(shape::dialog_title()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color::foreground())
                            .child("Your library couldn't be opened"),
                    )
                    .child(div().text_size(px(shape::ui_text())).text_color(color::foreground()).child(
                        "Nothing has been changed, and the app won't write to it until it opens normally. \
                         Show the file in Finder and copy it somewhere safe before you try again.",
                    ))
                    .child(small(format!("What macOS said: {}", self.error)))
                    .child(small(self.path.display().to_string()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(button("library-error-finder", "Show in Finder", false).on_click(move |_, _, _| {
                                let _ = std::process::Command::new("open").arg("-R").arg(&path).spawn();
                            }))
                            .child(
                                button("library-error-copy", if self.copied { "Copied" } else { "Copy Details" }, false)
                                    .on_click(cx.listener(|v, _, _, cx| v.copy_details(cx))),
                            )
                            .child(div().flex_1())
                            .child(button("library-error-quit", "Quit", false).on_click(cx.listener(|v, _, _, cx| (v.on_quit)(cx))))
                            .child(button("library-error-retry", "Try Again", true).on_click(cx.listener(|v, _, _, cx| (v.on_retry)(cx)))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{LibraryErrorView, tilde};
    use std::path::Path;

    #[test]
    fn the_details_name_the_home_folder_with_a_tilde() {
        let home = Some(Path::new("/Users/alex"));
        let lib = Path::new("/Users/alex/Library/Application Support/learning-skills-app/library.db");
        assert_eq!(tilde(lib, home), "~/Library/Application Support/learning-skills-app/library.db");
        assert_eq!(tilde(Path::new("/Users/alexander/library.db"), home), "/Users/alexander/library.db", "whole folder names only");
        assert_eq!(tilde(Path::new("/Volumes/USB/library.db"), home), "/Volumes/USB/library.db");
        assert_eq!(tilde(lib, None), lib.display().to_string());
    }
    use gpui::{Entity, KeyBinding, Modifiers, TestAppContext, VisualTestContext, actions, px, size};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static RETRIED: AtomicUsize = AtomicUsize::new(0);
    static QUIT: AtomicUsize = AtomicUsize::new(0);
    static MENU_QUIT: AtomicUsize = AtomicUsize::new(0);

    actions!(library_error_tests, [TestQuit]);

    fn view(cx: &mut TestAppContext) -> (Entity<LibraryErrorView>, &mut VisualTestContext) {
        let (v, cx) = cx.add_window_view(|_, cx| {
            LibraryErrorView::with_hooks(
                "Invalid column type Text at index: 6, name: created_at".into(),
                dirs::home_dir().unwrap_or_default().join("lsk-test/library.db"),
                |_| {
                    RETRIED.fetch_add(1, Ordering::SeqCst);
                },
                |_| {
                    QUIT.fetch_add(1, Ordering::SeqCst);
                },
                cx,
            )
        });
        cx.simulate_resize(size(px(900.), px(600.)));
        v.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        (v, cx)
    }

    // One test, so the counters aren't shared between tests run at once.
    #[gpui::test]
    fn the_screen_takes_return_esc_and_cmd_dot_copies_details_and_leaves_cmd_q_to_the_menu(cx: &mut TestAppContext) {
        cx.update(|cx| {
            // The app menu's ⌘Q, as main.rs binds it.
            cx.bind_keys([KeyBinding::new("cmd-q", TestQuit, None)]);
            cx.on_action(|_: &TestQuit, _| {
                MENU_QUIT.fetch_add(1, Ordering::SeqCst);
            });
        });
        let (v, cx) = view(cx);
        let focused = v.update_in(cx, |v, window, _| v.focus.is_focused(window));
        assert!(focused, "the screen has the keys");
        for sel in ["library-error", "library-error-card", "library-error-titlebar", "library-error-finder", "library-error-copy", "library-error-quit", "library-error-retry"] {
            assert!(cx.debug_bounds(sel).is_some(), "{sel} isn't drawn");
        }
        let card = cx.debug_bounds("library-error-card").unwrap();
        assert_eq!(f32::from(card.size.width), crate::design::dialog::ALERT_W, "an alert's width, not the 880 of settings");
        let bar = cx.debug_bounds("library-error-titlebar").unwrap();
        assert_eq!(f32::from(bar.size.height), crate::app::HEADER_H);
        assert_eq!(f32::from(bar.size.width), 900.);

        cx.simulate_keystrokes("enter");
        assert_eq!(RETRIED.load(Ordering::SeqCst), 1, "Return is Try again");
        cx.simulate_keystrokes("escape");
        assert_eq!(QUIT.load(Ordering::SeqCst), 1, "Esc is Quit");
        cx.simulate_keystrokes("cmd-.");
        assert_eq!(QUIT.load(Ordering::SeqCst), 2, "⌘. is Quit");
        cx.simulate_keystrokes("cmd-q");
        assert_eq!(MENU_QUIT.load(Ordering::SeqCst), 1, "⌘Q still reaches the app menu's Quit");
        assert_eq!((RETRIED.load(Ordering::SeqCst), QUIT.load(Ordering::SeqCst)), (1, 2));

        let b = cx.debug_bounds("library-error-copy").unwrap();
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
        let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        assert!(copied.contains(&format!("Robora {}", env!("CARGO_PKG_VERSION"))), "{copied}");
        assert!(copied.contains("\nmacOS "), "{copied}");
        assert!(copied.contains("Library: ~/lsk-test/library.db"), "{copied}");
        if let Some(h) = dirs::home_dir().filter(|h| h.as_os_str().len() > 1) {
            assert!(!copied.contains(&*h.to_string_lossy()), "no home folder (user name) in {copied}");
        }
        assert!(copied.contains("Error: Invalid column type Text at index: 6, name: created_at"), "{copied}");
        assert!(v.read_with(cx, |v, _| v.copied), "the button says Copied");
        cx.executor().advance_clock(std::time::Duration::from_secs(3));
        cx.run_until_parked();
        assert!(!v.read_with(cx, |v, _| v.copied), "and then Copy details again");

        let b = cx.debug_bounds("library-error-retry").unwrap();
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(RETRIED.load(Ordering::SeqCst), 2, "the Try again button");
    }
}
