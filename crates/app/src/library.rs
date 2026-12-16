//! The library window: browse by tag, search, sort, edit, copy, and see usage stats.

use cue_core::{AddOutcome, AppCount, ListQuery, NewPrompt, Prompt, SortBy, Stats, TagCount, UseKind, now_millis};
use rune::tok::{self, type_};
use rune::{AppHandle, Color, Cx, El, ScrollSpec, TextEdit, Tx, col, el, row, spacer, text, text_input};

use crate::capture::{CaptureError, Captured};
use crate::quick::Quick;
use crate::shared::{Db, Icons, TraySlot, flash_tray, local_offset_secs, lock};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Prompts,
    Stats,
}

pub struct Library {
    pub db: Db,
    pub me: AppHandle<Library>,
    pub quick: AppHandle<Quick>,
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
    /// Running as Cue.app (so macOS can list it under Accessibility), not a bare binary.
    pub bundled: bool,
    /// A thread is waiting for Accessibility to be turned on.
    pub watching: Arc<AtomicBool>,
}

impl Library {
    pub fn new(db: Db, me: AppHandle<Library>, quick: AppHandle<Quick>, tray: TraySlot) -> Self {
        let mut l = Library {
            db,
            me,
            quick,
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
            needs_permission: !crate::capture::is_trusted(false),
            bundled: crate::capture::running_from_bundle(),
            watching: Arc::new(AtomicBool::new(false)),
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
    }

    fn selected_prompt(&self) -> Option<&Prompt> {
        self.selected.and_then(|id| self.prompts.iter().find(|p| p.id == id))
    }

    fn start_draft(&mut self) {
        self.selected = None;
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

    fn copy_selected(&mut self, tx: &mut Tx) {
        let Some(p) = self.selected_prompt() else { return };
        let (id, body) = (p.id, p.body.clone());
        tx.copy(body);
        let _ = lock(&self.db).record_use(id, UseKind::Copy, now_millis());
        self.notice = Some("Copied to the clipboard.".into());
        self.reload();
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
                    }
                    Ok(AddOutcome::Duplicate(id)) => {
                        flash_tray(&self.tray, "Already saved");
                        self.notice = Some("That text was already saved.".into());
                        self.select(id);
                    }
                    Err(err) => {
                        flash_tray(&self.tray, "Not saved");
                        self.notice = Some(format!("Couldn't save: {err}."));
                    }
                }
                self.needs_permission = false;
                self.quick.update(|q, _| q.reload());
            }
            Err(CaptureError::NothingSelected) => flash_tray(&self.tray, "Nothing selected"),
            Err(CaptureError::NeedsPermission) => {
                flash_tray(&self.tray, "Needs access");
                self.needs_permission = true;
                self.notice = None;
                self.watch_permission();
                self.me.open();
            }
        }
    }

    /// First launch: if Accessibility is off, show the setup banner, let macOS ask once, and
    /// wait for the switch to be turned on.
    pub fn start_setup(&mut self) {
        if !cfg!(target_os = "macos") || !self.needs_permission {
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
                        l.notice = Some("Cue can read your selection now. Select text in any app and tap Shift twice.".into());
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
    let me = s.me.clone();
    std::thread::spawn(move || {
        let result = crate::capture::capture_selection();
        me.update(move |l, _| l.after_capture(result));
    });
}

// ---------------------------------------------------------------- views

struct Palette {
    t: tok::Theme,
    accent: Color,
    dark: bool,
}

impl Palette {
    /// Background for text fields and cards.
    fn surface(&self) -> Color {
        if self.dark { Color::WHITE.alpha(0.06) } else { Color::BLACK.alpha(0.045) }
    }
    /// Background for buttons that aren't selected.
    fn control(&self) -> Color {
        if self.dark { Color::WHITE.alpha(0.1) } else { Color::BLACK.alpha(0.07) }
    }
}

fn chip(p: &Palette, key: impl Into<String>, label: impl Into<String>, on: bool) -> El {
    let label = label.into();
    row()
        .key(key.into())
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(26.0)
        .px(10.0)
        .radius(6.0)
        .center_y()
        .fill(if on { p.accent.alpha(0.9) } else { p.control() })
        .child(text(label).font(type_::LABEL).color(if on { Color::WHITE } else { p.t.text }))
}

fn sidebar_item(p: &Palette, key: String, label: String, count: usize, on: bool) -> El {
    sidebar_item_with(p, key, label, count, on, None)
}

fn sidebar_item_with(p: &Palette, key: String, label: String, count: usize, on: bool, lead: Option<El>) -> El {
    let mut item = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .fill(if on { p.accent.alpha(0.9) } else { Color::TRANSPARENT });
    if let Some(lead) = lead {
        item = item.child(lead);
    }
    item.child(text(label).font(type_::BODY).color(if on { Color::WHITE } else { p.t.text }).max_lines(1))
        .child(spacer())
        .child(text(count.to_string()).font(type_::LABEL).color(if on { Color::WHITE.alpha(0.8) } else { p.t.text_secondary }))
}

fn sidebar(s: &Library, p: &Palette) -> El {
    let mut col_ = col().key("sidebar").w(200.0).h_full().padding(10.0).gap(2.0);
    col_ = col_.child(
        row()
            .gap(6.0)
            .pb(10.0)
            .child(chip(p, "tab-prompts", "Prompts", s.tab == Tab::Prompts).on_press(|s: &mut Library| s.tab = Tab::Prompts))
            .child(chip(p, "tab-stats", "Stats", s.tab == Tab::Stats).on_press(|s: &mut Library| {
                s.tab = Tab::Stats;
                s.reload();
            })),
    );
    col_ = col_.child(
        sidebar_item(p, "tag-all".into(), "All prompts".into(), s.total, s.tag.is_none() && s.app.is_none() && s.tab == Tab::Prompts)
            .on_press(|s: &mut Library| s.show_all()),
    );
    if !s.tags.is_empty() {
        col_ = col_.child(text("Tags").font(type_::LABEL).color(p.t.text_secondary).pt(12.0).pb(4.0).px(10.0));
    }
    for tc in &s.tags {
        let tag = tc.tag.clone();
        let on = s.tab == Tab::Prompts && s.tag.as_deref() == Some(tag.as_str());
        col_ = col_.child(sidebar_item(p, format!("tag-{tag}"), format!("#{tag}"), tc.count as usize, on).on_press(move |s: &mut Library| {
            s.tab = Tab::Prompts;
            s.tag = Some(tag.clone());
            s.app = None;
            s.reload();
            s.select_first();
        }));
    }
    if !s.apps.is_empty() {
        col_ = col_.child(text("Saved from").font(type_::LABEL).color(p.t.text_secondary).pt(12.0).pb(4.0).px(10.0));
    }
    for ac in &s.apps {
        let name = ac.name.clone();
        let on = s.tab == Tab::Prompts && s.app.as_deref() == Some(name.as_str());
        let badge = s.icons.badge(Some(&ac.name), ac.bundle.as_deref(), 18.0, p.dark);
        col_ = col_.child(
            sidebar_item_with(p, format!("app-{name}"), name.clone(), ac.count as usize, on, Some(badge)).on_press(move |s: &mut Library| {
                s.tab = Tab::Prompts;
                s.app = Some(name.clone());
                s.tag = None;
                s.reload();
                s.select_first();
            }),
        );
    }
    col_.scroll(ScrollSpec::default()).fill(if p.dark { Color::BLACK.alpha(0.15) } else { Color::BLACK.alpha(0.03) })
}

fn list_row(p: &Palette, icons: &Icons, prompt: &Prompt, on: bool) -> El {
    let id = prompt.id;
    let fg = if on { Color::WHITE } else { p.t.text };
    let fg2 = if on { Color::WHITE.alpha(0.8) } else { p.t.text_secondary };
    let mut meta = Vec::new();
    if prompt.pinned {
        meta.push("Pinned".to_string());
    }
    meta.extend(prompt.tags.iter().map(|t| format!("#{t}")));
    meta.push(prompt.uses_label());
    let snippet = prompt.preview();
    let mut text_col = col().grow(1.0).min_w(0.0).gap(3.0).child(text(prompt.title.clone()).font(type_::BODY).color(fg).max_lines(1));
    if !snippet.is_empty() {
        text_col = text_col.child(text(snippet).font(type_::LABEL).color(fg2).max_lines(2));
    }
    text_col = text_col.child(text(meta.join("  ·  ")).font(type_::LABEL).color(fg2.alpha(0.85)).max_lines(1));
    let mut item = row()
        .key(format!("prompt-{id}"))
        .role("button")
        .label(prompt.title.clone())
        .padding(10.0)
        .gap(10.0)
        .radius(8.0)
        .fill(if on { p.accent.alpha(0.9) } else { Color::TRANSPARENT })
        .on_press(move |s: &mut Library| s.select(id));
    if prompt.source_app.is_some() {
        item = item.child(col().pt(2.0).child(icons.badge(prompt.source_app.as_deref(), prompt.source_bundle.as_deref(), 22.0, p.dark)));
    }
    item.child(text_col)
}

fn list_pane(s: &Library, p: &Palette) -> El {
    let search = text_input(&s.search, type_::BODY.lh(22.0))
        .key("search")
        .label("Search prompts")
        .single_line()
        .grow(1.0)
        .color(p.t.text)
        .placeholder("Search", p.t.text_secondary)
        .on_edit(|s: &mut Library| &mut s.search)
        .on_input_change(|s: &mut Library, _| {
            s.reload();
            s.select_first();
        });
    let mut sorts = row().gap(4.0);
    for sort in SortBy::ALL {
        sorts = sorts.child(chip(p, format!("sort-{sort:?}"), sort.label(), s.sort == sort).on_press(move |s: &mut Library| {
            s.sort = sort;
            s.reload();
        }));
    }
    let top = col()
        .gap(8.0)
        .padding(10.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(row().grow(1.0).h(32.0).px(10.0).radius(8.0).center_y().fill(p.surface()).child(search))
                .child(chip(p, "new", "New", s.drafting).on_press(|s: &mut Library| s.start_draft())),
        )
        .child(sorts);
    let mut list = col().key("list").px(6.0).pb(6.0).gap(2.0);
    if s.prompts.is_empty() {
        let msg = if s.total == 0 {
            "No prompts yet.\nSelect text in any app and double-tap Shift to save it here."
        } else {
            "Nothing matches."
        };
        list = list.child(text(msg).font(type_::BODY).color(p.t.text_secondary).padding(16.0));
    }
    for prompt in &s.prompts {
        list = list.child(list_row(p, &s.icons, prompt, s.selected == Some(prompt.id)));
    }
    col()
        .key("list-pane")
        .w(340.0)
        .h_full()
        .child(top)
        .child(list.scroll(ScrollSpec::default()).shrink().min_h(0.0))
}

fn field_box(p: &Palette, child: El) -> El {
    el().w_full().padding(10.0).radius(8.0).fill(p.surface()).child(child)
}

fn editor(s: &Library, p: &Palette) -> El {
    if s.selected.is_none() && !s.drafting {
        return col().grow(1.0).h_full().center().child(text("Select a prompt, or press New.").font(type_::BODY).color(p.t.text_secondary));
    }
    let title = text_input(&s.title_edit, type_::TITLE.lh(24.0))
        .key("edit-title")
        .label("Title")
        .single_line()
        .w_full()
        .color(p.t.text)
        .placeholder("Title (optional, defaults to the first line)", p.t.text_secondary)
        .on_edit(|s: &mut Library| &mut s.title_edit);
    let body = text_input(&s.body_edit, type_::BODY.lh(21.0))
        .key("edit-body")
        .label("Prompt")
        .w_full()
        .min_h(180.0)
        .color(p.t.text)
        .placeholder("Prompt text", p.t.text_secondary)
        .on_edit(|s: &mut Library| &mut s.body_edit);
    let tags = text_input(&s.tags_edit, type_::BODY.lh(21.0))
        .key("edit-tags")
        .label("Tags")
        .single_line()
        .w_full()
        .color(p.t.text)
        .placeholder("#tags separated by spaces", p.t.text_secondary)
        .on_edit(|s: &mut Library| &mut s.tags_edit);

    let dirty = s.edits_differ();
    let mut actions = row().gap(8.0).center_y();
    if let Some(prompt) = s.selected_prompt() {
        actions = actions
            .child(chip(p, "copy", "Copy", true).on_press(|s: &mut Library, tx: &mut Tx| s.copy_selected(tx)))
            .child(chip(p, "pin", if prompt.pinned { "Unpin" } else { "Pin" }, false).on_press(|s: &mut Library| s.toggle_pin()))
            .child(chip(p, "delete", "Delete", false).on_press(|s: &mut Library| s.delete_selected()));
    }
    actions = actions.child(spacer());
    if dirty {
        actions = actions.child(chip(p, "save", if s.drafting { "Save prompt" } else { "Save changes" }, true).on_press(|s: &mut Library| s.save()));
    }

    let mut info = Vec::new();
    if let Some(prompt) = s.selected_prompt() {
        if let Some(app) = &prompt.source_app {
            info.push(format!("From {app}"));
        }
        info.push(prompt.uses_label());
        if let Some(t) = prompt.last_used_at {
            info.push(format!("last {}", ago(now_millis() - t)));
        }
        info.push(format!("saved {}", ago(now_millis() - prompt.created_at)));
    }

    col()
        .key("editor")
        .grow(1.0)
        .h_full()
        .padding(16.0)
        .gap(10.0)
        .child(field_box(p, title))
        .child(field_box(p, body).grow(1.0).min_h(0.0))
        .child(field_box(p, tags))
        .child(text(info.join("  ·  ")).font(type_::LABEL).color(p.t.text_secondary))
        .child(actions)
}

fn stat_card(p: &Palette, key: &str, value: String, label: &str) -> El {
    col()
        .key(key.to_string())
        .grow(1.0)
        .padding(14.0)
        .gap(4.0)
        .radius(10.0)
        .fill(p.surface())
        .child(text(value).font(type_::TITLE.lh(30.0)).color(p.t.text))
        .child(text(label.to_string()).font(type_::LABEL).color(p.t.text_secondary))
}

fn stats_pane(s: &Library, p: &Palette) -> El {
    let Some(st) = &s.stats else {
        return col().grow(1.0).center().child(text("No stats yet.").color(p.t.text_secondary));
    };
    let cards = row()
        .gap(10.0)
        .child(stat_card(p, "stat-prompts", st.prompts.to_string(), "prompts saved"))
        .child(stat_card(p, "stat-uses", st.total_uses.to_string(), "times used"))
        .child(stat_card(p, "stat-week", st.uses_last_7_days.to_string(), "uses in the last 7 days"))
        .child(stat_card(p, "stat-unused", st.never_used.to_string(), "never used"));

    // 14-day bar chart.
    let max = st.daily.iter().map(|d| d.uses).max().unwrap_or(0).max(1) as f32;
    let mut bars = row().key("daily").h(120.0).gap(6.0);
    for (i, d) in st.daily.iter().enumerate() {
        let h = (d.uses as f32 / max * 100.0).max(2.0);
        bars = bars.child(
            col()
                .key(format!("day-{i}"))
                .grow(1.0)
                .h_full()
                .label(format!("{} uses", d.uses))
                .child(spacer())
                .child(el().w_full().h(h).radius(3.0).fill(if d.uses > 0 { p.accent } else { p.control() })),
        );
    }
    let chart = col()
        .gap(6.0)
        .padding(14.0)
        .radius(10.0)
        .fill(p.surface())
        .child(text("Uses per day, last 14 days").font(type_::LABEL).color(p.t.text_secondary))
        .child(bars)
        .child(row().child(text("2 weeks ago").font(type_::LABEL).color(p.t.text_secondary)).child(spacer()).child(text("today").font(type_::LABEL).color(p.t.text_secondary)));

    let mut top = col().gap(4.0).child(text("Most used").font(type_::LABEL).color(p.t.text_secondary).pb(4.0));
    if st.top.is_empty() {
        top = top.child(text("Copy or paste a prompt and it shows up here.").font(type_::BODY).color(p.t.text_secondary));
    }
    for (rank, (id, title, uses)) in st.top.iter().enumerate() {
        let id = *id;
        top = top.child(
            row()
                .key(format!("top-{id}"))
                .role("button")
                .label(title.clone())
                .h(30.0)
                .px(10.0)
                .gap(10.0)
                .radius(6.0)
                .center_y()
                .fill(p.surface())
                .on_press(move |s: &mut Library| {
                    s.tab = Tab::Prompts;
                    s.tag = None;
                    s.reload();
                    s.select(id);
                })
                .child(text(format!("{}.", rank + 1)).font(type_::LABEL).color(p.t.text_secondary))
                .child(text(title.clone()).font(type_::BODY).color(p.t.text).max_lines(1).grow(1.0))
                .child(text(format!("{uses}×")).font(type_::LABEL).color(p.t.text_secondary)),
        );
    }

    col().key("stats").grow(1.0).h_full().padding(16.0).gap(14.0).child(cards).child(chart).child(top).scroll(ScrollSpec::default())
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
fn permission_banner(s: &Library, p: &Palette) -> El {
    let (headline, steps): (&str, &[&str]) = if s.bundled {
        (
            "Let Cue read your selection",
            &[
                "1. Open Accessibility settings.",
                "2. Turn on Cue. If it isn't in the list, press + and choose Cue in Applications.",
                "3. Come back here. Cue notices as soon as it's on, no restart needed.",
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
    let mut steps_col = col().gap(2.0).grow(1.0).child(text(headline).font(type_::BODY).color(p.t.text));
    for line in steps {
        steps_col = steps_col.child(text(*line).font(type_::LABEL).color(p.t.text_secondary));
    }
    let watching = s.watching.load(Ordering::SeqCst);
    row()
        .key("permission-banner")
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(14.0)
        .center_y()
        .fill(Color { r: 0.95, g: 0.65, b: 0.15, a: if p.dark { 0.18 } else { 0.22 } })
        .child(steps_col)
        .child(
            col()
                .gap(6.0)
                .child(chip(p, "permission-open", "Open Accessibility settings", true).on_press(|s: &mut Library| {
                    crate::capture::open_accessibility_settings();
                    s.watch_permission();
                }))
                .child(text(if watching { "Waiting for access…" } else { " " }).font(type_::LABEL).color(p.t.text_secondary)),
        )
}

pub fn view(s: &Library, cx: &mut Cx<Library>) -> El {
    let dark = cx.system_dark();
    let p = Palette { t: tok::theme(dark), accent: tok::accent(0, dark), dark };
    let main = match s.tab {
        Tab::Prompts => row().grow(1.0).h_full().child(list_pane(s, &p)).child(el().w(1.0).h_full().fill(p.t.separator)).child(editor(s, &p)),
        Tab::Stats => row().grow(1.0).h_full().child(stats_pane(s, &p)),
    };
    let mut root = col().w_full().h_full().fill(p.t.bg);
    if s.needs_permission {
        root = root.child(permission_banner(s, &p));
    }
    root = root.child(row().grow(1.0).min_h(0.0).w_full().child(sidebar(s, &p)).child(el().w(1.0).h_full().fill(p.t.separator)).child(main));
    if let Some(n) = &s.notice {
        root = root.child(
            row()
                .key("notice")
                .w_full()
                .h(28.0)
                .px(16.0)
                .center_y()
                .fill(p.t.card)
                .child(text(n.clone()).font(type_::LABEL).color(p.t.text_secondary))
                .child(spacer())
                .child(text("✕").font(type_::LABEL).color(p.t.text_secondary).key("notice-close").on_press(|s: &mut Library| s.notice = None)),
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
