//! Tool contracts for the in-app Claude Code agent. GPUI-free so the
//! trait can be tested without a window. The UI crate implements `Tools`
//! against the live `Workspace`; the subprocess driver (future) marshals
//! JSON tool calls into these method calls.

use learning_skills_core::{Block, DocId};

#[derive(Debug, Clone)]
pub struct NoteSummary {
    pub id: DocId,
    pub slug: Option<String>,
    pub title: String,
    pub parent: Option<DocId>,
}

#[derive(Debug, Clone)]
pub struct NoteFull {
    pub id: DocId,
    pub slug: Option<String>,
    pub title: String,
    pub parent: Option<DocId>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub id: DocId,
    pub slug: Option<String>,
    pub title: String,
    pub snippet: String,
}

#[derive(Debug, Clone)]
pub enum ToolError {
    NotFound,
    InvalidArgs(String),
    IO(String),
}

pub type ToolResult<T> = Result<T, ToolError>;

/// The surface the agent speaks to. Pure library and editor ops; the UI
/// impl can route these to the active `Workspace` + `Editor` so the model
/// can read, write, and *see* the user's current context.
pub trait Tools {
    fn list_notes(&self, parent: Option<DocId>) -> ToolResult<Vec<NoteSummary>>;
    fn read_note(&self, id_or_slug: &str) -> ToolResult<NoteFull>;
    fn write_note(&mut self, id_or_slug: &str, markdown: &str) -> ToolResult<()>;
    fn create_note(
        &mut self,
        title: &str,
        parent: Option<DocId>,
        markdown: Option<&str>,
    ) -> ToolResult<DocId>;
    fn delete_note(&mut self, id_or_slug: &str) -> ToolResult<()>;
    fn search(&self, query: &str, limit: usize) -> ToolResult<Vec<SearchHit>>;
    fn get_active_doc(&self) -> ToolResult<Option<NoteFull>>;
    fn insert_at_caret(&mut self, markdown: &str) -> ToolResult<()>;
}

/// JSON-schema-ish name/description per tool — handed to Claude Code when
/// we register them. Kept here so the contract and docstrings live together.
pub fn tool_specs() -> &'static [ToolSpec] {
    const SPECS: &[ToolSpec] = &[
        ToolSpec { name: "list_notes", desc: "List notes under a parent (or roots when none)." },
        ToolSpec { name: "read_note", desc: "Read a note's title + body as markdown. Accepts id or slug." },
        ToolSpec { name: "write_note", desc: "Replace a note's body with markdown. Goes through the editor engine (undoable)." },
        ToolSpec { name: "create_note", desc: "Create a new note. Returns its id and slug." },
        ToolSpec { name: "delete_note", desc: "Delete a note (and its descendants)." },
        ToolSpec { name: "search", desc: "Grep-like search across titles and bodies." },
        ToolSpec { name: "get_active_doc", desc: "Read the note the user is currently viewing." },
        ToolSpec { name: "insert_at_caret", desc: "Insert markdown at the caret in the active editor." },
    ];
    SPECS
}

#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub desc: &'static str,
}

/// Placeholder session handle. Will later wrap a `claude` subprocess:
/// stdin for user turns, stdout streamed back as `SessionEvent`s.
#[derive(Default)]
pub struct Session;

#[derive(Debug, Clone)]
pub enum SessionEvent {
    UserMessage(String),
    AssistantChunk(String),
    AssistantDone,
    ToolCall { name: String, args_json: String },
    Error(String),
}
