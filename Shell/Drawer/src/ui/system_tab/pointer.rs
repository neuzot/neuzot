use crate::{
    renderer::{TextAlign, TextItem},
    state::{
        DomainState,
        pointer::{Action, Editor},
    },
    ui::{ClickAction, UiFrame},
};
use neuzot_proto::PointerSpeed;
use neuzot_ui::shell::ShellMetrics;

pub(crate) fn action_label(action: Action, lang: crate::config::UiLanguage) -> &'static str {
    match action {
        Action::MouseSpeed(false) => lang.pick("마우스 속도 줄이기", "Decrease mouse speed"),
        Action::MouseSpeed(true) => lang.pick("마우스 속도 높이기", "Increase mouse speed"),
        Action::TouchpadSpeed(false) => {
            lang.pick("터치패드 속도 줄이기", "Decrease touchpad speed")
        }
        Action::TouchpadSpeed(true) => lang.pick("터치패드 속도 높이기", "Increase touchpad speed"),
        Action::Tap => lang.pick("탭하여 클릭 전환", "Toggle tap to click"),
        Action::Natural => lang.pick("자연 스크롤 전환", "Toggle natural scrolling"),
        Action::Reset => lang.pick("포인터 기본값 복원", "Restore pointer defaults"),
        Action::Refresh => lang.pick("장치 새로고침", "Refresh devices"),
    }
}

pub(super) fn draw(
    frame: &mut UiFrame<'_>,
    domain: &DomainState,
    metrics: ShellMetrics,
    [x, y, width, height]: [f32; 4],
) {
    use ClickAction::SettingsPointer;
    let lang = domain.theme.ui_config.language;
    let theme = frame.theme;
    let caps = domain.kbd.pointer_caps;
    let settings = domain.theme.comp_settings.pointer;
    let right = x + width;
    let row = (metrics.button + 2.0 * metrics.gap).min(height / 7.0);
    let button_h = metrics
        .button
        .min(row - metrics.tight)
        .max(18.0 * frame.scale)
        .min(row);
    let label = |frame: &mut UiFrame<'_>, value: &str, cy: f32, w: f32, primary: bool| {
        let units = value
            .chars()
            .map(|ch| if ch.is_ascii() { 0.62 } else { 1.05 })
            .sum::<f32>()
            .max(1.0);
        let fs = metrics.label.min(w / units);
        frame.texts.push(TextItem {
            spans: vec![],
            text: value.into(),
            left: x,
            top: cy - fs * 0.625,
            width: w,
            height: fs * 1.3,
            font_size: fs,
            color: if primary {
                theme.text_primary
            } else {
                theme.text_secondary
            },
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });
    };
    let button = |frame: &mut UiFrame<'_>, text: &str, left: f32, w: f32, cy: f32, act| {
        let units = text
            .chars()
            .map(|ch| if ch.is_ascii() { 0.65 } else { 1.0 })
            .sum::<f32>()
            .max(1.0);
        frame.pill_button(
            left,
            cy - button_h * 0.5,
            w,
            button_h,
            text,
            metrics
                .caption
                .min((w - 4.0 * frame.scale).max(1.0) / units),
            theme.text_primary,
            false,
            false,
            true,
            act,
        );
    };
    // Launchers are independent of the compositor's device probe.
    let editor_w = (width - metrics.gap) * 0.5;
    for (editor, left) in [(Editor::MouseButtons, x), (Editor::PingDial, right - editor_w)] {
        button(
            frame,
            editor.label(lang),
            left,
            editor_w,
            y + row * 0.5,
            ClickAction::OpenPointerEditor(editor),
        );
    }
    let y = y + row;
    let refresh_w = (metrics.caption * 8.4).min(width * 0.47);
    let header_y = y + row * 0.5;
    label(
        frame,
        lang.pick("장치 설정", "Devices"),
        header_y,
        width - refresh_w - metrics.gap,
        true,
    );
    if domain.kbd.pointer_refreshing {
        label(
            frame,
            lang.pick("확인 중…", "Checking…"),
            y + row * 1.45,
            width,
            false,
        );
        return;
    }
    button(
        frame,
        action_label(Action::Refresh, lang),
        right - refresh_w,
        refresh_w,
        header_y,
        SettingsPointer(Action::Refresh),
    );

    if !caps.native {
        label(
            frame,
            lang.pick(
                "이 세션에서는 장치 설정을 지원하지 않습니다",
                "Device control is unavailable in this session",
            ),
            y + row * 1.45,
            width,
            false,
        );
        return;
    }

    let speed = |frame: &mut UiFrame<'_>,
                 name: &str,
                 value: Option<PointerSpeed>,
                 cy: f32,
                 minus: Action,
                 plus: Action| {
        if !minus.available(caps) {
            label(frame, name, cy, width * 0.55, false);
            let fs = metrics.caption.min(width / 15.0);
            frame.texts.push(TextItem {
                spans: vec![],
                text: lang.pick("사용 불가", "Unavailable").into(),
                left: x + width * 0.57,
                top: cy - fs * 0.625,
                width: width * 0.43,
                height: fs * 1.3,
                font_size: fs,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            });
            return;
        }
        let button_w = (metrics.caption * 2.3).min(width * 0.12);
        let value_w = (metrics.caption * 4.9).min(width * 0.22);
        let left = right - 2.0 * button_w - value_w - 2.0 * metrics.tight;
        label(frame, name, cy, left - x - metrics.gap, true);
        button(frame, "−", left, button_w, cy, SettingsPointer(minus));
        let text = value.map_or_else(
            || lang.pick("기본", "Default").to_string(),
            |speed| format!("{:+}", i8::from(speed)),
        );
        let fs = metrics.caption.min(value_w / 3.7);
        frame.texts.push(TextItem {
            spans: vec![],
            text,
            left: left + button_w + metrics.tight,
            top: cy - fs * 0.625,
            width: value_w,
            height: fs * 1.3,
            font_size: fs,
            color: theme.text_accent,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
        button(frame, "+", right - button_w, button_w, cy, SettingsPointer(plus));
    };

    speed(
        frame,
        lang.pick("마우스 속도", "Mouse speed"),
        settings.mouse_speed,
        y + row * 1.5,
        Action::MouseSpeed(false),
        Action::MouseSpeed(true),
    );
    speed(
        frame,
        lang.pick("터치패드 속도", "Touchpad speed"),
        settings.touchpad_speed,
        y + row * 2.5,
        Action::TouchpadSpeed(false),
        Action::TouchpadSpeed(true),
    );
    for (index, (text, value, act)) in [
        (
            lang.pick("탭하여 클릭", "Tap to click"),
            settings.touchpad_tap,
            Action::Tap,
        ),
        (
            lang.pick("자연 스크롤", "Natural scrolling"),
            settings.touchpad_natural_scroll,
            Action::Natural,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let cy = y + row * (index as f32 + 3.5);
        let w = (metrics.caption * 6.8).min(width * 0.39);
        label(
            frame,
            text,
            cy,
            width - w - metrics.gap,
            act.available(caps),
        );
        if act.available(caps) {
            let value = match value {
                None => lang.pick("기본값", "Default"),
                Some(true) => lang.pick("켜짐", "On"),
                Some(false) => lang.pick("꺼짐", "Off"),
            };
            button(frame, value, right - w, w, cy, SettingsPointer(act));
        } else {
            let fs = metrics.caption.min(w / 6.2);
            frame.texts.push(TextItem {
                spans: vec![],
                text: lang.pick("사용 불가", "Unavailable").into(),
                left: right - w,
                top: cy - fs * 0.625,
                width: w,
                height: fs * 1.3,
                font_size: fs,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            });
        }
    }
    let foot_y = y + row * 5.5;
    label(
        frame,
        lang.pick("물리 햅틱 조절 미지원", "No physical haptic control"),
        foot_y,
        width * 0.52 - metrics.tight,
        false,
    );
    if settings != neuzot_proto::PointerSettings::default() {
        button(
            frame,
            lang.pick("기본값 복원", "Restore defaults"),
            right - width * 0.45,
            width * 0.45,
            foot_y,
            SettingsPointer(Action::Reset),
        );
    }
}
