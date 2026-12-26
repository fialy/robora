//! A recording's menu (docs/tasks/recordings.md, part 4): on a
//! right-click, its ⋯ and ⇧F10. Rename edits the name in place: Return or
//! a click elsewhere saves, Escape doesn't; one undo step.

use super::render::AudioAction;
use super::{Editor, EditorEvent, image, spell};
use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
use crate::design::text_field::{TextField, TextFieldEvent};
use gpui::*;
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind};

/// A name is this long at most (`clean_clip_name`).
const LONGEST: usize = learning_skills_core::block::CLIP_NAME_MAX;

pub(crate) struct ClipEdit {
    pub(super) id: BlockId,
    pub(super) field: Entity<TextField>,
    /// What the field had at first: left so, nothing changes.
    was: String,
    _subs: [Subscription; 2],
}

/// The name Save As… suggests: `name` as a file's.
pub(super) fn save_name(name: &str, ext: &str) -> String {
    let name = learning_skills_store::assets::clean_name(name);
    format!("{}.{ext}", if name.is_empty() { "Recording" } else { &name })
}

impl Editor {
    pub(super) fn clip(&self, id: BlockId) -> Option<(&Block, &str)> {
        self.core.doc.blocks.iter().find(|b| b.id == id).and_then(|b| match &b.kind {
            BlockKind::Audio { src, .. } => Some((b, src.as_str())),
            _ => None,
        })
    }

    /// The recording under `p`, from where they were last drawn.
    pub(super) fn clip_at(&self, p: Point<Pixels>) -> Option<BlockId> {
        let boxes = self.images.boxes.borrow();
        boxes.iter().find(|(id, b)| b.contains(&p) && self.clip(**id).is_some()).map(|(id, _)| self.seen_as(*id))
    }

    pub(super) fn open_clip_menu(&mut self, id: BlockId, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.core.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
        self.open_menu(spell::ContextMenu { at, word: None, table: None, link: None, solid: Some(id) }, cx);
    }

    /// Rename: a field in the name's place. Words that are no name aren't
    /// in it: they stay in the note.
    pub(super) fn rename_clip(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        let Some((b, src)) = self.clip(id).filter(|(_, src)| !src.is_empty()) else { return };
        let default = crate::recording::clip_file(src).map_or_else(|| "Recording".into(), |f| crate::clip_name::of_file(&f));
        // A try's: its idea's, for all its tries.
        let idea = crate::tries::idea_of(b);
        let longest = if idea.is_some() { crate::tries::IDEA_MAX } else { LONGEST };
        let was = if b.hidden_words() { String::new() } else { idea.unwrap_or_else(|| crate::clip_name::shown(b, src)) };
        let field = cx.new(|cx| TextField::new(cx).placeholder(default));
        field.update(cx, |f, cx| {
            f.set_text(&was, cx);
            f.select_all(cx);
        });
        let focus = field.focus_handle(cx);
        let typed = cx.subscribe_in(&field, window, move |ed, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Changed => {
                let text = field.read(cx).text().to_string();
                if text.chars().count() > longest {
                    field.update(cx, |f, cx| f.set_text(&text.chars().take(longest).collect::<String>(), cx));
                }
            }
            TextFieldEvent::Submit { .. } => {
                ed.save_clip_name(cx);
                window.focus(&ed.focus, cx);
            }
            TextFieldEvent::Cancel => {
                ed.clip_edit = None;
                window.focus(&ed.focus, cx);
                cx.notify();
            }
        });
        let left = cx.on_blur(&focus, window, |ed, _, cx| _ = ed.save_clip_name(cx));
        self.clip_edit = Some(ClipEdit { id, field, was, _subs: [typed, left] });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the field; its name, if it was changed.
    pub(crate) fn take_clip_name(&mut self, cx: &App) -> Option<(BlockId, String)> {
        let edit = self.clip_edit.take()?;
        let name = edit.field.read(cx).text().to_string();
        (name != edit.was).then_some((edit.id, name))
    }

    /// The field goes back in the same note, shown again (a sync round),
    /// with its text and the keys. If the recording is gone the field is
    /// too, and the keys are the note's. Its recording, if it's back: that must
    /// stay in sight (`keep_reading`), or it would lose the keys and save
    /// half a name.
    pub(crate) fn put_name_back(&mut self, edit: ClipEdit, cx: &mut Context<Self>) -> Option<BlockId> {
        cx.notify();
        if self.clip(edit.id).is_none() {
            self.take_keys_from(edit.field, cx);
            return None;
        }
        let id = edit.id;
        self.clip_edit = Some(edit);
        Some(id)
    }

    /// The name typed for the recording `id`; whether the note changed.
    pub(crate) fn put_clip_name(&mut self, id: BlockId, name: &str, cx: &mut Context<Self>) -> bool {
        let done = self.rename_idea(id, name).unwrap_or_else(|| self.core.rename_clip(id, name));
        cx.notify();
        done
    }

    /// The note is about to be left (`Workspace::finish_note`).
    pub(crate) fn finish_note(&mut self, cx: &mut Context<Self>) -> bool {
        self.scrub = None;
        if self.alt_edit.is_some() {
            cx.notify();
        }
        let described = self.take_alt_text(cx).is_some_and(|(id, text)| self.put_alt_text(id, &text, cx));
        self.save_clip_name(cx) || described
    }

    /// Closes the field and saves its name; whether the note changed.
    pub(crate) fn save_clip_name(&mut self, cx: &mut Context<Self>) -> bool {
        if self.clip_edit.is_none() {
            return false;
        }
        let typed = self.take_clip_name(cx);
        cx.notify();
        typed.is_some_and(|(id, name)| self.put_clip_name(id, &name, cx))
    }

    /// The recording's menu, at `at`.
    pub(super) fn clip_menu(&self, id: BlockId, at: Point<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (b, src) = self.clip(id)?;
        let runs = self.recording == Some(id);
        let tried = crate::tries::Numbered::of(b).filter(|_| !runs);
        let mut pop = Popover::new(("editor-context-menu", self.spell.menus))
            .on_dismiss(cx.listener(|ed, _: &(), _, cx| ed.close_context_menu(cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        let send = |key: &'static str, label: &'static str, action: AudioAction, cx: &mut Context<Self>| {
            MenuItem::new(key, label).on_click(cx.listener(move |ed, _, _, cx| {
                ed.close_context_menu(cx);
                cx.emit(EditorEvent::Audio(action.clone()));
            }))
        };
        if runs {
            pop = pop.child(send("ctx-clip-stop", "Stop", AudioAction::StopRecording(id), cx));
        } else {
            let file = crate::recording::clip_file(src);
            let gone = file.is_none();
            let plays = self.clips.iter().any(|(c, v)| *c == id && v.playing);
            let ext = file.as_ref().and_then(|f| f.extension()).and_then(|e| e.to_str()).unwrap_or("m4a").to_string();
            let name = save_name(&crate::clip_name::shown(b, src), &ext);
            let shown = file.clone();
            pop = pop
                .child(send("ctx-clip-play", if plays { "Pause" } else { "Play" }, AudioAction::Toggle(id), cx).disabled(gone))
                .child(MenuItem::new("ctx-clip-rename", "Rename").on_click(cx.listener(move |ed, _, window, cx| ed.rename_clip(id, window, cx))))
                .children((!matches!(&tried, Some(t) if matches!(t.group, crate::tries::Group::Line(_)))).then(|| send("ctx-clip-try", "Record Another Try", AudioAction::AnotherTry(id), cx)))
                .child(send("ctx-clip-again", "Record Again (Replaces This)", AudioAction::RecordAgain(id), cx))
                .child(MenuSeparator::new())
                .child(MenuItem::new("ctx-clip-save", "Save As\u{2026}").disabled(gone).on_click(cx.listener(move |ed, _, _, cx| {
                    ed.close_context_menu(cx);
                    if let Some(f) = &file {
                        ed.save_copy_as(f.clone(), &name, "recording", cx);
                    }
                })))
                .child(MenuItem::new("ctx-clip-finder", "Show in Finder").disabled(gone).on_click(cx.listener(move |ed, _, _, cx| {
                    ed.close_context_menu(cx);
                    if let Some(f) = &shown {
                        image::reveal(f);
                    }
                })));
        }
        // The file stays: ⌘Z brings the recording back. One that runs ends
        // as it does when its block goes (`end_recording_if_gone`).
        pop = pop.child(MenuSeparator::new()).child(MenuItem::new("ctx-clip-delete", tried.map_or("Delete".into(), |t| format!("Delete Try {}", t.n))).destructive(true).on_click(cx.listener(move |ed, _, _, cx| {
            ed.close_context_menu(cx);
            ed.core.remove_clip(id);
            cx.notify();
        })));
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(EDGE)).child(pop)).with_priority(1).into_any_element())
    }
}

