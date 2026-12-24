# net (`learning_skills_net`)

The hub over HTTP: the server the Mac app runs on the local network, the client the phone and Neovim use, pairing, TLS to the Mac's hub, and finding a hub by Bonjour. It also holds the client calls for an account on the server (sign-in, packs).

**Never depends on:** GPUI, `engine`. Every request goes out through `requests`.

**Features:** `server` (on by default) is the hub's HTTP server and pairing; the phone's engine builds without it. `browse` is the Bonjour search.

**Main types and functions**

- `HubServer::start(Options)` (`src/server.rs`): the hub's HTTP server. `new_code` makes a pairing code.
- `HttpTransport` (`src/client.rs`): a `sync::Transport` over HTTP. `HttpTransport::pinned` talks only to the Mac's own key.
- `hello`, `pair`, `pair_with_link`: finding out what a hub is, and pairing with it.
- `pairing` (`src/pairing.rs`): codes, tokens (kept only as a hash) and the paired devices.
- `PROTOCOL`: the protocol's number, sent with every request.

Everything that arrives here comes from outside: sizes, names, codes and tokens are checked at this boundary.

**Tests**

```sh
cargo test -p learning_skills_net
LSA_LAN_TESTS=1 cargo test -p learning_skills_net --features server,browse   # the tests that use the local network
```

A normal run skips the local-network tests, so no firewall dialog appears.
