//! State both windows share: the database, the tray icon, and small helpers.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use cue_core::Store;
use rune::{Tray, TrayIcon};

pub type Db = Arc<Mutex<Store>>;
pub type TraySlot = Arc<Mutex<Option<Tray>>>;

pub fn open_db() -> Db {
    let path = std::env::var_os("CUE_DB").map(Into::into).unwrap_or_else(cue_core::default_db_path);
    let store = Store::open(&path).unwrap_or_else(|err| {
        eprintln!("cue: couldn't open {}: {err}; using a temporary in-memory library", path.display());
        Store::open_in_memory().expect("in-memory SQLite always opens")
    });
    Arc::new(Mutex::new(store))
}

pub fn demo_db() -> Db {
    let mut store = Store::open_in_memory().expect("in-memory SQLite always opens");
    crate::demo::seed(&mut store);
    Arc::new(Mutex::new(store))
}

pub fn lock(db: &Db) -> MutexGuard<'_, Store> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

/// Seconds east of UTC right now, for day boundaries in stats.
pub fn local_offset_secs() -> i32 {
    chrono::Local::now().offset().local_minus_utc()
}

/// Show `text` next to the menu bar icon for a moment, then clear it.
pub fn flash_tray(tray: &TraySlot, text: &'static str) {
    if let Some(t) = tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        t.set_title(text);
    }
    let tray = tray.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1600));
        if let Some(t) = tray.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_title("");
        }
    });
}

/// A small speech-bubble glyph drawn in code, as a template image so macOS tints it.
pub fn tray_icon() -> TrayIcon {
    const SIZE: u32 = 36;
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    let (x0, y0, x1, y1, r) = (5.0f32, 6.0f32, 31.0f32, 25.0f32, 6.0f32);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Rounded rectangle outline.
            let qx = (fx - fx.clamp(x0 + r, x1 - r)).abs();
            let qy = (fy - fy.clamp(y0 + r, y1 - r)).abs();
            let d = (qx * qx + qy * qy).sqrt() - r;
            let ring = (1.6 - d.abs()).clamp(0.0, 1.0);
            // Tail at the bottom left.
            let tail = if fy > y1 - 1.0 && fy < y1 + 6.0 && fx > 10.0 && fx < 10.0 + (y1 + 6.0 - fy) { 1.0 } else { 0.0 };
            // Three dots inside.
            let dots = [12.0f32, 18.0, 24.0]
                .iter()
                .map(|cx| (2.2 - ((fx - cx).powi(2) + (fy - 15.5).powi(2)).sqrt()).clamp(0.0, 1.0))
                .fold(0.0f32, f32::max);
            let a = (ring.max(tail).max(dots) * 255.0) as u8;
            let i = ((y * SIZE + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[0, 0, 0, a]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, px).template(true)
}

/// App icons ready to draw, by bundle id. Pixels are made once per icon so the GPU texture is
/// reused across frames.
#[derive(Default)]
pub struct Icons(std::collections::HashMap<String, rune::Pixels>);

impl Icons {
    /// Pick up any icons saved since the last call.
    pub fn refresh(&mut self, store: &Store) {
        for (bundle, icon) in store.app_icons().unwrap_or_default() {
            self.0.entry(bundle).or_insert_with(|| rune::Pixels::from_rgba(icon.width, icon.height, icon.rgba));
        }
    }

    /// The app's icon at `size`, or a rounded square with its first letter when there's no icon.
    pub fn badge(&self, app: Option<&str>, bundle: Option<&str>, size: f32, dark: bool) -> rune::El {
        use rune::{Color, el, text};
        if let Some(px) = bundle.and_then(|b| self.0.get(b)) {
            return el().size(size, size).pixels(px);
        }
        let letter = app.and_then(|a| a.chars().find(|c| c.is_alphanumeric())).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let hue = app.map(|a| a.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32))).unwrap_or(0);
        let fill = if app.is_none() {
            if dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.06) }
        } else {
            rune::tok::accent((hue % 6) as usize, dark).alpha(0.85)
        };
        rune::row()
            .size(size, size)
            .radius(size * 0.24)
            .center()
            .fill(fill)
            .child(text(letter).font(rune::TextStyle::new(size * 0.5, 600.0).lh(size * 0.6)).color(Color::WHITE))
    }
}

/// Fill-in blanks being answered before a prompt is pasted or copied.
pub struct Fill {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub names: Vec<String>,
    pub edits: Vec<rune::TextEdit>,
}

impl Fill {
    /// None when the prompt has no blanks. The first field takes the keyboard.
    pub fn start(p: &cue_core::Prompt) -> Option<Fill> {
        let names = cue_core::blanks(&p.body);
        if names.is_empty() {
            return None;
        }
        let mut edits: Vec<rune::TextEdit> = names.iter().map(|_| rune::TextEdit::new("")).collect();
        edits[0].focused = true;
        Some(Fill { id: p.id, title: p.title.clone(), body: p.body.clone(), names, edits })
    }

    /// Which field has the keyboard, if any.
    pub fn focused(&self) -> Option<usize> {
        self.edits.iter().position(|e| e.focused)
    }

    /// Move the keyboard to field `i`.
    pub fn focus(&mut self, i: usize) {
        for (j, e) in self.edits.iter_mut().enumerate() {
            e.focused = i == j;
        }
    }

    /// The prompt with each blank swapped for what was typed. Empty answers leave the blank as
    /// written, so nothing silently disappears.
    pub fn text(&self) -> String {
        let values: Vec<(String, String)> = self
            .names
            .iter()
            .zip(&self.edits)
            .filter(|(_, e)| !e.text.trim().is_empty())
            .map(|(n, e)| (n.clone(), e.text.clone()))
            .collect();
        cue_core::fill_blanks(&self.body, &values)
    }
}
