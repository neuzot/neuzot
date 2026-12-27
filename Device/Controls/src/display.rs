//! Prefer the compositor's monitor list and fall back to wlr-randr.
use crate::run_capture;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32, // e.g. 120_000 for 120.000 Hz
    pub current: bool,
    pub preferred: bool,
}

impl DisplayMode {
    pub fn label(&self) -> String {
        if self.refresh_mhz == 0 {
            return format!("{}×{}", self.width, self.height);
        }
        let hz = (self.refresh_mhz as f32) / 1000.0;
        if (hz.fract()).abs() < 0.05 {
            format!("{}×{} @ {:.0} Hz", self.width, self.height, hz)
        } else {
            format!("{}×{} @ {:.2} Hz", self.width, self.height, hz)
        }
    }

    pub fn wlr_arg(&self) -> String {
        let hz = (self.refresh_mhz as f32) / 1000.0;
        format!("{}x{}@{:.3}", self.width, self.height, hz)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayOutput {
    pub name: String,
    pub model: String,
    pub enabled: bool,
    pub modes: Vec<DisplayMode>,
}

pub fn set_mode(output: &str, mode_arg: &str) -> bool {
    Command::new("wlr-randr")
        .args(["--output", output, "--mode", mode_arg])
        .status()
        .is_ok_and(|s| s.success())
}

fn parse_wlr_randr(raw: &str) -> Vec<DisplayOutput> {
    let mut outputs = Vec::new();
    let mut current: Option<DisplayOutput> = None;
    let mut in_modes = false;

    for line in raw.lines() {
        if !line.starts_with(' ') && !line.trim().is_empty() {
            if let Some(out) = current.take() {
                outputs.push(out);
            }
            let mut parts = line.splitn(2, ' ');
            let name = parts.next().unwrap_or("").trim().to_string();
            let model = parts
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_string();
            current = Some(DisplayOutput {
                name,
                model,
                enabled: true,
                modes: Vec::new(),
            });
            in_modes = false;
            continue;
        }

        let Some(ref mut out) = current else {
            continue;
        };
        let t = line.trim();
        if let Some(m) = t.strip_prefix("Model:") {
            let clean = m.trim();
            if !clean.is_empty() {
                out.model = clean.to_string();
            }
        } else if let Some(en) = t.strip_prefix("Enabled:") {
            out.enabled = en.trim().eq_ignore_ascii_case("yes");
        } else if t == "Modes:" {
            in_modes = true;
        } else if in_modes {
            if !line.starts_with("    ") {
                in_modes = false;
                continue;
            }
            // Format: "5120x2160 px, 120.000000 Hz (current)"
            if let Some((res_part, rest)) = t.split_once(" px,")
                && let Some((w_s, h_s)) = res_part.trim().split_once('x')
                && let (Ok(width), Ok(height)) = (w_s.parse::<u32>(), h_s.parse::<u32>())
            {
                let hz_str = rest.split_whitespace().next().unwrap_or("60.0");
                let hz: f32 = hz_str.parse().unwrap_or(60.0);
                let refresh_mhz = (hz * 1000.0).round() as u32;
                let is_cur = rest.contains("(current");
                let is_pref = rest.contains("preferred");
                out.modes.push(DisplayMode {
                    width,
                    height,
                    refresh_mhz,
                    current: is_cur,
                    preferred: is_pref,
                });
            }
        }
    }

    if let Some(out) = current.take() {
        outputs.push(out);
    }
    outputs
}

pub fn probe(monitors: Option<&serde_json::Value>) -> Vec<DisplayOutput> {
    if let Some(raw) = monitors {
        let outs = parse_comp_monitors(raw);
        if !outs.is_empty() {
            return outs;
        }
    }
    run_capture("wlr-randr", &[])
        .map(|raw| parse_wlr_randr(&raw))
        .unwrap_or_default()
}

fn parse_comp_monitors(raw: &serde_json::Value) -> Vec<DisplayOutput> {
    let Some(arr) = raw.get("monitors").and_then(|m| m.as_array()) else {
        return Vec::new();
    };
    let mut indexed: Vec<(bool, DisplayOutput)> = Vec::new();
    for m in arr {
        let Some(name) = m.get("name").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let raw_model = m
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        let model = if raw_model.eq_ignore_ascii_case(name) {
            String::new()
        } else {
            raw_model.to_string()
        };
        let enabled = m.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
        let active = m.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut modes: Vec<DisplayMode> = m
            .get("modes")
            .and_then(|v| v.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|mode| {
                        let width = mode.get("width")?.as_u64()?.try_into().ok()?;
                        let height = mode.get("height")?.as_u64()?.try_into().ok()?;
                        if width == 0 || height == 0 {
                            return None;
                        }
                        let refresh_mhz = mode
                            .get("refresh_mhz")
                            .and_then(|v| v.as_u64())
                            .and_then(|v| v.try_into().ok())
                            .unwrap_or(0);
                        let current = mode
                            .get("current")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let preferred = mode
                            .get("preferred")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        Some(DisplayMode {
                            width,
                            height,
                            refresh_mhz,
                            current,
                            preferred,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if modes.is_empty()
            && let (Some(w), Some(h)) = (
                m.get("width")
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u32::try_from(v).ok()),
                m.get("height")
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u32::try_from(v).ok()),
            )
            && w > 0
            && h > 0
        {
            modes.push(DisplayMode {
                width: w,
                height: h,
                refresh_mhz: 0,
                current: true,
                preferred: true,
            });
        }
        indexed.push((
            active,
            DisplayOutput {
                name: name.to_string(),
                model,
                enabled,
                modes,
            },
        ));
    }
    indexed.sort_by_key(|(active, _)| !*active);
    indexed.into_iter().map(|(_, out)| out).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wlr_randr_modes() {
        let sample = r#"DP-2 "YDU TFG40U12PW (DP-2)"
  Model: TFG40U12PW
  Enabled: yes
  Modes:
    3840x2160 px, 60.000000 Hz (preferred)
    5120x2160 px, 120.000000 Hz (current)
  Position: 0,0
"#;
        let outs = parse_wlr_randr(sample);
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].name, "DP-2");
        assert_eq!(outs[0].model, "TFG40U12PW");
        assert_eq!(outs[0].modes.len(), 2);
        assert!(outs[0].modes[1].current);
        assert_eq!(outs[0].modes[1].label(), "5120×2160 @ 120 Hz");
    }

    #[test]
    fn parses_neuzot_comp_monitors_with_modes_and_legacy_fallback() {
        let with_modes = serde_json::json!({
            "monitors": [
                {
                    "name": "HDMI-A-1",
                    "model": "HDMI-A-1",
                    "active": false,
                    "width": 1920,
                    "height": 1080,
                    "modes": [
                        { "width": 1920, "height": 1080, "refresh_mhz": 60000, "current": true, "preferred": true }
                    ]
                },
                {
                    "name": "DP-3",
                    "model": "TFG40U12PW",
                    "active": true,
                    "width": 5120,
                    "height": 2160,
                    "modes": [
                        { "width": 5120, "height": 2160, "refresh_mhz": 120000, "current": true, "preferred": true },
                        { "width": 3840, "height": 2160, "refresh_mhz": 60000, "current": false, "preferred": false }
                    ]
                }
            ]
        });
        let outs = parse_comp_monitors(&with_modes);
        assert_eq!(outs.len(), 2);
        assert_eq!(outs[0].name, "DP-3");
        assert_eq!(outs[0].model, "TFG40U12PW");
        assert_eq!(outs[0].modes.len(), 2);
        assert!(outs[0].modes[0].current);
        assert_eq!(outs[0].modes[0].label(), "5120×2160 @ 120 Hz");
        assert_eq!(outs[1].name, "HDMI-A-1");
        assert_eq!(outs[1].model, "");

        let legacy = serde_json::json!({
            "monitors": [
                { "name": "DP-3", "active": true, "width": 5120, "height": 2160 }
            ]
        });
        let legacy_outs = parse_comp_monitors(&legacy);
        assert_eq!(legacy_outs.len(), 1);
        assert_eq!(legacy_outs[0].modes.len(), 1);
        assert_eq!(legacy_outs[0].modes[0].label(), "5120×2160");
    }
}
