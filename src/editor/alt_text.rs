//! Edit Alt Text… (the picture's menu): a small card with one line for the
//! picture's alt text. The alt text is also the caption under the picture,
//! so the card says so. At most `ALT_MAX` characters; a count shows from
//! `COUNT_FROM`. Return saves, Escape cancels; one undo step.

use super::Editor;
use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer as _, color, dialog, shape};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use learning_skills_core::{BlockId, BlockKind};

/// About what VoiceOver users listen through; longer captions wrap badly
/// under a small picture.
pub(super) const ALT_MAX: usize = 250;
/// The count shows from here.
const COUNT_FROM: usize = 200;

pub(crate) struct AltEdit {
    pub(super) id: BlockId,
    pub(super) field: Entity<TextField>,
    /// What the field had at first: left so, nothing changes.
    was: String,
    _sub: Subscription,
}

/// Alt text as the field keeps it: one line (it lives in `![alt](src)`),
/// at most `ALT_MAX` characters.
pub(super) fn fit_alt(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).take(ALT_MAX).collect()
}

/// The line under the field: the count near the limit, or what VoiceOver
/// will say for the picture `src` with the field empty.
pub(super) fn alt_hint(text: &str, src: &str) -> Option<String> {
    let n = text.chars().count();
    if text.trim().is_empty() {
        let says = super::picture_menu::picture_label(src, None);
        Some(if says == "Picture" {
            "No alt text: VoiceOver will say only \u{201c}Picture\u{201d}.".into()
        } else {
            format!("No alt text: VoiceOver will say \u{201c}{says}\u{201d}.")
        })
    } else if n >= COUNT_FROM {
        Some(format!("{n} / {ALT_MAX}"))
    } else {
        None
    }
}

impl Editor {
    /// Opens the card for picture `id`, its alt text in the field, all of
    /// it selected.
    pub(super) fn edit_alt_text(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        let Some(BlockKind::Image { alt, .. }) = self.core.doc.blocks.iter().find(|b| b.id == id).map(|b| &b.kind) else { return };
        let was = fit_alt(alt.as_deref().unwrap_or_default());
        let field = cx.new(|cx| TextField::new(cx).placeholder("For example: A diagram of the GPU\u{2019}s memory levels"));
        field.update(cx, |f, cx| {
            f.set_text(&was, cx);
            f.select_all(cx);
        });
        let sub = cx.subscribe_in(&field, window, |ed, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Changed => {
                let text = field.read(cx).text().to_string();
                let fit = fit_alt(&text);
                if fit != text {
                    field.update(cx, |f, cx| f.set_text(&fit, cx));
                }
                cx.notify();
            }
            TextFieldEvent::Submit { .. } => ed.save_alt_text(window, cx),
            TextFieldEvent::Cancel => ed.close_alt_text(window, cx),
        });
        let focus = field.focus_handle(cx);
        self.alt_edit = Some(AltEdit { id, field, was, _sub: sub });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Save: the field's text becomes the alt text (empty removes it).
    /// One nobody changed stays as it was, longer than the field or not.
    pub(super) fn save_alt_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, text)) = self.take_alt_text(cx) {
            self.put_alt_text(id, &text, cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Closes the card; its text, if it was changed.
    pub(super) fn take_alt_text(&mut self, cx: &App) -> Option<(BlockId, String)> {
        let edit = self.alt_edit.take()?;
        let text = edit.field.read(cx).text().to_string();
        (text != edit.was).then_some((edit.id, text))
    }

    /// The alt text typed for the picture `id`; whether the note changed.
    pub(super) fn put_alt_text(&mut self, id: BlockId, text: &str, cx: &mut Context<Self>) -> bool {
        let done = self.core.set_image_alt(id, text);
        cx.notify();
        done
    }

    /// The card goes back over the same note, shown again (a sync round),
    /// the field with its text and the keys. If the picture is gone the
    /// card is too, and the keys are the note's.
    pub(crate) fn put_card_back(&mut self, edit: AltEdit, cx: &mut Context<Self>) {
        if self.core.doc.blocks.iter().any(|b| b.id == edit.id && matches!(b.kind, BlockKind::Image { .. })) {
            self.alt_edit = Some(edit);
        } else {
            self.take_keys_from(edit.field, cx);
        }
        cx.notify();
    }

    /// `field` is gone with its block: its keys are the note's again.
    pub(super) fn take_keys_from(&self, field: Entity<TextField>, cx: &mut Context<Self>) {
        let (me, note) = (cx.entity_id(), self.focus.clone());
        // Later: the window may be in the middle of something.
        cx.defer(move |cx| {
            cx.with_window(me, |window, cx| {
                if field.focus_handle(cx).is_focused(window) {
                    window.focus(&note, cx);
                }
            });
        });
    }

    pub(super) fn close_alt_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.alt_edit = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The card, over the dimmed window, while it's open.
    pub(super) fn alt_text_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.alt_edit.as_ref()?;
        let view = window.viewport_size();
        let src = match self.core.doc.blocks.iter().find(|b| b.id == edit.id).map(|b| &b.kind) {
            Some(BlockKind::Image { src, .. }) => src.as_str(),
            _ => "",
        };
        let hint = alt_hint(edit.field.read(cx).text(), src);
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .px(px(16.))
                .py(px(4.))
                .rounded(px(shape::radius()))
                .text_size(px(shape::ui_text()))
                .cursor_control()
                .map(|d| {
                    if primary {
                        d.bg(color::button_primary()).text_color(color::button_primary_foreground()).hover(|d| d.bg(color::button_primary_hover()))
                    } else {
                        d.border_1().border_color(color::border()).text_color(color::foreground()).hover(|d| d.bg(color::accent_hover()))
                    }
                })
                .child(label)
        };
        let card = dialog::alert_card("alt-text-card", view)
            .p(px(24.))
            .gap(px(12.))
            .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child("Alt Text"))
            .child(
                div()
                    .text_size(px(shape::ui_text()))
                    .text_color(color::muted_foreground())
                    .child("Describes the picture for VoiceOver. It also shows as the caption under the picture."),
            )
            .child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(shape::radius()))
                    .border_1()
                    .border_color(color::field_edge(color::border()))
                    .map(|d| crate::design::text_field::ring(d, crate::design::text_field::has_keys(&edit.field, window, cx)))
                    .bg(color::field())
                    .child(edit.field.clone()),
            )
            .children(hint.map(|h| {
                div()
                    .debug_selector(|| "alt-text-hint".into())
                    .text_size(px(12.))
                    .text_color(color::muted_foreground())
                    .flex()
                    .justify_end()
                    .child(h)
            }))
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("alt-text-cancel", "Cancel", false).on_click(cx.listener(|ed, _, window, cx| ed.close_alt_text(window, cx))))
                    .child(button("alt-text-save", "Save", true).on_click(cx.listener(|ed, _, window, cx| ed.save_alt_text(window, cx)))),
            );
        // Over the whole window, as the app's other alerts are; a click on
        // the dimmed part cancels.
        let scrim = div()
            .id("alt-text-scrim")
            .w(view.width)
            .h(view.height)
            .bg(color::scrim())
            .flex()
            .items_start()
            .justify_center()
            .pt(px(dialog::CARD_TOP))
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|ed, _, window, cx| ed.close_alt_text(window, cx)))
            .child(card);
        Some(deferred(anchored().position(point(px(0.), px(0.))).child(scrim)).with_priority(2).into_any_element())
    }
}
