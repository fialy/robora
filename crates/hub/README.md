# hub (`learning_skills_hub`)

The hub: one ordered log of changes per library, which every device pushes to and pulls from. Today it runs inside the Mac app, with its log in the Mac's database; the same code is used by the server.

**Never depends on:** GPUI, HTTP (serving it over the network is `net` and `server`). Of our crates it uses only `store` and `sync`.

**Main types and functions**

- `Hub`: `push` stores changes once and refuses a change made over an old version of a note; `pull` gives what is new after a cursor.
- `Storage`: the trait the log is kept behind. `SqliteStorage` is the real one, `MemStorage` is for tests.
- `LocalTransport`, `LocalWithAssets`: the Mac as a client of its own hub, without the network.
- `fingerprint`: a running checksum over the log's change ids and their order.

**Tests**

```sh
cargo test -p learning_skills_hub
```

`tests/` holds the long sync scenarios (two and more devices over one hub).
