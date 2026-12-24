//! Vim mode tests, without a window. Keys go in as Vim writes them
//! (`d2w`, `ciwfoo<Esc>`); in Insert, what the editor would do with a key
//! (type it, split, backspace) is done here the same way.

use super::vim::{Mode, Typed, ViewCmd, VimKey, VimState};
use super::{Core, Pos, Sel};
use crate::{Block, BlockId, BlockKind, Document, RichText};

struct T {
    c: Core,
    v: VimState,
    /// The time each key is typed at; `wait` moves it on.
    now: std::time::Instant,
}

fn note(blocks: &[(BlockKind, &str)]) -> T {
    let mut doc = Document::default();
    for (i, (k, t)) in blocks.iter().enumerate() {
        let mut b = Block::new(BlockId(i as u64 + 1), k.clone());
        b.text = RichText::plain(*t);
        doc.blocks.push(b);
    }
    let mut c = Core::new(doc);
    c.set_sel(Sel::caret(Pos { block: BlockId(1), offset: 0 }));
    let mut v = VimState::default();
    v.on = true;
    v.reset(&mut c);
    T { c, v, now: std::time::Instant::now() }
}

fn text(lines: &[&str]) -> T {
    note(&lines.iter().map(|l| (BlockKind::Text, *l)).collect::<Vec<_>>())
}

impl T {
    fn wait(&mut self, ms: u64) -> &mut Self {
        self.now += std::time::Duration::from_millis(ms);
        self
    }

    fn keys(&mut self, seq: &str) -> &mut Self {
        for k in VimKey::parse(seq) {
            self.key(k);
        }
        self
    }

    fn key(&mut self, k: VimKey) {
        let out = self.v.handle_key(&mut self.c, k.clone());
        if !out.consumed && self.v.mode == Mode::Insert {
            // what the editor does with a key in Insert
            match (k.ch, k.key.as_str()) {
                (Some(c), _) if !k.ctrl => {
                    let s = c.to_string();
                    if self.v.jk_escape(&mut self.c, &s, self.now) {
                        self.check();
                        return;
                    }
                    self.c.insert(&s);
                    self.v.typed_text(&s);
                }
                (None, "enter") => {
                    self.c.split();
                    self.v.typed_key(Typed::Enter);
                }
                (None, "backspace") => {
                    self.c.backspace();
                    self.v.typed_key(Typed::Backspace);
                }
                _ => {}
            }
        }
        match out.view {
            Some(ViewCmd::Rows { count, down }) => self.v.rows_without_layout(&mut self.c, count, down),
            Some(_) | None => {}
        }
        self.check();
    }

    fn texts(&self) -> Vec<String> {
        self.c.doc.blocks.iter().map(|b| b.text.text.clone()).collect()
    }

    fn kinds(&self) -> Vec<BlockKind> {
        self.c.doc.blocks.iter().map(|b| b.kind.clone()).collect()
    }

    /// The cursor as (block index, byte offset).
    fn at(&self) -> (usize, usize) {
        let p = self.v.cursor(&self.c).unwrap();
        (self.c.block_index(p.block).unwrap(), p.offset)
    }

    /// The cursor's block and offset, and the character under it.
    fn on(&self) -> Option<char> {
        let (b, o) = self.at();
        self.c.doc.blocks[b].text.text[o..].chars().next()
    }

    fn put(&mut self, block: usize, offset: usize) -> &mut Self {
        let id = self.c.doc.blocks[block].id;
        self.c.set_sel(Sel::caret(Pos { block: id, offset }));
        self
    }

    fn check(&self) {
        let Some(sel) = self.c.sel else { return };
        for p in [sel.anchor, sel.caret] {
            let t = &self.c.text_of(p.block).expect("the caret's block (or cell) exists").text;
            assert!(p.offset <= t.len(), "offset {} past {:?}", p.offset, t);
            assert!(t.is_char_boundary(p.offset), "offset {} inside a character of {:?}", p.offset, t);
        }
        if let Some(p) = self.v.cursor(&self.c) {
            let t = &self.c.text_of(p.block).expect("the cursor's block exists").text;
            assert!(t.is_char_boundary(p.offset));
        }
        for b in &self.c.doc.blocks {
            if let BlockKind::Table(t) = &b.kind {
                assert!(t.rows.iter().all(|r| r.len() == t.cols()), "a row lost a cell");
            }
        }
    }
}

// ---- motions, each with a count ----

#[test]
fn h_l_with_counts() {
    let mut t = text(&["abcdef"]);
    t.keys("3l");
    assert_eq!(t.at(), (0, 3));
    t.keys("2h");
    assert_eq!(t.at(), (0, 1));
    t.keys("9l");
    assert_eq!(t.at(), (0, 5), "stops on the last character");
    t.keys("9h");
    assert_eq!(t.at(), (0, 0));
}

#[test]
fn j_k_keep_the_column_and_cross_blocks() {
    let mut t = text(&["abcdef", "ab", "abcdefgh", "x"]);
    t.keys("4l");
    t.keys("j");
    assert_eq!(t.at(), (1, 1), "short line: its last character");
    t.keys("j");
    assert_eq!(t.at(), (2, 4), "the column comes back");
    t.keys("2k");
    assert_eq!(t.at(), (0, 4));
    t.keys("3j");
    assert_eq!(t.at(), (3, 0));
    t.keys("gg$2j");
    assert_eq!(t.at(), (2, 7), "after $ it sticks to the end");
}

#[test]
fn j_moves_by_lines_inside_a_block() {
    let mut t = text(&["one\ntwo\nthree", "four"]);
    t.keys("j");
    assert_eq!(t.at(), (0, 4));
    t.keys("2j");
    assert_eq!(t.at(), (1, 0));
}

#[test]
fn word_motions_with_counts() {
    let mut t = text(&["one two, three", "four five"]);
    t.keys("w");
    assert_eq!(t.at(), (0, 4));
    t.keys("2w");
    assert_eq!(t.at(), (0, 9), "`,` is a word of its own");
    t.keys("w");
    assert_eq!(t.at(), (1, 0), "across blocks");
    t.keys("3b");
    assert_eq!(t.at(), (0, 4));
    t.keys("0e");
    assert_eq!(t.at(), (0, 2));
    t.keys("2e");
    assert_eq!(t.at(), (0, 7));
    t.keys("0W");
    assert_eq!(t.at(), (0, 4));
    t.keys("W");
    assert_eq!(t.at(), (0, 9));
    t.keys("2B");
    assert_eq!(t.at(), (0, 0));
    t.keys("2E");
    assert_eq!(t.at(), (0, 7), "`two,` is one WORD");
}

#[test]
fn line_motions() {
    let mut t = text(&["   indented text"]);
    t.keys("$");
    assert_eq!(t.at(), (0, 15));
    t.keys("0");
    assert_eq!(t.at(), (0, 0));
    t.keys("^");
    assert_eq!(t.at(), (0, 3));
    let mut t = text(&["ab", "cdef", "g"]);
    t.keys("2$");
    assert_eq!(t.at(), (1, 3), "2$ ends the next line");
}

#[test]
fn gg_and_g_with_counts() {
    let mut t = text(&["a", "  b", "c", "d"]);
    t.keys("G");
    assert_eq!(t.at(), (3, 0));
    t.keys("gg");
    assert_eq!(t.at(), (0, 0));
    t.keys("2G");
    assert_eq!(t.at(), (1, 2), "on the first non-blank");
    t.keys("3gg");
    assert_eq!(t.at(), (2, 0));
}

#[test]
fn braces_move_by_blocks() {
    let mut t = text(&["one", "two", "three", "four"]);
    t.keys("}");
    assert_eq!(t.at(), (1, 0));
    t.keys("2}");
    assert_eq!(t.at(), (3, 0));
    t.keys("l{");
    assert_eq!(t.at(), (3, 0), "first to the block's start");
    t.keys("2{");
    assert_eq!(t.at(), (1, 0));
}

#[test]
fn find_and_till_with_repeat() {
    let mut t = text(&["a-b-c-d-e"]);
    t.keys("f-");
    assert_eq!(t.at(), (0, 1));
    t.keys(";");
    assert_eq!(t.at(), (0, 3));
    t.keys("2;");
    assert_eq!(t.at(), (0, 7));
    t.keys(",");
    assert_eq!(t.at(), (0, 5));
    t.keys("0t-");
    assert_eq!(t.at(), (0, 0), "t stops before");
    t.keys(";");
    assert_eq!(t.at(), (0, 2), "; after t goes past the next one");
    t.keys("$F-");
    assert_eq!(t.at(), (0, 7));
    t.keys("T-");
    assert_eq!(t.at(), (0, 6));
    t.keys("02f-");
    assert_eq!(t.at(), (0, 3), "a count: that many");
    t.keys("9f-");
    assert_eq!(t.at(), (0, 3), "not that many: stays");
}

#[test]
fn percent_matches_brackets() {
    let mut t = note(&[(BlockKind::Code { lang: None }, "fn a(b: [u8]) {\n  x\n}")]);
    t.keys("%");
    assert_eq!(t.at(), (0, 12), "from before the first bracket");
    t.keys("%");
    assert_eq!(t.at(), (0, 4));
    t.keys("f{%");
    assert_eq!(t.at(), (0, 20), "across the block's lines");
    t.keys("%");
    assert_eq!(t.at(), (0, 14));
}

#[test]
fn ctrl_keys_ask_the_view() {
    let mut t = text(&["a"]);
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('d'));
    assert_eq!(out.view, Some(ViewCmd::HalfPage { down: true }));
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('u'));
    assert_eq!(out.view, Some(ViewCmd::HalfPage { down: false }));
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('f'));
    assert_eq!(out.view, Some(ViewCmd::Page { down: true }));
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('b'));
    assert_eq!(out.view, Some(ViewCmd::Page { down: false }));
    let out = t.v.handle_key(&mut t.c, VimKey::ch('j'));
    assert_eq!(out.view, Some(ViewCmd::Rows { count: 1, down: true }));
    t.keys("5");
    let out = t.v.handle_key(&mut t.c, VimKey::ch('k'));
    assert_eq!(out.view, Some(ViewCmd::Rows { count: 5, down: false }));
}

/// One line, or as many as the count, without moving the cursor or ending
/// Visual here.
#[test]
fn ctrl_e_and_ctrl_y_scroll_lines() {
    let mut t = text(&["a word", "b"]);
    t.keys("w");
    let at = t.at();
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('e'));
    assert_eq!((out.consumed, out.view), (true, Some(ViewCmd::ScrollLines { count: 1, down: true })));
    t.keys("5");
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('y'));
    assert_eq!(out.view, Some(ViewCmd::ScrollLines { count: 5, down: false }));
    assert_eq!(t.at(), at);
    // The count is used up.
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('y'));
    assert_eq!(out.view, Some(ViewCmd::ScrollLines { count: 1, down: false }));
    t.keys("v");
    t.v.handle_key(&mut t.c, VimKey::ctrl('e'));
    assert_eq!(t.v.mode, Mode::Visual);
}

// ---- Insert ----

#[test]
fn entering_insert() {
    let mut t = text(&["  hello"]);
    t.keys("wiX<Esc>");
    assert_eq!(t.texts(), ["  Xhello"]);
    assert_eq!(t.at(), (0, 2), "Esc steps back onto the X");
    t.keys("aY<Esc>");
    assert_eq!(t.texts(), ["  XYhello"]);
    t.keys("IA<Esc>");
    assert_eq!(t.texts(), ["  AXYhello"]);
    t.keys("A!<Esc>");
    assert_eq!(t.texts(), ["  AXYhello!"]);
    assert_eq!(t.at(), (0, 10));
    t.keys("0i<Esc>");
    assert_eq!(t.at(), (0, 0), "at the line's start Esc stays");
}

#[test]
fn ctrl_bracket_is_esc() {
    let mut t = text(&["ab"]);
    t.keys("ix<C-[>");
    assert_eq!(t.v.mode, Mode::Normal);
    assert_eq!(t.texts(), ["xab"]);
}

#[test]
fn a_count_types_the_text_again() {
    let mut t = text(&[""]);
    t.keys("3ia<Esc>");
    assert_eq!(t.texts(), ["aaa"]);
    t.keys("u");
    assert_eq!(t.texts(), [""], "one step");
}

#[test]
fn o_in_a_list_continues_it() {
    let mut t = note(&[(BlockKind::Bullet, "one"), (BlockKind::Text, "after")]);
    t.c.doc.blocks[0].depth = 1;
    t.keys("otwo<Esc>");
    assert_eq!(t.texts(), ["one", "two", "after"]);
    assert_eq!(t.kinds()[1], BlockKind::Bullet);
    assert_eq!(t.c.doc.blocks[1].depth, 1, "at the same depth");
    t.keys("Ozero<Esc>");
    assert_eq!(t.texts(), ["one", "zero", "two", "after"]);
    assert_eq!(t.kinds()[1], BlockKind::Bullet);
}

#[test]
fn o_on_a_todo_comes_unticked_and_ordered_continues() {
    let mut t = note(&[(BlockKind::Todo { done: true }, "done"), (BlockKind::Ordered, "1st")]);
    t.keys("onext<Esc>");
    assert_eq!(t.kinds()[1], BlockKind::Todo { done: false });
    t.keys("jjo2nd<Esc>");
    assert_eq!(t.texts(), ["done", "next", "1st", "2nd"]);
    assert_eq!(t.kinds()[3], BlockKind::Ordered);
}

#[test]
fn o_in_code_opens_a_line_inside_the_block() {
    let mut t = note(&[(BlockKind::Code { lang: None }, "a\nb"), (BlockKind::Text, "c")]);
    t.keys("ox<Esc>");
    assert_eq!(t.texts(), ["a\nx\nb", "c"]);
    t.keys("Oy<Esc>");
    assert_eq!(t.texts(), ["a\ny\nx\nb", "c"]);
    t.keys("u");
    assert_eq!(t.texts(), ["a\nx\nb", "c"]);
}

#[test]
fn one_insert_session_undoes_in_one_u() {
    let mut t = text(&["start"]);
    t.keys("A one two<CR>three<BS><BS>ee<Esc>");
    assert_eq!(t.texts(), ["start one two", "three"]);
    t.keys("u");
    assert_eq!(t.texts(), ["start"]);
    t.keys("<C-r>");
    assert_eq!(t.texts(), ["start one two", "three"]);
    // o and its typing: one step too
    let mut t = text(&["a"]);
    t.keys("ob<Esc>");
    t.keys("u");
    assert_eq!(t.texts(), ["a"]);
}

#[test]
fn an_insert_without_typing_leaves_no_undo_step() {
    let mut t = text(&["a"]);
    t.keys("xu");
    assert_eq!(t.texts(), ["a"]);
    t.keys("i<Esc>i<Esc>");
    t.keys("<C-r>");
    assert_eq!(t.texts(), [""], "the redo of x is still there");
}

// ---- simple changes ----

#[test]
fn x_and_capital_x() {
    let mut t = text(&["abcdef"]);
    t.keys("lx");
    assert_eq!(t.texts(), ["acdef"]);
    t.keys("2x");
    assert_eq!(t.texts(), ["aef"]);
    t.keys("$X");
    assert_eq!(t.texts(), ["af"]);
    t.keys("$9x");
    assert_eq!(t.texts(), ["a"], "not past the line");
    assert_eq!(t.at(), (0, 0));
    t.keys("xx");
    assert_eq!(t.texts(), [""]);
}

#[test]
fn x_puts_text_in_the_register_and_clipboard() {
    let mut t = text(&["abc"]);
    let out = t.v.handle_key(&mut t.c, VimKey::ch('x'));
    assert_eq!(out.clipboard.as_deref(), Some("a"));
    t.keys("p");
    assert_eq!(t.texts(), ["bac"]);
}

#[test]
fn r_replaces() {
    let mut t = text(&["abcd"]);
    t.keys("rx");
    assert_eq!(t.texts(), ["xbcd"]);
    t.keys("l3ry");
    assert_eq!(t.texts(), ["xyyy"]);
    assert_eq!(t.at(), (0, 3));
    t.keys("0l9rz");
    assert_eq!(t.texts(), ["xyyy"], "too few characters: nothing");
    t.keys("0ré");
    assert_eq!(t.texts(), ["éyyy"]);
}

#[test]
fn s_and_capital_s() {
    let mut t = text(&["abcd"]);
    t.keys("2sX<Esc>");
    assert_eq!(t.texts(), ["Xcd"]);
    t.keys("SY<Esc>");
    assert_eq!(t.texts(), ["Y"]);
    t.keys("u");
    assert_eq!(t.texts(), ["Xcd"]);
}

#[test]
fn tilde_flips_case() {
    let mut t = text(&["abC é"]);
    t.keys("~");
    assert_eq!(t.texts(), ["AbC é"]);
    assert_eq!(t.at(), (0, 1));
    t.keys("4~");
    assert_eq!(t.texts(), ["ABc É"]);
}

#[test]
fn j_joins_blocks_and_lines() {
    let mut t = text(&["one", "  two", "three"]);
    t.keys("J");
    assert_eq!(t.texts(), ["one two", "three"]);
    assert_eq!(t.at(), (0, 3));
    t.keys("u");
    assert_eq!(t.texts(), ["one", "  two", "three"]);
    t.keys("3J");
    assert_eq!(t.texts(), ["one two three"]);
    let mut t = text(&["a\nb", "c"]);
    t.keys("J");
    assert_eq!(t.texts(), ["a b", "c"], "a line break first");
    let mut t = note(&[(BlockKind::Bullet, "item"), (BlockKind::Bullet, "next")]);
    t.keys("J");
    assert_eq!(t.texts(), ["item next"]);
    assert_eq!(t.kinds(), [BlockKind::Bullet]);
}

#[test]
fn indent_and_outdent_lists() {
    let mut t = note(&[(BlockKind::Bullet, "a"), (BlockKind::Bullet, "b"), (BlockKind::Bullet, "c")]);
    t.keys(">>");
    assert_eq!(t.c.doc.blocks[0].depth, 1);
    t.keys("j2>>");
    assert_eq!([t.c.doc.blocks[1].depth, t.c.doc.blocks[2].depth], [1, 1]);
    t.keys("<<");
    assert_eq!(t.c.doc.blocks[1].depth, 0);
    t.keys(">j");
    assert_eq!([t.c.doc.blocks[1].depth, t.c.doc.blocks[2].depth], [1, 2]);
    t.keys("u");
    assert_eq!([t.c.doc.blocks[1].depth, t.c.doc.blocks[2].depth], [0, 1]);
}

#[test]
fn u_and_ctrl_r() {
    let mut t = text(&["abc"]);
    t.keys("xxx");
    t.keys("2u");
    assert_eq!(t.texts(), ["bc"]);
    t.keys("<C-r>");
    assert_eq!(t.texts(), ["c"]);
}

// ---- operators ----

#[test]
fn d_with_motions() {
    let cases = [
        ("dw", "one two three", "two three"),
        ("d2w", "one two three", "three"),
        ("2dw", "one two three", "three"),
        ("2d2w", "a b c d e", "e"),
        ("de", "one two", " two"),
        ("d$", "one two", ""),
        ("D", "one two", ""),
        ("wd0", "one two", "two"),
        ("wwd^", "  one two", "  two"),
        ("dt ", "one two", " two"),
        ("df ", "one two", "two"),
        ("$dF ", "one two", "oneo"),
        ("$dT ", "one two", "one o"),
        ("dl", "abc", "bc"),
        ("$dh", "abc", "ac"),
        ("3dl", "abcd", "d"),
        ("dw", "word", ""),
        ("wdb", "one two", "two"),
        ("d%", "(a b) c", " c"),
    ];
    for (keys, from, want) in cases {
        let mut t = text(&[from]);
        t.keys(keys);
        assert_eq!(t.texts(), [want], "{keys} on {from:?}");
        assert_eq!(t.v.mode, Mode::Normal);
    }
}

#[test]
fn dw_on_the_last_word_stays_in_its_line() {
    let mut t = text(&["one two", "three"]);
    t.keys("wdw");
    assert_eq!(t.texts(), ["one ", "three"]);
    let mut t = text(&["one", "two"]);
    t.keys("d2w");
    assert_eq!(t.texts(), [""], "no word after: to the end");
}

#[test]
fn c_with_motions() {
    let cases = [
        ("cwX<Esc>", "one two", "X two"),
        ("c2wX<Esc>", "one two three", "X three"),
        ("ceX<Esc>", "one two", "X two"),
        ("c$X<Esc>", "one two", "X"),
        ("CX<Esc>", "one two", "X"),
        ("wcbX<Esc>", "one two", "Xtwo"),
        ("ct X<Esc>", "one two", "X two"),
        ("ccX<Esc>", "one two", "X"),
        ("lcw<Esc>", "a   b", "ab"),
    ];
    for (keys, from, want) in cases {
        let mut t = text(&[from]);
        t.keys(keys);
        assert_eq!(t.texts(), [want], "{keys} on {from:?}");
        t.keys("u");
        assert_eq!(t.texts(), [from], "{keys}: one undo step");
    }
}

#[test]
fn y_with_motions_then_p() {
    let mut t = text(&["one two"]);
    t.keys("yw");
    assert_eq!(t.v.register.text, "one ");
    assert_eq!(t.texts(), ["one two"], "yank changes nothing");
    t.keys("$p");
    assert_eq!(t.texts(), ["one twoone "]);
    assert_eq!(t.at(), (0, 10), "on the last pasted character");
    t.keys("0P");
    assert_eq!(t.texts(), ["one one twoone "]);
    let mut t = text(&["one two"]);
    t.keys("wy$0P");
    assert_eq!(t.texts(), ["twoone two"]);
    let mut t = text(&["abc"]);
    t.keys("lYP");
    assert_eq!(t.texts(), ["abcbc"], "Y is y$, as in Neovim");
    let mut t = text(&["ab"]);
    t.keys("yl3p");
    assert_eq!(t.texts(), ["aaaab"]);
}

#[test]
fn yank_goes_to_the_clipboard() {
    let mut t = text(&["one two"]);
    t.keys("y");
    let out = t.v.handle_key(&mut t.c, VimKey::ch('w'));
    assert_eq!(out.clipboard.as_deref(), Some("one "));
    t.keys("y");
    let out = t.v.handle_key(&mut t.c, VimKey::ch('y'));
    assert_eq!(out.clipboard.as_deref(), Some("one two\n"));
}

#[test]
fn operators_with_text_objects() {
    let cases = [
        ("diw", "one two three", 4, "one  three"),
        ("daw", "one two three", 4, "one three"),
        ("daw", "one two", 5, "one"),
        ("diW", "a b-c d", 2, "a  d"),
        ("daW", "a b-c d", 2, "a d"),
        ("di\"", "say \"hi there\" now", 6, "say \"\" now"),
        ("da\"", "say \"hi\" now", 6, "say now"),
        ("di'", "a 'b' c", 0, "a '' c"),
        ("di`", "a `code` c", 4, "a `` c"),
        ("di(", "f(a, (b)) x", 3, "f() x"),
        ("da(", "f(a, (b)) x", 3, "f x"),
        ("dib", "f(a, (b)) x", 7, "f(a, ()) x"),
        ("dab", "f(a, (b)) x", 7, "f(a, ) x"),
        ("di[", "x [1, 2] y", 4, "x [] y"),
        ("da[", "x [1, 2] y", 4, "x  y"),
        ("di{", "s {a} t", 3, "s {} t"),
        ("da{", "s {a} t", 3, "s  t"),
        ("ci(z<Esc>", "f(a) b", 2, "f(z) b"),
        ("yi(P", "f(ab)", 2, "f(abab)"),
    ];
    for (keys, from, at, want) in cases {
        let mut t = text(&[from]);
        t.put(0, at);
        t.keys(keys);
        assert_eq!(t.texts(), [want], "{keys} at {at} on {from:?}");
    }
}

#[test]
fn paragraph_objects_are_blocks() {
    let mut t = text(&["one", "two\nlines", "three"]);
    t.keys("jdip");
    assert_eq!(t.texts(), ["one", "three"]);
    let mut t = text(&["one", "two", "", "three"]);
    t.keys("jdap");
    assert_eq!(t.texts(), ["one", "three"], "with the empty block after it");
    let mut t = text(&["one", "two"]);
    t.keys("yipjp");
    assert_eq!(t.texts(), ["one", "two", "one"]);
}

#[test]
fn a_text_object_without_a_pair_does_nothing() {
    let mut t = text(&["no brackets"]);
    t.keys("di(");
    assert_eq!(t.texts(), ["no brackets"]);
    assert_eq!(t.v.mode, Mode::Normal);
    t.keys("ci\"");
    assert_eq!(t.v.mode, Mode::Normal);
}

// ---- lines across blocks ----

#[test]
fn dd_yy_p_across_blocks() {
    let mut t = text(&["a", "b", "c", "d"]);
    t.keys("jdd");
    assert_eq!(t.texts(), ["a", "c", "d"]);
    assert_eq!(t.at(), (1, 0));
    t.keys("p");
    assert_eq!(t.texts(), ["a", "c", "b", "d"]);
    assert_eq!(t.at(), (2, 0));
    t.keys("ggP");
    assert_eq!(t.texts(), ["b", "a", "c", "b", "d"]);
    t.keys("2yyGp");
    assert_eq!(t.texts(), ["b", "a", "c", "b", "d", "b", "a"]);
    t.keys("gg3dd");
    assert_eq!(t.texts(), ["b", "d", "b", "a"]);
    t.keys("G9dd");
    assert_eq!(t.texts(), ["b", "d", "b"], "the last line: just that");
    t.keys("gg9dd");
    assert_eq!(t.texts(), [""], "never no block at all");
}

#[test]
fn dd_on_list_items_keeps_their_kind_for_p() {
    let mut t = note(&[(BlockKind::Bullet, "x"), (BlockKind::Todo { done: true }, "y"), (BlockKind::Text, "z")]);
    t.c.doc.blocks[1].depth = 2;
    t.keys("jddjp");
    assert_eq!(t.texts(), ["x", "z", "y"]);
    assert_eq!(t.kinds()[2], BlockKind::Todo { done: true });
    assert_eq!(t.c.doc.blocks[2].depth, 2);
    t.keys("ggyyP");
    assert_eq!(t.kinds()[0], BlockKind::Bullet);
    assert_ne!(t.c.doc.blocks[0].id, t.c.doc.blocks[1].id, "a fresh id");
}

#[test]
fn dd_inside_a_paragraph_with_line_breaks() {
    let mut t = text(&["one\ntwo\nthree", "four"]);
    t.keys("jdd");
    assert_eq!(t.texts(), ["one\nthree", "four"]);
    assert_eq!(t.at(), (0, 4));
    t.keys("p");
    assert_eq!(t.texts(), ["one\nthree", "two", "four"], "a line pastes as a block");
    t.keys("ggjdd");
    assert_eq!(t.texts(), ["one", "two", "four"], "the last line takes the break before it");
    t.keys("ggdj");
    assert_eq!(t.texts(), ["four"]);
}

#[test]
fn lines_of_code_paste_back_into_code() {
    let mut t = note(&[(BlockKind::Code { lang: None }, "a\nb\nc")]);
    t.keys("yyjp");
    assert_eq!(t.texts(), ["a\nb\na\nc"]);
    t.keys("ddP");
    assert_eq!(t.texts(), ["a\nb\na\nc"]);
}

#[test]
fn cc_keeps_the_block_and_its_kind() {
    let mut t = note(&[(BlockKind::Bullet, "old"), (BlockKind::Text, "x")]);
    t.keys("ccnew<Esc>");
    assert_eq!(t.texts(), ["new", "x"]);
    assert_eq!(t.kinds()[0], BlockKind::Bullet);
    let mut t = text(&["a", "b", "c"]);
    t.keys("2ccz<Esc>");
    assert_eq!(t.texts(), ["z", "c"]);
    t.keys("u");
    assert_eq!(t.texts(), ["a", "b", "c"]);
}

#[test]
fn dj_and_dk_take_lines() {
    let mut t = text(&["a", "b", "c", "d"]);
    t.keys("jdj");
    assert_eq!(t.texts(), ["a", "d"]);
    let mut t = text(&["a", "b", "c", "d"]);
    t.keys("Gdk");
    assert_eq!(t.texts(), ["a", "b"]);
    let mut t = text(&["a", "b"]);
    t.keys("Gdj");
    assert_eq!(t.texts(), ["a", "b"], "no line below: nothing");
    let mut t = text(&["a", "b", "c"]);
    t.keys("dG");
    assert_eq!(t.texts(), [""]);
    let mut t = text(&["a", "b", "c"]);
    t.keys("Gdgg");
    assert_eq!(t.texts(), [""]);
}

#[test]
fn d_brace_deletes_to_the_next_block() {
    let mut t = text(&["one two", "three"]);
    t.keys("wd}");
    assert_eq!(t.texts(), ["one three"]);
}

// ---- . ----

#[test]
fn dot_repeats_ciw_and_its_text() {
    let mut t = text(&["one two three"]);
    t.keys("ciwNEW<Esc>");
    assert_eq!(t.texts(), ["NEW two three"]);
    t.keys("w.");
    assert_eq!(t.texts(), ["NEW NEW three"]);
    t.keys("w.");
    assert_eq!(t.texts(), ["NEW NEW NEW"]);
    t.keys("u");
    assert_eq!(t.texts(), ["NEW NEW three"], "a repeat is one undo step");
}

#[test]
fn dot_repeats_with_a_count() {
    let mut t = text(&["a b c d e f"]);
    t.keys("dw.");
    assert_eq!(t.texts(), ["c d e f"]);
    t.keys("2.");
    assert_eq!(t.texts(), ["e f"]);
    let mut t = text(&["abcdef"]);
    t.keys("2x.");
    assert_eq!(t.texts(), ["ef"]);
}

#[test]
fn dot_repeats_inserts_and_o() {
    let mut t = text(&["x"]);
    t.keys("A!<Esc>.");
    assert_eq!(t.texts(), ["x!!"]);
    let mut t = note(&[(BlockKind::Bullet, "a")]);
    t.keys("ob<Esc>.");
    assert_eq!(t.texts(), ["a", "b", "b"]);
    assert_eq!(t.kinds(), [BlockKind::Bullet, BlockKind::Bullet, BlockKind::Bullet]);
    let mut t = text(&["a", "b", "c"]);
    t.keys("dd.");
    assert_eq!(t.texts(), ["c"]);
    let mut t = text(&["aaa"]);
    t.keys("rbl.");
    assert_eq!(t.texts(), ["bba"]);
    let mut t = text(&["one", "two"]);
    t.keys("J");
    t.keys("o<Esc>");
    t.keys("u.");
    assert_eq!(t.texts(), ["one two", ""], "the o, not the J");
}

#[test]
fn motions_and_yanks_are_not_repeated() {
    let mut t = text(&["a b c"]);
    t.keys("x");
    t.keys("wyw.");
    assert_eq!(t.texts(), ["  c"], "`.` is still the x");
}

// ---- Visual (the parts phase 1 needs: a mouse drag) ----

#[test]
fn a_mouse_selection_enters_visual() {
    let mut t = text(&["hello world"]);
    let id = t.c.doc.blocks[0].id;
    t.c.sel = Some(Sel { anchor: Pos { block: id, offset: 0 }, caret: Pos { block: id, offset: 5 } });
    t.v.from_selection(&mut t.c);
    assert_eq!(t.v.mode, Mode::Visual);
    t.keys("d");
    assert_eq!(t.texts(), [" world"]);
    assert_eq!(t.v.mode, Mode::Normal);
    // a click: Normal, on a character
    t.c.sel = Some(Sel::caret(Pos { block: id, offset: 6 }));
    t.v.from_selection(&mut t.c);
    assert_eq!(t.at(), (0, 5));
    // a click while in Visual: Normal where it clicked
    t.keys("0vl");
    t.c.sel = Some(Sel::caret(Pos { block: id, offset: 4 }));
    t.v.from_selection(&mut t.c);
    assert_eq!(t.v.mode, Mode::Normal);
    assert_eq!(t.at(), (0, 4));
}

// ---- UTF-8 ----

#[test]
fn utf8_everywhere() {
    let mut t = text(&["é👍🏽 café ünï", "😀 x"]);
    t.keys("l");
    assert_eq!(t.on(), Some('👍'));
    t.keys("l");
    assert_eq!(t.on(), Some(' '), "the skin tone is part of the character");
    t.keys("w");
    assert_eq!(t.on(), Some('c'));
    t.keys("e");
    assert_eq!(t.on(), Some('é'));
    t.keys("$");
    assert_eq!(t.on(), Some('ï'));
    t.keys("x");
    assert_eq!(t.texts()[0], "é👍🏽 café ün");
    t.keys("0x");
    assert_eq!(t.texts()[0], "👍🏽 café ün");
    t.keys("x");
    assert_eq!(t.texts()[0], " café ün");
    t.keys("fé~");
    assert_eq!(t.texts()[0], " cafÉ ün");
    assert_eq!(t.on(), Some(' '), "~ steps on");
    t.keys("hrè");
    assert_eq!(t.texts()[0], " cafè ün");
    t.keys("j");
    assert_eq!(t.at().0, 1);
    t.keys("0cw🎉<Esc>");
    assert_eq!(t.texts()[1], "🎉 x");
    t.keys("ggdiw");
    assert_eq!(t.texts()[0], "  ün", "diw on a blank: the blank");
    t.keys("$i…<Esc>");
    assert_eq!(t.texts()[0], "  ü…n");
    t.keys("J");
    assert_eq!(t.texts(), ["  ü…n 🎉 x"]);
    t.keys("0f🎉D");
    assert_eq!(t.texts(), ["  ü…n "]);
}

// ---- Vim off ----

#[test]
fn vim_off_takes_no_keys() {
    let mut t = text(&["hello world", "two"]);
    t.v.on = false;
    let before = t.texts();
    let sel = t.c.sel;
    let mut keys: Vec<VimKey> = "hjklwbeWBE0^$gGd{}fFtT;,%xXrsSJ~<>upPiaIAoOcyvV.123"
        .chars()
        .map(VimKey::ch)
        .collect();
    for c in ['d', 'u', 'e', 'y', 'r', 'o', '['] {
        keys.push(VimKey::ctrl(c));
    }
    keys.push(VimKey::named("escape"));
    for k in keys {
        let out = t.v.handle_key(&mut t.c, k.clone());
        assert!(!out.consumed && !out.changed && out.view.is_none(), "{k:?} was taken with Vim off");
    }
    assert_eq!(t.texts(), before);
    assert_eq!(t.c.sel, sel);
    assert!(t.v.takes_text());
}

#[test]
fn normal_takes_no_text_and_insert_does() {
    let mut t = text(&["a"]);
    assert!(!t.v.takes_text());
    t.keys("i");
    assert!(t.v.takes_text());
    t.keys("<Esc>");
    assert!(!t.v.takes_text());
}

#[test]
fn the_badge_shows_pending_keys() {
    let mut t = text(&["a"]);
    assert_eq!(t.v.badge(), "NORMAL");
    t.keys("2d");
    assert_eq!(t.v.badge(), "NORMAL \u{b7} 2d");
    t.keys("<Esc>");
    assert_eq!(t.v.badge(), "NORMAL");
    t.keys("i");
    assert_eq!(t.v.badge(), "INSERT");
}

// ---- atomic blocks ----

#[test]
fn pictures_and_dividers_are_empty_lines() {
    let mut t = note(&[(BlockKind::Text, "a"), (BlockKind::Divider, ""), (BlockKind::Text, "b")]);
    t.keys("j");
    assert_eq!(t.at(), (1, 0));
    t.keys("x");
    assert_eq!(t.texts().len(), 3, "x on a divider: nothing");
    t.keys("dd");
    assert_eq!(t.texts(), ["a", "b"]);
    t.keys("u");
    assert_eq!(t.kinds()[1], BlockKind::Divider);
}

// ---- random keys ----

/// A random key sequence never panics, and leaves the caret (and Visual's
/// ends) on a character boundary inside an existing block.
#[test]
fn random_keys_never_break_anything() {
    let alphabet: Vec<VimKey> = {
        let mut v: Vec<VimKey> = "hjklwbeWBE0^$gGd{}fFtT;,%xXrsSJ~<>upPiaIAoOcyvV.123 9\"'`()[]bpéz👍/?*#nNzHML"
            .chars()
            .map(VimKey::ch)
            .collect();
        for c in ['d', 'u', 'e', 'y', 'r', 'o', '[', 'i'] {
            v.push(VimKey::ctrl(c));
        }
        for n in ["escape", "escape", "enter", "backspace", "left", "right", "up", "down"] {
            v.push(VimKey::named(n));
        }
        v
    };
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..300 {
        let mut t = note(&[
            (BlockKind::Text, "Hello wörld, (a [b] {c}) \"q\""),
            (BlockKind::Bullet, "item 👍🏽 one"),
            (BlockKind::Todo { done: true }, "todo"),
            (BlockKind::Code { lang: None }, "fn x() {\n  y\n}"),
            (BlockKind::Divider, ""),
            (BlockKind::Text, "a\nb\n\nc"),
            (BlockKind::Text, ""),
        ]);
        for _ in 0..200 {
            let k = alphabet[(rand() % alphabet.len() as u64) as usize].clone();
            t.key(k);
            assert!(!t.c.doc.blocks.is_empty(), "round {round}: no blocks left");
        }
        t.keys("<Esc><Esc>");
        assert_eq!(t.v.mode, Mode::Normal);
        while t.c.undo() {}
        t.check();
    }
}

// ---- Visual ----

#[test]
fn visual_char_operators() {
    let mut t = text(&["hello world"]);
    t.keys("vey");
    assert_eq!(t.v.register.text, "hello");
    assert_eq!(t.v.mode, Mode::Normal);
    t.keys("vlld");
    assert_eq!(t.texts(), ["lo world"]);
    let mut t = text(&["ab cd ef"]);
    t.keys("v2ed");
    assert_eq!(t.texts(), [" ef"], "a count on the motion");
    let mut t = text(&["hello"]);
    t.keys("vllcX<Esc>");
    assert_eq!(t.texts(), ["Xlo"]);
    t.keys("u");
    assert_eq!(t.texts(), ["hello"], "one undo step");
}

#[test]
fn visual_across_blocks() {
    let mut t = text(&["one", "two"]);
    t.put(0, 1).keys("vjd");
    assert_eq!(t.texts(), ["oo"], "both ends included");
    let mut t = text(&["a", "b", "c"]);
    t.keys("Vjd");
    assert_eq!(t.texts(), ["c"]);
    let mut t = text(&["a", "b", "c"]);
    t.keys("jVky");
    assert!(t.v.register.linewise);
    assert_eq!(t.v.register.text, "a\nb\n");
    t.keys("GP");
    assert_eq!(t.texts(), ["a", "b", "a", "b", "c"]);
}

#[test]
fn visual_line_inside_a_paragraph_with_breaks() {
    let mut t = text(&["one\ntwo\nthree", "four"]);
    t.keys("jVd");
    assert_eq!(t.texts(), ["one\nthree", "four"]);
    let mut t = text(&["one\ntwo", "three"]);
    t.keys("jVjd");
    assert_eq!(t.texts(), ["one"], "a line of a block and a whole block");
}

#[test]
fn visual_indent_case_and_o() {
    let mut t = note(&[(BlockKind::Bullet, "a"), (BlockKind::Bullet, "b"), (BlockKind::Bullet, "c")]);
    t.keys("Vj>");
    assert_eq!([t.c.doc.blocks[0].depth, t.c.doc.blocks[1].depth, t.c.doc.blocks[2].depth], [1, 1, 0]);
    t.keys("Vj<");
    assert_eq!([t.c.doc.blocks[0].depth, t.c.doc.blocks[1].depth], [0, 0]);
    let mut t = text(&["abc dé"]);
    t.keys("vl~");
    assert_eq!(t.texts(), ["ABc dé"]);
    t.keys("$vbU");
    assert_eq!(t.texts(), ["ABc DÉ"]);
    t.keys("0veu");
    assert_eq!(t.texts(), ["abc DÉ"]);
    let mut t = text(&["abcdef"]);
    t.put(0, 2).keys("vllohd");
    assert_eq!(t.texts(), ["af"], "o swaps the ends");
}

#[test]
fn gv_selects_again() {
    let mut t = text(&["abcdef"]);
    t.keys("vl<Esc>$gvd");
    assert_eq!(t.texts(), ["cdef"]);
    let mut t = text(&["a", "b", "c"]);
    t.keys("Vj<Esc>Ggvd");
    assert_eq!(t.texts(), ["c"], "V comes back as V");
}

#[test]
fn visual_put_replaces_and_swaps_the_register() {
    let mut t = text(&["one two"]);
    t.keys("yiwwviwp");
    assert_eq!(t.texts(), ["one one"]);
    assert_eq!(t.v.register.text, "two", "p: the register holds what was replaced");
    t.keys("0viwp");
    assert_eq!(t.texts(), ["two one"]);
    let mut t = text(&["one two"]);
    t.keys("yiwwviwP");
    assert_eq!(t.v.register.text, "one", "P: the register stays");
    let mut t = text(&["a", "b", "c"]);
    t.keys("yyjVp");
    assert_eq!(t.texts(), ["a", "a", "c"]);
    t.keys("u");
    assert_eq!(t.texts(), ["a", "b", "c"], "one undo step");
    let mut t = text(&["a", "b"]);
    t.keys("yyGVp");
    assert_eq!(t.texts(), ["a", "a"], "the last line");
    let mut t = text(&["x"]);
    t.keys("yyVp");
    assert_eq!(t.texts(), ["x"], "the whole note");
}

#[test]
fn text_objects_in_visual() {
    let mut t = text(&["one two three"]);
    t.put(0, 4).keys("viwd");
    assert_eq!(t.texts(), ["one  three"]);
    let mut t = text(&["f(a, b) x"]);
    t.put(0, 3).keys("vi(y");
    assert_eq!(t.v.register.text, "a, b");
    let mut t = text(&["a", "b\nc", "d"]);
    t.keys("jvipd");
    assert_eq!(t.texts(), ["a", "d"], "ip turns Visual into lines");
}

// ---- search ----

#[test]
fn slash_question_n_and_capital_n() {
    let mut t = text(&["foo bar", "baz foo", "foo"]);
    t.keys("/foo<CR>");
    assert_eq!(t.at(), (1, 4));
    t.keys("n");
    assert_eq!(t.at(), (2, 0));
    t.keys("n");
    assert_eq!(t.at(), (0, 0), "round to the top");
    t.keys("N");
    assert_eq!(t.at(), (2, 0));
    t.keys("2n");
    assert_eq!(t.at(), (1, 4), "with a count");
    t.keys("?ba<CR>");
    assert_eq!(t.at(), (1, 0));
    t.keys("n");
    assert_eq!(t.at(), (0, 4), "n goes ?'s way");
    t.keys("N");
    assert_eq!(t.at(), (1, 0));
    t.keys("/nothing<CR>");
    assert_eq!(t.at(), (1, 0), "no match: stays");
}

#[test]
fn search_as_a_motion_and_with_dot() {
    let mut t = text(&["foo bar baz bar"]);
    t.keys("d/bar<CR>");
    assert_eq!(t.texts(), ["bar baz bar"]);
    t.keys("w.");
    assert_eq!(t.texts(), ["bar bar"]);
    let mut t = text(&["a b c"]);
    t.keys("v/c<CR>d");
    assert_eq!(t.texts(), [""], "in Visual, to the match");
}

#[test]
fn star_and_hash_take_whole_words() {
    let mut t = text(&["foo foobar foo", "x foo"]);
    t.keys("*");
    assert_eq!(t.at(), (0, 11), "not inside foobar");
    t.keys("*");
    assert_eq!(t.at(), (1, 2));
    t.keys("#");
    assert_eq!(t.at(), (0, 11));
    t.keys("n");
    assert_eq!(t.at(), (0, 0), "n goes #'s way");
    let mut t = text(&["  café x café"]);
    t.keys("*");
    assert_eq!(t.at(), (0, 10), "the first word after the cursor");
}

#[test]
fn matches_show_until_esc() {
    let mut t = text(&["foo bar foo", "foo"]);
    assert!(t.v.search_hits(&t.c).is_empty());
    t.keys("/fo");
    assert_eq!(t.v.search_hits(&t.c).len(), 3, "while typing");
    assert_eq!(t.v.badge(), "NORMAL \u{b7} /fo");
    t.keys("<CR>");
    let hits = t.v.search_hits(&t.c);
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[1].1, 8..10);
    t.keys("<Esc>");
    assert!(t.v.search_hits(&t.c).is_empty(), "Esc hides them");
    t.keys("n");
    assert_eq!(t.v.search_hits(&t.c).len(), 3, "n shows them again");
}

#[test]
fn giving_up_a_search() {
    let mut t = text(&["foo bar"]);
    t.keys("d/ba<Esc>");
    assert_eq!(t.texts(), ["foo bar"]);
    assert_eq!(t.v.badge(), "NORMAL");
    t.keys("/b<BS><BS>");
    assert_eq!(t.v.badge(), "NORMAL", "backspace past the start");
    t.keys("x");
    assert_eq!(t.texts(), ["oo bar"], "keys are commands again");
    t.keys("/bar<CR>/<CR>");
    assert_eq!(t.at(), (0, 3), "an empty query: the last one");
}

#[test]
fn search_utf8() {
    let mut t = text(&["a é b é 👍🏽 é"]);
    t.keys("/é<CR>");
    assert_eq!(t.at(), (0, 2));
    t.keys("n");
    assert_eq!(t.on(), Some('é'));
    t.keys("/👍🏽<CR>");
    assert_eq!(t.on(), Some('👍'));
    t.keys("d/é<CR>");
    assert_eq!(t.texts(), ["a é b é é"]);
}

// ---- the view's commands ----

#[test]
fn scroll_and_screen_row_commands() {
    use super::vim::Place;
    let mut t = text(&["a"]);
    for (keys, want) in [
        ("zz", ViewCmd::ScrollCursor(Place::Middle)),
        ("zt", ViewCmd::ScrollCursor(Place::Top)),
        ("zb", ViewCmd::ScrollCursor(Place::Bottom)),
        ("H", ViewCmd::ScreenRow(Place::Top)),
        ("M", ViewCmd::ScreenRow(Place::Middle)),
        ("L", ViewCmd::ScreenRow(Place::Bottom)),
    ] {
        let mut last = None;
        for k in VimKey::parse(keys) {
            last = t.v.handle_key(&mut t.c, k).view;
        }
        assert_eq!(last, Some(want), "{keys}");
    }
}

#[test]
fn space_z_c_asks_for_a_child_note() {
    let mut t = text(&["abc"]);
    let mut last = None;
    for k in VimKey::parse(" zc") {
        last = t.v.handle_key(&mut t.c, k).view;
    }
    assert_eq!(last, Some(ViewCmd::NewChild));
    assert_eq!(t.texts(), vec!["abc"], "the note is untouched");
    assert!(t.v.pending().is_empty());
    // Space then another key: nothing happens, nothing stays pending.
    t.keys(" x");
    assert_eq!(t.texts(), vec!["abc"]);
    assert!(t.v.pending().is_empty());
    // After an operator, space is still a motion: `d<space>` deletes a char.
    t.keys("d ");
    assert_eq!(t.texts(), vec!["bc"]);
}

#[test]
fn every_leader_key_does_what_its_table_row_says() {
    use crate::editor::vim::{LEADER_KEYS, LeaderDo};
    assert!(!LEADER_KEYS.is_empty());
    for k in LEADER_KEYS {
        let mut t = text(&["abc"]);
        let mut last = None;
        for key in VimKey::parse(&format!(" {}", k.keys)) {
            last = t.v.handle_key(&mut t.c, key).view;
        }
        let want = match k.does {
            LeaderDo::View(v) => Some(v),
            LeaderDo::Run { id, arg } => Some(ViewCmd::Run { id, arg }),
            LeaderDo::Nothing => None,
        };
        assert_eq!(last, want, "\u{2423}{}", k.keys);
        assert_eq!(t.texts(), vec!["abc"], "\u{2423}{}: the note is untouched", k.keys);
        assert!(t.v.pending().is_empty(), "\u{2423}{}", k.keys);
    }
}

/// His Neovim maps the leader in Visual mode too (`x` mode, ␣zp asks
/// about the selection): Space there leads, the selection stays for the
/// command to read, and nothing is typed or pasted over.
#[test]
fn the_leader_works_in_visual_mode_and_keeps_the_selection() {
    for (start, want) in [("vl", "ab"), ("V", "abc")] {
        let mut t = text(&["abc", "def"]);
        t.keys(start);
        let before = t.c.sel;
        let mut last = None;
        for key in VimKey::parse(" zp") {
            last = t.v.handle_key(&mut t.c, key).view;
        }
        assert_eq!(last, Some(ViewCmd::Run { id: "ai.ask_about", arg: None }), "{start}");
        assert_eq!(t.texts(), vec!["abc", "def"], "{start}: nothing pasted over");
        assert!(t.v.is_visual(), "{start}: still in Visual, for the command to read");
        assert_eq!(t.c.sel, before, "{start}: the same selection");
        assert_eq!(t.c.selected_text(t.c.sel.unwrap()), want, "{start}");
    }
}

#[test]
fn a_lone_space_in_visual_mode_still_extends_once_the_leader_gives_up() {
    let mut t = text(&["abc"]);
    t.keys("v ");
    assert_eq!(t.at(), (0, 0), "waiting");
    let n = t.v.leader_waiting().expect("the leader waits in Visual too");
    assert!(t.v.expire_leader(&mut t.c, n).consumed);
    assert_eq!(t.at(), (0, 1));
    assert!(t.v.is_visual());
    assert_eq!(t.c.selected_text(t.c.sel.unwrap()), "ab");
}

#[test]
fn no_leader_key_is_the_start_of_another() {
    use crate::editor::vim::LEADER_KEYS;
    for a in LEADER_KEYS {
        assert!(!a.keys.is_empty() && a.keys.is_ascii(), "{:?}", a.keys);
        for b in LEADER_KEYS {
            assert!(std::ptr::eq(a, b) || !b.keys.starts_with(a.keys), "\u{2423}{} would hide \u{2423}{}", a.keys, b.keys);
        }
    }
}

#[test]
fn the_leader_shows_what_is_typed_after_it() {
    let mut t = text(&["abc"]);
    t.keys(" ");
    assert_eq!(t.v.pending(), "\u{2423}");
    t.keys("z");
    assert_eq!(t.v.pending(), "\u{2423}z");
}

#[test]
fn a_lone_space_steps_right_once_the_leader_gives_up() {
    let mut t = text(&["abc"]);
    t.keys(" ");
    assert_eq!(t.at(), (0, 0), "waiting, not moved yet");
    let n = t.v.leader_waiting().expect("the leader waits");
    let out = t.v.expire_leader(&mut t.c, n);
    assert!(out.consumed);
    assert_eq!(t.at(), (0, 1), "then a Space is Vim's step right");
    assert!(t.v.pending().is_empty());
    assert_eq!(t.v.leader_waiting(), None);
}

#[test]
fn each_leader_key_restarts_the_wait() {
    let mut t = text(&["abc"]);
    t.keys(" ");
    let first = t.v.leader_waiting().unwrap();
    t.keys("z");
    let second = t.v.leader_waiting().unwrap();
    assert_ne!(first, second);
    // The first wait's end comes late: the second key restarted it.
    assert!(!t.v.expire_leader(&mut t.c, first).consumed);
    assert_eq!(t.v.pending(), "\u{2423}z");
    // Its own end: given up, nothing done, the cursor where it was.
    t.v.expire_leader(&mut t.c, second);
    assert!(t.v.pending().is_empty());
    assert_eq!((t.at(), t.texts()), ((0, 0), vec!["abc".to_string()]));
    // A key after that is a key of its own: `z` waits for `zz`, `zt`.
    t.keys("z");
    assert_eq!(t.v.pending(), "z");
}

#[test]
fn brackets_twice_go_to_the_next_and_previous_heading() {
    let h = BlockKind::Heading { level: 2 };
    let mut t = note(&[(h.clone(), "one"), (BlockKind::Text, "a"), (BlockKind::Text, "b"), (h.clone(), "two"), (BlockKind::Text, "c")]);
    t.keys("j");
    assert_eq!(t.at().0, 1);
    t.keys("]]");
    assert_eq!(t.at(), (3, 0), "the next heading");
    t.keys("]]");
    assert_eq!(t.at(), (3, 0), "none after it: the cursor stays");
    t.keys("l[[");
    assert_eq!(t.at(), (3, 0), "inside a heading: to its start");
    t.keys("[[");
    assert_eq!(t.at(), (0, 0), "the one before");
    assert!(t.v.pending().is_empty());
    // `{` `}` are still Vim's, by blocks.
    t.keys("}");
    assert_eq!(t.at().0, 1);
    // `[]` and `][` are nothing.
    t.keys("[]][");
    assert_eq!((t.at().0, t.v.pending()), (1, String::new()));
    assert_eq!(t.texts(), vec!["one", "a", "b", "two", "c"], "nothing changed");
}

#[test]
fn the_word_under_the_cursor_for_a_search() {
    let mut t = text(&["SYNC TEST notes"]);
    assert_eq!(t.v.word_under_cursor(&t.c).as_deref(), Some("SYNC"));
    t.keys("w");
    assert_eq!(t.v.word_under_cursor(&t.c).as_deref(), Some("TEST"));
    let t = text(&["   "]);
    assert_eq!(t.v.word_under_cursor(&t.c), None);
}

// ---- table cells ----

fn with_table() -> T {
    use crate::{Table, TableCell};
    let mut t = note(&[(BlockKind::Text, "before"), (BlockKind::Text, ""), (BlockKind::Text, "after")]);
    let mut table = Table::empty(2, 2);
    table.rows[0] = vec![TableCell::plain("one two"), TableCell::plain("b")];
    table.rows[1] = vec![TableCell::plain("c"), TableCell::plain("d")];
    t.c.doc.blocks[1].kind = BlockKind::Table(table);
    t.c.ensure_cell_ids();
    t.c.caret_into(1, 0, 0);
    t
}

impl T {
    /// The cursor's cell (row, col) and offset.
    fn cell(&self) -> Option<(usize, usize, usize)> {
        let p = self.v.cursor(&self.c)?;
        self.c.cell_at(p.block).map(|a| (a.row, a.col, p.offset))
    }

    fn cell_text(&self, r: usize, c: usize) -> String {
        self.c.table_at(1).unwrap().rows[r][c].text.text.clone()
    }
}

#[test]
fn vim_in_a_table_cell() {
    let mut t = with_table();
    t.keys("w");
    assert_eq!(t.cell(), Some((0, 0, 4)), "w stays in the cell");
    t.keys("$");
    assert_eq!(t.cell(), Some((0, 0, 6)));
    t.keys("j");
    assert_eq!(t.cell().map(|c| (c.0, c.1)), Some((1, 0)), "j: the row below");
    t.keys("k");
    assert_eq!(t.cell().map(|c| (c.0, c.1)), Some((0, 0)));
    t.keys("k");
    assert_eq!(t.at().0, 0, "k from the first row: out of the table");
    t.keys("j");
    assert_eq!(t.cell().map(|c| (c.0, c.1)), Some((0, 0)), "j into the table: its first row");
    t.keys("jj");
    assert_eq!(t.at().0, 2, "j from the last row: the block after");
    t.c.caret_into(1, 0, 0);
    t.keys("dw");
    assert_eq!(t.cell_text(0, 0), "two");
    t.keys("x");
    assert_eq!(t.cell_text(0, 0), "wo");
    t.keys("u");
    assert_eq!(t.cell_text(0, 0), "two");
    t.keys("Ahi<Esc>");
    assert_eq!(t.cell_text(0, 0), "twohi");
    t.keys("dd");
    assert_eq!(t.cell_text(0, 0), "twohi", "dd: nothing in a cell");
    assert_eq!(t.c.doc.blocks.len(), 3);
    // o: a row below, typing in it.
    t.keys("oxy<Esc>");
    let tb = t.c.table_at(1).unwrap();
    assert_eq!(tb.rows.len(), 3);
    assert_eq!(t.cell_text(1, 0), "xy");
    assert_eq!(t.cell_text(2, 0), "c");
    t.keys("u");
    assert_eq!(t.c.table_at(1).unwrap().rows.len(), 2, "the row and its text: one step");
    t.keys("O");
    assert_eq!(t.c.table_at(1).unwrap().rows.len(), 3);
    assert_eq!(t.cell().map(|c| (c.0, c.1)), Some((0, 0)), "O: a row above");
}

#[test]
fn random_keys_in_a_table_never_break_it() {
    let alphabet: Vec<VimKey> = {
        let mut v: Vec<VimKey> = "hjklwbe0^$dxXiaIAoOcyuvVpPJ~<>ggG.3 é👍ft;".chars().map(VimKey::ch).collect();
        for n in ["escape", "escape", "enter", "backspace", "left", "right", "up", "down"] {
            v.push(VimKey::named(n));
        }
        v.push(VimKey::ctrl('r'));
        v
    };
    let mut seed: u64 = 0x1234_5678_9abc_def1;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..200 {
        let mut t = with_table();
        let mut seen: Vec<VimKey> = vec![];
        for _ in 0..150 {
            let k = alphabet[(rand() % alphabet.len() as u64) as usize].clone();
            seen.push(k.clone());
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| t.key(k)));
            if r.is_err() {
                panic!("after {:?}", seen.iter().map(|k| if k.ch.is_some() && !k.ctrl { k.key.clone() } else { format!("<{}{}>", if k.ctrl { "C-" } else { "" }, k.key) }).collect::<String>());
            }
        }
        t.keys("<Esc><Esc>");
        while t.c.undo() {}
        t.check();
    }
}

#[test]
fn jk_leaves_insert() {
    let mut t = text(&["ab"]);
    t.keys("aXjk");
    assert_eq!(t.v.mode, Mode::Normal);
    assert_eq!(t.texts(), vec!["aXb"]);
    assert_eq!(t.at(), (0, 1), "back onto the X");
    t.keys(".");
    assert_eq!(t.texts(), vec!["aXXb"], "`.` repeats without the j");
    t.keys("u");
    assert_eq!(t.texts(), vec!["aXb"], "one undo step, j and all");
    t.keys("ijjk");
    assert_eq!(t.texts(), vec!["ajXb"], "jj then k: one j stays");
    t.keys("ik<Esc>");
    assert_eq!(t.texts(), vec!["akjXb"], "k alone is typed");
}

/// `jk` counts only within 300 ms: his Neovim's `timeoutlen`.
#[test]
fn jk_soon_leaves_insert() {
    let mut t = text(&["ab"]);
    t.keys("aXj").wait(200).keys("k");
    assert_eq!(t.v.mode, Mode::Normal);
    assert_eq!(t.texts(), vec!["aXb"], "neither letter");
    t.keys(".");
    assert_eq!(t.texts(), vec!["aXXb"], "`.` repeats without the j");
}

#[test]
fn jk_after_a_pause_is_typed() {
    let mut t = text(&["ab"]);
    t.keys("aXj").wait(500).keys("k");
    assert_eq!(t.v.mode, Mode::Insert, "Insert goes on");
    assert_eq!(t.texts(), vec!["aXjkb"]);
    t.keys("<Esc>.");
    assert_eq!(t.texts(), vec!["aXjkXjkb"], "`.` repeats the jk too");
}

#[test]
fn jk_counts_from_the_last_j() {
    let mut t = text(&["ab"]);
    t.keys("aj").wait(1500).keys("j").wait(100).keys("k");
    assert_eq!(t.v.mode, Mode::Normal);
    assert_eq!(t.texts(), vec!["ajb"], "the first j stays");
    // At exactly 300 ms it still counts; just over, it doesn't.
    let mut t = text(&["ab"]);
    t.keys("aj").wait(300).keys("k");
    assert_eq!(t.v.mode, Mode::Normal);
    let mut t = text(&["ab"]);
    t.keys("aj").wait(301).keys("k");
    assert_eq!(t.texts(), vec!["ajkb"]);
}

/// What scrolls, or goes to another note, works in a cell too, and the
/// cursor stays in it here.
#[test]
fn the_views_keys_work_in_a_table_cell() {
    use super::vim::Place;
    let mut t = with_table();
    t.keys("w");
    let at = t.cell();
    for (c, want) in [
        ('d', ViewCmd::HalfPage { down: true }),
        ('u', ViewCmd::HalfPage { down: false }),
        ('o', ViewCmd::History { forward: false }),
        ('i', ViewCmd::History { forward: true }),
    ] {
        let out = t.v.handle_key(&mut t.c, VimKey::ctrl(c));
        assert_eq!((out.view, t.cell()), (Some(want), at), "ctrl-{c}");
    }
    for (c, place) in [('z', Place::Middle), ('t', Place::Top), ('b', Place::Bottom)] {
        t.v.handle_key(&mut t.c, VimKey::ch('z'));
        let out = t.v.handle_key(&mut t.c, VimKey::ch(c));
        assert_eq!((out.view, t.cell()), (Some(ViewCmd::ScrollCursor(place)), at), "z{c}");
    }
    // An operator before them is dropped, and nothing is changed.
    t.v.handle_key(&mut t.c, VimKey::ch('d'));
    t.v.handle_key(&mut t.c, VimKey::ctrl('d'));
    assert_eq!(t.v.badge(), "NORMAL");
    assert_eq!(t.cell_text(0, 0), "one two");
}

/// A search's matches light up in a table's cells too, as in blocks.
#[test]
fn a_search_lights_up_matches_in_cells() {
    let mut t = with_table();
    let cell = match &t.c.doc.blocks[1].kind {
        BlockKind::Table(tb) => tb.rows[0][0].id,
        _ => unreachable!(),
    };
    // From the paragraph above.
    t.c.set_sel(Sel::caret(Pos { block: BlockId(1), offset: 0 }));
    t.v.reset(&mut t.c);
    t.keys("/one");
    let hits = t.v.search_hits(&t.c);
    assert!(hits.contains(&(cell, 0..3)), "{hits:?} {}", t.v.badge());
    t.keys("<CR>");
    assert!(t.v.search_hits(&t.c).contains(&(cell, 0..3)), "after Return too");
}

/// `/`, `?`, `n` and `N` find matches inside table cells too, in the
/// note's order (a table's cells row by row), from a paragraph or a cell
/// (builder-server's finding, 2026-12-22: a table was one empty line).
#[test]
fn n_and_capital_n_go_into_table_cells() {
    // "before" has an o at 3; cell (0,0) "one two" at 0 and 6; "after" none.
    let mut t = with_table();
    t.put(0, 0);
    t.v.reset(&mut t.c);
    t.keys("/o<CR>");
    assert_eq!((t.at(), t.cell()), ((0, 3), None), "/o: the paragraph's first");
    t.keys("n");
    assert_eq!(t.cell(), Some((0, 0, 0)), "n: into the cell");
    t.keys("n");
    assert_eq!(t.cell(), Some((0, 0, 6)), "n: on in the cell");
    t.keys("n");
    assert_eq!((t.at(), t.cell()), ((0, 3), None), "n: round to the top");
    t.keys("N");
    assert_eq!(t.cell(), Some((0, 0, 6)), "N: back into the cell, from its end");
    t.keys("N");
    assert_eq!(t.cell(), Some((0, 0, 0)));
    t.keys("2N");
    assert_eq!(t.cell(), Some((0, 0, 6)), "2N: two back, round the bottom");
    // A count, and ? going backwards.
    let mut t = with_table();
    t.put(0, 0);
    t.v.reset(&mut t.c);
    t.keys("/o<CR>2n");
    assert_eq!(t.cell(), Some((0, 0, 6)), "2n");
    let mut t = with_table();
    t.put(2, 0);
    t.v.reset(&mut t.c);
    t.keys("?two<CR>");
    assert_eq!(t.cell(), Some((0, 0, 4)), "?two from below");
    // From one cell to another: b in cell (0,1), after "before"'s own b.
    let mut t = with_table();
    t.keys("/b<CR>");
    assert_eq!(t.cell(), Some((0, 1, 0)), "/b from cell (0,0)");
    t.keys("n");
    assert_eq!((t.at(), t.cell()), ((0, 0), None), "n: round to before");
}

/// From a block with no text of its own (a divider, a picture, a table's
/// own line), n and N still move: on to the next match, back to the one
/// before.
#[test]
fn n_and_capital_n_move_from_a_block_without_text() {
    let mut t = note(&[(BlockKind::Text, "ab"), (BlockKind::Divider, ""), (BlockKind::Text, "ab")]);
    t.keys("/b<CR>");
    assert_eq!(t.at(), (0, 1));
    t.put(1, 0);
    t.keys("n");
    assert_eq!(t.at(), (2, 1), "n from the divider: the one after");
    t.put(1, 0);
    t.keys("N");
    assert_eq!(t.at(), (0, 1), "N from the divider: the one before");
    // The cursor on the table's own id, not in a cell.
    let mut t = with_table();
    t.put(0, 0);
    t.v.reset(&mut t.c);
    t.keys("/b<CR>");
    t.put(1, 0);
    t.keys("n");
    assert_eq!(t.cell(), Some((0, 1, 0)), "n from the table's line: into its cells");
}

/// `/` typed in a cell is a search of the whole note; one with no match
/// leaves the cursor where it was.
#[test]
fn a_search_typed_in_a_cell_searches_the_note() {
    let mut t = with_table();
    t.c.caret_into(1, 1, 0);
    t.v.reset(&mut t.c);
    t.keys("/two<CR>");
    assert_eq!(t.cell(), Some((0, 0, 4)), "found in another cell, round the top");
    t.keys("/aft<CR>");
    assert_eq!((t.at(), t.cell()), ((2, 0), None), "and out to a paragraph");
    t.keys("/zzz<CR>");
    assert_eq!((t.at(), t.cell()), ((2, 0), None), "no match: it stays");
    assert_eq!(t.texts().len(), 3, "nothing changed");
    assert_eq!(t.cell_text(0, 0), "one two");
}

#[test]
fn brackets_n_ask_for_a_sibling_note() {
    for (keys, want) in [
        ("]n", ViewCmd::Sibling { forward: true, edge: false }),
        ("[n", ViewCmd::Sibling { forward: false, edge: false }),
        ("]N", ViewCmd::Sibling { forward: true, edge: true }),
        ("[N", ViewCmd::Sibling { forward: false, edge: true }),
    ] {
        let mut t = text(&["abc"]);
        let mut last = None;
        for k in VimKey::parse(keys) {
            last = t.v.handle_key(&mut t.c, k).view;
        }
        assert_eq!(last, Some(want), "{keys}");
        assert_eq!(t.texts(), vec!["abc"], "{keys}: the note is untouched");
        assert!(t.v.pending().is_empty(), "{keys}");
    }
    // `]` then another key: nothing happens, nothing stays pending.
    let mut t = text(&["abc"]);
    t.keys("]x");
    assert_eq!(t.texts(), vec!["abc"]);
    assert!(t.v.pending().is_empty());
}

#[test]
fn a_bracket_after_an_operator_is_still_a_text_object() {
    let mut t = text(&["a[bc]d"]);
    t.keys("3ldi]");
    assert_eq!(t.texts(), vec!["a[]d"], "di] deletes inside the brackets");
    let mut t = text(&["a[bc]d"]);
    t.keys("2lda[");
    assert_eq!(t.texts(), vec!["ad"]);
}

/// From a table cell, the note-wide motions go over the whole note, as in
/// Vim (his report on 988): gg, G, a counted G, { } and [[ ]]. Motions
/// inside the cell (w, $, …) still stay in it.
#[test]
fn note_wide_motions_leave_a_table_cell() {
    let mut t = with_table();
    t.keys("G");
    assert_eq!(t.at().0, 2, "G: the note's last block");
    assert_eq!(t.cell(), None);
    let mut t = with_table();
    t.keys("gg");
    assert_eq!(t.at().0, 0, "gg: the note's first block");
    let mut t = with_table();
    t.keys("1G");
    assert_eq!(t.at().0, 0, "1G: line one");
    let mut t = with_table();
    t.keys("}");
    assert_eq!(t.at().0, 2, "}}: the next block");
    let mut t = with_table();
    t.keys("{");
    assert_eq!(t.at().0, 0, "{{: the block before");
    let mut t = with_table();
    t.keys("/aft<CR>");
    assert_eq!(t.at(), (2, 0), "/: searches the note");
    let mut t = with_table();
    t.keys("/bef<CR>");
    assert_eq!(t.at(), (0, 0), "/ wraps to the note's start");
    for k in ['H', 'M', 'L'] {
        let mut t = with_table();
        let out = t.v.handle_key(&mut t.c, VimKey::ch(k));
        assert!(matches!(out.view, Some(ViewCmd::ScreenRow(_))), "{k}: the screen row, from a cell");
    }
    let mut t = with_table();
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('d'));
    assert!(matches!(out.view, Some(ViewCmd::HalfPage { down: true })), "ctrl-d from a cell");
    let mut t = with_table();
    let out = t.v.handle_key(&mut t.c, VimKey::ctrl('f'));
    assert!(matches!(out.view, Some(ViewCmd::Page { down: true })), "ctrl-f from a cell");
    let mut t = with_table();
    t.keys("w");
    assert_eq!(t.cell(), Some((0, 0, 4)), "w still stays in the cell");
    t.keys("dG");
    assert_eq!(t.c.doc.blocks.len(), 3, "an operator still stays in the cell");
}

/// Link follow (link-follow.md): in Normal, Enter with the caret on a link
/// asks the editor to follow it; off a link it moves down as before. gx
/// follows any link, gd note links. Insert and Visual keep their Enter.
#[test]
fn enter_gx_and_gd_follow_the_link_under_the_caret() {
    fn linked() -> T {
        let mut t = text(&["see the plan now", "a written https://example.org here", "next"]);
        t.c.doc.blocks[0].text.update_marks(4..12, |m| m.link = Some(crate::links::parse_wiki("abc").unwrap().0.url()));
        t
    }
    let on = |t: &mut T, block: usize, offset: usize| t.c.set_sel(Sel::caret(Pos { block: t.c.doc.blocks[block].id, offset }));
    let enter = || VimKey::named("enter");
    // On a link's text: follow, the caret stays.
    let mut t = linked();
    on(&mut t, 0, 6);
    let out = t.v.handle_key(&mut t.c, enter());
    assert_eq!(out.view, Some(ViewCmd::FollowLink { notes_only: false }));
    assert_eq!(t.at(), (0, 6));
    // On a web address written out.
    on(&mut t, 1, 15);
    let out = t.v.handle_key(&mut t.c, enter());
    assert_eq!(out.view, Some(ViewCmd::FollowLink { notes_only: false }));
    // Off a link: down, as before.
    on(&mut t, 0, 1);
    let out = t.v.handle_key(&mut t.c, enter());
    assert_eq!(out.view, Some(ViewCmd::Rows { count: 1, down: true }), "Enter off a link moves down");
    // With a count, Enter is a motion even on a link (3↵).
    on(&mut t, 0, 6);
    t.keys("3");
    let out = t.v.handle_key(&mut t.c, enter());
    assert_eq!(out.view, Some(ViewCmd::Rows { count: 3, down: true }), "3↵ moves");
    // gx and gd.
    let mut t = linked();
    on(&mut t, 0, 6);
    t.keys("g");
    let out = t.v.handle_key(&mut t.c, VimKey::ch('x'));
    assert_eq!(out.view, Some(ViewCmd::FollowLink { notes_only: false }), "gx");
    t.keys("g");
    let out = t.v.handle_key(&mut t.c, VimKey::ch('d'));
    assert_eq!(out.view, Some(ViewCmd::FollowLink { notes_only: true }), "gd");
    // Visual: Enter as today (down), no follow.
    let mut t = linked();
    on(&mut t, 0, 6);
    t.keys("v");
    let out = t.v.handle_key(&mut t.c, enter());
    assert_ne!(out.view, Some(ViewCmd::FollowLink { notes_only: false }));
    // Insert: not Vim's (the editor makes the new line).
    let mut t = linked();
    on(&mut t, 0, 6);
    t.keys("i");
    let out = t.v.handle_key(&mut t.c, enter());
    assert!(!out.consumed, "Insert's Enter is the editor's");
    // In a table cell, on a link: follow; off it, Enter moves as before.
    let mut t = with_table();
    let cell = t.c.table_at(1).unwrap().rows[0][1].id;
    t.c.doc.blocks[1].kind = match t.c.doc.blocks[1].kind.clone() {
        BlockKind::Table(mut tb) => {
            tb.rows[0][1].text.update_marks(0..1, |m| m.link = Some("https://example.org".into()));
            BlockKind::Table(tb)
        }
        k => k,
    };
    t.c.set_sel(Sel::caret(Pos { block: cell, offset: 0 }));
    let out = t.v.handle_key(&mut t.c, enter());
    assert_eq!(out.view, Some(ViewCmd::FollowLink { notes_only: false }), "a link in a cell");
}

/// A bullet list, its second item at depth 1 (list_return_tests).
fn nested() -> T {
    let mut t = note(&[(BlockKind::Bullet, "top"), (BlockKind::Bullet, "nested")]);
    t.c.doc.blocks[1].depth = 1;
    t.c.set_sel(Sel::caret(Pos { block: BlockId(2), offset: 0 }));
    t
}

/// Vim's insert mode: Return in a nested item stays at its depth.
#[test]
fn insert_return_in_a_nested_item_stays_at_its_depth() {
    let mut t = nested();
    t.keys("A<CR>");
    let b = &t.c.doc.blocks[2];
    assert_eq!((b.kind.clone(), b.depth, b.text.text.as_str()), (BlockKind::Bullet, 1, ""));
}

/// o and O on a nested item open one at its depth (already so).
#[test]
fn o_and_capital_o_on_a_nested_item_stay_at_its_depth() {
    for (k, at) in [("o", 2), ("O", 1)] {
        let mut t = nested();
        t.keys(k);
        let b = &t.c.doc.blocks[at];
        assert_eq!((b.kind.clone(), b.depth, b.text.text.as_str()), (BlockKind::Bullet, 1, ""), "{k}");
    }
}

/// o and O open a plain paragraph next to a heading, a quote, a callout,
/// a picture or a divider (the owner, on 1029: "it should add an empty
/// block"); a list keeps its kind and depth, a to-do unticked; in code, a
/// new line in the code. The block itself keeps its id; one undo.
#[test]
fn o_and_capital_o_open_what_return_would() {
    let image = BlockKind::Image { src: "a.png".into(), alt: None, width: None };
    let cases = [
        (BlockKind::Heading { level: 2 }, BlockKind::Text),
        (BlockKind::Quote, BlockKind::Text),
        (BlockKind::Callout, BlockKind::Text),
        (image, BlockKind::Text),
        (BlockKind::Divider, BlockKind::Text),
        (BlockKind::Text, BlockKind::Text),
        (BlockKind::Bullet, BlockKind::Bullet),
        (BlockKind::Ordered, BlockKind::Ordered),
        (BlockKind::Todo { done: true }, BlockKind::Todo { done: false }),
    ];
    for (kind, want) in cases {
        for (k, at) in [("o", 2), ("O", 1)] {
            let text = if kind.is_atomic() { "" } else { "words" };
            let mut t = note(&[(BlockKind::Text, "before"), (kind.clone(), text), (BlockKind::Text, "after")]);
            t.c.doc.blocks[1].depth = if matches!(kind, BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. }) { 1 } else { 0 };
            t.c.set_sel(Sel::caret(Pos { block: BlockId(2), offset: 0 }));
            let depth = t.c.doc.blocks[1].depth;
            let before: Vec<_> = t.c.doc.blocks.iter().map(|b| (b.id, b.kind.clone(), b.text.text.clone())).collect();
            t.keys(k);
            let b = &t.c.doc.blocks[at];
            assert_eq!((b.kind.clone(), b.depth, b.text.text.as_str()), (want.clone(), depth, ""), "{k} on {kind:?}");
            assert!(b.id.0 > 3, "{k} on {kind:?}: a fresh id");
            let old = &t.c.doc.blocks[if at == 2 { 1 } else { 2 }];
            assert_eq!((old.id, &old.kind), (BlockId(2), &kind), "{k} on {kind:?}: the block as it was");
            t.keys("<Esc>u");
            let after: Vec<_> = t.c.doc.blocks.iter().map(|b| (b.id, b.kind.clone(), b.text.text.clone())).collect();
            assert_eq!(after, before, "{k} on {kind:?}: one undo");
        }
    }
}


/// o, words typed, Esc: one u takes the opened item away, words and all.
/// Below a parent with nested children, o opens between them, at the
/// parent's depth, as Return at its end does.
#[test]
fn o_is_one_undo_and_opens_before_the_children() {
    let mut t = note(&[(BlockKind::Bullet, "parent"), (BlockKind::Bullet, "child")]);
    t.c.doc.blocks[1].depth = 1;
    t.keys("oxyz<Esc>");
    let b = &t.c.doc.blocks[1];
    assert_eq!((b.kind.clone(), b.depth, b.text.text.as_str()), (BlockKind::Bullet, 0, "xyz"));
    assert_eq!(t.c.doc.blocks[2].id, BlockId(2), "the child after it");
    t.keys("u");
    assert_eq!(t.texts(), ["parent", "child"]);
}
