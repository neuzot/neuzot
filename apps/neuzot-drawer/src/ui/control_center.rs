//! Control Center inside the System tab, in physical drawer coordinates.
use crate::config::UiLanguage;
use crate::renderer::{TextAlign, TextItem};
use crate::state::control_state::{ControlSection, ControlState};
use crate::ui::{ButtonFlags, ButtonStyle, ClickAction as Action, UiFrame, popover::fit_label};
use neuzot_ui::shell::ShellMetrics;

fn audio_label(volume: Option<f32>, muted: bool, lang: UiLanguage) -> String {
    let Some(level) = volume else {
        return lang.pick("음량 확인 불가", "Volume unavailable").into();
    };
    let percent = (level * 100.).round() as u8;
    if muted {
        format!("{percent}% · {}", lang.pick("음소거", "Muted"))
    } else {
        format!("{percent}%")
    }
}

fn brightness_label(brightness: Option<u8>, lang: UiLanguage) -> String {
    match brightness {
        Some(percent) => format!("{} {percent}%", lang.pick("밝기", "Brightness")),
        None => lang.pick("밝기 확인 불가", "Brightness unavailable").into(),
    }
}

struct Panel<'a, 'b> {
    frame: &'a mut UiFrame<'b>,
    x: f32,
    y: f32,
    w: f32,
    bottom: f32,
    m: ShellMetrics,
}

impl Panel<'_, '_> {
    fn line(&mut self, label: &str, bold: bool) {
        let fs = if bold { self.m.label } else { self.m.caption };
        let h = fs * 1.5;
        if self.y + h <= self.bottom {
            self.frame.texts.push(TextItem {
                spans: Vec::new(),
                text: fit_label(label, self.w, fs),
                left: self.x,
                top: self.y,
                width: self.w,
                height: h,
                font_size: fs,
                color: if bold {
                    self.frame.theme.text_primary
                } else {
                    self.frame.theme.text_secondary
                },
                bold,
                align: TextAlign::Left,
                clip_y: None,
            });
        }
        self.y += h + self.m.tight;
    }

    fn buttons(&mut self, items: &[(&str, Action, bool)]) {
        let gap = self.m.tight;
        let w = (self.w + gap) / items.len() as f32 - gap;
        let h = self.m.button;
        if self.y + h <= self.bottom {
            for (i, &(label, action, active)) in items.iter().enumerate() {
                let fs = self.m.caption;
                let text = fit_label(label, w - gap, fs);
                self.frame.button_styled(
                    if active {
                        ButtonStyle::Primary
                    } else {
                        ButtonStyle::Secondary
                    },
                    [
                        self.x + i as f32 * (w + gap),
                        self.y,
                        w,
                        h,
                        self.frame.radius_sm,
                    ],
                    &text,
                    (fs, self.frame.theme.text_primary),
                    ButtonFlags {
                        active,
                        bold: active,
                        force_hover: false,
                    },
                    action,
                );
            }
        }
        self.y += h + gap;
    }
}

pub(crate) fn draw(
    frame: &mut UiFrame<'_>,
    control: &mut ControlState,
    m: ShellMetrics,
    [x, y, w, h]: [f32; 4],
    lang: UiLanguage,
) {
    use ControlSection::*;
    control.clamp_selection();
    let mut p = Panel {
        frame,
        x,
        y,
        w,
        bottom: y + h,
        m,
    };
    let sections = ControlSection::ALL.map(|s| {
        (
            match s {
                Bluetooth if w < m.caption * 16. => lang.pick("블루투스", "BT"),
                Display if w < m.caption * 14. => lang.pick("화면", "Screen"),
                _ => s.label(lang),
            },
            Action::ControlSelectSection(s as usize),
            s == control.section,
        )
    });
    let cols = if w >= m.caption * 42. {
        5
    } else if w >= m.caption * 25. {
        3
    } else {
        2
    };
    for row in sections.chunks(cols) {
        p.buttons(row);
    }
    p.y += m.tight;
    let snap = &control.snapshot;
    let selected = control.selected;
    let toggle = |on: bool| {
        if on {
            lang.pick("켬", "On")
        } else {
            lang.pick("끔", "Off")
        }
    };
    if let Some(message) = control.active_flash() {
        p.line(message, false);
    }
    let button_h = m.button + m.tight;
    let notification_h = (m.label + m.caption) * 1.5 + m.tight * 3.;
    let empty = match control.section {
        Audio => {
            if let Some(node) = control
                .selected_audio_node()
                .or_else(|| control.default_sink())
            {
                p.line(&node.name, true);
                let mute = if node.volume.is_none() {
                    lang.pick("음소거 전환", "Toggle mute")
                } else if node.muted {
                    lang.pick("음소거 해제", "Unmute")
                } else {
                    lang.pick("음소거", "Mute")
                };
                p.line(&audio_label(node.volume, node.muted, lang), false);
                p.buttons(&[
                    ("−", Action::ControlAudioVol(node.id, -5), false),
                    (mute, Action::ControlAudioMute(node.id), node.volume.is_some() && node.muted),
                    ("+", Action::ControlAudioVol(node.id, 5), false),
                ]);
            }
            lang.pick("오디오 장치 없음", "No audio devices")
        }
        Network => {
            if let Some(on) = snap.wifi_enabled {
                p.buttons(&[(
                    &format!("Wi-Fi · {}", toggle(on)),
                    Action::ControlToggleWifi,
                    on,
                )]);
            }
            lang.pick("네트워크 장치 없음", "No network devices")
        }
        Bluetooth => {
            let bt = &snap.bluetooth;
            if bt.adapter_present {
                p.buttons(&[(
                    &format!("Bluetooth · {}", toggle(bt.powered)),
                    Action::ControlToggleBtPower,
                    bt.powered,
                )]);
                lang.pick("등록된 기기 없음", "No paired devices")
            } else {
                lang.pick("블루투스 어댑터 없음", "No Bluetooth adapter")
            }
        }
        Display => {
            if let Some(out) = snap.displays.first() {
                p.line(&format!("{}  {}", out.name, out.model), true);
            }
            p.line(&brightness_label(control.devices.brightness, lang), false);
            if control.devices.brightness.is_some() {
                p.buttons(&[
                    ("−", Action::ControlBrightnessDown, false),
                    ("+", Action::ControlBrightnessUp, false),
                ]);
            }
            lang.pick("표시 모드 없음", "No display modes")
        }
        Notifications => {
            // On short outputs keep the alert actions and one complete row
            // reachable before spending space on playback details.
            let minimum = if snap.notifications.is_empty() { m.caption * 1.5 } else { notification_h };
            let media_room = p.bottom - p.y - button_h - minimum;
            if let Some(media) = &snap.media
                && media_room >= button_h
            {
                if media_room >= button_h + m.label * 1.5 + m.tight {
                    p.line(&format!("{} · {}", media.title, media.artist), true);
                }
                let play = if media.status.eq_ignore_ascii_case("playing") {
                    lang.pick("일시 정지", "Pause")
                } else {
                    lang.pick("재생", "Play")
                };
                p.buttons(&[
                    (lang.pick("이전", "Prev"), Action::ControlMediaPrev, false),
                    (play, Action::ControlMediaPlayPause, false),
                    (lang.pick("다음", "Next"), Action::ControlMediaNext, false),
                ]);
            }
            p.buttons(&[
                (
                    lang.pick("방해 금지", "Do not disturb"),
                    Action::ControlToggleDnd,
                    snap.dnd_enabled,
                ),
                (
                    lang.pick("모두 지우기", "Clear all"),
                    Action::ControlClearNotifications,
                    false,
                ),
            ]);
            lang.pick("알림 없음", "No notifications")
        }
    };
    let count = control.item_count();
    let full_notification = control.section == Notifications && p.y + notification_h <= p.bottom;
    let row_h = if full_notification { notification_h } else { button_h };
    let capacity = ((p.bottom - p.y - m.button - m.gap) / row_h)
        .floor()
        .max(1.) as usize;
    let start = (selected / capacity) * capacity;
    if count == 0 {
        p.line(
            if control.loading && (control.section != Audio || control.needs_device_probe()) {
                lang.pick("불러오는 중…", "Loading…")
            } else {
                empty
            },
            false,
        );
    }
    for i in start..count.min(start + capacity) {
        let label = match control.section {
            Audio | Bluetooth | Display => {
                let Some(label) = control.item_label(i, lang) else {
                    continue;
                };
                label
            }
            Network => {
                let dev = &snap.net_devices[i];
                p.line(
                    &format!("{} · {}  {}", dev.device, dev.state, dev.connection),
                    i == selected,
                );
                continue;
            }
            Notifications => {
                let note = &snap.notifications[i];
                let action = Action::ControlNotification(control.notification_key(i));
                let title = match (note.sender(), note.summary.trim()) {
                    ("", title) => title.to_owned(),
                    (name, "") => name.to_owned(),
                    (name, title) => format!("{name} · {title}"),
                };
                if !full_notification {
                    p.buttons(&[(&title, action, selected == i)]);
                    continue;
                }
                let rect = [p.x, p.y, p.w, row_h - m.tight];
                p.frame.menu_highlight(rect, action, i == selected, false, 1.);
                p.frame.hitbox_px(p.x, p.y, p.w, rect[3], action);
                p.x += m.gap;
                p.w -= 2. * m.gap;
                p.y += m.tight * 0.5;
                p.line(&title, true);
                p.line(&note.body, false);
                p.y += m.tight * 0.5;
                p.x -= m.gap;
                p.w += 2. * m.gap;
                continue;
            }
        };
        p.buttons(&[(&label, Action::ControlActivateItem(i), i == selected)]);
    }
    if count > capacity {
        p.line(
            &format!("{}–{} / {}", start + 1, count.min(start + capacity), count),
            false,
        );
    }
    p.y += m.tight;
    p.buttons(&[(
        lang.pick("새로고침", "Refresh"),
        Action::ControlRefresh,
        false,
    )]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_and_unavailable_levels_have_distinct_labels() {
        assert_eq!(audio_label(Some(0.), false, UiLanguage::Ko), "0%");
        assert_eq!(audio_label(Some(0.), true, UiLanguage::En), "0% · Muted");
        assert_eq!(audio_label(Some(1.25), true, UiLanguage::Ko), "125% · 음소거");
        assert_eq!(audio_label(None, false, UiLanguage::Ko), "음량 확인 불가");
        assert_eq!(audio_label(None, true, UiLanguage::En), "Volume unavailable");
        assert_eq!(brightness_label(Some(0), UiLanguage::Ko), "밝기 0%");
        assert_eq!(brightness_label(Some(100), UiLanguage::En), "Brightness 100%");
        assert_eq!(brightness_label(None, UiLanguage::Ko), "밝기 확인 불가");
        assert_eq!(brightness_label(None, UiLanguage::En), "Brightness unavailable");
    }
}
