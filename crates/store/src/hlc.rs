//! A hybrid logical clock: wall time in milliseconds, a counter for
//! events within the same millisecond (or while the wall clock lags one
//! seen from another device), and the device id to break ties. Its text
//! form sorts like the clock, so HLCs are compared as strings in SQL too.
//!
//! The clock moves forward on every local change (`tick`) and on every
//! remote change seen (`recv`), so a change made after seeing another is
//! always later than it, whatever the two devices' wall clocks say.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc {
    pub wall_ms: u64,
    pub counter: u32,
    pub device: String,
}

impl Hlc {
    /// The next local time after `last` (`None`: the first).
    pub fn tick(last: Option<&Hlc>, now_ms: u64, device: &str) -> Hlc {
        match last {
            Some(l) if l.wall_ms >= now_ms => Hlc { wall_ms: l.wall_ms, counter: l.counter + 1, device: device.into() },
            _ => Hlc { wall_ms: now_ms, counter: 0, device: device.into() },
        }
    }

    /// The local time after seeing `remote`: later than both it and `last`.
    pub fn recv(last: Option<&Hlc>, remote: &Hlc, now_ms: u64, device: &str) -> Hlc {
        let lw = last.map_or(0, |l| l.wall_ms);
        let wall = now_ms.max(lw).max(remote.wall_ms);
        let lc = last.filter(|l| l.wall_ms == wall).map(|l| l.counter + 1);
        let rc = (remote.wall_ms == wall).then_some(remote.counter + 1);
        let counter = match (lc, rc) {
            (None, None) => 0,
            (a, b) => a.unwrap_or(0).max(b.unwrap_or(0)),
        };
        Hlc { wall_ms: wall, counter, device: device.into() }
    }

    pub fn parse(s: &str) -> Option<Hlc> {
        let mut parts = s.splitn(3, '.');
        let wall_ms = parts.next()?.parse().ok()?;
        let counter = parts.next()?.parse().ok()?;
        let device = parts.next()?.to_string();
        Some(Hlc { wall_ms, counter, device })
    }
}

/// Whether `s` is a clock in the fixed form this build writes and
/// compares (`{wall:016}.{counter:06}.{device}`, a device named): only
/// those sort as the clock does (unreadable-body-never-empties.md).
pub fn is_fixed(s: &str) -> bool {
    Hlc::parse(s).is_some_and(|h| !h.device.is_empty() && h.to_string() == s)
}

/// A stored clock as a comparison should read it: one not in the fixed
/// form (an older build's, or copied from a change before the check) is
/// the oldest, like `""`, so the next readable change wins over it and
/// nothing stays stuck behind it.
pub fn as_stored(s: &str) -> &str {
    if is_fixed(s) { s } else { "" }
}

/// `0001734567890123.00004.<device>`: fixed-width numbers, so the text
/// sorts as the clock does.
impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016}.{:06}.{}", self.wall_ms, self.counter, self.device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_increase_even_when_the_wall_clock_stands_still_or_goes_back() {
        let a = Hlc::tick(None, 1000, "a");
        let b = Hlc::tick(Some(&a), 1000, "a");
        let c = Hlc::tick(Some(&b), 900, "a");
        let d = Hlc::tick(Some(&c), 2000, "a");
        assert!(a < b && b < c && c < d);
        assert_eq!((c.wall_ms, c.counter), (1000, 2));
        assert_eq!((d.wall_ms, d.counter), (2000, 0));
    }

    #[test]
    fn after_seeing_a_remote_time_local_times_are_later() {
        let mine = Hlc::tick(None, 1000, "a");
        // The other device's clock is far ahead.
        let theirs = Hlc { wall_ms: 50_000, counter: 3, device: "b".into() };
        let seen = Hlc::recv(Some(&mine), &theirs, 1001, "a");
        assert!(seen > theirs && seen > mine);
        let next = Hlc::tick(Some(&seen), 1002, "a");
        assert!(next > theirs);
    }

    #[test]
    fn text_sorts_like_the_clock_and_round_trips() {
        let times = [
            Hlc { wall_ms: 9, counter: 0, device: "b".into() },
            Hlc { wall_ms: 10, counter: 0, device: "a".into() },
            Hlc { wall_ms: 10, counter: 0, device: "b".into() },
            Hlc { wall_ms: 10, counter: 1, device: "a".into() },
            Hlc { wall_ms: 1_734_567_890_123, counter: 0, device: "0192-x".into() },
        ];
        for w in times.windows(2) {
            assert!(w[0] < w[1]);
            assert!(w[0].to_string() < w[1].to_string(), "{} < {}", w[0], w[1]);
        }
        for t in &times {
            assert_eq!(Hlc::parse(&t.to_string()).as_ref(), Some(t));
        }
    }
}
