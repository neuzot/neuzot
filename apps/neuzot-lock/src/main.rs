//! Neuzot 0S native Wayland session lock and idle daemon.

mod auth;
mod idle;
mod lock;
mod render;

use std::process::ExitCode;

const DEFAULT_LOCK_SECS: u64 = 300;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Lock,
    Idle(u64),
    Help,
}

fn parse_args<I>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = String>,
{
    let mut args = args.into_iter();

    let Some(command) = args.next() else {
        return Ok(Command::Lock);
    };

    match command.as_str() {
        "lock" => Ok(Command::Lock),
        "idle" => {
            let mut lock_secs = DEFAULT_LOCK_SECS;

            while let Some(argument) = args.next() {
                match argument.as_str() {
                    "--lock-secs" => {
                        let value = args
                            .next()
                            .ok_or_else(|| "missing value for --lock-secs".to_owned())?;
                        lock_secs = value
                            .parse::<u64>()
                            .map_err(|_| format!("invalid value for --lock-secs: {value}"))?;
                    }
                    other => return Err(format!("unexpected argument: {other}")),
                }
            }

            Ok(Command::Idle(lock_secs))
        }
        "--help" | "-h" => Ok(Command::Help),
        other => Err(format!("unknown command: {other}")),
    }
}

const USAGE: &str = "\
neuzot-lock - Neuzot 0S session lock and idle daemon

USAGE:
    neuzot-lock [lock]
    neuzot-lock idle [--lock-secs <N>]
    neuzot-lock --help

COMMANDS:
    lock                 Lock the session (default)
    idle                 Start the idle daemon
    -h, --help           Print this help

OPTIONS:
    --lock-secs <N>      Idle timeout before locking, in seconds (default: 300)
";

fn print_usage() {
    print!("{USAGE}");
}

fn finish(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("neuzot-lock: {err}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)) {
        Ok(Command::Lock) => finish(lock::run_lock()),
        Ok(Command::Idle(lock_secs)) => finish(idle::run_idle(lock_secs)),
        Ok(Command::Help) => {
            print_usage();
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("neuzot-lock: {err}");
            print_usage();
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, parse_args};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse_args(args(&[])), Ok(Command::Lock));
        assert_eq!(parse_args(args(&["lock"])), Ok(Command::Lock));
        assert_eq!(parse_args(args(&["idle"])), Ok(Command::Idle(300)));
        assert_eq!(
            parse_args(args(&["idle", "--lock-secs", "42"])),
            Ok(Command::Idle(42))
        );
        assert_eq!(parse_args(args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse_args(args(&["-h"])), Ok(Command::Help));
        assert!(parse_args(args(&["idle", "--lock-secs"])).is_err());
        assert!(parse_args(args(&["idle", "--lock-secs", "nope"])).is_err());
        assert!(parse_args(args(&["bogus"])).is_err());
    }
}
