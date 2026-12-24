//! Hovering a note link shows the note itself, in a small panel you can
//! move into and scroll (`link-preview.md`). It is the ⌘K preview's
//! read-only editor (`Editor::preview`), not a second renderer.
//!
//! - **Opening:** `DELAY` after the pointer stops on a note link, or at
//!   once with K in Vim Normal or "Preview" in the link's menu. Nothing
//!   is read from the library before the delay has passed; the note is
//!   loaded in the timer's callback, not in a frame.
//! - **Staying:** while the pointer is over the link or the panel. Leaving
//!   both closes it after `GRACE`, so the pointer can cross the gap.
//! - **Closing:** also on Escape, and when the note behind scrolls.
//! - **A heading or block link** opens the preview there.
//! - **A click on its title** opens its note (⌘ in a new tab, ⌥ to the
//!   right, as a link does), and closes it. A click in its body does
//!   nothing: the editor in it is the search's preview, so a press places
//!   no caret, selects nothing and follows no link of its own. It only
//!   scrolls (as in 1029; the owner on 1094: "bring back the previous one").
//! - **A right-click** opens its own menu, over it: Open, Open in New Tab,
//!   Open to the Right, Copy Link to Note. Esc closes the menu, then a
//!   second Esc the preview. It stays open while the menu is up.
//! - **View only.** Editing in place would be cheap later: the panel holds
//!   an `Editor`, so it would need a normal (not read-only) editor on the
//!   note and the same save path as a pane, not new drawing.
//!
//! A web link keeps the editor's own tooltip (its address); K on one
//! shows the same address in a small card. Nothing is ever fetched.
//!
//! State is per window (`Previews`), so the Workspace draws the panel
//! (`panel`) and every pane's editor reports to the same one.

use learning_skills_core::BlockId;
use super::{Editor, LinkOpen, render::LinkHit};
use crate::design::color;
use gpui::{
    Anchor, AnyElement, App, AppContext, Context, Entity, FontWeight, Global, InteractiveElement, IntoElement, KeyDownEvent, ListOffset,
    MouseButton, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Task, WeakEntity, Window, WindowId, anchored,
    deferred, div, point, px,
};
use learning_skills_core::DocId;
use learning_skills_core::editor::vim::{Mode as VimMode, VimKey};
use learning_skills_core::links::NoteLink;
use std::collections::HashMap;
use std::time::Duration;

/// How long the pointer rests on a link before the preview opens.
pub const DELAY: Duration = Duration::from_millis(400);
/// How long it may be off both the link and the panel before it closes.
pub const GRACE: Duration = Duration::from_millis(250);
/// The panel's size, in points.
pub const WIDTH: f32 = 420.;
pub const HEIGHT: f32 = 320.;
/// j / k scroll by a line or so; ⌃D / ⌃U by half the panel.
const LINE: f32 = 40.;
const HALF: f32 = HEIGHT / 2.;

#[cfg(test)]
thread_local! {
    /// How many times a note was read for a preview (tests: nothing before the delay).
    pub(crate) static LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
struct Previews(HashMap<WindowId, State>);
impl Global for Previews {}

#[derive(Default)]
struct State {
    /// The note link the pointer is over now (its target), if any.
    over: Option<String>,
    /// Where the pointer was on it: the panel is drawn from there.
    at: Point<Pixels>,
    /// The delay before opening, while it runs.
    wait: Option<Task<()>>,
    /// The grace time before closing, while it runs.
    closing: Option<Task<()>>,
    /// Whether the pointer is over the panel.
    in_panel: bool,
    /// A link closed with Escape: not opened again until the pointer leaves it.
    dismissed: Option<String>,
    open: Option<Shown>,
    /// The panel's editor, kept between previews.
    view: Option<Entity<Editor>>,
    /// Its own menu, open at this point (a right-click on it).
    menu: Option<Point<Pixels>>,
    /// The last block link looked up because its block wasn't in the
    /// note it names: its target, the library's revision then, and the
    /// note holding it, if one does (`wikilink::moved_to`). The scan runs
    /// once per link until the library changes, never per frame.
    moved: Option<(String, u64, Option<DocId>)>,
}

enum What {
    /// `line`: said under the title (a block that isn't in the note).
    Note { title: String, target: String, line: Option<&'static str> },
    Web(String),
}

struct Shown {
    what: What,
    at: Point<Pixels>,
    /// The editor the link is in, and where it was scrolled: it closes
    /// when that note scrolls.
    from: WeakEntity<Editor>,
    top: ListOffset,
    /// The note behind's first block then: another note there closes it.
    first: Option<BlockId>,
    /// Opened by K or the menu: it takes j/k, ⌃D/⌃U and Escape. Opened
    /// by hovering, it scrolls with the mouse only, and any key goes to
    /// the note and closes it (the pointer may just be resting there).
    keys: bool,
}

fn state<'a>(window: &Window, cx: &'a mut App) -> &'a mut State {
    cx.default_global::<Previews>().0.entry(window.window_handle().window_id()).or_default()
}

/// Whether a preview is open in this window (the link's tooltip isn't drawn then).
pub(crate) fn showing(window: &Window, cx: &App) -> bool {
    cx.try_global::<Previews>().and_then(|p| p.0.get(&window.window_handle().window_id())).is_some_and(|s| s.open.is_some())
}

/// The open preview's editor, if one shows in this window (the scroll
/// trace follows it then).
pub(crate) fn shown_view(window: &Window, cx: &App) -> Option<Entity<Editor>> {
    let s = cx.try_global::<Previews>()?.0.get(&window.window_handle().window_id())?;
    s.open.as_ref()?;
    s.view.clone()
}

/// A test opens the preview of `target` at once, as K does.
#[cfg(test)]
pub(crate) fn open_for_test(target: &str, from: Entity<Editor>, window: &mut Window, cx: &mut App) {
    show_note(target, point(px(200.), px(200.)), from.downgrade(), None, true, window, cx);
}

/// An open preview that takes the keys (opened by K or the menu).
fn takes_keys(window: &Window, cx: &App) -> bool {
    cx.try_global::<Previews>().and_then(|p| p.0.get(&window.window_handle().window_id())).and_then(|s| s.open.as_ref()).is_some_and(|o| o.keys)
}

impl Editor {
    /// The pointer moved in the note: `target` is the note link under it
    /// (`slug`, `slug#heading`, `slug#^anchor`), or none.
    pub(super) fn preview_hovered(&mut self, target: Option<String>, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let from = cx.entity().downgrade();
        let s = state(window, cx);
        if s.dismissed.is_some() && s.dismissed != target {
            s.dismissed = None;
        }
        if s.over == target {
            return;
        }
        s.over = target.clone();
        s.wait = None;
        let shown = s.open.as_ref().map(|o| match &o.what {
            What::Note { target, .. } => Some(target.clone()),
            What::Web(_) => None,
        });
        match target {
            // Off the link: it closes unless the pointer reaches the panel.
            None => {
                if s.open.is_some() && !s.in_panel {
                    close_later(window, cx);
                }
            }
            // Back on the link that's shown: it stays.
            Some(t) if shown == Some(Some(t.clone())) => s.closing = None,
            Some(t) => {
                if s.dismissed.as_ref() == Some(&t) {
                    return;
                }
                s.at = at;
                s.closing = None;
                // Its pictures' sizes, read while the pointer rests.
                if let Some(srcs) = with_note(&t, cx, |_, blocks| super::picture_sizes::pictures(blocks)) {
                    super::picture_sizes::read_ahead(srcs, cx);
                }
                let task = window.spawn(cx, async move |cx| {
                    cx.background_executor().timer(DELAY).await;
                    let _ = cx.update(|window, cx| {
                        // Still on the same link: open it.
                        if state(window, cx).over.as_ref() == Some(&t) {
                            show_note(&t, at, from, None, false, window, cx);
                        }
                    });
                });
                state(window, cx).wait = Some(task);
            }
        }
    }

    /// The pointer left the note (or the note was covered): off the link,
    /// but a link closed with Escape stays closed until the pointer is on
    /// other text or another link.
    pub(super) fn preview_left(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let s = state(window, cx);
        s.over = None;
        s.wait = None;
        if s.open.is_some() && !s.in_panel {
            close_later(window, cx);
        }
    }

    /// K, or "Preview" in the link's menu: the link at `block`/`offset`,
    /// at once. False when there's no link there.
    pub(super) fn preview_link_at(&mut self, block: learning_skills_core::BlockId, offset: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(hit) = self.link_hit(block, offset) else { return false };
        self.preview_hit(hit, at, window, cx);
        true
    }

    /// The preview of `hit` (a note or a web address), at once, at `at`.
    pub(super) fn preview_hit(&mut self, hit: LinkHit, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // The preview's own editor (read-only) never opens one: showing
        // it would update that same editor from inside its update.
        if self.read_only {
            return;
        }
        let from = cx.entity().downgrade();
        match hit {
            LinkHit::Wiki(t) => show_note(&t, at, from, Some((self.list.logical_scroll_top(), self.core.doc.blocks.first().map(|b| b.id))), true, window, cx),
            LinkHit::Url(url) => {
                let top = self.list.logical_scroll_top();
                let first = self.core.doc.blocks.first().map(|b| b.id);
                let s = state(window, cx);
                s.wait = None;
                s.open = Some(Shown { what: What::Web(url), at, from, top, first, keys: true });
                window.refresh();
            }
        }
    }

    /// The note behind was scrolled (the wheel): an open preview closes.
    /// Every scroll event of every editor comes here: nothing at all
    /// unless a preview is open, and the preview's own editor (read-only,
    /// scrolled by the mouse) never closes it.
    pub(super) fn preview_behind_scrolled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || !showing(window, cx) {
            return;
        }
        close(window, cx, false);
    }

    /// A key down in the note, before anything else: Escape closes an
    /// open preview. True when it was used.
    pub(super) fn preview_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ks = &ev.keystroke;
        // The preview's own editor (clicked into) leaves it to the note's.
        if self.read_only || !showing(window, cx) {
            return false;
        }
        if !takes_keys(window, cx) {
            // Opened by hovering: the key is the note's, and closes it
            // (a modifier alone doesn't).
            if !matches!(ks.key.as_str(), "shift" | "control" | "alt" | "cmd" | "platform" | "function" | "fn" | "capslock") {
                close(window, cx, true);
            }
            return false;
        }
        if ks.key != "escape" || ks.modifiers.modified() {
            return false;
        }
        close(window, cx, true);
        true
    }

    /// A Vim key in Normal: K previews the link under the caret; while a
    /// K- or menu-opened preview is open j/k and ⌃D/⌃U scroll it and
    /// Escape closes it. A hover-opened one closes, and the key is Vim's.
    /// True when it was used (Vim doesn't see it).
    pub(super) fn preview_vim_key(&mut self, key: &VimKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.vim.on || self.vim.mode != VimMode::Normal || self.read_only {
            return false;
        }
        if showing(window, cx) && !takes_keys(window, cx) {
            close(window, cx, true);
        } else if showing(window, cx) {
            let by = match (key.ch, key.ctrl, key.key.as_str()) {
                (_, false, "escape") => {
                    close(window, cx, true);
                    return true;
                }
                (Some('j'), false, _) => LINE,
                (Some('k'), false, _) => -LINE,
                (Some('d'), true, _) => HALF,
                (Some('u'), true, _) => -HALF,
                _ => {
                    // Any other key is the note's again.
                    close(window, cx, false);
                    return false;
                }
            };
            if let Some(v) = state(window, cx).view.clone() {
                v.update(cx, |ed, cx| {
                    ed.scroll_list_by(px(by));
                    cx.notify();
                });
            }
            return true;
        }
        if key.ch != Some('K') || key.ctrl {
            return false;
        }
        let Some(pos) = self.vim.cursor(&self.core) else { return false };
        let at = self.vim_cursor_box().map_or(point(px(40.), px(40.)), |b| b.bottom_left());
        self.preview_link_at(pos.block, pos.offset, at, window, cx)
    }
}

/// The note `target` names, read now and shown at `at`. A note that
/// isn't there: nothing (the tooltip says so). `top`: where the note
/// behind is scrolled, when its editor is the caller (it can't be read
/// while it's being updated).
/// `f` of the note `target` links to (its title and blocks), if it's there.
fn with_note<R>(target: &str, cx: &App, f: impl FnOnce(&str, &[learning_skills_core::Block]) -> R) -> Option<R> {
    let link = NoteLink::parse_target(target);
    crate::shared::get(cx).and_then(|sh| {
        let lib = &sh.read(cx).library;
        let doc = lib.get(named(&link, lib)?)?;
        Some(f(&doc.title.text, &doc.blocks))
    })
}

/// The note `link` names: its slug, else a title as written; none
/// named, the note open.
fn named(link: &NoteLink, lib: &learning_skills_core::Library) -> Option<DocId> {
    let ix = super::wikilink::index();
    if link.note.is_empty() { ix.current } else { lib.id_for_slug(&link.note).or_else(|| ix.resolve(&link.note).map(|n| n.id)) }
}

/// What `target`'s preview shows: the note it names, or, for a block
/// link whose block isn't there, the one other note holding it, as
/// following it would (`Workspace::open_link`). With neither: the named
/// note and the line, or nothing if that note is gone too. His own UI
/// only; the lookup is cached in `state` by target and revision.
fn shown_note(target: &str, window: &Window, cx: &mut App) -> Option<(String, Vec<learning_skills_core::Block>, Option<&'static str>)> {
    let link = NoteLink::parse_target(target);
    let sh = crate::shared::get(cx)?;
    let (id, here, rev) = {
        let lib = &sh.read(cx).library;
        let id = named(&link, lib);
        let here = id.and_then(|i| lib.get(i)).is_some_and(|d| link.anchor.is_none() || super::wikilink::target_block(&d.blocks, &link).is_some());
        (id, here, lib.revision())
    };
    let mut line = None;
    let mut show = id;
    if !here && let Some(a) = link.anchor.as_deref() {
        let cached = match &state(window, cx).moved {
            Some((t, r, to)) if t == target && *r == rev => Some(*to),
            _ => None,
        };
        let to = cached.unwrap_or_else(|| {
            let to = super::wikilink::moved_to(&sh.read(cx).library, a, id);
            state(window, cx).moved = Some((target.to_string(), rev, to));
            to
        });
        match to {
            Some(to) => show = Some(to),
            None => line = Some("That block isn't in this note any more"),
        }
    }
    let lib = &sh.read(cx).library;
    let doc = lib.get(show?)?;
    Some((learning_skills_core::links::shown_title(&doc.title.text), doc.blocks.clone(), line))
}

fn show_note(target: &str, at: Point<Pixels>, from: WeakEntity<Editor>, behind: Option<(ListOffset, Option<BlockId>)>, keys: bool, window: &mut Window, cx: &mut App) {
    #[cfg(test)]
    LOADS.set(LOADS.get() + 1);
    let link = NoteLink::parse_target(target);
    let Some((title, blocks, line)) = shown_note(target, window, cx) else {
        return;
    };
    let (top, first) = behind.unwrap_or_else(|| {
        from.upgrade().map_or((ListOffset { item_ix: 0, offset_in_item: px(0.) }, None), |e| {
            let e = e.read(cx);
            (e.list.logical_scroll_top(), e.core.doc.blocks.first().map(|b| b.id))
        })
    });
    let view = match state(window, cx).view.clone() {
        Some(v) => v,
        None => {
            let v = cx.new(Editor::preview);
            state(window, cx).view = Some(v.clone());
            v
        }
    };
    view.update(cx, |ed, cx| {
        ed.set_blocks(blocks, cx);
        // A heading or block link: there, a little below the top, lit up
        // as the note lights it when the link is followed (`reveal_block`),
        // unless motion is reduced.
        let i = super::wikilink::target_block(&ed.core.doc.blocks, &link);
        let to = i.map_or(ListOffset { item_ix: 0, offset_in_item: px(0.) }, |i| ListOffset { item_ix: i + 1, offset_in_item: px(-8.) });
        ed.list.scroll_to(to);
        if let Some(id) = i.map(|i| ed.core.doc.blocks[i].id)
            && !crate::design::motion::reduced()
        {
            ed.tint_blocks(vec![id], super::wikilink::FLASH, cx);
        }
        cx.notify();
    });
    let s = state(window, cx);
    s.wait = None;
    s.closing = None;
    s.open = Some(Shown { what: What::Note { title, target: target.to_string(), line }, at, from, top, first, keys });
    window.refresh();
}

/// Closed now. `dismissed`: by Escape, so the link under the pointer
/// doesn't open it again until the pointer leaves it.
fn close(window: &mut Window, cx: &mut App, dismissed: bool) {
    let s = state(window, cx);
    if dismissed {
        s.dismissed = s.over.clone().or_else(|| match s.open.as_ref().map(|o| &o.what) {
            Some(What::Note { target, .. }) => Some(target.clone()),
            _ => None,
        });
    }
    s.open = None;
    s.wait = None;
    s.closing = None;
    s.in_panel = false;
    s.menu = None;
    // Later, never now: close is called from inside editors' own
    // listeners (a scroll over the preview is the preview's editor's),
    // and updating an editor inside its own update panics.
    if let Some(v) = s.view.clone() {
        cx.defer(move |cx| v.update(cx, |ed, cx| ed.let_go_of_pictures(cx)));
    }
    window.refresh();
}

/// A right-click in the note: its menu, never the preview with it. An
/// open one closes and one waiting for its delay doesn't come; the link
/// stays dismissed until the pointer is on other text or another link.
pub(super) fn close_for_menu(window: &mut Window, cx: &mut App) {
    let s = state(window, cx);
    if s.open.is_some() || s.wait.is_some() {
        close(window, cx, true);
    }
}

/// Closed after `GRACE`, unless the pointer is back on the link or the panel by then.
fn close_later(window: &Window, cx: &mut App) {
    let task = window.spawn(cx, async move |cx| {
        cx.background_executor().timer(GRACE).await;
        let _ = cx.update(|window, cx| {
            let s = state(window, cx);
            let on_link = match s.open.as_ref().map(|o| &o.what) {
                Some(What::Note { target, .. }) => s.over.as_ref() == Some(target),
                _ => false,
            };
            // Its menu in use (outside the card): it stays.
            if !s.in_panel && !on_link && s.menu.is_none() {
                close(window, cx, false);
            }
        });
    });
    state(window, cx).closing = Some(task);
}

/// The shown note opened (`how`: here, a new tab, to the right) and the
/// preview closed: its menu.
fn open_shown(ws: &mut crate::app::Workspace, how: LinkOpen, window: &mut Window, cx: &mut Context<crate::app::Workspace>) {
    let target = match state(window, cx).open.as_ref().map(|o| &o.what) {
        Some(What::Note { target, .. }) => target.clone(),
        _ => return,
    };
    close(window, cx, false);
    ws.open_link(&target, how, window, cx);
}

/// The preview's own menu, at `at`, over the card.
fn menu(at: Point<Pixels>, target: &str, cx: &mut Context<crate::app::Workspace>) -> AnyElement {
    use crate::design::menu::{MenuItem, MenuSeparator, Popover};
    let open = |key: &'static str, label: &'static str, how: LinkOpen, cx: &mut Context<crate::app::Workspace>| {
        MenuItem::new(key, label)
            .on_click(cx.listener(move |ws, _, window, cx| open_shown(ws, how, window, cx)))
    };
    let note = NoteLink::parse_target(target).note;
    let pop = Popover::new("link-preview-menu")
        .debug_selector(|| "link-preview-menu".into())
        .on_dismiss(|_, window, cx| {
            let s = state(window, cx);
            s.menu = None;
            // Gone from both the card and the link meanwhile: it goes too.
            if !s.in_panel {
                close_later(window, cx);
            }
            window.refresh();
        })
        .child(open("preview-menu-open", "Open", LinkOpen::Here, cx))
        .child(open("preview-menu-open-tab", "Open in New Tab", LinkOpen::Background, cx))
        .child(open("preview-menu-open-right", "Open to the Right", LinkOpen::ToTheRight, cx))
        .child(MenuSeparator::new())
        .child(MenuItem::new("preview-menu-copy", "Copy Link to Note").on_click(cx.listener(
            move |ws, _, window, cx| {
                let s = state(window, cx);
                s.menu = None;
                if !s.in_panel {
                    close_later(window, cx);
                }
                let lib = ws.lib(cx);
                let id = if note.is_empty() { super::wikilink::index().current } else { lib.id_for_slug(&note) };
                if let Some(link) = id.and_then(|id| learning_skills_core::links::note_link(lib, id)) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                    ws.editor.update(cx, |ed, cx| ed.show_notice("Link to note copied".into(), cx));
                }
                window.refresh();
            },
        )));
    deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(pop)).with_priority(3).into_any_element()
}

/// The open preview, for the Workspace to draw over everything; none
/// when closed. It closes here when the note it was opened from has
/// scrolled.
pub(crate) fn panel(window: &mut Window, cx: &mut Context<crate::app::Workspace>) -> Option<AnyElement> {
    let s = state(window, cx);
    let o = s.open.as_ref()?;
    let (from, top, first, at) = (o.from.clone(), o.top, o.first, o.at);
    let view = s.view.clone();
    let menu_at = s.menu;
    let what = match &o.what {
        What::Note { title, target, line } => What::Note { title: title.clone(), target: target.clone(), line: *line },
        What::Web(u) => What::Web(u.clone()),
    };
    let what_target = match &what {
        What::Note { target, .. } => Some(target.clone()),
        What::Web(_) => None,
    };
    // Scrolled, or another note there now.
    let scrolled = from.upgrade().is_none_or(|e| {
        let e = e.read(cx);
        e.list.logical_scroll_top() != top || e.core.doc.blocks.first().map(|b| b.id) != first
    });
    if scrolled {
        close(window, cx, false);
        return None;
    }
    let viewport = window.viewport_size();
    let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
    let (w, h) = match what {
        What::Note { .. } => (WIDTH, HEIGHT),
        What::Web(_) => (WIDTH, 40.),
    };
    let x = f32::from(at.x).min(vw - w - 8.).max(8.);
    // Below the link, or above it when there's no room.
    let below = f32::from(at.y) + 18.;
    let (corner, y) = if below + h + 8. > vh { (Anchor::BottomLeft, f32::from(at.y) - 6.) } else { (Anchor::TopLeft, below) };
    let card = div()
        .id("link-preview")
        .debug_selector(|| "link-preview".into())
        .w(px(w))
        .h(px(h))
        .flex()
        .flex_col()
        .rounded(px(crate::design::shape::card_r()))
        .bg(color::popover())
        .border_1()
        .border_color(color::border())
        .shadow(crate::design::shadow::popover())
        .overflow_hidden()
        .occlude()
        .text_color(color::foreground())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // Its own menu, never its editor's: that one is read-only, so it
        // would open an AI reply's menu ("Insert into Note"), which took
        // the keys and left Escape unable to close the card. Stopped
        // before the editor sees the press.
        .capture_any_mouse_down(|ev, window, cx| {
            if ev.button == MouseButton::Right {
                cx.stop_propagation();
                let s = state(window, cx);
                if matches!(s.open.as_ref().map(|o| &o.what), Some(What::Note { .. })) {
                    s.menu = Some(ev.position);
                    s.closing = None;
                    window.refresh();
                }
            }
        })
        .on_hover(|inside: &bool, window, cx| {
            let s = state(window, cx);
            s.in_panel = *inside;
            if *inside {
                s.closing = None;
            } else {
                close_later(window, cx);
            }
        });
    let card = match what {
        What::Web(url) => card.px(px(12.)).justify_center().text_size(px(crate::design::shape::ui_small())).child(url).into_any_element(),
        What::Note { title, target, line } => card
            .child(
                div()
                    .id("link-preview-title")
                    .debug_selector(|| "link-preview-title".into())
                    .flex_none()
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .hover(|d| d.underline())
                    .child(title)
                    .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, window, cx| {
                        close(window, cx, false);
                        ws.open_link(&target, LinkOpen::from_modifiers(ev.modifiers()), window, cx);
                    })),
            )
            .children(line.map(|l| {
                div()
                    .id("link-preview-missing")
                    .debug_selector(|| "link-preview-missing".into())
                    .flex_none()
                    .px(px(16.))
                    .pb(px(6.))
                    .text_size(px(crate::design::shape::ui_small()))
                    .text_color(color::muted_foreground())
                    .child(l)
            }))
            .children(view.map(|v| div().flex_1().min_h_0().flex().flex_col().child(v)))
            .into_any_element(),
    };
    let card = deferred(anchored().anchor(corner).position(point(px(x), px(y))).child(card)).with_priority(2).into_any_element();
    Some(match (menu_at, what_target) {
        (Some(m), Some(t)) => div().child(card).child(menu(m, &t, cx)).into_any_element(),
        _ => card,
    })
}

/// The preview's keys, for the Shortcuts page.
pub(crate) fn shortcut_rows() -> Vec<crate::shortcuts::Row> {
    use crate::shortcuts::{Group, Row};
    let row = |name: &str, keys: &[&str], typed: &[&str]| Row {
        group: Group::Editor,
        name: name.to_string(),
        keys: keys.iter().map(|k| k.to_string()).collect(),
        typed: typed.iter().map(|k| k.to_string()).collect(),
        also: "link hover preview vim",
    };
    vec![
        row("Preview the link under the caret (Vim Normal)", &["K"], &["shift-k"]),
        row("Scroll the link preview (Vim Normal)", &["j", "k", "\u{2303}D", "\u{2303}U"], &["j", "k", "ctrl-d", "ctrl-u"]),
        row("Close the link preview", &["\u{238b}"], &["escape"]),
    ]
}

#[cfg(test)]
#[path = "link_preview_tests.rs"]
mod tests;
