mod backend;
mod browser;
mod blur;
mod clipboard;
mod config;
mod fx;
mod handlers;
mod ipc;
mod layout;
mod overview;
mod screencopy;
mod state;
mod wallpaper;
mod xwayland;

use crate::{
    backend::{BackendKind, RunOptions},
    layout::LayoutMode,
};

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<RunOptions, String> {
    let mut backend = BackendKind::Auto;
    let mut spawn_kitty = false;
    let mut layout = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--backend" => {
                let val = args.next().ok_or("--backend needs auto, winit or drm")?;
                backend =
                    BackendKind::from_arg(&val).ok_or_else(|| format!("unknown backend: {val}"))?;
            }
            "--spawn-kitty" => spawn_kitty = true,
            "--layout" => {
                let val = args
                    .next()
                    .ok_or("--layout needs floating, center_tile, tile or scroller")?;
                layout = Some(
                    LayoutMode::from_arg(&val).ok_or_else(|| format!("unknown layout: {val}"))?,
                );
            }
            "--help" | "-h" => {
                println!(
                    "neuzot-comp — Neuzot 0S Native Rust Wayland Compositor (Smithay)\n\
                     \n\
                     USAGE:\n\
                       neuzot-comp [--backend auto|winit|drm] [--spawn-kitty] [--layout floating|center_tile|tile|scroller]\n\
                       neuzot-comp ipc <status|monitors|clients|focused|cursor|ws 1..9/prev/next/prev-used/next-used|move-ws 1..9/prev/next|move-tile left/right/up/down|resize-focused width/height <delta>|layout ...|focus next|prev|focus-dir left|right|up|down|focus-id <id>|toggle-floating|toggle-maximized|toggle-fullscreen|close|spawn-terminal|spawn <cmd...>|reload|quit>\n\
                     \n\
                     SETTINGS:\n\
                       neuzot-comp ipc session-start  Enable checkpoints and restore once after desktop startup\n\
                       neuzot-comp ipc session-status Show session recovery progress\n\
                       ~/Config/Compositor/comp.json & ~/Config/Input/Keyboard/keybinds.json (auto-reloaded, or Super + R)\n\
                     \n\
                     HOTKEYS (defaults):\n\
                       Super + T / Super + Enter   Spawn kitty inside neuzot-comp\n\
                       Super + Q                   Close focused window\n\
                       Super + F                   Toggle fullscreen\n\
                       Super + Shift + Space       Toggle floating\n\
                       Super + Space               Cycle layout (floating -> center_tile -> tile -> scroller)\n\
                       Super + H/J/K/L             Directional focus (left/down/up/right)\n\
                       Super + Tab                 Cycle window focus\n\
                       Super + Left/Right drag     Interactive move / resize\n\
                       Super + 1..9                Switch workspace\n\
                       Super + Shift + 1..9        Move focused window to workspace\n\
                       Super + R                   Reload comp.json & keybinds.json\n\
                       Ctrl + Alt + F1..F12        Switch TTY (DRM/KMS backend)\n\
                       Super + Shift + E           Exit neuzot-comp"
                );
                std::process::exit(0);
            }
            _ => return Err(format!("unknown option: {arg}")),
        }
    }

    Ok(RunOptions {
        backend,
        spawn_kitty,
        layout,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Client mode: `neuzot-comp ipc <command...>`
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.first().map(String::as_str) == Some("settings") {
        return match raw_args.get(1).map(String::as_str) {
            Some("compositor") if raw_args.len() == 2 => {
                neuzot_input::edit_file(&neuzot_comp_settings::edit_path()?).map_err(Into::into)
            }
            Some("compositor") => neuzot_comp_settings::cli(&raw_args[2..]).map_err(Into::into),
            Some("shortcuts") => neuzot_input::shortcuts::settings_cli(&raw_args[2..]).map_err(Into::into),
            _ => Err("usage: neuzot-comp settings compositor|shortcuts [OPTIONS]".into()),
        };
    }
    if raw_args.first().map(String::as_str) == Some("ipc") {
        let resp = ipc::send_ipc_command(&raw_args[1..])?;
        println!("{resp}");
        return Ok(());
    }

    if let Ok(env_filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter("neuzot_comp=info,smithay=warn")
            .init();
    }

    let opts = parse_args(raw_args.into_iter())?;
    match opts.backend.resolve() {
        BackendKind::Winit | BackendKind::Auto => backend::winit::run(opts),
        BackendKind::Drm => backend::drm::run(opts),
    }
}

#[test]
fn invalid_options_never_start_an_unintended_backend() {
    for args in [
        vec!["--backend"],
        vec!["--backend", "typo"],
        vec!["--layout", "unknown"],
        vec!["--invalid"],
    ] {
        assert!(parse_args(args.into_iter().map(String::from)).is_err());
    }
}
