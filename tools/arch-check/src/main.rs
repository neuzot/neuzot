use neuzot_arch_check::{
    check::check_workspace,
    load_graph,
    render::{OutputFormat, render_graph},
    rules::neuzot_rules,
};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

const USAGE: &str = "\
Usage:
  neuzot-arch-check check [--manifest-path PATH]
  neuzot-arch-check graph [--format dot|svg|png] [--out PATH] [--include-dev] [--manifest-path PATH]";

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        return Err(USAGE.into());
    };
    if matches!(cmd.as_str(), "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }

    let mut manifest_path: Option<PathBuf> = None;
    let mut format = OutputFormat::Dot;
    let mut out_path: Option<PathBuf> = None;
    let mut include_dev = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--manifest-path" => {
                let value = args.next().ok_or("--manifest-path requires a path")?;
                manifest_path = Some(PathBuf::from(value));
            }
            "--format" if cmd == "graph" => {
                let value = args.next().ok_or("--format requires dot|svg|png")?;
                format = OutputFormat::parse(&value)?;
            }
            "--out" if cmd == "graph" => {
                let value = args.next().ok_or("--out requires a path")?;
                out_path = Some(PathBuf::from(value));
            }
            "--include-dev" if cmd == "graph" => include_dev = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
    }

    let graph = load_graph(manifest_path.as_deref())?;
    let rules = neuzot_rules();

    match cmd.as_str() {
        "check" => {
            let report = check_workspace(&graph, &rules)?;
            if !report.is_ok() {
                for v in &report.violations {
                    println!("FAIL {}: {}", v.rule, v.message);
                }
                return Err(format!(
                    "FAILED invariants ({} violation(s))",
                    report.violations.len()
                ));
            }
            println!(
                "PASS invariants (headless={}, ui_allowed={})",
                report.headless_count, report.ui_allowed_count
            );
            Ok(())
        }
        "graph" => {
            let bytes = render_graph(&graph, &rules, format, include_dev)?;
            if let Some(path) = out_path {
                fs::write(&path, &bytes)
                    .map_err(|err| format!("failed to write {}: {err}", path.display()))?;
            } else {
                io::stdout()
                    .write_all(&bytes)
                    .map_err(|err| format!("failed to write stdout: {err}"))?;
            }
            Ok(())
        }
        other => Err(format!("unknown command '{other}'\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
