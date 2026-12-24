# requests (`learning_skills_requests`)

The one way a request is sent, in the apps and on the server. The HTTP library (`ureq` 2.12) can panic when the other side closes the connection in the middle of a reply; here that becomes an ordinary network error, so the app does not close.

**Never depends on:** any other crate of ours. Only `ureq` and `serde_json`.

**Main types and functions**

- `Fetch`: a trait on a request, with `fetch`, `fetch_json`, `fetch_bytes`, `fetch_reader`, `fetch_form`. Use these, never `ureq`'s own `call` or `send_…`.
- `sending()`: whether this thread is inside one of those calls now.

**Tests**

```sh
cargo test -p learning_skills_requests
```

`tests/one_way.rs` reads the Rust files of the repository and fails if a request is sent any other way.
