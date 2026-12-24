//! The frame log's "content height" is the open note's, and only its: the
//! AI panel's messages and the search's preview are editors too, and
//! when they reported, every streamed frame read as a jump between them.

use crate::agent_panel::ClaudeEvent;
use crate::chat::RunEvent;
use gpui::{TestAppContext, VisualTestContext};

#[gpui::test]
fn only_the_open_notes_editor_reports_its_height(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("frame-log-note-height");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx): (_, &mut VisualTestContext) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    // A turn: his message and a reply, each an editor of its own.
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("SYNC TEST a question", cx);
        ws.send_agent_message(window, cx);
    });
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST an answer.".into()))).unwrap();
    cx.run_until_parked();
    // The search open, its preview drawn beside the note.
    ws.update_in(cx, |ws, window, cx| ws.open_search(window, cx));
    cx.run_until_parked();
    crate::frame_log::take_reported();
    // Frames while the reply streams.
    for word in [" More", " words."] {
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(word.into()))).unwrap();
        ws.update(cx, |ws, cx| {
            ws.editor.update(cx, |_, cx| cx.notify());
            for v in ws.reply_views.values() {
                v.editor.update(cx, |_, cx| cx.notify());
            }
            ws.search.preview.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();
    }
    let note = ws.read_with(cx, |ws, _| ws.editor.entity_id());
    assert!(ws.read_with(cx, |ws, _| !ws.reply_views.is_empty()), "the turn has message views");
    let reported = crate::frame_log::take_reported();
    assert!(reported.contains(&note), "the note's editor reports: {reported:?}");
    assert!(reported.iter().all(|id| *id == note), "only the note's editor reports, not {:?} (note {note:?})", reported.iter().filter(|id| **id != note).collect::<Vec<_>>());
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
}
