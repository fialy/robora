//! Settings › Shortcuts (keys-page-and-q.md): every key the app binds,
//! read only. Generated so it can't go stale: the catalog's shortcuts
//! from the keys gpui holds for their actions, Vim's leader from core's
//! table, and the keys that aren't catalog commands (the editor's, the
//! panels', the cards') from one small table each, next to their
//! bindings (`Shown`), which a test checks against what's bound.
//!
//! Keys are drawn as the menu bar draws them: ⌃⌥⇧⌘, then the key. gpui
//! keeps a binding's key as written (the US letter), so letters show as
//! on a US keyboard; the symbol keys loaded with Apple's key equivalents
//! (⌘[ ⌘] ⌘\ ⌘.) show the key the layout moved them to.

use crate::design::color;
use gpui::*;

/// The page's groups, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Notes,
    NoteTree,
    Editor,
    Panels,
    Tabs,
    Search,
    Ai,
    VimLeader,
    VimPanel,
}

pub const GROUPS: [Group; 9] = [Group::Notes, Group::NoteTree, Group::Editor, Group::Panels, Group::Tabs, Group::Search, Group::Ai, Group::VimLeader, Group::VimPanel];

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Notes => "Notes",
            Group::NoteTree => "Note tree",
            Group::Editor => "Editor",
            Group::Panels => "Panels and focus",
            Group::Tabs => "Tabs",
            Group::Search => "Search",
            Group::Ai => "AI",
            Group::VimLeader => "Vim leader",
            Group::VimPanel => "Vim panel keys",
        }
    }

    /// A catalog command's group, by its id.
    fn of(id: &str) -> Group {
        match id.split('.').next().unwrap_or("") {
            "edit" | "editor" | "recording" => Group::Editor,
            "panel" | "focus" | "sidebar" | "pane" => Group::Panels,
            "tab" => Group::Tabs,
            "tree" => Group::NoteTree,
            "search" => Group::Search,
            "ai" | "chat" | "live" | "voice" => Group::Ai,
            _ => Group::Notes,
        }
    }
}

/// A key that isn't a catalog command, as the page shows it: its name,
/// its keys as bound (`"cmd-b"`, `"g g"`), the action's name and the key
/// context it's bound in (`None`: everywhere).
pub struct Shown {
    pub group: Group,
    pub name: &'static str,
    pub keys: &'static [&'static str],
    /// For the test that each key is bound as listed.
    #[cfg_attr(not(test), allow(dead_code))]
    pub action: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub context: Option<&'static str>,
}

/// One line of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub group: Group,
    pub name: String,
    /// As drawn (`⌘K`), one per key bound.
    pub keys: Vec<String>,
    /// As bound (`cmd-k`), for searching by typed names too.
    pub typed: Vec<String>,
    /// More words it's found by ("right panel" for the notes under this one).
    pub also: &'static str,
}

/// The app's own keys bound everywhere that aren't catalog commands.
pub const APP_KEYS: &[Shown] = &[
    Shown { group: Group::Notes, name: "Quit", keys: &["cmd-q"], action: "app_menu::Quit", context: None },
    Shown { group: Group::Notes, name: "Hide the app", keys: &["cmd-h"], action: "app_menu::Hide", context: None },
    Shown { group: Group::Notes, name: "Hide the other apps", keys: &["cmd-alt-h"], action: "app_menu::HideOthers", context: None },
    Shown { group: Group::Notes, name: "Minimize the window", keys: &["cmd-m"], action: "app_menu::Minimize", context: None },
    Shown { group: Group::Ai, name: "Stop the AI (when nothing else takes Escape)", keys: &["escape"], action: "workspace::StopAiOnEscape", context: Some("Workspace") },
    Shown { group: Group::Search, name: "Search settings", keys: &["cmd-f"], action: "settings_overlay::SettingsSearch", context: Some("SettingsOverlay") },
];

/// Words a catalog command is found by besides its name.
const ALSO: &[(&str, &str)] = &[
    ("panel.subtree", "right panel"),
    ("focus.right", "right panel"),
    ("panel.sidebar", "left sidebar"),
    ("focus.sidebar", "left sidebar"),
    ("search.open", "find"),
];

/// A keystroke the menu bar's way: ⌃⌥⇧⌘ then the key. A letter alone
/// (Vim's) stays as typed; with ⌘, ⌥ or ⌃ it's a capital, as in menus.
pub fn mac(k: &Keystroke) -> String {
    let m = &k.modifiers;
    let mut s = String::new();
    for (on, sym) in [(m.control, "\u{2303}"), (m.alt, "\u{2325}"), (m.shift, "\u{21e7}"), (m.platform, "\u{2318}")] {
        if on {
            s.push_str(sym);
        }
    }
    let held = m.control || m.alt || m.platform;
    let key = match k.key.as_str() {
        "enter" => "\u{21a9}".to_string(),
        "escape" => "\u{238b}".to_string(),
        "backspace" => "\u{232b}".to_string(),
        "delete" => "\u{2326}".to_string(),
        "tab" => "\u{21e5}".to_string(),
        "space" => "Space".to_string(),
        "up" => "\u{2191}".to_string(),
        "down" => "\u{2193}".to_string(),
        "left" => "\u{2190}".to_string(),
        "right" => "\u{2192}".to_string(),
        f if f.len() > 1 && f.starts_with('f') && f[1..].chars().all(|c| c.is_ascii_digit()) => f.to_uppercase(),
        one if one.chars().count() == 1 => {
            if held { one.to_uppercase() } else if m.shift && one.chars().all(|c| c.is_ascii_lowercase()) {
                // ⇧g is Vim's G: drawn as the capital alone.
                s = s.replace('\u{21e7}', "");
                one.to_uppercase()
            } else {
                one.to_string()
            }
        }
        other => other.to_string(),
    };
    s + &key
}

/// Keys as written in a table (`"ctrl-w h"`), drawn.
pub fn mac_typed(keys: &'static str) -> String {
    keys.split(' ').filter_map(|k| Keystroke::parse(k).ok()).map(|k| mac(&k)).collect::<Vec<_>>().join(" ")
}

/// Keys as gpui writes them back (`"alt-cmd-0"` for `"cmd-alt-0"`), so
/// a table's and a binding's compare.
pub fn normal(keys: &'static str) -> String {
    keys.split(' ')
        .map(|k| Keystroke::parse(k).map_or_else(|_| k.to_string(), |k| k.unparse(gpui::OperatingSystem::Mac)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A binding's keys as written (`"ctrl-w h"`) and as drawn.
fn typed(b: &gpui::KeyBinding) -> (String, String) {
    let ks = b.keystrokes();
    let typed = ks.iter().map(|k| k.inner().unparse(gpui::OperatingSystem::Mac)).collect::<Vec<_>>().join(" ");
    let drawn = ks.iter().map(|k| mac(k.inner())).collect::<Vec<_>>().join(" ");
    (typed, drawn)
}

/// The first-bound key of `action`, if it has one.
pub fn first_binding(action: &dyn Action, cx: &App) -> Option<gpui::KeyBinding> {
    cx.key_bindings().borrow().bindings_for_action(action).next().cloned()
}

/// The first-bound key of the catalog command `id` (with its number:
/// `tab.go` 1 … 9), if it has one.
pub fn binding_of_command(id: &str, n: Option<i64>, cx: &App) -> Option<gpui::KeyBinding> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap.bindings().find(|b| crate::app::commands::for_action(b.action()).is_some_and(|(i, args)| i == id && args["n"].as_i64() == n)).cloned()
}

/// The key shown beside `action` (a tooltip's, a menu row's): its
/// first-bound one as the menu bar draws it, a sequence's keys a space
/// apart. Read from the bindings, so it's the key that works; `None`
/// when nothing is bound.
pub fn key_of(action: &dyn Action, cx: &App) -> Option<SharedString> {
    first_binding(action, cx).map(|b| typed(&b).1.into())
}

/// `key_of` for the catalog command `id` (with its number: `tab.go`
/// 1 … 9).
pub fn key_of_command(id: &str, n: Option<i64>, cx: &App) -> Option<SharedString> {
    binding_of_command(id, n, cx).map(|b| typed(&b).1.into())
}

/// The catalog command `id`'s first-bound key as written (`cmd-k`),
/// for a sentence that shows how a key is typed.
pub fn typed_key_of_command(id: &str, cx: &App) -> Option<String> {
    binding_of_command(id, None, cx).map(|b| typed(&b).0)
}

/// A catalog command (its id and arguments) with its keys, typed and drawn.
type CatalogKeys = ((&'static str, serde_json::Value), Vec<(String, String)>);

/// Every line of the page, by group, each group in its sources' order.
pub fn rows(cx: &App) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    // The catalog's shortcuts: the keys gpui holds, in the order bound,
    // one line per command (and number: ⌘1 … ⌘9).
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut catalog: Vec<CatalogKeys> = Vec::new();
    for b in keymap.bindings() {
        let Some(found) = crate::app::commands::for_action(b.action()) else { continue };
        let t = typed(b);
        match catalog.iter_mut().find(|(k, _)| *k == found) {
            Some((_, keys)) if !keys.contains(&t) => keys.push(t),
            Some(_) => {}
            None => catalog.push((found, vec![t])),
        }
    }
    for ((id, args), keys) in catalog {
        let title = crate::app::commands::command(id).map_or(id, |c| c.title);
        let name = match (id, args["n"].as_i64()) {
            ("tab.go", Some(9)) => "Go to the last tab".to_string(),
            ("tab.go", Some(n)) => format!("Go to tab {n}"),
            _ => title.to_string(),
        };
        let also = ALSO.iter().find(|(i, _)| *i == id).map_or("", |(_, a)| a);
        let (typed, keys) = keys.into_iter().unzip();
        out.push(Row { group: Group::of(id), name, keys, typed, also });
    }
    for table in [APP_KEYS, crate::editor::SHOWN_KEYS, crate::list_keys::SHOWN_KEYS, crate::app::focus_keys::SHOWN_KEYS] {
        for s in table {
            let keys = s.keys.iter().map(|&k| mac_typed(k)).collect();
            out.push(Row { group: s.group, name: s.name.to_string(), keys, typed: s.keys.iter().map(|k| normal(k)).collect(), also: "" });
        }
    }
    for k in learning_skills_core::editor::vim::LEADER_KEYS {
        let spaced: Vec<String> = k.keys.chars().map(|c| c.to_string()).collect();
        let drawn = format!("\u{2423} {}", spaced.join(" "));
        // The tree's leader keys sit with its other keys.
        let group = match k.does {
            learning_skills_core::editor::vim::LeaderDo::Run { id, .. } if id.starts_with("tree.") => Group::NoteTree,
            _ => Group::VimLeader,
        };
        out.push(Row { group, name: k.title.to_string(), keys: vec![drawn], typed: vec![format!("space {}", spaced.join(" "))], also: "" });
    }
    out.extend(crate::app::tree_moves::shortcut_rows());
    out.extend(crate::editor::link_preview::shortcut_rows());
    out.extend(link_rows());
    // By group, keeping each one's order.
    out.sort_by_key(|r| GROUPS.iter().position(|&g| g == r.group));
    out
}

/// Following a link in a note (link-follow.md): the clicks, and Vim's keys.
fn link_rows() -> Vec<Row> {
    let row = |name: &str, keys: &[&str], typed: &[&str]| Row {
        group: Group::Editor,
        name: name.to_string(),
        keys: keys.iter().map(|k| k.to_string()).collect(),
        typed: typed.iter().map(|k| k.to_string()).collect(),
        also: "link follow open click",
    };
    vec![
        row("Follow a link", &["Click"], &["click"]),
        row("Open a note link in a new tab", &["\u{2318}-click"], &["cmd-click"]),
        row("Open a note link to the right", &["\u{2325}-click"], &["alt-click"]),
        row("Follow the link under the caret (Vim Normal)", &["\u{21a9}", "gx", "gd"], &["enter", "g x", "g d"]),
    ]
}

/// Whether `query` finds `row`: in its name, group, keys as drawn or as
/// typed (`cmd-k`), or its other words; any case.
pub fn matches(row: &Row, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let mut hay = vec![row.name.to_lowercase(), row.group.title().to_lowercase(), row.also.to_string()];
    hay.extend(row.keys.iter().map(|k| k.to_lowercase()));
    hay.extend(row.typed.iter().map(|k| k.to_lowercase()));
    hay.iter().any(|h| h.contains(&q))
}

/// The page's lines for `query`.
pub fn shown(query: &str, cx: &App) -> Vec<Row> {
    rows(cx).into_iter().filter(|r| matches(r, query)).collect()
}

/// The page's groups for `query`, each with its lines; a group with none
/// isn't shown, and nothing found says so.
pub fn groups(query: &str, cx: &App) -> Vec<AnyElement> {
    let rows = shown(query, cx);
    if rows.is_empty() {
        return vec![div()
            .debug_selector(|| "shortcuts-none".into())
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::muted_foreground())
            .child(format!("No shortcut has \u{201C}{}\u{201D}.", query.trim()))
            .into_any_element()];
    }
    GROUPS
        .iter()
        .filter_map(|&g| {
            let mine: Vec<&Row> = rows.iter().filter(|r| r.group == g).collect();
            (!mine.is_empty()).then(|| {
                let id = format!("shortcuts-group-{}", g.title());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .debug_selector(move || id.clone())
                    .child(div().text_size(px(crate::design::shape::ui_text())).child(g.title()))
                    .children(mine.into_iter().map(|r| {
                        let id = format!("shortcut-{}", r.name);
                        div()
                            .flex()
                            .gap(px(12.))
                            .text_size(px(crate::design::shape::ui_small()))
                            .debug_selector(move || id.clone())
                            .child(div().flex_1().min_w_0().text_color(color::muted_foreground()).child(r.name.clone()))
                            .child(div().flex_none().flex().gap(px(6.)).children(r.keys.iter().map(|k| {
                                div()
                                    .px(px(5.))
                                    .rounded(px(crate::design::shape::radius_small()))
                                    .border_1()
                                    .border_color(color::border())
                                    .child(k.clone())
                            })))
                    }))
                    .into_any_element()
            })
        })
        .collect()
}
