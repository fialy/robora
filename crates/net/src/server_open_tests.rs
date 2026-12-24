//! The hub's limits for requests without a valid token (boundary audit
//! gap 10): per device address, as the front tells it; an unknown one
//! gets the strictest budget.

use super::*;

fn ip(s: &str) -> Option<IpAddr> {
    Some(s.parse().unwrap())
}

fn loopback() -> Option<SocketAddr> {
    Some("127.0.0.1:50000".parse().unwrap())
}

#[test]
fn the_peer_is_read_only_from_the_fronts_one_good_line() {
    assert_eq!(peer_from(loopback(), &["192.168.1.20"]), ip("192.168.1.20"));
    assert_eq!(peer_from(loopback(), &[" fe80::1 "]), ip("fe80::1"));
    // Missing, bad, or twice: unknown, never 127.0.0.1.
    for values in [&[][..], &["nonsense"], &[""], &["192.168.1.20", "192.168.1.20"], &["192.168.1.20:80"]] {
        assert_eq!(peer_from(loopback(), values), None, "{values:?}");
    }
    // Only from a connection on loopback: the front's.
    assert_eq!(peer_from(Some("192.168.1.9:50000".parse().unwrap()), &["192.168.1.20"]), None);
    assert_eq!(peer_from(None, &["192.168.1.20"]), None);
}

#[test]
fn each_address_has_its_own_budget_and_an_unknown_one_shares_the_strictest() {
    let t0 = Instant::now();
    let mut l = OpenLimits::default();
    for kind in [Open::Hello, Open::Pair, Open::Pin, Open::BadToken] {
        let n = kind.per_minute();
        for i in 0..n {
            assert_eq!(l.over(kind, ip("192.168.1.20"), t0), None, "{kind:?} {i}");
        }
        let wait = l.over(kind, ip("192.168.1.20"), t0 + Duration::from_secs(20));
        assert_eq!(wait, Some(40), "{kind:?}: told to wait for the minute's end");
        // Another address isn't held up by that one.
        assert_eq!(l.over(kind, ip("192.168.1.21"), t0), None, "{kind:?}");
        // The next minute starts afresh.
        assert_eq!(l.over(kind, ip("192.168.1.20"), t0 + Duration::from_secs(60)), None, "{kind:?}");
    }
    // Every request with no known address shares one budget.
    let mut l = OpenLimits::default();
    for _ in 0..Open::Hello.per_minute() {
        assert_eq!(l.over(Open::Hello, None, t0), None);
    }
    assert!(l.over(Open::Hello, None, t0).is_some());
}

/// Addresses a stranger makes up can't grow the table without end: past
/// its size, an address it doesn't hold is counted as unknown.
#[test]
fn the_table_of_addresses_stays_small() {
    let t0 = Instant::now();
    let mut l = OpenLimits::default();
    for i in 0..(PEERS_MAX as u32 + 500) {
        // Each in a /64 of its own.
        let a = Some(IpAddr::V6(std::net::Ipv6Addr::from(0x2001_0db8_0000_0000_0000_0000_0000_0000u128 + ((i as u128) << 64))));
        let _ = l.over(Open::Hello, a, t0);
    }
    assert!(l.seen.len() <= PEERS_MAX + 1, "{}", l.seen.len());
    // A minute later, the old entries make room for new addresses.
    assert_eq!(l.over(Open::Hello, ip("10.0.0.1"), t0 + Duration::from_secs(61)), None);
    assert!(l.seen.contains_key(&(Open::Hello, ip("10.0.0.1"))));
}

/// One host on the network can send from any number of IPv6 addresses in
/// its /64: they all count as one, so they can't fill the table and push
/// another device into the unknown budget.
#[test]
fn ipv6_addresses_in_one_64_count_as_one() {
    let t0 = Instant::now();
    let mut l = OpenLimits::default();
    for i in 0..5_000u128 {
        let a = Some(IpAddr::V6(std::net::Ipv6Addr::from(0x2001_0db8_0000_0001_0000_0000_0000_0000u128 + i)));
        let _ = l.over(Open::Hello, a, t0);
        let _ = l.over(Open::Pair, a, t0);
    }
    assert!(l.seen.len() <= 2, "{}", l.seen.len());
    // A device elsewhere still has its own budget, untouched.
    for i in 0..Open::Pair.per_minute() {
        assert_eq!(l.over(Open::Pair, ip("192.168.1.20"), t0), None, "{i}");
        assert_eq!(l.over(Open::Pair, ip("2001:db8:0:2::5"), t0), None, "{i}");
    }
    // A mapped IPv4 address stays per address, as plain IPv4.
    assert!(l.over(Open::Hello, ip("::ffff:192.168.1.30"), t0).is_none());
    assert!(l.seen.contains_key(&(Open::Hello, ip("192.168.1.30"))));
    assert!(!l.seen.contains_key(&(Open::Hello, ip("192.168.1.31"))));
}

/// The hub listens on IPv4 only, which `budget_of`'s /64 for IPv6 relies
/// on (see its comment before changing this).
#[test]
fn the_hub_listens_on_ipv4_only_by_default() {
    let o = Options::new(PathBuf::from("library.db"), "Mac", "hub", "lib");
    assert_eq!(o.bind, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
}
