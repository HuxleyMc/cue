//! Sample prompts for headless snapshots and first-run screenshots.

use cue_core::{AppIcon, NewPrompt, Store, UseKind};

const DAY: i64 = 86_400_000;
const FIRST: &str = "Review this diff like a senior Android engineer.";
const SECOND: &str = "Review this diff like a senior Android engineer. Flag lifecycle leaks and main-thread IO.";

pub fn seed(store: &mut Store) {
    let now = cue_core::now_millis();
    let apps: [(&str, &str, Option<[u8; 3]>); 5] = [
        ("Android Studio", "com.google.android.studio", Some([61, 186, 112])),
        ("Terminal", "com.apple.Terminal", Some([60, 60, 66])),
        ("Zed", "dev.zed.Zed", Some([70, 120, 230])),
        ("Slack", "com.tinyspeck.slackmacgap", Some([110, 50, 120])),
        // No icon, to show the letter badge.
        ("Notes", "com.apple.Notes", None),
    ];
    for (_, bundle, color) in apps {
        if let Some(c) = color {
            store.save_app_icon(bundle, &sample_icon(c), now).expect("demo icon");
        }
    }
    let bundle_of = |app: &str| apps.iter().find(|a| a.0 == app).map(|a| a.1.to_owned());
    let samples: [(&str, &[&str], Option<&str>, u32); 7] = [
        ("Review this diff like a senior Android engineer. Flag lifecycle leaks, main-thread IO and missing null checks. Be blunt.", &["android", "review"], Some("Android Studio"), 14),
        ("Write a commit message for these changes. Imperative mood, 50 character subject, body explains why.", &["git"], Some("Terminal"), 9),
        ("Explain this stack trace and the most likely root cause, then give the smallest fix.", &["debug"], Some("Android Studio"), 6),
        ("Turn these notes into a short agenda for the body corporate meeting, with owners for each item.", &["committee"], Some("Notes"), 2),
        ("You are a Rust reviewer. Point out needless clones, unwraps on IO and blocking calls in async code.", &["rust", "review"], Some("Zed"), 4),
        ("Summarise this thread in three bullets and list any decisions that still need an owner.", &[], Some("Slack"), 0),
        ("Rewrite this function in {{language}}. Keep the behaviour the same and explain anything a {{audience}} might trip on.", &["refactor"], Some("Zed"), 3),
    ];
    for (i, (body, tags, app, uses)) in samples.iter().enumerate() {
        let created = now - (20 - i as i64 * 3) * DAY;
        let new = NewPrompt {
            // The first prompt starts shorter and is reworded below, to show earlier versions.
            body: if i == 0 { FIRST.to_string() } else { body.to_string() },
            tags: tags.iter().map(|t| t.to_string()).collect(),
            source_app: app.map(str::to_owned),
            source_bundle: app.and_then(bundle_of),
            title: None,
        };
        let id = store.add(new, created).expect("demo prompt").id();
        for u in 0..*uses {
            let at = now - (u as i64 % 12) * DAY - (u as i64 * 3_600_000);
            store.record_use(id, if u % 2 == 0 { UseKind::Paste } else { UseKind::Copy }, at).expect("demo use");
        }
        if i == 0 {
            let title = store.get(id).expect("demo prompt").title;
            store.update(id, &title, SECOND, created + 2 * DAY).expect("demo edit");
            store.update(id, &title, body, created + 6 * DAY).expect("demo edit");
        }
    }
}

/// A stand-in app icon: a rounded square with a soft vertical gradient and a light dot.
fn sample_icon([r, g, b]: [u8; 3]) -> AppIcon {
    const N: usize = 64;
    let mut px = vec![0u8; N * N * 4];
    let radius = 14.0f32;
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance outside the rounded square, for a soft edge.
            let dx = (radius - fx).max(fx - (N as f32 - radius)).max(0.0);
            let dy = (radius - fy).max(fy - (N as f32 - radius)).max(0.0);
            let edge = ((dx * dx + dy * dy).sqrt() - radius).clamp(-1.0, 1.0);
            let alpha = ((0.5 - edge * 0.5) * 255.0) as u8;
            let shade = 1.15 - 0.3 * fy / N as f32;
            let dot = ((fx - 32.0).powi(2) + (fy - 32.0).powi(2)).sqrt() < 11.0;
            let i = (y * N + x) * 4;
            for (k, c) in [r, g, b].into_iter().enumerate() {
                px[i + k] = if dot { 245 } else { (c as f32 * shade).min(255.0) as u8 };
            }
            px[i + 3] = alpha;
        }
    }
    AppIcon::new(N as u32, N as u32, px).expect("64x64 RGBA")
}
