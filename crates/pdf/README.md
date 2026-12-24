# pdf (`learning_skills_pdf`)

Export as PDF: a page of HTML printed into a paged PDF by macOS's WebKit, off screen. **macOS only.** The page can reach nothing: JavaScript is off, only the page itself may load, and a rule list blocks every address but the page's own.

**Never depends on:** any other crate of ours (its tests use `core` and `pictures`).

**Main types and functions**

- `Job::start(mtm, html, out, paper)`: starts printing `html` into the file `out`, on the main thread.
- `Job::poll()`: called from the app's own loop until it says the job is done (`Step`). It never blocks.
- `Paper`: the paper size. `paper_here()` picks the one for this Mac's region.
- `RULES`: the rule list: every address blocked, then `data:` and the page itself let through.

The HTML itself is made in `crates/core/src/format/html.rs`. Reading a PDF handed to the AI is not here: that is `src/pdf.rs` in the Mac app.

**Tests**

```sh
cargo test -p learning_skills_pdf
```

`tests/print.rs` is its own program (it needs the main thread) and prints made-up pages only.
