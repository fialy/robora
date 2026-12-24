//! The keys of a card with a query field over a list: ⌘K's search and
//! "Move to…". ↓ ↑ and Ctrl-N Ctrl-P pick a row while you type.
//!
//! With Vim keys on, `jk` goes to the list, which has the focus then, so a
//! letter is a key there and never typed: `j` `k`, `gg` `G`, Ctrl-D Ctrl-U,
//! and `i`, `a` or `/` to type again. Escape closes the card from both,
//! and q from the list.
//! These are the list's own few keys, not the editor's Vim.

use crate::design::color;
use crate::design::text_field::{JkTyped, TextField};
use gpui::*;

actions!(list_keys, [RowDown, RowUp, FirstRow, LastRow, HalfPageDown, HalfPageUp, ToTyping, TakeRow, CloseCard]);

/// The card's key context, and the list's inside it.
const CARD: &str = "QueryCard";
const LIST: &str = "QueryCardList";

/// The cards' keys for Settings › Shortcuts (`shortcuts`), as bound below
/// (⌘K's search, Move to…, the tab picker). A test checks each one.
pub(crate) const SHOWN_KEYS: &[crate::shortcuts::Shown] = {
    use crate::shortcuts::{Group, Shown};
    &[
    Shown { group: Group::Search, name: "A row down, while typing", keys: &["down"], action: "list_keys::RowDown", context: Some("QueryCard > TextField") },
    Shown { group: Group::Search, name: "A row up, while typing", keys: &["up"], action: "list_keys::RowUp", context: Some("QueryCard > TextField") },
    Shown { group: Group::Search, name: "A row down, while typing", keys: &["ctrl-n"], action: "list_keys::RowDown", context: Some("QueryCard > TextField") },
    Shown { group: Group::Search, name: "A row up, while typing", keys: &["ctrl-p"], action: "list_keys::RowUp", context: Some("QueryCard > TextField") },
    Shown { group: Group::Search, name: "A row down (after jk)", keys: &["j"], action: "list_keys::RowDown", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "A row up (after jk)", keys: &["k"], action: "list_keys::RowUp", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "The first row", keys: &["g g"], action: "list_keys::FirstRow", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "The last row", keys: &["shift-g"], action: "list_keys::LastRow", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Half a page down", keys: &["ctrl-d"], action: "list_keys::HalfPageDown", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Half a page up", keys: &["ctrl-u"], action: "list_keys::HalfPageUp", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Type again", keys: &["i"], action: "list_keys::ToTyping", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Type again", keys: &["a"], action: "list_keys::ToTyping", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Type again", keys: &["/"], action: "list_keys::ToTyping", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Open the row", keys: &["enter"], action: "list_keys::TakeRow", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Close", keys: &["escape"], action: "list_keys::CloseCard", context: Some("QueryCardList") },
    Shown { group: Group::Search, name: "Close", keys: &["q"], action: "list_keys::CloseCard", context: Some("QueryCardList") },
    ]
};

/// After `text_field::init`: these win over the field's own ↑ ↓ (bound
/// later, at the same depth).
pub fn init(cx: &mut App) {
    let field = Some("QueryCard > TextField");
    let list = Some(LIST);
    let mut keys = Vec::new();
    for c in [field, list] {
        keys.extend([
            KeyBinding::new("down", RowDown, c),
            KeyBinding::new("up", RowUp, c),
            KeyBinding::new("ctrl-n", RowDown, c),
            KeyBinding::new("ctrl-p", RowUp, c),
        ]);
    }
    keys.extend([
        KeyBinding::new("j", RowDown, list),
        KeyBinding::new("k", RowUp, list),
        KeyBinding::new("g g", FirstRow, list),
        KeyBinding::new("shift-g", LastRow, list),
        KeyBinding::new("ctrl-d", HalfPageDown, list),
        KeyBinding::new("ctrl-u", HalfPageUp, list),
        KeyBinding::new("i", ToTyping, list),
        KeyBinding::new("a", ToTyping, list),
        KeyBinding::new("/", ToTyping, list),
        KeyBinding::new("enter", TakeRow, list),
        KeyBinding::new("escape", CloseCard, list),
        // As in his Neovim's panels: q in the list closes, never records.
        KeyBinding::new("q", CloseCard, list),
    ]);
    cx.bind_keys(keys);
}

/// Where a key moves the picked row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Down,
    Up,
    First,
    Last,
    HalfDown,
    HalfUp,
}

impl Step {
    /// The row `at` moves to in a list of `len` (`None`: none picked yet,
    /// or none there), whose rows `scroll` has drawn.
    pub fn from(self, at: Option<usize>, len: usize, scroll: &ScrollHandle) -> Option<usize> {
        let last = len.checked_sub(1)?;
        let half = |down: bool| {
            let mut left = scroll.bounds().size.height / 2.;
            let mut i = at.unwrap_or(0);
            // As many rows as fit in half the list; one at least.
            loop {
                i = if down { (i + 1).min(last) } else { i.saturating_sub(1) };
                left -= scroll.bounds_for_item(i).map_or(px(0.), |b| b.size.height);
                if left <= px(0.) || i == if down { last } else { 0 } {
                    return i;
                }
            }
        };
        Some(match (self, at) {
            (Step::First, _) => 0,
            (Step::Last, _) => last,
            (_, None) => 0,
            (Step::Down, Some(i)) => (i + 1).min(last),
            (Step::Up, Some(i)) => i.min(last).saturating_sub(1),
            (Step::HalfDown, _) => half(true),
            (Step::HalfUp, _) => half(false),
        })
    }
}

/// What a card does for the keys.
pub struct Does<V: 'static> {
    pub step: fn(&mut V, Step, &mut Context<V>),
    /// Return: the picked row.
    pub take: fn(&mut V, &mut Window, &mut Context<V>),
    pub close: fn(&mut V, &mut Window, &mut Context<V>),
}

/// A card's two places for the keys.
#[derive(Clone)]
pub struct ListKeys {
    field: Entity<TextField>,
    /// The list's own focus.
    list: FocusHandle,
}

impl ListKeys {
    pub fn new(field: &Entity<TextField>, cx: &mut App) -> Self {
        Self { field: field.clone(), list: cx.focus_handle() }
    }

    /// `jk` in the field goes to the list. Once, with the window.
    pub fn watch<V: 'static>(&self, window: &mut Window, cx: &mut Context<V>) -> Subscription {
        let list = self.list.clone();
        cx.subscribe_in(&self.field, window, move |_, _, _: &JkTyped, window, cx| {
            window.focus(&list, cx);
            cx.notify();
        })
    }

    pub fn in_list(&self, window: &Window) -> bool {
        self.list.is_focused(window)
    }

    fn to_typing(&self, window: &mut Window, cx: &mut App) {
        self.field.update(cx, |f, cx| f.caret_to_end(cx));
        window.focus(&self.field.focus_handle(cx), cx);
    }

    /// The card with its keys. `vim`: Vim keys are on.
    pub fn card<V: 'static>(
        &self,
        card: Stateful<Div>,
        vim: bool,
        does: Does<V>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let Does { step, take, close } = does;
        self.field.update(cx, |f, _| f.set_jk(vim));
        // Turned off while in the list: typing again.
        if !vim && self.in_list(window) {
            let me = self.clone();
            window.defer(cx, move |window, cx| {
                me.to_typing(window, cx);
                window.refresh();
            });
        }
        let field = self.field.clone();
        let to = move |v: &mut V, s: Step, cx: &mut Context<V>| {
            // A `k` after an arrow isn't the end of `jk`.
            field.update(cx, |f, cx| f.forget_j(cx));
            step(v, s, cx);
        };
        let (a, b, c, d, e, f) = (to.clone(), to.clone(), to.clone(), to.clone(), to.clone(), to);
        let me = self.clone();
        card.key_context(CARD)
            .on_action(cx.listener(move |v, _: &RowDown, _, cx| a(v, Step::Down, cx)))
            .on_action(cx.listener(move |v, _: &RowUp, _, cx| b(v, Step::Up, cx)))
            .on_action(cx.listener(move |v, _: &FirstRow, _, cx| c(v, Step::First, cx)))
            .on_action(cx.listener(move |v, _: &LastRow, _, cx| d(v, Step::Last, cx)))
            .on_action(cx.listener(move |v, _: &HalfPageDown, _, cx| e(v, Step::HalfDown, cx)))
            .on_action(cx.listener(move |v, _: &HalfPageUp, _, cx| f(v, Step::HalfUp, cx)))
            .on_action(cx.listener(move |_, _: &ToTyping, window, cx| {
                me.to_typing(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(move |v, _: &TakeRow, window, cx| take(v, window, cx)))
            .on_action(cx.listener(move |v, _: &CloseCard, window, cx| close(v, window, cx)))
    }

    /// The list, which can have the focus.
    pub fn list(&self, list: Stateful<Div>) -> Stateful<Div> {
        // A click on a row leaves the keys where they are.
        list.key_context(LIST).track_focus(&self.list).capture_any_mouse_down(|_, window, _| window.prevent_default())
    }

    /// Beside the query while the list has the keys.
    pub fn hint(&self, window: &Window) -> Option<Div> {
        self.in_list(window).then(|| {
            div()
                .debug_selector(|| "list-keys-hint".into())
                .flex_none()
                .text_size(px(crate::design::shape::ui_caption()))
                .text_color(color::muted_foreground())
                .child("i to type")
        })
    }
}

#[cfg(test)]
#[path = "list_keys_tests.rs"]
mod tests;
