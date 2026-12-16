# Cue

A small Mac menu-bar app for saving and finding prompts, built in Rust with [Rune](https://github.com/anomalyco/rune).

- **Save:** select text in any app and tap Shift twice (or press ⌃⌥S).
- **Find:** press ⌃⌥Space for a Spotlight-style panel. Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy only, Esc to close.
- **Library:** choose Library from the menu-bar icon for all prompts, with tags, search, sorting, copy, pin and delete.
- **Stats:** times used, uses in the last 7 days, a 14-day chart and your top prompts.

Prompts live in SQLite at `~/Library/Application Support/Cue/prompts.db`. Set `CUE_DB=/some/path.db` to use another file.

See [PLAN.md](PLAN.md) for the design, the risks and what's next.

## Run it

Needs Rust (rustup picks up the pinned 1.99.1 toolchain from `rust-toolchain.toml`) and the Xcode command line tools.

```sh
cargo run -p cue
```

The first time you save, macOS asks to give Cue **Accessibility** access (System Settings › Privacy & Security › Accessibility). Cue needs it to read your selection and to paste. A plain `cargo run` build is unsigned, so macOS may forget that permission after each rebuild; signing the build, or bundling it as an app, keeps it.

## Develop

```sh
cargo test --workspace                                   # storage, search and model tests
cargo run -p cue -- --list-windows                       # library, quick
cargo run -p cue -- --window library --scene demo --snap /tmp/library.png
cargo run -p cue -- --window quick --scene typed --snap /tmp/quick.png
```

Debug builds can render any window and scene to a PNG without opening it. Scenes: `library` has demo, stats, tag, empty and permission; `quick` has demo and typed.

## Layout

- `crates/core` (`cue-core`): the prompt model, SQLite store and fuzzy ranking. No UI.
- `crates/app` (`cue`): the Rune app: library window, quick-find panel, menu-bar icon, global shortcuts.
- `crates/app/src/capture/macos.rs`: reading the selection (Accessibility, then a ⌘C fallback that restores your clipboard) and pasting.

## Status

Built and tested on Linux: the core tests pass and every screen renders. The Mac-only parts (reading the selection, pasting, the menu-bar icon, global shortcuts and the floating panel) type-check for Apple Silicon but haven't been run on a Mac yet.
