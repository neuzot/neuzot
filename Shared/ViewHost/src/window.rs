//! Standalone renderer for the same registered View1 providers as Drawer.
use eframe::egui::{self, Key, Ui};
use neuzot_proto::view::{Manifest, MAX_QUERY, POPUP, WINDOW};
use neuzot_ui::view::egui as widgets;
use neuzot_view_host::{Change, Host, Screen, Session, Update, select_provider};
use std::{
    process::ExitCode,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

const DEBOUNCE: Duration = Duration::from_millis(120);

#[cfg(feature = "forms")]
mod window {
    mod slots;
    pub use slots::*;
}

fn connect(context: &egui::Context, slot: &'static str) -> (Host, Receiver<Update>) {
    let (sender, receiver) = mpsc::channel();
    let context = context.clone();
    let host = Host::new(slot, move |update| {
        if sender.send(update).is_err() {
            return false;
        }
        context.request_repaint();
        true
    });
    (host, receiver)
}

struct Window {
    slot: &'static str,
    catalog: Host,
    listings: Receiver<Update>,
    providers: Vec<Manifest>,
    requested: Option<String>,
    selected: Option<usize>,
    connection: Option<(Session, Receiver<Update>)>,
    screen: Screen,
    query: String,
    cursor: usize,
    focus: bool,
    editor: widgets::Editor,
    #[cfg(feature = "forms")]
    slots: window::Slots,
    read_at: Option<Instant>,
    notice: Option<&'static str>,
    renderer: widgets::Renderer,
    presentation: String,
}

impl Window {
    fn new(context: &egui::Context, slot: &'static str, requested: Option<String>) -> Self {
        let (mut catalog, listings) = connect(context, slot);
        catalog.discover();
        Self {
            slot, catalog, listings, providers: vec![], requested, selected: None,
            connection: None, screen: Screen::default(), query: String::new(),
            cursor: 0, focus: true, editor: widgets::Editor::default(), read_at: None,
            #[cfg(feature = "forms")]
            slots: window::Slots::default(),
            notice: None, renderer: widgets::Renderer::new(context), presentation: String::new(),
        }
    }

    fn select(&mut self, index: Option<usize>) {
        self.selected = index;
        // Dropping the inbox also discards any late reply from the old lease.
        self.connection = None;
        self.screen.clear(None);
        // Keep widget and accessibility identity stable across refreshes, but
        // never carry an input or click across mounts of the same provider.
        self.presentation = index.map_or_else(String::new, |i| {
            format!("{}:{}", self.providers[i].bus, self.screen.generation)
        });
        self.renderer.reveal_selection();
        self.query.clear();
        self.focus = true;
        self.cursor = 0;
        self.notice = None;
        self.read_at = None;
    }

    fn providers(&mut self, providers: Vec<Manifest>) {
        let previous = std::mem::replace(&mut self.providers, providers);
        #[cfg(feature = "forms")]
        if self.slots.current().is_some() { return; }
        let selected = select_provider(&self.providers, self.requested.as_deref());
        if let Some((old, new)) = self.selected.zip(selected)
            && previous[old].same_view(&self.providers[new])
        {
            self.selected = selected;
            return;
        }
        // Never silently redirect a mounted editor to another package when
        // an alias becomes ambiguous or the package disappears.
        if let Some(index) = selected {
            self.requested = Some(self.providers[index].bus.clone());
        }
        self.editor = widgets::Editor::default();
        self.select(selected);
        if selected.is_none() && self.requested.is_some() {
            self.screen.error = Some("지정한 제공자를 찾을 수 없거나 이름이 중복됩니다.");
        }
    }

    fn pending(&self) -> bool {
        self.connection.as_ref().is_some_and(|(s, _)| s.pending())
    }

    fn activating(&self) -> bool {
        self.connection.as_ref().is_some_and(|(s, _)| s.activating())
    }

    fn receive(&mut self, context: &egui::Context) {
        if self.catalog.pending() {
            match self.listings.try_recv() {
                Ok(Update::List(providers)) => {
                    self.catalog.received();
                    self.providers(providers);
                }
                Err(TryRecvError::Empty) => context.request_repaint_after(Duration::from_millis(500)),
                _ => {
                    (self.catalog, self.listings) = connect(context, self.slot);
                    self.notice = Some("제공자 목록을 불러올 수 없습니다.");
                }
            }
        }
        let Some((session, inbox)) = &mut self.connection else { return };
        if !session.pending() { return; }
        let update = match inbox.try_recv() {
            Ok(update) => update,
            Err(TryRecvError::Empty) => {
                context.request_repaint_after(Duration::from_millis(500));
                return;
            }
            Err(TryRecvError::Disconnected) => {
                self.connection = None;
                self.screen.clear(Some("화면 연결이 종료되었습니다."));
                self.read_at = Some(Instant::now() + Duration::from_secs(1));
                return;
            }
        };
        let command = session.activating();
        let changed_field = self.screen.changes_field(&update);
        let had_rows = !self.screen.rows().is_empty();
        match session.receive(&mut self.screen, &self.query, self.cursor, update) {
            Change::Frame { selected, query } => {
                if let Some(query) = query { self.query = query; }
                if selected != Some(self.cursor) { self.renderer.reveal_selection(); }
                if command || changed_field || (selected.is_none() && had_rows) {
                    self.focus = true;
                }
                self.cursor = selected.unwrap_or(0);
                if command { self.notice = None; }
            }
            Change::Completed(feedback) => {
                if self.slot == POPUP && feedback.release_focus && feedback.notice.is_none() {
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                self.notice = feedback.notice.or(Some("완료했습니다."));
            }
            Change::Unchanged | Change::Redraw => {}
        }
    }

    fn refresh(&mut self, context: &egui::Context) {
        let Some(index) = self.selected else { return };
        if self.pending() || self.editor.composing() || self.query.len() > MAX_QUERY { return; }
        if let Some(at) = self.read_at {
            let delay = at.saturating_duration_since(Instant::now());
            if !delay.is_zero() {
                context.request_repaint_after(delay);
                return;
            }
            self.read_at = None;
            if let Some((session, _)) = &mut self.connection { session.reload(); }
        } else if context.input(|i| i.pointer.any_down()) {
            context.request_repaint_after(DEBOUNCE);
            return;
        }
        let (session, _) = self.connection.get_or_insert_with(|| {
            let (host, inbox) = connect(context, self.slot);
            (Session::new(host, self.providers[index].clone()), inbox)
        });
        if let Some(delay) = session.refresh(&mut self.screen, &self.query) {
            context.request_repaint_after(delay);
        } else if session.pending() {
            context.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn picker(&mut self, ui: &mut Ui) {
        let tabs = self.providers.iter().map(|p| widgets::Tab { key: &p.bus, name: &p.title });
        let active = self.selected;
        #[cfg(feature = "forms")]
        let (tabs, active) = (
            tabs.chain(window::TABS),
            active.or_else(|| self.slots.current().map(|i| i + self.providers.len())),
        );
        let tabs: Vec<_> = tabs.collect();
        match self.renderer.tabs(ui, &tabs, active) {
            Some(widgets::Pick::Select(i)) if Some(i) != active => {
                self.editor.blur(ui.ctx());
                #[cfg(feature = "forms")]
                {
                    self.slots.close();
                    if i >= self.providers.len() {
                        self.requested = None;
                        self.select(None);
                        self.slots.open(i - self.providers.len());
                        return;
                    }
                }
                self.requested = Some(self.providers[i].bus.clone());
                self.select(Some(i));
            }
            Some(widgets::Pick::Rescan) => {
                if !self.catalog.discover() {
                    (self.catalog, self.listings) = connect(ui.ctx(), self.slot);
                    self.catalog.discover();
                }
            }
            _ => {}
        }
    }

    fn content(&mut self, ui: &mut Ui) {
        if self.slot != POPUP {
            ui.add_enabled_ui(!self.catalog.pending() && !self.editor.guarded(), |ui| self.picker(ui));
            #[cfg(feature = "forms")]
            if self.slots.current().is_some() {
                self.slots.show(ui, &mut self.renderer, &mut self.editor);
                return;
            }
        }
        let Some(_) = self.selected else {
            if self.slot == POPUP && ui.input(|i| i.key_pressed(Key::Escape)) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if self.catalog.pending() {
                ui.spinner();
            } else if self.providers.is_empty() {
                ui.label("등록된 창 제공자가 없습니다.");
            }
            if let Some(message) = self.screen.error {
                ui.label(message);
            }
            return;
        };
        let ctx = ui.ctx().clone();
        let ime = self.editor.guarded();
        // Reserve the bottom panel before calculating the virtual row range.
        // Both layouts process edits before allowing activation of a result.
        let pending = self.pending();
        let editable = !self.activating();
        let (field, mut reread) = widgets::input(
            &mut self.renderer, ui, &self.presentation, self.screen.view(), &mut self.query,
            editable, "검색", |ui| ui.add_enabled(!pending, egui::Button::new("새로 고침"))
                .on_hover_text("F5").clicked(),
        );
        if self.focus || self.editor.refocus() {
            field.request_focus();
            self.focus = false;
        }
        self.editor.field(ui, &field, self.screen.generation, field.id.value());
        if !ime && !self.activating() && (field.has_focus() || self.slot == POPUP)
            && ctx.input(|i| i.key_pressed(Key::Escape))
        {
            if self.slot == POPUP && self.query.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.query.clear();
            self.focus = true;
            reread = true;
        }
        if field.changed() || reread {
            self.cursor = 0;
            self.notice = None;
            self.screen.error = None;
            self.read_at = Some(Instant::now() + DEBOUNCE);
        }
        if self.query.len() > MAX_QUERY {
            ui.colored_label(ui.visuals().error_fg_color, format!("검색어는 {MAX_QUERY}바이트까지 입력할 수 있습니다."));
            return;
        }
        if !self.pending() && !ime && (reread || ctx.input(|i| i.key_pressed(Key::F5))) {
            self.screen.error = None;
            self.read_at = Some(Instant::now());
        }
        if let Some(message) = self.notice {
            ui.label(message);
        }
        if let Some(message) = self.screen.error {
            ui.colored_label(ui.visuals().error_fg_color, message);
            ui.weak("자동으로 다시 연결합니다. 새로 고침으로 바로 재시도할 수 있습니다.");
            return;
        }
        let Some(view) = self.screen.current(&self.query).filter(|_| {
            self.read_at.is_none() && !self.activating() && !self.editor.composing()
        }) else {
            if self.pending() {
                ui.spinner();
            }
            return;
        };
        let action = widgets::results(
            &mut self.renderer, ui, &self.presentation, view, &mut self.cursor, &field, ime,
        );
        if !ime && let Some(selection) = action
            && let Some((session, _)) = &mut self.connection
            && session.activate(&mut self.screen, &self.query, selection)
        {
            self.notice = None;
            ctx.request_repaint();
        }
    }
}

impl eframe::App for Window {
    fn raw_input_hook(&mut self, context: &egui::Context, raw: &mut egui::RawInput) {
        self.editor.filter(context, raw);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        self.renderer.begin();
        context.request_repaint_after(self.catalog.scan_if_due());
        // An in-flight read or rediscovery must not replace the field before
        // its final IME commit. The inbox stays bounded by one pending job.
        if !self.editor.guarded() {
            self.receive(&context);
        }
        egui::CentralPanel::default().show(ui, |ui| self.content(ui));
        // A committed edit in this batch can invalidate a Ready that has
        // just arrived. Always dispatch the edit before draining the stream.
        #[cfg(feature = "forms")]
        self.slots.poll(&context);
        if self.editor.guarded() && !self.editor.composing() { context.request_repaint(); }
        let current = self.screen.view().map(|view| (self.presentation.as_str(), view));
        self.renderer.present(ui, "Neuzot", current, &self.query, self.cursor);
        self.refresh(&context);
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    let (slot, provider) = if first.as_deref() == Some("--popup") {
        (POPUP, args.next())
    } else {
        (WINDOW, first)
    };
    if args.next().is_some() || provider.as_deref().is_some_and(|p| p.starts_with('-'))
        || (slot == POPUP && provider.is_none())
    {
        eprintln!("neuzot-view [PROVIDER] | neuzot-view --popup PROVIDER");
        return ExitCode::from(2);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(if slot == POPUP { [420., 320.] } else { [560., 540.] })
            .with_min_inner_size([300., 240.])
            .with_app_id("org.neuzot.ViewHost"),
        ..Default::default()
    };
    match eframe::run_native("Neuzot", options, Box::new(move |cc| {
        Ok(Box::new(Window::new(&cc.egui_ctx, slot, provider)))
    })) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("neuzot-view: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_user_registration_retires_connection_and_input() {
        let context = egui::Context::default();
        let notes = Manifest {
            bus: "org.example.Notes".into(), name: "notes".into(), title: "Notes".into(),
            slots: vec![WINDOW.into()], priority: 0, private: false, major: 1, minor: 0,
        };
        let mut window = Window::new(&context, WINDOW, Some(notes.bus.clone()));
        window.providers(vec![notes.clone()]);
        assert_eq!(window.selected, Some(0));
        let (host, inbox) = connect(&context, WINDOW);
        window.connection = Some((Session::new(host, notes), inbox));
        window.query = "draft".into();
        window.providers(vec![]);
        assert!(window.connection.is_none());
        assert!(window.selected.is_none());
        assert!(window.query.is_empty());
    }
}
