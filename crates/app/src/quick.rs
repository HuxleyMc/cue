//! The quick-find popup: a borderless panel near the top of the screen, opened with ⌃⌥Space.
//! Type to filter, ↑↓ to move, Enter to paste into the app underneath, ⌘Enter to copy only.

use cue_core::{Prompt, UseKind, now_millis, rank};
use rune::tok::{self, type_};
use rune::{
    Align, AppHandle, Color, Cx, DisplayTarget, El, Key, KeyEvent, OverlayPlacement, ScreenEdge, ScrollSpec, TextEdit, Tx,
    col, el, row, spacer, text, text_input,
};

use crate::library::Library;
use crate::shared::{Db, Icons, lock};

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
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let accent = tok::accent(0, dark);
    let field = text_input(&s.query, type_::BODY.lh(26.0))
        .key("query")
        .label("Find a prompt")
        .single_line()
        .grow(1.0)
        .color(t.text)
        .placeholder("Find a prompt", t.text_secondary)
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
        .h(56.0)
        .px(18.0)
        .gap(12.0)
        .center_y()
        .window_drag()
        .child(text("⌕").font(type_::TITLE.lh(26.0)).color(t.text_secondary))
        .child(field);

    let mut panel = col()
        .key("panel")
        .w_full()
        .grow(1.0)
        .radius(14.0)
        .clip_rounded(14.0)
        .fill(t.card)
        .border(1.0, if dark { Color::WHITE.alpha(0.1) } else { Color::BLACK.alpha(0.1) })
        .child(header)
        .child(el().h(1.0).w_full().fill(t.separator));

    if s.results.is_empty() {
        let msg = if s.all.is_empty() {
            "No prompts yet. Select text anywhere and double-tap Shift to save it."
        } else {
            "No prompt matches that."
        };
        panel = panel.child(col().key("empty").grow(1.0).center().padding(20.0).child(text(msg).font(type_::BODY).color(t.text_secondary)));
    } else {
        let mut list = col().key("results").padding(6.0).gap(2.0);
        for (row_i, &i) in s.results.iter().enumerate() {
            let p = &s.all[i];
            let on = row_i == s.picked;
            let fg = if on { Color::WHITE } else { t.text };
            let fg2 = if on { Color::WHITE.alpha(0.8) } else { t.text_secondary };
            let preview = p.preview();
            let mut meta = p.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ");
            if p.use_count > 0 {
                if !meta.is_empty() {
                    meta.push_str("  ·  ");
                }
                meta.push_str(&format!("used {}×", p.use_count));
            }
            let mut body = col().grow(1.0).gap(1.0).child(text(p.title.clone()).font(type_::BODY).color(fg).max_lines(1));
            if !preview.is_empty() {
                body = body.child(text(preview).font(type_::LABEL).color(fg2).max_lines(1));
            }
            list = list.child(
                row()
                    .key(format!("result-{}", p.id))
                    .role("option")
                    .label(p.title.clone())
                    .h(48.0)
                    .px(12.0)
                    .gap(10.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if on { accent.alpha(0.9) } else { Color::TRANSPARENT })
                    .on_press(move |s: &mut Quick, tx: &mut Tx| {
                        s.picked = row_i;
                        s.use_picked(false, tx);
                    })
                    .child(s.icons.badge(p.source_app.as_deref(), p.source_bundle.as_deref(), 26.0, dark))
                    .child(body)
                    .child(text(meta).font(type_::LABEL).color(fg2)),
            );
        }
        panel = panel.child(list.scroll(ScrollSpec::default()).shrink().min_h(0.0));
    }

    let hint = if cfg!(target_os = "macos") { "↩ paste   ⌘↩ copy   esc close" } else { "↩ copy   esc close" };
    panel = panel
        .child(spacer())
        .child(row().h(28.0).px(16.0).center_y().child(spacer()).child(text(hint).font(type_::LABEL).color(t.text_secondary.alpha(0.8))));

    col().w_full().h_full().child(panel)
}
