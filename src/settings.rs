//! The settings: what each one is, the `meta` key it's kept under, and
//! the checks on what's typed. The popup (`settings_overlay`) shows them;
//! the Workspace applies them (`impl SettingsHost for Workspace`, below).
//!
//! Reading and writing go through a `Connection`, so the tests use a
//! temporary library; the app passes its own (`persistence::open`).

use learning_skills_requests::Fetch as _;
use crate::app::Provider;
pub use learning_skills_core::ai_access::Trust;
pub use crate::editor::text::{BodyFont, Look, Spacing, TextSize};
pub use crate::theme::{Accent, Theme};
use learning_skills_store::{log, read_meta_in, write_meta_in};
use rusqlite::Connection;
use std::time::Duration;

pub const APPEARANCE_KEY: &str = "appearance";
pub const AI_PROVIDER_KEY: &str = "ai.provider";
pub const AI_OLLAMA_HOST_KEY: &str = "ai.ollama_host";
pub const AI_OLLAMA_MODEL_KEY: &str = "ai.ollama_model";
/// OpenRouter's model id (empty: `openrouter::DEFAULT_MODEL`).
#[cfg(feature = "openrouter")]
pub const AI_OPENROUTER_MODEL_KEY: &str = "ai.openrouter_model";
/// The highest price per question with OpenRouter, in cents.
#[cfg(feature = "openrouter")]
pub const AI_OPENROUTER_LIMIT_KEY: &str = "ai.openrouter_limit_cents";
/// OpenRouter's thinking level: "high", "low" or "none"; empty: the
/// model's own (nothing sent).
#[cfg(feature = "openrouter")]
pub const AI_OPENROUTER_THINKING_KEY: &str = "ai.openrouter_thinking";
/// "Cheapest host": "1" when on.
#[cfg(feature = "openrouter")]
pub const AI_OPENROUTER_CHEAPEST_KEY: &str = "ai.openrouter_cheapest";
/// Until it's set: 5 cents a question (the owner's number still to come).
#[cfg(feature = "openrouter")]
pub const OPENROUTER_LIMIT_DEFAULT: u32 = 5;
/// Another AI on this Mac (`local_ai`): its address as checked, and the
/// model chosen there.
pub const AI_LOCAL_HOST_KEY: &str = "ai.local_host";
pub const AI_LOCAL_MODEL_KEY: &str = "ai.local_model";
pub const WEB_PICTURES_KEY: &str = "pictures.web";
pub const DICTATION_ON_DEVICE_KEY: &str = "dictation.on_device";
/// "Speak replies to spoken questions" (`spoken`): on unless turned off.
pub const SPEAK_REPLIES_KEY: &str = "ai.speak_replies";
/// How many questions a spoken quiz asks (`quiz`): "5", "10", or "0"
/// for until you stop.
pub const QUIZ_LENGTH_KEY: &str = "ai.quiz_length";

/// How many questions a spoken quiz asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuizLength {
    #[default]
    Five,
    Ten,
    UntilStopped,
}

impl QuizLength {
    pub fn to_meta(self) -> &'static str {
        match self {
            QuizLength::Five => "5",
            QuizLength::Ten => "10",
            QuizLength::UntilStopped => "0",
        }
    }

    /// Unknown or missing: the default.
    pub fn from_meta(v: Option<&str>) -> Self {
        match v {
            Some("10") => QuizLength::Ten,
            Some("0") => QuizLength::UntilStopped,
            _ => QuizLength::Five,
        }
    }

    /// How many; None: until you stop.
    pub fn questions(self) -> Option<usize> {
        match self {
            QuizLength::Five => Some(5),
            QuizLength::Ten => Some(10),
            QuizLength::UntilStopped => None,
        }
    }
}

/// The quiz length as saved.
pub fn quiz_length() -> QuizLength {
    QuizLength::from_meta(crate::persistence::read_meta(QUIZ_LENGTH_KEY).as_deref())
}

/// The language the mics listen in (Settings › AI › Voice): "" for this
/// Mac's own, or a tag such as "nl-NL".
pub const SPEECH_LANGUAGE_KEY: &str = "voice.language";

/// The language the mics listen in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeechLanguage {
    /// This Mac's language and region.
    #[default]
    System,
    EnUs,
    EnGb,
    Nl,
}

impl SpeechLanguage {
    pub fn to_meta(self) -> &'static str {
        match self {
            SpeechLanguage::System => "",
            SpeechLanguage::EnUs => "en-US",
            SpeechLanguage::EnGb => "en-GB",
            SpeechLanguage::Nl => "nl-NL",
        }
    }

    /// Unknown or missing: this Mac's.
    pub fn from_meta(v: Option<&str>) -> Self {
        match v {
            Some("en-US") => SpeechLanguage::EnUs,
            Some("en-GB") => SpeechLanguage::EnGb,
            Some("nl-NL") => SpeechLanguage::Nl,
            _ => SpeechLanguage::System,
        }
    }
}

/// The tag to listen in: the chosen language as it is, or for "Same as
/// this Mac" (`system`, as macOS writes it, "nl_NL" or "en_NL@rg=nlzzzz")
/// the nearest the recognizer has (`supported`): the same, else the same
/// language (en-GB, then en-US, for English; else the language's own
/// country, e.g. nl-NL), else en-US. An empty list: as macOS says.
pub fn resolve_locale(lang: SpeechLanguage, system: Option<&str>, supported: &[String]) -> String {
    if lang != SpeechLanguage::System {
        return lang.to_meta().to_string();
    }
    let tag = system.unwrap_or("").split('@').next().unwrap_or("").replace('_', "-");
    if tag.is_empty() {
        return "en-US".to_string();
    }
    if supported.is_empty() {
        return tag;
    }
    let has = |want: &str| supported.iter().find(|s| s.replace('_', "-").eq_ignore_ascii_case(want)).map(|_| want.to_string());
    let lang = tag.split('-').next().unwrap_or("").to_ascii_lowercase();
    let own = if lang == "en" { vec!["en-GB".to_string(), "en-US".to_string()] } else { vec![format!("{lang}-{}", lang.to_ascii_uppercase())] };
    let same_language = || {
        let mut any: Vec<String> = supported
            .iter()
            .map(|s| s.replace('_', "-"))
            .filter(|s| s.split('-').next().is_some_and(|l| l.eq_ignore_ascii_case(&lang)))
            .collect();
        any.sort();
        any.into_iter().next()
    };
    has(&tag)
        .or_else(|| own.iter().find_map(|t| has(t)))
        .or_else(same_language)
        .unwrap_or_else(|| "en-US".to_string())
}

/// A language's name, for messages: the tag when it has none here.
pub fn language_name(tag: &str) -> String {
    match tag {
        "en-US" => "English (US)".into(),
        "en-GB" => "English (UK)".into(),
        "nl-NL" => "Nederlands".into(),
        other => other.into(),
    }
}

/// The tag the mics listen in now.
pub fn speech_locale() -> String {
    let lang = SpeechLanguage::from_meta(crate::persistence::read_meta(SPEECH_LANGUAGE_KEY).as_deref());
    resolve_locale(lang, learning_skills_speech::system_locale().as_deref(), &learning_skills_speech::supported_locales())
}
pub const TEXT_SIZE_KEY: &str = "editor.text_size";
pub const FONT_KEY: &str = "editor.font";
pub const LINE_SPACING_KEY: &str = "editor.line_spacing";
pub const CODE_WRAP_KEY: &str = "editor.code_wrap";
pub const THEME_KEY: &str = "appearance.theme";
pub const ACCENT_KEY: &str = "appearance.accent";

/// How long "Test" waits for Ollama before saying it can't be reached.
pub const OLLAMA_TEST_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    /// As `theme::sync_dark` reads it.
    pub fn to_meta(self) -> &'static str {
        match self {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    }

    pub fn from_meta(s: Option<&str>) -> Self {
        match s {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ => Appearance::System,
        }
    }
}

impl TextSize {
    pub const ALL: [TextSize; 4] = [TextSize::Small, TextSize::Default, TextSize::Large, TextSize::Larger];

    pub fn label(self) -> &'static str {
        match self {
            TextSize::Small => "Small",
            TextSize::Default => "Default",
            TextSize::Large => "Large",
            TextSize::Larger => "Larger",
        }
    }

    pub fn to_meta(self) -> &'static str {
        match self {
            TextSize::Small => "small",
            TextSize::Default => "default",
            TextSize::Large => "large",
            TextSize::Larger => "larger",
        }
    }

    pub fn from_meta(s: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|v| Some(v.to_meta()) == s).unwrap_or_default()
    }
}

impl BodyFont {
    pub const ALL: [BodyFont; 3] = [BodyFont::System, BodyFont::Serif, BodyFont::Mono];

    pub fn label(self) -> &'static str {
        match self {
            BodyFont::System => "System",
            BodyFont::Serif => "Serif",
            BodyFont::Mono => "Mono",
        }
    }

    pub fn to_meta(self) -> &'static str {
        match self {
            BodyFont::System => "system",
            BodyFont::Serif => "serif",
            BodyFont::Mono => "mono",
        }
    }

    pub fn from_meta(s: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|v| Some(v.to_meta()) == s).unwrap_or_default()
    }
}

impl Spacing {
    pub const ALL: [Spacing; 3] = [Spacing::Compact, Spacing::Default, Spacing::Relaxed];

    pub fn label(self) -> &'static str {
        match self {
            Spacing::Compact => "Compact",
            Spacing::Default => "Default",
            Spacing::Relaxed => "Relaxed",
        }
    }

    pub fn to_meta(self) -> &'static str {
        match self {
            Spacing::Compact => "compact",
            Spacing::Default => "default",
            Spacing::Relaxed => "relaxed",
        }
    }

    pub fn from_meta(s: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|v| Some(v.to_meta()) == s).unwrap_or_default()
    }
}

impl Theme {
    pub const ALL: [Theme; 4] = [Theme::Paper, Theme::Studio, Theme::Ink, Theme::Default];

    pub fn label(self) -> &'static str {
        match self {
            // "Default" would read as the one new libraries get (Paper).
            Theme::Default => "Classic",
            Theme::Studio => "Studio",
            Theme::Paper => "Paper",
            Theme::Ink => "Ink",
        }
    }

    /// The help line under Theme while this one is chosen.
    pub fn about(self) -> &'static str {
        match self {
            Theme::Paper => "Paper: warm paper, heartwood brown in dark. The app's own look.",
            Theme::Studio => "Studio: neutral greys, hairlines and quiet hovers.",
            Theme::Ink => "Ink: white pages, charcoal in dark, lines in faint ink. Made for the Blue accent.",
            Theme::Default => "Classic: the first look, cool greys on white.",
        }
    }

    pub fn to_meta(self) -> &'static str {
        match self {
            Theme::Default => "default",
            Theme::Studio => "studio",
            Theme::Paper => "paper",
            Theme::Ink => "ink",
        }
    }

    pub fn from_meta(s: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|v| Some(v.to_meta()) == s).unwrap_or_default()
    }
}

impl Accent {
    pub fn label(self) -> &'static str {
        match self {
            Accent::Purple => "Purple",
            Accent::Purpleheart => "Purpleheart",
            Accent::Blue => "Blue",
            Accent::Teal => "Teal",
            Accent::Green => "Green",
            Accent::Amber => "Amber",
            Accent::Rose => "Rose",
            Accent::Graphite => "Graphite",
            Accent::Clay => "Clay",
        }
    }

    pub fn to_meta(self) -> &'static str {
        match self {
            Accent::Purple => "purple",
            Accent::Purpleheart => "purpleheart",
            Accent::Blue => "blue",
            Accent::Teal => "teal",
            Accent::Green => "green",
            Accent::Amber => "amber",
            Accent::Rose => "rose",
            Accent::Graphite => "graphite",
            Accent::Clay => "clay",
        }
    }

    pub fn from_meta(s: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|v| Some(v.to_meta()) == s).unwrap_or_default()
    }
}

/// The theme and accent as saved (each missing one its default).
pub fn theme_in(conn: &Connection) -> (Theme, Accent) {
    (Theme::from_meta(read_meta_in(conn, THEME_KEY).as_deref()), Accent::from_meta(read_meta_in(conn, ACCENT_KEY).as_deref()))
}

/// The Editor settings' look, as saved (each missing one its default).
pub fn look_in(conn: &Connection) -> Look {
    let get = |k: &str| read_meta_in(conn, k);
    Look {
        size: TextSize::from_meta(get(TEXT_SIZE_KEY).as_deref()),
        font: BodyFont::from_meta(get(FONT_KEY).as_deref()),
        spacing: Spacing::from_meta(get(LINE_SPACING_KEY).as_deref()),
        code_wrap: get(CODE_WRAP_KEY).as_deref() == Some("1"),
    }
}

pub fn provider_to_meta(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "claude",
        Provider::Ollama => "ollama",
        #[cfg(feature = "openrouter")]
        Provider::OpenRouter => "openrouter",
        Provider::Local => "local",
        Provider::Nobody => "none",
    }
}

/// Claude unless `ollama` or `local` is saved.
pub fn provider_from_meta(s: Option<&str>) -> Provider {
    match s {
        Some("ollama") => Provider::Ollama,
        #[cfg(feature = "openrouter")]
        Some("openrouter") => Provider::OpenRouter,
        // The owner's build's choice, in a build without it: none chosen,
        // so nothing goes anywhere he didn't pick.
        #[cfg(not(feature = "openrouter"))]
        Some("openrouter") => Provider::Nobody,
        Some("local") => Provider::Local,
        Some("none") => Provider::Nobody,
        _ => Provider::Claude,
    }
}

/// Every setting as saved. Empty `ollama_host` / `ollama_model`: the
/// defaults (`ollama::DEFAULT_HOST`, `DEFAULT_MODEL`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub appearance: Appearance,
    pub spelling: bool,
    pub vim: bool,
    pub full_width: bool,
    /// "Drag Blocks to Move Them" (Settings › Editor).
    pub block_drag: bool,
    pub provider: Provider,
    pub ollama_host: String,
    pub ollama_model: String,
    /// OpenRouter's model id; empty: the default.
    #[cfg(feature = "openrouter")]
    pub openrouter_model: String,
    /// The highest price per question, in cents.
    #[cfg(feature = "openrouter")]
    pub openrouter_limit_cents: u32,
    /// "high", "low", "none"; empty: the model's own.
    #[cfg(feature = "openrouter")]
    pub openrouter_thinking: String,
    #[cfg(feature = "openrouter")]
    pub openrouter_cheapest: bool,
    /// Empty: none typed yet.
    pub local_host: String,
    pub local_model: String,
    pub phone_sync: bool,
    pub port: Option<u16>,
    pub device_name: String,
    pub web_pictures: bool,
    /// "Fade menus and popovers" (`design::motion`).
    pub fades: bool,
    /// "Smooth glide ends" (`design::pace`).
    pub paced_scroll: bool,
    /// "Rings in the accent colour" (`ai_mark`).
    pub rings_accent: bool,
    /// "Show the AI's steps" (`live_steps`).
    pub steps_look: crate::live_steps::Look,
    pub dictation_on_device: bool,
    pub speak_replies: bool,
    pub quiz_length: QuizLength,
    /// What holding ⌥Space does.
    pub ptt_target: crate::voice_commands::Target,
    pub speech_language: SpeechLanguage,
    /// "Let my iPhone use this Mac's AI" (`ai_relay`), on unless set off.
    pub relay: bool,
    /// Text size, font, line spacing and code wrapping (the Editor section).
    pub look: Look,
    pub theme: Theme,
    pub accent: Accent,
    /// What the assistant may change (`ai_lock::TRUST_KEY`).
    pub trust: Trust,
    /// "Let the assistant search the web", and "Ask before each web
    /// search" (`web_pages`).
    pub web_search: bool,
    pub web_ask: bool,
    /// The pause that sends what's said in Live (`live_pause`).
    pub live_pause: crate::live_pause::Pause,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            spelling: true,
            vim: false,
            full_width: false,
            block_drag: true,
            provider: Provider::Claude,
            ollama_host: String::new(),
            ollama_model: String::new(),
            #[cfg(feature = "openrouter")]
            openrouter_model: String::new(),
            #[cfg(feature = "openrouter")]
            openrouter_limit_cents: OPENROUTER_LIMIT_DEFAULT,
            #[cfg(feature = "openrouter")]
            openrouter_thinking: String::new(),
            #[cfg(feature = "openrouter")]
            openrouter_cheapest: false,
            local_host: String::new(),
            local_model: String::new(),
            phone_sync: false,
            port: None,
            device_name: String::new(),
            web_pictures: true,
            fades: true,
            // On: while the glide is fast it's today's path exactly
            // (`design::pace`), so it glides into unmeasured blocks as before.
            paced_scroll: true,
            rings_accent: false,
            steps_look: crate::live_steps::Look::OneLine,
            dictation_on_device: true,
            speak_replies: true,
            quiz_length: QuizLength::Five,
            ptt_target: crate::voice_commands::Target::Ai,
            speech_language: SpeechLanguage::System,
            relay: true,
            look: Look::default(),
            theme: Theme::Default,
            accent: Accent::Purple,
            trust: Trust::default(),
            web_search: false,
            web_ask: true,
            live_pause: crate::live_pause::Pause::default(),
        }
    }
}

/// One setting changed, as the popup asks for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Appearance(Appearance),
    Spelling(bool),
    Vim(bool),
    FullWidth(bool),
    BlockDrag(bool),
    Provider(Provider),
    OllamaHost(String),
    OllamaModel(String),
    #[cfg(feature = "openrouter")]
    OpenRouterModel(String),
    /// Cents.
    #[cfg(feature = "openrouter")]
    OpenRouterLimit(u32),
    /// "high", "low", "none", or empty.
    #[cfg(feature = "openrouter")]
    OpenRouterThinking(String),
    #[cfg(feature = "openrouter")]
    OpenRouterCheapest(bool),
    LocalHost(String),
    LocalModel(String),
    PhoneSync(bool),
    Port(u16),
    DeviceName(String),
    WebPictures(bool),
    Fades(bool),
    PacedScroll(bool),
    RingsAccent(bool),
    StepsLook(crate::live_steps::Look),
    DictationOnDevice(bool),
    SpeakReplies(bool),
    QuizLength(QuizLength),
    PttTarget(crate::voice_commands::Target),
    SpeechLanguage(SpeechLanguage),
    Relay(bool),
    TextSize(TextSize),
    BodyFont(BodyFont),
    Spacing(Spacing),
    CodeWrap(bool),
    Theme(Theme),
    Accent(Accent),
    Trust(Trust),
    WebSearch(bool),
    WebAsk(bool),
    LivePause(crate::live_pause::Pause),
}

fn flag(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

impl Settings {
    /// From the library's `meta`, each missing one its default.
    pub fn load_in(conn: &Connection) -> Self {
        let get = |k: &str| read_meta_in(conn, k);
        let d = Settings::default();
        let on = |k: &str, default: bool| get(k).map_or(default, |v| v != "0");
        Self {
            appearance: Appearance::from_meta(get(APPEARANCE_KEY).as_deref()),
            spelling: on(crate::spelling::META_KEY, d.spelling),
            vim: get(crate::editor::vim::META_KEY).as_deref() == Some("1"),
            full_width: get(crate::editor::FULL_WIDTH_KEY).as_deref() == Some("1"),
            block_drag: on(crate::editor::BLOCK_DRAG_KEY, d.block_drag),
            provider: provider_from_meta(get(AI_PROVIDER_KEY).as_deref()),
            ollama_host: get(AI_OLLAMA_HOST_KEY).unwrap_or_default(),
            ollama_model: get(AI_OLLAMA_MODEL_KEY).unwrap_or_default(),
            #[cfg(feature = "openrouter")]
            openrouter_model: get(AI_OPENROUTER_MODEL_KEY).unwrap_or_default(),
            #[cfg(feature = "openrouter")]
            openrouter_limit_cents: get(AI_OPENROUTER_LIMIT_KEY).and_then(|v| v.parse().ok()).filter(|&c| c > 0).unwrap_or(OPENROUTER_LIMIT_DEFAULT),
            #[cfg(feature = "openrouter")]
            openrouter_thinking: get(AI_OPENROUTER_THINKING_KEY).filter(|v| ["high", "low", "none"].contains(&v.as_str())).unwrap_or_default(),
            #[cfg(feature = "openrouter")]
            openrouter_cheapest: get(AI_OPENROUTER_CHEAPEST_KEY).as_deref() == Some("1"),
            local_host: get(AI_LOCAL_HOST_KEY).unwrap_or_default(),
            local_model: get(AI_LOCAL_MODEL_KEY).unwrap_or_default(),
            phone_sync: get(crate::phone::META_ON).as_deref() == Some("1"),
            port: get(crate::phone::META_PORT).and_then(|p| p.parse().ok()).filter(|&p| p != 0),
            device_name: get(log::META_DEVICE_NAME).unwrap_or_default(),
            web_pictures: on(WEB_PICTURES_KEY, d.web_pictures),
            fades: on(crate::design::motion::FADES_KEY, d.fades),
            paced_scroll: on(crate::design::pace::KEY, d.paced_scroll),
            rings_accent: on(crate::ai_mark::RINGS_ACCENT_KEY, d.rings_accent),
            steps_look: crate::live_steps::Look::from_meta(get(crate::live_steps::LOOK_KEY).as_deref()),
            dictation_on_device: on(DICTATION_ON_DEVICE_KEY, d.dictation_on_device),
            speak_replies: on(SPEAK_REPLIES_KEY, d.speak_replies),
            quiz_length: QuizLength::from_meta(get(QUIZ_LENGTH_KEY).as_deref()),
            ptt_target: crate::voice_commands::Target::from_meta(get(crate::voice_commands::TARGET_KEY).as_deref()),
            speech_language: SpeechLanguage::from_meta(get(SPEECH_LANGUAGE_KEY).as_deref()),
            relay: get(crate::ai_relay::RELAY_KEY).as_deref() != Some("0"),
            look: look_in(conn),
            theme: theme_in(conn).0,
            accent: theme_in(conn).1,
            // Unreadable: the default shown; the AI's path refuses calls then.
            trust: crate::ai_lock::trust_in(conn).unwrap_or_default(),
            web_search: get(crate::web_pages::KEY).as_deref() == Some("1"),
            web_ask: on(crate::web_pages::ASK_KEY, d.web_ask),
            live_pause: crate::live_pause::Pause::from_meta(get(crate::live_pause::PAUSE_KEY).as_deref()),
        }
    }

    /// These settings with `c` made.
    pub fn with(mut self, c: &Change) -> Self {
        match c.clone() {
            Change::Appearance(v) => self.appearance = v,
            Change::Spelling(v) => self.spelling = v,
            Change::Vim(v) => self.vim = v,
            Change::FullWidth(v) => self.full_width = v,
            Change::BlockDrag(v) => self.block_drag = v,
            Change::Provider(v) => self.provider = v,
            Change::OllamaHost(v) => self.ollama_host = v,
            Change::OllamaModel(v) => self.ollama_model = v,
            #[cfg(feature = "openrouter")]
            Change::OpenRouterModel(v) => self.openrouter_model = v,
            #[cfg(feature = "openrouter")]
            Change::OpenRouterLimit(v) => self.openrouter_limit_cents = v,
            #[cfg(feature = "openrouter")]
            Change::OpenRouterThinking(v) => self.openrouter_thinking = v,
            #[cfg(feature = "openrouter")]
            Change::OpenRouterCheapest(v) => self.openrouter_cheapest = v,
            Change::LocalHost(v) => self.local_host = v,
            Change::LocalModel(v) => self.local_model = v,
            Change::PhoneSync(v) => self.phone_sync = v,
            Change::Port(v) => self.port = Some(v),
            Change::DeviceName(v) => self.device_name = v,
            Change::WebPictures(v) => self.web_pictures = v,
            Change::Fades(v) => self.fades = v,
            Change::PacedScroll(v) => self.paced_scroll = v,
            Change::RingsAccent(v) => self.rings_accent = v,
            Change::StepsLook(v) => self.steps_look = v,
            Change::DictationOnDevice(v) => self.dictation_on_device = v,
            Change::SpeakReplies(v) => self.speak_replies = v,
            Change::QuizLength(v) => self.quiz_length = v,
            Change::PttTarget(v) => self.ptt_target = v,
            Change::SpeechLanguage(v) => self.speech_language = v,
            Change::Relay(v) => self.relay = v,
            Change::TextSize(v) => self.look.size = v,
            Change::BodyFont(v) => self.look.font = v,
            Change::Spacing(v) => self.look.spacing = v,
            Change::CodeWrap(v) => self.look.code_wrap = v,
            Change::Theme(v) => self.theme = v,
            Change::Accent(v) => self.accent = v,
            Change::Trust(v) => self.trust = v,
            Change::WebSearch(v) => self.web_search = v,
            Change::WebAsk(v) => self.web_ask = v,
            Change::LivePause(v) => self.live_pause = v,
        }
        self
    }
}

impl Change {
    /// Save it in `meta`.
    pub fn write_in(&self, conn: &Connection) -> rusqlite::Result<()> {
        let (key, value): (&str, String) = match self {
            Change::Appearance(v) => (APPEARANCE_KEY, v.to_meta().into()),
            Change::Spelling(v) => (crate::spelling::META_KEY, flag(*v).into()),
            Change::Vim(v) => (crate::editor::vim::META_KEY, flag(*v).into()),
            Change::FullWidth(v) => (crate::editor::FULL_WIDTH_KEY, flag(*v).into()),
            Change::BlockDrag(v) => (crate::editor::BLOCK_DRAG_KEY, flag(*v).into()),
            Change::Provider(v) => (AI_PROVIDER_KEY, provider_to_meta(*v).into()),
            Change::OllamaHost(v) => (AI_OLLAMA_HOST_KEY, v.clone()),
            Change::OllamaModel(v) => (AI_OLLAMA_MODEL_KEY, v.clone()),
            #[cfg(feature = "openrouter")]
            Change::OpenRouterModel(v) => (AI_OPENROUTER_MODEL_KEY, v.clone()),
            #[cfg(feature = "openrouter")]
            Change::OpenRouterLimit(v) => (AI_OPENROUTER_LIMIT_KEY, v.to_string()),
            #[cfg(feature = "openrouter")]
            Change::OpenRouterThinking(v) => (AI_OPENROUTER_THINKING_KEY, v.clone()),
            #[cfg(feature = "openrouter")]
            Change::OpenRouterCheapest(v) => (AI_OPENROUTER_CHEAPEST_KEY, flag(*v).into()),
            Change::LocalHost(v) => (AI_LOCAL_HOST_KEY, v.clone()),
            Change::LocalModel(v) => (AI_LOCAL_MODEL_KEY, v.clone()),
            Change::PhoneSync(v) => (crate::phone::META_ON, flag(*v).into()),
            Change::Port(v) => (crate::phone::META_PORT, v.to_string()),
            Change::DeviceName(v) => (log::META_DEVICE_NAME, v.clone()),
            Change::WebPictures(v) => (WEB_PICTURES_KEY, flag(*v).into()),
            Change::Fades(v) => (crate::design::motion::FADES_KEY, flag(*v).into()),
            Change::PacedScroll(v) => (crate::design::pace::KEY, flag(*v).into()),
            Change::RingsAccent(v) => (crate::ai_mark::RINGS_ACCENT_KEY, flag(*v).into()),
            Change::StepsLook(v) => (crate::live_steps::LOOK_KEY, v.to_meta().into()),
            Change::DictationOnDevice(v) => (DICTATION_ON_DEVICE_KEY, flag(*v).into()),
            Change::SpeakReplies(v) => (SPEAK_REPLIES_KEY, flag(*v).into()),
            Change::QuizLength(v) => (QUIZ_LENGTH_KEY, v.to_meta().into()),
            Change::PttTarget(v) => (crate::voice_commands::TARGET_KEY, v.to_meta().into()),
            Change::SpeechLanguage(v) => (SPEECH_LANGUAGE_KEY, v.to_meta().into()),
            Change::Relay(v) => (crate::ai_relay::RELAY_KEY, flag(*v).into()),
            Change::TextSize(v) => (TEXT_SIZE_KEY, v.to_meta().into()),
            Change::BodyFont(v) => (FONT_KEY, v.to_meta().into()),
            Change::Spacing(v) => (LINE_SPACING_KEY, v.to_meta().into()),
            Change::CodeWrap(v) => (CODE_WRAP_KEY, flag(*v).into()),
            Change::Theme(v) => (THEME_KEY, v.to_meta().into()),
            Change::Accent(v) => (ACCENT_KEY, v.to_meta().into()),
            Change::Trust(v) => (crate::ai_lock::TRUST_KEY, v.key().into()),
            Change::WebSearch(v) => (crate::web_pages::KEY, flag(*v).into()),
            Change::WebAsk(v) => (crate::web_pages::ASK_KEY, flag(*v).into()),
            Change::LivePause(v) => (crate::live_pause::PAUSE_KEY, v.to_meta().into()),
        };
        write_meta_in(conn, key, &value)
    }
}

/// "Speak replies to spoken questions" as saved (on unless turned off).
pub fn speak_replies() -> bool {
    crate::persistence::read_meta(SPEAK_REPLIES_KEY).as_deref() != Some("0")
}

/// "Dictation on this Mac only" as saved (on unless turned off).
// Tests start no real mic.
#[cfg_attr(test, allow(dead_code))]
pub fn dictation_on_device() -> bool {
    crate::persistence::read_meta(DICTATION_ON_DEVICE_KEY).as_deref() != Some("0")
}

/// `OLLAMA_HOST` and `OLLAMA_MODEL`, when set: they win over the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OllamaEnv {
    pub host: Option<String>,
    pub model: Option<String>,
}

impl OllamaEnv {
    pub fn read() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self { host: var("OLLAMA_HOST"), model: var("OLLAMA_MODEL") }
    }

    /// The address used: the variable, the setting, or the default.
    pub fn host(&self, s: &Settings) -> String {
        self.host
            .clone()
            .or_else(|| Some(s.ollama_host.clone()).filter(|h| !h.is_empty()))
            .unwrap_or_else(|| crate::ollama::DEFAULT_HOST.to_string())
    }

    pub fn model(&self, s: &Settings) -> String {
        self.model
            .clone()
            .or_else(|| Some(s.ollama_model.clone()).filter(|m| !m.is_empty()))
            .unwrap_or_else(|| crate::ollama::DEFAULT_MODEL.to_string())
    }
}

/// The Ollama address and model a message goes to, as things are now.
/// OpenRouter's model id and highest price per question (dollars), as saved.
#[cfg(feature = "openrouter")]
pub fn openrouter_target() -> (String, f64) {
    let (model, limit, _, _) = openrouter_choices();
    (model, limit)
}

/// OpenRouter's model id, highest price per question (dollars), thinking
/// level (`None`: the model's own) and "Cheapest host", as saved.
#[cfg(feature = "openrouter")]
pub fn openrouter_choices() -> (String, f64, Option<String>, bool) {
    let s = crate::persistence::open().map(|c| Settings::load_in(&c)).unwrap_or_default();
    let model = if s.openrouter_model.trim().is_empty() { crate::openrouter::DEFAULT_MODEL.to_string() } else { s.openrouter_model.trim().to_string() };
    let thinking = Some(s.openrouter_thinking.clone()).filter(|t| !t.is_empty());
    (model, f64::from(s.openrouter_limit_cents) / 100., thinking, s.openrouter_cheapest)
}

pub fn ollama_target() -> (String, String) {
    let s = crate::persistence::open().map(|c| Settings::load_in(&c)).unwrap_or_default();
    let env = OllamaEnv::read();
    (env.host(&s), env.model(&s))
}

/// The other AI on this Mac a message goes to, as things are now: its
/// address (empty: none typed) and model (empty: none chosen).
pub fn local_target() -> (String, String) {
    let s = crate::persistence::open().map(|c| Settings::load_in(&c)).unwrap_or_default();
    (s.local_host, s.local_model)
}

/// An Ollama address as typed: `http://` or `https://`, a host, no spaces;
/// the trailing `/` dropped. Empty means the default (`Ok("")`).
pub fn check_ollama_host(s: &str) -> Result<String, String> {
    let s = s.trim().trim_end_matches('/');
    if s.is_empty() {
        return Ok(String::new());
    }
    let Some(rest) = s.strip_prefix("http://").or_else(|| s.strip_prefix("https://")) else {
        return Err("The address starts with http:// or https:// (for example, http://127.0.0.1:11434).".into());
    };
    if rest.is_empty() || rest.starts_with(':') || rest.starts_with('/') {
        return Err("The address needs a host (for example, 127.0.0.1:11434).".into());
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The address can't have spaces in it.".into());
    }
    Ok(s.to_string())
}

/// A port as typed: a number from 1024 to 65535.
pub fn check_port(s: &str) -> Result<u16, String> {
    match s.trim().parse::<u32>() {
        Ok(p) if (1024..=65535).contains(&p) => Ok(p as u16),
        _ => Err("The port is a number from 1024 to 65535.".into()),
    }
}

/// This Mac's name as typed: 1 to 64 characters, no line breaks.
pub fn check_device_name(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("The name can't be empty.".into());
    }
    if s.chars().count() > 64 {
        return Err("The name can be at most 64 characters.".into());
    }
    if s.chars().any(char::is_control) {
        return Err("The name can't have line breaks in it.".into());
    }
    Ok(s.to_string())
}

/// One of Ollama's models: `cloud` when it runs on Ollama's servers (its
/// `/api/tags` entry has a `remote_host`), not on the computer asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OllamaModel {
    pub name: String,
    pub cloud: bool,
}

/// What a cloud model says beside its name.
pub const OLLAMA_CLOUD: &str = "Ollama\u{2019}s cloud";

/// Said once when a cloud model is chosen.
pub const OLLAMA_CLOUD_NOTICE: &str = "This model runs on Ollama\u{2019}s servers. Your questions, and the notes the assistant reads, go there.";

/// The models in a `GET /api/tags` answer. An older Ollama has no
/// `remote_host`: every model is taken as its own.
pub fn models_from(v: &serde_json::Value) -> Option<Vec<OllamaModel>> {
    let models = v["models"].as_array()?;
    Some(
        models
            .iter()
            .filter_map(|m| {
                let name = m["name"].as_str()?.to_string();
                let cloud = m["remote_host"].as_str().is_some_and(|h| !h.trim().is_empty());
                Some(OllamaModel { name, cloud })
            })
            .collect(),
    )
}

/// The models Ollama at `host` has (`GET /api/tags`), waiting at most
/// `timeout` in all.
pub fn ollama_models(host: &str, timeout: Duration) -> Result<Vec<OllamaModel>, String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(timeout).timeout(timeout).build();
    let resp = agent.get(&format!("{host}/api/tags")).fetch().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("Ollama answered with an error ({code})."),
        ureq::Error::Transport(t) => match t.kind() {
            ureq::ErrorKind::ConnectionFailed => format!("Nothing is listening at {host}. Is Ollama running?"),
            ureq::ErrorKind::Dns => format!("Couldn't find the host in {host}."),
            ureq::ErrorKind::Io => format!("No answer from {host} within {} seconds.", timeout.as_secs()),
            _ => format!("Couldn't reach {host}."),
        },
    })?;
    let v: serde_json::Value = resp.into_json().map_err(|_| "That address didn't answer like Ollama.".to_string())?;
    models_from(&v).ok_or_else(|| "That address didn't answer like Ollama.".to_string())
}

// ---- the Workspace keeps the popup, and applies the changes ----

use crate::app::Workspace;
use crate::persistence;
use crate::settings_overlay::{Backup, Phone, SettingsHost, SettingsState};
use gpui::{App, Context, Window};

impl Workspace {
    /// "Drag Blocks to Move Them" in this window's notes: the focused
    /// pane's and every parked one's.
    fn set_block_drag_everywhere(&mut self, on: bool, cx: &mut Context<Self>) {
        for editor in std::iter::once(self.editor.clone()).chain(self.panes.parked.values().map(|p| p.editor.clone())) {
            editor.update(cx, |ed, cx| ed.set_block_drag(on, cx));
        }
    }
}

impl Workspace {
    /// A setting changed outside Settings (the AI panel's picker): stored
    /// first, then in effect, as Settings' own change is. If it can't be
    /// stored, nothing takes effect and the setting's words say so.
    /// Whether it was stored.
    pub(crate) fn store_setting(&mut self, change: &Change, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Err(f) = self.write_setting(change) {
            let msg = crate::save_health::setting_words(f.kind).to_string();
            let details = crate::feedback::details("Saving a setting", &f.raw);
            self.editor.update(cx, |ed, cx| ed.show_notice_with_details(msg, details, cx));
            return false;
        }
        self.apply_setting(change, window, cx);
        true
    }
}

impl SettingsHost for Workspace {
    fn settings(&self) -> &SettingsState {
        &self.settings
    }

    fn settings_mut(&mut self) -> &mut SettingsState {
        &mut self.settings
    }

    /// As saved, with what this window has now for the ones that can also
    /// change elsewhere (the ⋯ menu, ⌘⇧J, the phone panel).
    fn load_settings(&self, cx: &App) -> Settings {
        let Ok(conn) = persistence::open() else { return Settings::default() };
        let mut s = Settings::load_in(&conn);
        if s.device_name.is_empty() {
            s.device_name = log::device_name(&conn);
        }
        let ed = self.editor.read(cx);
        s.spelling = crate::spelling::on();
        s.vim = ed.vim.on;
        s.full_width = ed.full_width;
        s.block_drag = ed.drags_blocks();
        s.look = crate::editor::text::look();
        s.theme = crate::theme::theme();
        s.accent = crate::theme::accent();
        s.phone_sync = self.sh(cx).phone_hub.is_some();
        s
    }

    fn ollama_env(&self) -> OllamaEnv {
        OllamaEnv::read()
    }

    fn write_setting(&mut self, change: &Change) -> Result<(), persistence::SaveFailure> {
        persistence::write_setting(|conn| change.write_in(conn))
    }

    fn apply_setting(&mut self, change: &Change, window: &mut Window, cx: &mut Context<Self>) {
        match change {
            Change::Appearance(_) => {
                crate::theme::sync_dark(window);
                self.editor.update(cx, |_, cx| cx.notify());
                window.refresh();
                // The look is app-wide: the other windows redraw in it too.
                let me = cx.entity_id();
                crate::shared::for_other_windows(cx, me, |ws, window, cx| {
                    ws.editor.update(cx, |_, cx| cx.notify());
                    window.refresh();
                });
            }
            Change::Spelling(on) => {
                crate::spelling::set_on(*on);
                self.editor.update(cx, |_, cx| cx.notify());
            }
            Change::Vim(on) => self.editor.update(cx, |ed, cx| ed.set_vim(*on, true, cx)),
            Change::FullWidth(on) => self.editor.update(cx, |ed, cx| ed.set_full_width(*on, cx)),
            // Every open note, in every window, at once.
            Change::BlockDrag(on) => {
                let on = *on;
                self.set_block_drag_everywhere(on, cx);
                let me = cx.entity_id();
                crate::shared::for_other_windows(cx, me, |ws, _, cx| ws.set_block_drag_everywhere(on, cx));
            }
            // The panel switches to it now; the next start begins on it.
            Change::Provider(p) => {
                if self.chat.read(cx).provider != *p {
                    self.switch_provider_to(*p, cx);
                }
                crate::ai_relay::refresh(cx);
            }
            // Read when the next question is sent.
            #[cfg(feature = "openrouter")]
            Change::OpenRouterModel(_) | Change::OpenRouterLimit(_) | Change::OpenRouterThinking(_) | Change::OpenRouterCheapest(_) => {
                self.refresh_placeholder(cx);
                if self.chat.read(cx).provider == Provider::OpenRouter {
                    self.check_helper(cx);
                }
            }
            // What the iPhone is told; off stops its turn.
            Change::Relay(_) => crate::ai_relay::refresh(cx),
            // Read when they're used; the panel asks Ollama again.
            Change::OllamaHost(_) | Change::OllamaModel(_) => {
                if self.chat.read(cx).provider == Provider::Ollama {
                    self.check_helper(cx);
                }
            }
            Change::LocalHost(_) | Change::LocalModel(_) => {
                if self.chat.read(cx).provider == Provider::Local {
                    self.check_helper(cx);
                    self.refresh_placeholder(cx);
                }
            }
            // Read on every call the assistant makes.
            Change::DictationOnDevice(_) | Change::SpeakReplies(_) | Change::QuizLength(_) | Change::PttTarget(_) | Change::SpeechLanguage(_) | Change::Trust(_) => {}
            // What runs stops if it has more than he allows now.
            Change::WebSearch(_) | Change::WebAsk(_) => self.web_changed(cx),
            // From the next utterance (a Live session now included).
            Change::LivePause(v) => self.live_pause = *v,
            Change::PhoneSync(on) => self.set_phone_hub(*on, cx),
            // The hub starts again with the new port or name.
            Change::Port(_) | Change::DeviceName(_) => {
                if self.sh(cx).phone_hub.is_some() {
                    self.set_phone_hub(false, cx);
                    self.set_phone_hub(true, cx);
                }
            }
            Change::WebPictures(on) => {
                crate::editor::image::set_web_pictures(*on);
                self.editor.update(cx, |_, cx| cx.notify());
            }
            // From the next thing that would fade, in every window.
            Change::Fades(on) => crate::design::motion::set_fades(*on),
            Change::PacedScroll(on) => {
                crate::design::pace::set_on(*on);
                self.editor.update(cx, |_, cx| cx.notify());
            }
            Change::RingsAccent(on) => {
                crate::ai_mark::set_rings_accent(*on);
                cx.refresh_windows();
            }
            // At once, also during a turn, in every window.
            Change::StepsLook(l) => {
                crate::live_steps::set_look(*l);
                cx.refresh_windows();
            }
            Change::Theme(_) | Change::Accent(_) => {
                match change {
                    Change::Theme(t) => crate::theme::set_theme(*t),
                    Change::Accent(a) => crate::theme::set_accent(*a),
                    _ => {}
                }
                self.editor.update(cx, |_, cx| cx.notify());
                window.refresh();
            }
            Change::TextSize(_) | Change::BodyFont(_) | Change::Spacing(_) | Change::CodeWrap(_) => {
                let look = crate::editor::text::look();
                let look = match change {
                    Change::TextSize(v) => Look { size: *v, ..look },
                    Change::BodyFont(v) => Look { font: *v, ..look },
                    Change::Spacing(v) => Look { spacing: *v, ..look },
                    Change::CodeWrap(v) => Look { code_wrap: *v, ..look },
                    _ => look,
                };
                self.editor.update(cx, |ed, cx| ed.set_look(look, cx));
            }
        }
        cx.notify();
    }

    fn this_mac(&self, cx: &App) -> Option<(String, String)> {
        crate::this_mac::of(&self.sh(cx).phone_hub.as_ref()?.server)
    }

    fn paired_phones(&self) -> Vec<Phone> {
        let Ok(conn) = persistence::open() else { return Vec::new() };
        learning_skills_net::pairing::list(&conn)
            .unwrap_or_default()
            .into_iter()
            .map(|d| Phone { id: d.device_id, name: d.name, last_seen: crate::phone::ago(d.last_seen) })
            .collect()
    }

    fn remove_paired_phone(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.sh(cx).phone_hub.is_some() {
            // The error is mac-app's to say (unpair-failure-said.md, 2).
            let _ = self.remove_phone(id, cx);
        } else if let Ok(conn) = persistence::open() {
            let _ = learning_skills_net::pairing::remove(&conn, id);
            cx.notify();
        }
    }

    fn update_offer(&self) -> Option<crate::update_check::Offer> {
        self.update_offer.clone()
    }
    fn library_path(&self) -> std::path::PathBuf {
        persistence::db_path()
    }

    fn show_library(&mut self, _: &mut Context<Self>) {
        let _ = std::process::Command::new("open").arg("-R").arg(persistence::db_path()).spawn();
    }

    fn old_vault_folder(&self) -> Option<std::path::PathBuf> {
        Some(crate::vault_import::folder()).filter(|f| f.is_dir())
    }

    fn old_vault_left(&self, cx: &App) -> Vec<(Option<String>, String)> {
        crate::vault_import::left()
            .into_iter()
            .map(|l| {
                let title = crate::vault_import::note_of(&l).and_then(|id| self.lib(cx).get(id)).map(|d| d.title.text.clone());
                (title, format!("{} \u{2014} {}", l.target, l.why))
            })
            .collect()
    }

    /// Notes, library and picture sizes and this month's study time, in
    /// the background (a connection of its own).
    fn count_usage(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move {
                    let conn = persistence::open().ok()?;
                    let now = learning_skills_store::now();
                    Some(crate::account::usage_in(&conn, &persistence::db_path(), &persistence::assets_dir(), now))
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if ws.settings.usage == crate::settings_overlay::UsageState::Counting {
                    ws.settings.usage = crate::settings_overlay::UsageState::Counted(got.unwrap_or_default());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// `library.db.backup-<time>` next to the library, made in the
    /// background.
    fn back_up(&mut self, cx: &mut Context<Self>) {
        if self.settings.backup == Backup::Running {
            return;
        }
        self.save_current(cx);
        self.settings.backup = Backup::Running;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move {
                    let db = persistence::db_path();
                    let conn = persistence::open().map_err(|e| e.to_string())?;
                    learning_skills_store::backup_db(&conn, &db, "backup", learning_skills_store::BACKUP_LIMIT).map(|b| b.path)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.settings.backup = match got {
                    Ok(p) => Backup::Done(p.display().to_string()),
                    Err(e) => Backup::failed(&e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn settings_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refocus_editor(window, cx);
    }

    fn cloud_model_chosen(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.say_cloud(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    /// A temporary library file (never the real one).
    struct TempDb(std::path::PathBuf);
    impl TempDb {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("lsk-settings-{}-{name}.db", std::process::id()));
            let _ = std::fs::remove_file(&p);
            Self(p)
        }
        fn open(&self) -> Connection {
            learning_skills_store::open_at(&self.0).unwrap()
        }
    }
    impl Drop for TempDb {
        fn drop(&mut self) {
            for ext in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
            }
        }
    }

    /// OpenRouter's thinking level and "Cheapest host" are kept like the
    /// model and the limit; a level that isn't one reads as the model's own.
    #[cfg(feature = "openrouter")]
    #[test]
    fn openrouters_thinking_and_cheapest_host_are_kept() {
        let db = TempDb::new("openrouter-switches");
        let conn = db.open();
        let s = Settings::load_in(&conn);
        assert_eq!((s.openrouter_thinking.as_str(), s.openrouter_cheapest), ("", false));
        Change::OpenRouterThinking("low".into()).write_in(&conn).unwrap();
        Change::OpenRouterCheapest(true).write_in(&conn).unwrap();
        let s = Settings::load_in(&conn);
        assert_eq!((s.openrouter_thinking.as_str(), s.openrouter_cheapest), ("low", true));
        Change::OpenRouterThinking("loud".into()).write_in(&conn).unwrap();
        Change::OpenRouterCheapest(false).write_in(&conn).unwrap();
        let s = Settings::load_in(&conn);
        assert_eq!((s.openrouter_thinking.as_str(), s.openrouter_cheapest), ("", false));
    }

    #[test]
    fn a_new_library_has_the_defaults() {
        let db = TempDb::new("defaults");
        let s = Settings::load_in(&db.open());
        assert_eq!(s, Settings { device_name: s.device_name.clone(), ..Settings::default() });
        assert!(s.spelling && s.web_pictures && s.fades && s.dictation_on_device && s.speak_replies);
        assert_eq!(s.provider, Provider::Claude);
        assert!(!s.web_search && s.web_ask, "no web search until he turns it on, and then he's asked");
        assert_eq!(s.trust, Trust::EditsAllowed, "edits allowed, deletes ask (the owner's default)");
    }

    #[test]
    fn each_setting_survives_a_restart() {
        let db = TempDb::new("restart");
        let changes = [
            Change::Appearance(Appearance::Dark),
            Change::Spelling(false),
            Change::Vim(true),
            Change::FullWidth(true),
            Change::Provider(Provider::Ollama),
            Change::OllamaHost("http://10.0.0.2:11434".into()),
            Change::LocalHost("http://127.0.0.1:1234".into()),
            Change::LocalModel("qwen2.5-7b-instruct".into()),
            Change::OllamaModel("llama3.2:3b".into()),
            Change::PhoneSync(true),
            Change::Port(48123),
            Change::DeviceName("Study Mac".into()),
            Change::WebPictures(false),
            Change::Fades(false),
            Change::RingsAccent(true),
            Change::StepsLook(crate::live_steps::Look::LastThree),
            Change::DictationOnDevice(false),
            Change::SpeakReplies(false),
            Change::QuizLength(QuizLength::UntilStopped),
            Change::PttTarget(crate::voice_commands::Target::Note),
            Change::SpeechLanguage(SpeechLanguage::Nl),
            Change::Relay(false),
            Change::TextSize(TextSize::Larger),
            Change::BodyFont(BodyFont::Serif),
            Change::Spacing(Spacing::Relaxed),
            Change::CodeWrap(true),
            Change::Theme(Theme::Studio),
            Change::Accent(Accent::Clay),
            Change::Trust(Trust::AskEach),
            Change::WebSearch(true),
            Change::WebAsk(false),
        ];
        let mut want = Settings::load_in(&db.open());
        {
            let conn = db.open();
            for c in &changes {
                c.write_in(&conn).unwrap();
                want = want.with(c);
            }
        }
        // A new connection, as after quitting and starting again.
        let got = Settings::load_in(&db.open());
        assert_eq!(got, want);
        assert_eq!(got.appearance, Appearance::Dark);
        assert_eq!(got.port, Some(48123));
        // Every field changed from its default: none was left out.
        let d = Settings::default();
        assert!(got.appearance != d.appearance && got.spelling != d.spelling && got.vim != d.vim);
        assert!(got.full_width != d.full_width && got.provider != d.provider && got.phone_sync != d.phone_sync);
        assert!(got.web_pictures != d.web_pictures && got.dictation_on_device != d.dictation_on_device);
        assert!(got.fades != d.fades && got.rings_accent != d.rings_accent && got.steps_look != d.steps_look);
        assert!(got.speak_replies != d.speak_replies && got.quiz_length != d.quiz_length);
        assert!(got.speech_language != d.speech_language && got.relay != d.relay);
        assert!(got.look.size != d.look.size && got.look.font != d.look.font);
        assert!(got.look.spacing != d.look.spacing && got.look.code_wrap != d.look.code_wrap);
        assert!(got.theme != d.theme && got.accent != d.accent);
        assert!(got.web_search != d.web_search && got.web_ask != d.web_ask);
    }

    #[test]
    fn the_theme_and_accent_keys_and_odd_values_read_as_the_default() {
        let db = TempDb::new("theme-keys");
        let conn = db.open();
        let s = Settings::load_in(&conn);
        assert_eq!((s.theme, s.accent), (Theme::Default, Accent::Purple));
        Change::Theme(Theme::Studio).write_in(&conn).unwrap();
        Change::Accent(Accent::Teal).write_in(&conn).unwrap();
        assert_eq!(read_meta_in(&conn, "appearance.theme").as_deref(), Some("studio"));
        assert_eq!(read_meta_in(&conn, "appearance.accent").as_deref(), Some("teal"));
        write_meta_in(&conn, "appearance.theme", "neon").unwrap();
        write_meta_in(&conn, "appearance.accent", "neon").unwrap();
        let s = Settings::load_in(&conn);
        assert_eq!((s.theme, s.accent), (Theme::Default, Accent::Purple));
    }

    #[test]
    fn the_editor_settings_are_kept_under_editor_keys_and_odd_values_read_as_the_default() {
        let db = TempDb::new("editor-keys");
        let conn = db.open();
        assert_eq!(Settings::load_in(&conn).look, Look::default());
        Change::TextSize(TextSize::Small).write_in(&conn).unwrap();
        Change::BodyFont(BodyFont::Mono).write_in(&conn).unwrap();
        Change::Spacing(Spacing::Compact).write_in(&conn).unwrap();
        Change::CodeWrap(true).write_in(&conn).unwrap();
        assert_eq!(read_meta_in(&conn, "editor.text_size").as_deref(), Some("small"));
        assert_eq!(read_meta_in(&conn, "editor.font").as_deref(), Some("mono"));
        assert_eq!(read_meta_in(&conn, "editor.line_spacing").as_deref(), Some("compact"));
        assert_eq!(read_meta_in(&conn, "editor.code_wrap").as_deref(), Some("1"));
        for k in ["editor.text_size", "editor.font", "editor.line_spacing"] {
            write_meta_in(&conn, k, "huge").unwrap();
        }
        let l = Settings::load_in(&conn).look;
        assert_eq!((l.size, l.font, l.spacing), (TextSize::Default, BodyFont::System, Spacing::Default));
    }

    #[test]
    fn the_keys_are_the_ones_the_rest_of_the_app_reads() {
        let db = TempDb::new("keys");
        let conn = db.open();
        Change::Appearance(Appearance::Light).write_in(&conn).unwrap();
        Change::Provider(Provider::Ollama).write_in(&conn).unwrap();
        Change::Spelling(false).write_in(&conn).unwrap();
        assert_eq!(read_meta_in(&conn, "appearance").as_deref(), Some("light"));
        assert_eq!(read_meta_in(&conn, "ai.provider").as_deref(), Some("ollama"));
        Change::Provider(Provider::Local).write_in(&conn).unwrap();
        Change::LocalHost("http://localhost:1234".into()).write_in(&conn).unwrap();
        Change::LocalModel("m".into()).write_in(&conn).unwrap();
        assert_eq!(read_meta_in(&conn, "ai.provider").as_deref(), Some("local"));
        assert_eq!(read_meta_in(&conn, "ai.local_host").as_deref(), Some("http://localhost:1234"));
        assert_eq!(read_meta_in(&conn, "ai.local_model").as_deref(), Some("m"));
        assert_eq!(Settings::load_in(&conn).provider, Provider::Local);
        // Nothing saved, or a word this build doesn't know: Claude Code.
        assert_eq!(provider_from_meta(None), Provider::Claude);
        assert_eq!(provider_from_meta(Some("Local")), Provider::Claude);
        assert_eq!(read_meta_in(&conn, "spelling.on").as_deref(), Some("0"));
        assert_eq!(log::device_name(&conn), read_meta_in(&conn, log::META_DEVICE_NAME).unwrap_or_default());
    }

    /// The block-drag switch: kept in meta under `editor.block_drag`, and
    /// read back as it was after a restart; on when nothing is saved.
    #[test]
    fn the_block_drag_switch_survives_a_restart() {
        let db = TempDb::new("block-drag");
        assert!(Settings::load_in(&db.open()).block_drag, "on when nothing is saved");
        Change::BlockDrag(false).write_in(&db.open()).unwrap();
        assert_eq!(read_meta_in(&db.open(), "editor.block_drag").as_deref(), Some("0"));
        assert!(!Settings::load_in(&db.open()).block_drag, "a new connection, as after a restart");
        Change::BlockDrag(true).write_in(&db.open()).unwrap();
        assert!(Settings::load_in(&db.open()).block_drag);
    }

    #[test]
    fn the_environment_wins_over_the_settings() {
        let s = Settings { ollama_host: "http://10.0.0.2:11434".into(), ollama_model: "a".into(), ..Settings::default() };
        let none = OllamaEnv::default();
        assert_eq!(none.host(&s), "http://10.0.0.2:11434");
        assert_eq!(none.model(&s), "a");
        let env = OllamaEnv { host: Some("http://box:1".into()), model: Some("b".into()) };
        assert_eq!(env.host(&s), "http://box:1");
        assert_eq!(env.model(&s), "b");
        assert_eq!(none.host(&Settings::default()), crate::ollama::DEFAULT_HOST);
        assert_eq!(none.model(&Settings::default()), crate::ollama::DEFAULT_MODEL);
    }

    #[test]
    fn typed_values_are_checked() {
        assert_eq!(check_ollama_host(" http://127.0.0.1:11434/ "), Ok("http://127.0.0.1:11434".into()));
        assert_eq!(check_ollama_host(""), Ok(String::new()));
        assert!(check_ollama_host("127.0.0.1:11434").is_err());
        assert!(check_ollama_host("http://").is_err());
        assert!(check_ollama_host("http://:11434").is_err());
        assert!(check_ollama_host("http://my host").is_err());
        assert!(check_ollama_host("file:///etc/passwd").is_err());
        assert_eq!(check_port("48123"), Ok(48123));
        for bad in ["", "80", "65536", "-1", "12ab"] {
            assert!(check_port(bad).is_err(), "{bad}");
        }
        assert_eq!(check_device_name("  Study Mac "), Ok("Study Mac".into()));
        assert!(check_device_name("  ").is_err());
        assert!(check_device_name("a\nb").is_err());
        assert!(check_device_name(&"x".repeat(65)).is_err());
    }

    #[test]
    fn a_wrong_ollama_address_is_an_error_at_once() {
        // A port nothing listens on, and no other test's listener is given: refused.
        let free = crate::test_ports::refused_port();
        let t = Instant::now();
        let e = ollama_models(&format!("http://127.0.0.1:{free}"), OLLAMA_TEST_TIMEOUT).unwrap_err();
        assert!(e.contains("Nothing is listening"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn an_address_that_never_answers_gives_up_without_hanging() {
        // Accepts the connection, then says nothing.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = silent.local_addr().unwrap().port();
        let t = Instant::now();
        let e = ollama_models(&format!("http://127.0.0.1:{port}"), Duration::from_millis(500)).unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(3), "waited {:?}", t.elapsed());
        assert!(!e.is_empty());
        drop(silent);
    }

    #[test]
    fn the_models_are_read_from_api_tags() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 1024];
            let n = s.read(&mut buf).unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).starts_with("GET /api/tags "));
            let body = r#"{"models":[{"name":"qwen3:8b"},{"name":"llama3.2:3b"}]}"#;
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let got = ollama_models(&format!("http://127.0.0.1:{port}"), OLLAMA_TEST_TIMEOUT).unwrap();
        assert_eq!(got.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["qwen3:8b", "llama3.2:3b"]);
        assert!(got.iter().all(|m| !m.cloud), "an older Ollama, without the fields: as today");
        server.join().unwrap();
    }

    /// 2m: `remote_host` marks one of Ollama's cloud models.
    #[test]
    fn a_model_with_a_remote_host_is_a_cloud_one() {
        let v: serde_json::Value = serde_json::from_str(r#"{"models":[{"name":"qwen3:8b"},{"name":"gpt-oss:120b-cloud","remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443"},{"name":"odd","remote_host":""}]}"#).unwrap();
        let got = models_from(&v).unwrap();
        assert_eq!(got, [OllamaModel { name: "qwen3:8b".into(), cloud: false }, OllamaModel { name: "gpt-oss:120b-cloud".into(), cloud: true }, OllamaModel { name: "odd".into(), cloud: false }]);
    }
}
