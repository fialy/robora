# pictures (`learning_skills_pictures`)

Pictures scaled down to the size they are shown at, and SVG pictures checked and drawn. It is a crate of its own so it is always built at full speed, in every build profile.

**Never depends on:** GPUI, or any other crate of ours.

**Features:** `render` adds drawing SVGs (usvg and resvg) in a helper process of its own; without it an SVG is only checked. `in-process` is for tests.

**Main types and functions**

- `decode_limited`: decodes a picture, refusing one with too many pixels (`MAX_PIXELS`).
- `scale_down`: scales a decoded picture to a width.
- `svg::check`: whether an SVG is safe to keep (no scripts, nothing loaded from outside).
- `helper::SvgHelper` (with `render`): draws an SVG in a separate process, so a bad file cannot crash the app.

**Tests**

```sh
cargo test -p learning_skills_pictures
cargo test -p learning_skills_pictures --features render,in-process   # also the SVG helper's tests
```

`scripts/check-no-usvg.sh` checks that the phone, Neovim, the store, sync and packs never link usvg.
