# packs (`learning_skills_packs`)

Packs: a note and everything under it as one zip of Markdown and pictures, to publish and to download as a copy. Local only: nothing here touches the network.

**Never depends on:** the network, GPUI. Of our crates it uses `core`, `store` and `pictures`.

**Main types and functions**

- `build`: makes a pack from a library.
- `scan`: looks through a pack for private data before it is shared (`Finding`).
- `Pack::to_zip`, `Pack::from_zip`: writing and reading the zip. Reading checks every limit (`MAX_NOTES`, `MAX_ZIP_BYTES`, …).
- `import`: brings a pack in as a copy.
- `pack_link`, `pack_from_link`: the link that opens a pack in the app.

A pack never holds the author's slugs, block ids or file paths.

**Tests**

```sh
cargo test -p learning_skills_packs
```
