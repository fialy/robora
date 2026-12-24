//! `rekey` gives every sibling the same new key as before it was made
//! fast: order keys travel in sync changes, so which notes get new ones,
//! and the keys themselves, must not change. The O(k²) version it
//! replaced is kept here as the reference.

use super::rekey;
use proptest::prelude::*;

/// `rekey` as it was (2026-12-22): the longest strictly increasing run by
/// a double loop; the earliest end on a tie; each new key between its
/// neighbours.
fn reference(stored: &[Option<String>]) -> Vec<Option<String>> {
    let n = stored.len();
    let mut best = vec![0usize; n];
    let mut prev = vec![usize::MAX; n];
    for i in 0..n {
        let Some(ki) = &stored[i] else { continue };
        best[i] = 1;
        for j in 0..i {
            if let Some(kj) = &stored[j]
                && kj < ki
                && best[j] + 1 > best[i]
            {
                best[i] = best[j] + 1;
                prev[i] = j;
            }
        }
    }
    let mut keep = vec![false; n];
    if let Some(mut i) = (0..n).filter(|&i| stored[i].is_some()).max_by_key(|&i| (best[i], usize::MAX - i)) {
        loop {
            keep[i] = true;
            if prev[i] == usize::MAX {
                break;
            }
            i = prev[i];
        }
    }
    let mut out = vec![None; n];
    let mut lo: Option<String> = None;
    for i in 0..n {
        if keep[i] {
            lo = stored[i].clone();
            continue;
        }
        let hi = (i + 1..n).find(|&j| keep[j]).and_then(|j| stored[j].clone());
        let key = crate::frac::between(lo.as_deref(), hi.as_deref());
        lo = Some(key.clone());
        out[i] = Some(key);
    }
    out
}

/// Sibling lists as saves see them: valid keys from a small pool (so
/// duplicates and ties are common), in any order, with notes that have
/// none (just added, or moved in).
fn siblings() -> impl Strategy<Value = Vec<Option<String>>> {
    let pool = crate::frac::spread(12);
    proptest::collection::vec(prop_oneof![1 => Just(None), 3 => (0..pool.len()).prop_map(move |i| Some(pool[i].clone()))], 0..40)
}

proptest::proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]
    #[test]
    fn rekey_gives_the_same_keys_as_before(stored in siblings()) {
        prop_assert_eq!(rekey(&stored), reference(&stored));
    }
}

#[test]
fn the_edge_cases_give_the_same_keys_as_before() {
    let k = crate::frac::spread(6);
    let s = |v: &[Option<usize>]| v.iter().map(|o| o.map(|i| k[i].clone())).collect::<Vec<_>>();
    for case in [
        s(&[]),
        s(&[None]),
        s(&[None, None, None]),
        s(&[Some(0), Some(1), Some(2), Some(3)]),
        s(&[Some(0), Some(1), None, Some(2)]),
        s(&[Some(3), Some(2), Some(1), Some(0)]),
        s(&[Some(1), Some(1), Some(1)]),
        s(&[Some(2), Some(0), Some(3), Some(1)]),
        s(&[Some(1), Some(0), Some(3), Some(2), Some(5), Some(4)]),
        s(&[None, Some(4), Some(0), None, Some(5), Some(1), Some(1), None]),
    ] {
        assert_eq!(rekey(&case), reference(&case), "{case:?}");
    }
}

/// 20,000 siblings (a flat library's top level), one just added and a
/// few out of place: well under 2 s even in a debug build. The double
/// loop took 5 s.
#[test]
fn a_long_sibling_list_is_rekeyed_quickly() {
    let mut stored: Vec<Option<String>> = crate::frac::spread(20_000).into_iter().map(Some).collect();
    stored.swap(10, 19_000);
    stored.swap(500, 7_000);
    stored.insert(12_345, None);
    let t = std::time::Instant::now();
    let out = rekey(&stored);
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(out.iter().filter(|k| k.is_some()).count(), 5, "the new one and the four out of place");
}
