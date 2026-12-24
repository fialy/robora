//! List markers: the number of each numbered item and the bullet glyph by
//! depth. Blocks are a flat list with depths, so numbering goes by depth:
//! consecutive numbered items at the same depth count up; anything else at
//! that depth or shallower starts it again; a numbered item starts the
//! numbering under it again (its sub-items begin at a., i.).

use crate::{Block, BlockKind};

/// Each block's number if it's a numbered item (`Ordered`), from 1.
pub fn ordered_numbers(blocks: &[Block]) -> Vec<Option<u32>> {
    // The count so far at each depth; `None` past the end.
    let mut counts: Vec<u32> = Vec::new();
    blocks
        .iter()
        .map(|b| {
            let d = b.depth as usize;
            if b.kind == BlockKind::Ordered {
                let n = counts.get(d).copied().unwrap_or(0) + 1;
                // Shallower depths with no count yet count 0 (an item
                // that starts deeper than any before it).
                counts.resize(d + 1, 0);
                counts[d] = n;
                Some(n)
            } else {
                counts.truncate(d);
                None
            }
        })
        .collect()
}

/// A numbered item's marker at `depth`: 1. 2. 3., then a. b. c., then
/// i. ii. iii., then again.
pub fn ordered_marker(n: u32, depth: u8) -> String {
    match depth % 3 {
        0 => format!("{n}."),
        1 => format!("{}.", alpha(n)),
        _ => format!("{}.", roman(n)),
    }
}

/// A bullet item's glyph at `depth`: • ◦ ▪, then again.
pub fn bullet_glyph(depth: u8) -> &'static str {
    match depth % 3 {
        0 => "\u{2022}",
        1 => "\u{25E6}",
        _ => "\u{25AA}",
    }
}

/// a … z, aa, ab …
fn alpha(mut n: u32) -> String {
    let mut s = Vec::new();
    while n > 0 {
        n -= 1;
        s.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    s.iter().rev().collect()
}

fn roman(mut n: u32) -> String {
    const T: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut s = String::new();
    for (v, r) in T {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BlockId;

    fn list(items: &[(char, u8)]) -> Vec<Block> {
        items
            .iter()
            .enumerate()
            .map(|(i, &(k, depth))| {
                let kind = match k {
                    'o' => BlockKind::Ordered,
                    'b' => BlockKind::Bullet,
                    _ => BlockKind::Text,
                };
                let mut b = Block::new(BlockId(i as u64 + 1), kind);
                b.depth = depth;
                b
            })
            .collect()
    }

    fn markers(items: &[(char, u8)]) -> Vec<String> {
        let blocks = list(items);
        ordered_numbers(&blocks)
            .iter()
            .zip(&blocks)
            .map(|(n, b)| n.map(|n| ordered_marker(n, b.depth)).unwrap_or_else(|| "-".into()))
            .collect()
    }

    #[test]
    fn numbers_count_per_depth_and_restart() {
        assert_eq!(
            markers(&[('o', 0), ('o', 0), ('o', 1), ('o', 1), ('o', 2), ('o', 2), ('o', 2), ('o', 2), ('o', 0), ('o', 1)]),
            ["1.", "2.", "a.", "b.", "i.", "ii.", "iii.", "iv.", "3.", "a."]
        );
        // A paragraph between: again from 1.
        assert_eq!(markers(&[('o', 0), ('o', 0), ('t', 0), ('o', 0)]), ["1.", "2.", "-", "1."]);
        // A deeper paragraph or bullet doesn't break the outer count, but
        // starts the deeper one again.
        assert_eq!(
            markers(&[('o', 0), ('o', 1), ('t', 1), ('o', 1), ('b', 1), ('o', 0)]),
            ["1.", "a.", "-", "a.", "-", "2."]
        );
        // A bullet at the same depth breaks it.
        assert_eq!(markers(&[('o', 0), ('b', 0), ('o', 0)]), ["1.", "-", "1."]);
        // Depth 3 is numbers again.
        assert_eq!(markers(&[('o', 3), ('o', 3)]), ["1.", "2."]);
        // An item that starts deeper than anything before it.
        assert_eq!(markers(&[('o', 2), ('o', 0)]), ["i.", "1."]);
    }

    #[test]
    fn markers_by_depth() {
        assert_eq!(ordered_marker(12, 0), "12.");
        assert_eq!(ordered_marker(27, 1), "aa.");
        assert_eq!(ordered_marker(4, 2), "iv.");
        assert_eq!(ordered_marker(1994, 2), "mcmxciv.");
        assert_eq!(ordered_marker(1, 3), "1.");
        assert_eq!([0, 1, 2, 3].map(bullet_glyph), ["\u{2022}", "\u{25E6}", "\u{25AA}", "\u{2022}"]);
    }
}
