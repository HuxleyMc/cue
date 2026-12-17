//! SQLite storage: one local file, no account, no sync.
//!
//! Schema (version 1):
//! - `prompts`: one row per saved prompt, with `use_count` and `last_used_at` kept up to date
//!   so lists sort without a join.
//! - `tags` / `prompt_tags`: many-to-many tags.
//! - `uses`: one row per copy or paste, for stats over time.
//!
//! Version 2 adds `prompts.source_bundle` and `app_icons`: one small icon per source app,
//! saved at capture time so the library can show where each prompt came from.
//!
//! Version 3 adds `prompt_versions` (the wording a prompt had before each change, newest 50
//! kept) and `settings` (small key/value preferences such as shortcuts).

use std::fmt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{AppIcon, Millis, NewPrompt, Prompt, SortBy, UseKind, derive_title, normalize_tags};

const SCHEMA_VERSION: i32 = 3;

/// Earlier versions kept per prompt; older ones are dropped.
pub const MAX_VERSIONS: usize = 50;

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// The body was empty or only whitespace.
    EmptyPrompt,
    NotFound(i64),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "database error: {e}"),
            StoreError::Io(e) => write!(f, "file error: {e}"),
            StoreError::EmptyPrompt => f.write_str("there's no text to save"),
            StoreError::NotFound(id) => write!(f, "prompt {id} no longer exists"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sqlite(e)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddOutcome {
    Added(i64),
    /// The same text was already saved; nothing new was written.
    Duplicate(i64),
}

impl AddOutcome {
    pub fn id(self) -> i64 {
        match self {
            AddOutcome::Added(id) | AddOutcome::Duplicate(id) => id,
        }
    }
}

/// Filters for the library list. Text search here is a plain substring filter; the
/// quick-find popup uses [`crate::search::rank`] instead.
#[derive(Clone, Debug, Default)]
pub struct ListQuery {
    pub tag: Option<String>,
    /// Only prompts saved from this app (by name).
    pub app: Option<String>,
    pub text: Option<String>,
    pub sort: SortBy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagCount {
    pub tag: String,
    pub count: u32,
}

/// A source app with how many prompts came from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppCount {
    pub name: String,
    /// The most recent bundle id seen for this app, for its icon.
    pub bundle: Option<String>,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyUses {
    /// Days since the Unix epoch in the caller's local time.
    pub day: i64,
    pub uses: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    pub prompts: u32,
    pub never_used: u32,
    pub total_uses: u32,
    pub uses_last_7_days: u32,
    /// Most used prompts, highest first: (id, title, use count). Up to five.
    pub top: Vec<(i64, String, u32)>,
    /// One entry per day for the last 14 days, oldest first, zero-filled.
    pub daily: Vec<DailyUses>,
}

/// The wording a prompt had before a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub id: i64,
    pub title: String,
    pub body: String,
    /// When this wording was last saved, before it was replaced.
    pub saved_at: Millis,
}

pub struct Store {
    pub(crate) conn: Connection,
}

/// `~/Library/Application Support/Cue/prompts.db` on macOS, the XDG data dir on Linux,
/// `%APPDATA%\Cue\prompts.db` on Windows.
pub fn default_db_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"))
    };
    base.join("Cue").join("prompts.db")
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        let version: i32 = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version < 1 {
            self.conn.execute_batch(
                "BEGIN;
                 CREATE TABLE prompts (
                     id           INTEGER PRIMARY KEY,
                     title        TEXT NOT NULL,
                     body         TEXT NOT NULL,
                     source_app   TEXT,
                     created_at   INTEGER NOT NULL,
                     updated_at   INTEGER NOT NULL,
                     last_used_at INTEGER,
                     use_count    INTEGER NOT NULL DEFAULT 0,
                     pinned       INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE UNIQUE INDEX prompts_body ON prompts(body);
                 CREATE TABLE tags (
                     id   INTEGER PRIMARY KEY,
                     name TEXT NOT NULL UNIQUE
                 );
                 CREATE TABLE prompt_tags (
                     prompt_id INTEGER NOT NULL REFERENCES prompts(id) ON DELETE CASCADE,
                     tag_id    INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                     PRIMARY KEY (prompt_id, tag_id)
                 );
                 CREATE TABLE uses (
                     id        INTEGER PRIMARY KEY,
                     prompt_id INTEGER NOT NULL REFERENCES prompts(id) ON DELETE CASCADE,
                     used_at   INTEGER NOT NULL,
                     kind      TEXT NOT NULL
                 );
                 CREATE INDEX uses_time ON uses(used_at);
                 COMMIT;",
            )?;
        }
        if version < 2 {
            self.conn.execute_batch(
                "BEGIN;
                 ALTER TABLE prompts ADD COLUMN source_bundle TEXT;
                 CREATE TABLE app_icons (
                     bundle_id  TEXT PRIMARY KEY,
                     width      INTEGER NOT NULL,
                     height     INTEGER NOT NULL,
                     rgba       BLOB NOT NULL,
                     updated_at INTEGER NOT NULL
                 );
                 COMMIT;",
            )?;
        }
        if version < 3 {
            self.conn.execute_batch(
                "BEGIN;
                 CREATE TABLE prompt_versions (
                     id        INTEGER PRIMARY KEY,
                     prompt_id INTEGER NOT NULL REFERENCES prompts(id) ON DELETE CASCADE,
                     title     TEXT NOT NULL,
                     body      TEXT NOT NULL,
                     saved_at  INTEGER NOT NULL
                 );
                 CREATE INDEX prompt_versions_prompt ON prompt_versions(prompt_id, saved_at);
                 CREATE TABLE settings (
                     key   TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );
                 COMMIT;",
            )?;
        }
        self.conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(())
    }

    /// Save new text. Identical text (after trimming) returns the existing prompt instead.
    pub fn add(&mut self, new: NewPrompt, now: Millis) -> Result<AddOutcome> {
        let body = new.body.trim().to_owned();
        if body.is_empty() {
            return Err(StoreError::EmptyPrompt);
        }
        let existing: Option<i64> =
            self.conn.query_row("SELECT id FROM prompts WHERE body = ?1", [&body], |r| r.get(0)).optional()?;
        if let Some(id) = existing {
            return Ok(AddOutcome::Duplicate(id));
        }
        let title = new.title.filter(|t| !t.trim().is_empty()).map(|t| t.trim().to_owned()).unwrap_or_else(|| derive_title(&body));
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO prompts (title, body, source_app, source_bundle, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![title, body, clean(new.source_app), clean(new.source_bundle), now],
        )?;
        let id = tx.last_insert_rowid();
        write_tags(&tx, id, &normalize_tags(&new.tags))?;
        tx.commit()?;
        Ok(AddOutcome::Added(id))
    }

    pub fn get(&self, id: i64) -> Result<Prompt> {
        let mut p = self
            .conn
            .query_row(&format!("{SELECT_PROMPT} WHERE p.id = ?1"), [id], row_to_prompt)
            .optional()?
            .ok_or(StoreError::NotFound(id))?;
        p.tags = self.tags_of(id)?;
        Ok(p)
    }

    /// Change a prompt's title and body. When either changes, the wording it had before is kept
    /// as an earlier version (see [`Store::versions`]).
    pub fn update(&mut self, id: i64, title: &str, body: &str, now: Millis) -> Result<()> {
        let body = body.trim();
        if body.is_empty() {
            return Err(StoreError::EmptyPrompt);
        }
        let title = if title.trim().is_empty() { derive_title(body) } else { title.trim().to_owned() };
        let tx = self.conn.transaction()?;
        let (old_title, old_body): (String, String) = tx
            .query_row("SELECT title, body FROM prompts WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or(StoreError::NotFound(id))?;
        if old_title == title && old_body == body {
            return Ok(());
        }
        let updated_at: Millis = tx.query_row("SELECT updated_at FROM prompts WHERE id = ?1", [id], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO prompt_versions (prompt_id, title, body, saved_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, old_title, old_body, updated_at],
        )?;
        tx.execute(
            "DELETE FROM prompt_versions WHERE prompt_id = ?1 AND id NOT IN
               (SELECT id FROM prompt_versions WHERE prompt_id = ?1 ORDER BY saved_at DESC, id DESC LIMIT ?2)",
            params![id, MAX_VERSIONS as i64],
        )?;
        tx.execute("UPDATE prompts SET title = ?2, body = ?3, updated_at = ?4 WHERE id = ?1", params![id, title, body, now])?;
        tx.commit()?;
        Ok(())
    }

    /// Earlier versions of a prompt, newest first.
    pub fn versions(&self, id: i64) -> Result<Vec<Version>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, body, saved_at FROM prompt_versions WHERE prompt_id = ?1 ORDER BY saved_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([id], |r| Ok(Version { id: r.get(0)?, title: r.get(1)?, body: r.get(2)?, saved_at: r.get(3)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Put an earlier version back. The wording it replaces is kept as a version too, so a
    /// restore can be undone the same way.
    pub fn restore_version(&mut self, id: i64, version_id: i64, now: Millis) -> Result<()> {
        let (title, body): (String, String) = self
            .conn
            .query_row("SELECT title, body FROM prompt_versions WHERE id = ?1 AND prompt_id = ?2", params![version_id, id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or(StoreError::NotFound(version_id))?;
        self.update(id, &title, &body, now)
    }

    /// A saved preference, if set.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn set_tags<S: AsRef<str>>(&mut self, id: i64, tags: &[S]) -> Result<()> {
        let tx = self.conn.transaction()?;
        if tx.query_row("SELECT 1 FROM prompts WHERE id = ?1", [id], |_| Ok(())).optional()?.is_none() {
            return Err(StoreError::NotFound(id));
        }
        tx.execute("DELETE FROM prompt_tags WHERE prompt_id = ?1", [id])?;
        write_tags(&tx, id, &normalize_tags(tags))?;
        tx.execute("DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM prompt_tags)", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_pinned(&mut self, id: i64, pinned: bool) -> Result<()> {
        let n = self.conn.execute("UPDATE prompts SET pinned = ?2 WHERE id = ?1", params![id, pinned])?;
        if n == 0 { Err(StoreError::NotFound(id)) } else { Ok(()) }
    }

    pub fn delete(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let n = tx.execute("DELETE FROM prompts WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM prompt_tags)", [])?;
        tx.commit()?;
        if n == 0 { Err(StoreError::NotFound(id)) } else { Ok(()) }
    }

    /// Count one copy or paste.
    pub fn record_use(&mut self, id: i64, kind: UseKind, now: Millis) -> Result<()> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE prompts SET use_count = use_count + 1, last_used_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        tx.execute("INSERT INTO uses (prompt_id, used_at, kind) VALUES (?1, ?2, ?3)", params![id, now, kind.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// Every prompt with its tags, unfiltered, newest first. Used by quick-find.
    pub fn all(&self) -> Result<Vec<Prompt>> {
        self.list(&ListQuery::default())
    }

    pub fn list(&self, q: &ListQuery) -> Result<Vec<Prompt>> {
        let order = match q.sort {
            SortBy::Created => "p.pinned DESC, p.created_at DESC, p.id DESC",
            SortBy::LastUsed => "p.pinned DESC, p.last_used_at IS NULL, p.last_used_at DESC, p.created_at DESC",
            SortBy::MostUsed => "p.pinned DESC, p.use_count DESC, p.last_used_at DESC, p.created_at DESC",
            SortBy::Title => "p.pinned DESC, p.title COLLATE NOCASE ASC, p.id ASC",
        };
        let tag = q.tag.as_deref().and_then(crate::model::normalize_tag);
        let app = q.app.as_deref().map(str::trim).filter(|a| !a.is_empty());
        let text = q.text.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(|t| format!("%{}%", escape_like(t)));
        let sql = format!(
            "{SELECT_PROMPT}
             WHERE (?1 IS NULL OR p.id IN (SELECT pt.prompt_id FROM prompt_tags pt JOIN tags t ON t.id = pt.tag_id WHERE t.name = ?1))
               AND (?2 IS NULL OR p.title LIKE ?2 ESCAPE '\\' OR p.body LIKE ?2 ESCAPE '\\')
               AND (?3 IS NULL OR p.source_app = ?3)
             ORDER BY {order}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut prompts = stmt.query_map(params![tag, text, app], row_to_prompt)?.collect::<rusqlite::Result<Vec<_>>>()?;
        let all_tags = self.tag_map()?;
        for p in &mut prompts {
            if let Some(t) = all_tags.get(&p.id) {
                p.tags = t.clone();
            }
        }
        Ok(prompts)
    }

    /// Every tag in use with how many prompts carry it, A to Z.
    pub fn tags(&self) -> Result<Vec<TagCount>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name, COUNT(*) FROM tags t JOIN prompt_tags pt ON pt.tag_id = t.id GROUP BY t.id ORDER BY t.name",
        )?;
        let rows = stmt.query_map([], |r| Ok(TagCount { tag: r.get(0)?, count: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every source app with its prompt count, most prompts first.
    pub fn apps(&self) -> Result<Vec<AppCount>> {
        let mut stmt = self.conn.prepare(
            "SELECT source_app, COUNT(*),
                    (SELECT q.source_bundle FROM prompts q WHERE q.source_app = p.source_app AND q.source_bundle IS NOT NULL
                     ORDER BY q.created_at DESC LIMIT 1)
             FROM prompts p WHERE source_app IS NOT NULL GROUP BY source_app ORDER BY COUNT(*) DESC, source_app COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| Ok(AppCount { name: r.get(0)?, count: r.get(1)?, bundle: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Store or replace the icon for an app bundle.
    pub fn save_app_icon(&mut self, bundle_id: &str, icon: &AppIcon, now: Millis) -> Result<()> {
        self.conn.execute(
            "INSERT INTO app_icons (bundle_id, width, height, rgba, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(bundle_id) DO UPDATE SET width = ?2, height = ?3, rgba = ?4, updated_at = ?5",
            params![bundle_id, icon.width, icon.height, icon.rgba, now],
        )?;
        Ok(())
    }

    /// Every saved app icon by bundle id.
    pub fn app_icons(&self) -> Result<std::collections::HashMap<String, AppIcon>> {
        let mut stmt = self.conn.prepare("SELECT bundle_id, width, height, rgba FROM app_icons")?;
        let mut map = std::collections::HashMap::new();
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?, r.get::<_, u32>(2)?, r.get::<_, Vec<u8>>(3)?)))? {
            let (id, w, h, rgba) = row?;
            if let Some(icon) = AppIcon::new(w, h, rgba) {
                map.insert(id, icon);
            }
        }
        Ok(map)
    }

    /// Library stats. `utc_offset_secs` places day boundaries in the user's local time.
    pub fn stats(&self, now: Millis, utc_offset_secs: i32) -> Result<Stats> {
        let (prompts, never_used, total_uses): (u32, u32, u32) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(use_count = 0), 0), COALESCE(SUM(use_count), 0) FROM prompts",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let week_ago = now - 7 * DAY_MS;
        let uses_last_7_days: u32 = self.conn.query_row("SELECT COUNT(*) FROM uses WHERE used_at >= ?1", [week_ago], |r| r.get(0))?;
        let mut stmt = self.conn.prepare(
            "SELECT id, title, use_count FROM prompts WHERE use_count > 0 ORDER BY use_count DESC, last_used_at DESC LIMIT 5",
        )?;
        let top = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;

        let offset = utc_offset_secs as i64 * 1000;
        let today = (now + offset).div_euclid(DAY_MS);
        let first = today - 13;
        let mut daily: Vec<DailyUses> = (first..=today).map(|day| DailyUses { day, uses: 0 }).collect();
        let mut stmt = self.conn.prepare(
            "SELECT (used_at + ?1) / 86400000 AS day, COUNT(*) FROM uses WHERE used_at + ?1 >= ?2 GROUP BY day",
        )?;
        let rows = stmt.query_map(params![offset, first * DAY_MS], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?)))?;
        for row in rows {
            let (day, uses) = row?;
            if let Some(slot) = daily.iter_mut().find(|d| d.day == day) {
                slot.uses = uses;
            }
        }
        Ok(Stats { prompts, never_used, total_uses, uses_last_7_days, top, daily })
    }

    fn tags_of(&self, id: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name FROM tags t JOIN prompt_tags pt ON pt.tag_id = t.id WHERE pt.prompt_id = ?1 ORDER BY t.name",
        )?;
        let rows = stmt.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn tag_map(&self) -> Result<std::collections::HashMap<i64, Vec<String>>> {
        let mut stmt = self.conn.prepare(
            "SELECT pt.prompt_id, t.name FROM prompt_tags pt JOIN tags t ON t.id = pt.tag_id ORDER BY t.name",
        )?;
        let mut map: std::collections::HashMap<i64, Vec<String>> = Default::default();
        for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, tag) = row?;
            map.entry(id).or_default().push(tag);
        }
        Ok(map)
    }
}

const DAY_MS: i64 = 86_400_000;

const SELECT_PROMPT: &str =
    "SELECT p.id, p.title, p.body, p.source_app, p.created_at, p.updated_at, p.last_used_at, p.use_count, p.pinned, p.source_bundle FROM prompts p";

fn row_to_prompt(r: &rusqlite::Row<'_>) -> rusqlite::Result<Prompt> {
    Ok(Prompt {
        id: r.get(0)?,
        title: r.get(1)?,
        body: r.get(2)?,
        tags: Vec::new(),
        source_app: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
        last_used_at: r.get(6)?,
        use_count: r.get(7)?,
        pinned: r.get(8)?,
        source_bundle: r.get(9)?,
    })
}

pub(crate) fn clean(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

pub(crate) fn write_tags(tx: &rusqlite::Transaction<'_>, id: i64, tags: &[String]) -> Result<()> {
    for tag in tags {
        tx.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [tag])?;
        tx.execute(
            "INSERT OR IGNORE INTO prompt_tags (prompt_id, tag_id) SELECT ?1, id FROM tags WHERE name = ?2",
            params![id, tag],
        )?;
    }
    Ok(())
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: Millis = 1_765_000_000_000;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn add(s: &mut Store, body: &str, tags: &[&str], at: Millis) -> i64 {
        let new = NewPrompt { body: body.into(), tags: tags.iter().map(|t| t.to_string()).collect(), ..Default::default() };
        s.add(new, at).unwrap().id()
    }

    #[test]
    fn add_derives_title_and_trims() {
        let mut s = store();
        let id = add(&mut s, "  Review this diff\nbe strict  ", &["Code Review"], T0);
        let p = s.get(id).unwrap();
        assert_eq!(p.title, "Review this diff");
        assert_eq!(p.body, "Review this diff\nbe strict");
        assert_eq!(p.tags, vec!["code-review"]);
        assert_eq!(p.use_count, 0);
    }

    #[test]
    fn duplicates_and_empty_text_are_refused() {
        let mut s = store();
        let id = add(&mut s, "same", &[], T0);
        assert_eq!(s.add(NewPrompt::from_text(" same \n"), T0).unwrap(), AddOutcome::Duplicate(id));
        assert!(matches!(s.add(NewPrompt::from_text("  \n "), T0), Err(StoreError::EmptyPrompt)));
        assert_eq!(s.all().unwrap().len(), 1);
    }

    #[test]
    fn list_filters_by_tag_and_text_and_sorts() {
        let mut s = store();
        let a = add(&mut s, "Alpha android prompt", &["android"], T0);
        let b = add(&mut s, "Beta rust prompt", &["rust"], T0 + 1);
        let c = add(&mut s, "Charlie 100% android", &["android", "rust"], T0 + 2);
        s.record_use(a, UseKind::Copy, T0 + 10).unwrap();
        s.record_use(a, UseKind::Paste, T0 + 11).unwrap();
        s.record_use(b, UseKind::Copy, T0 + 12).unwrap();

        let ids = |q: ListQuery| s.list(&q).unwrap().iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(ListQuery::default()), vec![c, b, a]);
        assert_eq!(ids(ListQuery { tag: Some("#Android".into()), ..Default::default() }), vec![c, a]);
        assert_eq!(ids(ListQuery { sort: SortBy::MostUsed, ..Default::default() }), vec![a, b, c]);
        assert_eq!(ids(ListQuery { sort: SortBy::LastUsed, ..Default::default() }), vec![b, a, c]);
        assert_eq!(ids(ListQuery { sort: SortBy::Title, ..Default::default() }), vec![a, b, c]);
        assert_eq!(ids(ListQuery { text: Some("100%".into()), ..Default::default() }), vec![c]);
        assert_eq!(ids(ListQuery { text: Some("%".into()), ..Default::default() }), vec![c]);
    }

    #[test]
    fn pinned_prompts_come_first() {
        let mut s = store();
        let a = add(&mut s, "old", &[], T0);
        let b = add(&mut s, "new", &[], T0 + 1);
        s.set_pinned(a, true).unwrap();
        let ids: Vec<_> = s.all().unwrap().iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![a, b]);
    }

    #[test]
    fn tags_are_replaced_and_unused_tags_disappear() {
        let mut s = store();
        let id = add(&mut s, "x", &["one", "two"], T0);
        s.set_tags(id, &["two", "Three"]).unwrap();
        assert_eq!(s.get(id).unwrap().tags, vec!["three", "two"]);
        let names: Vec<_> = s.tags().unwrap().into_iter().map(|t| t.tag).collect();
        assert_eq!(names, vec!["three", "two"]);
        s.delete(id).unwrap();
        assert!(s.tags().unwrap().is_empty());
        assert!(matches!(s.get(id), Err(StoreError::NotFound(_))));
    }

    #[test]
    fn update_keeps_or_derives_title() {
        let mut s = store();
        let id = add(&mut s, "first", &[], T0);
        s.update(id, "", "Second line one\nmore", T0 + 5).unwrap();
        let p = s.get(id).unwrap();
        assert_eq!((p.title.as_str(), p.updated_at), ("Second line one", T0 + 5));
        s.update(id, " Custom ", "body", T0 + 6).unwrap();
        assert_eq!(s.get(id).unwrap().title, "Custom");
    }

    #[test]
    fn stats_count_uses_by_local_day() {
        let mut s = store();
        let a = add(&mut s, "a", &[], T0);
        let _b = add(&mut s, "b", &[], T0);
        let now = T0 + 20 * DAY_MS;
        s.record_use(a, UseKind::Copy, now - 3 * DAY_MS).unwrap();
        s.record_use(a, UseKind::Copy, now).unwrap();
        s.record_use(a, UseKind::Paste, now - 30 * DAY_MS).unwrap();
        let st = s.stats(now, 10 * 3600).unwrap();
        assert_eq!((st.prompts, st.never_used, st.total_uses, st.uses_last_7_days), (2, 1, 3, 2));
        assert_eq!(st.top, vec![(a, "a".to_string(), 3)]);
        assert_eq!(st.daily.len(), 14);
        assert_eq!(st.daily.last().unwrap().uses, 1);
        assert_eq!(st.daily.iter().map(|d| d.uses).sum::<u32>(), 2);
    }

    #[test]
    fn source_apps_are_listed_filtered_and_keep_icons() {
        let mut s = store();
        let from = |app: &str, bundle: &str| NewPrompt {
            source_app: Some(app.into()),
            source_bundle: Some(bundle.into()),
            ..Default::default()
        };
        let a = s.add(NewPrompt { body: "one".into(), ..from("Slack", "com.tinyspeck.slackmacgap") }, T0).unwrap().id();
        s.add(NewPrompt { body: "two".into(), ..from("Slack", "com.tinyspeck.slackmacgap") }, T0 + 1).unwrap();
        let c = s.add(NewPrompt { body: "three".into(), ..from("Zed", "dev.zed.Zed") }, T0 + 2).unwrap().id();
        add(&mut s, "four", &[], T0 + 3);

        let apps = s.apps().unwrap();
        assert_eq!(apps.iter().map(|a| (a.name.as_str(), a.count)).collect::<Vec<_>>(), vec![("Slack", 2), ("Zed", 1)]);
        assert_eq!(apps[1].bundle.as_deref(), Some("dev.zed.Zed"));
        assert_eq!(s.get(a).unwrap().source_bundle.as_deref(), Some("com.tinyspeck.slackmacgap"));
        let zed: Vec<_> = s.list(&ListQuery { app: Some("Zed".into()), ..Default::default() }).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(zed, vec![c]);

        let icon = AppIcon::new(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        s.save_app_icon("dev.zed.Zed", &icon, T0).unwrap();
        s.save_app_icon("dev.zed.Zed", &icon, T0 + 1).unwrap();
        assert_eq!(s.app_icons().unwrap().get("dev.zed.Zed"), Some(&icon));
        assert!(AppIcon::new(2, 2, vec![0; 3]).is_none());
    }

    #[test]
    fn version_1_files_are_upgraded() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE prompts (id INTEGER PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, source_app TEXT,
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, last_used_at INTEGER,
                 use_count INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0);
             CREATE UNIQUE INDEX prompts_body ON prompts(body);
             CREATE TABLE tags (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
             CREATE TABLE prompt_tags (prompt_id INTEGER NOT NULL, tag_id INTEGER NOT NULL, PRIMARY KEY (prompt_id, tag_id));
             CREATE TABLE uses (id INTEGER PRIMARY KEY, prompt_id INTEGER NOT NULL, used_at INTEGER NOT NULL, kind TEXT NOT NULL);
             INSERT INTO prompts (title, body, source_app, created_at, updated_at) VALUES ('old', 'old', 'Notes', 1, 1);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        let s = Store::init(conn).unwrap();
        let p = &s.all().unwrap()[0];
        assert_eq!((p.body.as_str(), p.source_app.as_deref(), p.source_bundle.as_deref()), ("old", Some("Notes"), None));
        assert_eq!(s.apps().unwrap()[0].name, "Notes");
    }

    #[test]
    fn data_survives_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("cue-test-{}", std::process::id()));
        let path = dir.join("prompts.db");
        {
            let mut s = Store::open(&path).unwrap();
            add(&mut s, "kept", &["t"], T0);
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.all().unwrap()[0].tags, vec!["t"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn edits_keep_earlier_versions_and_restore_them() {
        let mut s = Store::open_in_memory().unwrap();
        let id = s.add(NewPrompt::from_text("First wording"), 1_000).unwrap().id();
        s.update(id, "", "First wording", 1_500).unwrap();
        assert!(s.versions(id).unwrap().is_empty(), "no change, no version");
        s.update(id, "", "Second wording", 2_000).unwrap();
        s.update(id, "Custom", "Third wording", 3_000).unwrap();
        let v = s.versions(id).unwrap();
        assert_eq!(v.iter().map(|v| v.body.as_str()).collect::<Vec<_>>(), ["Second wording", "First wording"]);
        assert_eq!(v[1].saved_at, 1_000);
        s.restore_version(id, v[1].id, 4_000).unwrap();
        assert_eq!(s.get(id).unwrap().body, "First wording");
        assert_eq!(s.versions(id).unwrap()[0].body, "Third wording");
        for i in 0..60 {
            s.update(id, "", &format!("Wording {i}"), 5_000 + i).unwrap();
        }
        assert_eq!(s.versions(id).unwrap().len(), MAX_VERSIONS);
        s.delete(id).unwrap();
        assert!(s.versions(id).unwrap().is_empty());
    }

    #[test]
    fn settings_are_kept() {
        let mut s = Store::open_in_memory().unwrap();
        assert_eq!(s.setting("find_shortcut").unwrap(), None);
        s.set_setting("find_shortcut", "ctrl+alt+space").unwrap();
        s.set_setting("find_shortcut", "cmd+shift+p").unwrap();
        assert_eq!(s.setting("find_shortcut").unwrap().as_deref(), Some("cmd+shift+p"));
    }
}
