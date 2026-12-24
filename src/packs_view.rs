//! Find packs and a pack's preview: one view (`PacksView`), which a card
//! over the window hosts for now and a tab can host later unchanged
//! (`docs/design/packs-in-the-apps.md` §7, mocks 1, 2 and 13).
//!
//! Searching waits for a pause in typing; a subject or a sort searches at
//! once. Every call runs on the background executor; an answer that comes
//! after a newer question is dropped. The preview is read only: every
//! note's title, and the first notes' text, which the server sends before
//! any download.

use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer, color, icon, shape};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::BlockKind;
use learning_skills_net::packs::{Detail, Found, PackError, PacksApi, Search, Sort, Summary};
use std::sync::Arc;
use std::time::Duration;

actions!(packs_view, [ClosePacks]);

const CONTEXT: &str = "PacksView";
/// How long typing pauses before it searches.
const PAUSE: Duration = Duration::from_millis(300);

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", ClosePacks, Some(CONTEXT))]);
}

/// What the view asks of whoever hosts it.
pub enum PacksEvent {
    Close,
    /// Download… on a pack's preview: the pack as previewed.
    Download(Box<Detail>),
}

impl EventEmitter<PacksEvent> for PacksView {}

#[derive(Default)]
struct Results {
    found: Option<Found>,
    error: Option<PackError>,
    loading: bool,
}

struct Preview {
    summary: Summary,
    detail: Option<Detail>,
    error: Option<PackError>,
    /// The note shown, an index into `detail.notes`.
    note: usize,
}

pub struct PacksView {
    /// None: no server in this build.
    api: Option<Arc<dyn PacksApi>>,
    query: Entity<TextField>,
    subject: Option<String>,
    sort: Sort,
    results: Results,
    preview: Option<Preview>,
    /// Bumped by every question; an older answer is dropped.
    asked: u64,
    focus: FocusHandle,
    _events: Subscription,
}

impl Focusable for PacksView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PacksView {
    pub fn new(api: Option<Arc<dyn PacksApi>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextField::new(cx).placeholder("Search packs"));
        let events = cx.subscribe_in(&query, window, |v, _, ev: &TextFieldEvent, _, cx| match ev {
            TextFieldEvent::Changed => v.search_soon(cx),
            TextFieldEvent::Submit { .. } => v.search(cx),
            TextFieldEvent::Cancel => cx.emit(PacksEvent::Close),
        });
        let mut v = PacksView { api, query, subject: None, sort: Sort::Best, results: Results::default(), preview: None, asked: 0, focus: cx.focus_handle(), _events: events };
        v.search(cx);
        v
    }

    /// The search field, to focus when the view is shown.
    pub fn query_field(&self) -> &Entity<TextField> {
        &self.query
    }

    #[cfg(test)]
    pub fn query_text(&self, cx: &App) -> String {
        self.query.read(cx).text().to_string()
    }

    /// The results' titles, as listed.
    #[cfg(test)]
    pub fn result_titles(&self) -> Vec<String> {
        self.results.found.as_ref().map(|f| f.packs.iter().map(|p| p.title.clone()).collect()).unwrap_or_default()
    }

    /// What the view says in place of results or a pack, if anything.
    pub fn notice(&self) -> Option<String> {
        if self.api.is_none() {
            return Some("Packs aren\u{2019}t online yet.".into());
        }
        if let Some(p) = &self.preview {
            return p.error.as_ref().map(message);
        }
        if let Some(e) = &self.results.error {
            return Some(message(e));
        }
        match &self.results.found {
            Some(f) if f.packs.is_empty() && !self.results.loading => Some("No packs match. Try fewer words, or another subject.".into()),
            _ => None,
        }
    }

    /// The shown note's text, a line per block, if the server sent it.
    #[cfg(test)]
    pub fn shown_note_text(&self) -> Option<String> {
        let (d, i) = self.preview.as_ref().and_then(|p| p.detail.as_ref().map(|d| (d, p.note)))?;
        let blocks = note_blocks(d, i)?;
        Some(blocks.iter().map(|b| b.text.text.clone()).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n"))
    }

    fn question(&self, cx: &App) -> Search {
        Search { text: self.query.read(cx).text().trim().to_string(), subject: self.subject.clone(), sort: self.sort, page: 1 }
    }

    /// Search after a pause in typing.
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |v, cx| {
                if v.asked == asked {
                    v.search(cx);
                }
            });
        })
        .detach();
    }

    /// Search now.
    pub fn search(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.asked += 1;
        let asked = self.asked;
        let q = self.question(cx);
        self.results.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.search(&q) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.asked != asked {
                    return;
                }
                v.results.loading = false;
                match r {
                    Ok(f) => {
                        v.results.found = Some(f);
                        v.results.error = None;
                    }
                    Err(e) => {
                        v.results.found = None;
                        v.results.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A subject or a sort searches at once, and typing goes on in the
    /// search field.
    fn set_subject(&mut self, subject: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.subject = subject;
        window.focus(&self.query.focus_handle(cx), cx);
        self.search(cx);
    }

    fn set_sort(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        self.sort = sort;
        window.focus(&self.query.focus_handle(cx), cx);
        self.search(cx);
    }

    /// Open result `i`'s pack.
    fn open_pack(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(api), Some(summary)) = (self.api.clone(), self.results.found.as_ref().and_then(|f| f.packs.get(i)).cloned()) else { return };
        let id = summary.id.clone();
        self.preview = Some(Preview { summary, detail: None, error: None, note: 0 });
        window.focus(&self.focus, cx);
        self.load_detail(api, id, cx);
    }

    /// Open pack `id` from its link ("Open in Robora"): its preview, its
    /// title once it's loaded. `id` was checked by `pack_from_link`.
    pub fn open_pack_id(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let summary = Summary {
            id: id.clone(),
            title: String::new(),
            description: String::new(),
            subject: String::new(),
            exam: None,
            language: String::new(),
            author: String::new(),
            licence: String::new(),
            version: 0,
            updated_at: 0,
            downloads: 0,
        };
        self.preview = Some(Preview { summary, detail: None, error: None, note: 0 });
        window.focus(&self.focus, cx);
        self.load_detail(api, id, cx);
    }

    fn load_detail(&mut self, api: Arc<dyn PacksApi>, id: String, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.detail(&id, None) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.asked != asked {
                    return;
                }
                if let Some(p) = v.preview.as_mut() {
                    match r {
                        Ok(d) => {
                            // Opened from a link: its title comes with it.
                            if p.summary.title.is_empty() {
                                p.summary.title = d.title.clone();
                            }
                            p.detail = Some(d);
                            p.error = None;
                        }
                        Err(e) => p.error = Some(e),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Back to the results, as they were.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        window.focus(&self.query.focus_handle(cx), cx);
        cx.notify();
    }

    /// Ask again after an error: the pack, or the search.
    fn retry(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        match self.preview.as_mut() {
            Some(p) => {
                p.error = None;
                let id = p.summary.id.clone();
                self.load_detail(api, id, cx);
            }
            None => self.search(cx),
        }
    }
}

/// What a refusal or a failure says to the person reading.
pub(crate) fn message(e: &PackError) -> String {
    match e {
        PackError::Offline => "Can't reach the server. Your notes are fine; try again when you're online.".into(),
        PackError::Busy | PackError::RetryLater => "The server is busy. Try again in a minute.".into(),
        PackError::Gone(_) => "This pack was removed by its author. Copies people downloaded are theirs to keep.".into(),
        PackError::NotFound => "This pack isn't there any more.".into(),
        PackError::BadAnswer(_) => "The server's answer didn't look right, so it isn't shown.".into(),
        PackError::NotYours(_) => "Only the pack's author can do that. Sign in with the account that published it.".into(),
        e if technical(e) => "The server didn't take this. Check for an app update, then try again.".into(),
        other => other.to_string(),
    }
}

/// What Copy Details copies for `e`: the server's own text, when it was
/// a code or technical text and so isn't what's shown.
pub(crate) fn details(e: &PackError) -> Option<String> {
    technical(e).then(|| crate::feedback::details("A pack server refusal", &e.to_string()))
}

/// A refusal not written for people: one the app checks for itself
/// before sending (so seen only when the app and the server disagree), or
/// one whose words don't start a sentence. A server sentence starts with
/// a capital and passes through.
fn technical(e: &PackError) -> bool {
    match e {
        PackError::Refused { code, message } => {
            matches!(code.as_str(), "bad_pack" | "too_many_svgs" | "bad_request") || !message.chars().next().is_some_and(char::is_uppercase)
        }
        _ => false,
    }
}

fn can_retry(e: &PackError) -> bool {
    matches!(e, PackError::Offline | PackError::Busy | PackError::RetryLater | PackError::BadAnswer(_))
}

/// `n` as the pack pages show it: 999, 1.2k, 12.3k, 2M.
pub fn downloads(n: u64) -> String {
    match n {
        n if n < 1000 => n.to_string(),
        n if n < 1_000_000 => format!("{:.1}k", n as f64 / 1000.0).replace(".0k", "k"),
        n => format!("{:.1}M", n as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}


/// A licence in a line, for its card.
pub fn licence_line(id: &str) -> &'static str {
    match id {
        "CC-BY-4.0" => "Others may share and change it, if they credit the author.",
        "CC-BY-SA-4.0" => "Others may share and change it, if they credit the author and share their changes the same way.",
        "CC-BY-NC-4.0" => "Others may share and change it, if they credit the author and don't sell it.",
        "personal-use" => "For your own study. Don't share it on.",
        _ => "",
    }
}

pub(crate) fn licence_name(id: &str) -> String {
    learning_skills_engine::pack_licences().into_iter().find(|l| l.id == id).map(|l| l.name).unwrap_or_else(|| id.to_string())
}

fn subject_name(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Note `i`'s blocks, its links shown as the linked notes' titles; none
/// when the server didn't send its text.
fn note_blocks(d: &Detail, i: usize) -> Option<Vec<learning_skills_core::Block>> {
    let key = &d.notes.get(i)?.key;
    let mut md = d.first_notes.iter().find(|n| &n.key == key)?.markdown.clone();
    for n in &d.notes {
        md = md.replace(&format!("[[{}]]", n.key), &n.title);
    }
    Some(learning_skills_core::format::markdown::from_markdown(&md))
}

/// How deep note `i` sits in the pack's tree.
fn depth(d: &Detail, i: usize) -> usize {
    let mut n = 0;
    let mut parent = d.notes.get(i).and_then(|x| x.parent.clone());
    while let Some(p) = parent {
        n += 1;
        if n > 32 {
            break;
        }
        parent = d.notes.iter().find(|x| x.key == p).and_then(|x| x.parent.clone());
    }
    n
}

fn chip(id: String, label: String, on: bool) -> Stateful<Div> {
    let sel = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || sel.clone())
        .px(px(10.))
        .py(px(3.))
        .rounded(px(shape::radius()))
        .text_size(px(shape::ui_caption()))
        .cursor_control()
        .map(|d| if on { d.bg(color::primary()).text_color(color::primary_foreground()) } else { d.bg(color::secondary()).text_color(color::secondary_foreground()).hover(|s| s.bg(color::secondary_hover())) })
        .child(label)
}

impl Render for PacksView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.preview.is_some() { self.render_preview(cx) } else { self.render_search(window, cx) };
        div()
            .id("packs-view")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &ClosePacks, _, cx| cx.emit(PacksEvent::Close)))
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .text_color(color::foreground())
            .child(body)
    }
}

impl PacksView {
    fn notice_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.notice()?;
        let retry = self.preview.as_ref().map_or(self.results.error.as_ref(), |p| p.error.as_ref()).is_some_and(can_retry);
        Some(
            div()
                .id("packs-notice")
                .debug_selector(|| "packs-notice".into())
                .py(px(24.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .text_size(px(shape::ui_text()))
                .text_color(color::muted_foreground())
                .child(text)
                .when(retry, |d| {
                    d.child(
                        div()
                            .id("packs-retry")
                            .debug_selector(|| "packs-retry".into())
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(shape::radius()))
                            .bg(color::secondary())
                            .text_color(color::secondary_foreground())
                            .cursor_control()
                            .hover(|s| s.bg(color::secondary_hover()))
                            .on_click(cx.listener(|v, _, _, cx| v.retry(cx)))
                            .child("Try Again"),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_search(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let online = self.api.is_some();
        let subjects = learning_skills_engine::pack_subjects();
        let rows: Vec<AnyElement> = self
            .results
            .found
            .as_ref()
            .map(|f| f.packs.clone())
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let meta = format!("by {} \u{b7} {} downloads \u{b7} {}", p.author, downloads(p.downloads), licence_name(&p.licence));
                div()
                    .id(("packs-row", i))
                    .debug_selector(move || format!("packs-row-{i}"))
                    .px(px(10.))
                    .py(px(10.))
                    .flex()
                    .gap(px(10.))
                    .rounded(px(shape::radius()))
                    .border_b_1()
                    .border_color(color::border())
                    .cursor_control()
                    .hover(|s| s.bg(color::sidebar_hover()))
                    .on_click(cx.listener(move |v, _, window, cx| v.open_pack(i, window, cx)))
                    .child(div().pt(px(2.)).child(icon("package", 14., color::muted_foreground())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).overflow_hidden().whitespace_nowrap().text_ellipsis().child(p.title))
                            .child(div().text_size(px(shape::ui_text())).overflow_hidden().whitespace_nowrap().text_ellipsis().child(p.description))
                            .child(div().text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).child(meta)),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(24.))
            .gap(px(12.))
            .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child("Find packs"))
            .child(
                div()
                    .text_size(px(shape::ui_text()))
                    .text_color(color::muted_foreground())
                    .child("Notes other people chose to share. Downloading makes your own copy to change as you like."),
            )
            .when(online, |d| {
                d.child(
                    div()
                        .id("packs-query")
                        .debug_selector(|| "packs-query".into())
                        .px(px(10.))
                        .py(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(shape::radius()))
                        .bg(color::field())
                        .border_1()
                        .border_color(color::field_edge(color::border()))
                        .map(|d| crate::design::text_field::ring(d, crate::design::text_field::has_keys(&self.query, window, cx)))
                        .text_size(px(shape::ui_text()))
                        .child(icon("search", 14., color::muted_foreground()))
                        .child(div().flex_1().min_w_0().flex().child(self.query.clone())),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(chip("packs-subject-all".into(), "All subjects".into(), self.subject.is_none()).on_click(cx.listener(|v, _, window, cx| v.set_subject(None, window, cx))))
                        .children(subjects.into_iter().map(|s| {
                            let on = self.subject.as_deref() == Some(s.as_str());
                            let pick = s.clone();
                            chip(format!("packs-subject-{s}"), subject_name(&s), on).on_click(cx.listener(move |v, _, window, cx| v.set_subject(Some(pick.clone()), window, cx)))
                        })),
                )
                .child(div().flex().gap(px(6.)).children([(Sort::Best, "best", "Best match"), (Sort::Downloads, "downloads", "Most downloaded"), (Sort::Newest, "newest", "Newest")].into_iter().map(
                    |(sort, id, label)| chip(format!("packs-sort-{id}"), label.into(), self.sort == sort).on_click(cx.listener(move |v, _, window, cx| v.set_sort(sort, window, cx))),
                )))
            })
            .child(div().id("packs-results").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows).children(self.notice_box(cx)))
            .into_any_element()
    }

    fn render_preview(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let back = div()
            .id("packs-back")
            .debug_selector(|| "packs-back".into())
            .text_size(px(shape::ui_text()))
            .text_color(color::muted_foreground())
            .cursor_control()
            .hover(|s| s.text_color(color::foreground()))
            .on_click(cx.listener(|v, _, window, cx| v.back(window, cx)))
            .child("\u{2190} All packs");
        let Some(p) = self.preview.as_ref() else { return div().into_any_element() };
        let Some(d) = p.detail.as_ref() else {
            return div().p(px(24.)).flex().flex_col().gap(px(12.)).child(back).child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(p.summary.title.clone())).children(self.notice_box(cx)).into_any_element();
        };
        let by = format!("by {} \u{b7} version {} \u{b7} updated {}", d.author, d.version, learning_skills_packs::long_date(d.updated_at));
        let mut facts = vec![format!("{} notes", d.notes.len()), format!("{} pictures", d.pictures), format!("{} downloads", downloads(d.downloads)), subject_name(&d.subject)];
        facts.extend(d.exam.clone());
        let notes: Vec<AnyElement> = d
            .notes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let on = i == p.note;
                div()
                    .id(("packs-note", i))
                    .debug_selector(move || format!("packs-note-{i}"))
                    .pl(px(6. + depth(d, i) as f32 * 14.))
                    .pr(px(6.))
                    .py(px(4.))
                    .rounded(px(shape::radius()))
                    .text_size(px(shape::ui_text()))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .cursor_control()
                    .map(|x| if on { x.bg(color::sidebar_selected()).text_color(color::sidebar_text_on()) } else { x.hover(|s| s.bg(color::sidebar_hover())) })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(p) = v.preview.as_mut() {
                            p.note = i;
                        }
                        cx.notify();
                    }))
                    .child(n.title.clone())
                    .into_any_element()
            })
            .collect();
        let shown_title = d.notes.get(p.note).map(|n| n.title.clone()).unwrap_or_default();
        let content: AnyElement = match note_blocks(d, p.note) {
            Some(blocks) => div().flex().flex_col().gap(px(8.)).children(blocks.iter().map(block)).into_any_element(),
            None => div()
                .id("packs-note-later")
                .debug_selector(|| "packs-note-later".into())
                .text_size(px(shape::ui_text()))
                .text_color(color::muted_foreground())
                .child("Download the pack to read this note.")
                .into_any_element(),
        };
        div()
            .id("packs-preview")
            .debug_selector(|| "packs-preview".into())
            .flex_1()
            .min_h_0()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(back)
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(d.title.clone()))
                            .child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child(by))
                            .child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child(facts.join(" \u{b7} ")))
                            .child(
                                div()
                                    .id("packs-download")
                                    .debug_selector(|| "packs-download".into())
                                    .mt(px(8.))
                                    .px(px(14.))
                                    .py(px(6.))
                                    .w(px(120.))
                                    .flex()
                                    .justify_center()
                                    .rounded(px(shape::radius()))
                                    .bg(color::button_primary())
                                    .text_color(color::button_primary_foreground())
                                    .text_size(px(shape::ui_text()))
                                    .cursor_control()
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        if let Some(d) = v.preview.as_ref().and_then(|p| p.detail.clone()) {
                                            cx.emit(PacksEvent::Download(Box::new(d)));
                                        }
                                    }))
                                    .child("Download\u{2026}"),
                            ),
                    )
                    .child(
                        div()
                            .w(px(240.))
                            .flex_none()
                            .p(px(12.))
                            .rounded(px(shape::radius()))
                            .bg(color::secondary())
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_size(px(shape::ui_text())).font_weight(FontWeight::SEMIBOLD).child(licence_name(&d.licence)))
                            .child(div().text_size(px(shape::ui_caption())).child(licence_line(&d.licence))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(16.))
                    .border_t_1()
                    .border_color(color::border())
                    .pt(px(12.))
                    .child(
                        div()
                            .id("packs-notes")
                            .w(px(240.))
                            .flex_none()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(div().pb(px(6.)).text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).child("IN THIS PACK"))
                            .children(notes),
                    )
                    .child(
                        div()
                            .id("packs-note-view")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(shown_title))
                                    .child(div().px(px(8.)).py(px(1.)).rounded(px(shape::radius())).bg(color::secondary()).text_size(px(shape::ui_caption())).child("Read only")),
                            )
                            .child(content),
                    ),
            )
            .into_any_element()
    }
}

/// A block of a note, read only.
fn block(b: &learning_skills_core::Block) -> AnyElement {
    let text = b.text.text.clone();
    let base = div().w_full().min_w_0().whitespace_normal().text_size(px(14.));
    match &b.kind {
        BlockKind::Heading { level } => base.text_size(px(if *level <= 1 { 18. } else { 16. })).font_weight(FontWeight::SEMIBOLD).child(text),
        BlockKind::Bullet => base.child(format!("\u{2022} {text}")),
        BlockKind::Ordered => base.child(format!("\u{2013} {text}")),
        BlockKind::Quote => base.pl(px(10.)).border_l_2().border_color(color::border()).child(text),
        BlockKind::Code { .. } => base.p(px(8.)).rounded(px(shape::radius())).bg(color::secondary()).font_family("monospace").child(text),
        BlockKind::Image { src, .. } => {
            let name = src.rsplit('/').next().unwrap_or(src).to_string();
            base.h(px(120.)).w(px(220.)).flex().items_center().justify_center().rounded(px(shape::radius())).bg(color::secondary()).text_color(color::muted_foreground()).child(name)
        }
        _ => base.child(text),
    }
    .into_any_element()
}

#[cfg(test)]
#[path = "packs_view_tests.rs"]
mod tests;

#[cfg(test)]
impl PacksView {
    /// The title the open preview shows, if a pack is open.
    pub fn preview_title(&self) -> Option<String> {
        self.preview.as_ref().map(|p| p.summary.title.clone())
    }
}
