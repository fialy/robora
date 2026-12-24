//! hub-tls step 4 on the Mac: its hub starts TLS beside HTTP, with one key
//! for good. Tests keep the key in a file in their temporary folder, never
//! the Keychain.

use crate::phone_harness_tests::open;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn hub_on(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) -> (Option<u16>, Option<learning_skills_net::Pin>) {
    ws.update(cx, |ws, cx| ws.set_phone_hub(true, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        let h = ws.sh(cx).phone_hub.as_ref().expect("the hub runs");
        (h.server.tls_port, h.server.pin)
    })
}

fn hub_off(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.set_phone_hub(false, cx));
    cx.run_until_parked();
}

/// The hub listens on TLS too, and a restart keeps its key: the same pin,
/// so no paired device has to pair again.
#[gpui::test]
fn the_mac_s_hub_starts_tls_and_keeps_its_key(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("hub-tls-on");
    let (ws, cx) = open(cx);
    let (port, pin) = hub_on(&ws, cx);
    assert!(port.is_some(), "a TLS port");
    let pin = pin.expect("its key's pin");
    assert!(dir.0.join("hub-key.der").is_file(), "the key in the test's folder, not the Keychain");
    hub_off(&ws, cx);
    let (again, pin_again) = hub_on(&ws, cx);
    assert_eq!(pin_again, Some(pin), "the same key after a restart");
    assert_eq!(again, port, "and the same port, where it's free");
    hub_off(&ws, cx);
}

/// A key that can't be read (in the app: a Keychain that says no) is left
/// as it is, and sync with the iPhone still starts, over HTTP as before.
#[gpui::test]
fn a_key_that_cant_be_read_leaves_sync_on_over_http(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("hub-tls-bad-key");
    std::fs::write(dir.0.join("hub-key.der"), b"not a key").unwrap();
    let (ws, cx) = open(cx);
    let (port, pin) = hub_on(&ws, cx);
    assert_eq!((port, pin), (None, None), "no TLS");
    assert_eq!(std::fs::read(dir.0.join("hub-key.der")).unwrap(), b"not a key", "left as it is");
    // Said on the Mac's card: a pinned iPhone refuses plain HTTP, so its
    // sync stops until this is fixed.
    let said = ws.read_with(cx, |ws, cx| ws.sh(cx).phone_hub.as_ref().unwrap().unencrypted.clone());
    assert_eq!(
        said.as_deref(),
        Some("Sync with iPhone isn\u{2019}t encrypted: what\u{2019}s kept for its key isn\u{2019}t a key. Your Mac couldn\u{2019}t read its key from the Keychain.")
    );
    hub_off(&ws, cx);
}

/// With TLS on, the card says nothing about it.
#[gpui::test]
fn an_encrypted_hub_s_card_says_nothing_of_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("hub-tls-quiet");
    let (ws, cx) = open(cx);
    hub_on(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.sh(cx).phone_hub.as_ref().unwrap().unencrypted.clone()), None);
    hub_off(&ws, cx);
}

/// The Keychain's refusals in plain words, never a bare status number
/// where there are words for it.
#[test]
fn the_keychain_s_refusals_read_in_plain_words() {
    use crate::hub_key::keychain_words;
    assert_eq!(keychain_words(-128), "you chose not to allow it when macOS asked");
    assert_eq!(keychain_words(-25308), "the Keychain is locked");
    assert_eq!(keychain_words(-25293), "the Keychain password wasn\u{2019}t accepted");
    assert_eq!(keychain_words(-34018), "the Keychain answered \u{2212}34018");
}
