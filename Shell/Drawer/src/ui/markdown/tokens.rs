//! Token offsets are relative to the whole code block. Intersecting them
//! here keeps multi-line strings and comments intact across wrapped rows.
use crate::{renderer::TextSpan, theme::Theme};
use neuzot_formats::{Format, Token, TokenKind as K};
use std::{cell::RefCell, collections::VecDeque};

struct Highlight {
    format: Format,
    text: String,
    tokens: Vec<Token>,
}

thread_local! {
    static RECENT: RefCell<VecDeque<Highlight>> = const { RefCell::new(VecDeque::new()) };
}

// The AI and Files tabs already supply entire code blocks. Avoid parsing a
// static block on every animation tick. Memo uses its own worker snapshot.
pub(super) fn block(theme: &Theme, lang: &str, text: &str) -> Option<Vec<TextSpan>> {
    let format = Format::from_alias(lang)?;
    if !format.is_code() || text.is_empty() || text.len() > 64 * 1024 {
        return None;
    }
    RECENT.with_borrow_mut(|entries| {
        if let Some(i) = entries
            .iter()
            .position(|h| h.format == format && h.text == text)
        {
            entries.swap(0, i);
        } else {
            entries.truncate(11);
            entries.push_front(Highlight {
                format,
                text: text.to_owned(),
                tokens: neuzot_formats::highlight(format, text),
            });
        }
        let tokens = &entries[0].tokens;
        (!tokens.is_empty()).then(|| spans(theme, text, 0, tokens))
    })
}

pub(crate) fn spans(theme: &Theme, text: &str, start: usize, tokens: &[Token]) -> Vec<TextSpan> {
    let span = |text: &str, kind: Option<K>| TextSpan {
        text: text.to_owned(),
        mono: true,
        bold: matches!(kind, Some(K::Keyword | K::Tag)),
        italic: kind == Some(K::Comment),
        color: Some(token_color(theme, kind)),
    };
    let mut result = Vec::new();
    let end = start + text.len();
    let first = tokens.partition_point(|t| t.bytes.end <= start);
    let mut pos = 0;
    for token in tokens[first..].iter().take_while(|t| t.bytes.start < end) {
        let lo = token.bytes.start.saturating_sub(start).max(pos);
        let hi = token.bytes.end.min(end) - start;
        if lo >= hi {
            continue;
        }
        if pos < lo {
            result.push(span(&text[pos..lo], None));
        }
        result.push(span(&text[lo..hi], Some(token.kind)));
        pos = hi;
    }
    if pos < text.len() {
        result.push(span(&text[pos..], None));
    }
    result
}

pub(crate) fn token_color(theme: &Theme, kind: Option<K>) -> glyphon::Color {
    let light = theme.is_light > 0.5;
    let color = |day, night| {
        let (r, g, b) = if light { day } else { night };
        glyphon::Color::rgb(r, g, b)
    };
    match kind {
        Some(K::String) => color((24, 114, 64), (148, 223, 164)),
        Some(K::Number | K::Constant) => color((162, 65, 18), (251, 180, 114)),
        Some(K::Type | K::Property | K::Tag) => color((3, 96, 149), (126, 211, 252)),
        Some(K::Function) => color((101, 71, 151), (208, 176, 250)),
        Some(K::Keyword) => theme.text_accent,
        Some(K::Comment) => theme.text_secondary,
        _ => theme.text_primary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn shared_ai_and_file_highlighting_keeps_legacy_and_registered_sources_intact() {
        let mut colors = Vec::new();
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let th = Theme::from_mode(mode);
            for (alias, raw) in [
                ("json", "{\"한글\":42}"),
                ("py", "a = \"\"\"가\r\n나\"\"\"\n# 끝"),
                ("gql", "query Demo { name }"),
                ("diff", "-한글\n+보존"),
                ("unknown", "a\t# 한글"),
            ] {
                let parts = super::super::highlight_code_spans(&th, alias, raw);
                assert_eq!(
                    parts.iter().map(|s| s.text.as_str()).collect::<String>(),
                    raw
                );
                if alias == "json" {
                    colors.push(parts.iter().find(|s| s.text == "42").unwrap().color);
                }
            }
        }
        assert_ne!(colors[0], colors[1]);
    }
}
