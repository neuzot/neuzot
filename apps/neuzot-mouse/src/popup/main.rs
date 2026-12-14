//! Independent on-demand popup process. Never opens the dial input devices.
mod cache;
mod cursor_ocr;
mod ipc;
mod tr_popup;
mod wayland;

use ipc::IpcCommand;
use neuzot_ui::UiLanguage;
use neuzot_shell_common::{
    keyhub, mango_ipc, paths,
    popup_config::PopupTranslateConfig,
    services,
    services::{
        ai_backend::AiEvent,
        process::{ProviderEnv, kill_pid},
        translate_provider::{TranslateProviderRegistry, TranslateRequest, spawn_resolved},
        translate_store::load_glossary,
    },
    theme,
    translate_state::{TargetLang, TranslateMode, TranslatePolicy, TranslateState, TranslateTone},
};
use smithay_client_toolkit::{
    compositor::CompositorState,
    output::OutputState,
    reexports::{
        calloop::{EventLoop, channel},
        calloop_wayland_source::WaylandSource,
        protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape,
    },
    registry::RegistryState,
    seat::{SeatState, pointer::cursor_shape::CursorShapeManager},
    shell::wlr_layer::LayerShell,
};
use std::sync::Arc;
use std::time::Duration;
use wayland::WaylandHandles;
use wayland_client::Connection;

use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
struct Runtime {
    wl: WaylandHandles,
    tr_popup: tr_popup::TranslatePopup,
    ai_tx: channel::Sender<AiEvent>,
    ipc_tx: channel::Sender<IpcCommand>,
}
struct AppState {
    runtime: Runtime,
    translate: TranslateState,
    theme: theme::Theme,
    quit: bool,
    lookup: u64,
}
fn toast(text: &str) {
    let text = text.to_owned();
    std::thread::spawn(move || {
        let _ = std::process::Command::new("notify-send")
            .args(["-t", "1500", UiLanguage::current().pick("느좃마우스", "Neuzot Mouse"), &text])
            .status();
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupOption {
    Mode,
    Target,
    Tone,
    Alt,
}

impl AppState {
    fn cycle_option(&mut self, opt: PopupOption) {
        self.lookup = self.lookup.wrapping_add(1);
        match opt {
            PopupOption::Mode => self.translate.cycle_popup_mode(),
            PopupOption::Target => self.translate.cycle_popup_target(),
            PopupOption::Tone => self.translate.cycle_popup_tone(),
            PopupOption::Alt => {
                self.translate.popup_cfg.alt_mode = !self.translate.popup_cfg.alt_mode;
            }
        }

        self.translate.popup_cfg.save();
        self.run_popup_translate(self.runtime.tr_popup.source.clone());
    }
    fn command(&mut self, cmd: IpcCommand) {
        if matches!(cmd, IpcCommand::Selection | IpcCommand::Cursor)
            && neuzot_mouse::settings::load().is_ok_and(|s| !s.popup_enabled)
        {
            return;
        }
        match cmd {
            IpcCommand::Selection => self.request_popup(cursor_ocr::Scope::Selection),
            IpcCommand::Cursor => self.request_popup(cursor_ocr::Scope::Word),
            IpcCommand::TranslatePopupClose => {
                self.lookup = self.lookup.wrapping_add(1);
                self.runtime.tr_popup.close(&self.runtime.wl.conn);
            }
            IpcCommand::Quit => self.quit = true,
        }
    }

    fn event(&mut self, event: AiEvent) {
        let popup = &mut self.runtime.tr_popup;
        match event {
            AiEvent::PopupTarget {
                gen_id,
                result,
                context,
            } if gen_id == self.lookup => {
                if let Ok(Some((text, origin))) = result {
                    if popup.browser_context != context || !popup.is_open() {
                        popup.wiki_tags.clear();
                        popup.context_input.clear();
                    }
                    popup.browser_context = context;
                    popup.origin = origin;
                    self.translate.popup_cfg = PopupTranslateConfig::load();
                    self.theme = theme::load_shell_theme();
                    self.run_popup_translate(text);
                } else if result.is_err() {
                    toast(UiLanguage::current().pick("화면의 글자를 읽지 못했습니다", "Could not read text on the screen."));
                }
            }
            AiEvent::TranslateChunk { gen_id, text } if gen_id == popup.gen_id => {
                popup.result.push_str(&text);
                popup.fit_to_content(&self.runtime.wl.conn);
                popup.dirty = true;
            }
            AiEvent::TranslateDone { gen_id, ok, .. } if gen_id == popup.gen_id => {
                popup.cache.finish(gen_id, ok, &popup.result);
                popup.running = false;
                if !ok || popup.result.trim().is_empty() {
                    popup.close(&self.runtime.wl.conn);
                    toast(UiLanguage::current().pick("번역을 완료하지 못했습니다", "Translation failed."));
                } else {
                    popup.fit_to_content(&self.runtime.wl.conn);
                    popup.dirty = true;
                }
            }
            _ => {}
        }
    }
    pub(crate) fn request_popup(&mut self, scope: cursor_ocr::Scope) {
        self.lookup = self.lookup.wrapping_add(1);
        let gen_id = self.lookup;
        let popup = &mut self.runtime.tr_popup;
        if let Some(path) = ipc::extractor_socket() {
            let selection = scope == cursor_ocr::Scope::Selection;
            let tx = self.runtime.ai_tx.clone();
            let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
            popup
                .lookup_cancelled
                .store(true, std::sync::atomic::Ordering::Release);
            popup.lookup_cancelled = cancelled.clone();
            std::thread::spawn(move || {
                let unit = if selection { "selection" } else { "word" };
                if let Some(extracted) = cursor_ocr::extract(path, unit, &cancelled)
                    && !cancelled.load(std::sync::atomic::Ordering::Acquire)
                {
                    let origin = if selection { "선택 영역" } else { "단어" };
                    let _ = tx.send(AiEvent::PopupTarget {
                        gen_id,
                        context: extracted.context,
                        result: Ok(Some((extracted.text, origin))),
                    });
                }
            });
            return;
        }
        // A selection shortcut with no live selection must leave even an
        // already open popup and its in-flight translation untouched.
        if scope == cursor_ocr::Scope::Selection {
            let tx = self.runtime.ai_tx.clone();
            std::thread::spawn(move || {
                if let Some(text) = cursor_ocr::current_selection() {
                    let _ = tx.send(AiEvent::PopupTarget {
                        gen_id,
                        context: None,
                        result: Ok(Some((text, "선택 영역"))),
                    });
                }
            });
            return;
        }
        let was_open = popup.is_open();
        popup.close(&self.runtime.wl.conn);

        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        popup.lookup_cancelled = cancelled.clone();
        let tx = self.runtime.ai_tx.clone();
        std::thread::spawn(move || {
            // Let the compositor retire the previous popup before sampling the screen.
            if was_open {
                std::thread::sleep(std::time::Duration::from_millis(35));
            }
            let result = cursor_ocr::resolve(scope, &cancelled);
            let _ = tx.send(AiEvent::PopupTarget {
                gen_id,
                result,
                context: None,
            });
        });
    }
    pub(crate) fn run_popup_translate(&mut self, clean: String) {
        self.translate.glossary = load_glossary();
        let cfg = &self.translate.popup_cfg;
        let target =
            TranslatePolicy::resolve_target(TargetLang::parse_or_default(&cfg.target), &clean);
        let use_glossary = cfg.use_glossary && !self.translate.glossary.is_empty();
        let mode = TranslatePolicy::resolve_mode(
            TranslateMode::parse_or_default(&cfg.mode),
            cfg.alt_mode,
            use_glossary,
            TranslateTone::parse_or_default(&cfg.tone),
            &target,
            &clean,
        );
        let glossary = if cfg.use_glossary {
            self.translate.glossary.clone()
        } else {
            Vec::new()
        };
        let tone = cfg.tone.clone();
        let alt_mode = cfg.alt_mode;

        self.runtime.tr_popup.invalidate_request();
        let gen_id = self.runtime.tr_popup.gen_id;
        kill_pid(&self.runtime.tr_popup.pid);
        let wiki_context = if self.runtime.tr_popup.source.trim() == clean.trim() {
            self.runtime.tr_popup.composed_wiki_context()
        } else {
            String::new()
        };
        self.runtime.tr_popup.open(
            &self.runtime.wl,
            self.runtime.ipc_tx.clone(),
            clean.clone(),
            (mode.clone(), target.clone()),
            &self.translate.popup_cfg,
            gen_id,
        );
        let popup = &mut self.runtime.tr_popup;
        let request = TranslateRequest {
            source_text: clean,
            mode,
            target_lang: target,
            tone,
            alt_mode,
            wiki_mode: true,
            wiki_context,
            browser_context: popup.browser_context.clone(),
            glossary,
            cli_backend: keyhub::translation_backend(),
        };
        let env = ProviderEnv::from_system();
        let registry = TranslateProviderRegistry::default_registry();
        let provider = registry.resolve(&request.mode, &request.cli_backend, env.has_trans);
        let model = env.translation_model(provider.id()).unwrap_or_default();
        if let Some(result) = popup.cache.begin(gen_id, &request, provider.id(), model) {
            popup.running = false;
            popup.result = result;
            popup.fit_to_content(&self.runtime.wl.conn);
            popup.dirty = true;
            return;
        }
        spawn_resolved(
            gen_id,
            &request,
            provider,
            env,
            Arc::clone(&popup.pid),
            self.runtime.ai_tx.clone(),
        );
    }
}

fn run(socket: std::os::unix::net::UnixDatagram) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env().expect("Failed to connect to Wayland display");
    let (globals, event_queue) = wayland_client::globals::registry_queue_init(&conn)
        .expect("Failed to init Wayland registry");
    let qh = event_queue.handle();

    let compositor_state =
        CompositorState::bind(&globals, &qh).expect("wl_compositor not available");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("wlr_layer_shell not available");
    let cursor_shape_manager = CursorShapeManager::bind(&globals, &qh).ok();
    let text_input_manager: Option<ZwpTextInputManagerV3> = globals.bind(&qh, 1..=1, ()).ok();

    let (ai_tx, ai_rx) = channel::channel::<AiEvent>();

    let (ipc_tx, ipc_rx) = channel::channel::<IpcCommand>();
    let wl = WaylandHandles {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor_state,
        layer_shell,
        conn: conn.clone(),
        qh,
        pointer: None,
        cursor_shape_manager,
        cursor_shape_device: None,
        pointer_enter_serial: 0,
        current_cursor_shape: Shape::Default,
        keyboard: None,
        text_input_manager,
        text_input: None,
        shift_down: false,
        ctrl_down: false,
        alt_down: false,
        super_down: false,
        ime_preedit: String::new(),
        ime_pending_preedit: None,
        ime_pending_commit: None,
    };

    let mut state = AppState {
        runtime: Runtime {
            wl,
            tr_popup: tr_popup::TranslatePopup::new(),
            ai_tx,
            ipc_tx: ipc_tx.clone(),
        },
        translate: TranslateState::new(vec![], vec![], PopupTranslateConfig::default()),
        theme: theme::load_shell_theme(),
        quit: false,
        lookup: 0,
    };
    let mut events: EventLoop<AppState> = EventLoop::try_new()?;
    let handle = events.handle();
    WaylandSource::new(conn, event_queue).insert(handle.clone())?;
    handle
        .insert_source(ai_rx, |event, _, state| {
            if let channel::Event::Msg(event) = event {
                state.event(event);
            }
        })
        .map_err(|e| e.error)?;
    handle
        .insert_source(ipc_rx, |event, _, state| {
            if let channel::Event::Msg(cmd) = event {
                state.command(cmd);
            }
        })
        .map_err(|e| e.error)?;
    ipc::listen(socket, ipc_tx);
    while !state.quit {
        let retry = state.runtime.tr_popup.dirty
            && state
                .runtime
                .tr_popup
                .renderer
                .as_ref()
                .is_some_and(|r| r.needs_frame_retry());
        let timeout = if retry {
            Some(Duration::from_millis(16))
        } else if state.runtime.tr_popup.is_open() {
            Some(Duration::from_millis(500))
        } else {
            None
        };
        events.dispatch(timeout, &mut state)?;
        let popup = &mut state.runtime.tr_popup;
        if popup.pending_close {
            state.lookup = state.lookup.wrapping_add(1);
            popup.close(&state.runtime.wl.conn);
        }
        if popup.is_open() && popup.language != UiLanguage::current() {
            popup.language = UiLanguage::current();
            popup.fit_to_content(&state.runtime.wl.conn);
            popup.dirty = true;
        }
        if popup.dirty {
            popup.draw(
                &state.theme,
                wayland::layer_scale(popup.layer_surface.as_ref()),
                &state.runtime.wl.ime_preedit,
            );
        }
    }
    state.runtime.tr_popup.close(&state.runtime.wl.conn);
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    ipc::start()
}
