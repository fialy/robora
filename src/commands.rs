//! One command list (`docs/design/ai-control.md` §1): every workspace
//! action is a command here, with its id, title, effect, whether the AI
//! may run it, its arguments and its shortcuts. The keys, the menus (they
//! show the keys bound here) and, later, the AI's `run_command` all go
//! through this table, so they can't drift apart.
//!
//! `Workspace::run_command` is the one way to run a command; each gpui
//! action's handler is a one-line call to it (`run_action`).

use super::*;
use learning_skills_core::ai_access::Effect;
use serde_json::{Value, json};

/// Who runs a command: the user (a key, a menu, a click) or the AI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    User,
    Ai,
}

/// An argument's kind; checked at the boundary before a command runs.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A whole number in `min..=max`.
    Int { min: i64, max: i64 },
    /// Markdown, at most this many bytes.
    Markdown { max: usize },
    /// A block's id in the open note (a string of digits).
    Block,
    /// Up to this many block ids, as `Block`.
    Blocks { max: usize },
    /// A note: its id (as a string) or slug. Found in the library when
    /// the call is planned; a locked one is "no such note".
    Note,
    /// One of these words.
    Choice(&'static [&'static str]),
    /// Plain text, at most this many bytes.
    Text { max: usize },
}

/// The Markdown one edit may carry.
pub const MAX_EDIT: usize = 1 << 20;

/// The edits where you are: they change the open note.
/// A reply's insert whose reply has gone by the click (a chat switch, a
/// cut).
pub const REPLY_GONE: &str = "That reply is no longer here.";
/// A reply's insert at the note's end: the caret's paragraph had gone.
pub const AT_END: &str = "Inserted at the end: the cursor\u{2019}s paragraph changed.";


pub const EDITS_HERE: &[&str] = &["edit.insert_at_cursor", "edit.replace_selection", "edit.add_after"];

#[derive(Clone, Copy, Debug)]
pub struct Arg {
    pub name: &'static str,
    pub kind: Kind,
    /// It may be left out.
    pub optional: bool,
}

const fn arg(name: &'static str, kind: Kind) -> Arg {
    Arg { name, kind, optional: false }
}

const fn opt(name: &'static str, kind: Kind) -> Arg {
    Arg { name, kind, optional: true }
}

#[derive(Debug)]
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub effect: Effect,
    /// The AI may run it. Never: windows, Settings, the provider, the
    /// microphone, anything that loosens its own limits.
    pub ai: bool,
    pub args: &'static [Arg],
}

const fn cmd(id: &'static str, title: &'static str, effect: Effect, ai: bool) -> Command {
    Command { id, title, effect, ai, args: &[] }
}

/// The commands. The AI's view of them (`list_commands`) and `run_command`
/// as a tool come in the next step.
pub static COMMANDS: &[Command] = &[
    cmd("note.new", "New note", Effect::Edit, true),
    cmd("recording.toggle", "Start or stop recording", Effect::Edit, false),
    cmd("panel.sidebar", "Show or hide the sidebar", Effect::Navigate, true),
    cmd("panel.subtree", "Show or hide the notes under this one", Effect::Navigate, true),
    cmd("panel.study", "Show or hide the Study list", Effect::Navigate, true),
    cmd("panel.agent", "Show or hide the AI panel", Effect::Navigate, true),
    cmd("focus.note", "Go back to the note", Effect::Navigate, false),
    cmd("focus.agent", "Go to the AI panel's field, or close it from there", Effect::Navigate, false),
    cmd("focus.sidebar", "Move the keys to the sidebar", Effect::Navigate, false),
    cmd("focus.right", "Move the keys to the notes under this one", Effect::Navigate, false),
    cmd("focus.tabs", "Move the keys to the tabs", Effect::Navigate, false),
    cmd("search.titles", "Search titles only", Effect::Navigate, false),
    cmd("tab.switch_picker", "Switch to an open tab", Effect::Navigate, false),
    cmd("tab.close_keep_window", "Close the tab, never the window", Effect::Navigate, false),
    cmd("panel.outline", "Show the outline, or the notes under this one", Effect::Navigate, false),
    cmd("search.word", "Search for the word under the cursor", Effect::Navigate, false),
    cmd("search.recent", "Recent notes", Effect::Navigate, false),
    cmd("sidebar.reveal_open", "Show the open note in the sidebar", Effect::Navigate, false),
    cmd("pane.open_right", "Open this note to the right", Effect::Navigate, false),
    cmd("ai.ask_about", "Ask the AI about this note, or the selection", Effect::Navigate, false),
    cmd("note.move_picker", "Move this note to\u{2026}", Effect::Navigate, false),
    cmd("note.delete", "Delete this note (asks first)", Effect::Edit, false),
    cmd("study.session", "Start, pause or resume a study session", Effect::Edit, false),
    cmd("live.toggle", "Start or stop Live (the microphone)", Effect::Edit, false),
    cmd("ai.provider", "Switch between Claude Code and Ollama", Effect::Edit, false),
    cmd("editor.vim", "Turn Vim keys on or off", Effect::Edit, false),
    cmd("sidebar.previous", "The note above in the sidebar", Effect::Navigate, true),
    cmd("sidebar.next", "The note below in the sidebar", Effect::Navigate, true),
    cmd("sidebar.fold", "Fold the note in the sidebar", Effect::Navigate, true),
    cmd("sidebar.unfold", "Unfold the note in the sidebar", Effect::Navigate, true),
    Command {
        id: "search.open",
        title: "Open search (with a query: its results)",
        effect: Effect::Navigate,
        ai: true,
        args: &[opt("query", Kind::Text { max: 200 })],
    },
    Command {
        id: "note.open",
        title: "Open a note here, or in a new tab",
        effect: Effect::Navigate,
        ai: true,
        args: &[arg("note", Kind::Note), opt("where", Kind::Choice(&["here", "new_tab"]))],
    },
    Command {
        id: "sidebar.reveal",
        title: "Show a note in the sidebar (its parents unfolded)",
        effect: Effect::Navigate,
        ai: true,
        args: &[arg("note", Kind::Note)],
    },
    Command {
        id: "show.scroll_to",
        title: "Scroll to a block of a note, lit up for a moment (opens the note if it isn't open)",
        effect: Effect::Show,
        ai: true,
        args: &[arg("note", Kind::Note), arg("block", Kind::Block)],
    },
    Command {
        id: "show.highlight",
        title: "Light up blocks of a note for a few seconds (opens the note if it isn't open)",
        effect: Effect::Show,
        ai: true,
        args: &[arg("note", Kind::Note), arg("blocks", Kind::Blocks { max: 50 })],
    },
    cmd("nav.back", "Back", Effect::Navigate, true),
    cmd("nav.forward", "Forward", Effect::Navigate, true),
    cmd("tree.parent", "Go to the parent note", Effect::Navigate, true),
    cmd("tree.child", "Go into a child note", Effect::Navigate, true),
    cmd("tree.next", "Next note at this level", Effect::Navigate, true),
    cmd("tree.previous", "Previous note at this level", Effect::Navigate, true),
    cmd("tab.new", "New tab", Effect::Navigate, true),
    cmd("tab.close", "Close the tab", Effect::Navigate, true),
    cmd("tab.reopen", "Reopen the closed tab", Effect::Navigate, true),
    cmd("tab.next", "Next tab", Effect::Navigate, true),
    cmd("tab.previous", "Previous tab", Effect::Navigate, true),
    Command {
        id: "tab.go",
        title: "Go to tab n (9: the last)",
        effect: Effect::Navigate,
        ai: true,
        args: &[arg("n", Kind::Int { min: 1, max: 9 })],
    },
    Command {
        id: "edit.insert_at_cursor",
        title: "Insert Markdown at the cursor in the open note",
        effect: Effect::Edit,
        ai: true,
        args: &[arg("markdown", Kind::Markdown { max: MAX_EDIT })],
    },
    Command {
        id: "edit.replace_selection",
        title: "Replace the selection in the open note with Markdown",
        effect: Effect::Edit,
        ai: true,
        args: &[arg("markdown", Kind::Markdown { max: MAX_EDIT })],
    },
    Command {
        id: "edit.add_after",
        title: "Add Markdown after a block of the open note (get_context gives the block ids)",
        effect: Effect::Edit,
        ai: true,
        args: &[arg("block", Kind::Block), arg("markdown", Kind::Markdown { max: MAX_EDIT })],
    },
    Command {
        id: "note.rename",
        title: "Rename a note",
        effect: Effect::Edit,
        ai: true,
        args: &[arg("note", Kind::Note), arg("title", Kind::Text { max: 200 })],
    },
    Command {
        id: "note.move",
        title: "Move a note under another (no parent: to the top), at an index among its new siblings as list_notes shows them (none: last)",
        effect: Effect::Edit,
        ai: true,
        args: &[arg("note", Kind::Note), opt("parent", Kind::Note), opt("index", Kind::Int { min: 0, max: 100_000 })],
    },
    cmd("window.new", "New window", Effect::Navigate, false),
    cmd("packs.find", "Find packs", Effect::Navigate, false),
    cmd("window.close", "Close the window", Effect::Navigate, false),
    cmd("app.settings", "Settings", Effect::Navigate, false),
    cmd("app.about", "About", Effect::Navigate, false),
    cmd("app.shortcuts", "Keyboard shortcuts", Effect::Navigate, false),
    cmd("app.feedback", "Send feedback", Effect::Navigate, false),
    // The AI can't undo its own actions: you do, from the panel and the
    // activity list (step 5); ⌘Z in the note undoes its edit there too.
    cmd("ai.undo", "Undo the assistant's last change", Effect::Edit, false),
    // The AI panel's chat: yours (the AI works in the chat you're in).
    cmd("chat.new", "New chat", Effect::Navigate, false),
    cmd("chat.history", "Chat history", Effect::Navigate, false),
    // The owner's only: the AI doesn't open Deleted Notes.
    cmd("trash.open", "Deleted Notes", Effect::Navigate, false),
    // The AI can't stop itself from being stopped: yours only.
    cmd("ai.stop", "Stop the assistant", Effect::Navigate, false),
    // The quiz opens the mic: yours only. Grading changes no note.
    cmd("study.quiz_voice", "Quiz me out loud on this note", Effect::Navigate, false),
    // The mic: yours only.
    cmd("voice.push_to_talk", "Hold to talk (push-to-talk)", Effect::Navigate, false),
    Command {
        id: "study.grade",
        title: "In a spoken quiz: record how the user's answer went (got_it, partly or missed), after each answer",
        effect: Effect::Read,
        ai: true,
        args: &[arg("question", Kind::Text { max: 500 }), arg("result", Kind::Choice(&["got_it", "partly", "missed"]))],
    },
];

/// A command as `list_commands` shows it to the AI.
pub fn describe(c: &Command) -> Value {
    let args: serde_json::Map<String, Value> = c
        .args
        .iter()
        .map(|a| {
            let k = match a.kind {
                Kind::Int { min, max } => format!("a whole number from {min} to {max}"),
                Kind::Markdown { .. } => "Markdown".to_string(),
                Kind::Block => "a block id from get_context, as a string".to_string(),
                Kind::Blocks { max } => format!("a list of up to {max} block ids, as strings"),
                Kind::Note => "a note's id (as a string) or slug".to_string(),
                Kind::Choice(words) => format!("one of: {}", words.join(", ")),
                Kind::Text { max } => format!("text, up to {max} bytes"),
            };
            let k = if a.optional { format!("{k} (may be left out)") } else { k };
            (a.name.to_string(), json!(k))
        })
        .collect();
    let effect = match c.effect {
        Effect::Read => "read",
        Effect::Navigate => "navigate",
        Effect::Show => "show",
        Effect::Edit => "edit",
        Effect::Delete => "delete",
    };
    json!({ "id": c.id, "does": c.title, "args": args, "effect": effect })
}

pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// May `by` run `id` with `args`? Its command if so; otherwise why not.
/// Unknown ids, commands the AI may not run, missing, unknown or
/// out-of-range arguments are refused, nothing done.
pub fn check(id: &str, args: &Value, by: By) -> Result<&'static Command, String> {
    let c = command(id).ok_or_else(|| format!("no command \u{201C}{id}\u{201D}"))?;
    if by == By::Ai && !c.ai {
        return Err(format!("\u{201C}{id}\u{201D} is for the user only; nothing was done"));
    }
    let obj = match args {
        Value::Null => serde_json::Map::new(),
        Value::Object(m) => m.clone(),
        _ => return Err(format!("{id}: the arguments must be an object")),
    };
    if let Some(k) = obj.keys().find(|k| !c.args.iter().any(|a| a.name == k.as_str())) {
        return Err(format!("{id}: no argument \u{201C}{k}\u{201D}"));
    }
    for a in c.args {
        let v = match obj.get(a.name) {
            Some(v) => v,
            None if a.optional => continue,
            None => return Err(format!("{id}: \u{201C}{}\u{201D} is missing", a.name)),
        };
        let is_block = |v: &Value| v.as_str().map(str::parse::<u64>).is_some_and(|n| n.is_ok_and(|n| n > 0));
        match a.kind {
            Kind::Int { min, max } => match v.as_i64() {
                Some(n) if (min..=max).contains(&n) => {}
                _ => return Err(format!("{id}: \u{201C}{}\u{201D} must be a whole number from {min} to {max}", a.name)),
            },
            Kind::Markdown { max } => match v.as_str() {
                Some(s) if s.len() <= max => {}
                Some(_) => return Err(format!("{id}: \u{201C}{}\u{201D} is longer than {max} bytes; nothing was changed", a.name)),
                None => return Err(format!("{id}: \u{201C}{}\u{201D} must be a string of Markdown", a.name)),
            },
            Kind::Block => {
                if !is_block(v) {
                    return Err(format!("{id}: \u{201C}{}\u{201D} must be a block id from get_context, as a string", a.name));
                }
            }
            Kind::Blocks { max } => match v.as_array() {
                Some(l) if !l.is_empty() && l.len() <= max && l.iter().all(is_block) => {}
                _ => return Err(format!("{id}: \u{201C}{}\u{201D} must be a list of 1 to {max} block ids from get_context, as strings", a.name)),
            },
            Kind::Note => match v.as_str() {
                Some(s) if !s.is_empty() && s.len() <= 200 => {}
                _ => return Err(format!("{id}: \u{201C}{}\u{201D} must be a note's id (as a string) or slug", a.name)),
            },
            Kind::Choice(words) => match v.as_str() {
                Some(s) if words.contains(&s) => {}
                _ => return Err(format!("{id}: \u{201C}{}\u{201D} must be one of: {}", a.name, words.join(", "))),
            },
            Kind::Text { max } => match v.as_str() {
                Some(s) if s.len() <= max => {}
                _ => return Err(format!("{id}: \u{201C}{}\u{201D} must be text of at most {max} bytes", a.name)),
            },
        }
    }
    Ok(c)
}

/// A gpui action, its command (with its arguments) and the keys bound to
/// it in the workspace.
struct Shortcut {
    is: fn(&dyn Action) -> bool,
    bind: fn(&'static str, &App) -> KeyBinding,
    id: &'static str,
    n: Option<i64>,
    keys: &'static [&'static str],
}

macro_rules! shortcut {
    ($action:ty, $id:literal, [$($key:literal),*]) => {
        shortcut!($action, $id, None, [$($key),*])
    };
    ($action:ty, $id:literal, $n:expr, [$($key:literal),*]) => {
        Shortcut {
            is: |a| a.as_any().is::<$action>(),
            bind: |k, cx| binding(k, Box::new(<$action>::default()), cx),
            id: $id,
            n: $n,
            keys: &[$($key),*],
        }
    };
}

/// In the order the keys were bound before: a menu shows a command's
/// first key (⌃Tab before ⌘⇧]).
static SHORTCUTS: &[Shortcut] = &[
    shortcut!(NewDoc, "note.new", ["cmd-n"]),
    shortcut!(ToggleSidebar, "panel.sidebar", ["cmd-shift-l"]),
    shortcut!(ToggleSubtree, "panel.subtree", ["cmd-shift-r"]),
    shortcut!(ToggleStudy, "panel.study", ["cmd-\\"]),
    shortcut!(ToggleStudySession, "study.session", ["cmd-shift-s"]),
    // ⌘J is "Go to AI Panel" (focus-keys.md): to its field first. The
    // View menu's Show / Hide only shows or hides it.
    shortcut!(ToggleAgent, "panel.agent", []),
    shortcut!(FocusAgent, "focus.agent", ["cmd-j"]),
    shortcut!(ToggleLive, "live.toggle", ["cmd-shift-i"]),
    // Sidebar nav: cmd-opt-arrow, so it doesn't fight the editor's own
    // arrows. Moving opens the note in place.
    shortcut!(SidebarPrev, "sidebar.previous", []),
    shortcut!(SidebarNext, "sidebar.next", []),
    shortcut!(SidebarFold, "sidebar.fold", []),
    shortcut!(SidebarUnfold, "sidebar.unfold", []),
    shortcut!(OpenSearch, "search.open", ["cmd-k"]),
    // Back and forward through the notes opened, as the arrows do.
    shortcut!(NavBack, "nav.back", ["cmd-["]),
    shortcut!(NavForward, "nav.forward", ["cmd-]"]),
    shortcut!(NewTab, "tab.new", ["cmd-t"]),
    shortcut!(CloseTab, "tab.close", ["cmd-w"]),
    shortcut!(ReopenClosedTab, "tab.reopen", ["cmd-shift-t"]),
    shortcut!(NextTab, "tab.next", ["ctrl-tab", "cmd-shift-]"]),
    shortcut!(PreviousTab, "tab.previous", ["ctrl-shift-tab", "cmd-shift-["]),
    shortcut!(GoToTab1, "tab.go", Some(1), ["cmd-1"]),
    shortcut!(GoToTab2, "tab.go", Some(2), ["cmd-2"]),
    shortcut!(GoToTab3, "tab.go", Some(3), ["cmd-3"]),
    shortcut!(GoToTab4, "tab.go", Some(4), ["cmd-4"]),
    shortcut!(GoToTab5, "tab.go", Some(5), ["cmd-5"]),
    shortcut!(GoToTab6, "tab.go", Some(6), ["cmd-6"]),
    shortcut!(GoToTab7, "tab.go", Some(7), ["cmd-7"]),
    shortcut!(GoToTab8, "tab.go", Some(8), ["cmd-8"]),
    shortcut!(GoToLastTab, "tab.go", Some(9), ["cmd-9"]),
    shortcut!(CloseWindow, "window.close", ["cmd-shift-w"]),
    shortcut!(NewWindow, "window.new", ["cmd-shift-n"]),
    shortcut!(FindPacks, "packs.find", []),
    // Bound elsewhere (their own menus and keys); routed through here.
    shortcut!(ToggleProvider, "ai.provider", []),
    shortcut!(crate::editor::vim::ToggleVim, "editor.vim", []),
    shortcut!(crate::settings_overlay::OpenSettings, "app.settings", []),
    shortcut!(crate::About, "app.about", []),
    shortcut!(crate::settings_overlay::OpenShortcuts, "app.shortcuts", []),
    shortcut!(crate::SendFeedback, "app.feedback", []),
    shortcut!(UndoAiAction, "ai.undo", []),
    // ⌘., the Mac's "stop", everywhere; Esc too where nothing else wants
    // it (`workspace_keys`, `stop_ai_on_escape`).
    shortcut!(StopAi, "ai.stop", ["cmd-."]),
    // No keys yet: proposed to the owner.
    shortcut!(NewChat, "chat.new", []),
    shortcut!(ChatHistory, "chat.history", []),
    shortcut!(crate::trash_panel::OpenDeletedNotes, "trash.open", []),
    shortcut!(QuizOutLoud, "study.quiz_voice", []),
    // Held: let go of Space and it's sent (`voice_commands`). Bound here,
    // so it never types a non-breaking space into the note.
    shortcut!(PushToTalk, "voice.push_to_talk", ["alt-space"]),
    // Where the keys are (focus-keys.md): the note, or a panel's rows.
    shortcut!(FocusEditor, "focus.note", ["cmd-0"]),
    shortcut!(FocusSidebar, "focus.sidebar", ["cmd-alt-l"]),
    shortcut!(FocusRightPanel, "focus.right", ["cmd-alt-r"]),
    shortcut!(FocusTabs, "focus.tabs", ["cmd-alt-t"]),
    // Vim's leader rows: no keys of their own.
    shortcut!(SearchTitles, "search.titles", []),
    shortcut!(SwitchTabPicker, "tab.switch_picker", []),
    shortcut!(CloseTabKeepWindow, "tab.close_keep_window", []),
    shortcut!(ToggleOutline, "panel.outline", []),
    shortcut!(SearchWord, "search.word", []),
    shortcut!(SearchRecent, "search.recent", []),
    shortcut!(RevealOpenNote, "sidebar.reveal_open", []),
    shortcut!(OpenToTheRight, "pane.open_right", []),
    shortcut!(AskAboutNote, "ai.ask_about", []),
    shortcut!(MoveNoteTo, "note.move_picker", []),
    shortcut!(DeleteNote, "note.delete", []),
    // Through the note tree (tree-moves.md): free in the app and in
    // macOS's default shortcuts (Mission Control and Spaces are ⌃ alone).
    shortcut!(TreeParent, "tree.parent", ["cmd-alt-up", "ctrl-cmd-up"]),
    shortcut!(TreeChild, "tree.child", ["cmd-alt-down", "ctrl-cmd-down"]),
    shortcut!(TreePrevious, "tree.previous", ["cmd-alt-left", "ctrl-cmd-left"]),
    shortcut!(TreeNext, "tree.next", ["cmd-alt-right", "ctrl-cmd-right"]),
    // Start or Stop Recording. ⌃⌘R: free in the app and in Vim (⌃R alone
    // is Vim's redo), not a macOS key.
    shortcut!(crate::recording::ToggleRecording, "recording.toggle", ["ctrl-cmd-r"]),
];

/// A shortcut whose key is a symbol (`[`, `]`, `\\`, `.`): it's loaded
/// with Apple's key equivalents, so on a layout that needs ⌥ to type it
/// (German, French, Spanish, …) it moves where macOS's own menus put it
/// (⌘[ to ⌘ö on German). gpui matches the character a layout gives, never
/// the physical key. Letters, digits and named keys stay as they are.
pub(crate) fn key_equivalents(keys: &str) -> bool {
    let key = keys.rsplit('-').next().unwrap_or("");
    let mut c = key.chars();
    matches!((c.next(), c.next()), (Some(ch), None) if !ch.is_ascii_alphanumeric())
}

/// A command's first key in the table, as written (`"cmd-k"`): its key
/// where no binding can be read yet (the welcome notes are written
/// before any key is bound).
pub fn default_key(id: &str) -> Option<&'static str> {
    SHORTCUTS.iter().find(|s| s.id == id && s.n.is_none())?.keys.first().copied()
}

/// "Stop the assistant first", with the key bound to Stop: said where
/// something can't start while it's busy.
pub fn stop_first(cx: &App) -> String {
    match crate::shortcuts::key_of(&StopAi, cx) {
        Some(key) => format!("Stop the assistant first ({key})"),
        None => "Stop the assistant first".to_string(),
    }
}

/// One of the table's bindings, in the workspace's context.
fn binding(keys: &'static str, action: Box<dyn Action>, cx: &App) -> KeyBinding {
    let context = gpui::KeyBindingContextPredicate::parse("Workspace").ok().map(std::rc::Rc::new);
    KeyBinding::load(keys, action, context, key_equivalents(keys), None, cx).unwrap_or_else(|e| panic!("{keys}: {e:?}"))
}

/// The workspace's key bindings, from the table.
pub(crate) fn workspace_keys(cx: &App) -> Vec<KeyBinding> {
    let mut keys: Vec<KeyBinding> = SHORTCUTS.iter().flat_map(|s| s.keys.iter().map(|k| (s.bind)(k, cx))).collect();
    // Esc reaches the workspace only when what's focused doesn't take it
    // (the editor passes it on in Vim's Normal mode or with nothing to
    // close; a field's own Esc comes first).
    keys.push(KeyBinding::new("escape", StopAiOnEscape, Some("Workspace")));
    // The key that was Back says where Back went (`moved_keys`).
    keys.push(KeyBinding::new("cmd-o", BackKeyMoved, Some("Workspace")));
    keys
}

/// The command an action runs, with its arguments.
pub fn for_action(a: &dyn Action) -> Option<(&'static str, Value)> {
    let s = SHORTCUTS.iter().find(|s| (s.is)(a))?;
    Some((s.id, s.n.map_or(Value::Null, |n| json!({ "n": n }))))
}

/// A note argument's id: as `mcp::plan` found it (it checked the note
/// is there and not locked, before anything ran).
fn note_arg(lib: &Library, args: &Value) -> Option<DocId> {
    let s = args["note"].as_str()?;
    s.parse::<u64>().ok().map(DocId).filter(|&id| lib.contains(id)).or_else(|| lib.id_for_slug(s))
}

fn block_arg(v: &Value) -> Option<learning_skills_core::BlockId> {
    v.as_str()?.parse::<u64>().ok().map(learning_skills_core::BlockId)
}

impl Workspace {
    /// Rename or move a note (`mcp::plan` found it, and the new parent,
    /// visible and not hands-off), then save it as any structural change.
    fn change_tree(&mut self, id: &str, args: &Value, cx: &mut Context<Self>) -> Result<String, String> {
        let note = note_arg(self.lib(cx), args).ok_or("no such note")?;
        self.save_current(cx);
        let said = if id == "note.rename" {
            let title: String = args["title"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            if title.is_empty() {
                return Err("the title is empty; nothing was changed".into());
            }
            self.shared.update(cx, |sh, cx| {
                cx.notify();
                sh.library.set_title(note, title.clone());
            });
            if self.current == Some(note)
                && let Some(doc) = self.lib(cx).get(note).cloned()
            {
                self.show_ai_edit(doc, cx);
            }
            format!("Renamed it \u{201C}{title}\u{201D}.")
        } else {
            let parent = match args["parent"].as_str() {
                Some(s) => Some(s.parse::<u64>().ok().map(DocId).filter(|&p| self.lib(cx).contains(p)).or_else(|| self.lib(cx).id_for_slug(s)).ok_or("no such note")?),
                None => None,
            };
            let access = crate::ai_lock::access()?;
            let shown = args["index"].as_u64().map(|n| n as usize);
            let moved = self.shared.update(cx, |sh, cx| {
                cx.notify();
                let at = crate::mcp::real_index(&sh.library, &access, parent, note, shown);
                sh.library.move_doc(note, parent, at)
            });
            if !moved {
                return Err("a note can't go under itself or a note under it; nothing was changed".into());
            }
            match parent {
                Some(p) => format!("Moved it under \u{201C}{}\u{201D}.", learning_skills_core::links::shown_title(&self.lib(cx).get(p).map(|d| d.title.text.clone()).unwrap_or_default())),
                None => "Moved it to the top level.".into(),
            }
        };
        self.persist_structure(cx);
        cx.notify();
        Ok(said)
    }

    /// Open a note, show it in the sidebar, or show you blocks of it.
    fn go_and_show(&mut self, id: &str, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let note = note_arg(self.lib(cx), args).ok_or("no such note")?;
        let title = learning_skills_core::links::shown_title(&self.lib(cx).get(note).map(|d| d.title.text.clone()).unwrap_or_default());
        match id {
            "note.open" if args["where"] == "new_tab" => {
                self.open_in_new_tab(note, false, window, cx);
                Ok(format!("Opened \u{201C}{title}\u{201D} in a new tab."))
            }
            "note.open" => {
                self.open(note, window, cx);
                Ok(format!("Opened \u{201C}{title}\u{201D}."))
            }
            "sidebar.reveal" => {
                self.reveal_in_sidebar(note, cx);
                Ok(format!("\u{201C}{title}\u{201D} is shown in the sidebar."))
            }
            _ => {
                let blocks: Vec<_> = match id {
                    "show.scroll_to" => block_arg(&args["block"]).into_iter().collect(),
                    _ => args["blocks"].as_array().map(|l| l.iter().filter_map(block_arg).collect()).unwrap_or_default(),
                };
                // Checked before the note is opened: a wrong block opens nothing.
                let doc = self.lib(cx).get(note).ok_or("no such note")?;
                let found = blocks.iter().filter(|b| doc.blocks.iter().any(|d| d.id == **b)).count();
                if found == 0 {
                    return Err(format!("no such block in \u{201C}{title}\u{201D}; nothing was shown"));
                }
                if self.current != Some(note) {
                    self.open(note, window, cx);
                }
                let lasting = if id == "show.scroll_to" { crate::editor::wikilink::FLASH } else { crate::editor::wikilink::HIGHLIGHT };
                self.editor.update(cx, |ed, cx| ed.light_blocks(blocks.clone(), lasting, cx));
                Ok(match (id, blocks.len() - found) {
                    ("show.scroll_to", _) => format!("Scrolled to the block in \u{201C}{title}\u{201D}."),
                    (_, 0) => format!("Lit up {found} block{} in \u{201C}{title}\u{201D}.", if found == 1 { "" } else { "s" }),
                    (_, n) => format!("Lit up {found} block{} in \u{201C}{title}\u{201D}; {n} weren't in it.", if found == 1 { "" } else { "s" }),
                })
            }
        }
    }

    /// `id` in the sidebar's notes: the sidebar open on them, its parents
    /// unfolded, its row highlighted and scrolled into view. The open note
    /// stays as it is.
    pub(crate) fn reveal_in_sidebar(&mut self, id: DocId, cx: &mut Context<Self>) {
        use crate::sidebar::SidebarTab;
        if !self.sidebar_open {
            self.sidebar_open = true;
            persistence::write_meta("sidebar.open", "1");
        }
        if self.sidebar_tab != SidebarTab::Notes {
            self.set_sidebar_tab(SidebarTab::Notes, cx);
        }
        let opened = self.shared.update(cx, |sh, cx| {
            cx.notify();
            let mut opened = false;
            let mut p = sh.library.parent(id);
            while let Some(q) = p {
                opened |= sh.collapsed.remove(&q);
                p = sh.library.parent(q);
            }
            opened
        });
        if opened {
            self.persist_collapsed(cx);
        }
        self.sidebar_highlight = Some(id);
        if let Some(i) = crate::sidebar::flat_rows(self, cx).iter().position(|r| r.0 == id) {
            self.sidebar_list_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// An edit where you are (`EDITS_HERE`), in the open note: one undo
    /// step in the editor, then saved as any edit is.
    fn edit_here(&mut self, id: &str, args: &Value, cx: &mut Context<Self>) -> Result<String, String> {
        if self.current.is_none() {
            return Err("no note is open; nothing was changed".into());
        }
        let access = crate::ai_lock::access()?;
        let blocks = crate::mcp::ai_blocks(self.lib(cx), &access, self.current, args["markdown"].as_str().unwrap_or_default())?;
        let after = args["block"].as_str().and_then(|s| s.parse::<u64>().ok()).map(learning_skills_core::BlockId);
        self.editor.update(cx, |ed, cx| ed.edit_as_step(cx, |core| match (id, after) {
            ("edit.insert_at_cursor", _) => core.insert_at_cursor(blocks),
            ("edit.replace_selection", _) => core.replace_selection(blocks),
            (_, Some(b)) => core.add_after(b, blocks),
            _ => Err("block required".into()),
        }))?;
        self.save_current(cx);
        Ok(match id {
            "edit.insert_at_cursor" => "Inserted at the cursor.".into(),
            "edit.replace_selection" => "Replaced the selection.".into(),
            _ => "Added after the block.".into(),
        })
    }

    /// "Insert into Note" on reply `i`: its Markdown at the caret in the
    /// open note, as `edit.insert_at_cursor` run by you does it (the same
    /// check, the same edit and save).
    ///
    /// `part`: the selection's Markdown, taken when the menu opened
    /// (insert-selection-into-note.md); `None`, the whole reply. Either
    /// is checked as model output (`mcp::reply_blocks`), and goes at the
    /// note's end if the caret's paragraph has gone since. One undo step
    /// in the note; nothing goes to the AI. What was done, in a line.
    pub fn insert_reply(&mut self, i: usize, part: Option<String>, cx: &mut Context<Self>) -> Result<String, String> {
        let Some(agent_panel::Line::Assistant(whole)) = self.chat.read(cx).agent_log.get(i).cloned() else {
            return Err(REPLY_GONE.into());
        };
        let md = part.unwrap_or(whole);
        // The same size check as the AI's own insert.
        check("edit.insert_at_cursor", &serde_json::json!({ "markdown": md }), By::User)?;
        if self.current.is_none() {
            return Err("no note is open; nothing was changed".into());
        }
        let access = crate::ai_lock::access()?;
        let blocks = crate::mcp::reply_blocks(self.lib(cx), &access, self.current, &md);
        let mut at_end = false;
        self.editor.update(cx, |ed, cx| {
            ed.edit_as_step(cx, |core| {
                at_end = core.insert_at_cursor_or_end(blocks)?;
                Ok(())
            })
        })?;
        self.save_current(cx);
        Ok(if at_end { AT_END } else { "Inserted at the cursor." }.into())
    }

    /// A gpui action from a key, a menu or a click: its command, run as
    /// the user.
    pub(crate) fn run_action(&mut self, a: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, args)) = for_action(a)
            && let Err(e) = self.run_command(id, &args, By::User, window, cx)
        {
            eprintln!("learning-skills-app: {e}");
        }
    }

    /// Run command `id`: checked first (`check`), then done in this
    /// window. What was done, in a line (the AI's reply).
    pub fn run_command(&mut self, id: &str, args: &Value, by: By, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let c = check(id, args, by)?;
        match c.id {
            // The AI's new note takes no focus: your caret stays.
            "note.new" if by == By::Ai => {
                let id = self.make_doc(None, cx);
                return Ok(format!("Made a new, empty note (id {}, slug {}); it's open, untitled. For a note with a title, use create_note instead.", id.0, self.lib(cx).slug(id).unwrap_or_default()));
            }
            "note.new" => {
                self.create_doc(None, window, cx);
            }
            "recording.toggle" => self.toggle_recording(window, cx),
            "panel.sidebar" => self.toggle_sidebar(window, cx),
            "panel.subtree" => self.toggle_subtree(window, cx),
            "panel.study" => self.toggle_study(window, cx),
            "panel.agent" => self.toggle_agent(window, cx),
            "focus.agent" => self.agent_key(window, cx),
            "focus.note" => self.keys_to_note(window, cx),
            "focus.sidebar" => self.give_panel_keys(PanelKeys::Sidebar, window, cx),
            "focus.right" => self.give_panel_keys(PanelKeys::Subtree, window, cx),
            "focus.tabs" => self.give_panel_keys(PanelKeys::Tabs, window, cx),
            // Vim's leader rows (vim-leader-keys.md): on the open note.
            "tab.switch_picker" => self.open_tab_picker(window, cx),
            "panel.outline" => self.toggle_outline(window, cx),
            "search.titles" | "search.word" | "search.recent" => {
                let word = (c.id == "search.word").then(|| self.editor.read(cx)).and_then(|ed| ed.vim.word_under_cursor(&ed.core));
                self.search.set_titles_only(c.id == "search.titles", cx);
                self.open_search(window, cx);
                match c.id {
                    "search.recent" => crate::search_overlay::set_query(self, "", cx),
                    "search.word" => crate::search_overlay::set_query(self, &word.unwrap_or_default(), cx),
                    _ => {}
                }
            }
            "sidebar.reveal_open" | "pane.open_right" | "ai.ask_about" | "note.move_picker" | "note.delete" => {
                let Some(id) = self.current else { return Err("no note is open".into()) };
                match c.id {
                    "sidebar.reveal_open" => self.reveal_in_sidebar(id, cx),
                    "pane.open_right" => self.open_to_the_right(id, window, cx),
                    "ai.ask_about" => match self.editor.read(cx).selection_picked() {
                        Some(picked) => {
                            self.editor.update(cx, |ed, cx| ed.selection_taken(cx));
                            self.ask_about_selection(id, picked, window, cx)
                        }
                        None => self.ask_about(id, window, cx),
                    },
                    "note.move_picker" => self.open_move(id, crate::sidebar::Slot::Tree, window, cx),
                    _ => self.delete_doc(id, window, cx),
                }
            }
            "study.session" => self.toggle_session(window, cx),
            "live.toggle" => self.toggle_live(window, cx),
            "ai.provider" => self.toggle_provider(cx),
            "editor.vim" => {
                let on = !self.editor.read(cx).vim.on;
                persistence::write_meta(crate::editor::vim::META_KEY, if on { "1" } else { "0" });
                self.editor.update(cx, |ed, cx| ed.set_vim(on, true, cx));
            }
            "sidebar.previous" => self.sidebar_move(-1, window, cx),
            "sidebar.next" => self.sidebar_move(1, window, cx),
            "sidebar.fold" => self.sidebar_fold(cx),
            "sidebar.unfold" => self.sidebar_unfold(cx),
            "search.open" => {
                self.search.set_titles_only(false, cx);
                self.open_search(window, cx);
                if let Some(q) = args["query"].as_str() {
                    crate::search_overlay::set_query(self, q, cx);
                }
            }
            "note.open" | "sidebar.reveal" | "show.scroll_to" | "show.highlight" => return self.go_and_show(c.id, args, window, cx),
            "note.rename" | "note.move" => return self.change_tree(c.id, args, cx),
            "nav.back" => self.nav_back(window, cx),
            "nav.forward" => self.nav_forward(window, cx),
            "tree.parent" => self.tree_move(tree_moves::Move::Parent, window, cx),
            "tree.child" => self.tree_move(tree_moves::Move::Child, window, cx),
            "tree.next" => self.tree_move(tree_moves::Move::Next, window, cx),
            "tree.previous" => self.tree_move(tree_moves::Move::Previous, window, cx),
            "tab.new" => self.new_tab(window, cx),
            "tab.close" => match crate::tabs::close_key(self.tabs.len()) {
                crate::tabs::CloseKey::Tab => {
                    let i = self.tabs.active();
                    self.close_tab(i, window, cx);
                }
                // A pane's last tab closes the pane; the last pane's, the window.
                crate::tabs::CloseKey::Window => {
                    if !self.close_focused_pane(window, cx) {
                        self.close_window(window, cx)
                    }
                }
            },
            // ␣q: the tab, or a split's last tab its pane; never the
            // window, so never the app (884 quit on it, 2026-12-22).
            "tab.close_keep_window" => match crate::tabs::close_key(self.tabs.len()) {
                crate::tabs::CloseKey::Tab => {
                    let i = self.tabs.active();
                    self.close_tab(i, window, cx);
                }
                crate::tabs::CloseKey::Window => {
                    if !self.close_focused_pane(window, cx) {
                        let notice = match crate::shortcuts::key_of(&CloseTab, cx) {
                            Some(key) => format!("The last tab stays open: {key} closes the window"),
                            None => "The last tab stays open".to_string(),
                        };
                        self.editor.update(cx, |ed, cx| ed.show_notice(notice, cx));
                    }
                }
            },
            "tab.reopen" => self.reopen_closed_tab(window, cx),
            "tab.next" | "tab.previous" => {
                if let Some(i) = self.tabs.step(c.id == "tab.next") {
                    self.switch_tab(i, window, cx);
                }
            }
            "tab.go" => self.go_to_tab(args["n"].as_i64().unwrap_or(1) as usize, window, cx),
            "edit.insert_at_cursor" | "edit.replace_selection" | "edit.add_after" => return self.edit_here(c.id, args, cx),
            "window.new" => self.open_in_new_window(None, window, cx),
            "packs.find" => self.open_find_packs(window, cx),
            "window.close" => self.close_window(window, cx),
            "app.settings" => crate::settings_overlay::open_settings(self, None, window, cx),
            "app.about" => crate::settings_overlay::open_settings(self, Some(crate::settings_overlay::Section::About), window, cx),
            "app.shortcuts" => crate::settings_overlay::open_settings(self, Some(crate::settings_overlay::Section::Shortcuts), window, cx),
            "app.feedback" => crate::feedback::send_feedback(window, cx),
            "chat.new" => {
                if self.chat.read(cx).busy() {
                    let notice = format!("{}.", stop_first(cx));
                    self.editor.update(cx, |ed, cx| ed.show_notice(notice, cx));
                } else {
                    self.new_chat(window, cx);
                }
            }
            "chat.history" => self.open_history(window, cx),
            "trash.open" => {
                if !self.open_trash_panel(window, cx) {
                    return Err("Deleted Notes is switched off".into());
                }
            }
            "study.quiz_voice" => self.start_quiz(cx),
            "voice.push_to_talk" => self.push_to_talk(window, cx),
            "study.grade" => {
                let grade = learning_skills_store::quiz::Grade::from_word(args["result"].as_str().unwrap_or_default()).ok_or("result must be got_it, partly or missed")?;
                let question = args["question"].as_str().unwrap_or_default().to_string();
                return self.chat.update(cx, |c, cx| c.grade(&question, grade, cx));
            }
            "ai.stop" => {
                self.stop_ai(cx);
            }
            "ai.undo" => {
                if self.undo_ai_action(cx).is_none() {
                    self.editor.update(cx, |ed, cx| ed.show_notice("The assistant hasn't changed anything to undo.".into(), cx));
                }
            }
            other => return Err(format!("\u{201C}{other}\u{201D} isn't wired up")),
        }
        Ok(format!("Done: {}.", c.title))
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
