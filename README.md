# Cue

A small Mac menu-bar app for saving and finding prompts, built in Rust with [Rune](https://github.com/anomalyco/rune).

- **Save:** select text in any app and tap Shift twice (or press ⌃⌥S).
- **Find:** press ⌃⌥Space for a Spotlight-style panel. Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy only, Esc to close.
- **Library:** choose Library from the menu-bar icon for all prompts, with tags, search, sorting, copy, pin and delete.
- **Stats:** times used, uses in the last 7 days, a 14-day chart and your top prompts.

Prompts live in SQLite at `~/Library/Application Support/Cue/prompts.db`. Set `CUE_DB=/some/path.db` to use another file.

See [PLAN.md](PLAN.md) for the design, the risks and what's next.

## Install on your Mac

Needs Rust (rustup picks up the pinned 1.99.1 toolchain from `rust-toolchain.toml`) and the Xcode command line tools.

```sh
make install          # or: scripts/bundle-mac.sh --install
```

This builds a release copy, wraps it as `Cue.app` (bundle id `io.github.huxleymc.cue`), signs it, copies it to `/Applications` and opens it. Cue lives in the menu bar, with no Dock icon. `make app` builds `target/release/bundle/Cue.app` without installing it.

The first time you save a selection, macOS asks you to allow Cue in System Settings › Privacy & Security › Accessibility. Turn Cue on there. If it isn't listed, press **+** and pick `/Applications/Cue.app`. Cue needs this to read your selection and to paste.

### Keeping the permission after updates

By default the app is signed ad-hoc, and macOS treats each new build as a different app, so after `make install` the Accessibility switch can show as on but not work. When that happens, remove Cue from the list with **−**, add it again, or run:

```sh
tccutil reset Accessibility io.github.huxleymc.cue
```

To stop this for good, sign with a certificate that stays the same between builds. A free self-signed one works: in Keychain Access choose Certificate Assistant › Create a Certificate, name it (say `Cue Dev`), set Certificate Type to **Code Signing**, then:

```sh
CUE_SIGN_IDENTITY="Cue Dev" make install
```

### Running without the app bundle

`cargo run -p cue` starts a bare binary, not an app. macOS then ties Accessibility to the terminal you launched it from, so Cue won't appear in the list; allow your terminal instead. Use `make install` for normal use.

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
- `scripts/bundle-mac.sh`: builds, signs and installs `Cue.app`.
- `crates/app/src/capture/macos.rs`: reading the selection (Accessibility, then a ⌘C fallback that restores your clipboard) and pasting.

## Status

Built and tested on Linux: the core tests pass and every screen renders. The Mac-only parts (reading the selection, pasting, the menu-bar icon, global shortcuts, the floating panel and the app bundle script) type-check or dry-run here and are being tried on a Mac now.
