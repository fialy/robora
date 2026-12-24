//! Ask About This Note (owner, 2026-12-21): from a note's menus, a chip in
//! the AI panel's composer that says which note the next message is about.
//! Several notes make several chips. The open note, the tabs and a text he
//! had started stay as they are, and nothing is sent until he sends it.
//!
//! The notes go along in that one message's text to the model, as they are
//! then, through the AI's locks (`ai_lock::open_note_now`). In the chat the
//! message starts with a line of its own, "About: <title> · <title>"
//! (`chat_store::about_line`), which counts nowhere as his words.

use crate::ai_lock::OpenNote;
use crate::app::Workspace;
use crate::design::menu::MenuItem;
use crate::design::tooltip::Tipped;
use crate::design::{color, icon, shape};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::DocId;

/// A note on a chip: by its uid, with the title it had (for one deleted
/// since). `part`: a selection of it (Ask About Selection), its text as
/// it was when he asked; `None` for the whole note.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub uid: String,
    pub title: String,
    pub part: Option<String>,
}

/// So many notes at a time: there's room for that in the panel.
pub const MAX_NOTES: usize = 10;
/// The characters of several notes together, as much as the app sends of a
/// chat's own history. One note alone always goes whole.
pub const MAX_CHARS: usize = crate::agent_panel::HISTORY_BUDGET;

pub const TOO_MANY: &str = "You can ask about 10 notes and selections at a time.";
pub const TOO_LONG: &str = "These notes and selections are too long to send together. Remove one first.";

/// A chip's height, the room between two, and the rows shown at once.
const CHIP: f32 = 28.;
const GAP: f32 = 4.;
const ROWS: f32 = 3.;

/// A note the message is about: `body` is left out when what's sent
/// already has it (it's the open note). `part`: only this selected text
/// of it.
pub(crate) struct Asked<'a> {
    pub id: DocId,
    pub slug: &'a str,
    pub title: &'a str,
    pub body: Option<&'a str>,
    pub part: Option<&'a str>,
}

/// What goes before his message: the notes it's about, then the
/// selections.
pub(crate) fn for_model(asked: &[Asked]) -> String {
    let notes = asked.iter().filter(|a| a.part.is_none()).count();
    let parts = asked.len() - notes;
    let (which, these) = match (notes, parts) {
        (1, 0) => ("The note".to_string(), "\"this note\" means this one"),
        (n, 0) => (format!("The {n} notes"), "\"these notes\" means these"),
        (0, 1) => ("The selected text".to_string(), "\"this\" means this selected text"),
        (0, n) => (format!("The {n} selected parts"), "\"these\" means these selected parts"),
        _ => ("The notes and selected parts".to_string(), "\"these\" means these"),
    };
    let mut out = format!("# {which} this message is about\n\nIn this message, {these}, whatever note is open.\n\n");
    for n in asked.iter().filter(|a| a.part.is_none()) {
        out.push_str(&format!("## Note id {}, slug {}, title {}\n\n", n.id.0, n.slug, n.title));
        match n.body {
            Some(body) => out.push_str(&format!("Its body (markdown):\n\n{body}\n\n(The end of note id {}.)\n\n", n.id.0)),
            None => out.push_str("(It's the open note: you have its body already.)\n\n"),
        }
    }
    for n in asked.iter().filter_map(|a| a.part.map(|p| (a, p))) {
        let (n, part) = n;
        out.push_str(&format!("## A part of note id {}, slug {}, title {}\n\nThe selected text:\n\n{part}\n\n(The end of the selected text.)\n\n", n.id.0, n.slug, n.title));
    }
    out.push_str("My message:\n");
    out
}

/// A selection's chip: the title, then its first few words.
pub(crate) fn part_label(title: &str, part: &str) -> String {
    const WORDS: usize = 4;
    let words: Vec<&str> = part.split_whitespace().collect();
    let start = words.iter().take(WORDS).copied().collect::<Vec<_>>().join(" ");
    let more = if words.len() > WORDS { "\u{2026}" } else { "" };
    format!("{title} \u{00B7} \u{201C}{start}{more}\u{201D}")
}

pub(crate) fn shown_title(title: &str) -> String {
    let t = learning_skills_core::links::shown_title(title).split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { "Untitled".into() } else { t }
}

/// A selection's text as the AI may see it: a link to a locked note (its
/// words, or `[[…]]` typed) reads "locked note"; selected cells go as their
/// table's Markdown, links to locked notes as `[[link not shown N]]`.
pub(crate) fn picked_for_ai(lib: &learning_skills_core::Library, access: &learning_skills_core::ai_access::AiAccess, picked: &crate::editor::Picked) -> String {
    match picked {
        crate::editor::Picked::Text(parts) => parts.iter().map(|(t, r)| access.plain_text_in(lib, t, r.clone())).collect::<Vec<_>>().join("\n"),
        crate::editor::Picked::Cells(b) => {
            let doc = learning_skills_core::Document { blocks: vec![b.clone()], ..Default::default() };
            access.body_for_ai(lib, &doc, &mut crate::ai_lock::LINKS.lock().unwrap_or_else(|e| e.into_inner())).trim_end().to_string()
        }
    }
}

impl Workspace {
    /// A chip for note `id`, added to the prompt, the panel open and the
    /// keys left where they are. If it can't be asked about now, it says
    /// why. Its chip is there already: that one is lit again.
    pub(crate) fn ask_about(&mut self, id: DocId, _window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.read(cx).quiz.is_some() {
            return;
        }
        let Some((uid, title)) = self.lib(cx).slug(id).map(str::to_string).zip(self.lib(cx).get(id).map(|d| shown_title(&d.title.text))) else { return };
        let new = !self.asking_about.iter().any(|a| a.uid == uid && a.part.is_none());
        let about = About { uid, title, part: None };
        if let Some(why) = self.refused(id, new.then_some(&about), cx) {
            return self.editor.update(cx, |ed, cx| ed.show_notice(why, cx));
        }
        if new {
            self.asking_about.push(about);
            self.about_scroll.scroll_to_bottom();
        }
        let at = self.asking_about.iter().position(|a| Some(&a.uid) == self.lib(cx).slug(id).map(str::to_string).as_ref() && a.part.is_none());
        self.light_chip(at);
        self.open_agent(cx);
        cx.notify();
    }

    /// Chip `at` lit for a moment, so it's seen to arrive; with Reduce
    /// Motion or fades off it simply appears.
    fn light_chip(&mut self, at: Option<usize>) {
        let count = self.about_lit.map_or(0, |l| l.1 + 1);
        self.about_lit = at.filter(|_| !crate::design::motion::reduced()).map(|i| (i, count));
    }

    /// Ask About Selection: a chip for `text`, selected in note `id` (the
    /// note the editor that asked shows), taken now and added to the
    /// prompt, the keys left in the note. Refused as a note is; a locked
    /// note's text is never kept.
    pub(crate) fn ask_about_selection(&mut self, id: DocId, picked: crate::editor::Picked, _window: &mut Window, cx: &mut Context<Self>) {
        // Locks that can't be read: nothing is taken.
        let Ok(access) = crate::ai_lock::access() else { return };
        let text = picked_for_ai(self.lib(cx), &access, &picked);
        if self.chat.read(cx).quiz.is_some() || text.trim().is_empty() {
            return;
        }
        let Some((uid, title)) = self.lib(cx).slug(id).map(str::to_string).zip(self.lib(cx).get(id).map(|d| shown_title(&d.title.text))) else { return };
        let about = About { uid, title, part: Some(text) };
        if let Some(why) = self.refused(id, Some(&about), cx) {
            return self.editor.update(cx, |ed, cx| ed.show_notice(why, cx));
        }
        self.asking_about.push(about);
        self.about_scroll.scroll_to_bottom();
        self.light_chip(Some(self.asking_about.len() - 1));
        self.open_agent(cx);
        cx.notify();
    }

    /// Why note `id` can't be asked about now, with `adding` as a new chip.
    fn refused(&self, id: DocId, adding: Option<&About>, cx: &App) -> Option<String> {
        if self.live_on {
            Some("Stop Live first.".to_string())
        } else if crate::quiz::locked(id) {
            Some(format!("{}.", crate::quiz::LOCKED))
        } else if adding.is_some() && self.asking_about.len() >= MAX_NOTES {
            Some(TOO_MANY.into())
        } else if let Some(adding) = adding
            && {
                let all: Vec<_> = self.asking_about.iter().chain([adding]).filter_map(|a| Some((crate::app::prompt_note(&a.uid, self.lib(cx))?, a.part.clone()))).collect();
                self.too_long(&all, cx)
            }
        {
            Some(TOO_LONG.into())
        } else {
            None
        }
    }

    /// Several bodies and selections that are more than `MAX_CHARS`
    /// together. A body that isn't sent again doesn't count.
    fn too_long(&self, asked: &[(OpenNote, Option<String>)], cx: &App) -> bool {
        let open = self.current_uid(cx);
        let chat = self.chat.read(cx);
        let sent: Vec<usize> = asked.iter().filter_map(|(n, part)| match (n, part) {
            (OpenNote::Shown { .. }, Some(part)) => Some(part.chars().count()),
            (OpenNote::Shown { slug, markdown, .. }, None) if !chat.has_body(open.as_deref(), slug) => Some(markdown.chars().count()),
            _ => None,
        }).collect();
        sent.len() > 1 && sent.iter().sum::<usize>() > MAX_CHARS
    }

    /// The notes on the chips, as they may be sent now. If one was locked
    /// or deleted since, its chip goes, nothing is sent, and it says which:
    /// he may want another question without it. If they grew too long,
    /// everything stays.
    pub(crate) fn about_now(&mut self, cx: &mut Context<Self>) -> Result<Vec<(OpenNote, Option<String>)>, ()> {
        let (mut notes, mut gone) = (Vec::new(), Vec::new());
        for about in &self.asking_about {
            match crate::app::prompt_note(&about.uid, self.lib(cx)) {
                Some(note @ OpenNote::Shown { .. }) => notes.push((note, about.part.clone())),
                Some(OpenNote::Locked) => gone.push((about.uid.clone(), self.title_now(about, cx), "is locked from AI now")),
                Some(OpenNote::None) | None => gone.push((about.uid.clone(), about.title.clone(), "was deleted")),
            }
        }
        // His own screen only: a locked note's title goes nowhere else.
        let why = match gone.as_slice() {
            [] if self.too_long(&notes, cx) => TOO_LONG.to_string(),
            [] => return Ok(notes),
            [(_, title, what)] => {
                let next = if notes.is_empty() { "" } else { " Press Return to send without it." };
                format!("\u{201C}{title}\u{201D} {what}, so nothing was sent.{next}")
            }
            more => {
                let next = if notes.is_empty() { "" } else { " Press Return to send without them." };
                format!("{} of these notes are locked or deleted now, so nothing was sent.{next}", more.len())
            }
        };
        // Its selections' chips go with it.
        self.asking_about.retain(|a| gone.iter().all(|(uid, ..)| *uid != a.uid));
        self.editor.update(cx, |ed, cx| ed.show_notice(why, cx));
        cx.notify();
        Err(())
    }

    /// The title of a chip's note: as it is now, if it was renamed since.
    fn title_now(&self, about: &About, cx: &App) -> String {
        let lib = self.lib(cx);
        lib.id_for_slug(&about.uid).and_then(|id| lib.get(id)).map_or_else(|| about.title.clone(), |d| shown_title(&d.title.text))
    }
}

/// "Ask About This Note", above Quiz Me Out Loud in the same three menus:
/// off for a locked note and while a quiz runs. `close` closes the menu.
pub(crate) fn menu_item(
    ws: &Workspace,
    elem: &'static str,
    id: DocId,
    close: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> MenuItem {
    let off = crate::quiz::locked(id) || ws.chat.read(cx).quiz.is_some();
    MenuItem::new(elem, "Ask About This Note").icon("message-circle").disabled(off).on_click(cx.listener(move |ws, _, window, cx| {
        close(ws, window, cx);
        ws.ask_about(id, window, cx);
    }))
}

/// The chips, above the message in the composer's card: as many rows as
/// they need up to `ROWS`, then they scroll.
pub(crate) fn chips(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    // Neither a quiz's answers nor Live's words take them: they wait.
    if ws.asking_about.is_empty() || ws.live_on || ws.chat.read(cx).quiz.is_some() {
        return None;
    }
    let chips: Vec<_> = ws
        .asking_about
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let title = ws.title_now(a, cx);
            let label = a.part.as_deref().map_or_else(|| title.clone(), |p| part_label(&title, p));
            let lit = ws.about_lit.filter(|l| l.0 == i).map(|l| l.1);
            chip(i, a.part.is_some(), label, lit, cx)
        })
        .collect();
    Some(
        div()
            .relative()
            .child(
                div()
                    .id("agent-about")
                    .debug_selector(|| "agent-about".into())
                    .max_h(px(ROWS * CHIP + (ROWS - 1.) * GAP))
                    .overflow_y_scroll()
                    .track_scroll(&ws.about_scroll)
                    .flex()
                    .flex_wrap()
                    .gap(px(GAP))
                    // The scrollbar's room, so it never covers an ✕.
                    .when(ws.asking_about.len() as f32 > ROWS, |d| d.pr(px(12.)))
                    .children(chips),
            )
            .child(crate::design::scroll::bar("agent-about-bar", ws.about_scroll.clone()))
            .into_any_element(),
    )
}

/// How long a chip that just came stays lit, fading to its own colour.
const LIT: std::time::Duration = std::time::Duration::from_millis(900);

fn chip(i: usize, part: bool, title: String, lit: Option<u64>, cx: &mut Context<Workspace>) -> AnyElement {
    let el = div()
        .id(("agent-about-chip", i))
        .debug_selector(move || format!("agent-about-{i}"))
        .aria_label(format!("About \u{201C}{title}\u{201D}"))
        .max_w_full()
        .min_w_0()
        .flex_none()
        .h(px(CHIP))
        .pl(px(8.))
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(8.))
        .bg(color::muted())
        .text_size(px(shape::ui_small()))
        .text_color(color::foreground())
        .child(div().flex_none().child(icon(if part { "message-circle" } else { "file-text" }, 14., color::muted_foreground())))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title.clone()))
        .child(
            crate::design::button::icon_inline(("agent-about-remove", i), "x", color::muted_foreground(), color::sidebar_hover())
                .debug_selector(move || format!("agent-about-remove-{i}"))
                .aria_label(format!("Remove \u{201C}{title}\u{201D}"))
                .tip_keeping_name("Remove", None)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    if i < ws.asking_about.len() {
                        ws.asking_about.remove(i);
                    }
                    cx.notify();
                })),
        );
    match lit {
        // From the selection's colour back to its own, once per arrival.
        Some(n) => el
            .with_animation(("agent-about-lit", n as usize), Animation::new(LIT).with_easing(crate::design::motion::ease_out), |d, t| {
                d.bg(crate::design::mix(color::selection_strong(), color::muted(), t))
            })
            .into_any_element(),
        None => el.into_any_element(),
    }
}

#[cfg(test)]
#[path = "ask_about_tests.rs"]
mod tests;
