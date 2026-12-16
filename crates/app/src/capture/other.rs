//! Non-macOS fallback. On Linux the primary selection is whatever text is selected right now,
//! so double-Shift works there too (X11 and Wayland compositors that support primary selection).

use super::{CaptureError, Captured};

pub fn capture_selection() -> Result<Captured, CaptureError> {
    let text = rune::clipboard::clipboard_read_primary().unwrap_or_default();
    if text.trim().is_empty() {
        return Err(CaptureError::NothingSelected);
    }
    Ok(Captured { text, ..Default::default() })
}

/// Always true off macOS: there's no Accessibility gate to pass.
pub fn is_trusted(_prompt: bool) -> bool {
    true
}

/// Synthesised paste isn't implemented off macOS. Returns false so the caller copies instead.
pub fn paste_text(_text: &str) -> bool {
    false
}

/// Nothing to open off macOS.
pub fn open_accessibility_settings() -> bool {
    false
}
