//! Per-block render helpers. Text bodies are drawn by `text::RichTextElement`
//! (a custom GPUI element with real layout + hit testing); this file wires
//! the surrounding chrome — heading sizes, todo/bullet glyph prefixes, the
//! active-block border. Presses and drags are handled once for the whole
//! editor (`Editor::on_press`), not per block.

use super::{image, slash, text, Editor, SlashState};

/// What was pressed on a recording, for the Workspace (`clip`).
#[derive(Debug, Clone)]
pub enum AudioAction {
    /// The block it's recorded into.
    StopRecording(BlockId),
    /// Record Again: a new take into this recording, in its place.
    RecordAgain(BlockId),
    /// Record Another Try: a new recording after this one, numbered with
    /// it (`tries::another`).
    AnotherTry(BlockId),
    /// Play or pause.
    Toggle(BlockId),
    /// Play from the start.
    Play(BlockId),
    /// Play the first from the start, then the second.
    Both(BlockId, BlockId),
    /// The bar is held at `to` seconds, or (`done`) let go there.
    Seek { block: BlockId, to: f32, done: bool },
    /// So many seconds on, or back.
    Skip(BlockId, f32),
}
use crate::design::color;
use crate::design::tooltip::Tipped;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{Block, BlockId, BlockKind, Pos, Sel};

/// A selection in document order, by block index: `(start block, start
/// offset, end block, end offset)`.
pub(super) type SelSpan = (usize, usize, usize, usize);

/// How the editor draws: the note's (`Look::default()`), or a read-only
/// reply's in the agent panel (no caret, compact sizes, tables that
/// scroll sideways).
#[derive(Clone, Copy, Default)]
pub(super) struct Look {
    pub read_only: bool,
    /// Blocks can be dragged: not read-only, and the Settings switch on
    /// (block-drag-switch.md).
    pub drag_blocks: bool,
    pub compact: bool,
    /// The window's scale factor, for decoding pictures at the size shown.
    pub scale: f32,
    /// Vim's cursor outside Insert: drawn as a block on its character
    /// (in Visual too, over the selection).
    pub vim_caret: Option<Pos>,
    /// The note has the keys. Without them its caret isn't drawn (one
    /// blinking caret in the window: the AI composer's, say).
    pub focused: bool,
    /// The text's colour instead of the page's (your message in the AI
    /// panel: its bubble's).
    pub text: Option<fn() -> gpui::Hsla>,
}

/// Whether a caret at `caret` is drawn: an editable note that has the keys.
pub(super) fn shows_caret(caret: Option<usize>, look: &Look) -> bool {
    caret.is_some() && !look.read_only && look.focused
}

/// What a block shows besides its own content, worked out for the whole
/// note: a numbered item's number, and whether a code block's copy button
/// shows its check (just copied).
#[derive(Clone, Default)]
pub(super) struct Extra {
    pub number: Option<u32>,
    pub copied: bool,
    /// It's being recorded into now.
    pub recording: Option<f32>,
    /// Where this recording is.
    pub clip: crate::clip::ClipView,
    /// Its name is being changed, here.
    pub clip_field: Option<Entity<crate::design::text_field::TextField>>,
    /// A code block's sideways scroll, for its bar (none for other blocks).
    pub code_scroll: Option<gpui::ScrollHandle>,
}

/// The column list markers, checkboxes and numbers sit in, so item text
/// lines up whatever the marker (1. to 99., • ◦ ▪, a box).
const MARKER_W: f32 = 24.;
const MARKER_GAP: f32 = 6.;

#[allow(clippy::too_many_arguments)]
pub(super) fn block(
    b: &Block,
    index: usize,
    extra: Extra,
    sel: Option<Sel>,
    span: Option<SelSpan>,
    marked: Option<std::ops::Range<usize>>,
    caret_at_row_end: bool,
    slash_state: Option<&SlashState>,
    cache: text::LayoutCache,
    look: Look,
    geom: &image::Geometry,
    highlights: Option<crate::highlight::Highlights>,
    misspelled: Vec<std::ops::Range<usize>>,
    search_hits: Vec<std::ops::Range<usize>>,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let id = b.id;
    let caret_at = match look.vim_caret {
        Some(p) => (p.block == id).then_some(p.offset),
        None => sel.and_then(|s| (s.caret.block == id && s.is_collapsed()).then_some(s.caret.offset)),
    };
    let is_active = sel.is_some_and(|s| s.caret.block == id || s.anchor.block == id);
    let sel_range = sel_range_in_block(index, span);
    let mut spec = block_spec(&b.kind, &look);
    spec.highlights = highlights;
    #[cfg(test)]
    DRAWN_IN.with_borrow_mut(|m| m.insert(id, spec.color));
    let mut rte = text::RichTextElement {
        nowrap: false,
        fit: false,
        selection_color: None,
        id,
        text: b.text.clone(),
        spec,
        cache: cache.clone(),
        caret: caret_at,
        selection: sel_range,
        show_caret: shows_caret(caret_at, &look),
        caret_at_row_end,
        placeholder: empty_hint(&b.kind, look.read_only, caret_at.is_some()),
        placeholder_color: color::hint(),
        marked,
        misspelled,
        block_caret: look.vim_caret.is_some(),
        search_hits,
    };

    #[cfg(test)]
    HINT_IN.with_borrow_mut(|m| m.insert(id, rte.placeholder.clone().filter(|_| b.text.is_empty()).map(|h| (h.to_string(), rte.spec.size, rte.placeholder_color))));

    // Tab/Shift+Tab indent: offset the block's left edge per depth level.
    let indent_px = (b.depth as f32) * 20.;
    let _ = is_active; // kept for the caret-rendering path below.
    let (above, below) = block_margins(&b.kind, &rte.spec);
    let base = div()
        .id(("block", id.0 as usize))
        .w_full()
        .mt(px(above))
        .mb(px(below))
        .when(indent_px > 0., |d| d.ml(px(indent_px)));

    let slash_popover = slash_state
        .filter(|s| s.block_id == id)
        .map(|s| slash::popover(&s.query, s.cursor, s.max_h, s.at, &s.scroll, cx));
    let lh = rte.spec.line_height;
    let body = match &b.kind {
        BlockKind::Todo { done } => {
            // Done: muted and struck through (drawn so; the text keeps no
            // strike mark).
            if *done {
                rte.spec.color = color::muted_foreground();
                let len = rte.text.text.len();
                rte.text.update_marks(0..len, |m| m.strike = true);
            }
            item(base, todo_box(id, *done, look.read_only, cx), lh, rte, slash_popover)
        }
        BlockKind::Bullet => {
            let glyph = learning_skills_core::list::bullet_glyph(b.depth);
            let marker = div().text_color(color::muted_foreground()).child(glyph);
            item(base, marker.into_any_element(), lh, rte, slash_popover)
        }
        BlockKind::Ordered => {
            let label = extra.number.map(|n| learning_skills_core::list::ordered_marker(n, b.depth)).unwrap_or_default();
            let marker = div()
                .w_full()
                .text_right()
                .whitespace_nowrap()
                .text_color(color::muted_foreground())
                .child(label);
            item(base, marker.into_any_element(), lh, rte, slash_popover)
        }
        BlockKind::Quote => base
            .border_l_2()
            .border_color(color::quote_rule())
            .pl(px(12.))
            .text_color(color::muted_foreground())
            .child(rte)
            .children(slash_popover)
            .into_any_element(),
        BlockKind::Code { lang } => {
            // Long lines scroll sideways, unless the Editor settings wrap
            // them.
            rte.nowrap = !text::look().code_wrap;
            code_block(id, lang.as_deref(), &b.text.text, extra.copied, look.read_only, base, rte, slash_popover, extra.code_scroll.clone().unwrap_or_default(), cx)
        }
        BlockKind::Audio { src, .. } if src.is_empty() && extra.recording.is_none() => interrupted_block(id, base, cx),
        BlockKind::Audio { src, duration_s } => {
            let lit = caret_at.is_some() || span.is_some_and(|(si, _, ei, _)| si <= index && index <= ei);
            let clip = super::clip_block::Clip { id, name: crate::clip_name::shown(b, src), src, len: *duration_s, recording: extra.recording, view: extra.clip, lit, read_only: look.read_only };
            super::clip_block::clip_block(clip, extra.clip_field, base, geom, cx)
        }
        // Drawn by `Editor::table_element`.
        BlockKind::Table(_) => base.into_any_element(),
        BlockKind::Divider => {
            let lit = caret_at.is_some() || span.is_some_and(|(si, _, ei, _)| si <= index && index <= ei);
            divider_block(id, rte, lit, indent_px)
        }
        BlockKind::Image { src, alt, width } => {
            let lit = caret_at.is_some() || span.is_some_and(|(si, _, ei, _)| si <= index && index <= ei);
            let picture = image_block(id, src, alt.as_deref(), *width, rte, lit, indent_px, look, geom, cx);
            // An AI reply's drawn SVG: "Show Source" under it.
            match crate::reply_pictures::drawn_hash(std::path::Path::new(src)).filter(|_| look.read_only) {
                Some(hash) => div().flex().flex_col().w_full().child(picture).child(svg_source_button(id, hash, cx)).into_any_element(),
                None => picture,
            }
        }
        BlockKind::File { path, name } => base.child(super::file_block::file_row(id, path, name, cx)).into_any_element(),
        _ => base.child(rte).children(slash_popover).into_any_element(),
    };
    body
}

/// A list item: its marker in the marker column, centred on the first
/// line, then its text.
fn item(base: Stateful<Div>, marker: AnyElement, line_height: f32, rte: text::RichTextElement, slash: Option<AnyElement>) -> AnyElement {
    base.flex()
        .items_start()
        .gap(px(MARKER_GAP))
        .child(
            div()
                .flex_none()
                .w(px(MARKER_W))
                .h(px(line_height))
                .flex()
                .items_center()
                .justify_center()
                .child(marker),
        )
        .child(div().flex_1().min_w_0().flex().flex_col().child(rte).children(slash))
        .into_any_element()
}

/// A to-do's checkbox: a 16pt rounded box with a 1.5pt outline; ticked,
/// filled with the primary colour and a check. Clicking it ticks or
/// unticks the item, as one undo step, without moving the caret.
fn todo_box(id: BlockId, done: bool, read_only: bool, cx: &mut Context<Editor>) -> AnyElement {
    let mut b = div()
        .id(("todo-box", id.0 as usize))
        .size(px(16.))
        .rounded(px(crate::design::shape::radius_small()))
        .flex()
        .items_center()
        .justify_center();
    {
        let w: AbsoluteLength = px(1.5).into();
        b.style().border_widths = EdgesRefinement { top: Some(w), right: Some(w), bottom: Some(w), left: Some(w) };
    }
    let b = if done {
        b.bg(color::primary())
            .border_color(color::primary())
            .child(crate::design::icons::icon("check", 12., color::primary_foreground()))
    } else {
        b.border_color(color::border())
    };
    b.when(!read_only, |b| {
        b.cursor_pointer().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ed, _, _, cx| {
                // The box's own click: no caret move, no text drag.
                cx.stop_propagation();
                ed.toggle_todo_at(id, cx);
            }),
        )
    })
    .into_any_element()
}

/// "Show Source" / "Hide Source" under an AI reply's drawn SVG.
fn svg_source_button(id: BlockId, hash: String, cx: &mut Context<Editor>) -> AnyElement {
    let shown = crate::reply_pictures::source_shown(&hash);
    div()
        .flex()
        .justify_center()
        .child(
            div()
                .id(("svg-source", id.0 as usize))
                .debug_selector(move || format!("svg-source-{}", id.0))
                .px(px(6.))
                .py(px(2.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(crate::design::shape::ui_text()))
                .text_color(color::muted_foreground())
                .hover(|s| s.bg(color::accent_hover()))
                .child(if shown { "Hide Source" } else { "Show Source" })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(super::EditorEvent::SvgSource(hash.clone()));
                    }),
                ),
        )
        .into_any_element()
}

/// A code block: muted, rounded, lines that scroll sideways; its language
/// at the top right (click to change it) and a copy button on hover.
/// With a language, the label and the button have their own room at the
/// right, so a long line ends (and scrolls) before them; without one,
/// both show only on hover, over the code, on the block's own fill.
#[allow(clippy::too_many_arguments)]
fn code_block(
    id: BlockId,
    lang: Option<&str>,
    text: &str,
    copied: bool,
    read_only: bool,
    base: Stateful<Div>,
    rte: text::RichTextElement,
    slash: Option<AnyElement>,
    scroll: gpui::ScrollHandle,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let group = SharedString::from(format!("code-{}", id.0));
    let to_copy = text.to_string();
    let copy = crate::design::button::icon_inline(("code-copy", id.0 as usize), if copied { "check" } else { "copy" }, color::muted_foreground(), color::accent_hover())
        .debug_selector(move || format!("code-copy-{}", id.0))
        .when(!copied, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
        .tip("Copy", None)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ed, _, _, cx| {
                cx.stop_propagation();
                ed.copy_code(id, to_copy.clone(), cx);
            }),
        );
    // No language: a dim "Language" on hover, to set one.
    let label = div()
        .id(("code-lang", id.0 as usize))
        .debug_selector(move || format!("code-lang-{}", id.0))
        .px(px(4.))
        .rounded(px(crate::design::shape::radius_small()))
        .text_size(px(crate::design::shape::ui_caption()))
        .line_height(px(16.))
        .text_color(color::muted_foreground())
        .bg(color::muted())
        .when_some(lang, |d, l| d.child(l.to_string()))
        .when(lang.is_none(), |d| {
            d.child("Language").opacity(0.).when(!read_only, |d| d.group_hover(group.clone(), |s| s.opacity(0.7)))
        })
        .when(!read_only, |d| {
            d.cursor_pointer().hover(|s| s.bg(color::accent_hover())).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ed, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    ed.edit_code_lang(id, ev.position, window, cx);
                }),
            )
        });
    let empty = text.is_empty();
    let sideways = rte.nowrap;
    // In a reply there's no language to set: no hint, only Copy.
    // Copy's hit area reaches past its square: room for it here, so it
    // never covers the code's area.
    let tools = div().flex().items_center().gap(px(4.)).pl(px((crate::design::button::HIT - crate::design::button::INLINE) / 2.)).child(copy).when(lang.is_some() || !read_only, |d| d.child(label));
    let code = crate::design::scroll::sideways(div().id(("code-scroll", id.0 as usize)))
        .debug_selector(move || format!("code-scroll-{}", id.0))
        .flex_1()
        .min_w_0()
        .track_scroll(&scroll)
        .px(px(12.))
        .py(px(6.))
        .when(empty, |d| d.debug_selector(move || format!("code-hint-{}", id.0)))
        // Scrolling sideways, the code is as wide as its longest line (it
        // was the area's width, which cut a long line off with nothing to
        // scroll); wrapped, the area's width.
        .map(|d| if sideways { d.flex().child(div().flex_none().min_w_full().child(rte)) } else { d.child(rte) });
    // Wider than the note: its bar along the bottom (no fade: the code's
    // own fill is under it).
    let bar = crate::design::scroll::bar_x(("code-bar", id.0 as usize), scroll);
    base.group(group)
        .relative()
        .rounded(px(crate::design::shape::radius()))
        .bg(color::code_fill())
        .flex()
        .items_start()
        .child(code)
        .child(bar)
        // The tools beside the code, never over it: a long line ends where
        // they begin (drawn over it on the code's fill, they hid the
        // characters under them).
        .child(div().flex_none().pt(px(4.)).pr(px(6.)).child(tools))
        .children(slash)
        .into_any_element()
}

/// A divider: a 1pt line with 12pt above and below. Its (empty) text is
/// laid out over the line, so it takes the caret, clicks and up/down like
/// any block; the line turns the accent colour while the caret or a
/// selection is on it.
fn divider_block(id: BlockId, rte: text::RichTextElement, lit: bool, indent_px: f32) -> AnyElement {
    const GAP: f32 = 12.;
    let lh = text::TextSpec::body(color::page_text()).line_height;
    div()
        .id(("block", id.0 as usize))
        .w_full()
        .py(px(GAP))
        .when(indent_px > 0., |d| d.ml(px(indent_px)))
        .child(
            div()
                .relative()
                .w_full()
                .h(px(1.))
                .bg(if lit { color::primary() } else { color::border() })
                .child(div().absolute().left_0().right_0().top(px(-lh / 2.)).child(rte)),
        )
        .into_any_element()
}

/// A picture: its natural width (or `width`), never wider than the text
/// column, height by its aspect ratio, centred, radius 8, 8pt above and
/// below; its caption (`alt`) under it. A muted box of its shape while it
/// decodes; an 80pt box with its file name if the file is missing or
/// unreadable. Selected (the caret or a selection on it): a 2pt ring. Its
/// empty text is laid out over it, so up/down step onto it like any block;
/// clicks anywhere on it land on it through `Geom::boxes`.
#[allow(clippy::too_many_arguments)]
fn image_block(
    id: BlockId,
    src: &str,
    alt: Option<&str>,
    width: Option<f32>,
    mut rte: text::RichTextElement,
    lit: bool,
    indent_px: f32,
    look: Look,
    geom: &image::Geometry,
    cx: &mut Context<Editor>,
) -> AnyElement {
    const RADIUS: f32 = 8.;
    // Before the first layout the column isn't known: a typical one, so the
    // first decode isn't at full size.
    const GUESS: f32 = 720.;
    rte.show_caret = false;
    rte.selection = None;
    // A web picture: its downloaded copy, or the downloading / failed box.
    let web = image::is_remote(src).then(|| image::web(src, cx));
    let path = match &web {
        Some(image::Web::Ready(p)) => Some(p.clone()),
        Some(_) => None,
        None => Some(image::resolve(src)),
    };
    let column = match geom.column.get() {
        c if c > 0. => c,
        _ => GUESS,
    };
    let live = geom.live.get().filter(|(b, _)| *b == id).map(|(_, w)| w);
    let resizing = live.is_some();
    // An SVG sits on a white card, padded, in light and dark alike: its
    // drawing is usually black lines on nothing.
    let svg = path.as_ref().is_some_and(|p| image::is_svg(p));
    use super::picture_sizes::{SVG_PAD, UNKNOWN_BOX};
    // Its size isn't read here: in view it just was (`size_pictures`), or
    // it's asked for. Until it comes, a box (a changed file: its last).
    let unread = path.as_ref().is_some_and(|p| image::unread(p));
    if unread {
        super::picture_sizes::ask_soon(src, cx);
    }
    let known = path.as_ref().filter(|p| unread || p.is_file()).and_then(|p| image::known(p));
    let picture = path.as_ref().and_then(|path| {
        let (w, h) = known.and_then(|k| k.1)?;
        let shown = live.or(width).unwrap_or(w as f32).min(column).max(1.);
        let drawn = if svg { (shown - 2. * SVG_PAD).max(1.) } else { shown };
        Some((w, h, image::picture(path, image::cap(drawn, look.scale), cx), shown))
    });
    let frame = match picture {
        // Downloading: the size isn't known yet.
        _ if matches!(web, Some(image::Web::Downloading)) => div()
            .relative()
            .w(px(width.unwrap_or(column).min(column)))
            .max_w_full()
            .h(px(120.))
            .rounded(px(RADIUS))
            .bg(color::muted())
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(crate::design::shape::ui_text()))
            .text_color(color::muted_foreground())
            .child("Loading…"),
        None if unread && known.is_none() => {
            div().relative().w(px(width.unwrap_or(column).min(column))).max_w_full().h(px(UNKNOWN_BOX)).rounded(px(RADIUS)).bg(color::muted())
        }
        _ if matches!(web, Some(image::Web::Off)) => missing_box(image::host(src).to_string())
            .debug_selector(|| "web-pictures-off".into())
            .child(
                div()
                    .text_size(px(crate::design::shape::ui_small()))
                    .text_color(color::muted_foreground())
                    .child("Pictures from the web are off (Settings › Privacy)"),
            ),
        _ if matches!(web, Some(image::Web::Failed)) => {
            let url = src.to_string();
            missing_box(image::host(src).to_string())
                .child(
                    div()
                        .id(("retry", id.0 as usize))
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(crate::design::shape::radius()))
                        .border_1()
                        .border_color(color::border())
                        .text_color(color::foreground())
                        .cursor_pointer()
                        .hover(|s| s.bg(color::muted()))
                        // On the press: the editor's own press handler mustn't
                        // see it (it would select the block).
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                image::retry(&url);
                                cx.notify();
                            }),
                        )
                        .child("Retry"),
                )
                .h(px(108.))
        }
        Some((w, h, shown_img, shown)) if !matches!(shown_img, image::Shown::Failed) => {
            let group = SharedString::from(format!("picture-{}", id.0));
            let d = div()
                .group(group.clone())
                .debug_selector(move || format!("picture-frame-{}", id.0))
                .relative()
                .w(px(shown))
                .max_w_full()
                .aspect_ratio(if svg {
                    (shown) / ((shown - 2. * SVG_PAD).max(1.) * h as f32 / w as f32 + 2. * SVG_PAD)
                } else {
                    w as f32 / h as f32
                })
                .rounded(px(RADIUS))
                .when(svg, |d| d.bg(gpui::white()).p(px(SVG_PAD)))
                .when(!look.read_only, |d| {
                    d.child(resize_handle(id, -1., shown, column, lit || resizing, group.clone(), cx))
                        .child(resize_handle(id, 1., shown, column, lit || resizing, group, cx))
                });
            match shown_img {
                // Fading in over the placeholder when it first comes.
                image::Shown::Ready(r, fade) => d.when(fade < 1. && !svg, |d| d.bg(color::muted())).child(
                    img(ImageSource::Render(r))
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .rounded(px(RADIUS))
                        .opacity(fade),
                ),
                _ if svg => d,
                _ => d.bg(color::muted()),
            }
        }
        _ => {
            let name = std::path::Path::new(src)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| src.to_string());
            missing_box(name)
        }
    };
    let boxes = geom.clone();
    let frame = frame
        .when(lit, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .left(px(-2.))
                    .right(px(-2.))
                    .bottom(px(-2.))
                    .rounded(px(RADIUS + 2.))
                    .border_2()
                    .border_color(color::ring()),
            )
        })
        // Where it was drawn, for clicks and the drop line.
        .child(
            canvas(
                move |bounds, _, _| {
                    boxes.boxes.borrow_mut().insert(id, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            // Without these it's laid out after the picture: below it.
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(div().absolute().top_0().bottom_0().left_0().right_0().flex().flex_col().justify_center().child(rte))
        // Its body drags it, as its grip does (picture-drag.md); the
        // handles take their own presses first.
        .id(("picture-drag", id.0 as usize))
        .when(look.drag_blocks, |d| {
            let drag = Editor::picture_drag(id, cx);
            d.cursor(CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, cx.listener(move |ed, ev: &MouseDownEvent, _, _| ed.picture_pressed(id, ev.position, ev.modifiers)))
                .on_drag(drag, |d, _, _, cx| cx.new(|_| super::block_drag::ghost(d.ids.len())))
        });
    let col = geom.clone();
    div()
        .id(("block", id.0 as usize))
        // VoiceOver: its alt text, else its file's name.
        .aria_label(super::picture_menu::picture_label(src, alt))
        .relative()
        .w_full()
        .py(px(super::picture_sizes::ROW_PAD))
        .when(indent_px > 0., |d| d.ml(px(indent_px)))
        .flex()
        .flex_col()
        .items_center()
        // The column's width: the widest a picture may be.
        .child(
            canvas(
                move |bounds, _, _| col.column.set(f32::from(bounds.size.width)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(frame)
        .when_some(alt.filter(|a| !a.is_empty()), |d, alt| {
            d.child(
                div()
                    .mt(px(6.))
                    .text_size(px(crate::design::shape::ui_text()))
                    .text_color(color::muted_foreground())
                    .text_center()
                    .child(alt.to_string()),
            )
        })
        .into_any_element()
}

/// The box for a picture that can't be shown: the image-off icon and
/// `label` (the file's name, or a web picture's host).
fn missing_box(label: String) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(80.))
        .rounded(px(8.))
        .border_1()
        .border_color(color::border())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(crate::design::shape::ui_text()))
        .text_color(color::muted_foreground())
        .child(crate::design::icons::icon("image-off", 20., color::muted_foreground()))
        .child(div().max_w_full().px(px(12.)).truncate().child(label))
}

/// A picture's resize handle on its left (`dir` −1) or right edge: a pill
/// shown while the picture is selected, hovered or being resized. Dragging
/// it resizes around the centre; a double click goes back to the natural
/// size.
fn resize_handle(
    id: BlockId,
    dir: f32,
    shown: f32,
    column: f32,
    always: bool,
    group: SharedString,
    cx: &mut Context<Editor>,
) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .when(dir < 0., |d| d.left(px(-3.)))
        .when(dir > 0., |d| d.right(px(-3.)))
        .flex()
        .items_center()
        .when(!always, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
        .child(
            div()
                .id(("resize", (id.0 as usize) * 2 + (dir > 0.) as usize))
                .w(px(6.))
                .h(px(36.))
                .rounded(px(3.))
                .bg(color::popover())
                .shadow(crate::design::shadow::frame())
                .cursor(CursorStyle::ResizeLeftRight)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ed, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            ed.reset_image_width(id, cx);
                        } else {
                            ed.start_resize(image::Resize { id, from_x: f32::from(ev.position.x), start: shown, dir, max: column }, cx);
                        }
                    }),
                ),
        )
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum LinkHit {
    Wiki(String),
    Url(String),
}

/// If `offset` sits inside a `[[slug]]` wiki link or a `[text](url)`
/// markdown link in `text`, return the resolved target.
pub(super) fn link_at(text: &str, offset: usize) -> Option<LinkHit> {
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    // Wiki links: scan for `[[` ... `]]`.
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            let start = i + 2;
            // Find `]]` after start.
            let mut j = start;
            while j + 1 < bytes.len() && !(bytes[j] == b']' && bytes[j + 1] == b']') {
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b']' && bytes[j + 1] == b']' {
                if offset >= i && offset <= j + 2 {
                    if let Ok(slug) = std::str::from_utf8(&bytes[start..j]) {
                        return Some(LinkHit::Wiki(slug.trim().to_string()));
                    }
                }
                i = j + 2;
                continue;
            }
        }
        i += 1;
    }
    // Markdown links: scan for `[...](...)`.
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'[' && (i == 0 || bytes[i - 1] != b'[') {
            let text_start = i + 1;
            let mut j = text_start;
            while j < bytes.len() && bytes[j] != b']' {
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b']' && bytes[j + 1] == b'(' {
                let url_start = j + 2;
                let mut k = url_start;
                while k < bytes.len() && bytes[k] != b')' {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b')' {
                    if offset >= i && offset <= k + 1 {
                        if let Ok(url) = std::str::from_utf8(&bytes[url_start..k]) {
                            return Some(LinkHit::Url(url.trim().to_string()));
                        }
                    }
                    i = k + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    None
}

/// A recording that was cut off (a crash, say) and left no file to play.
/// Only drawn: the note itself doesn't say it. Remove makes it an empty
/// paragraph, one undo step.
fn interrupted_block<T: gpui::ParentElement + gpui::IntoElement>(id: BlockId, base: T, cx: &mut Context<Editor>) -> AnyElement {
    use crate::design::Pointer;
    let remove = div()
        .id(("audio-remove", id.0 as usize))
        .debug_selector(move || format!("audio-remove-{}", id.0))
        .text_color(color::foreground())
        .cursor_control()
        .hover(|d| d.underline())
        .child("Remove")
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |ed, _, _, cx| {
            ed.core.checkpoint();
            if let Some(b) = ed.core.doc.blocks.iter_mut().find(|b| b.id == id && b.kind.is_recording()) {
                b.kind = BlockKind::Text;
            }
            cx.notify();
        }));
    let note = div()
        .debug_selector(move || format!("audio-interrupted-{}", id.0))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(color::muted())
        .border_1()
        .border_color(color::border())
        .text_size(px(crate::design::shape::ui_text()))
        .text_color(color::muted_foreground())
        .child("Recording was interrupted")
        .child(remove);
    base.child(note).into_any_element()
}

/// Space above and below a block. Neighbours' margins add up (each block
/// is its own row in the list), so paragraphs sit half a body line apart,
/// list items a quarter, and a heading has more room above it (half its
/// own line more) than below, so it reads with what follows.
/// A plain block's margin, above and below.
pub(super) fn plain_margin() -> f32 {
    text::body_line() / 4.
}

fn block_margins(kind: &BlockKind, spec: &text::TextSpec) -> (f32, f32) {
    let half = plain_margin();
    match kind {
        BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } => (half / 2., half / 2.),
        BlockKind::Heading { .. } => (half + spec.line_height / 2., half / 3.),
        _ => (half, half),
    }
}

/// The quiet word an empty block that has a type shows, in its own size
/// and the hint colour (the owner, 2026-12-23): drawn only, never the
/// block's text, so it's never stored, written, copied or searched; the
/// caret sits before it, and it goes at the first character. A heading
/// shows it always; a list item or a quote only with the caret in it
/// (`caret_here`), so blank items don't read "List List List". A plain
/// paragraph, a to-do (its checkbox says what it is; the owner,
/// 2026-12-24), a callout and a table cell have none. Not in a
/// read-only view (a reply, a preview). A code block's "Code" shows
/// always, there too: without it an empty one is a blank grey bar.
pub(crate) fn empty_hint(kind: &BlockKind, read_only: bool, caret_here: bool) -> Option<SharedString> {
    let (word, always): (SharedString, bool) = match kind {
        BlockKind::Code { .. } => return Some("Code".into()),
        BlockKind::Heading { level } => (format!("Heading {}", level.clamp(&1, &3)).into(), true),
        BlockKind::Bullet | BlockKind::Ordered => ("List".into(), false),
        BlockKind::Quote => ("Quote".into(), false),
        _ => return None,
    };
    (!read_only && (always || caret_here)).then_some(word)
}

#[cfg(test)]
thread_local! {
    /// The colour each block's text was last drawn in.
    pub(crate) static DRAWN_IN: std::cell::RefCell<std::collections::HashMap<BlockId, gpui::Hsla>> = Default::default();
    /// The quiet word each block was last drawn with, and its size.
    pub(crate) static HINT_IN: std::cell::RefCell<std::collections::HashMap<BlockId, Option<(String, f32, gpui::Hsla)>>> = Default::default();
}

/// A block's `TextSpec` as drawn: compact in a reply, in its own colour
/// if it has one.
fn block_spec(kind: &BlockKind, look: &Look) -> text::TextSpec {
    let spec = spec_for(kind);
    let mut spec = if look.compact { spec.compact() } else { spec };
    if let Some(c) = look.text {
        spec.color = c();
    }
    spec
}

/// `TextSpec` for a given block kind.
fn spec_for(kind: &BlockKind) -> text::TextSpec {
    match kind {
        BlockKind::Heading { level } => text::TextSpec::heading(*level, color::page_text()),
        BlockKind::Code { .. } => text::TextSpec::mono(color::page_text()),
        _ => text::TextSpec::body(color::page_text()),
    }
}

/// The part of block `index` the selection covers, if any: from the start
/// offset in the first block (else 0) to the end offset in the last block
/// (else past the end, which `rects_for` clips, painting the block break).
/// Blocks between the two ends are covered whole.
fn sel_range_in_block(index: usize, span: Option<SelSpan>) -> Option<std::ops::Range<usize>> {
    let (si, so, ei, eo) = span?;
    if index < si || index > ei {
        return None;
    }
    let a = if index == si { so } else { 0 };
    let b = if index == ei { eo } else { usize::MAX };
    Some(a..b)
}

#[cfg(test)]
mod tests {
    use super::{Look, sel_range_in_block, shows_caret};

    #[test]
    fn no_caret_is_drawn_without_the_keys() {
        let focused = Look { focused: true, ..Look::default() };
        assert!(shows_caret(Some(3), &focused));
        assert!(!shows_caret(Some(3), &Look { focused: false, ..focused }), "the AI composer has the keys");
        assert!(!shows_caret(None, &focused));
        assert!(!shows_caret(Some(3), &Look { read_only: true, ..focused }), "a reply has no caret");
    }

    #[test]
    fn selection_covers_ends_and_blocks_between() {
        // From block 1 offset 3 to block 3 offset 2.
        let span = Some((1, 3, 3, 2));
        assert_eq!(sel_range_in_block(0, span), None);
        assert_eq!(sel_range_in_block(1, span), Some(3..usize::MAX));
        assert_eq!(sel_range_in_block(2, span), Some(0..usize::MAX));
        assert_eq!(sel_range_in_block(3, span), Some(0..2));
        assert_eq!(sel_range_in_block(4, span), None);
        // Within one block.
        assert_eq!(sel_range_in_block(2, Some((2, 1, 2, 4))), Some(1..4));
        assert_eq!(sel_range_in_block(2, None), None);
    }
}
