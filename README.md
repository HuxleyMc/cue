# Cue

Save, find and reuse your prompts from the Mac menu bar.

Select text in any app and tap Shift twice, and Cue keeps it. Later, press ⌃⌥Space from anywhere, type a few letters and press Enter, and Cue pastes the prompt into the app you're in. It's built in Rust with [Rune](https://github.com/anomalyco/rune) and keeps everything on your Mac.

![The Cue library: tags and apps on the left, prompts in the middle, the selected prompt on the right](docs/library.png)

| Quick find | Fill-in blanks | Stats |
|---|---|---|
| ![Quick find panel searching for "review"](docs/quick-find.png) | ![Quick find asking for the blanks in a prompt](docs/fill-in.png) | ![Stats tab with uses over the last 14 days](docs/stats.png) |

## Features

- **Welcome guide:** the first time you open Cue, a short guide shows both shortcuts, turns on Accessibility with you, has you save and find a practice prompt, and offers a few example prompts. Open it again from **Settings > Setup**.
- **Save from anywhere:** select text and tap Shift twice, or press ⌃⌥S. Cue notes which app it came from.
- **Quick find:** ⌃⌥Space opens a Spotlight-style panel. Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy, Esc to close.
- **Library:** every prompt with tags, search, sorting, pinning and editing. Filter by tag or by the app a prompt was saved from.
- **Fill-in blanks:** write `{{language}}` (any name in double braces) in a prompt. When you use it, Cue asks for each blank, shows the result as you type, then pastes it.
- **Edit history:** Cue keeps the last 50 wordings of each prompt. Press **History** to see them and **Restore** one.
- **Stats:** times used, uses in the last 7 days, a 14-day chart and your top prompts.
- **Your own shortcuts:** change the keys in Settings, turn double-tap Shift off, and open Cue at login.
- **Import and export:** move your prompts, tags, stats and history in and out as JSON, for backups or another Mac.
- **Update notices:** once a day Cue checks GitHub for a newer version and tells you how to get it. Turn it off in Settings.

Your prompts live in SQLite at `~/Library/Application Support/Cue/prompts.db`. Nothing is uploaded anywhere. The only network request Cue makes is the daily update check to `api.github.com`, which sends no data about you or your prompts.

## Install

Cue needs macOS 11 or later and runs on both Apple Silicon and Intel Macs.

### Homebrew

```sh
brew install --cask huxleymc/tap/cue
```

Use the full name: plain `cue` is a different tool in Homebrew. To update later:

```sh
brew upgrade --cask huxleymc/tap/cue
```

### Download

Download `Cue-<version>-macos.zip` from the [latest release](https://github.com/HuxleyMc/cue/releases/latest), unzip it and drag **Cue.app** to Applications. Each release lists the file's SHA-256 next to it.

### The first time you open Cue

Cue isn't signed with an Apple Developer ID or notarized by Apple yet, so macOS blocks it the first time with a message that it can't check Cue for malicious software. To open it:

1. Try to open Cue from Applications once, and close the message.
2. Open **System Settings → Privacy & Security**, scroll to Security, and choose **Open Anyway** next to Cue.
3. Confirm with your password or Touch ID. macOS remembers this, so you only do it once per version.

If you'd rather use Terminal, `xattr -dr com.apple.quarantine /Applications/Cue.app` does the same thing. Only do this for apps you trust; you can always [build Cue from source](#build-from-source) instead.

### Accessibility permission

Cue needs **Accessibility** to read your selection and to paste. The welcome guide's second step has an **Open Accessibility settings** button. Turn Cue on there (if it isn't listed, press **+** and choose Cue in Applications). Cue notices within a second, with no restart. If you skip it, the menu bar menu shows **Finish setting up Cue…** and **Settings > Setup** has a **Turn on…** button.

Release builds are signed ad-hoc, which macOS treats as a new app after each update. So after you update, open Cue: it notices the permission stopped working and shows how to turn it back on (remove Cue from the Accessibility list with **−**, then add it again with **+**). If the switch looks on but saving doesn't work, run `tccutil reset Accessibility io.github.huxleymc.cue` and open Cue again.

Cue lives in the menu bar and has no Dock icon. Choose **Open library** from the menu bar icon to see your prompts.

## Build from source

You need Rust (rustup picks up the pinned 1.99.1 toolchain from `rust-toolchain.toml`) and the Xcode command line tools.

```sh
git clone https://github.com/HuxleyMc/cue.git
cd cue
make install          # or: scripts/bundle-mac.sh --install
```

This builds a release copy, wraps it as `Cue.app` (bundle id `io.github.huxleymc.cue`), signs it, copies it to `/Applications` and opens it. `make app` builds `target/release/bundle/Cue.app` without installing it, and `scripts/bundle-mac.sh --universal` builds one app for both Apple Silicon and Intel.

### Keeping the permission between your own builds

macOS ties the Accessibility permission to how the app is signed. So the first `make install` makes a self-signed certificate called **Cue Local Signing** in your login keychain and signs every build with it, and the permission carries over from one build to the next. macOS may ask once whether `codesign` can use it: choose **Always Allow**. The certificate stays on your Mac and isn't trusted for anything else.

```sh
CUE_SIGN_IDENTITY="My Cert" make install   # use a code-signing certificate you already have
CUE_SIGN_IDENTITY=- make install           # ad-hoc: macOS asks again after every build
security delete-identity -c "Cue Local Signing"   # remove the certificate
```

`cargo run -p cue` starts a bare binary rather than an app, so macOS ties Accessibility to the terminal you launched it from. Use `make install` for normal use.

## Develop

```sh
cargo test --workspace                                   # storage, search, model and update tests
cargo run -p cue -- --list-windows                       # library, quick
cargo run -p cue -- --window library --scene demo --snap /tmp/library.png
cargo run -p cue -- --window quick --scene typed --snap /tmp/quick.png
```

Debug builds can render any window and scene to a PNG without opening it, on macOS or Linux. Scenes: `library` has demo, settings, history, fill, stats, tag, app, empty, permission, terminal and update; `quick` has demo, typed and fill.

Layout:

- `crates/core` (`cue-core`): the prompt model, SQLite store, fuzzy ranking and JSON export. No UI.
- `crates/app` (`cue`): the Rune app: library window, quick-find panel, settings, menu bar icon, global shortcuts and update checks.
- `crates/app/src/capture/macos.rs`: reading the selection (Accessibility, then a ⌘C fallback that restores your clipboard) and pasting.
- `scripts/bundle-mac.sh`: builds, signs and installs `Cue.app`.
- `scripts/release.sh` and `.github/workflows/release.yml`: releases (below).

See [PLAN.md](PLAN.md) for the design notes and what's next.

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

Times are milliseconds since 1970. Import matches prompts by their exact text, so importing the same file twice adds nothing.

### Releasing

```sh
scripts/release.sh 0.2.0            # sets the version, runs the tests, commits and tags v0.2.0
git push origin main v0.2.0         # the tag starts the release workflow
```

The workflow builds the Apple Silicon and Intel versions side by side, joins them into one `Cue.app`, zips it with its checksum, publishes a GitHub release, and writes the new version into the `cue` cask in [HuxleyMc/homebrew-tap](https://github.com/HuxleyMc/homebrew-tap). The cask step needs a `HOMEBREW_TAP_TOKEN` secret: a fine-grained token with Contents read and write on the tap only. Pushes to main run `.github/workflows/ci.yml`, which tests Cue and saves the compiled dependencies, so a release only has to compile Cue itself.

## License

[MIT](LICENSE)
