//! Reading the current text selection in other apps, and pasting into them.
//!
//! macOS is the real target (`macos.rs`). Elsewhere (`other.rs`) capture reads the X11/Wayland
//! primary selection, which is the selected text on Linux, and paste falls back to copy.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{capture_selection, is_trusted, paste_text};

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
pub use other::{capture_selection, is_trusted, paste_text};

/// Selected text and the app it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub text: String,
    pub source_app: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// The app isn't trusted for Accessibility, so it can't read or copy the selection.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NeedsPermission,
    /// Nothing was selected, or the front app wouldn't give it up.
    NothingSelected,
}

impl CaptureError {
    pub fn message(self) -> &'static str {
        match self {
            CaptureError::NeedsPermission => "Cue needs Accessibility access to read your selection.",
            CaptureError::NothingSelected => "Nothing was selected.",
        }
    }
}
