//! Update notices: once a day Cue asks GitHub for the newest release and, when it's newer than
//! this copy, shows a banner in the library and a line in the menu bar menu. Cue never updates
//! itself; the banner says how (Homebrew or the releases page).
//!
//! The check sends one HTTPS request to api.github.com with no data about you or your prompts.
//! Turn it off in Settings. It uses macOS's own curl, so Cue needs no HTTP or TLS library.

use std::process::Command;
use std::time::Duration;

/// This copy's version, from Cargo.toml.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "HuxleyMc/cue";
pub const RELEASES_URL: &str = "https://github.com/HuxleyMc/cue/releases";
/// The Homebrew command, fully named: plain `cue` is a different formula in homebrew-core.
pub const BREW_UPGRADE: &str = "brew upgrade --cask huxleymc/tap/cue";
/// How long between checks while Cue stays open.
pub const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Without the leading "v", such as "0.2.0".
    pub version: String,
    /// The release's page on GitHub.
    pub url: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    /// A newer release is out.
    Newer(Release),
    /// This copy is the newest.
    UpToDate,
    /// The check couldn't finish, such as when offline or before the repository is public.
    Failed(String),
}

/// Ask GitHub for the newest release. Blocks for up to 15 seconds, so call it off the main
/// thread.
pub fn check() -> Check {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let out = Command::new(curl())
        .args(["--fail", "--silent", "--show-error", "--location", "--max-time", "15"])
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["-H", &format!("User-Agent: Cue/{CURRENT}")])
        .arg(&url)
        .output();
    match out {
        Ok(out) if out.status.success() => match parse_latest(&String::from_utf8_lossy(&out.stdout)) {
            Some(r) if is_newer(&r.version, CURRENT) => Check::Newer(r),
            Some(_) => Check::UpToDate,
            None => Check::Failed("GitHub's answer had no version in it".into()),
        },
        Ok(out) => Check::Failed(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("curl: ").to_string()),
        Err(err) => Check::Failed(err.to_string()),
    }
}

fn curl() -> &'static str {
    if std::path::Path::new("/usr/bin/curl").exists() { "/usr/bin/curl" } else { "curl" }
}

/// Read `tag_name` and `html_url` from GitHub's latest-release answer.
pub fn parse_latest(json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    if v.get("draft").and_then(|d| d.as_bool()) == Some(true) || v.get("prerelease").and_then(|d| d.as_bool()) == Some(true) {
        return None;
    }
    let tag = v.get("tag_name")?.as_str()?;
    let version = tag.trim_start_matches('v').to_string();
    parts(&version)?;
    let url = v.get("html_url").and_then(|u| u.as_str()).filter(|u| u.starts_with("https://github.com/")).map(str::to_string).unwrap_or_else(|| format!("{RELEASES_URL}/tag/{tag}"));
    Some(Release { version, url })
}

/// "1.2.3" as numbers. None for anything else, including pre-release tags such as "1.2.3-beta".
fn parts(version: &str) -> Option<Vec<u64>> {
    let nums: Option<Vec<u64>> = version.split('.').map(|p| p.parse().ok()).collect();
    nums.filter(|n| !n.is_empty() && n.len() <= 4)
}

/// Whether `latest` is a later version than `current`. "0.10.0" is newer than "0.9.1".
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parts(latest), parts(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

/// Whether this copy came from the Homebrew cask, so the banner can offer `brew upgrade`.
pub fn installed_with_homebrew() -> bool {
    ["/opt/homebrew/Caskroom/cue", "/usr/local/Caskroom/cue"].iter().any(|p| std::path::Path::new(p).is_dir())
}

/// Open a web page in the default browser.
pub fn open_in_browser(url: &str) -> bool {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(opener).arg(url).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_by_number() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.1"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(is_newer("0.1.1", "0.1"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("0.2.0-beta", "0.1.0"));
        assert!(!is_newer("nightly", "0.1.0"));
    }

    #[test]
    fn reads_githubs_answer() {
        let json = r#"{"tag_name":"v0.2.0","html_url":"https://github.com/HuxleyMc/cue/releases/tag/v0.2.0","draft":false,"prerelease":false}"#;
        assert_eq!(parse_latest(json), Some(Release { version: "0.2.0".into(), url: "https://github.com/HuxleyMc/cue/releases/tag/v0.2.0".into() }));
        // A page somewhere else falls back to the release on GitHub.
        let odd = r#"{"tag_name":"0.3.1","html_url":"https://example.com/x"}"#;
        assert_eq!(parse_latest(odd).map(|r| r.url), Some("https://github.com/HuxleyMc/cue/releases/tag/0.3.1".into()));
        assert_eq!(parse_latest(r#"{"tag_name":"v0.4.0","prerelease":true}"#), None);
        assert_eq!(parse_latest(r#"{"message":"Not Found"}"#), None);
        assert_eq!(parse_latest("not json"), None);
    }
}
