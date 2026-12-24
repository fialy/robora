//! The AI's Undo list and deletes that travel by sync
//! (ai-undo-survives-restart.md, follow-ups 1 and 6, and the manager's
//! revive test): a real round with a paired test phone, made-up notes.
use crate::ai_journal::{self, Applying};
use crate::mcp::{Asked, Outcome};
use crate::phone_harness_tests::{mac_round, note_from_phone, open, pair_phone, stop_hub};
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;

const MARKER: &str = "PULLED-DELETE-MARKER-77";

fn held() -> impl Sized {
    (crate::design::theme_tests::hold_look(), crate::ai_ask::tests::turn())
}

/// The undo file or its log holds `s`.
fn file_holds(s: &str) -> bool {
    let f = crate::ai_undo_file::path();
    [f.clone(), f.with_file_name("ai-undo.db-wal")].iter().any(|p| std::fs::read(p).unwrap_or_default().windows(s.len()).any(|w| w == s.as_bytes()))
}

fn ai_call(ws: &gpui::Entity<crate::app::Workspace>, tool: &str, args: serde_json::Value, cx: &mut VisualTestContext) {
    let _t = Applying::new(Some(ai_journal::new_turn()));
    let r = ws.update_in(cx, |ws, window, cx| ws.apply_call(tool, &args, Asked::Yes, window, cx));
    cx.run_until_parked();
    assert!(matches!(r, Ok(Outcome::Done(_))), "{tool}: {r:?}");
}

fn restart() {
    ai_journal::journal().entries.clear();
    ai_journal::as_at_launch();
    ai_journal::load_at_start();
}

/// Follow-up 1: deleted on the phone while Deleted Notes is off on the
/// Mac: gone for good here, so its text leaves the file and its log.
#[gpui::test]
fn a_pulled_delete_with_deleted_notes_off_leaves_the_file(cx: &mut TestAppContext) {
    let _h = held();
    let dir = crate::persistence::TestDir::new("undo-pulled-off");
    let (ws, cx) = open(cx);
    ai_journal::journal().entries.clear();
    ai_journal::as_at_launch();
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST pulled", &format!("{MARKER} as written"), &ws, cx);
    ai_call(&ws, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "Plain now." }), cx);
    assert!(file_holds(MARKER), "the AI's entry holds the old text");
    mac_round(&ws, cx);
    phone.sync();
    phone.engine.delete(uid).unwrap();
    phone.sync();
    mac_round(&ws, cx);
    assert!(!ws.read_with(cx, |ws, cx| ws.lib(cx).contains(id)), "deleted here by the round");
    assert!(!file_holds(MARKER), "its text is out of the file and its log");
    restart();
    assert!(ai_journal::journal().entries.iter().all(|e| e.notes.iter().all(|t| t.id != id)), "no Undo for it");
    stop_hub(&ws, cx);
}

/// Follow-up 6: the same with Deleted Notes on: it's in Deleted Notes,
/// and its Undo stays until it's emptied.
#[gpui::test]
fn a_pulled_delete_with_deleted_notes_on_keeps_its_undo(cx: &mut TestAppContext) {
    let _h = held();
    let dir = crate::persistence::TestDir::new("undo-pulled-on");
    let (ws, cx) = open(cx);
    ai_journal::journal().entries.clear();
    ai_journal::as_at_launch();
    let phone = pair_phone(&ws, &dir, cx);
    let (id, uid) = note_from_phone(&phone, "SYNC TEST pulled on", &format!("{MARKER} as written"), &ws, cx);
    ai_call(&ws, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "Plain now." }), cx);
    mac_round(&ws, cx);
    phone.sync();
    phone.engine.delete(uid).unwrap();
    phone.sync();
    mac_round(&ws, cx);
    assert!(!ws.read_with(cx, |ws, cx| ws.lib(cx).contains(id)));
    assert!(file_holds(MARKER), "in Deleted Notes: kept");
    stop_hub(&ws, cx);
}

/// A round that deletes one note strips only that one: another note's
/// AI edit keeps its Undo (Deleted Notes off).
#[gpui::test]
fn a_pulled_delete_strips_only_the_notes_that_round_removed(cx: &mut TestAppContext) {
    let _h = held();
    let dir = crate::persistence::TestDir::new("undo-pulled-other");
    let (ws, cx) = open(cx);
    ai_journal::journal().entries.clear();
    ai_journal::as_at_launch();
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let phone = pair_phone(&ws, &dir, cx);
    let (a, _) = note_from_phone(&phone, "SYNC TEST stays", &format!("{MARKER} kept for Undo"), &ws, cx);
    let (b, other) = note_from_phone(&phone, "SYNC TEST phone deletes", "OTHER-NOTE-WORDS here", &ws, cx);
    ai_call(&ws, "write_note", json!({ "id_or_slug": a.0.to_string(), "markdown": "A, by the AI." }), cx);
    ai_call(&ws, "write_note", json!({ "id_or_slug": b.0.to_string(), "markdown": "B, by the AI." }), cx);
    mac_round(&ws, cx);
    phone.sync();
    phone.engine.delete(other).unwrap();
    phone.sync();
    mac_round(&ws, cx);
    assert!(!file_holds("OTHER-NOTE-WORDS"), "the deleted one's text went");
    assert!(file_holds(MARKER), "the other note's Undo stays");
    let undo_a = ai_journal::journal().entries.iter().find(|e| e.notes.iter().any(|t| t.id == a)).map(|e| e.id).unwrap();
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(undo_a, cx)).is_some());
    stop_hub(&ws, cx);
}
