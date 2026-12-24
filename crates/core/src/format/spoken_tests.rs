use super::*;

/// Feed `text` to a fresh reply as it would stream, `step` bytes at a
/// time (on char boundaries), then finish: everything said, in order.
fn stream(text: &str, step: usize) -> Vec<String> {
    let mut r = SpokenReply::default();
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let mut end = (at + step).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        out.extend(r.update(&text[..end]));
        at = end;
    }
    out.extend(r.finish(text));
    out
}

fn said(text: &str) -> Vec<String> {
    stream(text, text.len().max(1))
}

#[test]
fn a_short_reply_is_said_whole() {
    assert_eq!(said("A B-tree is a balanced search tree."), ["A B-tree is a balanced search tree."]);
    assert_eq!(said("Yes! It does. Why?"), ["Yes!", "It does.", "Why?"]);
}

#[test]
fn only_the_first_paragraph_then_the_rest_is_in_the_panel() {
    let r = "B-trees keep keys sorted.\n\nThey are used in databases. And file systems.";
    assert_eq!(said(r), ["B-trees keep keys sorted.", THE_REST]);
}

#[test]
fn at_most_three_sentences() {
    let r = "One. Two. Three. Four. Five.";
    assert_eq!(said(r), ["One.", "Two.", "Three.", THE_REST]);
    assert_eq!(said("One. Two. Three."), ["One.", "Two.", "Three."], "exactly three: nothing left out");
}

#[test]
fn sentences_are_said_as_they_complete_while_streaming() {
    let mut r = SpokenReply::default();
    assert!(r.update("A B-tree is").is_empty());
    assert!(r.update("A B-tree is balanced.").is_empty(), "the end of the text so far may not be a sentence end yet");
    assert_eq!(r.update("A B-tree is balanced. It keeps"), ["A B-tree is balanced."]);
    assert!(r.update("A B-tree is balanced. It keeps keys sorted.").is_empty());
    assert_eq!(r.update("A B-tree is balanced. It keeps keys sorted.\n\nMore"), ["It keeps keys sorted."]);
    assert!(r.update("A B-tree is balanced. It keeps keys sorted.\n\nMore here. And more.").is_empty(), "the first paragraph is done");
    assert_eq!(r.finish("A B-tree is balanced. It keeps keys sorted.\n\nMore here. And more."), [THE_REST]);
}

#[test]
fn streaming_says_the_same_as_all_at_once() {
    let r = "**Short answer:** yes, *mostly*. See [the docs](https://example.com/x) and [[B-tree|B-trees]].\n\n```rust\nfn main() {}\n```\nDone.";
    let whole = said(r);
    for step in [1, 2, 3, 7, 13] {
        assert_eq!(stream(r, step), whole, "step {step}");
    }
    assert_eq!(whole, ["Short answer: yes, mostly.", "See the docs and B-trees.", THE_REST]);
}

#[test]
fn markdown_is_read_as_words() {
    assert_eq!(said("Read `cargo test` and **this**."), ["Read cargo test and this."]);
    assert_eq!(said("See [[Rust ownership]] and [[ids#^abc]]."), ["See Rust ownership and ids."]);
    assert_eq!(said("Go to https://example.com/a?b=c for more."), ["Go to for more."]);
}

#[test]
fn headings_code_tables_and_pictures_are_not_said() {
    assert_eq!(said("## Answer\n\nIt is fine."), ["It is fine."], "a heading alone isn't the rest");
    assert_eq!(said("```\nlet x = 1;\n```\n\nThat sets x."), ["That sets x.", THE_REST]);
    assert_eq!(said("| a | b |\n|---|---|\n| 1 | 2 |\n\nThe table shows it."), ["The table shows it.", THE_REST]);
    // Nothing to say: you're told where the reply is.
    assert_eq!(said("![a cat](cat.png)"), [THE_REST]);
    assert_eq!(said("```\nonly code\n```"), [THE_REST]);
}

#[test]
fn a_list_is_said_item_by_item() {
    assert_eq!(said("- Rust\n- Swift\n- Lua"), ["Rust", "Swift", "Lua"]);
    assert_eq!(said("1. One.\n2. Two.\n3. Three.\n4. Four."), ["One.", "Two.", "Three.", THE_REST]);
}

#[test]
fn abbreviations_and_numbers_do_not_end_a_sentence() {
    assert_eq!(said("Use a tree, e.g. a B-tree, here. Version 3.5 works."), ["Use a tree, e.g. a B-tree, here.", "Version 3.5 works."]);
    assert_eq!(said("Dr. Knuth wrote it. Yes."), ["Dr. Knuth wrote it.", "Yes."]);
}

#[test]
fn other_scripts_and_quotes() {
    assert_eq!(said("你好。我很好！"), ["你好。", "我很好！"]);
    assert_eq!(said("Hij zei: \"Ja.\" Daarna niets."), ["Hij zei: \"Ja.\"", "Daarna niets."]);
}

#[test]
fn a_tool_call_starts_the_spoken_answer_over() {
    let mut r = SpokenReply::default();
    let mut out = r.update("Let me look that up.");
    assert!(out.is_empty(), "not known to be over yet");
    out.extend(r.tool_call("Let me look that up."));
    out.extend(r.update("B-trees are balanced. They"));
    out.extend(r.finish("B-trees are balanced. They keep order.\n\nDetail."));
    assert_eq!(out, ["Let me look that up.", "B-trees are balanced.", "They keep order.", THE_REST]);
}

#[test]
fn an_empty_or_whitespace_reply_says_nothing() {
    assert!(said("").is_empty());
    assert!(said("  \n\n ").is_empty());
}

#[test]
fn the_closing_line_in_english_or_dutch() {
    assert_eq!(the_rest_in(Some("nl")), ("De rest staat in het paneel.", "nl"));
    assert_eq!(the_rest_in(Some("nl-BE")), ("De rest staat in het paneel.", "nl"));
    assert_eq!(the_rest_in(Some("en-GB")), (THE_REST, "en"));
    assert_eq!(the_rest_in(Some("fr")), (THE_REST, "en"), "anything else: English");
    assert_eq!(the_rest_in(None), (THE_REST, "en"));
}

#[test]
fn finish_twice_says_nothing_more() {
    let mut r = SpokenReply::default();
    assert_eq!(r.finish("Hi. There.\n\nMore."), ["Hi.", "There.", THE_REST]);
    assert!(r.finish("Hi. There.\n\nMore.").is_empty());
}

fn said_whole(text: &str, step: usize) -> Vec<String> {
    let mut r = SpokenReply::whole(QUIZ_CHARS);
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let mut end = (at + step).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        out.extend(r.update(&text[..end]));
        at = end;
    }
    out.extend(r.finish(text));
    out
}

/// A quiz turn is said whole: every paragraph and list, past three
/// sentences, as it streams.
#[test]
fn a_quiz_turn_is_said_whole() {
    let r = "Right: it stays balanced.\n\nOne line more. And another one.\n\n- First\n- Second\n\nNext question: why sorted?";
    let want = ["Right: it stays balanced.", "One line more.", "And another one.", "First", "Second", "Next question: why sorted?"];
    assert_eq!(said_whole(r, r.len()), want);
    for step in [1, 4, 9] {
        assert_eq!(said_whole(r, step), want, "step {step}");
    }
}

#[test]
fn a_quiz_turn_skips_code_and_stops_at_the_guard() {
    assert_eq!(said_whole("Look:\n\n```\nx\n```\n\nThat's it.", 1000), ["Look:", "That's it.", THE_REST], "code isn't said: the rest is in the panel");
    let long = "This sentence is about fifty characters long, yes. ".repeat(12);
    let got = said_whole(long.trim(), 1000);
    assert_eq!(got.last().map(String::as_str), Some(THE_REST));
    let chars: usize = got[..got.len() - 1].iter().map(|s| s.chars().count()).sum();
    assert!(chars <= QUIZ_CHARS && chars > QUIZ_CHARS - 60, "{chars}");
    // A first sentence longer than the guard is still said.
    let one = "word ".repeat(120) + "end.";
    assert_eq!(said_whole(&one, 1000), [one.trim().to_string()]);
}
