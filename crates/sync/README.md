# sync (`learning_skills_sync`)

What happens in a sync round: push the changes made here, pull the new ones, apply them, and merge a note that was edited in two places. It works on a store and a "transport" that is handed in, so the same code runs against the Mac's own hub, a hub over HTTP, or a test.

**Never depends on:** GPUI, the network (no HTTP here), or any crate of ours but `core` and `store`. Its only I/O is SQLite.

**Main types and functions**

- `sync_once(conn, transport)` (`src/engine.rs`): one round. It blocks, so callers run it on a background thread.
- `Transport`: the trait a hub connection implements (`push`, `pull`, and the pictures' calls).
- `apply_remote`, `apply_batch` (`src/apply.rs`): the rules for applying pulled changes.
- `merge::merge` (`src/merge.rs`): the three-way merge of a note's blocks.
- `sync_files` (`src/files.rs`): the pictures' part of a round.

The rules nobody may break:

- A change is marked pushed only after the hub accepts it.
- The cursor moves only after its batch is applied.
- Applying the same change twice has no further effect.
- An edit never loses to a delete.
- Words are never lost: the same block's text edited on two devices keeps both versions. A table is the exception today: when two devices change its cells, the later table is kept whole.

Every device has to speak the same protocol, so it is not changed lightly.

**Tests**

```sh
cargo test -p learning_skills_sync
```

More sync tests, with a real hub in memory, are in `crates/hub/tests/`.
