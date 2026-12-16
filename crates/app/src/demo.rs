//! Sample prompts for headless snapshots and first-run screenshots.

use cue_core::{NewPrompt, Store, UseKind};

const DAY: i64 = 86_400_000;

pub fn seed(store: &mut Store) {
    let now = cue_core::now_millis();
    let samples: [(&str, &[&str], Option<&str>, u32); 6] = [
        ("Review this diff like a senior Android engineer. Flag lifecycle leaks, main-thread IO and missing null checks. Be blunt.", &["android", "review"], Some("Android Studio"), 14),
        ("Write a commit message for these changes. Imperative mood, 50 character subject, body explains why.", &["git"], Some("Terminal"), 9),
        ("Explain this stack trace and the most likely root cause, then give the smallest fix.", &["debug"], Some("Android Studio"), 6),
        ("Turn these notes into a short agenda for the body corporate meeting, with owners for each item.", &["committee"], Some("Notes"), 2),
        ("You are a Rust reviewer. Point out needless clones, unwraps on IO and blocking calls in async code.", &["rust", "review"], Some("Zed"), 4),
        ("Summarise this thread in three bullets and list any decisions that still need an owner.", &[], Some("Slack"), 0),
    ];
    for (i, (body, tags, app, uses)) in samples.iter().enumerate() {
        let created = now - (20 - i as i64 * 3) * DAY;
        let new = NewPrompt {
            body: body.to_string(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            source_app: app.map(str::to_owned),
            title: None,
        };
        let id = store.add(new, created).expect("demo prompt").id();
        for u in 0..*uses {
            let at = now - (u as i64 % 12) * DAY - (u as i64 * 3_600_000);
            store.record_use(id, if u % 2 == 0 { UseKind::Paste } else { UseKind::Copy }, at).expect("demo use");
        }
    }
}
