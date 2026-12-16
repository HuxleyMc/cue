//! The quick-find popup: a borderless panel near the top of the screen, opened with ⌃⌥Space.
//! Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy only.

use cue_core::{Prompt, UseKind, now_millis, rank};
use rune::{
    Align, AppHandle, Color, Cx, DisplayTarget, El, Key, KeyEvent, OverlayPlacement, ScreenEdge, ScrollSpec, SystemMaterial, TextEdit,
    TextStyle, Tx, col, row, spacer, text, text_input,
};

use crate::library::Library;
use crate::shared::{Db, Icons, lock};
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
}

impl Quick {
    pub fn new(db: Db, me: AppHandle<Quick>, library: AppHandle<Library>) -> Self {
        let mut query = TextEdit::new("");
        query.focused = true;
        let mut q = Quick { db, me, library, query, all: Vec::new(), results: Vec::new(), picked: 0, icons: Icons::default() };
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

    fn picked_prompt(&self) -> Option<&Prompt> {
        self.results.get(self.picked).map(|&i| &self.all[i])
    }

    /// Copy the picked prompt, close, and (unless `copy_only`) paste it into the app underneath.
    fn use_picked(&mut self, copy_only: bool, tx: &mut Tx) {
        let Some(p) = self.picked_prompt() else { return };
        let (id, body) = (p.id, p.body.clone());
        tx.copy(body.clone());
        let paste = !copy_only && cfg!(target_os = "macos") && crate::capture::is_trusted(false);
        let kind = if paste { UseKind::Paste } else { UseKind::Copy };
        if let Err(err) = lock(&self.db).record_use(id, kind, now_millis()) {
            eprintln!("cue: couldn't count a use: {err}");
        }
        self.query = TextEdit::new("");
        self.query.focused = true;
        self.picked = 0;
        tx.close_window();
        if paste {
            std::thread::spawn(move || {
                crate::capture::paste_text(&body);
            });
        }
        self.library.update(|l, _| l.reload());
    }
}

/// Global shortcut handler: reload, place near the top of the main display and show.
pub fn open(s: &mut Quick, tx: &mut Tx) {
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
        .on_input_change(|s: &mut Quick, _| {
            s.picked = 0;
            s.refilter();
        })
        .on_input_key(|s: &mut Quick, ev: &KeyEvent, tx: &mut Tx| {
            let n = s.results.len();
            match ev.key {
                Key::Down if n > 0 => s.picked = (s.picked + 1) % n,
                Key::Up if n > 0 => s.picked = (s.picked + n - 1) % n,
                Key::Enter => s.use_picked(ev.mods.cmd, tx),
                Key::Escape => tx.close_window(),
                _ => return false,
            }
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
    let mut panel = col()
        .key("panel")
        .w_full()
        .grow(1.0)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(tint)
        .system_material(SystemMaterial::Popover)
        .border(1.0, if l.dark { Color::WHITE.alpha(0.12) } else { Color::BLACK.alpha(0.1) })
        .child(header)
        .child(hairline(&l));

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
                    .child(text(if cfg!(target_os = "macos") { "↩ Paste" } else { "↩ Copy" }).font(ty::SMALL).color(l.on_accent))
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
        panel = panel.child(list.scroll(ScrollSpec::default()).shrink().min_h(0.0));
    }

    let mut footer = row().h(36.0).px(16.0).gap(16.0).center_y().child(text("Cue").font(ty::SMALL).color(l.text_faint)).child(spacer());
    footer = footer.child(hint(&l, &["↑", "↓"], "Move"));
    if cfg!(target_os = "macos") {
        footer = footer.child(hint(&l, &["↩"], "Paste")).child(hint(&l, &["⌘", "↩"], "Copy"));
    } else {
        footer = footer.child(hint(&l, &["↩"], "Copy"));
    }
    panel = panel.child(spacer()).child(hairline(&l)).child(footer.fill(if l.dark { Color::BLACK.alpha(0.12) } else { Color::BLACK.alpha(0.025) }));

    col().w_full().h_full().child(panel)
}
