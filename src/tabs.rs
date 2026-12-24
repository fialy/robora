//! Tabs in the window: the rules, without the window.
//!
//! A tab holds only its view: which note, and its own back/forward
//! history. Never the note's body: switching saves the note you leave
//! through the usual path, then shows the other fresh from the library,
//! with your place in it (`session.places`, kept per note). A sync round
//! needs nothing extra for tabs in the background.
//!
//! The Workspace keeps the active tab's note in `current` and its history
//! in `nav_history`/`nav_cursor`, as before tabs; `store_active` copies
//! them in before each change here, and the Workspace shows whatever is
//! active after.

use learning_skills_core::{DocId, Library};

/// Closed tabs ⌘⇧T can bring back, newest last.
pub const MAX_CLOSED: usize = 10;

/// A tab's width in the bar: they share the room, at most `TAB_MAX_W`
/// each and never under `TAB_MIN_W`; below that the row scrolls.
pub const TAB_MIN_W: f32 = 96.;
pub const TAB_MAX_W: f32 = 220.;
/// The gap between two tabs.
pub const TAB_GAP: f32 = 4.;

/// Each tab's width for `n` tabs in `avail` points, and whether the row
/// then scrolls.
pub fn widths(n: usize, avail: f32) -> (f32, bool) {
    if n == 0 {
        return (TAB_MAX_W, false);
    }
    let gaps = TAB_GAP * (n - 1) as f32;
    let each = ((avail - gaps) / n as f32).clamp(TAB_MIN_W, TAB_MAX_W);
    let scrolls = each * n as f32 + gaps > avail + 0.5;
    (each, scrolls)
}

/// The row's scroll offset (points scrolled past its left edge) that
/// shows the tab at `x`, `w` wide, in full, in a view `view_w` wide:
/// unchanged when it's in view already, else just enough.
pub fn scroll_to_show(offset: f32, view_w: f32, x: f32, w: f32) -> f32 {
    if x < offset {
        x
    } else if x + w > offset + view_w {
        (x + w - view_w).max(0.)
    } else {
        offset
    }
}

/// What ⌘W closes: the active tab, or with one tab left the window
/// (owner, 2026-12-20).
#[derive(Debug, PartialEq, Eq)]
pub enum CloseKey {
    Tab,
    Window,
}

pub fn close_key(tabs: usize) -> CloseKey {
    if tabs <= 1 { CloseKey::Window } else { CloseKey::Tab }
}

/// The "+" after the last tab, and the gap before it.
pub const PLUS_W: f32 = 24.;
pub const PLUS_GAP: f32 = 6.;

/// The room the tabs share in a title-bar row `row_w` wide: the whole
/// row but the "+" and the row's two gaps (strip to "+", "+" to the drag
/// space after it), measured on the row, not on what's left after the
/// tabs, which shrinks as they grow.
pub fn strip_avail(row_w: f32) -> f32 {
    (row_w - PLUS_W - 2. * PLUS_GAP).max(0.)
}

/// Which cut edges fade: the left one while tabs are scrolled out that
/// way, the right one while more are past it. Nothing when it all fits.
pub fn fades(offset: f32, max_offset: f32) -> (bool, bool) {
    (offset > 0.5, max_offset > 0.5 && offset < max_offset - 0.5)
}

/// Where tab `i` starts in the row, all tabs `w` wide.
pub fn tab_x(i: usize, w: f32) -> f32 {
    i as f32 * (w + TAB_GAP)
}

/// A note dropped on the tab bar at `x` (from the strip's start, scroll
/// included), among `n` tabs `w` wide: the gap nearest it, 0 to `n`.
pub fn drop_index(x: f32, n: usize, w: f32) -> usize {
    ((x / (w + TAB_GAP)).round().max(0.) as usize).min(n)
}

/// Where the open tabs are kept between launches (this Mac's own; not
/// synced): `"<id>,<id>,…|<active index>"`.
pub const META_KEY: &str = "session.tabs";

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: DocId,
    pub history: Vec<DocId>,
    pub cursor: usize,
}

impl Tab {
    /// A tab on `id` with nothing to go back to.
    pub fn on(id: DocId) -> Self {
        Tab { id, history: vec![id], cursor: 0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tabs {
    list: Vec<Tab>,
    active: usize,
    /// Closed tabs and where they were, newest last.
    closed: Vec<(Tab, usize)>,
}

impl Tabs {
    /// One tab on `id` (none when there's no note at all).
    pub fn new(id: Option<DocId>) -> Self {
        Tabs { list: id.map(Tab::on).into_iter().collect(), active: 0, closed: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.list
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.list.get(self.active)
    }

    /// The tabs show from one on, as in Obsidian (none with no note).
    pub fn show_bar(&self) -> bool {
        !self.list.is_empty()
    }

    /// Whether tabs show a ×: not the only one, since closing it would
    /// quit the app (⌘W still closes the window).
    pub fn closable(&self) -> bool {
        self.list.len() >= 2
    }

    pub fn index_of(&self, id: DocId) -> Option<usize> {
        self.list.iter().position(|t| t.id == id)
    }

    /// The Workspace's view of the active tab, copied in: its note and
    /// history. Then tabs whose note isn't in `lib` any more go (deleted
    /// here or on another device). Two tabs may show the same note (back
    /// in one reached a note open in the other): harmless, since tabs hold
    /// no body; opening a note still goes to the tab it's in.
    pub fn store_active(&mut self, current: Option<DocId>, history: &[DocId], cursor: usize, lib: &Library) {
        match (current, self.list.get_mut(self.active)) {
            (Some(id), Some(t)) => *t = Tab { id, history: history.to_vec(), cursor },
            (Some(id), None) => {
                self.list = vec![Tab { id, history: history.to_vec(), cursor }];
                self.active = 0;
            }
            (None, _) => {}
        }
        // The active tab keeps its place: it moves left only for tabs
        // removed before it; if it went itself, the one to its right (or
        // the last) takes its place.
        let before = self.list[..self.active.min(self.list.len())].iter().filter(|t| !lib.contains(t.id)).count();
        self.list.retain(|t| lib.contains(t.id));
        self.active = self.active.saturating_sub(before).min(self.list.len().saturating_sub(1));
        for t in &mut self.list {
            t.history.retain(|&d| lib.contains(d));
            if t.history.is_empty() {
                t.history.push(t.id);
            }
            t.cursor = t.cursor.min(t.history.len() - 1);
        }
    }

    /// A tab for note `id`, after the active one: its index. A note that's
    /// already in a tab isn't opened twice: that tab's index. Doesn't
    /// change which tab is active.
    /// Note `id` in a tab at `at` (a drop on the tab bar), or where its
    /// tab already is. Its index.
    pub fn open_at(&mut self, id: DocId, at: usize) -> usize {
        if let Some(i) = self.index_of(id) {
            return i;
        }
        let at = at.min(self.list.len());
        self.list.insert(at, Tab::on(id));
        if !self.list.is_empty() && at <= self.active && self.list.len() > 1 {
            self.active += 1;
        }
        at
    }

    pub fn open(&mut self, id: DocId) -> usize {
        if let Some(i) = self.index_of(id) {
            return i;
        }
        let at = if self.list.is_empty() { 0 } else { self.active + 1 };
        self.list.insert(at, Tab::on(id));
        at
    }

    /// Make tab `i` active (out of range: nothing). Its view, to show.
    pub fn activate(&mut self, i: usize) -> Option<&Tab> {
        if i < self.list.len() {
            self.active = i;
        }
        self.list.get(i)
    }

    /// Close tab `i`; the tab to its right becomes active, or the one on
    /// its left if it was last. The last tab isn't closed (⌘W then does
    /// what it did before tabs). Whether it closed.
    pub fn close(&mut self, i: usize) -> bool {
        if self.list.len() <= 1 || i >= self.list.len() {
            return false;
        }
        let t = self.list.remove(i);
        self.closed.push((t, i));
        let over = self.closed.len().saturating_sub(MAX_CLOSED);
        self.closed.drain(..over);
        if i < self.active || (i == self.active && i == self.list.len()) {
            self.active = self.active.saturating_sub(1);
        }
        self.active = self.active.min(self.list.len() - 1);
        true
    }

    /// The tab's menu, Close Tabs to the Right: every tab after `i`
    /// closed (each can be reopened), and `i` active. Whether any closed.
    pub fn close_to_the_right(&mut self, i: usize) -> bool {
        if i + 1 >= self.list.len() {
            return false;
        }
        // From the end, so the nearest is the last closed: reopened first.
        for j in (i + 1..self.list.len()).rev() {
            self.close(j);
        }
        self.active = i;
        true
    }

    /// Close Other Tabs: every tab but `i` closed, and `i` active.
    pub fn close_others(&mut self, i: usize) -> bool {
        if i >= self.list.len() || self.list.len() <= 1 {
            return false;
        }
        self.close_to_the_right(i);
        // Before it, from the nearest, so each reopens in its place.
        for j in (0..i).rev() {
            self.close(j);
        }
        self.active = 0;
        true
    }

    /// Whether Reopen Closed Tab has a tab to bring back.
    pub fn has_closed(&self) -> bool {
        !self.closed.is_empty()
    }

    /// Tab `i` out, to move it to another pane: not a close (nothing to
    /// reopen), and the last can go (its pane then goes). Shown after: as
    /// when it's closed.
    pub fn take(&mut self, i: usize) -> Option<Tab> {
        if i >= self.list.len() {
            return None;
        }
        let t = self.list.remove(i);
        if i < self.active || (i == self.active && i == self.list.len()) {
            self.active = self.active.saturating_sub(1);
        }
        self.active = self.active.min(self.list.len().saturating_sub(1));
        Some(t)
    }

    /// `tab` in at gap `at` (a tab moved from another pane), history and
    /// all. A note that already has a tab here keeps it. Its index.
    pub fn insert(&mut self, tab: Tab, at: usize) -> usize {
        if let Some(i) = self.index_of(tab.id) {
            return i;
        }
        let id = tab.id;
        let i = self.open_at(id, at);
        self.list[i] = tab;
        i
    }

    /// Tab `from` dragged to gap `to` of its own row (0 to the count, as
    /// before the move). The shown tab stays shown. Its new index.
    pub fn move_to(&mut self, from: usize, to: usize) -> usize {
        if from >= self.list.len() {
            return from;
        }
        let shown = self.list.get(self.active).map(|t| t.id);
        let t = self.list.remove(from);
        let at = if to > from { to - 1 } else { to }.min(self.list.len());
        self.list.insert(at, t);
        if let Some(id) = shown {
            self.active = self.index_of(id).unwrap_or(0);
        }
        at
    }

    /// ⌘⇧T: the last closed tab, back where it was (or the end, if there
    /// are fewer tabs now) and made active. Ones whose note is gone are
    /// skipped; one open again is gone to. Its index.
    pub fn reopen(&mut self, lib: &Library) -> Option<usize> {
        while let Some((t, was)) = self.closed.pop() {
            if !lib.contains(t.id) {
                continue;
            }
            if let Some(i) = self.index_of(t.id) {
                self.active = i;
                return Some(i);
            }
            let at = was.min(self.list.len());
            self.list.insert(at, t);
            self.active = at;
            return Some(at);
        }
        None
    }

    /// ⌘1–⌘8: that tab (if there is one); ⌘9: the last.
    pub fn numbered(&self, n: usize) -> Option<usize> {
        match n {
            9 => self.list.len().checked_sub(1),
            1..=8 => (n - 1 < self.list.len()).then_some(n - 1),
            _ => None,
        }
    }

    /// ⌃Tab and ⌃⇧Tab: the next or previous tab, round the ends.
    pub fn step(&self, forward: bool) -> Option<usize> {
        let n = self.list.len();
        if n < 2 {
            return None;
        }
        Some(if forward { (self.active + 1) % n } else { (self.active + n - 1) % n })
    }

    /// As kept in `META_KEY`.
    pub fn to_meta(&self) -> String {
        let ids: Vec<String> = self.list.iter().map(|t| t.id.0.to_string()).collect();
        format!("{}|{}", ids.join(","), self.active)
    }

    /// The tabs kept in `META_KEY`, without notes no longer in `lib` (or
    /// twice). None when there's nothing left to restore.
    pub fn from_meta(v: &str, lib: &Library) -> Option<Self> {
        let (ids, active) = v.split_once('|')?;
        let active: usize = active.parse().ok()?;
        let mut list: Vec<Tab> = Vec::new();
        let mut new_active = 0;
        for (i, id) in ids.split(',').enumerate() {
            let Some(id) = id.parse::<u64>().ok().map(DocId).filter(|&d| lib.contains(d)) else { continue };
            if list.iter().any(|t| t.id == id) {
                continue;
            }
            if i <= active {
                new_active = list.len();
            }
            list.push(Tab::on(id));
        }
        (!list.is_empty()).then_some(Tabs { list, active: new_active, closed: Vec::new() })
    }

    /// Tabs kept with their histories (`window_list`), without notes no
    /// longer in `lib` (or twice), each history without them too. None when
    /// there's nothing left.
    pub fn restored(kept: Vec<Tab>, active: usize, lib: &Library) -> Option<Self> {
        let mut list: Vec<Tab> = Vec::new();
        let mut new_active = 0;
        for (i, t) in kept.into_iter().enumerate() {
            if !lib.contains(t.id) || list.iter().any(|o| o.id == t.id) {
                continue;
            }
            if i <= active {
                new_active = list.len();
            }
            // The history without gone notes; its cursor on the tab's note.
            let mut history: Vec<DocId> = t.history.into_iter().filter(|&h| lib.contains(h)).collect();
            let cursor = match history.iter().rposition(|&h| h == t.id) {
                Some(c) => c,
                None => {
                    history = vec![t.id];
                    0
                }
            };
            list.push(Tab { id: t.id, history, cursor });
        }
        (!list.is_empty()).then_some(Tabs { list, active: new_active, closed: Vec::new() })
    }

    /// The restored tabs, the one with `history` (the launch's note and
    /// its history) getting it.
    pub fn with_history(mut self, id: DocId, history: &[DocId], cursor: usize) -> Self {
        if let Some(t) = self.list.iter_mut().find(|t| t.id == id) {
            t.history = history.to_vec();
            t.cursor = cursor.min(history.len().saturating_sub(1));
        }
        self
    }
}

/// A tab's title: the note's, plain ("Untitled" when it has none).
pub fn title(lib: &Library, id: DocId) -> String {
    lib.get(id)
        .map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use learning_skills_core::Library;

    /// A library with notes "A".."F": their ids.
    fn lib() -> (Library, Vec<DocId>) {
        let mut l = Library::new();
        let ids = ["A", "B", "C", "D", "E", "F"].iter().map(|t| l.create_note(t.to_string(), None).unwrap()).collect();
        (l, ids)
    }

    fn ids(t: &Tabs) -> Vec<DocId> {
        t.tabs().iter().map(|t| t.id).collect()
    }

    #[test]
    fn opening_adds_a_tab_after_the_active_one_and_never_twice() {
        let (_, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        assert!(t.show_bar(), "one tab: shown, as in Obsidian");
        assert!(!Tabs::new(None).show_bar(), "no note open: no tab");
        assert_eq!(t.open(n[1]), 1);
        assert!(t.show_bar());
        assert_eq!(t.active(), 0, "a background tab");
        assert_eq!(t.open(n[2]), 1, "after the active tab, before B");
        assert_eq!(ids(&t), [n[0], n[2], n[1]]);
        // Already open: its tab, no new one.
        assert_eq!(t.open(n[1]), 2);
        assert_eq!(t.len(), 3);
    }

    /// The tab's menu: Close Other Tabs and Close Tabs to the Right leave
    /// that tab active, and each closed tab can be reopened.
    #[test]
    fn closing_the_others_or_those_to_the_right() {
        let (l, n) = lib();
        let four = || {
            let mut t = Tabs::new(Some(n[0]));
            for &id in n[1..4].iter().rev() {
                t.open(id);
            }
            t
        };
        let mut t = four();
        assert!(t.close_to_the_right(1));
        assert_eq!(ids(&t), [n[0], n[1]]);
        assert_eq!(t.active(), 1);
        assert!(!t.close_to_the_right(1), "nothing to its right");
        assert!(t.has_closed());
        t.reopen(&l);
        assert_eq!(ids(&t), [n[0], n[1], n[2]], "the nearest one comes back first");

        let mut t = four();
        assert!(t.close_others(2));
        assert_eq!(ids(&t), [n[2]]);
        assert_eq!(t.active(), 0);
        assert!(!t.close_others(0), "it's the only one");
        while t.reopen(&l).is_some() {}
        assert_eq!(ids(&t), [n[0], n[1], n[2], n[3]], "all back, in their places");
        assert!(!Tabs::new(Some(n[0])).has_closed());
    }

    #[test]
    fn closing_picks_the_right_neighbour_or_the_left_at_the_end() {
        let (_, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        for &id in n[1..4].iter().rev() {
            t.open(id);
        }
        assert_eq!(ids(&t), [n[0], n[1], n[2], n[3]]);
        t.activate(1);
        assert!(t.close(1));
        assert_eq!((ids(&t), t.active()), (vec![n[0], n[2], n[3]], 1), "the right one, C, now in its place");
        t.activate(2);
        assert!(t.close(2));
        assert_eq!((ids(&t), t.active()), (vec![n[0], n[2]], 1), "the last: the left one");
        // A tab before the active one: the active tab stays the same note.
        assert!(t.close(0));
        assert_eq!((ids(&t), t.active()), (vec![n[2]], 0));
        // The last tab isn't closed.
        assert!(!t.close(0));
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn reopening_brings_closed_tabs_back_newest_first() {
        let (l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        t.open(n[2]);
        t.open(n[1]);
        assert!(t.close(1)); // B
        assert!(t.close(1)); // C
        assert_eq!(ids(&t), [n[0]]);
        assert_eq!(t.reopen(&l), Some(1));
        assert_eq!((t.tabs()[1].id, t.active()), (n[2], 1), "C first");
        assert_eq!(t.reopen(&l).map(|i| t.tabs()[i].id), Some(n[1]));
        assert_eq!(t.reopen(&l), None, "nothing left");
        // At most MAX_CLOSED are kept.
        let mut t = Tabs::new(Some(n[0]));
        for _ in 0..12 {
            t.open(n[1]);
            t.close(1);
        }
        assert_eq!(t.closed.len(), MAX_CLOSED);
    }

    /// The only tab has no ×: closing it would quit the app. From two
    /// on, each has one.
    #[test]
    fn a_single_tab_has_no_close_button() {
        let (_, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        assert!(!t.closable());
        t.open(n[1]);
        assert!(t.closable());
        assert!(t.close(1));
        assert!(!t.closable(), "back to one");
    }

    #[test]
    fn command_w_with_one_tab_left_closes_the_window() {
        assert_eq!(close_key(1), CloseKey::Window);
        assert_eq!(close_key(0), CloseKey::Window);
        assert_eq!(close_key(2), CloseKey::Tab);
        // Closing down to one tab: the next ⌘W is the window's.
        let (_, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        t.open(n[1]);
        assert_eq!(close_key(t.len()), CloseKey::Tab);
        assert!(t.close(t.active()));
        assert_eq!(close_key(t.len()), CloseKey::Window);
    }

    #[test]
    fn a_reopened_tab_goes_back_where_it_was() {
        let (l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        for &id in n[1..4].iter().rev() {
            t.open(id);
        }
        // [A, B, C, D]; close B (index 1) from D.
        t.activate(3);
        assert!(t.close(1));
        assert_eq!(t.reopen(&l), Some(1), "B back at index 1, not after the active tab");
        assert_eq!(ids(&t), [n[0], n[1], n[2], n[3]]);
        // Closed at the end, with fewer tabs now: the end.
        assert!(t.close(3)); // D
        assert!(t.close(2)); // C
        assert_eq!(t.reopen(&l), Some(2), "C at 2");
        assert_eq!(t.reopen(&l), Some(3), "D at 3");
        let mut t2 = Tabs::new(Some(n[0]));
        t2.open(n[1]);
        t2.open(n[2]); // [A, C, B]
        assert!(t2.close(2));
        assert!(t2.close(1));
        assert_eq!(t2.reopen(&l), Some(1), "C at 1");
        assert_eq!(t2.reopen(&l), Some(2), "B at its 2");
    }

    #[test]
    fn tabs_share_the_room_between_96_and_220_then_scroll() {
        // Two tabs in a wide row: each at the most.
        assert_eq!(widths(2, 1000.), (TAB_MAX_W, false));
        // They shrink together.
        let (w, s) = widths(4, 604.);
        assert_eq!((w, s), (148., false));
        // Never under the least: the row scrolls instead.
        let (w, s) = widths(10, 600.);
        assert_eq!((w, s), (TAB_MIN_W, true));
        // Exactly at the least: no scroll.
        assert_eq!(widths(3, 3. * 96. + 8.), (TAB_MIN_W, false));
    }

    /// The title-bar case that cut titles at 8 characters: a 1000pt row
    /// with 4 tabs. Measured on the row, each gets its most (220), not
    /// what's left after the tabs.
    #[test]
    fn four_tabs_in_a_wide_row_grow_to_220_before_cutting() {
        let avail = strip_avail(1000.);
        assert_eq!(avail, 1000. - PLUS_W - 2. * PLUS_GAP);
        assert_eq!(widths(4, avail), (TAB_MAX_W, false));
        // Two frames on: the same (the measure doesn't depend on the tabs).
        let (w, _) = widths(4, avail);
        let left_over = avail - (4. * w + 3. * TAB_GAP);
        assert_eq!(widths(4, strip_avail(1000.)).0, w, "stable, whatever is left over ({left_over})");
        assert_eq!(strip_avail(10.), 0.);
    }

    #[test]
    fn edges_fade_only_where_tabs_are_scrolled_out() {
        assert_eq!(fades(0., 0.), (false, false), "all fits: no fade");
        assert_eq!(fades(0., 300.), (false, true), "at the start: right only");
        assert_eq!(fades(150., 300.), (true, true));
        assert_eq!(fades(300., 300.), (true, false), "at the end: left only");
    }

    #[test]
    fn the_active_tab_is_scrolled_into_view() {
        let w = 96.;
        // In view: the offset stays.
        assert_eq!(scroll_to_show(0., 300., tab_x(1, w), w), 0.);
        // Off to the right: just far enough for its right edge.
        let x = tab_x(5, w);
        assert_eq!(scroll_to_show(0., 300., x, w), x + w - 300.);
        // Off to the left: its left edge at the start.
        assert_eq!(scroll_to_show(400., 300., tab_x(1, w), w), tab_x(1, w));
        // Half cut on the right edge counts as out of view.
        assert_eq!(scroll_to_show(0., 150., tab_x(1, w), w), tab_x(1, w) + w - 150.);
    }

    #[test]
    fn a_closed_tab_whose_note_is_gone_isnt_reopened() {
        let (mut l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        t.open(n[1]);
        t.open(n[2]);
        t.close(1); // C
        t.close(1); // B
        l.remove(n[1]);
        assert_eq!(t.reopen(&l).map(|i| t.tabs()[i].id), Some(n[2]), "B is skipped");
    }

    #[test]
    fn numbered_tabs_and_cmd_9_for_the_last() {
        let (_, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        for &id in n[1..].iter().rev() {
            t.open(id);
        }
        assert_eq!(t.len(), 6);
        assert_eq!(t.numbered(1), Some(0));
        assert_eq!(t.numbered(6), Some(5));
        assert_eq!(t.numbered(7), None, "no 7th tab");
        assert_eq!(t.numbered(9), Some(5), "⌘9: the last");
        assert_eq!(t.numbered(0), None);
        assert_eq!(t.step(true), Some(1));
        assert_eq!(t.step(false), Some(5), "round the end");
        assert_eq!(Tabs::new(Some(n[0])).step(true), None);
    }

    #[test]
    fn a_deleted_note_takes_its_tabs_with_it() {
        let (mut l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        t.open(n[2]);
        t.open(n[1]);
        t.activate(1); // B, between A and C
        l.remove(n[1]);
        // The Workspace's delete syncs with B still current: B's tab goes
        // and the one to its right, C, is active.
        t.store_active(Some(n[1]), &[n[1]], 0, &l);
        assert_eq!((ids(&t), t.active()), (vec![n[0], n[2]], 1));
        // A background tab's note deleted on another device: the active
        // tab is still C, one place to the left.
        t.activate(1);
        l.remove(n[0]);
        t.store_active(Some(n[2]), &[n[2]], 0, &l);
        assert_eq!((ids(&t), t.active()), (vec![n[2]], 0));
    }

    /// Back/forward in one tab can reach a note open in another: that
    /// tab stays, with its history, and the active tab stays where it is.
    #[test]
    fn going_back_to_a_note_open_in_another_tab_closes_nothing() {
        let (l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        t.open(n[2]);
        t.open(n[1]); // [A, B, C]
        t.activate(2); // C
        t.store_active(Some(n[2]), &[n[2]], 0, &l);
        t.activate(0);
        // Tab A went A → D, then back to C (open in tab 3).
        t.store_active(Some(n[2]), &[n[0], n[3], n[2]], 2, &l);
        assert_eq!(ids(&t), [n[2], n[1], n[2]], "tab 3 is still there");
        assert_eq!(t.active(), 0, "and the first tab is still the active one");
        assert_eq!(t.tabs()[2].history, [n[2]], "with its own history");
    }

    #[test]
    fn each_tab_keeps_its_own_history() {
        let (mut l, n) = lib();
        let mut t = Tabs::new(Some(n[1]));
        // Tab 1 went A → B; a background tab on C.
        t.store_active(Some(n[1]), &[n[0], n[1]], 1, &l);
        let c = t.open(n[2]);
        // To C: tab 1's history is kept as it was left.
        let to = t.activate(c).cloned().unwrap();
        assert_eq!((to.id, to.history.clone(), to.cursor), (n[2], vec![n[2]], 0));
        // In C's tab, D was opened.
        t.store_active(Some(n[3]), &[n[2], n[3]], 1, &l);
        let back = t.activate(0).cloned().unwrap();
        assert_eq!((back.id, back.history, back.cursor), (n[1], vec![n[0], n[1]], 1));
        assert_eq!((t.tabs()[1].id, t.tabs()[1].history.clone()), (n[3], vec![n[2], n[3]]));
        // History entries for deleted notes go, the cursor kept in range.
        l.remove(n[0]);
        t.store_active(Some(n[1]), &[n[0], n[1]], 1, &l);
        assert_eq!((t.tabs()[0].history.clone(), t.tabs()[0].cursor), (vec![n[1]], 0));
    }

    #[test]
    fn a_tab_names_its_note() {
        let mut l = Library::new();
        let a = l.create_note("Rust".to_string(), None).unwrap();
        let b = l.create_note("**Ownership**".to_string(), Some(a)).unwrap();
        let c = l.create_note(" ".to_string(), Some(b)).unwrap();
        assert_eq!(title(&l, b), "Ownership");
        assert_eq!(title(&l, c), "Untitled");
    }

    #[test]
    fn launch_restores_the_tabs_without_missing_notes() {
        let (mut l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        t.open(n[2]);
        t.open(n[1]);
        t.activate(2);
        let kept = t.to_meta();
        assert_eq!(kept, format!("{},{},{}|2", n[0].0, n[1].0, n[2].0));
        let back = Tabs::from_meta(&kept, &l).unwrap();
        assert_eq!((ids(&back), back.active()), (vec![n[0], n[1], n[2]], 2));
        // B is gone since: skipped, and the active one is still C.
        l.remove(n[1]);
        let back = Tabs::from_meta(&kept, &l).unwrap();
        assert_eq!((ids(&back), back.active()), (vec![n[0], n[2]], 1));
        // The active one is gone: the one before it.
        l.remove(n[2]);
        let back = Tabs::from_meta(&kept, &l).unwrap();
        assert_eq!((ids(&back), back.active()), (vec![n[0]], 0));
        // Nothing left, or not ours: nothing restored.
        l.remove(n[0]);
        assert_eq!(Tabs::from_meta(&kept, &l), None);
        assert_eq!(Tabs::from_meta("garbage", &l), None);
        assert_eq!(Tabs::from_meta(&format!("{0},{0}|1", n[3].0), &l).map(|t| t.len()), Some(1), "twice: once");
    }

    /// An edit in tab A survives switching to B and back: it's in the
    /// library before the switch (the save path every switch takes), and
    /// A is shown from the library again. A sync that changes B while
    /// it's in the background shows on switching to it.
    #[test]
    fn switching_saves_the_edit_and_shows_the_library() {
        use learning_skills_core::Core;
        let (mut l, n) = lib();
        let mut t = Tabs::new(Some(n[0]));
        let b = t.open(n[1]);
        // Typing in A.
        let mut core = Core::new(l.get(n[0]).cloned().unwrap());
        let mut synced = core.revision();
        core.doc.title.text = "A, edited".into();
        core.touch();
        // The switch: saved first, then B shown from the library.
        crate::app::copy_if_edited(&mut l, n[0], &core, &mut synced, 1);
        assert_eq!(l.get(n[0]).unwrap().title.text, "A, edited", "saved before the switch");
        let to = t.activate(b).unwrap().id;
        // Meanwhile a sync round brought B's new title into the library.
        l.get_mut(n[1]).unwrap().title.text = "B, from the phone".into();
        assert_eq!(l.get(to).unwrap().title.text, "B, from the phone");
        let back = t.activate(0).unwrap().id;
        assert_eq!(l.get(back).unwrap().title.text, "A, edited");
    }
}
