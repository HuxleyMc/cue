# Cue

A small Mac menu-bar app for saving and finding prompts, built in Rust with [Rune](https://github.com/anomalyco/rune).

- **Save:** select text in any app and tap Shift twice (or press ⌃⌥S, or your own keys from Settings).
- **Find:** press ⌃⌥Space (or your own keys) for a Spotlight-style panel. Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy only, Esc to close.
- **Library:** choose Library from the menu-bar icon for all prompts, with tags, search, sorting, copy, pin and delete.
- **Saved from:** Cue notes which app each prompt came from, with its icon. Filter by app in the library, or type an app's name in quick find.
- **Stats:** times used, uses in the last 7 days, a 14-day chart and your top prompts.
- **Fill-in blanks:** write `{{language}}` (any name in double braces) in a prompt. When you pick it in quick find, Cue asks for each blank, shows the result as you type, then pastes it. Enter moves to the next blank and pastes after the last, Tab and Shift-Tab move, ⌘Enter copies, Esc goes back. Copy in the library asks the same way. A blank you leave empty stays as written.
- **Edit history:** each time you change a prompt's title or text, Cue keeps the old wording (the last 50). Press **History** in the library to see them and **Restore** one; what was there becomes a version too, so nothing is lost.
- **Settings:** the third tab in the library. Turn double-tap Shift on or off, pick your own keys for saving the selection and for quick find (click the box, press the keys; Backspace clears, Esc cancels), and turn on **Open at login**. If another app already uses the keys you pick, Cue says so and keeps the old ones.
- **Import and export:** Settings → **Export…** writes every prompt with its tags, stats and earlier versions to a JSON file. **Import…** adds the prompts from such a file and skips any you already have, so it's safe to run twice. Use it for backups or to move to another Mac.

Prompts, their earlier versions and your settings live in SQLite at `~/Library/Application Support/Cue/prompts.db`. Set `CUE_DB=/some/path.db` to use another file.

See [PLAN.md](PLAN.md) for the design, the risks and what's next.

## Install on your Mac

Needs Rust (rustup picks up the pinned 1.99.1 toolchain from `rust-toolchain.toml`) and the Xcode command line tools.

```sh
make install          # or: scripts/bundle-mac.sh --install
```

This builds a release copy, wraps it as `Cue.app` (bundle id `io.github.huxleymc.cue`), signs it, copies it to `/Applications` and opens it. Cue lives in the menu bar, with no Dock icon. `make app` builds `target/release/bundle/Cue.app` without installing it.

On first launch Cue asks macOS for Accessibility, which it needs to read your selection and to paste. The library shows a short guide with an **Open Accessibility settings** button that takes you straight to the right pane. Turn Cue on there (if it isn't listed, press **+** and pick `/Applications/Cue.app`). Cue notices within a second, with no restart.

### Keeping the permission after updates

macOS ties the Accessibility permission to how the app is signed. So the first `make install` makes a self-signed certificate called **Cue Local Signing** in your login keychain and signs every build with it, and the permission carries over from one build to the next. macOS may ask once whether `codesign` can use it: choose **Always Allow**. The certificate stays on your Mac and isn't trusted for anything else.

If an older install was signed differently, `make install` clears Cue's old Accessibility entry, so macOS asks one more time and then remembers.

Options:

```sh
CUE_SIGN_IDENTITY="My Cert" make install   # use a code-signing certificate you already have
CUE_SIGN_IDENTITY=- make install           # ad-hoc: macOS asks again after every build
security delete-identity -c "Cue Local Signing"   # remove the certificate
```

If the switch ever shows as on but saving doesn't work, run `tccutil reset Accessibility io.github.huxleymc.cue` and open Cue again.

### Running without the app bundle

`cargo run -p cue` starts a bare binary, not an app. macOS then ties Accessibility to the terminal you launched it from, so Cue won't appear in the list; allow your terminal instead. Use `make install` for normal use.

## Develop

```sh
cargo test --workspace                                   # storage, search and model tests
cargo run -p cue -- --list-windows                       # library, quick
cargo run -p cue -- --window library --scene demo --snap /tmp/library.png
cargo run -p cue -- --window quick --scene typed --snap /tmp/quick.png
```

Debug builds can render any window and scene to a PNG without opening it. Scenes: `library` has demo, settings, history, fill, stats, tag, app, empty, permission and terminal; `quick` has demo, typed and fill.

### Export format

```json
{
  "app": "Cue",
  "format": 1,
  "exported_at": 1797000000000,
  "prompts": [
    {
      "title": "Review this diff",
      "body": "Review this diff like a senior Android engineer.",
      "tags": ["android", "review"],
      "source_app": "Android Studio",
      "source_bundle": "com.google.android.studio",
      "created_at": 1797000000000, "updated_at": 1797000000000, "last_used_at": 1797000000000,
      "use_count": 14, "pinned": false,
      "versions": [{ "title": "...", "body": "...", "saved_at": 1797000000000 }]
    }
  ]
}
```

Times are milliseconds since 1970. Import matches prompts by their exact text.

## Layout

- `crates/core` (`cue-core`): the prompt model, SQLite store and fuzzy ranking. No UI.
- `crates/app` (`cue`): the Rune app: library window, quick-find panel, settings, menu-bar icon, global shortcuts.
- `scripts/bundle-mac.sh`: builds, signs and installs `Cue.app`.
- `crates/app/src/capture/macos.rs`: reading the selection (Accessibility, then a ⌘C fallback that restores your clipboard) and pasting.

## Status

Built and tested on Linux: the core tests pass and every screen renders. The Mac-only parts (reading the selection, the source app and its icon, pasting, the menu-bar icon, global shortcuts and changing them, open at login, the save and open panels for import and export, the floating panel, the Accessibility setup and the signing in the bundle script) type-check or dry-run here and are being tried on a Mac now.
