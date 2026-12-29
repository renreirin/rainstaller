use std::borrow::Cow;

use gpui_kit::{
    AnyElement, App, Hsla, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window,
    component::text::TextView, div, prelude::FluentBuilder as _, px, relative,
};

use crate::theme::{self, ShellPalette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    Feature,
    Fix,
    Performance,
    Breaking,
    Upgrade,
    Known,
    Other,
}

impl NoteKind {
    fn classify(title: &str) -> Self {
        match title.trim().to_ascii_lowercase().as_str() {
            "feature" | "features" | "new" | "added" | "highlights" | "what's new" => Self::Feature,
            "fix" | "fixes" | "bug fixes" | "bugfixes" => Self::Fix,
            "performance" | "perf" => Self::Performance,
            "breaking" | "breaking changes" => Self::Breaking,
            "upgrade" | "upgrading" | "migration" => Self::Upgrade,
            "known" | "known issues" | "known limitations" => Self::Known,
            _ => Self::Other,
        }
    }

    fn color(self, p: &ShellPalette) -> Hsla {
        match self {
            Self::Feature | Self::Upgrade => p.accent,
            Self::Fix => p.success,
            Self::Performance | Self::Known => p.warning,
            Self::Breaking => p.danger,
            Self::Other => p.muted,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteItem {
    pub label: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteSection {
    pub kind: NoteKind,
    pub title: String,
    pub items: Vec<NoteItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedReleaseNotes {
    pub intro: Vec<String>,
    pub sections: Vec<NoteSection>,
}

impl ParsedReleaseNotes {
    pub fn is_empty(&self) -> bool {
        self.intro.is_empty() && self.sections.is_empty()
    }

    pub fn change_count(&self) -> usize {
        self.sections.iter().map(|s| s.items.len()).sum()
    }
}

fn is_browser_only_heading(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "which file to download"
            | "checksums"
            | "sha-256"
            | "sha256"
            | "installation"
            | "install"
            | "downloads"
    )
}

fn parse_item(text: &str) -> NoteItem {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("**")
        && let Some(end) = rest.find("**")
    {
        let label = rest[..end].trim();
        let after = &rest[end + 2..];
        if !label.is_empty()
            && let Some(body) = after.strip_prefix('：').or_else(|| after.strip_prefix(':'))
        {
            return NoteItem {
                label: Some(label.to_owned()),
                body: body.trim().to_owned(),
            };
        }
    }
    NoteItem {
        label: None,
        body: text.to_owned(),
    }
}

/// Parse GitHub release notes Markdown into intro paragraphs and typed sections,
/// stripping browser-only download/checksum/install boilerplate.
pub fn parse_release_notes(raw: &str) -> ParsedReleaseNotes {
    let normalized: Cow<'_, str> = if raw.contains('\r') {
        Cow::Owned(raw.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(raw)
    };

    let mut notes = ParsedReleaseNotes::default();
    let mut paragraph = String::new();
    let mut current_item: Option<String> = None;
    let mut skipping_section = false;

    let finish_item = |current_item: &mut Option<String>, notes: &mut ParsedReleaseNotes| {
        if let Some(text) = current_item.take() {
            if notes.sections.is_empty() {
                notes.sections.push(NoteSection {
                    kind: NoteKind::Other,
                    title: String::new(),
                    items: Vec::new(),
                });
            }
            if let Some(section) = notes.sections.last_mut() {
                section.items.push(parse_item(&text));
            }
        }
    };

    let finish_paragraph = |paragraph: &mut String, notes: &mut ParsedReleaseNotes| {
        let text = std::mem::take(paragraph).trim().to_owned();
        if text.is_empty() {
            return;
        }
        if let Some(section) = notes.sections.last_mut() {
            section.items.push(NoteItem {
                label: None,
                body: text,
            });
        } else {
            notes.intro.push(text);
        }
    };

    for line in normalized.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
        {
            if !skipping_section {
                finish_item(&mut current_item, &mut notes);
                finish_paragraph(&mut paragraph, &mut notes);
            }
            let title = heading.trim();
            if is_browser_only_heading(title) {
                skipping_section = true;
                continue;
            }
            skipping_section = false;
            notes.sections.push(NoteSection {
                kind: NoteKind::classify(title),
                title: title.to_owned(),
                items: Vec::new(),
            });
            continue;
        }

        if skipping_section {
            continue;
        }

        if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            finish_item(&mut current_item, &mut notes);
            finish_paragraph(&mut paragraph, &mut notes);
            current_item = Some(bullet.trim().to_owned());
        } else if trimmed.is_empty() {
            finish_item(&mut current_item, &mut notes);
            finish_paragraph(&mut paragraph, &mut notes);
        } else if let Some(text) = current_item.as_mut() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(trimmed);
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(trimmed);
        }
    }

    if !skipping_section {
        finish_item(&mut current_item, &mut notes);
        finish_paragraph(&mut paragraph, &mut notes);
    }
    notes.sections.retain(|section| !section.items.is_empty());
    notes
}

pub(crate) fn is_safe_release_note_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return false;
    }
    let host = if let Some(ipv6) = authority.strip_prefix('[') {
        let Some((addr, after)) = ipv6.split_once(']') else {
            return false;
        };
        if !after.is_empty() && !after.starts_with(':') {
            return false;
        }
        addr
    } else {
        authority.split_once(':').map_or(authority, |(h, _)| h)
    };
    !host.is_empty() && !host.chars().all(|c| c == '.')
}

fn markdown_view(key: String, text: &str) -> TextView {
    // Release notes never embed images; neutralizing `![` avoids malformed image
    // Markdown assertions inside TextView.
    let safe = if text.contains("![") {
        text.replace("![", "[")
    } else {
        text.to_owned()
    };
    TextView::markdown(SharedString::from(key), SharedString::from(safe)).on_link_click(
        |url, _, _, cx| {
            let trimmed = url.trim();
            if is_safe_release_note_url(trimmed) {
                cx.open_url(trimmed);
            }
        },
    )
}

fn kind_tag(kind: NoteKind, title: &str, count: usize, p: &ShellPalette) -> AnyElement {
    let color = kind.color(p);
    div()
        .h(px(22.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(theme::RADIUS_PILL)
        .bg(color.opacity(0.13))
        .text_size(px(12.0))
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .when(!title.is_empty(), |d| {
            d.child(
                div()
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(theme::mix(color, p.ink, 0.3))
                    .child(title.to_owned()),
            )
        })
        .child(
            div()
                .text_color(p.muted)
                .font_features(theme::tabular())
                .child(count.to_string()),
        )
        .into_any_element()
}

/// Render parsed release notes with Fluent 2 tokens and native Markdown via `TextView::markdown`.
pub fn render_release_notes(
    notes: &ParsedReleaseNotes,
    id_prefix: &str,
    p: &ShellPalette,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    if notes.is_empty() {
        return div()
            .text_size(px(13.0))
            .text_color(p.muted)
            .child("No release notes provided.")
            .into_any_element();
    }

    let mut parts: Vec<AnyElement> = Vec::new();

    for (index, intro) in notes.intro.iter().enumerate() {
        parts.push(
            div()
                .text_size(px(13.0))
                .line_height(relative(1.55))
                .text_color(p.ink)
                .child(markdown_view(format!("{id_prefix}-intro-{index}"), intro))
                .into_any_element(),
        );
    }

    for (section_idx, section) in notes.sections.iter().enumerate() {
        let color = section.kind.color(p);
        let tag = div().flex().child(kind_tag(
            section.kind,
            &section.title,
            section.items.len(),
            p,
        ));
        let as_cards = section.kind == NoteKind::Feature
            && section.items.iter().all(|item| item.label.is_some());

        let items_el = if as_cards {
            let cards = section.items.iter().enumerate().map(|(item_idx, item)| {
                let key = format!("{id_prefix}-{section_idx}-{item_idx}");
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(theme::RADIUS_CARD)
                    .border_1()
                    .border_color(p.stroke)
                    .bg(p.layer_strong)
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.ink)
                            .child(item.label.clone().unwrap_or_default()),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(relative(1.5))
                            .text_color(p.muted)
                            .child(markdown_view(key, &item.body)),
                    )
                    .into_any_element()
            });
            div()
                .grid()
                .grid_cols(2)
                .gap(px(8.0))
                .children(cards)
                .into_any_element()
        } else {
            let rows = section.items.iter().enumerate().map(|(item_idx, item)| {
                let key = format!("{id_prefix}-{section_idx}-{item_idx}");
                let text = match &item.label {
                    Some(label) => format!("**{label}** {}", item.body),
                    None => item.body.clone(),
                };
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        div()
                            .mt(px(7.0))
                            .size(px(5.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .line_height(relative(1.55))
                            .text_color(theme::mix(p.ink, p.muted, 0.25))
                            .child(markdown_view(key, &text)),
                    )
                    .into_any_element()
            });
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .children(rows)
                .into_any_element()
        };

        parts.push(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(tag)
                .child(items_el)
                .into_any_element(),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .text_size(px(13.0))
        .line_height(relative(1.55))
        .children(parts)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_release_notes_groups_sections_and_strips_browser_download_sections_case_insensitively()
    {
        let raw = r#"
Rainstaller v0.2.0 upgrades the updater lifecycle.

### Features
- **Background downloads**: Downloads update packages in the background.
- **What's New dialog**: Shows rendered release notes after restart.

### Bug Fixes
- Fixed stale ETag cache handling.

### Performance
- Reduced startup I/O latency.

### Breaking Changes
- **Config schema**: Legacy v0 keys are ignored.

### Upgrading
- Restart once after updating.

### Known Issues
- Portable mode skips Start Menu shortcuts.

### Which File to Download
- Download `Rainstaller-0.2.0-x64.exe` for Windows 11.

### CHECKSUMS
`abc123 Rainstaller-0.2.0-x64.exe`

### SHA-256
- `deadbeef`

### Installation
Run the installer and follow prompts.

## Notes
- Included previous hotfix.
"#;

        let parsed = parse_release_notes(raw);
        assert_eq!(
            parsed.intro,
            vec!["Rainstaller v0.2.0 upgrades the updater lifecycle."]
        );
        let kinds: Vec<NoteKind> = parsed.sections.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                NoteKind::Feature,
                NoteKind::Fix,
                NoteKind::Performance,
                NoteKind::Breaking,
                NoteKind::Upgrade,
                NoteKind::Known,
                NoteKind::Other,
            ]
        );
        assert_eq!(parsed.change_count(), 8);
        for section in &parsed.sections {
            assert!(!section.title.starts_with('#'));
            for item in &section.items {
                assert!(!item.body.contains("Rainstaller-0.2.0-x64.exe"));
                assert!(!item.body.contains("deadbeef"));
                assert!(!item.body.contains("Run the installer"));
            }
        }
    }

    #[test]
    fn parse_release_notes_extracts_bold_labels_and_handles_crlf_and_unlabeled_bullets() {
        let raw = "### Highlights\r\n\r\n- **Auto-download**: Fetches in background,\r\n  verifies SHA-256 three times.\r\n* **Sidebar pill**：Dismissible per version.\r\n- Plain bullet with **inline bold** text.\r\n";

        let parsed = parse_release_notes(raw);
        assert!(parsed.intro.is_empty());
        assert_eq!(parsed.sections.len(), 1);
        let section = &parsed.sections[0];
        assert_eq!(section.kind, NoteKind::Feature);
        assert_eq!(section.title, "Highlights");
        assert_eq!(
            section.items,
            vec![
                NoteItem {
                    label: Some("Auto-download".into()),
                    body: "Fetches in background, verifies SHA-256 three times.".into(),
                },
                NoteItem {
                    label: Some("Sidebar pill".into()),
                    body: "Dismissible per version.".into(),
                },
                NoteItem {
                    label: None,
                    body: "Plain bullet with **inline bold** text.".into(),
                },
            ]
        );
    }

    #[test]
    fn parse_release_notes_handles_empty_and_plain_paragraph_bodies() {
        let empty = parse_release_notes("   \r\n\t\n  ");
        assert!(empty.is_empty());
        assert_eq!(empty.change_count(), 0);

        let plain = parse_release_notes("First paragraph line 1\r\nline 2.\n\nSecond paragraph.");
        assert!(!plain.is_empty());
        assert_eq!(
            plain.intro,
            vec!["First paragraph line 1 line 2.", "Second paragraph."]
        );
        assert!(plain.sections.is_empty());
        assert_eq!(plain.change_count(), 0);

        let only_stripped = parse_release_notes("### SHA256\n- abc\n### Downloads\nGet it here.");
        assert!(only_stripped.is_empty());
    }

    #[test]
    fn is_safe_release_note_url_allows_https_and_rejects_unsafe_schemes() {
        assert!(is_safe_release_note_url(
            "https://github.com/renreirin/Rainstaller/releases/tag/v0.2.0"
        ));
        assert!(is_safe_release_note_url(
            "  https://example.com/docs?q=1#top  "
        ));
        assert!(is_safe_release_note_url("https://example.com:8443/path"));

        for unsafe_url in [
            "",
            "   ",
            "https://",
            "https:///path",
            "https://?q=1",
            "https://:443/path",
            "https://evil.com\\share",
            "https://github.com/foo bar",
            "https://github.com/foo\nbar",
            "http://github.com/renreirin/Rainstaller",
            "file:///C:/Windows/System32/cmd.exe",
            "ms-msdt:/id PCWDiagnostic",
            "javascript:alert(1)",
            r"\\server\share\payload.exe",
        ] {
            assert!(
                !is_safe_release_note_url(unsafe_url),
                "expected URL to be rejected: {unsafe_url:?}"
            );
        }
    }
}
