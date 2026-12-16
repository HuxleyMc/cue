//! The UI-free half of Cue: the prompt model, SQLite storage, quick-find ranking and
//! usage stats. Everything here builds and tests on any platform.

pub mod model;
pub mod search;
pub mod store;

pub use model::{AppIcon, Millis, NewPrompt, Prompt, SortBy, UseKind, derive_title, normalize_tag, normalize_tags, now_millis};
pub use search::{match_score, rank};
pub use store::{AddOutcome, AppCount, DailyUses, ListQuery, Stats, Store, StoreError, TagCount, default_db_path};
