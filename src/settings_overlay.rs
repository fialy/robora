//! The ⌘, settings: a card over the window, like the search's
//! (`design::dialog`), the sections listed on the left and the selected
//! one's settings on the right; below 640pt the sections are tabs across
//! the top. ↑ ↓ move between the sections, Esc or a click outside closes.
//!
//! A setting takes effect when it's changed: a switch or a choice at once,
//! a typed value on Return, when its field loses the focus, or when the
//! card closes (if it's valid; else the error shows under it).
//!
//! The state is a [`SettingsState`], kept by a [`SettingsHost`] (the
//! Workspace), so the popup is drawn and tested without the rest of the app.

use crate::app::Provider;
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{color, dialog};
use crate::settings::{
    Accent, Appearance, BodyFont, Change, Theme, OLLAMA_TEST_TIMEOUT, OllamaEnv, Settings, Spacing, TextSize, check_device_name,
    check_ollama_host, check_port, ollama_models,
};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::HashMap;
use std::path::PathBuf;

actions!(settings_overlay, [OpenSettings, OpenShortcuts, SettingsUp, SettingsDown, CloseSettings, SettingsPageUp, SettingsPageDown, SettingsTop, SettingsBottom, SettingsSearch, SettingsNextStop, SettingsPrevStop]);

/// The key context around the card: ↑ ↓ and Esc there.
const CONTEXT: &str = "SettingsOverlay";
const SECTIONS_W: f32 = 200.;

/// The key that opens Settings, as bound below (the welcome notes name it).
pub const OPEN_KEY: &str = "cmd-,";

/// ⌘, anywhere; ↑ ↓ Esc ⌘F on the card (a field inside keeps its own ↑ ↓).
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(OPEN_KEY, OpenSettings, None),
        KeyBinding::new("up", SettingsUp, Some(CONTEXT)),
        KeyBinding::new("down", SettingsDown, Some(CONTEXT)),
        KeyBinding::new("escape", CloseSettings, Some(CONTEXT)),
        KeyBinding::new("cmd-f", SettingsSearch, Some(CONTEXT)),
        // To each ⓘ on the page, and back.
        KeyBinding::new("tab", SettingsNextStop, Some(CONTEXT)),
        KeyBinding::new("shift-tab", SettingsPrevStop, Some(CONTEXT)),
        // The page scrolls by the keys too (a field's own Home and End
        // come first while it has the keys).
        KeyBinding::new("pageup", SettingsPageUp, Some(CONTEXT)),
        KeyBinding::new("pagedown", SettingsPageDown, Some(CONTEXT)),
        KeyBinding::new("home", SettingsTop, Some(CONTEXT)),
        KeyBinding::new("end", SettingsBottom, Some(CONTEXT)),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Editor,
    Shortcuts,
    /// AI › Assistant, the AI section's first sub-page.
    Ai,
    /// AI › What it may do.
    AiMayDo,
    /// AI › Voice.
    AiVoice,
    /// AI › Look.
    AiLook,
    Sync,
    Privacy,
    Account,
    About,
}

/// The sections, in order. Another one is one entry here, and its arm in
/// `title`, `selector` and `section_body`.
pub const SECTIONS: [Section; 11] = [
    Section::Appearance,
    Section::Editor,
    Section::Shortcuts,
    Section::Ai,
    Section::AiMayDo,
    Section::AiVoice,
    Section::AiLook,
    Section::Sync,
    Section::Privacy,
    Section::Account,
    Section::About,
];

/// Accounts don't exist yet: "Sign in" is shown, and does nothing. The
/// server work turns this on (and gives `SettingsHost` a sign-in).
pub const ACCOUNTS: bool = false;

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Editor => "Editor",
            Section::Shortcuts => "Shortcuts",
            Section::Ai => "Assistant",
            Section::AiMayDo => "What it may do",
            Section::AiVoice => "Voice",
            Section::AiLook => "Look",
            Section::Sync => "Sync",
            Section::Privacy => "Privacy",
            Section::Account => "Account",
            Section::About => "About",
        }
    }

    /// Its row (or tab), for tests.
    pub fn selector(self) -> &'static str {
        match self {
            Section::Appearance => "settings-section-Appearance",
            Section::Editor => "settings-section-Editor",
            Section::Shortcuts => "settings-section-Shortcuts",
            Section::Ai => "settings-section-AI-Assistant",
            Section::AiMayDo => "settings-section-AI-MayDo",
            Section::AiVoice => "settings-section-AI-Voice",
            Section::AiLook => "settings-section-AI-Look",
            Section::Sync => "settings-section-Sync",
            Section::Privacy => "settings-section-Privacy",
            Section::Account => "settings-section-Account",
            Section::About => "settings-section-About",
        }
    }

    /// One of the AI section's sub-pages, listed under "AI".
    pub fn in_ai(self) -> bool {
        matches!(self, Section::Ai | Section::AiMayDo | Section::AiVoice | Section::AiLook)
    }

}

/// The AI section's heading in the list: not a page itself; it opens
/// Assistant.
const AI_TITLE: &str = "AI";
const AI_SELECTOR: &str = "settings-section-AI";

#[cfg(test)]
thread_local! {
    /// Tests: the labels of the rows drawn (`row`, `block`), in order.
    pub(crate) static SHOWN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Rows' names and explanations, in order.
type Named = Vec<(String, Option<String>)>;

thread_local! {
    /// While the search's list is made: each row's name and explanation,
    /// as `row` and `block` are given them.
    static INDEX: std::cell::RefCell<Option<Named>> = const { std::cell::RefCell::new(None) };
    /// The row a search's match was clicked for, and the page's scroll:
    /// the page scrolls to it when it's next drawn.
    static GO_TO: std::cell::RefCell<Option<(String, ScrollHandle)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Tests: how many times the search's list was made.
    pub(crate) static INDEXED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A setting the search can find: its page, name and explanation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub section: Section,
    pub label: String,
    pub about: Option<String>,
}

/// A setting found: `entry` into the list searched, and where the words
/// are in its name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    pub entry: usize,
    pub label_marks: Vec<std::ops::Range<usize>>,
}

/// The settings holding every word of `query` in their name, explanation
/// or page's name (an AI page's includes "AI"), any case, in order.
pub(crate) fn find(all: &[Entry], query: &str) -> Vec<Hit> {
    use learning_skills_core::search::{match_ranges, query_words};
    let words = query_words(query);
    if words.is_empty() {
        return Vec::new();
    }
    all.iter()
        .enumerate()
        .filter(|(_, e)| {
            let ai = if e.section.in_ai() { AI_TITLE } else { "" };
            let hay = format!("{}\n{}\n{}\n{ai}", e.label, e.about.as_deref().unwrap_or(""), e.section.title()).to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .map(|(entry, e)| Hit { entry, label_marks: match_ranges(&e.label, &words) })
        .collect()
}

/// Every page's settings as drawn now (Shortcuts has its own search).
fn entries<H: SettingsHost>(h: &H, window: &Window, cx: &mut Context<H>) -> Vec<Entry> {
    #[cfg(test)]
    INDEXED.with(|n| n.set(n.get() + 1));
    let mut out = Vec::new();
    for &section in SECTIONS.iter().filter(|s| **s != Section::Shortcuts) {
        INDEX.with(|i| *i.borrow_mut() = Some(Vec::new()));
        let _ = section_body(h, section, window, cx);
        let rows = INDEX.with(|i| i.borrow_mut().take()).unwrap_or_default();
        out.extend(rows.into_iter().map(|(label, about)| Entry { section, label, about }));
    }
    out
}

/// What `row` and `block` do with their name: put it in the search's list
/// while it's made; a test selector; and, for the row a match was clicked
/// for, a mark at its top that scrolls the page to it once laid out.
fn as_setting(d: Div, label: &str, about: Option<&str>) -> Div {
    INDEX.with(|i| {
        if let Some(v) = i.borrow_mut().as_mut() {
            v.push((label.to_string(), about.map(str::to_string)));
        }
    });
    let sel = format!("setting-row-{label}");
    let wanted = GO_TO.with(|g| g.borrow().as_ref().is_some_and(|(l, _)| l == label));
    d.debug_selector(move || sel.clone()).when(wanted, |d| {
        d.child(
            canvas(
                |bounds, window, _| {
                    if let Some((_, scroll)) = GO_TO.with(|g| g.borrow_mut().take()) {
                        let pane = scroll.bounds();
                        let down = bounds.origin.y - pane.origin.y - scroll.offset().y;
                        let to = (down - px(24.)).clamp(px(0.), scroll.max_offset().y);
                        scroll.set_offset(point(px(0.), -to));
                        // Drawn on the next frame: `refresh` does nothing
                        // while this one is being drawn (gpui 0.3).
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
    })
}

/// A match clicked: its page, scrolled to its row.
fn go_to<H: SettingsHost>(h: &mut H, i: usize, label: String, cx: &mut Context<H>) {
    select(h, i, cx);
    let scroll = h.settings().scroll.clone();
    GO_TO.with(|g| *g.borrow_mut() = Some((label, scroll)));
    cx.notify();
}

/// The Shortcuts match clicked: that page, searching for the same words.
fn go_to_shortcuts<H: SettingsHost>(h: &mut H, query: &str, cx: &mut Context<H>) {
    let field = h.settings().shortcuts_field.clone();
    field.update(cx, |f, cx| f.set_text(query, cx));
    if let Some(i) = SECTIONS.iter().position(|s| *s == Section::Shortcuts) {
        select(h, i, cx);
    }
    cx.notify();
}

/// What the search found, grouped by page, the words marked; a line into
/// Shortcuts' own search when it finds keys too.
fn results<H: SettingsHost>(h: &H, query: &str, window: &Window, cx: &mut Context<H>) -> AnyElement {
    let values = &h.settings().values;
    let kept = h.settings().search_index.borrow().as_ref().filter(|(v, _)| v == values).map(|(_, all)| all.clone());
    let all = kept.unwrap_or_else(|| {
        let all = entries(h, window, cx);
        *h.settings().search_index.borrow_mut() = Some((values.clone(), all.clone()));
        all
    });
    let hits = find(&all, query);
    let keys = crate::shortcuts::shown(query, cx).len();
    let mark = HighlightStyle { color: Some(color::foreground()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let mut list = div().id("settings-results").debug_selector(|| "settings-results".into()).flex().flex_col().gap(px(10.)).flex_1().min_h_0().overflow_y_scroll();
    let mut n = 0usize;
    for (si, &section) in SECTIONS.iter().enumerate() {
        let mine: Vec<&Hit> = hits.iter().filter(|hit| all[hit.entry].section == section).collect();
        if mine.is_empty() {
            continue;
        }
        let title = if section.in_ai() { format!("{AI_TITLE} \u{203a} {}", section.title()) } else { section.title().to_string() };
        let mut g = div()
            .debug_selector(move || format!("settings-results-{}", section.title()))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().px(px(10.)).text_size(px(crate::design::shape::ui_small())).font_weight(FontWeight::MEDIUM).text_color(color::muted_foreground()).child(title));
        for hit in mine {
            let label = all[hit.entry].label.clone();
            let marks: Vec<_> = hit.label_marks.iter().map(|r| (r.clone(), mark)).collect();
            let sel = format!("settings-hit-{}-{label}", section.title());
            let go = label.clone();
            g = g.child(
                div()
                    .id(("settings-hit", n))
                    .debug_selector(move || sel.clone())
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(crate::design::shape::radius()))
                    .text_size(px(crate::design::shape::ui_text()))
                    .text_color(color::muted_foreground())
                    .cursor_pointer()
                    .hover(|d| d.bg(color::sidebar_hover()))
                    .on_click(cx.listener(move |h, _, _, cx| go_to(h, si, go.clone(), cx)))
                    .child(StyledText::new(label).with_highlights(marks)),
            );
            n += 1;
        }
        list = list.child(g);
    }
    if keys > 0 {
        let q = query.to_string();
        list = list.child(
            div()
                .id("settings-hit-shortcuts")
                .debug_selector(|| "settings-hit-shortcuts".into())
                .px(px(10.))
                .py(px(4.))
                .rounded(px(crate::design::shape::radius()))
                .text_size(px(crate::design::shape::ui_text()))
                .text_color(color::link())
                .cursor_pointer()
                .hover(|d| d.bg(color::sidebar_hover()))
                .on_click(cx.listener(move |h, _, _, cx| go_to_shortcuts(h, &q, cx)))
                .child(format!("{keys} shortcut{} in Shortcuts", if keys == 1 { "" } else { "s" })),
        );
    }
    if hits.is_empty() && keys == 0 {
        list = list.child(
            div()
                .debug_selector(|| "settings-results-none".into())
                .px(px(10.))
                .text_size(px(crate::design::shape::ui_small()))
                .text_color(color::muted_foreground())
                .child("No settings match."),
        );
    }
    list.into_any_element()
}

/// The search field, on top of the sections.
fn search_box<H: SettingsHost>(h: &H, w: f32, window: &Window, cx: &mut Context<H>) -> Div {
    input(&h.settings().search_field, w, window, cx).debug_selector(|| "settings-search".into())
}

/// The fields typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    OllamaHost,
    /// The AI on this Mac's address (`local_ai`).
    LocalHost,
    Port,
    DeviceName,
    #[cfg(feature = "openrouter")]
    OpenRouterKey,
    #[cfg(feature = "openrouter")]
    OpenRouterModel,
    #[cfg(feature = "openrouter")]
    OpenRouterLimit,
}

/// The providers to choose from.
/// Every field the card watches.
const FIELDS: &[Field] = &[
    Field::OllamaHost,
    Field::LocalHost,
    Field::Port,
    Field::DeviceName,
    #[cfg(feature = "openrouter")]
    Field::OpenRouterKey,
    #[cfg(feature = "openrouter")]
    Field::OpenRouterModel,
    #[cfg(feature = "openrouter")]
    Field::OpenRouterLimit,
];

#[cfg(feature = "openrouter")]
#[path = "openrouter_settings.rs"]
pub mod openrouter_settings;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OllamaTest {
    Idle,
    Testing,
    Found(Vec<crate::settings::OllamaModel>),
    Failed(String),
}

/// Asking the AI on this Mac for its models: at the address typed, or by
/// "Look on This Mac".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalTest {
    Idle,
    Looking,
    /// Its address, and the models it has.
    Found(String, Vec<String>),
    Failed(String),
}

/// Where "Look on This Mac" asks, in turn: LM Studio's port, llama.cpp's
/// server's newer default, its older one. Only on the click.
pub const LOOK_PORTS: [u16; 3] = [1234, 9931, 8080];
pub const LOOKED_IN_VAIN: &str = "Nothing answered on this Mac at 1234, 9931 or 8080. Start the program\u{2019}s server, or type its address.";
/// Under the AI on this Mac.
pub const LOCAL_ABOUT: &str = "Your questions, and the notes the assistant reads, go to this program. Robora can\u{2019}t see what it does with them.";

#[cfg(test)]
thread_local! {
    /// The ports "Look on This Mac" asks in a test: free ones of its own,
    /// never the real programs'.
    pub static LOOK_PORTS_FOR_TESTS: std::cell::RefCell<Vec<u16>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn look_ports() -> Vec<u16> {
    #[cfg(test)]
    return LOOK_PORTS_FOR_TESTS.with(|p| p.borrow().clone());
    #[cfg(not(test))]
    LOOK_PORTS.to_vec()
}

/// The Account section's numbers (`SettingsHost::count_usage`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageState {
    /// Not asked for since the card opened.
    NotYet,
    Counting,
    Counted(crate::account::Usage),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backup {
    Idle,
    Running,
    Done(String),
    /// What's shown, and the raw error behind Copy Details.
    Failed { shown: String, details: String },
}

impl Backup {
    /// A backup that failed with `error` (`backup_db`'s words, which
    /// removes its partial copy): plain words, and the disk's action only
    /// when the disk is full; the raw error only in Copy Details.
    pub fn failed(error: &str) -> Backup {
        // `backup_db` gives text, not an error code: SQLite's words for
        // SQLITE_FULL, or the system's for ENOSPC.
        let full = error.contains("database or disk is full") || error.contains("No space left on device") || error.contains("os error 28");
        let shown = if full {
            "Couldn\u{2019}t back up, so nothing was copied. Check there\u{2019}s room on the disk, then try again."
        } else if error.contains(learning_skills_store::BACKUP_KEPT_CHANGING) {
            // The copy's time limit passed (backup-copy-bounded.md).
            "Couldn\u{2019}t back up, because the library kept changing. Try again when nothing is syncing."
        } else {
            "Couldn\u{2019}t back up, so nothing was copied. Try again in a moment."
        };
        Backup::Failed { shown: shown.into(), details: crate::feedback::details("Backing up the library", error) }
    }
}

/// A paired phone, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub last_seen: String,
}

pub struct SettingsState {
    pub open: bool,
    /// Into `SECTIONS`.
    pub section: usize,
    /// As saved, read when the card opens and kept up to date.
    pub values: Settings,
    pub env: OllamaEnv,
    pub focus: FocusHandle,
    pub host_field: Entity<TextField>,
    pub local_field: Entity<TextField>,
    pub local: LocalTest,
    pub port_field: Entity<TextField>,
    pub name_field: Entity<TextField>,
    /// Settings › Shortcuts' search.
    pub shortcuts_field: Entity<TextField>,
    /// The search across every page, on top of the sections.
    pub search_field: Entity<TextField>,
    /// What it searches, made once for the settings as they are (making
    /// it draws every page; the Account page reads the library).
    search_index: std::cell::RefCell<Option<(Settings, Vec<Entry>)>>,
    /// The ⓘ open (its key in `INFO_KEYS`), and each one's focus, so Tab
    /// reaches it.
    pub info: Option<&'static str>,
    pub info_focus: HashMap<&'static str, FocusHandle>,
    pub errors: HashMap<Field, String>,
    /// The last setting that couldn't be stored: its words, and what
    /// "Copy details" copies (`save_health`).
    not_saved: Option<(String, String)>,
    pub ollama: OllamaTest,
    pub backup: Backup,
    pub usage: UsageState,
    #[cfg(feature = "openrouter")]
    pub openrouter: openrouter_settings::Row,
    scroll: ScrollHandle,
    /// The glide's smoothed end on the page (scroll-views-settle.md).
    pub(crate) pace: crate::design::paced_scroll::PacedScroll,
    /// "Installed" in the assistant list: looked for as the card opens.
    pub assistants_found: crate::assistants::Found,
}

impl SettingsState {
    pub fn new(cx: &mut App) -> Self {
        let field = |cx: &mut App, hint: &'static str| cx.new(|cx| TextField::new(cx).placeholder(hint));
        let scroll = ScrollHandle::new();
        Self {
            open: false,
            section: 0,
            values: Settings::default(),
            env: OllamaEnv::default(),
            focus: cx.focus_handle(),
            host_field: field(cx, crate::ollama::DEFAULT_HOST),
            local_field: field(cx, "http://127.0.0.1:1234"),
            local: LocalTest::Idle,
            assistants_found: Default::default(),
            port_field: field(cx, "48000"),
            name_field: field(cx, "This Mac"),
            shortcuts_field: field(cx, "Search by name or key"),
            search_field: field(cx, "Search settings"),
            search_index: Default::default(),
            info: None,
            info_focus: INFO_KEYS.iter().map(|&k| (k, cx.focus_handle().tab_stop(true))).collect(),
            errors: HashMap::new(),
            not_saved: None,
            ollama: OllamaTest::Idle,
            backup: Backup::Idle,
            usage: UsageState::NotYet,
            #[cfg(feature = "openrouter")]
            openrouter: openrouter_settings::Row::new(cx),
            scroll: scroll.clone(),
            pace: crate::design::paced_scroll::PacedScroll::new(&scroll),
        }
    }

    fn field(&self, f: Field) -> &Entity<TextField> {
        match f {
            Field::OllamaHost => &self.host_field,
            Field::LocalHost => &self.local_field,
            Field::Port => &self.port_field,
            Field::DeviceName => &self.name_field,
            #[cfg(feature = "openrouter")]
            Field::OpenRouterKey => &self.openrouter.key_field,
            #[cfg(feature = "openrouter")]
            Field::OpenRouterModel => &self.openrouter.model_field,
            #[cfg(feature = "openrouter")]
            Field::OpenRouterLimit => &self.openrouter.limit_field,
        }
    }
}

/// What the popup needs of the view that keeps it.
pub trait SettingsHost: Sized + 'static {
    fn settings(&self) -> &SettingsState;
    fn settings_mut(&mut self) -> &mut SettingsState;
    /// The settings as saved now.
    fn load_settings(&self, cx: &App) -> Settings;
    /// `OLLAMA_HOST` and `OLLAMA_MODEL`.
    fn ollama_env(&self) -> OllamaEnv;
    /// Store `change`: first, so the page never shows what isn't stored.
    fn write_setting(&mut self, change: &Change) -> Result<(), crate::persistence::SaveFailure>;
    /// Make a stored `change` take effect.
    fn apply_setting(&mut self, change: &Change, window: &mut Window, cx: &mut Context<Self>);
    fn paired_phones(&self) -> Vec<Phone>;
    /// While sync with iPhone is on: this Mac's line and what Copy takes
    /// (`this_mac::line`).
    fn this_mac(&self, _cx: &App) -> Option<(String, String)> {
        None
    }
    fn remove_paired_phone(&mut self, id: &str, cx: &mut Context<Self>);
    fn library_path(&self) -> PathBuf;
    fn show_library(&mut self, cx: &mut Context<Self>);
    /// Start a backup; it reports in `settings_mut().backup`.
    fn back_up(&mut self, cx: &mut Context<Self>);
    /// Count the Account section's numbers off the main thread; they're
    /// put in `settings_mut().usage` when done.
    fn count_usage(&mut self, cx: &mut Context<Self>);
    /// A newer version to offer in About, if the daily check found one.
    fn update_offer(&self) -> Option<crate::update_check::Offer> {
        None
    }
    /// The card closed: the focus goes back.
    fn settings_closed(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    /// One of Ollama's cloud models was chosen: say where the text goes.
    fn cloud_model_chosen(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    /// The licences file in the app's bundle, if it's there.
    fn licences_file(&self) -> Option<PathBuf> {
        std::env::current_exe().ok().and_then(|exe| bundled_licences(&exe))
    }
    /// Open `path` in the app the system uses for it.
    fn open_file(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        cx.open_with_system(path);
    }
    /// The folder the old vault's files no note named were copied to,
    /// once there is one (vault-attachments.md).
    fn old_vault_folder(&self) -> Option<PathBuf> {
        None
    }
    /// The "Couldn't bring over" list: each line's note title (if it's in
    /// a note) and what it says. Shown on this Mac only.
    fn old_vault_left(&self, _cx: &App) -> Vec<(Option<String>, String)> {
        Vec::new()
    }
}

/// The fields' Return, Esc and focus loss, to the host. Once, with the
/// window.
pub fn watch<H: SettingsHost>(state: &SettingsState, window: &mut Window, cx: &mut Context<H>) -> Vec<Subscription> {
    let mut subs = Vec::new();
    for &f in FIELDS {
        let field = state.field(f).clone();
        subs.push(cx.subscribe_in(&field, window, move |h: &mut H, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit { .. } => commit(h, f, window, cx),
            TextFieldEvent::Cancel => close_settings(h, window, cx),
            TextFieldEvent::Changed => {}
        }));
        let focus = field.read(cx).focus_handle(cx);
        subs.push(cx.on_blur(&focus, window, move |h: &mut H, window, cx| {
            if h.settings().open {
                commit(h, f, window, cx);
            }
        }));
    }
    // The Shortcuts page's search, and the one across every page: the
    // list follows each key typed.
    for field in [state.shortcuts_field.clone(), state.search_field.clone()] {
        subs.push(cx.subscribe_in(&field, window, |h: &mut H, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Cancel => escape(h, window, cx),
            TextFieldEvent::Changed | TextFieldEvent::Submit { .. } => cx.notify(),
        }));
    }
    subs
}

/// Open the card, on `section` or the one shown last.
pub fn open_settings<H: SettingsHost>(h: &mut H, section: Option<Section>, window: &mut Window, cx: &mut Context<H>) {
    let values = h.load_settings(cx);
    let env = h.ollama_env();
    let s = h.settings_mut();
    if let Some(sec) = section {
        s.section = SECTIONS.iter().position(|&x| x == sec).unwrap_or(0);
    }
    s.open = true;
    s.info = None;
    s.search_index.take();
    if !cfg!(test) {
        s.assistants_found = crate::assistants::found();
    }
    s.errors.clear();
    s.ollama = OllamaTest::Idle;
    s.local = LocalTest::Idle;
    s.backup = Backup::Idle;
    s.usage = UsageState::NotYet;
    let texts = [
        (s.host_field.clone(), values.ollama_host.clone()),
        (s.local_field.clone(), values.local_host.clone()),
        (s.port_field.clone(), values.port.map(|p| p.to_string()).unwrap_or_default()),
        (s.name_field.clone(), values.device_name.clone()),
    ];
    s.values = values;
    s.env = env;
    let focus = s.focus.clone();
    for (field, text) in texts {
        field.update(cx, |f, cx| f.set_text(&text, cx));
    }
    window.focus(&focus, cx);
    #[cfg(feature = "openrouter")]
    openrouter_settings::opened(h, cx);
    count_if_shown(h, cx);
    cx.notify();
}

/// On the Account section, its numbers are asked for (once a card open).
fn count_if_shown<H: SettingsHost>(h: &mut H, cx: &mut Context<H>) {
    let s = h.settings_mut();
    if SECTIONS[s.section] == Section::Account && s.usage == UsageState::NotYet {
        s.usage = UsageState::Counting;
        h.count_usage(cx);
    }
}

/// Esc: the search across pages cleared first, while it has words; then
/// the card closed.
fn escape<H: SettingsHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    if let Some(key) = h.settings_mut().info.take() {
        // An ⓘ open: it closes, the keys back on it.
        if let Some(f) = h.settings().info_focus.get(key) {
            window.focus(f, cx);
        }
        cx.notify();
        return;
    }
    let field = h.settings().search_field.clone();
    if field.read(cx).text().trim().is_empty() {
        return close_settings(h, window, cx);
    }
    field.update(cx, |f, cx| f.set_text("", cx));
    cx.notify();
}

/// ⌘F: the keys to the search across pages.
fn focus_search<H: SettingsHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let f = h.settings().search_field.read(cx).focus_handle(cx);
    window.focus(&f, cx);
    cx.notify();
}

/// Close the card: what's typed and valid is saved first.
pub fn close_settings<H: SettingsHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    GO_TO.with(|g| g.borrow_mut().take());
    if !h.settings().open {
        return;
    }
    for &f in FIELDS {
        commit(h, f, window, cx);
    }
    h.settings_mut().open = false;
    h.settings_closed(window, cx);
    cx.notify();
}

/// Make `c`, if it changes anything: stored first, then shown and in
/// effect. If it can't be stored, the page shows what is (so what's in
/// force), and says so. Whether it was stored.
fn change<H: SettingsHost>(h: &mut H, c: Change, window: &mut Window, cx: &mut Context<H>) -> bool {
    let next = h.settings().values.clone().with(&c);
    if next == h.settings().values {
        return true;
    }
    if let Err(f) = h.write_setting(&c) {
        let stored = h.load_settings(cx);
        let s = h.settings_mut();
        s.values = stored;
        s.not_saved = Some((crate::save_health::setting_words(f.kind).to_string(), crate::feedback::details("Saving a setting", &f.raw)));
        cx.notify();
        return false;
    }
    let s = h.settings_mut();
    s.values = next;
    s.not_saved = None;
    h.apply_setting(&c, window, cx);
    cx.notify();
    true
}

/// The field's text, checked: saved if it's valid and new, else its error
/// shown.
fn commit<H: SettingsHost>(h: &mut H, f: Field, window: &mut Window, cx: &mut Context<H>) {
    let text = h.settings().field(f).read(cx).text().to_string();
    let checked = match f {
        Field::OllamaHost => {
            if h.settings().env.host.is_some() {
                return;
            }
            check_ollama_host(&text).map(Change::OllamaHost)
        }
        Field::LocalHost => {
            if text.trim().is_empty() {
                // Nothing typed is none (and an address can be taken away).
                Ok(Change::LocalHost(String::new()))
            } else {
                crate::local_ai::check_address(&text).map(Change::LocalHost)
            }
        }
        Field::Port => {
            if text.trim().is_empty() && h.settings().values.port.is_none() {
                return;
            }
            check_port(&text).map(Change::Port)
        }
        Field::DeviceName => check_device_name(&text).map(Change::DeviceName),
        #[cfg(feature = "openrouter")]
        Field::OpenRouterKey | Field::OpenRouterModel | Field::OpenRouterLimit => return openrouter_settings::commit(h, f, window, cx),
    };
    match checked {
        Ok(c) => {
            if h.settings_mut().errors.remove(&f).is_some() {
                cx.notify();
            }
            // Not stored: the typed text stays, and its line says so.
            if !change(h, c, window, cx) {
                h.settings_mut().errors.insert(f, crate::save_health::FIELD_NOT_SAVED.into());
            }
        }
        Err(e) => {
            h.settings_mut().errors.insert(f, e);
            cx.notify();
        }
    }
}

/// ↑ ↓: the section above or below.
fn step<H: SettingsHost>(h: &mut H, dir: isize, cx: &mut Context<H>) {
    let s = h.settings_mut();
    s.section = (s.section as isize + dir).clamp(0, SECTIONS.len() as isize - 1) as usize;
    s.scroll.set_offset(point(px(0.), px(0.)));
    // As `select`: a glide on the old page ends.
    s.pace.stop();
    count_if_shown(h, cx);
    cx.notify();
}

/// Page Up / Page Down (`pages` -1 or 1), Home and End (`None`: the top,
/// `Some(f32::MAX)` the end): the page scrolls, a little less than its
/// height at a time, so a line stays in view.
fn scroll_page<H: SettingsHost>(h: &mut H, pages: Option<f32>, cx: &mut Context<H>) {
    let s = &h.settings().scroll;
    let max = f32::from(s.max_offset().y);
    let now = -f32::from(s.offset().y);
    let to = match pages {
        None => 0.,
        Some(p) if p == f32::MAX => max,
        Some(p) => now + p * (f32::from(s.bounds().size.height) - 40.).max(40.),
    };
    s.set_offset(point(px(0.), px(-to.clamp(0., max))));
    cx.notify();
}

fn select<H: SettingsHost>(h: &mut H, i: usize, cx: &mut Context<H>) {
    // A match's scroll waiting for a row not drawn: not for this page.
    GO_TO.with(|g| g.borrow_mut().take());
    let s = h.settings_mut();
    s.info = None;
    if s.section != i {
        // Another page starts at its top, and a glide on the old one ends.
        s.scroll.set_offset(point(px(0.), px(0.)));
        s.pace.stop();
    }
    s.section = i;
    count_if_shown(h, cx);
    cx.notify();
}

/// "Another AI on this Mac": its address, Look on This Mac, its models.
fn local_block<H: SettingsHost>(s: &SettingsState, v: &Settings, window: &Window, cx: &mut Context<H>) -> gpui::Stateful<Div> {
    let mut b = block("Another AI on this Mac", Some("LM Studio, llama.cpp\u{2019}s server and the like, at an address on this Mac."))
        .id("local-ai")
        .debug_selector(|| "local-ai".into())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(input(&s.local_field, 280., window, cx))
                .child(button("local-test", "Test", cx, |h, window, cx| test_local(h, window, cx)).debug_selector(|| "local-test".into()))
                .child(button("local-look", "Look on This Mac", cx, |h, _, cx| look_on_this_mac(h, cx)).debug_selector(|| "local-look".into())),
        )
        .children(s.errors.get(&Field::LocalHost).map(|e| error("local-host-error", e)));
    b = match &s.local {
        LocalTest::Idle => b,
        LocalTest::Looking => b.child(note("Asking\u{2026}")),
        LocalTest::Failed(e) => b.child(error("local-error", e)),
        LocalTest::Found(base, m) if m.is_empty() => b.child(note(format!("{} answered, but has no model loaded.", crate::local_ai::named(base)))),
        LocalTest::Found(base, m) => b.child(note(format!("{} answered: {} model{}.", crate::local_ai::named(base), m.len(), if m.len() == 1 { "" } else { "s" }))),
    };
    if let LocalTest::Found(base, found) = &s.local {
        let base = base.clone();
        b = b.child(div().flex().flex_wrap().gap(px(6.)).children(found.iter().enumerate().map(|(i, m)| {
            let (name, base) = (m.clone(), base.clone());
            let on = *m == v.local_model;
            div()
                .id(("local-model", i))
                .debug_selector(move || format!("local-model-{i}"))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(crate::design::shape::radius()))
                .border_1()
                .border_color(if on { color::primary() } else { color::border() })
                .text_size(px(crate::design::shape::ui_small()))
                .cursor_pointer()
                .hover(|d| d.bg(color::muted()))
                .on_click(cx.listener(move |h, _, window, cx| {
                    change(h, Change::LocalHost(base.clone()), window, cx);
                    change(h, Change::LocalModel(name.clone()), window, cx);
                }))
                .child(m.clone())
        })));
    } else if !v.local_model.is_empty() {
        b = b.child(note(format!("Using {}. Test the address to choose another.", v.local_model)));
    }
    b.child(div().id("local-about").debug_selector(|| "local-about".into()).child(info(s, "local", SHORT_LOCAL, LOCAL_ABOUT, window, cx)))
}

/// Under the address, for `http://` to another computer.
pub const PLAIN_HTTP: &str = "Your text crosses your network unprotected.";

/// Where Ollama at `host` runs, as the Account section says it: "on
/// this Mac" only for this Mac itself, otherwise the address.
pub fn ollama_where(host: &str) -> String {
    if crate::helper_check::is_local(host) {
        "Ollama, on this Mac".to_string()
    } else {
        format!("Ollama, at {host}")
    }
}

/// `host` is plain `http://` to another computer.
fn plain_http(host: &str) -> bool {
    host.trim().to_ascii_lowercase().starts_with("http://") && !crate::helper_check::is_local(host.trim())
}

/// "Test": the models Ollama has, or why it can't be reached (after at
/// most `OLLAMA_TEST_TIMEOUT`), in the background.
fn test_ollama<H: SettingsHost>(h: &mut H, cx: &mut Context<H>) {
    let s = h.settings_mut();
    let host = match s.env.host.clone() {
        Some(env) => env,
        None => {
            let typed = s.host_field.read(cx).text().to_string();
            match check_ollama_host(&typed) {
                Ok(v) if v.is_empty() => crate::ollama::DEFAULT_HOST.to_string(),
                Ok(v) => v,
                Err(e) => {
                    s.ollama = OllamaTest::Failed(e);
                    cx.notify();
                    return;
                }
            }
        }
    };
    s.ollama = OllamaTest::Testing;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let got = cx.background_executor().spawn(async move { ollama_models(&host, OLLAMA_TEST_TIMEOUT) }).await;
        let _ = this.update(cx, |h: &mut H, cx| {
            h.settings_mut().ollama = match got {
                Ok(models) => OllamaTest::Found(models),
                Err(e) => OllamaTest::Failed(e),
            };
            cx.notify();
        });
    })
    .detach();
}

/// "Test" for the AI on this Mac: its models, at the address typed.
fn test_local<H: SettingsHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    commit(h, Field::LocalHost, window, cx);
    let s = h.settings_mut();
    let typed = s.local_field.read(cx).text().to_string();
    let base = match crate::local_ai::check_address(&typed) {
        Ok(b) => b,
        Err(e) => {
            s.local = LocalTest::Failed(e);
            cx.notify();
            return;
        }
    };
    s.local = LocalTest::Looking;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let got = cx.background_executor().spawn(async move { crate::local_ai::models(&base).map(|m| (base, m)) }).await;
        let _ = this.update(cx, |h: &mut H, cx| {
            h.settings_mut().local = match got {
                Ok((base, models)) => LocalTest::Found(base, models),
                Err(e) => LocalTest::Failed(e),
            };
            cx.notify();
        });
    })
    .detach();
}

/// "Look on This Mac": `LOOK_PORTS` on 127.0.0.1 in turn, the first that
/// answers with models taken as the address. Only on the click.
fn look_on_this_mac<H: SettingsHost>(h: &mut H, cx: &mut Context<H>) {
    h.settings_mut().local = LocalTest::Looking;
    cx.notify();
    let ports = look_ports();
    cx.spawn(async move |this, cx| {
        let got = cx
            .background_executor()
            .spawn(async move {
                ports.into_iter().find_map(|p| {
                    let base = format!("http://127.0.0.1:{p}");
                    crate::local_ai::models(&base).ok().map(|m| (base, m))
                })
            })
            .await;
        let _ = this.update(cx, |h: &mut H, cx| {
            match got {
                Some((base, models)) => {
                    h.settings_mut().local_field.update(cx, |f, cx| f.set_text(&base, cx));
                    h.settings_mut().local = LocalTest::Found(base, models);
                }
                None => h.settings_mut().local = LocalTest::Failed(LOOKED_IN_VAIN.into()),
            }
            cx.notify();
        });
    })
    .detach();
}

/// The card, over the whole window. A click outside it closes it.
pub fn render<H: SettingsHost>(h: &H, window: &Window, cx: &mut Context<H>) -> AnyElement {
    let s = h.settings();
    let view = window.viewport_size();
    let narrow = dialog::is_narrow(view);
    let (_, card_h) = dialog::card_size(view);
    let section = SECTIONS[s.section.min(SECTIONS.len() - 1)];

    let body = div()
        .id("settings-pane")
        .debug_selector(|| "settings-pane".into())
        .track_scroll(&s.scroll)
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(24.))
        .py(px(18.))
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child(section.title()))
        // A setting that couldn't be stored: said at the top of the page.
        .children(s.not_saved.clone().map(|(words, details)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(error("setting-not-saved", &words))
                .child(
                    div()
                        .id("setting-not-saved-copy")
                        .text_size(px(crate::design::shape::ui_small()))
                        .text_color(color::link())
                        .cursor_pointer()
                        .child("Copy details")
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(details.clone()))),
                )
        }))
        .children(section_body(h, section, window, cx))
        // Where the page ends: the tests check it can be reached.
        .child(div().debug_selector(|| "settings-end".into()).flex_none().h(px(1.)));
    // The page and its scroll bar (the app's own, over the page's right
    // edge); the sections beside it stay put.
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        // Before the page, so the offset it sets is the one the page is
        // laid out with this frame.
        .child(s.pace.element(|_, _, _| {}))
        .child(body)
        .child(crate::design::scroll::bar("settings-bar", s.scroll.clone()));

    dialog::backdrop()
        .on_mouse_down(MouseButton::Left, cx.listener(|h, _, window, cx| close_settings(h, window, cx)))
        .child(
            dialog::card("settings-card", view)
                .h(px(card_h))
                .key_context(CONTEXT)
                .track_focus(&s.focus)
                .on_action(cx.listener(|h, _: &SettingsUp, _, cx| step(h, -1, cx)))
                .on_action(cx.listener(|h, _: &SettingsDown, _, cx| step(h, 1, cx)))
                .on_action(cx.listener(|h, _: &CloseSettings, window, cx| escape(h, window, cx)))
                .on_action(cx.listener(|h, _: &SettingsSearch, window, cx| focus_search(h, window, cx)))
                .on_action(cx.listener(|_, _: &SettingsNextStop, window, cx| window.focus_next(cx)))
                .on_action(cx.listener(|_, _: &SettingsPrevStop, window, cx| window.focus_prev(cx)))
                .on_action(cx.listener(|h, _: &SettingsPageUp, _, cx| scroll_page(h, Some(-1.), cx)))
                .on_action(cx.listener(|h, _: &SettingsPageDown, _, cx| scroll_page(h, Some(1.), cx)))
                .on_action(cx.listener(|h, _: &SettingsTop, _, cx| scroll_page(h, None, cx)))
                .on_action(cx.listener(|h, _: &SettingsBottom, _, cx| scroll_page(h, Some(f32::MAX), cx)))
                .map(|card| {
                    let query = s.search_field.read(cx).text().to_string();
                    let searching = !query.trim().is_empty();
                    if narrow {
                        card.child(div().px(px(10.)).pt(px(8.)).child(search_box(h, 240., window, cx)))
                            .when(!searching, |c| c.child(tabs(s.section, cx)))
                            .when(searching, |c| c.child(div().flex().flex_col().max_h(px(220.)).py(px(8.)).border_b_1().border_color(color::border()).child(results(h, &query, window, cx))))
                            .child(div().flex().flex_1().min_h_0().child(body))
                    } else {
                        let side = div()
                            .w(px(SECTIONS_W))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .child(div().px(px(8.)).pt(px(8.)).child(search_box(h, SECTIONS_W - 16., window, cx)))
                            .child(if searching { div().flex().flex_col().flex_1().min_h_0().py(px(8.)).child(results(h, &query, window, cx)).into_any_element() } else { section_list(s.section, cx) });
                        card.child(
                            div()
                                .flex()
                                .flex_1()
                                .min_h_0()
                                .child(side)
                                .child(div().w(px(1.)).bg(color::border()))
                                .child(body),
                        )
                    }
                }),
        )
        .into_any_element()
}

fn section_list<H: SettingsHost>(selected: usize, cx: &mut Context<H>) -> AnyElement {
    div()
        .id("settings-sections")
        .debug_selector(|| "settings-sections".into())
        .w(px(SECTIONS_W))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .children(SECTIONS.iter().enumerate().flat_map(|(i, sec)| {
            let on = i == selected;
            // "AI" above its sub-pages; it opens the first.
            let heading = (*sec == Section::Ai).then(|| {
                let in_ai = SECTIONS.get(selected).is_some_and(|s| s.in_ai());
                div()
                    .id(AI_SELECTOR)
                    .debug_selector(|| AI_SELECTOR.into())
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(crate::design::shape::radius()))
                    .text_size(px(crate::design::shape::ui_text()))
                    .cursor_pointer()
                    .when(in_ai, |d| d.font_weight(FontWeight::MEDIUM))
                    .when(!in_ai, |d| d.text_color(color::muted_foreground()).hover(|d| d.bg(color::sidebar_hover())))
                    .on_click(cx.listener(move |h, _, _, cx| select(h, i, cx)))
                    .child(AI_TITLE)
                    .into_any_element()
            });
            let page = div()
                .id(sec.selector())
                .debug_selector(|| sec.selector().into())
                .px(px(10.))
                .when(sec.in_ai(), |d| d.ml(px(14.)))
                .py(px(6.))
                .rounded(px(crate::design::shape::radius()))
                .text_size(px(crate::design::shape::ui_text()))
                .cursor_pointer()
                .when(on, |d| d.bg(color::muted()).font_weight(FontWeight::MEDIUM))
                // The hover is the sidebar rows' wash, not the selected colour.
                .when(!on, |d| d.text_color(color::muted_foreground()).hover(|d| d.bg(color::sidebar_hover())))
                .on_click(cx.listener(move |h, _, _, cx| select(h, i, cx)))
                .child(sec.title())
                .into_any_element();
            heading.into_iter().chain([page])
        }))
        .into_any_element()
}

fn tabs<H: SettingsHost>(selected: usize, cx: &mut Context<H>) -> AnyElement {
    let in_ai = SECTIONS.get(selected).is_some_and(|s| s.in_ai());
    let ai = SECTIONS.iter().position(|s| *s == Section::Ai).unwrap_or(0);
    let tab = |id: &'static str, title: &'static str, on: bool, i: usize, cx: &mut Context<H>| {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(crate::design::shape::radius()))
            .text_size(px(crate::design::shape::ui_text()))
            .cursor_pointer()
            .when(on, |d| d.bg(color::muted()).font_weight(FontWeight::MEDIUM))
            // The hover is the sidebar rows' wash, not the selected colour.
            .when(!on, |d| d.text_color(color::muted_foreground()).hover(|d| d.bg(color::sidebar_hover())))
            .on_click(cx.listener(move |h, _, _, cx| select(h, i, cx)))
            .child(title)
    };
    // One tab per section, "AI" as one; its pages a second row while
    // it's open.
    let top: Vec<_> = SECTIONS
        .iter()
        .enumerate()
        .filter(|(_, sec)| !sec.in_ai() || **sec == Section::Ai)
        .map(|(i, sec)| if *sec == Section::Ai { tab(AI_SELECTOR, AI_TITLE, in_ai, ai, cx) } else { tab(sec.selector(), sec.title(), i == selected, i, cx) })
        .collect();
    let pages: Vec<_> =
        if in_ai { SECTIONS.iter().enumerate().filter(|(_, s)| s.in_ai()).map(|(i, sec)| tab(sec.selector(), sec.title(), i == selected, i, cx)).collect() } else { Vec::new() };
    div()
        .id("settings-tabs")
        .debug_selector(|| "settings-tabs".into())
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(4.))
        .px(px(10.))
        .py(px(8.))
        .border_b_1()
        .border_color(color::border())
        .child(div().id("settings-tabs-top").flex().gap(px(2.)).overflow_x_scroll().children(top))
        .when(in_ai, |d| d.child(div().id("settings-tabs-ai").flex().gap(px(2.)).overflow_x_scroll().children(pages)))
        .into_any_element()
}

// ---- the parts of a section ----

/// A setting: its name and what it does on the left, its control on the
/// right (or below, for a wide one).
fn row(label: &str, about: Option<&str>, control: impl IntoElement) -> Div {
    row_with(label, about, about.map(|a| small(a).into_any_element()), control)
}

/// `row` with `about` drawn as given (a short line and its ⓘ), `words`
/// what the search finds it by.
fn row_with(label: &str, words: Option<&str>, about: Option<AnyElement>, control: impl IntoElement) -> Div {
    #[cfg(test)]
    SHOWN.with(|s| s.borrow_mut().push(label.to_string()));
    as_setting(div(), label, words)
        .relative()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_size(px(crate::design::shape::ui_text())).child(label.to_string()))
                .children(about),
        )
        .child(div().flex_none().child(control))
}

/// The Vim row's words: its key only while one is bound.
fn vim_about(cx: &App) -> String {
    let also = crate::shortcuts::key_of(&crate::editor::vim::ToggleVim, cx).map(|key| format!(" (also {key})")).unwrap_or_default();
    format!("Normal, insert and visual modes in notes{also}.")
}

/// A wide setting: name, then its control and its notes under it.
fn block(label: &str, about: Option<&str>) -> Div {
    block_with(label, about, about.map(|a| small(a).into_any_element()))
}

/// `block` with `about` drawn as given, as `row_with`.
fn block_with(label: &str, words: Option<&str>, about: Option<AnyElement>) -> Div {
    #[cfg(test)]
    SHOWN.with(|s| s.borrow_mut().push(label.to_string()));
    as_setting(div(), label, words)
        .relative()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_size(px(crate::design::shape::ui_text())).child(label.to_string()))
        .children(about)
}

/// A setting's line of explanation.
fn small(text: &str) -> Div {
    div().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(text.to_string())
}

/// The settings drawn with a short line, their whole text behind ⓘ.
pub const INFO_KEYS: [&str; 7] = ["web", "iphone", "speak", "live-pause", "local", "openrouter-limit", "openrouter-works"];

pub const SHORT_WEB: &str = "Searches go to Anthropic and can contain words from your notes; pages open from this Mac.";
pub const SHORT_WEB_OLLAMA: &str = "Works with Claude only. With Claude, searches go to Anthropic and can contain words from your notes.";
pub const SHORT_IPHONE: &str = "Your iPhone asks this Mac\u{2019}s AI with your notes and locks; keeps the Mac awake up to 5 minutes per answer.";
pub const IPHONE_ABOUT: &str =
    "Your paired iPhone can ask this Mac\u{2019}s AI, with your notes, your locks and your questions as here. It keeps the Mac awake for at most 5 minutes per answer.";
pub const SHORT_LIVE_PAUSE: &str = "How long a quiet moment is before Live sends.";
pub const LIVE_PAUSE_ABOUT: &str =
    "In Live, what you've said goes to the assistant when you've been quiet this long. Or only when you end with \u{201C}send\u{201D} or press Return.";
pub const SHORT_SPEAK: &str = "Reads the start of the answer out loud.";
pub const SPEAK_ABOUT: &str = "When you ask with the mic, the start of the answer is read out, in the Mac's own voice. The whole answer is in the panel.";
pub const SHORT_LOCAL: &str = "Your questions and notes go to this program; Robora can\u{2019}t see what it does with them.";
/// Kept as they were: they warn (settings-page-a.md, step 4).
pub const PICTURES_ABOUT: &str = "Opening a note with a web picture tells that website your IP address. Pictures downloaded before still show.";
pub const DICTATION_ABOUT: &str = "Speech is turned into text on this Mac. Off: macOS may send the audio to Apple to recognise it.";

// Settings › Privacy, "What goes where". Each sentence names the code it
// rests on; change that code, and the sentence with it.
/// `openrouter::body`: every request carries `"zdr": true` and
/// `"data_collection": "deny"`. Asked of the providers, not checked.
#[cfg(feature = "openrouter")]
pub const GOES_WHERE_OPENROUTER: &str = "Requests to OpenRouter ask every provider to keep nothing and use nothing for training.";
/// `Settings::default`: `web_search` off, `web_ask` on (`web_pages::Web::now`,
/// `claude_bin::WEB_SETTINGS_ASK`). The model writes the search's words.
pub const GOES_WHERE_WEB: &str =
    "A web search can carry words from your notes to the search provider. Web search is off until you turn it on, and then asks before each search unless you turn that off.";
/// `video_window`: only a clicked link opens it. The web view keeps
/// nothing (`learning_skills_video::Player`, a non-persistent store), and
/// takes stay with the note (`Workspace::record_under`).
pub const GOES_WHERE_YOUTUBE: &str = "A YouTube video played in Robora comes from YouTube, which sees your IP address and what you play. It gets none of your notes or recordings.";
/// `page_window`: the sheet before a page's first question, and
/// `learning_skills_lesson::rules`, the only two hosts a page reaches. The
/// website's privacy page says the same.
pub const GOES_WHERE_PAGES: &str = "An interactive page can\u{2019}t read your notes; what you write in it goes to Anthropic only if you say yes when the page wants to ask Claude, but it loads fonts from Google without asking, which shows Google your IP address, and a badly made page could put other text in that request.";
/// `chat::claude_command`, `live::live_command`, `chat_name::command`: each
/// passes `--no-session-persistence`, none resumes a session (`no_copy_tests`).
pub const GOES_WHERE_CLAUDE: &str = "Claude Code on this Mac keeps no copy of the app\u{2019}s chats.";
/// Every copy is `cx.write_to_clipboard`: the Mac's general pasteboard,
/// with no "this Mac only" mark.
pub const GOES_WHERE_COPY: &str = "Anything you copy can reach your other Apple devices through Universal Clipboard.";
/// Nothing marks the library or its backups as left out of backups; only
/// the AI's Undo list is (`ai_undo_file::BACKUP_MARK`).
pub const GOES_WHERE_TIME_MACHINE: &str = "Time Machine backs up the app\u{2019}s folder, your notes and its backups included.";
/// `learning_skills_store::backups`: `prune_automatic` keeps the newest
/// `KEEP` of the recorded automatic backups and removes no other file;
/// Back up now (`backup_db`, "backup") is never recorded there.
pub fn goes_where_backups() -> String {
    format!("The app keeps its last {} automatic backups. Backups you make yourself stay until you remove them.", learning_skills_store::backups::KEEP)
}

#[cfg(test)]
thread_local! {
    /// Tests: each short line drawn with its ⓘ (key, line), and the text
    /// the open ⓘ shows.
    pub(crate) static SHORTS: std::cell::RefCell<Vec<(&'static str, &'static str)>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static INFO_SHOWN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The words the search finds a setting with a short line by: both.
fn info_words(short: &str, full: &str) -> String {
    format!("{short}\n{full}")
}

/// A short line, and its ⓘ: a click, or Return or Space while it has the
/// keys (Tab reaches it), shows `full` beside it; Esc or another click
/// closes it.
fn info<H: SettingsHost>(s: &SettingsState, key: &'static str, short: &'static str, full: &'static str, window: &Window, cx: &mut Context<H>) -> AnyElement {
    #[cfg(test)]
    SHORTS.with(|v| v.borrow_mut().push((key, short)));
    let open = s.info == Some(key);
    let focus = s.info_focus.get(key).cloned();
    let focused = focus.as_ref().is_some_and(|f| f.is_focused(window));
    let toggle = move |h: &mut H, window: &mut Window, cx: &mut Context<H>| {
        let s = h.settings_mut();
        s.info = if s.info == Some(key) { None } else { Some(key) };
        if let Some(f) = s.info_focus.get(key).cloned() {
            window.focus(&f, cx);
        }
        cx.notify();
    };
    let button = div()
        .id(SharedString::from(format!("info-{key}")))
        .debug_selector(move || format!("info-{key}"))
        .when_some(focus, |d, f| d.track_focus(&f))
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(crate::design::shape::ui_small()))
        .text_color(color::muted_foreground())
        .cursor_pointer()
        .hover(|d| d.bg(color::muted()))
        .when(focused, |d| d.border_1().border_color(color::primary()))
        .on_click(cx.listener(move |h, _, window, cx| toggle(h, window, cx)))
        .on_key_down(cx.listener(move |h, ev: &KeyDownEvent, window, cx| {
            if matches!(ev.keystroke.key.as_str(), "enter" | "space") && !ev.keystroke.modifiers.modified() {
                toggle(h, window, cx);
                cx.stop_propagation();
            }
        }))
        .child("\u{24d8}");
    let pop = open.then(|| {
        #[cfg(test)]
        INFO_SHOWN.with(|v| *v.borrow_mut() = Some(full.to_string()));
        deferred(
            anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.)).child(
                div()
                    .id(SharedString::from(format!("info-text-{key}")))
                    .debug_selector(move || format!("info-text-{key}"))
                    .occlude()
                    .mt(px(20.))
                    .w(px(320.))
                    .p(px(10.))
                    .rounded(px(crate::design::shape::radius()))
                    .border_1()
                    .border_color(color::border())
                    .bg(color::popover())
                    .text_color(color::foreground())
                    .text_size(px(crate::design::shape::ui_small()))
                    .whitespace_normal()
                    .child(full),
            ),
        )
        .with_priority(3)
    });
    div()
        .flex()
        .items_start()
        .gap(px(4.))
        .child(div().flex_1().min_w_0().debug_selector(move || format!("info-short-{key}")).text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(short))
        .child(div().relative().flex_none().child(button).children(pop))
        .into_any_element()
}

/// A group of settings (design A, like macOS's): its heading, then its
/// rows in a rounded box, a line between them. `n`: its place on the page,
/// for tests. Rows that aren't shown (`None`) leave no gap.
fn group(n: usize, heading: &'static str, rows: impl IntoIterator<Item = Option<AnyElement>>) -> AnyElement {
    let rows: Vec<AnyElement> = rows.into_iter().flatten().collect();
    let last = rows.len().saturating_sub(1);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .px(px(4.))
                .text_size(px(crate::design::shape::ui_small()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color::muted_foreground())
                .child(heading),
        )
        .child(
            div()
                .debug_selector(move || format!("settings-group-{n}"))
                .flex()
                .flex_col()
                .min_w_0()
                .rounded(px(crate::design::shape::radius() * 2.))
                .border_1()
                .border_color(color::border())
                .bg(color::card())
                .children(rows.into_iter().enumerate().map(|(i, r)| {
                    div().px(px(14.)).py(px(10.)).min_w_0().when(i < last, |d| d.border_b_1().border_color(color::border())).child(r)
                })),
        )
        .into_any_element()
}

#[cfg(test)]
thread_local! {
    /// Tests: the group headings drawn, in order, and the backup's lines.
    pub(crate) static HEADINGS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static BACKUP_SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A backup line, recorded for tests.
fn backup_said(text: String) -> String {
    #[cfg(test)]
    BACKUP_SAID.with(|b| b.borrow_mut().push(text.clone()));
    text
}

/// A page's rows, in order, into groups of the given sizes.
fn regroup(rows: Vec<Option<AnyElement>>, groups: &[(&'static str, usize)]) -> Vec<AnyElement> {
    #[cfg(test)]
    HEADINGS.with(|h| h.borrow_mut().extend(groups.iter().map(|g| g.0)));
    debug_assert_eq!(rows.len(), groups.iter().map(|g| g.1).sum::<usize>(), "every row is in a group");
    let mut rows = rows.into_iter();
    groups.iter().enumerate().map(|(n, &(heading, k))| group(n, heading, rows.by_ref().take(k).collect::<Vec<_>>())).collect()
}

/// The assistants as cards (design A, step 5): its name and where the text
/// goes on each; a click makes it the default (`ai.provider`), as the
/// chips did. They wrap on a narrow card.
fn assistant_cards<H: SettingsHost>(rows: &[crate::assistants::Row], provider: Provider, cx: &mut Context<H>) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .children(rows.iter().map(|r| {
            let on = r.provider == provider;
            let key = crate::assistants::key(r.provider);
            let p = r.provider;
            div()
                .id(SharedString::from(format!("provider-{key}")))
                .debug_selector(move || format!("provider-{key}"))
                .w(px(140.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(10.))
                .rounded(px(crate::design::shape::radius() * 2.))
                .border_1()
                .border_color(if on { color::primary() } else { color::border() })
                .when(on, |d| d.bg(color::muted()))
                .cursor_pointer()
                .hover(|d| d.bg(color::muted()))
                .on_click(cx.listener(move |h, _, window, cx| { change(h, Change::Provider(p), window, cx); }))
                .child(div().text_size(px(crate::design::shape::ui_text())).when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(r.name))
                .child(
                    div()
                        .debug_selector(move || format!("provider-goes-{key}"))
                        .text_size(px(crate::design::shape::ui_small()))
                        .text_color(color::muted_foreground())
                        .child(r.goes),
                )
        }))
        .into_any_element()
}

/// A switch that can't be used now: `on` as it will be, greyed.
fn switch_greyed(id: &'static str, on: bool) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w(px(32.))
        .h(px(18.))
        .flex_none()
        .rounded(px(9.))
        .p(px(2.))
        .flex()
        .bg(if on { color::primary() } else { color::input() })
        .when(on, |d| d.justify_end())
        .opacity(0.35)
        .child(div().size(px(14.)).rounded(px(7.)).bg(gpui::white()))
        .into_any_element()
}

/// What goes where when the assistant searches the web (Settings, AI).
pub const WEB_ABOUT: &str = "Searches go to Anthropic, and words from your notes can end up in one. Pages are opened from this Mac, so the website sees your internet address, and only if you typed the address yourself or a search found it. Works with Claude, not with Ollama.";
pub const WEB_ABOUT_OLLAMA: &str = "Works with Claude only, and you've chosen Ollama. With Claude: searches go to Anthropic, and words from your notes can end up in one. Pages are opened from this Mac, so the website sees your internet address, and only if you typed the address yourself or a search found it.";
pub const WEB_ASK_ABOUT: &str = "You see the exact words of a search first. Only what you see is sent, and only if you click Search.";

fn switch<H: SettingsHost>(
    id: &'static str,
    on: bool,
    cx: &mut Context<H>,
    f: impl Fn(bool) -> Change + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w(px(32.))
        .h(px(18.))
        .flex_none()
        .rounded(px(9.))
        .p(px(2.))
        .flex()
        .cursor_pointer()
        .bg(if on { color::primary() } else { color::input() })
        .when(on, |d| d.justify_end())
        .on_click(cx.listener(move |h, _, window, cx| { change(h, f(!on), window, cx); }))
        .child(div().size(px(14.)).rounded(px(7.)).bg(gpui::white()))
        .into_any_element()
}

/// Options side by side, the chosen one marked.
fn choice<H: SettingsHost, T: Copy + PartialEq + 'static>(
    options: &[(T, &'static str, &'static str)],
    chosen: T,
    cx: &mut Context<H>,
    f: impl Fn(T) -> Change + Copy + 'static,
) -> AnyElement {
    div()
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(7.))
        .when_some(crate::design::shape::control_h(), |d, h| d.h(px(h)))
        .bg(color::muted())
        .children(options.iter().map(|&(v, label, id)| {
            let on = v == chosen;
            div()
                .id(id)
                .debug_selector(move || id.into())
                .px(px(10.))
                .py(px(3.))
                .rounded(px(5.))
                .when_some(crate::design::shape::control_h_small(), |d, h| d.h(px(h)).flex().items_center())
                .text_size(px(crate::design::shape::ui_small()))
                .cursor_pointer()
                .when(on, |d| d.bg(color::popover()).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(color::muted_foreground()))
                .on_click(cx.listener(move |h, _, window, cx| { change(h, f(v), window, cx); }))
                .child(label)
        }))
        .into_any_element()
}

/// The question before a paired iPhone is removed: Cancel, then Remove,
/// as the delete questions (`app::delete_buttons`). Return presses the
/// first button and the alert gives Escape to the one called "Cancel", so
/// neither removes it. With Full Keyboard Access on, the first focus is on
/// Remove: kept so by the owner's choice (2026-12-23).
pub(crate) fn remove_phone_buttons() -> [gpui::PromptButton; 2] {
    [gpui::PromptButton::new("Cancel"), gpui::PromptButton::new("Remove")]
}

/// The phone's own name, as it sent it, cut to 60 characters with "…"
/// so a long one can't push the alert's buttons away.
pub(crate) fn shown_name(name: &str) -> String {
    let name = name.trim();
    if name.chars().count() <= 60 { name.to_string() } else { format!("{}\u{2026}", name.chars().take(59).collect::<String>().trim_end()) }
}

/// Asked first, then removed only on Remove (by its label): it stops
/// syncing with this Mac until it's paired again.
pub(crate) fn ask_remove_phone<H: SettingsHost>(_host: &mut H, id: String, name: &str, window: &mut Window, cx: &mut Context<H>) {
    let answer = window.prompt(
        gpui::PromptLevel::Warning,
        &format!("Remove \u{201C}{}\u{201D}?", shown_name(name)),
        Some("It stops syncing with this Mac until you pair it again. Its notes stay on it."),
        &remove_phone_buttons(),
        cx,
    );
    cx.spawn(async move |this, cx| {
        let chosen = answer.await.ok().and_then(|i| remove_phone_buttons().into_iter().nth(i));
        if chosen.is_some_and(|b| b.label().as_ref() == "Remove") {
            let _ = this.update(cx, |h, cx| h.remove_paired_phone(&id, cx));
        }
    })
    .detach();
}

fn button<H: SettingsHost>(
    id: impl Into<ElementId>,
    label: &str,
    cx: &mut Context<H>,
    f: impl Fn(&mut H, &mut Window, &mut Context<H>) + 'static,
) -> Stateful<Div> {
    crate::design::button::button(id, label.to_string(), crate::design::button::Kind::Secondary, true)
        .on_click(cx.listener(move |h, _, window, cx| f(h, window, cx)))
}

fn input(field: &Entity<TextField>, w: f32, window: &Window, cx: &App) -> Div {
    let focused = crate::design::text_field::has_keys(field, window, cx);
    crate::design::text_field::ring(div(), focused)
        .w(px(w))
        .when_some(crate::design::shape::control_h(), |d, h| d.h(px(h)).flex().items_center())
        .px(px(8.))
        .py(px(3.))
        .rounded(px(crate::design::shape::radius()))
        .border_1()
        .when(!focused, |d| d.border_color(color::field_edge(color::input())))
        .when_some(color::field_wash(), |d, c| d.bg(c))
        .child(field.clone())
}

/// Under "Sync with iPhone", while it's on (its hub runs): where this
/// Mac is, and Copy.
fn this_mac_line<H: SettingsHost>(h: &H, cx: &mut Context<H>) -> Option<Div> {
    let (shown, copy) = h.this_mac(cx)?;
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(note(shown).debug_selector(|| "this-mac-line".into()))
            .child(
                button("this-mac-copy", "Copy", cx, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))
                    .debug_selector(|| "this-mac-copy".into()),
            ),
    )
}

fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(text.into())
}

fn error(id: &'static str, text: &str) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .text_size(px(crate::design::shape::ui_small()))
        .text_color(color::destructive())
        .child(text.to_string())
        .into_any_element()
}

/// A theme's id in the popup (for tests).
pub fn theme_id(t: Theme) -> &'static str {
    match t {
        Theme::Default => "theme-default",
        Theme::Studio => "theme-studio",
        Theme::Paper => "theme-paper",
        Theme::Ink => "theme-ink",
    }
}

/// The Theme help line's id: one per theme (for tests).
pub fn theme_help_id(t: Theme) -> &'static str {
    match t {
        Theme::Default => "theme-help-default",
        Theme::Studio => "theme-help-studio",
        Theme::Paper => "theme-help-paper",
        Theme::Ink => "theme-help-ink",
    }
}

/// An accent's id in the popup (for tests).
pub fn accent_id(a: Accent) -> &'static str {
    match a {
        Accent::Purple => "accent-purple",
        Accent::Purpleheart => "accent-purpleheart",
        Accent::Blue => "accent-blue",
        Accent::Teal => "accent-teal",
        Accent::Green => "accent-green",
        Accent::Amber => "accent-amber",
        Accent::Rose => "accent-rose",
        Accent::Graphite => "accent-graphite",
        Accent::Clay => "accent-clay",
    }
}

/// A theme's card: a small note in its colours (a heading, a paragraph
/// with a link, a line of code, a to-do), its name under it.
fn theme_card<H: SettingsHost>(t: Theme, on: bool, cx: &mut Context<H>) -> AnyElement {
    let sw = crate::design::studio::swatch(t);
    let id = theme_id(t);
    let link = color::link();
    let line = |text: &'static str, c: Hsla| div().text_size(px(10.)).line_height(px(14.)).text_color(c).child(text);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .cursor_pointer()
        .on_click(cx.listener(move |h, _, window, cx| { change(h, Change::Theme(t), window, cx); }))
        .child(
            div()
                .w(px(168.))
                .h(px(104.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(sw.page)
                .border_2()
                .border_color(if on { color::ring() } else { sw.border })
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_size(px(crate::design::shape::ui_small())).font_weight(FontWeight::SEMIBOLD).text_color(sw.text).child("A heading"))
                .child(div().flex().gap(px(3.)).child(line("Some text with", sw.text)).child(line("a link", link)))
                .child(div().flex().child(div().px(px(3.)).rounded(px(3.)).bg(sw.code).child(line("let x = 1;", sw.text))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().size(px(8.)).rounded(px(2.)).border_1().border_color(sw.muted))
                        .child(line("A to-do", sw.muted)),
                ),
        )
        .child(
            div()
                .text_size(px(crate::design::shape::ui_small()))
                .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(color::muted_foreground()))
                .child(t.label()),
        )
        .into_any_element()
}

/// An accent's swatch: a dot in its colour (this mode's), ringed when
/// chosen, its name under it.
fn accent_swatch<H: SettingsHost>(a: Accent, on: bool, cx: &mut Context<H>) -> AnyElement {
    let (l, d, _) = a.colors();
    let fill: Hsla = rgb(if crate::theme::dark() { d } else { l }).into();
    let id = accent_id(a);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
        // At least 56; a longer name ("Purpleheart") widens its column
        // rather than wrapping.
        .min_w(px(56.))
        .cursor_pointer()
        .on_click(cx.listener(move |h, _, window, cx| { change(h, Change::Accent(a), window, cx); }))
        .child(
            div()
                .size(px(26.))
                .rounded(px(13.))
                .p(px(3.))
                .border_2()
                .border_color(if on { fill } else { gpui::transparent_black() })
                .child(div().size_full().rounded(px(9.)).bg(fill)),
        )
        .child(
            div()
                .text_size(px(crate::design::shape::ui_caption()))
                .whitespace_nowrap()
                .when(!on, |d| d.text_color(color::muted_foreground()))
                .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                .child(a.label()),
        )
        .into_any_element()
}

fn section_body<H: SettingsHost>(h: &H, section: Section, window: &Window, cx: &mut Context<H>) -> Vec<AnyElement> {
    let s = h.settings();
    let v = &s.values;
    match section {
        Section::Appearance => regroup(
            vec![
            row(
                "Mode",
                None,
                choice(
                    &[
                        (Appearance::System, Appearance::System.label(), "appearance-system"),
                        (Appearance::Light, Appearance::Light.label(), "appearance-light"),
                        (Appearance::Dark, Appearance::Dark.label(), "appearance-dark"),
                    ],
                    v.appearance,
                    cx,
                    Change::Appearance,
                ),
            )
            .into_any_element(),
            block("Theme", None)
                .child(
                    div()
                        .id(theme_help_id(v.theme))
                        .debug_selector(move || theme_help_id(v.theme).into())
                        .text_size(px(crate::design::shape::ui_small()))
                        .text_color(color::muted_foreground())
                        .child(v.theme.about()),
                )
                .child(div().flex().flex_wrap().gap(px(12.)).children(Theme::ALL.iter().map(|&t| theme_card(t, v.theme == t, cx))))
                .into_any_element(),
            block("Accent", Some("Links, buttons, switches, the caret and selected text."))
                .child(div().flex().flex_wrap().gap(px(10.)).children(Accent::ALL.iter().map(|&a| accent_swatch(a, v.accent == a, cx))))
                .into_any_element(),
            row(
                "Fade menus and popovers",
                Some("Off: menus, lists and messages appear and go at once."),
                switch("setting-fades", v.fades, cx, Change::Fades),
            )
            .into_any_element(),
            // From Editor (settings-page-a.md, 2b): it covers Settings and
            // the AI panel too now, not only notes.
            row(
                "Smooth glide ends",
                Some("Smooths only the end of a trackpad glide, where it slows to a stop. Off: scrolling as before."),
                switch("setting-paced-scroll", v.paced_scroll, cx, Change::PacedScroll),
            )
            .into_any_element(),
            ]
            .into_iter()
            .map(Some)
            .collect(),
            &[("Theme and colours", 3), ("Motion", 2)],
        ),
        Section::Shortcuts => {
            let query = s.shortcuts_field.read(cx).text().to_string();
            // The example is search's own key, drawn and as typed.
            let example = crate::shortcuts::key_of_command("search.open", None, cx)
                .zip(crate::shortcuts::typed_key_of_command("search.open", cx))
                .map(|(drawn, typed)| format!(" ({drawn}, {typed})"))
                .unwrap_or_default();
            std::iter::once(
                block("Shortcuts", Some(&format!("Every key the app has, read only. Search by a name or a key{example}. Letters as on a US keyboard.")))
                    .child(input(&s.shortcuts_field, 320., window, cx).debug_selector(|| "shortcuts-search".into()))
                    .into_any_element(),
            )
            .chain(crate::shortcuts::groups(&query, cx))
            .collect()
        }
        Section::Editor => {
            let size_ids = ["text-size-small", "text-size-default", "text-size-large", "text-size-larger"];
            let sizes: Vec<_> = TextSize::ALL.iter().zip(size_ids).map(|(&t, id)| (t, t.label(), id)).collect();
            let font_ids = ["font-system", "font-serif", "font-mono"];
            let fonts: Vec<_> = BodyFont::ALL.iter().zip(font_ids).map(|(&f, id)| (f, f.label(), id)).collect();
            let spacing_ids = ["spacing-compact", "spacing-default", "spacing-relaxed"];
            let spacings: Vec<_> = Spacing::ALL.iter().zip(spacing_ids).map(|(&sp, id)| (sp, sp.label(), id)).collect();
            let rows: Vec<AnyElement> = vec![
                row("Text size", Some("Headings and code grow with it."), choice(&sizes, v.look.size, cx, Change::TextSize)).into_any_element(),
                row("Font", Some("For the note's text; code is always mono."), choice(&fonts, v.look.font, cx, Change::BodyFont)).into_any_element(),
                row("Line spacing", None, choice(&spacings, v.look.spacing, cx, Change::Spacing)).into_any_element(),
                row(
                    "Width",
                    Some("Reading width keeps lines to about 720 points."),
                    choice(&[(false, "Reading width", "width-reading"), (true, "Full width", "width-full")], v.full_width, cx, Change::FullWidth),
                )
                .into_any_element(),
                row(
                    "Long code lines",
                    None,
                    choice(&[(false, "Scroll sideways", "code-scroll"), (true, "Wrap", "code-wrap")], v.look.code_wrap, cx, Change::CodeWrap),
                )
                .into_any_element(),
                row("Check spelling", Some("Misspelled words are underlined in notes."), switch("setting-spelling", v.spelling, cx, Change::Spelling))
                    .into_any_element(),
                row("Vim keys", Some(&vim_about(cx)), switch("setting-vim", v.vim, cx, Change::Vim))
                    .into_any_element(),
            ]
            .into_iter()
            .chain([row(
                "Drag Blocks to Move Them",
                Some("Shows a handle beside each block, and lets a picture be dragged by itself."),
                switch("setting-block-drag", v.block_drag, cx, Change::BlockDrag),
            )
            .into_any_element()])
            .collect();
            regroup(rows.into_iter().map(Some).collect(), &[("Text", 5), ("Typing", 2), ("Moving around", 1)])
        }
        Section::Ai => {
            // The same assistants and order as "Choose an assistant"
            // (local-ai.md §4), as cards, each saying where the text goes.
            let rows = crate::assistants::rows(s.assistants_found);
            let chosen = rows.iter().any(|r| r.provider == v.provider);
            let words = rows.iter().map(|r| format!("{}: {}", r.name, r.goes)).collect::<Vec<_>>().join("\n");
            // Built first, as it's drawn first (tests list rows as built).
            let provider = block_with(
                "Default provider",
                Some(&words),
                (!chosen).then(|| small(crate::helper_check::CHOOSE_FIRST).into_any_element()),
            )
            .child(assistant_cards(&rows, v.provider, cx))
            .into_any_element();
            let env_host = s.env.host.clone();
            let env_model = s.env.model.clone();
            let model = s.env.model(v);
            let mut host = block("Ollama address", Some("Where Ollama runs: this Mac, or another computer on your network."))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(match &env_host {
                            Some(e) => note(format!("{e} (set by OLLAMA_HOST)")).into_any_element(),
                            None => input(&s.host_field, 280., window, cx).into_any_element(),
                        })
                        .child(button("ollama-test", "Test", cx, |h, _, cx| test_ollama(h, cx)).debug_selector(|| "ollama-test".into())),
                )
                .children(s.errors.get(&Field::OllamaHost).map(|e| error("ollama-host-error", e)))
                .children(plain_http(&env_host.clone().unwrap_or_else(|| s.host_field.read(cx).text().to_string())).then(|| {
                    note(PLAIN_HTTP).id("ollama-plain-http").debug_selector(|| "ollama-plain-http".into())
                }));
            host = match &s.ollama {
                OllamaTest::Idle => host,
                OllamaTest::Testing => host.child(note("Testing…")),
                OllamaTest::Failed(e) => host.child(error("ollama-error", e)),
                OllamaTest::Found(m) if m.is_empty() => host.child(note("Ollama answered, but has no models yet (ollama pull …).")),
                OllamaTest::Found(m) => host.child(note(format!("Ollama answered: {} model{}.", m.len(), if m.len() == 1 { "" } else { "s" }))),
            };
            let mut models = block("Ollama model", None).child(match &env_model {
                Some(_) => note(format!("{model} (set by OLLAMA_MODEL)")),
                None => note(format!("Using {model}. Test the address to choose another.")),
            });
            if let (None, OllamaTest::Found(found)) = (&env_model, &s.ollama) {
                models = models.child(div().flex().flex_wrap().gap(px(6.)).children(found.iter().enumerate().map(|(i, m)| {
                    let name = m.name.clone();
                    let cloud = m.cloud;
                    let on = m.name == model;
                    div()
                        .id(("ollama-model", i))
                        .debug_selector(move || format!("ollama-model-{i}"))
                        .flex()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(crate::design::shape::radius()))
                        .border_1()
                        .border_color(if on { color::primary() } else { color::border() })
                        .text_size(px(crate::design::shape::ui_small()))
                        .cursor_pointer()
                        .hover(|d| d.bg(color::muted()))
                        .on_click(cx.listener(move |h, _, window, cx| {
                            change(h, Change::OllamaModel(name.clone()), window, cx);
                            if cloud {
                                h.cloud_model_chosen(window, cx);
                            }
                        }))
                        .child(m.name.clone())
                        .when(cloud, |d| {
                            d.child(div().debug_selector(move || format!("ollama-cloud-{i}")).text_color(color::muted_foreground()).child(crate::settings::OLLAMA_CLOUD))
                        })
                })));
            }
            let privacy = (v.provider == Provider::Claude).then(|| {
                div()
                    .id("provider-claude-privacy")
                    .debug_selector(|| "provider-claude-privacy".into())
                    .text_size(px(crate::design::shape::ui_small()))
                    .text_color(color::muted_foreground())
                    .child(format!("{} ", crate::assistants::CLAUDE_TRAINING))
                    .child(div().text_color(color::link()).cursor_pointer().hover(|d| d.underline()).child("Your Claude privacy settings"))
                    .on_click(|_, _, cx| cx.open_url(crate::assistants::CLAUDE_PRIVACY_URL))
            });
            // OpenRouter chosen: its sentence, where Claude's line is.
            #[cfg(feature = "openrouter")]
            let privacy = privacy.or_else(|| {
                (v.provider == Provider::OpenRouter).then(|| {
                    div()
                        .id("provider-openrouter-privacy")
                        .debug_selector(|| "provider-openrouter-privacy".into())
                        .text_size(px(crate::design::shape::ui_small()))
                        .text_color(color::muted_foreground())
                        .child(GOES_WHERE_OPENROUTER)
                })
            });
            // Under either: to Settings › Privacy, "What goes where".
            let goes_where = privacy.is_some().then(|| {
                div().flex().text_size(px(crate::design::shape::ui_small())).child(
                    div()
                        .id("provider-what-goes-where")
                        .debug_selector(|| "provider-what-goes-where".into())
                        .text_color(color::link())
                        .cursor_pointer()
                        .hover(|d| d.underline())
                        .child("What goes where")
                        .on_click(cx.listener(|h, _, _, cx| {
                            if let Some(i) = SECTIONS.iter().position(|s| *s == Section::Privacy) {
                                select(h, i, cx);
                            }
                        })),
                )
            });
            let rows = vec![
                Some(provider),
                privacy.map(|p| p.into_any_element()),
                goes_where.map(|g| g.into_any_element()),
                Some(host.into_any_element()),
                Some(models.into_any_element()),
                #[cfg(feature = "openrouter")]
                (v.provider == Provider::OpenRouter).then(|| div().flex().flex_col().gap(px(16.)).children(openrouter_settings::rows(s, window, cx)).into_any_element()),
                // Its setup, while it's the one chosen.
                (v.provider == Provider::Local).then(|| local_block(s, v, window, cx).into_any_element()),
            ];
            let n = rows.len();
            regroup(rows, &[("Who answers", n)])
        }
        Section::AiMayDo => regroup(
            vec![
                row(
                    "What the assistant may change",
                    Some("It always asks before it deletes a note."),
                    choice(
                        &[
                            (crate::settings::Trust::ReadOnly, "Nothing", "trust-read-only"),
                            (crate::settings::Trust::AskEach, "Ask each time", "trust-ask"),
                            (crate::settings::Trust::EditsAllowed, "Edits", "trust-edits"),
                        ],
                        v.trust,
                        cx,
                        Change::Trust,
                    ),
                )
                .into_any_element(),
                note(crate::ai_lock_ui::SETTINGS_NOTE).into_any_element(),
                {
                    let (short, full) = if v.provider == Provider::Ollama { (SHORT_WEB_OLLAMA, WEB_ABOUT_OLLAMA) } else { (SHORT_WEB, WEB_ABOUT) };
                    row_with(
                        "Let the assistant search the web",
                        Some(&info_words(short, full)),
                        Some(info(s, "web", short, full, window, cx)),
                        switch("setting-web-search", v.web_search, cx, Change::WebSearch),
                    )
                    .into_any_element()
                },
                row(
                    "Ask before each web search",
                    Some(WEB_ASK_ABOUT),
                    if v.web_search { switch("setting-web-ask", v.web_ask, cx, Change::WebAsk) } else { switch_greyed("setting-web-ask", v.web_ask) },
                )
                .when(!v.web_search, |d| d.text_color(color::muted_foreground()))
                .into_any_element(),
                {
                    let paired = !h.paired_phones().is_empty();
                    let control = if paired {
                        switch("setting-relay", crate::ai_relay::relay_shown_on(v, true), cx, Change::Relay)
                    } else {
                        // Off, and greyed, until a phone is paired.
                        div().id("setting-relay").debug_selector(|| "setting-relay".into()).w(px(32.)).h(px(18.)).flex_none().rounded(px(9.)).bg(color::input()).opacity(0.5).into_any_element()
                    };
                    let label = "Let my iPhone use this Mac\u{2019}s AI";
                    if paired {
                        row_with(label, Some(&info_words(SHORT_IPHONE, IPHONE_ABOUT)), Some(info(s, "iphone", SHORT_IPHONE, IPHONE_ABOUT, window, cx)), control).into_any_element()
                    } else {
                        row(label, Some("Pair your iPhone first (Settings \u{203A} Sync)."), control).into_any_element()
                    }
                },
            ]
            .into_iter()
            .map(Some)
            .collect(),
            &[("Changes", 2), ("The web", 2), ("On your iPhone", 1)],
        ),
        Section::AiVoice => {
            // Push-to-talk's key, as bound.
            let talk_key = crate::shortcuts::key_of_command("voice.push_to_talk", None, cx);
            regroup(
            vec![
                row_with(
                    "Speak replies to spoken questions",
                    Some(&info_words(SHORT_SPEAK, SPEAK_ABOUT)),
                    Some(info(s, "speak", SHORT_SPEAK, SPEAK_ABOUT, window, cx)),
                    switch("setting-speak-replies", v.speak_replies, cx, Change::SpeakReplies),
                )
                .into_any_element(),
                row(
                    &talk_key.as_ref().map_or_else(|| "Push-to-talk".to_string(), |key| format!("Hold {key} to")),
                    Some("Hold the keys while you speak. Dictated words go in the note at the cursor."),
                    choice(
                        &[
                            (crate::voice_commands::Target::Ai, "Talk to the assistant", "ptt-target-ai"),
                            (crate::voice_commands::Target::Note, "Dictate into the note", "ptt-target-note"),
                        ],
                        v.ptt_target,
                        cx,
                        Change::PttTarget,
                    ),
                )
                .into_any_element(),
                row_with(
                    "Live sends after a pause of",
                    Some(&info_words(SHORT_LIVE_PAUSE, LIVE_PAUSE_ABOUT)),
                    Some(info(s, "live-pause", SHORT_LIVE_PAUSE, LIVE_PAUSE_ABOUT, window, cx)),
                    choice(
                        &[
                            (crate::live_pause::Pause::Secs1_2, "1.2 s", "live-pause-1-2"),
                            (crate::live_pause::Pause::Secs2, "2 s", "live-pause-2"),
                            (crate::live_pause::Pause::Secs3, "3 s", "live-pause-3"),
                            (crate::live_pause::Pause::OnlyOnSend, "Only when I say Send or press Return", "live-pause-send"),
                        ],
                        v.live_pause,
                        cx,
                        Change::LivePause,
                    ),
                )
                .into_any_element(),
                row(
                    "Spoken quiz",
                    Some(&match crate::shortcuts::key_of(&crate::app::StopAi, cx) {
                        Some(key) => format!("How many questions “Quiz Me Out Loud” asks. Say “stop” or press {key} to end it sooner."),
                        None => "How many questions “Quiz Me Out Loud” asks. Say “stop” to end it sooner.".to_string(),
                    }),
                    choice(
                        &[
                            (crate::settings::QuizLength::Five, "5", "quiz-length-5"),
                            (crate::settings::QuizLength::Ten, "10", "quiz-length-10"),
                            (crate::settings::QuizLength::UntilStopped, "Until I stop", "quiz-length-until"),
                        ],
                        v.quiz_length,
                        cx,
                        Change::QuizLength,
                    ),
                )
                .into_any_element(),
                // Moved from Privacy (settings-page-a.md, 2a): the mic, Live
                // and the spoken quiz use it.
                row(
                    "Speech language",
                    Some(&match &talk_key {
                        Some(key) => format!("The language the mic listens in: the dictation button, Live, the spoken quiz and {key}."),
                        None => "The language the mic listens in: the dictation button, Live and the spoken quiz.".to_string(),
                    }),
                    choice(
                        &[
                            (crate::settings::SpeechLanguage::System, "Same as this Mac", "speech-language-system"),
                            (crate::settings::SpeechLanguage::EnUs, "English (US)", "speech-language-en-us"),
                            (crate::settings::SpeechLanguage::EnGb, "English (UK)", "speech-language-en-gb"),
                            (crate::settings::SpeechLanguage::Nl, "Nederlands", "speech-language-nl"),
                        ],
                        v.speech_language,
                        cx,
                        Change::SpeechLanguage,
                    ),
                )
                .into_any_element(),
            ]
            .into_iter()
            .map(Some)
            .collect(),
            &[("Speaking", 4), ("Language", 1)],
            )
        }
        Section::AiLook => regroup(
            vec![
                row(
                    "Rings in the accent colour",
                    Some("The rings that turn while the assistant works, in your accent instead of the icon's colours."),
                    switch("setting-rings-accent", v.rings_accent, cx, Change::RingsAccent),
                )
                .into_any_element(),
                row(
                    "Show the AI\u{2019}s steps",
                    Some("While it works: one line with what it does now and how many steps so far, or that and its last two steps."),
                    {
                        use crate::live_steps::Look;
                        choice(&[(Look::OneLine, "One line", "setting-steps-line"), (Look::LastThree, "Last three", "setting-steps-three")], v.steps_look, cx, Change::StepsLook)
                    },
                )
                .into_any_element(),
            ]
            .into_iter()
            .map(Some)
            .collect(),
            &[("While it works", 2)],
        ),
        Section::Sync => {
            let phones = h.paired_phones();
            let list = if phones.is_empty() {
                note(crate::phone::NO_PHONE).into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .children(phones.into_iter().enumerate().map(|(i, p)| {
                        let id = p.id.clone();
                        let name = p.name.clone();
                        let sel: &'static str = match i {
                            0 => "phone-remove-0",
                            1 => "phone-remove-1",
                            _ => "phone-remove",
                        };
                        crate::phone::paired_row(
                            p.name,
                            p.last_seen,
                            button(("phone-remove", i), "Remove", cx, move |h, window, cx| ask_remove_phone(h, id.clone(), &name, window, cx)).debug_selector(move || sel.into()),
                        )
                    }))
                    .into_any_element()
            };
            let rows: Vec<AnyElement> = vec![
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(row("Sync with iPhone", Some("Your iPhone and Neovim sync with this Mac on your network."), switch("setting-phone-sync", v.phone_sync, cx, Change::PhoneSync)))
                    .children(this_mac_line(h, cx))
                    .into_any_element(),
                block("Port", Some("Your iPhone finds the Mac by itself; change this only if the port is taken."))
                    .child(input(&s.port_field, 100., window, cx))
                    .children(s.errors.get(&Field::Port).map(|e| error("port-error", e)))
                    .into_any_element(),
                block("This Mac is called", Some("Other devices show it, as in “also edited on …”."))
                    .child(input(&s.name_field, 240., window, cx))
                    .children(s.errors.get(&Field::DeviceName).map(|e| error("name-error", e)))
                    .into_any_element(),
                block("Paired iPhones", None).child(list).into_any_element(),
            ];
            regroup(rows.into_iter().map(Some).collect(), &[("This Mac", 3), ("Devices", 1)])
        }
        Section::Privacy => regroup(
            vec![
            row(
                "Load pictures from the web",
                Some(PICTURES_ABOUT),
                switch("setting-web-pictures", v.web_pictures, cx, Change::WebPictures),
            )
            .into_any_element(),
            row(
                "Dictation on this Mac only",
                Some(DICTATION_ABOUT),
                switch("setting-dictation-on-device", v.dictation_on_device, cx, Change::DictationOnDevice),
            )
            .into_any_element(),
            block("The AI\u{2019}s Undo list", Some(crate::ai_undo_file::PRIVACY_LINE)).debug_selector(|| "privacy-ai-undo".into()).into_any_element(),
            #[cfg(feature = "openrouter")]
            block("OpenRouter", Some(GOES_WHERE_OPENROUTER)).debug_selector(|| "privacy-openrouter".into()).into_any_element(),
            block("Web search", Some(GOES_WHERE_WEB)).debug_selector(|| "privacy-web".into()).into_any_element(),
            block("YouTube", Some(GOES_WHERE_YOUTUBE)).debug_selector(|| "privacy-youtube".into()).into_any_element(),
            block("Interactive pages", Some(GOES_WHERE_PAGES)).debug_selector(|| "privacy-pages".into()).into_any_element(),
            block("Claude Code", Some(GOES_WHERE_CLAUDE)).debug_selector(|| "privacy-claude".into()).into_any_element(),
            block("Copying", Some(GOES_WHERE_COPY)).debug_selector(|| "privacy-copy".into()).into_any_element(),
            block("Time Machine", Some(GOES_WHERE_TIME_MACHINE)).debug_selector(|| "privacy-time-machine".into()).into_any_element(),
            block("Backups", Some(&goes_where_backups())).debug_selector(|| "privacy-backups".into()).into_any_element(),
            ]
            .into_iter()
            .map(Some)
            .collect(),
            &[("Pictures", 1), ("Speech", 1), ("AI", 1), ("What goes where", if cfg!(feature = "openrouter") { 8 } else { 7 })],
        ),
        Section::Account => {
            let ai = match v.provider {
                Provider::Claude => "Claude Code, on this Mac".to_string(),
                #[cfg(feature = "openrouter")]
                Provider::OpenRouter => format!("OpenRouter (your own build): {}", crate::settings::openrouter_target().0),
                Provider::Ollama => {
                    ollama_where(&s.env.host(v))
                }
                Provider::Local => format!("{}, on this Mac", crate::local_ai::named(&v.local_host)),
                Provider::Nobody => "None chosen yet".to_string(),
            };
            let usage = match &s.usage {
                UsageState::Counted(u) => {
                    let line = |id: &'static str, label: &str, value: String| {
                        row(label, None, note(value)).id(id).debug_selector(move || id.into()).into_any_element()
                    };
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(line("usage-notes", "Notes", u.notes.to_string()))
                        .child(line("usage-library", "Library", crate::account::fmt_bytes(u.library_bytes)))
                        .child(line(
                            "usage-pictures",
                            "Pictures",
                            format!("{}, {}", u.pictures, crate::account::fmt_bytes(u.picture_bytes)),
                        ))
                        .child(line("usage-study", "Study time this month (all your devices)", crate::study::fmt_duration(u.study_secs)))
                        .into_any_element()
                }
                _ => note("…").id("usage-counting").debug_selector(|| "usage-counting".into()).into_any_element(),
            };
            let sign_in = div()
                .id("sign-in")
                .debug_selector(|| "sign-in".into())
                .flex_none()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(crate::design::shape::radius()))
                .border_1()
                .border_color(color::border())
                .text_size(px(crate::design::shape::ui_small()))
                .when(!ACCOUNTS, |d| d.text_color(color::muted_foreground()).opacity(0.6))
                .child("Sign in");
            let rows: Vec<AnyElement> = vec![
                row(
                    "Not signed in",
                    Some("Your notes are stored on this Mac and sync with your own devices over your Wi-Fi."),
                    div(),
                )
                .id("account-status")
                .debug_selector(|| "account-status".into())
                .into_any_element(),
                row("Plan", None, note("Local: free")).id("account-plan").debug_selector(|| "account-plan".into()).into_any_element(),
                block("Usage", None).child(usage).into_any_element(),
                row("AI", None, note(ai))
                    .id("account-ai")
                    .debug_selector(|| "account-ai".into())
                    .into_any_element(),
                block("Account", Some(ACCOUNT_LATER))
                    .child(div().flex().child(sign_in))
                    .into_any_element(),
            ];
            regroup(rows.into_iter().map(Some).collect(), &[("Account", 5)])
        }
        Section::About => {
            let path = h.library_path();
            let backup = match &s.backup {
                Backup::Idle => None,
                Backup::Running => Some(note(backup_said("Backing up…".into())).into_any_element()),
                Backup::Done(p) => Some(note(backup_said(format!("Saved as {p}"))).into_any_element()),
                Backup::Failed { shown, details } => {
                    let details = details.clone();
                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(error("backup-error", &backup_said(shown.clone())))
                            .child(
                                div()
                                    .id("backup-copy-details")
                                    .debug_selector(|| "backup-copy-details".into())
                                    .text_size(px(crate::design::shape::ui_small()))
                                    .text_color(color::link())
                                    .cursor_pointer()
                                    .child(backup_said("Copy Details".into()))
                                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(details.clone()))),
                            )
                            .into_any_element(),
                    )
                }
            };
            let update = h.update_offer().map(|o| {
                let (title, detail, url) = update_words(o);
                block(&title, None)
                    .debug_selector(|| "about-update".into())
                    .children(detail.map(note))
                    .child(div().flex().child(button("download-update", DOWNLOAD, cx, move |_, _, cx| cx.open_url(&url))))
                    .into_any_element()
            });
            // The library first (settings-page-a.md, 2c): where it is, and
            // Back up now, with its words as they were.
            let mut library = vec![
                block("Library", None)
                    .child(note(path.display().to_string()))
                    .child(div().flex().child(button("show-library", "Show in Finder", cx, |h, _, cx| h.show_library(cx))))
                    .into_any_element(),
                block("Back up now", Some("A copy of the library, next to it, named with today's date and time."))
                    .child(div().flex().child(button("back-up", "Back up now", cx, |h, _, cx| h.back_up(cx)).debug_selector(|| "back-up-button".into())))
                    .children(backup)
                    .into_any_element(),
            ];
            let mut rows = vec![row("Version", None, note(version_text()).debug_selector(|| "about-version".into())).into_any_element()];
            let licences = block("Licences", Some(LICENCES_ABOUT)).id("about-licences").debug_selector(|| "about-licences".into());
            let licences = match h.licences_file() {
                Some(p) => licences.child(div().flex().child(
                    button("show-licences", "Show Licences", cx, move |h, _, cx| h.open_file(&p, cx)).debug_selector(|| "show-licences".into()),
                )),
                None => licences.child(note(LICENCES_MISSING).debug_selector(|| "licences-missing".into())),
            };
            rows.push(licences.into_any_element());
            // The old vault's files and what didn't come over: the library's
            // too, after Back up now.
            if let Some(folder) = h.old_vault_folder() {
                library.push(
                    block("Files from the old vault", Some("The vault's files no note named, as they were, to look at or drag into a note."))
                        .debug_selector(|| "about-old-vault".into())
                        .child(div().flex().child(button("show-old-vault", "Show in Finder", cx, move |h, _, cx| h.open_file(&folder, cx)).debug_selector(|| "show-old-vault".into())))
                        .into_any_element(),
                );
            }
            let left = h.old_vault_left(cx);
            if !left.is_empty() {
                let n = left.len();
                library.push(
                    block("Couldn't bring over", Some(&format!("{n} of the old vault's links didn't come into the library. They're still in their notes as text.")))
                        .debug_selector(|| "about-not-brought".into())
                        .children(left.into_iter().enumerate().map(|(i, (title, line))| {
                            let id = format!("not-brought-{i}");
                            note(match title {
                                Some(t) => format!("{t}: {line}"),
                                None => line,
                            })
                            .debug_selector(move || id.clone())
                        }))
                        .into_any_element(),
                );
            }
            rows.splice(1..1, update);
            let (l, n) = (library.len(), rows.len());
            regroup(library.into_iter().chain(rows).map(Some).collect(), &[("Library", l), ("Robora", n)])
        }
    }
}

/// About › Licences.
pub(crate) const LICENCES_ABOUT: &str = "The licences of the code and icons this app is built with.";

/// A build that isn't a bundle (`cargo run`) has no notices file.
pub(crate) const LICENCES_MISSING: &str = "In the built app only (scripts/release.sh writes them). THIRD_PARTY.md in the source has the icons and Quiet.md.";

/// The notices file `scripts/release.sh` puts beside the binary `exe`:
/// `Robora.app/Contents/Resources/Licences.txt`.
pub fn bundled_licences(exe: &std::path::Path) -> Option<PathBuf> {
    let p = exe.parent()?.parent()?.join("Resources").join("Licences.txt");
    p.is_file().then_some(p)
}

/// Settings › Account, until accounts exist (no selling).
pub(crate) const ACCOUNT_LATER: &str = "Accounts are coming later. Your notes stay on this Mac either way.";

/// The update's button: it only opens the link in the browser.
pub(crate) const DOWNLOAD: &str = "Download";

/// About's words for an update found: its title, the line under it, and
/// the link the button opens.
pub(crate) fn update_words(o: crate::update_check::Offer) -> (String, Option<String>, String) {
    use crate::update_check::Offer;
    match o {
        Offer::Update { version, url, notes } => (format!("Version {version} is available"), (!notes.is_empty()).then_some(notes), url),
        // Nothing stops working today: no claim that sync stops.
        Offer::Unsupported { version, url } => (
            format!("Update to version {version}"),
            Some("This version is no longer supported. Your notes are safe on this Mac.".into()),
            url,
        ),
    }
}

/// About's version: the one the app was built as (Cargo.toml's, the
/// same the update check and the .app's Info.plist use).
pub(crate) fn version_text() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
#[path = "settings_overlay_tests.rs"]
pub(crate) mod tests;

/// Without the `openrouter` feature (every release): no OpenRouter to
/// choose, and a saved "openrouter" reads as none chosen (never as one he
/// didn't pick).
#[cfg(all(test, not(feature = "openrouter")))]
mod without_openrouter {
    #[test]
    fn there_is_no_openrouter_choice() {
        let rows = crate::assistants::rows(crate::assistants::Found { claude: true, ollama: true, local: true });
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| !r.name.contains("OpenRouter")));
        assert_eq!(crate::settings::provider_from_meta(Some("openrouter")), crate::app::Provider::Nobody);
        assert_eq!(super::FIELDS.len(), 4);
    }
}

/// Tests: Settings' pane's scroll.
#[cfg(test)]
pub(crate) fn scroll_of(s: &SettingsState) -> ScrollHandle {
    s.scroll.clone()
}

/// Tests: the words of the setting that couldn't be stored, if any.
#[cfg(test)]
pub(crate) fn not_saved_of(s: &SettingsState) -> Option<String> {
    s.not_saved.as_ref().map(|n| n.0.clone())
}

/// Tests: a typed field's Return.
#[cfg(test)]
pub(crate) fn commit_for_test<H: SettingsHost>(h: &mut H, f: Field, window: &mut Window, cx: &mut Context<H>) {
    commit(h, f, window, cx)
}
