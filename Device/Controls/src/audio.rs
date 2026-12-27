//! WirePlumber audio nodes and per-device controls.
use crate::Tool;
use neuzot_proto::desktop::AudioNode;

pub fn read() -> Option<(Vec<AudioNode>, Vec<AudioNode>)> {
    read_with(&mut Tool::run)
}

pub(super) fn read_with(
    run: &mut impl FnMut(Tool, &[&str]) -> Option<String>,
) -> Option<(Vec<AudioNode>, Vec<AudioNode>)> {
    run(Tool::Wpctl, &["status"]).map(|raw| parse_wpctl_status(&raw))
}

pub fn set_default(id: u32) -> bool {
    Tool::Wpctl.run(&["set-default", &id.to_string()]).is_some()
}

pub fn adjust_volume(id: u32, delta_pct: i32) -> bool {
    let sign = if delta_pct < 0 { '-' } else { '+' };
    let step = format!("{}%{sign}", delta_pct.unsigned_abs());
    Tool::Wpctl
        .run(&["set-volume", "-l", "1.25", &id.to_string(), &step])
        .is_some()
}

pub fn toggle_mute(id: u32) -> bool {
    Tool::Wpctl
        .run(&["set-mute", &id.to_string(), "toggle"])
        .is_some()
}

pub fn parse_wpctl_status(raw: &str) -> (Vec<AudioNode>, Vec<AudioNode>) {
    let mut sinks = Vec::new();
    let mut sources = Vec::new();
    let mut in_audio = false;
    let mut section = 0u8; // 1 = sinks, 2 = sources

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            section = 0;
            continue;
        }
        if in_audio && (trimmed == "Video" || trimmed == "Settings") {
            break;
        }
        if !in_audio {
            continue;
        }
        if trimmed.contains("Sinks:") {
            section = 1;
            continue;
        }
        if trimmed.contains("Sources:") {
            section = 2;
            continue;
        }
        if trimmed.contains("Filters:")
            || trimmed.contains("Streams:")
            || trimmed.contains("Devices:")
        {
            section = 0;
            continue;
        }
        if section == 0 {
            continue;
        }

        // Strip tree drawing characters (`│`, `├`, `└`, `─`)
        let clean = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if clean.is_empty() {
            continue;
        }
        let (is_default, rest) = if let Some(r) = clean.strip_prefix('*') {
            (true, r.trim_start())
        } else {
            (false, clean)
        };

        let Some((id_str, after_dot)) = rest.split_once('.') else {
            continue;
        };
        let Ok(id) = id_str.trim().parse::<u32>() else {
            continue;
        };

        let mut name_part = after_dot.trim();
        let mut volume = None;
        let mut muted = false;

        if let Some(vol_idx) = name_part.rfind("[vol:") {
            let meta = &name_part[vol_idx..];
            name_part = name_part[..vol_idx].trim();
            muted = meta.contains("MUTED");
            if let Some(after_vol) = meta.strip_prefix("[vol:") {
                let num_str = after_vol
                    .trim_start()
                    .split(|c: char| c.is_whitespace() || c == ']')
                    .next()
                    .unwrap_or_default();
                if let Ok(v) = num_str.parse::<f32>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    volume = Some(v.min(1.5));
                }
            }
        }

        let node = AudioNode {
            id,
            name: name_part.split_whitespace().collect::<Vec<_>>().join(" "),
            volume,
            muted,
            is_default,
        };
        if section == 1 {
            sinks.push(node);
        } else if section == 2 {
            sources.push(node);
        }
    }

    (sinks, sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_invalid_audio_samples_are_not_confirmed_levels() {
        let (sinks, sources) = parse_wpctl_status(
            "Audio\nSinks:\n1. No data\n2. Bad [vol: NaN]\nSources:\n3. Mic [vol: 0.50 MUTED]",
        );
        assert_eq!(sinks.len(), 2);
        assert!(sinks.iter().all(|node| node.volume.is_none()));
        assert!(sources[0].volume == Some(0.50) && sources[0].muted);
    }

    #[test]
    fn parses_real_wpctl_status_output() {
        let sample = r#"
Audio
 ├─ Sinks:
 │      53. TU102 High Definition Audio Controller (HDMI) [vol: 0.40]
 │  *   54. 내장 오디오  아날로그 스테레오  [vol: 0.45 MUTED]
 │
 ├─ Sources:
 │  *   55. 내장 오디오  아날로그 스테레오  [vol: 1.00]
 │
 └─ Streams:
Video
"#;
        let (sinks, sources) = parse_wpctl_status(sample);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].id, 53);
        assert!(!sinks[0].is_default);
        assert_eq!(sinks[0].volume, Some(0.40));
        assert_eq!(sinks[1].id, 54);
        assert!(sinks[1].is_default);
        assert!(sinks[1].muted);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].id, 55);
    }
}
