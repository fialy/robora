//! This Mac's line in Settings › Sync: only while sync is on, only a LAN
//! address, the hub's own port.

use super::*;
use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::net::Ipv4Addr;

const ALL: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
const LAN: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));

#[test]
fn only_a_lan_address_with_the_port() {
    let host = Some("lskills-5f607182.local");
    assert_eq!(
        line(ALL, host, Some(LAN), 52001),
        Some(("This Mac: lskills-5f607182.local \u{b7} 192.168.1.20:52001".into(), "192.168.1.20:52001".into()))
    );
    // Listening on one address: that one, whatever the LAN lookup says.
    let ten = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7));
    assert_eq!(line(ten, None, Some(LAN), 1).map(|l| l.1), Some("10.0.0.7:1".into()));
    // Never loopback, link-local, unspecified or IPv6: the name alone.
    for ip in [IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V4(Ipv4Addr::new(169, 254, 3, 4)), ALL, "fe80::1".parse().unwrap(), "2001:db8::1".parse().unwrap()] {
        assert_eq!(line(ALL, host, Some(ip), 52001).map(|l| l.0), Some("This Mac: lskills-5f607182.local:52001".into()), "{ip}");
    }
    assert_eq!(line(IpAddr::V4(Ipv4Addr::LOCALHOST), None, Some(LAN), 52001), None, "on loopback only: nothing to show");
    assert_eq!(line(ALL, None, None, 52001), None);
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

/// The Sync with iPhone switch, clicked.
fn flip(cx: &mut VisualTestContext) {
    let at = cx.debug_bounds("setting-phone-sync").expect("the switch").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

fn shown(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("this-mac-line").is_some() && cx.debug_bounds("this-mac-copy").is_some()
}

#[gpui::test]
fn on_it_shows_the_hub_s_own_port_and_copy_takes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("this-mac-line");
    let (ws, cx) = open(cx);
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Sync), window, cx));
    cx.run_until_parked();
    assert!(!shown(cx), "off: nothing");
    PRETEND.with(|p| p.set(Some(LAN)));
    flip(cx);
    cx.run_until_parked();
    let port = ws.read_with(cx, |ws, cx| ws.sh(cx).phone_hub.as_ref().map(|h| h.server.port)).expect("the hub is on");
    assert!(shown(cx), "on: the line and Copy");
    let item = cx.debug_bounds("this-mac-copy").unwrap().center();
    cx.simulate_click(item, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(format!("192.168.1.20:{port}")), "the hub's real port");
    // The hub as tests really run it, on loopback only: nothing shown.
    PRETEND.with(|p| p.set(None));
    ws.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(!shown(cx), "never 127.0.0.1");
    PRETEND.with(|p| p.set(Some(LAN)));
    flip(cx);
    cx.run_until_parked();
    assert!(!shown(cx), "off again: gone");
    PRETEND.with(|p| p.set(None));
}
