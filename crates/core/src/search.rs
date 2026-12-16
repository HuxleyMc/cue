//! Ranking for the quick-find popup. Runs in memory over the whole library, which stays fast
//! for tens of thousands of prompts; SQLite FTS5 is the upgrade path if it ever doesn't.

use crate::model::{Millis, Prompt};

/// How well `query` matches `prompt`, or None when it doesn't match at all.
///
/// Every whitespace-separated query word must match the title, a tag or the body. A word
/// scores highest as a title word prefix, then as a tag, then anywhere in the title, then
/// as a loose in-order subsequence of the title, then as the source app's name, then anywhere
/// in the body.
pub fn match_score(query: &str, prompt: &Prompt) -> Option<f32> {
    let title = prompt.title.to_lowercase();
    let body = prompt.body.to_lowercase();
    let app = prompt.source_app.as_deref().unwrap_or("").to_lowercase();
    let mut total = 0.0;
    let mut words = 0;
    for word in query.split_whitespace() {
        let w = word.trim_start_matches('#').to_lowercase();
        if w.is_empty() {
            continue;
        }
        words += 1;
        let s = if title.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(&w)) {
            10.0
        } else if prompt.tags.iter().any(|t| t.starts_with(&w)) {
            8.0
        } else if title.contains(&w) {
            6.0
        } else if is_subsequence(&w, &title) {
            3.0
        } else if app.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(&w)) {
            2.5
        } else if body.contains(&w) {
            2.0
        } else {
            return None;
        };
        total += s;
    }
    if words == 0 {
        return Some(0.0);
    }
    Some(total / words as f32)
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut it = haystack.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// A small boost so frequently and recently used prompts float up among equal text matches.
fn usage_boost(prompt: &Prompt, now: Millis) -> f32 {
    let uses = (prompt.use_count as f32 + 1.0).ln();
    let recency = match prompt.last_used_at {
        Some(t) => {
            let days = ((now - t).max(0) as f32) / 86_400_000.0;
            1.0 / (1.0 + days / 7.0)
        }
        None => 0.0,
    };
    let pin = if prompt.pinned { 1.0 } else { 0.0 };
    uses * 0.6 + recency + pin
}

/// Indices into `prompts`, best match first. An empty query lists everything by usage and recency.
pub fn rank(prompts: &[Prompt], query: &str, now: Millis, limit: usize) -> Vec<usize> {
    let mut scored: Vec<(usize, f32)> = prompts
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match_score(query, p).map(|s| (i, s + usage_boost(p, now))))
        .collect();
    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| prompts[b.0].created_at.cmp(&prompts[a.0].created_at))
    });
    scored.into_iter().take(limit).map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: i64, title: &str, body: &str, tags: &[&str], uses: u32) -> Prompt {
        Prompt {
            id,
            title: title.into(),
            body: body.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            source_app: None,
            source_bundle: None,
            created_at: id,
            updated_at: id,
            last_used_at: None,
            use_count: uses,
            pinned: false,
        }
    }

    #[test]
    fn title_prefix_beats_body_match() {
        let ps = [p(1, "Summarise a thread", "review code", &[], 0), p(2, "Code review checklist", "", &[], 0)];
        assert_eq!(rank(&ps, "review", 0, 10), vec![1, 0]);
    }

    #[test]
    fn every_word_must_match() {
        let ps = [p(1, "Write tests", "for rust", &[], 0), p(2, "Write docs", "", &[], 0)];
        assert_eq!(rank(&ps, "write rust", 0, 10), vec![0]);
    }

    #[test]
    fn tags_match_with_or_without_hash() {
        let ps = [p(1, "Something", "", &["android"], 0), p(2, "Other", "", &[], 0)];
        assert_eq!(rank(&ps, "#andr", 0, 10), vec![0]);
        assert_eq!(rank(&ps, "andr", 0, 10), vec![0]);
    }

    #[test]
    fn usage_breaks_ties() {
        let ps = [p(1, "Fix bug", "", &[], 0), p(2, "Fix lint", "", &[], 9)];
        assert_eq!(rank(&ps, "fix", 0, 10), vec![1, 0]);
    }

    #[test]
    fn subsequence_matches_abbreviations() {
        let ps = [p(1, "Explain like I'm five", "", &[], 0)];
        assert_eq!(rank(&ps, "elif", 0, 10), vec![0]);
    }

    #[test]
    fn empty_query_lists_all_and_respects_limit() {
        let ps = [p(1, "a", "", &[], 0), p(2, "b", "", &[], 3), p(3, "c", "", &[], 0)];
        assert_eq!(rank(&ps, "", 0, 2), vec![1, 2]);
    }

    #[test]
    fn app_name_matches_when_nothing_else_does() {
        let mut slack = p(1, "Summarise this thread", "three bullets", &[], 0);
        slack.source_app = Some("Slack".into());
        let other = p(2, "Something else", "nothing", &[], 0);
        assert!(match_score("slack", &slack).is_some());
        assert!(match_score("slack", &other).is_none());
    }
}
