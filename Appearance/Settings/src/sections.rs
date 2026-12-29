//! Ordered appearance controls. Section IDs are persisted in a collapse mask,
//! so they are identities, not offsets into the list of sections.
use crate::{UiColorField, UiNumField};
use neuzot_config::language::UiLanguage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceControl {
    Step(UiNumField),
    Color(UiColorField),
}

pub struct AppearanceSection {
    pub id: u8,
    after: u8,
    ko: &'static str,
    en: &'static str,
    numbers: &'static [UiNumField],
    colors: &'static [UiColorField],
}

// The dedicated groups (theme, typography and greetings) remain independent.
// Their IDs anchor the runs of ordinary settings between them.
const SECTIONS: &[AppearanceSection] = &[
    AppearanceSection {
        id: 1,
        after: 0,
        ko: "불투명도",
        en: "Opacity",
        numbers: UiNumField::OPACITY_FIELDS,
        colors: &[],
    },
    AppearanceSection {
        id: 3,
        after: 2,
        ko: "드로어와 헤더",
        en: "Drawer and header",
        numbers: UiNumField::DRAWER_FIELDS,
        colors: &[],
    },
    AppearanceSection {
        id: 4,
        after: 2,
        ko: "대화와 입력",
        en: "Chat and input",
        numbers: UiNumField::CHAT_FIELDS,
        colors: &[],
    },
    AppearanceSection {
        id: 6,
        after: 5,
        ko: "사용자 색상",
        en: "Custom colors",
        numbers: &[],
        colors: UiColorField::THEME_FIELDS,
    },
    AppearanceSection {
        id: 7,
        after: 5,
        ko: "키보드 배치",
        en: "Keyboard layout",
        numbers: UiNumField::KEYMAP_FIELDS,
        colors: UiColorField::KEYMAP_FIELDS,
    },
    AppearanceSection {
        id: 8,
        after: 5,
        ko: "시스템 탭 배치",
        en: "System tab layout",
        numbers: UiNumField::SYSTEM_FIELDS,
        colors: &[],
    },
];

impl AppearanceSection {
    pub fn after(anchor: u8) -> impl Iterator<Item = &'static Self> {
        SECTIONS.iter().filter(move |section| section.after == anchor)
    }

    /// Native accessibility and visible disclosure labels use the same source.
    pub fn label(id: u8, lang: UiLanguage) -> Option<&'static str> {
        SECTIONS.iter().find(|section| section.id == id)
            .map(|section| lang.pick(section.ko, section.en))
    }

    /// The same typed fields supply the current value, localized label and
    /// target for AppearanceEdit::Step or AppearanceEdit::Color.
    pub fn controls(&self) -> impl Iterator<Item = AppearanceControl> {
        self.numbers.iter().copied().map(AppearanceControl::Step)
            .chain(self.colors.iter().copied().map(AppearanceControl::Color))
    }
}
