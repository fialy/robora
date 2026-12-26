# Robora for Mac

**Stop losing what you learn in long AI chats.** Robora turns a skill into a tree you can practice.

Robora for Mac is a notes and study app, written in Rust on [GPUI](https://crates.io/crates/gpui). It is open source.

![Robora for Mac: a note with a diagram, and the assistant beside it](assets/screenshot.png)

- **Notes in a tree.** A note can have notes under it. Notes link to each other, and a note lists the notes that link to it. Headings, lists, to-dos, tables, code, pictures and audio; search over every note.
- **Study sessions.** A clock keeps time while you work through your notes, and remembers which ones you opened.
- **An AI panel, if you want one.** It works with an assistant you install yourself. Nothing else in the app needs it.

Everything you write is kept on your Mac, in one folder: a SQLite file, with a folder of pictures and files and a folder of recordings beside it.

## State

Early: version 0.1.0. There is no download yet; you build it from source, as below. It has only been built and run on macOS 27 on Apple silicon so far; other versions and Intel Macs are untried.

In the code, and in the name of its data folder, the app is still called `learning-skills-app`.

The app mentions accounts, packs and syncing with an iPhone: a page about accounts at the first launch, a welcome note called "Your iPhone", and a Sync page in Settings. None of those can be used yet. The iPhone app and the server for accounts are not part of this repository and are not available. Everything else works without them.

## Build and run

You need a Mac with:

- **Xcode**, the full app with its Metal toolchain, not only the command line tools. GPUI compiles its Metal shaders with `xcrun metal` while it builds, so `xcode-select` must point at Xcode (`sudo xcode-select -s /Applications/Xcode.app`, or wherever yours is). If the Metal toolchain is missing, `xcodebuild -downloadComponent metaltoolchain` installs it. The dictation crate (`crates/speech`) also builds a small Swift library with `xcrun swiftc`; if that fails, the build goes on without it and prints a warning, and dictation uses macOS's older recogniser.
- **Rust**, stable, from <https://rustup.rs>. Use a current one: the app is built with Rust 1.100.0, and no toolchain file pins a version.

Clone this repository with git; don't download it as a ZIP (`scripts/release.sh` counts the commits for the build number, unless `LSKILLS_BUILD` gives one). Then, from its top:

```sh
cargo build --locked     # the first build downloads the packages and takes a while
cargo run --locked       # starts the app
```

`cargo run --locked --profile quick` is the build for everyday use: the app's own code lightly optimised and quick to rebuild, in `target/quick`.

Good to know:

- **Your data.** The app keeps everything in `~/Library/Application Support/learning-skills-app/`: `library.db` holds the notes, the chats and the settings, `assets/` the pictures and files in notes, and `audio/` the recordings. The backups the app makes are dated copies of `library.db` in the same folder. To back up by hand, copy the whole folder with the app closed. A build from source uses that same folder. The tests never open it.
- **Not signed, not notarized.** A build from source is not signed with a Developer ID and not notarized by Apple. `scripts/release.sh` makes `Robora.app` and a `.dmg` in `target/release-bundle/`, signed ad hoc: fine on the Mac that built it, but Gatekeeper on other Macs refuses it.
- **The microphone and the camera.** macOS asks for these permissions only for an app bundle, not for the plain program `cargo run` starts. `scripts/bundle.sh` builds a small `target/bundle/Robora.app` for that, and opens it.
- **macOS version.** The app bundle asks for macOS 12 or later; only macOS 27 has been tried.

## The AI assistant

The app works without any AI: none is chosen at first, and notes, study sessions and search need none.

The AI panel works with an assistant you install yourself:

- **Claude Code**, from <https://claude.com/claude-code>, installed and signed in with your own Claude account. The program runs on your Mac; your text goes to Anthropic.
- **Ollama**, from <https://ollama.com>, which runs a model on your Mac, and your text stays there. If you point the app at Ollama on another computer, your text goes to that computer, and over plain HTTP it crosses your network unprotected. With one of Ollama's cloud models, your text goes to Ollama.
- **Another AI program on your Mac**, such as LM Studio or llama.cpp: your questions and notes go to that program, and Robora can't see what it does with them.

OpenRouter is a fourth choice only in a build made with `--features openrouter`; then your text goes to OpenRouter, and from there to the model's host.

What you ask, and the notes the assistant reads to answer, go to the assistant you chose. A web search can carry words from your notes to the search provider; web search is off until you turn it on, and then asks before each search unless you turn that off. A YouTube link you click plays in a window of the app, in YouTube's own player: YouTube then sees your IP address and what you play, and none of your notes or recordings. A page the assistant makes, or one saved from claude.ai, opens in a window that can’t read your notes; it can send text to Claude after you agree, and fetch fonts from Google. Settings › Privacy in the app says more.

## What is where

| Folder | What is in it |
|---|---|
| `src/` | The Mac app. |
| `crates/core` | The data model, the editor's logic and Markdown. |
| `crates/store` | The SQLite storage, its change log, and pictures and files on disk. |
| `crates/sync` | Sync rounds and the three-way merge. |
| `crates/hub` | The ordered log of changes that devices sync through. |
| `crates/net` | The hub over HTTP, its client, and pairing. |
| `crates/requests` | The one way a request is sent. |
| `crates/engine` | Note operations and sync as plain Rust, without the screen. |
| `crates/agent` | The tools the app gives the AI assistant. |
| `crates/packs` | A note and its subtree as a zip of Markdown and pictures. |
| `crates/pictures` | Pictures scaled down for the screen. |
| `crates/camera`, `crates/speech`, `crates/pdf`, `crates/video`, `crates/lesson` | The camera, dictation, export as PDF, the YouTube player, and the window for saved pages. macOS only. |
| `scripts/` | The Mac app's build, release and test scripts. Each starts with a comment that says what it does. |
| `assets/` | The app's icons. |
| `design/` | How the app icon is drawn. |
| `tests/` | Tests that start the built app. |

## Tests

```sh
cargo test --workspace
```

Most of the scripts have tests of their own, named after them (`scripts/test-release.sh` for `scripts/release.sh`).

Some comments in the code point at internal design notes and task files, most of them in a `docs` folder. Those are not part of this repository.

## Licence

Robora for Mac is open source. The Mac app and the crates it is built from are under the GNU General Public License, version 3 or later (GPL-3.0-or-later): see `LICENSE`. Code and icons copied from other projects are listed with their notices in `THIRD_PARTY.md`; the notices of the Rust packages the app is built from are in the app that `scripts/release.sh` builds, under Settings › About › Licences.

Not covered by the licence:

- the name "Robora" and the app icon;
- Google's "G" in `assets/brands/`, which is Google's brand.

## Contributing

Code contributions are not taken yet. Bug reports and ideas are welcome, in this repository's Issues.

## Security

To report a security problem privately, see `SECURITY.md`.
