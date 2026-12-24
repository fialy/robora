//! The AI panel's header and its model picker
//! (`docs/tasks/ai-panel-provider-picker.md`, owner 2026-12-20).
//!
//! - The header holds the chat: a history button (the recent chats in a
//!   popover, newest first, searchable past 10, the current one ticked),
//!   the chat's title (a double-click renames it where it is), New Chat,
//!   and ⋯ with the chat's menu (`sidebar::chat_menu`), which a right-click
//!   on the title or on a row of the history opens too. The chat is
//!   app-wide, so every window's header is the same.
//! - The panel's show/hide button travels with it (`door`): open, it's
//!   the header's first button, left of the history; closed, it's in the
//!   title row's right group (owner, 2026-12-24).
//! - It never goes under the window's own buttons on its right: what
//!   doesn't fit isn't drawn (`fit`).
//! - The model picker is a chip in the composer, beside Send: Claude Code,
//!   or one of the models Ollama has installed (`GET /api/tags`, asked in
//!   the background, never on the main thread).

use crate::app::Workspace;
use crate::app::Provider;
use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::tooltip::Tipped;
use crate::design::{Pointer, color, icon, shape};
use crate::persistence::ChatSummary;
use crate::sidebar::RowKey;
use gpui::prelude::FluentBuilder;
use gpui::FocusHandle;
use gpui::*;

/// Past this many chats, the history popover has a search field.
pub const SEARCH_PAST: usize = 10;
/// How long the picker waits for Ollama's list.
pub const TAGS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// The title of a chat with none yet.
pub const NEW_CHAT: &str = "New chat";
/// The header's New Chat button: the compose icon (a square with a pen,
/// as in Messages), since the tab row's + is a new note. The iPhone's chat
/// uses the same icon.
pub const NEW_CHAT_ICON: &str = "square-pen";
/// Its tooltip and VoiceOver label. `NewChat` has no keys yet (proposed
/// to the owner), so no shortcut is shown beside it.
pub const NEW_CHAT_LABEL: &str = "New Chat";
/// The AI panel's own button (`door`): the sparkles, as people read "AI"
/// beside a chat. Not the rings: those mean "working now" (`ai_mark`).
pub const AI_ICON: &str = "sparkles";
/// The disabled line when Ollama doesn't answer.
pub const OLLAMA_DOWN: &str = "Ollama isn\u{2019}t running";

/// The header's and the picker's state, per window.
pub struct HeaderState {
    /// The history popover, open at this point.
    pub history: Option<Point<Pixels>>,
    pub history_field: Entity<TextField>,
    /// Where the keys were as the history opened (its search field takes them).
    pub history_back: Option<FocusHandle>,
    /// The model picker, open at this point (it opens upwards).
    pub models_menu: Option<Point<Pixels>>,
    /// Ollama's models, as last asked; `None` while asking.
    pub models: Option<Result<Vec<crate::settings::OllamaModel>, String>>,
    models_task: Option<Task<()>>,
    /// The AI on this Mac's models, as last asked; `None` while asking.
    pub local_models: Option<Result<Vec<String>, String>>,
    local_task: Option<Task<()>>,
    /// The chat's rename is in the header (not in the sidebar's row).
    pub renaming_here: bool,
    /// The Ollama model chosen (or the AI on this Mac's), as the chip shows it.
    pub model: String,
    /// The AI on this Mac's address, as last read: the state line names
    /// the program by it.
    pub local_host: String,
    /// The header's width, as last drawn (the window's buttons take the
    /// rest of the panel's).
    room: std::rc::Rc<std::cell::Cell<Option<f32>>>,
}

/// What the header has room for, beside the AI's button, the history and
/// the chat's ⋯.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub title: bool,
    /// New Chat's button; without it, it's in the ⋯ menu.
    pub new_chat: bool,
    /// While Live is on: its badge, the mark beside it, and its state in a
    /// word.
    pub live: bool,
    pub mark: bool,
    pub word: bool,
    /// The usual space at both ends; less if that keeps something.
    pub roomy: bool,
}

const PAD: f32 = 12.;
/// On the left only: the window's buttons stand 8pt further on.
const PAD_TIGHT: f32 = 4.;
const GAP: f32 = 4.;
const BTN: f32 = 28.;
/// Room for a few letters of the title; with less, there's no title.
const TITLE_MIN: f32 = 40.;
/// The rename field takes the row if the title's room is less than this.
const RENAME_MIN: f32 = 120.;
const MARK: f32 = 16.;
/// The LIVE badge and the longest word ("Answering"), 11pt; they grow
/// with the captions.
const LIVE: f32 = 50.;
const WORD: f32 = 58.;

/// What fits in a header `room` wide. What gives way first: the title,
/// Live's word, New Chat (into the menu), the mark, and last the badge
/// (the headphones are lit too).
pub fn fit(room: f32, live: bool) -> Parts {
    let k = shape::ui_caption() / 11.;
    let (badge, mark, word) = (GAP + LIVE * k, GAP + MARK, GAP + WORD * k);
    // The AI's button, the history and ⋯.
    let base = BTN * 3. + GAP * 2.;
    let new = GAP + BTN;
    let fits = |w: f32| w + PAD_TIGHT <= room;
    let mut p = Parts { title: false, new_chat: false, live: false, mark: false, word: false, roomy: false };
    let mut w = base;
    if live {
        p.live = fits(w + badge);
        w += if p.live { badge } else { 0. };
        p.mark = p.live && fits(w + mark);
        w += if p.mark { mark } else { 0. };
    }
    p.new_chat = p.mark == live && fits(w + new);
    w += if p.new_chat { new } else { 0. };
    p.word = p.mark && p.new_chat && w + word + 2. * PAD <= room;
    w += if p.word { word } else { 0. };
    p.title = p.new_chat && p.word == live && w + GAP + TITLE_MIN + 2. * PAD <= room;
    p.roomy = w + 2. * PAD <= room;
    p
}

/// What this window's header has room for now.
pub fn parts(ws: &Workspace, cx: &App) -> Parts {
    let live = crate::ai_mark::live_sign(ws.live_on, ws.chat.read(cx)).is_some();
    fit(room(ws), live)
}

fn room(ws: &Workspace) -> f32 {
    // Before the first drawing: the panel without the window's three buttons.
    ws.ai_header.room.get().unwrap_or(ws.agent_width - 108.)
}

impl HeaderState {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        let field = cx.new(|cx| TextField::new(cx).placeholder("Search chats"));
        cx.subscribe(&field, |ws, _, ev: &TextFieldEvent, cx| match ev {
            TextFieldEvent::Cancel => {
                ws.ai_header.history = None;
                cx.notify();
            }
            _ => cx.notify(),
        })
        .detach();
        HeaderState { history: None, history_field: field, history_back: None, models_menu: None, models: None, models_task: None, local_models: None, local_task: None, renaming_here: false, model: crate::settings::ollama_target().1, local_host: String::new(), room: Default::default() }
    }
}

/// The chat's title in the header, each as `shown`.
pub fn title_of(chats: &[ChatSummary], current: Option<i64>, shown: impl Fn(&ChatSummary) -> String) -> String {
    current
        .and_then(|id| chats.iter().find(|c| c.id == id))
        .filter(|c| !c.title.trim().is_empty())
        .map_or_else(|| NEW_CHAT.to_string(), shown)
}

/// The chats in the history, newest first, those matching every word of
/// `query` (case ignored) in the title saved, or in the one `shown`.
pub fn history(chats: &[ChatSummary], query: &str, shown: impl Fn(&ChatSummary) -> String) -> Vec<ChatSummary> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut out: Vec<ChatSummary> = chats
        .iter()
        .filter(|c| {
            let has = |t: &str| {
                let t = t.to_lowercase();
                words.iter().all(|w| t.contains(w.as_str()))
            };
            has(&c.title) || has(&shown(c))
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.id.cmp(&a.id)));
    out
}

/// When a chat was last written: "Today 14:32", "Yesterday 09:05", or
/// "18 Dec" ("18 Dec 2025" in another year), in local time.
pub fn when(t: i64, now: i64) -> String {
    let local = |t: i64| t + crate::sidebar::utc_offset(t);
    let (lt, ln) = (local(t), local(now));
    let (day, today) = (lt.div_euclid(86_400), ln.div_euclid(86_400));
    let clock = || {
        let s = lt.rem_euclid(86_400);
        format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
    };
    match today - day {
        0 => format!("Today {}", clock()),
        1 => format!("Yesterday {}", clock()),
        _ => {
            let (y, m, d) = civil(day);
            let (ny, _, _) = civil(today);
            const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            let mon = MONTHS[(m - 1) as usize];
            if y == ny { format!("{d} {mon}") } else { format!("{d} {mon} {y}") }
        }
    }
}

/// The date of day `z` since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The picker chip's words: "Claude Code" or the Ollama model.
pub fn chip_label(p: Provider, model: &str) -> String {
    match p {
        Provider::Claude => "Claude Code".into(),
        Provider::Ollama => model.to_string(),
        #[cfg(feature = "openrouter")]
        Provider::OpenRouter => model.rsplit('/').next().unwrap_or(model).to_string(),
        Provider::Local if model.is_empty() => crate::local_ai::ANY_NAME.into(),
        Provider::Local => model.to_string(),
        Provider::Nobody => "Choose an assistant".into(),
    }
}

impl Workspace {
    /// The history popover, opened at `at` (or closed if it's open).
    pub(crate) fn toggle_history(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai_header.history.take().is_some() {
            cx.notify();
            return;
        }
        self.ai_header.models_menu = None;
        self.ai_header.history = Some(at);
        self.ai_header.history_field.update(cx, |f, cx| f.set_text("", cx));
        // The search field takes the keys; they come back here after.
        self.ai_header.history_back = window.focused(cx);
        if self.sh(cx).chats.len() > SEARCH_PAST {
            let f = self.ai_header.history_field.focus_handle(cx);
            window.focus(&f, cx);
        }
        cx.notify();
    }

    /// `chat.history` from a menu: the panel open, the popover under its
    /// history button.
    pub(crate) fn open_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_open = true;
        let w = f32::from(window.viewport_size().width);
        let at = point(px((w - self.agent_width + 12.).max(EDGE)), px(crate::app::HEADER_H + 40.));
        self.ai_header.history = None;
        self.toggle_history(at, window, cx);
    }

    /// A model picked in the model menu: the keys to the field after.
    pub(crate) fn pick_model(&mut self, p: Provider, model: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.set_provider(p, model, window, cx);
        self.agent_keys_to_field(window, cx);
    }

    /// A chat picked in the history.
    fn pick_chat(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.ai_header.history = None;
        self.open_chat(id, window, cx);
        self.agent_keys_to_field(window, cx);
        cx.notify();
    }

    /// The chat's title renamed in the header (a double-click on it).
    pub(crate) fn start_header_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.chat.read(cx).current_chat else { return };
        self.start_chat_rename(id, window, cx);
        self.ai_header.renaming_here = self.chat_renaming == Some(id);
        cx.notify();
    }

    /// Chat `id` renamed in the header: it's opened there first, if it
    /// isn't the one showing.
    pub(crate) fn rename_in_header(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.read(cx).current_chat != Some(id) {
            self.open_chat(id, window, cx);
        }
        if self.chat.read(cx).current_chat == Some(id) {
            self.start_header_rename(window, cx);
        }
    }

    /// One of Ollama's cloud models was chosen: the chat says, once, that
    /// the text goes to Ollama's servers.
    pub(crate) fn say_cloud(&mut self, cx: &mut Context<Self>) {
        let notice = crate::settings::OLLAMA_CLOUD_NOTICE;
        self.chat.update(cx, |c, cx| {
            if !c.agent_log.iter().any(|l| matches!(l, crate::agent_panel::Line::System(t) if t == notice)) {
                c.agent_log.push(crate::agent_panel::Line::System(notice.to_string()));
                cx.notify();
            }
        });
    }

    /// The model picker, opened at `at` (or closed): Ollama is asked for
    /// its models in the background each time it opens.
    pub(crate) fn toggle_models(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.ai_header.models_menu.take().is_some() {
            cx.notify();
            return;
        }
        self.ai_header.history = None;
        self.ai_header.models_menu = Some(at);
        self.ai_header.models = None;
        let (host, _) = crate::settings::ollama_target();
        let task = cx.background_executor().spawn(async move { crate::settings::ollama_models(&host, TAGS_TIMEOUT) });
        self.ai_header.models_task = Some(cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.ai_header.models = Some(got);
                cx.notify();
            });
        }));
        // And the AI on this Mac, if an address is set: only this Mac.
        let (host, _) = crate::settings::local_target();
        self.ai_header.local_host = host.clone();
        self.ai_header.local_models = None;
        if host.is_empty() {
            self.ai_header.local_models = Some(Err(LOCAL_NO_ADDRESS.into()));
            self.ai_header.local_task = None;
        } else {
            let task = cx.background_executor().spawn(async move { crate::local_ai::models(&host) });
            self.ai_header.local_task = Some(cx.spawn(async move |this, cx| {
                let got = task.await;
                let _ = this.update(cx, |ws, cx| {
                    ws.ai_header.local_models = Some(got);
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// Claude Code, or Ollama with `model`: saved (`ai.provider`,
    /// `ai.ollama_model`; the environment still wins), used from the next
    /// message.
    pub(crate) fn set_provider(&mut self, p: Provider, model: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.ai_header.models_menu = None;
        let cloud = p == Provider::Ollama && model.as_ref().is_some_and(|m| matches!(&self.ai_header.models, Some(Ok(list)) if list.iter().any(|x| x.name == *m && x.cloud)));
        if let Some(m) = model {
            let change = if p == Provider::Local { crate::settings::Change::LocalModel(m) } else { crate::settings::Change::OllamaModel(m) };
            // Not stored: said, and the choice doesn't take effect.
            if !self.store_setting(&change, window, cx) {
                cx.notify();
                return;
            }
        }
        if !self.store_setting(&crate::settings::Change::Provider(p), window, cx) {
            cx.notify();
            return;
        }
        if cloud {
            self.say_cloud(cx);
        }
        // The placeholder names the model: every window, as the chat is.
        self.refresh_placeholder(cx);
        let me = cx.entity_id();
        crate::shared::for_other_windows(cx, me, |ws, _, cx| ws.refresh_placeholder(cx));
        cx.notify();
    }

    /// "Ask Claude…" or "Ask qwen3:8b…", as chosen.
    pub(crate) fn refresh_placeholder(&mut self, cx: &mut Context<Self>) {
        let p = self.chat.read(cx).provider;
        self.ai_header.model = match p {
            Provider::Local => {
                let (host, model) = crate::settings::local_target();
                self.ai_header.local_host = host;
                model
            }
            _ => crate::settings::ollama_target().1,
        };
        #[cfg(feature = "openrouter")]
        if p == Provider::OpenRouter {
            self.ai_header.model = crate::settings::openrouter_target().0;
        }
        let text = crate::helper_check::composer_placeholder(p, &self.ai_header.model);
        self.agent_field.update(cx, |f, cx| f.set_placeholder(text, cx));
    }
}

/// A 28pt icon button of the header.
fn header_button(id: &'static str, name: &'static str, enabled: bool, tip: impl Into<SharedString>) -> Stateful<Div> {
    crate::design::button::icon_tool(id, name, if enabled { color::foreground() } else { color::muted_foreground() })
        .debug_selector(move || id.into())
        .when(enabled, |d| d.cursor_control().hover(|d| d.bg(color::muted())))
        .tip(tip, None)
}

/// The AI button's words, the View menu's: what a click does.
pub(crate) fn door_label(open: bool) -> &'static str {
    if open { "Hide AI Panel" } else { "Show AI Panel" }
}

/// The key beside them: the first one bound to Go to AI Panel, as drawn
/// in menus. Read, so it follows the binding.
pub(crate) fn door_key(cx: &App) -> Option<SharedString> {
    crate::shortcuts::key_of(&crate::app::FocusAgent, cx)
}

/// The AI panel's show/hide button, drawn in one place at a time. Open:
/// the header's first button, plain like its neighbours (where it stands
/// says the panel is open). Closed: in the title row's right group, as
/// the toggles there.
pub(crate) fn door(open: bool, cx: &mut Context<Workspace>) -> AnyElement {
    use crate::ui::TitleBarExt;
    let label = door_label(open);
    let (ink, wash) = if open { (color::foreground(), color::muted()) } else { (color::sidebar_text(), color::sidebar_hover()) };
    let key = door_key(cx);
    crate::design::button::icon_tool("toggle-agent", AI_ICON, ink)
        .debug_selector(|| "toggle-agent".into())
        .aria_label(label)
        .cursor_control()
        .hover(move |d| d.bg(wash))
        .no_drag()
        // In the header its press is its own, as its neighbours'.
        .when(open, |d| crate::agent_click::control(d, cx))
        .tip_keeping_name(label, key)
        .on_click(cx.listener(|ws, _, window, cx| ws.toggle_agent(window, cx)))
        .into_any_element()
}

/// The header: the AI's button · history · title · New Chat · ⋯.
pub fn header(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let (current, busy) = {
        let c = ws.chat.read(cx);
        (c.current_chat, c.busy())
    };
    let title = title_of(&ws.sh(cx).chats, current, |c| ws.chat.read(cx).shown_title(c));
    #[cfg(test)]
    crate::chat_name::drawn("header", cx.entity_id(), &title);
    let renaming = ws.ai_header.renaming_here && ws.chat_renaming.is_some() && ws.chat_renaming == current;
    let live = crate::ai_mark::live_sign(ws.live_on, ws.chat.read(cx));
    let mut p = fit(room(ws), live.is_some());
    if renaming && room(ws) < 2. * PAD + 4. * (BTN + GAP) + RENAME_MIN + if p.live { LIVE + MARK + WORD } else { 0. } {
        // The field takes the row.
        p = Parts { title: true, new_chat: false, live: false, mark: false, word: false, roomy: true };
    }
    // Its menu needs a saved chat.
    let saved = current.filter(|id| ws.sh(cx).chats.iter().any(|c| c.id == *id));
    let menu_open = saved.is_some_and(|id| ws.row_menu.is_some_and(|m| m.row == RowKey::PanelChat(id)));
    let title_slot = if renaming {
        div().flex_1().min_w_0().flex().child(crate::sidebar::rename_input(ws, cx)).into_any_element()
    } else if !p.title {
        // The gap stands for it.
        div().flex_1().ml(px(-GAP)).into_any_element()
    } else {
        div()
            .id("ai-chat-title")
            .debug_selector(|| "ai-chat-title".into())
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(shape::ui_text()))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color::foreground())
            .child(title)
            .map(|d| crate::agent_click::control(d, cx))
            .when_some(saved, |d, id| crate::context_menu::on_row(d, RowKey::PanelChat(id), cx))
            .on_click(cx.listener(|ws, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    ws.start_header_rename(window, cx);
                }
            }))
            .into_any_element()
    };
    let new_tip: SharedString = if busy { crate::app::commands::stop_first(cx).into() } else { NEW_CHAT_LABEL.into() };

    let (measured, me) = (ws.ai_header.room.clone(), cx.entity());
    // Its blank part: a click there puts the keys in the field.
    let row = crate::agent_click::watch(div(), cx)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(GAP))
        .pl(px(if p.roomy { PAD } else { PAD_TIGHT }))
        .pr(px(if p.roomy { PAD } else { 0. }))
        .mb(px(8.))
        .child(
            canvas(
                move |b, _, cx| {
                    let w = Some(f32::from(b.size.width));
                    if measured.replace(w) != w {
                        // Drawn again after this frame, with what fits.
                        cx.defer(move |cx| me.update(cx, |_, cx| cx.notify()));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(door(true, cx))
        .child(header_button("ai-history", "rotate-ccw-clock", true, "Chat history").map(|d| crate::agent_click::control(d, cx)).on_click(cx.listener(|ws, ev: &ClickEvent, window, cx| {
            ws.toggle_history(ev.position(), window, cx)
        })))
        .child(title_slot)
        // Live's state by its badge: listening, thinking, answering (`ai_mark`).
        .children(live.filter(|_| p.mark).map(|s| crate::ai_mark::live_sign_view(s, p.word, cx)))
        .when(p.live, |d| {
            d.child(
                div()
                    .debug_selector(|| "ai-live-badge".into())
                    .flex_none()
                    .px(px(6.))
                    .py(px(1.))
                    .text_size(px(shape::ui_caption()))
                    .rounded(px(999.))
                    .bg(color::destructive())
                    .text_color(color::destructive_fg())
                    .child("\u{25CF} LIVE"),
            )
        })
        .when(p.new_chat, |d| {
            d.child(header_button("ai-new-chat", NEW_CHAT_ICON, !busy, new_tip).aria_label(NEW_CHAT_LABEL).map(|d| crate::agent_click::control(d, cx)).on_click(cx.listener(move |ws, _, window, cx| {
                if !busy {
                    ws.new_chat(window, cx);
                }
            })))
        })
        .when(!renaming || p.new_chat, |d| d.child(options_button(saved, menu_open, cx)))
        .into_any_element();
    // A name this chat lost to another device, under its title, until
    // it's renamed again (losses-said.md part 4).
    match name_lost_line(ws, cx) {
        None => row,
        Some(line) => div()
            .flex_none()
            .flex()
            .flex_col()
            .child(row)
            .child(
                div()
                    .id("ai-chat-name-lost")
                    .debug_selector(|| "ai-chat-name-lost".into())
                    .flex_none()
                    .px(px(PAD))
                    .mt(px(-4.))
                    .mb(px(8.))
                    .text_size(px(shape::ui_caption()))
                    .text_color(color::muted_foreground())
                    .child(line),
            )
            .into_any_element(),
    }
}

/// Chats' names that lost to another device by clock, by chat id: said
/// in that chat's header while its name is still the kept one. Drawing
/// only: never the title the AI sees, never a chat's path line, and gone
/// when the app quits.
#[derive(Default)]
struct NamesLost(std::collections::HashMap<i64, crate::phone::ChatNameLoss>);
impl Global for NamesLost {}

/// A round's lost chat names (`after_phone_sync`); a chat's later loss
/// replaces its earlier one.
pub(crate) fn remember_names_lost(lost: Vec<crate::phone::ChatNameLoss>, cx: &mut App) {
    let names = &mut cx.default_global::<NamesLost>().0;
    for l in lost {
        names.insert(l.chat, l);
    }
}

/// The open chat's line, while its saved name is the one that was kept.
pub(crate) fn name_lost_line(ws: &Workspace, cx: &App) -> Option<String> {
    let id = ws.chat.read(cx).current_chat?;
    let l = cx.try_global::<NamesLost>()?.0.get(&id)?;
    let now = ws.sh(cx).chats.iter().find(|c| c.id == id)?;
    // Neutral: `dropped` can be this Mac's own name (the other device's
    // was later), and the event doesn't say which; `device` is always the
    // other one.
    (now.title == l.kept).then(|| format!("This chat was renamed here and on {}. The later name was kept, not \u{201C}{}\u{201D}.", l.device, l.dropped))
}

/// The chat's ⋯, off until the chat is saved. As a row's ⋯, it opens on the
/// press, and a press while its menu is open only closes it.
fn options_button(saved: Option<i64>, open: bool, cx: &mut Context<Workspace>) -> AnyElement {
    header_button("ai-chat-options", "ellipsis", saved.is_some(), "Chat Options")
        .aria_label("Chat Options")
        .map(|d| crate::agent_click::control(d, cx))
        .when(open, |d| d.bg(color::muted()))
        .when_some(saved, |d, id| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if open {
                        crate::sidebar::close_row_menu(ws, window, cx);
                    } else {
                        crate::context_menu::open_row(ws, RowKey::PanelChat(id), point(ev.position.x, ev.position.y + px(16.)), window, cx);
                    }
                }),
            )
        })
        .into_any_element()
}

/// The model chip, beside Send.
pub fn model_chip(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ws.chat.read(cx).provider;
    let label = chip_label(p, &ws.ai_header.model);
    div()
        .id("ai-model-chip")
        .debug_selector(|| "ai-model-chip".into())
        // A long local model's name gives way (cut with "…"), so the
        // send button always stays in the panel.
        .flex_shrink(1.)
        .min_w_0()
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(2.))
        .rounded(px(8.))
        .cursor_control()
        .hover(|d| d.bg(color::muted()))
        .text_size(px(shape::ui_caption()))
        .text_color(color::muted_foreground())
        .map(|d| crate::agent_click::control(d, cx))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label))
        .child(div().flex_none().child(icon("chevron-down", 12., color::muted_foreground())))
        .on_click(cx.listener(|ws, ev: &ClickEvent, _, cx| ws.toggle_models(ev.position(), cx)))
        .into_any_element()
}

/// The open popovers: the history and the model picker.
pub fn menus(ws: &Workspace, cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some(at) = ws.ai_header.history {
        out.push(hung(history_menu(ws, cx), point(at.x, at.y + px(16.)), Anchor::TopLeft));
    }
    if let Some(at) = ws.ai_header.models_menu {
        out.push(hung(models_menu(ws, cx), point(at.x, at.y - px(16.)), Anchor::BottomRight));
    }
    out
}

fn hung(menu: impl IntoElement, at: Point<Pixels>, corner: Anchor) -> AnyElement {
    deferred(anchored().position(at).anchor(corner).snap_to_window_with_margin(px(EDGE)).child(menu)).with_priority(1).into_any_element()
}

fn history_menu(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let chats = &ws.sh(cx).chats;
    let searching = chats.len() > SEARCH_PAST;
    let query = if searching { ws.ai_header.history_field.read(cx).text().to_string() } else { String::new() };
    let list = history(chats, &query, |c| ws.chat.read(cx).shown_title(c));
    let current = ws.chat.read(cx).current_chat;
    let now = crate::persistence::now();
    let mut menu = Popover::new("ai-history-menu")
        .debug_selector(|| "ai-history-menu".into())
        .w(px(280.))
        .keys_back(ws.ai_header.history_back.clone())
        .on_dismiss(cx.listener(|ws, _: &(), _, cx| {
            ws.ai_header.history = None;
            cx.notify();
        }));
    if searching {
        menu = menu.child(
            div()
                .px(px(8.))
                .py(px(6.))
                .text_size(px(shape::ui_text()))
                .text_color(color::foreground())
                .child(ws.ai_header.history_field.clone()),
        );
        menu = menu.child(MenuSeparator::new());
    }
    if list.is_empty() {
        let none = if chats.is_empty() { "No chats yet" } else { "No chat matches" };
        menu = menu.child(MenuItem::new("ai-history-none", none).disabled(true));
    }
    let rows = list.into_iter().map(|c| {
        let id = c.id;
        let title = ws.chat.read(cx).shown_title(&c);
        #[cfg(test)]
        crate::chat_name::drawn("history", cx.entity_id(), &title);
        let item = MenuItem::new(SharedString::from(format!("ai-history-{id}")), title)
            .hint(when(c.updated, now))
            .on_click(cx.listener(move |ws, _, window, cx| ws.pick_chat(id, window, cx)));
        let item = item.checked(current == Some(id));
        crate::context_menu::on_row(div().id(("ai-history-row", id as usize)), RowKey::PanelChat(id), cx).child(item)
    });
    menu.child(crate::design::scroll::vertical(div().id("ai-history-rows")).max_h(px(360.)).flex().flex_col().children(rows)).into_any_element()
}

/// The model menu's words for the AI on this Mac, when it has no models to show.
pub const LOCAL_NO_ADDRESS: &str = "Set its address in Settings \u{2192} AI";
pub const LOCAL_DOWN: &str = "Nothing answers at its address";

fn models_menu(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ws.chat.read(cx).provider;
    let model = ws.ai_header.model.clone();
    let mut menu = Popover::new("ai-models-menu").debug_selector(|| "ai-models-menu".into()).on_dismiss(cx.listener(|ws, _: &(), _, cx| {
        ws.ai_header.models_menu = None;
        cx.notify();
    }));
    // The same rows and order as "Choose an assistant" (local-ai.md §4).
    let mut last = None;
    for row in crate::assistants::rows(ws.assistants_found) {
        if last != Some(row.group) {
            if last.is_some() {
                menu = menu.child(MenuSeparator::new());
            }
            last = Some(row.group);
            let g = row.group;
            menu = menu.child(MenuItem::new(SharedString::from(format!("ai-group-{g:?}")), g.heading()).disabled(true));
        }
        match row.provider {
            Provider::Claude => {
                let claude = MenuItem::new("ai-model-claude", "Claude Code").on_click(cx.listener(|ws, _, window, cx| ws.pick_model(Provider::Claude, None, window, cx)));
                menu = menu.child(claude.checked(p == Provider::Claude));
            }
            // Its model is chosen in Settings › AI.
            #[cfg(feature = "openrouter")]
            Provider::OpenRouter => {
                let item = MenuItem::new("ai-model-openrouter", "OpenRouter").on_click(cx.listener(|ws, _, window, cx| ws.pick_model(Provider::OpenRouter, None, window, cx)));
                menu = menu.child(item.checked(p == Provider::OpenRouter));
            }
            Provider::Ollama => {
                menu = menu.child(MenuItem::new("ai-ollama-heading", "Ollama").disabled(true));
                match &ws.ai_header.models {
                    None => menu = menu.child(MenuItem::new("ai-models-asking", "Asking Ollama\u{2026}").disabled(true)),
                    Some(Err(_)) => menu = menu.child(MenuItem::new("ai-models-down", OLLAMA_DOWN).disabled(true)),
                    Some(Ok(list)) if list.is_empty() => menu = menu.child(MenuItem::new("ai-models-none", "Ollama has no models").disabled(true)),
                    Some(Ok(list)) => {
                        for m in list {
                            let name = m.name.clone();
                            let item = MenuItem::new(SharedString::from(format!("ai-model-{}", m.name)), m.name.clone())
                                .when(m.cloud, |i| i.hint(crate::settings::OLLAMA_CLOUD))
                                .on_click(cx.listener(move |ws, _, window, cx| ws.pick_model(Provider::Ollama, Some(name.clone()), window, cx)));
                            menu = menu.child(item.checked(p == Provider::Ollama && m.name == model));
                        }
                    }
                }
            }
            Provider::Local => {
                // Under its own heading.
                let name = crate::local_ai::program_name(&ws.ai_header.local_host).unwrap_or(crate::local_ai::ANY_NAME);
                menu = menu.child(MenuItem::new("ai-local-heading", name).disabled(true));
                match &ws.ai_header.local_models {
                    None => menu = menu.child(MenuItem::new("ai-local-asking", "Asking\u{2026}").disabled(true)),
                    Some(Err(e)) => menu = menu.child(MenuItem::new("ai-local-down", if e == LOCAL_NO_ADDRESS { LOCAL_NO_ADDRESS } else { LOCAL_DOWN }).disabled(true)),
                    Some(Ok(list)) if list.is_empty() => menu = menu.child(MenuItem::new("ai-local-none", "No model is loaded there").disabled(true)),
                    Some(Ok(list)) => {
                        for (i, m) in list.iter().enumerate() {
                            let pick = m.clone();
                            let item = MenuItem::new(SharedString::from(format!("ai-local-{i}")), m.clone())
                                .on_click(cx.listener(move |ws, _, window, cx| ws.pick_model(Provider::Local, Some(pick.clone()), window, cx)));
                            menu = menu.child(item.checked(p == Provider::Local && *m == model));
                        }
                    }
                }
            }
            Provider::Nobody => {}
        }
    }
    menu.child(MenuSeparator::new())
        .child(MenuItem::new("ai-models-live", "Live voice uses Claude Code").disabled(true))
        .into_any_element()
}

#[cfg(test)]
#[path = "ai_panel_header_tests.rs"]
mod tests;
