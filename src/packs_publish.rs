//! Publish…: a note and everything under it, as a pack
//! (`docs/design/packs-in-the-apps.md` §3 and §7, mocks 8, 9, 9b and 9c).
//!
//! Two steps in one sheet. The details: title, description, subject,
//! exam, language, tags, the licence, and the author's name the first
//! time. Then the check of what will be public: the notes, the pictures,
//! the links that point out of the pack, what's left out, and what the
//! scan found. A key in a link or a path on a computer must be taken out
//! (the server refuses them); an email, a phone number, a bank number or
//! a username must be taken out or kept, one by one; and the author ticks
//! that it's theirs to share. Only then does Publish turn on.
//!
//! The pack is built on the main thread, reading only. Publish builds it
//! again: if the notes changed since the check, it's checked again and
//! not sent, so what's sent is always what was checked. The upload runs
//! in the background.

use crate::account_client::AccountState;
use crate::app::Workspace;
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer, color, dialog, icon, shape};
use crate::packs_download::{plural, show_toast};
use crate::packs_ui::backend;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{DocId, Library};
use learning_skills_net::packs::{PackError, Published};
use learning_skills_packs::{FindingKind, Meta};
use std::collections::HashSet;

actions!(packs_publish, [ClosePublish]);

const CONTEXT: &str = "PacksPublish";

/// `meta`: the name shown on the packs this Mac publishes.
pub const AUTHOR_KEY: &str = "packs.author";

/// The languages offered: code, name.
const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("nl", "Dutch"), ("fr", "French"), ("de", "German"), ("es", "Spanish")];

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", ClosePublish, Some(CONTEXT))]);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Details,
    Check,
}

struct Fields {
    title: Entity<TextField>,
    description: Entity<TextField>,
    exam: Entity<TextField>,
    tags: Entity<TextField>,
    /// Asked only until a name is saved.
    author: Option<Entity<TextField>>,
}

/// One thing the scan found, as shown.
struct Shown {
    /// Taken out before publishing (the server refuses it).
    block: bool,
    /// "Brackets, line 1: a path on a computer"
    label: String,
    text: String,
    /// The note to show; `None` for the pack's own details.
    doc: Option<DocId>,
    /// Which finding it is, across checks: kept stays kept.
    id: (String, usize, String),
}

struct Checked {
    hash: String,
    notes: Vec<String>,
    pictures: usize,
    /// "Factorising → Quadratic formula"
    links_out: Vec<String>,
    /// "1 recording and 2 attached files", if anything.
    not_included: Option<String>,
    findings: Vec<Shown>,
}

/// What the sheet says above its footer, if anything.
struct Notice {
    text: String,
    retry: bool,
    sign_in: bool,
    /// The server's own text behind Copy Details, when it isn't shown.
    details: Option<String>,
}

pub struct PublishSheet {
    root: DocId,
    root_title: String,
    step: Step,
    f: Fields,
    subject: String,
    language: String,
    licence: String,
    check: Option<Checked>,
    /// An update of this pack (My packs' Publish an update…), not a new one.
    into: Option<String>,
    kept: HashSet<(String, usize, String)>,
    permission: bool,
    busy: bool,
    notice: Option<Notice>,
    focus: FocusHandle,
    _events: Vec<Subscription>,
}

/// `meta` key: what was published as pack `id`, and from which notes.
fn published_key(id: &str) -> String {
    format!("packs.published.{id}")
}

/// Remember that pack `id` came from `root`, with `meta` (this Mac only).
pub fn remember_published(id: &str, root: DocId, meta: &Meta) {
    let v = serde_json::json!({
        "root": root.0, "title": meta.title, "description": meta.description, "subject": meta.subject,
        "exam": meta.exam, "language": meta.language, "tags": meta.tags, "licence": meta.licence,
    });
    crate::persistence::write_meta(&published_key(id), &v.to_string());
}

/// Pack `id`'s notes in this library and what was sent last, if it was
/// published from this Mac and its notes are still here.
pub(crate) fn published_from_here(lib: &Library, id: &str) -> Option<(DocId, serde_json::Value)> {
    let v: serde_json::Value = serde_json::from_str(&crate::persistence::read_meta(&published_key(id))?).ok()?;
    let root = DocId(v.get("root")?.as_u64()?);
    lib.contains(root).then_some((root, v))
}

fn title_of(lib: &Library, id: DocId) -> String {
    let t = lib.get(id).map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text)).unwrap_or_default();
    if t.is_empty() { "Untitled".into() } else { t }
}

/// `root` and everything under it, in the pack's order (a note, then its
/// children, in order): the order of its keys `p1`, `p2`, ….
fn subtree(lib: &Library, root: DocId) -> Vec<DocId> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        out.push(id);
        stack.extend(lib.children(id).iter().rev().copied());
    }
    out
}

fn blocks_publish(k: FindingKind) -> bool {
    matches!(k, FindingKind::TokenLink | FindingKind::LocalPath)
}

fn looks_like_email(s: &str) -> bool {
    s.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))
}

fn read(f: &Entity<TextField>, cx: &App) -> String {
    f.read(cx).text().trim().to_string()
}

impl PublishSheet {
    /// The details as a pack's `Meta`, or what's wrong.
    fn meta(&self, cx: &App) -> Result<Meta, String> {
        let author = match &self.f.author {
            Some(a) => read(a, cx),
            None => crate::persistence::read_meta(AUTHOR_KEY).unwrap_or_default(),
        };
        if author.is_empty() || looks_like_email(&author) {
            return Err("Your name on packs can't be empty or an email address.".into());
        }
        let mut tags: Vec<String> = Vec::new();
        for t in read(&self.f.tags, cx).split(',').map(str::trim).filter(|t| !t.is_empty()) {
            if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                tags.push(t.to_string());
            }
        }
        if tags.len() > learning_skills_packs::MAX_TAGS {
            return Err(format!("At most {} tags.", learning_skills_packs::MAX_TAGS));
        }
        let exam = read(&self.f.exam, cx);
        let meta = Meta {
            title: read(&self.f.title, cx),
            description: read(&self.f.description, cx),
            subject: self.subject.clone(),
            exam: (!exam.is_empty()).then_some(exam),
            language: self.language.clone(),
            tags,
            licence: self.licence.clone(),
            author,
        };
        if let Some(m) = detail_problem(&meta) {
            return Err(m);
        }
        meta.check().map_err(|e| format!("That can't be published yet: {e}."))?;
        Ok(meta)
    }

    fn open_items(&self) -> (usize, usize) {
        let Some(c) = &self.check else { return (0, 0) };
        let blocks = c.findings.iter().filter(|f| f.block).count();
        let open = c.findings.iter().filter(|f| !f.block && !self.kept.contains(&f.id)).count();
        (blocks, open)
    }
}

/// The pack built from the library as it is now, and what the check shows.
fn check_now(lib: &Library, root: DocId, meta: Meta) -> Result<Checked, String> {
    let assets = crate::persistence::assets_dir();
    let ids = subtree(lib, root);
    let built = learning_skills_packs::build(lib, root, &assets, meta).map_err(|e| build_failed(&e, ids.len()))?;
    let m = &built.pack.manifest;
    let note_of = |key: &str| m.notes.iter().position(|n| n.key == key);
    let title_at = |key: &str| note_of(key).map(|i| m.notes[i].title.clone()).unwrap_or_else(|| "The pack's details".into());
    // A locked note (hidden from the assistant) is private by intent:
    // asked about like an email, to keep or take out.
    let mut locked = std::collections::HashSet::new();
    crate::persistence::with_conn(|c| locked = crate::ai_lock_ui::locked_in(c));
    let locked_items: Vec<Shown> = ids
        .iter()
        .enumerate()
        .filter(|(_, id)| locked.contains(id))
        .map(|(i, &id)| {
            let (key, title) = m.notes.get(i).map(|n| (n.key.clone(), n.title.clone())).unwrap_or_default();
            Shown {
                block: false,
                label: format!("\u{201C}{title}\u{201D} is locked from AI, so the assistant can\u{2019}t see it. Publish it anyway?"),
                text: String::new(),
                doc: Some(id),
                id: (format!("locked:{key}"), 0, String::new()),
            }
        })
        .collect();
    let findings = locked_items
        .into_iter()
        .chain(learning_skills_packs::scan(&built.pack).into_iter().map(|f| {
            let at = if f.line == 0 { "its title".to_string() } else { format!("line {}", f.line) };
            Shown {
                block: blocks_publish(f.kind),
                label: format!("{}, {at}: {}", title_at(&f.key), f.kind.label()),
                text: f.text.clone(),
                doc: note_of(&f.key).and_then(|i| ids.get(i).copied()),
                id: (f.key, f.line, f.text),
            }
        }))
        .collect();
    let mut links_out = Vec::new();
    let (mut recordings, mut files) = (0, 0);
    for l in &built.left_out {
        for to in &l.links_out {
            links_out.push(format!("{} \u{2192} {to}", title_at(&l.key)));
        }
        recordings += l.recordings;
        files += l.files + l.columns + l.missing_pictures;
    }
    let mut left = Vec::new();
    if recordings > 0 {
        left.push(plural(recordings, "recording"));
    }
    if files > 0 {
        left.push(plural(files, "attached file"));
    }
    Ok(Checked {
        hash: m.sha256.clone(),
        notes: m.notes.iter().map(|n| n.title.clone()).collect(),
        pictures: m.pictures.len(),
        links_out,
        not_included: (!left.is_empty()).then(|| left.join(" and ")),
        findings,
    })
}

/// A refusal or a failure, as the sheet says it.
/// A detail the crate's check would refuse, in the sheet's words with
/// one thing to change; `None` if the crate's check is all that's left.
pub(crate) fn detail_problem(m: &Meta) -> Option<String> {
    use learning_skills_packs::{MAX_DESCRIPTION, MAX_EXAM, MAX_TAG, MAX_TITLE};
    let long = |s: &str, max: usize| s.chars().count() > max;
    let broken = |s: &str| s.chars().any(char::is_control);
    if m.title.trim().is_empty() {
        return Some("Give the pack a title.".into());
    }
    if long(&m.title, MAX_TITLE) {
        return Some(format!("Shorten the title to {MAX_TITLE} characters."));
    }
    if broken(&m.title) {
        return Some("Put the title on one line.".into());
    }
    if long(&m.description, MAX_DESCRIPTION) {
        return Some(format!("Shorten the description to {MAX_DESCRIPTION} characters."));
    }
    if let Some(e) = &m.exam {
        if long(e, MAX_EXAM) {
            return Some(format!("Shorten the exam to {MAX_EXAM} characters."));
        }
        if broken(e) {
            return Some("Put the exam on one line.".into());
        }
    }
    if m.tags.iter().any(|t| long(t, MAX_TAG)) {
        return Some(format!("Shorten each tag to {MAX_TAG} characters."));
    }
    None
}

/// The pack couldn't be built from `notes` notes: what happened and what
/// to do; the crate's own words only for what the sheet can't foresee.
pub(crate) fn build_failed(e: &learning_skills_packs::PackError, notes: usize) -> String {
    use learning_skills_packs::{MAX_NOTES, PackError as B};
    match e {
        B::NoSuchNote => "That note was deleted, so it can't be published.".into(),
        B::TooBig(_) if notes > MAX_NOTES => format!("This branch has {notes} notes, more than a pack may have ({MAX_NOTES}). Publish a smaller branch."),
        e => format!("That can't be published: {e}."),
    }
}

/// A refusal by this Mac's own check before sending, shown as the
/// server's are (a sentence passes through; the crate's text doesn't).
fn own_refusal(message: impl Into<String>) -> PackError {
    PackError::Refused { code: "this_mac".into(), message: message.into() }
}

/// The drawings' check before sending, as what the sheet shows.
pub(crate) fn drawings_refused(e: learning_skills_packs::PackError) -> PackError {
    use learning_skills_packs::{MAX_SVGS, PackError as B};
    match e {
        B::TryLater(_) => PackError::RetryLater,
        B::BadSvg { .. } => own_refusal("One of its drawings can't be shown, so it wasn't published. Take that picture out and publish again."),
        B::TooManySvgs(n) => own_refusal(format!("This pack has {n} drawings, more than a pack may have ({MAX_SVGS}). Take some out, then publish again.")),
        B::TooSlow => own_refusal("Its drawings took too long to check, so it wasn't published. Take some drawings out, then publish again."),
        e => own_refusal(e.to_string()),
    }
}

fn notice_for(e: &PackError) -> Notice {
    let n = |text: &str, retry| Notice { text: text.to_string(), retry, sign_in: false, details: None };
    match e {
        PackError::Offline => n("Can't reach the server. Your notes are fine; try again when you're online.", true),
        PackError::Busy | PackError::RetryLater => n("The pack server is busy. Nothing was sent. Try again in a minute.", true),
        PackError::Limit { which, .. } => match which.as_str() {
            "per_day" => n("You've published the most packs for today. You can publish again tomorrow.", false),
            "packs" => n("You have the most packs one account can have. Unpublish one to publish another.", false),
            _ => n("Your packs use all the space one account has. Unpublish one to make room.", false),
        },
        PackError::PrivateData(m) => n(&format!("The server didn't publish this. {m}"), false),
        PackError::SignedOut => Notice { text: "Sign in to publish. Your sign-in on this Mac ended.".into(), retry: false, sign_in: true, details: None },
        PackError::DisplayName(_) => n("Your name on packs can't be empty or an email address.", false),
        PackError::TooBig(_) => n("This pack is too big to publish. Publish a smaller branch.", false),
        other => Notice { details: crate::packs_view::details(other), ..n(&crate::packs_view::message(other), false) },
    }
}

impl Workspace {
    /// Publish… for `root`: the details, or the draft left by Show.
    pub fn open_publish(&mut self, root: DocId, window: &mut Window, cx: &mut Context<Self>) {
        if !backend(cx).is_some_and(|b| b.server.is_some()) || !self.lib(cx).contains(root) {
            return;
        }
        self.save_current(cx);
        if let Some(mut d) = self.packs.publish_draft.take().filter(|d| d.root == root) {
            d.step = Step::Details;
            d.check = None;
            d.notice = None;
            d.busy = false;
            window.focus(&d.focus, cx);
            self.packs.publish = Some(d);
            cx.notify();
            return;
        }
        let root_title = title_of(self.lib(cx), root);
        let field = |cx: &mut Context<Self>, text: &str, lines: Option<usize>| {
            cx.new(|cx| {
                let mut f = TextField::new(cx);
                if let Some(n) = lines {
                    f = f.multi_line(n);
                }
                f.set_text(text, cx);
                f
            })
        };
        let f = Fields {
            title: field(cx, &root_title, None),
            description: field(cx, "", Some(4)),
            exam: field(cx, "", None),
            tags: field(cx, "", None),
            author: crate::persistence::read_meta(AUTHOR_KEY).filter(|a| !a.trim().is_empty()).is_none().then(|| field(cx, "", None)),
        };
        let mut events = Vec::new();
        for e in [&f.title, &f.description, &f.exam, &f.tags].into_iter().chain(f.author.as_ref()) {
            events.push(cx.subscribe_in(e, window, |ws, _, ev: &TextFieldEvent, window, cx| {
                if let Some(p) = ws.packs.publish.as_mut() {
                    p.notice = None;
                }
                if *ev == TextFieldEvent::Cancel {
                    ws.close_publish(false, window, cx);
                }
                cx.notify();
            }));
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.packs.publish = Some(PublishSheet {
            root,
            root_title,
            step: Step::Details,
            f,
            subject: "other".into(),
            language: "en".into(),
            licence: learning_skills_packs::LICENCES[0].into(),
            check: None,
            into: None,
            kept: HashSet::new(),
            permission: false,
            busy: false,
            notice: None,
            focus,
            _events: events,
        });
        cx.notify();
    }

    /// Publish an update to pack `id`: Publish… for the notes it came from,
    /// with what was sent last.
    pub fn open_publish_update(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, v)) = published_from_here(self.lib(cx), id) else { return };
        // A draft for a new pack isn't this update's.
        if self.packs.publish_draft.as_ref().is_some_and(|d| d.root == root && d.into.as_deref() != Some(id)) {
            self.packs.publish_draft = None;
        }
        let resumed = self.packs.publish_draft.as_ref().is_some_and(|d| d.root == root);
        self.open_publish(root, window, cx);
        let Some(p) = self.packs.publish.as_mut().filter(|p| p.root == root) else { return };
        if !resumed {
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
            let tags = v.get("tags").and_then(|t| t.as_array()).map(|a| a.iter().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            for (f, text) in [(&p.f.title, s("title")), (&p.f.description, s("description")), (&p.f.exam, s("exam")), (&p.f.tags, tags)] {
                f.update(cx, |f, cx| f.set_text(&text, cx));
            }
            if learning_skills_packs::SUBJECTS.contains(&s("subject").as_str()) {
                p.subject = s("subject");
            }
            if LANGUAGES.iter().any(|(c, _)| *c == s("language")) {
                p.language = s("language");
            }
            if learning_skills_packs::LICENCES.contains(&s("licence").as_str()) {
                p.licence = s("licence");
            }
        }
        if let Some(p) = self.packs.publish.as_mut() {
            p.into = Some(id.to_string());
        }
        cx.notify();
    }

    /// Close the sheet; `keep` keeps what was typed for next time.
    pub fn close_publish(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.packs.publish.take() {
            if keep {
                self.packs.publish_draft = Some(p);
            }
            self.refocus_editor(window, cx);
        }
        cx.notify();
    }

    /// Details → the check: built and scanned, nothing sent.
    fn publish_continue(&mut self, cx: &mut Context<Self>) {
        self.save_current(cx);
        let Some(p) = self.packs.publish.as_ref() else { return };
        let r = p.meta(cx).and_then(|meta| check_now(self.lib(cx), p.root, meta));
        let Some(p) = self.packs.publish.as_mut() else { return };
        match r {
            Ok(c) => {
                p.check = Some(c);
                p.step = Step::Check;
                p.notice = None;
            }
            Err(e) => p.notice = Some(Notice { text: e, retry: false, sign_in: false, details: None }),
        }
        cx.notify();
    }

    /// Check again, after taking something out.
    fn publish_recheck(&mut self, cx: &mut Context<Self>) {
        self.save_current(cx);
        let Some(p) = self.packs.publish.as_ref() else { return };
        let r = p.meta(cx).and_then(|meta| check_now(self.lib(cx), p.root, meta));
        if let Some(p) = self.packs.publish.as_mut() {
            match r {
                Ok(c) => {
                    p.check = Some(c);
                    p.notice = None;
                }
                Err(e) => p.notice = Some(Notice { text: e, retry: false, sign_in: false, details: None }),
            }
        }
        cx.notify();
    }

    /// Show: the note, the sheet put aside with what was typed.
    fn publish_show(&mut self, doc: Option<DocId>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_publish(true, window, cx);
        if let Some(d) = doc {
            self.sidebar_highlight = Some(d);
            self.open(d, window, cx);
        }
    }

    /// Publish: built again and compared with the check, then sent.
    fn publish_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.packs.publish_ready(cx);
        let Some(b) = backend(cx) else { return };
        let Some(server) = b.server.clone() else { return };
        if !ready {
            return;
        }
        self.save_current(cx);
        let Some(p) = self.packs.publish.as_ref() else { return };
        let built = p.meta(cx).and_then(|meta| {
            let notes = subtree(self.lib(cx), p.root).len();
            learning_skills_packs::build(self.lib(cx), p.root, &crate::persistence::assets_dir(), meta).map_err(|e| build_failed(&e, notes))
        });
        let built = match built {
            Ok(b) => b,
            Err(e) => {
                if let Some(p) = self.packs.publish.as_mut() {
                    p.notice = Some(Notice { text: e, retry: false, sign_in: false, details: None });
                }
                cx.notify();
                return;
            }
        };
        let checked = p.check.as_ref().map(|c| c.hash.clone());
        if checked.as_deref() != Some(built.pack.manifest.sha256.as_str()) {
            self.publish_recheck(cx);
            if let Some(p) = self.packs.publish.as_mut() {
                p.notice = Some(Notice { text: "Your notes changed since the check. Look again, then publish.".into(), retry: false, sign_in: false, details: None });
            }
            cx.notify();
            return;
        }
        let zip = match built.pack.to_zip() {
            Ok(z) => z,
            Err(e) => {
                if let Some(p) = self.packs.publish.as_mut() {
                    p.notice = Some(Notice { text: format!("That can't be published: {e}."), retry: false, sign_in: false, details: None });
                }
                cx.notify();
                return;
            }
        };
        let sha = built.pack.manifest.sha256.clone();
        let notes = built.pack.manifest.notes.len();
        let into = p.into.clone();
        if let Some(p) = self.packs.publish.as_mut() {
            p.busy = true;
            p.notice = None;
        }
        cx.notify();
        // Its SVGs by the helper (2c), here off the main thread, before
        // anything is sent; the server checks them again.
        let (pack, svgs) = (built.pack, crate::svg::PackSvgs(crate::svg::pictures()));
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    pack.check_svgs(&svgs).map_err(drawings_refused)?;
                    let token = crate::account_client::token(b.tokens.as_ref(), &server).ok_or(PackError::SignedOut)?;
                    b.packs.publish(&token, into.as_deref(), &zip, &sha)
                })
                .await;
            let _ = this.update_in(cx, |ws, window, cx| ws.publish_done(r, notes, window, cx));
        })
        .detach();
    }

    fn publish_done(&mut self, r: Result<Published, PackError>, notes: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.packs.publish.as_mut() else { return };
        p.busy = false;
        match r {
            Ok(published) => {
                if let Some(a) = &p.f.author {
                    let name = read(a, cx);
                    crate::persistence::write_meta(AUTHOR_KEY, &name);
                }
                // Which notes it came from, and what was sent: My packs'
                // Publish an update… starts from them.
                if let Ok(meta) = p.meta(cx) {
                    remember_published(&published.id, p.root, &meta);
                }
                let title = p.f.title.read(cx).text().trim().to_string();
                let update = p.into.is_some();
                self.packs.publish_draft = None;
                self.close_publish(false, window, cx);
                if update {
                    show_toast(self, format!("Published version {} of ", published.version), format!("\u{201C}{title}\u{201D}"), ".".into(), cx);
                } else {
                    show_toast(self, "Published ".into(), format!("\u{201C}{title}\u{201D}"), format!(". {}.", plural(notes, "note")), cx);
                }
            }
            Err(e) => {
                if e == PackError::SignedOut {
                    // The token was refused: forget it here, so Sign in… works.
                    if let Some(b) = backend(cx) {
                        let _ = b.tokens.clear();
                    }
                    crate::packs_ui::set_account(AccountState::SignedOut, cx);
                }
                p.notice = Some(notice_for(&e));
                cx.notify();
            }
        }
    }
}

impl crate::packs_ui::PacksState {
    /// Every item checked, the tick, signed in, and not already sending.
    pub fn publish_ready(&self, cx: &App) -> bool {
        let Some(p) = &self.publish else { return false };
        p.step == Step::Check && p.check.is_some() && p.open_items() == (0, 0) && p.permission && !p.busy && matches!(crate::packs_ui::account(cx), AccountState::SignedIn { .. })
    }
}

#[cfg(test)]
impl crate::packs_ui::PacksState {
    pub fn publish_field(&self, name: &str) -> Option<Entity<TextField>> {
        let f = &self.publish.as_ref()?.f;
        match name {
            "title" => Some(f.title.clone()),
            "description" => Some(f.description.clone()),
            "exam" => Some(f.exam.clone()),
            "tags" => Some(f.tags.clone()),
            "author" => f.author.clone(),
            _ => None,
        }
    }
    pub fn publish_step(&self) -> Option<&'static str> {
        self.publish.as_ref().map(|p| match p.step {
            Step::Details => "details",
            Step::Check => "check",
        })
    }
    pub fn publish_subject(&self) -> Option<String> {
        Some(self.publish.as_ref()?.subject.clone())
    }
    pub fn publish_update_of(&self) -> Option<String> {
        self.publish.as_ref()?.into.clone()
    }
    pub fn publish_notice(&self) -> Option<String> {
        self.publish.as_ref()?.notice.as_ref().map(|n| n.text.clone())
    }
    /// The findings' labels: what blocks, and what's to keep or take out.
    pub fn publish_findings(&self) -> (Vec<String>, Vec<String>) {
        let Some(c) = self.publish.as_ref().and_then(|p| p.check.as_ref()) else { return (vec![], vec![]) };
        let pick = |b: bool| c.findings.iter().filter(|f| f.block == b).map(|f| f.label.clone()).collect();
        (pick(true), pick(false))
    }
}

/// The row menu's Publish…: off, with the reason, until packs are online.
pub fn row_menu_item(id: DocId, close: fn(&mut Workspace, &mut Window, &mut Context<Workspace>), cx: &mut Context<Workspace>) -> AnyElement {
    use crate::design::menu::MenuItem;
    if !backend(cx).is_some_and(|b| b.server.is_some()) {
        return MenuItem::new("row-menu-publish", "Publish\u{2026}").icon("upload").hint("Packs aren\u{2019}t online yet").disabled(true).into_any_element();
    }
    MenuItem::new("row-menu-publish", "Publish\u{2026}")
        .icon("upload")
        .on_click(cx.listener(move |ws, _, window, cx| {
            close(ws, window, cx);
            ws.open_publish(id, window, cx);
        }))
        .into_any_element()
}

// ---- drawing ----

fn label(s: impl Into<SharedString>) -> Div {
    div().text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).child(s.into())
}

fn heading(s: impl Into<SharedString>) -> Div {
    div().text_size(px(shape::ui_text())).font_weight(FontWeight::SEMIBOLD).child(s.into())
}

fn boxed(id: &'static str, f: &Entity<TextField>) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .px(px(10.))
        .py(px(6.))
        .rounded(px(shape::radius()))
        .bg(color::field())
        .border_1()
        .border_color(color::field_edge(color::border()))
        .text_size(px(shape::ui_text()))
        .flex()
        .child(f.clone())
}

fn chip(id: String, text: String, on: bool) -> Stateful<Div> {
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
        .child(text)
}

fn link(id: String, text: &'static str) -> Stateful<Div> {
    let sel = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || sel.clone())
        .text_size(px(shape::ui_caption()))
        .text_color(color::primary())
        .cursor_control()
        .hover(|s| s.underline())
        .child(text)
}

fn small_button(id: String, text: &'static str) -> Stateful<Div> {
    crate::design::button::button(SharedString::from(id), text, crate::design::button::Kind::Secondary, true)
}

fn subject_name(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn render_details(p: &PublishSheet, cx: &mut Context<Workspace>) -> Div {
    let subjects = learning_skills_engine::pack_subjects();
    let licences = learning_skills_engine::pack_licences();
    let count = p.f.description.read(cx).text().chars().count();
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().flex().flex_col().gap(px(4.)).child(label("Title")).child(boxed("publish-title", &p.f.title)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(label("Description"))
                .child(boxed("publish-description", &p.f.description))
                .child(label(format!("{count} / {}", learning_skills_packs::MAX_DESCRIPTION)).text_right()),
        )
        .child(
            div().flex().flex_col().gap(px(4.)).child(label("Subject")).child(div().flex().flex_wrap().gap(px(6.)).children(subjects.into_iter().map(|s| {
                let on = p.subject == s;
                let pick = s.clone();
                chip(format!("publish-subject-{s}"), subject_name(&s), on).on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(p) = ws.packs.publish.as_mut() {
                        p.subject = pick.clone();
                    }
                    cx.notify();
                }))
            }))),
        )
        .child(
            div()
                .flex()
                .gap(px(12.))
                .child(div().flex_1().flex().flex_col().gap(px(4.)).child(label("Exam (if any)")).child(boxed("publish-exam", &p.f.exam)))
                .child(div().flex_1().flex().flex_col().gap(px(4.)).child(label("Tags, with commas (up to 5)")).child(boxed("publish-tags", &p.f.tags))),
        )
        .child(
            div().flex().flex_col().gap(px(4.)).child(label("Language")).child(div().flex().flex_wrap().gap(px(6.)).children(LANGUAGES.iter().map(|&(code, name)| {
                chip(format!("publish-language-{code}"), name.to_string(), p.language == code).on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(p) = ws.packs.publish.as_mut() {
                        p.language = code.to_string();
                    }
                    cx.notify();
                }))
            }))),
        )
        .child(
            div().flex().flex_col().gap(px(6.)).child(label("Licence")).children(licences.into_iter().map(|l| {
                let on = p.licence == l.id;
                let id = l.id.clone();
                let sel = format!("publish-licence-{}", l.id);
                let sel2 = sel.clone();
                div()
                    .id(SharedString::from(sel))
                    .debug_selector(move || sel2.clone())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_control()
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        if let Some(p) = ws.packs.publish.as_mut() {
                            p.licence = id.clone();
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(14.))
                            .rounded_full()
                            .border_1()
                            .border_color(if on { color::primary() } else { color::border() })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(on, |d| d.child(div().size(px(7.)).rounded_full().bg(color::primary()))),
                    )
                    .child(div().text_size(px(shape::ui_text())).font_weight(FontWeight::MEDIUM).child(l.name.clone()))
                    .child(div().text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).child(crate::packs_view::licence_line(&l.id)))
            })),
        )
        .when_some(p.f.author.as_ref(), |d, a| {
            d.child(
                div()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(color::border())
                    .flex()
                    .gap(px(12.))
                    .child(div().w(px(240.)).flex().flex_col().gap(px(4.)).child(label("Your name on packs (first time only)")).child(boxed("publish-author", a)))
                    .child(label("Shown on every pack you publish. Your email never is.").pt(px(18.))),
            )
        })
}

fn render_check(p: &PublishSheet, c: &Checked, cx: &mut Context<Workspace>) -> Div {
    let shown_notes = if c.notes.len() > 3 { format!("{} and {} more", c.notes[..3].join(", "), c.notes.len() - 3) } else { c.notes.join(", ") };
    let finding = |i: usize, f: &Shown, kept: bool, cx: &mut Context<Workspace>| {
        let doc = f.doc;
        let id = f.id.clone();
        let id2 = f.id.clone();
        let sel = if f.block { format!("publish-block-{i}") } else { format!("publish-warn-{i}") };
        let sel2 = sel.clone();
        div()
            .id(SharedString::from(sel))
            .debug_selector(move || sel2.clone())
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(shape::ui_text())).when(kept, |d| d.text_color(color::muted_foreground())).child(f.label.clone()))
                    .when(!f.text.is_empty(), |d| {
                        d.child(div().pl(px(12.)).font_family("monospace").text_size(px(shape::ui_caption())).text_color(color::muted_foreground()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(f.text.clone()))
                    }),
            )
            .when(kept, |d| {
                d.child(div().text_size(px(shape::ui_caption())).child("\u{2713} Kept")).child(link(format!("publish-undo-{i}"), "Undo").on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(p) = ws.packs.publish.as_mut() {
                        p.kept.remove(&id2);
                    }
                    cx.notify();
                })))
            })
            .when(!kept, |d| {
                d.child(link(format!("publish-show-{i}"), "Show").on_click(cx.listener(move |ws, _, window, cx| ws.publish_show(doc, window, cx))))
                    .when(!f.block, |d| {
                        d.child(small_button(format!("publish-keep-{i}"), "Keep it").on_click(cx.listener(move |ws, _, _, cx| {
                            if let Some(p) = ws.packs.publish.as_mut() {
                                p.kept.insert(id.clone());
                            }
                            cx.notify();
                        })))
                    })
            })
    };
    let blocks: Vec<(usize, &Shown)> = c.findings.iter().filter(|f| f.block).enumerate().collect();
    let warns: Vec<(usize, &Shown)> = c.findings.iter().filter(|f| !f.block).enumerate().collect();
    let block_els: Vec<Stateful<Div>> = blocks.iter().map(|(i, f)| finding(*i, f, false, cx)).collect();
    let warn_els: Vec<Stateful<Div>> = warns.iter().map(|(i, f)| finding(*i, f, p.kept.contains(&f.id), cx)).collect();
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .id("publish-notes")
                .debug_selector(|| "publish-notes".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(heading(format!("These {} will be public.", plural(c.notes.len(), "note"))))
                .child(div().text_size(px(shape::ui_text())).child(shown_notes)),
        )
        .when(c.pictures > 0, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(heading(format!("These {} will be public.", plural(c.pictures, "picture"))))
                    .child(div().flex().gap(px(8.)).children((0..c.pictures.min(6)).map(|_| div().w(px(56.)).h(px(40.)).rounded(px(shape::radius())).bg(color::secondary())))),
            )
        })
        .when(!c.links_out.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(heading(format!("{} point outside this pack. They\u{2019}ll show as plain text.", plural(c.links_out.len(), "link"))))
                    .child(div().text_size(px(shape::ui_text())).child(c.links_out.join(" \u{b7} "))),
            )
        })
        .when(!block_els.is_empty(), |d| {
            d.child(
                div()
                    .p(px(10.))
                    .rounded(px(shape::radius()))
                    .bg(color::warning_soft())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .child(heading("Take these out before publishing.").flex_1().text_color(color::warning_foreground()))
                            .child(link("publish-check-again".into(), "Check Again").on_click(cx.listener(|ws, _, _, cx| ws.publish_recheck(cx)))),
                    )
                    .child(label("Publishing waits until they\u{2019}re gone."))
                    .children(block_els),
            )
        })
        .when(!warn_els.is_empty(), |d| {
            d.child(
                div()
                    .p(px(10.))
                    .rounded(px(shape::radius()))
                    .bg(color::muted())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .child(heading("Check these before publishing.").flex_1())
                            .when(block_els_empty_check(c), |d| d.child(link("publish-check-again".into(), "Check Again").on_click(cx.listener(|ws, _, _, cx| ws.publish_recheck(cx))))),
                    )
                    .child(label("They may be meant. Keep each one, or take it out of the note."))
                    .children(warn_els),
            )
        })
        .when(c.findings.is_empty(), |d| {
            d.child(
                div()
                    .p(px(10.))
                    .rounded(px(shape::radius()))
                    .bg(color::muted())
                    .text_size(px(shape::ui_text()))
                    .child("\u{2713} Nothing private found: no emails, phone numbers, keys or paths."),
            )
        })
        .child(div().text_size(px(shape::ui_text())).child("We can\u{2019}t find names for you. Read the notes once more."))
        .when_some(c.not_included.clone(), |d, n| d.child(label(format!("Not included: {n}."))))
        .child(
            div()
                .id("publish-permission")
                .debug_selector(|| "publish-permission".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_control()
                .on_click(cx.listener(|ws, _, _, cx| {
                    if let Some(p) = ws.packs.publish.as_mut() {
                        p.permission = !p.permission;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if p.permission { color::primary() } else { color::border() })
                        .when(p.permission, |d| d.bg(color::primary()).flex().items_center().justify_center().child(icon("check", 11., color::primary_foreground()))),
                )
                .child(div().text_size(px(shape::ui_text())).child("I wrote this, or I have permission to share it. It isn\u{2019}t a copy of an exam paper or a book.")),
        )
}

/// "Check again" sits on the first block shown.
fn block_els_empty_check(c: &Checked) -> bool {
    !c.findings.iter().any(|f| f.block)
}

/// The sheet, while open.
pub fn render_sheet(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let p = ws.packs.publish.as_ref()?;
    let view = window.viewport_size();
    let (vw, vh) = (f32::from(view.width), f32::from(view.height));
    let ready = ws.packs.publish_ready(cx);
    let signed_in = matches!(crate::packs_ui::account(cx), AccountState::SignedIn { .. });
    let body = match (p.step, p.check.as_ref()) {
        (Step::Check, Some(c)) => render_check(p, c, cx),
        _ => render_details(p, cx),
    };
    // What's left before Publish, beside it.
    let hint = match (p.step, p.open_items()) {
        (Step::Check, (b, _)) if b > 0 => Some(format!("Take out {} first", plural(b, "thing"))),
        (Step::Check, (_, w)) if w > 0 => Some(format!("Keep or take out {w} more")),
        _ => None,
    };
    let counts = p.check.as_ref().map(|c| format!("{} \u{b7} {}", plural(c.notes.len(), "note"), plural(c.pictures, "picture")));
    let fingerprint = p.check.as_ref().map(|c| format!("Fingerprint  {}", c.hash.chars().take(16).collect::<Vec<_>>().chunks(4).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join(" ")));
    let notice = p.notice.as_ref().map(|n| (n.text.clone(), n.retry, n.sign_in, n.details.clone())).or_else(|| {
        (p.step == Step::Check && !signed_in).then(|| ("Sign in to publish. Finding and downloading packs works without an account.".to_string(), false, true, None))
    });
    let go_label = match (&p.check, p.busy) {
        (_, true) => "Publishing\u{2026}".to_string(),
        (Some(c), _) => format!("Publish {}", plural(c.notes.len(), "note")),
        (None, _) => "Continue".to_string(),
    };
    let on_details = p.step == Step::Details;
    Some(
        dialog::backdrop()
            .pt(px(32.))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_publish(false, window, cx)))
            .child(
                dialog::card("publish-sheet", view)
                    .w(px(580f32.min(vw - 48.).max(0.)))
                    .h(px((vh - 64.).max(0.)))
                    .max_h(px((vh - 64.).max(0.)))
                    .key_context(CONTEXT)
                    .track_focus(&p.focus)
                    .on_action(cx.listener(|ws, _: &ClosePublish, window, cx| ws.close_publish(false, window, cx)))
                    .child(
                        div()
                            .px(px(24.))
                            .pt(px(20.))
                            .pb(px(12.))
                            .border_b_1()
                            .border_color(color::border())
                            .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child(if p.into.is_some() {
                                format!("Publish an update to \u{201C}{}\u{201D}", p.root_title)
                            } else {
                                format!("Publish \u{201C}{}\u{201D}", p.root_title)
                            }))
                            .child(label("Nothing has left this Mac yet. Check what will be public, then publish.")),
                    )
                    .child(div().id("publish-body").flex_1().min_h_0().overflow_y_scroll().px(px(24.)).py(px(16.)).child(body))
                    .when_some(notice, |d, (text, retry, sign_in, details)| {
                        d.child(
                            div()
                                .mx(px(24.))
                                .mb(px(8.))
                                .p(px(10.))
                                .rounded(px(shape::radius()))
                                .bg(color::warning_soft())
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(div().id("publish-notice").debug_selector(|| "publish-notice".into()).flex_1().min_w_0().whitespace_normal().text_size(px(shape::ui_text())).child(text))
                                .when_some(details, |d, details| {
                                    d.child(
                                        div()
                                            .id("publish-copy-details")
                                            .debug_selector(|| "publish-copy-details".into())
                                            .text_size(px(shape::ui_small()))
                                            .text_color(color::link())
                                            .cursor_pointer()
                                            .child("Copy Details")
                                            .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(details.clone()))),
                                    )
                                })
                                .when(retry, |d| d.child(small_button("publish-retry".into(), "Try Again").on_click(cx.listener(|ws, _, window, cx| ws.publish_go(window, cx)))))
                                .when(sign_in, |d| d.child(small_button("publish-sign-in".into(), "Sign In\u{2026}").on_click(cx.listener(|ws, _, window, cx| ws.open_sign_in(window, cx))))),
                        )
                    })
                    .child(
                        div()
                            .px(px(24.))
                            .py(px(14.))
                            .border_t_1()
                            .border_color(color::border())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .children(counts.map(label))
                                    .children(fingerprint.map(|f| label(f).font_family("monospace"))),
                            )
                            .children(hint.map(label))
                            .child(
                                small_button("publish-cancel".into(), "Cancel").on_click(cx.listener(|ws, _, window, cx| ws.close_publish(false, window, cx))),
                            )
                            .child({
                                let enabled = on_details || ready;
                                let id = if on_details { "publish-continue" } else { "publish-go" };
                                div()
                                    .id(id)
                                    .debug_selector(move || id.into())
                                    .px(px(14.))
                                    .py(px(5.))
                                    .rounded(px(shape::radius()))
                                    .bg(color::button_primary())
                                    .text_color(color::button_primary_foreground())
                                    .text_size(px(shape::ui_text()))
                                    .when(!enabled, |d| d.opacity(0.4))
                                    .when(enabled, |d| d.cursor_control())
                                    // Clicked while off: nothing (the hint says why).
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        if on_details {
                                            ws.publish_continue(cx);
                                        } else {
                                            ws.publish_go(window, cx);
                                        }
                                    }))
                                    .child(go_label)
                            }),
                    ),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
#[path = "packs_publish_tests.rs"]
mod tests;
