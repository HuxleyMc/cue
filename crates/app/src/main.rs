//! Cue: save prompts from anywhere and find them again fast.
//!
//! - Double-tap Shift (or ⌃⌥S) saves the selected text in the front app.
//! - ⌃⌥Space opens the quick-find popup.
//! - The library window lists, tags, sorts, edits and counts uses.
//! - The welcome window walks a new user through the shortcuts and the permission.
//!
//! Headless (debug builds): `cue --window library --scene demo --snap library.png`,
//! `cue --window quick --scene typed --snap quick.png`, `cue --window welcome --scene save --snap w.png`.
//! `--list-scenes` lists the rest.

mod capture;
mod demo;
mod library;
mod quick;
mod settings;
mod shared;
mod style;
mod update;
mod welcome;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use rune::{AnyWindowSpec, App, AppSpec, Tray, TrayEvent, TraySpec, WindowOptions, WindowSpec};

use library::{Library, Tab};
use quick::Quick;
use shared::TraySlot;
use welcome::{SaveNote, Step, Welcome};

/// Swap in sample data for screenshots and tests.
fn demo_library(s: &mut Library) {
    s.db = shared::demo_db();
    s.needs_permission = false;
    s.reload();
    if let Some(id) = s.prompts.first().map(|p| p.id) {
        s.select(id);
    }
}

fn demo_quick(s: &mut Quick) {
    s.db = shared::demo_db();
    s.reload();
}

const LIBRARY_SCENES: &[(&str, fn(&mut Library))] = &[
    ("demo", demo_library),
    ("settings", |s| {
        demo_library(s);
        s.tab = Tab::Settings;
        s.settings.login = rune::LoginItemStatus::Disabled;
    }),
    ("history", |s| {
        demo_library(s);
        if let Some(id) = s.prompts.iter().find(|p| p.body.starts_with("Review this diff")).map(|p| p.id) {
            s.select(id);
        }
        s.history_open = true;
    }),
    ("fill", |s| {
        demo_library(s);
        s.search = rune::TextEdit::new("rewrite");
        s.reload();
        if let Some(p) = s.prompts.first().cloned() {
            s.select(p.id);
            s.fill = shared::Fill::start(&p);
            if let Some(f) = s.fill.as_mut() {
                f.edits[0] = rune::TextEdit::new("Kotlin");
                f.focus(1);
            }
        }
    }),
    ("stats", |s| {
        demo_library(s);
        s.tab = Tab::Stats;
    }),
    ("tag", |s| {
        demo_library(s);
        s.tag = Some("review".into());
        s.reload();
        if let Some(id) = s.prompts.first().map(|p| p.id) {
            s.select(id);
        }
    }),
    ("empty", |s| {
        s.db = Arc::new(Mutex::new(cue_core::Store::open_in_memory().unwrap()));
        s.needs_permission = false;
        s.reload();
        s.selected = None;
    }),
    ("settings-off", |s| {
        demo_library(s);
        s.tab = Tab::Settings;
        s.needs_permission = true;
        s.bundled = true;
        s.settings.login = rune::LoginItemStatus::Disabled;
    }),
    ("permission", |s| {
        demo_library(s);
        s.needs_permission = true;
        s.bundled = true;
    }),
    ("permission-lost", |s| {
        demo_library(s);
        s.needs_permission = true;
        s.permission_lost = true;
        s.bundled = true;
    }),
    ("terminal", |s| {
        demo_library(s);
        s.needs_permission = true;
        s.bundled = false;
    }),
    ("update", |s| {
        demo_library(s);
        s.settings.update = Some(update::Release { version: "0.2.0".into(), url: format!("{}/tag/v0.2.0", update::RELEASES_URL) });
        s.settings.homebrew = true;
    }),
    ("app", |s| {
        demo_library(s);
        s.app = Some("Android Studio".into());
        s.reload();
        if let Some(id) = s.prompts.first().map(|p| p.id) {
            s.select(id);
        }
    }),
];

/// A new user's welcome, as if on a Mac without Accessibility yet.
fn fresh_welcome(s: &mut Welcome) {
    s.db = Arc::new(Mutex::new(cue_core::Store::open_in_memory().unwrap()));
    s.refresh();
    s.trusted = false;
    s.mac = true;
    s.lost = false;
    s.bundled = true;
}

const WELCOME_SCENES: &[(&str, fn(&mut Welcome))] = &[
    ("hello", fresh_welcome),
    ("access", |s| {
        fresh_welcome(s);
        s.step = Step::Access;
    }),
    ("access-ok", |s| {
        fresh_welcome(s);
        s.trusted = true;
        s.step = Step::Access;
    }),
    ("access-lost", |s| {
        fresh_welcome(s);
        s.lost = true;
        s.step = Step::Access;
    }),
    ("access-only", |s| {
        fresh_welcome(s);
        s.lost = true;
        s.access_only = true;
        s.step = Step::Access;
    }),
    ("access-terminal", |s| {
        fresh_welcome(s);
        s.bundled = false;
        s.step = Step::Access;
    }),
    ("save", |s| {
        fresh_welcome(s);
        s.trusted = true;
        s.step = Step::Save;
    }),
    ("save-done", |s| {
        fresh_welcome(s);
        s.trusted = true;
        s.step = Step::Save;
        s.practice.focused = false;
        s.note = Some(SaveNote::Saved { title: "Explain {{topic}} like I'm new to it".into(), from: Some("Safari".into()), again: false });
        s.added = Some(3);
    }),
    ("save-hint", |s| {
        fresh_welcome(s);
        s.step = Step::Save;
        s.note = Some(SaveNote::Hint("Select the text first: drag across it, or click in the box and press ⌘A.".into()));
    }),
    ("find", |s| {
        fresh_welcome(s);
        s.trusted = true;
        s.prompts = 4;
        s.step = Step::Find;
    }),
    ("find-done", |s| {
        fresh_welcome(s);
        s.trusted = true;
        s.prompts = 4;
        s.step = Step::Find;
        s.tryit = rune::TextEdit::new("Draft a reply to this email that says yes to Thursday. Keep it friendly, plain and under 120 words.");
        s.used = Some("Reply to this email".into());
    }),
];

const QUICK_SCENES: &[(&str, fn(&mut Quick))] = &[
    ("demo", demo_quick),
    ("typed", |s| {
        demo_quick(s);
        s.query = rune::TextEdit::new("review");
        s.query.focused = true;
        s.reload();
    }),
    ("fill", |s| {
        demo_quick(s);
        s.query = rune::TextEdit::new("rewrite");
        s.reload();
        let p = s.all[s.results[0]].clone();
        s.fill = shared::Fill::start(&p);
        if let Some(f) = s.fill.as_mut() {
            f.edits[0] = rune::TextEdit::new("Kotlin");
            f.focus(1);
        }
        s.query.focused = false;
    }),
    // More blanks than fit, to check that they scroll between the header and footer.
    ("fill-long", |s| {
        demo_quick(s);
        let mut p = s.all[0].clone();
        p.body = "Write a {{kind}} for {{audience}} in {{language}} about {{topic}}, around {{length}}, in a {{tone}} tone, ending with {{ending}}.".into();
        s.fill = shared::Fill::start(&p);
        s.query.focused = false;
    }),
];

fn is_headless() -> bool {
    std::env::args().any(|a| {
        matches!(a.as_str(), "--snap" | "--tree" | "--script" | "--list-scenes" | "--list-windows" | "--trace" | "--strip" | "--video" | "--html")
    })
}

fn main() {
    let db = shared::open_db();
    let tray: TraySlot = Arc::new(Mutex::new(None));
    let headless = is_headless();
    // A first launch opens the welcome instead of the library.
    let first_run = !headless && welcome::is_first_run(&shared::lock(&db));
    let welcome_focused = Arc::new(AtomicBool::new(false));

    rune::run_windows(move |_displays| {
        let mut library = App::new(AppSpec::<Library> {
            scenes: LIBRARY_SCENES,
            ..AppSpec::new("Cue", (980.0, 620.0), || unreachable!("built by init"), library::view)
        })
        .keep_running()
        .accessory();
        if first_run {
            library = library.windowless();
        }
        let quick = App::new(AppSpec::<Quick> {
            scenes: QUICK_SCENES,
            ..AppSpec::new("Find a prompt", (640.0, 400.0), || unreachable!("built by init"), quick::view)
        })
        .windowless();

        let welcome = App::new(AppSpec::<Welcome> {
            scenes: WELCOME_SCENES,
            ..AppSpec::new("Welcome to Cue", (680.0, 640.0), || unreachable!("built by init"), welcome::view)
        })
        .windowless();

        let (lib_h, quick_h, welcome_h) = (library.handle(), quick.handle(), welcome.handle());

        if !headless {
            let (lib_cb, quick_cb, welcome_cb) = (lib_h.clone(), quick_h.clone(), welcome_h.clone());
            let needs_setup = cfg!(target_os = "macos") && !capture::is_trusted(false);
            let spec = TraySpec::new("dev.cue.app", "Cue", shared::tray_icon())
                .tooltip("Cue")
                .menu(settings::tray_menu(&settings::Settings::load(&shared::lock(&db)), needs_setup));
            match Tray::new(spec, move |event| match event {
                TrayEvent::Menu(id) => match id.as_str() {
                    "find" => quick_cb.update(quick::open),
                    "library" => lib_cb.open(),
                    "setup" => welcome_cb.update(|w, _| w.show(Step::Access, true)),
                    "capture" => lib_cb.update(library::on_capture),
                    "update" => lib_cb.open(),
                    "quit" => lib_cb.quit(),
                    _ => {}
                },
                TrayEvent::Activate { .. } => quick_cb.update(quick::open),
                _ => {}
            }) {
                Ok(t) => *tray.lock().unwrap_or_else(|e| e.into_inner()) = Some(t),
                Err(err) => eprintln!("cue: no menu bar icon: {err}"),
            }
        }

        let library = library
            .init({
                let (db, me, quick, welcome, focused, tray) = (db.clone(), lib_h.clone(), quick_h.clone(), welcome_h.clone(), welcome_focused.clone(), tray.clone());
                move || {
                    let mut lib = Library::new(db, me, quick, welcome, focused, tray);
                    if !headless {
                        lib.start_setup(first_run);
                        lib.start_update_checks();
                    }
                    lib
                }
            });
        // Shortcuts come from Settings, so they're registered once Cue is running.
        if !headless {
            lib_h.update(|l, _| l.register_shortcuts());
        }

        let quick = quick
            .init({
                let (db, me, lib) = (db.clone(), quick_h.clone(), lib_h.clone());
                move || Quick::new(db, me, lib)
            })
            .on_focus(|_, focused, tx| {
                if !focused {
                    tx.close_window();
                }
            });

        let welcome = welcome
            .init({
                let (db, me, lib, quick, focused) = (db.clone(), welcome_h.clone(), lib_h.clone(), quick_h.clone(), welcome_focused.clone());
                move || Welcome::new(db, me, lib, quick, focused)
            })
            .on_focus(welcome::on_focus)
            .on_close(welcome::on_close);
        if first_run {
            welcome_h.update(|w, _| w.show(Step::Hello, false));
        }

        let quick_options = if cfg!(target_os = "macos") {
            WindowOptions::launcher_panel()
        } else {
            WindowOptions::default().visible(false).borderless(true).transparent(true).min_size((420.0, 200.0))
        };

        let welcome_options = WindowOptions::default().resizable(false).min_size((680.0, 640.0));
        let windows: Vec<AnyWindowSpec> = vec![
            WindowSpec::from_app("library", library).into(),
            WindowSpec::from_app("quick", quick).options(quick_options).into(),
            WindowSpec::from_app("welcome", welcome).options(welcome_options).into(),
        ];
        windows
    });
}
