use super::*;
use learning_skills_core::RichText;

pub fn clip(id: u64, name: &str) -> Block {
    Block { text: RichText::plain(name), ..Block::new(BlockId(id), BlockKind::Audio { src: format!("{id}.m4a"), duration_s: 3. }) }
}

fn try_at(id: u64, line: u32, n: u32) -> Block {
    clip(id, &Try { line, n }.name())
}

fn text(id: u64) -> Block {
    Block { text: RichText::plain("words"), ..Block::new(BlockId(id), BlockKind::Text) }
}

#[test]
fn a_name_and_back() {
    for (line, n, name) in [(42, 3, "Line at 0:42, try 3"), (75, 1, "Line at 1:15, try 1"), (3723, 12, "Line at 1:02:03, try 12"), (0, 1, "Line at 0:00, try 1")] {
        let t = Try { line, n };
        assert_eq!((t.name().as_str(), Try::parse(name)), (name, Some(t)));
        assert_eq!(learning_skills_core::clean_clip_name(name), name, "it's stored as it is");
    }
    for no in ["", "Line at 0:42", "Line at 0:42, try 0", "Line at 0:42, try 03", "Line at 42, try 3", "Line at 0:72, try 3", "line at 0:42, try 3", "Line at 0:42, try 3 (new take)", "Line at 99999999:00:00, try 1", "Line at 0:+2, try 1", "My best"] {
        assert_eq!(Try::parse(no), None, "{no}");
    }
}

/// Only neighbours of one line; never a renamed one, one that records, or
/// one being recorded again.
#[test]
fn what_is_one_group() {
    let mut blocks = vec![text(1), try_at(2, 42, 1), try_at(3, 42, 2), try_at(4, 75, 1), clip(5, "My best"), try_at(6, 75, 2), text(7), try_at(8, 75, 3)];
    let groups = |b: &[Block], but| (0..b.len()).map(|i| group_at(b, i, but)).collect::<Vec<_>>();
    assert_eq!(groups(&blocks, None), [None, Some(1..3), Some(1..3), Some(3..4), None, Some(5..6), None, Some(7..8)]);
    assert_eq!(groups(&blocks, Some(BlockId(2)))[..3], [None, None, Some(2..3)]);
    blocks[1].kind = BlockKind::Audio { src: String::new(), duration_s: 0. };
    assert_eq!(groups(&blocks, None)[..3], [None, None, Some(2..3)]);
    blocks[2].text = RichText::plain("Lecture 3");
    assert_eq!(groups(&blocks, None)[2], None);
}

#[test]
fn numbers_and_places() {
    let blocks = [text(1), try_at(2, 42, 1), try_at(3, 42, 2), try_at(4, 42, 5), try_at(5, 75, 1), clip(6, "Mine"), text(7)];
    let t = Tries::new(&blocks, 1..7, 6);
    assert_eq!(t.lines(), [42, 75]);
    assert_eq!(t.at(42).iter().map(|t| t.1).collect::<Vec<_>>(), [1, 2, 5], "deleted ones leave their gap");
    assert_eq!((t.next(42).n, t.next(75).n, t.next(9).n), (6, 2, 1));
    assert_eq!((t.place(Some(42)), t.place(Some(75))), (4, 5), "after its own line's");
    assert_eq!((t.place(Some(9)), t.place(None)), (6, 6), "after all");
}

/// The same line though it starts a little off; never the one next to it.
#[test]
fn which_line_it_is() {
    let mut l = Lines::default();
    assert_eq!(l.name((42.9, 46.), &[]), 42);
    l.learn(42, (42.9, 46.));
    for (same, why) in [((42.9, 46.), "again"), ((41.2, 46.), "a little back"), ((43.8, 46.4), "found late"), ((42.1, 60.), "paused late")] {
        assert_eq!(l.name(same, &[42]), 42, "{why}");
    }
    for (other, name) in [((46., 50.), 46), ((38.5, 42.9), 38), ((46.2, 47.), 46), ((44.9, 49.), 44)] {
        assert_eq!(l.name(other, &[42]), name, "{other:?}");
    }
    // Step by step onto the next line: compared with the first, it stops.
    let names: Vec<u32> = (0..8).map(|i| { let s = 42.9 + i as f32 * 0.6; let n = l.name((s, s + 3.1), &[42]); l.learn(n, (s, s + 3.1)); n }).collect();
    assert!(names[0] == 42 && names[7] != 42, "{names:?}");
    // On another day only its second is known: half a second off at most.
    let new = Lines::default();
    assert_eq!([41.6, 42.2, 43.3, 41.3, 43.7].map(|s| new.name((s, s + 3.), &[42, 75])), [42, 42, 42, 41, 43]);
    // Met since, a short line right after it is its own.
    let mut met = Lines::default();
    met.learn(42, (42., 43.2));
    assert_eq!(met.name((43.2, 45.), &[42]), 43);
}

#[test]
fn more_than_seven_are_shortened() {
    let row = |n, chosen, all| shortened(n, chosen, all).into_iter().map(|i| i.map_or("…".into(), |i| (i + 1).to_string())).collect::<Vec<_>>().join(" ");
    assert_eq!(row(7, 2, false), "1 2 3 4 5 6 7");
    assert_eq!(row(12, 11, false), "1 … 9 10 11 12");
    assert_eq!(row(12, 0, false), "1 … 9 10 11 12");
    assert_eq!(row(12, 4, false), "1 … 5 … 9 10 11 12");
    assert_eq!(row(12, 2, false), "1 2 3 … 9 10 11 12", "one left out is as wide as the dots");
    assert_eq!(row(9, 1, true), "1 2 3 4 5 6 7 8 9");
    assert_eq!(row(0, 0, false), "");
}

// ---- the tries of an idea ----

fn idea(id: u64, name: &str, n: u32) -> Block {
    clip(id, &Numbered { group: Group::Idea(name.into()), n }.name())
}

#[test]
fn an_ideas_name_and_back() {
    let t = |name: &str, n| Some(Numbered { group: Group::Idea(name.into()), n });
    assert_eq!(Numbered::parse("Rivers \u{b7} try 3"), t("Rivers", 3));
    assert_eq!(Numbered::parse("Recording, 21 Dec 2026, 11:05 \u{b7} try 12"), t("Recording, 21 Dec 2026, 11:05", 12));
    assert_eq!(Numbered::parse("a \u{b7} try 2 \u{b7} try 1"), t("a \u{b7} try 2", 1), "the last one counts");
    assert_eq!(Numbered::parse("Line at 0:42, try 3").map(|t| t.group), Some(Group::Line(42)));
    // What someone could type stays theirs.
    for no in ["Rivers", "Rivers, try 2", "Rivers try 2", "Rivers - try 2", "Rivers \u{b7} try 0", "Rivers \u{b7} try 02", "Rivers \u{b7} try 2 (new take)", " \u{b7} try 2"] {
        assert_eq!(Numbered::parse(no), None, "{no}");
    }
    let long = Numbered { group: Group::Idea("x".repeat(IDEA_MAX)), n: 9999 }.name();
    assert_eq!(learning_skills_core::clean_clip_name(&long), long, "the longest is stored whole");
}

/// Neighbours of one idea, their numbers going up; a copy beside it, or
/// one with another name, is a group of its own.
#[test]
fn what_is_one_ideas_group() {
    let groups = |b: &[Block]| (0..b.len()).map(|i| group_at(b, i, None)).collect::<Vec<_>>();
    let b = [idea(1, "a", 1), idea(2, "a", 3), idea(3, "a", 1), idea(4, "a", 3), idea(5, "b", 4), clip(6, "a"), clip(7, "a")];
    assert_eq!(groups(&b), [Some(0..2), Some(0..2), Some(2..4), Some(2..4), Some(4..5), None, None]);
}

#[test]
fn what_another_try_is() {
    // An ordinary recording is the first, under the name it shows.
    let b = [clip(1, "Rivers"), clip(2, "Rivers"), text(3)];
    let a = another(&b, 0, "Rivers").unwrap();
    assert_eq!((a.first.as_deref(), a.at, a.tried.name().as_str()), (Some("Rivers \u{b7} try 1"), 1, "Rivers \u{b7} try 2"));
    // Beside a group with that name, it's another idea.
    let b = [idea(1, "Rivers", 1), idea(2, "Rivers", 2), clip(3, "Rivers"), text(4), idea(5, "Rivers", 7)];
    let a = another(&b, 2, "Rivers").unwrap();
    assert_eq!((a.first.as_deref(), a.at, a.tried.name().as_str()), (Some("Rivers (2) \u{b7} try 1"), 3, "Rivers (2) \u{b7} try 2"));
    // The next: after its group, one above the highest in the note.
    let a = another(&b, 0, "").unwrap();
    assert_eq!((a.first, a.at, a.tried.n), (None, 2, 8));
    // A name is never cut short, and words are never numbered.
    assert!(another(&b, 2, &"x".repeat(IDEA_MAX + 1)).is_err());
    let mut words = clip(9, "one");
    words.text = RichText::plain("one\ntwo");
    assert!(another(&[words], 0, "one\ntwo").is_err());
}

#[test]
fn an_idea_renamed_while_its_try_ran() {
    let new = Numbered { group: Group::Idea("a".into()), n: 2 };
    let runs = Block::new(BlockId(9), BlockKind::Audio { src: String::new(), duration_s: 0. });
    let called = |first: Block| settled(&[idea(4, "Lakes", 1), first, runs.clone()], Some(BlockId(1)), new.clone()).name();
    assert_eq!(called(idea(1, "a", 1)), "a \u{b7} try 2");
    assert_eq!(called(idea(1, "b", 1)), "b \u{b7} try 2");
    // Its first deleted meanwhile: never into the group above.
    assert_eq!(called(text(1)), "a \u{b7} try 2");
    assert_eq!(settled(&[idea(4, "Lakes", 1), runs.clone()], Some(BlockId(1)), new.clone()).name(), "a \u{b7} try 2");
}
