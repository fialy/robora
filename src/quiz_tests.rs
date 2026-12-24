//! The spoken quiz, in a whole `Workspace` on a temporary library, with
//! fake `claude` runs, a recorder for the voice and a stand-in for the
//! mic (`quiz_heard` is what it would hear). Nothing is heard in tests.

use super::*;
use crate::agent_panel::{ClaudeEvent, Line};
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;

#[test]
fn a_stop_phrase_counts_only_as_the_whole_answer() {
    for s in ["stop", "Stop.", "  STOP!  ", "That's enough", "thats enough.", "Klaar", "stoppen", "Genoeg!", "ophouden"] {
        assert!(is_stop_phrase(s), "{s}");
    }
    for s in ["the bus stop", "stop the timer first", "not enough", "klaar is kees", "", "  "] {
        assert!(!is_stop_phrase(s), "{s:?}");
    }
}

#[test]
fn the_tally_and_when_a_quiz_is_done() {
    let mut t = Tally::default();
    t.add(Grade::GotIt);
    t.add(Grade::GotIt);
    t.add(Grade::Missed);
    assert_eq!(t.line(), "2 got it, 0 partly, 1 missed");
    let mut q = Quiz::new("n".into(), "T".into(), Some(2));
    assert!(!q.done());
    q.answers = 2;
    assert!(q.done());
    q.length = None;
    assert!(!q.done(), "until you stop");
}

#[test]
fn the_prompts_say_the_scope_the_length_and_how_to_grade() {
    let p = start_prompt("B-trees", Some(5));
    for want in ["B-trees", "child notes", "not linked notes", "one short question at a time", "study.grade", "5 questions"] {
        assert!(p.contains(want), "{want} in: {p}");
    }
    assert!(start_prompt("B-trees", None).contains("until I say stop"));
    let a = answer_prompt("they stay balanced", 2, Some(5));
    assert!(a.starts_with("they stay balanced") && a.contains("answer 2 of 5") && a.contains("study.grade"), "{a}");
    assert!(answer_prompt("x", 5, Some(5)).contains("last"), "the last answer: summary, no new question");
}

/// What every window test holds: the look, a temporary data folder (never
/// the real library), and the AI's turn.
fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("quiz-{name}"))
}

/// A window with a note open, titled "B-trees".
fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.lib(cx).roots()[0];
        ws.open(id, window, cx);
        ws.shared.update(cx, |s, _| s.library.set_title(id, "B-trees"));
    });
    cx.run_until_parked();
    (ws, cx)
}

/// The next turn's `claude`, faked.
fn next_run(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    tx
}

/// The AI says `text` and ends its turn.
fn reply(tx: &async_channel::Sender<RunEvent>, cx: &mut VisualTestContext, text: &str) {
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(text.into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
}

/// The voice finishes what it was saying, and the quiz looks again.
fn speech_ends(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.chat.read(cx).voice.heard.borrow_mut().push("(done)".into()));
    tick(cx);
}

fn tick(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(TICK * 2);
    cx.run_until_parked();
}

fn listening(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |ws, _| ws.quiz_ear.on)
}

fn quiz(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Quiz> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).quiz.clone())
}

fn log(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Line> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone())
}

fn last_prompt(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap_or_default())
}

fn grade(ws: &Entity<Workspace>, cx: &mut VisualTestContext, question: &str, result: &str) -> Result<String, String> {
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command("study.grade", &json!({ "question": question, "result": result }), crate::app::commands::By::Ai, window, cx)
    })
}

fn start(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let tx = next_run(ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command("study.quiz_voice", &json!({}), crate::app::commands::By::User, window, cx).unwrap();
    });
    cx.run_until_parked();
    tx
}

#[gpui::test]
fn a_quiz_asks_out_loud_listens_by_itself_and_sends_the_answer(cx: &mut TestAppContext) {
    let _guard = guard("loop");
    let (ws, cx) = open(cx);
    let tx = start(&ws, cx);
    assert!(matches!(log(&ws, cx).iter().rev().nth(1), Some(Line::User(u)) if u == "Quiz me out loud on \u{201C}B-trees\u{201D}"));
    assert!(last_prompt(&ws, cx).contains("child notes") && last_prompt(&ws, cx).contains("5 questions"), "the default: 5");
    assert_eq!(quiz(&ws, cx).map(|q| (q.title, q.length)), Some(("B-trees".into(), Some(5))));
    // The question is said whole, past three sentences.
    reply(&tx, cx, "Let's start. One. Two. Three. What is a B-tree?");
    let heard = ws.read_with(cx, |ws, cx| ws.chat.read(cx).voice.heard.borrow().clone());
    assert_eq!(heard.last().map(String::as_str), Some("say en: What is a B-tree?"));
    // Not while it speaks (half-duplex); then by itself.
    tick(cx);
    assert!(!listening(&ws, cx), "the mic stays closed while it speaks");
    speech_ends(&ws, cx);
    assert!(listening(&ws, cx), "your turn: the mic opens by itself");
    // Your answer goes to the AI, said to be answer 1 of 5.
    let tx = next_run(&ws, cx);
    ws.update(cx, |ws, cx| ws.quiz_heard("a balanced search tree".into(), cx));
    cx.run_until_parked();
    assert!(!listening(&ws, cx));
    assert!(matches!(log(&ws, cx).iter().rev().nth(1), Some(Line::User(u)) if u == "a balanced search tree"));
    assert!(last_prompt(&ws, cx).contains("answer 1 of 5"), "{}", last_prompt(&ws, cx));
    reply(&tx, cx, "Right. Next: why balanced?");
    assert_eq!(quiz(&ws, cx).map(|q| q.answers), Some(1));
}

#[gpui::test]
fn grades_go_to_the_tally_and_this_macs_table_only_in_a_quiz(cx: &mut TestAppContext) {
    let _guard = guard("grade");
    let (ws, cx) = open(cx);
    let e = grade(&ws, cx, "What is a B-tree?", "got_it").unwrap_err();
    assert!(e.contains("No spoken quiz"), "{e}");
    assert!(grade(&ws, cx, "q", "perfect").is_err(), "only got_it, partly, missed");
    let _tx = start(&ws, cx);
    assert!(grade(&ws, cx, "What is a B-tree?", "got_it").is_ok());
    assert!(grade(&ws, cx, "Why balanced?", "partly").is_ok());
    assert_eq!(quiz(&ws, cx).map(|q| q.tally), Some(Tally { got_it: 1, partly: 1, missed: 0 }));
    let uid = ws.read_with(cx, |ws, cx| ws.current_uid(cx)).unwrap();
    let mut rows = Vec::new();
    crate::persistence::with_conn(|c| rows = learning_skills_store::quiz::results_in(c, &uid).unwrap());
    assert_eq!(rows.iter().map(|r| (r.question.as_str(), r.grade)).collect::<Vec<_>>(), [("What is a B-tree?", Grade::GotIt), ("Why balanced?", Grade::Partly)]);
}

#[gpui::test]
fn it_ends_after_the_last_answer_s_reply_with_the_tally(cx: &mut TestAppContext) {
    let _guard = guard("ends");
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::settings::QUIZ_LENGTH_KEY, "5");
    let tx = start(&ws, cx);
    reply(&tx, cx, "Question one?");
    for n in 1..=5 {
        speech_ends(&ws, cx);
        assert!(listening(&ws, cx), "answer {n}");
        let tx = next_run(&ws, cx);
        ws.update(cx, |ws, cx| ws.quiz_heard(format!("answer {n}"), cx));
        cx.run_until_parked();
        grade(&ws, cx, &format!("q{n}"), if n == 3 { "missed" } else { "got_it" }).unwrap();
        reply(&tx, cx, if n < 5 { "Good. Next?" } else { "Good. That's all: well done." });
    }
    assert!(quiz(&ws, cx).is_some(), "the summary is still being said");
    speech_ends(&ws, cx);
    assert!(quiz(&ws, cx).is_none() && !listening(&ws, cx), "over: the mic doesn't open again");
    assert!(matches!(log(&ws, cx).last(), Some(Line::System(s)) if s == "Quiz done: 4 got it, 0 partly, 1 missed."), "{:?}", log(&ws, cx).last());
    tick(cx);
    assert!(!listening(&ws, cx));
}

#[gpui::test]
fn a_stop_phrase_ends_it_without_sending(cx: &mut TestAppContext) {
    let _guard = guard("stop-phrase");
    let (ws, cx) = open(cx);
    let tx = start(&ws, cx);
    reply(&tx, cx, "What is a B-tree?");
    speech_ends(&ws, cx);
    let before = log(&ws, cx).len();
    ws.update(cx, |ws, cx| ws.quiz_heard("Klaar.".into(), cx));
    cx.run_until_parked();
    assert!(quiz(&ws, cx).is_none() && !listening(&ws, cx));
    let l = log(&ws, cx);
    assert_eq!(l.len(), before + 1, "nothing sent");
    assert!(matches!(l.last(), Some(Line::System(s)) if s == "Quiz stopped: 0 got it, 0 partly, 0 missed."));
    // "The bus stop" is an answer.
    let tx = start(&ws, cx);
    reply(&tx, cx, "Where do you wait?");
    speech_ends(&ws, cx);
    let _tx = next_run(&ws, cx);
    ws.update(cx, |ws, cx| ws.quiz_heard("the bus stop".into(), cx));
    cx.run_until_parked();
    assert_eq!(quiz(&ws, cx).map(|q| q.answers), Some(1));
}

#[gpui::test]
fn cmd_period_and_esc_end_it_and_close_the_mic(cx: &mut TestAppContext) {
    let _guard = guard("stop");
    let (ws, cx) = open(cx);
    let tx = start(&ws, cx);
    reply(&tx, cx, "What is a B-tree?");
    speech_ends(&ws, cx);
    assert!(listening(&ws, cx));
    ws.update_in(cx, |ws, window, cx| ws.stop_ai_on_escape(window, cx));
    assert!(quiz(&ws, cx).is_none() && !listening(&ws, cx), "Esc, while it listens");
    tick(cx);
    assert!(!listening(&ws, cx), "and it stays closed");
    // ⌘. while it asks.
    let tx = start(&ws, cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("What is".into()))).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.stop_ai(cx));
    assert!(quiz(&ws, cx).is_none());
    tick(cx);
    assert!(!listening(&ws, cx));
    // Another chat: the quiz was this one's.
    let tx = start(&ws, cx);
    reply(&tx, cx, "What is a B-tree?");
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.new_chat(cx)));
    assert!(quiz(&ws, cx).is_none());
    speech_ends(&ws, cx);
    assert!(!listening(&ws, cx));
}

#[gpui::test]
fn the_mic_never_opens_by_itself_outside_a_quiz(cx: &mut TestAppContext) {
    let _guard = guard("no-quiz");
    let (ws, cx) = open(cx);
    let tx = next_run(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("what is a b-tree", cx);
        ws.dictated = Some("what is a b-tree".into());
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    reply(&tx, cx, "A balanced tree.");
    speech_ends(&ws, cx);
    tick(cx);
    assert!(!listening(&ws, cx));
    assert!(ws.read_with(cx, |ws, _| ws.quiz_ear.rec.is_none()));
}

#[gpui::test]
fn a_typed_answer_in_a_quiz_counts_and_a_quiz_needs_an_open_note(cx: &mut TestAppContext) {
    let _guard = guard("typed");
    let (ws, cx) = open(cx);
    let tx = start(&ws, cx);
    reply(&tx, cx, "What is a B-tree?");
    let _tx = next_run(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("a tree", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(quiz(&ws, cx).map(|q| q.answers), Some(1));
    assert!(last_prompt(&ws, cx).contains("answer 1 of 5"));
    ws.update(cx, |ws, cx| ws.stop_ai(cx));
    // No note open: nothing starts.
    ws.update(cx, |ws, cx| {
        ws.current = None;
        ws.start_quiz(cx);
    });
    cx.run_until_parked();
    assert!(quiz(&ws, cx).is_none());
}

#[gpui::test]
fn until_you_stop_and_ten_from_the_setting(cx: &mut TestAppContext) {
    let _guard = guard("length");
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::settings::QUIZ_LENGTH_KEY, "10");
    let _tx = start(&ws, cx);
    assert_eq!(quiz(&ws, cx).and_then(|q| q.length), Some(10));
    ws.update(cx, |ws, cx| ws.stop_ai(cx));
    crate::persistence::write_meta(crate::settings::QUIZ_LENGTH_KEY, "0");
    let _tx = start(&ws, cx);
    assert_eq!(quiz(&ws, cx).map(|q| q.length), Some(None));
    assert!(last_prompt(&ws, cx).contains("until I say stop"));
}

/// The composer has no quiz button and no ⌥Space switch; the tally shows
/// above it in a quiz.
#[gpui::test]
fn the_composer_has_no_quiz_button_and_shows_the_tally(cx: &mut TestAppContext) {
    let _guard = guard("drawn");
    let (ws, cx) = open(cx);
    show_panel(&ws, cx);
    assert!(cx.debug_bounds("agent-composer").is_some());
    for gone in ["agent-quiz", "ptt-target", "quiz-strip"] {
        assert!(cx.debug_bounds(gone).is_none(), "{gone}");
    }
    let tx = start(&ws, cx);
    reply(&tx, cx, "What is a B-tree?");
    grade(&ws, cx, "q", "got_it").unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("quiz-strip").is_some(), "the tally");
}

/// The three menus Quiz Me Out Loud is in.
#[derive(Clone, Copy, Debug)]
enum From {
    Options,
    Row,
    Tab,
}

impl From {
    const ALL: [From; 3] = [From::Options, From::Row, From::Tab];

    fn item(self) -> &'static str {
        match self {
            From::Options => "opt-quiz",
            From::Row => "row-menu-quiz",
            From::Tab => "tab-menu-quiz",
        }
    }
}

fn show_panel(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
}

/// Opens the menu of note `id` and picks Quiz Me Out Loud. (The ⋯ menu is
/// the open note's.)
fn pick(ws: &Entity<Workspace>, from: From, id: DocId, cx: &mut VisualTestContext) {
    use crate::sidebar::{RowKey, RowMenu, Slot};
    let pos = gpui::point(gpui::px(120.), gpui::px(60.));
    ws.update(cx, |ws, cx| {
        let row = match from {
            From::Options => {
                ws.options_menu = Some(gpui::point(gpui::px(400.), gpui::px(60.)));
                return cx.notify();
            }
            From::Row => RowKey::Doc(id, Slot::Tree),
            From::Tab => RowKey::Tab(id),
        };
        ws.row_menu = Some(RowMenu { row, pos, corner: gpui::Anchor::TopLeft });
        cx.notify();
    });
    cx.run_until_parked();
    let b = cx.debug_bounds(from.item()).unwrap_or_else(|| panic!("{from:?}: the item is there"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

/// The open note, and another one in a tab of its own behind it.
fn two_notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId) {
    let two = ws.update_in(cx, |ws, window, cx| {
        let one = ws.current.unwrap();
        let other = ws.shared.update(cx, |s, _| s.library.create_note("SYNC TEST quiz", None).unwrap());
        ws.open_in_new_tab(other, true, window, cx);
        (one, other)
    });
    cx.run_until_parked();
    two
}

#[gpui::test]
fn each_menu_starts_it_on_its_own_note(cx: &mut TestAppContext) {
    let _guard = guard("menus");
    let (ws, cx) = open(cx);
    let (one, other) = two_notes(&ws, cx);
    for from in From::ALL {
        ws.update_in(cx, |ws, window, cx| {
            ws.agent_open = false;
            ws.open(one, window, cx);
        });
        cx.run_until_parked();
        let id = if matches!(from, From::Options) { one } else { other };
        let _tx = next_run(&ws, cx);
        pick(&ws, from, id, cx);
        ws.read_with(cx, |ws, cx| {
            let uid = ws.lib(cx).slug(id).unwrap();
            assert_eq!(ws.chat.read(cx).quiz.as_ref().map(|q| q.note.as_str()), Some(uid), "{from:?}: on that note");
            assert_eq!(ws.current, Some(id), "{from:?}: and it's open");
            assert!(ws.agent_open, "{from:?}: with the panel, as the microphone opens by itself");
            assert!(ws.row_menu.is_none() && ws.options_menu.is_none(), "{from:?}: the menu closed");
        });
        // One runs: every menu's item is off.
        let prompts = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len());
        for again in From::ALL {
            pick(&ws, again, one, cx);
            assert_eq!(ws.read_with(cx, |ws, _| (ws.current, ws.row_menu.is_some() || ws.options_menu.is_some())), (Some(id), true), "{again:?}: off");
            ws.update(cx, |ws, _| (ws.row_menu, ws.options_menu) = (None, None));
        }
        assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len()), prompts, "nothing more sent");
        ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
        cx.run_until_parked();
        assert!(quiz(&ws, cx).is_none());
    }
}

/// "Stop the assistant first (…)" names the key bound to Stop, read from
/// the bindings: bound to another key, the notice and the New Chat
/// button's tooltip name that one; with none, no key.
#[gpui::test]
fn the_stop_first_notice_names_the_key_bound_to_stop(cx: &mut TestAppContext) {
    let _guard = guard("stop-key");
    let (ws, cx) = open(cx);
    let (_, other) = two_notes(&ws, cx);
    let notice = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text());
    let _tx = next_run(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("a question", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        assert_eq!(crate::app::commands::stop_first(cx), "Stop the assistant first", "no key: the words alone");
        cx.bind_keys([gpui::KeyBinding::new("cmd-shift-y", crate::app::StopAi, Some("Workspace"))]);
    });
    let key = crate::shortcuts::mac_typed("cmd-shift-y");
    pick(&ws, From::Row, other, cx);
    assert_eq!(notice(&ws, cx), Some(format!("Stop the assistant first ({key}).")), "the quiz's notice");
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.notice = None));
    ws.update_in(cx, |ws, window, cx| ws.run_action(&crate::app::NewChat, window, cx));
    assert_eq!(notice(&ws, cx), Some(format!("Stop the assistant first ({key}).")), "New Chat's notice");
    assert_eq!(cx.update(|_, cx| crate::app::commands::stop_first(cx)), format!("Stop the assistant first ({key})"), "the New Chat button's tooltip");
}

/// The assistant is busy, or Live is on: it says so, and the note isn't
/// opened.
#[gpui::test]
fn when_it_cant_start_the_note_isnt_opened(cx: &mut TestAppContext) {
    let _guard = guard("busy");
    let (ws, cx) = open(cx);
    let (one, other) = two_notes(&ws, cx);
    let notice = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text());
    let _tx = next_run(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("a question", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    pick(&ws, From::Row, other, cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some("Stop the assistant first (\u{2318}.)."));
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(one));
    ws.update(cx, |ws, cx| {
        ws.stop_ai(cx);
        ws.live_on = true;
    });
    pick(&ws, From::Tab, other, cx);
    assert_eq!(notice(&ws, cx).as_deref(), Some("Stop Live first."));
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(one));
    ws.update(cx, |ws, _| ws.live_on = false);
    assert!(quiz(&ws, cx).is_none());
}

/// A note locked from the assistant: no quiz, nothing sent, its title
/// nowhere in the chat or a prompt; the menus' item is off.
#[gpui::test]
fn a_locked_note_is_never_quizzed(cx: &mut TestAppContext) {
    let _guard = guard("locked");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[id], true).unwrap();
    });
    let prompts = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len());
    let _tx = start(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    for from in From::ALL {
        pick(&ws, from, id, cx);
        assert!(ws.read_with(cx, |ws, _| ws.row_menu.is_some() || ws.options_menu.is_some()), "{from:?}: off");
        ws.update(cx, |ws, _| (ws.row_menu, ws.options_menu) = (None, None));
    }
    assert!(quiz(&ws, cx).is_none(), "no quiz on a locked note");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len()), prompts, "nothing sent");
    let leaked = log(&ws, cx).iter().any(|l| matches!(l, Line::User(t) | Line::System(t) | Line::Assistant(t) if t.contains("B-trees")));
    assert!(!leaked, "the title isn't in the chat");
}
