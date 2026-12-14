use crate::renderer::{TextAlign, TextItem};
use crate::state::{
    kbd_state::KbdState,
    keyhub::{Action, Hub},
};
use crate::ui::{ButtonFlags, ButtonStyle, ClickAction, UiFrame, popover::fit_label};
use neuzot_ui::shell::ShellMetrics;

fn line(f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], fs: f32, label: &str, bold: bool) {
    f.texts.push(TextItem {
        spans: Vec::new(),
        text: fit_label(label, w, fs),
        left: x,
        top: y + (h - fs * 1.25) * 0.5,
        width: w,
        height: h,
        font_size: fs,
        color: if bold {
            f.theme.text_primary
        } else {
            f.theme.text_secondary
        },
        bold,
        align: TextAlign::Left,
        clip_y: None,
    });
}

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    hub: &Hub,
    kbd: &mut KbdState,
    m: ShellMetrics,
    [x, y, w, h]: [f32; 4],
    lang: crate::config::UiLanguage,
) {
    let th = f.theme;
    let gap = m.tight;
    let bh = m.button;
    let fs = m.caption;
    let snapshot = &hub.snapshot;
    let refresh = Action::Refresh;
    let rw = fs * 5.5;
    line(
        f,
        [x, y, w - rw, bh],
        m.body,
        lang.pick("느좃키허브", "Neuzot KeyHub"),
        true,
    );
    f.button_styled(
        ButtonStyle::Ghost,
        [x + w - rw, y, rw, bh, f.radius_sm],
        refresh.label(lang),
        (fs, th.text_secondary),
        ButtonFlags {
            active: false,
            bold: false,
            force_hover: false,
        },
        ClickAction::KeyHub(refresh),
    );
    let status = match hub.pending {
        Some(Action::Refresh) => lang.pick("설치 상태 확인 중…", "Checking installation…"),
        Some(Action::Login(_)) => lang.pick("로그인 창 여는 중…", "Opening login window…"),
        Some(_) => lang.pick("기본값 변경 중…", "Updating defaults…"),
        None => match hub.notice.as_ref() {
            Some(Ok(Action::Login(_))) => {
                lang.pick("로그인 창을 열었습니다", "Login window opened")
            }
            Some(Ok(Action::Chat(_))) => {
                lang.pick("채팅 기본값을 변경했습니다", "Chat default updated")
            }
            Some(Ok(Action::Translation(_))) => lang.pick(
                "심층 번역 기본값을 변경했습니다",
                "Translation default updated",
            ),
            Some(Err(err)) => lang.pick(
                err,
                if snapshot.online {
                    "Request failed. Try again."
                } else {
                    "KeyHub is offline. Try again."
                },
            ),
            _ if !snapshot.online => {
                lang.pick("오프라인 · 저장된 설정", "Offline · Saved settings")
            }
            _ => lang.pick(
                "채팅과 심층 번역에 쓸 도구를 선택하세요",
                "Select defaults for each task",
            ),
        },
    };
    let top = y + bh + fs * 1.6 + gap;
    line(f, [x, y + bh, w, fs * 1.6], fs.min(w / 21.), status, false);
    let stacked = w < fs * 40.;
    let btn_w = if stacked {
        (w - gap * 2.) / 3.
    } else {
        fs * 7.5
    };
    let extra = if lang == crate::config::UiLanguage::En {
        btn_w * 0.14
    } else {
        0.
    };
    let row = if stacked {
        bh * 2. + gap * 2.
    } else {
        bh + gap * 4.
    };
    let bottom = y + h;
    kbd.term_max_scroll = (row * snapshot.providers.len() as f32 - (bottom - top)).max(0.);
    kbd.term_scroll = kbd.term_scroll.clamp(0., kbd.term_max_scroll);
    for (i, p) in snapshot.providers.iter().enumerate() {
        let ry = top + row * i as f32 - kbd.term_scroll;
        let by = ry + if stacked { bh + gap } else { gap * 2. };
        let name_w = if stacked { w } else { w - 3. * (btn_w + gap) };
        if ry >= top && ry + bh <= bottom {
            f.surface(
                x,
                ry,
                w,
                f.scale,
                0.,
                0.,
                th.hairline_border,
                [0.; 4],
                0.,
                0.,
            );
            let ty = if stacked { ry + gap * 0.5 } else { by };
            let sw = match (lang, p.installed) {
                (crate::config::UiLanguage::En, true) => fs * 7.5,
                (crate::config::UiLanguage::En, false) => fs * 10.,
                _ => fs * 4.5,
            };
            line(f, [x, ty, name_w - sw, bh], m.label, &p.name, true);
            line(
                f,
                [x + name_w - sw, ty, sw, bh],
                fs,
                if p.installed {
                    lang.pick("설치됨", "Installed")
                } else {
                    lang.pick("미설치", "Not installed")
                },
                false,
            );
        }
        if by < top || by + bh > bottom {
            continue;
        }
        for (j, (action, selected)) in [
            (Action::Chat(i), p.id == snapshot.chat),
            (Action::Translation(i), p.id == snapshot.translation),
            (Action::Login(i), false),
        ]
        .into_iter()
        .enumerate()
        {
            // Keep the outer edges fixed as the English middle label grows.
            let side = btn_w - extra;
            let right = x + w;
            let left = right - 3. * btn_w - 2. * gap;
            let (bx, btn_w) = match j {
                0 => (left, side),
                1 => (left + side + gap, btn_w + 2. * extra),
                _ => (right - side, side),
            };
            let style = if selected {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Secondary
            };
            let color = if p.installed {
                th.text_primary
            } else {
                th.text_secondary
            };
            f.button_styled(
                style,
                [bx, by, btn_w, bh, f.radius_sm],
                action.label(lang),
                (
                    fs.min(btn_w / if j == 1 && extra > 0. { 9. } else { 5.3 }),
                    color,
                ),
                ButtonFlags {
                    active: selected,
                    bold: selected,
                    force_hover: false,
                },
                ClickAction::KeyHub(action),
            );
        }
    }
}
