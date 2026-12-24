# store (`learning_skills_store`)

The library's storage in SQLite: notes and blocks, the change log that sync reads, backups, the pictures and files in `assets/`, saved chats, study sessions and the trash. The caller passes the database's path; this crate knows no folder of its own.

**Never depends on:** GPUI, the network, platform paths. Of our crates it uses only `core` and `pictures`.

**Main types and functions**

- `open_at(path)`: opens a library and brings its tables up to date. `open_in_memory()` for tests.
- `read_library`, `write_library`, `save_changes_in` (`src/library_io.rs`): a `Library` out of and into the database.
- `log` (`src/log.rs`): the change log and each note's sync state (`enable_sync`, `emit`).
- `backup_db` and `backups::auto_backup`: a checked copy of the database.
- `change::Change`: one thing done to one note, as it travels between devices.

Every device that syncs stores notes in the same format, so it is not changed lightly.

**Tests**

```sh
cargo test -p learning_skills_store
```

`tests/real_copy.rs` is by hand only: it needs `LSA_DB` set to a copy of a library, never the real one.
