//! Plain data types shared by storage, search and the UI.

/// Milliseconds since the Unix epoch, UTC.
pub type Millis = i64;

pub fn now_millis() -> Millis {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as Millis).unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub id: i64,
    pub title: String,
    pub body: String,
    /// Normalised tag names, sorted.
    pub tags: Vec<String>,
    /// Name of the app the text was captured from, when known.
    pub source_app: Option<String>,
    /// That app's bundle identifier (macOS), used to find its icon.
    pub source_bundle: Option<String>,
    pub created_at: Millis,
    pub updated_at: Millis,
    pub last_used_at: Option<Millis>,
    pub use_count: u32,
    pub pinned: bool,
}

impl Prompt {
    /// The body with whitespace collapsed, minus the part the title already shows, so a list row
    /// doesn't say the same thing twice. Empty when the title says it all.
    pub fn preview(&self) -> String {
        let flat = self.body.split_whitespace().collect::<Vec<_>>().join(" ");
        let cut = self.title.ends_with('…');
        let title = self.title.trim_end_matches('…').split_whitespace().collect::<Vec<_>>().join(" ");
        match flat.strip_prefix(&title) {
            Some(rest) if !title.is_empty() => {
                let rest = rest.trim_start_matches([',', ';', ':', '.']).trim_start();
                if rest.is_empty() { String::new() } else if cut { format!("…{rest}") } else { rest.to_owned() }
            }
            _ => flat,
        }
    }

    /// "Not used yet", "Used once" or "Used 4 times".
    pub fn uses_label(&self) -> String {
        match self.use_count {
            0 => "Not used yet".into(),
            1 => "Used once".into(),
            n => format!("Used {n} times"),
        }
    }
}

/// An app icon as straight-alpha RGBA8 pixels, rows top first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl AppIcon {
    /// None unless `rgba` holds exactly `width * height` pixels.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        (width > 0 && height > 0 && rgba.len() == width as usize * height as usize * 4).then_some(AppIcon { width, height, rgba })
    }
}

/// What a capture or a manual "New prompt" hands to the store.
#[derive(Clone, Debug, Default)]
pub struct NewPrompt {
    pub body: String,
    /// Left empty, the title comes from the first line of the body.
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub source_app: Option<String>,
    pub source_bundle: Option<String>,
}

impl NewPrompt {
    pub fn from_text(body: impl Into<String>) -> Self {
        Self { body: body.into(), ..Self::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortBy {
    /// Newest first.
    #[default]
    Created,
    /// Most recently copied or pasted first; never-used prompts last.
    LastUsed,
    /// Highest use count first.
    MostUsed,
    /// A to Z.
    Title,
}

impl SortBy {
    pub const ALL: [SortBy; 4] = [SortBy::Created, SortBy::LastUsed, SortBy::MostUsed, SortBy::Title];

    pub fn label(self) -> &'static str {
        match self {
            SortBy::Created => "Newest",
            SortBy::LastUsed => "Recently used",
            SortBy::MostUsed => "Most used",
            SortBy::Title => "A–Z",
        }
    }
}

/// How a prompt was used. Kept per event so stats can split them later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseKind {
    Copy,
    Paste,
}

impl UseKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            UseKind::Copy => "copy",
            UseKind::Paste => "paste",
        }
    }
}

/// The fill-in blanks in a prompt, in the order they first appear: `{{language}}` gives
/// `language`. Names are trimmed, and a name that repeats is listed once. Braces that hold
/// nothing, or run across lines, aren't blanks.
pub fn blanks(body: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (_, name) in blank_spans(body) {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// `body` with every blank swapped for its value. Blanks without a value stay as written.
pub fn fill_blanks(body: &str, values: &[(String, String)]) -> String {
    let mut out = String::with_capacity(body.len());
    let mut last = 0;
    for (range, name) in blank_spans(body) {
        if let Some((_, v)) = values.iter().find(|(n, _)| n == name) {
            out.push_str(&body[last..range.start]);
            out.push_str(v);
            last = range.end;
        }
    }
    out.push_str(&body[last..]);
    out
}

/// Each `{{ name }}` with its byte range and trimmed name.
fn blank_spans(body: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(mut open) = body[at..].find("{{").map(|i| at + i) {
        // `{{{x}}}`: the blank is the innermost pair, so the extra braces stay as text.
        while body[open + 2..].starts_with('{') {
            open += 1;
        }
        let Some(close) = body[open + 2..].find("}}").map(|i| open + 2 + i) else { break };
        let inner = &body[open + 2..close];
        // A stray `{{` before the real one: start again at the later `{{`.
        if let Some(again) = inner.rfind("{{") {
            at = open + 2 + again;
            continue;
        }
        let name = inner.trim();
        if !name.is_empty() && !inner.contains('\n') {
            spans.push((open..close + 2, name));
        }
        at = close + 2;
    }
    spans
}

/// First non-empty line of `body`, trimmed and cut to 60 characters.
pub fn derive_title(body: &str) -> String {
    const MAX: usize = 60;
    let line = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Untitled prompt");
    if line.chars().count() <= MAX {
        return line.to_owned();
    }
    let cut: String = line.chars().take(MAX - 1).collect();
    // Prefer to stop at the last space so the title doesn't end mid-word.
    let cut = match cut.rfind(' ') {
        Some(i) if i >= MAX / 2 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end().trim_end_matches([',', ';', ':', '.']))
}

/// Lowercase, trimmed, no leading `#`, inner whitespace as `-`. Empty tags are dropped (None).
pub fn normalize_tag(raw: &str) -> Option<String> {
    let t = raw.trim().trim_start_matches('#').trim();
    if t.is_empty() {
        return None;
    }
    let joined = t.split_whitespace().collect::<Vec<_>>().join("-");
    Some(joined.to_lowercase())
}

/// Normalise, dedupe and sort a tag list.
pub fn normalize_tags<I, S>(raw: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut tags: Vec<String> = raw.into_iter().filter_map(|t| normalize_tag(t.as_ref())).collect();
    tags.sort();
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_first_non_empty_line() {
        assert_eq!(derive_title("\n\n  Review this PR  \nmore"), "Review this PR");
        assert_eq!(derive_title("   "), "Untitled prompt");
    }

    #[test]
    fn long_titles_are_cut_on_a_char_boundary() {
        let t = derive_title(&"é".repeat(100));
        assert_eq!(t.chars().count(), 60);
        assert!(t.ends_with('…'));
    }

    fn prompt(title: &str, body: &str) -> Prompt {
        Prompt {
            id: 1,
            title: title.into(),
            body: body.into(),
            tags: vec![],
            source_app: None,
            source_bundle: None,
            created_at: 0,
            updated_at: 0,
            last_used_at: None,
            use_count: 0,
            pinned: false,
        }
    }

    #[test]
    fn preview_skips_what_the_title_shows() {
        assert_eq!(prompt("One line", "One line").preview(), "");
        assert_eq!(prompt("First", "First\n\n second  line").preview(), "second line");
        assert_eq!(prompt("Custom", "Body text").preview(), "Body text");
        let long = "word ".repeat(30);
        let p = prompt(&derive_title(&long), &long);
        assert!(p.preview().starts_with('…'));
    }

    #[test]
    fn tags_are_normalised() {
        assert_eq!(normalize_tag("  #Code Review "), Some("code-review".into()));
        assert_eq!(normalize_tag(" # "), None);
        assert_eq!(normalize_tags(["b", "A", "a", ""]), vec!["a".to_string(), "b".into()]);
    }

    #[test]
    fn blanks_are_found_once_in_order() {
        assert_eq!(blanks("Review this {{language}} code for {{ focus }}. Use {{language}}."), vec!["language".to_string(), "focus".into()]);
        assert!(blanks("No blanks, {{ }} or {{two\nlines}} or {single}").is_empty());
        assert_eq!(blanks("{{{x}}}"), vec!["x".to_string()]);
    }

    #[test]
    fn blanks_are_filled() {
        let values = vec![("language".to_string(), "Rust".to_string())];
        assert_eq!(fill_blanks("Review {{language}} and {{ language }}, not {{other}}.", &values), "Review Rust and Rust, not {{other}}.");
        assert_eq!(fill_blanks("{{{x}}}", &[("x".into(), "1".into())]), "{1}");
    }
}
