//! The Mac drawn one way (docs/design/ios-guide.md; the consistency list
//! of 2026-12-22): rules checked across every file in `src/` that isn't
//! a `_tests.rs` file.

use std::path::{Path, PathBuf};

/// Every `.rs` file under `src/`, not a test file, and its text.
fn sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.to_string_lossy().ends_with("_tests.rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let code = std::fs::read_to_string(&p).unwrap();
            (p, code)
        })
        .collect()
}

fn short(p: &Path) -> String {
    p.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap_or(p).display().to_string()
}

/// 1. A primary button is `color::button_primary`, never `accent` (the hover
/// wash, guide §3's trap): no control filled with `accent()` and lettered
/// in `accent_foreground()`, whatever its flag is called (`primary`,
/// `strong`). `accent()` as a hover stays.
#[test]
fn primary_buttons_are_the_brand_colour() {
    let mut bad = Vec::new();
    for (p, code) in sources() {
        for (n, l) in code.lines().enumerate() {
            if l.contains("bg(color::accent())") && l.contains("accent_foreground()") {
                bad.push(format!("{}:{}", short(&p), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "buttons filled with accent(): {bad:?}");
}

/// The label written after `key` (`"<key>", "<label>"`) in each file
/// that has it.
fn labels_after(key: &str) -> Vec<(String, String)> {
    let pat = format!("\"{key}\", \"");
    let mut out = Vec::new();
    for (p, code) in sources() {
        for (i, _) in code.match_indices(&pat) {
            let rest = &code[i + pat.len()..];
            let label = rest.split('"').next().unwrap_or_default().to_string();
            out.push((short(&p), label));
        }
    }
    out
}

/// 17. A link's rows say the same in the note's menu and in an AI
/// reply's: "Open" and "Copy Link Address" (right-click-menus.md).
#[test]
fn a_links_rows_say_the_same_everywhere() {
    for (key, want) in [("link-open", "Open"), ("link-copy", "Copy Link Address")] {
        let found: Vec<(String, String)> = ["ctx-", "msg-"].iter().flat_map(|m| labels_after(&format!("{m}{key}"))).collect();
        assert!(found.len() >= 2, "{key}: {found:?}");
        assert!(found.iter().all(|(_, l)| l == want), "{key}: {found:?}");
    }
}

/// 13. Every menu's Delete says "Delete" (it asks first, so no "…"),
/// comes after a separator, and is the menu's last row (guide §7).
#[test]
fn delete_is_one_word_last_after_a_separator() {
    let mut bad = Vec::new();
    let mut seen = 0;
    for (p, code) in sources() {
        let mut from = 0;
        while let Some(i) = code[from..].find("MenuItem::new(\"").map(|i| i + from) {
            from = i + 1;
            let rest = &code[i + "MenuItem::new(\"".len()..];
            let key = rest.split('"').next().unwrap_or_default();
            if !key.ends_with("-delete") {
                continue;
            }
            seen += 1;
            let at = format!("{}:{}", short(&p), code[..i].lines().count() + 1);
            let label = rest.split('"').nth(2).unwrap_or_default();
            if label != "Delete" {
                bad.push(format!("{at}: says {label:?}"));
            }
            let before = &code[..i];
            let item = before.rfind("MenuItem::new(").unwrap_or(0);
            let sep = before.rfind("MenuSeparator::new()");
            if !sep.is_some_and(|s| s > item) {
                bad.push(format!("{at}: no separator before it"));
            }
            let end = code[i..].find("\n}\n").map_or(code.len(), |e| e + i);
            if code[i + 1..end].contains("MenuItem::new(") {
                bad.push(format!("{at}: not the last row"));
            }
        }
    }
    assert!(seen >= 6, "the Delete rows: {seen}");
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Each menu row's label and its icon (`None`: none), where the label is
/// written in `MenuItem::new(…, "<label>")`.
fn menu_icons() -> Vec<(String, Option<String>, String)> {
    let mut out = Vec::new();
    for (p, code) in sources() {
        let mut from = 0;
        while let Some(i) = code[from..].find("MenuItem::new(").map(|i| i + from) {
            from = i + 1;
            let args = &code[i + "MenuItem::new(".len()..];
            // The call's arguments, to its own `)`; the label is the last
            // string literal there (the id may be a `("key", n)` pair).
            let (mut depth, mut end) = (1, None);
            for (j, c) in args.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    end = Some(j);
                    break;
                }
            }
            let Some(end) = end else { continue };
            let Some(label) = args[..end].rsplit('"').nth(1) else { continue };
            let rest = &code[i + 1..];
            let rest = &rest[..rest.find("MenuItem::new(").unwrap_or(rest.len()).min(400)];
            let icon = rest.find(".icon(\"").map(|j| rest[j + 7..].split('"').next().unwrap_or_default().to_string());
            out.push((label.to_string(), icon, format!("{}:{}", short(&p), code[..i].lines().count() + 1)));
        }
    }
    out
}

/// 15/16. A label has the same icon in every menu (guide §4: `plus` a new
/// note, `file-plus` New Child).
#[test]
fn a_label_has_one_icon_in_every_menu() {
    // Item 14, decided (coordination, for the owner, 2026-12-23): the
    // picture, recording and table menus have text rows only, so their
    // Delete and Rename go without the trash and pencil the sidebar's have.
    const TEXT_ONLY: &[&str] = &["src/editor/picture_menu.rs", "src/editor/clip_menu.rs", "src/editor/spell.rs", "src/editor/table.rs"];
    let rows = menu_icons();
    for (l, i, at) in &rows {
        if TEXT_ONLY.iter().any(|f| at.starts_with(&format!("{f}:"))) && (l == "Delete" || l == "Rename") {
            assert!(i.is_none(), "{l} at {at}: those menus are text only");
        }
    }
    let rows: Vec<_> = rows.into_iter().filter(|(l, _, at)| !((l == "Delete" || l == "Rename") && TEXT_ONLY.iter().any(|f| at.starts_with(&format!("{f}:"))))).collect();
    let mut by: std::collections::BTreeMap<&str, Vec<(&Option<String>, &str)>> = Default::default();
    for (l, i, at) in &rows {
        by.entry(l.as_str()).or_default().push((i, at.as_str()));
    }
    let mut bad = Vec::new();
    for (l, v) in &by {
        if v.iter().any(|(i, _)| *i != v[0].0) {
            bad.push(format!("{l}: {v:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    for (label, icon) in [("New Note", "plus"), ("New Child", "file-plus"), ("Open to the Right", "columns-2"), ("Open in New Window", "app-window")] {
        let v = by.get(label).unwrap_or_else(|| panic!("{label} is in a menu"));
        assert!(v.iter().all(|(i, _)| i.as_deref() == Some(icon)), "{label}: {v:?}");
    }
}

/// 22/23. A row keeps its words in every state (enabled or not), and a
/// button's tooltip says what its menu row says.
#[test]
fn the_same_row_says_the_same_words() {
    let mut by: std::collections::BTreeMap<String, Vec<(String, String)>> = Default::default();
    for (p, code) in sources() {
        let pat = "MenuItem::new(\"";
        for (i, _) in code.match_indices(pat) {
            let rest = &code[i + pat.len()..];
            let mut parts = rest.splitn(4, '"');
            let (Some(key), Some(sep), Some(label)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if sep.trim() == "," {
                by.entry(key.to_string()).or_default().push((label.to_string(), short(&p)));
            }
        }
    }
    let bad: Vec<_> = by.iter().filter(|(_, v)| v.iter().any(|(l, _)| *l != v[0].0)).collect();
    assert!(bad.is_empty(), "one id, two labels: {bad:#?}");
    let (_, panes) = sources().into_iter().find(|(p, _)| p.ends_with("src/panes.rs")).unwrap();
    let (_, app) = sources().into_iter().find(|(p, _)| p.ends_with("src/app.rs")).unwrap();
    assert!(app.contains("\"Close Pane\"") && panes.contains(".tip(\"Close Pane\""), "the pane's × and the ⋯ menu say Close Pane");
}

/// 8. A menu's tick is the menu's own column, `.checked(…)` (row 25):
/// never a check icon in the icon slot or a "✓" in a label.
#[test]
fn ticks_are_the_menus_own_column() {
    let mut bad = Vec::new();
    for (p, code) in sources() {
        if short(&p).ends_with("design/menu.rs") {
            continue;
        }
        for (n, l) in code.lines().enumerate() {
            // A label ending in a tick ("Align Left  ✓"); status lines
            // ("✓ Kept") and Settings' chosen card aren't menu rows.
            let suffix = (l.contains("✓\")") || l.contains("\\u{2713}\")")) && (l.contains("format!(") || l.contains("MenuItem"));
            if l.contains(".icon(\"check\")") || suffix {
                bad.push(format!("{}:{}", short(&p), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "ticks drawn otherwise: {bad:?}");
}

/// 9. A dialog's title is `shape::dialog_title()` (17, row 24), never a
/// size typed in: no semibold 16, 17 or 18 written as a number. The
/// pack preview's note title (18, a page, not a dialog) is the one
/// exception. Picker and card headers (the move picker, the tab picker,
/// the iPhone card: 14) are headers, not dialog titles, and stay 14 on
/// purpose (row 24: what he has seen since 884 stays).
#[test]
fn dialog_titles_are_one_size() {
    let mut bad = Vec::new();
    for (p, code) in sources() {
        for (n, l) in code.lines().enumerate() {
            let typed = ["16.", "17.", "18."].iter().any(|s| l.contains(&format!("text_size(px({s}))")));
            if typed && l.contains("FontWeight::SEMIBOLD") && !(short(&p).ends_with("packs_view.rs") && l.contains("shown_title")) {
                bad.push(format!("{}:{}", short(&p), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "dialog titles typed in: {bad:?}");
}

/// 10. A card's look (radius, fill, hairline, shadow) is written once, in
/// `dialog::surface()`: no other file draws the dialog shadow itself.
#[test]
fn cards_are_one_look() {
    let mut bad = Vec::new();
    for (p, code) in sources() {
        // The tree's drag ghost is a lifted row, not a card.
        if short(&p).ends_with("design/dialog.rs") || short(&p).ends_with("tree_drag.rs") {
            continue;
        }
        for (n, l) in code.lines().enumerate() {
            if l.contains("shadow::dialog()") {
                bad.push(format!("{}:{}", short(&p), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "cards drawn by hand: {bad:?}");
}

/// 18. Settings' section list (and its tabs, in a narrow window) hovers
/// with the sidebar rows' wash, so a hovered section never looks selected.
#[test]
fn settings_sections_hover_like_the_sidebar() {
    let src = include_str!("settings_overlay.rs");
    let list = &src[src.find("fn section_list").expect("the list")..src.find("fn tabs<").expect("the tabs")];
    let tabs = &src[src.find("fn tabs<").unwrap()..];
    let tabs = &tabs[..tabs.find("\n}\n").unwrap()];
    for (name, f) in [("the list", list), ("the tabs", tabs)] {
        assert!(f.contains(".hover(|d| d.bg(color::sidebar_hover()))"), "{name}: the sidebar's hover");
        assert!(!f.contains(".hover(|d| d.bg(color::muted()))"), "{name}: hover isn't the selected colour");
    }
}

/// 12. The sidebar's headings are one quiet style: "Pinned" draws as the
/// chats' days do (small, medium, muted, 28 high), keeping its fold click.
#[test]
fn the_sidebars_headings_are_one_style() {
    let src = include_str!("sidebar.rs");
    let body = |name: &str| {
        let f = &src[src.find(name).unwrap_or_else(|| panic!("{name}"))..];
        f[..f.find("\n}\n").unwrap()].to_string()
    };
    for name in ["fn section_heading(", "fn group_heading("] {
        let f = body(name);
        for want in ["GROUP_HEADING_H", "shape::ui_small()", "FontWeight::MEDIUM", "color::muted_foreground()"] {
            assert!(f.contains(want), "{name}: {want}");
        }
        assert!(!f.contains("SEMIBOLD"), "{name}: not semibold");
    }
    assert!(body("fn section_heading(").contains("toggle_section"), "Pinned still folds");
}

/// 11. One toast look: the note's notice and the packs toast are
/// `design::toast`, and the mic's pill stands on the same ground.
#[test]
fn every_toast_is_one_look() {
    for (name, src, call) in [
        ("editor/mod.rs", include_str!("editor/mod.rs"), "crate::design::toast(div().id(\"notice\")"),
        ("packs_download.rs", include_str!("packs_download.rs"), "crate::design::toast(div().id(\"packs-toast\")"),
        ("voice_commands.rs", include_str!("voice_commands.rs"), "crate::design::toast_ground(div().id(\"mic-pill\")"),
    ] {
        assert!(src.contains(call), "{name}: {call}");
    }
    let packs = include_str!("packs_download.rs");
    assert!(!packs.contains(".shadow(crate::design::shadow::"), "no toast lifts on a shadow");
}

/// 6. The slash menu and the `[[` popup are drawn as every menu is: the
/// menu's card (`menu::ground`) and rows (`menu::row_look`), no border.
#[test]
fn the_editors_own_lists_look_like_menus() {
    for (name, src, f) in [("editor/slash.rs", include_str!("editor/slash.rs"), "pub fn popover("), ("editor/wikilink.rs", include_str!("editor/wikilink.rs"), "fn wiki_popup(")] {
        let body = &src[src.find(f).unwrap_or_else(|| panic!("{f}"))..];
        let body = &body[..body.find("\n    }\n").or_else(|| body.find("\n}\n")).unwrap()];
        assert!(body.contains("crate::design::menu::ground("), "{name}: the menu's card");
        assert!(body.contains("crate::design::menu::row_look("), "{name}: the menu's rows");
        assert!(!body.contains(".border_1()") && !body.contains("rounded(px(8.))"), "{name}: a look of its own");
    }
    assert!(include_str!("design/menu.rs").contains("base: ground(div()"), "Popover is built on the same card");
}

/// 19. Icon buttons come in two sizes: a toolbar's (`icon_tool`) and a
/// row's own (`icon_inline`), and either can be hit over at least 28pt.
#[test]
fn icon_buttons_are_two_sizes() {
    use crate::design::button::{HIT, INLINE, TOOL};
    assert!(TOOL >= HIT && HIT >= 28. && INLINE < HIT);
    for (name, src, call) in [
        ("app.rs", include_str!("app.rs"), "crate::design::button::icon_tool(id, icon_name"),
        ("ai_panel_header.rs", include_str!("ai_panel_header.rs"), "crate::design::button::icon_tool(id, name"),
        ("app.rs", include_str!("app.rs"), "crate::design::button::icon_inline((\"tab-close\", i)"),
        ("ask_about.rs", include_str!("ask_about.rs"), "crate::design::button::icon_inline((\"agent-about-remove\", i)"),
        ("file_chips.rs", include_str!("file_chips.rs"), "crate::design::button::icon_inline((\"agent-file-remove\", n)"),
        ("agent_panel.rs", include_str!("agent_panel.rs"), "crate::design::button::icon_inline(id, if copied"),
        ("editor/render.rs", include_str!("editor/render.rs"), "crate::design::button::icon_inline((\"code-copy\""),
    ] {
        assert!(src.contains(call), "{name}: {call}");
    }
}

/// 20. One focus ring: every framed text field (Settings' fields, the
/// pickers' filters, Find Packs, Alt Text, the sign-in email) shows
/// `text_field::ring` while it has the keys, and nothing draws its own.
#[test]
fn every_framed_field_has_the_one_ring() {
    for (name, src) in [
        ("settings_overlay.rs", include_str!("settings_overlay.rs")),
        ("move_picker.rs", include_str!("move_picker.rs")),
        ("tab_picker.rs", include_str!("tab_picker.rs")),
        ("packs_view.rs", include_str!("packs_view.rs")),
        ("editor/alt_text.rs", include_str!("editor/alt_text.rs")),
        ("packs_ui.rs", include_str!("packs_ui.rs")),
    ] {
        assert!(src.contains("crate::design::text_field::ring("), "{name}: the one ring");
        assert!(!src.contains(".border_2().border_color(color::brand())"), "{name}: a ring of its own");
    }
    assert!(!include_str!("design/mod.rs").contains(&format!("fn focus_{}()", "ring")), "no second ring colour");
}

/// A tooltip goes on one way, `tooltip::Tipped` (`.tip(…)`): its wait,
/// its key read from the bindings, and the name VoiceOver speaks all
/// come with it. Nothing else calls gpui's `.tooltip(`.
#[test]
fn every_tooltip_goes_on_through_the_helper() {
    let mut bad = Vec::new();
    for (p, code) in sources() {
        if p.ends_with("src/design/tooltip.rs") {
            continue;
        }
        for (n, l) in code.lines().enumerate() {
            if l.contains(concat!(".tool", "tip(")) {
                bad.push(format!("{}:{}", short(&p), n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "{} tooltips put on by hand: {bad:#?}", bad.len());
}

/// No pop-up menu row, format bar item or sidebar label types its key
/// by hand: each reads it (`shortcuts::key_of`).
#[test]
fn no_menu_row_types_its_key() {
    let cmd = concat!("\\u{", "2318}");
    let mut bad = Vec::new();
    for (p, code) in sources() {
        let name = short(&p);
        if !["src/tab_menu.rs", "src/editor/spell.rs", "src/design/text_field.rs", "src/editor/format_bar.rs", "src/sidebar.rs"].iter().any(|f| name.ends_with(f)) {
            continue;
        }
        for (n, l) in code.lines().enumerate() {
            if l.contains(cmd) {
                bad.push(format!("{name}:{}", n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "keys typed by hand: {bad:#?}");
}

/// The strings of `code` outside comments, each with the line it starts
/// on, as written in the source (escapes not read). An inline test
/// module at the file's end isn't read.
fn strings(code: &str) -> Vec<(usize, String)> {
    let code = code.split("\n#[cfg(test)]\nmod tests {").next().unwrap_or(code);
    let c: Vec<char> = code.chars().collect();
    let (mut out, mut i, mut line) = (Vec::new(), 0, 1);
    while i < c.len() {
        let two = (c[i], c.get(i + 1).copied());
        match two {
            ('\n', _) => line += 1,
            ('/', Some('/')) => {
                while i + 1 < c.len() && c[i + 1] != '\n' {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                    i += 1;
                    line += usize::from(c[i] == '\n');
                }
            }
            // A character: '"', '\'' or '\\' (a lifetime has no end quote).
            ('\'', Some('\\')) => i += 3,
            ('\'', Some(_)) if c.get(i + 2) == Some(&'\'') => i += 2,
            ('r', Some('"' | '#')) if i == 0 || !(c[i - 1].is_alphanumeric() || c[i - 1] == '_') => {
                let hashes = c[i + 1..].iter().take_while(|&&h| h == '#').count();
                if c.get(i + 1 + hashes) == Some(&'"') {
                    let (start, from) = (line, i + 2 + hashes);
                    let end: Vec<char> = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                    i = from;
                    while i < c.len() && !c[i..].starts_with(&end) {
                        line += usize::from(c[i] == '\n');
                        i += 1;
                    }
                    out.push((start, c[from..i.min(c.len())].iter().collect()));
                    i += hashes;
                }
            }
            ('"', _) => {
                let (start, from) = (line, i + 1);
                i = from;
                while i < c.len() && c[i] != '"' {
                    i += usize::from(c[i] == '\\');
                    line += usize::from(c.get(i) == Some(&'\n'));
                    i += 1;
                }
                out.push((start, c[from..i.min(c.len())].iter().collect()));
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// A sentence that names a key reads it from the bindings
/// (`shortcuts::key_of`), so it names the key that works: no string
/// outside a test has ⌘ ⌥ ⌃ or ⇧ typed in it. But the drawing code
/// itself, and the link preview's Vim row (its keys are Vim's own).
#[test]
fn no_sentence_types_a_key() {
    let typed: Vec<String> = ["2318", "2325", "2303", "21e7"].iter().flat_map(|hex| [char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap().to_string(), format!("\\u{{{hex}}}")]).collect();
    // The scanner reads strings and nothing else.
    let read = strings("let a = \"one\"; // \"not\"\nlet b = '\"'; /* \"nor\" */ let c = r#\"two \"2\"\"#;\nlet d: &'static str = \"three \\\" 3\";\n#[cfg(test)]\nmod tests {\n\"four\"\n}");
    assert_eq!(read, [(1, "one".to_string()), (2, "two \"2\"".to_string()), (3, "three \\\" 3".to_string())]);
    let mut bad = Vec::new();
    for (p, code) in sources() {
        let name = short(&p);
        if name.ends_with("src/shortcuts.rs") {
            continue;
        }
        for (line, s) in strings(&code) {
            let lower = s.to_lowercase();
            if typed.iter().any(|t| lower.contains(t)) && !(name.ends_with("src/editor/link_preview.rs") && code.lines().nth(line - 1).is_some_and(|l| l.contains("(Vim Normal)"))) {
                bad.push(format!("{name}:{line}: {}", s.chars().take(60).collect::<String>()));
            }
        }
    }
    assert!(bad.is_empty(), "{} keys typed by hand: {bad:#?}", bad.len());
}

/// The note's list is scrolled only through `Editor::scroll_list_by`:
/// GPUI's `ListState::scroll_by` panics ("cannot seek backward") from
/// the room a jump leaves above its target. The frame-log's bench is
/// left (it scrolls from the top of a note it has just opened).
#[test]
fn the_notes_list_scrolls_through_one_helper() {
    let raw = concat!("list.scroll", "_by(");
    let mut bad = Vec::new();
    let mut helper = 0;
    for (p, code) in sources() {
        let name = short(&p);
        if name.ends_with("src/frame_log.rs") {
            continue;
        }
        let mut inside = false;
        for (n, l) in code.lines().enumerate() {
            if name.ends_with("src/editor/mod.rs") && l.contains("fn scroll_list_by(") {
                (inside, helper) = (true, helper + 1);
            } else if inside && l == "    }" {
                inside = false;
            }
            if l.contains(raw) && !inside && !l.trim_start().starts_with("//") {
                bad.push(format!("{name}:{}", n + 1));
            }
        }
    }
    assert_eq!(helper, 1, "the helper is in src/editor/mod.rs");
    assert!(bad.is_empty(), "scrolled past `scroll_list_by`: {bad:#?}");
}
