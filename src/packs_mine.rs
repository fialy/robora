//! My packs (`docs/design/packs-in-the-apps.md` §7, mocks 10 and 11): the
//! account's own packs in the large card, from the account menu. Each
//! shows its version, when it changed, its downloads (all, and of the
//! latest version), and whether it's in search yet; then Open its page,
//! Publish an update… (from the notes it came from, when they're in this
//! library) and Unpublish…, which asks first.
//!
//! The list and Unpublish run in the background; nothing is held while
//! they do. Unpublishing never changes the notes.

use crate::account_client::AccountState;
use crate::app::Workspace;
use crate::design::{Pointer, color, dialog, icon, shape};
use crate::packs_download::show_toast;
use crate::packs_ui::backend;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_net::packs::{MyPack, PackError};

actions!(packs_mine, [CloseMyPacks]);

const CONTEXT: &str = "MyPacks";

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseMyPacks, Some(CONTEXT))]);
}

enum List {
    Loading,
    Loaded(Vec<MyPack>),
}

/// What the card says above its list, if anything.
struct Notice {
    text: String,
    retry: bool,
    sign_in: bool,
}

pub struct MyPacks {
    list: List,
    notice: Option<Notice>,
    /// Unpublish…'s question, while it asks: the pack's id and title.
    confirm: Option<(String, String)>,
    busy: bool,
    focus: FocusHandle,
}

/// 1214 → "1,214".
fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn downloads(n: u64) -> String {
    if n == 1 { "1 download".into() } else { format!("{} downloads", grouped(n)) }
}

/// The row's lines: title, badge, version and date, downloads.
fn lines(p: &MyPack) -> [String; 4] {
    let when = if p.version > 1 { format!("updated {}", learning_skills_packs::long_date(p.updated_at)) } else { format!("published {}", learning_skills_packs::long_date(p.created_at)) };
    let mut d = downloads(p.downloads);
    if p.version > 1 {
        d.push_str(&format!(" \u{b7} {} on the latest version", grouped(p.downloads_latest)));
    }
    [p.title.clone(), if p.listed { "Public" } else { "Link only" }.into(), format!("version {} \u{b7} {when}", p.version), d]
}

/// A failure, as the card says it.
fn notice_for(e: &PackError, unpublishing: bool) -> Notice {
    let n = |text: &str, retry| Notice { text: text.to_string(), retry, sign_in: false };
    match e {
        PackError::Offline => n("Can\u{2019}t reach the server. Your notes are fine; try again when you\u{2019}re online.", true),
        PackError::Busy | PackError::RetryLater if unpublishing => n("The pack server is busy. Nothing was changed. Try again in a minute.", false),
        PackError::Busy | PackError::RetryLater => n("The pack server is busy. Try again in a minute.", true),
        PackError::SignedOut => Notice { text: "Sign in again to see your packs. Your sign-in on this Mac ended.".into(), retry: false, sign_in: true },
        other => n(&crate::packs_view::message(other), !unpublishing),
    }
}

/// The token refused: forget it here, so Sign in… works.
fn signed_out(cx: &mut App) {
    if let Some(b) = backend(cx) {
        let _ = b.tokens.clear();
    }
    crate::packs_ui::set_account(AccountState::SignedOut, cx);
}

impl Workspace {
    /// My packs, from the account menu: the card, then the list.
    pub fn open_my_packs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(crate::packs_ui::account(cx), AccountState::SignedIn { .. }) {
            return;
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.packs.mine = Some(MyPacks { list: List::Loading, notice: None, confirm: None, busy: false, focus });
        self.my_packs_load(cx);
    }

    pub fn close_my_packs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.packs.mine.take().is_some() {
            self.refocus_editor(window, cx);
        }
        cx.notify();
    }

    fn my_packs_load(&mut self, cx: &mut Context<Self>) {
        let (Some(b), Some(m)) = (backend(cx), self.packs.mine.as_mut()) else { return };
        let Some(server) = b.server.clone() else { return };
        m.notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let token = crate::account_client::token(b.tokens.as_ref(), &server).ok_or(PackError::SignedOut)?;
                    b.packs.mine(&token)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if r == Err(PackError::SignedOut) {
                    signed_out(cx);
                }
                let Some(m) = ws.packs.mine.as_mut() else { return };
                match r {
                    Ok(list) => m.list = List::Loaded(list),
                    Err(e) => m.notice = Some(notice_for(&e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn my_packs_ask_unpublish(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = self.packs.mine.as_mut() else { return };
        let List::Loaded(list) = &m.list else { return };
        if let Some(p) = list.get(i) {
            m.confirm = Some((p.id.clone(), p.title.clone()));
        }
        cx.notify();
    }

    fn my_packs_unpublish(&mut self, cx: &mut Context<Self>) {
        let (Some(b), Some(m)) = (backend(cx), self.packs.mine.as_mut()) else { return };
        let (Some(server), Some((id, title))) = (b.server.clone(), m.confirm.take()) else { return };
        m.busy = true;
        m.notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let gone = id.clone();
            let r = cx
                .background_executor()
                .spawn(async move {
                    let token = crate::account_client::token(b.tokens.as_ref(), &server).ok_or(PackError::SignedOut)?;
                    b.packs.unpublish(&token, &gone)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if r == Err(PackError::SignedOut) {
                    signed_out(cx);
                }
                let Some(m) = ws.packs.mine.as_mut() else { return };
                m.busy = false;
                match r {
                    Ok(()) => {
                        if let List::Loaded(list) = &mut m.list {
                            list.retain(|p| p.id != id);
                        }
                        show_toast(ws, "Unpublished ".into(), format!("\u{201C}{title}\u{201D}"), ".".into(), cx);
                    }
                    Err(e) => m.notice = Some(notice_for(&e, true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Publish an update…: Publish… again, for the notes it came from.
    fn my_packs_update(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.packs.my_pack_can_update_in(i, self.lib(cx)) {
            return;
        }
        let Some(id) = self.packs.my_pack(i).map(|p| p.id.clone()) else { return };
        self.close_my_packs(window, cx);
        self.open_publish_update(&id, window, cx);
    }
}

impl crate::packs_ui::PacksState {
    fn my_pack(&self, i: usize) -> Option<&MyPack> {
        match &self.mine.as_ref()?.list {
            List::Loaded(l) => l.get(i),
            List::Loading => None,
        }
    }

    fn my_pack_can_update_in(&self, i: usize, lib: &learning_skills_core::Library) -> bool {
        self.my_pack(i).is_some_and(|p| crate::packs_publish::published_from_here(lib, &p.id).is_some())
    }
}

#[cfg(test)]
impl crate::packs_ui::PacksState {
    pub fn my_pack_lines(&self, i: usize) -> Vec<String> {
        self.my_pack(i).map(|p| lines(p).to_vec()).unwrap_or_default()
    }
    pub fn my_packs_notice(&self) -> Option<String> {
        self.mine.as_ref()?.notice.as_ref().map(|n| n.text.clone())
    }
    pub fn my_packs_confirm_title(&self) -> Option<String> {
        self.mine.as_ref()?.confirm.as_ref().map(|(_, t)| format!("Unpublish \u{201C}{t}\u{201D}?"))
    }
    pub fn my_pack_can_update(&self, i: usize, lib: &learning_skills_core::Library) -> bool {
        self.my_pack_can_update_in(i, lib)
    }
    pub fn my_pack_page(&self, i: usize, cx: &App) -> Option<String> {
        Some(page_url(&backend(cx)?.server?, &self.my_pack(i)?.id))
    }
}

fn page_url(server: &str, id: &str) -> String {
    format!("{}/p/{id}", server.trim_end_matches('/'))
}

/// The account menu's My packs…, when signed in.
pub fn menu_item(close: fn(&mut Workspace, &mut Window, &mut Context<Workspace>), cx: &mut Context<Workspace>) -> AnyElement {
    crate::design::menu::MenuItem::new("account-menu-my-packs", "My Packs\u{2026}")
        .icon("package")
        .on_click(cx.listener(move |ws, _, window, cx| {
            close(ws, window, cx);
            ws.open_my_packs(window, cx);
        }))
        .into_any_element()
}

// ---- drawing ----

fn small_button(id: String, text: &'static str, enabled: bool) -> Stateful<Div> {
    crate::design::button::button(SharedString::from(id), text, crate::design::button::Kind::Secondary, enabled)
}

fn render_row(i: usize, p: &MyPack, can_update: bool, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let [title, badge, version, dl] = lines(p);
    let id = format!("my-pack-{i}");
    let sel = id.clone();
    let url = backend(cx).and_then(|b| b.server).map(|s| page_url(&s, &p.id));
    div()
        .id(SharedString::from(id))
        .debug_selector(move || sel.clone())
        .p(px(14.))
        .rounded(px(crate::design::shape::card_r()))
        .bg(color::muted())
        .flex()
        .gap(px(10.))
        .child(div().pt(px(3.)).child(icon("package", 14., color::primary())))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
                        .child(div().px(px(8.)).py(px(1.)).rounded_full().bg(color::secondary()).text_size(px(shape::ui_caption())).child(badge)),
                )
                .child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child(version))
                .child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child(dl))
                .when_some(url, |d, url| {
                    let sel = format!("my-pack-page-{i}");
                    let sel2 = sel.clone();
                    d.child(
                        div()
                            .id(SharedString::from(sel))
                            .debug_selector(move || sel2.clone())
                            .text_size(px(shape::ui_caption()))
                            .text_color(color::primary())
                            .underline()
                            .cursor_control()
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .child("Open its page"),
                    )
                })
                .when(!can_update, |d| {
                    let sel = format!("my-pack-elsewhere-{i}");
                    let sel2 = sel.clone();
                    d.child(
                        div()
                            .id(SharedString::from(sel))
                            .debug_selector(move || sel2.clone())
                            .text_size(px(shape::ui_caption()))
                            .text_color(color::muted_foreground())
                            .child("Its notes aren\u{2019}t in this library, so updates come from where they are."),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(10.))
                .child(small_button(format!("my-pack-update-{i}"), "Publish an update\u{2026}", can_update).on_click(cx.listener(move |ws, _, window, cx| ws.my_packs_update(i, window, cx))))
                .child(small_button(format!("my-pack-unpublish-{i}"), "Unpublish\u{2026}", true).on_click(cx.listener(move |ws, _, _, cx| ws.my_packs_ask_unpublish(i, cx)))),
        )
}

/// The card, while open, and Unpublish's question over it.
pub fn render(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let m = ws.packs.mine.as_ref()?;
    let view = window.viewport_size();
    let (vw, vh) = (f32::from(view.width), f32::from(view.height));
    let lib = ws.lib(cx);
    let rows: Vec<(MyPack, bool)> = match &m.list {
        List::Loaded(l) => l.iter().map(|p| (p.clone(), crate::packs_publish::published_from_here(lib, &p.id).is_some())).collect(),
        List::Loading => vec![],
    };
    let link_only = rows.iter().any(|(p, _)| !p.listed);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child("What you\u{2019}ve published. Downloads are counted once per account; you never see who."))
        .when_some(m.notice.as_ref(), |d, n| {
            d.child(
                div()
                    .p(px(10.))
                    .rounded(px(shape::radius()))
                    .bg(color::warning_soft())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().id("my-packs-notice").debug_selector(|| "my-packs-notice".into()).flex_1().min_w_0().text_size(px(shape::ui_text())).child(n.text.clone()))
                    .when(n.retry, |d| d.child(small_button("my-packs-retry".into(), "Try Again", true).on_click(cx.listener(|ws, _, _, cx| ws.my_packs_load(cx)))))
                    .when(n.sign_in, |d| d.child(small_button("my-packs-sign-in".into(), "Sign In\u{2026}", true).on_click(cx.listener(|ws, _, window, cx| {
                        ws.close_my_packs(window, cx);
                        ws.open_sign_in(window, cx);
                    })))),
            )
        })
        .when(matches!(m.list, List::Loading) && m.notice.is_none(), |d| d.child(div().text_size(px(shape::ui_text())).text_color(color::muted_foreground()).child("Loading\u{2026}")))
        .when(matches!(&m.list, List::Loaded(l) if l.is_empty()), |d| {
            d.child(
                div()
                    .id("my-packs-none")
                    .debug_selector(|| "my-packs-none".into())
                    .text_size(px(shape::ui_text()))
                    .child("You haven\u{2019}t published a pack yet. Publish\u{2026} is in a note\u{2019}s \u{22EF} menu."),
            )
        })
        .children(rows.iter().enumerate().map(|(i, (p, can))| render_row(i, p, *can, cx)))
        .when(link_only, |d| {
            d.child(
                div()
                    .id("my-packs-link-only")
                    .debug_selector(|| "my-packs-link-only".into())
                    .pt(px(8.))
                    .text_size(px(shape::ui_caption()))
                    .text_color(color::muted_foreground())
                    .child("\u{201C}Link only\u{201D}: new accounts publish by link for their first 7 days. The pack works for anyone with its link and joins search after that."),
            )
        });
    let card = dialog::card("my-packs-card", view)
        .w(px(880f32.min(vw - 48.).max(0.)))
        .h(px(680f32.min(vh - 64.).max(0.)))
        .key_context(CONTEXT)
        .track_focus(&m.focus)
        .on_action(cx.listener(|ws, _: &CloseMyPacks, window, cx| {
            // Esc answers the question first, then closes.
            if ws.packs.mine.as_mut().and_then(|m| m.confirm.take()).is_some() {
                cx.notify();
            } else {
                ws.close_my_packs(window, cx);
            }
        }))
        .child(
            div()
                .px(px(24.))
                .py(px(16.))
                .border_b_1()
                .border_color(color::border())
                .flex()
                .items_center()
                .child(div().flex_1().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child("My Packs"))
                .child(
                    div()
                        .id("my-packs-close")
                        .debug_selector(|| "my-packs-close".into())
                        .p(px(4.))
                        .rounded(px(shape::radius()))
                        .cursor_control()
                        .hover(|s| s.bg(color::secondary_hover()))
                        .on_click(cx.listener(|ws, _, window, cx| ws.close_my_packs(window, cx)))
                        .child(icon("x", 14., color::muted_foreground())),
                ),
        )
        .child(div().id("my-packs-body").flex_1().min_h_0().overflow_y_scroll().px(px(24.)).py(px(16.)).child(body));
    let confirm = m.confirm.as_ref().map(|(_, title)| {
        dialog::backdrop()
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, _, cx| {
                if let Some(m) = ws.packs.mine.as_mut() {
                    m.confirm = None;
                }
                cx.notify();
            }))
            .child(
                dialog::alert_card("my-packs-confirm", view)
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child(format!("Unpublish \u{201C}{title}\u{201D}?")))
                    .child(div().text_size(px(shape::ui_text())).child(
                        "It leaves search and its page at once, and its files are deleted from the server within a day. People who downloaded it keep their copy. Your notes don\u{2019}t change.",
                    ))
                    .child(
                        div()
                            .pt(px(8.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(small_button("my-packs-confirm-cancel".into(), "Cancel", true).on_click(cx.listener(|ws, _, _, cx| {
                                if let Some(m) = ws.packs.mine.as_mut() {
                                    m.confirm = None;
                                }
                                cx.notify();
                            })))
                            .child(
                                div()
                                    .id("my-packs-confirm-go")
                                    .debug_selector(|| "my-packs-confirm-go".into())
                                    .px(px(16.))
                                    .py(px(4.))
                                    .rounded(px(shape::radius()))
                                    .bg(color::destructive())
                                    .text_color(color::primary_foreground())
                                    .text_size(px(shape::ui_text()))
                                    .cursor_control()
                                    .on_click(cx.listener(|ws, _, _, cx| ws.my_packs_unpublish(cx)))
                                    .child("Unpublish"),
                            ),
                    ),
            )
    });
    Some(
        div()
            .absolute()
            .inset_0()
            .child(
                dialog::backdrop()
                    .pt(px(32.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_my_packs(window, cx)))
                    .child(card),
            )
            .children(confirm)
            .into_any_element(),
    )
}

#[cfg(test)]
#[path = "packs_mine_tests.rs"]
mod tests;
