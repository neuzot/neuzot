mod backend;
mod blur;
mod config;
mod fx;
mod handlers;
mod ipc;
mod layout;
mod screencopy;
mod state;
mod xwayland;

use crate::{
    backend::{BackendKind, RunOptions},
    layout::LayoutMode,
};

fn parse_args() -> RunOptions {
    let mut backend = BackendKind::Auto;
    let mut spawn_kitty = false;
    let mut layout = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--backend" => {
                if let Some(val) = args.next() {
                    if let Some(parsed) = BackendKind::from_arg(&val) {
                        backend = parsed;
                    }
                }
            }
            "--spawn-kitty" => spawn_kitty = true,
            "--layout" => {
                if let Some(val) = args.next() {
                    layout = LayoutMode::from_arg(&val);
                }
            }
            "--help" | "-h" => {
                println!(
                    "neuzot-comp — Neuzot 0S Native Rust Wayland Compositor (Smithay)\n\
                     \n\
                     USAGE:\n\
                       neuzot-comp [--backend auto|winit|drm] [--spawn-kitty] [--layout center_tile|tile|scroller]\n\
                       neuzot-comp ipc <status|monitors|clients|focused|cursor|ws 1..9|move-ws 1..9|layout ...|focus next|prev|focus-dir left|right|up|down|focus-id <id>|toggle-floating|toggle-fullscreen|close|spawn-terminal|spawn <cmd...>|reload|quit>\n\
                     \n\
                     SETTINGS:\n\
                       ~/.config/neuzot/comp.json & ~/.config/neuzot/keybinds.json (auto-reloaded, or Super + R)\n\
                     \n\
                     HOTKEYS (defaults):\n\
                       Super + T / Super + Enter   Spawn kitty inside neuzot-comp\n\
                       Super + Q                   Close focused window\n\
                       Super + F                   Toggle fullscreen\n\
                       Super + Shift + Space       Toggle floating\n\
                       Super + Space               Cycle layout (center_tile -> tile -> scroller)\n\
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
            _ => {}
        }
    }

    RunOptions {
        backend,
        spawn_kitty,
        layout,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Client mode: `neuzot-comp ipc <command...>`
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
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

    let opts = parse_args();
    match opts.backend.resolve() {
        BackendKind::Winit | BackendKind::Auto => backend::winit::run(opts),
        BackendKind::Drm => backend::drm::run(opts),
    }
}
