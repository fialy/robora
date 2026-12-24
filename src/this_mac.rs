//! Settings › Sync: where this Mac's hub can be reached, from what it
//! already binds and advertises (no new network call), for typing into a
//! phone or Neovim by hand. Only a LAN address: never loopback.

use std::net::IpAddr;

/// The line under "Sync with iPhone", and what Copy puts on the clipboard:
/// `This Mac: <name>.local · <LAN IP>:<port>`. The IP is the one the hub
/// listens on, or, listening on every interface, the Mac's LAN one
/// (`lan`); only a plain IPv4 that isn't loopback. Copy takes the IP and
/// port, or the name and port without one. Nothing to show: `None`.
pub(crate) fn line(bound: IpAddr, host: Option<&str>, lan: Option<IpAddr>, port: u16) -> Option<(String, String)> {
    let ip = if bound.is_unspecified() { lan } else { Some(bound) };
    let ip = ip.filter(|ip| matches!(ip, IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local()));
    match (host, ip) {
        (Some(h), Some(ip)) => Some((format!("This Mac: {h} \u{b7} {ip}:{port}"), format!("{ip}:{port}"))),
        (None, Some(ip)) => Some((format!("This Mac: {ip}:{port}"), format!("{ip}:{port}"))),
        (Some(h), None) => Some((format!("This Mac: {h}:{port}"), format!("{h}:{port}"))),
        (None, None) => None,
    }
}

/// The hub's line, while it's on.
pub(crate) fn of(hub: &learning_skills_net::HubServer) -> Option<(String, String)> {
    let bound = bound(hub.bound);
    // The LAN address is looked up only when the hub listens on all.
    let lan = if bound.is_unspecified() { lan() } else { None };
    line(bound, hub.host.as_deref(), lan, hub.port)
}

#[cfg(not(test))]
fn bound(b: IpAddr) -> IpAddr {
    b
}

#[cfg(not(test))]
fn lan() -> Option<IpAddr> {
    crate::phone::lan_address()?.parse().ok()
}

// Tests never serve on the network: they pretend the hub listens on every
// interface and the Mac's LAN address is a made-up one.
#[cfg(test)]
thread_local! {
    pub(crate) static PRETEND: std::cell::Cell<Option<IpAddr>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn bound(b: IpAddr) -> IpAddr {
    if PRETEND.with(|p| p.get()).is_some() { IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED) } else { b }
}

#[cfg(test)]
fn lan() -> Option<IpAddr> {
    PRETEND.with(|p| p.get())
}

#[cfg(test)]
#[path = "this_mac_tests.rs"]
mod tests;
