//! Send Feedback… for the beta (send-feedback.md): without an address it
//! opens nothing and says so; without an email app it shows the address;
//! the email starts with three lines to fill in. GPUI's test platform
//! records the link opened and the dialog shown.

use super::{Setup, mail_url, set_for_tests};
use gpui::TestAppContext;

const ADDRESS: &str = "beta@robora.test";

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// Send Feedback… in an empty window, with `setup`.
fn send(cx: &mut TestAppContext, setup: Setup) -> &mut gpui::VisualTestContext {
    set_for_tests(setup);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| super::send_feedback(window, cx));
    cx.run_until_parked();
    cx
}

/// 1. The placeholder: no link opened; the message, with Copy Details.
#[gpui::test]
fn with_the_placeholder_nothing_opens_and_it_says_so(cx: &mut TestAppContext) {
    let cx = send(cx, Setup { address: Some(super::FEEDBACK_ADDRESS), mail_app: true });
    assert_eq!(cx.opened_url(), None, "no email to nowhere");
    let (message, _) = cx.pending_prompt().expect("the message");
    assert_eq!(message, "Feedback isn\u{2019}t set up in this build yet.");
    cx.simulate_prompt_answer("Copy Details");
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(copied.starts_with("Robora ") && copied.contains("\nmacOS "), "{copied}");
    set_for_tests(Setup::default());
}

/// 2. With an address: the link goes there, with the three lines and the
/// versions, and nothing from the library.
#[gpui::test]
fn with_an_address_the_email_goes_there(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("feedback-address");
    let cx = send(cx, Setup { address: Some(ADDRESS), mail_app: true });
    let url = cx.opened_url().expect("the email opened");
    assert!(url.starts_with(&format!("mailto:{ADDRESS}?subject=")), "{url}");
    let body = decode(url.split("&body=").nth(1).unwrap());
    assert!(body.starts_with("What I did:\n\n\nWhat happened:\n\n\nWhat I expected:\n\n\n"), "{body:?}");
    assert!(body.contains("\nRobora ") && body.contains("\nmacOS "), "{body}");
    set_for_tests(Setup::default());
}

/// 3. No app for email links: the address, with Copy Address and Copy
/// Details; nothing opened.
#[gpui::test]
fn without_an_email_app_the_address_shows(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("feedback-no-app");
    let cx = send(cx, Setup { address: Some(ADDRESS), mail_app: false });
    assert_eq!(cx.opened_url(), None);
    let (message, detail) = cx.pending_prompt().expect("the message");
    assert_eq!(message, "No email app is set up on this Mac.");
    assert!(detail.contains(ADDRESS), "{detail}");
    cx.simulate_prompt_answer("Copy Address");
    cx.run_until_parked();
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(ADDRESS));
    // Again, for the other button.
    cx.update(|window, cx| super::send_feedback(window, cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Copy Details");
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(copied.starts_with("Robora "), "{copied}");
    set_for_tests(Setup::default());
}

/// The email's text never holds more than the lines and the versions
/// (and a crash report only if chosen).
#[test]
fn the_email_holds_only_the_lines_and_the_versions() {
    let url = mail_url(ADDRESS, "0.1.0", "26.2", None);
    let body = decode(url.split("&body=").nth(1).unwrap());
    assert_eq!(body, "What I did:\n\n\nWhat happened:\n\n\nWhat I expected:\n\n\n\u{2014}\nRobora 0.1.0\nmacOS 26.2\n");
}

/// The placeholder is no address; a real one is.
#[test]
fn the_placeholder_is_not_an_address() {
    assert_eq!(super::usable(super::FEEDBACK_ADDRESS), None);
    assert_eq!(super::usable(ADDRESS), Some(ADDRESS));
}

/// Asking macOS for the app that opens email links answers, either way
/// (a Mac without Mail set up says no).
#[test]
fn asking_macos_for_an_email_app_answers() {
    let found = super::mail_app();
    eprintln!("an app for mailto: links: {found}");
}
