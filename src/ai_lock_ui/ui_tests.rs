//! The lock's real menu items and row title, drawn in a test window around
//! a small host with a temporary library (a Workspace in a test uses
//! `persistence::TestDir`, never the real library; this host is smaller).

use super::*;
use gpui::{Bounds, Entity, Modifiers, Pixels, Render, TestAppContext, VisualTestContext, px, size};

struct Host {
    conn: Connection,
    lib: Library,
    note: DocId,
    title: String,
    chat: bool,
    menu: bool,
    notices: Vec<String>,
    /// Each notice's Copy Details, if it has one.
    details: Vec<Option<String>>,
    _dir: Dir,
}

struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl LockHost for Host {
    fn lock_conn(&self, f: &mut dyn FnMut(&Connection)) {
        f(&self.conn)
    }
    fn lock_library<'a>(&'a self, _: &'a App) -> &'a Library {
        &self.lib
    }
    fn chat_open(&self, _: &App) -> bool {
        self.chat
    }
    fn lock_notice(&mut self, msg: String, details: Option<String>, _: &mut Context<Self>) {
        self.notices.push(msg);
        self.details.push(details);
    }
    fn chats_cut(&mut self, _: &mut Context<Self>) {}
}

/// The row's title slot as the sidebar styles it, 160pt wide; the row
/// menu's items while `menu`; the view menu's item.
impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lock = row_lock(self, self.note, cx);
        let items = self.menu.then(|| row_menu_items(self.note, lock, |h: &mut Host, _, _| h.menu = false, cx));
        let opt = options_item(self, Some(self.note), |h: &mut Host| h.menu = false, cx);
        let ed = editor_items(self, self.note, |h: &mut Host, _, _| h.menu = false, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(|| "slot".into())
                    .w(px(160.))
                    .h(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .debug_selector(|| "title-slot".into())
                            .child(row_title(self, self.note, self.title.clone())),
                    ),
            )
            .children(items.into_iter().flatten())
            .children(opt)
            .children(ed)
    }
}

/// Piano › Scales, saved to a temporary library; the host on `note`.
fn host<'a>(cx: &'a mut TestAppContext, name: &str, title: &str, chat: bool) -> (Entity<Host>, &'a mut VisualTestContext, DocId, DocId) {
    let dir = std::env::temp_dir().join(format!("lsa-lock-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = crate::persistence::open_at(&dir.join("library.db")).unwrap();
    let mut lib = Library::new();
    let piano = lib.create_note(title, None).unwrap();
    let scales = lib.create_note("Scales", Some(piano)).unwrap();
    crate::persistence::save_changes_in(&conn, &mut lib, 100).unwrap();
    let title = title.to_string();
    let (h, cx) = cx.add_window_view(move |_, _| Host { conn, lib, note: piano, title, chat, menu: true, notices: Vec::new(), details: Vec::new(), _dir: Dir(dir) });
    cx.simulate_resize(size(px(600.), px(400.)));
    cx.run_until_parked();
    (h, cx, piano, scales)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn locked(h: &Entity<Host>, cx: &mut VisualTestContext) -> HashSet<DocId> {
    h.read_with(cx, |h, _| locked_in(&h.conn))
}

#[gpui::test]
fn the_row_menus_item_locks_the_note_and_closes_the_menu(cx: &mut TestAppContext) {
    let (h, cx, piano, _) = host(cx, "row", "Piano", false);
    click(cx, "row-menu-ai-lock");
    assert_eq!(locked(&h, cx), HashSet::from([piano]));
    assert!(!h.read_with(cx, |h, _| h.menu), "the menu closes");
    assert!(h.read_with(cx, |h, _| h.notices.is_empty()), "no chat open: no notice");
    // Open again: it says "Unlock for AI" now, and unlocks.
    h.update(cx, |h, cx| {
        h.menu = true;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "row-menu-ai-lock");
    assert!(locked(&h, cx).is_empty());
}

#[gpui::test]
fn the_row_menus_second_item_locks_everything_under_it(cx: &mut TestAppContext) {
    let (h, cx, piano, scales) = host(cx, "row-all", "Piano", false);
    click(cx, "row-menu-ai-lock-all");
    assert_eq!(locked(&h, cx), HashSet::from([piano, scales]));
}

#[gpui::test]
fn locking_with_a_chat_open_says_the_chat_starts_afresh(cx: &mut TestAppContext) {
    let (h, cx, _, _) = host(cx, "chat", "Piano", true);
    click(cx, "row-menu-ai-lock");
    assert_eq!(h.read_with(cx, |h, _| h.notices.clone()), vec![CHAT_NOTICE.to_string()]);
    // Unlocking says nothing.
    h.update(cx, |h, cx| {
        h.menu = true;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "row-menu-ai-lock");
    assert_eq!(h.read_with(cx, |h, _| h.notices.len()), 1);
}

#[gpui::test]
fn the_view_menus_item_locks_the_open_note(cx: &mut TestAppContext) {
    let (h, cx, piano, _) = host(cx, "view", "Piano", false);
    h.update(cx, |h, cx| {
        h.menu = false;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "opt-ai-lock");
    assert_eq!(locked(&h, cx), HashSet::from([piano]));
}

fn bounds(cx: &mut VisualTestContext, s: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn"))
}

#[gpui::test]
fn the_lock_sits_on_the_titles_line_even_when_the_title_is_long(cx: &mut TestAppContext) {
    let long = "A very long title that cannot possibly fit in the sidebar row at all";
    for (name, title) in [("short", "Piano"), ("long", long)] {
        let (h, cx, piano, _) = host(cx, name, title, false);
        h.update(cx, |h, cx| {
            let _ = set_in(&h.conn, &[piano], true);
            h.menu = false;
            cx.notify();
        });
        cx.run_until_parked();
        let (slot, t, lock) = (bounds(cx, "title-slot"), bounds(cx, "ai-lock-title"), bounds(cx, "ai-lock-badge"));
        let mid = |b: Bounds<Pixels>| f32::from(b.origin.y) + f32::from(b.size.height) / 2.;
        assert!((mid(lock) - mid(t)).abs() <= 1., "{name}: the lock is centred on the title's line: {t:?} {lock:?}");
        assert!(lock.origin.x >= t.origin.x + t.size.width - px(0.5), "{name}: after the title");
        assert!(lock.origin.x + lock.size.width <= slot.origin.x + slot.size.width + px(0.5), "{name}: inside the slot: {slot:?} {lock:?}");
        assert!(t.size.height < px(40.), "{name}: one line (two would be twice the 26pt line): {t:?}");
    }
}

#[gpui::test]
fn the_row_menus_third_item_makes_a_note_hands_off(cx: &mut TestAppContext) {
    let (h, cx, piano, _) = host(cx, "hands-off", "Piano", true);
    click(cx, "row-menu-ai-hands-off");
    let hands_off = h.read_with(cx, |h, _| list_in(&h.conn, List::HandsOff));
    assert_eq!(hands_off, HashSet::from([piano]));
    assert!(locked(&h, cx).is_empty(), "hands off doesn't lock it");
    assert!(h.read_with(cx, |h, _| h.notices.is_empty()), "it can still read it: no word about the chat");
    // The AI's path sees it too: the same list.
    assert!(h.read_with(cx, |h, _| crate::ai_lock::access_in(&h.conn).unwrap().is_hands_off(piano)));
    // The mark after the title is the crossed pencil.
    h.update(cx, |h, cx| {
        h.menu = false;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ai-hands-off-badge").is_some());
    assert!(cx.debug_bounds("ai-lock-badge").is_none());
    // From the view's menu: back to "Let AI edit" → off.
    click(cx, "opt-ai-hands-off");
    assert!(h.read_with(cx, |h, _| list_in(&h.conn, List::HandsOff)).is_empty());
}

#[gpui::test]
fn a_locked_note_cant_be_made_hands_off(cx: &mut TestAppContext) {
    let (h, cx, piano, _) = host(cx, "hands-off-locked", "Piano", false);
    h.update(cx, |h, cx| {
        let _ = set_in(&h.conn, &[piano], true);
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "row-menu-ai-hands-off");
    assert!(h.read_with(cx, |h, _| list_in(&h.conn, List::HandsOff)).is_empty(), "the item is off: a lock is more");
}

/// The editor's right-click rows toggle the very state the row menu's do:
/// one locks, the row menu's unlocks; and the same for hands off.
#[gpui::test]
fn the_editors_items_toggle_the_same_state_as_the_rows(cx: &mut TestAppContext) {
    let (h, cx, piano, _) = host(cx, "editor", "Piano", false);
    click(cx, "ctx-ai-lock");
    assert_eq!(locked(&h, cx), HashSet::from([piano]), "the editor's item locks");
    h.update(cx, |h, cx| {
        h.menu = true;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "row-menu-ai-lock");
    assert!(locked(&h, cx).is_empty(), "and the row's unlocks it");
    click(cx, "ctx-ai-hands-off");
    assert_eq!(h.read_with(cx, |h, _| list_in(&h.conn, List::HandsOff)), HashSet::from([piano]), "hands off from the editor");
    h.update(cx, |h, cx| {
        h.menu = true;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "row-menu-ai-hands-off");
    assert!(h.read_with(cx, |h, _| list_in(&h.conn, List::HandsOff)).is_empty(), "and the row's takes it off");
}

/// A lock that couldn't be saved: what happened and what to do, in plain
/// words; the raw error only in Copy Details (brand round 3).
#[gpui::test]
fn a_lock_that_couldnt_be_saved_says_so_plainly(cx: &mut TestAppContext) {
    let (h, cx, _, _) = host(cx, "save-error", "Piano", false);
    h.update(cx, |h, cx| super::after_change(h, Some(Err("disk I/O error".into())), cx));
    let (notices, details) = h.read_with(cx, |h, _| (h.notices.clone(), h.details.clone()));
    assert_eq!(notices, ["The lock couldn't be saved, so the note is as it was. Try again."]);
    assert!(details[0].as_deref().is_some_and(|d| d.contains("disk I/O error")), "{details:?}");
}
