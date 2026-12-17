//! Moving prompts in and out as one JSON file, for backups or another Mac.
//!
//! The file holds every prompt with its tags, source app, pin, use count and earlier versions.
//! Day-by-day use history and app icons stay behind. Importing skips any prompt whose text is
//! already saved, so importing the same file twice adds nothing.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::model::{Millis, derive_title, normalize_tags};
use crate::store::{MAX_VERSIONS, Result, Store, StoreError, clean, write_tags};

/// Written in every export so a later Cue can tell old files apart.
pub const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ExportFile {
    app: String,
    format: u32,
    exported_at: Millis,
    prompts: Vec<ExportPrompt>,
}

#[derive(Serialize, Deserialize)]
struct ExportPrompt {
    title: String,
    body: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_bundle: Option<String>,
    #[serde(default)]
    created_at: Option<Millis>,
    #[serde(default)]
    updated_at: Option<Millis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_used_at: Option<Millis>,
    #[serde(default)]
    use_count: u32,
    #[serde(default)]
    pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<ExportVersion>,
}

#[derive(Serialize, Deserialize)]
struct ExportVersion {
    title: String,
    body: String,
    saved_at: Millis,
}

/// What an import did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: u32,
    /// Already saved (same text), so left alone.
    pub skipped: u32,
}

#[derive(Debug)]
pub enum ImportError {
    /// Not JSON, or not a Cue export.
    Format(String),
    Store(StoreError),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Format(e) => write!(f, "that file isn't a Cue export ({e})"),
            ImportError::Store(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<StoreError> for ImportError {
    fn from(e: StoreError) -> Self {
        ImportError::Store(e)
    }
}

impl From<rusqlite::Error> for ImportError {
    fn from(e: rusqlite::Error) -> Self {
        ImportError::Store(StoreError::Sqlite(e))
    }
}

impl Store {
    /// Every prompt as pretty-printed JSON, oldest first. Returns the text and the count.
    pub fn export_json(&self, now: Millis) -> Result<(String, usize)> {
        let mut prompts = self.all()?;
        prompts.sort_by_key(|p| (p.created_at, p.id));
        let mut out = Vec::with_capacity(prompts.len());
        for p in prompts {
            let versions = self
                .versions(p.id)?
                .into_iter()
                .map(|v| ExportVersion { title: v.title, body: v.body, saved_at: v.saved_at })
                .collect();
            out.push(ExportPrompt {
                title: p.title,
                body: p.body,
                tags: p.tags,
                source_app: p.source_app,
                source_bundle: p.source_bundle,
                created_at: Some(p.created_at),
                updated_at: Some(p.updated_at),
                last_used_at: p.last_used_at,
                use_count: p.use_count,
                pinned: p.pinned,
                versions,
            });
        }
        let count = out.len();
        let file = ExportFile { app: "Cue".into(), format: FORMAT_VERSION, exported_at: now, prompts: out };
        let json = serde_json::to_string_pretty(&file).expect("plain data always serializes");
        Ok((json, count))
    }

    /// Add the prompts in a Cue export. Prompts whose text is already saved are skipped.
    pub fn import_json(&mut self, json: &str, now: Millis) -> std::result::Result<ImportSummary, ImportError> {
        let file: ExportFile = serde_json::from_str(json).map_err(|e| ImportError::Format(e.to_string()))?;
        if file.app != "Cue" {
            return Err(ImportError::Format(format!("it says it's from {}", file.app)));
        }
        let mut summary = ImportSummary::default();
        let tx = self.conn.transaction()?;
        for p in file.prompts {
            let body = p.body.trim().to_owned();
            if body.is_empty() {
                continue;
            }
            let exists = tx.query_row("SELECT 1 FROM prompts WHERE body = ?1", [&body], |_| Ok(())).map(|_| true).or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(false),
                e => Err(e),
            })?;
            if exists {
                summary.skipped += 1;
                continue;
            }
            let title = if p.title.trim().is_empty() { derive_title(&body) } else { p.title.trim().to_owned() };
            let created = p.created_at.unwrap_or(now);
            tx.execute(
                "INSERT INTO prompts (title, body, source_app, source_bundle, created_at, updated_at, last_used_at, use_count, pinned)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![title, body, clean(p.source_app), clean(p.source_bundle), created, p.updated_at.unwrap_or(created), p.last_used_at, p.use_count, p.pinned],
            )?;
            let id = tx.last_insert_rowid();
            write_tags(&tx, id, &normalize_tags(&p.tags))?;
            let mut versions = p.versions;
            versions.sort_by_key(|v| std::cmp::Reverse(v.saved_at));
            for v in versions.into_iter().take(MAX_VERSIONS) {
                tx.execute(
                    "INSERT INTO prompt_versions (prompt_id, title, body, saved_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, v.title, v.body, v.saved_at],
                )?;
            }
            summary.added += 1;
        }
        tx.commit()?;
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use crate::model::NewPrompt;
    use crate::store::Store;

    #[test]
    fn export_then_import_round_trips_and_skips_duplicates() {
        let mut a = Store::open_in_memory().unwrap();
        let id = a.add(NewPrompt { body: "Explain {{topic}} simply".into(), tags: vec!["teach".into()], source_app: Some("Notes".into()), ..Default::default() }, 1_000).unwrap().id();
        a.update(id, "", "Explain {{topic}} to a beginner", 2_000).unwrap();
        a.set_pinned(id, true).unwrap();
        a.add(NewPrompt::from_text("Second"), 3_000).unwrap();
        let (json, count) = a.export_json(4_000).unwrap();
        assert_eq!(count, 2);

        let mut b = Store::open_in_memory().unwrap();
        b.add(NewPrompt::from_text("Second"), 5_000).unwrap();
        let summary = b.import_json(&json, 6_000).unwrap();
        assert_eq!((summary.added, summary.skipped), (1, 1));
        let p = b.all().unwrap().into_iter().find(|p| p.body.contains("beginner")).unwrap();
        assert!(p.pinned);
        assert_eq!(p.tags, vec!["teach".to_string()]);
        assert_eq!(p.source_app.as_deref(), Some("Notes"));
        assert_eq!(b.versions(p.id).unwrap()[0].body, "Explain {{topic}} simply");

        let again = b.import_json(&json, 7_000).unwrap();
        assert_eq!((again.added, again.skipped), (0, 2));
    }

    #[test]
    fn import_refuses_other_files() {
        let mut s = Store::open_in_memory().unwrap();
        assert!(s.import_json("not json", 0).is_err());
        assert!(s.import_json(r#"{"app":"Other","format":1,"exported_at":0,"prompts":[]}"#, 0).is_err());
    }
}
