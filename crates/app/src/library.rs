//! The library window: browse by tag, search, sort, edit, copy, and see usage stats.

use cue_core::{AddOutcome, AppCount, ListQuery, NewPrompt, Prompt, SortBy, Stats, TagCount, UseKind, Version, now_millis};
use rune::{AppHandle, Color, Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, spacer, text, text_input};

use crate::capture::{CaptureError, Captured};
use crate::quick::Quick;
use crate::settings::{Settings, settings_pane};
use crate::shared::{Db, Fill, Icons, TraySlot, flash_tray, local_offset_secs, lock};
use crate::style::{Kind, Look, button, card, empty_state, field, hairline, overline, segment, segmented, tag_chip, ty, vline};
use crate::welcome::{KEY_AX_GRANTED, RESET_COMMAND, Step, Welcome};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Prompts,
    Stats,
    Settings,
}

pub struct Library {
    pub db: Db,
    pub me: AppHandle<Library>,
    pub quick: AppHandle<Quick>,
    pub welcome: AppHandle<Welcome>,
    /// The welcome window has the keyboard, so the save shortcut reads its practice text.
    pub welcome_focused: Arc<AtomicBool>,
    pub tray: TraySlot,
    pub tab: Tab,
    pub search: TextEdit,
    pub tag: Option<String>,
    /// Only prompts saved from this app.
    pub app: Option<String>,
    pub sort: SortBy,
    pub prompts: Vec<Prompt>,
    pub tags: Vec<TagCount>,
    pub apps: Vec<AppCount>,
    pub icons: Icons,
    pub total: usize,
    /// Selected prompt, or None for a new draft when `drafting`.
    pub selected: Option<i64>,
    pub drafting: bool,
    pub title_edit: TextEdit,
    pub body_edit: TextEdit,
    pub tags_edit: TextEdit,
    pub stats: Option<Stats>,
    pub notice: Option<String>,
    pub needs_permission: bool,
    /// Accessibility was on before and isn't now, as happens after an update.
    pub permission_lost: bool,
    /// Running as Cue.app (so macOS can list it under Accessibility), not a bare binary.
    pub bundled: bool,
    /// A thread is waiting for Accessibility to be turned on.
    pub watching: Arc<AtomicBool>,
    pub settings: Settings,
    /// Answering the selected prompt's blanks before copying it.
    pub fill: Option<Fill>,
    /// Earlier wordings of the selected prompt, newest first.
    pub versions: Vec<Version>,
    pub history_open: bool,
}

impl Library {
    pub fn new(db: Db, me: AppHandle<Library>, quick: AppHandle<Quick>, welcome: AppHandle<Welcome>, welcome_focused: Arc<AtomicBool>, tray: TraySlot) -> Self {
        let settings = Settings::load(&lock(&db));
        let trusted = crate::capture::is_trusted(false);
        let granted_before = {
            let mut store = lock(&db);
            let before = store.setting(KEY_AX_GRANTED).ok().flatten().is_some();
            if trusted && !before && cfg!(target_os = "macos") {
                let _ = store.set_setting(KEY_AX_GRANTED, "1");
            }
            before
        };
        let mut l = Library {
            db,
            me,
            quick,
            welcome,
            welcome_focused,
            tray,
            tab: Tab::Prompts,
            search: TextEdit::new(""),
            tag: None,
            app: None,
            sort: SortBy::Created,
            prompts: Vec::new(),
            tags: Vec::new(),
            apps: Vec::new(),
            icons: Icons::default(),
            total: 0,
            selected: None,
            drafting: false,
            title_edit: TextEdit::new(""),
            body_edit: TextEdit::new(""),
            tags_edit: TextEdit::new(""),
            stats: None,
            notice: None,
            needs_permission: !trusted,
            permission_lost: cfg!(target_os = "macos") && !trusted && granted_before,
            bundled: crate::capture::running_from_bundle(),
            watching: Arc::new(AtomicBool::new(false)),
            settings,
            fill: None,
            versions: Vec::new(),
            history_open: false,
        };
        l.reload();
        l.select_first();
        l
    }

    /// Re-read the list, tags and stats from the store. Keeps the selection and any edits.
    pub fn reload(&mut self) {
        let store = lock(&self.db);
        let q = ListQuery { tag: self.tag.clone(), app: self.app.clone(), text: Some(self.search.text.clone()), sort: self.sort };
        self.prompts = store.list(&q).unwrap_or_default();
        self.tags = store.tags().unwrap_or_default();
        self.apps = store.apps().unwrap_or_default();
        self.icons.refresh(&store);
        self.total = store.all().map(|a| a.len()).unwrap_or(0);
        self.stats = store.stats(now_millis(), local_offset_secs()).ok();
        let stale_tag = self.tag.as_ref().is_some_and(|t| !self.tags.iter().any(|c| &c.tag == t));
        let stale_app = self.app.as_ref().is_some_and(|a| !self.apps.iter().any(|c| &c.name == a));
        if stale_tag || stale_app {
            drop(store);
            if stale_tag {
                self.tag = None;
            }
            if stale_app {
                self.app = None;
            }
            self.reload();
        }
    }

    fn select_first(&mut self) {
        match self.prompts.first().map(|p| p.id) {
            Some(id) => self.select(id),
            None => self.selected = None,
        }
    }

    pub fn select(&mut self, id: i64) {
        let Some(p) = self.prompts.iter().find(|p| p.id == id) else { return };
        self.selected = Some(id);
        self.drafting = false;
        self.title_edit = TextEdit::new(p.title.clone());
        self.body_edit = TextEdit::new(p.body.clone());
        self.tags_edit = TextEdit::new(p.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "));
        self.fill = None;
        self.history_open = false;
        self.versions = lock(&self.db).versions(id).unwrap_or_default();
    }

    /// Show every prompt and select the one saved last, after the welcome adds some.
    pub fn select_newest(&mut self) {
        self.tab = Tab::Prompts;
        self.tag = None;
        self.app = None;
        self.search = TextEdit::new("");
        self.reload();
        if let Some(id) = self.prompts.iter().max_by_key(|p| (p.created_at, p.id)).map(|p| p.id) {
            self.select(id);
        }
    }

    /// Add every example prompt (the empty library's button).
    fn add_examples(&mut self) {
        let all: Vec<usize> = (0..crate::welcome::STARTERS.len()).collect();
        let n = crate::welcome::add_starters(&mut lock(&self.db), &all);
        self.notice = Some(match n {
            1 => "Added 1 example prompt. Edit or delete it any time.".into(),
            n => format!("Added {n} example prompts. Edit or delete them any time."),
        });
        self.select_newest();
        self.quick.update(|q, _| q.reload());
    }

    /// Open the welcome window at `step`; `access_only` shows just the permission step.
    pub fn show_welcome(&self, step: Step, access_only: bool) {
        self.welcome.update(move |w, _| w.show(step, access_only));
    }

    fn selected_prompt(&self) -> Option<&Prompt> {
        self.selected.and_then(|id| self.prompts.iter().find(|p| p.id == id))
    }

    fn start_draft(&mut self) {
        self.selected = None;
        self.fill = None;
        self.history_open = false;
        self.versions.clear();
        self.drafting = true;
        self.title_edit = TextEdit::new("");
        self.body_edit = TextEdit::new("");
        self.body_edit.focused = true;
        self.tags_edit = TextEdit::new(self.tag.as_ref().map(|t| format!("#{t}")).unwrap_or_default());
    }

    fn edits_differ(&self) -> bool {
        match self.selected_prompt() {
            Some(p) => {
                let tags = cue_core::normalize_tags(self.tags_edit.text.split([' ', ',']));
                p.title != self.title_edit.text.trim() || p.body != self.body_edit.text.trim() || p.tags != tags
            }
            None => self.drafting && !self.body_edit.text.trim().is_empty(),
        }
    }

    fn save(&mut self) {
        let tags: Vec<String> = self.tags_edit.text.split([' ', ',']).map(str::to_owned).collect();
        let now = now_millis();
        let result = {
            let mut store = lock(&self.db);
            match self.selected {
                Some(id) => store
                    .update(id, &self.title_edit.text, &self.body_edit.text, now)
                    .and_then(|_| store.set_tags(id, &tags))
                    .map(|_| id),
                None => store
                    .add(NewPrompt { body: self.body_edit.text.clone(), title: Some(self.title_edit.text.clone()), tags, source_app: None, source_bundle: None }, now)
                    .map(AddOutcome::id),
            }
        };
        match result {
            Ok(id) => {
                self.notice = Some("Saved.".into());
                self.reload();
                self.select(id);
                self.quick.update(|q, _| q.reload());
            }
            Err(err) => self.notice = Some(format!("Couldn't save: {err}.")),
        }
    }

    /// Copy the selected prompt. One with blanks asks for them first.
    fn copy_selected(&mut self, tx: &mut Tx) {
        let Some(p) = self.selected_prompt() else { return };
        if let Some(fill) = Fill::start(p) {
            self.history_open = false;
            self.fill = Some(fill);
            return;
        }
        let (id, body) = (p.id, p.body.clone());
        self.copy_text(id, body, tx);
    }

    fn copy_filled(&mut self, tx: &mut Tx) {
        let Some(fill) = self.fill.take() else { return };
        self.copy_text(fill.id, fill.text(), tx);
    }

    fn copy_text(&mut self, id: i64, body: String, tx: &mut Tx) {
        tx.copy(body);
        let _ = lock(&self.db).record_use(id, UseKind::Copy, now_millis());
        self.notice = Some("Copied to the clipboard.".into());
        self.reload();
        self.quick.update(|q, _| q.reload());
    }

    /// Put an earlier wording back. What's there now becomes an earlier version itself.
    fn restore(&mut self, version_id: i64) {
        let Some(id) = self.selected else { return };
        if let Err(err) = lock(&self.db).restore_version(id, version_id, now_millis()) {
            self.notice = Some(format!("Couldn't restore that version: {err}."));
            return;
        }
        self.notice = Some("Restored the earlier version. The wording it replaced is in History.".into());
        self.reload();
        self.select(id);
        self.quick.update(|q, _| q.reload());
    }

    fn toggle_pin(&mut self) {
        let Some(p) = self.selected_prompt() else { return };
        let (id, pinned) = (p.id, !p.pinned);
        let _ = lock(&self.db).set_pinned(id, pinned);
        self.reload();
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.selected else { return };
        let idx = self.prompts.iter().position(|p| p.id == id).unwrap_or(0);
        if let Err(err) = lock(&self.db).delete(id) {
            self.notice = Some(format!("Couldn't delete: {err}."));
            return;
        }
        self.notice = Some("Deleted.".into());
        self.reload();
        match self.prompts.get(idx.min(self.prompts.len().saturating_sub(1))).map(|p| p.id) {
            Some(next) => self.select(next),
            None => self.selected = None,
        }
        self.quick.update(|q, _| q.reload());
    }

    /// Result of a double-Shift capture, delivered from the capture thread.
    pub fn after_capture(&mut self, result: Result<Captured, CaptureError>) {
        match result {
            Ok(c) => {
                let from = c.source_app.clone();
                let now = now_millis();
                let outcome = {
                    let mut store = lock(&self.db);
                    if let (Some(bundle), Some(icon)) = (&c.source_bundle, &c.icon) {
                        let _ = store.save_app_icon(bundle, icon, now);
                    }
                    store.add(NewPrompt { body: c.text, source_app: c.source_app, source_bundle: c.source_bundle, ..Default::default() }, now)
                };
                match outcome {
                    Ok(AddOutcome::Added(id)) => {
                        flash_tray(&self.tray, "Saved");
                        self.notice = Some("Saved your selection.".into());
                        self.reload();
                        self.select(id);
                        self.tell_welcome(id, from, false);
                    }
                    Ok(AddOutcome::Duplicate(id)) => {
                        flash_tray(&self.tray, "Already saved");
                        self.notice = Some("That text was already saved.".into());
                        self.select(id);
                        self.tell_welcome(id, from, true);
                    }
                    Err(err) => {
                        flash_tray(&self.tray, "Not saved");
                        self.notice = Some(format!("Couldn't save: {err}."));
                    }
                }
                if self.needs_permission {
                    self.needs_permission = false;
                    self.permission_lost = false;
                    self.refresh_tray();
                }
                self.quick.update(|q, _| q.reload());
            }
            Err(CaptureError::NothingSelected) => {
                flash_tray(&self.tray, "Nothing selected");
                if self.welcome.is_visible() {
                    self.welcome.update(|w, _| w.on_capture_failed(false));
                }
            }
            Err(CaptureError::NeedsPermission) => {
                flash_tray(&self.tray, "Needs access");
                self.needs_permission = true;
                self.notice = None;
                self.watch_permission();
                self.refresh_tray();
                // While the welcome is open it explains this itself; don't cover it.
                if self.welcome.is_visible() {
                    self.welcome.update(|w, _| w.on_capture_failed(true));
                } else {
                    self.me.open();
                }
            }
        }
    }

    /// Let the welcome window know a capture landed, for its Save step.
    fn tell_welcome(&self, id: i64, from: Option<String>, again: bool) {
        if !self.welcome.is_visible() {
            return;
        }
        let title = self.prompts.iter().find(|p| p.id == id).map(|p| p.title.clone()).or_else(|| lock(&self.db).get(id).ok().map(|p| p.title)).unwrap_or_default();
        self.welcome.update(move |w, _| w.on_captured(title, from, again));
    }

    /// At launch: if Accessibility is off, show the setup banner, let macOS ask once, and
    /// wait for the switch to be turned on. On a first run the welcome window asks instead, at
    /// its Permission step, so macOS's dialog doesn't land before the user knows what Cue is.
    pub fn start_setup(&mut self, first_run: bool) {
        if !cfg!(target_os = "macos") || !self.needs_permission || first_run {
            return;
        }
        // Shows macOS's own "Cue would like to control this computer" dialog the first time.
        crate::capture::is_trusted(true);
        self.watch_permission();
    }

    /// Checks every second until Accessibility is on, then clears the banner. No restart needed.
    pub fn watch_permission(&self) {
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let (me, watching) = (self.me.clone(), self.watching.clone());
        std::thread::spawn(move || {
            // Give up after an hour; any capture attempt starts a new watch.
            for _ in 0..3600 {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if crate::capture::is_trusted(false) {
                    me.update(|l, _| {
                        l.needs_permission = false;
                        l.permission_lost = false;
                        l.notice = Some("Cue can read your selection now. Select text in any app and tap Shift twice.".into());
                        if let Err(err) = lock(&l.db).set_setting(KEY_AX_GRANTED, "1") {
                            eprintln!("cue: couldn't note the permission: {err}");
                        }
                        l.refresh_tray();
                        l.welcome.update(|w, _| w.on_trusted());
                    });
                    break;
                }
            }
            watching.store(false, Ordering::SeqCst);
        });
    }

    fn show_all(&mut self) {
        self.tab = Tab::Prompts;
        self.tag = None;
        self.app = None;
        self.reload();
        self.select_first();
    }
}

/// Double-Shift (and the ⌃⌥S backup shortcut): read the selection off the main thread.
pub fn on_capture(s: &mut Library, _tx: &mut Tx) {
    // In the welcome window, save from its practice box: Cue can't read its own fields
    // through Accessibility.
    if s.welcome_focused.load(Ordering::SeqCst) {
        s.welcome.update(|w, _| w.capture_here());
        return;
    }
    let me = s.me.clone();
    std::thread::spawn(move || {
        let result = crate::capture::capture_selection();
        me.update(move |l, _| l.after_capture(result));
    });
}

// ---------------------------------------------------------------- views

fn nav_item(l: &Look, key: String, label: String, count: usize, on: bool, lead: Option<El>) -> El {
    let mut item = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .radius(7.0)
        .center_y()
        .fill(if on { l.muted } else { Color::TRANSPARENT });
    if !on {
        item = item.hover_fill(l.hover);
    }
    if let Some(lead) = lead {
        item = item.child(lead);
    }
    item.child(text(label).font(if on { ty::STRONG } else { ty::BODY }).color(if on { l.text } else { l.text_muted }).max_lines(1).grow(1.0).min_w(0.0))
        .child(text(count.to_string()).font(ty::SMALL).color(l.text_faint))
}

/// A tag's leading mark in the sidebar: a small hash in a rounded square.
fn hash_mark(l: &Look) -> El {
    row().size(18.0, 18.0).radius(5.0).center().fill(l.muted).child(text("#").font(ty::SMALL).color(l.text_muted))
}

fn sidebar(s: &Library, l: &Look) -> El {
    let mut c = col().key("sidebar").w(216.0).h_full().px(12.0).pt(14.0).pb(12.0).gap(1.0);
    c = c.child(
        segmented(
            l,
            [
                segment(l, "tab-prompts", "Prompts", s.tab == Tab::Prompts).on_press(|s: &mut Library| s.tab = Tab::Prompts),
                segment(l, "tab-stats", "Stats", s.tab == Tab::Stats).on_press(|s: &mut Library| {
                    s.tab = Tab::Stats;
                    s.reload();
                }),
                segment(l, "tab-settings", "Settings", s.tab == Tab::Settings).on_press(|s: &mut Library| {
                    s.tab = Tab::Settings;
                    s.refresh_login();
                }),
            ],
        )
        .mb(14.0),
    );
    let all_mark = row().size(18.0, 18.0).radius(5.0).center().fill(l.accent).child(text("✦").font(ty::SMALL).color(l.on_accent));
    c = c.child(
        nav_item(l, "tag-all".into(), "All prompts".into(), s.total, s.tag.is_none() && s.app.is_none() && s.tab == Tab::Prompts, Some(all_mark))
            .on_press(|s: &mut Library| s.show_all()),
    );
    if !s.tags.is_empty() {
        c = c.child(overline(l, "Tags").pt(18.0).pb(6.0).px(8.0));
    }
    for tc in &s.tags {
        let tag = tc.tag.clone();
        let on = s.tab == Tab::Prompts && s.tag.as_deref() == Some(tag.as_str());
        c = c.child(nav_item(l, format!("tag-{tag}"), tag.clone(), tc.count as usize, on, Some(hash_mark(l))).on_press(move |s: &mut Library| {
            s.tab = Tab::Prompts;
            s.tag = Some(tag.clone());
            s.app = None;
            s.reload();
            s.select_first();
        }));
    }
    if !s.apps.is_empty() {
        c = c.child(overline(l, "Saved from").pt(18.0).pb(6.0).px(8.0));
    }
    for ac in &s.apps {
        let name = ac.name.clone();
        let on = s.tab == Tab::Prompts && s.app.as_deref() == Some(name.as_str());
        let badge = s.icons.badge(Some(&ac.name), ac.bundle.as_deref(), 18.0, l.dark);
        c = c.child(nav_item(l, format!("app-{name}"), name.clone(), ac.count as usize, on, Some(badge)).on_press(move |s: &mut Library| {
            s.tab = Tab::Prompts;
            s.app = Some(name.clone());
            s.tag = None;
            s.reload();
            s.select_first();
        }));
    }
    c.scroll(ScrollSpec::default()).fill(l.sidebar)
}

fn list_row(l: &Look, icons: &Icons, prompt: &Prompt, on: bool) -> El {
    let id = prompt.id;
    let snippet = prompt.preview();
    let mut title_row = row().gap(6.0).center_y().child(text(prompt.title.clone()).font(ty::STRONG).color(l.text).max_lines(1).grow(1.0).min_w(0.0));
    if prompt.pinned {
        title_row = title_row.child(text("Pinned").font(ty::SMALL).color(l.accent));
    }
    let mut text_col = col().grow(1.0).min_w(0.0).gap(4.0).child(title_row);
    if !snippet.is_empty() {
        text_col = text_col.child(text(snippet).font(ty::MUTED).color(l.text_muted).max_lines(2));
    }
    let mut meta = row().gap(4.0).center_y().pt(2.0);
    for t in prompt.tags.iter().take(3) {
        meta = meta.child(tag_chip(l, t));
    }
    meta = meta.child(spacer()).child(text(uses_short(prompt.use_count)).font(ty::SMALL).color(l.text_faint));
    text_col = text_col.child(meta);
    let mut item = row()
        .key(format!("prompt-{id}"))
        .role("button")
        .label(prompt.title.clone())
        .px(12.0)
        .py(11.0)
        .gap(12.0)
        .radius(10.0)
        .fill(if on { l.muted } else { Color::TRANSPARENT })
        .on_press(move |s: &mut Library| s.select(id));
    if on {
        item = item.border(1.0, l.border);
    } else {
        item = item.hover_fill(l.hover);
    }
    item.child(col().pt(1.0).child(icons.badge(prompt.source_app.as_deref(), prompt.source_bundle.as_deref(), 24.0, l.dark))).child(text_col)
}

fn uses_short(n: u32) -> String {
    match n {
        0 => "Unused".into(),
        1 => "1 use".into(),
        n => format!("{n} uses"),
    }
}

fn list_pane(s: &Library, l: &Look) -> El {
    let search = text_input(&s.search, ty::BODY)
        .key("search")
        .label("Search prompts")
        .single_line()
        .grow(1.0)
        .color(l.text)
        .placeholder("Search prompts", l.text_faint)
        .on_edit(|s: &mut Library| &mut s.search)
        .on_input_change(|s: &mut Library, _| {
            s.reload();
            s.select_first();
        });
    let search_box = row()
        .grow(1.0)
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(l.input)
        .border(1.0, l.border)
        .child(text("⌕").font(TextStyle::new(15.0, 500.0).lh(18.0)).color(l.text_faint))
        .child(search);
    let sorts = segmented(
        l,
        SortBy::ALL.into_iter().map(|sort| {
            segment(l, format!("sort-{sort:?}"), sort_label(sort), s.sort == sort).on_press(move |s: &mut Library| {
                s.sort = sort;
                s.reload();
            })
        }),
    );
    let heading = match (&s.tag, &s.app) {
        (Some(t), _) => format!("#{t}"),
        (None, Some(a)) => a.clone(),
        _ => "All prompts".into(),
    };
    let top = col()
        .gap(10.0)
        .px(14.0)
        .pt(14.0)
        .pb(10.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(text(heading).font(TextStyle::new(15.0, 650.0).lh(20.0)).color(l.text).max_lines(1).grow(1.0).min_w(0.0))
                .child(text(format!("{}", s.prompts.len())).font(ty::SMALL).color(l.text_faint))
                .child(button(l, "new", "New", Kind::Secondary).on_press(|s: &mut Library| s.start_draft())),
        )
        .child(row().gap(8.0).child(search_box))
        .child(sorts);
    let mut list = col().key("list").px(8.0).pb(8.0).gap(2.0);
    if s.prompts.is_empty() {
        list = list.child(if s.total == 0 {
            let how = if s.settings.double_shift { "Select text in any app and tap Shift twice to save it here." } else { "Select text in any app and press your save shortcut to save it here." };
            empty_state(l, "list-empty", "✦", "No prompts yet", how, s.settings.double_shift.then_some(&["⇧", "⇧"][..])).child(
                col()
                    .gap(8.0)
                    .pt(10.0)
                    .center()
                    .child(button(l, "add-examples", "Add example prompts", Kind::Secondary).on_press(|s: &mut Library| s.add_examples()))
                    .child(
                        text("Show me around")
                            .key("show-welcome")
                            .role("button")
                            .label("Show me around")
                            .font(ty::SMALL)
                            .color(l.accent)
                            .on_press(|s: &mut Library| s.show_welcome(Step::Hello, false)),
                    ),
            )
        } else {
            empty_state(l, "list-empty", "⌕", "Nothing matches", "Try another word, or clear the search.", None)
        });
    }
    for prompt in &s.prompts {
        list = list.child(list_row(l, &s.icons, prompt, s.selected == Some(prompt.id)));
    }
    col().key("list-pane").w(360.0).h_full().child(top).child(list.scroll(ScrollSpec::default()).shrink().min_h(0.0))
}

fn sort_label(sort: SortBy) -> &'static str {
    match sort {
        SortBy::Created => "Newest",
        SortBy::LastUsed => "Recent",
        SortBy::MostUsed => "Most used",
        SortBy::Title => "A–Z",
    }
}

fn editor(s: &Library, l: &Look) -> El {
    if s.selected.is_none() && !s.drafting {
        return col()
            .grow(1.0)
            .h_full()
            .center()
            .child(empty_state(l, "editor-empty", "✎", "Nothing selected", "Pick a prompt on the left, or press New to write one.", None));
    }
    let title = text_input(&s.title_edit, ty::HEADING)
        .key("edit-title")
        .label("Title")
        .single_line()
        .w_full()
        .color(l.text)
        .placeholder("Untitled prompt", l.text_faint)
        .on_edit(|s: &mut Library| &mut s.title_edit);
    let body = text_input(&s.body_edit, ty::EDITOR)
        .key("edit-body")
        .label("Prompt")
        .w_full()
        .min_h(180.0)
        .color(l.text)
        .placeholder("Write or paste a prompt", l.text_faint)
        .on_edit(|s: &mut Library| &mut s.body_edit);
    let tags = text_input(&s.tags_edit, ty::BODY)
        .key("edit-tags")
        .label("Tags")
        .single_line()
        .w_full()
        .color(l.text)
        .placeholder("#review #rust", l.text_faint)
        .on_edit(|s: &mut Library| &mut s.tags_edit);

    // Where it came from and how it's used, under the title.
    let mut meta = row().gap(8.0).center_y();
    if let Some(prompt) = s.selected_prompt() {
        if let Some(app) = &prompt.source_app {
            meta = meta
                .child(s.icons.badge(Some(app), prompt.source_bundle.as_deref(), 16.0, l.dark))
                .child(text(app.clone()).font(ty::SMALL).color(l.text_muted))
                .child(text("·").font(ty::SMALL).color(l.text_faint));
        }
        let mut info = vec![prompt.uses_label()];
        if let Some(t) = prompt.last_used_at {
            info.push(format!("last {}", ago(now_millis() - t)));
        }
        info.push(format!("saved {}", ago(now_millis() - prompt.created_at)));
        meta = meta.child(text(info.join(" · ")).font(ty::SMALL).color(l.text_muted).max_lines(1).grow(1.0).min_w(0.0));
    } else {
        meta = meta.child(text("New prompt").font(ty::SMALL).color(l.text_muted));
    }

    let dirty = s.edits_differ();
    let mut actions = row().gap(6.0).center_y();
    if let Some(prompt) = s.selected_prompt() {
        actions = actions
            .child(button(l, "copy", "Copy", Kind::Primary).on_press(|s: &mut Library, tx: &mut Tx| s.copy_selected(tx)))
            .child(button(l, "pin", if prompt.pinned { "Unpin" } else { "Pin" }, Kind::Secondary).on_press(|s: &mut Library| s.toggle_pin()));
        if !s.versions.is_empty() {
            let label = if s.history_open { "Hide history".to_string() } else { format!("History ({})", s.versions.len()) };
            actions = actions.child(button(l, "history", label, Kind::Secondary).on_press(|s: &mut Library| {
                s.history_open = !s.history_open;
                s.fill = None;
            }));
        }
    }
    actions = actions.child(spacer());
    if dirty {
        actions = actions.child(button(l, "save", if s.drafting { "Save prompt" } else { "Save changes" }, Kind::Primary).on_press(|s: &mut Library| s.save()));
    }
    if s.selected.is_some() {
        actions = actions.child(button(l, "delete", "Delete", Kind::Danger).on_press(|s: &mut Library| s.delete_selected()));
    }

    col()
        .key("editor")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(24.0)
        .pt(18.0)
        .pb(16.0)
        .gap(12.0)
        .child(col().gap(6.0).child(title).child(meta))
        .child(actions)
        .child(hairline(l))
        .child(if let Some(fill) = &s.fill {
            fill_card(l, fill)
        } else if s.history_open {
            history(s, l)
        } else {
            field(l, body).grow(1.0).min_h(0.0).items_start()
        })
        .child(col().gap(6.0).child(overline(l, "Tags")).child(field(l, tags)))
}

/// Keys in a blank's field: Enter moves on and copies after the last, Tab moves, Esc cancels.
fn fill_key(s: &mut Library, i: usize, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(fill) = s.fill.as_mut() else { return false };
    let n = fill.edits.len();
    match ev.key {
        Key::Enter if i + 1 < n && !ev.mods.cmd => fill.focus(i + 1),
        Key::Enter => s.copy_filled(tx),
        Key::Tab if ev.mods.shift => fill.focus((i + n - 1) % n),
        Key::Tab => fill.focus((i + 1) % n),
        Key::Escape => s.fill = None,
        _ => return false,
    }
    true
}

/// The selected prompt's blanks, asked for before it's copied.
fn fill_card(l: &Look, fill: &Fill) -> El {
    let mut c = card(l).key("fill").w_full().padding(16.0).gap(12.0).child(
        col()
            .w_full()
            .gap(2.0)
            .child(text("Fill in the blanks").font(ty::STRONG).color(l.text))
            .child(text("Cue puts your answers into the prompt before copying it. Leave one empty to keep it as written.").font(ty::MUTED).color(l.text_muted).w_full().max_lines(3)),
    );
    for (i, (name, edit)) in fill.names.iter().zip(&fill.edits).enumerate() {
        let input = text_input(edit, ty::BODY)
            .key(format!("blank-{i}"))
            .label(name.clone())
            .single_line()
            .w_full()
            .color(l.text)
            .placeholder(format!("Type {name}"), l.text_faint)
            .on_edit(move |s: &mut Library| &mut s.fill.as_mut().expect("fill is open").edits[i])
            .on_input_key(move |s: &mut Library, ev: &KeyEvent, tx: &mut Tx| fill_key(s, i, ev, tx));
        c = c.child(
            row()
                .gap(12.0)
                .center_y()
                .child(text(name.clone()).font(ty::STRONG).color(if edit.focused { l.text } else { l.text_muted }).w(120.0).max_lines(1))
                .child(field(l, input).grow(1.0)),
        );
    }
    c.child(col().w_full().padding(12.0).radius(8.0).fill(l.muted).child(text(fill.text()).font(ty::MUTED).color(l.text_muted).max_lines(6).w_full()))
        .child(
            row()
                .gap(6.0)
                .child(spacer())
                .child(button(l, "fill-cancel", "Cancel", Kind::Secondary).on_press(|s: &mut Library| s.fill = None))
                .child(button(l, "fill-copy", "Copy filled", Kind::Primary).on_press(|s: &mut Library, tx: &mut Tx| s.copy_filled(tx))),
        )
}

/// Earlier wordings of the selected prompt, newest first, each with Restore.
fn history(s: &Library, l: &Look) -> El {
    let mut list = col().key("history-list").w_full().gap(8.0);
    let now = now_millis();
    for v in &s.versions {
        let id = v.id;
        list = list.child(
            card(l)
                .key(format!("version-{id}"))
                .w_full()
                .padding(14.0)
                .gap(6.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(format!("Saved {}", ago(now - v.saved_at))).font(ty::SMALL).color(l.text_muted))
                        .child(spacer())
                        .child(button(l, format!("restore-{id}"), "Restore", Kind::Secondary).on_press(move |s: &mut Library| s.restore(id))),
                )
                .child(text(v.body.clone()).font(ty::BODY).color(l.text).max_lines(6).w_full()),
        );
    }
    col()
        .key("history")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(text("Earlier versions, newest first. Restoring one keeps what's there now as a version too.").font(ty::MUTED).color(l.text_muted).w_full().max_lines(3))
        .child(list.scroll(ScrollSpec::default()).grow(1.0).min_h(0.0))
}

fn stat_card(l: &Look, key: &str, value: String, label: &str) -> El {
    card(l)
        .key(key.to_string())
        .grow(1.0)
        .padding(16.0)
        .gap(2.0)
        .child(text(label.to_string()).font(ty::SMALL).color(l.text_muted))
        .child(text(value).font(ty::FIGURE).color(l.text))
}

fn stats_pane(s: &Library, l: &Look) -> El {
    let Some(st) = &s.stats else {
        return col().grow(1.0).center().child(empty_state(l, "stats-empty", "▁▃▅", "No stats yet", "Copy or paste a prompt and its uses show up here.", None));
    };
    let cards = row()
        .gap(12.0)
        .child(stat_card(l, "stat-prompts", st.prompts.to_string(), "Prompts saved"))
        .child(stat_card(l, "stat-uses", st.total_uses.to_string(), "Times used"))
        .child(stat_card(l, "stat-week", st.uses_last_7_days.to_string(), "Uses this week"))
        .child(stat_card(l, "stat-unused", st.never_used.to_string(), "Never used"));

    // 14-day bar chart. Today's bar is full strength, earlier days lighter.
    let max = st.daily.iter().map(|d| d.uses).max().unwrap_or(0).max(1) as f32;
    let last = st.daily.len().saturating_sub(1);
    let mut bars = row().key("daily").h(132.0).gap(8.0);
    for (i, d) in st.daily.iter().enumerate() {
        let h = (d.uses as f32 / max * 118.0).max(3.0);
        let fill = if d.uses == 0 { l.muted } else if i == last { l.accent } else { l.accent.alpha(0.55) };
        bars = bars.child(
            col()
                .key(format!("day-{i}"))
                .grow(1.0)
                .h_full()
                .gap(4.0)
                .label(format!("{} uses", d.uses))
                .child(spacer())
                .child(el().w_full().h(h).radius(4.0).fill(fill)),
        );
    }
    let chart = card(l)
        .gap(12.0)
        .padding(16.0)
        .child(
            row()
                .center_y()
                .child(text("Uses per day").font(ty::STRONG).color(l.text))
                .child(spacer())
                .child(text("Last 14 days").font(ty::SMALL).color(l.text_muted)),
        )
        .child(bars)
        .child(row().child(text("2 weeks ago").font(ty::SMALL).color(l.text_faint)).child(spacer()).child(text("Today").font(ty::SMALL).color(l.text_faint)));

    let mut top = card(l).child(row().px(16.0).h(44.0).center_y().child(text("Most used").font(ty::STRONG).color(l.text)));
    if st.top.is_empty() {
        top = top.child(hairline(l)).child(text("Copy or paste a prompt and it shows up here.").font(ty::MUTED).color(l.text_muted).padding(16.0));
    }
    for (rank, (id, title, uses)) in st.top.iter().enumerate() {
        let id = *id;
        top = top.child(hairline(l)).child(
            row()
                .key(format!("top-{id}"))
                .role("button")
                .label(title.clone())
                .h(42.0)
                .px(16.0)
                .gap(12.0)
                .center_y()
                .hover_fill(l.hover)
                .on_press(move |s: &mut Library| {
                    s.tab = Tab::Prompts;
                    s.tag = None;
                    s.app = None;
                    s.reload();
                    s.select(id);
                })
                .child(text(format!("{}", rank + 1)).font(ty::SMALL).color(l.text_faint).w(14.0))
                .child(text(title.clone()).font(ty::BODY).color(l.text).max_lines(1).grow(1.0).min_w(0.0))
                .child(row().h(20.0).px(8.0).radius(10.0).center().fill(l.muted).child(text(uses_short(*uses)).font(ty::SMALL).color(l.text_muted))),
        );
    }

    col()
        .key("stats")
        .grow(1.0)
        .h_full()
        .padding(24.0)
        .gap(16.0)
        .child(text("Stats").font(TextStyle::new(15.0, 650.0).lh(20.0)).color(l.text))
        .child(cards)
        .child(chart)
        .child(top.clip_rounded(12.0))
        .scroll(ScrollSpec::default())
}

fn ago(ms: i64) -> String {
    let mins = ms / 60_000;
    match mins {
        i64::MIN..=0 => "just now".into(),
        1..=59 => format!("{mins} min ago"),
        60..=1439 => format!("{} h ago", mins / 60),
        _ if mins / 1440 == 1 => "yesterday".into(),
        _ => format!("{} days ago", mins / 1440),
    }
}

/// Setup steps for Accessibility, shown until Cue notices the switch is on.
fn permission_banner(s: &Library, l: &Look) -> El {
    let (headline, steps): (&str, &[&str]) = if s.bundled && s.permission_lost {
        (
            "Turn Cue's permission back on",
            &[
                "macOS treats each update as a new app, so the old permission stopped working.",
                "In Accessibility, select Cue and press −, then press + and choose Cue again.",
                "Come back here. Cue notices as soon as it's on.",
            ],
        )
    } else if s.bundled {
        (
            "Let Cue read your selection",
            &[
                "Open Accessibility settings and turn on Cue.",
                "If Cue isn't listed, press + and choose Cue in Applications.",
                "Come back here. Cue notices as soon as it's on.",
            ],
        )
    } else {
        (
            "Cue is running from the terminal",
            &[
                "macOS lists your terminal app under Accessibility instead of Cue.",
                "Run make install to get Cue.app, then open it from Applications.",
                "Or turn on your terminal app in Accessibility for now.",
            ],
        )
    };
    let mut steps_col = col().gap(4.0).grow(1.0).min_w(0.0).child(text(headline).font(ty::STRONG).color(l.text));
    for (i, line) in steps.iter().enumerate() {
        steps_col = steps_col.child(
            row()
                .gap(8.0)
                .center_y()
                .child(row().size(16.0, 16.0).radius(8.0).center().fill(l.muted).child(text(format!("{}", i + 1)).font(TextStyle::new(10.0, 650.0).lh(12.0)).color(l.text_muted)))
                .child(text(*line).font(ty::MUTED).color(l.text_muted)),
        );
    }
    let watching = s.watching.load(Ordering::SeqCst);
    let mut side = col().gap(6.0).items_end().child(button(l, "permission-open", "Open Accessibility settings", Kind::Primary).on_press(|s: &mut Library| {
        crate::capture::open_accessibility_settings();
        s.watch_permission();
    }));
    let mut more = row().gap(10.0).center_y();
    if s.permission_lost {
        more = more.child(
            text("Copy reset command")
                .key("permission-reset")
                .role("button")
                .label("Copy reset command")
                .font(ty::SMALL)
                .color(l.accent)
                .on_press(|s: &mut Library, tx: &mut Tx| {
                    tx.copy(RESET_COMMAND.to_string());
                    s.notice = Some("Copied. If turning Cue off and on doesn't work, paste it in Terminal and open Cue again.".into());
                }),
        );
    }
    more = more.child(
        text("Show me how")
            .key("permission-guide")
            .role("button")
            .label("Show me how")
            .font(ty::SMALL)
            .color(l.accent)
            .on_press(|s: &mut Library| s.show_welcome(Step::Access, true)),
    );
    if watching {
        more = more.child(text("Waiting for access…").font(ty::SMALL).color(l.text_muted));
    }
    side = side.child(more);
    row()
        .key("permission-banner")
        .mx(12.0)
        .mt(12.0)
        .px(16.0)
        .py(14.0)
        .gap(16.0)
        .radius(12.0)
        .center_y()
        .fill(l.warn_fill)
        .border(1.0, l.warn_border)
        .child(row().size(28.0, 28.0).radius(8.0).center().fill(l.warn_border).child(text("!").font(ty::STRONG).color(l.text)))
        .child(steps_col)
        .child(side)
}

/// A newer Cue is out: how to get it, or skip this version.
fn update_banner(s: &Library, l: &Look, r: &crate::update::Release) -> El {
    use crate::update::{BREW_UPGRADE, CURRENT, open_in_browser};
    let detail = if s.settings.homebrew {
        format!("You have {CURRENT}. Update in Terminal with {BREW_UPGRADE}")
    } else {
        format!("You have {CURRENT}. Download the new version from GitHub and move it to Applications.")
    };
    let url = r.url.clone();
    let main = if s.settings.homebrew {
        button(l, "update-copy", "Copy command", Kind::Primary).on_press(|s: &mut Library, tx: &mut Tx| {
            tx.copy(BREW_UPGRADE.to_string());
            s.notice = Some("Copied. Paste it in Terminal to update Cue.".into());
        })
    } else {
        let url = url.clone();
        button(l, "update-download", "Download", Kind::Primary).on_press(move |s: &mut Library| {
            if !open_in_browser(&url) {
                s.notice = Some("Couldn't open your browser.".into());
            }
        })
    };
    row()
        .key("update-banner")
        .mx(12.0)
        .mt(12.0)
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .radius(12.0)
        .center_y()
        .fill(l.accent.alpha(0.10))
        .border(1.0, l.accent.alpha(0.35))
        .child(row().size(28.0, 28.0).radius(8.0).center().fill(l.accent).child(text("↑").font(ty::STRONG).color(l.on_accent)))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text(format!("Cue {} is out", r.version)).font(ty::STRONG).color(l.text))
                .child(text(detail).font(ty::MUTED).color(l.text_muted).w_full().max_lines(2)),
        )
        .child(button(l, "update-notes", "What's new", Kind::Secondary).on_press(move |s: &mut Library| {
            if !open_in_browser(&url) {
                s.notice = Some("Couldn't open your browser.".into());
            }
        }))
        .child(main)
        .child(button(l, "update-skip", "Skip", Kind::Secondary).on_press(|s: &mut Library| s.skip_update()))
}

/// Height of the band the macOS window buttons sit in.
const TITLEBAR_H: f32 = 28.0;

pub fn view(s: &Library, cx: &mut Cx<Library>) -> El {
    let l = Look::new(cx.system_dark());
    let main = match s.tab {
        Tab::Prompts => row().grow(1.0).min_w(0.0).h_full().child(list_pane(s, &l)).child(vline(&l)).child(editor(s, &l)),
        Tab::Stats => row().grow(1.0).min_w(0.0).h_full().child(stats_pane(s, &l)),
        Tab::Settings => row().grow(1.0).min_w(0.0).h_full().child(settings_pane(s, &l)),
    };
    let mut root = col().w_full().h_full().fill(l.bg);
    // On macOS the content runs under a see-through title bar, so the window buttons sit over
    // the top-left corner. Keep a draggable band there so nothing hides under them.
    if cx.titlebar_inset() > 0.0 {
        let mut band = row().key("titlebar").w_full().h(TITLEBAR_H).window_drag();
        if !s.needs_permission && s.settings.update.is_none() {
            band = band.child(row().w(216.0).h_full().fill(l.sidebar)).child(vline(&l));
        }
        root = root.child(band);
    }
    if s.needs_permission {
        root = root.child(permission_banner(s, &l));
    } else if let Some(r) = &s.settings.update {
        root = root.child(update_banner(s, &l, r));
    }
    root = root.child(row().grow(1.0).min_h(0.0).w_full().child(sidebar(s, &l)).child(vline(&l)).child(main));
    if let Some(n) = &s.notice {
        root = root.child(hairline(&l)).child(
            row()
                .key("notice")
                .w_full()
                .h(32.0)
                .px(16.0)
                .gap(8.0)
                .center_y()
                .fill(l.sidebar)
                .child(row().size(16.0, 16.0).radius(8.0).center().fill(l.accent).child(text("✓").font(TextStyle::new(10.0, 700.0).lh(12.0)).color(l.on_accent)))
                .child(text(n.clone()).font(ty::SMALL).color(l.text_muted))
                .child(spacer())
                .child(
                    row()
                        .key("notice-close")
                        .role("button")
                        .label("Dismiss")
                        .size(20.0, 20.0)
                        .radius(5.0)
                        .center()
                        .hover_fill(l.hover)
                        .on_press(|s: &mut Library| s.notice = None)
                        .child(text("✕").font(ty::SMALL).color(l.text_faint)),
                ),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn ago_reads_naturally() {
        assert_eq!(ago(10_000), "just now");
        assert_eq!(ago(5 * 60_000), "5 min ago");
        assert_eq!(ago(3 * 3_600_000), "3 h ago");
        assert_eq!(ago(30 * 3_600_000), "yesterday");
        assert_eq!(ago(5 * 86_400_000), "5 days ago");
    }
}
