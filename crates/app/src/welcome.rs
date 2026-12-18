//! The welcome window: what a new user sees the first time Cue opens.
//!
//! Four steps, each one short: the two shortcuts, the Accessibility permission (with a live
//! check, and different words when an update made macOS forget it), saving a first prompt
//! (practice text right in the window, or a few examples), and finding it again with quick find.
//! It opens by itself on a first launch with an empty library, and from Settings, the menu bar
//! and the permission banner any time after.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cue_core::{AddOutcome, NewPrompt, Store, now_millis};
use rune::{AppHandle, Color, Cx, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, spacer, text, text_input};

use crate::library::Library;
use crate::quick::Quick;
use crate::shared::{Db, lock};
use crate::style::{Kind, Look, button, card, hairline, switch, ty};

/// Set once the welcome has been finished or closed, to the version that showed it.
pub const KEY_ONBOARDED: &str = "onboarded";
/// Set once Cue has seen Accessibility turned on, so a later "off" means macOS forgot it.
pub const KEY_AX_GRANTED: &str = "ax_granted";
/// Clears Cue's Accessibility entry when a stale one won't switch back on.
pub const RESET_COMMAND: &str = "tccutil reset Accessibility io.github.huxleymc.cue";

const PRACTICE: &str = "Explain {{topic}} like I'm new to it: a short overview, the three ideas that matter most, and one mistake beginners make.";

/// Example prompts a new user can start with. One has a blank, so quick find shows off fill-in.
pub const STARTERS: &[(&str, &str, &[&str])] = &[
    (
        "Review this code",
        "Review this code like a careful senior engineer. Point out bugs, unclear names and missing tests, most important first. Keep it short.",
        &["code", "review"],
    ),
    (
        "Commit message",
        "Write a commit message for these changes. Imperative mood, a subject under 50 characters, and a body that explains why.",
        &["code", "git"],
    ),
    ("Tighten my writing", "Make this shorter and clearer without changing what it says. Keep my tone and show only the rewrite.", &["writing"]),
    (
        "Reply to this email",
        "Draft a reply to this email that {{goal}}. Keep it friendly, plain and under 120 words.",
        &["writing", "email"],
    ),
    (
        "Summarise this",
        "Summarise this in three bullets, then list any decisions or open questions with who owns them.",
        &["work"],
    ),
];

/// Add the starters at `picked` (indexes into [`STARTERS`]). Ones already saved are skipped.
/// Returns how many were new.
pub fn add_starters(store: &mut Store, picked: &[usize]) -> usize {
    let now = now_millis();
    let mut added = 0;
    for (n, &i) in picked.iter().enumerate() {
        let Some((title, body, tags)) = STARTERS.get(i) else { continue };
        let new = NewPrompt {
            body: (*body).to_string(),
            title: Some((*title).to_string()),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            source_app: None,
            source_bundle: None,
        };
        // A millisecond apart, so Newest lists them in the order shown here.
        if let Ok(AddOutcome::Added(_)) = store.add(new, now - n as i64) {
            added += 1;
        }
    }
    added
}

/// True when this launch should open the welcome: nobody has seen it and the library is empty.
pub fn is_first_run(store: &Store) -> bool {
    store.setting(KEY_ONBOARDED).ok().flatten().is_none() && store.all().map(|a| a.is_empty()).unwrap_or(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Hello,
    Access,
    Save,
    Find,
}

impl Step {
    const ALL: [Step; 4] = [Step::Hello, Step::Access, Step::Save, Step::Find];

    fn label(self) -> &'static str {
        match self {
            Step::Hello => "Welcome",
            Step::Access => "Permission",
            Step::Save => "Save",
            Step::Find => "Find",
        }
    }

    fn index(self) -> usize {
        Step::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn next(self) -> Option<Step> {
        Step::ALL.get(self.index() + 1).copied()
    }

    fn prev(self) -> Option<Step> {
        self.index().checked_sub(1).map(|i| Step::ALL[i])
    }
}

/// The keys as they're set now, drawn as keycaps.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    pub double_shift: bool,
    pub save: Vec<String>,
    pub find: Vec<String>,
}

impl Keys {
    pub fn load(store: &Store) -> Keys {
        let s = crate::settings::Settings::load(store);
        let caps = |sc: Option<&rune::Shortcut>| sc.map(|sc| sc.keycaps().iter().map(|k| k.to_string()).collect()).unwrap_or_default();
        Keys { double_shift: s.double_shift, save: caps(s.capture.shortcut()), find: caps(s.find.shortcut()) }
    }

    /// What saves a selection: ⇧ ⇧, or the save shortcut when double-tap Shift is off.
    fn save_caps(&self) -> Vec<String> {
        if self.double_shift || self.save.is_empty() { vec!["⇧".into(), "⇧".into()] } else { self.save.clone() }
    }

    fn save_words(&self) -> String {
        if self.double_shift || self.save.is_empty() { "tap Shift twice".into() } else { format!("press {}", chord(&self.save)) }
    }
}

/// A shortcut as words in a sentence: `⌃⌥Space` with Mac symbols, `Ctrl Alt Space` with named keys.
fn chord(caps: &[String]) -> String {
    let named = caps.iter().rev().skip(1).any(|c| c.chars().count() > 1);
    caps.join(if named { " " } else { "" })
}

/// What the last save attempt came to, for the Save step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveNote {
    Saved { title: String, from: Option<String>, again: bool },
    Hint(String),
}

pub struct Welcome {
    pub db: Db,
    pub me: AppHandle<Welcome>,
    pub library: AppHandle<Library>,
    pub quick: AppHandle<Quick>,
    /// Shared with the library, so the save shortcut knows to read this window's text.
    pub focused: Arc<AtomicBool>,
    pub step: Step,
    /// Opened for the permission alone (menu bar, banner): one step, then close.
    pub access_only: bool,
    pub trusted: bool,
    pub bundled: bool,
    /// Show the macOS permission steps. Always true on a Mac; screenshots set it elsewhere.
    pub mac: bool,
    /// Accessibility was on before and isn't now: an update made macOS forget it.
    pub lost: bool,
    pub practice: TextEdit,
    pub note: Option<SaveNote>,
    pub starters: Vec<bool>,
    pub added: Option<usize>,
    pub tryit: TextEdit,
    /// The title of a prompt used from quick find while this window was open.
    pub used: Option<String>,
    pub keys: Keys,
    pub prompts: usize,
}

impl Welcome {
    pub fn new(db: Db, me: AppHandle<Welcome>, library: AppHandle<Library>, quick: AppHandle<Quick>, focused: Arc<AtomicBool>) -> Welcome {
        let mut w = Welcome {
            db,
            me,
            library,
            quick,
            focused,
            step: Step::Hello,
            access_only: false,
            trusted: true,
            bundled: true,
            mac: cfg!(target_os = "macos"),
            lost: false,
            practice: TextEdit::new(PRACTICE),
            note: None,
            // Three on by default: enough to try quick find with, not so many it's clutter.
            starters: STARTERS.iter().enumerate().map(|(i, _)| i != 1 && i != 4).collect(),
            added: None,
            tryit: TextEdit::new(""),
            used: None,
            keys: Keys::default(),
            prompts: 0,
        };
        w.refresh();
        w
    }

    /// Re-read the keys, the prompt count and where Accessibility stands.
    pub fn refresh(&mut self) {
        let store = lock(&self.db);
        self.keys = Keys::load(&store);
        self.prompts = store.all().map(|a| a.len()).unwrap_or(0);
        let granted_before = store.setting(KEY_AX_GRANTED).ok().flatten().is_some();
        drop(store);
        self.trusted = crate::capture::is_trusted(false);
        self.bundled = crate::capture::running_from_bundle();
        self.lost = cfg!(target_os = "macos") && !self.trusted && granted_before;
    }

    /// Open the window at `step`. With `access_only`, only the permission step shows.
    pub fn show(&mut self, step: Step, access_only: bool) {
        self.refresh();
        self.access_only = access_only;
        self.go(if access_only { Step::Access } else { step });
        self.me.open();
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        match step {
            Step::Access if !self.trusted => self.library.update(|l, _| l.watch_permission()),
            Step::Save => {
                self.practice.focused = true;
                self.tryit.focused = false;
            }
            Step::Find => {
                self.practice.focused = false;
                self.tryit.focused = true;
            }
            _ => {}
        }
    }

    /// Accessibility just turned on.
    pub fn on_trusted(&mut self) {
        self.trusted = true;
        self.lost = false;
        if matches!(self.note, Some(SaveNote::Hint(_))) {
            self.note = None;
        }
    }

    /// Ask macOS to list Cue and open the Accessibility pane.
    fn open_settings(&mut self) {
        // The prompt flag adds Cue to the list (switched off), so there's no hunting with +.
        crate::capture::is_trusted(true);
        crate::capture::open_accessibility_settings();
        self.library.update(|l, _| l.watch_permission());
    }

    /// The save shortcut fired while this window had the keyboard: save what's selected in the
    /// step's text box. Rune's own fields aren't readable through Accessibility, so this is
    /// read straight from the field.
    pub fn capture_here(&mut self) {
        let edit = if self.step == Step::Find { &self.tryit } else { &self.practice };
        let (a, b) = (edit.anchor.min(edit.focus), edit.anchor.max(edit.focus));
        let picked = edit.text.get(a..b).unwrap_or("").trim().to_string();
        if picked.is_empty() {
            self.note = Some(SaveNote::Hint("Select the text first: drag across it, or click in the box and press ⌘A.".into()));
            return;
        }
        let outcome = lock(&self.db).add(NewPrompt::from_text(picked), now_millis());
        match outcome {
            Ok(o) => {
                let title = lock(&self.db).get(o.id()).map(|p| p.title).unwrap_or_default();
                self.note = Some(SaveNote::Saved { title, from: Some("this window".into()), again: matches!(o, AddOutcome::Duplicate(_)) });
                self.after_change();
            }
            Err(err) => self.note = Some(SaveNote::Hint(format!("Couldn't save: {err}."))),
        }
    }

    /// A capture from another app finished (sent by the library).
    pub fn on_captured(&mut self, title: String, from: Option<String>, again: bool) {
        self.note = Some(SaveNote::Saved { title, from, again });
        self.refresh();
    }

    /// A capture from another app didn't save anything.
    pub fn on_capture_failed(&mut self, needs_permission: bool) {
        self.note = Some(SaveNote::Hint(if needs_permission {
            "Cue needs Accessibility to read text in other apps. Go back to Permission to turn it on, or practise in the box above.".into()
        } else {
            "Nothing was selected. Select some text first, then try again.".into()
        }));
        if needs_permission {
            self.refresh();
        }
    }

    /// A prompt was pasted or copied from quick find.
    pub fn on_used(&mut self, title: String) {
        self.used = Some(title);
    }

    fn add_picked(&mut self) {
        let picked: Vec<usize> = self.starters.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i).collect();
        let n = add_starters(&mut lock(&self.db), &picked);
        self.added = Some(n);
        self.after_change();
    }

    fn after_change(&mut self) {
        self.refresh();
        self.library.update(|l, _| {
            l.reload();
            l.select_newest();
        });
        self.quick.update(|q, _| q.reload());
    }

    fn mark_done(&self) {
        if let Err(err) = lock(&self.db).set_setting(KEY_ONBOARDED, crate::update::CURRENT) {
            eprintln!("cue: couldn't note the welcome as seen: {err}");
        }
    }

    /// Finish: close, and show the library unless this was only the permission step.
    fn finish(&mut self, tx: &mut Tx) {
        tx.close_window();
    }
}

/// Closing the window by any route counts as done with the welcome.
pub fn on_close(s: &mut Welcome, _tx: &mut Tx) {
    s.focused.store(false, Ordering::SeqCst);
    s.mark_done();
    if !s.access_only {
        s.library.open();
    }
}

pub fn on_focus(s: &mut Welcome, focused: bool, _tx: &mut Tx) {
    s.focused.store(focused, Ordering::SeqCst);
    // Coming back from System Settings: check again straight away.
    if focused && !s.trusted && cfg!(target_os = "macos") {
        s.refresh();
    }
}

// ---------------------------------------------------------------- views

const TITLE: TextStyle = TextStyle::new(22.0, 700.0).lh(28.0);
const LEAD: TextStyle = TextStyle::new(13.5, 400.0).lh(20.0);

/// A keycap at reading size, for the shortcuts this window teaches.
fn big_key(l: &Look, key: &str) -> El {
    row()
        .h(30.0)
        .min_w(30.0)
        .px(8.0)
        .radius(7.0)
        .center()
        .fill(l.card)
        .border(1.0, l.border)
        .shadow(1.0, 1.5, l.shadow.alpha(if l.dark { 0.6 } else { 0.18 }))
        .child(text(key.to_string()).font(TextStyle::new(14.0, 600.0).lh(18.0)).color(l.text))
}

fn big_keys(l: &Look, keys: &[String]) -> El {
    let mut r = row().gap(5.0).center_y();
    for k in keys {
        r = r.child(big_key(l, k));
    }
    r
}

fn heading(l: &Look, title: &str, lead: &str) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(title.to_string()).font(TITLE).color(l.text))
        .child(text(lead.to_string()).font(LEAD).color(l.text_muted).w_full().max_lines(4))
}

/// A round mark with a tick, for steps that are done.
fn tick(l: &Look, size: f32) -> El {
    let green = rune::oklch(if l.dark { 0.7 } else { 0.6 }, 0.15, 150.0);
    row().size(size, size).radius(size / 2.0).center().fill(green).child(text("✓").font(TextStyle::new(size * 0.5, 700.0).lh(size * 0.6)).color(Color::WHITE))
}

/// A line of news under a step: a success with a tick, or a hint in amber.
fn status_line(l: &Look, key: &str, ok: bool, headline: &str, detail: &str) -> El {
    let lead = if ok {
        tick(l, 22.0)
    } else {
        row().size(22.0, 22.0).radius(11.0).center().fill(l.warn_border).child(text("!").font(ty::STRONG).color(l.text))
    };
    let mut words = col().grow(1.0).min_w(0.0).gap(1.0);
    if !headline.is_empty() {
        words = words.child(text(headline.to_string()).font(ty::STRONG).color(l.text).max_lines(2));
    }
    if !detail.is_empty() {
        words = words.child(text(detail.to_string()).font(ty::MUTED).color(l.text_muted).w_full().max_lines(3));
    }
    row()
        .key(key.to_string())
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(12.0)
        .radius(10.0)
        .center_y()
        .fill(if ok { l.muted } else { l.warn_fill })
        .border(1.0, if ok { l.border } else { l.warn_border })
        .child(lead)
        .child(words)
}

/// "1 Welcome — 2 Permission — 3 Save — 4 Find", with done steps ticked. Each one is pressable.
fn progress(s: &Welcome, l: &Look) -> El {
    let now = s.step.index();
    let mut r = row().key("progress").gap(6.0).center_y();
    for (i, step) in Step::ALL.into_iter().enumerate() {
        if i > 0 {
            r = r.child(el().w(18.0).h(1.0).fill(if i <= now { l.accent.alpha(0.6) } else { l.border }));
        }
        let mark = if i < now && (step != Step::Access || s.trusted) {
            tick(l, 18.0)
        } else {
            let on = i == now;
            row()
                .size(18.0, 18.0)
                .radius(9.0)
                .center()
                .fill(if on { l.accent } else { l.muted })
                .child(text(format!("{}", i + 1)).font(TextStyle::new(10.5, 700.0).lh(12.0)).color(if on { l.on_accent } else { l.text_muted }))
        };
        let on = i == now;
        r = r.child(
            row()
                .key(format!("progress-{}", step.label().to_lowercase()))
                .role("button")
                .label(step.label())
                .h(26.0)
                .px(6.0)
                .gap(6.0)
                .radius(7.0)
                .center_y()
                .hover_fill(l.hover)
                .on_press(move |s: &mut Welcome| s.go(step))
                .child(mark)
                .child(text(step.label()).font(if on { ty::STRONG } else { ty::BODY }).color(if on { l.text } else { l.text_muted })),
        );
    }
    r
}

fn hello(s: &Welcome, l: &Look) -> El {
    let logo = row()
        .size(56.0, 56.0)
        .radius(14.0)
        .center()
        .fill(l.accent)
        .shadow(2.0, 8.0, l.accent.alpha(0.35))
        .child(text("✦").font(TextStyle::new(26.0, 600.0).lh(30.0)).color(l.on_accent));
    let find_caps = if s.keys.find.is_empty() { vec!["Menu bar".to_string()] } else { s.keys.find.clone() };
    let find_detail = if s.keys.find.is_empty() {
        "Open quick find from the menu bar icon, type a few letters and press Return to paste."
    } else {
        "Search your prompts from any app. Press Return and Cue pastes the one you pick."
    };
    let save_detail = format!("Select text in any app, then {}. Cue keeps it, with the app it came from.", s.keys.save_words());
    let shortcut = |key: &str, caps: Vec<String>, name: &str, detail: &str| {
        card(l)
            .key(key.to_string())
            .grow(1.0)
            .min_w(0.0)
            .padding(18.0)
            .gap(10.0)
            .child(big_keys(l, &caps))
            .child(col().gap(3.0).child(text(name.to_string()).font(ty::STRONG).color(l.text)).child(text(detail.to_string()).font(ty::MUTED).color(l.text_muted).w_full().max_lines(4)))
    };
    col()
        .key("step-hello")
        .w_full()
        .gap(18.0)
        .child(logo)
        .child(heading(l, "Welcome to Cue", "Keep the prompts you reuse one keystroke away. Two shortcuts are all there is to learn."))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(shortcut("hello-save", s.keys.save_caps(), "Save a prompt", &save_detail))
                .child(shortcut("hello-find", find_caps, "Find it again", find_detail)),
        )
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(crate::style::keycap(l, "✦"))
                .child(text("Cue lives in the menu bar, with no Dock icon. Your prompts stay on this Mac.").font(ty::MUTED).color(l.text_muted).grow(1.0).min_w(0.0).max_lines(2)),
        )
}

fn numbered(l: &Look, lines: &[&str]) -> El {
    let mut c = card(l).key("access-steps").w_full().padding(16.0).gap(10.0);
    for (i, line) in lines.iter().enumerate() {
        c = c.child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    row()
                        .size(20.0, 20.0)
                        .radius(10.0)
                        .center()
                        .fill(l.muted)
                        .child(text(format!("{}", i + 1)).font(TextStyle::new(11.0, 700.0).lh(13.0)).color(l.text_muted)),
                )
                .child(text(line.to_string()).font(ty::BODY).color(l.text).grow(1.0).min_w(0.0).max_lines(3)),
        );
    }
    c
}

fn access(s: &Welcome, l: &Look) -> El {
    let mut c = col().key("step-access").w_full().gap(16.0);
    if s.trusted {
        let (headline, detail) = if s.mac {
            ("Cue can read your selection", "Accessibility is on. Saving and pasting work in every app.")
        } else {
            ("Nothing to allow on this computer", "Cue reads the selected text without asking here.")
        };
        return c
            .child(heading(l, "Permission", "Cue needs macOS's Accessibility permission to read the text you select and to paste a prompt for you."))
            .child(status_line(l, "access-ok", true, headline, detail));
    }
    let (title, lead, lines): (&str, &str, &[&str]) = if !s.bundled {
        (
            "Cue is running from the terminal",
            "macOS gives the permission to the app that started Cue, so it lists your terminal instead.",
            &[
                "Run make install to build Cue.app, then open it from Applications.",
                "Or turn on your terminal app under Accessibility for now.",
                "Come back here. Cue notices as soon as it's on.",
            ],
        )
    } else if s.lost {
        (
            "Turn Cue's permission back on",
            "macOS treats each new version of Cue as a new app, so the old permission stopped working after the update. Cue may still look switched on.",
            &[
                "Press Open Accessibility settings.",
                "Select Cue in the list and press − to remove it.",
                "Press +, choose Cue in Applications, and make sure its switch is on.",
            ],
        )
    } else {
        (
            "Let Cue read your selection",
            "macOS asks you to allow this once. Cue only reads text when you save it, and pastes only the prompt you pick. It doesn't record or send anything you type.",
            &[
                "Press Open Accessibility settings.",
                "Turn on the switch next to Cue. If Cue isn't listed, press + and choose it in Applications.",
                "Come back here. Cue notices within a second, no restart needed.",
            ],
        )
    };
    let waiting = row()
        .gap(8.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(rune::oklch(0.75, 0.15, 75.0)))
        .child(text("Waiting for access…").font(ty::SMALL).color(l.text_muted));
    let mut actions = row().gap(8.0).center_y().child(button(l, "access-open", "Open Accessibility settings", Kind::Primary).on_press(|s: &mut Welcome| s.open_settings()));
    if s.lost {
        actions = actions.child(button(l, "access-reset", "Copy reset command", Kind::Secondary).on_press(|s: &mut Welcome, tx: &mut Tx| {
            tx.copy(RESET_COMMAND.to_string());
            s.note = None;
        }));
    }
    actions = actions.child(spacer()).child(waiting);
    c = c.child(heading(l, title, lead)).child(numbered(l, lines)).child(actions);
    if s.lost {
        c = c.child(
            text(format!("Still not working? Copy the reset command, paste it in Terminal, then open Cue again: {RESET_COMMAND}"))
                .font(ty::SMALL)
                .color(l.text_faint)
                .w_full()
                .max_lines(3),
        );
    }
    c
}

fn save(s: &Welcome, l: &Look) -> El {
    let keys = s.keys.save_caps();
    let input = text_input(&s.practice, ty::EDITOR)
        .key("practice")
        .label("Practice prompt")
        .w_full()
        .min_h(64.0)
        .color(l.text)
        .placeholder("Type or paste any text to practise with", l.text_faint)
        .on_edit(|s: &mut Welcome| &mut s.practice);
    let mut c = col()
        .key("step-save")
        .w_full()
        .gap(14.0)
        .child(heading(l, "Save your first prompt", &format!("Select the text below, then {}. It works the same in any app: your browser, Notes, Slack or an editor.", s.keys.save_words())))
        .child(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .radius(10.0)
                .fill(l.input)
                .border(1.0, if s.practice.focused { l.accent.alpha(0.6) } else { l.border })
                .child(input.grow(1.0)),
        );
    c = c.child(match &s.note {
        Some(SaveNote::Saved { title, from, again }) => {
            let head = if *again { format!("Already saved: {title}") } else { format!("Saved: {title}") };
            let from = from.as_deref().map(|f| format!("From {f}. ")).unwrap_or_default();
            status_line(l, "save-done", true, &head, &format!("{from}Now try it in another app, or go on to find it."))
        }
        Some(SaveNote::Hint(h)) => status_line(l, "save-hint", false, "", h),
        None => row()
            .key("save-tip")
            .gap(8.0)
            .center_y()
            .child(text("Select it, then").font(ty::MUTED).color(l.text_muted))
            .child(big_keys(l, &keys))
            .child(text("· Tip: click in the box and press ⌘A to select it all.").font(ty::MUTED).color(l.text_faint).grow(1.0).min_w(0.0).max_lines(2)),
    });
    if !s.trusted && s.mac && !matches!(s.note, Some(SaveNote::Hint(_))) {
        c = c.child(text("Saving here works without the permission. Saving from other apps needs Accessibility, which you can turn on any time from Settings.").font(ty::SMALL).color(l.text_faint).w_full().max_lines(2));
    }

    // Examples, for anyone who'd rather start with something.
    let mut list = card(l).key("starters").w_full();
    for (i, (title, body, _)) in STARTERS.iter().enumerate() {
        if i > 0 {
            list = list.child(row().w_full().px(14.0).child(hairline(l)));
        }
        let on = s.starters.get(i).copied().unwrap_or(false);
        list = list.child(
            row()
                .key(format!("starter-{i}"))
                .w_full()
                .px(14.0)
                .py(8.0)
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(text(title.to_string()).font(ty::STRONG).color(l.text).max_lines(1))
                        .child(text(body.to_string()).font(ty::SMALL).color(l.text_muted).max_lines(1)),
                )
                .child(switch(l, format!("starter-switch-{i}"), title, on).on_press(move |s: &mut Welcome| {
                    if let Some(v) = s.starters.get_mut(i) {
                        *v = !*v;
                    }
                })),
        );
    }
    let count = s.starters.iter().filter(|on| **on).count();
    let add = match s.added {
        Some(n) => {
            let words = match n {
                0 => "You already had these.".to_string(),
                1 => "Added 1 example.".to_string(),
                n => format!("Added {n} examples."),
            };
            row().gap(8.0).center_y().child(tick(l, 18.0)).child(text(words).font(ty::SMALL).color(l.text_muted))
        }
        None if count == 0 => text("Turn on the ones you'd like.").font(ty::SMALL).color(l.text_faint),
        None => button(l, "starters-add", if count == 1 { "Add 1 example".to_string() } else { format!("Add {count} examples") }, Kind::Secondary).on_press(|s: &mut Welcome| s.add_picked()),
    };
    c.child(
        row()
            .w_full()
            .pt(8.0)
            .center_y()
            .child(col().grow(1.0).min_w(0.0).gap(1.0).child(text("Or start with a few examples").font(ty::STRONG).color(l.text)).child(text("You can edit or delete them later.").font(ty::SMALL).color(l.text_muted)))
            .child(add),
    )
    .child(list)
}

fn find(s: &Welcome, l: &Look) -> El {
    let has_keys = !s.keys.find.is_empty();
    let lead = if has_keys {
        format!(
            "Press {} from any app, type a few letters, and press Return. Cue pastes the prompt where you were typing. ⌘Return copies it instead.",
            chord(&s.keys.find)
        )
    } else {
        "Open quick find from the menu bar icon, type a few letters, and press Return. Cue pastes the prompt where you were typing.".to_string()
    };
    let input = text_input(&s.tryit, ty::EDITOR)
        .key("tryit")
        .label("Try pasting here")
        .w_full()
        .min_h(64.0)
        .color(l.text)
        .placeholder("Click here, then open quick find. The prompt you pick lands here.", l.text_faint)
        .on_edit(|s: &mut Welcome| &mut s.tryit);
    let mut try_row = row().w_full().gap(10.0).center_y();
    if has_keys {
        try_row = try_row.child(big_keys(l, &s.keys.find));
    }
    try_row = try_row
        .child(text("or").font(ty::MUTED).color(l.text_faint))
        .child(button(l, "find-open", "Open quick find", Kind::Secondary).on_press(|s: &mut Welcome| s.quick.update(crate::quick::open)))
        .child(spacer());
    let mut c = col()
        .key("step-find")
        .w_full()
        .gap(14.0)
        .child(heading(l, "Find it again from anywhere", &lead))
        .child(try_row)
        .child(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .radius(10.0)
                .fill(l.input)
                .border(1.0, if s.tryit.focused { l.accent.alpha(0.6) } else { l.border })
                .child(input.grow(1.0)),
        );
    if let Some(title) = &s.used {
        c = c.child(status_line(l, "find-done", true, &format!("Used: {title}"), "That's the whole loop. Cue counts each use, so your favourites rise to the top."));
    } else if s.prompts == 0 {
        c = c.child(status_line(l, "find-empty", false, "", "There's nothing to find yet. Go back a step to save a prompt or add a few examples."));
    }
    c.child(
        card(l)
            .key("find-blanks")
            .w_full()
            .padding(14.0)
            .gap(4.0)
            .child(text("Prompts with blanks").font(ty::STRONG).color(l.text))
            .child(
                text("Write {{name}} anywhere in a prompt, like {{topic}} in the one you saved. Quick find asks for each blank before it pastes.")
                    .font(ty::MUTED)
                    .color(l.text_muted)
                    .w_full()
                    .max_lines(3),
            ),
    )
}

fn footer(s: &Welcome, l: &Look) -> El {
    let mut r = row().key("welcome-footer").w_full().h(56.0).px(20.0).gap(8.0).center_y().fill(l.sidebar);
    if s.access_only {
        let (label, kind) = if s.trusted { ("Done", Kind::Primary) } else { ("Not now", Kind::Secondary) };
        return r.child(spacer()).child(button(l, "welcome-done", label, kind).on_press(|s: &mut Welcome, tx: &mut Tx| s.finish(tx)));
    }
    r = match s.step.prev() {
        Some(prev) => r.child(button(l, "welcome-back", "Back", Kind::Secondary).on_press(move |s: &mut Welcome| s.go(prev))),
        None => r.child(button(l, "welcome-skip", "Skip setup", Kind::Secondary).on_press(|s: &mut Welcome, tx: &mut Tx| s.finish(tx))),
    };
    r = r.child(spacer()).child(text(format!("{} of {}", s.step.index() + 1, Step::ALL.len())).font(ty::SMALL).color(l.text_faint)).child(el().w(8.0));
    match s.step.next() {
        Some(next) => {
            let (label, kind) = if s.step == Step::Access && !s.trusted { ("Set up later", Kind::Secondary) } else { ("Continue", Kind::Primary) };
            r.child(button(l, "welcome-next", label, kind).on_press(move |s: &mut Welcome| s.go(next)))
        }
        None => r.child(button(l, "welcome-finish", "Open my library", Kind::Primary).on_press(|s: &mut Welcome, tx: &mut Tx| s.finish(tx))),
    }
}

/// Height of the band the macOS window buttons sit in.
const TITLEBAR_H: f32 = 28.0;

pub fn view(s: &Welcome, cx: &mut Cx<Welcome>) -> El {
    let l = Look::new(cx.system_dark());
    let mut root = col().w_full().h_full().fill(l.bg);
    // The progress row sits in the title bar band, clear of the macOS window buttons.
    let inset = if cx.titlebar_inset() > 0.0 { TITLEBAR_H } else { 0.0 };
    let mut top = row().key("titlebar").w_full().h(inset + 44.0).pt(inset).center().window_drag();
    if !s.access_only {
        top = top.child(progress(s, &l));
    }
    root = root.child(top);
    let body = match s.step {
        Step::Hello => hello(s, &l),
        Step::Access => access(s, &l),
        Step::Save => save(s, &l),
        Step::Find => find(s, &l),
    };
    root.child(
        col()
            .key("welcome-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(col().w_full().px(40.0).pt(22.0).pb(24.0).child(body))
            .scroll(ScrollSpec::default()),
    )
    .child(hairline(&l))
    .child(footer(s, &l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starters_add_once() {
        let mut store = Store::open_in_memory().unwrap();
        assert!(is_first_run(&store));
        assert_eq!(add_starters(&mut store, &[0, 2, 3]), 3);
        assert_eq!(add_starters(&mut store, &[0, 1]), 1, "the one already saved is skipped");
        let all = store.all().unwrap();
        assert_eq!(all.len(), 4);
        assert!(all.iter().any(|p| p.title == "Reply to this email" && p.tags.contains(&"email".to_string())));
        assert!(!is_first_run(&store), "a library with prompts isn't a first run");
    }

    #[test]
    fn seen_welcome_is_not_a_first_run() {
        let mut store = Store::open_in_memory().unwrap();
        store.set_setting(KEY_ONBOARDED, "0.1.0").unwrap();
        assert!(!is_first_run(&store));
    }

    #[test]
    fn one_starter_teaches_blanks() {
        assert!(STARTERS.iter().any(|(_, body, _)| !cue_core::blanks(body).is_empty()));
        assert_eq!(cue_core::blanks(PRACTICE), vec!["topic".to_string()]);
    }

    #[test]
    fn steps_walk_in_order() {
        assert_eq!(Step::Hello.prev(), None);
        assert_eq!(Step::Hello.next(), Some(Step::Access));
        assert_eq!(Step::Find.next(), None);
        assert_eq!(Step::Find.prev(), Some(Step::Save));
    }
}
