//! Settings › AI with OpenRouter chosen (the owner's own build only): the
//! key, kept in memory only; the model (its id; prices beside it come in
//! the next round); the highest price per question; and plainly, what
//! works with it today.

use super::*;
use crate::openrouter;

pub struct Row {
    pub key_field: Entity<TextField>,
    pub model_field: Entity<TextField>,
    pub limit_field: Entity<TextField>,
    /// Whether OpenRouter took the key in memory (Check).
    pub check: KeyCheck,
    /// Bumped by each Check, Remove and new key: an answer counts only
    /// for the check it was asked for.
    check_n: u64,
}

#[cfg(test)]
thread_local! {
    /// Tests: the key row's lines as drawn.
    pub(crate) static KEY_SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The key row's line, recorded for tests.
fn said(text: String) -> String {
    #[cfg(test)]
    KEY_SAID.with(|k| k.borrow_mut().push(text.clone()));
    text
}

/// The key's Check (design A, step 6).
#[derive(Clone, Debug, PartialEq)]
pub enum KeyCheck {
    NotYet,
    Checking,
    Good,
    /// Why not, never with the key.
    Failed(String),
}

impl Row {
    pub fn new(cx: &mut App) -> Self {
        Row {
            key_field: cx.new(|cx| TextField::new(cx).secret().placeholder("sk-or-v1-\u{2026}")),
            model_field: cx.new(|cx| TextField::new(cx).placeholder(openrouter::DEFAULT_MODEL)),
            limit_field: cx.new(|cx| TextField::new(cx).placeholder("0.05")),
            check: KeyCheck::NotYet,
            check_n: 0,
        }
    }
}

/// Kept as it was: it warns (settings-page-a.md, step 4).
pub const KEY_ABOUT: &str = "Kept only while the app runs: it's asked for again after each start, and never saved.";
pub const SHORT_LIMIT: &str = "The answer stops before it would cost more.";
pub const SHORT_WORKS: &str = "Never a locked note; only hosts that keep nothing.";
pub const WORKS_ABOUT: &str = "Your notes go to OpenRouter only through the app's tools, never a locked note; only hosts that keep nothing are used.";

/// What works with OpenRouter today, said in the row.
pub const WORKS: &[(&str, &str)] = &[
    ("Reading, searching and changing notes", "yes; how well depends on the model"),
    ("Undo of its changes, the live steps, Ask About", "yes"),
    ("Looking at pictures", "no, as with Ollama"),
    ("Web search and opening pages", "no; only with Claude Code"),
    ("The answer appearing as it's written", "no, it comes all at once"),
    ("Live (speaking)", "no"),
    ("Naming chats by the AI", "no; named from the first message"),
];

/// The fields' texts as saved, when the card opens; the key field empty.
pub fn opened<H: SettingsHost>(h: &mut H, cx: &mut Context<H>) {
    let s = h.settings_mut();
    let (model, cents) = (s.values.openrouter_model.clone(), s.values.openrouter_limit_cents);
    let r = &s.openrouter;
    r.key_field.update(cx, |f, cx| f.forget(cx));
    r.model_field.update(cx, |f, cx| f.set_text(&model, cx));
    r.limit_field.update(cx, |f, cx| f.set_text(&format!("{:.2}", f64::from(cents) / 100.), cx));
}

/// A field's Return or focus loss.
pub fn commit<H: SettingsHost>(h: &mut H, f: Field, window: &mut Window, cx: &mut Context<H>) {
    let r = &h.settings().openrouter;
    match f {
        Field::OpenRouterKey => {
            let field = r.key_field.clone();
            let typed = field.read(cx).text().to_string();
            if typed.is_empty() {
                return;
            }
            // Out of the field at once, whatever becomes of it.
            field.update(cx, |f, cx| f.forget(cx));
            match openrouter::set_key(&typed) {
                Ok(()) => {
                    h.settings_mut().errors.remove(&f);
                    key_set(h);
                    key_changed(h, window, cx);
                }
                Err(e) => {
                    h.settings_mut().errors.insert(f, e.into());
                }
            }
            cx.notify();
        }
        Field::OpenRouterModel => {
            let typed = r.model_field.read(cx).text().trim().to_string();
            match check_model(&typed) {
                Ok(m) => {
                    h.settings_mut().errors.remove(&f);
                    change(h, Change::OpenRouterModel(m), window, cx);
                }
                Err(e) => {
                    h.settings_mut().errors.insert(f, e);
                }
            }
            cx.notify();
        }
        Field::OpenRouterLimit => {
            let typed = r.limit_field.read(cx).text().to_string();
            match check_limit(&typed) {
                Ok(c) => {
                    h.settings_mut().errors.remove(&f);
                    change(h, Change::OpenRouterLimit(c), window, cx);
                }
                Err(e) => {
                    h.settings_mut().errors.insert(f, e);
                }
            }
            cx.notify();
        }
        _ => {}
    }
}

/// A key added or removed: not checked, and an answer still coming for
/// the one before doesn't count.
pub(crate) fn key_set<H: SettingsHost>(h: &mut H) {
    let r = &mut h.settings_mut().openrouter;
    r.check = KeyCheck::NotYet;
    r.check_n += 1;
}

/// Check: one free call to OpenRouter's key endpoint, off the main
/// thread. Its answer counts only for this check (no Remove, new key or
/// other Check since).
pub(crate) fn check<H: SettingsHost>(h: &mut H, cx: &mut Context<H>) {
    let Some(key) = openrouter::key() else { return };
    let url = openrouter::key_check_url();
    let r = &mut h.settings_mut().openrouter;
    r.check = KeyCheck::Checking;
    r.check_n += 1;
    let n = r.check_n;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let got = cx.background_executor().spawn(async move { openrouter::check_key(&url, &key) }).await;
        let _ = this.update(cx, |h: &mut H, cx| {
            let r = &mut h.settings_mut().openrouter;
            if r.check_n == n {
                r.check = match got {
                    Ok(()) => KeyCheck::Good,
                    Err(e) => KeyCheck::Failed(e),
                };
                cx.notify();
            }
        });
    })
    .detach();
}

/// Added or removed: the AI panel's line and Send follow.
fn key_changed<H: SettingsHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let v = h.settings().values.clone();
    h.apply_setting(&Change::OpenRouterModel(v.openrouter_model), window, cx);
}

/// A model id as typed: empty is the default; otherwise `maker/name`, in
/// the characters OpenRouter's ids use.
pub fn check_model(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    let ok = s.len() <= 120 && s.contains('/') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-._:/~".contains(c));
    if ok { Ok(s.to_string()) } else { Err("A model id looks like deepseek/deepseek-v4.1-flash-1214.".into()) }
}

/// Dollars as typed ("0.05", "$1"), in cents: from 1 cent to $100.
pub fn check_limit(s: &str) -> Result<u32, String> {
    let t = s.trim().trim_start_matches('$').trim();
    let d: f64 = t.parse().map_err(|_| "Type an amount in dollars, like 0.05.".to_string())?;
    let c = (d * 100.).round();
    if !(1. ..=10_000.).contains(&c) {
        return Err("From $0.01 to $100.".into());
    }
    Ok(c as u32)
}

/// The rows, under the provider's.
pub fn rows<H: SettingsHost>(s: &SettingsState, window: &Window, cx: &mut Context<H>) -> Vec<AnyElement> {
    let r = &s.openrouter;
    let v = &s.values;
    let model = if v.openrouter_model.trim().is_empty() { openrouter::DEFAULT_MODEL.to_string() } else { v.openrouter_model.trim().to_string() };
    let key = match openrouter::key() {
        Some(_) => {
            let remove = button("openrouter-key-remove", "Remove", cx, |h: &mut H, window, cx| {
                openrouter::forget_key();
                key_set(h);
                key_changed(h, window, cx);
                cx.notify();
            });
            match &r.check {
                // Never the key, nor any part of it (the owner, 2026-12-23).
                KeyCheck::Good => div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(note(said("Key added \u{2713}".into())).debug_selector(|| "openrouter-key-checked".into()))
                    .child(remove),
                state => div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(note(said("Key added".into())).debug_selector(|| "openrouter-key-added".into()))
                            .child(if *state == KeyCheck::Checking {
                                note("Checking\u{2026}").debug_selector(|| "openrouter-key-checking".into()).into_any_element()
                            } else {
                                button("openrouter-key-check", "Check", cx, |h: &mut H, _, cx| check(h, cx)).debug_selector(|| "openrouter-key-check".into()).into_any_element()
                            })
                            .child(remove),
                    )
                    .children(match state {
                        KeyCheck::Failed(why) => Some(error("openrouter-key-check-error", &said(why.clone()))),
                        _ => None,
                    }),
            }
        }
        None => div().flex().items_center().gap(px(8.)).child(input(&r.key_field, 280., window, cx)),
    };
    let key = block("OpenRouter key", Some(KEY_ABOUT))
        .child(key)
        .children(s.errors.get(&Field::OpenRouterKey).map(|e| error("openrouter-key-error", e)));

    let models = block("Model", Some("Any model id from openrouter.ai/models can be typed."))
        .child(div().flex().flex_wrap().gap(px(6.)).children(openrouter::MODELS.iter().enumerate().map(|(i, id)| {
            let on = *id == model;
            let chosen = (*id).to_string();
            div()
                .id(("openrouter-model", i))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(crate::design::shape::radius()))
                .border_1()
                .border_color(if on { color::primary() } else { color::border() })
                .text_size(px(crate::design::shape::ui_small()))
                .cursor_pointer()
                .hover(|d| d.bg(color::muted()))
                .on_click(cx.listener(move |h, _, window, cx| {
                    let m = chosen.clone();
                    h.settings().openrouter.model_field.clone().update(cx, |f, cx| f.set_text(&m, cx));
                    change(h, Change::OpenRouterModel(m), window, cx);
                }))
                .child(*id)
        })))
        .child(input(&r.model_field, 320., window, cx))
        .children(s.errors.get(&Field::OpenRouterModel).map(|e| error("openrouter-model-error", e)))
        .child(note(format!("Using {model}.")).debug_selector(|| "openrouter-model-used".into()));

    let limit = block_with(
        "Highest price per question",
        Some(&info_words(SHORT_LIMIT, openrouter::LIMIT_ABOUT)),
        Some(info(s, "openrouter-limit", SHORT_LIMIT, openrouter::LIMIT_ABOUT, window, cx)),
    )
        .child(div().flex().items_center().gap(px(6.)).child(note("$")).child(input(&r.limit_field, 90., window, cx)))
        .children(s.errors.get(&Field::OpenRouterLimit).map(|e| error("openrouter-limit-error", e)));

    // From the list as read for the last question: never asked here.
    let thinks = openrouter::known_model(&model).map(|m| m.thinks);
    let thinking = block("Thinking", Some("How long the model thinks before it answers. Thinking costs tokens too; the cost line says how many."));
    let thinking = if thinks == Some(false) {
        thinking.child(note("This model doesn't think.").debug_selector(|| "openrouter-thinking-none".into()))
    } else {
        let chosen: &'static str = openrouter::THINKING.iter().map(|t| t.0).find(|t| *t == v.openrouter_thinking).unwrap_or("");
        thinking.child(choice(openrouter::THINKING, chosen, cx, |t| Change::OpenRouterThinking(t.to_string())))
    };
    let cheapest = row("Cheapest host", Some(openrouter::CHEAPEST_ABOUT), switch("openrouter-cheapest", v.openrouter_cheapest, cx, Change::OpenRouterCheapest));

    let works = block_with("What works with OpenRouter", Some(&info_words(SHORT_WORKS, WORKS_ABOUT)), Some(info(s, "openrouter-works", SHORT_WORKS, WORKS_ABOUT, window, cx))).children(
        WORKS.iter().map(|(what, how)| note(format!("{what}: {how}"))),
    );
    vec![key.into_any_element(), models.into_any_element(), limit.into_any_element(), thinking.into_any_element(), cheapest.into_any_element(), works.into_any_element()]
}

#[cfg(test)]
mod checks {
    use super::{check_limit, check_model};

    #[test]
    fn a_limit_is_read_in_dollars() {
        assert_eq!(check_limit("0.05"), Ok(5));
        assert_eq!(check_limit("$1"), Ok(100));
        assert_eq!(check_limit(" 0.255 "), Ok(26));
        assert!(check_limit("0").is_err());
        assert!(check_limit("abc").is_err());
        assert!(check_limit("1000").is_err());
    }

    #[test]
    fn a_model_id_is_checked() {
        assert_eq!(check_model(""), Ok(String::new()));
        assert_eq!(check_model(" deepseek/deepseek-v4.1-flash-1214 ").as_deref(), Ok("deepseek/deepseek-v4.1-flash-1214"));
        assert!(check_model("~deepseek/deepseek-flash-latest:tee").is_ok());
        assert!(check_model("no-slash").is_err());
        assert!(check_model("a/b c").is_err());
    }
}
