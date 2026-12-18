#[path = "neuzot-keyhub-prompt/clipboard.rs"]
mod clipboard;
#[path = "neuzot-keyhub-prompt/ipc.rs"]
mod ipc;
#[path = "neuzot-keyhub-prompt/protocol.rs"]
mod protocol;
#[path = "neuzot-keyhub-prompt/state.rs"]
mod state;
#[cfg(test)]
#[path = "neuzot-keyhub-prompt/tests.rs"]
mod tests;
#[path = "neuzot-keyhub-prompt/theme.rs"]
mod theme;
#[path = "neuzot-keyhub-prompt/ui.rs"]
mod ui;

use std::{
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use eframe::egui;
use neuzot_shell_common::{
    desktop::{self, Appearance},
    theme::initial_appearance,
};
use neuzot_ui::UiLanguage;
use tokio::sync::watch;

use clipboard::{PastePayload, PasteResponse, spawn_read_only_paste};
use ipc::PeerSession;
use protocol::parse_request;
use state::{Outcome, PromptState};
use theme::PromptPalette;

struct PromptApp {
    state: PromptState,
    palette: PromptPalette,
    themes: watch::Receiver<Appearance>,
    peer_closed: Arc<AtomicBool>,
    result_slot: Arc<Mutex<Option<Outcome>>>,
    paste_tx: mpsc::Sender<PasteResponse>,
    paste_rx: mpsc::Receiver<PasteResponse>,
    language: UiLanguage,
}

impl PromptApp {
    fn new(
        state: PromptState,
        palette: PromptPalette,
        themes: watch::Receiver<Appearance>,
        peer_closed: Arc<AtomicBool>,
        result_slot: Arc<Mutex<Option<Outcome>>>,
    ) -> Self {
        let (paste_tx, paste_rx) = mpsc::channel();
        Self {
            state,
            palette,
            themes,
            peer_closed,
            result_slot,
            paste_tx,
            paste_rx,
            language: UiLanguage::current(),
        }
    }

    fn record_outcome(&mut self) {
        if let Some(outcome) = self.state.outcome.take()
            && let Ok(mut slot) = self.result_slot.lock()
            && slot.is_none()
        {
            *slot = Some(outcome);
        }
    }
}

impl eframe::App for PromptApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if self.themes.has_changed().unwrap_or(false) {
            self.palette = PromptPalette::resolved(*self.themes.borrow_and_update());
            self.palette.apply(ctx);
        }
        let focused_widget = ctx.memory(|m| m.focused());

        while let Ok(resp) = self.paste_rx.try_recv() {
            match resp.payload {
                PastePayload::Text(text) => {
                    self.state.inject_validated_paste(
                        raw_input,
                        focused_widget,
                        resp.target,
                        resp.epoch,
                        text,
                    );
                }
                PastePayload::Error(err) => {
                    if self.state.focused && resp.epoch == self.state.paste_epoch {
                        self.state.error = Some(err);
                    }
                }
                PastePayload::Empty => {}
            }
        }

        let tx = self.paste_tx.clone();
        let ctx_clone = ctx.clone();
        self.state
            .filter_raw_input(raw_input, focused_widget, move |target, epoch| {
                spawn_read_only_paste(target, epoch, tx.clone(), ctx_clone.clone());
            });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.peer_closed.load(Ordering::SeqCst) {
            self.state.cancel();
            self.record_outcome();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let lang = UiLanguage::current();
        if self.language != lang {
            self.language = lang;
        }

        ui::render_prompt_ui(ui, &mut self.state, &self.palette, lang);

        if self.state.outcome.is_some() {
            self.record_outcome();
        }
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.record_outcome();
        self.state.form.zeroize_secrets();
    }
}

fn run() -> ExitCode {
    if std::env::args_os().len() != 1 {
        return ExitCode::from(1);
    }

    let mut session = match PeerSession::from_verified_stdin() {
        Ok(session) => session,
        Err(_) => return ExitCode::from(1),
    };

    let raw = match session.read_request() {
        Ok(bytes) => bytes,
        Err(_) => return ExitCode::from(1),
    };

    let request = match parse_request(&raw) {
        Ok(req) => req,
        Err(_) => return ExitCode::from(1),
    };
    drop(raw);

    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        return ExitCode::from(1);
    }

    let state = PromptState::new(request);
    let initial_size = state.form.initial_window_size();
    let window_title = state.title.clone();
    let ctx_slot: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let ctx_for_theme = Arc::clone(&ctx_slot);
    let (tx, mut themes) = watch::channel(initial_appearance());
    let _theme = desktop::subscribe(move |value| {
        if tx.send(value).is_err() {
            return false;
        }
        if let Ok(slot) = ctx_for_theme.lock()
            && let Some(ctx) = slot.as_ref()
        {
            ctx.request_repaint();
        }
        true
    });
    let ctx_for_hangup = Arc::clone(&ctx_slot);
    if session
        .start_watching(move || {
            if let Ok(guard) = ctx_for_hangup.lock()
                && let Some(ctx) = guard.as_ref()
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx.request_repaint();
            }
        })
        .is_err()
    {
        return ExitCode::from(1);
    }

    let peer_closed = session.peer_closed_flag();
    let result_slot: Arc<Mutex<Option<Outcome>>> = Arc::new(Mutex::new(None));
    let result_for_app = Arc::clone(&result_slot);
    let ctx_for_app = Arc::clone(&ctx_slot);

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(initial_size)
            .with_min_inner_size([380.0, 220.0])
            .with_app_id("org.neuzot.KeyHubPrompt"),
        ..Default::default()
    };
    options.clipboard_shortcuts = false;

    let run_result = eframe::run_native(
        &window_title,
        options,
        Box::new(move |cc| {
            if let Ok(mut slot) = ctx_for_app.lock() {
                *slot = Some(cc.egui_ctx.clone());
            }
            if peer_closed.load(Ordering::SeqCst) {
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            let palette = PromptPalette::resolved(*themes.borrow_and_update());
            palette.apply(&cc.egui_ctx);
            Ok(Box::new(PromptApp::new(
                state,
                palette,
                themes,
                peer_closed,
                result_for_app,
            )))
        }),
    );

    session.stop_watching();

    if session.is_peer_closed() {
        return ExitCode::from(2);
    }

    if run_result.is_err() {
        return ExitCode::from(1);
    }

    let outcome = result_slot
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .unwrap_or(Outcome::Cancelled);

    match outcome {
        Outcome::Submitted(response) => {
            let Ok(bytes) = response.serialize_line() else {
                return ExitCode::from(1);
            };
            match session.send_response(&bytes) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::from(1),
            }
        }
        Outcome::Cancelled => ExitCode::from(2),
    }
}

fn main() -> ExitCode {
    run()
}
