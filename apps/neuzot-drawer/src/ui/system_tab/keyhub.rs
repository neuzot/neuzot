use crate::renderer::{TextAlign, TextItem};
use crate::state::{
    kbd_state::KbdState,
    keyhub::{self, Action, Details, Hub, Section},
};
use crate::ui::{ButtonFlags, ButtonStyle, ClickAction, UiFrame, popover::fit_label};
use neuzot_shell_common::keyhub::credentials::Status;
use neuzot_ui::shell::ShellMetrics;

fn key_button(
    f: &mut UiFrame<'_>,
    [x, y, w, h]: [f32; 4],
    fs: f32,
    action: Action,
    lang: crate::config::UiLanguage,
) {
    let remove = matches!(action, Action::RemoveKey(_) | Action::DeleteItem(_));
    f.button_styled(
        if remove {
            ButtonStyle::Ghost
        } else {
            ButtonStyle::Secondary
        },
        [x, y, w, h, f.radius_sm],
        action.label(lang),
        (
            fs,
            if remove {
                f.theme.text_secondary
            } else {
                f.theme.text_primary
            },
        ),
        ButtonFlags {
            active: false,
            bold: false,
            force_hover: false,
        },
        ClickAction::KeyHub(action),
    );
}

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
    let title_end = if let Some(action) = hub.header_action() {
        let uw = fs * 6.;
        key_button(f, [x + w - rw - uw - gap, y, uw, bh], fs, action, lang);
        w - rw - uw - 2. * gap
    } else {
        w - rw
    };
    let show_keys = matches!(hub.stores.ai(), Status::Ready(_));
    line(
        f,
        [x, y, title_end, bh],
        m.body.min(title_end / 10.),
        lang.pick("느좃키허브", "Neuzot KeyHub"),
        true,
    );
    let span = w - 2. * gap;
    let first = span * 0.30;
    let middle = span * 0.31;
    let mut bx = x;
    for (section, width, units) in [
        (Section::Personal, first, 6.0),
        (Section::Providers, middle, 6.5),
        (Section::Applications, span - first - middle, 8.0),
    ] {
        let action = Action::Section(section);
        let active = section == hub.section
            || section == Section::Applications && hub.section == Section::Browsers;
        f.button_styled(
            if active {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Secondary
            },
            [bx, y + bh + gap, width, bh, f.radius_sm],
            action.label(lang),
            (fs.min(width / units), th.text_primary),
            ButtonFlags {
                active,
                bold: active,
                force_hover: false,
            },
            ClickAction::KeyHub(action),
        );
        bx += width + gap;
    }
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
        Some(Action::Accounts(_) | Action::SiteData(_)) => {
            lang.pick("브라우저 여는 중…", "Opening browser…")
        }
        Some(Action::Refresh) if hub.section == Section::Personal => {
            lang.pick("키링 확인 중…", "Checking keyring…")
        }
        Some(Action::Refresh) => lang.pick("설치 상태 확인 중…", "Checking installation…"),
        Some(Action::ChangePassphrase) => {
            lang.pick("암호 변경 대기 중…", "Waiting for passphrase change…")
        }
        Some(Action::Login(_)) => lang.pick("로그인 창 여는 중…", "Opening login window…"),
        Some(Action::AddKey(_) | Action::ReplaceKey(_)) => {
            lang.pick("API 키 입력 대기 중…", "Waiting for API key…")
        }
        Some(Action::AddPassword | Action::AddToken | Action::EditItem(_)) => {
            lang.pick("입력 대기 중…", "Waiting for input…")
        }
        Some(Action::DeleteItem(_) | Action::RemoveKey(_)) => {
            lang.pick("삭제 확인 대기 중…", "Waiting for confirmation…")
        }
        Some(Action::CreateVault | Action::ImportKeys) => {
            lang.pick("금고 암호를 설정하세요", "Set a vault passphrase")
        }
        Some(Action::ViewItem(_) | Action::ViewPrevious(..)) => {
            lang.pick("금고 암호로 확인하세요", "Verify your vault passphrase")
        }
        Some(Action::LockVault | Action::LockSystem) => lang.pick("잠그는 중…", "Locking…"),
        Some(Action::UnlockVault | Action::UnlockSystem) => {
            lang.pick("잠금 해제 대기 중…", "Waiting for unlock…")
        }
        Some(_) => lang.pick("기본값 변경 중…", "Updating defaults…"),
        None => match hub.notice.as_ref() {
            Some(Ok(Action::ChangePassphrase)) => {
                lang.pick("금고 암호를 변경했습니다", "Vault passphrase changed")
            }
            Some(Ok(Action::AddKey(_) | Action::ReplaceKey(_))) => {
                lang.pick("API 키를 저장했습니다", "API key saved")
            }
            Some(Ok(Action::AddPassword | Action::AddToken | Action::EditItem(_))) => {
                lang.pick("항목을 저장했습니다", "Item saved")
            }
            Some(Ok(Action::DeleteItem(_))) => lang.pick("항목을 삭제했습니다", "Item deleted"),
            Some(Ok(Action::RemoveKey(_))) => lang.pick("API 키를 삭제했습니다", "API key deleted"),
            Some(Ok(Action::CreateVault | Action::ImportKeys)) => {
                lang.pick("개인 금고를 만들었습니다", "Personal vault created")
            }
            Some(Ok(Action::UnlockVault)) => {
                lang.pick("개인 금고를 열었습니다", "Personal vault unlocked")
            }
            Some(Ok(Action::UnlockSystem)) => {
                lang.pick("키링 잠금을 해제했습니다", "Keyring unlocked")
            }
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
            Some(Ok(Action::Accounts(_) | Action::SiteData(_))) => {
                lang.pick("브라우저에 열기를 요청했습니다", "Sent request to browser")
            }
            Some(Err(_)) if hub.section == Section::Browsers => {
                lang.pick("브라우저를 열 수 없습니다", "Could not open browser")
            }
            Some(Err(err)) => lang.pick(
                err,
                if snapshot.online {
                    "Request failed. Try again."
                } else {
                    "KeyHub is offline. Try again."
                },
            ),
            _ if hub.section == Section::Browsers => {
                lang.pick("브라우저 설정에서 관리합니다", "Manage in browser settings")
            }
            _ if hub.section == Section::Applications => match hub.stores.system {
                Status::Ready(_) => {
                    lang.pick("앱이 저장한 항목 · 읽기 전용", "App entries · Read only")
                }
                Status::Inactive => {
                    lang.pick("기존 시스템 키링 유지 중", "System keyring unchanged")
                }
                Status::Locked => lang.pick("앱 키링이 잠겨 있습니다", "App keyring locked"),
                Status::Unavailable => {
                    lang.pick("앱 키링에 연결할 수 없습니다", "App keyring unavailable")
                }
            },
            _ if hub.section == Section::Personal => match hub.stores.personal {
                Status::Ready(_) => lang.pick("비밀번호와 토큰", "Passwords and tokens"),
                Status::Locked => lang.pick("개인 금고가 잠겨 있습니다", "Personal vault locked"),
                Status::Inactive => match hub.stores.system {
                    Status::Locked => {
                        lang.pick("먼저 앱 키링을 열어 주세요", "Unlock the app keyring first")
                    }
                    Status::Unavailable => {
                        lang.pick("앱 키링을 확인할 수 없습니다", "Cannot check app keyring")
                    }
                    _ => lang.pick(
                        "앱 키링과 별도로 보관합니다",
                        "Separate from the app keyring",
                    ),
                },
                Status::Unavailable => lang.pick("금고에 연결할 수 없습니다", "Vault unavailable"),
            },
            _ if !snapshot.online => {
                lang.pick("오프라인 · 저장된 설정", "Offline · Saved settings")
            }
            _ => match hub.stores.ai() {
                Status::Inactive => {
                    lang.pick("API 키는 개인 금고에서 설정", "Create a vault for API keys")
                }
                Status::Unavailable => {
                    lang.pick("키링에 연결할 수 없습니다", "Keyring unavailable")
                }
                Status::Locked => lang.pick("키링이 잠겨 있습니다", "Keyring locked"),
                Status::Ready(_) => lang.pick(
                    "저장한 API 키를 우선 사용합니다",
                    "Saved API keys take priority",
                ),
            },
        },
    };
    let status_y = y + bh * 2. + gap;
    let top = status_y + fs * 1.6 + gap;
    line(
        f,
        [x, status_y, w, fs * 1.6],
        fs.min(w / 21.),
        status,
        false,
    );
    if hub.section == Section::Browsers {
        let row = 2. * bh + gap;
        kbd.term_max_scroll = (row * hub.browsers.len() as f32 - (y + h - top)).max(0.);
        kbd.term_scroll = kbd.term_scroll.clamp(0., kbd.term_max_scroll);
        if hub.browsers.is_empty() && hub.pending.is_none() {
            line(
                f,
                [x, top, w, bh],
                fs,
                lang.pick(
                    "지원하는 브라우저가 없습니다",
                    "No supported browsers found",
                ),
                false,
            );
        }
        let left = (w - gap) * 0.4;
        let right = w - gap - left;
        for (i, &browser) in hub.browsers.iter().enumerate() {
            let ry = top + i as f32 * row - kbd.term_scroll;
            if ry >= top && ry + bh <= y + h {
                line(
                    f,
                    [x, ry, w, bh],
                    m.label.min(w / 18.),
                    browser.name(),
                    true,
                );
            }
            let by = ry + bh;
            if by >= top && by + bh <= y + h {
                key_button(
                    f,
                    [x, by, left, bh],
                    fs.min(left / 8.),
                    Action::Accounts(browser),
                    lang,
                );
                key_button(
                    f,
                    [x + left + gap, by, right, bh],
                    fs.min(right / 12.),
                    Action::SiteData(browser),
                    lang,
                );
            }
        }
        return;
    }
    if hub.section == Section::Applications {
        key_button(
            f,
            [x, top, w, bh],
            fs.min(w / 12.),
            Action::Section(Section::Browsers),
            lang,
        );
        let start = top + bh + gap;
        let apps = match &hub.stores.details {
            Details::Applications(v) => v.as_slice(),
            _ => &[],
        };
        let row = bh + gap;
        kbd.term_max_scroll = (row * apps.len() as f32 - (y + h - start)).max(0.);
        kbd.term_scroll = kbd.term_scroll.clamp(0., kbd.term_max_scroll);
        if apps.is_empty() && matches!(hub.stores.system, Status::Ready(_)) && hub.pending.is_none()
        {
            let msg = if matches!(hub.stores.details, Details::Applications(_)) {
                lang.pick("저장된 항목이 없습니다", "No saved items")
            } else {
                lang.pick("목록을 불러오지 못했습니다", "Could not load items")
            };
            line(f, [x, start, w, bh], fs, msg, false);
        }
        for (i, (collection, name)) in apps.iter().enumerate() {
            let ry = start + i as f32 * row - kbd.term_scroll;
            if ry >= start && ry + bh <= y + h {
                line(
                    f,
                    [x, ry, w, bh],
                    m.label,
                    &format!("{name} · {collection}"),
                    false,
                );
            }
        }
        return;
    }
    if hub.section == Section::Personal {
        let Some(items) = hub.stores.personal_items() else {
            kbd.term_scroll = 0.;
            kbd.term_max_scroll = 0.;
            if hub.pending.is_none() {
                if let Some(action) = hub.stores.create_action() {
                    key_button(f, [x, top, w, bh], fs.min(w / 21.), action, lang);
                } else if matches!(hub.stores.personal, Status::Ready(_)) {
                    line(
                        f,
                        [x, top, w, bh],
                        fs,
                        lang.pick("목록을 불러오지 못했습니다", "Could not load items"),
                        false,
                    );
                }
            }
            return;
        };
        let width = (w - gap) * 0.5;
        let change_y = top + bh + gap;
        key_button(
            f,
            [x, change_y, w, bh],
            fs.min(w / 15.),
            Action::ChangePassphrase,
            lang,
        );
        let start = change_y + bh + gap;
        let bottom = y + h;
        let now = keyhub::now();
        let total: f32 = items
            .iter()
            .map(|item| {
                let previous = item.previous.iter().filter(|p| p.expires > now).count();
                bh * (3 + previous) as f32 + gap * 2.
            })
            .sum();
        kbd.term_max_scroll = (total - (bottom - start)).max(0.);
        kbd.term_scroll = kbd.term_scroll.clamp(0., kbd.term_max_scroll);
        for (bx, action) in [
            (x, Action::AddPassword),
            (x + width + gap, Action::AddToken),
        ] {
            key_button(f, [bx, top, width, bh], fs.min(width / 9.), action, lang);
        }
        if items.is_empty() && hub.pending.is_none() {
            line(
                f,
                [x, start, w, bh],
                fs,
                lang.pick("저장된 항목이 없습니다", "No saved items"),
                false,
            );
        }
        let mut ry = start - kbd.term_scroll;
        let visible = |row: f32| row >= start && row + bh <= bottom;
        for item in items {
            if ry >= bottom {
                break;
            }
            let entry = &item.entry;
            let id = entry.id;
            let kind = if entry.kind == "password" {
                lang.pick("비밀번호", "Password")
            } else {
                lang.pick("토큰", "Token")
            };
            if visible(ry) {
                let kw = fs * 5.6;
                line(f, [x, ry, w - kw - gap, bh], m.label, &entry.name, true);
                line(f, [x + w - kw, ry, kw, bh], fs.min(kw / 7.), kind, false);
            }
            ry += bh;
            if visible(ry) {
                let mut fields: Vec<_> = [entry.account.as_str(), entry.site.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                let number = format!("#{id}");
                if fields.is_empty() {
                    fields.push(&number);
                }
                line(f, [x, ry, w, bh], fs, &fields.join(" · "), false);
            }
            ry += bh;
            if visible(ry) {
                let unit = (w - gap * 2.) / 3.;
                for (j, action) in [
                    Action::ViewItem(id),
                    Action::EditItem(id),
                    Action::DeleteItem(id),
                ]
                .into_iter()
                .enumerate()
                {
                    key_button(
                        f,
                        [x + j as f32 * (unit + gap), ry, unit, bh],
                        fs.min(unit / 5.5),
                        action,
                        lang,
                    );
                }
            }
            ry += bh + gap;
            for p in item.previous.iter().filter(|p| p.expires > now) {
                if visible(ry) {
                    let remaining = (p.expires - now).div_ceil(86400);
                    let rev = p.revision;
                    let msg = match lang {
                        crate::config::UiLanguage::Ko => {
                            format!("#{rev} · {remaining}일 이내 삭제")
                        }
                        crate::config::UiLanguage::En => format!("#{rev} · ≤{remaining}d left"),
                    };
                    let vw = (fs * 9.).min(w * 0.48);
                    line(f, [x, ry, w - vw - gap, bh], fs.min(w / 23.), &msg, false);
                    key_button(
                        f,
                        [x + w - vw, ry, vw, bh],
                        fs.min(vw / 9.),
                        Action::ViewPrevious(id, rev),
                        lang,
                    );
                }
                ry += bh;
            }
            ry += gap;
        }
        return;
    }
    let stacked = w < fs * (if show_keys { 55. } else { 40. });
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
            let mut label_w = name_w;
            if show_keys {
                let saved = hub.stores.ai().contains(&p.id);
                let unit = fs.min(name_w / 22.);
                if saved {
                    let width = unit * 4.6;
                    label_w -= width;
                    key_button(
                        f,
                        [x + label_w, ty, width, bh],
                        unit,
                        Action::RemoveKey(i),
                        lang,
                    );
                    label_w -= gap;
                }
                let width = unit * 5.6;
                label_w -= width;
                key_button(
                    f,
                    [x + label_w, ty, width, bh],
                    unit,
                    if saved {
                        Action::ReplaceKey(i)
                    } else {
                        Action::AddKey(i)
                    },
                    lang,
                );
                label_w -= gap;
            }
            let status = if p.installed {
                lang.pick("설치됨", "Installed")
            } else {
                lang.pick("미설치", "Not installed")
            };
            // Leave the ellipsis reserve used by fit_label, even when both
            // key controls are visible and "Not installed" is translated.
            let units = |label: &str| {
                label
                    .chars()
                    .map(|c| if c.is_ascii() { 0.68 } else { 1.05 })
                    .sum::<f32>()
                    + 1.35
            };
            let size = fs.min(label_w / (units(&p.name) + units(status)));
            let sw = size * units(status);
            line(
                f,
                [x, ty, label_w - sw, bh],
                m.label.min((label_w - sw) / units(&p.name)),
                &p.name,
                true,
            );
            line(f, [x + label_w - sw, ty, sw, bh], size, status, false);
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
