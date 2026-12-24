//! Every window as you left it (windows.md §3): its place on screen, its
//! panels, its split panes and each pane's tabs with their histories. Kept
//! in `meta` under `KEY` (this Mac's own; not synced), one entry per
//! window, so at launch every window comes back.
//!
//! Without `KEY` (the first launch of this version), the one window is
//! made from the older keys (`window.bounds`, `session.tabs`) as before.
//!
//! This module only turns the list into text and back, dropping what
//! can't be restored; the windows decide when (`app_windows.rs`).

use crate::app::panes::{Node, PaneId, RATIO_MAX, RATIO_MIN};
use crate::session::{WindowPlace, parse_window};
use crate::tabs::{Tab, Tabs};
use learning_skills_core::{DocId, Library};
use serde_json::{Value, json};

pub const KEY: &str = "session.windows";

/// A pane's tabs: each note with its back/forward history, and the one
/// shown.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneTabs {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

/// One window.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowState {
    pub place: Option<WindowPlace>,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub subtree_open: bool,
    /// The right panel's width (0: none saved, the app-wide one).
    pub right_width: f32,
    pub agent_open: bool,
    pub agent_width: f32,
    pub layout: Node,
    pub focused: PaneId,
    pub panes: Vec<(PaneId, PaneTabs)>,
}

fn node_json(n: &Node) -> Value {
    match n {
        Node::Leaf(id) => json!(id),
        Node::Split { ratio, a, b } => json!({ "ratio": (ratio * 1000.).round() / 1000., "a": node_json(a), "b": node_json(b) }),
    }
}

fn node_from(v: &Value, depth: usize) -> Option<Node> {
    // A window has a few panes; a deep tree is a broken one.
    if depth > 16 {
        return None;
    }
    if let Some(id) = v.as_u64() {
        return PaneId::try_from(id).ok().map(Node::Leaf);
    }
    let ratio = (v["ratio"].as_f64()? as f32).clamp(RATIO_MIN, RATIO_MAX);
    let a = node_from(&v["a"], depth + 1)?;
    let b = node_from(&v["b"], depth + 1)?;
    Some(Node::Split { ratio, a: Box::new(a), b: Box::new(b) })
}

fn place_json(w: &WindowPlace) -> Value {
    let r = |x: f32| x.round();
    json!({ "x": r(w.x), "y": r(w.y), "w": r(w.w), "h": r(w.h), "fullscreen": w.fullscreen, "display": w.display })
}

/// The list as kept under `KEY`.
pub fn to_meta(windows: &[WindowState]) -> String {
    let list: Vec<Value> = windows
        .iter()
        .map(|w| {
            let panes: Vec<Value> = w
                .panes
                .iter()
                .map(|(id, p)| {
                    let tabs: Vec<Value> = p
                        .tabs
                        .iter()
                        .map(|t| json!({ "id": t.id.0, "history": t.history.iter().map(|h| h.0).collect::<Vec<_>>(), "cursor": t.cursor }))
                        .collect();
                    json!({ "id": id, "tabs": tabs, "active": p.active })
                })
                .collect();
            json!({
                "place": w.place.as_ref().map(place_json),
                "sidebar_open": w.sidebar_open,
                "sidebar_width": w.sidebar_width.round(),
                "subtree_open": w.subtree_open,
                "right_width": w.right_width.round(),
                "agent_open": w.agent_open,
                "agent_width": w.agent_width.round(),
                "layout": node_json(&w.layout),
                "focused": w.focused,
                "panes": panes,
            })
        })
        .collect();
    Value::Array(list).to_string()
}

fn tab_from(v: &Value) -> Option<Tab> {
    let id = DocId(v["id"].as_u64()?);
    let history = v["history"].as_array().map(|h| h.iter().filter_map(Value::as_u64).map(DocId).collect()).unwrap_or_default();
    Some(Tab { id, history, cursor: v["cursor"].as_u64().unwrap_or(0) as usize })
}

/// One window back from its entry, or None if nothing in it can be shown.
/// Notes gone since are dropped from tabs and histories; a pane left with
/// no tabs goes, and its sibling takes the room; panes the layout doesn't
/// name, or that it names twice, are dropped.
fn window_from(v: &Value, lib: &Library) -> Option<WindowState> {
    let mut layout = node_from(&v["layout"], 0)?;
    let mut panes: Vec<(PaneId, PaneTabs)> = Vec::new();
    for p in v["panes"].as_array()? {
        let Some(id) = p["id"].as_u64().and_then(|i| PaneId::try_from(i).ok()) else { continue };
        if panes.iter().any(|(o, _)| *o == id) {
            continue;
        }
        let kept: Vec<Tab> = p["tabs"].as_array().map(|t| t.iter().filter_map(tab_from).collect()).unwrap_or_default();
        let active = p["active"].as_u64().unwrap_or(0) as usize;
        // Through `Tabs::restored`, so gone notes and repeats drop out.
        if let Some(t) = Tabs::restored(kept, active, lib) {
            panes.push((id, PaneTabs { tabs: t.tabs().to_vec(), active: t.active() }));
        }
    }
    // The layout and the panes agree: each leaf once, each with tabs.
    let mut leaves = layout.leaves();
    let mut seen = Vec::new();
    leaves.retain(|l| {
        let first = !seen.contains(l);
        seen.push(*l);
        first
    });
    if leaves.len() != layout.leaves().len() {
        return None;
    }
    for l in &leaves {
        if !panes.iter().any(|(id, _)| id == l) && !layout.remove(*l) {
            // The last pane, and it has nothing to show.
            return None;
        }
    }
    let leaves = layout.leaves();
    if leaves.iter().any(|l| !panes.iter().any(|(id, _)| id == l)) {
        return None;
    }
    panes.retain(|(id, _)| leaves.contains(id));
    let focused = v["focused"].as_u64().and_then(|f| PaneId::try_from(f).ok()).filter(|f| leaves.contains(f)).unwrap_or(leaves[0]);
    let f = |k: &str| v[k].as_f64().map(|x| x as f32);
    Some(WindowState {
        place: v["place"].is_object().then(|| parse_window(&v["place"].to_string())).flatten(),
        sidebar_open: v["sidebar_open"].as_bool().unwrap_or(true),
        sidebar_width: f("sidebar_width").unwrap_or(0.),
        subtree_open: v["subtree_open"].as_bool().unwrap_or(false),
        right_width: f("right_width").unwrap_or(0.),
        agent_open: v["agent_open"].as_bool().unwrap_or(false),
        agent_width: f("agent_width").unwrap_or(0.),
        layout,
        focused,
        panes,
    })
}

/// The windows kept under `KEY`, each as it can still be shown; windows
/// with nothing left are dropped. Not JSON, or not a list: none.
pub fn from_meta(v: &str, lib: &Library) -> Vec<WindowState> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(v) else { return Vec::new() };
    // A handful of windows; a long list is a broken one.
    list.iter().take(MAX_WINDOWS).filter_map(|w| window_from(w, lib)).collect()
}

/// The first window's place, before the library is open (the window the
/// app opens with goes there).
pub fn first_place(v: &str) -> Option<WindowPlace> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(v) else { return None };
    let p = list.first()?.get("place")?;
    p.is_object().then(|| parse_window(&p.to_string())).flatten()
}

/// The most windows brought back at launch.
pub const MAX_WINDOWS: usize = 12;

#[cfg(test)]
#[path = "window_list_tests.rs"]
mod tests;
