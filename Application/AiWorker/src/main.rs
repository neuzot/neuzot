use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some() {
        eprintln!("neuzot-ai-worker: expected no arguments");
        return ExitCode::FAILURE;
    }
    if neuzot_ai_chat::ipc::worker().is_err() {
        // Never include the request or provider diagnostics in stderr.
        eprintln!("neuzot-ai-worker: could not process request");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
