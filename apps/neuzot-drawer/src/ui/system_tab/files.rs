use crate::{
    renderer::{TextAlign, TextItem},
    state::{DomainState, files::Preference},
    ui::{ClickAction, UiFrame, files_tab::header},
};
use neuzot_ui::shell::ShellMetrics;

pub(super) fn draw(
    frame: &mut UiFrame<'_>,
    domain: &DomainState,
    m: ShellMetrics,
    [x, y, w, h]: [f32; 4],
) {
    let lang = domain.theme.ui_config.language;
    let th = frame.theme;
    let s = frame.scale;
    let right = x + w;
    let step = (m.button + 2. * m.gap).min(h / (1 + Preference::ALL.len()) as f32);
    let label = |frame: &mut UiFrame<'_>, value: &str, center: f32, left: f32| {
        let width = left - m.gap - x;
        let units = value
            .chars()
            .map(|c| if c.is_ascii() { 0.61 } else { 1.05 })
            .sum::<f32>();
        let fs = m.label.min(width / units);
        frame.texts.push(TextItem {
            spans: vec![],
            text: value.into(),
            left: x,
            top: center - fs * 0.625,
            width,
            height: fs * 1.3,
            font_size: fs,
            color: th.text_primary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });
    };
    let center = y + step * 0.5;
    let left = header::view_switch(
        frame,
        m,
        [right, center],
        domain.apps.view_mode,
        domain.drawer.anim_apps_view_t,
    );
    label(frame, lang.pick("보기 모드", "View mode"), center, left);

    let button_w = (4.5 * m.caption).clamp(44. * s, 66. * s);
    let button_h = m.button.min(step - m.tight).max(24. * s);
    for (i, preference) in Preference::ALL.into_iter().enumerate() {
        let cy = center + (i + 1) as f32 * step;
        let enabled = preference.enabled(&domain.files);
        frame.surface(
            x,
            cy - step * 0.5,
            w,
            frame.border_w,
            0.,
            0.,
            th.hairline_border,
            [0.; 4],
            0.,
            0.,
        );
        label(frame, preference.label(lang), cy, right - button_w);
        frame.pill_button(
            right - button_w,
            cy - button_h * 0.5,
            button_w,
            button_h,
            if enabled {
                lang.pick("켜짐", "On")
            } else {
                lang.pick("꺼짐", "Off")
            },
            m.caption,
            if enabled {
                th.text_accent
            } else {
                th.text_secondary
            },
            enabled,
            false,
            true,
            ClickAction::SettingsFiles(preference),
        );
    }
}
