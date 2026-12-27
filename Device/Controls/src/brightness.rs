//! Laptop backlights and DDC/CI external monitors.
use crate::{Tool, levels::LevelAction};

pub(super) fn read(run: &mut impl FnMut(Tool, &[&str]) -> Option<String>) -> Option<u8> {
    apply(LevelAction::BrightnessShow, run)
}

pub(super) fn apply(
    action: LevelAction,
    run: &mut impl FnMut(Tool, &[&str]) -> Option<String>,
) -> Option<u8> {
    apply_backlight_brightness(action, run).or_else(|| apply_ddcutil_brightness(action, run))
}

fn apply_backlight_brightness(
    action: LevelAction,
    run: &mut impl FnMut(Tool, &[&str]) -> Option<String>,
) -> Option<u8> {
    if action != LevelAction::BrightnessShow {
        let step = if action == LevelAction::BrightnessUp {
            "+5%"
        } else {
            "5%-"
        };
        run(Tool::Brightnessctl, &["-c", "backlight", "set", step])?;
    }
    let raw = run(Tool::Brightnessctl, &["-c", "backlight", "-m", "info"])?;
    brightness_percent(&raw)
}

fn apply_ddcutil_brightness(
    action: LevelAction,
    run: &mut impl FnMut(Tool, &[&str]) -> Option<String>,
) -> Option<u8> {
    let raw = run(Tool::Ddcutil, &["getvcp", "10", "--terse"])?;
    let cur = ddcutil_brightness_percent(&raw)?;
    let target = match action {
        LevelAction::BrightnessUp => cur.saturating_add(5).min(100),
        LevelAction::BrightnessDown => cur.saturating_sub(5),
        LevelAction::BrightnessShow => return Some(cur),
        _ => return None,
    };
    if target != cur {
        let val = target.to_string();
        run(Tool::Ddcutil, &["setvcp", "10", &val])?;
    }
    Some(target)
}

pub(super) fn ddcutil_brightness_percent(raw: &str) -> Option<u8> {
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("VCP") || parts.next() != Some("10") || parts.next() != Some("C") {
            continue;
        }
        let cur: u32 = parts.next()?.parse().ok()?;
        let max: u32 = parts.next()?.parse().ok()?;
        if max == 0 || cur > max {
            return None;
        }
        let pct = ((cur * 100) + (max / 2)) / max;
        return u8::try_from(pct).ok().filter(|v| *v <= 100);
    }
    None
}

pub(super) fn brightness_percent(raw: &str) -> Option<u8> {
    let mut fields = raw.lines().next()?.split(',');
    if fields.nth(1)? != "backlight" {
        return None;
    }
    fields
        .nth(1)?
        .strip_suffix('%')?
        .parse()
        .ok()
        .filter(|v| *v <= 100)
}
