mod clipboard;
mod clipboard_session;
use neuzot_store::{db, model};
mod fuse_fs;
mod service;
mod watcher;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::Mutex;

use clipboard::{ClipboardService, ClipboardVault};
use db::StoreDb;
use service::NeuzotStoreService;

const BUS_NAME: &str = "org.neuzot.Store";
const OBJECT_PATH: &str = "/org/neuzot/Store";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("serve") => run_server(),
        Some("clipboard-session") => match clipboard_session::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("[neuzot-store] clipboard session: {e}");
                ExitCode::from(1)
            }
        },
        Some(_) => match run_cli(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("[neuzot-store] {e}");
                ExitCode::from(1)
            }
        },
    }
}

fn run_server() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("[neuzot-store] failed to start Tokio runtime: {e}");
            return ExitCode::from(1);
        }
    };
    match runtime.block_on(serve_daemon()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[neuzot-store] fatal: {e}");
            ExitCode::from(1)
        }
    }
}

async fn serve_daemon() -> Result<(), String> {
    let db = Arc::new(Mutex::new(StoreDb::open_default()?));
    let clipboard = Arc::new(Mutex::new(ClipboardVault::open_default()?));
    let _conn = zbus::connection::Builder::session()
        .map_err(|e| e.to_string())?
        .name(BUS_NAME)
        .map_err(|e| e.to_string())?
        .serve_at(OBJECT_PATH, NeuzotStoreService::new(Arc::clone(&db)))
        .map_err(|e| e.to_string())?
        .build()
        .await
        .map_err(|e| e.to_string())?;
    let _clipboard_conn = zbus::connection::Builder::session()
        .map_err(|e| e.to_string())?
        .name(neuzot_proto::BUS_CLIPBOARD)
        .map_err(|e| e.to_string())?
        .serve_at(
            neuzot_proto::PATH_CLIPBOARD,
            ClipboardService::new(Arc::clone(&clipboard)),
        )
        .map_err(|e| e.to_string())?
        .build()
        .await
        .map_err(|e| e.to_string())?;

    let stop_watcher = Arc::new(AtomicBool::new(false));
    let watcher_handle = watcher::spawn_background_indexer(
        Arc::clone(&db),
        Arc::clone(&stop_watcher),
        Duration::from_secs(5),
    );

    eprintln!("[neuzot-store] serving {BUS_NAME} at {OBJECT_PATH} (auto-indexer active)");
    let mut sigterm = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = sigterm.recv() => {}
    }
    stop_watcher.store(true, Ordering::Relaxed);
    let _ = watcher_handle.join();
    Ok(())
}

fn run_cli(args: &[String]) -> Result<(), String> {
    let db = StoreDb::open_default()?;
    match args[0].as_str() {
        "space" => match args.get(1).map(String::as_str) {
            Some("create") => {
                let name = args
                    .get(2)
                    .ok_or("usage: neuzot-store space create <name> [intent]")?;
                let intent = args.get(3).map(String::as_str).unwrap_or("");
                let sp = db.create_space(name, intent)?;
                println!("space #{}: {} ({})", sp.id, sp.name, sp.intent);
            }
            Some("use") => {
                let name = args.get(2).ok_or("usage: neuzot-store space use <name>")?;
                let active = db.set_active_space(name)?;
                println!("active space -> {active}");
            }
            Some("list") | None => {
                let active = db.get_active_space().unwrap_or_default();
                for sp in db.list_spaces()? {
                    let marker = if sp.name == active { "*" } else { " " };
                    println!("{marker} #{}  {}  — {}", sp.id, sp.name, sp.intent);
                }
            }
            Some(other) => return Err(format!("unknown space subcommand: {other}")),
        },
        "ingest" => {
            let dir = args
                .get(1)
                .map(PathBuf::from)
                .ok_or("usage: neuzot-store ingest <dir> [--space <name>]")?;
            let mut space = "Inbox".to_string();
            if args.get(2).map(String::as_str) == Some("--space")
                && let Some(s) = args.get(3)
            {
                space = s.clone();
            }
            let n = db.ingest_dir(&dir, &space, 4)?;
            println!("ingested {n} objects into space '{space}'");
        }
        "mirror" => {
            let id: i64 = args
                .get(1)
                .ok_or("usage: neuzot-store mirror <object_id> <space>")?
                .parse()
                .map_err(|_| "invalid object_id")?;
            let space = args
                .get(2)
                .ok_or("usage: neuzot-store mirror <object_id> <space>")?;
            db.mirror_object(id, space)?;
            println!("mirrored object #{id} -> space '{space}'");
        }
        "search" => {
            let q = args[1..].join(" ");
            for obj in db.search(&q, 30)? {
                println!(
                    "#{}  {}  [{}]  ({})",
                    obj.id,
                    obj.title,
                    obj.spaces.join(", "),
                    obj.backing_path
                );
            }
        }
        "list" => {
            let space = args.get(1).map(String::as_str);
            for obj in db.list_objects(space, 30)? {
                println!(
                    "#{}  {}  [{}]  ({})",
                    obj.id,
                    obj.title,
                    obj.spaces.join(", "),
                    obj.backing_path
                );
            }
        }
        "gc" => {
            let removed = db.gc_missing_objects()?;
            println!("removed {removed} phantom objects");
        }
        "stats" => {
            let st = db.stats()?;
            println!("active_space: {}", st.active_space);
            println!("spaces:       {}", st.space_count);
            println!("objects:      {}", st.object_count);
            println!("mirrors:      {}", st.mirror_link_count);
            println!("tags:         {}", st.tag_count);
            println!("missing:      {}", st.missing_backing_count);
        }
        "doctor" => {
            let repair = args.iter().any(|a| a == "--repair");
            let rep = db.doctor(repair)?;
            println!("objects:       {}", rep.total_objects);
            println!("missing_files: {}", rep.missing_paths.len());
            println!("fts_desynced:  {}", rep.fts_desynced);
            if repair {
                println!("removed:       {}", rep.removed_missing);
                println!("fts_rebuilt:   {}", rep.repaired_fts);
            } else if !rep.missing_paths.is_empty() || rep.fts_desynced {
                println!("hint: run `neuzot-store doctor --repair` to fix");
            }
        }
        "export" => {
            let space = args
                .get(1)
                .map(String::as_str)
                .ok_or("usage: neuzot-store export <space|*> [--json|--markdown] [--out <file>]")?;
            let as_json = args.iter().any(|a| a == "--json");
            let content = if as_json {
                db.export_space_json(space)?
            } else {
                db.export_space_markdown(space)?
            };
            if let Some(pos) = args.iter().position(|a| a == "--out")
                && let Some(out) = args.get(pos + 1)
            {
                std::fs::write(out, &content).map_err(|e| e.to_string())?;
                println!(
                    "exported space '{space}' to {out} ({} bytes)",
                    content.len()
                );
            } else {
                print!("{content}");
            }
        }
        "flow" => match args.get(1).map(String::as_str) {
            Some("create") => {
                let space = args
                    .get(2)
                    .ok_or("usage: neuzot-store flow create <space> <name> [--desc <text>] [--cmd <cmd>]...")?;
                let name = args
                    .get(3)
                    .ok_or("usage: neuzot-store flow create <space> <name> [--desc <text>] [--cmd <cmd>]...")?;
                let mut desc = String::new();
                let mut cmds = Vec::new();
                let mut i = 4;
                while i < args.len() {
                    match args[i].as_str() {
                        "--desc" if i + 1 < args.len() => {
                            desc = args[i + 1].clone();
                            i += 2;
                        }
                        "--cmd" if i + 1 < args.len() => {
                            cmds.push(args[i + 1].clone());
                            i += 2;
                        }
                        _ => i += 1,
                    }
                }
                let f = db.create_flow(space, name, &desc, &cmds)?;
                println!(
                    "flow #{}: {} [{}] ({} cmd(s))",
                    f.id,
                    f.name,
                    f.space_name,
                    f.commands.len()
                );
            }
            Some("delete") => {
                let id: i64 = args
                    .get(2)
                    .ok_or("usage: neuzot-store flow delete <id>")?
                    .parse()
                    .map_err(|_| "invalid flow id")?;
                if db.delete_flow(id)? {
                    println!("deleted flow #{id}");
                } else {
                    println!("flow #{id} not found");
                }
            }
            Some("list") | None => {
                let space = args.get(2).map(String::as_str);
                for f in db.list_flows(space)? {
                    println!(
                        "#{}  {}  [{}]  — {}  ({} cmd)",
                        f.id,
                        f.name,
                        f.space_name,
                        f.description,
                        f.commands.len()
                    );
                }
            }
            Some(other) => return Err(format!("unknown flow subcommand: {other}")),
        },
        "mount" => {
            let mountpoint = args.get(1).map(PathBuf::from).unwrap_or_else(|| {
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("neuzot-spaces")
            });
            fuse_fs::mount_spaces(db, &mountpoint)?;
        }
        "watch" => {
            let mut indexer = watcher::AutoIndexer::new(watcher::WatchRule::default_user_rules());
            let count = indexer.scan_once(&db);
            println!("auto-indexed {count} object(s)");
        }
        "backup" => {
            let json = db.export_snapshot_json()?;
            if let Some(out) = args.get(1) {
                std::fs::write(out, &json).map_err(|e| e.to_string())?;
                println!("snapshot written to {out} ({} bytes)", json.len());
            } else {
                println!("{json}");
            }
        }
        other => {
            return Err(format!(
                "unknown command: {other}\nusage: neuzot-store [serve | space | ingest | mirror | search | list | gc | stats | doctor [--repair] | export <space|*> [--json|--markdown] [--out <file>] | backup]"
            ));
        }
    }
    Ok(())
}
