//! Preserve useful client data without exposing control targets or inventing text.
use std::collections::{BTreeMap, HashSet};

const MAX_FORMATS: usize = 32;
pub(super) const MAX_FORMAT_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_SELECTION_BYTES: u64 = 128 * 1024 * 1024;
pub(super) type FormatData = Vec<(String, Vec<u8>)>;

pub(super) fn excluded(mimes: &[String]) -> bool {
    mimes.iter().any(|mime| {
        matches!(
            mime.as_str(),
            "x-kde-passwordManagerHint" | "application/x-kde-passwordManagerHint"
        )
    })
}

pub(super) fn collect_offer(
    mime_types: Vec<String>,
    mut receive: impl FnMut(&str, u64) -> Option<Vec<u8>>,
) -> FormatData {
    let mut formats = Vec::new();
    let mut remaining = MAX_SELECTION_BYTES;
    for mime in deduplicate_valid_mimes(mime_types) {
        let Some(bytes) = receive(&mime, remaining.min(MAX_FORMAT_BYTES)) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        remaining -= bytes.len() as u64;
        formats.push((mime, bytes));
        if remaining == 0 {
            break;
        }
    }
    usable_formats(formats)
}

// Browser origin metadata can still arrive when the actual transfer failed.
// Keep it alongside useful data, never as a standalone clipboard item.
pub(super) fn usable_formats(mut formats: FormatData) -> FormatData {
    if formats.iter().all(|(mime, _)| {
        matches!(
            mime.as_str(),
            "text/x-moz-url-priv"
                | "chromium/x-source-url"
                | "chromium/x-internal-source-rfh-token"
        )
    }) {
        formats.clear();
    }
    formats
}

const TEXT_ALIASES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

fn text_priority(mime: &str) -> usize {
    TEXT_ALIASES
        .iter()
        .position(|alias| mime.eq_ignore_ascii_case(alias))
        .unwrap_or(TEXT_ALIASES.len())
}

pub(super) fn is_payload(mime: &str) -> bool {
    !matches!(
        mime,
        "SAVE_TARGETS" | "TARGETS" | "TIMESTAMP" | "MULTIPLE" | "INCR"
    )
}

pub(super) fn deduplicate_valid_mimes(mime_types: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut mimes: Vec<_> = mime_types
        .into_iter()
        .filter(|mime| {
            !mime.is_empty()
                && mime.len() <= 255
                && mime.bytes().all(|b| b.is_ascii_graphic())
                && is_payload(mime)
        })
        .filter(|mime| seen.insert(mime.clone()))
        .collect();
    // Read plain text before private browser metadata or legacy conversions.
    mimes.sort_by_key(|mime| text_priority(mime));
    mimes.truncate(MAX_FORMATS);
    mimes
}

// Borrow payloads while comparing aliases. HTML and private browser URLs
// must never become plain text just because they were offered first.
pub(super) fn expanded_formats(formats: &FormatData) -> BTreeMap<&str, &[u8]> {
    let mut out: BTreeMap<_, _> = formats
        .iter()
        .map(|(mime, bytes)| (mime.as_str(), bytes.as_slice()))
        .collect();
    let text = out
        .iter()
        .filter(|(mime, _)| text_priority(mime) < TEXT_ALIASES.len())
        .min_by_key(|(mime, _)| text_priority(mime))
        .map(|(_, bytes)| *bytes);
    if let Some(bytes) = text {
        for alias in TEXT_ALIASES {
            if out.len() >= MAX_FORMATS {
                break;
            }
            out.entry(alias).or_insert(bytes);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_browser_offers_never_replace_a_good_copy() {
        for types in [
            vec![
                "UTF8_STRING",
                "SAVE_TARGETS",
                "COMPOUND_TEXT",
                "text/plain",
                "text/x-moz-url-priv",
            ],
            vec![
                "chromium/x-source-url",
                "chromium/x-internal-source-rfh-token",
                "TEXT",
            ],
            vec!["text/plain;charset=utf-8", "text/plain", "STRING"],
        ] {
            let formats =
                collect_offer(types.into_iter().map(String::from).collect(), |mime, _| {
                    assert_ne!(mime, "SAVE_TARGETS");
                    Some(Vec::new())
                });
            assert!(formats.is_empty());
        }
    }

    #[test]
    fn private_browser_metadata_alone_cannot_become_the_current_copy() {
        let mimes = [
            "text/plain",
            "chromium/x-source-url",
            "chromium/x-internal-source-rfh-token",
        ];
        let captured = collect_offer(mimes.map(String::from).into(), |mime, _| {
            (mime != "text/plain").then(|| b"metadata".to_vec())
        });
        assert!(captured.is_empty());
    }

    #[test]
    fn restored_text_prefers_live_utf8_over_private_metadata_or_empty_aliases() {
        let data = "한글\nsecond line\n".as_bytes();
        let mimes = [
            "text/x-moz-url-priv",
            "TEXT",
            "text/plain;charset=utf-8",
            "UTF8_STRING",
            "text/plain",
        ];
        let mut requests = Vec::new();
        let formats = collect_offer(mimes.map(String::from).into(), |mime, _| {
            requests.push(mime.to_string());
            match mime {
                "UTF8_STRING" => Some(data.to_vec()),
                "text/x-moz-url-priv" => Some(b"internal".to_vec()),
                "TEXT" => None,
                _ => Some(Vec::new()),
            }
        });
        assert_eq!(&requests[..2], ["text/plain;charset=utf-8", "UTF8_STRING"]);
        let published = expanded_formats(&formats);
        for alias in TEXT_ALIASES {
            assert_eq!(published[alias], data);
        }
        assert_eq!(published["text/x-moz-url-priv"], b"internal");
        let echo = published
            .iter()
            .map(|(m, b)| (m.to_string(), b.to_vec()))
            .collect();
        assert_eq!(published, expanded_formats(&echo));
    }

    #[test]
    fn binary_and_rich_formats_are_not_relabelled_plain_text() {
        let formats = vec![
            ("image/png".into(), vec![0, 255, 0, 1]),
            ("text/html".into(), b"<i>example</i>".to_vec()),
            ("text/x-moz-url-priv".into(), b"metadata".to_vec()),
        ];
        let published = expanded_formats(&formats);
        assert_eq!(published.len(), formats.len());
        assert_eq!(published["image/png"], [0, 255, 0, 1]);
        assert!(!published.contains_key("text/plain"));
    }

    #[test]
    fn deduplicate_valid_mimes_drops_duplicates_and_invalid_entries() {
        let input = vec![
            "".to_string(),
            "text/plain".to_string(),
            "text/plain".to_string(),
            "bad mime".to_string(),
            "text/plain;charset=utf-8".to_string(),
            "UTF8_STRING".to_string(),
            "text/plain;charset=utf-8".to_string(),
        ];
        assert_eq!(
            deduplicate_valid_mimes(input),
            vec![
                "text/plain;charset=utf-8".to_string(),
                "UTF8_STRING".to_string(),
                "text/plain".to_string(),
            ]
        );
    }

    #[test]
    fn text_aliases_expand_independently_of_the_order_of_wayland_offers() {
        let payload = b"  \xed\x95\x9c\xea\xb8\x80 \xeb\xac\xb8\xec\x9e\x90\xec\x97\xb4 \xf0\x9f\x99\x82\nsecond line\n\n".to_vec();
        let from_set_current = vec![("text/plain;charset=utf-8".to_string(), payload.clone())];
        let from_wayland_reordered = vec![
            ("UTF8_STRING".to_string(), payload.clone()),
            ("text/plain".to_string(), payload.clone()),
            ("TEXT".to_string(), payload.clone()),
            ("STRING".to_string(), payload.clone()),
            ("text/plain;charset=utf-8".to_string(), payload.clone()),
        ];
        assert_eq!(
            expanded_formats(&from_set_current),
            expanded_formats(&from_wayland_reordered)
        );

        let modified = vec![("text/plain;charset=utf-8".to_string(), b"other".to_vec())];
        assert_ne!(
            expanded_formats(&from_set_current),
            expanded_formats(&modified)
        );
    }
}
