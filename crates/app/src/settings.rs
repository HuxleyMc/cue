//! Settings: the global shortcuts, opening at login, and moving prompts in and out as JSON.
//! Choices are kept in the library database, so they follow an export-free copy of it too.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cue_core::{Store, now_millis};
use rune::{Color, El, FileDialogOptions, LoginItemStatus, Shortcut, ShortcutError, ShortcutId, ShortcutModifier, TrayItem, Tx, col, row, spacer, text};
use rune_kit::{Kit, ShortcutRecorder, ShortcutRecorderState, shortcut_error_message};

use crate::library::{Library, on_capture};
use crate::shared::lock;
use crate::style::{Kind, Look, button, card, hairline, switch, ty};
use crate::update::{self, Check, Release};
use crate::welcome::Step;

pub const DEFAULT_CAPTURE: &str = "ctrl+alt+s";
pub const DEFAULT_FIND: &str = "ctrl+alt+space";
const KEY_DOUBLE: &str = "double_shift";
const KEY_CAPTURE: &str = "capture_shortcut";
const KEY_FIND: &str = "find_shortcut";
const KEY_CHECK_UPDATES: &str = "check_updates";
const KEY_SKIPPED_UPDATE: &str = "skipped_update";

pub struct Settings {
    /// Tap Shift twice to save the selection.
    pub double_shift: bool,
    /// Keys that also save the selection.
    pub capture: ShortcutRecorderState,
    /// Keys that open quick find.
    pub find: ShortcutRecorderState,
    pub login: LoginItemStatus,
    /// Ask GitHub once a day whether a newer Cue is out. Shared with the checking thread.
    pub check_updates: Arc<AtomicBool>,
    /// A newer release than this copy, once a check has found one.
    pub update: Option<Release>,
    /// The release the user chose to skip, so its banner stays away.
    pub skipped_update: Option<String>,
    /// This copy came from the Homebrew cask.
    pub homebrew: bool,
    /// What the last check found, for the Settings tab.
    pub update_status: Option<String>,
    double_id: Option<ShortcutId>,
    capture_id: Option<ShortcutId>,
    find_id: Option<ShortcutId>,
    /// Who holds the chord the last change was refused for, when the system can say.
    owner: Option<String>,
}

impl Settings {
    pub fn load(store: &Store) -> Settings {
        // A saved empty string means "no shortcut"; nothing saved means the default.
        let chord = |key: &str, default: &str| -> Option<Shortcut> {
            match store.setting(key).ok().flatten() {
                Some(s) if s.is_empty() => None,
                Some(s) => s.parse().ok().or_else(|| default.parse().ok()),
                None => default.parse().ok(),
            }
        };
        Settings {
            double_shift: store.setting(KEY_DOUBLE).ok().flatten().as_deref() != Some("off"),
            capture: ShortcutRecorderState::new(chord(KEY_CAPTURE, DEFAULT_CAPTURE)),
            find: ShortcutRecorderState::new(chord(KEY_FIND, DEFAULT_FIND)),
            login: LoginItemStatus::Unsupported,
            check_updates: Arc::new(AtomicBool::new(store.setting(KEY_CHECK_UPDATES).ok().flatten().as_deref() != Some("off"))),
            update: None,
            skipped_update: store.setting(KEY_SKIPPED_UPDATE).ok().flatten().filter(|s| !s.is_empty()),
            homebrew: update::installed_with_homebrew(),
            update_status: None,
            double_id: None,
            capture_id: None,
            find_id: None,
            owner: None,
        }
    }
}

/// The menu bar menu, with the shortcuts as they're set now. `needs_setup` adds a way back to
/// the permission step while Accessibility is off.
pub fn tray_menu(s: &Settings, needs_setup: bool) -> Vec<TrayItem> {
    let keys = |sc: Option<&Shortcut>| sc.map(|sc| format!("  {}", sc.keycaps().join(""))).unwrap_or_default();
    let save_keys = if s.double_shift { "  ⇧⇧".to_string() } else { keys(s.capture.shortcut()) };
    let mut items = Vec::new();
    if needs_setup {
        items.push(TrayItem::action("setup", "Finish setting up Cue…"));
        items.push(TrayItem::Separator);
    }
    if let Some(r) = &s.update {
        items.push(TrayItem::action("update", format!("Cue {} is available…", r.version)));
        items.push(TrayItem::Separator);
    }
    items.extend([
        TrayItem::action("find", format!("Find a prompt{}", keys(s.find.shortcut()))),
        TrayItem::action("library", "Open library"),
        TrayItem::action("capture", format!("Save selection{save_keys}")),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Cue"),
    ]);
    items
}

/// Register `next` before letting go of the old registration, so a refused chord leaves the
/// old one working.
fn swap(
    slot: &mut Option<ShortcutId>,
    next: Option<&Shortcut>,
    register: impl Fn(Shortcut) -> Result<ShortcutId, ShortcutError>,
    unregister: impl Fn(ShortcutId) -> Result<(), ShortcutError>,
) -> Result<(), ShortcutError> {
    let new = next.map(|sc| register(sc.clone())).transpose()?;
    if let Some(old) = *slot
        && let Err(err) = unregister(old)
    {
        if let Some(new) = new {
            let _ = unregister(new);
        }
        return Err(err);
    }
    *slot = new;
    Ok(())
}

fn keys_of(sc: &Shortcut) -> String {
    sc.keycaps().join("")
}

impl Library {
    /// Turn on the saved shortcuts. Runs once Cue is up, since shortcuts can only be
    /// registered by a running app.
    pub fn register_shortcuts(&mut self) {
        let mut refused = Vec::new();
        if self.settings.double_shift {
            match self.me.register_double_press(ShortcutModifier::Shift, on_capture) {
                Ok(id) => self.settings.double_id = Some(id),
                Err(err) => {
                    eprintln!("cue: double-tap Shift: {err}");
                    refused.push("double-tap Shift".to_string());
                }
            }
        }
        if let Some(sc) = self.settings.capture.shortcut().cloned() {
            match self.me.register_shortcut(sc.clone(), on_capture) {
                Ok(id) => self.settings.capture_id = Some(id),
                Err(err) => {
                    eprintln!("cue: {sc}: {err}");
                    self.settings.capture.mark_unregistered();
                    refused.push(keys_of(&sc));
                }
            }
        }
        if let Some(sc) = self.settings.find.shortcut().cloned() {
            match self.quick.register_shortcut(sc.clone(), crate::quick::open) {
                Ok(id) => self.settings.find_id = Some(id),
                Err(err) => {
                    eprintln!("cue: {sc}: {err}");
                    self.settings.find.mark_unregistered();
                    refused.push(keys_of(&sc));
                }
            }
        }
        if !refused.is_empty() {
            self.notice = Some(format!("Couldn't turn on {}, so another app may be using it. You can pick other keys in Settings.", refused.join(" or ")));
        }
        self.refresh_tray();
    }

    pub fn refresh_tray(&self) {
        if let Some(t) = self.tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_menu(tray_menu(&self.settings, cfg!(target_os = "macos") && self.needs_permission));
        }
    }

    /// Check for a newer Cue a little after launch, then once a day while the switch is on.
    pub fn start_update_checks(&self) {
        let (me, on) = (self.me.clone(), self.settings.check_updates.clone());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            loop {
                if on.load(Ordering::SeqCst) {
                    let result = update::check();
                    me.update(move |l, _| l.after_update_check(result, false));
                }
                std::thread::sleep(update::EVERY);
            }
        });
    }

    /// The Check now button: check straight away and say what came of it.
    fn check_updates_now(&mut self) {
        self.settings.update_status = Some("Checking…".into());
        let me = self.me.clone();
        std::thread::spawn(move || {
            let result = update::check();
            me.update(move |l, _| l.after_update_check(result, true));
        });
    }

    /// `asked` is true when the user pressed Check now, so a skipped release shows again.
    pub fn after_update_check(&mut self, result: Check, asked: bool) {
        let when = chrono::Local::now().format("%-I:%M %p");
        match result {
            Check::Newer(r) => {
                self.settings.update_status = Some(format!("Cue {} is out. You have {}.", r.version, update::CURRENT));
                if asked || self.settings.skipped_update.as_deref() != Some(r.version.as_str()) {
                    if asked && self.settings.skipped_update.is_some() {
                        self.settings.skipped_update = None;
                        self.save_setting(KEY_SKIPPED_UPDATE, "");
                    }
                    self.settings.update = Some(r);
                }
            }
            Check::UpToDate => {
                self.settings.update = None;
                self.settings.update_status = Some(format!("Checked at {when}: you have the newest version."));
            }
            Check::Failed(err) => {
                self.settings.update_status = Some(if err.is_empty() { format!("Couldn't check at {when}.") } else { format!("Couldn't check at {when}: {err}.") });
            }
        }
        self.refresh_tray();
    }

    /// Hide the banner for this release; the next one shows again.
    pub fn skip_update(&mut self) {
        if let Some(r) = self.settings.update.take() {
            self.save_setting(KEY_SKIPPED_UPDATE, &r.version);
            self.settings.skipped_update = Some(r.version);
            self.notice = Some("Skipped this version. Check for updates in Settings to see it again.".into());
            self.refresh_tray();
        }
    }

    fn toggle_check_updates(&mut self) {
        let on = !self.settings.check_updates.load(Ordering::SeqCst);
        self.settings.check_updates.store(on, Ordering::SeqCst);
        self.save_setting(KEY_CHECK_UPDATES, if on { "on" } else { "off" });
        if on {
            self.check_updates_now();
        } else {
            self.settings.update = None;
            self.settings.update_status = None;
            self.refresh_tray();
        }
    }

    fn save_setting(&mut self, key: &str, value: &str) {
        if let Err(err) = lock(&self.db).set_setting(key, value) {
            self.notice = Some(format!("Couldn't keep that setting: {err}."));
        }
    }

    fn toggle_double_shift(&mut self) {
        let on = !self.settings.double_shift;
        let result = if on {
            self.me.register_double_press(ShortcutModifier::Shift, on_capture).map(|id| self.settings.double_id = Some(id))
        } else {
            match self.settings.double_id.take() {
                Some(id) => self.me.unregister_shortcut(id),
                None => Ok(()),
            }
        };
        match result {
            Ok(()) => {
                self.settings.double_shift = on;
                self.save_setting(KEY_DOUBLE, if on { "on" } else { "off" });
                self.refresh_tray();
            }
            Err(err) => self.notice = Some(format!("Couldn't change double-tap Shift: {err}.")),
        }
    }

    /// Ask the system where opening at login stands. Called when Settings opens.
    pub fn refresh_login(&mut self) {
        self.settings.login = rune::login_item_status();
    }

    fn toggle_login(&mut self) {
        let on = !self.settings.login.is_enabled();
        match rune::set_login_item(on) {
            Ok(status) => {
                self.settings.login = status;
                self.notice = Some(match status {
                    LoginItemStatus::Enabled => "Cue will open when you log in.".into(),
                    LoginItemStatus::RequiresApproval => "Approve Cue under Login Items in System Settings to finish.".into(),
                    _ => "Cue won't open at login.".into(),
                });
            }
            Err(err) => {
                self.refresh_login();
                self.notice = Some(format!("Couldn't change that: {err}."));
            }
        }
    }

    fn export(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Export prompts".into(),
            file_name: Some(format!("Cue prompts {}.json", chrono::Local::now().format("%Y-%m-%d"))),
            confirm_label: Some("Export".into()),
            ..FileDialogOptions::default()
        }
        .filter("Cue export", &["json"]);
        tx.save_file(options, |s: &mut Library, result, _tx: &mut Tx| match result {
            Ok(Some(path)) => s.export_to(&path),
            Ok(None) => {}
            Err(err) => s.notice = Some(format!("Couldn't open the save panel: {err}.")),
        });
    }

    /// Write every prompt to `path`.
    pub fn export_to(&mut self, path: &Path) {
        let json = lock(&self.db).export_json(now_millis());
        let result = json.map_err(|e| e.to_string()).and_then(|(json, n)| std::fs::write(path, json).map(|_| n).map_err(|e| e.to_string()));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.notice = Some(match result {
            Ok(1) => format!("Exported 1 prompt to {name}."),
            Ok(n) => format!("Exported {n} prompts to {name}."),
            Err(err) => format!("Couldn't export: {err}."),
        });
    }

    fn import(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Import prompts".into(), confirm_label: Some("Import".into()), ..FileDialogOptions::default() }
            .filter("Cue export", &["json"]);
        tx.open_file(options, |s: &mut Library, result, _tx: &mut Tx| match result {
            Ok(Some(path)) => s.import_from(&path),
            Ok(None) => {}
            Err(err) => s.notice = Some(format!("Couldn't open the file panel: {err}.")),
        });
    }

    /// Add the prompts in a Cue export at `path`, skipping any already saved.
    pub fn import_from(&mut self, path: &Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(err) => {
                self.notice = Some(format!("Couldn't read that file: {err}."));
                return;
            }
        };
        let result = lock(&self.db).import_json(&text, now_millis());
        match result {
            Ok(sum) => {
                let added = if sum.added == 1 { "Added 1 prompt".to_string() } else { format!("Added {} prompts", sum.added) };
                self.notice = Some(match sum.skipped {
                    0 => format!("{added}."),
                    n => format!("{added} and skipped {n} you already had."),
                });
                self.reload();
                self.quick.update(|q, _| q.reload());
            }
            Err(err) => self.notice = Some(format!("Couldn't import: {err}.")),
        }
    }
}

/// Recorder change for the save-selection keys.
fn change_capture(s: &mut Library, next: Option<&Shortcut>, _tx: &mut Tx) -> Result<(), ShortcutError> {
    let me = s.me.clone();
    let result = swap(&mut s.settings.capture_id, next, |sc| me.register_shortcut(sc, on_capture), |id| me.unregister_shortcut(id));
    after_change(s, KEY_CAPTURE, next, &result);
    result
}

/// Recorder change for the quick-find keys.
fn change_find(s: &mut Library, next: Option<&Shortcut>, _tx: &mut Tx) -> Result<(), ShortcutError> {
    let quick = s.quick.clone();
    let result = swap(&mut s.settings.find_id, next, |sc| quick.register_shortcut(sc, crate::quick::open), |id| quick.unregister_shortcut(id));
    after_change(s, KEY_FIND, next, &result);
    result
}

fn after_change(s: &mut Library, key: &str, next: Option<&Shortcut>, result: &Result<(), ShortcutError>) {
    s.settings.owner = match (result, next) {
        (Err(ShortcutError::Conflict), Some(sc)) => s.me.shortcut_owner(sc),
        _ => None,
    };
    if result.is_ok() {
        s.save_setting(key, &next.map(|sc| sc.to_string()).unwrap_or_default());
        s.refresh_tray();
    }
}

// ---------------------------------------------------------------- view

/// One line of a settings card: a name and a sentence on the left, a control on the right.
fn setting_row(l: &Look, name: &str, detail: &str, control: El) -> El {
    row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(name.to_string()).font(ty::STRONG).color(l.text))
                .child(text(detail.to_string()).font(ty::MUTED).color(l.text_muted).w_full().max_lines(3)),
        )
        .child(control)
}

fn section(l: &Look, key: &str, title: &str, rows: Vec<El>) -> El {
    let mut c = card(l).key(key.to_string()).w_full();
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        c = c.child(r);
        if i + 1 < n {
            c = c.child(row().w_full().px(16.0).child(hairline(l)));
        }
    }
    col().w_full().gap(8.0).child(text(title.to_string()).font(ty::STRONG).color(l.text_muted).px(4.0)).child(c)
}

pub fn settings_pane(s: &Library, l: &Look) -> El {
    let k = Kit::neutral(l.dark);
    let message = |owner: Option<String>| {
        move |err: &ShortcutError, chord: Option<&Shortcut>| match (chord, &owner) {
            (Some(chord), Some(owner)) => format!("{} is used by {owner}.", chord.keycaps().join(" ")),
            _ => shortcut_error_message(err, chord),
        }
    };
    let capture = ShortcutRecorder::new("capture-keys", &s.settings.capture, |s: &mut Library| &mut s.settings.capture)
        .label("Save selection shortcut")
        .width(180.0)
        .on_change(change_capture)
        .error_message(message(s.settings.owner.clone()))
        .build(&k);
    let find = ShortcutRecorder::new("find-keys", &s.settings.find, |s: &mut Library| &mut s.settings.find)
        .label("Find a prompt shortcut")
        .width(180.0)
        .on_change(change_find)
        .error_message(message(s.settings.owner.clone()))
        .build(&k);
    let shortcuts = section(
        l,
        "settings-shortcuts",
        "Shortcuts",
        vec![
            setting_row(
                l,
                "Tap Shift twice to save",
                "Select text in any app, then tap Shift twice.",
                switch(l, "double-shift", "Tap Shift twice to save", s.settings.double_shift).on_press(|s: &mut Library| s.toggle_double_shift()),
            ),
            setting_row(l, "Save selection", "Saves the selected text, with or without the Shift taps.", capture),
            setting_row(l, "Find a prompt", "Opens the search popup over any app.", find),
        ],
    );

    let login = &s.settings.login;
    let (detail, control): (&str, El) = match login {
        LoginItemStatus::Enabled | LoginItemStatus::Disabled => (
            "Cue starts quietly in the menu bar when you log in.",
            switch(l, "login", "Open at login", login.is_enabled()).on_press(|s: &mut Library| s.toggle_login()),
        ),
        LoginItemStatus::RequiresApproval => (
            "Waiting for your OK under Login Items in System Settings.",
            button(l, "login-approve", "Open Login Items", Kind::Secondary).on_press(|s: &mut Library| {
                if let Err(err) = rune::login_item::open_settings() {
                    s.notice = Some(format!("Couldn't open System Settings: {err}."));
                }
                s.refresh_login();
            }),
        ),
        LoginItemStatus::NotFound => ("Works once Cue runs as Cue.app from Applications.", switch(l, "login", "Open at login", false)),
        LoginItemStatus::Unsupported => ("Not available on this computer.", switch(l, "login", "Open at login", false)),
    };
    let startup = section(l, "settings-startup", "Startup", vec![setting_row(l, "Open at login", detail, control)]);

    let (access_detail, access_control): (&str, El) = if !cfg!(target_os = "macos") {
        ("Not needed on this computer.", crate::style::keycap(l, "✓"))
    } else if !s.needs_permission {
        ("On. Cue can read the text you select and paste prompts for you.", crate::style::keycap(l, "✓"))
    } else if s.permission_lost {
        (
            "Off since the last update. macOS treats each new version as a new app, so turn Cue back on.",
            button(l, "settings-access", "Turn on…", Kind::Primary).on_press(|s: &mut Library| s.show_welcome(Step::Access, true)),
        )
    } else {
        (
            "Off. Cue can't save from other apps or paste until it's on.",
            button(l, "settings-access", "Turn on…", Kind::Primary).on_press(|s: &mut Library| s.show_welcome(Step::Access, true)),
        )
    };
    let setup = section(
        l,
        "settings-setup",
        "Setup",
        vec![
            setting_row(l, "Accessibility", access_detail, access_control),
            setting_row(
                l,
                "Welcome guide",
                "A short walk through the shortcuts, the permission and saving your first prompt.",
                button(l, "settings-welcome", "Show again", Kind::Secondary).on_press(|s: &mut Library| s.show_welcome(Step::Hello, false)),
            ),
        ],
    );

    let data = section(
        l,
        "settings-data",
        "Your prompts",
        vec![
            setting_row(
                l,
                "Export",
                "Saves every prompt with its tags, stats and earlier versions to a JSON file.",
                button(l, "export", "Export…", Kind::Secondary).on_press(|s: &mut Library, tx: &mut Tx| s.export(tx)),
            ),
            setting_row(
                l,
                "Import",
                "Adds prompts from a Cue export. Ones you already have are skipped.",
                button(l, "import", "Import…", Kind::Secondary).on_press(|s: &mut Library, tx: &mut Tx| s.import(tx)),
            ),
        ],
    );

    let checking = s.settings.check_updates.load(Ordering::SeqCst);
    let how = if s.settings.homebrew { "Installed with Homebrew." } else { "Installed from a download or built from source." };
    let status = s.settings.update_status.clone().unwrap_or_else(|| format!("You have Cue {}. {how}", update::CURRENT));
    let updates = section(
        l,
        "settings-updates",
        "Updates",
        vec![
            setting_row(
                l,
                "Check for updates",
                "Once a day Cue asks GitHub whether a newer version is out. Nothing about you or your prompts is sent.",
                switch(l, "check-updates", "Check for updates", checking).on_press(|s: &mut Library| s.toggle_check_updates()),
            ),
            setting_row(l, "Check now", &status, button(l, "check-now", "Check now", Kind::Secondary).on_press(|s: &mut Library| s.check_updates_now())),
        ],
    );

    col()
        .key("settings")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(
            col()
                .w_full()
                .max_w(620.0)
                .px(28.0)
                .pt(22.0)
                .pb(28.0)
                .gap(22.0)
                .child(text("Settings").font(ty::HEADING).color(l.text))
                .child(setup)
                .child(shortcuts)
                .child(startup)
                .child(data)
                .child(updates)
                .child(spacer().h(0.0)),
        )
        .scroll(rune::ScrollSpec::default())
        .fill(Color::TRANSPARENT)
}
