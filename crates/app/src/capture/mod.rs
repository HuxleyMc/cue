//! Reading the current text selection in other apps, and pasting into them.
//!
//! macOS is the real target (`macos.rs`). Elsewhere (`other.rs`) capture reads the X11/Wayland
//! primary selection, which is the selected text on Linux, and paste falls back to copy.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{capture_selection, is_trusted, open_accessibility_settings, paste_text};

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
pub use other::{capture_selection, is_trusted, open_accessibility_settings, paste_text};

/// Selected text and the app it came from.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Captured {
    pub text: String,
    /// The front app's name, like "Slack".
    pub source_app: Option<String>,
    /// Its bundle identifier, like "com.tinyspeck.slackmacgap".
    pub source_bundle: Option<String>,
    /// Its icon, small, for the library and quick find.
    pub icon: Option<cue_core::AppIcon>,
}

/// True when Cue runs from inside an app bundle (`Cue.app/Contents/MacOS/cue`), which macOS
/// needs to list it under Accessibility. A bare `cargo run` binary isn't listed: the permission
/// goes to the terminal that started it.
pub fn running_from_bundle() -> bool {
    std::env::current_exe().map(|p| p.to_string_lossy().contains(".app/Contents/MacOS/")).unwrap_or(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// The app isn't trusted for Accessibility, so it can't read or copy the selection.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NeedsPermission,
    /// Nothing was selected, or the front app wouldn't give it up.
    NothingSelected,
}
