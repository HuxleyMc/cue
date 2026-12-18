# Cue: plan

A native Mac app for saving and reusing prompts, built in Rust with [Rune](https://github.com/anomalyco/rune).
Select text anywhere, double-tap Shift, and it's saved. Find it again from a Spotlight-style popup,
copy or paste it, and see which prompts you actually use. Local only: one SQLite file, no account, no sync.

Name: Cue (picked 2026-12-17).

## What Rune gives us today (rev `2fec5e6`, 2026-12-17)

| Need | Rune today | Notes |
| --- | --- | --- |
| Double-tap Shift anywhere | `App::global_double_press(ShortcutModifier::Shift, ..)` | NSEvent global monitor for FlagsChanged. Rune says it works without permission; with Accessibility granted, keys typed between taps cancel it properly. |
| Global hotkey for the popup | `App::global_shortcut("ctrl+alt+space", ..)` | Carbon `RegisterEventHotKey`, no permission needed. Refuses chords without ⌘/⌃/⌥. |
| Spotlight-style popup | `WindowOptions::launcher_panel()` + `AppHandle::place` | Borderless, key-taking panel. Rune's own `examples/launcher` is almost exactly this. |
| Menu bar icon | `Tray`, `TrayItem`, `Tray::set_title` | Used for the menu and the brief "Saved" flash. |
| No Dock icon | `App::accessory()` | Menu-bar-only app. |
| Copy to clipboard | `Tx::copy(text)` | Also `rune::clipboard_read_format` and `clipboard::revision()` for the capture fallback. |
| Multiple windows | `rune::run_windows` | Library window + popup, each with its own state. |
| Launch at login | `rune::login_item` | Not wired yet. |
| Headless testing | `--snap`, `--tree`, `--script`, `Runtime` in unit tests | How the UI gets checked on Linux. |

**Not in Rune, so the app adds it** (`crates/app/src/capture/macos.rs`, raw FFI to system frameworks, no extra crates):

- Reading the selected text: Accessibility API (`AXUIElementCopyAttributeValue` on the focused element's `AXSelectedText`).
- Fallback for apps that don't expose it (Electron apps, some terminals): post ⌘C with `CGEventPost`, wait for the pasteboard change count to move, read it, then put the old clipboard back.
- Source app: `NSWorkspace.frontmostApplication` for its name, bundle id and icon (drawn to a 64px bitmap and kept once per app), with `AXFocusedApplication` → `AXTitle` as the fallback name.
- Paste into the front app after picking a prompt: post ⌘V the same way.
- Asking for Accessibility permission: `AXIsProcessTrustedWithOptions` with the prompt flag.

## Architecture

```
crates/core   cue-core: model, SQLite store, quick-find ranking, stats. No UI. Builds and tests anywhere.
crates/app    cue: the Rune app (binary `cue`).
  main.rs       windows, tray, global shortcuts, wiring
  library.rs    Library window: list, tags, sort, search, editor, stats tab
  quick.rs      Quick-find popup
  capture/      selected-text capture + paste: macos.rs (real), other.rs (Linux primary selection / no-op)
```

Both windows share one `Arc<Mutex<Store>>`. After any write, the writer tells the other window to reload
through its `AppHandle::update`.

## Data model (SQLite, `~/Library/Application Support/Cue/prompts.db`)

- `prompts`: id, title, body (unique), source_app, source_bundle, created_at, updated_at, last_used_at, use_count, pinned
- `tags` + `prompt_tags`: many-to-many, tags normalised to lowercase-with-dashes
- `app_icons`: one RGBA icon per bundle id, for the library and quick find
- `uses`: one row per copy/paste (prompt_id, used_at, kind) for stats over time
- `prompt_versions`: the wording before each edit (prompt_id, title, body, saved_at), newest 50 kept
- `settings`: key/value (`double_shift`, `capture_shortcut`, `find_shortcut`; an empty shortcut means none)
- Schema version in `PRAGMA user_version` (now 3), migrations in `Store::migrate`

Saving the same text twice doesn't make a duplicate; it says "Already saved".

## Flows

**Capture.** Double-tap Shift → background thread reads the selection (AX first, ⌘C fallback) and the
front app's name → store adds it with a title from the first line → the menu bar flashes "Saved" (or
"Already saved" / "Nothing selected" / "Needs Accessibility"). Library refreshes if open.

**First run.** With no `onboarded` setting and an empty library, Cue opens the Welcome window
instead of the library (`crates/app/src/welcome.rs`): 1 Welcome (both shortcuts), 2 Permission
(opens the Accessibility pane and polls; skipped as "nothing to allow" off macOS), 3 Save (a practice
prompt to select and save with double-Shift inside the window, plus opt-in example prompts), 4 Find
(open quick find and paste into a try-it field). Closing or finishing sets `onboarded` and opens the
library. Settings > Setup > Show again reopens it; "Show me how" in the permission banner and the
tray's "Finish setting up Cue…" open just the permission step.

**Library window.** Left: All prompts, then every tag with a count. Top: search box and sort
(Newest, Recently used, Most used, A–Z). List rows show title, first line, tags and use count. Right:
editor for the selected prompt (title, body, tags as `#a #b`), with Copy, Pin and Delete. A Stats tab
shows totals, uses in the last 7 days, the 5 most used prompts and a 14-day bar chart.

**Quick find.** ⌃⌥Space opens the panel near the top of the screen. Typing ranks by title-word prefix,
tag, title substring, abbreviation (subsequence), then body, with use count and recency as a
tiebreak. ↑↓ to move, Enter copies and pastes into the app you were in, ⌘Enter copies only, Esc
closes. Clicking away closes it.

**Stats.** Every copy/paste is counted per prompt and per day.

**Fill-in blanks.** `{{name}}` in a prompt is a blank (`cue_core::blanks`, `fill_blanks`). Picking such a
prompt in quick find swaps the results for one field per blank and a live preview; Enter on the last
field pastes the filled text. The library's Copy shows the same fields in a card. Empty answers leave the
blank as written.

**Settings.** A third library tab. Shortcuts are registered at runtime once the app is running
(`AppHandle::register_shortcut` / `register_double_press`), so they can change without a restart;
`rune_kit::ShortcutRecorder` edits them and a refused chord keeps the old one. Open at login uses
`rune::set_login_item` (SMAppService); it needs Cue.app, so a bare binary shows why it's unavailable.
The menu-bar menu shows the current keys.

**Import/export.** `Store::export_json` / `import_json` (`crates/core/src/export.rs`): every prompt with
tags, counts, pin and versions. Import skips prompts whose text is already saved. Use history rows and
app icons aren't exported.

## Permissions (macOS)

- **Accessibility**: needed to read the selection and to post ⌘C/⌘V. The app asks on first launch,
  the Library shows a setup guide with a button that opens the Accessibility pane, and Cue polls
  until it's granted, so no restart. Without it, double-Shift still fires but can only report
  "Needs Accessibility".
- Cue stores `ax_granted` once the permission works. If a later launch isn't trusted but that key is
  set, an update made macOS forget the grant: the banner, Settings and the welcome guide switch to
  "turn it back on" steps (remove and re-add Cue) and offer the `tccutil reset` command.
- Ad-hoc builds lose the Accessibility grant on every rebuild (macOS ties it to the signature).
  `scripts/bundle-mac.sh` makes and reuses a self-signed "Cue Local Signing" certificate so the
  grant survives, and clears Cue's stale entry when the signer changes.
- No network, no Input Monitoring, no Full Disk Access.

## Risks of building on a pre-release framework

- **API churn.** Rune has no releases; we pin one `dev` rev. Bumping can break builds or move layouts.
  Keep UI code thin and the logic in `cue-core` so a rewrite of the views is cheap.
- **Toolchain.** This rev wants Rust 1.99.1 (pinned in `rust-toolchain.toml`).
- **Global keyboard edge cases.** Double-Shift depends on Rune's NSEvent monitor; if it misfires
  (for example while typing capitals fast), fall back to `ctrl+alt+s` as a second capture shortcut.
- **Bus factor / license.** MIT, single company, "we don't take pull requests". Issues only.
- **Distribution.** Notarisation and signing go through `rune bundle`; untested here.

## Milestones

1. ✅ Core: store, tags, sorting, quick-find ranking, stats, with tests.
2. ✅ App shell: library window, quick-find popup, tray, shortcuts (headless-checked on Linux).
3. ⏳ macOS capture and paste (written, needs a first run on a Mac).
4. ✅ App bundle with stable local signing, guided Accessibility setup, source app and icon per
   prompt with a "Saved from" filter (Mac parts need a first run on a Mac).
5. ✅ Settings (shortcuts with `rune_kit::ShortcutRecorder`, double-Shift on/off, open at login),
   import/export JSON, `{{blanks}}` filled at paste time, edit history with restore (Mac parts need a
   first run on a Mac).
6. ✅ Welcome guide on first run, lost-permission detection, Settings > Setup, example prompts
   (Mac parts need a first run on a Mac).
7. Next ideas: Spotlight indexing via `rune::spotlight_index`, iCloud or folder sync.
