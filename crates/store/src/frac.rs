//! Fractional indexes: sibling order as strings that sort between their
//! neighbours, so a note moved or added between two others gets a key of
//! its own and nothing else is renumbered.
//!
//! A key is a base-62 fraction `0.d1d2d3…` written as its digits
//! (`0-9A-Za-z`, in ASCII order, so string order is number order). A key
//! never ends in `0`: there's always room below and above it. The empty
//! string stands for 0, the lowest bound; it's never handed out as a key.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = 62;

fn digit(c: u8) -> usize {
    match c {
        b'0'..=b'9' => (c - b'0') as usize,
        b'A'..=b'Z' => (c - b'A') as usize + 10,
        b'a'..=b'z' => (c - b'a') as usize + 36,
        _ => 0,
    }
}

/// Whether `k` is a key `between` could have made: non-empty, only
/// base-62 digits, not ending in `0`.
pub fn is_valid(k: &str) -> bool {
    !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric()) && !k.ends_with('0')
}

/// A key strictly between `lo` and `hi` (`None`: no bound on that side).
/// `lo` must sort before `hi`; `Some("")` is the same as `None` for `lo`.
/// Panics if `hi` is `Some("")` or `lo >= hi`: there's no room.
pub fn between(lo: Option<&str>, hi: Option<&str>) -> String {
    let lo = lo.unwrap_or("");
    if let Some(h) = hi {
        assert!(lo < h, "frac::between: {lo:?} is not below {h:?}");
    }
    midpoint(lo.as_bytes(), hi.map(str::as_bytes))
}

/// The digits of a fraction between `a` (as a fraction; "" is 0) and `b`
/// (`None` is 1).
fn midpoint(a: &[u8], b: Option<&[u8]>) -> String {
    if let Some(b) = b {
        // A shared prefix stays; the rest is a midpoint of what follows.
        let n = (0..b.len()).take_while(|&i| a.get(i).copied().unwrap_or(b'0') == b[i]).count();
        if n > 0 {
            let rest_a = if n < a.len() { &a[n..] } else { &[][..] };
            let mut out = String::from_utf8(b[..n].to_vec()).unwrap();
            out.push_str(&midpoint(rest_a, Some(&b[n..])));
            return out;
        }
    }
    let da = a.first().map_or(0, |&c| digit(c));
    let db = b.map_or(BASE, |b| digit(b[0]));
    if db - da > 1 {
        // Room for a digit between: the middle one.
        return (DIGITS[(da + db) / 2] as char).to_string();
    }
    // Neighbouring first digits.
    if let Some(b) = b
        && b.len() > 1
    {
        // `b`'s first digit alone is below `b` and above `a`.
        return (b[0] as char).to_string();
    }
    // `a`'s first digit, then a midpoint above the rest of `a`.
    let mut out = (DIGITS[da] as char).to_string();
    out.push_str(&midpoint(if a.is_empty() { a } else { &a[1..] }, None));
    out
}

/// `n` keys in increasing order, evenly spread and short: for numbering
/// a whole sibling list at once (the migration).
pub fn spread(n: usize) -> Vec<String> {
    // Enough digits that each key gets its own value, at least one step
    // apart, none ending in 0.
    let mut width = 1;
    while BASE.pow(width as u32) < 2 * (n + 1) {
        width += 1;
    }
    let total = BASE.pow(width as u32);
    (1..=n)
        .map(|i| {
            let mut v = i * total / (n + 1);
            let mut digits = vec![b'0'; width];
            for d in digits.iter_mut().rev() {
                *d = DIGITS[v % BASE];
                v /= BASE;
            }
            let s = String::from_utf8(digits).unwrap();
            let trimmed = s.trim_end_matches('0');
            if trimmed.is_empty() { "1".to_string() } else { trimmed.to_string() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_is_strictly_between() {
        let cases: [(Option<&str>, Option<&str>); 9] = [
            (None, None),
            (None, Some("V")),
            (Some("V"), None),
            (Some("a"), Some("b")),
            (Some("a"), Some("a1")),
            (Some("a0z"), Some("a1")),
            (Some("zzz"), None),
            (None, Some("01")),
            (Some(""), Some("1")),
        ];
        for (lo, hi) in cases {
            let k = between(lo, hi);
            assert!(is_valid(&k), "{k:?}");
            if let Some(lo) = lo {
                assert!(lo < k.as_str(), "{lo:?} < {k:?}");
            }
            if let Some(hi) = hi {
                assert!(k.as_str() < hi, "{k:?} < {hi:?}");
            }
        }
    }

    #[test]
    fn repeated_inserts_stay_ordered_and_short() {
        // Always after the last, always before the first, always in the
        // same gap: order holds and keys grow slowly.
        let mut keys = vec![between(None, None)];
        for _ in 0..200 {
            let k = between(Some(keys.last().unwrap()), None);
            keys.push(k);
        }
        for _ in 0..200 {
            let k = between(None, Some(&keys[0]));
            keys.insert(0, k);
        }
        let (mut lo, hi) = (keys[10].clone(), keys[11].clone());
        for _ in 0..200 {
            lo = between(Some(&lo), Some(&hi));
            assert!(keys[10] < lo && lo < hi);
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        // Each insert at the same end halves the room there: about one more
        // digit every five.
        assert!(keys.iter().all(|k| is_valid(k) && k.len() < 60), "{:?}", keys.iter().map(|k| k.len()).max());
        assert!(lo.len() < 100);
    }

    #[test]
    fn a_pseudo_random_sequence_of_inserts_stays_sorted() {
        let mut keys: Vec<String> = Vec::new();
        let mut x: u64 = 7;
        for _ in 0..2000 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let i = (x >> 33) as usize % (keys.len() + 1);
            let lo = i.checked_sub(1).map(|j| keys[j].as_str());
            let hi = keys.get(i).map(String::as_str);
            let k = between(lo, hi);
            keys.insert(i, k);
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert!(keys.iter().all(|k| is_valid(k)));
    }

    #[test]
    fn spread_is_increasing_and_valid() {
        for n in [0, 1, 2, 30, 61, 62, 500, 5000] {
            let keys = spread(n);
            assert_eq!(keys.len(), n);
            assert!(keys.windows(2).all(|w| w[0] < w[1]), "n = {n}");
            assert!(keys.iter().all(|k| is_valid(k)), "n = {n}");
            // Room before the first and after the last.
            if let (Some(f), Some(l)) = (keys.first(), keys.last()) {
                let _ = between(None, Some(f));
                let _ = between(Some(l), None);
            }
        }
    }
}
