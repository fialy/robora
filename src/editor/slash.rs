//! Slash-menu items, filter, and the floating overlay that renders just
//! below the active block. Opens when `/` is typed in an empty Text block;
//! Enter picks the hovered item, Escape closes.

use crate::design::{Pointer, color};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::BlockKind;

#[derive(Clone, Copy, Debug)]
pub struct SlashItem {
    pub glyph: &'static str,
    pub label: &'static str,
    pub action: SlashAction,
}

/// What a slash item does on pick. Plain block types swap the current
/// block's kind; special actions kick off a workflow (recording etc.).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlashAction {
    /// Change the block's kind to the referenced one.
    SetKind(&'static BlockKind),
    /// Start a microphone recording for an Audio block.
    StartRecording,
    /// Pick picture files and insert them.
    PickImage,
    /// Take a photo with the camera and insert it.
    TakePhoto,
    /// A 3 × 3 table with a header row, the caret in its first cell.
    Table,
}

const ITEMS: &[SlashItem] = &[
    SlashItem { glyph: "H1", label: "Heading 1", action: SlashAction::SetKind(&BlockKind::Heading { level: 1 }) },
    SlashItem { glyph: "H2", label: "Heading 2", action: SlashAction::SetKind(&BlockKind::Heading { level: 2 }) },
    SlashItem { glyph: "H3", label: "Heading 3", action: SlashAction::SetKind(&BlockKind::Heading { level: 3 }) },
    SlashItem { glyph: "\u{2022}", label: "Bulleted list", action: SlashAction::SetKind(&BlockKind::Bullet) },
    SlashItem { glyph: "1.", label: "Numbered list", action: SlashAction::SetKind(&BlockKind::Ordered) },
    SlashItem { glyph: "\u{2610}", label: "To-Do", action: SlashAction::SetKind(&BlockKind::Todo { done: false }) },
    SlashItem { glyph: "\u{201C}", label: "Quote", action: SlashAction::SetKind(&BlockKind::Quote) },
    SlashItem { glyph: "<>", label: "Code block", action: SlashAction::SetKind(&BlockKind::Code { lang: None }) },
    SlashItem { glyph: "\u{229E}", label: "Table", action: SlashAction::Table },
    SlashItem { glyph: "T", label: "Text", action: SlashAction::SetKind(&BlockKind::Text) },
    SlashItem { glyph: "\u{1F3A4}", label: "Audio recording", action: SlashAction::StartRecording },
    SlashItem { glyph: "", label: "Image", action: SlashAction::PickImage },
    SlashItem { glyph: "\u{1F4F7}", label: "Take photo", action: SlashAction::TakePhoto },
];

/// Return items whose label (case-insensitive) starts with — or contains — `query`.
pub fn filter(query: &str) -> Vec<SlashItem> {
    if query.is_empty() {
        return ITEMS.to_vec();
    }
    // Hyphens don't count: "/todo" finds "To-Do".
    let key = |s: &str| s.to_lowercase().replace('-', "");
    let q = key(query);
    let mut starts: Vec<SlashItem> = ITEMS
        .iter()
        .copied()
        // Or by its glyph whole: "/h1" finds "Heading 1".
        .filter(|it| key(it.label).starts_with(&q) || (!it.glyph.is_empty() && key(it.glyph) == q))
        .collect();
    let contains: Vec<SlashItem> = ITEMS
        .iter()
        .copied()
        .filter(|it| {
            let l = key(it.label);
            !l.starts_with(&q) && !(!it.glyph.is_empty() && key(it.glyph) == q) && l.contains(&q)
        })
        .collect();
    starts.extend(contains);
    starts
}

/// The menu's most height; past it, it scrolls.
pub const MAX_H: f32 = 320.;
/// How close it may come to the window's edges.
const EDGE: f32 = 8.;

/// About one row's height, for choosing a side before it's drawn.
/// A row: the menus' own height.
fn row_h() -> f32 {
    crate::design::shape::menu_row_h()
}
/// Between the line and the menu.
const GAP: f32 = 4.;

/// Where the menu opens: under `Below`'s point, its top-left there; or
/// over `Above`'s, its bottom-left there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Below(Point<Pixels>),
    Above(Point<Pixels>),
}

/// The menu's most height and where it opens, for the query's items,
/// under or over the block's `line` (its bounds in the window, if drawn)
/// in a window `window_h` tall: below when it fits there or there's more
/// room below than above, else above; never taller than the room.
pub fn place(query: &str, line: Option<Bounds<Pixels>>, window_h: f32) -> (f32, Option<Place>) {
    let Some(line) = line else {
        return (MAX_H.min(window_h - 2. * EDGE - GAP).max(0.), None);
    };
    let want = (filter(query).len() as f32 * row_h() + 2. * crate::design::shape::menu_pad()).min(MAX_H);
    let below = window_h - f32::from(line.bottom()) - GAP - EDGE;
    let above = f32::from(line.top()) - GAP - EDGE;
    if below >= want || below >= above {
        (want.min(below).max(0.), Some(Place::Below(point(line.left(), line.bottom() + px(GAP)))))
    } else {
        (want.min(above).max(0.), Some(Place::Above(point(line.left(), line.top() - px(GAP)))))
    }
}

/// The popover just below the active block's text, floating over the note
/// (it takes no room, so nothing below moves); above it when there's no
/// room below, always inside the window, scrolling when it's long. Keeps
/// focus on the editor; all keys go through `on_key_slash`.
pub fn popover(query: &str, cursor: usize, max_h: f32, at: Option<Place>, scroll: &ScrollHandle, cx: &mut Context<super::Editor>) -> AnyElement {
    let items = filter(query);
    // The lit row in view (the rows are the menu's children).
    scroll.scroll_to_item(cursor);
    // Drawn as every menu is; the keys stay in the note.
    let menu = crate::design::menu::ground(div().id("slash-menu"))
        .debug_selector(|| "slash-menu".into())
        .when(at.is_none(), |d| d.mt(px(GAP)))
        .max_h(px(max_h))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .flex()
        .flex_col()
        .min_w(px(220.))
        .max_w(px(320.))
        .children(items.iter().enumerate().map(|(i, item)| {
            let selected = i == cursor;
            crate::design::menu::row_look(div().id(("slash-item", i)), selected)
                .debug_selector(move || format!("slash-item-{i}"))
                // The pointer lights a row; a click picks it (as Return).
                .on_hover(cx.listener(move |ed, over: &bool, _, cx| {
                    if let Some(s) = ed.slash.as_mut()
                        && *over
                        && s.cursor != i
                    {
                        s.cursor = i;
                        cx.notify();
                    }
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |ed, _, _, cx| {
                    cx.stop_propagation();
                    ed.pick_slash(i);
                    // As after Return: "Image" opens the picker.
                    if std::mem::take(&mut ed.pending_pick) {
                        ed.pick_images(cx);
                    }
                    cx.notify();
                }))
                .cursor_control()
                .child(
                    div()
                        .w(px(22.))
                        .text_color(color::muted_foreground())
                        .text_size(px(crate::design::shape::ui_small()))
                        // An item without a glyph draws its icon.
                        .when(item.glyph.is_empty(), |d| d.child(crate::design::icons::icon("image", 14., color::muted_foreground())))
                        .when(!item.glyph.is_empty(), |d| d.child(item.glyph)),
                )
                .child(
                    div().flex_1().child(item.label),
                )
        }));
    let anchored = match at {
        Some(Place::Below(p)) => anchored().position(p),
        Some(Place::Above(p)) => anchored().position(p).anchor(Anchor::BottomLeft),
        None => anchored(),
    };
    deferred(anchored.snap_to_window_with_margin(px(EDGE)).child(menu)).with_priority(2).into_any_element()
}

#[cfg(test)]
mod words_tests {
    #[test]
    fn to_do_is_found_with_or_without_the_hyphen() {
        for q in ["todo", "to-do", "To", "TODO"] {
            assert_eq!(super::filter(q).first().map(|i| i.label), Some("To-Do"), "/{q}");
        }
    }
}
