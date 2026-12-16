//! State both windows share: the database, the tray icon, and small helpers.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use cue_core::Store;
use rune::{Tray, TrayIcon, TrayItem};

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

pub fn tray_menu() -> Vec<TrayItem> {
    vec![
        TrayItem::action("find", "Find a prompt  ⌃⌥Space"),
        TrayItem::action("library", "Open library"),
        TrayItem::action("capture", "Save selection  ⇧⇧"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Cue"),
    ]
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
