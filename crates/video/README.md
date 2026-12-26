# video (`learning_skills_video`)

A YouTube link clicked in a note, played by YouTube's own player inside the app. **The player is macOS only;** reading a link is plain Rust. The web view can reach nothing of the app: no message bridge, no files, and nothing it stores outlives it. What it plays is read from its page title, and it's told only the crate's own words, with a number at most.

**Never depends on:** any other crate of ours.

**Main types and functions**

- `youtube(link)`: the `Video` a link names (its id and where to start), or `None` for every other link. Only YouTube's own hosts, and only a well-formed id.
- `Video::watch_url()`: the same video on YouTube's site, for the browser.
- `Player` (macOS): `new`, `view` (an `NSView` for the window), `load`, `play`, `pause`, `seek`, `now` (whether it plays, and where it is), `typing` (keys go into a text field in the page), and `died` (its web process went: `load` brings it back). Dropping it silences it.
- `key_is_held(mtm)`: whether the key being handled is one held down.

The page it loads is `src/page.html`; which addresses may load is `src/page.rs`. The window around it is `src/video_window.rs` in the Mac app.

**Tests**

```sh
cargo test -p learning_skills_video
```

They read links and decide addresses; none loads the web.
