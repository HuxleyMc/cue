//! Cue's look: one neutral palette with a single accent, a small type scale, and the few
//! building blocks both windows use (buttons, segmented controls, tag chips, keycaps, fields).
//! Light and dark follow the system.

use rune::{Color, El, TextStyle, oklch, oklcha, row, text};

/// Type scale. Everything Cue draws uses one of these.
pub mod ty {
    use rune::TextStyle;
    /// Section labels in the sidebar ("TAGS").
    pub const OVERLINE: TextStyle = TextStyle::new(10.5, 600.0).lh(14.0).tracking(0.6);
    /// Meta lines, counts, chips.
    pub const SMALL: TextStyle = TextStyle::new(11.5, 500.0).lh(15.0);
    /// Previews and secondary copy.
    pub const MUTED: TextStyle = TextStyle::new(12.5, 400.0).lh(17.0);
    /// Everyday text.
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
    /// List titles, buttons.
    pub const STRONG: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
    /// The prompt's title in the editor.
    pub const HEADING: TextStyle = TextStyle::new(19.0, 650.0).lh(26.0);
    /// The quick-find query.
    pub const QUERY: TextStyle = TextStyle::new(19.0, 400.0).lh(26.0);
    /// Big numbers on the stats page.
    pub const FIGURE: TextStyle = TextStyle::new(28.0, 650.0).lh(34.0);
    /// The prompt body while editing.
    pub const EDITOR: TextStyle = TextStyle::new(13.5, 400.0).lh(21.0);
}

/// Colors for the current appearance.
#[derive(Clone, Copy)]
pub struct Look {
    pub dark: bool,
    /// Window background.
    pub bg: Color,
    /// Sidebar background.
    pub sidebar: Color,
    /// Cards and raised controls.
    pub card: Color,
    /// Input backgrounds.
    pub input: Color,
    /// Hairlines and card borders.
    pub border: Color,
    /// Muted fill: selected rows, segmented control track, secondary buttons.
    pub muted: Color,
    /// Fill under the pointer.
    pub hover: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    /// The one accent: primary buttons, the quick-find selection, the chart.
    pub accent: Color,
    pub on_accent: Color,
    pub danger: Color,
    pub warn_fill: Color,
    pub warn_border: Color,
    pub shadow: Color,
}

impl Look {
    pub fn new(dark: bool) -> Look {
        if dark {
            Look {
                dark,
                bg: oklch(0.175, 0.004, 270.0),
                sidebar: oklch(0.155, 0.004, 270.0),
                card: oklch(0.215, 0.005, 270.0),
                input: oklcha(1.0, 0.0, 0.0, 0.035),
                border: oklcha(1.0, 0.0, 0.0, 0.085),
                muted: oklcha(1.0, 0.0, 0.0, 0.07),
                hover: oklcha(1.0, 0.0, 0.0, 0.045),
                text: oklch(0.96, 0.003, 270.0),
                text_muted: oklch(0.7, 0.008, 270.0),
                text_faint: oklch(0.54, 0.008, 270.0),
                accent: oklch(0.64, 0.17, 256.0),
                on_accent: Color::WHITE,
                danger: oklch(0.7, 0.17, 25.0),
                warn_fill: oklcha(0.75, 0.14, 75.0, 0.1),
                warn_border: oklcha(0.75, 0.14, 75.0, 0.3),
                shadow: oklcha(0.0, 0.0, 0.0, 0.45),
            }
        } else {
            Look {
                dark,
                bg: oklch(1.0, 0.0, 0.0),
                sidebar: oklch(0.975, 0.002, 270.0),
                card: oklch(1.0, 0.0, 0.0),
                input: oklch(1.0, 0.0, 0.0),
                border: oklcha(0.2, 0.01, 270.0, 0.11),
                muted: oklcha(0.2, 0.01, 270.0, 0.06),
                hover: oklcha(0.2, 0.01, 270.0, 0.04),
                text: oklch(0.2, 0.006, 270.0),
                text_muted: oklch(0.48, 0.01, 270.0),
                text_faint: oklch(0.62, 0.01, 270.0),
                accent: oklch(0.56, 0.19, 258.0),
                on_accent: Color::WHITE,
                danger: oklch(0.55, 0.2, 27.0),
                warn_fill: oklcha(0.8, 0.14, 80.0, 0.14),
                warn_border: oklcha(0.65, 0.14, 70.0, 0.35),
                shadow: oklcha(0.2, 0.02, 270.0, 0.12),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Filled with the accent: the one main action.
    Primary,
    /// Bordered, for everyday actions.
    Secondary,
    /// Ghost, in red.
    Danger,
}

/// A 28pt button.
pub fn button(l: &Look, key: impl Into<String>, label: impl Into<String>, kind: Kind) -> El {
    let label = label.into();
    let (fill, fg, hover) = match kind {
        Kind::Primary => (l.accent, l.on_accent, l.accent.alpha(0.88)),
        Kind::Secondary => (l.card, l.text, if l.dark { l.muted } else { l.sidebar }),
        Kind::Danger => (Color::TRANSPARENT, l.danger, l.danger.alpha(0.1)),
    };
    let mut b = row()
        .key(key.into())
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(28.0)
        .px(12.0)
        .radius(7.0)
        .center()
        .fill(fill)
        .hover_fill(hover)
        .child(text(label).font(ty::STRONG).color(fg));
    if kind == Kind::Secondary {
        b = b.border(1.0, l.border).shadow(1.0, 2.0, l.shadow.alpha(if l.dark { 0.3 } else { 0.06 }));
    }
    if kind == Kind::Primary {
        b = b.shadow(1.0, 3.0, l.accent.alpha(0.25));
    }
    b
}

/// One option of a segmented control. Put several in [`segmented`].
pub fn segment(l: &Look, key: impl Into<String>, label: impl Into<String>, on: bool) -> El {
    let label = label.into();
    let mut s = row()
        .key(key.into())
        .role("tab")
        .label(label.clone())
        .focusable(true)
        .h(24.0)
        .px(10.0)
        .radius(6.0)
        .center()
        .grow(1.0)
        .child(text(label).font(ty::SMALL).color(if on { l.text } else { l.text_muted }).max_lines(1));
    if on {
        s = s.fill(if l.dark { oklcha(1.0, 0.0, 0.0, 0.12) } else { l.card }).shadow(1.0, 3.0, l.shadow.alpha(if l.dark { 0.5 } else { 0.12 }));
    } else {
        s = s.hover_fill(l.hover);
    }
    s
}

/// The track behind segments, like shadcn's tabs list or macOS's segmented control.
pub fn segmented(l: &Look, segments: impl IntoIterator<Item = El>) -> El {
    let mut track = row().h(30.0).padding(3.0).gap(2.0).radius(8.0).fill(l.muted);
    for s in segments {
        track = track.child(s);
    }
    track
}

/// "TAGS": a small caps label above a group in the sidebar.
pub fn overline(l: &Look, label: &str) -> El {
    text(label.to_uppercase()).font(ty::OVERLINE).color(l.text_faint)
}

/// A tag as a small rounded chip.
pub fn tag_chip(l: &Look, tag: &str) -> El {
    row()
        .h(18.0)
        .px(6.0)
        .radius(5.0)
        .center()
        .fill(l.muted)
        .child(text(format!("#{tag}")).font(ty::SMALL).color(l.text_muted).max_lines(1))
}

/// A key drawn as a keycap, for shortcut hints.
pub fn keycap(l: &Look, key: &str) -> El {
    row()
        .h(18.0)
        .min_w(18.0)
        .px(5.0)
        .radius(4.0)
        .center()
        .fill(l.muted)
        .border(1.0, l.border)
        .child(text(key.to_string()).font(TextStyle::new(11.0, 600.0).lh(14.0)).color(l.text_muted))
}

/// A hint like "⏎ Paste": keycaps, then a word.
pub fn hint(l: &Look, keys: &[&str], label: &str) -> El {
    let mut r = row().gap(3.0).center_y();
    for k in keys {
        r = r.child(keycap(l, k));
    }
    r.child(text(label.to_string()).font(ty::SMALL).color(l.text_muted).pl(3.0))
}

/// A bordered box for a text field.
pub fn field(l: &Look, child: El) -> El {
    row().w_full().px(12.0).py(9.0).radius(8.0).fill(l.input).border(1.0, l.border).child(child.grow(1.0))
}

/// A bordered card.
pub fn card(l: &Look) -> El {
    rune::col().radius(12.0).fill(l.card).border(1.0, l.border).shadow(1.0, 3.0, l.shadow.alpha(if l.dark { 0.25 } else { 0.05 }))
}

/// A thin line.
pub fn hairline(l: &Look) -> El {
    rune::el().h(1.0).w_full().fill(l.border)
}

/// A 1pt vertical line.
pub fn vline(l: &Look) -> El {
    rune::el().w(1.0).h_full().fill(l.border)
}

/// The centered message shown when a list has nothing in it.
pub fn empty_state(l: &Look, key: &str, glyph: &str, headline: &str, detail: &str, keys: Option<&[&str]>) -> El {
    let mut c = rune::col()
        .key(key.to_string())
        .w_full()
        .padding(28.0)
        .gap(8.0)
        .center()
        .child(
            row()
                .size(44.0, 44.0)
                .radius(12.0)
                .center()
                .fill(l.muted)
                .child(text(glyph.to_string()).font(TextStyle::new(20.0, 500.0).lh(24.0)).color(l.text_muted)),
        )
        .child(text(headline.to_string()).font(ty::STRONG).color(l.text).pt(4.0))
        .child(text(detail.to_string()).font(ty::MUTED).color(l.text_muted).max_w(300.0).align(rune::Align::Center));
    if let Some(keys) = keys {
        let mut r = row().gap(4.0).center_y().pt(4.0);
        for k in keys {
            r = r.child(keycap(l, k));
        }
        c = c.child(r);
    }
    c
}

/// An on/off switch, 34 by 20.
pub fn switch(l: &Look, key: impl Into<String>, label: &str, on: bool) -> El {
    let knob = rune::el().size(16.0, 16.0).radius(8.0).fill(Color::WHITE).shadow(1.0, 2.0, l.shadow.alpha(0.3));
    let off_fill = if l.dark { oklcha(1.0, 0.0, 0.0, 0.16) } else { oklcha(0.2, 0.01, 270.0, 0.16) };
    let track = row()
        .key(key.into())
        .role("switch")
        .label(format!("{label}, {}", if on { "on" } else { "off" }))
        .focusable(true)
        .w(34.0)
        .h(20.0)
        .padding(2.0)
        .radius(10.0)
        .center_y()
        .fill(if on { l.accent } else { off_fill });
    if on { track.child(rune::spacer()).child(knob) } else { track.child(knob).child(rune::spacer()) }
}
