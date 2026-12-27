//! Independent on-demand popup process. Never opens the dial input devices.
mod cache;
mod cursor_ocr;
mod ipc;
mod lookup;
mod settings_ui;
mod tr_popup;
mod wayland;

use ipc::IpcCommand;
use neuzot_shell_common::{
    comp_ipc, paths, services,
    services::{
        ai_backend::{self, AiEvent},
        process::kill_pid,
        translate_provider::spawn_translate,
    },
    theme,
    translate_state::{TranslateState, routing},
};
use neuzot_translation::{TargetLang, TranslateMode, TranslatePolicy, TranslateRequest, store::load_glossary};
use neuzot_popup_settings::{PopupTranslateConfig, popup_enabled};
use neuzot_ui::UiLanguage;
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
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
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
/// A lookup and a translation have distinct generations. A retry of the
/// displayed text keeps the window that supplied it, even across option edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DialTarget {
    lookup: u64,
    scope: lookup::Scope,
    window: u64,
}

impl DialTarget {
    fn is_current(self, generation: u64) -> bool {
        self.lookup == generation && lookup::target_matches(self.scope, self.window)
    }
}

struct AppState {
    runtime: Runtime,
    translate: TranslateState,
    popup_cfg: PopupTranslateConfig,
    theme: theme::Theme,
    quit: bool,
    lookup: u64,
    lookup_target: Option<DialTarget>,
    agy_models: Option<Vec<ai_backend::AvailableModel>>,
    agy_loading: bool,
}
fn target_changed(language: UiLanguage) -> &'static str {
    language.pick(
        "원래 창이 바뀌었거나 요청이 만료되어 번역을 취소했습니다.",
        "Translation cancelled. The original window changed or the request expired.",
    )
}

fn toast(text: &str) {
    let text = text.to_owned();
    std::thread::spawn(move || {
        let _ = std::process::Command::new("notify-send")
            .args([
                "-t",
                "1500",
                UiLanguage::current().pick("느좃마우스", "Neuzot Mouse"),
                &text,
            ])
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

fn save_options(cfg: &mut PopupTranslateConfig, previous: &PopupTranslateConfig) -> bool {
    match cfg.save_changes(previous) {
        Ok(latest) => {
            *cfg = latest;
            true
        }
        Err(error) => {
            *cfg = PopupTranslateConfig::load();
            let lang = UiLanguage::current();
            toast(if error.kind() == std::io::ErrorKind::WouldBlock {
                lang.pick(
                    "같은 설정이 변경됐습니다. 다시 시도하세요.",
                    "Setting changed elsewhere. Try again.",
                )
            } else {
                lang.pick(
                    "팝업 설정을 저장할 수 없습니다.",
                    "Could not save popup settings.",
                )
            });
            false
        }
    }
}

impl AppState {
    fn cycle_option(&mut self, opt: PopupOption) {
        let previous = self.popup_cfg.clone();
        match opt {
            PopupOption::Mode => self.popup_cfg.cycle_popup_mode(),
            PopupOption::Target => self.popup_cfg.cycle_popup_target(),
            PopupOption::Tone => self.popup_cfg.cycle_popup_tone(),
            PopupOption::Alt => self.popup_cfg.toggle_alt(),
        }

        if save_options(&mut self.popup_cfg, &previous) {
            self.run_popup_translate(self.runtime.tr_popup.source.clone());
        }
    }
    fn command(&mut self, cmd: IpcCommand) {
        match cmd {
            IpcCommand::Lookup { scope, window } => {
                if matches!(popup_enabled(), Ok(false)) {
                    if window.is_some() {
                        toast(
                            UiLanguage::current()
                                .pick("번역 팝업이 꺼져 있습니다.", "Translation popup disabled."),
                        );
                    }
                    return;
                }
                self.request_popup(scope, window);
            }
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
            } if gen_id == self.lookup && !popup.lookup_cancelled.load(Ordering::Acquire) => {
                let requested = self.lookup_target.take();
                if let Ok(Some((text, origin))) = result {
                    if requested.is_some_and(|target| !target.is_current(self.lookup)) {
                        toast(target_changed(UiLanguage::current()));
                        return;
                    }
                    if popup.source_target != requested
                        || popup.browser_context != context
                        || !popup.is_open()
                    {
                        popup.wiki_tags.clear();
                        popup.context_input.clear();
                    }
                    popup.source_target = requested;
                    popup.browser_context = context;
                    popup.origin = origin;
                    self.popup_cfg = PopupTranslateConfig::load();
                    self.theme = theme::load_shell_theme();
                    self.run_popup_translate(text);
                } else if let Err(reason) = result {
                    if requested.is_some() {
                        // Pinned lookups return only local, user-facing errors.
                        toast(&reason);
                    } else {
                        toast(UiLanguage::current().pick(
                            "화면의 글자를 읽지 못했습니다",
                            "Could not read text on the screen.",
                        ));
                    }
                }
            }
            AiEvent::TranslateChunk { gen_id, text } if gen_id == popup.gen_id && popup.running => {
                popup.result.push_str(&text);
                popup.fit_to_content(&self.runtime.wl.conn);
                popup.dirty = true;
            }
            AiEvent::TranslateDone {
                gen_id,
                ok,
                err,
                report,
            } if gen_id == popup.gen_id && popup.running => {
                popup.cache.finish(gen_id, ok, &popup.result);
                popup.running = false;
                popup.run = self.translate.selection.take().map(|s| (s, report));
                if !ok || popup.result.trim().is_empty() {
                    popup.error = err.unwrap_or_else(|| {
                        UiLanguage::current()
                            .pick("번역을 완료하지 못했습니다", "Translation failed.")
                            .into()
                    });
                    if self.translate.setup.backend == "agy" {
                        self.agy_models = None;
                    }
                }
                popup.fit_to_content(&self.runtime.wl.conn);
                popup.dirty = true;
            }
            AiEvent::AgyModels(models) => {
                self.agy_loading = false;
                self.agy_models = Some(models);
                if let Some(req) = popup.waiting_catalog.take()
                    && popup.is_open()
                    && self.popup_recipient_unchanged()
                {
                    self.prepare_popup(req);
                }
            }
            _ => {}
        }
    }
    fn request_popup(&mut self, scope: lookup::Scope, window: Option<u64>) {
        self.lookup = self.lookup.wrapping_add(1);
        let gen_id = self.lookup;
        self.lookup_target = window.map(|window| DialTarget {
            lookup: gen_id,
            scope,
            window,
        });
        let popup = &mut self.runtime.tr_popup;
        // An empty selection must not close or cancel a visible translation.
        // A cursor lookup must never sample the previous popup.
        let retire = scope == lookup::Scope::Word && popup.is_open();
        if retire {
            popup.close(&self.runtime.wl.conn);
        }
        popup.lookup_cancelled.store(true, Ordering::Release);
        let cancelled = Arc::new(AtomicBool::new(false));
        popup.lookup_cancelled = cancelled.clone();
        let tx = self.runtime.ai_tx.clone();
        std::thread::spawn(move || {
            if retire {
                std::thread::sleep(Duration::from_millis(35));
            }
            let result = lookup::resolve(scope, window, &cancelled);
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let origin = match scope {
                lookup::Scope::Selection => "선택 영역",
                lookup::Scope::Word => "단어",
            };
            let (result, context) = match result {
                Ok(Some(hit)) => (Ok(Some((hit.text, origin))), hit.context),
                Ok(None) => return,
                Err(e) => (Err(e), None),
            };
            let _ = tx.send(AiEvent::PopupTarget {
                gen_id,
                result,
                context,
            });
        });
    }
    pub(crate) fn run_popup_translate(&mut self, clean: String) {
        if self
            .runtime
            .tr_popup
            .source_target
            .is_some_and(|t| t.lookup != self.lookup)
        {
            toast(target_changed(UiLanguage::current()));
            return;
        }
        self.translate.setup = routing::Setup::load();
        self.translate.glossary = load_glossary();
        let cfg = &self.popup_cfg;
        let target =
            TranslatePolicy::resolve_target(TargetLang::parse_or_default(&cfg.target), &clean);
        let popup = &mut self.runtime.tr_popup;
        popup.invalidate_request();
        self.translate.selection = None;
        kill_pid(&popup.pid);
        let gen_id = popup.gen_id;
        let wiki = cfg.mode == "wiki";
        let wiki_context = if wiki && popup.source.trim() == clean.trim() {
            popup.composed_wiki_context()
        } else {
            String::new()
        };
        let request = TranslateRequest {
            source_text: clean.clone(),
            mode: cfg.mode.clone(),
            target_lang: target.clone(),
            tone: cfg.tone.clone(),
            alt_mode: cfg.alt_mode,
            wiki_mode: wiki,
            wiki_context,
            browser_context: if wiki {
                popup.browser_context.clone()
            } else {
                None
            },
            glossary: if cfg.use_glossary {
                self.translate.glossary.clone()
            } else {
                vec![]
            },
            cli_backend: self.translate.setup.backend.clone(),
        };
        popup.open(
            &self.runtime.wl,
            self.runtime.ipc_tx.clone(),
            clean,
            (cfg.mode.clone(), target),
            cfg,
            gen_id,
        );
        self.prepare_popup(request);
    }

    fn prepare_popup(&mut self, req: TranslateRequest) {
        let backend = self.translate.setup.backend.as_str();
        let codex;
        let models = match backend {
            "codex" => {
                codex = ai_backend::codex_catalog();
                codex.as_slice()
            }
            "agy" => self.agy_models.as_deref().unwrap_or_default(),
            _ => &[],
        };
        let popup = &mut self.runtime.tr_popup;
        match routing::prepare(req.clone(), &self.translate.setup, models) {
            Ok(plan) => {
                popup.mode.clone_from(&plan.req.mode);
                popup.target_lang.clone_from(&plan.req.target_lang);
                if plan.changes.is_empty() {
                    self.start_popup(plan);
                    return;
                }
                popup.pending = Some(Box::new(plan));
                popup.running = false;
            }
            Err(routing::Problem::Choice(ai_backend::policy::ChoiceError::NoCatalog))
                if backend == "agy" && self.agy_models.is_none() =>
            {
                if !self.agy_loading {
                    self.agy_loading = true;
                    ai_backend::fetch_agy_models(self.runtime.ai_tx.clone());
                }
                popup.waiting_catalog = Some(req);
            }
            Err(err) => {
                popup.error = err.message(popup.language).into();
                popup.running = false;
                if backend == "agy" {
                    self.agy_models = None;
                }
            }
        }
        popup.fit_to_content(&self.runtime.wl.conn);
        popup.dirty = true;
    }

    // A delayed catalog or a pending confirmation only authorizes the
    // original recipient and profile, even if KeyHub changed meanwhile.
    fn popup_recipient_unchanged(&mut self) -> bool {
        if self.translate.setup == routing::Setup::load() {
            return true;
        }
        let popup = &mut self.runtime.tr_popup;
        popup.running = false;
        popup.hitboxes.clear();
        popup.error = popup
            .language
            .pick(
                "번역 설정이 변경되었습니다. 다시 확인하세요.",
                "Translation preferences changed. Review and try again.",
            )
            .into();
        popup.fit_to_content(&self.runtime.wl.conn);
        popup.dirty = true;
        false
    }

    // A provider catalog or consent dialog may have delayed this request.
    // Validate the source again before saving consent or consulting the cache.
    fn source_current(&mut self, plan: &routing::Plan) -> bool {
        let popup = &mut self.runtime.tr_popup;
        if !popup.is_open() || popup.source != plan.req.source_text {
            return false;
        }
        if popup
            .source_target
            .is_none_or(|target| target.is_current(self.lookup))
        {
            return true;
        }
        // A new lookup may already be running. Only retire this translation.
        popup.hitboxes.clear();
        popup.running = false;
        popup.error = target_changed(popup.language).into();
        popup.fit_to_content(&self.runtime.wl.conn);
        popup.dirty = true;
        false
    }

    fn confirm_popup(&mut self, save: bool) {
        let popup = &mut self.runtime.tr_popup;
        if save && popup.pending.as_ref().is_some_and(|p| !p.can_save()) {
            return;
        }
        let Some(plan) = popup.pending.take() else {
            return;
        };
        if !self.popup_recipient_unchanged() || (save && !self.source_current(&plan)) {
            return;
        }
        let popup = &mut self.runtime.tr_popup;
        if save {
            let mut mode = TranslateMode::parse_or_default(&self.popup_cfg.mode);
            plan.remember(&mut self.translate.setup, &mut mode);
            for change in &plan.changes {
                match change {
                    routing::Change::Split(_) => {}
                    routing::Change::Auto(pair) => {
                        if pair.save().is_err() {
                            toast(
                                popup
                                    .language
                                    .pick("동의를 저장할 수 없습니다.", "Could not save consent."),
                            );
                        }
                    }
                    routing::Change::Deep => {
                        let previous = self.popup_cfg.clone();
                        self.popup_cfg.mode = mode.as_str().into();
                        save_options(&mut self.popup_cfg, &previous);
                    }
                    routing::Change::Profile { .. } => {
                        if neuzot_shell_common::config::update_app_config(|cfg| {
                            let mut profiles = cfg.ai.profiles();
                            profiles
                                .translation
                                .clone_from(&self.translate.setup.profile);
                            cfg.ai.set_profiles(profiles);
                        })
                        .is_err()
                        {
                            toast(
                                popup
                                    .language
                                    .pick("설정을 저장할 수 없습니다.", "Could not save settings."),
                            );
                        }
                    }
                }
            }
        }
        self.start_popup(*plan);
    }

    fn start_popup(&mut self, plan: routing::Plan) {
        if !self.source_current(&plan) {
            return;
        }
        let popup = &mut self.runtime.tr_popup;
        let gen_id = popup.gen_id;
        let key = plan.selection.label();
        popup.hitboxes.clear();
        popup.scroll = 0.0;
        popup.dirty = true;
        if let Some(result) = popup
            .cache
            .begin(gen_id, &plan.req, &plan.selection.provider, &key)
        {
            popup.running = false;
            popup.result = result;
            popup.run = Some((
                plan.selection,
                ai_backend::execution::Report {
                    local_cache: true,
                    ..Default::default()
                },
            ));
            popup.fit_to_content(&self.runtime.wl.conn);
            return;
        }
        popup.running = true;
        popup.fit_to_content(&self.runtime.wl.conn);
        self.translate.selection = Some(plan.selection.clone());
        spawn_translate(
            gen_id,
            plan.req,
            plan.selection,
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
        translate: TranslateState::new(vec![], vec![]),
        popup_cfg: PopupTranslateConfig::default(),
        theme: theme::load_shell_theme(),
        quit: false,
        lookup: 0,
        lookup_target: None,
        agy_models: None,
        agy_loading: false,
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
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--settings")) {
        return settings_ui::run(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    ipc::start()
}
