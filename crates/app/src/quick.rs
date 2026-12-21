//! The quick-find popup: a borderless panel near the top of the screen, opened with ⌃⌥Space.
//! Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy only.
//! A prompt with `{{blanks}}` asks for each one first; Enter moves on and pastes after the last.

use cue_core::{Prompt, UseKind, now_millis, rank};
use rune::{
    Align, AppHandle, Color, Cx, DisplayTarget, El, Key, KeyEvent, OverlayPlacement, ScreenEdge, ScrollSpec, SystemMaterial, TextEdit,
    TextStyle, Tx, col, row, spacer, text, text_input,
};

use crate::library::Library;
use crate::shared::{Db, Fill, Icons, lock};
use crate::style::{Look, empty_state, hairline, hint, keycap, tag_chip, ty};

const MAX_RESULTS: usize = 8;

pub struct Quick {
    pub db: Db,
    pub me: AppHandle<Quick>,
    pub library: AppHandle<Library>,
    pub query: TextEdit,
    pub all: Vec<Prompt>,
    pub results: Vec<usize>,
    pub picked: usize,
    pub icons: Icons,
    /// Answering the picked prompt's blanks.
    pub fill: Option<Fill>,
}

impl Quick {
    pub fn new(db: Db, me: AppHandle<Quick>, library: AppHandle<Library>) -> Self {
        let mut query = TextEdit::new("");
        query.focused = true;
        let mut q = Quick { db, me, library, query, all: Vec::new(), results: Vec::new(), picked: 0, icons: Icons::default(), fill: None };
        q.reload();
        q
    }

    pub fn reload(&mut self) {
        let store = lock(&self.db);
        self.all = store.all().unwrap_or_default();
        self.icons.refresh(&store);
        drop(store);
        self.refilter();
    }

    fn refilter(&mut self) {
        self.results = rank(&self.all, &self.query.text, now_millis(), MAX_RESULTS);
        self.picked = self.picked.min(self.results.len().saturating_sub(1));
    }

    /// Scroll the results so the picked row shows.
    fn reveal_picked(&self, tx: &mut Tx) {
        if let Some(p) = self.picked_prompt() {
            tx.scroll_into_view_in("results", format!("result-{}", p.id));
        }
    }

    fn picked_prompt(&self) -> Option<&Prompt> {
        self.results.get(self.picked).map(|&i| &self.all[i])
    }

    /// Copy the picked prompt, close, and (unless `copy_only`) paste it into the app underneath.
    /// A prompt with blanks asks for them first.
    fn use_picked(&mut self, copy_only: bool, tx: &mut Tx) {
        let Some(p) = self.picked_prompt() else { return };
        if let Some(fill) = Fill::start(p) {
            self.query.focused = false;
            self.fill = Some(fill);
            return;
        }
        let (id, body) = (p.id, p.body.clone());
        self.deliver(id, body, copy_only, tx);
    }

    /// The blanks are answered: use the filled-in text.
    fn finish_fill(&mut self, copy_only: bool, tx: &mut Tx) {
        let Some(fill) = self.fill.take() else { return };
        self.deliver(fill.id, fill.text(), copy_only, tx);
    }

    /// Back to the results without using the prompt.
    fn cancel_fill(&mut self) {
        self.fill = None;
        self.query.focused = true;
    }

    fn deliver(&mut self, id: i64, body: String, copy_only: bool, tx: &mut Tx) {
        tx.copy(body.clone());
        let paste = !copy_only && cfg!(target_os = "macos") && crate::capture::is_trusted(false);
        let kind = if paste { UseKind::Paste } else { UseKind::Copy };
        if let Err(err) = lock(&self.db).record_use(id, kind, now_millis()) {
            eprintln!("cue: couldn't count a use: {err}");
        }
        self.query = TextEdit::new("");
        self.query.focused = true;
        self.picked = 0;
        self.fill = None;
        tx.close_window();
        if paste {
            std::thread::spawn(move || {
                crate::capture::paste_text(&body);
            });
        }
        let title = self.all.iter().find(|p| p.id == id).map(|p| p.title.clone()).unwrap_or_default();
        self.library.update(move |l, _| {
            l.reload();
            if l.welcome.is_visible() {
                l.welcome.update(move |w, _| w.on_used(title));
            }
        });
    }
}

/// Keys in a blank's field: Enter or Tab moves on, Enter on the last one pastes, ⌘Enter copies,
/// Esc goes back to the results.
fn fill_key(s: &mut Quick, i: usize, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(fill) = s.fill.as_mut() else { return false };
    let n = fill.edits.len();
    match ev.key {
        Key::Enter if ev.mods.cmd => s.finish_fill(true, tx),
        Key::Enter if i + 1 < n => fill.focus(i + 1),
        Key::Enter => s.finish_fill(false, tx),
        Key::Tab if ev.mods.shift => fill.focus((i + n - 1) % n),
        Key::Tab => fill.focus((i + 1) % n),
        Key::Down => fill.focus((i + 1).min(n - 1)),
        Key::Up => fill.focus(i.saturating_sub(1)),
        Key::Escape => s.cancel_fill(),
        _ => return false,
    }
    // Keep the blank being typed in view when there are more than fit.
    if let Some(f) = s.fill.as_ref().and_then(|f| f.focused()) {
        tx.scroll_into_view_in("fill-body", format!("blank-{f}"));
    }
    true
}

/// Global shortcut handler: reload, place near the top of the main display and show.
pub fn open(s: &mut Quick, tx: &mut Tx) {
    s.fill = None;
    s.query.focused = true;
    s.reload();
    s.me.place(DisplayTarget::Primary, OverlayPlacement::Edge { edge: ScreenEdge::Top, margin: 160.0, align: Align::Center, inset: 0.0 });
    if let Some(token) = tx.activation_token() {
        s.me.activate(token);
    } else {
        s.me.open();
    }
}

pub fn view(s: &Quick, cx: &mut Cx<Quick>) -> El {
    let l = Look::new(cx.system_dark());
    let field = text_input(&s.query, ty::QUERY)
        .key("query")
        .label("Find a prompt")
        .single_line()
        .grow(1.0)
        .color(l.text)
        .placeholder("Find a prompt", l.text_faint)
        .on_edit(|s: &mut Quick| &mut s.query)
        .on_input_change(|s: &mut Quick, tx: &mut Tx| {
            s.picked = 0;
            s.refilter();
            s.reveal_picked(tx);
        })
        .on_input_key(|s: &mut Quick, ev: &KeyEvent, tx: &mut Tx| {
            let n = s.results.len();
            match ev.key {
                Key::Down if n > 0 => s.picked = (s.picked + 1) % n,
                Key::Up if n > 0 => s.picked = (s.picked + n - 1) % n,
                Key::Enter => {
                    s.use_picked(ev.mods.cmd, tx);
                    return true;
                }
                Key::Escape => {
                    tx.close_window();
                    return true;
                }
                _ => return false,
            }
            // Keep the picked row in view when the list is taller than the panel.
            s.reveal_picked(tx);
            true
        });

    let header = row()
        .h(60.0)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .window_drag()
        .child(text("⌕").font(TextStyle::new(22.0, 500.0).lh(26.0)).color(l.text_faint))
        .child(field)
        .child(keycap(&l, "esc"));

    // Translucent over a native blur on macOS, like Spotlight. Elsewhere the tint alone shows.
    let tint = if l.dark { l.card.alpha(0.82) } else { l.card.alpha(0.86) };
    // The header and footer keep their height; only the results in between scroll.
    let panel = col()
        .key("panel")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(tint)
        .system_material(SystemMaterial::Popover)
        .border(1.0, if l.dark { Color::WHITE.alpha(0.12) } else { Color::BLACK.alpha(0.1) });
    if let Some(fill) = &s.fill {
        return fill_view(s, fill, &l, panel);
    }
    let mut panel = panel.child(header).child(hairline(&l));

    if s.results.is_empty() {
        let state = if s.all.is_empty() {
            empty_state(&l, "empty", "✦", "No prompts yet", "Select text in any app and tap Shift twice to save it.", Some(&["⇧", "⇧"]))
        } else {
            empty_state(&l, "empty", "⌕", "No prompt matches that", "Try fewer letters, a tag, or the app you saved it from.", None)
        };
        panel = panel.child(col().grow(1.0).center().child(state));
    } else {
        let mut list = col().key("results").padding(8.0).gap(2.0);
        for (row_i, &i) in s.results.iter().enumerate() {
            let p = &s.all[i];
            let on = row_i == s.picked;
            let fg = if on { l.on_accent } else { l.text };
            let fg2 = if on { l.on_accent.alpha(0.78) } else { l.text_muted };
            let preview = p.preview();
            let mut body = col().grow(1.0).min_w(0.0).gap(2.0).child(text(p.title.clone()).font(ty::STRONG).color(fg).max_lines(1));
            if !preview.is_empty() {
                body = body.child(text(preview).font(ty::MUTED).color(fg2).max_lines(1));
            }
            let trailing = if on {
                row()
                    .h(20.0)
                    .px(6.0)
                    .radius(5.0)
                    .center()
                    .fill(Color::WHITE.alpha(0.2))
                    .child(text(if !cue_core::blanks(&p.body).is_empty() { "↩ Fill in" } else if cfg!(target_os = "macos") { "↩ Paste" } else { "↩ Copy" }).font(ty::SMALL).color(l.on_accent))
            } else {
                let mut r = row().gap(4.0).center_y();
                for t in p.tags.iter().take(2) {
                    r = r.child(tag_chip(&l, t));
                }
                if p.use_count > 0 {
                    r = r.child(text(format!("{}×", p.use_count)).font(ty::SMALL).color(l.text_faint).pl(4.0));
                }
                r
            };
            let mut item = row()
                .key(format!("result-{}", p.id))
                .role("option")
                .label(p.title.clone())
                .h(54.0)
                .px(12.0)
                .gap(12.0)
                .radius(10.0)
                .center_y()
                .fill(if on { l.accent } else { Color::TRANSPARENT })
                .on_press(move |s: &mut Quick, tx: &mut Tx| {
                    s.picked = row_i;
                    s.use_picked(false, tx);
                })
                .child(s.icons.badge(p.source_app.as_deref(), p.source_bundle.as_deref(), 30.0, l.dark))
                .child(body)
                .child(trailing);
            if !on {
                item = item.hover_fill(l.hover);
            }
            list = list.child(item);
        }
        panel = panel.child(list.scroll(ScrollSpec::default()).grow(1.0).shrink().min_h(0.0));
    }

    let mut footer = row().h(36.0).px(16.0).gap(16.0).center_y().child(text("Cue").font(ty::SMALL).color(l.text_faint)).child(spacer());
    footer = footer.child(hint(&l, &["↑", "↓"], "Move"));
    if cfg!(target_os = "macos") {
        footer = footer.child(hint(&l, &["↩"], "Paste")).child(hint(&l, &["⌘", "↩"], "Copy"));
    } else {
        footer = footer.child(hint(&l, &["↩"], "Copy"));
    }
    panel = panel.child(hairline(&l)).child(footer.fill(if l.dark { Color::BLACK.alpha(0.12) } else { Color::BLACK.alpha(0.025) }));

    col().w_full().h_full().child(panel)
}

/// The picked prompt's blanks, one field each, before it's pasted.
fn fill_view(s: &Quick, fill: &Fill, l: &Look, panel: El) -> El {
    let p = s.all.iter().find(|p| p.id == fill.id);
    let header = row()
        .h(60.0)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .window_drag()
        .child(s.icons.badge(p.and_then(|p| p.source_app.as_deref()), p.and_then(|p| p.source_bundle.as_deref()), 26.0, l.dark))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(fill.title.clone()).font(ty::STRONG).color(l.text).max_lines(1))
                .child(text(blank_count(fill.names.len())).font(ty::SMALL).color(l.text_muted)),
        )
        .child(keycap(l, "esc"));
    let mut fields = col().key("blanks").px(20.0).py(14.0).gap(10.0);
    for (i, (name, edit)) in fill.names.iter().zip(&fill.edits).enumerate() {
        let input = text_input(edit, ty::BODY)
            .key(format!("blank-{i}"))
            .label(name.clone())
            .single_line()
            .grow(1.0)
            .color(l.text)
            .placeholder(format!("Type {name}"), l.text_faint)
            .on_edit(move |s: &mut Quick| &mut s.fill.as_mut().expect("fill is open").edits[i])
            .on_input_key(move |s: &mut Quick, ev: &KeyEvent, tx: &mut Tx| fill_key(s, i, ev, tx));
        let on = edit.focused;
        fields = fields.child(
            row()
                .gap(12.0)
                .center_y()
                .child(text(name.clone()).font(ty::STRONG).color(if on { l.text } else { l.text_muted }).w(120.0).max_lines(1))
                .child(
                    row()
                        .grow(1.0)
                        .h(34.0)
                        .px(10.0)
                        .radius(8.0)
                        .center_y()
                        .fill(l.input)
                        .border(1.0, if on { l.accent } else { l.border })
                        .child(input),
                ),
        );
    }
    // What will be pasted, with the answers so far.
    let preview = text(fill.text()).font(ty::MUTED).color(l.text_muted).max_lines(4);
    let last = fill.focused().is_some_and(|i| i + 1 == fill.edits.len());
    let mut footer = row().h(36.0).px(16.0).gap(16.0).center_y().child(text("Cue").font(ty::SMALL).color(l.text_faint)).child(spacer());
    footer = footer.child(hint(l, &["⇥"], "Next blank"));
    let enter = if !last { "Next" } else if cfg!(target_os = "macos") { "Paste" } else { "Copy" };
    footer = footer.child(hint(l, &["↩"], enter));
    if cfg!(target_os = "macos") {
        footer = footer.child(hint(l, &["⌘", "↩"], "Copy"));
    }
    footer = footer.child(hint(l, &["esc"], "Back"));
    let panel = panel
        .child(header)
        .child(hairline(l))
        // Many blanks scroll here, between the fixed header and footer.
        .child(
            col()
                .key("fill-body")
                .w_full()
                .pb(14.0)
                .child(fields)
                .child(col().mx(20.0).padding(12.0).radius(8.0).fill(l.muted).child(preview))
                .scroll(ScrollSpec::default())
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
        .child(hairline(l))
        .child(footer.fill(if l.dark { Color::BLACK.alpha(0.12) } else { Color::BLACK.alpha(0.025) }));
    col().w_full().h_full().child(panel)
}

fn blank_count(n: usize) -> String {
    if n == 1 { "1 blank to fill in".into() } else { format!("{n} blanks to fill in") }
}
