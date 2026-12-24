//! Agent panel: a chat column between the editor and the right column, on
//! its own surface (`color::agent_surface()`), with the note plane's edge
//! and a resizable left edge. The transcript on top, a composer card at
//! the bottom (mic, the message field, send).
//!
//! Your messages are bubbles on the right; replies are full width,
//! rendered as Markdown by read-only editors (`Workspace::reply_views`),
//! with a copy button under them; system lines are small and muted.
//!
//! Also the pure parts of the agent wiring: reading `claude -p
//! --output-format stream-json` lines, and trimming a chat's earlier turns
//! into a prompt section or an Ollama history.

use crate::app::Workspace;
use crate::design::tooltip::Tipped;
use crate::design::{Pointer, color, icon, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// The panel's width when nothing is saved (and on double-clicking its
/// edge), and its limits.
pub const AGENT_W: f32 = 320.;
pub const AGENT_MIN_W: f32 = 280.;
pub const AGENT_MAX_W: f32 = 640.;
/// The editor never gets narrower than this because of the panel.
pub const EDITOR_MIN_W: f32 = 360.;
/// Within this of the bottom counts as at the bottom (a streaming reply
/// The AI column's hairlines, in the title row and below it alike: the
/// note's edge on its left, always; the right panel's on its right, when
/// that's open.
pub(crate) fn lines(right_open: bool) -> (bool, bool) {
    (true, right_open)
}

/// `d` with the AI column's hairlines (`lines`).
pub(crate) fn column_lines<E: Styled + FluentBuilder>(d: E, right_open: bool) -> E {
    let (left, right) = lines(right_open);
    d.when(left, |d| d.border_l_1()).when(right, |d| d.border_r_1()).border_color(color::panel_hairline())
}

/// keeps it there).
pub const BOTTOM_SLOP: f32 = 24.;

#[derive(Clone, Debug)]
pub enum Line {
    User(String),
    Assistant(String),
    System(String),
    /// A system line that's an error (shown with an alert icon).
    Error(String),
}

/// A chat to copy: what was asked and answered, in Markdown. The steps
/// and the app's own lines stay out.
pub(crate) fn chat_markdown(lines: &[Line]) -> String {
    let said = lines.iter().filter_map(|l| match l {
        Line::User(t) => Some(("You", t.trim())),
        Line::Assistant(t) => Some(("Assistant", t.trim())),
        Line::System(_) | Line::Error(_) => None,
    });
    said.filter(|(_, t)| !t.is_empty()).map(|(who, t)| format!("**{who}:**\n\n{t}")).collect::<Vec<_>>().join("\n\n")
}

pub fn render(ws: &Workspace, width: f32, window: &Window, cx: &mut Context<Workspace>) -> impl IntoElement {
    let scroll = ws.agent_scroll.clone();
    // The one chat's lines (`Chat`), as this window draws them.
    let (log, error_details, changed_turns) = {
        let c = ws.chat.read(cx);
        (c.agent_log.clone(), c.error_details.clone(), c.changed_turns.clone())
    };
    // Each changed-notes line's turn: whether anything of it is left to undo.
    let turn_left: std::collections::HashMap<u64, bool> = {
        let lib = ws.lib(cx);
        let j = crate::ai_journal::journal();
        changed_turns.values().map(|&t| (t, !j.turn_to_undo(t, lib).is_empty())).collect()
    };
    let is_empty = log.is_empty();
    let last_reply = log.iter().rposition(|l| matches!(l, Line::Assistant(_)));
    // Until the turn is over: the working mark at the end (`ai_mark`).
    let working = crate::ai_mark::working(ws.chat.read(cx));
    // Followed, and at its end when last laid out: at its end in this frame
    // too, whatever took room from it with no text coming to scroll it (the
    // message field growing, a line above it, a lower window). So the mark
    // stays under the text, in view. Moved off the end (the bar's thumb,
    // which tells nobody), it's left where it was put.
    if working.is_some() && ws.agent_follow && at_bottom(&scroll) {
        scroll.scroll_to_bottom();
    }
    // Tool lines, as their steps (`live_steps`).
    let blocks: std::collections::HashMap<usize, crate::live_steps::Block> = step_blocks(ws, &log, cx).into_iter().map(|b| (b.start, b)).collect();
    // Each edit step's journal entry: undone (true), or can be (false).
    let undo_state: std::collections::HashMap<u64, bool> = {
        let ids: Vec<u64> = blocks.values().flat_map(|b| b.items.iter()).flat_map(|it| match it {
            crate::live_steps::Item::Step(s) => vec![s.journal],
            crate::live_steps::Item::Group { steps, .. } | crate::live_steps::Item::Fold { steps, .. } => steps.iter().map(|s| s.journal).collect(),
        }).flatten().collect();
        let lib = ws.lib(cx);
        let j = crate::ai_journal::journal();
        j.entries.iter().filter(|e| ids.contains(&e.id) && e.can_undo()).map(|e| (e.id, e.is_undone(lib))).collect()
    };
    // The last turn (your last message and all after it) is at least the
    // room high: sent, the message is at the room's top, and the answer
    // grows down under it with nothing scrolling until it fills the room.
    let last_sent = log.iter().rposition(|l| matches!(l, Line::User(_)));
    // Where it starts in `transcript`, and the gap above it.
    let mut turn_at: Option<(usize, f32)> = None;
    let mut skip_to = 0;
    let mut transcript: Vec<AnyElement> = Vec::new();
    // The line at the cut: before the first line at or past it (after a
    // steps block it falls in), or at the end.
    let mut cut = ws.chat.read(cx).cut_line();
    for (i, l) in log.iter().enumerate() {
        if let Some((_, words)) = cut.filter(|&(at, _)| i >= at) {
            transcript.push(cut_line_view(words));
            cut = None;
        }
        if i < skip_to {
            continue;
        }
        if working.is_some() && i + 1 == log.len() && matches!(l, Line::Assistant(t) if t.is_empty()) {
            continue;
        }
        if let Some(b) = blocks.get(&i) {
            skip_to = b.end + 1;
            if let Some(el) = steps_block(ws, b, &undo_state, cx) {
                transcript.push(div().pt(px(8.)).child(el).into_any_element());
            }
            continue;
        }
        // 16pt between turns (before each message of yours), 8pt within.
        let mut gap = if i == 0 { 0. } else if matches!(l, Line::User(_)) { 16. } else { 8. };
        if Some(i) == last_sent {
            turn_at = Some((transcript.len(), gap));
            gap = 0.;
        }
        let row = match l {
            Line::User(t) => user_bubble(ws, i, t, cx),
            Line::Assistant(t) => reply(ws, i, t, Some(i) == last_reply, cx),
            Line::System(t) => match changed_turns.get(&i).copied() {
                None => system_line(t, false),
                Some(turn) => changed_line(t, i, turn, turn_left.get(&turn).copied().unwrap_or(false), cx),
            },
            Line::Error(t) => match error_details.get(&i).cloned() {
                None => system_line(t, true),
                Some(details) => div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(system_line(t, true))
                    .child(
                        div()
                            .id(("error-details", i))
                            .pl(px(20.))
                            .text_size(px(crate::design::shape::ui_small()))
                            .text_color(color::link())
                            .cursor_pointer()
                            .child("Copy Details")
                            .map(|d| crate::agent_click::control(d, cx))
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(details.clone()))),
                    )
                    .into_any_element(),
            },
        };
        transcript.push(div().pt(px(gap)).child(row).into_any_element());
    }
    if let Some((_, words)) = cut {
        transcript.push(cut_line_view(words));
    }
    if let Some(a) = &working {
        let words = ws.chat.read(cx).state_words();
        let mark = crate::ai_mark::placeholder(a, &words, cx);
        let live = blocks.values().find_map(|b| b.live.map(|n| (b, n)));
        let el = match live {
            Some((b, n)) => live_line(mark, b, n, cx),
            None => mark,
        };
        transcript.push(div().pt(px(8.)).child(el).into_any_element());
    }
    let empty = is_empty.then(|| empty_state(ws, cx));
    // What's above the last turn ends with the gap between turns; with no
    // message of yours, all of it as it was.
    let (above_pb, turn) = match turn_at {
        Some((at, gap)) => (gap, Some(transcript.split_off(at))),
        None => (12., None),
    };
    let at_bottom = at_bottom(&scroll);
    let dragging = ws.agent_drag.is_some();
    let drop_shown = crate::tree_drag::ai_drop_shown(ws, cx);
    crate::agent_click::watch(crate::tree_drag::track(div().id("agent-panel-root"), cx), cx)
        .relative()
        .w(px(width))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .bg(color::agent_surface())
        // Its left edge shades over the note, as the note's does over the
        // sidebar.
        .shadow(shadow::plane())
        // Its hairlines, the same as its strip's in the title row, so each
        // runs the window's full height.
        .map(|d| column_lines(d, ws.subtree_open))
        .debug_selector(|| "agent-panel".into())
        // Its header is in the title row above it (`app::title_bar`).
        .pt(px(8.))
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                // Before the transcript, so the offset it sets is the one
                // the transcript is laid out with this frame. A glide up
                // stops following the reply, as the transcript's own
                // scroll does.
                .child(ws.agent_pace.element({
                    let me = cx.entity().downgrade();
                    move |dy, _, cx| {
                        if dy > 0. {
                            let _ = me.update(cx, |ws, cx| {
                                if ws.agent_follow {
                                    ws.agent_follow = false;
                                    cx.notify();
                                }
                            });
                        }
                    }
                }))
                .child(
                    // Up and down only: a wide table or code block in a
                    // reply takes the sideways part of a swipe.
                    crate::design::scroll::vertical(div().id("agent-scroll").debug_selector(|| "agent-scroll".into()))
                        .size_full()
                        // A click into the iPhone's chat while it runs
                        // keeps it shown after (`ai_relay`).
                        .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, _, cx| {
                            ws.chat.update(cx, |c, _| {
                                if c.phone_turn {
                                    c.phone_chat_kept = true;
                                }
                            });
                        }))
                        .track_scroll(&scroll)
                        // Scrolling up to read stops a streaming reply from
                        // pulling the view down; any scroll updates "↓".
                        .on_scroll(cx.listener(|ws, ev: &ScrollEvent, _, cx| {
                            if f32::from(ev.delta.pixel_delta(px(20.)).y) > 0. {
                                ws.agent_follow = false;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .px(px(12.))
                                .pb(px(above_pb))
                                .children(empty)
                                .children(transcript),
                        )
                        // The room's own height at least (a share of the
                        // scroll area's, laid out in the same frame: no
                        // height is measured or kept).
                        .children(turn.map(|turn| div().debug_selector(|| "agent-last-turn".into()).min_h_full().flex().flex_col().px(px(12.)).pb(px(12.)).children(turn))),
                )
                .child(crate::design::scroll::bar("agent-bar", scroll.clone()))
                .when(!at_bottom, |d| d.child(to_bottom_button(cx))),
        )
        .children(crate::ai_activity::render(ws, cx))
        // Files dropped anywhere on the panel are handed to the AI; a
        // note's tab, a chip as Ask About This Note makes (`tree_drag`
        // takes a sidebar row).
        .on_drop(cx.listener(|ws, paths: &ExternalPaths, _, cx| {
            ws.files_over_ai = false;
            ws.hand_over(paths.paths().to_vec(), cx)
        }))
        .on_drop(cx.listener(|ws, d: &crate::app::TabDrag, window, cx| {
            let id = d.id;
            ws.tab_drop = None;
            cx.defer_in(window, move |ws, window, cx| ws.ask_about(id, window, cx));
        }))
        .on_drag_move(cx.listener(|ws, ev: &DragMoveEvent<ExternalPaths>, _, cx| {
            let over = ev.bounds.contains(&ev.event.position);
            if over != ws.files_over_ai {
                ws.files_over_ai = over;
                cx.notify();
            }
        }))

        .children(crate::ai_panel_header::menus(ws, cx))
        .children(crate::ai_ask::card(cx))
        .children(crate::quiz::strip(ws, cx))
        .child(composer(ws, window, cx))
        .child(resize_handle(dragging, ws.divider_hover == Some("agent-resize"), cx))
        .when(dragging, |d| d.child(drag_listeners(cx)))
        // Where it's measured for a dragged row, and (last, over all) the
        // wash while a drop here would take something.
        .child(crate::tree_drag::measure(&ws.drop_zones.ai))
        .when(drop_shown, |d| {
            d.child(
                div()
                    .debug_selector(|| "agent-drop-mark".into())
                    .absolute()
                    .inset(px(6.))
                    .rounded(px(12.))
                    .bg(color::sidebar_drop_slot())
                    .border_1()
                    .border_color(crate::design::alpha(color::primary(), 0.5)),
            )
        })
}

/// Whether the transcript is scrolled to its end (within `BOTTOM_SLOP`).
/// Whether a window keeps following the chat's end when new text comes:
/// only scrolling up stops it (`on_scroll`). Being at the end turns it on
/// again, but not being there doesn't turn it off: in a window behind
/// others, drawn less often, text can arrive before the last piece was
/// laid out, and the end looks "not reached" for a moment.
pub fn follow_after_change(following: bool, at_bottom: bool) -> bool {
    following || at_bottom
}

pub fn at_bottom(scroll: &ScrollHandle) -> bool {
    let max = f32::from(scroll.max_offset().y);
    let off = -f32::from(scroll.offset().y);
    max - off <= BOTTOM_SLOP
}


/// The empty panel: the helper and its state ("Claude Code · ready"),
/// what to install while it's missing, and starter prompts while the
/// composer is empty. Nothing of yours in it.
fn empty_state(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    use crate::design::shape;
    use crate::helper_check::{shown, state_line, visible_chips};
    let provider = ws.chat.read(cx).provider;
    let mut line = state_line(provider, &shown(&ws.helper, provider));
    if provider == crate::app::Provider::Local {
        line.provider = crate::local_ai::program_name(&ws.ai_header.local_host).unwrap_or(crate::local_ai::ANY_NAME);
    }
    // No assistant chosen yet: the list, and nothing else to do first.
    if provider == crate::app::Provider::Nobody {
        return div()
            .id("agent-empty")
            .debug_selector(|| "agent-empty".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(4.))
            .child(div().debug_selector(|| "agent-choose".into()).text_size(px(shape::ui_small())).text_color(color::foreground()).child(crate::assistants::CHOOSE))
            .child(crate::assistants::list("choose", provider, ws.assistants_found, cx, |ws, p, window, cx| ws.set_provider(p, None, window, cx)))
            .into_any_element();
    }
    let signed_out = shown(&ws.helper, provider) == crate::helper_check::Helper::ClaudeSignedOut;
    // Signed out, no starter prompts: they couldn't be sent, and they'd
    // read as more of the assistants offered below the help.
    let chips = if signed_out { Vec::new() } else { visible_chips(ws.current.is_some(), &ws.agent_text(cx)) };
    let state = line
        .state_part()
        // A missing helper: something to do (warning), not an error.
        .map(|st| div().text_color(if line.missing { color::warning_foreground() } else { color::muted_foreground() }).child(st));
    let check_again = line.missing.then(|| {
        div()
            .id("agent-check-again")
            .debug_selector(|| "agent-check-again".into())
            .text_color(color::link())
            .cursor_control()
            .hover(|d| d.underline())
            .child("Check Again")
            .on_click(cx.listener(|ws, _, _, cx| ws.check_helper(cx)))
    });
    div()
        .id("agent-empty")
        .debug_selector(|| "agent-empty".into())
        .flex()
        .flex_col()
        .gap(px(8.))
        .py(px(4.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .text_size(px(shape::ui_small()))
                .child(div().text_color(color::foreground()).child(line.provider))
                .children(state)
                .children(check_again),
        )
        .children(line.help.as_deref().map(help_text))
        .children(signed_out.then(|| signed_out_others(ws, cx)))
        .when(!chips.is_empty(), |d| {
            d.child(div().flex().flex_col().gap(px(4.)).pt(px(4.)).children(chips.into_iter().enumerate().map(|(i, chip)| {
                div()
                    .id(("agent-chip", i))
                    .debug_selector(move || format!("agent-chip-{i}"))
                    .w_full()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(shape::radius()))
                    .border_1()
                    .border_color(color::panel_hairline())
                    .text_size(px(shape::ui_small()))
                    .text_color(color::foreground())
                    .cursor_control()
                    .hover(|d| d.bg(color::sidebar_hover()))
                    .child(chip.label)
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        fill_composer(&ws.agent_field, chip.fill, window, cx);
                        cx.notify();
                    }))
            })))
        })
        .into_any_element()
}

/// What to do about a missing helper: muted, its link underlined and
/// opening in the browser.
/// Claude Code isn't signed in: the other assistants that are set up, as
/// choices; with none, a line to Settings › AI.
fn signed_out_others(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    use crate::assistants::{OTHERS_IN_SETTINGS, OTHERS_READY, key, others_ready};
    use crate::design::shape;
    #[cfg(feature = "openrouter")]
    let has_key = crate::openrouter::key().is_some();
    #[cfg(not(feature = "openrouter"))]
    let has_key = false;
    let small = || div().text_size(px(shape::ui_small())).line_height(px(16.)).text_color(color::muted_foreground());
    let others = others_ready(ws.assistants_found, has_key);
    if others.is_empty() {
        return small().debug_selector(|| "signed-out-settings".into()).child(OTHERS_IN_SETTINGS).into_any_element();
    }
    div()
        .debug_selector(|| "signed-out-others".into())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(small().child(OTHERS_READY))
        .children(others.into_iter().map(|row| {
            let p = row.provider;
            let id = format!("signed-out-{}", key(p));
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(shape::radius()))
                .border_1()
                .border_color(color::panel_hairline())
                .cursor_control()
                .hover(|d| d.bg(color::sidebar_hover()))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(shape::ui_small())).text_color(color::foreground()).child(row.name))
                .child(small().child(row.goes))
                .on_click(cx.listener(move |ws, _, window, cx| ws.set_provider(p, None, window, cx)))
        }))
        .into_any_element()
}

fn help_text(text: &str) -> AnyElement {
    let (before, link, _) = split_link(text);
    let base = div().text_size(px(crate::design::shape::ui_small())).line_height(px(16.)).text_color(color::muted_foreground());
    match link {
        None => base.child(text.to_string()).into_any_element(),
        Some(url) => {
            let range = before.len()..before.len() + url.len();
            let open = url.to_string();
            let styled = StyledText::new(text.to_string()).with_highlights([(
                range.clone(),
                HighlightStyle {
                    color: Some(color::link()),
                    underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color::link()), wavy: false }),
                    ..Default::default()
                },
            )]);
            base.child(InteractiveText::new("agent-help-link", styled).on_click(vec![range], move |_, _, cx| {
                crate::agent_click::link_opened();
                cx.open_url(&open)
            }))
                .into_any_element()
        }
    }
}

/// A starter prompt into the composer, the caret at its end and the keys
/// there. Nothing is sent.
pub fn fill_composer(field: &Entity<crate::design::text_field::TextField>, text: &str, window: &mut Window, cx: &mut App) {
    field.update(cx, |f, cx| f.set_text(text, cx));
    let focus = field.focus_handle(cx);
    window.focus(&focus, cx);
}

/// Your message: a bubble on the right, at most 85% of the width, drawn
/// by a read-only editor so it can be selected; under it, on hover, the
/// copy button a reply has.
fn user_bubble(ws: &Workspace, i: usize, text: &str, cx: &mut Context<Workspace>) -> AnyElement {
    let group = SharedString::from(format!("agent-message-{i}"));
    let body = match ws.reply_views.get(&i) {
        Some(v) => div().debug_selector(move || format!("agent-message-{i}")).child(v.editor.clone()).into_any_element(),
        None => div().child(text.to_string()).into_any_element(),
    };
    let copied = ws.copied_reply == Some(i);
    div()
        .group(group.clone())
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .child(
            div()
                .max_w(relative(0.85))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(12.))
                .bg(color::muted())
                .text_size(px(crate::editor::text::COMPACT_SIZE))
                .line_height(px(crate::editor::text::COMPACT_LINE))
                .text_color(color::foreground())
                .child(body),
        )
        .child(div().flex().pt(px(2.)).debug_selector(move || format!("agent-copy-message-{i}")).child(copy_button(("agent-copy-message", i), group, copied, false, cx).on_click(cx.listener(move |ws, _, _, cx| ws.copy_reply(i, cx)))))
        .into_any_element()
}

/// The copy button under a reply or a message: on hover (always under
/// the latest reply), a check for a moment after copying.
fn copy_button(id: impl Into<ElementId>, group: SharedString, copied: bool, always: bool, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let button = crate::design::button::icon_inline(id, if copied { "check" } else { "copy" }, color::muted_foreground(), color::sidebar_hover())
        .when(!always && !copied, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
        .tip("Copy", None);
    crate::agent_click::control(button, cx)
}

/// A reply: full width on the surface, as Markdown (its read-only
/// editor), then a row with the copy button once it's finished: shown on
/// hover, and always under the latest reply.
fn reply(ws: &Workspace, i: usize, text: &str, latest: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let chat = ws.chat.read(cx);
    let streaming = chat.agent_streaming && latest;
    let group = SharedString::from(format!("agent-reply-{i}"));
    let label = chat
        .line_providers
        .get(&i)
        .filter(|p| **p != chat.provider)
        .map(|p| crate::app::provider_label(*p));
    // OpenRouter's: the model and what the answer cost, under it.
    #[cfg(feature = "openrouter")]
    let cost = chat.line_costs.get(&i).cloned();
    #[cfg(not(feature = "openrouter"))]
    let cost: Option<String> = None;
    let body = match ws.reply_views.get(&i) {
        Some(v) => div().debug_selector(move || format!("agent-reply-{i}")).child(v.editor.clone()).into_any_element(),
        None => div()
            .text_size(px(crate::editor::text::COMPACT_SIZE))
            .line_height(px(crate::editor::text::COMPACT_LINE))
            .text_color(color::muted_foreground())
            .child(if text.is_empty() { "\u{2026}".to_string() } else { text.to_string() })
            .into_any_element(),
    };
    let copied = ws.copied_reply == Some(i);
    div()
        .group(group.clone())
        .w_full()
        .flex()
        .flex_col()
        .children(label.map(|l| {
            div()
                .text_size(px(crate::design::shape::ui_caption()))
                .line_height(px(16.))
                .text_color(color::muted_foreground())
                .child(l)
        }))
        .child(body)
        .children(cost.map(|c| {
            div()
                .debug_selector(move || format!("agent-cost-{i}"))
                .text_size(px(crate::design::shape::ui_caption()))
                .line_height(px(16.))
                .text_color(color::muted_foreground())
                .child(c)
        }))
        .when(!streaming && !text.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .pt(px(2.))
                    .child(copy_button(("agent-copy", i), group.clone(), copied, latest, cx).on_click(cx.listener(move |ws, _, _, cx| ws.copy_reply(i, cx)))),
            )
        })
        .into_any_element()
}

/// A system line: 12pt, muted; an error has an alert icon.
/// A run of tool steps: folded into one line (a click opens it, a click
/// on it closes it), its steps under it, then the edits; each finished
/// step with its tick, repeats grouped, an edit with the journal's Undo.
/// The one-line look's live line: the rings and what runs now, then the
/// count of steps so far; a click opens the finished ones, above it.
fn live_line(mark: AnyElement, b: &crate::live_steps::Block, n: usize, cx: &mut Context<Workspace>) -> AnyElement {
    let start = b.start;
    let more = b.folded.is_some();
    let count = crate::live_steps::count_words(n);
    div()
        .id("agent-steps-live")
        .debug_selector(|| "agent-steps-live".into())
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().min_w_0().flex_shrink(1.).child(mark))
        .child(
            div()
                .id(("agent-steps-count", start))
                .debug_selector(|| "agent-steps-count".into())
                .flex_none()
                .text_size(px(crate::design::shape::ui_small()))
                .text_color(color::muted_foreground())
                .when(more, |d| {
                    d.role(gpui::Role::Button)
                        .aria_label(crate::live_steps::spoken_fold(&count, b.open))
                        .aria_expanded(b.open)
                        .cursor_control()
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.chat.update(cx, |c, cx| {
                                c.toggle_steps(start);
                                cx.notify();
                            });
                        }))
                })
                .when(!more, |d| d.aria_label(count.clone()))
                .child(crate::live_steps::count_line(n, more, b.open)),
        )
        .into_any_element()
}

fn steps_block(
    ws: &Workspace,
    b: &crate::live_steps::Block,
    undo_state: &std::collections::HashMap<u64, bool>,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    use crate::live_steps::{Item, Shown};
    let small = crate::design::shape::ui_small();
    let step = |s: &Shown, cx: &mut Context<Workspace>| -> AnyElement {
        let at = s.at;
        let undo = s.journal.and_then(|id| {
            let undone = *undo_state.get(&id)?;
            Some(if undone {
                div().debug_selector(move || format!("agent-step-undone-{at}")).child("Undone").into_any_element()
            } else {
                div()
                    .id(("agent-step-undo", at))
                    .debug_selector(move || format!("agent-step-undo-{at}"))
                    .px(px(6.))
                    .rounded(px(crate::design::shape::radius()))
                    .cursor_control()
                    .text_color(color::foreground())
                    .hover(|d| d.bg(color::muted()))
                    .child("Undo")
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.undo_ai_entry(id, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
        });
        div()
            .id(("agent-step", at))
            .debug_selector(move || format!("agent-step-{at}"))
            .aria_label(crate::live_steps::spoken_step(s))
            .flex()
            .items_center()
            .gap(px(6.))
            // The cross in the theme's warning red; the words stay muted.
            .child(div().when(s.failed || s.missed, |d| d.text_color(crate::live_steps::cross_color())).child(crate::live_steps::mark(s)))
            .child(div().flex_1().min_w_0().truncate().child(s.words.clone()))
            .children(undo)
            // A page's whole address, or a web search's whole text; or why
            // a step didn't work.
            .when_some(crate::live_steps::hover(s), |d, t| d.tip_wrapped(t))
            .into_any_element()
    };
    let mut rows: Vec<AnyElement> = Vec::new();
    // In the one-line look the running block's line is the live line.
    if let Some(words) = b.folded.as_ref().filter(|_| b.live.is_none()) {
        let start = b.start;
        rows.push(
            div()
                .id(("agent-steps-fold", start))
                .debug_selector(move || format!("agent-steps-fold-{start}"))
                .aria_label(crate::live_steps::spoken_closed(b).unwrap_or_default())
                // One step alone is its own words: nothing to open.
                .when(b.lone, |d| d.child(words.clone()))
                .when(!b.lone, |d| {
                    d.role(gpui::Role::Button)
                        .cursor_control()
                        .child(format!("{words} {}", if b.open { "\u{25BE}" } else { "\u{25B8}" }))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.chat.update(cx, |c, cx| {
                                c.toggle_steps(start);
                                cx.notify();
                            });
                        }))
                })
                .into_any_element(),
        );
    }
    for item in b.inside.iter().chain(&b.items) {
        match item {
            Item::Step(s) => rows.push(step(s, cx)),
            Item::Group { words, steps } => {
                let first = steps.first().map_or(0, |s| s.at);
                let inner: Vec<AnyElement> = steps.iter().map(|s| step(s, cx)).collect();
                rows.push(
                    div()
                        .id(("agent-steps-group", first))
                        .debug_selector(move || format!("agent-steps-group-{first}"))
                        .aria_label(crate::live_steps::spoken_group(words, steps.len()))
                        .flex()
                        .flex_col()
                        .child(words.clone())
                        .child(div().pl(px(16.)).flex().flex_col().children(inner))
                        .into_any_element(),
                );
            }
            Item::Fold { first, words, steps, open } => {
                let (first, open) = (*first, *open);
                let journal: Vec<u64> = steps.iter().filter_map(|s| s.journal).collect();
                let FoldNow { state, left, all_undone } = fold_now(steps, ws.lib(cx));
                let focus = ws.edit_fold_focus.borrow_mut().entry(first).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
                let all = left.then(|| {
                    div()
                        .id(("agent-edits-undo-all", first))
                        .debug_selector(move || format!("agent-edits-undo-all-{first}"))
                        .role(gpui::Role::Button)
                        .px(px(6.))
                        .rounded(px(crate::design::shape::radius()))
                        .cursor_control()
                        .text_color(color::foreground())
                        .hover(|d| d.bg(color::muted()))
                        .child("Undo All")
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            cx.stop_propagation();
                            // Its edits left to undo at the click, newest
                            // first (one undone by its own Undo is
                            // passed over); undone after this event.
                            let ids: Vec<u64> = left_newest_first(&journal, ws.lib(cx));
                            cx.defer_in(window, move |ws, _, cx| {
                                ws.undo_ai_entries(&ids, cx);
                                cx.notify();
                            });
                        }))
                        .into_any_element()
                });
                let toggle = move |ws: &mut Workspace, cx: &mut Context<Workspace>| {
                    ws.chat.update(cx, |c, cx| {
                        c.toggle_edits(first);
                        cx.notify();
                    });
                };
                let head = div()
                    .id(("agent-edits-fold", first))
                    .debug_selector(move || format!("agent-edits-fold-{first}"))
                    .track_focus(&focus)
                    .role(gpui::Role::Button)
                    .aria_label(crate::live_steps::spoken_edit_fold(words, &state, open))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_control()
                    .child(div().flex_1().min_w_0().truncate().child(format!("{words}{state} {}", if open { "\u{25BE}" } else { "\u{25B8}" })))
                    .children(all.or_else(|| all_undone.then(|| div().debug_selector(move || format!("agent-edits-undone-{first}")).child("Undone").into_any_element())))
                    .on_click(cx.listener(move |ws, _, _, cx| toggle(ws, cx)))
                    .on_key_down(cx.listener(move |ws, ev: &gpui::KeyDownEvent, _, cx| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") && !ev.keystroke.modifiers.modified() {
                            cx.stop_propagation();
                            toggle(ws, cx);
                        }
                    }));
                let inner: Vec<AnyElement> = if open { steps.iter().map(|s| step(s, cx)).collect() } else { Vec::new() };
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .child(head)
                        .when(open, |d| d.child(div().pl(px(16.)).flex().flex_col().children(inner)))
                        .into_any_element(),
                );
            }
        }
    }
    if rows.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pl(px(4.))
            .text_size(px(small))
            .text_color(color::muted_foreground())
            .children(rows)
            .into_any_element(),
    )
}

/// The tool lines of `log` as the panel draws them: `live_steps::view`,
/// then repeated edits to one note folded (`fold_edits`), the note being
/// that of each journal entry that touched exactly one.
pub(crate) fn step_blocks(ws: &Workspace, log: &[Line], cx: &App) -> Vec<crate::live_steps::Block> {
    let c = ws.chat.read(cx);
    let mut blocks = crate::live_steps::view(log, c.agent_streaming, &c.steps, &c.opened_steps, crate::live_steps::look());
    let notes: std::collections::HashMap<u64, learning_skills_core::DocId> = crate::ai_journal::journal()
        .entries
        .iter()
        .filter_map(|e| match &e.notes[..] {
            [t] => Some((e.id, t.id)),
            _ => None,
        })
        .collect();
    crate::live_steps::fold_edits(&mut blocks, |id| notes.get(&id).copied(), &c.opened_edits);
    blocks
}

/// A fold of edits now, by the journal: the words after its own (" · 2
/// undone"), whether Undo All has anything to undo, whether all of it is
/// undone.
pub(crate) struct FoldNow {
    pub state: String,
    pub left: bool,
    pub all_undone: bool,
}

pub(crate) fn fold_now(steps: &[crate::live_steps::Shown], lib: &learning_skills_core::Library) -> FoldNow {
    let j = crate::ai_journal::journal();
    let entries: Vec<&crate::ai_journal::Entry> = steps.iter().filter_map(|s| s.journal).filter_map(|id| j.entries.iter().find(|e| e.id == id && e.can_undo())).collect();
    let undone = entries.iter().filter(|e| e.is_undone(lib)).count();
    let partly = entries.iter().filter(|e| e.is_undone(lib) && e.outcome.is_some()).count();
    let ids: Vec<u64> = entries.iter().map(|e| e.id).collect();
    drop(j);
    FoldNow { state: crate::live_steps::fold_state(steps.len(), undone, partly), left: !left_newest_first(&ids, lib).is_empty(), all_undone: !ids.is_empty() && undone == ids.len() }
}

/// What Undo All would undo now, newest first: a fold's entries not yet
/// undone. One undone cleanly on its own (its row's Undo, or ⌘Z) is
/// passed over; one whose undo couldn't put everything back stops it
/// there, so the older ones stay as they are, as when Undo All itself
/// stopped there.
fn left_newest_first(ids: &[u64], lib: &learning_skills_core::Library) -> Vec<u64> {
    let j = crate::ai_journal::journal();
    let mut out = Vec::new();
    for id in ids.iter().rev() {
        let Some(e) = j.entries.iter().find(|e| e.id == *id && e.can_undo()) else { continue };
        if !e.is_undone(lib) {
            out.push(e.id);
        } else if e.outcome.is_some() {
            break;
        }
    }
    out
}

/// "Changed in this turn: …", with "Undo this turn" while any of it is
/// left to undo, then "Undone".
fn changed_line(text: &str, i: usize, turn: u64, left: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let action = if left {
        div()
            .id(("agent-undo-turn", i))
            .debug_selector(move || format!("agent-undo-turn-{i}"))
            .pl(px(20.))
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::link())
            .cursor_control()
            .hover(|d| d.underline())
            .child("Undo this turn")
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.undo_ai_turn(turn, cx);
                cx.notify();
            }))
            .into_any_element()
    } else {
        div()
            .debug_selector(move || format!("agent-undone-turn-{i}"))
            .pl(px(20.))
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::muted_foreground())
            .child("Undone")
            .into_any_element()
    };
    div().flex().flex_col().gap(px(2.)).child(system_line(text, false)).child(action).into_any_element()
}

/// The line at a chat's cut: plain text between two hairlines, so it reads
/// as a boundary and VoiceOver reads its words.
fn cut_line_view(words: &'static str) -> AnyElement {
    div()
        .id("chat-cut-line")
        .debug_selector(|| "chat-cut-line".into())
        .pt(px(16.))
        .pb(px(8.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().h(px(1.)).bg(color::panel_hairline()))
        .child(div().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(words))
        .child(div().h(px(1.)).bg(color::panel_hairline()))
        .into_any_element()
}

fn system_line(text: &str, error: bool) -> AnyElement {
    let (before, link, _) = split_link(text);
    let body = match link {
        None => div().flex_1().min_w_0().child(text.to_string()),
        // A web link in the message (where to install Claude Code or
        // Ollama) is underlined and opens in the browser; the line still
        // wraps as one text.
        Some(url) => {
            let range = before.len()..before.len() + url.len();
            let open = url.to_string();
            let styled = StyledText::new(text.to_string()).with_highlights([(
                range.clone(),
                HighlightStyle {
                    color: Some(color::link()),
                    underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color::link()), wavy: false }),
                    ..Default::default()
                },
            )]);
            div().flex_1().min_w_0().child(
                InteractiveText::new("system-line-link", styled).on_click(vec![range], move |_, _, cx| {
                    crate::agent_click::link_opened();
                    cx.open_url(&open)
                }),
            )
        }
    };
    div()
        .flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(crate::design::shape::ui_small()))
        .line_height(px(16.))
        .text_color(color::muted_foreground())
        .when(error, |d| d.child(div().pt(px(1.)).child(icon("alert-circle", 14., color::muted_foreground()))))
        .child(body)
        .into_any_element()
}

/// The first `https://` link in a message, with the text around it. A
/// full stop or comma right after the link isn't part of it.
fn split_link(text: &str) -> (&str, Option<&str>, &str) {
    let Some(start) = text.find("https://") else { return (text, None, "") };
    let end = text[start..].find(char::is_whitespace).map_or(text.len(), |i| start + i);
    let url = text[start..end].trim_end_matches(['.', ',', ')', ';', ':']);
    if url.len() <= "https://".len() {
        return (text, None, "");
    }
    let end = start + url.len();
    (&text[..start], Some(url), &text[end..])
}

/// "↓": a round button centred above the composer, while you're scrolled
/// up; scrolls to the end.
fn to_bottom_button(cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .absolute()
        .bottom(px(8.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .id("agent-to-bottom")
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(999.))
                .bg(color::popover())
                .shadow(shadow::frame())
                .cursor_control()
                .child(icon("arrow-down", 14., color::foreground()))
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.agent_follow = true;
                    ws.agent_scroll.scroll_to_bottom();
                    ws.agent_pace.stop();
                    cx.notify();
                })),
        )
        .into_any_element()
}

/// The left edge: resizes the panel, as the side panels' dividers do and
/// looking as they do (`divider::line`, `divider::HIT_W`). A double click
/// goes back to `AGENT_W`.
fn resize_handle(dragging: bool, hovered: bool, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .id("agent-resize")
        .debug_selector(|| "agent-resize".into())
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(-crate::divider::HIT_W / 2.))
        .w(px(crate::divider::HIT_W))
        .flex()
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .on_hover(cx.listener(|ws, on: &bool, _, cx| crate::divider::hover(ws, "agent-resize", *on, cx)))
        .child(crate::divider::line("agent-resize", dragging || hovered))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|ws, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if ev.click_count >= 2 {
                    ws.agent_drag = None;
                    ws.set_agent_width(AGENT_W, window, true);
                } else {
                    ws.agent_drag = Some((f32::from(ev.position.x), ws.agent_width));
                }
                cx.notify();
            }),
        )
        .into_any_element()
}

/// While the edge is dragged: follow the mouse anywhere in the window, and
/// save the width on release.
fn drag_listeners(cx: &mut Context<Workspace>) -> AnyElement {
    let ws = cx.entity();
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let e = ws.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                e.update(cx, |ws, cx| {
                    let Some((x0, w0)) = ws.agent_drag else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        ws.agent_drag = None;
                        ws.set_agent_width(ws.agent_width, window, true);
                    } else {
                        // The edge is on the left: dragging left widens.
                        ws.set_agent_width(w0 - (f32::from(ev.position.x) - x0), window, false);
                    }
                    cx.notify();
                });
            });
            let e = ws.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                    e.update(cx, |ws, cx| {
                        if ws.agent_drag.take().is_some() {
                            ws.set_agent_width(ws.agent_width, window, true);
                        }
                        cx.notify();
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

/// The composer's buttons: 28pt squares at 8pt corners.
const BUTTON: f32 = 28.;
const BUTTON_R: f32 = 8.;
const BUTTON_ICON: f32 = 16.;

/// Hold-to-dictate: mouse-down starts the recognizer, mouse-up (or the
/// pointer leaving the button) stops it. Red while active.
fn mic_button(dictating: bool, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .id("agent-mic")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(BUTTON))
        .rounded(px(BUTTON_R))
        .cursor_control()
        .when(dictating, |d| d.bg(color::destructive()))
        .when(!dictating, |d| d.hover(|d| d.bg(color::sidebar_hover())))
        .child(icon(
            "mic",
            BUTTON_ICON,
            if dictating { color::destructive_fg() } else { color::muted_foreground() },
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|ws, _, _, cx| ws.start_dictation(cx)),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, _, _, cx| ws.stop_dictation(cx)),
        )
        .on_hover(cx.listener(|ws, hovered: &bool, _, cx| {
            if !*hovered && ws.dictation.is_some() {
                ws.stop_dictation(cx);
            }
        }))
        .into_any_element()
}

/// Send: the primary colour; 40% and inert with nothing to send, while
/// a reply streams, or while the helper is missing (`blocked`: why, in
/// its tooltip).
fn send_button(enabled: bool, blocked: Option<String>, cx: &mut Context<Workspace>) -> AnyElement {
    let enabled = enabled && blocked.is_none();
    div()
        .id("agent-send")
        .debug_selector(|| "agent-send".into())
        .when_some(blocked, |d, why| d.tip_keeping_name(why, None))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(BUTTON))
        .rounded(px(BUTTON_R))
        .bg(color::signature())
        .child(icon("arrow-up", BUTTON_ICON, color::signature_foreground()))
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.cursor_control()
                .hover(|d| d.bg(color::signature_hover()))
                .on_click(cx.listener(|ws, _, window, cx| ws.send_agent_message(window, cx)))
        })
        .into_any_element()
}

/// Stop, in Send's place while a reply runs: a filled square, still until
/// the turn ends (the owner: no animation while it waits). A click is ⌘.
/// (`StopAi`).
fn stop_button(provider: crate::app::Provider, cx: &mut Context<Workspace>) -> AnyElement {
    // "Stop" and the key bound to it. What OpenRouter was already sent
    // may be billed whatever Stop does: its own sentence, alone.
    let stop: (SharedString, _) = ("Stop".into(), crate::shortcuts::key_of(&crate::app::StopAi, cx));
    #[cfg(feature = "openrouter")]
    let (tip, key) = if provider == crate::app::Provider::OpenRouter { (crate::openrouter::stop_tip(cx).into(), None) } else { stop };
    #[cfg(not(feature = "openrouter"))]
    let (tip, key) = {
        let _ = provider;
        stop
    };
    div()
        .id("agent-stop")
        .debug_selector(|| "agent-stop".into())
        .aria_label("Stop")
        .tip_keeping_name(tip, key)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(BUTTON))
        .rounded(px(BUTTON_R))
        .bg(color::signature())
        .cursor_control()
        .hover(|d| d.bg(color::signature_hover()))
        .child(div().size(px(10.)).rounded(px(2.)).bg(color::signature_foreground()))
        .on_click(cx.listener(|_, _, window, cx| window.dispatch_action(Box::new(crate::app::StopAi), cx)))
        .into_any_element()
}

/// How long Send takes to turn into Stop: what pops in (150 ms, Ink 120).
pub(crate) fn swap_fade() -> std::time::Duration {
    crate::design::motion::pop()
}

/// Send turning into Stop, or back: one fade in (`swap_fade`, the app's
/// one motion, `design::motion`), played once for turn `turn`; at once under
/// Reduce Motion or with fades off. The fade is on a wrapper, so a disabled
/// Send keeps its own dimming.
fn swapped_in(button: AnyElement, id: &'static str, turn: u64, _cx: &App) -> AnyElement {
    if crate::design::motion::reduced() {
        return button;
    }
    div()
        .flex_none()
        .child(button)
        .with_animation(
            (id, turn),
            gpui::Animation::new(swap_fade()).with_easing(crate::design::motion::ease_out),
            |b, t| b.opacity(t),
        )
        .into_any_element()
}

/// The composer: a card at the bottom with the message field (growing to 6
/// lines) over a row with the mic, the model and send. (Beside them, the
/// field had no room left in a narrow panel.)
fn composer(ws: &Workspace, window: &Window, cx: &mut Context<Workspace>) -> AnyElement {
    let field = composer_field(ws, window, cx);
    let (phone, activity) = {
        let c = ws.chat.read(cx);
        // The state shows once: at the transcript's end while that can be
        // seen, else here.
        let placeholder_seen = crate::ai_mark::working(c).is_some() && at_bottom(&ws.agent_scroll);
        (c.phone_turn, c.activity_line().filter(|_| !placeholder_seen))
    };
    if !phone && activity.is_none() {
        return field;
    }
    let line = |id: &'static str, text: String| {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .mx(px(16.))
            .mb(px(4.))
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::muted_foreground())
            .child(text)
    };
    #[cfg(test)]
    crate::ai_mark::ABOVE.with(|a| a.set(a.get() + usize::from(activity.is_some())));
    div()
        .flex_none()
        .flex()
        .flex_col()
        // A turn from the iPhone: Send waits, and says why.
        .when(phone, |d| d.child(line("phone-turn", "Answering your iPhone\u{2026}".into())))
        // What the reply is doing now.
        .children(activity.map(|a| {
            div()
                .flex()
                .items_center()
                .child(div().ml(px(16.)).mb(px(4.)).child(crate::ai_mark::mark(crate::ai_mark::SMALL, true, cx)))
                .child(line("agent-activity", a).ml(px(6.)))
        }))
        .child(field)
        .into_any_element()
}

#[cfg(test)]
thread_local! {
    /// Whether the composer was last drawn ringed.
    pub static RINGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The composer's shadow: its frame, and with the keys the focus ring
/// over it (`shadow::focus`: a 1pt ring of the accent, Ink's a glow).
pub(crate) fn composer_shadow(keys: bool) -> Vec<gpui::BoxShadow> {
    let mut s = shadow::frame();
    if keys {
        s.extend(shadow::focus());
    }
    s
}

fn composer_field(ws: &Workspace, window: &Window, cx: &mut Context<Workspace>) -> AnyElement {
    // The one focus ring while the field has the keys (text_field::ring's
    // look: the border and `shadow::focus` in the ring colour), over the box's
    // own shadow; the border is always there, clear, so nothing moves.
    let keys = crate::design::text_field::has_keys(&ws.agent_field, window, cx);
    #[cfg(test)]
    RINGED.with(|r| r.set(keys));
    let dictating = ws.dictation.is_some();
    let (streaming, provider, turn) = {
        let c = ws.chat.read(cx);
        (c.agent_streaming, c.provider, c.turns())
    };
    let can_send = !streaming && !ws.agent_text(cx).trim().is_empty();
    div()
        .debug_selector(|| "agent-composer".into())
        .flex_none()
        .mx(px(12.))
        .mb(px(12.))
        .p(px(7.))
        .border_1()
        .border_color(if keys { color::ring() } else { gpui::transparent_black() })
        .rounded(px(crate::design::shape::composer_r()))
        .bg(color::popover())
        .shadow(composer_shadow(keys))
        .flex()
        .flex_col()
        .gap(px(4.))
        .children(crate::ask_about::chips(ws, cx))
        .children(crate::file_chips::chips(ws, cx))
        .child(
            div()
                .debug_selector(|| "agent-field-box".into())
                .w_full()
                .px(px(4.))
                .py(px(4.))
                .text_color(color::foreground())
                .child(ws.agent_field.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(mic_button(dictating, cx))
                .child(crate::file_chips::add_button(BUTTON, BUTTON_R, BUTTON_ICON, cx))
                .child(div().flex_1())
                .child(crate::ai_panel_header::model_chip(ws, cx))
                .child(if streaming {
                    swapped_in(stop_button(provider, cx), "agent-stop-in", turn, cx)
                } else {
                    let send = send_button(can_send, crate::helper_check::shown(&ws.helper, provider).send_blocked(), cx);
                    // Back from Stop after a turn; before any, just there.
                    if turn > 0 { swapped_in(send, "agent-send-in", turn, cx) } else { send }
                }),
        )
        .into_any_element()
}

// ---- claude stream-json ----

/// What one line of `claude -p --output-format stream-json --verbose
/// --include-partial-messages` says, of what the panel uses.
#[derive(Debug, Clone, PartialEq)]
pub enum ClaudeEvent {
    /// The session this run is in (from the `system`/`init` line).
    Session(String),
    /// A new assistant message starts (after a tool call, say).
    MessageStart,
    /// Text streamed into the reply.
    Delta(String),
    /// A tool call starts.
    ToolUse(String),
    /// A piece of its arguments, as JSON. (A message's blocks come one
    /// after the other, so it's the last `ToolUse`'s.)
    ToolInput(String),
    /// The call is written, or a text block is.
    BlockEnd,
    /// What a finished web call found or opened (`web_pages`).
    Web(crate::web_pages::Answer),
    /// A web tool's call starts (its `ToolUse`), with its id.
    WebUse { id: String, tool: String },
    /// The run's end. `text` is the reply (or the errors, joined);
    /// `resume_failed`: the session to resume wasn't there.
    Result { text: String, is_error: bool, session: Option<String>, resume_failed: bool },
}

/// Read one stream-json line. Lines of other kinds (status, rate limits,
/// whole `assistant` messages, a subagent's stream) give nothing.
pub fn parse_stream_line(line: &str) -> Option<ClaudeEvent> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let str_of = |v: &serde_json::Value, k: &str| v.get(k).and_then(|s| s.as_str()).map(str::to_string);
    match v.get("type")?.as_str()? {
        "system" if v.get("subtype").and_then(|s| s.as_str()) == Some("init") => {
            str_of(&v, "session_id").map(ClaudeEvent::Session)
        }
        "stream_event" => {
            // A subagent's tokens aren't the reply.
            if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
                return None;
            }
            let ev = v.get("event")?;
            match ev.get("type")?.as_str()? {
                "message_start" => Some(ClaudeEvent::MessageStart),
                "content_block_start" => {
                    let b = ev.get("content_block")?;
                    let tool = str_of(b, "name").unwrap_or_default();
                    (b.get("type")?.as_str()? == "tool_use").then(|| match crate::live_steps::is_web(&tool) {
                        true => ClaudeEvent::WebUse { id: str_of(b, "id").unwrap_or_default(), tool },
                        false => ClaudeEvent::ToolUse(tool),
                    })
                }
                "content_block_delta" => {
                    let d = ev.get("delta")?;
                    match d.get("type")?.as_str()? {
                        "text_delta" => Some(ClaudeEvent::Delta(str_of(d, "text").unwrap_or_default())),
                        "input_json_delta" => Some(ClaudeEvent::ToolInput(str_of(d, "partial_json").unwrap_or_default())),
                        _ => None,
                    }
                }
                "content_block_stop" => Some(ClaudeEvent::BlockEnd),
                _ => None,
            }
        }
        "user" => crate::web_pages::answer(&v).map(ClaudeEvent::Web),
        "result" => {
            let is_error = v.get("is_error").and_then(|b| b.as_bool()).unwrap_or(false);
            let errors: Vec<String> = v
                .get("errors")
                .and_then(|e| e.as_array())
                .map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let text = str_of(&v, "result").filter(|t| !t.is_empty()).unwrap_or_else(|| errors.join("\n"));
            let resume_failed = str_of(&v, "startup_failure_reason").as_deref() == Some("resume_target_not_found")
                || errors.iter().any(|e| e.contains("No conversation found"));
            Some(ClaudeEvent::Result { text, is_error, session: str_of(&v, "session_id"), resume_failed })
        }
        _ => None,
    }
}

// ---- a chat's earlier turns ----

/// How much of a chat's earlier turns goes with a message: about this
/// many characters, the newest kept.
pub const HISTORY_BUDGET: usize = 40_000;

/// A chat's turns (your messages and replies; system lines and empty
/// replies left out), the newest kept within `budget` characters, oldest
/// first, and how many older ones were left out. A newest turn longer than
/// the budget keeps its end.
pub fn trim_turns(lines: &[Line], budget: usize) -> (Vec<(bool, String)>, usize) {
    let turns: Vec<(bool, &str)> = lines
        .iter()
        .filter_map(|l| match l {
            Line::User(t) => Some((true, t.as_str())),
            Line::Assistant(t) if !t.trim().is_empty() => Some((false, t.as_str())),
            _ => None,
        })
        .collect();
    let mut kept: Vec<(bool, String)> = Vec::new();
    let mut used = 0usize;
    for &(user, t) in turns.iter().rev() {
        let n = t.chars().count();
        if used + n > budget {
            if kept.is_empty() {
                let tail: String = t.chars().skip(n - budget).collect();
                kept.push((user, format!("\u{2026}{tail}")));
            }
            break;
        }
        used += n;
        kept.push((user, t.to_string()));
    }
    let left_out = turns.len() - kept.len();
    kept.reverse();
    (kept, left_out)
}

/// The prompt's "# Conversation so far" section for `lines` (the chat's
/// turns before the message being sent), or `None` if there are none.
pub fn conversation_section(lines: &[Line], budget: usize) -> Option<String> {
    let (turns, left_out) = trim_turns(lines, budget);
    if turns.is_empty() {
        return None;
    }
    let mut out = String::from("# Conversation so far\n\n");
    if left_out > 0 {
        out.push_str(&format!("({left_out} earlier turns left out.)\n\n"));
    }
    for (user, t) in turns {
        out.push_str(if user { "User: " } else { "Assistant: " });
        out.push_str(&t);
        out.push_str("\n\n");
    }
    Some(out)
}

/// An Ollama history for a reopened chat: `system`, then its turns as
/// user / assistant messages, trimmed as `trim_turns` does.
pub fn ollama_history(system: &str, lines: &[Line], budget: usize) -> Vec<serde_json::Value> {
    let mut out = vec![serde_json::json!({ "role": "system", "content": system })];
    for (user, t) in trim_turns(lines, budget).0 {
        out.push(serde_json::json!({ "role": if user { "user" } else { "assistant" }, "content": t }));
    }
    out
}

#[cfg(test)]
#[path = "stop_button_tests.rs"]
mod stop_button_tests;

#[cfg(test)]
#[path = "message_menu_tests.rs"]
mod message_menu_tests;

#[cfg(test)]
mod tests {

    /// The AI column's lines, the same in the title row and below it: the
    /// note's edge always, the right panel's only when it's open.
    #[test]
    fn the_ai_columns_lines_run_the_full_height() {
        assert_eq!(super::lines(false), (true, false));
        assert_eq!(super::lines(true), (true, true));
    }

    /// A window following the end keeps following when new text comes
    /// before it was laid out (the end not reached for a moment); only
    /// scrolling up stops it. One at the end starts following again.
    #[test]
    fn following_survives_text_that_isnt_laid_out_yet() {
        assert!(follow_after_change(true, false), "following, the end not laid out yet: still following");
        assert!(follow_after_change(false, true), "at the end again: following");
        assert!(!follow_after_change(false, false), "scrolled up: not following");
    }
    // By name: `super::*` would bring in gpui's `test` attribute too.
    use super::{ClaudeEvent, HISTORY_BUDGET, Line, conversation_section, fill_composer, follow_after_change, ollama_history, parse_stream_line, split_link, trim_turns};
    use crate::design::text_field::{TextField, TextFieldEvent};
    use gpui::{AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div};

    struct Composer {
        field: Entity<TextField>,
        sent: usize,
    }
    impl Render for Composer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.field.clone())
        }
    }

    #[gpui::test]
    fn a_starter_prompt_fills_the_composer_and_sends_nothing(cx: &mut TestAppContext) {
        cx.update(crate::design::text_field::init);
        let (view, cx) = cx.add_window_view(|_, cx| {
            let field = cx.new(|cx| TextField::new(cx).multi_line(6));
            cx.subscribe(&field, |c: &mut Composer, _, ev: &TextFieldEvent, _| {
                if matches!(ev, TextFieldEvent::Submit { .. }) {
                    c.sent += 1;
                }
            })
            .detach();
            Composer { field, sent: 0 }
        });
        let field = view.read_with(cx, |c, _| c.field.clone());
        let chip = crate::helper_check::chips(false).remove(0);
        view.update_in(cx, |_, window, cx| fill_composer(&field, chip.fill, window, cx));
        cx.run_until_parked();
        // The keys are in the field, the caret after "about ".
        cx.simulate_input("rust");
        assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "Find notes about rust");
        assert_eq!(view.read_with(cx, |c, _| c.sent), 0, "nothing is sent");
    }

    /// Lines from a real `claude -p "Reply with exactly: hello there"
    /// --output-format stream-json --verbose --include-partial-messages`
    /// run (cut down to the fields that matter), then a failed resume.
    const SAMPLE: &[&str] = &[
        r#"{"type":"system","subtype":"init","cwd":"/tmp/x","session_id":"c3319124-468b-46e9-ad99-69a15d77db12","tools":[],"mcp_servers":[],"model":"claude-opus-5-5"}"#,
        r#"{"type":"system","subtype":"status","status":"requesting","session_id":"c3319124-468b-46e9-ad99-69a15d77db12"}"#,
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_011","type":"message","role":"assistant","content":[]}},"session_id":"c3319124-468b-46e9-ad99-69a15d77db12","parent_tool_use_id":null}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}},"session_id":"c3319124-468b-46e9-ad99-69a15d77db12","parent_tool_use_id":null}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hello there"}},"session_id":"c3319124-468b-46e9-ad99-69a15d77db12","parent_tool_use_id":null}"#,
        r#"{"type":"assistant","message":{"id":"msg_011","type":"message","role":"assistant","content":[{"type":"text","text":"hello there"}]},"session_id":"c3319124-468b-46e9-ad99-69a15d77db12"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0},"session_id":"c3319124-468b-46e9-ad99-69a15d77db12","parent_tool_use_id":null}"#,
        r#"{"type":"stream_event","event":{"type":"message_stop"},"session_id":"c3319124-468b-46e9-ad99-69a15d77db12","parent_tool_use_id":null}"#,
        r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#,
        r#"{"duration_api_ms":1593,"stop_reason":"end_turn","session_id":"c3319124-468b-46e9-ad99-69a15d77db12","is_error":false,"num_turns":1,"subtype":"success","result":"hello there","type":"result"}"#,
    ];

    #[test]
    fn parses_a_real_run() {
        let evs: Vec<ClaudeEvent> = SAMPLE.iter().filter_map(|l| parse_stream_line(l)).collect();
        assert_eq!(
            evs,
            vec![
                ClaudeEvent::Session("c3319124-468b-46e9-ad99-69a15d77db12".into()),
                ClaudeEvent::MessageStart,
                ClaudeEvent::Delta("hello there".into()),
                // The text block's end: only a call's means something.
                ClaudeEvent::BlockEnd,
                ClaudeEvent::Result {
                    text: "hello there".into(),
                    is_error: false,
                    session: Some("c3319124-468b-46e9-ad99-69a15d77db12".into()),
                    resume_failed: false,
                },
            ]
        );
    }

    #[test]
    fn parses_a_failed_resume_and_tool_calls() {
        let failed = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,"session_id":"00000000-0000-0000-0000-000000000000","errors":["No conversation found with session ID: 00000000-0000-0000-0000-000000000000"],"startup_failure_reason":"resume_target_not_found"}"#;
        assert_eq!(
            parse_stream_line(failed),
            Some(ClaudeEvent::Result {
                text: "No conversation found with session ID: 00000000-0000-0000-0000-000000000000".into(),
                is_error: true,
                session: Some("00000000-0000-0000-0000-000000000000".into()),
                resume_failed: true,
            })
        );
        let tool = r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"mcp__learning-skills-app__search","input":{}}},"parent_tool_use_id":null}"#;
        assert_eq!(parse_stream_line(tool), Some(ClaudeEvent::ToolUse("mcp__learning-skills-app__search".into())));
        let piece = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"query\": \"wg"}},"parent_tool_use_id":null}"#;
        assert_eq!(parse_stream_line(piece), Some(ClaudeEvent::ToolInput("{\"query\": \"wg".into())));
        let end = r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1},"parent_tool_use_id":null}"#;
        assert_eq!(parse_stream_line(end), Some(ClaudeEvent::BlockEnd));
        // A subagent's text isn't the reply; junk is nothing.
        let sub = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}},"parent_tool_use_id":"t1"}"#;
        assert_eq!(parse_stream_line(sub), None);
        assert_eq!(parse_stream_line("not json"), None);
    }

    #[test]
    fn a_system_line_s_web_link_is_split_out_to_be_clickable() {
        assert_eq!(
            split_link("Install it from https://claude.com/claude-code, then send again."),
            ("Install it from ", Some("https://claude.com/claude-code"), ", then send again.")
        );
        assert_eq!(split_link("Ends with https://ollama.com."), ("Ends with ", Some("https://ollama.com"), "."));
        assert_eq!(split_link("no link here"), ("no link here", None, ""));
        // Only web links: nothing else is opened from a message.
        assert_eq!(split_link("see file:///etc/passwd"), ("see file:///etc/passwd", None, ""));
        assert_eq!(split_link("bare https:// alone"), ("bare https:// alone", None, ""));
    }

    fn chat() -> Vec<Line> {
        vec![
            Line::User("first question".into()),
            Line::System("→ search".into()),
            Line::Assistant("first answer".into()),
            Line::User("second question".into()),
            Line::Error("boom".into()),
            Line::Assistant(String::new()),
            Line::User("third".into()),
            Line::Assistant("third answer".into()),
        ]
    }

    #[test]
    fn trims_from_the_oldest() {
        let (all, out) = trim_turns(&chat(), HISTORY_BUDGET);
        assert_eq!(out, 0);
        assert_eq!(all.len(), 5, "system lines and the empty reply left out");
        // Room for the last three turns only ("second question" is 15).
        let (kept, out) = trim_turns(&chat(), 5 + 12 + 15);
        assert_eq!(out, 2);
        assert_eq!(
            kept,
            vec![(true, "second question".into()), (true, "third".into()), (false, "third answer".into())]
        );
        // A newest turn over the budget keeps its end.
        let (kept, out) = trim_turns(&[Line::User("abcdefghij".into())], 4);
        assert_eq!((kept, out), (vec![(true, "\u{2026}ghij".to_string())], 0));
    }

    #[test]
    fn conversation_section_notes_what_was_left_out() {
        assert_eq!(conversation_section(&[], HISTORY_BUDGET), None);
        let s = conversation_section(&chat(), 5 + 12).unwrap();
        assert_eq!(s, "# Conversation so far\n\n(3 earlier turns left out.)\n\nUser: third\n\nAssistant: third answer\n\n");
        let full = conversation_section(&chat(), HISTORY_BUDGET).unwrap();
        assert!(full.starts_with("# Conversation so far\n\nUser: first question\n\nAssistant: first answer\n\n"));
    }

    #[test]
    fn rebuilds_an_ollama_history_from_lines() {
        let h = ollama_history("sys", &chat(), HISTORY_BUDGET);
        let pairs: Vec<(String, String)> = h
            .iter()
            .map(|m| (m["role"].as_str().unwrap().to_string(), m["content"].as_str().unwrap().to_string()))
            .collect();
        let want = [
            ("system", "sys"),
            ("user", "first question"),
            ("assistant", "first answer"),
            ("user", "second question"),
            ("user", "third"),
            ("assistant", "third answer"),
        ];
        assert_eq!(pairs, want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
        // A new chat: the system prompt alone.
        assert_eq!(ollama_history("sys", &[], HISTORY_BUDGET).len(), 1);
    }
}
