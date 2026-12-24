//! Study sessions: the sidebar's Study tab. At the top, "Start session" or
//! the running/paused session's card (clock, Pause/Resume, End); below, the
//! earlier sessions (started in the app or imported from the Zettel
//! plugin), each expandable to show the notes and files visited during it.
//! A `note`-kind item click opens the corresponding doc by slug via the
//! library. Rows are the sidebar's (`sidebar::ROW_H`, inset, icon column).

use crate::app::Workspace;
use crate::design::{Pointer, color, icon};
use crate::design::menu::{MenuItem, MenuSeparator, Popover};
use crate::design::tooltip::Tipped;
use crate::sidebar::{
    CHAT_BUTTONS_W, ICON_BOX, ICON_GAP, INDENT_UNIT, ROW_GAP, ROW_GROUP, ROW_H, ROW_ICON, ROW_PAD,
    ROW_R, RowKey, SB_X, TAB_H, TAB_ICON, TAB_R, TEXT,
};
use learning_skills_core::DocId;
use std::collections::HashSet;
use gpui::prelude::FluentBuilder;
use gpui::*;

pub use learning_skills_store::study::{StudyItem, StudyLog, StudySession};

/// The session running or paused now. Its clock is always worked out
/// from these times (`elapsed`), never counted up.
#[derive(Clone, Debug)]
pub struct ActiveSession {
    pub id: i64,
    pub name: String,
    /// Unix seconds.
    pub started: i64,
    /// Time spent in earlier pauses, in milliseconds.
    pub paused_ms: i64,
    /// When the current pause began (Unix seconds); `None` while running.
    pub paused_at: Option<i64>,
    /// Docs opened during the session (each recorded once).
    pub visited: HashSet<DocId>,
}

impl ActiveSession {
    /// Seconds studied at `now`: since the start, less every pause
    /// (the current one up to `now`).
    pub fn elapsed(&self, now: i64) -> i64 {
        let pause_now = self.paused_at.map_or(0, |p| (now - p).max(0));
        (now - self.started - self.paused_ms / 1000 - pause_now).max(0)
    }
}

/// Digits of equal width, so a ticking clock doesn't jitter.
pub fn tabular_digits() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// A clock: `H:MM:SS` from one hour up, `MM:SS` below.
pub fn fmt_clock(secs: i64) -> String {
    let secs = secs.max(0);
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// The Study tab with no sessions: what it is, then what to do.
pub(crate) fn no_sessions(cx: &App) -> [SharedString; 2] {
    let hint = crate::shortcuts::key_of_command("study.session", None, cx).map(|key| format!("{key} starts one."));
    ["No study sessions yet.".into(), hint.unwrap_or_default().into()]
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "No study sessions yet" only when there are none at all: not under a
/// session that's running.
fn shows_no_sessions(no_earlier: bool, running: bool) -> bool {
    no_earlier && !running
}

/// A new session's name: "Study · Dec 18, 14:05" (local time), the one
/// every device gives it (the store's, which the engine uses too).
pub fn session_name(now: i64) -> String {
    learning_skills_store::study::session_name(now)
}

/// How long an ended session was studied: its span less its pauses.
pub fn session_duration(s: &StudySession) -> Option<i64> {
    s.ended
        .map(|end| (end - s.started - s.paused_ms / 1000).max(0))
}

/// The Study tab's body: "Start session" or the current session's card,
/// then the earlier sessions, the expanded one followed by its items. Not
/// virtualized: there are tens of sessions, not thousands.
pub fn sidebar_list(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let active_id = ws.sh(cx).active_session.as_ref().map(|a| a.id);
    let top = match &ws.sh(cx).active_session {
        Some(a) => session_card(ws, a, cx),
        None => crate::sidebar::action_row("study-start", "play", "Start session")
            .debug_selector(|| "study-start".into())
            .mb(px(4.))
            .on_click(cx.listener(|ws, _, window, cx| ws.start_session_to_name(window, cx)))
            .into_any_element(),
    };
    // The scroll handle needs `cx` to itself: the sessions are borrowed
    // from `Shared` after it.
    let no_earlier = ws.sh(cx).study.sessions.iter().all(|s| Some(s.id) == active_id);
    let body = if no_earlier {
        if shows_no_sessions(no_earlier, ws.sh(cx).active_session.is_some()) {
            crate::sidebar::placeholder(no_sessions(cx))
        } else {
            div().into_any_element()
        }
    } else {
        let scroll = window
            .use_keyed_state("study-scroll-handle", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let earlier: Vec<&StudySession> = ws
            .sh(cx)
            .study
            .sessions
            .iter()
            .filter(|s| Some(s.id) != active_id)
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        for s in earlier {
            let expanded = ws.expanded_session == Some(s.id);
            rows.push(session_row(ws, s, expanded, cx));
            if expanded {
                let items = ws.sh(cx).study.items.get(&s.id).map(Vec::as_slice).unwrap_or(&[]);
                if items.is_empty() {
                    rows.push(muted_row("No items", 1));
                }
                let lib = ws.lib(cx);
                let title_of = |slug: &str| lib.id_for_slug(slug).and_then(|id| lib.get(id)).map(|d| d.title.text.clone());
                let shown = shown_items(items, &title_of);
                rows.extend(shown.into_iter().map(|(it, look, label)| item_row(it, look, label, cx)));
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("study-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(div().flex().flex_col().px(px(SB_X)).pb(px(8.)).children(rows)),
            )
            .child(crate::design::scroll::bar("study-bar", scroll.clone()))
            .into_any_element()
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(top)
        .child(body)
        .into_any_element()
}

/// The running or paused session: status dot + name, the clock, Pause /
/// Resume and End, and how many notes it has visited.
fn session_card(ws: &Workspace, a: &ActiveSession, cx: &Context<Workspace>) -> AnyElement {
    let running = a.paused_at.is_none();
    let visited = a.visited.len();
    div()
        .flex_none()
        .mx(px(SB_X))
        .mb(px(8.))
        .p(px(12.))
        .rounded(px(ROW_R))
        .bg(color::sidebar_selected())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(TEXT))
                .text_color(color::sidebar_text_on())
                .child(div().flex_none().size(px(6.)).rounded_full().bg(status_color(running)))
                // Being named (just started, or renamed): the field in its place.
                .child(if ws.session_renaming == Some(a.id) {
                    div().flex_1().min_w_0().flex().child(crate::sidebar::rename_input(ws, cx)).into_any_element()
                } else {
                    title(a.name.clone()).into_any_element()
                }),
        )
        .child(
            div()
                .text_size(px(24.))
                .line_height(px(30.))
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular_digits())
                .text_color(color::sidebar_text_on())
                .child(fmt_clock(a.elapsed(crate::persistence::now()))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    card_button("study-pause", if running { "pause" } else { "play" }, if running {
                        "Pause"
                    } else {
                        "Resume"
                    })
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        if running {
                            ws.pause_session(cx)
                        } else {
                            ws.resume_session(cx)
                        }
                    })),
                )
                .child(
                    card_button("study-end", "square", "End")
                        .on_click(cx.listener(|ws, _, _, cx| ws.end_session(cx))),
                ),
        )
        .child(
            div()
                .text_size(px(crate::design::shape::ui_small()))
                .text_color(color::muted_foreground())
                .child(if visited == 1 {
                    "1 note visited".to_string()
                } else {
                    format!("{visited} notes visited")
                }),
        )
        .into_any_element()
}

/// Running: green; paused: amber.
pub fn status_color(running: bool) -> Hsla {
    if running { color::study_running() } else { color::warning() }
}

/// A card button, as the switcher's selected one: 28pt, radius 8, icon +
/// label, the hover wash.
fn card_button(id: &'static str, icon_name: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(TAB_H))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(TAB_R))
        .text_size(px(TEXT))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color::sidebar_text_on())
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .child(icon(icon_name, TAB_ICON, color::sidebar_text()))
        .child(label)
}

/// A sidebar row's shell: `ROW_H`, radius `ROW_R`, indented `depth` levels,
/// 13pt text centred on the row.
fn row_base(id: impl Into<ElementId>, depth: usize) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(ROW_H))
        .mb(px(ROW_GAP))
        .pl(px(ROW_PAD + depth as f32 * INDENT_UNIT))
        .pr(px(8.))
        .flex()
        .items_center()
        .rounded(px(ROW_R))
        .text_size(px(TEXT))
        .line_height(px(ROW_H))
}

/// The 20pt icon column, then the 9pt gap the title starts after.
fn icon_column(name: &'static str) -> Div {
    div()
        .size(px(ICON_BOX))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .mr(px(ICON_GAP))
        .child(icon(name, ROW_ICON, color::sidebar_text()))
}

fn title(text: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text)
}

/// One muted line inside the list (an expanded session with no items).
fn muted_row(text: &'static str, depth: usize) -> AnyElement {
    div()
        .flex_none()
        .h(px(ROW_H))
        .mb(px(ROW_GAP))
        .pl(px(ROW_PAD + depth as f32 * INDENT_UNIT + ICON_BOX + ICON_GAP))
        .flex()
        .items_center()
        .text_size(px(TEXT))
        .text_color(color::muted_foreground())
        .child(text)
        .into_any_element()
}

/// An earlier session: chevron (right = folded, down = open), its name, and
/// how long it was studied on the right; its date in a tooltip. On hover,
/// ⋯ (Rename, Delete) takes the duration's place.
fn session_row(
    ws: &Workspace,
    s: &StudySession,
    expanded: bool,
    cx: &Context<Workspace>,
) -> AnyElement {
    let id = s.id;
    let key = RowKey::Session(id);
    let menu_open = ws.row_menu.is_some_and(|m| m.row == key);
    let hovered = ws.sidebar_hovered == Some(key);
    let renaming = ws.session_renaming == Some(id);
    let mut name = if s.name.is_empty() {
        "Untitled".to_string()
    } else {
        s.name.clone()
    };
    // Synced from another device: say which (and if it's running there).
    if let Some(owner) = ws.sh(cx).study.owners.get(&id) {
        if s.ended.is_none() {
            name.push_str(&format!(" \u{00B7} running on {owner}"));
        } else {
            name.push_str(&format!(" \u{00B7} {owner}"));
        }
    }
    let title_slot = if renaming {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .child(crate::sidebar::rename_input(ws, cx))
            .into_any_element()
    } else {
        title(name)
            .mr(px(if menu_open || hovered { CHAT_BUTTONS_W } else { 0. }))
            .into_any_element()
    };
    let duration = session_duration(s).map(fmt_duration);
    // Another device's session is read-only here: no menu to open.
    let has_menu = !ws.sh(cx).study.owners.contains_key(&id);
    row_base(("study-session", id as usize), 0)
        .debug_selector(move || format!("study-session-{id}"))
        // A right press or a Control-click: its menu, at the pointer.
        .when(has_menu, |d| crate::context_menu::on_row(d, key, cx))
        .group(ROW_GROUP)
        .relative()
        .text_color(color::sidebar_text())
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .tip_keeping_name(fmt_date(s.started), None)
        .child(icon_column(if expanded { "chevron-down" } else { "chevron-right" }))
        .child(title_slot)
        .when(!renaming && !(menu_open || hovered), |d| {
            d.children(duration.map(|t| {
                div()
                    .flex_none()
                    .ml(px(8.))
                    .text_size(px(crate::design::shape::ui_small()))
                    .text_color(color::muted_foreground())
                    .child(t)
            }))
        })
        .when(!renaming, |d| {
            d.child(crate::sidebar::hover_buttons(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .child(crate::sidebar::more_button(ws, key, menu_open, cx)),
                menu_open || hovered,
                ("session-buttons", id as usize),
            ))
        })
        .on_hover(cx.listener(move |ws, on: &bool, _, cx| {
            let next = if *on {
                Some(key)
            } else if ws.sidebar_hovered == Some(key) {
                None
            } else {
                return;
            };
            if ws.sidebar_hovered != next {
                ws.sidebar_hovered = next;
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
            if renaming {
                return;
            }
            if ws.renaming.is_some() || ws.chat_renaming.is_some() || ws.session_renaming.is_some() {
                ws.commit_rename(window, cx);
            }
            ws.row_menu = None;
            // A double-click renames it, and leaves it folded or open as
            // it was before the first click.
            if ev.click_count() == 2 {
                ws.toggle_session_expanded(id);
                ws.start_session_rename(id, window, cx);
                return;
            }
            ws.toggle_session_expanded(id);
            cx.notify();
        }))
        .into_any_element()
}

/// A session's menu: Rename, Delete (which asks first).
pub(crate) fn session_menu(id: i64, cx: &mut Context<Workspace>) -> Popover {
    Popover::new(("session-menu-pop", id as usize))
        .child(
            MenuItem::new("session-menu-rename", "Rename")
                .icon("pencil")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    crate::sidebar::close_row_menu(ws, window, cx);
                    ws.start_session_rename(id, window, cx);
                })),
        )
        .child(MenuSeparator::new())
        .child(
            MenuItem::new("session-menu-delete", "Delete")
                .icon("trash")
                .destructive(true)
                .on_click(cx.listener(move |ws, _, window, cx| {
                    crate::sidebar::close_row_menu(ws, window, cx);
                    ws.delete_session(id, window, cx);
                })),
        )
}

/// How an item in a session looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemLook {
    /// A note that's still there: it opens.
    Note,
    /// Anything else (a file): listed, muted, no action.
    Other,
}

fn item_look(kind: &str) -> ItemLook {
    if kind == "note" { ItemLook::Note } else { ItemLook::Other }
}

/// The items a session lists, with their words (the owner on 1019): a
/// note deleted since isn't listed (it is again once restored; the
/// session's time and counts stay as recorded), and a note's row never
/// shows its slug: its title when visited, else its title now, else
/// "Untitled". `title_of(slug)`: the note's title now, `None` if it's gone.
fn shown_items<'a>(items: &'a [StudyItem], title_of: &dyn Fn(&str) -> Option<String>) -> Vec<(&'a StudyItem, ItemLook, String)> {
    items
        .iter()
        .filter_map(|it| {
            let look = item_look(&it.kind);
            let label = if look == ItemLook::Note {
                let now = title_of(&it.key)?;
                let then = it.label.clone().filter(|l| !l.trim().is_empty() && l.trim() != it.key);
                then.or_else(|| Some(now).filter(|t| !t.trim().is_empty())).unwrap_or_else(|| "Untitled".into())
            } else {
                it.label.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| it.key.clone())
            };
            Some((it, look, label))
        })
        .collect()
}

/// An item visited in a session, one level in. A note opens its doc;
/// other items (files) are listed, muted, with no action.
fn item_row(it: &StudyItem, look: ItemLook, label: String, cx: &Context<Workspace>) -> AnyElement {
    let label = strip_title_prefix(&label);
    let slug = it.key.clone();
    row_base(("study-item", hash_id(&it.kind, &it.key)), 1)
        .text_color(if look == ItemLook::Note {
            color::sidebar_text()
        } else {
            color::muted_foreground()
        })
        .child(icon_column(if it.kind == "note" { "file-text" } else { "file" }))
        .child(title(label))
        .when(look == ItemLook::Note, |d| {
            d.cursor_control()
                .hover(|d| d.bg(color::sidebar_hover()).text_color(color::sidebar_text_on()))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    if let Some(id) = ws.lib(cx).id_for_slug(&slug) {
                        ws.open(id, window, cx);
                    }
                }))
        })
        .into_any_element()
}

/// A session's day, for its tooltip: in local time, as its name is
/// ("Dec 21, 2026").
pub(crate) fn fmt_date(secs: i64) -> String {
    fmt_day(secs, crate::sidebar::utc_offset(secs))
}

/// `secs`'s day at `offset` seconds from UTC: "Dec 21, 2026".
fn fmt_day(secs: i64, offset: i64) -> String {
    let (y, m, d) = days_to_ymd((secs + offset).div_euclid(86_400));
    format!("{} {d}, {y}", MONTHS[(m - 1) as usize])
}

/// "1h 05m" from one hour up, "5m" below.
pub(crate) fn fmt_duration(secs: i64) -> String {
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

/// Civil days-from-epoch → (year, month, day). Howard Hinnant's algorithm.
pub(crate) fn days_to_ymd(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y } as i32;
    (y, m, d)
}

/// Deterministic element-id hash so each item row has a stable id.
fn hash_id(kind: &str, key: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    kind.hash(&mut h);
    key.hash(&mut h);
    (h.finish() & 0x7fff_ffff_ffff_ffff) as usize
}

/// Labels captured from note bodies begin with `#` / `##`; strip those so
/// the row reads as plain text.
fn strip_title_prefix(s: &str) -> String {
    s.trim_start_matches('#').trim_start().to_string()
}

#[cfg(test)]
mod tests {
    use super::{ActiveSession, ItemLook, StudyItem, StudySession, fmt_clock, fmt_day, fmt_duration, item_look, session_duration, shown_items, shows_no_sessions};

    fn item(kind: &str, key: &str, label: Option<&str>) -> StudyItem {
        StudyItem { ts: 0, kind: kind.into(), key: key.into(), label: label.map(Into::into) }
    }

    /// The owner on 1019: a deleted note was listed by its raw slug. A
    /// deleted note isn't listed at all (back when it's restored), and no
    /// note row ever shows a slug: its recorded title, else its title now.
    #[test]
    fn a_deleted_note_isnt_listed_and_no_row_shows_a_slug() {
        let gone = "bab67628-7a22-48a1-842e-5d1c0a9e7f10";
        let kept = "0f3c2b1a-1111-4222-8333-944455556666";
        let untitled = "7e7e7e7e-2222-4333-8444-955566667777";
        let items = vec![
            item("note", gone, None),
            item("note", gone, Some("Waves")),
            item("note", kept, Some("Optics")),
            item("note", kept, None),
            item("note", untitled, None),
            item("note", kept, Some(kept)),
            // A real title that only contains a short old slug stays.
            item("note", "1a", Some("Lesson 1a review")),
            item("file", "/Users/x/paper.pdf", None),
        ];
        let title_of = |slug: &str| match slug {
            s if s == kept => Some("Optics now".to_string()),
            s if s == untitled => Some(String::new()),
            "1a" => Some("Lesson 1a".to_string()),
            _ => None,
        };
        let shown: Vec<(ItemLook, String)> = shown_items(&items, &title_of).into_iter().map(|(_, look, l)| (look, l)).collect();
        assert_eq!(
            shown,
            [
                (ItemLook::Note, "Optics".to_string()),
                (ItemLook::Note, "Optics now".to_string()),
                (ItemLook::Note, "Untitled".to_string()),
                (ItemLook::Note, "Optics now".to_string()),
                (ItemLook::Note, "Lesson 1a review".to_string()),
                (ItemLook::Other, "/Users/x/paper.pdf".to_string()),
            ]
        );
        assert!(shown.iter().all(|(_, l)| !l.contains(gone) && !l.contains(kept) && !l.contains(untitled)), "a slug shown: {shown:?}");
        // Restored: listed again.
        let back = |slug: &str| (slug == gone).then(|| "Waves".to_string()).or_else(|| title_of(slug));
        assert_eq!(shown_items(&items, &back).len(), 8);
    }

    #[test]
    fn a_sessions_day_is_local_time_across_midnight() {
        // 2026-12-20 23:30 UTC.
        let t = 1_797_809_400;
        assert_eq!(fmt_day(t, 0), "Dec 20, 2026");
        assert_eq!(fmt_day(t, 3600), "Dec 21, 2026", "an hour east of UTC it's already the 21st");
        assert_eq!(fmt_day(t + 3600, -7200), "Dec 20, 2026", "00:30 UTC on the 21st, two hours west");
        assert_eq!(fmt_day(t + 3600, 0), "Dec 21, 2026");
    }

    #[test]
    fn only_a_note_opens() {
        assert_eq!(item_look("note"), ItemLook::Note);
        assert_eq!(item_look("file"), ItemLook::Other);
    }

    #[test]
    fn no_sessions_is_said_only_when_none_is_running_either() {
        assert!(shows_no_sessions(true, false));
        assert!(!shows_no_sessions(true, true), "the first session is running");
        assert!(!shows_no_sessions(false, false));
    }

    /// Its key is the one bound to the study session, read from the keymap.
    #[gpui::test]
    fn the_empty_study_tab_says_what_to_do(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys(crate::app::workspace_keys(cx));
            let key = crate::shortcuts::key_of_command("study.session", None, cx).expect("the study session has a key");
            assert_eq!(super::no_sessions(cx).map(|s| s.to_string()), ["No study sessions yet.".to_string(), format!("{key} starts one.")]);
            assert_eq!(key, crate::shortcuts::mac_typed("cmd-shift-s"), "today's key");
            cx.clear_key_bindings();
            cx.bind_keys([gpui::KeyBinding::new("cmd-shift-y", crate::app::ToggleStudySession, Some("Workspace"))]);
            assert_eq!(super::no_sessions(cx)[1].to_string(), format!("{} starts one.", crate::shortcuts::mac_typed("cmd-shift-y")), "bound again: the new key");
        });
    }

    fn active(started: i64, paused_ms: i64, paused_at: Option<i64>) -> ActiveSession {
        ActiveSession { id: 1, name: String::new(), started, paused_ms, paused_at, visited: Default::default() }
    }

    #[test]
    fn elapsed_leaves_out_pauses() {
        assert_eq!(active(1000, 0, None).elapsed(1600), 600);
        assert_eq!(active(1000, 100_000, None).elapsed(1600), 500);
        // Paused at 1500: the clock stands there however late it gets.
        assert_eq!(active(1000, 100_000, Some(1500)).elapsed(1600), 400);
        assert_eq!(active(1000, 100_000, Some(1500)).elapsed(9999), 400);
        // A clock set back never shows a negative time.
        assert_eq!(active(1000, 0, None).elapsed(900), 0);
    }

    #[test]
    fn clock_and_duration_formats() {
        assert_eq!(fmt_clock(0), "00:00");
        assert_eq!(fmt_clock(24 * 60 + 13), "24:13");
        assert_eq!(fmt_clock(3599), "59:59");
        assert_eq!(fmt_clock(3600), "1:00:00");
        assert_eq!(fmt_clock(3 * 3600 + 5 * 60 + 9), "3:05:09");
        assert_eq!(fmt_duration(3900), "1h 05m");
        assert_eq!(fmt_duration(300), "5m");
    }

    #[test]
    fn duration_is_span_less_pauses() {
        let s = |ended, paused_ms| StudySession {
            id: 1, name: String::new(), started: 1000, ended, paused_ms, paused_at: None,
        };
        assert_eq!(session_duration(&s(Some(4900), 0)), Some(3900));
        assert_eq!(session_duration(&s(Some(4900), 600_000)), Some(3300));
        assert_eq!(session_duration(&s(None, 0)), None);
    }
}

#[cfg(test)]
#[path = "study_sleep_tests.rs"]
mod sleep_tests;
