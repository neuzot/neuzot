mod names;
mod tooltip;

use crate::config::UiLanguage;
use crate::state::{DomainState, TabId, memo::MemoView};
use crate::ui::{
    ClickAction, HitBox, TextMeasurer,
    layout::{Area, DrawerScene},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Name {
    section: &'static str,
    label: &'static str,
    symbol: &'static str,
}

impl Name {
    fn new(section: &'static str, label: &'static str, symbol: &'static str) -> Self {
        Self {
            section,
            label,
            symbol,
        }
    }

    fn path(self) -> String {
        format!("{} › {}", self.section, self.label)
    }

    fn reference(self) -> String {
        format!("Neuzot Drawer › {} [{}]", self.path(), self.symbol)
    }
}

fn area_name(lang: UiLanguage, area: &Area) -> Name {
    let sidebar = lang.pick("사이드바", "Sidebar");
    let terminal = TabId::Term.label(lang);
    match area {
        Area::Clock => Name::new(
            sidebar,
            lang.pick("시계와 날짜", "Clock and date"),
            "SidebarClock",
        ),
        Area::WorkspaceMinimap => Name::new(
            sidebar,
            lang.pick("작업공간 미니맵", "Workspace minimap"),
            "WorkspaceMinimap",
        ),
        Area::WindowDetail => Name::new(
            sidebar,
            lang.pick("창 정보", "Window details"),
            "WindowDetail",
        ),
        Area::GitSummary => Name::new(
            sidebar,
            lang.pick("Git 요약", "Git summary"),
            "GitSummary",
        ),
        Area::GitStatusRow => Name::new(
            lang.pick("에이전트 대시보드", "Agent dashboard"),
            lang.pick("Git 저장소 상태", "Git repository status"),
            "GitStatusRow",
        ),
        Area::Terminal => Name::new(
            terminal,
            lang.pick("터미널 화면", "Terminal screen"),
            "TermViewport",
        ),
        Area::TerminalSearch => Name::new(
            terminal,
            lang.pick("터미널 검색", "Find in terminal"),
            "TermSearch",
        ),
        Area::TranslationResult => Name::new(
            TabId::Translate.label(lang),
            lang.pick("번역 결과", "Translation result"),
            "TranslateResult",
        ),
    }
}

fn input_name(d: &DomainState, lang: UiLanguage) -> Name {
    let tab = d.drawer.active_tab;
    let (label, symbol) = match tab {
        TabId::Ai => (lang.pick("메시지 입력창", "Message input"), "AiInput"),
        TabId::Translate => (lang.pick("원문 입력창", "Source text"), "TranslateInput"),
        TabId::Files if d.apps_active() => (lang.pick("앱 검색", "Search apps"), "AppSearch"),
        TabId::Files => (d.files.input_label(lang), "FilesInput"),
        TabId::Memo if d.memo.view == MemoView::Editor => {
            (lang.pick("메모 편집기", "Memo editor"), "MemoEditor")
        }
        TabId::Memo => (lang.pick("메모 검색", "Search memos"), "MemoSearch"),
        TabId::System => (lang.pick("단축키 검색", "Find shortcuts"), "ShortcutSearch"),
        TabId::Term => (lang.pick("터미널 검색", "Find in terminal"), "TermSearch"),
    };
    Name::new(tab.label(lang), label, symbol)
}

pub(crate) struct InspectFrame {
    lang: UiLanguage,
    size: [u32; 2],
    masked: bool,
    areas: Vec<([f32; 4], Name)>,
}

impl InspectFrame {
    fn new(d: &DomainState, scene: &DrawerScene) -> Self {
        let lang = d.theme.ui_config.language;
        let drawer = &d.drawer;
        let mut frame = Self {
            lang,
            size: [drawer.width, drawer.height],
            masked: drawer.menu_open || drawer.info_modal_open,
            areas: Vec::new(),
        };
        if frame.masked {
            return frame;
        }
        let s = drawer.scale.max(1) as f32;
        let areas = &mut frame.areas;
        if drawer.sidebar_open {
            areas.push((
                [0., 0., drawer.sidebar_width() as f32, drawer.height as f32],
                Name::new(
                    lang.pick("드로어", "Drawer"),
                    lang.pick("사이드바", "Sidebar"),
                    "Sidebar",
                ),
            ));
        }
        for (part, rect) in &scene.areas_px {
            areas.push((rect.map(|v| v / s), area_name(lang, part)));
        }
        if drawer.compact {
            return frame;
        }
        if d.files_active() && d.files.preview.enabled {
            areas.push((
                d.files.preview.bounds,
                Name::new(
                    TabId::Files.label(lang),
                    lang.pick("파일 미리보기", "File preview"),
                    "FilePreview",
                ),
            ));
        }
        if let (Some(panel), Some(rect)) = (d.translation_panel(), d.translate.panel_rect) {
            let label = match panel {
                ClickAction::TranslateToggleGlossary => lang.pick("용어집", "Glossary"),
                ClickAction::TranslateToggleSettings => {
                    lang.pick("번역 설정", "Translation settings")
                }
                _ => lang.pick("번역 기록", "Translation history"),
            };
            areas.push((
                rect,
                Name::new(TabId::Translate.label(lang), label, "TranslationPanel"),
            ));
        }
        for b in &drawer.output_text_boxes {
            let top = b.top.max(b.clip_top);
            let bottom = b.bottom.min(b.clip_bottom);
            if bottom > top {
                areas.push((
                    [
                        b.left / s - 4.,
                        top / s,
                        b.width / s + 8.,
                        (bottom - top) / s,
                    ],
                    Name::new(
                        drawer.active_tab.label(lang),
                        lang.pick("출력 본문", "Output text"),
                        "OutputTextBox",
                    ),
                ));
            }
        }
        if let Some((x, y, w, h, _)) = drawer.active_input_box {
            areas.push((
                [x / s - 6., y / s - 6., w / s + 12., h / s + 12.],
                input_name(d, lang),
            ));
        }
        frame
    }

    fn at(&self, hits: &[HitBox], [x, y]: [f32; 2]) -> Option<Name> {
        if !(0.0..self.size[0] as f32).contains(&x) || !(0.0..self.size[1] as f32).contains(&y) {
            return None;
        }
        let area = || self.areas.iter().rev().find_map(|&([l, t, w, h], name)| {
            (w > 0. && h > 0. && (l..=l + w).contains(&x) && (t..=t + h).contains(&y))
                .then_some(name)
        });
        if let Some(hit) = hits.iter().rev().find(|hit| hit.contains(x, y)) {
            // The narrow rail uses one OpenDashboard target for all three lines.
            if hit.action == ClickAction::OpenDashboard
                && let Some(name) = area()
                && name == area_name(self.lang, &Area::GitSummary)
            {
                return Some(name);
            }
            if hit.action == ClickAction::ToggleSidebar && self.masked {
                return Some(Name::new(
                    self.lang.pick("사이드바 › 메뉴", "Sidebar › Menu"),
                    self.lang.pick("사이드바 접기", "Hide sidebar"),
                    "ToggleSidebar",
                ));
            }
            return names::action_name(self.lang, hit.action);
        }
        area()
    }
}

#[derive(Default)]
pub(crate) struct ComponentInspector {
    pointer: Option<[f32; 2]>,
    presented: Option<InspectFrame>,
    captured: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Press {
    Pass,
    Consume,
    Copy(String),
}

impl ComponentInspector {
    pub(crate) fn set_pointer(&mut self, pointer: Option<[f32; 2]>) {
        self.pointer = pointer;
    }

    pub(crate) fn active(d: &DomainState, alt_only: bool) -> bool {
        (alt_only || d.drawer.inspect_once)
            && d.drawer.drawer_focused
            && !d.locus.is_open
            && !d.pointer_busy()
    }

    pub(crate) fn draw(
        &self,
        scene: &mut DrawerScene,
        domain: &DomainState,
        alt_only: bool,
        measurer: &mut dyn TextMeasurer,
    ) -> InspectFrame {
        let frame = InspectFrame::new(domain, scene);
        if Self::active(domain, alt_only)
            && let Some(point) = self.pointer
        {
            let name = frame.at(&scene.hitboxes, point);
            if name.is_some() || domain.drawer.inspect_once {
                tooltip::draw(scene, domain, point, name, measurer);
            }
        }
        frame
    }

    pub(crate) fn present(&mut self, frame: InspectFrame) {
        self.presented = Some(frame);
    }

    pub(crate) fn press(&mut self, d: &mut DomainState, alt_only: bool, point: [f32; 2]) -> Press {
        self.captured = Self::active(d, alt_only);
        if !self.captured {
            return Press::Pass;
        }
        let drawer = &mut d.drawer;
        let name = self
            .presented
            .as_ref()
            .filter(|f| {
                f.size == [drawer.width, drawer.height]
                    && f.masked == (drawer.menu_open || drawer.info_modal_open)
            })
            .and_then(|f| f.at(&drawer.hitboxes, point));
        if let Some(name) = name {
            drawer.inspect_once = false;
            drawer.dirty = true;
            Press::Copy(name.reference())
        } else {
            Press::Consume
        }
    }

    pub(crate) fn release(&mut self) -> bool {
        std::mem::take(&mut self.captured)
    }
}
