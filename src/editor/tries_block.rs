//! The tries at one line of a video, or of one idea (`crate::tries`),
//! drawn as one plain group by the first of their blocks; the others' rows are empty. Each
//! stays a block of its own: ↑ and ↓ go from try to try, and what a key,
//! a menu or a drag does, it does to the blocks. The try shown is the
//! chosen one: the one with the caret, if it's in the group. So Delete
//! only ever takes out the try that's seen selected.

use super::render::{self, AudioAction};
use super::{Editor, EditorEvent, Key, clip_block};
use crate::clip::ClipView;
use crate::design::{Pointer, color, icons::icon, shape};
use crate::tries::{self, Group, Numbered};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{BlockId, BlockKind};
use std::ops::Range;

/// The waveform's height, here and in the video window.
pub(crate) const WAVE_H: f32 = 28.;

/// The groups' own state, which no note keeps.
#[derive(Default)]
pub(super) struct Shown {
    /// Tries chosen without the caret in them, the last one last.
    chosen: Vec<BlockId>,
    /// Groups with every number shown, each by a try in it.
    all: Vec<BlockId>,
}

/// A try's number: the chosen one in the accent colour, underlined.
pub(crate) fn number(id: BlockId, n: u32, chosen: bool) -> Stateful<Div> {
    div()
        .id(("try", id.0 as usize))
        .debug_selector(move || format!("try-{}", id.0))
        .flex_none()
        .min_w(px(20.))
        .px(px(4.))
        .text_center()
        .border_b_1()
        .border_color(if chosen { color::primary() } else { transparent_black() })
        .text_color(if chosen { color::primary() } else { color::muted_foreground() })
        .cursor_control()
        .hover(|d| d.text_color(color::foreground()))
        .aria_label(format!("Try {n}"))
        .child(n.to_string())
}

/// "…": the numbers left out; a click shows them all.
pub(crate) fn dots(id: BlockId) -> Stateful<Div> {
    div()
        .id(("tries-all", id.0 as usize))
        .debug_selector(move || format!("tries-all-{}", id.0))
        .flex_none()
        .px(px(4.))
        .text_color(color::muted_foreground())
        .cursor_control()
        .hover(|d| d.text_color(color::foreground()))
        .aria_label("Show all tries")
        .child("\u{2026}")
}

/// Record Another Try, at recording `id`.
pub(super) fn another(id: BlockId, cx: &mut Context<Editor>) -> Stateful<Div> {
    div()
        .id(("audio-another", id.0 as usize))
        .debug_selector(move || format!("audio-another-{}", id.0))
        .flex_none()
        .px(px(6.))
        .rounded(px(shape::radius_small()))
        .text_size(px(shape::ui_small()))
        .text_color(color::muted_foreground())
        .cursor_control()
        .hover(|d| d.bg(color::accent_hover()).text_color(color::foreground()))
        .child("Record Another Try")
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |ed, _, window, cx| {
            ed.end_rename(window, cx);
            cx.emit(EditorEvent::Audio(AudioAction::AnotherTry(id)));
        }))
}

impl Editor {
    /// The group block `i` is drawn in.
    pub(super) fn tries_at(&self, i: usize) -> Option<Range<usize>> {
        tries::group_at(&self.core.doc.blocks, i, self.recording)
    }

    fn tries_of(&self, id: BlockId) -> Option<Range<usize>> {
        self.tries_at(self.core.doc.blocks.iter().position(|b| b.id == id)?)
    }

    /// The try group `r` shows.
    fn chosen_try(&self, r: &Range<usize>) -> BlockId {
        let ids: Vec<BlockId> = self.core.doc.blocks[r.clone()].iter().map(|b| b.id).collect();
        // Its name is being changed: the field stays.
        if let Some(e) = self.clip_edit.as_ref().filter(|e| ids.contains(&e.id)) {
            return e.id;
        }
        let caret = self.core.sel.map(|s| s.caret.block);
        let plays = self.clips.iter().find(|(id, v)| v.playing && ids.contains(id)).map(|(id, _)| *id);
        let was = || self.tries.chosen.iter().rev().find(|id| ids.contains(id)).copied();
        caret.filter(|id| ids.contains(id)).or(plays).or_else(was).unwrap_or(ids[ids.len() - 1])
    }

    /// What stands for block `id` on screen: the try its group shows, or
    /// itself.
    pub(super) fn seen_as(&self, id: BlockId) -> BlockId {
        self.tries_of(id).map_or(id, |r| self.chosen_try(&r))
    }

    /// The first block of `id`'s group, whose row it's drawn in.
    pub(super) fn drawn_in(&self, i: usize) -> usize {
        self.tries_at(i).map_or(i, |r| r.start)
    }

    /// Try `id` is the one its group shows. With the caret in the group,
    /// the caret goes there: what's shown is what Delete takes.
    pub(super) fn choose_try(&mut self, id: BlockId) {
        let Some(r) = self.tries_of(id) else { return };
        let ids: Vec<BlockId> = self.core.doc.blocks[r].iter().map(|b| b.id).collect();
        self.tries.chosen.retain(|c| !ids.contains(c));
        self.tries.chosen.push(id);
        if self.core.sel.is_some_and(|s| ids.contains(&s.caret.block)) {
            self.core.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
            // Vim's cursor too, out of Visual.
            self.vim_mouse();
        }
    }

    /// Try `id` has just been recorded: it's the one shown, but never out
    /// of a selection.
    pub(crate) fn try_saved(&mut self, id: BlockId) {
        if self.recording == Some(id) {
            self.recording = None;
        }
        if !self.vim.is_visual() && self.core.sel.is_none_or(|s| s.is_collapsed()) {
            self.choose_try(id);
        }
    }

    /// The idea that try `id` is of is called `name`, in all its tries
    /// drawn with it: they stay one group. One undo step. Without a name,
    /// it's called after the try's date. `None`: it's no idea's.
    pub(super) fn rename_idea(&mut self, id: BlockId, name: &str) -> Option<bool> {
        let (b, src) = self.clip(id)?;
        let was = tries::idea_of(b)?;
        let name: String = learning_skills_core::clean_clip_name(name).chars().take(tries::IDEA_MAX).collect();
        let name = match name.trim_end() {
            "" => crate::recording::clip_file(src).map_or_else(|| "Recording".into(), |f| crate::clip_name::of_file(&f)),
            n => n.to_string(),
        };
        if name == was {
            return Some(false);
        }
        let blocks = &self.core.doc.blocks;
        let r = tries::group_at(blocks, blocks.iter().position(|b| b.id == id)?, None)?;
        let ids: Vec<BlockId> = blocks[r.clone()].iter().map(|b| b.id).collect();
        let name = tries::free_name(blocks, &name, &ids);
        self.core.reset_coalesce();
        self.core.checkpoint();
        for b in &mut self.core.doc.blocks[r] {
            if let Some(t) = Numbered::of(b) {
                b.text = learning_skills_core::RichText::plain(Numbered { group: Group::Idea(name.clone()), n: t.n }.name());
            }
        }
        Some(true)
    }

    /// Before another try is chosen: a name being changed is saved, and
    /// the note has the keys again.
    fn end_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clip_edit.is_some() {
            self.save_clip_name(cx);
            window.focus(&self.focus, cx);
        }
    }

    /// Where the note's recordings are now (`clip`). A try that has just
    /// started by itself, after the one before it, is the chosen one.
    pub(crate) fn follow_clips(&mut self, clips: Vec<(BlockId, ClipView)>) {
        let playing = |c: &[(BlockId, ClipView)]| c.iter().find(|(_, v)| v.playing).map(|(id, _)| *id);
        let (was, now) = (playing(&self.clips), playing(&clips));
        self.clips = clips;
        let Some(now) = now.filter(|_| was != now) else { return };
        // Not away from a try the caret was moved to meanwhile, nor out of
        // a selection.
        let caret = self.core.sel.map(|s| s.caret.block);
        let selects = self.vim.is_visual() || self.core.sel.is_some_and(|s| !s.is_collapsed());
        let elsewhere = caret.is_some_and(|c| (selects || Some(c) != was) && self.tries_of(now).is_some_and(|r| self.core.doc.blocks[r].iter().any(|b| b.id == c)));
        if !elsewhere {
            self.choose_try(now);
        }
    }

    /// ⌫ just after a group, or ⌦ just before it, would take out a try
    /// that may not be the one shown: it selects that try first. Whether
    /// it did.
    pub(super) fn step_onto_try(&mut self, key: Key) -> bool {
        let Some(at) = self.core.sel.filter(|s| s.is_collapsed()).map(|s| s.caret) else { return false };
        let blocks = &self.core.doc.blocks;
        let Some(i) = blocks.iter().position(|b| b.id == at.block) else { return false };
        // On a try it's the one shown; on a picture, a divider or another
        // recording, that goes.
        if blocks[i].kind.is_atomic() {
            return false;
        }
        let to = match key {
            Key::Backspace | Key::DeleteWordBack | Key::DeleteToLineStart if at.offset == 0 => i.checked_sub(1),
            Key::Delete | Key::DeleteWordForward if at.offset >= blocks[i].text.len() => Some(i + 1),
            _ => None,
        };
        let Some(to) = to.filter(|to| *to < blocks.len() && self.tries_at(*to).is_some()) else { return false };
        let id = blocks[to].id;
        self.core.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
        self.choose_try(id);
        true
    }

    /// Group `r`, for its first block's row.
    pub(super) fn tries_element(&self, r: Range<usize>, look: render::Look, cx: &mut Context<Self>) -> AnyElement {
        let blocks = &self.core.doc.blocks;
        let id = self.chosen_try(&r);
        let Some((b, src)) = self.clip(id) else { return div().into_any_element() };
        let BlockKind::Audio { duration_s: len, .. } = b.kind else { return div().into_any_element() };
        let all: Vec<(BlockId, u32)> = blocks[r.clone()].iter().filter_map(|b| Some((b.id, Numbered::of(b)?.n))).collect();
        let Some(tried) = Numbered::of(b) else { return div().into_any_element() };
        let idea = matches!(tried.group, Group::Idea(_));
        let first = all[0].0;
        let at = all.iter().position(|(i, _)| *i == id).unwrap_or(0);
        let view = self.clips.iter().find(|(c, _)| *c == id).map(|(_, v)| *v).unwrap_or_default();
        let file = crate::recording::clip_file(src);
        // What a key would act on: lit, so it's seen.
        let caret = look.vim_caret.or_else(|| self.frame.sel.filter(|s| s.is_collapsed()).map(|s| s.caret)).map(|p| p.block);
        let lit = |i: usize| caret == Some(blocks[i].id) || self.frame.span.is_some_and(|(si, _, ei, _)| si <= i && i <= ei);
        let any_lit = r.clone().any(lit);

        let hover = SharedString::from(format!("tries-{}", first.0));
        let more = div()
            .id(("audio-more", id.0 as usize))
            .debug_selector(move || format!("audio-more-{}", id.0))
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(shape::radius_small()))
            .cursor_control()
            .opacity(0.)
            .group_hover(hover.clone(), |s| s.opacity(1.))
            .when(any_lit, |d| d.opacity(1.))
            .hover(|d| d.bg(color::accent_hover()))
            .aria_label("More")
            .child(icon("ellipsis", 16., color::muted_foreground()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |ed, ev: &ClickEvent, _, cx| ed.open_clip_menu(id, ev.position(), cx)));
        let field = self.clip_edit.as_ref().filter(|e| e.id == id).map(|e| e.field.clone());
        let label = match field {
            Some(f) => clip_block::name_field(id, f),
            None if idea => div()
                .id(("audio-name", id.0 as usize))
                .debug_selector(move || format!("audio-name-{}", id.0))
                .flex_1()
                .min_w_0()
                .child(tried.group.name())
                .on_click(cx.listener(move |ed, ev: &ClickEvent, window, cx| {
                    if ev.click_count() == 2 {
                        ed.rename_clip(id, window, cx);
                    }
                }))
                .into_any_element(),
            None => div().flex_1().min_w_0().text_size(px(shape::ui_small())).text_color(color::muted_foreground()).child(tried.group.name()).into_any_element(),
        };
        let top = div().flex().items_center().gap(px(10.)).min_h(px(20.)).child(label).when(!look.read_only, |d| d.when(idea, |d| d.child(another(id, cx))).child(more));

        let row = clip_block::player(id, &tried.name(), file.as_deref(), view, len, true, cx);

        // What's selected is seen, however many.
        let every = self.frame.span.is_some_and(|(si, _, ei, _)| si < r.end && r.start <= ei) || self.tries.all.iter().any(|a| all.iter().any(|(i, _)| i == a));
        let numbers = tries::shortened(all.len(), at, every).into_iter().map(|k| match k {
            Some(k) => {
                let (tid, n) = all[k];
                number(tid, n, k == at)
                    .when(lit(r.start + k), |d| d.bg(color::selection()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ed, _, window, cx| {
                        ed.end_rename(window, cx);
                        ed.choose_try(tid);
                        cx.emit(EditorEvent::Audio(AudioAction::Play(tid)));
                        cx.notify();
                    }))
                    .into_any_element()
            }
            None => dots(first)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |ed, _, _, cx| {
                    ed.tries.all.push(first);
                    cx.notify();
                }))
                .into_any_element(),
        });
        let last = all[all.len() - 1].0;
        let has_file = |id: BlockId| self.clip(id).is_some_and(|(_, src)| crate::recording::clip_file(src).is_some());
        let both = (all.len() > 1 && has_file(first) && has_file(last)).then(|| {
            div()
                .id(("tries-both", first.0 as usize))
                .debug_selector(move || format!("tries-both-{}", first.0))
                .flex_none()
                .underline()
                .text_color(color::muted_foreground())
                .cursor_control()
                .hover(|d| d.text_color(color::foreground()))
                .child("First, then latest")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |ed, _, window, cx| {
                    ed.end_rename(window, cx);
                    ed.choose_try(first);
                    cx.emit(EditorEvent::Audio(AudioAction::Both(first, last)));
                    cx.notify();
                }))
        });
        let bottom = div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(div().flex_none().text_color(color::muted_foreground()).child("Tries"))
            .child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(4.)).children(numbers))
            .children(both);

        // For clicks and the caret's place: every try is where the group is.
        let (geom, ids) = (self.images.clone(), all.iter().map(|(i, _)| *i).collect::<Vec<_>>());
        let place = canvas(
            move |bounds, _, _| {
                let mut boxes = geom.boxes.borrow_mut();
                for id in ids {
                    boxes.insert(id, bounds);
                }
            },
            |_, _, _, _| {},
        );
        div()
            .id(("tries", first.0 as usize))
            .debug_selector(move || format!("tries-{}", first.0))
            .group(hover)
            .relative()
            .w_full()
            .max_w(px(clip_block::WIDEST))
            .my(px(render::plain_margin()))
            .ml(px(b.depth as f32 * 20.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(shape::ui_text()))
            .text_color(color::foreground())
            .child(place.absolute().top_0().left_0().size_full())
            .child(top)
            .child(row)
            .child(bottom)
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "tries_block_tests.rs"]
mod tests;
