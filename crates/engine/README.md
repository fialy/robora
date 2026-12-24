# engine (`learning_skills_engine`)

The shared engine: everything the iPhone and Neovim do with notes (read, create, edit as Markdown or block by block, search, study, packs, the trash) and their sync over HTTP. Plain Rust. The Mac app does not run an `Engine` for its notes; it borrows a few pieces (`keep_ids`, the account's `TokenStore`, the pack lists).

**Never depends on:** GPUI, UniFFI (that is `ffi`), `hub`, or the server half of `net`.

**Main types and functions**

- `Engine` (`src/lib.rs`): one per library. `Engine::open(db_path, device_name)`; then `note`, `create_note`, `set_markdown`, `search`, `pair`, `sync_once`. Every method blocks, so callers use it from background tasks.
- `EngineError`: what a call can fail with. No panic crosses the boundary: a caught one comes back as `EngineError::Other`.
- `keep_ids`: Markdown in, the same block ids out, so a one-paragraph edit is a one-block change for the merge.
- `NoteView`, `BlockView`, `SyncReport`: what the apps are shown.

Note logic, SQL, Markdown and links belong here, with Rust tests; Swift and Lua only show things.

**Tests**

```sh
cargo test -p learning_skills_engine
```

The tests switch on the `test-files` feature themselves. `highlight` adds code colours (the phone uses it).
