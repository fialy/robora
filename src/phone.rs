//! "Sync with iPhone": the hub (`learning_skills_net`) running inside the
//! app, its pairing, and the Mac syncing with it.
//!
//! Off by default; the switch is remembered (meta `hub.on`). While it's
//! on, the app serves the hub on the local network, advertises it with
//! Bonjour, and syncs its own library with it (in-process, through
//! `LocalWithAssets`) right after a phone pushes and every few seconds:
//! the open note is saved first, the round runs off the UI thread, and the
//! library and the open note are reloaded after (the caret kept where it
//! can be).
//!
//! Plain HTTP on the local network for now: notes and the pairing token
//! are not encrypted on the Wi-Fi. TLS with a pinned certificate comes
//! before wider use (docs/ios-mvp/README.md).

use crate::app::Workspace;
use crate::design::{alpha, color, icon};
use crate::persistence;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{BlockId, DocId};
use learning_skills_hub::LocalWithAssets;
use learning_skills_net::{HubServer, Options, PairedDevice};
use learning_skills_store::log;
use learning_skills_sync::{Event, sync_once};
use std::time::Duration;

pub(crate) const META_ON: &str = "hub.on";
const META_ID: &str = "hub.id";
pub(crate) const META_PORT: &str = "hub.port";
/// The hub's TLS port, kept as its HTTP one is (not the phone's
/// `hub.tls_port`).
const META_TLS_PORT: &str = "hub.https_port";
/// How often the Mac syncs with its hub while it's on, phone pushes aside.
const EVERY: Duration = Duration::from_secs(3);
const CARD_W: f32 = 440.;

/// The hub while it's on.
pub struct PhoneHub {
    pub server: HubServer,
    /// The Mac's sync loop; dropping it stops the loop (and its ticker).
    _task: Task<()>,
    /// A round is running.
    syncing: bool,
    /// A round was asked for while one ran: run another after.
    again: bool,
    /// The last round's error, if it failed.
    pub error: Option<String>,
    /// Why the hub runs without TLS, said on the card: a pinned iPhone
    /// refuses plain HTTP, so its sync stops until this is fixed.
    pub unencrypted: Option<String>,
    /// Since Pair an iPhone…: the devices paired before, so the card can
    /// tell a code that paired from one that ran out (`pair_state`).
    pub pairing: Option<Vec<String>>,
}

/// Where pairing is, for the card. Its debug form never shows the code.
#[derive(PartialEq)]
pub(crate) enum PairState {
    /// Nothing asked for, or cancelled.
    Idle,
    /// The code, and its seconds left.
    Code(String, u64),
    /// The code ran out unused.
    Expired,
    /// A device paired with it: its name.
    Paired(String),
}

impl std::fmt::Debug for PairState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairState::Idle => f.write_str("Idle"),
            PairState::Code(_, left) => write!(f, "Code(…, {left})"),
            PairState::Expired => f.write_str("Expired"),
            PairState::Paired(name) => f.debug_tuple("Paired").field(name).finish(),
        }
    }
}

/// The card's pairing state: `code` while it's good; after, a device not
/// in `before` means it paired.
pub(crate) fn pair_state(code: Option<(String, u64)>, before: Option<&[String]>, devices: &[PairedDevice]) -> PairState {
    if let Some((c, left)) = code {
        return PairState::Code(c, left);
    }
    let Some(before) = before else { return PairState::Idle };
    match devices.iter().find(|d| !before.contains(&d.device_id)) {
        Some(d) => PairState::Paired(d.name.clone()),
        None => PairState::Expired,
    }
}

/// Where the hub can be reached on the local network.
pub(crate) fn lan_address() -> Option<String> {
    // The address the Mac would use to reach the internet: its LAN one
    // (nothing is sent).
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

impl Workspace {
    /// At launch: the hub, if it was on.
    pub fn restore_phone_hub(&mut self, cx: &mut Context<Self>) {
        if persistence::read_meta(META_ON).as_deref() == Some("1") && !crate::sandbox::on() {
            self.set_phone_hub(true, cx);
        }
    }

    pub fn toggle_phone_panel(&mut self, cx: &mut Context<Self>) {
        self.phone_panel = !self.phone_panel;
        // "Paired with…" or "expired" is said once: gone when it closes.
        if !self.phone_panel {
            self.shared.update(cx, |s, _| {
                if let Some(h) = s.phone_hub.as_mut()
                    && h.server.code().is_none()
                {
                    h.pairing = None;
                }
            });
        }
        cx.notify();
    }

    /// Turn the hub on or off (and remember it).
    pub fn set_phone_hub(&mut self, on: bool, cx: &mut Context<Self>) {
        // A library that couldn't be read is never served, and a throwaway
        // run never serves at all (`sandbox.rs`).
        if on && (persistence::library_error().is_some() || crate::sandbox::on()) {
            return;
        }
        persistence::write_meta(META_ON, if on { "1" } else { "0" });
        if !on {
            // Stops the server and the Bonjour advertisement.
            if let Some(h) = self.shared.update(cx, |s, cx| { cx.notify(); s.phone_hub.take() }) {
                h.server.stop();
            }
            cx.notify();
            return;
        }
        if self.sh(cx).phone_hub.is_some() {
            return;
        }
        let relay = crate::ai_relay::start(cx);
        match start_server(relay) {
            Ok((server, unencrypted, tick_tx, wake_rx)) => {
                let task = cx.spawn(async move |this, cx| {
                    // A round every `EVERY` as well, on the app's own
                    // clock (a thread of its own would wake the app from
                    // outside, which GPUI's test scheduler can't follow).
                    // It ends with this task, when the hub is turned off.
                    let clock = cx.background_executor().clone();
                    let _ticker = clock.clone().spawn(async move {
                        while tick_tx.send(()).await.is_ok() {
                            clock.timer(EVERY).await;
                        }
                    });
                    while wake_rx.recv().await.is_ok() {
                        // Several wakes in a row: one round.
                        while wake_rx.try_recv().is_ok() {}
                        if this.update(cx, |ws, cx| ws.sync_with_phones(cx)).is_err() {
                            break;
                        }
                    }
                });
                self.shared.update(cx, |s, cx| { cx.notify(); s.phone_hub = Some(PhoneHub { server, _task: task, syncing: false, again: false, error: None, unencrypted, pairing: None }) });
                self.sync_with_phones(cx);
            }
            Err(e) => {
                persistence::write_meta(META_ON, "0");
                let details = crate::feedback::details("Sync with iPhone couldn\u{2019}t start", &e.to_string());
                self.editor.update(cx, |ed, cx| ed.show_notice_with_details(START_FAILED.into(), details, cx));
            }
        }
        cx.notify();
    }

    pub fn pair_phone(&mut self, cx: &mut Context<Self>) {
        let paired = self
            .shared
            .update(cx, |s, _| {
                let h = s.phone_hub.as_mut()?;
                h.pairing = Some(h.server.devices().into_iter().map(|d| d.device_id).collect());
                Some(h.server.new_code())
            })
            .is_some();
        if paired {
            // The countdown.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let showing = this
                        .update(cx, |ws, cx| {
                            cx.notify();
                            ws.phone_panel && ws.sh(cx).phone_hub.as_ref().is_some_and(|h| h.server.code().is_some())
                        })
                        .unwrap_or(false);
                    if !showing {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// Cancel: the code stops working, and the card goes back to Pair an
    /// iPhone… (not "expired").
    pub fn cancel_pairing_code(&mut self, cx: &mut Context<Self>) {
        self.shared.update(cx, |s, _| {
            if let Some(h) = s.phone_hub.as_mut() {
                h.server.cancel_code();
                h.pairing = None;
            }
        });
        cx.notify();
    }

    /// Unpair a phone through the running hub. An error means it's still
    /// paired, its token working: returned for Settings to say
    /// (unpair-failure-said.md).
    pub fn remove_phone(&mut self, device_id: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let r = match &self.sh(cx).phone_hub {
            Some(h) => h.server.remove_device(device_id).map_err(|e| e.to_string()),
            None => Ok(()),
        };
        cx.notify();
        r
    }

    /// One round of the Mac's own sync with its hub: the open note saved,
    /// the round on a background thread, then the library reloaded.
    pub(crate) fn sync_with_phones(&mut self, cx: &mut Context<Self>) {
        let hub = self.shared.update(cx, |s, cx| { cx.notify();
            let h = s.phone_hub.as_mut()?;
            if h.syncing {
                h.again = true;
                return None;
            }
            h.syncing = true;
            Some(h.server.hub())
        });
        let Some(hub) = hub else { return };
        // What's typed in any window is taken in first, so the round sees it.
        self.flush_current(cx);
        let me = cx.entity_id();
        crate::shared::for_other_windows(cx, me, |ws, _, cx| ws.flush_current(cx));
        // The chats' cuts as they are before the round: a round that cut
        // them and then failed reports no `ChatsCut` (`after_round`).
        let cuts_before = persistence::read_meta(CHAT_CUT_KEY);
        let job = cx.background_executor().spawn(async move { run_round(hub) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |ws, cx| ws.after_round(result, cuts_before, cx));
        })
        .detach();
    }

    /// A round is over: its state, what it brought, another if needed.
    pub(crate) fn after_round(&mut self, result: Result<Round, String>, cuts_before: Option<String>, cx: &mut Context<Self>) {
        let ws = self;
        {
            {
                // A batch that cut the chats was applied, and a later step
                // of the round failed: no `Round` says so, but the store
                // is cut. What a lock does, now, not at the next send.
                // (Both reads failing reads as unchanged: the library is
                // unreadable then, and the catch-up before each send is the
                // backstop.)
                if result.is_err() && persistence::read_meta(CHAT_CUT_KEY) != cuts_before {
                    // How it was cut isn't known: a lock's words.
                    write_cut_by(false);
                    crate::ai_lock_ui::after_pulled_cut(ws, cx);
                }
                let again = ws.shared.update(cx, |s, cx| { cx.notify(); match s.phone_hub.as_mut() {
                    Some(h) => {
                        h.syncing = false;
                        h.error = match &result {
                            Err(e) => Some(e.clone()),
                            Ok(round) if round.disk_full => Some(learning_skills_engine::DISK_FULL.into()),
                            Ok(_) => None,
                        };
                        std::mem::take(&mut h.again)
                    }
                    None => false,
                } });
                // A merge of typing with a change from elsewhere goes out
                // in another round at once.
                let merged = result.is_ok_and(|round| ws.after_phone_sync(round, cx));
                if again || merged {
                    ws.sync_with_phones(cx);
                }
            }
        }
    }

    /// Show what a round brought: the library and the open note reloaded
    /// if notes changed (the caret put back where it can be), and a notice
    /// for a paragraph edited both here and on a phone. Typing done during
    /// the round is never replaced: it's kept, or merged with a change to
    /// the same note from elsewhere (`open_note_after_round`). True if it
    /// was merged: the merge is saved and wants another round.
    pub(crate) fn after_phone_sync(&mut self, round: Round, cx: &mut Context<Self>) -> bool {
        let mut merged = false;
        // First: what a lock here does. The running turn stopped, Live
        // off in every window, then the one chat cut at its last line, so
        // the stopped turn's lines are before the cut (the store's cut was
        // written before they were).
        if let Some(by_move) = round.chats_cut {
            write_cut_by(by_move);
            crate::ai_lock_ui::after_pulled_cut(self, cx);
        }
        if round.study {
            self.shared.update(cx, |s, cx| { cx.notify(); s.study = persistence::load_study() });
            cx.notify();
            let me = cx.entity_id();
            crate::shared::for_other_windows(cx, me, |_, _, cx| cx.notify());
        }
        if round.changed {
            if let Some(lib) = persistence::load() {
                // Every window's open note as it was, then the library
                // swapped in once, then each window reconciles its note.
                // Every pane's, the ones not focused included.
                let me = cx.entity_id();
                let mine = self.open_views(cx);
                let mut views = std::collections::HashMap::new();
                crate::shared::for_other_windows(cx, me, |ws, _, cx| {
                    views.insert(cx.entity_id(), ws.open_views(cx));
                });
                // Notes that came in under a locked note are locked too.
                crate::ai_lock_ui::after_sync(self.lib(cx), &lib);
                // Deleted elsewhere with Deleted Notes off here: for good.
                let gone = crate::ai_journal::gone_between(self.lib(cx), &lib);
                self.shared.update(cx, |s, cx| { cx.notify(); s.library = lib });
                crate::ai_journal::after_pulled_deletes(&gone);
                // A note shown in several windows is reconciled once; the
                // others show the result.
                let mut done = std::collections::HashSet::new();
                merged |= self.reconcile_panes(mine, &round.from, &mut done, cx);
                crate::shared::for_other_windows(cx, me, |ws, _, cx| {
                    if let Some(v) = views.remove(&cx.entity_id()) {
                        merged |= ws.reconcile_panes(v, &round.from, &mut done, cx);
                    }
                });
            }
            // A delete or restore from elsewhere shows in Deleted Notes.
            self.refresh_trash_everywhere(cx);
            cx.notify();
        }
        // A note's lost place: first when it left a locked note (AI
        // safety first), otherwise after what a merge kept.
        let title = |d: DocId| self.lib(cx).get(d).map(|n| n.title.text.clone()).unwrap_or_default();
        // Opened only for a place that lost. A read that fails is `None`.
        let conn = (!round.places.is_empty()).then(persistence::open).and_then(Result::ok);
        let locked = |d: DocId| -> Option<bool> {
            #[cfg(test)]
            if LOCK_READ_FAILS.get() {
                return None;
            }
            let r = crate::ai_lock::reading_in(conn.as_ref()?, d).ok()?;
            Some(r.level == learning_skills_store::ai_marks::AiLevel::Locked)
        };
        let place = place_loss_notice(&round.places, title, locked);
        drop(conn);
        let (place_first, place_after) = match place {
            Some((msg, doc, true)) => (Some((msg, doc)), None),
            other => (None, other.map(|(msg, doc, _)| (msg, doc))),
        };
        if let Some((msg, doc)) = place_first {
            self.notice_of_loss(msg, doc, vec![], cx);
        }
        // Notes a move there took out from under a locked note, after the
        // library is reloaded: those still here and still open are named
        // (one moved out in one chunk and back in the next isn't).
        if !round.opened.is_empty() {
            crate::ai_lock_ui::after_opened(self, &round.opened, cx);
        }
        if let Some((doc, title, block, device)) = round.conflicts.into_iter().next() {
            let msg = format!(
                "{title}: a paragraph was also edited on {device}; both versions are in the note"
            );
            self.editor.update(cx, |ed, cx| ed.queue_notice_opening(msg, doc, block, cx));
        }
        // Then what a merge kept by clock, ahead of titles
        // (notices-elsewhere.md's order); a loss, never folded.
        let title = |d: DocId| self.lib(cx).get(d).map(|n| n.title.text.clone()).unwrap_or_default();
        if let Some((msg, doc, block)) = merge_loss_notice(&round.merge_lost, title) {
            self.editor.update(cx, |ed, cx| ed.queue_loss(msg, Some((doc, block)), vec![], cx));
        }
        if let Some((msg, doc)) = place_after {
            self.notice_of_loss(msg, doc, vec![], cx);
        }
        // A chat's lost name: in its header, with its name as stored now.
        let names_lost = !round.chat_names.is_empty();
        if names_lost {
            crate::ai_panel_header::remember_names_lost(round.chat_names, cx);
        }
        // The chat list as stored now: a chat renamed elsewhere with no
        // clash comes with no event of its own. Stored again only when it
        // differs, so a round that changed no chat redraws nothing. A
        // read that failed is not "no chats": the list stays as it is
        // (emptied, the open chat's own title would go at its next save).
        let chats = persistence::list_chats_checked().filter(|c| *c != self.sh(cx).chats);
        if names_lost || chats.is_some() {
            self.shared.update(cx, |sh, cx| {
                cx.notify();
                if let Some(chats) = chats {
                    sh.chats = chats;
                }
            });
            let me = cx.entity_id();
            crate::shared::for_other_windows(cx, me, |_, _, cx| cx.notify());
            cx.notify();
        }
        // Lost titles always get their turn, ahead of the rest.
        for TitleLoss { doc, msg, list } in title_losses(&round.titles) {
            self.notice_of_loss(msg, doc, list, cx);
        }
        merged
    }

    /// A notice of a loss that opens note `doc` (at its top) when clicked;
    /// `list`, if any, is what a click shows instead.
    fn notice_of_loss(&mut self, msg: String, doc: DocId, list: Vec<String>, cx: &mut Context<Self>) {
        // A block that isn't there opens the note at its top.
        let block = self.lib(cx).get(doc).and_then(|d| d.blocks.first()).map_or(BlockId(0), |b| b.id);
        let open = list.is_empty().then_some((doc, block));
        self.editor.update(cx, |ed, cx| ed.queue_loss(msg, open, list, cx));
    }

    /// The open note before a round: what `reconcile_after_round` needs.
    pub(crate) fn open_view(&self, cx: &App) -> OpenView {
        let core = &self.editor.read(cx).core;
        let id = self.current;
        OpenView {
            id,
            base: id.and_then(|id| self.lib(cx).get(id).cloned()),
            parent: id.and_then(|id| self.lib(cx).parent(id)),
            ours: core.doc.clone(),
            sel: core.sel,
            edited: core.revision() != self.synced_rev,
        }
    }

    /// After the round's library is in: this window's open note, as
    /// `open_note_after_round` says. `done` holds the notes another window
    /// already reconciled: this one shows the result rather than merging
    /// again. True when a merge (or a kept copy) must go out.
    pub(crate) fn reconcile_after_round(&mut self, v: OpenView, from: &[(DocId, String)], done: &mut std::collections::HashSet<DocId>, cx: &mut Context<Self>) -> bool {
        let OpenView { id: cur, base, parent, ours, sel, edited } = v;
        let device = cur
            .and_then(|id| from.iter().find(|(d, _)| *d == id))
            .map_or_else(|| "another device".to_string(), |(_, name)| name.clone());
        let mut merged = false;
        let now = match cur {
            Some(id) if !done.insert(id) => Some((id, match self.lib(cx).get(id) {
                Some(doc) => OpenNote::Show(doc.clone()),
                None => OpenNote::Gone,
            })),
            _ => cur.map(|id| (id, open_note_after_round(base.as_ref(), &ours, edited, self.lib(cx).get(id), &device))),
        };
        match now {
            Some((_, OpenNote::Keep)) => {}
            Some((_, OpenNote::Show(doc))) => self.show_doc_keeping(doc, sel, cx),
            Some((id, OpenNote::Merged(doc, twins))) => {
                // A title typed here, unsaved, and a different one that
                // came in: ours is kept (the merge), and it's said.
                let theirs = self.lib(cx).get(id).map(|d| d.title.text.clone()).unwrap_or_default();
                let title_clash = base.as_ref().is_some_and(|b| b.title.text != theirs && ours.title.text != b.title.text)
                    && ours.title.text != theirs;
                self.show_doc_keeping(doc.clone(), sel, cx);
                self.shared.update(cx, |s, cx| { cx.notify();
                    s.library.set_doc(id, doc);
                    if let Some(d) = s.library.get_mut(id) {
                        d.modified_at = persistence::now();
                    }
                    persistence::save_note(&mut s.library, id);
                });
                merged = true;
                let renamed = title_clash.then(|| renamed_both(&ours.title.text, &theirs, &device));
                if let Some(&block) = twins.first() {
                    let title = self.lib(cx).get(id).map(|d| d.title.text.clone()).unwrap_or_default();
                    let mut msg = format!("{title}: a paragraph was also edited on {device}; both versions are in the note");
                    match renamed {
                        // A title lost with it: a loss, never folded.
                        Some(r) => {
                            msg = format!("{msg}. {r}");
                            self.editor.update(cx, |ed, cx| ed.queue_loss(msg, Some((id, block)), vec![], cx));
                        }
                        None => self.editor.update(cx, |ed, cx| ed.queue_notice_opening(msg, id, block, cx)),
                    }
                } else if let Some(msg) = renamed {
                    self.notice_of_loss(msg, id, vec![], cx);
                }
            }
            Some((_, OpenNote::GoneWhileEdited)) => match self.shared.update(cx, |s, cx| { cx.notify(); keep_as_new_note(&mut s.library, parent, &ours) }) {
                Some(new) => {
                    self.shared.update(cx, |s, cx| { cx.notify(); persistence::save_changes(&mut s.library) });
                    self.current = Some(new);
                    let doc = self.lib(cx).get(new).cloned().unwrap_or_default();
                    self.show_doc_keeping(doc, sel, cx);
                    let title = if ours.title.text.trim().is_empty() { "Untitled" } else { ours.title.text.trim() };
                    let msg = format!("\u{201C}{title}\u{201D} was deleted on another device; your unsaved changes were kept as a new note.");
                    self.editor.update(cx, |ed, cx| ed.queue_loss(msg, None, vec![], cx));
                    merged = true;
                }
                None => self.show_current_or_first(cx),
            },
            None | Some((_, OpenNote::Gone)) => self.show_current_or_first(cx),
        }
        cx.notify();
        merged
    }

    /// Show `doc`, the open note as a round left it: the caret put back
    /// where it was if it can be, and what he's reading kept in place.
    pub(crate) fn show_doc_keeping(&mut self, doc: learning_skills_core::Document, sel: Option<learning_skills_core::editor::Sel>, cx: &mut Context<Self>) {
        let (reading, name, card) = self.editor.update(cx, |ed, _| (ed.reading(), ed.clip_edit.take(), ed.alt_edit.take()));
        self.show_doc(self.current, doc, cx);
        // A recording's name or a picture's alt text is still being typed.
        self.editor.update(cx, |ed, cx| {
            let field = name.and_then(|name| ed.put_name_back(name, cx));
            if let Some(card) = card {
                ed.put_card_back(card, cx);
            }
            ed.keep_reading(reading, field);
            if let Some(sel) = sel.and_then(|s| keep_sel(&ed.core.doc, s)) {
                ed.core.sel = Some(sel);
            }
            cx.notify();
        });
    }
}

/// The selection `sel`, if its blocks are still in `doc` (offsets clamped
/// to their text).
fn keep_sel(doc: &learning_skills_core::Document, sel: learning_skills_core::editor::Sel) -> Option<learning_skills_core::editor::Sel> {
    let fix = |p: learning_skills_core::editor::Pos| {
        let b = find_block(&doc.blocks, p.block)?;
        let t = &b.text.text;
        Some(learning_skills_core::editor::Pos { block: p.block, offset: t.floor_char_boundary(p.offset.min(t.len())) })
    };
    Some(learning_skills_core::editor::Sel { anchor: fix(sel.anchor)?, caret: fix(sel.caret)? })
}

fn find_block(blocks: &[learning_skills_core::Block], id: BlockId) -> Option<&learning_skills_core::Block> {
    for b in blocks {
        if b.id == id {
            return Some(b);
        }
        if let Some(found) = find_block(&b.children, id) {
            return Some(found);
        }
    }
    None
}

/// What one round did.
/// A window's open note before a round (`Workspace::open_view`).
pub(crate) struct OpenView {
    id: Option<DocId>,
    /// The note as last saved, before the round.
    base: Option<learning_skills_core::Document>,
    parent: Option<DocId>,
    /// What the editor shows (typing included).
    ours: learning_skills_core::Document,
    sel: Option<learning_skills_core::editor::Sel>,
    /// Typed in since the last save.
    edited: bool,
}

/// `meta`: the chats' cuts. The store's `chat.rs` `CUT_KEY` is private;
/// `a_store_cut_changes_the_key_the_round_reads` keeps the two the same.
pub(crate) const CHAT_CUT_KEY: &str = "ai.chat_cut";

/// `meta`, local: what made the last cut ("lock" or "move"), for the line
/// at the chat's cut (0b's `ai_lock::CUT_BY_KEY`, the same key). Only
/// words: a failed write is let go, and reads as a lock.
pub(crate) const CUT_BY_KEY: &str = "ai.cut_by";

/// The round's cut so far, with one more batch's `ChatsCut { by_move }`:
/// only moves while every batch says so; a lock in any batch wins.
pub(crate) fn cut_kind(so_far: Option<bool>, by_move: bool) -> Option<bool> {
    Some(so_far.unwrap_or(true) && by_move)
}

fn write_cut_by(by_move: bool) {
    persistence::write_meta(CUT_BY_KEY, if by_move { "move" } else { "lock" });
}

/// One batch's notes opened by a move, added to the round's: each once,
/// in the order first said, with what it was opened to from its levels
/// (`notes`: before and after), as a move here is: out from under a lock,
/// the AI can read it; out from under Hands Off, change it. A uid no
/// longer here is skipped.
pub(crate) fn add_opened(round: &mut Round, notes: &[learning_skills_store::ai_marks::Opened], moved: &[String], id_of: &dyn Fn(&str) -> Option<DocId>) {
    use learning_skills_store::ai_marks::AiLevel;
    for uid in moved {
        let Some(id) = id_of(uid) else { continue };
        let kind = match notes.iter().find(|(u, _, _)| u == uid).map(|(_, b, a)| (*b, *a)) {
            Some((AiLevel::Locked, a)) if a != AiLevel::Locked => crate::ai_lock::Opened::Read,
            Some((AiLevel::HandsOff, AiLevel::None)) => crate::ai_lock::Opened::Edit,
            _ => continue,
        };
        if !round.opened.iter().any(|(d, _)| *d == id) {
            round.opened.push((id, kind));
        }
    }
}

#[derive(Default)]
pub(crate) struct Round {
    pub(crate) changed: bool,
    /// Study sessions came from another device.
    pub(crate) study: bool,
    /// (note, its title, the added block, the other device).
    pub(crate) conflicts: Vec<(DocId, String, BlockId, String)>,
    /// Notes whose body came from another device, and its name.
    pub(crate) from: Vec<(DocId, String)>,
    /// Two titles clashed (`Event::TitleDropped`): (note, kept, dropped,
    /// the other device), in the round's order.
    pub(crate) titles: Vec<(DocId, String, String, String)>,
    /// A merge kept one side's formatting or block places by clock
    /// (`Event::MergeLost`), in the round's order.
    pub(crate) merge_lost: Vec<MergeLoss>,
    /// A note's place here and another device's clashed and one lost by
    /// clock (`Event::PlaceDropped`), in the round's order.
    pub(crate) places: Vec<PlaceLoss>,
    /// A chat's name here and another device's clashed and one lost by
    /// clock (`Event::ChatTitleDropped`).
    pub(crate) chat_names: Vec<ChatNameLoss>,
    /// The round cut the saved chats: the open chat is cut too
    /// (`after_phone_sync`). `Some(true)`: only by moves (a note, or its
    /// parent, pulled under a locked one); `Some(false)`: a lock pulled,
    /// which wins over a move in the same round.
    pub(crate) chats_cut: Option<bool>,
    /// Notes a move on another device took out from under a locked note
    /// (`Event::NotesOpened`'s `moved`), over the round's chunks, each
    /// once: named after the round if they still read open.
    pub(crate) opened: Vec<(DocId, crate::ai_lock::Opened)>,
    /// A picture had no space to be written: the pictures stopped.
    pub(crate) disk_full: bool,
}

/// The notices for titles that clashed in a round: one per note (its last
/// clash, whose `kept` is the title it has now), opening it, up to
/// `TITLES_ONE_BY_ONE` notes; more, one line with their number whose
/// click lists each. Neutral words: `kept` can be either device's
/// (title-dropped-notice.md).
pub(crate) fn title_losses(titles: &[(DocId, String, String, String)]) -> Vec<TitleLoss> {
    let mut notes: Vec<DocId> = Vec::new();
    for (id, ..) in titles {
        if !notes.contains(id) {
            notes.push(*id);
        }
    }
    // Each note's last clash: its kept title is its title now.
    let one = |id: DocId| titles.iter().rev().find(|t| t.0 == id).map(|(_, kept, dropped, device)| renamed_both(kept, dropped, device)).unwrap_or_default();
    if notes.len() <= TITLES_ONE_BY_ONE {
        return notes.into_iter().map(|doc| TitleLoss { doc, msg: one(doc), list: vec![] }).collect();
    }
    let msg = format!("{} notes were renamed here and on another device. The later titles were kept. Show what was dropped", notes.len());
    let list = notes.iter().map(|&id| one(id)).collect();
    vec![TitleLoss { doc: notes[0], msg, list }]
}

/// A note's merge with another device kept one side's formatting or
/// place of some blocks by clock, with no twin (`Event::MergeLost`):
/// what lost isn't in the note any more, so it's said.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MergeLoss {
    pub doc: DocId,
    /// The first block that lost: where "Show" opens the note.
    pub first: BlockId,
    pub format: bool,
    pub place: bool,
    /// This Mac's was the earlier.
    pub ours_lost: bool,
    pub device: String,
}

/// A round's notice of merge losses (losses-said.md part 1, in
/// notices-elsewhere.md's words): one note's in full, several counted;
/// opening the first note at its first block that lost.
pub(crate) fn merge_loss_notice(losses: &[MergeLoss], title: impl Fn(DocId) -> String) -> Option<(String, DocId, BlockId)> {
    let first = losses.first()?;
    let mut notes: Vec<DocId> = Vec::new();
    for l in losses {
        if !notes.contains(&l.doc) {
            notes.push(l.doc);
        }
    }
    if notes.len() > 1 {
        return Some((format!("{} notes were also changed on another device. The later changes were kept.", notes.len()), first.doc, first.first));
    }
    let format = losses.iter().any(|l| l.format);
    let place = losses.iter().any(|l| l.place);
    let what = match (format, place) {
        (true, true) => "Formatting and a paragraph\u{2019}s place",
        (false, true) => "A paragraph\u{2019}s place",
        _ => "Formatting",
    };
    let verb = if format && place { "were" } else { "was" };
    // Ours kept only when every one of them kept ours.
    let kept = if losses.iter().all(|l| !l.ours_lost) { "This Mac\u{2019}s later change was kept." } else { "The later change was kept." };
    let msg = format!("{what} in \u{201C}{}\u{201D} {verb} also changed on {}. {kept}", title(first.doc), first.device);
    Some((msg, first.doc, first.first))
}

/// A note moved here and on another device, and one place lost by clock
/// (`Event::PlaceDropped`). Parents `None`: the top level (or a parent
/// this Mac doesn't have).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlaceLoss {
    pub doc: DocId,
    pub kept_parent: Option<DocId>,
    pub dropped_parent: Option<DocId>,
    /// This Mac's move was the earlier.
    pub ours_lost: bool,
    pub device: String,
}

/// A chat renamed here and on another device, and one name lost by
/// clock: `kept` is its name now (losses-said.md part 4). Drawing only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChatNameLoss {
    pub chat: i64,
    pub kept: String,
    pub dropped: String,
    pub device: String,
}

#[cfg(test)]
thread_local! {
    /// Tests: the round's lock read fails (`after_phone_sync`).
    pub(crate) static LOCK_READ_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A round's notice of lost places (losses-said.md part 2): one note's in
/// full, several counted, opening the first note. When the place that
/// lost was this Mac's under a note `locked` from AI, and the note isn't
/// locked now, the lock words come first, in the same notice, and the
/// third value says it goes ahead of the round's other notices (AI
/// safety first, notices-elsewhere.md). A lock that couldn't be read
/// (`None`) is said as a maybe, also first.
pub(crate) fn place_loss_notice(places: &[PlaceLoss], title: impl Fn(DocId) -> String, locked: impl Fn(DocId) -> Option<bool>) -> Option<(String, DocId, bool)> {
    let first = places.first()?;
    let mut notes: Vec<DocId> = Vec::new();
    let mut left: Vec<DocId> = Vec::new();
    // A lock read that failed: maybe it left one. For an AI lock the doubt
    // is said, never read as "not locked".
    let mut maybe: Vec<DocId> = Vec::new();
    for p in places {
        if !notes.contains(&p.doc) {
            notes.push(p.doc);
        }
        let Some(dropped) = p.dropped_parent.filter(|_| p.ours_lost) else { continue };
        match (locked(dropped), locked(p.doc)) {
            (Some(true), Some(false)) if !left.contains(&p.doc) => left.push(p.doc),
            (None, Some(false) | None) | (Some(true), None) if !maybe.contains(&p.doc) => maybe.push(p.doc),
            _ => {}
        }
    }
    let q = |d: DocId| format!("\u{201C}{}\u{201D}", title(d));
    let lock = match left.as_slice() {
        [] => String::new(),
        [one] => format!("{} is no longer under a note locked from AI. The assistant can read it again. ", q(*one)),
        many => format!("{} notes are no longer under a note locked from AI. The assistant can read them again. ", many.len()),
    };
    let unsure = match maybe.as_slice() {
        [] => String::new(),
        [one] => format!("{} may no longer be under a note locked from AI. Check its lock in the note\u{2019}s menu. ", q(*one)),
        many => format!("{} notes may no longer be under a note locked from AI. Check their locks in each note\u{2019}s menu. ", many.len()),
    };
    let place = if notes.len() > 1 {
        format!("{} notes were also moved on another device. The later places were kept.", notes.len())
    } else {
        let now = if first.ours_lost {
            match first.kept_parent {
                Some(p) => format!("It\u{2019}s now under {}.", q(p)),
                None => "It\u{2019}s now at the top.".into(),
            }
        } else {
            "Its place from this Mac was kept.".into()
        };
        format!("{} was also moved on {}. {now}", q(first.doc), first.device)
    };
    Some((format!("{lock}{unsure}{place}"), first.doc, !left.is_empty() || !maybe.is_empty()))
}

/// Up to this many notes' lost titles are said one by one; more are
/// counted, with the list behind a click.
pub(crate) const TITLES_ONE_BY_ONE: usize = 3;

/// A round's notice of lost titles: the note it opens, its words, and
/// (for many) the list a click shows.
#[derive(Debug, PartialEq)]
pub(crate) struct TitleLoss {
    pub doc: DocId,
    pub msg: String,
    pub list: Vec<String>,
}

/// One note renamed here and on `device`.
pub(crate) fn renamed_both(kept: &str, dropped: &str, device: &str) -> String {
    format!("Renamed here and on {device}: \u{201C}{kept}\u{201D} was kept, \u{201C}{dropped}\u{201D} was dropped.")
}

/// A failed round in words for the card's details: a full disk (here,
/// or the hub's, which is on this Mac too) in its own sentence.
pub(crate) fn round_error(e: &learning_skills_sync::SyncError) -> String {
    if learning_skills_sync::is_disk_full(e) { learning_skills_engine::DISK_FULL.into() } else { e.to_string() }
}

/// The error the card shows: the Mac's own last round's, else its full
/// disk if the hub refused a device for it (the same disk).
pub(crate) fn card_error(own: Option<&str>, refused: &[String]) -> Option<String> {
    own.map(str::to_string).or_else(|| (!refused.is_empty()).then(|| learning_skills_engine::DISK_FULL.into()))
}

/// The line under it naming the devices the full disk refused.
pub(crate) fn others_couldnt_sync(refused: &[String]) -> Option<String> {
    match refused {
        [] => None,
        [a] => Some(format!("{a} couldn\u{2019}t sync either.")),
        [a, b] => Some(format!("{a} and {b} couldn\u{2019}t sync either.")),
        _ => Some("Your other devices couldn\u{2019}t sync either.".into()),
    }
}

/// What the card says for the last round's error.
pub(crate) fn card_words(error: &str) -> &'static str {
    if error == learning_skills_engine::DISK_FULL { learning_skills_engine::DISK_FULL } else { LAST_SYNC_FAILED }
}

fn run_round(hub: learning_skills_hub::SharedHub) -> Result<Round, String> {
    let conn = persistence::open().map_err(|e| e.to_string())?;
    let report = sync_once(&conn, &LocalWithAssets { hub, assets: persistence::assets_dir() }).map_err(|e| round_error(&e))?;
    let mut round = Round { disk_full: report.files.disk_full, ..Round::default() };
    let id_of = |uid: &str| -> Option<DocId> {
        conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get::<_, i64>(0)).ok().map(|id| DocId(id as u64))
    };
    for e in report.events {
        match e {
            Event::NotesChanged(uids) => round.changed |= !uids.is_empty(),
            Event::Restored { .. } => round.changed = true,
            Event::TitleDropped { uid, kept, dropped, device } => {
                round.changed = true;
                if let Some(id) = id_of(&uid) {
                    round.titles.push((id, kept, dropped, device));
                }
            }
            // A phone's picture arrived: a note showing it redraws.
            Event::AssetReady { .. } => round.changed = true,
            Event::BodyFrom { uid, device } => {
                if let Some(id) = id_of(&uid) {
                    round.from.push((id, device));
                }
            }
            Event::StudyChanged => round.study = true,
            // A pulled lock (or move) cut the saved chats, in the apply's
            // transaction: the open chat is cut on the main thread after.
            Event::ChatsCut { by_move } => round.chats_cut = cut_kind(round.chats_cut, by_move),
            // What a merge kept by clock (losses-said.md part 1): said
            // after the round; its note's change came already.
            Event::MergeLost { uid, blocks, ours_lost, device } => {
                if let (Some(doc), Some(&(first, _))) = (id_of(&uid), blocks.first()) {
                    let has = |k: learning_skills_sync::merge::Lost| blocks.iter().any(|(_, l)| *l == k);
                    let (format, place) = (has(learning_skills_sync::merge::Lost::Format), has(learning_skills_sync::merge::Lost::Place));
                    round.merge_lost.push(MergeLoss { doc, first: BlockId(first as u64), format, place, ours_lost, device });
                }
            }
            // A note's place that lost (losses-said.md part 2): said after
            // the round; the tree is replayed already.
            Event::PlaceDropped { uid, kept_parent, dropped_parent, ours_lost, device } => {
                if let Some(doc) = id_of(&uid) {
                    let parent = |u: Option<String>| u.as_deref().and_then(id_of);
                    round.places.push(PlaceLoss { doc, kept_parent: parent(kept_parent), dropped_parent: parent(dropped_parent), ours_lost, device });
                }
            }
            // A chat's name that lost (losses-said.md part 4): said in its
            // header; the chat's later name is kept already.
            Event::ChatTitleDropped { chat, kept, dropped, device } => {
                if let Ok(id) = conn.query_row("SELECT id FROM chats WHERE uid = ?", [&chat], |r| r.get::<_, i64>(0)) {
                    round.chat_names.push(ChatNameLoss { chat: id, kept, dropped, device });
                }
            }
            // A move took notes out from under a locked one: the notice
            // after the round (lock-left-by-move.md part 2). One opened by
            // his own unlock there isn't in `moved`: nothing new to say.
            Event::NotesOpened { notes, moved } => add_opened(&mut round, &notes, &moved, &id_of),
            Event::Conflict { uid, block, device } => {
                let row: Option<(i64, String)> = conn
                    .query_row("SELECT id, title FROM cards WHERE uid = ?", [&uid], |r| Ok((r.get(0)?, r.get(1)?)))
                    .ok();
                if let Some((id, title)) = row {
                    round.conflicts.push((DocId(id as u64), title, BlockId(block as u64), device));
                }
            }
        }
    }
    Ok(round)
}

/// Start the server (its id and port remembered in meta) and the ticker
/// that wakes the Mac's sync every few seconds; a phone's push wakes it at
/// once.
/// A hub for tests: on 127.0.0.1, not advertised, with no sync loop.
#[cfg(test)]
pub(crate) fn test_hub() -> PhoneHub {
    let conn = persistence::open().expect("the temporary library");
    let mut o = Options::new(persistence::db_path(), "Test Mac", &log::new_uid(), &log::library_id(&conn));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).expect("the hub starts");
    PhoneHub { server, _task: Task::ready(()), syncing: false, again: false, error: None, unencrypted: None, pairing: None }
}

/// The hub, the sender of its rounds' ticks, and where its wakes come.
#[allow(clippy::type_complexity)]
fn start_server(relay: crate::ai_relay::MacRelay) -> std::io::Result<(HubServer, Option<String>, async_channel::Sender<()>, async_channel::Receiver<()>)> {
    let conn = persistence::open().map_err(|e| std::io::Error::other(e.to_string()))?;
    let hub_id = match persistence::read_meta(META_ID) {
        Some(id) => id,
        None => {
            let id = log::new_uid();
            persistence::write_meta(META_ID, &id);
            id
        }
    };
    let name = log::device_name(&conn);
    let library_id = log::library_id(&conn);
    let (tx, rx) = async_channel::unbounded::<()>();
    let relay: std::sync::Arc<dyn learning_skills_net::relay::AiRelay> = std::sync::Arc::new(relay);
    let options = |tls: Option<learning_skills_net::TlsOptions>| {
        let mut o = Options::new(persistence::db_path(), &name, &hub_id, &library_id);
        o.port = persistence::read_meta(META_PORT).and_then(|p| p.parse().ok()).unwrap_or(0);
        // Tests never serve on the network or advertise over Bonjour.
        #[cfg(test)]
        {
            o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
            o.advertise = false;
        }
        o.ai = Some(relay.clone());
        let on_push = tx.clone();
        o.on_push = Box::new(move || {
            let _ = on_push.try_send(());
        });
        o.tls = tls;
        o
    };
    // TLS beside HTTP (hub-tls step 4). If its key can't be had (a
    // Keychain that says no), sync goes on over HTTP as before, and no new
    // key is made: that would change this Mac's identity.
    let (server, unencrypted) = match HubServer::start(options(Some(tls_options()))) {
        Ok(server) => (server, None),
        Err(e) => {
            eprintln!("learning-skills-app: sync with iPhone starts without encryption: {e}");
            (HubServer::start(options(None))?, Some(unencrypted_words(&e)))
        }
    };
    persistence::write_meta(META_PORT, &server.port.to_string());
    if let Some(port) = server.tls_port {
        persistence::write_meta(META_TLS_PORT, &port.to_string());
    }
    Ok((server, unencrypted, tx, rx))
}

/// The card's line when the hub runs without TLS.
fn unencrypted_words(e: &std::io::Error) -> String {
    if !learning_skills_net::is_key_error(e) {
        return format!("Sync with iPhone isn\u{2019}t encrypted: its encrypted connection didn\u{2019}t start ({e}).");
    }
    let reason = match e.kind() {
        std::io::ErrorKind::InvalidData => "what\u{2019}s kept for its key isn\u{2019}t a key".to_string(),
        _ => e.to_string(),
    };
    format!("Sync with iPhone isn\u{2019}t encrypted: {reason}. Your Mac couldn\u{2019}t read its key from the Keychain.")
}

/// The hub's TLS: its key in this Mac's Keychain (`hub_key`); in tests
/// and throwaway runs a file in their own folder, never the Keychain. The
/// port it had before, where it's free.
fn tls_options() -> learning_skills_net::TlsOptions {
    let in_file = || learning_skills_net::TlsOptions::new(persistence::app_dir().join("hub-key.der"));
    #[cfg(all(target_os = "macos", not(test)))]
    let mut t = if crate::sandbox::on() { in_file() } else { learning_skills_net::TlsOptions::in_store(std::sync::Arc::new(crate::hub_key::Keychain)) };
    #[cfg(any(not(target_os = "macos"), test))]
    let mut t = in_file();
    t.port = persistence::read_meta(META_TLS_PORT).and_then(|p| p.parse().ok()).unwrap_or(0);
    t
}

pub(crate) fn ago(ts: Option<i64>) -> String {
    let Some(ts) = ts else { return "never synced".into() };
    let s = (persistence::now() - ts).max(0);
    match s {
        0..60 => "seen just now".into(),
        60..3600 => format!("seen {} min ago", s / 60),
        3600..86400 => format!("seen {} h ago", s / 3600),
        _ => format!("seen {} days ago", s / 86400),
    }
}

/// Said where a list of paired iPhones would be, when there's none.
pub const NO_PHONE: &str = "No iPhone paired yet.";

/// One paired iPhone, drawn the same in the card and in Settings: its
/// name, when it was last seen, and its Remove button.
pub fn paired_row(name: impl Into<SharedString>, seen: impl Into<SharedString>, remove: Stateful<Div>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(4.))
        .child(icon("smartphone", 14., color::muted_foreground()))
        .child(div().flex_1().min_w_0().text_size(px(crate::design::shape::ui_text())).overflow_hidden().text_ellipsis().child(name.into()))
        .child(div().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(seen.into()))
        .child(remove)
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    crate::design::button::button(id, label, if primary { crate::design::button::Kind::Primary } else { crate::design::button::Kind::Secondary }, true)
}

/// The "Sync with iPhone" card, while it's open.
pub fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if !ws.phone_panel {
        return None;
    }
    let on = ws.sh(cx).phone_hub.is_some();
    let muted = |s: String| div().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(s);
    let mut card = crate::design::dialog::surface("phone-card")
        .w(px(CARD_W))
        .p(px(16.))
        .gap(px(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon("smartphone", 16., color::foreground()))
                .child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Sync with iPhone"))
                .child(if crate::sandbox::on() {
                    muted("Off in a test run".into()).into_any_element()
                } else {
                    button("phone-switch", if on { "Turn Off" } else { "Turn On" }, !on)
                        .on_click(cx.listener(move |ws, _, _, cx| ws.set_phone_hub(!on, cx)))
                        .into_any_element()
                }),
        );
    match &ws.sh(cx).phone_hub {
        None => {
            card = card.child(muted(PHONE_OFF.into()));
        }
        Some(h) => {
            let addr = lan_address().map_or_else(|| format!("port {}", h.server.port), |ip| format!("{ip}:{}", h.server.port));
            // Devices this Mac's full disk refused (the hub's own record).
            let refused = h.server.disk_full_devices();
            card = card
                .child(muted(PHONE_ON.into()))
                .when_some(h.unencrypted.clone(), |d, why| {
                    d.child(div().id("phone-unencrypted").text_size(px(crate::design::shape::ui_small())).text_color(color::destructive()).child(why))
                })
                .when_some(card_error(h.error.as_deref(), &refused), |d, e| {
                    // The address is for whoever helps: in the details.
                    let details = crate::feedback::details("The last sync didn\u{2019}t finish", &format!("{e} (this Mac at {addr})"));
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().text_size(px(crate::design::shape::ui_small())).text_color(color::destructive()).child(card_words(&e)))
                            // Beside an error it's a link, as everywhere else.
                            .child(
                                div()
                                    .id("phone-copy-details")
                                    .debug_selector(|| "phone-copy-details".into())
                                    .flex_none()
                                    .text_size(px(crate::design::shape::ui_small()))
                                    .text_color(color::link())
                                    .cursor_pointer()
                                    .child("Copy Details")
                                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(details.clone()))),
                            ),
                    )
                
                })
                .when_some(others_couldnt_sync(&refused), |d, line| {
                    d.child(div().id("phone-disk-full-others").text_size(px(crate::design::shape::ui_small())).text_color(color::destructive()).child(line))
                });
            let devices: Vec<PairedDevice> = h.server.devices();
            let pair_button = |cx: &mut Context<Workspace>| {
                div().flex().child(button("phone-pair", "Pair an iPhone\u{2026}", true).on_click(cx.listener(|ws, _, _, cx| ws.pair_phone(cx))))
            };
            card = match pair_state(h.server.code(), h.pairing.as_deref(), &devices) {
                PairState::Code(code, left) => card.child(muted(CODE_HOW.into())).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(28.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{} {}", &code[..3], &code[3..])),
                        )
                        .child(div().flex_1().min_w_0().child(muted(code_left(left))))
                        .child(button("phone-cancel-code", "Cancel", false).on_click(cx.listener(|ws, _, _, cx| ws.cancel_pairing_code(cx)))),
                ),
                PairState::Expired => card.child(muted(CODE_EXPIRED.into())).child(pair_button(cx)),
                PairState::Paired(name) => card
                    .child(div().text_size(px(crate::design::shape::ui_text())).text_color(color::foreground()).child(paired_with(&name)))
                    .child(pair_button(cx)),
                PairState::Idle => card.child(pair_button(cx)),
            };
            if devices.is_empty() {
                card = card.child(muted(NO_PHONE.into()));
            } else {
                let rows = devices.into_iter().enumerate().map(|(i, d)| {
                    let id = d.device_id.clone();
                    let name = d.name.clone();
                    paired_row(d.name, ago(d.last_seen), button(("phone-remove", i), "Remove", false).on_click(cx.listener(move |ws, _, window, cx| crate::settings_overlay::ask_remove_phone(ws, id.clone(), &name, window, cx))))
                });
                card = card.child(div().flex().flex_col().children(rows));
            }
        }
    }
    card = card.child(
        div()
            .text_size(px(crate::design::shape::ui_caption()))
            .text_color(alpha(color::muted_foreground(), 0.8))
            .child("Plain HTTP on your local network for now: notes travel unencrypted on the Wi-Fi. Encryption comes before sync beyond your home network."),
    );
    Some(
        div()
            .absolute()
            .inset_0()
            .bg(color::scrim())
            .flex()
            .items_start()
            .justify_center()
            .pt(px(96.))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, _, cx| ws.toggle_phone_panel(cx)))
            .child(card)
            .into_any_element(),
    )
}

/// What a round does to the open note.
#[derive(Debug, PartialEq)]
pub(crate) enum OpenNote {
    /// Nothing to do: unchanged on disk (the editor keeps whatever was
    /// typed since the save; it's saved as usual).
    Keep,
    /// Changed elsewhere, and not typed into here since the save: shown.
    Show(learning_skills_core::Document),
    /// Changed elsewhere *and* typed into here: the two merged as a sync
    /// merges (a paragraph changed on both keeps both, "↳ also edited
    /// on …"), with the ids of those added paragraphs. To be shown, saved
    /// and synced.
    Merged(learning_skills_core::Document, Vec<BlockId>),
    /// Deleted elsewhere.
    Gone,
    /// Deleted elsewhere while typed into here: the typing is kept as a
    /// new note (`keep_as_new_note`).
    GoneWhileEdited,
}

/// The editor's note, typed into while another device deleted it, as a
/// new note (`Library::create_note`: a new uid) with its title and
/// blocks, under `parent` if that's still there (else at the top). The
/// deleted one stays deleted. Marked dirty, to be saved.
pub(crate) fn keep_as_new_note(lib: &mut learning_skills_core::Library, parent: Option<DocId>, ours: &learning_skills_core::Document) -> Option<DocId> {
    let parent = parent.filter(|&p| lib.contains(p));
    let id = lib.create_note(ours.title.text.clone(), parent)?;
    let d = lib.get_mut(id)?;
    d.blocks = ours.blocks.clone();
    lib.mark_dirty(id);
    Some(id)
}

/// The open note after a round. `base` is the note as it was last saved
/// (before the round), `ours` the editor's, `edited` whether it was typed
/// into since that save, `theirs` the note on disk now (`None`: deleted),
/// `device` where its change came from.
pub(crate) fn open_note_after_round(
    base: Option<&learning_skills_core::Document>,
    ours: &learning_skills_core::Document,
    edited: bool,
    theirs: Option<&learning_skills_core::Document>,
    device: &str,
) -> OpenNote {
    use learning_skills_store::{blocks_from_rows, rows_of};
    let same = |a: &learning_skills_core::Document, b: &learning_skills_core::Document| a.title == b.title && a.blocks == b.blocks;
    let Some(theirs) = theirs else {
        return if edited { OpenNote::GoneWhileEdited } else { OpenNote::Gone };
    };
    if !edited {
        return if same(theirs, ours) { OpenNote::Keep } else { OpenNote::Show(theirs.clone()) };
    }
    let Some(base) = base else { return OpenNote::Keep };
    if same(theirs, base) {
        return OpenNote::Keep;
    }
    // Ours is the later side: an edit in progress (as the phone's editor
    // merges, `Engine::set_markdown_since`).
    let (rows, twins) = learning_skills_sync::merge::merge(&rows_of(&base.blocks), &rows_of(&ours.blocks), &rows_of(&theirs.blocks), "2", "1", device);
    let mut merged = theirs.clone();
    merged.blocks = blocks_from_rows(rows);
    if ours.title != base.title {
        merged.title = ours.title.clone();
    }
    OpenNote::Merged(merged, twins.into_iter().map(|b| BlockId(b as u64)).collect())
}

/// The card's line while sync with iPhone is on (the address is in Copy
/// Details).
pub(crate) const PHONE_ON: &str = "Your notes sync over this Wi-Fi.";

/// The card's line while sync with iPhone is off.
pub(crate) const PHONE_OFF: &str = "Off. Turn it on to sync your notes with your iPhone over this Wi-Fi.";

/// Above a pairing code: where to type it (the iPhone's own button).
pub(crate) const CODE_HOW: &str = "On your iPhone, open Robora and choose Pair with my Mac, then type this code.";

/// Beside a pairing code, `left` seconds before it expires.
pub(crate) fn code_left(left: u64) -> String {
    format!("This code works for {}:{:02}", left / 60, left % 60)
}

/// A code that ran out unused.
pub(crate) const CODE_EXPIRED: &str = "This code has expired.";

/// A code that paired.
pub(crate) fn paired_with(name: &str) -> String {
    format!("Paired with {name}")
}

/// Sync with iPhone couldn't start (its details are behind Copy details).
pub(crate) const START_FAILED: &str = "Sync with iPhone couldn\u{2019}t start. Your notes on this Mac are unchanged.";

/// The last round failed (Copy details has why).
pub(crate) const LAST_SYNC_FAILED: &str = "The last sync didn\u{2019}t finish. Your notes are unchanged; it tries again shortly.";

#[cfg(test)]
mod words_tests {
    /// The string literals in `src`'s code before its tests.
    fn literals(src: &str) -> Vec<String> {
        let code = src.split("#[cfg(test)]").next().unwrap_or(src);
        let (mut out, mut cur, mut inside, mut esc) = (Vec::new(), String::new(), false, false);
        let mut prev = ' ';
        for c in code.chars() {
            if inside {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    inside = false;
                    out.push(std::mem::take(&mut cur));
                    continue;
                }
                cur.push(c);
            } else if c == '"' && prev != '\'' {
                inside = true;
            }
            prev = c;
        }
        out
    }

    /// The Mac says "iPhone" (owner, 2026-12-20): no "phone" or "phones"
    /// as a word left in what these files show. Ids such as
    /// "phone-switch" aren't words people read.
    #[test]
    fn the_mac_says_iphone() {
        let files = [
            ("phone.rs", include_str!("phone.rs")),
            ("app.rs", include_str!("app.rs")),
            ("settings_overlay.rs", include_str!("settings_overlay.rs")),
            ("welcome.rs", include_str!("welcome.rs")),
            ("main.rs", include_str!("main.rs")),
            ("sidebar.rs", include_str!("sidebar.rs")),
        ];
        let mut found = Vec::new();
        for (name, src) in files {
            for lit in literals(src) {
                let words = lit.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'));
                if words.map(str::to_lowercase).any(|w| w == "phone" || w == "phones") {
                    found.push(format!("{name}: {lit}"));
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
        assert!(super::PHONE_OFF.contains("your iPhone"));
        assert_eq!(crate::app::delete_detail(true), "This can\u{2019}t be undone. It\u{2019}s deleted on your iPhone too.");
    }

    /// A full disk is said in one plain sentence on the card, by its
    /// SQLite code (not the words), and the hub's full disk the same.
    #[test]
    fn a_full_disk_is_said_plainly_on_the_card() {
        use learning_skills_sync::{HUB_DISK_FULL, SyncError, TransportError};
        let full = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL), None);
        let words = super::round_error(&SyncError::Store(full));
        assert_eq!(words, learning_skills_engine::DISK_FULL);
        assert_eq!(super::card_words(&words), "Your disk is full, so syncing stopped. Nothing was lost; it goes on once there\u{2019}s space.");
        assert_eq!(super::round_error(&SyncError::Transport(TransportError::Permanent(HUB_DISK_FULL.into()))), learning_skills_engine::DISK_FULL);
        // Anything else: the card's usual line, the error in the details.
        let other = super::round_error(&SyncError::Transport(TransportError::Permanent("something else".into())));
        assert_eq!(other, "something else");
        assert_eq!(super::card_words(&other), super::LAST_SYNC_FAILED);
    }

    /// A device the Mac's full disk refused: the card says the full disk
    /// even when the Mac's own round went through, and names it.
    #[test]
    fn the_card_names_the_devices_the_full_disk_refused() {
        use super::{card_error, others_couldnt_sync};
        let (one, two) = (vec!["SYNC TEST iPhone".to_string()], vec!["SYNC TEST iPad".to_string(), "SYNC TEST iPhone".to_string()]);
        assert_eq!(card_error(None, &[]), None);
        assert_eq!(card_error(None, &one).as_deref(), Some(learning_skills_engine::DISK_FULL));
        assert_eq!(card_error(Some("other"), &one).as_deref(), Some("other"), "the Mac's own error first");
        assert_eq!(others_couldnt_sync(&[]), None);
        assert_eq!(others_couldnt_sync(&one).as_deref(), Some("SYNC TEST iPhone couldn\u{2019}t sync either."));
        assert_eq!(others_couldnt_sync(&two).as_deref(), Some("SYNC TEST iPad and SYNC TEST iPhone couldn\u{2019}t sync either."));
        let three = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(others_couldnt_sync(&three).as_deref(), Some("Your other devices couldn\u{2019}t sync either."));
    }

    /// mac-pairing-words.md: one idea a line, the iPhone's own button
    /// named, and Title Case on the buttons.
    #[test]
    fn the_phone_card_speaks_plainly() {
        assert_eq!(super::PHONE_ON, "Your notes sync over this Wi-Fi.");
        assert_eq!(super::PHONE_OFF, "Off. Turn it on to sync your notes with your iPhone over this Wi-Fi.");
        assert_eq!(super::CODE_HOW, "On your iPhone, open Robora and choose Pair with my Mac, then type this code.");
        assert_eq!(super::code_left(299), "This code works for 4:59");
        assert_eq!(super::code_left(5), "This code works for 0:05");
        assert_eq!(super::CODE_EXPIRED, "This code has expired.");
        assert_eq!(super::paired_with("Sam\u{2019}s iPhone"), "Paired with Sam\u{2019}s iPhone");
        // Built here, so this test's own text doesn't match.
        let src = include_str!("phone.rs");
        for b in [format!("{{ \"Turn {}\" }} else {{ \"Turn {}\" }}", "Off", "On"), format!(".child(\"Copy {}\")", "Details")] {
            assert!(src.contains(&b), "the card's words: {b}");
        }
        // A paired iPhone is drawn once, here, for the card and Settings.
        let settings = include_str!("settings_overlay.rs");
        assert!(settings.contains("crate::phone::paired_row(") && settings.contains("crate::phone::NO_PHONE"), "Settings uses the card's row");
        assert!(!settings.contains(&format!("No iPhone paired {}", "yet")), "the line is said in one place");
        // Copy Details beside the error is a link, as in the other five places.
        assert!(!src.contains(&format!("button(\"phone-copy-{}\"", "details")), "Copy Details is a link, not a button");
        let welcome = include_str!("welcome.rs");
        assert!(welcome.contains("choose **Turn On**, then **Pair an iPhone\\u{2026}**. On your iPhone, choose **Pair with my Mac** and type the code."));
        assert!(!welcome.contains("pick this Mac from the list"), "a single Mac skips the list");
        for s in [super::START_FAILED, super::LAST_SYNC_FAILED] {
            assert!(s.contains("unchanged"), "says what was kept: {s}");
        }
    }
}

#[cfg(test)]
mod pair_state_tests {
    use super::{PairState, pair_state};
    use learning_skills_net::pairing::PairedDevice;

    fn dev(id: &str, name: &str) -> PairedDevice {
        PairedDevice { device_id: id.into(), name: name.into(), paired_at: 0, last_seen: None }
    }

    /// While a code shows, it's the code; once it's gone, a new device
    /// means it paired, and none means the code ran out.
    #[test]
    fn a_code_ends_paired_or_expired() {
        let before = vec!["a".to_string()];
        let devices = [dev("a", "Old iPhone")];
        assert_eq!(pair_state(Some(("123456".into(), 30)), Some(&before), &devices), PairState::Code("123456".into(), 30));
        assert_eq!(pair_state(None, Some(&before), &devices), PairState::Expired);
        let now = [dev("a", "Old iPhone"), dev("b", "Sam\u{2019}s iPhone")];
        assert_eq!(pair_state(None, Some(&before), &now), PairState::Paired("Sam\u{2019}s iPhone".into()));
        assert_eq!(pair_state(None, None, &now), PairState::Idle, "no code asked for (or cancelled)");
    }
}

#[cfg(test)]
mod open_note_tests {
    use super::{OpenNote, keep_as_new_note, open_note_after_round};
    use learning_skills_core::format::markdown::from_markdown;
    use learning_skills_core::{Block, BlockId, BlockKind, DocId, Document, Library, RichText};
    use learning_skills_hub::testing::{FakeTransport, fake_hub};
    use learning_skills_store::{log, read_library, save_changes_in, save_note_in, write_meta_in};
    use learning_skills_sync::sync_once;
    use rusqlite::Connection;

    fn para(id: u64, text: &str) -> Block {
        let mut b = Block::new(BlockId(id), BlockKind::Text);
        b.text = RichText::plain(text);
        b
    }

    fn doc(blocks: Vec<Block>) -> Document {
        Document { title: RichText::plain("A"), blocks, ..Document::default() }
    }

    fn texts(d: &Document) -> Vec<String> {
        d.blocks.iter().map(|b| b.text.text.clone()).collect()
    }

    /// The note as it was saved before the round, as the editor has it
    /// now ("xyz" typed since), and as the round left it on disk.
    fn result(base: &Document, ours: &Document, theirs: Option<&Document>) -> OpenNote {
        open_note_after_round(Some(base), ours, base.blocks != ours.blocks, theirs, "Phone")
    }

    #[test]
    fn typing_survives_a_round_that_changed_another_note() {
        let base = doc(vec![para(1, "one"), para(2, "two")]);
        let ours = doc(vec![para(1, "one xyz"), para(2, "two")]);
        // The open note on disk is as it was saved: the round changed B.
        assert_eq!(result(&base, &ours, Some(&base)), OpenNote::Keep, "the editor keeps \"xyz\"");
    }

    #[test]
    fn typing_and_a_change_from_elsewhere_to_the_open_note_are_merged() {
        let base = doc(vec![para(1, "one"), para(2, "two")]);
        let ours = doc(vec![para(1, "one xyz"), para(2, "two")]);
        let theirs = doc(vec![para(1, "one"), para(2, "two from the phone")]);
        match result(&base, &ours, Some(&theirs)) {
            OpenNote::Merged(d, twins) => {
                assert_eq!(texts(&d), ["one xyz", "two from the phone"]);
                assert!(twins.is_empty());
            }
            other => panic!("not merged: {other:?}"),
        }
    }

    #[test]
    fn the_same_paragraph_typed_here_and_changed_elsewhere_keeps_both() {
        let base = doc(vec![para(1, "one")]);
        let ours = doc(vec![para(1, "one xyz")]);
        let theirs = doc(vec![para(1, "one from the phone")]);
        match result(&base, &ours, Some(&theirs)) {
            OpenNote::Merged(d, twins) => {
                let t = texts(&d);
                assert_eq!(t[0], "one xyz", "ours stays in place");
                assert!(t[1].contains("also edited on Phone") && t[1].contains("one from the phone"), "{t:?}");
                assert_eq!(twins.len(), 1);
            }
            other => panic!("not merged: {other:?}"),
        }
    }

    #[test]
    fn not_typed_into_the_disk_version_is_shown_as_before() {
        let base = doc(vec![para(1, "one")]);
        let theirs = doc(vec![para(1, "one from the phone")]);
        assert_eq!(result(&base, &base, Some(&theirs)), OpenNote::Show(theirs.clone()));
        assert_eq!(result(&base, &base, Some(&base)), OpenNote::Keep);
        assert_eq!(result(&base, &base, None), OpenNote::Gone);
    }

    #[test]
    fn typing_in_a_note_deleted_elsewhere_is_not_dropped() {
        let base = doc(vec![para(1, "one")]);
        let ours = doc(vec![para(1, "one xyz")]);
        assert_eq!(result(&base, &ours, None), OpenNote::GoneWhileEdited);
    }

    #[test]
    fn the_typing_becomes_a_new_note_under_the_same_parent_or_at_the_top() {
        let mut lib = Library::new();
        let parent = lib.add_for_tests("Parent", None);
        let ours = doc(vec![para(1, "one xyz"), para(2, "two")]);
        let id = keep_as_new_note(&mut lib, Some(parent), &ours).expect("a new note");
        assert_eq!(lib.parent(id), Some(parent));
        let d = lib.get(id).unwrap();
        assert_eq!((d.title.text.as_str(), texts(d)), ("A", vec!["one xyz".to_string(), "two".to_string()]));
        assert!(lib.is_dirty(id), "to be saved");

        lib.remove(parent);
        let id = keep_as_new_note(&mut lib, Some(parent), &ours).expect("a new note");
        assert_eq!(lib.parent(id), None, "the parent's gone too: at the top");
    }

    /// A picture this Mac wrote itself (a pack's) is already in its own
    /// hub, which serves the same folder: one round marks it pushed, and
    /// it isn't tried again every few seconds.
    #[test]
    fn a_round_marks_a_picture_the_mac_already_holds_as_pushed() {
        let _dir = crate::persistence::TestDir::new("own-hub-picture");
        // Open first, as at a pack's import: opening takes in the files
        // already there as the hub's.
        let conn = crate::persistence::open().unwrap();
        log::enable_sync(&conn, Some("lib-own")).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        ::image::RgbaImage::new(3, 2).write_to(&mut png, ::image::ImageFormat::Png).unwrap();
        let src = crate::editor::image::store_image(&png.into_inner(), "png", Some("pack")).unwrap();
        learning_skills_store::assets::record_added(&conn, &src).unwrap();
        let pushed = || learning_skills_store::assets::get(&conn, &src).unwrap().expect("recorded").pushed;
        assert!(!pushed());
        let storage = learning_skills_hub::SqliteStorage::open(&crate::persistence::db_path()).unwrap();
        let hub = std::sync::Arc::new(std::sync::Mutex::new(learning_skills_hub::Hub::new(Box::new(storage), "local", "lib-own")));
        super::run_round(hub).unwrap();
        assert!(pushed(), "the hub has it: pushed");
        assert!(crate::persistence::assets_dir().join(&src).is_file(), "and the file is untouched");
    }

    // ---- end to end: two devices, a hub, the real save and sync ----

    struct Device {
        conn: Connection,
        t: FakeTransport,
        clock: i64,
    }

    impl Device {
        fn new(hub: &learning_skills_hub::SharedHub, name: &str) -> Device {
            let conn = learning_skills_store::open_in_memory().unwrap();
            write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
            log::enable_sync(&conn, Some("lib-1")).unwrap();
            Device { conn, t: FakeTransport::new(hub.clone()), clock: 1000 }
        }
        fn lib(&self) -> Library {
            read_library(&self.conn).unwrap()
        }
        fn save(&mut self, mut lib: Library) {
            self.clock += 1;
            save_changes_in(&self.conn, &mut lib, self.clock).unwrap();
        }
        fn sync(&self) {
            sync_once(&self.conn, &self.t).unwrap();
        }
        fn id(&self, title: &str) -> DocId {
            let lib = self.lib();
            lib.roots().iter().copied().find(|&id| lib.get(id).is_some_and(|d| d.title.text == title)).expect(title)
        }
    }

    /// The Mac types into A while a round brings the phone's change to A's
    /// other paragraph: after the Mac saves the merge and syncs again,
    /// both devices have both changes.
    #[test]
    fn end_to_end_the_typing_and_the_phone_s_change_reach_both_devices() {
        let hub = fake_hub("lib-1");
        let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
        let mut lib = mac.lib();
        let a = lib.add_with_slug("A", None, "a-note").unwrap();
        lib.get_mut(a).unwrap().blocks = from_markdown("one\n\ntwo");
        lib.mark_dirty(a);
        mac.save(lib);
        mac.sync();
        phone.sync();

        // The Mac's state when its round starts: A saved (the base).
        let mac_lib = mac.lib();
        let base = mac_lib.get(a).unwrap().clone();
        // The phone edits the second paragraph and syncs.
        let mut plib = phone.lib();
        let pa = phone.id("A");
        plib.get_mut(pa).unwrap().blocks[1].text = RichText::plain("two from the phone");
        plib.mark_dirty(pa);
        phone.save(plib);
        phone.sync();
        // Meanwhile "xyz" is typed on the Mac; then its round runs.
        let mut ours = base.clone();
        ours.blocks[0].text = RichText::plain("one xyz");
        mac.sync();
        let disk = mac.lib();

        let mut mac_lib = disk;
        match open_note_after_round(Some(&base), &ours, true, mac_lib.get(a), "Phone") {
            OpenNote::Merged(merged, _) => {
                mac_lib.set_doc(a, merged);
                mac.clock += 1;
                save_note_in(&mac.conn, &mut mac_lib, a, mac.clock).unwrap();
            }
            other => panic!("the Mac's typing was dropped: {other:?}"),
        }
        mac.sync();
        phone.sync();
        let want = ["one xyz", "two from the phone"];
        assert_eq!(texts(mac.lib().get(a).unwrap()), want, "on the Mac");
        assert_eq!(texts(phone.lib().get(pa).unwrap()), want, "on the phone");
    }

    /// The phone deletes A while "xyz" is typed into it on the Mac: after
    /// the round, the typing is a new note on both devices, and A stays
    /// deleted.
    #[test]
    fn end_to_end_typing_in_a_note_deleted_on_the_phone_becomes_a_new_note() {
        let hub = fake_hub("lib-1");
        let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
        let mut lib = mac.lib();
        let a = lib.add_with_slug("A", None, "a-note").unwrap();
        lib.get_mut(a).unwrap().blocks = from_markdown("one\n\ntwo");
        lib.mark_dirty(a);
        mac.save(lib);
        let old_uid: String = mac.conn.query_row("SELECT uid FROM cards WHERE id = ?", [a.0 as i64], |r| r.get(0)).unwrap();
        mac.sync();
        phone.sync();

        let before = mac.lib();
        let base = before.get(a).unwrap().clone();
        let parent = before.parent(a);
        let mut plib = phone.lib();
        let pa = phone.id("A");
        plib.remove(pa);
        phone.save(plib);
        phone.sync();
        let mut ours = base.clone();
        ours.blocks[0].text = RichText::plain("one xyz");
        mac.sync();

        let mut disk = mac.lib();
        assert_eq!(open_note_after_round(Some(&base), &ours, true, disk.get(a), "Phone"), OpenNote::GoneWhileEdited);
        let new = keep_as_new_note(&mut disk, parent, &ours).expect("kept as a new note");
        mac.save(disk);
        mac.sync();
        phone.sync();

        for (name, d) in [("Mac", &mac), ("phone", &phone)] {
            let lib = d.lib();
            let id = d.id("A");
            assert_eq!(texts(lib.get(id).unwrap()), ["one xyz", "two"], "on the {name}");
            let uid: String = d.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap();
            assert_ne!(uid, old_uid, "a new note on the {name}");
            let old: i64 = d.conn.query_row("SELECT count(*) FROM cards WHERE uid = ?", [&old_uid], |r| r.get(0)).unwrap();
            assert_eq!(old, 0, "A stays deleted on the {name}");
        }
        assert!(mac.lib().contains(new));
    }
}

#[cfg(test)]
mod debug_tests {
    use super::PairState;

    /// A pairing code is a secret while it works: a log line or a panic
    /// carrying the state never shows it.
    #[test]
    fn a_pairing_state_never_prints_its_code() {
        let shown = format!("{:?} {:#?}", PairState::Code("482913".into(), 290), PairState::Code("482913".into(), 290));
        assert!(!shown.contains("482913") && shown.contains("290"), "{shown}");
        assert_eq!(format!("{:?}", PairState::Paired("Sam's iPhone".into())), "Paired(\"Sam's iPhone\")");
    }
}
