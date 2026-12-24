# core (`learning_skills_core`)

The data model: notes, blocks and their text, held in memory, with the editing rules, Markdown, links between notes and search. Everything else is built on it, so it is kept small and can be tested without a window or a database.

**Never depends on:** GPUI, SQLite, or any other crate of ours. Its few dependencies are in `Cargo.toml` (Markdown reading, UUIDs, Unicode helpers; code colours only with the `highlight` feature).

**Main types and functions**

- `Library` (`src/library.rs`): all notes as a tree. `Library::create_note` is the only way to make a note.
- `Document`, `Block`, `BlockKind`, `RichText`: a note, its blocks, and a block's styled text.
- `Core` (`src/editor/`): the editing engine. Every change to a note's blocks goes through it, with undo.
- `format::markdown`: `from_markdown` and `to_markdown`.
- `ai_access`: what the AI may see and change.

**Tests**

```sh
cargo test -p learning_skills_core
cargo test -p learning_skills_core --features highlight   # with the code colours
```
