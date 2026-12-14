//! Native Raycast-inspired Liquid Glass Wayland GUI picker for `neuzot-portal`.
//!
//! Powered by the shared `neuzot-ui` (`glass-renderer`) `wgpu` + `glyphon` +
//! `liquid_glass.wgsl` engine. Supports No-FS Objects/Spaces view (`org.neuzot.Store`)
//! by default on `OpenFile`, `Ctrl+F` instant POSIX fallback, `SaveFile`, and `Directory`.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;

use glyphon::Color as TextColor;
use neuzot_ui::UiLanguage;
use neuzot_ui::glass::{
    CapsuleInstance, GlassRenderer, GlassSurfaceTheme, IconItem, TextAlign, TextItem, TextMeasurer,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};

use crate::backend::PickerMode;
use crate::picker::PickerCliArgs;
use crate::store_client::{StoreClient, StoreObjectInfo};

const PICKER_WIDTH: u32 = 780;
const PICKER_HEIGHT: u32 = 520;

#[derive(Debug, Clone, Copy)]
struct ObsidianGlassTheme;

impl GlassSurfaceTheme for ObsidianGlassTheme {
    fn specular_strength(&self) -> f32 {
        0.28
    }

    fn is_light(&self) -> f32 {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiViewMode {
    Objects,
    Files,
}

#[derive(Debug, Clone)]
struct PosixEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuiClickAction {
    SelectSpace(usize),
    ToggleViewMode,
    ActivateRow(usize),
    ConfirmPrimary,
    Cancel,
    FocusSaveInput,
}

#[derive(Debug, Clone)]
struct HitBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: GuiClickAction,
}

impl HitBox {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

pub struct GuiPickerState {
    args: PickerCliArgs,
    view: GuiViewMode,
    store: Option<StoreClient>,
    spaces: Vec<String>,
    space_idx: usize,
    objects: Vec<StoreObjectInfo>,
    cwd: PathBuf,
    entries: Vec<PosixEntry>,
    filtered_entries: Vec<usize>,
    selected: usize,
    scroll: usize,
    query: String,
    save_name: String,
    editing_save_name: bool,
    show_hidden: bool,
    marked: BTreeSet<PathBuf>,
    result: Option<Option<Vec<PathBuf>>>, // None = running, Some(None) = cancelled, Some(Some(paths)) = confirmed
}

impl GuiPickerState {
    fn new(args: PickerCliArgs) -> Self {
        let cwd = if args.start_dir.is_dir() {
            args.start_dir.clone()
        } else {
            PathBuf::from("/home/han")
        };
        let save_name = args.default_name.clone();
        let editing_save_name = args.mode == PickerMode::Save;

        let store = if args.mode == PickerMode::Open {
            StoreClient::connect()
        } else {
            None
        };

        let mut spaces = vec!["All".to_string()];
        let mut initial_objects = Vec::new();
        let mut initial_space_idx = 0usize;

        if let Some(ref client) = store {
            let active_store_space = client
                .get_active_space()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Inbox".to_string());
            for sp in client.list_spaces() {
                if !spaces.iter().any(|s| s.eq_ignore_ascii_case(&sp.name)) {
                    spaces.push(sp.name);
                }
            }
            if let Some(pos) = spaces
                .iter()
                .position(|s| s.eq_ignore_ascii_case(&active_store_space))
            {
                initial_space_idx = pos;
                initial_objects = client.list_objects(&spaces[pos], 60);
            }
            if initial_objects.is_empty() {
                initial_space_idx = 0;
                initial_objects = client.list_objects("", 60);
            }
        }

        let view = if args.mode == PickerMode::Open && !initial_objects.is_empty() {
            GuiViewMode::Objects
        } else {
            GuiViewMode::Files
        };

        let mut st = Self {
            args,
            view,
            store,
            spaces,
            space_idx: initial_space_idx,
            objects: initial_objects,
            cwd,
            entries: Vec::new(),
            filtered_entries: Vec::new(),
            selected: 0,
            scroll: 0,
            query: String::new(),
            save_name,
            editing_save_name,
            show_hidden: false,
            marked: BTreeSet::new(),
            result: None,
        };
        st.reload_entries();
        st
    }

    fn reload_objects(&mut self) {
        let Some(ref client) = self.store else {
            self.objects.clear();
            return;
        };
        let trimmed = self.query.trim();
        let sp = self
            .spaces
            .get(self.space_idx)
            .map(String::as_str)
            .unwrap_or("All");
        if trimmed.is_empty() {
            let filter = if sp == "All" { "" } else { sp };
            self.objects = client.list_objects(filter, 60);
        } else {
            let mut found = client.search(trimmed, 60);
            if sp != "All" {
                found.retain(|o| o.spaces.iter().any(|s| s.eq_ignore_ascii_case(sp)));
            }
            self.objects = found;
        }
        self.selected = 0;
        self.scroll = 0;
    }

    fn reload_entries(&mut self) {
        self.entries.clear();
        if let Some(parent) = self.cwd.parent() {
            self.entries.push(PosixEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
            });
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.cwd) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().into_owned();
                if !self.show_hidden && name.starts_with('.') {
                    continue;
                }
                let path = ent.path();
                let is_dir = path.is_dir();
                if self.args.mode == PickerMode::Directory && !is_dir {
                    continue;
                }
                let item = PosixEntry { name, path, is_dir };
                if is_dir {
                    dirs.push(item);
                } else {
                    files.push(item);
                }
            }
        }
        dirs.sort_by_key(|a| a.name.to_lowercase());
        files.sort_by_key(|a| a.name.to_lowercase());
        self.entries.extend(dirs);
        self.entries.extend(files);
        self.apply_file_filter();
    }

    fn apply_file_filter(&mut self) {
        let q = self.query.trim().to_ascii_lowercase();
        self.filtered_entries = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if q.is_empty() || e.name == ".." {
                    true
                } else {
                    fuzzy_contains(&e.name, &q)
                }
            })
            .map(|(i, _)| i)
            .collect();
        self.selected = 0;
        self.scroll = 0;
    }

    fn item_count(&self) -> usize {
        match self.view {
            GuiViewMode::Objects => self.objects.len(),
            GuiViewMode::Files => self.filtered_entries.len(),
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let count = self.item_count();
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
    }

    fn toggle_view_mode(&mut self) {
        if self.args.mode != PickerMode::Open || (self.store.is_none() && self.objects.is_empty()) {
            return;
        }
        self.view = match self.view {
            GuiViewMode::Objects => GuiViewMode::Files,
            GuiViewMode::Files => GuiViewMode::Objects,
        };
        self.query.clear();
        self.selected = 0;
        self.scroll = 0;
        match self.view {
            GuiViewMode::Objects => {
                if self.store.is_some() {
                    self.reload_objects();
                }
            }
            GuiViewMode::Files => self.apply_file_filter(),
        }
    }

    fn select_space(&mut self, idx: usize) {
        if idx < self.spaces.len() {
            self.space_idx = idx;
            self.view = GuiViewMode::Objects;
            if self.store.is_some() {
                self.reload_objects();
            }
        }
    }

    fn cycle_space(&mut self, delta: isize) {
        if self.spaces.is_empty() {
            return;
        }
        let next =
            (self.space_idx as isize + delta).rem_euclid(self.spaces.len() as isize) as usize;
        self.select_space(next);
    }

    fn toggle_mark_selected(&mut self) {
        if !self.args.multiple {
            return;
        }
        let path_opt = match self.view {
            GuiViewMode::Objects => self
                .objects
                .get(self.selected)
                .map(|o| PathBuf::from(&o.backing_path)),
            GuiViewMode::Files => self
                .filtered_entries
                .get(self.selected)
                .and_then(|&i| self.entries.get(i))
                .filter(|e| !e.is_dir)
                .map(|e| e.path.clone()),
        };
        if let Some(p) = path_opt
            && !self.marked.remove(&p)
        {
            self.marked.insert(p);
        }
    }

    fn confirm_save(&mut self) {
        let name = self.save_name.trim();
        if !name.is_empty() {
            self.result = Some(Some(vec![self.cwd.join(name)]));
        }
    }

    fn confirm_current_dir(&mut self) {
        self.result = Some(Some(vec![self.cwd.clone()]));
    }

    fn activate_selected(&mut self) {
        if self.args.mode == PickerMode::Save && self.editing_save_name {
            self.confirm_save();
            return;
        }
        match self.view {
            GuiViewMode::Objects => {
                if !self.marked.is_empty() {
                    let paths: Vec<PathBuf> = self.marked.iter().cloned().collect();
                    self.result = Some(Some(paths));
                    return;
                }
                if let Some(obj) = self.objects.get(self.selected) {
                    if let Some(ref client) = self.store {
                        client.touch(obj.id);
                    }
                    self.result = Some(Some(vec![PathBuf::from(&obj.backing_path)]));
                }
            }
            GuiViewMode::Files => {
                let Some(entry) = self
                    .filtered_entries
                    .get(self.selected)
                    .and_then(|&i| self.entries.get(i))
                    .cloned()
                else {
                    if self.args.mode == PickerMode::Directory {
                        self.confirm_current_dir();
                    }
                    return;
                };
                if entry.is_dir {
                    self.cwd = entry.path;
                    self.query.clear();
                    self.reload_entries();
                } else if self.args.mode == PickerMode::Save {
                    self.save_name = entry.name;
                    self.editing_save_name = true;
                } else {
                    if !self.marked.is_empty() {
                        let paths: Vec<PathBuf> = self.marked.iter().cloned().collect();
                        self.result = Some(Some(paths));
                    } else {
                        self.result = Some(Some(vec![entry.path]));
                    }
                }
            }
        }
    }

    fn on_text_changed(&mut self) {
        match self.view {
            GuiViewMode::Objects => self.reload_objects(),
            GuiViewMode::Files => self.apply_file_filter(),
        }
    }
}

fn fuzzy_contains(haystack: &str, needle: &str) -> bool {
    let h = haystack.to_ascii_lowercase();
    let n = needle.to_ascii_lowercase();
    if h.contains(&n) {
        return true;
    }
    let mut it = h.chars();
    for ch in n.chars() {
        if !it.any(|c| c == ch) {
            return false;
        }
    }
    true
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars <= 1 {
        return String::new();
    }
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn mime_icon(mime: &str, path: &str) -> &'static str {
    let m = mime.to_ascii_lowercase();
    if m.contains("html") || m.contains("url") {
        "globe"
    } else if path.ends_with(".rs") || path.ends_with(".sh") || path.ends_with(".toml") {
        "terminal"
    } else if m.contains("markdown") || path.ends_with(".md") {
        "sparkles"
    } else {
        "paperclip"
    }
}

fn push_rect(
    out: &mut Vec<CapsuleInstance>,
    rect: [f32; 4],
    radius: f32,
    border_w: f32,
    bg: [f32; 4],
    border: [f32; 4],
    accent: [f32; 4],
) {
    out.push(CapsuleInstance {
        rect,
        params: [radius, border_w, 0.0, 0.0],
        bg_color: bg,
        border_color: border,
        accent_color: accent,
    });
}

fn push_text(
    out: &mut Vec<TextItem>,
    text: impl Into<String>,
    [left, top, width, height]: [f32; 4],
    (font_size, color): (f32, TextColor),
    bold: bool,
    align: TextAlign,
    clip_y: Option<[f32; 2]>,
) {
    out.push(TextItem {
        text: text.into(),
        spans: Vec::new(),
        left,
        top,
        width: width.max(4.0),
        height: height.max(4.0),
        font_size,
        color,
        bold,
        align,
        clip_y,
    });
}

fn draw_keycap(
    capsules: &mut Vec<CapsuleInstance>,
    texts: &mut Vec<TextItem>,
    label: &str,
    [right_x, center_y, s]: [f32; 3],
    text_col: TextColor,
    accent: [f32; 4],
) -> f32 {
    let fs = 10.5 * s;
    let kw = ((label.chars().count() as f32 * 6.8) + 11.0).max(20.0) * s;
    let kh = 20.0 * s;
    let kx = right_x - kw;
    let ky = center_y - kh * 0.5;
    push_rect(
        capsules,
        [kx, ky, kw, kh],
        5.0 * s,
        1.0 * s,
        [1.0, 1.0, 1.0, 0.07],
        [1.0, 1.0, 1.0, 0.12],
        accent,
    );
    push_text(
        texts,
        label,
        [kx, ky + (kh - fs * 1.25) * 0.5, kw, kh],
        (fs, text_col),
        true,
        TextAlign::Center,
        None,
    );
    kx
}

struct PickerScene {
    capsules: Vec<CapsuleInstance>,
    icons: Vec<IconItem>,
    texts: Vec<TextItem>,
    hitboxes: Vec<HitBox>,
}

fn picker_title(args: &PickerCliArgs, lang: UiLanguage) -> String {
    if !args.title.is_empty() {
        return truncate_chars(&args.title, 22);
    }
    match args.mode {
        PickerMode::Open => lang.pick("객체 열기", "Open Object"),
        PickerMode::Save => lang.pick("객체 저장", "Save Object"),
        PickerMode::Directory => lang.pick("폴더 선택", "Select Folder"),
    }
    .to_owned()
}

fn build_picker_scene(
    st: &mut GuiPickerState,
    width: u32,
    height: u32,
    scale: i32,
    hovered_action: Option<GuiClickAction>,
    measurer: &mut dyn TextMeasurer,
) -> PickerScene {
    let s = scale.max(1) as f32;
    let w = (width as f32) * s;
    let h = (height as f32) * s;

    // Calibrated linear-RGBA Raycast obsidian Liquid Glass palette (neuzot-ui SSOT)
    let pal = neuzot_ui::GlassPalette::raycast_dark();
    let bg_main = pal.surface_main;
    let border_outer = pal.border_outer;
    let divider_col = pal.divider;
    let row_sel_bg = pal.row_selected;
    let row_sel_border = [0.0, 0.0, 0.0, 0.0];
    let row_hov_bg = pal.row_hover;
    let pill_bg = pal.pill_bg;
    let footer_bg = pal.footer_bg;
    let accent = [0.83, 0.71, 0.45, 1.0];
    let text_pri = TextColor::rgba(0xEA, 0xE8, 0xE3, 0xFF);
    let text_sec = TextColor::rgba(0x8E, 0x8E, 0x93, 0xFF);
    let text_acc = TextColor::rgba(0xEB, 0xDB, 0xB2, 0xFF);

    let mut capsules = Vec::new();
    let mut icons = Vec::new();
    let mut texts = Vec::new();
    let mut hitboxes = Vec::new();

    // Main outer panel
    push_rect(
        &mut capsules,
        [0.0, 0.0, w, h],
        14.0 * s,
        1.0 * s,
        bg_main,
        border_outer,
        accent,
    );

    let pad_x = 16.0 * s;
    let header_h = 52.0 * s;
    let subbar_h = 44.0 * s;
    let footer_h = 40.0 * s;

    // --- Zone 1: Top Header (Title + Space Pills + Mode Toggle) ---
    push_rect(
        &mut capsules,
        [1.0 * s, header_h - 1.0 * s, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    let lang = UiLanguage::current();
    let title_str = picker_title(&st.args, lang);
    push_text(
        &mut texts,
        &title_str,
        [
            pad_x,
            (header_h - 14.5 * s * 1.25) * 0.5,
            160.0 * s,
            24.0 * s,
        ],
        (14.5 * s, text_pri),
        true,
        TextAlign::Left,
        None,
    );

    // Right: Mode switch pill (No-FS / POSIX) when Open mode has store
    let mut header_right = w - pad_x;
    if st.args.mode == PickerMode::Open && st.store.is_some() {
        let mode_lbl = match st.view {
            GuiViewMode::Objects => "No-FS · ^F",
            GuiViewMode::Files => "POSIX · ^F",
        };
        let mw = 84.0 * s;
        let mh = 26.0 * s;
        let mx = header_right - mw;
        let my = (header_h - mh) * 0.5;
        let active_nofs = st.view == GuiViewMode::Objects;
        push_rect(
            &mut capsules,
            [mx, my, mw, mh],
            7.0 * s,
            1.0 * s,
            if active_nofs {
                [accent[0], accent[1], accent[2], 0.18]
            } else {
                pill_bg
            },
            if active_nofs {
                [accent[0], accent[1], accent[2], 0.38]
            } else {
                divider_col
            },
            accent,
        );
        push_text(
            &mut texts,
            mode_lbl,
            [mx, my + (mh - 11.0 * s * 1.25) * 0.5, mw, mh],
            (11.0 * s, if active_nofs { text_acc } else { text_sec }),
            true,
            TextAlign::Center,
            None,
        );
        hitboxes.push(HitBox {
            x: mx,
            y: my,
            w: mw,
            h: mh,
            action: GuiClickAction::ToggleViewMode,
        });
        header_right = mx - 10.0 * s;
    }

    // Center: Space pills (in Objects mode) or POSIX path breadcrumb (in Files mode)
    let center_x = pad_x + 132.0 * s;
    if st.view == GuiViewMode::Objects {
        let mut sx = center_x;
        let ph = 26.0 * s;
        let py = (header_h - ph) * 0.5;
        for (i, sp) in st.spaces.iter().enumerate() {
            let lbl = if i == 0 {
                lang.pick("전체", "All").to_string()
            } else {
                format!("◆ {}", truncate_chars(sp, 12))
            };
            let pw = ((lbl.chars().count() as f32 * 6.6) + 18.0).clamp(44.0, 128.0) * s;
            if sx + pw > header_right {
                break;
            }
            let active = i == st.space_idx;
            push_rect(
                &mut capsules,
                [sx, py, pw, ph],
                7.0 * s,
                1.0 * s,
                if active {
                    [accent[0], accent[1], accent[2], 0.20]
                } else {
                    pill_bg
                },
                if active {
                    [accent[0], accent[1], accent[2], 0.42]
                } else {
                    divider_col
                },
                accent,
            );
            push_text(
                &mut texts,
                lbl,
                [sx, py + (ph - 11.5 * s * 1.25) * 0.5, pw, ph],
                (11.5 * s, if active { text_acc } else { text_sec }),
                active,
                TextAlign::Center,
                None,
            );
            hitboxes.push(HitBox {
                x: sx,
                y: py,
                w: pw,
                h: ph,
                action: GuiClickAction::SelectSpace(i),
            });
            sx += pw + 6.0 * s;
        }
    } else {
        let cwd_str = truncate_chars(&st.cwd.to_string_lossy(), 54);
        push_text(
            &mut texts,
            cwd_str,
            [
                center_x,
                (header_h - 12.5 * s * 1.25) * 0.5,
                (header_right - center_x).max(80.0 * s),
                20.0 * s,
            ],
            (12.5 * s, text_sec),
            false,
            TextAlign::Left,
            None,
        );
    }

    // --- Zone 2: Sub-bar (Search Input or Save Filename Input) ---
    let sub_y = header_h;
    push_rect(
        &mut capsules,
        [1.0 * s, sub_y + subbar_h - 1.0 * s, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    if st.args.mode == PickerMode::Save {
        let lbl_w = 72.0 * s;
        push_text(
            &mut texts,
            lang.pick("파일 이름", "Filename"),
            [
                pad_x,
                sub_y + (subbar_h - 12.0 * s * 1.25) * 0.5,
                lbl_w,
                20.0 * s,
            ],
            (12.0 * s, text_sec),
            true,
            TextAlign::Left,
            None,
        );
        let save_btn_w = 88.0 * s;
        let save_btn_h = 28.0 * s;
        let save_btn_x = w - pad_x - save_btn_w;
        let save_btn_y = sub_y + (subbar_h - save_btn_h) * 0.5;
        push_rect(
            &mut capsules,
            [save_btn_x, save_btn_y, save_btn_w, save_btn_h],
            7.0 * s,
            0.0,
            accent,
            [0.0; 4],
            accent,
        );
        push_text(
            &mut texts,
            lang.pick("저장 ↵", "Save ↵"),
            [
                save_btn_x,
                save_btn_y + (save_btn_h - 12.0 * s * 1.25) * 0.5,
                save_btn_w,
                save_btn_h,
            ],
            (12.0 * s, TextColor::rgba(0x14, 0x14, 0x16, 0xFF)),
            true,
            TextAlign::Center,
            None,
        );
        hitboxes.push(HitBox {
            x: save_btn_x,
            y: save_btn_y,
            w: save_btn_w,
            h: save_btn_h,
            action: GuiClickAction::ConfirmPrimary,
        });

        let box_x = pad_x + lbl_w;
        let box_w = (save_btn_x - box_x - 10.0 * s).max(120.0 * s);
        let box_h = 30.0 * s;
        let box_y = sub_y + (subbar_h - box_h) * 0.5;
        push_rect(
            &mut capsules,
            [box_x, box_y, box_w, box_h],
            7.0 * s,
            1.0 * s,
            if st.editing_save_name {
                row_sel_bg
            } else {
                pill_bg
            },
            if st.editing_save_name {
                accent
            } else {
                divider_col
            },
            accent,
        );
        let disp = if st.save_name.is_empty() {
            lang.pick("파일 이름 입력…", "Enter file name...")
        } else {
            &st.save_name
        };
        push_text(
            &mut texts,
            disp,
            [
                box_x + 10.0 * s,
                box_y + (box_h - 13.5 * s * 1.25) * 0.5,
                box_w - 20.0 * s,
                box_h,
            ],
            (
                13.5 * s,
                if st.save_name.is_empty() {
                    text_sec
                } else {
                    text_pri
                },
            ),
            false,
            TextAlign::Left,
            None,
        );
        if st.editing_save_name {
            let cx = measurer
                .measure_cursor_offset(
                    &st.save_name,
                    st.save_name.len(),
                    box_w - 20.0 * s,
                    box_h,
                    13.5 * s,
                )
                .0;
            push_rect(
                &mut capsules,
                [
                    box_x + 10.0 * s + cx,
                    box_y + 7.0 * s,
                    1.8 * s,
                    box_h - 14.0 * s,
                ],
                1.0 * s,
                0.0,
                accent,
                [0.0; 4],
                accent,
            );
        }
        hitboxes.push(HitBox {
            x: box_x,
            y: box_y,
            w: box_w,
            h: box_h,
            action: GuiClickAction::FocusSaveInput,
        });
    } else {
        let ic_sz = 14.5 * s;
        icons.push(IconItem::lucide(
            "search",
            text_sec,
            pad_x,
            sub_y + (subbar_h - ic_sz) * 0.5,
            ic_sz,
        ));
        let ix = pad_x + ic_sz + 10.0 * s;
        let iw = (w - pad_x * 2.0 - ic_sz - 10.0 * s).max(120.0 * s);
        let fs = 15.0 * s;
        let iy = sub_y + (subbar_h - fs * 1.28) * 0.5;
        if st.query.is_empty() {
            let ph = match st.view {
                GuiViewMode::Objects => lang.pick("제목, 태그, 공간으로 객체 검색…", "Search objects by title, tag, or space (FTS5)..."),
                GuiViewMode::Files => lang.pick("현재 폴더에서 파일 검색…", "Filter files in current directory..."),
            };
            push_text(
                &mut texts,
                ph,
                [ix, iy, iw, 24.0 * s],
                (fs, text_sec),
                false,
                TextAlign::Left,
                None,
            );
        } else {
            push_text(
                &mut texts,
                &st.query,
                [ix, iy, iw, 24.0 * s],
                (fs, text_pri),
                false,
                TextAlign::Left,
                None,
            );
        }
        let cx = measurer
            .measure_cursor_offset(&st.query, st.query.len(), iw, 24.0 * s, fs)
            .0;
        push_rect(
            &mut capsules,
            [ix + cx, iy + 1.0 * s, 1.8 * s, fs * 1.15],
            1.0 * s,
            0.0,
            accent,
            [0.0; 4],
            accent,
        );
    }

    // --- Zone 3: Scrollable List Body ---
    let body_top = header_h + subbar_h + 6.0 * s;
    let body_bottom = h - footer_h - 4.0 * s;
    let row_h = 39.0 * s;
    let visible_rows = ((body_bottom - body_top) / row_h).floor().max(1.0) as usize;
    let total = st.item_count();
    if st.selected >= total && total > 0 {
        st.selected = total - 1;
    }
    if st.selected < st.scroll {
        st.scroll = st.selected;
    } else if st.selected >= st.scroll + visible_rows {
        st.scroll = st.selected + 1 - visible_rows;
    }

    if total == 0 {
        push_text(
            &mut texts,
            match st.view {
                GuiViewMode::Objects => {
                    lang.pick("이 공간에 일치하는 객체가 없습니다 · Ctrl+F로 폴더 보기", "No matching objects in this Space · Press Ctrl+F for POSIX")
                }
                GuiViewMode::Files => lang.pick("폴더가 비어 있습니다", "Directory is empty"),
            },
            [pad_x, body_top + 60.0 * s, w - pad_x * 2.0, 24.0 * s],
            (13.5 * s, text_sec),
            false,
            TextAlign::Center,
            None,
        );
    } else {
        let clip = Some([body_top, body_bottom]);
        for slot in 0..visible_rows {
            let idx = st.scroll + slot;
            if idx >= total {
                break;
            }
            let y = body_top + (slot as f32) * row_h;
            if y + row_h > body_bottom {
                break;
            }
            let rx = 8.0 * s;
            let rw = w - 16.0 * s;
            let is_sel =
                idx == st.selected && !(st.args.mode == PickerMode::Save && st.editing_save_name);
            let is_hov = hovered_action == Some(GuiClickAction::ActivateRow(idx));

            if is_sel {
                push_rect(
                    &mut capsules,
                    [rx, y + 1.0 * s, rw, row_h - 2.0 * s],
                    8.0 * s,
                    0.0,
                    row_sel_bg,
                    row_sel_border,
                    accent,
                );
            } else if is_hov {
                push_rect(
                    &mut capsules,
                    [rx, y + 1.0 * s, rw, row_h - 2.0 * s],
                    8.0 * s,
                    0.0,
                    row_hov_bg,
                    [0.0; 4],
                    accent,
                );
            }

            let tile_sz = 24.0 * s;
            let tile_x = rx + 12.0 * s;
            let tile_y = y + (row_h - tile_sz) * 0.5;
            let title_x = tile_x + tile_sz + 10.0 * s;
            let right_pad = rx + rw - 10.0 * s;
            let title_fs = 13.5 * s;

            match st.view {
                GuiViewMode::Objects => {
                    let obj = &st.objects[idx];
                    let is_marked = st.marked.contains(&PathBuf::from(&obj.backing_path));
                    push_rect(
                        &mut capsules,
                        [tile_x, tile_y, tile_sz, tile_sz],
                        6.0 * s,
                        0.0,
                        if is_marked {
                            [accent[0], accent[1], accent[2], 0.24]
                        } else {
                            pill_bg
                        },
                        [0.0; 4],
                        accent,
                    );
                    icons.push(IconItem::lucide(
                        if is_marked {
                            "check"
                        } else {
                            mime_icon(&obj.mime_type, &obj.backing_path)
                        },
                        if is_sel || is_marked {
                            text_acc
                        } else {
                            text_sec
                        },
                        tile_x + 4.5 * s,
                        tile_y + 4.5 * s,
                        15.0 * s,
                    ));

                    let mut acc_right = right_pad;
                    if let Some(first_sp) = obj.spaces.first() {
                        let sp_txt = if obj.spaces.len() > 1 {
                            format!("{} +{}", truncate_chars(first_sp, 10), obj.spaces.len() - 1)
                        } else {
                            truncate_chars(first_sp, 12)
                        };
                        let meta_fs = 11.5 * s;
                        let measured_meta = measurer
                            .measure_cursor_offset(&sp_txt, sp_txt.len(), 160.0 * s, row_h, meta_fs)
                            .0
                            .max(24.0 * s);
                        let bw = measured_meta + 6.0 * s;
                        push_text(
                            &mut texts,
                            sp_txt,
                            [
                                acc_right - measured_meta,
                                y + (row_h - meta_fs * 1.25) * 0.5,
                                bw,
                                row_h,
                            ],
                            (meta_fs, text_sec),
                            false,
                            TextAlign::Left,
                            clip,
                        );
                        acc_right -= bw + 8.0 * s;
                    }

                    let avail_w = (acc_right - title_x).max(80.0 * s);
                    let title_str = truncate_chars(&obj.title, 48);
                    let measured_w = measurer
                        .measure_cursor_offset(
                            &title_str,
                            title_str.len(),
                            avail_w,
                            row_h,
                            title_fs,
                        )
                        .0
                        .min(avail_w * 0.72);
                    push_text(
                        &mut texts,
                        &title_str,
                        [title_x, y + (row_h - title_fs * 1.28) * 0.5, avail_w, row_h],
                        (title_fs, text_pri),
                        is_sel,
                        TextAlign::Left,
                        clip,
                    );
                    if !obj.tags.is_empty() && avail_w - measured_w > 40.0 * s {
                        let tag_str = obj
                            .tags
                            .iter()
                            .take(3)
                            .map(|t| format!("#{t}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let tx = title_x + measured_w + 10.0 * s;
                        let tw = (acc_right - tx).max(20.0 * s);
                        push_text(
                            &mut texts,
                            truncate_chars(&tag_str, (tw / (6.6 * s)).floor() as usize),
                            [tx, y + (row_h - 12.0 * s * 1.28) * 0.5, tw, row_h],
                            (12.0 * s, text_sec),
                            false,
                            TextAlign::Left,
                            clip,
                        );
                    }
                }
                GuiViewMode::Files => {
                    let ent = &st.entries[st.filtered_entries[idx]];
                    let is_marked = st.marked.contains(&ent.path);
                    push_rect(
                        &mut capsules,
                        [tile_x, tile_y, tile_sz, tile_sz],
                        6.0 * s,
                        0.0,
                        if ent.is_dir {
                            [accent[0], accent[1], accent[2], 0.16]
                        } else {
                            pill_bg
                        },
                        [0.0; 4],
                        accent,
                    );
                    icons.push(IconItem::lucide(
                        if is_marked {
                            "check"
                        } else if ent.is_dir {
                            "panel-left"
                        } else {
                            mime_icon("", &ent.name)
                        },
                        if ent.is_dir || is_sel || is_marked {
                            text_acc
                        } else {
                            text_sec
                        },
                        tile_x + 4.5 * s,
                        tile_y + 4.5 * s,
                        15.0 * s,
                    ));
                    let label = if ent.is_dir && ent.name != ".." {
                        format!("{}/", ent.name)
                    } else {
                        ent.name.clone()
                    };
                    push_text(
                        &mut texts,
                        truncate_chars(&label, 62),
                        [
                            title_x,
                            y + (row_h - title_fs * 1.28) * 0.5,
                            (right_pad - title_x - 64.0 * s).max(80.0 * s),
                            row_h,
                        ],
                        (title_fs, text_pri),
                        is_sel || ent.is_dir,
                        TextAlign::Left,
                        clip,
                    );
                    push_text(
                        &mut texts,
                        if ent.is_dir { lang.pick("폴더", "Folder") } else { lang.pick("파일", "File") },
                        [
                            right_pad - 54.0 * s,
                            y + (row_h - 11.0 * s * 1.25) * 0.5,
                            54.0 * s,
                            row_h,
                        ],
                        (11.0 * s, text_sec),
                        false,
                        TextAlign::Center,
                        clip,
                    );
                }
            }

            hitboxes.push(HitBox {
                x: rx,
                y,
                w: rw,
                h: row_h,
                action: GuiClickAction::ActivateRow(idx),
            });
        }
    }

    // --- Zone 4: Grounded Footer Bar ---
    let footer_y = h - footer_h;
    push_rect(
        &mut capsules,
        [1.0 * s, footer_y, w - 2.0 * s, footer_h - 1.0 * s],
        0.0,
        0.0,
        footer_bg,
        [0.0; 4],
        accent,
    );
    push_rect(
        &mut capsules,
        [1.0 * s, footer_y, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    let footer_cy = footer_y + footer_h * 0.5;
    let footer_fs = 11.5 * s;
    let left_status = match st.view {
        GuiViewMode::Objects => {
            let sp = st
                .spaces
                .get(st.space_idx)
                .map(String::as_str)
                .unwrap_or("All");
            let sp = if st.space_idx == 0 { lang.pick("전체", "All") } else { sp };
            if st.marked.is_empty() {
                format!("◆ {sp} · {}{}", st.objects.len(), lang.pick("개", " objects"))
            } else {
                format!("◆ {sp} · {}{}", st.marked.len(), lang.pick("개 선택", " selected"))
            }
        }
        GuiViewMode::Files => format!("POSIX · {}{}", st.filtered_entries.len(), lang.pick("개", " items")),
    };
    push_text(
        &mut texts,
        left_status,
        [pad_x, footer_cy - footer_fs * 0.62, w * 0.42, 20.0 * s],
        (footer_fs, text_sec),
        false,
        TextAlign::Left,
        None,
    );

    let mut rx = w - pad_x;
    let esc_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "Esc",
        [rx, footer_cy, s],
        text_sec,
        accent,
    );
    let can_w = 46.0 * s;
    push_text(
        &mut texts,
        lang.pick("취소", "Cancel"),
        [
            esc_kx - can_w - 4.0 * s,
            footer_cy - footer_fs * 0.62,
            can_w,
            20.0 * s,
        ],
        (footer_fs, text_sec),
        false,
        TextAlign::Center,
        None,
    );
    hitboxes.push(HitBox {
        x: esc_kx - can_w - 4.0 * s,
        y: footer_y + 4.0 * s,
        w: rx - (esc_kx - can_w - 4.0 * s),
        h: footer_h - 8.0 * s,
        action: GuiClickAction::Cancel,
    });
    rx = esc_kx - can_w - 14.0 * s;

    if st.view == GuiViewMode::Objects {
        let tab_kx = draw_keycap(
            &mut capsules,
            &mut texts,
            "Tab",
            [rx, footer_cy, s],
            text_sec,
            accent,
        );
        let sp_w = 46.0 * s;
        push_text(
            &mut texts,
            lang.pick("공간", "Space"),
            [
                tab_kx - sp_w - 4.0 * s,
                footer_cy - footer_fs * 0.62,
                sp_w,
                20.0 * s,
            ],
            (footer_fs, text_sec),
            false,
            TextAlign::Center,
            None,
        );
        rx = tab_kx - sp_w - 14.0 * s;
    }

    let pri_lbl = match st.args.mode {
        PickerMode::Open => lang.pick("열기", "Open"),
        PickerMode::Save => lang.pick("저장", "Save"),
        PickerMode::Directory => lang.pick("선택", "Select"),
    };
    let ret_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "↵",
        [rx, footer_cy, s],
        text_pri,
        accent,
    );
    let pri_w = 46.0 * s;
    push_text(
        &mut texts,
        pri_lbl,
        [
            ret_kx - pri_w - 4.0 * s,
            footer_cy - footer_fs * 0.62,
            pri_w,
            20.0 * s,
        ],
        (footer_fs, text_pri),
        true,
        TextAlign::Center,
        None,
    );
    hitboxes.push(HitBox {
        x: ret_kx - pri_w - 4.0 * s,
        y: footer_y + 4.0 * s,
        w: rx - (ret_kx - pri_w - 4.0 * s),
        h: footer_h - 8.0 * s,
        action: GuiClickAction::ConfirmPrimary,
    });

    PickerScene {
        capsules,
        icons,
        texts,
        hitboxes,
    }
}

struct WaylandGuiApp {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,

    conn: Connection,
    layer_surface: Option<LayerSurface>,
    renderer: Option<GlassRenderer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,

    width: u32,
    height: u32,
    scale: i32,
    configured: bool,
    dirty: bool,
    modifiers: Modifiers,
    pointer_pos: (f32, f32),
    hovered_action: Option<GuiClickAction>,
    hitboxes: Vec<HitBox>,

    picker: GuiPickerState,
}

impl WaylandGuiApp {
    fn redraw(&mut self) {
        if !self.configured || !self.dirty {
            return;
        }
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        let scene = build_picker_scene(
            &mut self.picker,
            self.width,
            self.height,
            self.scale,
            self.hovered_action,
            &mut renderer,
        );
        self.hitboxes = scene.hitboxes;
        match renderer.render(
            &ObsidianGlassTheme,
            &scene.capsules,
            &scene.icons,
            &scene.texts,
        ) {
            Ok(true) => self.dirty = false,
            Ok(false) => {}
            Err(e) => {
                eprintln!("[neuzot-portal] gui render error: {e}");
                self.dirty = false;
            }
        }
        self.renderer = Some(renderer);
    }

    fn handle_click_action(&mut self, act: GuiClickAction) {
        match act {
            GuiClickAction::SelectSpace(i) => {
                self.picker.select_space(i);
                self.dirty = true;
            }
            GuiClickAction::ToggleViewMode => {
                self.picker.toggle_view_mode();
                self.dirty = true;
            }
            GuiClickAction::ActivateRow(idx) => {
                self.picker.selected = idx;
                self.picker.editing_save_name = false;
                self.picker.activate_selected();
                self.dirty = true;
            }
            GuiClickAction::ConfirmPrimary => {
                if self.picker.args.mode == PickerMode::Save {
                    self.picker.confirm_save();
                } else if self.picker.args.mode == PickerMode::Directory {
                    self.picker.confirm_current_dir();
                } else {
                    self.picker.activate_selected();
                }
                self.dirty = true;
            }
            GuiClickAction::Cancel => {
                self.picker.result = Some(None);
            }
            GuiClickAction::FocusSaveInput => {
                self.picker.editing_save_name = true;
                self.dirty = true;
            }
        }
    }
}

impl CompositorHandler for WaylandGuiApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(ref layer) = self.layer_surface
            && layer.wl_surface() == surface
        {
            self.scale = new_factor.max(1);
            surface.set_buffer_scale(self.scale);
            if let Some(ref mut r) = self.renderer {
                r.resize(
                    self.width * self.scale as u32,
                    self.height * self.scale as u32,
                );
            }
            self.dirty = true;
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandGuiApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for WaylandGuiApp {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.picker.result = Some(None);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        self.width = if configure.new_size.0 == 0 {
            PICKER_WIDTH
        } else {
            configure.new_size.0
        };
        self.height = if configure.new_size.1 == 0 {
            PICKER_HEIGHT
        } else {
            configure.new_size.1
        };
        let phys_w = self.width * self.scale.max(1) as u32;
        let phys_h = self.height * self.scale.max(1) as u32;

        if let Some(ref mut r) = self.renderer {
            r.resize(phys_w, phys_h);
        } else {
            let display_ptr = self.conn.backend().display_ptr() as *mut c_void;
            let surface_ptr = layer.wl_surface().id().as_ptr() as *mut c_void;
            layer.wl_surface().set_buffer_scale(self.scale.max(1));
            match GlassRenderer::new(display_ptr, surface_ptr, phys_w, phys_h) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    eprintln!("[neuzot-portal] GlassRenderer init failed: {e}");
                    self.picker.result = Some(None);
                    return;
                }
            }
        }
        self.configured = true;
        self.dirty = true;
        self.redraw();
    }
}

impl SeatHandler for WaylandGuiApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(kb) = self.keyboard.take()
        {
            kb.release();
        }
        if capability == Capability::Pointer
            && let Some(pt) = self.pointer.take()
        {
            pt.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for WaylandGuiApp {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        let ctrl = self.modifiers.ctrl;
        let shift = self.modifiers.shift;

        match event.keysym {
            Keysym::Escape => {
                if !self.picker.query.is_empty() {
                    self.picker.query.clear();
                    self.picker.on_text_changed();
                } else {
                    self.picker.result = Some(None);
                }
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.picker.activate_selected();
            }
            Keysym::Up => {
                self.picker.editing_save_name = false;
                self.picker.move_selection(-1);
            }
            Keysym::Down => {
                self.picker.editing_save_name = false;
                self.picker.move_selection(1);
            }
            Keysym::Left if self.picker.view == GuiViewMode::Objects => {
                self.picker.cycle_space(-1);
            }
            Keysym::Right if self.picker.view == GuiViewMode::Objects => {
                self.picker.cycle_space(1);
            }
            Keysym::Tab => {
                if self.picker.args.mode == PickerMode::Save {
                    self.picker.editing_save_name = !self.picker.editing_save_name;
                } else if self.picker.view == GuiViewMode::Objects {
                    self.picker.cycle_space(if shift { -1 } else { 1 });
                }
            }
            Keysym::ISO_Left_Tab => {
                if self.picker.args.mode == PickerMode::Save {
                    self.picker.editing_save_name = !self.picker.editing_save_name;
                } else if self.picker.view == GuiViewMode::Objects {
                    self.picker.cycle_space(-1);
                }
            }
            Keysym::BackSpace => {
                if self.picker.args.mode == PickerMode::Save && self.picker.editing_save_name {
                    self.picker.save_name.pop();
                } else if !self.picker.query.is_empty() {
                    self.picker.query.pop();
                    self.picker.on_text_changed();
                } else if self.picker.view == GuiViewMode::Files
                    && let Some(parent) = self.picker.cwd.parent().map(PathBuf::from)
                {
                    self.picker.cwd = parent;
                    self.picker.reload_entries();
                }
            }
            Keysym::space if self.picker.args.multiple && !self.picker.editing_save_name => {
                self.picker.toggle_mark_selected();
            }
            Keysym::f | Keysym::F if ctrl => {
                self.picker.toggle_view_mode();
            }
            Keysym::h | Keysym::H if ctrl => {
                self.picker.show_hidden = !self.picker.show_hidden;
                self.picker.reload_entries();
            }
            Keysym::n | Keysym::N if ctrl => {
                self.picker.editing_save_name = false;
                self.picker.move_selection(1);
            }
            Keysym::p | Keysym::P if ctrl => {
                self.picker.editing_save_name = false;
                self.picker.move_selection(-1);
            }
            Keysym::s | Keysym::S if ctrl => {
                if self.picker.args.mode == PickerMode::Save {
                    self.picker.confirm_save();
                } else if self.picker.args.mode == PickerMode::Directory {
                    self.picker.confirm_current_dir();
                }
            }
            _ => {
                if !ctrl
                    && let Some(ref txt) = event.utf8
                    && !txt.is_empty()
                    && txt.chars().all(|c| !c.is_control())
                {
                    if self.picker.args.mode == PickerMode::Save && self.picker.editing_save_name {
                        self.picker.save_name.push_str(txt);
                    } else {
                        self.picker.query.push_str(txt);
                        self.picker.on_text_changed();
                    }
                }
            }
        }
        self.dirty = true;
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }

    fn repeat_key(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        keyboard: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.press_key(conn, qh, keyboard, serial, event);
    }
}

impl PointerHandler for WaylandGuiApp {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let s = self.scale.max(1) as f32;
        for ev in events {
            match ev.kind {
                PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                    let px = (ev.position.0 as f32) * s;
                    let py = (ev.position.1 as f32) * s;
                    self.pointer_pos = (px, py);
                    let hov = self
                        .hitboxes
                        .iter()
                        .rev()
                        .find(|hb| hb.contains(px, py))
                        .map(|hb| hb.action);
                    if hov != self.hovered_action {
                        self.hovered_action = hov;
                        self.dirty = true;
                    }
                }
                PointerEventKind::Press { button: 272, .. } => {
                    let (px, py) = self.pointer_pos;
                    if let Some(act) = self
                        .hitboxes
                        .iter()
                        .rev()
                        .find(|hb| hb.contains(px, py))
                        .map(|hb| hb.action)
                    {
                        self.handle_click_action(act);
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let delta = if vertical.discrete != 0 {
                        vertical.discrete.signum() as isize
                    } else if vertical.absolute.abs() > 0.1 {
                        vertical.absolute.signum() as isize
                    } else {
                        0
                    };
                    if delta != 0 {
                        self.picker.move_selection(delta);
                        self.dirty = true;
                    }
                }
                _ => {}
            }
        }
    }
}

delegate_registry!(WaylandGuiApp);
delegate_dispatch2!(WaylandGuiApp);

impl ProvidesRegistryState for WaylandGuiApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

/// Runs the native Liquid Glass Wayland GUI picker and writes selected paths to `args.out_file`.
/// Returns `Ok(true)` if selected, `Ok(false)` if cancelled.
pub fn run_gui_picker(args: PickerCliArgs) -> Result<bool, String> {
    let out_file = args.out_file.clone();
    let conn =
        Connection::connect_to_env().map_err(|e| format!("Wayland connection failed: {e}"))?;
    let (globals, mut event_queue) =
        registry_queue_init(&conn).map_err(|e| format!("Wayland registry init failed: {e}"))?;
    let qh = event_queue.handle();

    let compositor_state =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
    let layer_shell =
        LayerShell::bind(&globals, &qh).map_err(|e| format!("wlr_layer_shell: {e}"))?;

    let surface = compositor_state.create_surface(&qh);
    let layer_surface = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("neuzot-portal-picker"),
        None,
    );
    layer_surface.set_anchor(Anchor::empty());
    layer_surface.set_size(PICKER_WIDTH, PICKER_HEIGHT);
    layer_surface.set_exclusive_zone(-1);
    layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer_surface.commit();

    let mut app = WaylandGuiApp {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        conn,
        layer_surface: Some(layer_surface),
        renderer: None,
        keyboard: None,
        pointer: None,
        width: PICKER_WIDTH,
        height: PICKER_HEIGHT,
        scale: 1,
        configured: false,
        dirty: true,
        modifiers: Modifiers::default(),
        pointer_pos: (0.0, 0.0),
        hovered_action: None,
        hitboxes: Vec::new(),
        picker: GuiPickerState::new(args),
    };

    while app.picker.result.is_none() {
        if app.dirty && app.renderer.as_ref().is_some_and(|r| r.needs_frame_retry()) {
            event_queue.flush().map_err(|e| e.to_string())?;
            if event_queue
                .dispatch_pending(&mut app)
                .map_err(|e| e.to_string())?
                > 0
                || !neuzot_ui::glass::GlassRenderer::input_ready_before_retry(&app.conn)?
            {
                if app.picker.result.is_none() {
                    app.redraw();
                }
                continue;
            }
        }
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|e| format!("Wayland dispatch failed: {e}"))?;
        if app.picker.result.is_none() && app.dirty {
            app.redraw();
        }
    }

    // Ensure GPU surface drops before Wayland surface
    app.renderer = None;
    app.layer_surface = None;
    let _ = app.conn.flush();

    match app.picker.result.take().flatten() {
        Some(paths) if !paths.is_empty() => {
            let content = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\n");
            fs::write(&out_file, format!("{content}\n"))
                .map_err(|e| format!("failed to write out file: {e}"))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_args(mode: PickerMode) -> PickerCliArgs {
        PickerCliArgs {
            mode,
            start_dir: PathBuf::from("/tmp"),
            out_file: PathBuf::from("/tmp/out.txt"),
            multiple: false,
            title: String::new(),
            default_name: "notes.md".to_string(),
        }
    }

    fn mock_state(mode: PickerMode) -> GuiPickerState {
        GuiPickerState {
            args: mock_args(mode),
            view: GuiViewMode::Objects,
            store: None,
            spaces: vec!["All".into(), "Neuzot-Dev".into(), "Docs".into()],
            space_idx: 0,
            objects: vec![StoreObjectInfo {
                id: 1,
                title: "roadmap.md".into(),
                backing_path: "/home/han/roadmap.md".into(),
                mime_type: "text/markdown".into(),
                tags: vec!["md".into()],
                spaces: vec!["Docs".into()],
            }],
            cwd: PathBuf::from("/tmp"),
            entries: vec![PosixEntry {
                name: "alpha.txt".into(),
                path: PathBuf::from("/tmp/alpha.txt"),
                is_dir: false,
            }],
            filtered_entries: vec![0],
            selected: 0,
            scroll: 0,
            query: String::new(),
            save_name: "notes.md".into(),
            editing_save_name: mode == PickerMode::Save,
            show_hidden: false,
            marked: BTreeSet::new(),
            result: None,
        }
    }

    #[test]
    fn fuzzy_match_subsequence_works() {
        assert!(fuzzy_contains("ADR-002-neuzot.md", "adr"));
        assert!(fuzzy_contains("ADR-002-neuzot.md", "02nz"));
        assert!(!fuzzy_contains("alpha.txt", "xyz"));
    }

    #[test]
    fn picker_titles_follow_language_and_keep_caller_titles() {
        for (mode, ko, en) in [
            (PickerMode::Open, "객체 열기", "Open Object"),
            (PickerMode::Save, "객체 저장", "Save Object"),
            (PickerMode::Directory, "폴더 선택", "Select Folder"),
        ] {
            let mut args = mock_args(mode);
            assert_eq!(picker_title(&args, UiLanguage::Ko), ko);
            assert_eq!(picker_title(&args, UiLanguage::En), en);
            args.title = "문서 · Project".into();
            for lang in [UiLanguage::Ko, UiLanguage::En] {
                assert_eq!(picker_title(&args, lang), args.title);
            }
        }
    }

    #[test]
    fn space_cycling_and_view_toggle_work() {
        let mut st = mock_state(PickerMode::Open);
        assert_eq!(st.space_idx, 0);
        st.cycle_space(1);
        assert_eq!(st.space_idx, 1);
        st.cycle_space(-2);
        assert_eq!(st.space_idx, 2);

        st.toggle_view_mode();
        assert_eq!(st.view, GuiViewMode::Files);
        st.toggle_view_mode();
        assert_eq!(st.view, GuiViewMode::Objects);
    }

    #[test]
    fn save_mode_resolves_target_path_in_cwd() {
        let mut st = mock_state(PickerMode::Save);
        st.save_name = "design.md".to_string();
        st.confirm_save();
        assert_eq!(st.result, Some(Some(vec![PathBuf::from("/tmp/design.md")])));
    }
}
