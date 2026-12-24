//! Doc-tree sidebar, in quiet-md's visual grammar: rows are 30pt pills
//! inset 14pt from the sidebar's edges, 1pt apart, radius 9; each has a
//! fixed 20pt icon column, then 9pt, then the title, so titles line up at
//! every depth (14pt per level). Hover and selection are subtle washes
//! (`color::sidebar_*`). The sidebar has no background, border or shadow
//! of its own: the note's left edge shades over it (`shadow::plane`).
//!
//! The row list is still virtualized via `uniform_list` so 1,600+ docs
//! stay smooth. Collapsed docs skip their children in `flat_rows`.

use crate::app::{SIDEBAR_MAX_W, SIDEBAR_MIN_W, Workspace};
use crate::design::menu::{self, MenuItem, MenuSeparator, Popover};
use crate::design::tooltip::Tipped;
use crate::design::{Pointer, color, icon};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::DocId;

/// Horizontal inset of everything in the sidebar (rows, headings, search
/// bar, footer), so hover and selection pills float inside it.
pub(crate) const SB_X: f32 = 14.;
/// Row height; every row is this tall, its text centred on it.
pub(crate) const ROW_H: f32 = 30.;
/// Space between rows.
pub(crate) const ROW_GAP: f32 = 1.;
/// Row corner radius.
pub(crate) const ROW_R: f32 = 9.;
/// Matches `src/subtree.rs` so the two sidebars read as a pair.
pub(crate) const INDENT_UNIT: f32 = 14.;
/// A row's left padding at depth 0 (before its icon column).
pub(crate) const ROW_PAD: f32 = 6.;
/// The icon column, then the gap before the title.
pub(crate) const ICON_BOX: f32 = 20.;
/// A doc row's chevron column (before the icon), its hover square, and the
/// chevron in it.
pub(crate) const CHEVRON_BOX: f32 = 16.;
const CHEVRON_ICON: f32 = 12.;
pub(crate) const ICON_GAP: f32 = 9.;
/// Lucide's 2pt strokes read heavy at 18pt next to 13pt text: 16.
pub(crate) const ROW_ICON: f32 = 16.;
pub(crate) const TEXT: f32 = 13.;
/// Row buttons (+, ⋯): 22pt square, radius 6, 2pt apart, 4pt from the
/// row's right end. `BUTTONS_W` is the room the title gives up on hover.
const BTN: f32 = 22.;
const BTN_R: f32 = 6.;
const BTN_ICON: f32 = 16.;
const BUTTONS_W: f32 = BTN * 2. + 2. + 4. + 4.;
/// A section heading row: 34pt, its label 6pt down; groups 16pt apart.
pub(crate) const GROUP_GAP: f32 = 16.;
/// The hover group every doc row belongs to (`group_hover` finds the
/// nearest one, so one name serves all rows).
pub(crate) const ROW_GROUP: &str = "doc-row";

/// A row's pitch in the list: every row is this tall with its gap, so the
/// row under the pointer is exact arithmetic (`uniform_list` measures the
/// same).
pub(crate) const PITCH: f32 = ROW_H + ROW_GAP;
/// A row being dragged, where it was picked up from.
const DRAGGED_OPACITY: f32 = 0.4;

/// The row menu's items and separators (`row_menu`), for `menu::hang`.
const ROW_MENU_ITEMS: usize = 15;
const ROW_MENU_SEPARATORS: usize = 1;
/// The chat menu: Rename, Copy Chat, Delete… (`chat_menu`).
const CHAT_MENU_ITEMS: usize = 3;
/// A session's: Rename, Delete.
const SHORT_MENU_ITEMS: usize = 2;
/// A chat row shows one button (⋯): the room its title gives up.
pub(crate) const CHAT_BUTTONS_W: f32 = BTN + 4. + 4.;
/// A date heading in the Chats tab ("Today", …).
const GROUP_HEADING_H: f32 = 28.;

/// Which list a row is in. A pinned doc has a row in both, each with its
/// own ⋯ button and menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Pinned,
    Tree,
    /// The right-hand panel: the open note's descendants.
    Subtree,
}

/// A row with a ⋯ menu: a doc in one of its lists, or a saved chat. Keys
/// `Workspace::row_menu_buttons` and `sidebar_hovered`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowKey {
    Doc(DocId, Slot),
    Chat(i64),
    /// A saved chat in the AI panel: its header's ⋯ and title, and a row
    /// of its history.
    PanelChat(i64),
    /// An earlier study session in the Study tab.
    Session(i64),
    /// The account chip at the foot of the sidebar.
    Account,
    /// A tab, by its note (right-click only: no ⋯).
    Tab(DocId),
    /// The Notes tab's empty space, below or between the rows.
    NotesSpace,
    /// A crumb in the view header, by its note.
    Crumb(DocId),
    /// A note that links here, under the open note: it and the linking
    /// block (right-click only: no ⋯).
    Backlink(DocId, learning_skills_core::BlockId),
}

impl RowKey {
    /// The row's ⋯ button's element id.
    fn menu_button_id(self) -> (&'static str, usize) {
        match self {
            RowKey::Doc(id, _) => ("row-menu", id.0 as usize),
            RowKey::Chat(id) => ("chat-menu", id as usize),
            RowKey::PanelChat(id) => ("panel-chat-menu", id as usize),
            RowKey::Session(id) => ("session-menu", id as usize),
            RowKey::Account => ("account-chip", 0),
            RowKey::Tab(id) => ("tab-menu", id.0 as usize),
            RowKey::NotesSpace => ("space-menu", 0),
            RowKey::Crumb(id) => ("crumb-menu", id.0 as usize),
            RowKey::Backlink(id, _) => ("backlink-menu", id.0 as usize),
        }
    }
}

/// The open row menu: whose it is, and where `anchored` puts which corner
/// of it (from `menu::hang` on the row's ⋯ button).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMenu {
    pub row: RowKey,
    pub pos: Point<Pixels>,
    pub corner: Anchor,
}

/// The sidebar's foldable sections. ("Notes" has no heading since the
/// tab switcher took its place, so it can't be folded.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Pinned,
}

/// Which list the sidebar shows, picked in the switcher under the search
/// field. Saved as `sidebar.tab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarTab {
    #[default]
    Notes,
    Chats,
    Study,
}

impl SidebarTab {
    const ALL: [SidebarTab; 3] = [SidebarTab::Notes, SidebarTab::Chats, SidebarTab::Study];

    pub fn to_meta(self) -> &'static str {
        match self {
            SidebarTab::Notes => "notes",
            SidebarTab::Chats => "chats",
            SidebarTab::Study => "study",
        }
    }
    pub fn from_meta(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.to_meta() == s)
    }
    fn label(self) -> &'static str {
        match self {
            SidebarTab::Notes => "Notes",
            SidebarTab::Chats => "Chats",
            SidebarTab::Study => "Study",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            SidebarTab::Notes => "file-text",
            SidebarTab::Chats => "message-circle",
            SidebarTab::Study => "graduation-cap",
        }
    }
}

/// The tab switcher: 28pt buttons, radius 8, 16pt icons (the title bar's
/// buttons share these). The selected one pads its icon + label 10pt each
/// side with 6pt between; the buttons stand 2pt apart.
pub(crate) const TAB_H: f32 = 28.;
pub(crate) const TAB_R: f32 = 8.;
pub(crate) const TAB_ICON: f32 = 16.;
const TAB_PAD: f32 = 10.;
const TAB_ICON_GAP: f32 = 6.;
const TAB_SPACING: f32 = 2.;

pub fn render(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> impl IntoElement {
    let width = ws.sidebar_width.clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W);
    let body = match ws.sidebar_tab {
        SidebarTab::Notes => notes_tab(ws, cx),
        SidebarTab::Chats => chats_tab(ws, window, cx),
        SidebarTab::Study => crate::study::sidebar_list(ws, window, cx),
    };

    div()
        .debug_selector(|| "sidebar".into())
        .w(px(width))
        .flex_none()
        .h_full()
        .relative()
        .child(
            div()
                .flex()
                .flex_col()
                .h_full()
                .pt(px(20.))
                .child(top_row(ws, cx))
                .child(tab_switcher(ws, cx))
                .child(div().flex_1().min_h_0().flex().flex_col().child(body))
                .child(footer(ws, cx)),
        )
        .child(crate::divider::handle(crate::divider::Side::Left, ws, cx))
}

/// Notes, Chats, Study: one tight group in the middle. The selected one
/// is a pill with its icon and name; the others are 28pt icon squares,
/// named in a tooltip.
fn tab_switcher(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .flex_none()
        .mx(px(SB_X))
        .mb(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(TAB_SPACING))
        .children(SidebarTab::ALL.into_iter().enumerate().map(|(i, tab)| {
            let selected = ws.sidebar_tab == tab;
            // Study, during a session: a dot on its icon (green running,
            // amber paused) and the clock in its tooltip.
            let session = (tab == SidebarTab::Study)
                .then(|| ws.sh(cx).active_session.as_ref())
                .flatten()
                .map(|a| (a.paused_at.is_none(), a.elapsed(crate::persistence::now())));
            let tip: SharedString = match session {
                Some((running, secs)) => study_tip(running, secs).into(),
                None => tab.label().into(),
            };
            div()
                .id(("sidebar-tab", i))
                .flex_none()
                .h(px(TAB_H))
                .flex()
                .items_center()
                .rounded(px(TAB_R))
                .cursor_control()
                .child(
                    div()
                        .flex_none()
                        .relative()
                        .flex()
                        .child(icon(tab.icon(), TAB_ICON, color::sidebar_text()))
                        .children(session.map(|(running, _)| {
                            div()
                                .absolute()
                                .top(px(-1.))
                                .right(px(-2.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(crate::study::status_color(running))
                        })),
                )
                .map(|d| {
                    if selected {
                        d.px(px(TAB_PAD))
                            .gap(px(TAB_ICON_GAP))
                            .bg(color::sidebar_selected())
                            .child(
                                div()
                                    .text_size(px(TEXT))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color::sidebar_text_on())
                                    .child(tab.label()),
                            )
                    } else {
                        d.w(px(TAB_H))
                            .justify_center()
                            .hover(|s| s.bg(color::sidebar_hover()))
                            .tip(tip, None)
                    }
                })
                .on_click(cx.listener(move |ws, _, _, cx| ws.set_sidebar_tab(tab, cx)))
        }))
        .into_any_element()
}

/// One muted line, for a tab with nothing to list.
/// An empty tab's words: what it is, then what to do (the second line).
pub(crate) fn no_chats(cx: &App) -> [SharedString; 2] {
    let hint = crate::shortcuts::key_of_command("focus.agent", None, cx).map(|key| format!("{key} opens the AI panel."));
    ["No chats yet.".into(), hint.unwrap_or_default().into()]
}

pub(crate) fn placeholder(text: [SharedString; 2]) -> AnyElement {
    let [what, hint] = text;
    div()
        .flex_none()
        .mx(px(SB_X))
        .pl(px(ROW_PAD))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .text_color(color::muted_foreground())
        .child(div().text_size(px(TEXT)).child(what))
        .child(div().text_size(px(crate::design::shape::ui_small())).child(hint))
        .into_any_element()
}

/// The Notes tab: pinned docs, the doc tree (virtualized), "New note".
///
/// A row drag is tracked here, on the whole tab rather than on each row,
/// so moves and releases over the gaps, the padding and "New note" count
/// too; a release anywhere else cancels it.
fn notes_tab(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let flat = std::rc::Rc::new(flat_rows(ws, cx));
    let total = flat.len();
    let pinned = shown_pinned(ws, cx);
    let tab = div()
        .id("notes-tab")
        .debug_selector(|| "notes-tab".into())
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .children(pinned_section(&pinned, ws, cx))
        .child(
            uniform_list(
                "sidebar-rows",
                total,
                cx.processor(move |ws, range: std::ops::Range<usize>, _window, cx| {
                    range
                        .map(|i| {
                            let (id, depth, has_children) = flat[i];
                            row_slot(doc_row(ws, id, Slot::Tree, depth, has_children, cx))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&ws.sidebar_list_scroll)
            .flex_1(),
        )
        .child(crate::design::scroll::bar("sidebar-bar", ws.sidebar_list_scroll.clone()))
        .child(crate::tree_drag::measure(&ws.drop_zones.notes))
        // A click on a row (after the row's own) or below the rows: the
        // keys here, with no ring until a key is pressed.
        .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.clicked_in_panel(crate::app::PanelKeys::Sidebar, window, cx)));
    // Right-click below the rows (a row's own menu stops it first).
    let tab = crate::context_menu::on_row(tab, RowKey::NotesSpace, cx);
    crate::tree_drag::track(tab, cx).into_any_element()
}

/// One list item: the row inset `SB_X` on both sides, in a box exactly
/// `ROW_H + ROW_GAP` tall so `uniform_list` measures every item the same.
pub(crate) fn row_slot(row: AnyElement) -> AnyElement {
    row_slot_in(row, SB_X)
}

/// `row_slot` with its own inset (the subtree panel's is narrower).
pub(crate) fn row_slot_in(row: AnyElement, inset: f32) -> AnyElement {
    div()
        .px(px(inset))
        .h(px(ROW_H + ROW_GAP))
        .child(row)
        .into_any_element()
}

/// "Pinned" heading + rows for every pinned doc, then the gap before
/// the tree. Returns an empty `Vec` when there's nothing pinned so the
/// `.children(...)` call is a no-op.
fn pinned_section(
    pinned: &[DocId],
    ws: &Workspace,
    cx: &mut Context<Workspace>,
) -> Vec<AnyElement> {
    if pinned.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<AnyElement> = Vec::new();
    out.push(section_heading(Section::Pinned, "Pinned", ws.pinned_folded, cx));
    if !ws.pinned_folded {
        // The rows' box, measured as it paints: a drag hit-tests it.
        out.push(
            div()
                .relative()
                .flex()
                .flex_col()
                .children(pinned.iter().map(|&id| row_slot(doc_row(ws, id, Slot::Pinned, 0, false, cx))))
                .child(crate::tree_drag::measure(&ws.drop_zones.pinned))
                .into_any_element(),
        );
    }
    // The groups stand 16pt apart.
    out.push(div().h(px(GROUP_GAP)).into_any_element());
    out
}

/// A section heading ("Pinned"): click to fold or unfold. A small
/// chevron follows the label, always while folded, on hover while open.
fn section_heading(
    section: Section,
    label: &'static str,
    folded: bool,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let group: &'static str = match section {
        Section::Pinned => "section-pinned",
    };
    div()
        .mx(px(SB_X))
        // The same quiet heading as the chats' days (coordination, 2026-12-23).
        .h(px(GROUP_HEADING_H))
        .pl(px(4.))
        .flex()
        .items_center()
        .group(group)
        .child(
            div()
                .id(group)
                .px(px(4.))
                .h(px(22.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(crate::design::shape::radius()))
                .cursor_control()
                .hover(|d| d.bg(color::sidebar_hover()))
                .child(
                    div()
                        .text_size(px(crate::design::shape::ui_small()))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color::muted_foreground())
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .when(!folded, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                        .child(icon(
                            if folded { "chevron-right" } else { "chevron-down" },
                            10.,
                            color::sidebar_chevron(),
                        )),
                )
                .on_click(cx.listener(move |ws, _, _, cx| ws.toggle_section(section, cx))),
        )
        .into_any_element()
}

/// "Search ⌘K" at the top of the sidebar, across it. Click opens the
/// overlay; ⌘K also opens it from anywhere. (New notes come from the tab
/// row's +, new chats from the AI header's.)
fn top_row(_ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .flex_none()
        .mx(px(SB_X))
        .mb(px(8.))
        .flex()
        .items_center()
        .child(search_bar(cx))
        .into_any_element()
}

/// A 28pt icon button, as the tab icons, with its tooltip: its words
/// and the key beside them (`shortcuts::key_of`).
fn top_button(id: &'static str, icon_name: &'static str, tip: (&'static str, Option<SharedString>)) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(TAB_H))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(TAB_R))
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .tip(tip.0, tip.1)
        .child(icon(icon_name, TAB_ICON, color::sidebar_text()))
}

/// The foot of the sidebar, under every tab: the account chip (a menu
/// upwards) and the gear (Settings). A hairline above it.
fn footer(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let name = crate::account::local_name();
    let open = ws.row_menu.is_some_and(|m| m.row == RowKey::Account);
    let record = ws.row_menu_buttons.clone();
    let lookup = ws.row_menu_buttons.clone();
    let chip = div()
        .id("account-chip")
        .debug_selector(|| "account-chip".into())
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(ROW_H + 12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(ROW_PAD))
        .pr(px(8.))
        .rounded(px(ROW_R))
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .when(open, |d| d.bg(color::sidebar_hover()))
        .child(canvas(move |bounds, _, _| { record.borrow_mut().insert(RowKey::Account, bounds); }, |_, _, _, _| {}).absolute().inset_0())
        .child(
            div()
                .flex_none()
                .size(px(24.))
                .rounded_full()
                .bg(color::primary())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(crate::design::shape::ui_caption()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color::primary_foreground())
                .child(crate::account::initial(name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(TEXT))
                        .text_color(color::sidebar_text_on())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name),
                )
                .child(
                    div()
                        .text_size(px(crate::design::shape::ui_caption()))
                        .text_color(color::sidebar_text())
                        .whitespace_nowrap()
                        .child(crate::packs_ui::plan_line(cx)),
                ),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if open {
                    close_row_menu(ws, window, cx);
                    return;
                }
                let Some(b) = lookup.borrow().get(&RowKey::Account).copied() else { return };
                // Upwards, from the chip's top-left, as wide as the chip.
                ws.row_menu = Some(RowMenu { row: RowKey::Account, pos: b.origin, corner: Anchor::BottomLeft });
                ws.account_menu_w = f32::from(b.size.width);
                window.focus(&ws.row_menu_focus, cx);
                cx.notify();
            }),
        );
    let gear = top_button("sidebar-settings", "settings", ("Settings", crate::shortcuts::key_of(&crate::settings_overlay::OpenSettings, cx)))
        .on_click(cx.listener(|ws, _, window, cx| crate::settings_overlay::open_settings(ws, None, window, cx)));
    div()
        .flex_none()
        .border_t_1()
        .border_color(color::border())
        .px(px(SB_X))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(4.))
        .child(chip)
        .child(gear)
        .into_any_element()
}

/// The account menu, from the chip: who's signed in (no one yet), Account
/// and Settings, help, then what comes with accounts (off for now).
fn account_menu(width: f32, cx: &mut Context<Workspace>) -> Popover {
    Popover::new("account-menu")
        .debug_selector(|| "account-menu".into())
        .w(px(width.max(200.)))
        .child(
            div()
                .px(px(12.))
                .py(px(6.))
                .text_color(color::muted_foreground())
                .child(crate::packs_ui::account_header(cx)),
        )
        .child(MenuItem::new("account-menu-account", "Account\u{2026}").icon("user").on_click(cx.listener(|ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Account), window, cx);
        })))
        .child(MenuItem::new("account-menu-settings", "Settings\u{2026}").icon("settings").key(crate::shortcuts::key_of(&crate::settings_overlay::OpenSettings, cx)).on_click(cx.listener(
            |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                crate::settings_overlay::open_settings(ws, None, window, cx);
            },
        )))
        .child(MenuItem::new("account-menu-help", "Get Help").icon("circle-question-mark").on_click(cx.listener(|ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            if let Some(id) = welcome_note(ws.lib(cx)) {
                ws.open(id, window, cx);
            }
        })))
        .child(MenuSeparator::new())
        .child(MenuItem::new("account-menu-upgrade", "Upgrade").icon("sparkles").hint("Coming with accounts").disabled(true))
        .children(crate::packs_ui::account_items(close_row_menu, cx))
}

/// Get help's note until there's a help page: the Welcome note, at the
/// top level.
pub(crate) fn welcome_note(lib: &learning_skills_core::Library) -> Option<DocId> {
    lib.roots().iter().copied().find(|&id| lib.get(id).is_some_and(|d| d.title.text == "Welcome"))
}

fn search_bar(cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .id("sidebar-search-bar")
        .debug_selector(|| "sidebar-search-bar".into())
        .flex_1()
        .min_w_0()
        .px(px(10.))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(crate::design::shape::radius()))
        .bg(color::field())
        .border_1()
        .border_color(color::field_edge(color::border()))
        .text_size(px(crate::design::shape::ui_text()))
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .child(icon("search", 14., color::muted_foreground()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(color::muted_foreground())
                .child("Search\u{2026}"),
        )
        // The key that opens it, read from the bindings; none bound, no label.
        .children(crate::shortcuts::key_of(&crate::app::OpenSearch, cx).map(|key| {
            div()
                .debug_selector(|| "sidebar-search-key".into())
                .px(px(5.))
                .py(px(1.))
                .rounded(px(crate::design::shape::radius_small()))
                .bg(color::sidebar_selected())
                .text_size(px(10.))
                .text_color(color::muted_foreground())
                .child(key)
        }))
        .on_click(cx.listener(|ws, _, window, cx| ws.open_search(window, cx)))
        .into_any_element()
}

/// Depth-first walk of the tree, skipping children of any doc in
/// `ws.collapsed`. Returns `(id, depth, has_children)` so the row knows
/// whether its icon folds.
pub(crate) fn flat_rows(ws: &Workspace, cx: &App) -> Vec<(DocId, usize, bool)> {
    let mut out = Vec::new();
    for &root in ws.lib(cx).roots() {
        push_flat(ws, cx, root, 0, &mut out);
    }
    out
}

fn push_flat(ws: &Workspace, cx: &App, id: DocId, depth: usize, out: &mut Vec<(DocId, usize, bool)>) {
    let children = ws.lib(cx).children(id);
    let has_children = !children.is_empty();
    out.push((id, depth, has_children));
    if has_children && !ws.sh(cx).collapsed.contains(&id) {
        for &child in children {
            push_flat(ws, cx, child, depth + 1, out);
        }
    }
}

/// A doc row, in the sidebar's tree or Pinned, or in the subtree panel
/// (`slot`): the subtree panel's rows fold in its own set.
pub(crate) fn doc_row(
    ws: &Workspace,
    id: DocId,
    slot: Slot,
    depth: usize,
    has_children: bool,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let Some(doc) = ws.lib(cx).get(id) else {
        return div().into_any_element();
    };
    let raw = doc.title.text.clone();
    let title = {
        let stripped = learning_skills_core::format::markdown::strip_markdown(&raw);
        if stripped.is_empty() {
            "Untitled".to_string()
        } else {
            stripped
        }
    };
    let is_current = ws.current == Some(id);
    let is_highlighted = ws.sidebar_highlight == Some(id) || (slot == Slot::Subtree && ws.subtree_highlight == Some(id));
    // The row a panel's keys are on (⌘⌥L, ⌘⌥R): ringed in the accent.
    let has_keys = ws.panel_keys.is_some_and(|p| p.slot() == slot && ws.panel_ring(p) && ws.panel_row(p) == Some(id));
    // A doc's rename shows in the row it started from (a pinned doc has two).
    let is_renaming = ws.renaming == Some(id) && ws.rename_slot == Some(slot);
    let in_subtree = slot == Slot::Subtree;
    let is_collapsed = if in_subtree { ws.sh(cx).subtree_collapsed.contains(&id) } else { ws.sh(cx).collapsed.contains(&id) };
    let is_selected = is_current || is_highlighted;
    let key = RowKey::Doc(id, slot);
    let menu_open = ws.row_menu.is_some_and(|m| m.row == key);
    let hovered = ws.sidebar_hovered == Some(key);
    let dragging = ws.row_drag.as_ref().is_some_and(|d| d.started);
    // The subtree panel keeps its own look: no icon, larger muted text,
    // tighter corners (`subtree::ROW_*`); the same height and indent step,
    // so a drag measures both panels alike.
    let (pad, title_gap, radius, text) = if in_subtree {
        (crate::subtree::ROW_PAD, crate::subtree::TITLE_GAP, crate::subtree::ROW_R, crate::subtree::TEXT)
    } else {
        (ROW_PAD, ICON_GAP, ROW_R, TEXT)
    };
    let indent = pad + depth as f32 * INDENT_UNIT;

    let title_slot = if is_renaming {
        div()
            .pl(px(title_gap))
            .flex_1()
            .min_w_0()
            .flex()
            .child(rename_input(ws, cx))
            .into_any_element()
    } else {
        div()
            .debug_selector(move || format!("row-title-{}", id.0))
            .pl(px(title_gap))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            // At rest the title runs to the row's end; when the buttons
            // show, it gives way so it doesn't run under them. From state
            // (`sidebar_hovered`), not `group_hover`: a hover style can't
            // change layout.
            .mr(px(if menu_open || hovered { BUTTONS_W } else { 0. }))
            .child(crate::ai_lock_ui::row_title(ws, id, title))
            .into_any_element()
    };

    // The chevron column, before the icon: right when folded, down when
    // open, for a doc with children; empty for one without, so the titles
    // line up. A press folds that row (⌥: it and everything under it)
    // without opening the doc or starting a row drag.
    let chevron = div()
        .id(("row-chevron", id.0 as usize))
        .size(px(CHEVRON_BOX))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(has_children, |d| {
            d.rounded(px(crate::design::shape::radius_small()))
                .cursor_control()
                .hover(|s| s.bg(color::sidebar_hover()))
                .child(icon(
                    if is_collapsed { "chevron-right" } else { "chevron-down" },
                    CHEVRON_ICON,
                    color::sidebar_chevron(),
                ))
                // Not `occlude()`: that would take the row's hover away.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |ws, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    match (in_subtree, ev.modifiers().alt) {
                        (true, true) => ws.set_subtree_panel_folded(id, !is_collapsed, cx),
                        (true, false) => ws.toggle_subtree_folded(id, cx),
                        (false, true) => ws.set_subtree_collapsed(id, !is_collapsed, cx),
                        (false, false) => ws.toggle_collapsed(id, cx),
                    }
                }))
        });
    let leading = div()
        .size(px(ICON_BOX))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon("file-text", ROW_ICON, color::sidebar_text()));

    // + and ⋯ float over the row's right end, shown on hover (and while
    // this row's menu is open).
    let buttons = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(2.))
        // One `+` for quick-add-child + a `…` that opens a menu with
        // the rest of the actions (Rename, Duplicate, Delete, …).
        .child(
            row_button(("row-add", id.0 as usize), "plus")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |ws, _, window, cx| {
                    cx.stop_propagation();
                    ws.add_child_in_place(id, slot, window, cx);
                })),
        )
        .child(more_button(ws, key, menu_open, cx));

    let being_dragged = ws.row_drag.as_ref().is_some_and(|d| d.started && d.id == id && d.from == slot);
    div()
        .id(("doc-row", id.0 as usize))
        .debug_selector(move || format!("doc-row-{}", id.0))
        .group(ROW_GROUP)
        .relative()
        .flex()
        .items_center()
        .h(px(ROW_H))
        .mb(px(ROW_GAP))
        .pl(px(indent))
        .pr(px(8.))
        .rounded(px(radius))
        .text_size(px(text))
        .line_height(px(ROW_H))
        .text_color(match (in_subtree, is_selected) {
            (true, true) => color::foreground(),
            (true, false) => color::muted_foreground(),
            (false, true) => color::sidebar_text_on(),
            (false, false) => color::sidebar_text(),
        })
        .when(is_selected, |d| d.bg(color::sidebar_selected()))
        .when(!is_selected && !dragging, |d| {
            d.hover(move |d| d.bg(if in_subtree { color::accent_hover() } else { color::sidebar_hover() }))
        })
        .cursor_control()
        .when(being_dragged, |d| d.opacity(DRAGGED_OPACITY))
        .when(has_keys, |d| {
            let at = ws.panel_key_row.clone();
            d.child(
                div()
                    .debug_selector(|| "panel-key-row".into())
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .border_2()
                    .border_color(color::ring())
                    .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).size_full()),
            )
        })
        .child(chevron)
        .when(!in_subtree, |d| d.child(leading))
        // Which row is under the pointer. GPUI also reports `false` when
        // the pointer leaves the window, and re-checks after the list
        // scrolls under a still pointer (on the next paint).
        .on_hover(cx.listener(move |ws, on: &bool, _, cx| {
            let next = if *on {
                // Mid-drag, no row is hovered: the rows passed over keep
                // their titles whole.
                if ws.row_drag.as_ref().is_some_and(|d| d.started) {
                    return;
                }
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
        // A right press or a Control-click: its menu, at the pointer.
        // First, so a Control-click arms no drag.
        .map(|d| crate::context_menu::on_row(d, key, cx))
        // A press arms a drag; it starts once the pointer moves
        // (`Workspace::row_drag_moved`). Not while a rename or a row menu is
        // open: the press is theirs.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, ev: &MouseDownEvent, _, _| ws.arm_row_drag(id, slot, ev.position, depth)),
        )
        .child(title_slot)
        // Off while a row drags: the rows passed over stay as they are.
        .when(!is_renaming, |d| {
            d.child(hover_buttons(buttons, menu_open || (hovered && !dragging), ("row-buttons", id.0 as usize * 3 + slot as usize)))
        })
        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
            // The release that ends a drag isn't a click (the tab's own
            // mouse-up, after this one, finishes the drag).
            if ws.row_drag.as_ref().is_some_and(|d| d.started) {
                return;
            }
            if ws.chat_renaming.is_some()
                || ws.session_renaming.is_some()
                || (ws.renaming.is_some() && ws.renaming != Some(id))
            {
                ws.commit_rename(window, cx);
            }
            ws.row_menu = None;
            // A double-click renames it in this row (the first click
            // opened it).
            if ev.click_count() == 2 {
                ws.start_rename(id, Some(slot), window, cx);
                return;
            }
            // A row clicked in the right panel is where its keys come back to.
            if slot == Slot::Subtree {
                ws.remember_subtree_row(id);
            }
            // ⌥-click: in the pane to the right (windows.md §9.5).
            if ev.modifiers().alt {
                ws.open_to_the_right(id, window, cx);
                return;
            }
            // ⌘-click: in a tab in the background.
            if ev.modifiers().platform {
                ws.open_in_new_tab(id, true, window, cx);
                return;
            }
            ws.sidebar_highlight = Some(id);
            ws.open(id, window, cx);
        }))
        .into_any_element()
}

/// The Study tab's tooltip while a session is on: "Study · running ·
/// 12:03" (or "paused").
pub(crate) fn study_tip(running: bool, secs: i64) -> String {
    format!("Study \u{b7} {} \u{b7} {}", if running { "running" } else { "paused" }, crate::study::fmt_clock(secs))
}

/// Pinned docs that still exist, in the user's order: the rows the Pinned
/// section shows.
pub(crate) fn shown_pinned(ws: &Workspace, cx: &App) -> Vec<DocId> {
    ws.sh(cx).pinned.iter().copied().filter(|&id| ws.lib(cx).contains(id)).collect()
}

/// The row's ⋯ button. It measures itself as it paints (for `menu::hang`)
/// and opens its menu on the press, as Quiet's does. A press while its menu
/// is open closes it: the menu's outside-click handler has closed it
/// already, and `open` (as of this frame) keeps it from reopening.
pub(crate) fn more_button(
    ws: &Workspace,
    key: RowKey,
    open: bool,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let record = ws.row_menu_buttons.clone();
    let lookup = ws.row_menu_buttons.clone();
    row_button(key.menu_button_id(), "ellipsis")
        .relative()
        .when(open, |d| d.bg(color::sidebar_hover()))
        .child(
            canvas(
                move |bounds, _, _| {
                    record.borrow_mut().insert(key, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if open {
                    close_row_menu(ws, window, cx);
                    return;
                }
                let Some(bounds) = lookup.borrow().get(&key).copied() else {
                    return;
                };
                let menu_h = match key {
                    RowKey::Doc(..) => menu::menu_height(ROW_MENU_ITEMS, ROW_MENU_SEPARATORS),
                    RowKey::Chat(_) | RowKey::PanelChat(_) => menu::menu_height(CHAT_MENU_ITEMS, 0),
                    RowKey::Session(_) | RowKey::Account | RowKey::Tab(_) | RowKey::NotesSpace | RowKey::Crumb(_) | RowKey::Backlink(..) => menu::menu_height(SHORT_MENU_ITEMS, 0),
                };
                let (pos, corner) = menu::hang(bounds, menu_h, window.viewport_size());
                ws.row_menu = Some(RowMenu { row: key, pos, corner });
                // The menu takes the keys, for Escape.
                window.focus(&ws.row_menu_focus, cx);
                cx.notify();
            }),
        )
}

/// Close the row menu. If it had the keys, they go back to the editor.
pub(crate) fn close_row_menu(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    ws.row_menu = None;
    if ws.row_menu_focus.is_focused(window) {
        let editor = ws.editor.read(cx).focus.clone();
        window.focus(&editor, cx);
    }
    cx.notify();
}

/// The open row menu, hung where `more_button` measured, kept 8pt inside
/// the window. Closes on a click outside it and on Escape. Drawn once, at
/// the window's level rather than inside its row, so a list's clipping and
/// virtualization can't touch it, and a subtree panel row's shows with the
/// sidebar closed.
pub(crate) fn row_menu_overlay(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let m = ws.row_menu?;
    let menu = match m.row {
        RowKey::Doc(id, slot) => {
            if !ws.lib(cx).contains(id) {
                return None;
            }
            row_menu(ws, id, slot, cx)
        }
        RowKey::Chat(id) | RowKey::PanelChat(id) => {
            if !ws.sh(cx).chats.iter().any(|c| c.id == id) {
                return None;
            }
            chat_menu(ws, id, matches!(m.row, RowKey::PanelChat(_)), cx)
        }
        RowKey::Account => account_menu(ws.account_menu_w, cx),
        RowKey::Tab(id) => crate::app::tab_menu::tab_menu(ws, id, cx)?,
        RowKey::NotesSpace => notes_space_menu(cx),
        RowKey::Crumb(id) => {
            if !ws.lib(cx).contains(id) {
                return None;
            }
            crumb_menu(id, ws.current == Some(id), cx)
        }
        RowKey::Backlink(id, block) => {
            if !ws.lib(cx).contains(id) {
                return None;
            }
            backlink_menu(id, block, cx)
        }
        RowKey::Session(id) => {
            // Another device's session is read-only here: no menu.
            if !ws.sh(cx).study.sessions.iter().any(|s| s.id == id) || ws.sh(cx).study.owners.contains_key(&id) {
                return None;
            }
            crate::study::session_menu(id, cx)
        }
    };
    let menu = menu
        .track_focus(&ws.row_menu_focus)
        .on_mouse_down_out(cx.listener(|ws, _, window, cx| close_row_menu(ws, window, cx)))
        .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                cx.stop_propagation();
                close_row_menu(ws, window, cx);
            }
        }));
    Some(
        deferred(
            anchored()
                .position(m.pos)
                .anchor(m.corner)
                .snap_to_window_with_margin(px(menu::EDGE))
                .child(menu),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// The Notes tab's empty space: New Note (as ⌘N), Collapse All, Expand
/// All.
fn notes_space_menu(cx: &mut Context<Workspace>) -> Popover {
    Popover::new("space-menu-pop")
        .child(MenuItem::new("space-menu-new", "New Note").icon("plus").key(crate::shortcuts::key_of(&crate::app::NewDoc, cx)).on_click(cx.listener(|ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.run_action(&crate::app::NewDoc, window, cx);
        })))
        .child(MenuSeparator::new())
        .child(MenuItem::new("space-menu-collapse", "Collapse All").on_click(cx.listener(|ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.fold_all(true, cx);
        })))
        .child(MenuItem::new("space-menu-expand", "Expand All").on_click(cx.listener(|ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.fold_all(false, cx);
        })))
}

/// A crumb in the view header: Open (not on the open note's own),
/// Open in New Tab, Reveal in Sidebar, as the crumb's click and the row
/// menu do them.
fn crumb_menu(id: DocId, is_open: bool, cx: &mut Context<Workspace>) -> Popover {
    Popover::new(("crumb-menu-pop", id.0 as usize))
        .when(!is_open, |p| {
            p.child(MenuItem::new("crumb-menu-open", "Open").on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.open(id, window, cx);
            })))
        })
        .child(MenuItem::new("crumb-menu-new-tab", "Open in New Tab").icon("plus").on_click(cx.listener(move |ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.open_in_new_tab(id, false, window, cx);
        })))
        .child(MenuItem::new("crumb-menu-reveal", "Reveal in Sidebar").on_click(cx.listener(move |ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.reveal_in_sidebar(id, cx);
        })))
        .child(copy_link_item("crumb-menu-copy-link", id, cx))
}

/// "Copy Link to Note": a link that, pasted into a note, reaches this one
/// (`links::note_link`).
fn copy_link_item(item: &'static str, id: DocId, cx: &mut Context<Workspace>) -> MenuItem {
    MenuItem::new(item, "Copy Link to Note").on_click(cx.listener(move |ws, _, window, cx| {
        close_row_menu(ws, window, cx);
        let Some(link) = learning_skills_core::links::note_link(ws.lib(cx), id) else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        ws.editor.update(cx, |ed, cx| ed.show_notice("Link to note copied".into(), cx));
    }))
}

/// A backlink's menu: Open goes to the linking block, as a click does.
fn backlink_menu(id: DocId, block: learning_skills_core::BlockId, cx: &mut Context<Workspace>) -> Popover {
    Popover::new(("backlink-menu-pop", id.0 as usize))
        .child(MenuItem::new("backlink-menu-open", "Open").on_click(cx.listener(move |ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.open_backlink(id, block, window, cx);
        })))
        .child(MenuItem::new("backlink-menu-new-tab", "Open in New Tab").icon("plus").on_click(cx.listener(move |ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.open_in_new_tab(id, false, window, cx);
        })))
        .child(MenuItem::new("backlink-menu-reveal", "Reveal in Sidebar").on_click(cx.listener(move |ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.reveal_in_sidebar(id, cx);
        })))
        .child(copy_link_item("backlink-menu-copy-link", id, cx))
}

fn row_menu(ws: &Workspace, id: DocId, slot: Slot, cx: &mut Context<Workspace>) -> Popover {
    let is_pinned = ws.is_pinned(id, cx);
    let lock = crate::ai_lock_ui::row_lock(ws, id, cx);
    Popover::new(("row-menu-pop", id.0 as usize))
        .child(
            MenuItem::new("row-menu-new-tab", "Open in New Tab")
                .icon("plus")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.open_in_new_tab(id, false, window, cx);
                })),
        )
        .child(
            MenuItem::new("row-menu-open-right", "Open to the Right")
                .icon("columns-2")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.open_to_the_right(id, window, cx);
                })),
        )
        .child(
            MenuItem::new("row-menu-new-window", "Open in New Window")
                .icon("app-window")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.open_in_new_window(Some(id), window, cx);
                })),
        )
        // In the right panel: where it is in the whole tree.
        .when(slot == Slot::Subtree, |p| {
            p.child(MenuItem::new("row-menu-reveal", "Reveal in Sidebar").on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.reveal_in_sidebar(id, cx);
            })))
        })
        .child(
            MenuItem::new("row-menu-new-child", "New Child")
                .icon("file-plus")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.add_child_in_place(id, slot, window, cx);
                })),
        )
        .child(
            MenuItem::new("row-menu-rename", "Rename")
                .icon("pencil")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.start_rename(id, Some(slot), window, cx);
                })),
        )
        .child(
            MenuItem::new("row-menu-duplicate", "Duplicate")
                .icon("copy")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.duplicate_doc(id, window, cx);
                })),
        )
        .child(copy_link_item("row-menu-copy-link", id, cx))
        .child(
            MenuItem::new("row-menu-move", "Move to\u{2026}")
                .icon("folder-input")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.open_move(id, slot, window, cx);
                })),
        )
        .child(crate::packs_publish::row_menu_item(id, close_row_menu, cx))
        .child(
            MenuItem::new(
                "row-menu-pin",
                if is_pinned { "Remove from Pinned" } else { "Add to Pinned" },
            )
            .icon(if is_pinned { "pin-off" } else { "pin" })
            .on_click(cx.listener(move |ws, _, window, cx| {
                close_row_menu(ws, window, cx);
                ws.toggle_pinned(id, cx);
            })),
        )
        .child(crate::ask_about::menu_item(ws, "row-menu-ask", id, close_row_menu, cx))
        .child(crate::quiz::menu_item(ws, "row-menu-quiz", id, close_row_menu, cx))
        .children(crate::export_md_menu::menu_items(ws, id, close_row_menu, cx))
        .children(crate::ai_lock_ui::row_menu_items(id, lock, close_row_menu, cx))
        .child(MenuSeparator::new())
        .child(
            MenuItem::new("row-menu-delete", "Delete")
                .icon("trash")
                .destructive(true)
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.delete_doc(id, window, cx);
                })),
        )
}

pub(crate) fn rename_input(ws: &Workspace, cx: &Context<Workspace>) -> AnyElement {
    let field = rename_box().child(ws.rename_field.clone());
    match new_child_label(ws, cx) {
        Some(label) => field.aria_label(label).into_any_element(),
        None => field.into_any_element(),
    }
}

/// VoiceOver's words for a child just added and being named.
pub(crate) fn new_child_label(ws: &Workspace, cx: &App) -> Option<String> {
    let id = ws.naming_new.filter(|n| ws.renaming == Some(*n))?;
    let lib = ws.lib(cx);
    let parent = lib.parent(id).and_then(|p| lib.get(p)).map(|d| d.title.text.clone()).unwrap_or_default();
    let parent = if parent.is_empty() { "Untitled".to_string() } else { parent };
    Some(format!("New note under \u{201c}{parent}\u{201d}, title"))
}

/// The slot the rename field sits in: no box, so the title becomes
/// editable where it is, in the row's own font and colour (as Obsidian,
/// Things and Bear do; owner, 2026-12-20).
pub(crate) fn rename_box() -> Stateful<Div> {
    // The field takes its own presses (so the row under it neither drags
    // nor opens); `occlude` keeps the row's hover off it too.
    div().id("rename-input").debug_selector(|| "rename-input".into()).occlude().flex_1().min_w_0().flex().items_center()
}

/// A 22pt row button (+, ⋯): an icon on a hover wash. Callers add the
/// press: it must stop propagation so the row doesn't drag or open, and not
/// use `occlude()`, which would take the row's hover away and hide the
/// buttons under the pointer.
fn row_button(id: (&'static str, usize), icon_name: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(BTN))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(BTN_R))
        .cursor_control()
        .hover(|d| d.bg(color::sidebar_hover()))
        .child(icon(icon_name, BTN_ICON, color::sidebar_chevron()))
}

/// A row-shaped action (Study's "Start session"): icon in the 20pt
/// column, then its label; the caller adds the click.
pub(crate) fn action_row(id: &'static str, icon_name: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .mx(px(SB_X))
        .h(px(ROW_H))
        .flex_none()
        .flex()
        .items_center()
        .pl(px(ROW_PAD))
        .pr(px(8.))
        .rounded(px(ROW_R))
        .text_size(px(TEXT))
        .line_height(px(ROW_H))
        .text_color(color::sidebar_text())
        .cursor_control()
        .hover(|d| {
            d.bg(color::sidebar_hover())
                .text_color(color::sidebar_text_on())
        })
        .child(
            div()
                .size(px(ICON_BOX))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icon_name, ROW_ICON, color::sidebar_text())),
        )
        .child(div().pl(px(ICON_GAP)).child(label))
}

/// A row's buttons (+, ⋯), shown while the row is hovered or its menu is
/// open, and faded in as they appear. Hidden, they stay in place, drawn
/// clear. From state (`sidebar_hovered`), not `group_hover`: a hover style
/// switches at once.
pub(crate) fn hover_buttons(buttons: Div, shown: bool, id: impl Into<ElementId>) -> AnyElement {
    if shown {
        crate::design::motion::fade_in(buttons, id)
    } else {
        buttons.opacity(0.).into_any_element()
    }
}

// ---- Chats tab ----

/// The Chats tab: "New chat", then the saved chats under date headings.
fn chats_tab(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let body = if ws.sh(cx).chats.is_empty() {
        placeholder(no_chats(cx))
    } else {
        let scroll = window
            .use_keyed_state("chats-scroll-handle", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let today = local_day(crate::persistence::now());
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut last: Option<ChatGroup> = None;
        // `chats` is newest first, so each group's chats are together.
        for c in &ws.sh(cx).chats {
            let group = chat_group(today - local_day(c.updated));
            if last != Some(group) {
                rows.push(group_heading(group.label(), last.is_none()));
                last = Some(group);
            }
            rows.push(chat_row(ws, c, cx));
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("chats-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(div().flex().flex_col().px(px(SB_X)).pb(px(8.)).children(rows)),
            )
            .child(crate::design::scroll::bar("chats-bar", scroll.clone()))
            .into_any_element()
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(body)
        .into_any_element()
}

/// A small muted heading over a group of chats; space above all but the
/// first.
fn group_heading(label: &'static str, first: bool) -> AnyElement {
    div()
        .flex_none()
        .h(px(GROUP_HEADING_H))
        .when(!first, |d| d.mt(px(8.)))
        .pl(px(ROW_PAD))
        .flex()
        .items_center()
        .text_size(px(crate::design::shape::ui_small()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color::muted_foreground())
        .child(label)
        .into_any_element()
}

/// A saved chat: its title (ellipsized) on a doc-row pill; the open one
/// on the selected wash. ⋯ on hover opens its menu (`chat_menu`).
fn chat_row(
    ws: &Workspace,
    c: &crate::persistence::ChatSummary,
    cx: &Context<Workspace>,
) -> AnyElement {
    let id = c.id;
    let key = RowKey::Chat(id);
    let selected = ws.chat.read(cx).current_chat == Some(id);
    let menu_open = ws.row_menu.is_some_and(|m| m.row == key);
    let hovered = ws.sidebar_hovered == Some(key);
    // Not while it's renamed in the AI panel's header (one field).
    let renaming = ws.chat_renaming == Some(id) && !ws.ai_header.renaming_here;
    let title = ws.chat.read(cx).shown_title(c);
    #[cfg(test)]
    crate::chat_name::drawn("list", cx.entity_id(), &title);

    let title_slot = if renaming {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .child(rename_input(ws, cx))
            .into_any_element()
    } else {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            // Room for ⋯ from state, not `group_hover` (see `doc_row`).
            .mr(px(if menu_open || hovered { CHAT_BUTTONS_W } else { 0. }))
            .child(title)
            .into_any_element()
    };
    let buttons = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .pr(px(4.))
        .flex()
        .items_center()
        .child(more_button(ws, key, menu_open, cx));

    div()
        .id(("chat-row", id as usize))
        .group(ROW_GROUP)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .h(px(ROW_H))
        .mb(px(ROW_GAP))
        .pl(px(ROW_PAD))
        .pr(px(8.))
        .debug_selector(move || format!("chat-row-{id}"))
        .rounded(px(ROW_R))
        .text_size(px(TEXT))
        .line_height(px(ROW_H))
        .text_color(if selected {
            color::sidebar_text_on()
        } else {
            color::sidebar_text()
        })
        .when(selected, |d| d.bg(color::sidebar_selected()))
        .when(!selected, |d| d.hover(|d| d.bg(color::sidebar_hover())))
        .cursor_control()
        // A right press or a Control-click: its menu, at the pointer.
        .map(|d| crate::context_menu::on_row(d, key, cx))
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
        .child(title_slot)
        .when(!renaming, |d| d.child(hover_buttons(buttons, menu_open || hovered, ("chat-buttons", id as usize))))
        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
            if renaming {
                return;
            }
            if ws.renaming.is_some() || ws.chat_renaming.is_some() || ws.session_renaming.is_some() {
                ws.commit_rename(window, cx);
            }
            ws.row_menu = None;
            // A double-click renames it (the first click opened it).
            if ev.click_count() == 2 {
                ws.start_chat_rename(id, window, cx);
                return;
            }
            ws.open_chat(id, window, cx);
        }))
        .into_any_element()
}

/// A chat's menu, the same wherever it's opened: Rename, Copy Chat,
/// Delete…. In the AI panel (`panel`) it's renamed in the header, else in
/// its row here; and New Chat is in it while the header has no room for
/// its button.
fn chat_menu(ws: &Workspace, id: i64, panel: bool, cx: &mut Context<Workspace>) -> Popover {
    let (open, busy) = {
        let c = ws.chat.read(cx);
        (c.current_chat == Some(id), c.busy())
    };
    let new_chat = panel && open && !crate::ai_panel_header::parts(ws, cx).new_chat;
    Popover::new(("chat-menu-pop", id as usize))
        .when(new_chat, |d| {
            d.child(MenuItem::new("chat-menu-new", crate::ai_panel_header::NEW_CHAT_LABEL).icon(crate::ai_panel_header::NEW_CHAT_ICON).disabled(busy).on_click(
                cx.listener(|ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.new_chat(window, cx);
                }),
            ))
        })
        .child(
            MenuItem::new("chat-menu-rename", "Rename")
                .icon("pencil")
                // Another chat is opened first, to be renamed in the header.
                .disabled(panel && busy && !open)
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    if panel {
                        ws.rename_in_header(id, window, cx);
                    } else {
                        ws.start_chat_rename(id, window, cx);
                    }
                })),
        )
        .child(MenuItem::new("chat-menu-copy", "Copy Chat").icon("copy").on_click(cx.listener(move |ws, _, window, cx| {
            close_row_menu(ws, window, cx);
            ws.copy_chat(id, cx);
        })))
        .child(MenuSeparator::new())
        .child(
            MenuItem::new("chat-menu-delete", "Delete")
                .icon("trash")
                .destructive(true)
                .disabled(open && busy)
                .on_click(cx.listener(move |ws, _, window, cx| {
                    close_row_menu(ws, window, cx);
                    ws.delete_chat(id, window, cx);
                })),
        )
}

/// When a chat was last updated, as the Chats tab groups it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChatGroup {
    Today,
    Yesterday,
    Previous7Days,
    Older,
}

impl ChatGroup {
    fn label(self) -> &'static str {
        match self {
            ChatGroup::Today => "Today",
            ChatGroup::Yesterday => "Yesterday",
            ChatGroup::Previous7Days => "Previous 7 days",
            ChatGroup::Older => "Older",
        }
    }
}

/// The group for a chat updated `days_ago` local days before today (a
/// clock set back can make it negative: that's today too).
fn chat_group(days_ago: i64) -> ChatGroup {
    match days_ago {
        ..=0 => ChatGroup::Today,
        1 => ChatGroup::Yesterday,
        2..=7 => ChatGroup::Previous7Days,
        _ => ChatGroup::Older,
    }
}

/// The local calendar day (days since 1970-01-01, local time) of a Unix
/// timestamp in seconds.
fn local_day(t: i64) -> i64 {
    (t + utc_offset(t)).div_euclid(86_400)
}

/// The local time zone's offset from UTC at `t`, in seconds (daylight
/// saving included), from the C library's `localtime_r`.
#[cfg(unix)]
pub(crate) fn utc_offset(t: i64) -> i64 {
    use std::os::raw::{c_char, c_int, c_long};
    // `struct tm` as macOS and glibc lay it out (both have the BSD
    // `tm_gmtoff` / `tm_zone` fields).
    #[repr(C)]
    struct Tm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        tm_gmtoff: c_long,
        tm_zone: *const c_char,
    }
    unsafe extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    // SAFETY: `localtime_r` writes only into `tm`, which outlives the call;
    // `time_t` is 64-bit on the 64-bit targets this app builds for.
    let ok = unsafe { !localtime_r(&t, tm.as_mut_ptr()).is_null() };
    if ok {
        // SAFETY: filled in by the successful call above.
        unsafe { tm.assume_init() }.tm_gmtoff as i64
    } else {
        0
    }
}

#[cfg(not(unix))]
pub(crate) fn utc_offset(_t: i64) -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::{ChatGroup, chat_group, local_day, no_chats, study_tip, utc_offset};

    #[test]
    fn the_study_tabs_tip_uses_the_one_separator() {
        assert_eq!(study_tip(true, 723), "Study \u{b7} running \u{b7} 12:03");
        assert_eq!(study_tip(false, 5), "Study \u{b7} paused \u{b7} 00:05");
    }

    /// Its key is the one bound to Go to AI Panel, read from the keymap.
    #[gpui::test]
    fn the_empty_chats_tab_says_what_to_do(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys(crate::app::workspace_keys(cx));
            let key = crate::shortcuts::key_of_command("focus.agent", None, cx).expect("Go to AI Panel has a key");
            assert_eq!(no_chats(cx).map(|s| s.to_string()), ["No chats yet.".to_string(), format!("{key} opens the AI panel.")]);
            assert_eq!(key, crate::shortcuts::mac_typed("cmd-j"), "today's key");
            cx.clear_key_bindings();
            cx.bind_keys([gpui::KeyBinding::new("cmd-shift-y", crate::app::FocusAgent, Some("Workspace"))]);
            assert_eq!(no_chats(cx)[1].to_string(), format!("{} opens the AI panel.", crate::shortcuts::mac_typed("cmd-shift-y")), "bound again: the new key");
        });
    }

    #[test]
    fn chat_groups_by_days_ago() {
        assert_eq!(chat_group(-1), ChatGroup::Today);
        assert_eq!(chat_group(0), ChatGroup::Today);
        assert_eq!(chat_group(1), ChatGroup::Yesterday);
        assert_eq!(chat_group(2), ChatGroup::Previous7Days);
        assert_eq!(chat_group(7), ChatGroup::Previous7Days);
        assert_eq!(chat_group(8), ChatGroup::Older);
        assert_eq!(chat_group(400), ChatGroup::Older);
    }

    #[test]
    fn local_day_follows_the_local_offset() {
        let t = 1_766_000_000; // December 2025
        let off = utc_offset(t);
        assert!(off.abs() <= 14 * 3600, "offset {off}");
        assert_eq!(local_day(t), (t + off).div_euclid(86_400));
        // A day later is the next local day (no zone changes its clocks
        // in mid-December).
        assert_eq!(local_day(t + 86_400), local_day(t) + 1);
    }
}

#[cfg(test)]
#[path = "copy_link_tests.rs"]
mod copy_link_tests;
