use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Layout, RichText, Stroke, Vec2};
use neuzot_ui::UiLanguage;

use super::{
    protocol::{
        ItemKind, MAX_ACCOUNT_CHARS, MAX_NAME_CHARS, MAX_SECRET_BYTES, MAX_SITE_CHARS,
        MIN_CREATE_BYTES, TargetSummary, parse_keep_days,
    },
    state::{FocusField, PromptForm, PromptState, SecretBuf},
    theme::PromptPalette,
};

pub fn render_prompt_ui(
    ui: &mut egui::Ui,
    state: &mut PromptState,
    palette: &PromptPalette,
    lang: UiLanguage,
) {
    let ctx = ui.ctx().clone();

    if ctx.input(|i| i.viewport().close_requested()) && state.outcome.is_none() {
        state.cancel();
    }

    if state.esc_pressed_fresh && !state.ime_composing && state.outcome.is_none() {
        state.cancel();
    }

    let mut action_submit = false;
    let mut action_cancel = false;

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(palette.panel_bg())
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);

            draw_header(ui, &state.title, form_kind(&state.form), palette, lang);

            if let Some(target) = form_target(&state.form)
                && target.has_details()
            {
                draw_target_summary(ui, target, palette, lang);
            }

            let mut next_focus: Option<FocusField> = None;
            let mut changed = false;

            match &mut state.form {
                PromptForm::Password {
                    secret,
                    show_secret,
                } => {
                    let resp = draw_secret_field(
                        ui,
                        FocusField::PrimaryInput,
                        lang.pick("암호", "Passphrase"),
                        lang.pick("키링 잠금 해제 암호", "Keyring unlock passphrase"),
                        secret,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if resp.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }
                    draw_secret_visibility_toggle(
                        ui,
                        show_secret,
                        secret.as_str(),
                        lang.pick("암호 미리보기", "Passphrase preview"),
                        palette,
                        lang,
                    );
                }
                PromptForm::Create {
                    first,
                    confirm,
                    show_secret,
                } => {
                    ui.label(
                        RichText::new(match lang {
                            UiLanguage::Ko => format!(
                                "새 복구 암호를 두 번 입력하세요 ({MIN_CREATE_BYTES}~{MAX_SECRET_BYTES}바이트)."
                            ),
                            UiLanguage::En => format!(
                                "Enter the new recovery passphrase twice ({MIN_CREATE_BYTES}–{MAX_SECRET_BYTES} bytes)."
                            ),
                        })
                        .size(12.0)
                        .color(palette.text_muted()),
                    );
                    let r1 = draw_secret_field(
                        ui,
                        FocusField::PrimaryInput,
                        lang.pick("새 암호", "New passphrase"),
                        lang.pick("새 복구 암호 입력", "New recovery passphrase"),
                        first,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if r1.lost_focus() && state.enter_pressed_fresh {
                        next_focus = Some(FocusField::SecondaryInput);
                    }
                    let r2 = draw_secret_field(
                        ui,
                        FocusField::SecondaryInput,
                        lang.pick("암호 확인", "Confirm passphrase"),
                        lang.pick("복구 암호 다시 입력", "Repeat recovery passphrase"),
                        confirm,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if r2.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }
                    draw_create_visibility_toggle(
                        ui,
                        show_secret,
                        first.as_str(),
                        confirm.as_str(),
                        palette,
                        lang,
                    );
                }
                PromptForm::Api {
                    secret,
                    show_secret,
                } => {
                    ui.label(
                        RichText::new(lang.pick(
                            "공백 없는 인쇄 가능한 ASCII 문자만 허용합니다 (최대 4096바이트).",
                            "Printable ASCII characters without spaces only (up to 4096 bytes).",
                        ))
                        .size(12.0)
                        .color(palette.text_muted()),
                    );
                    let resp = draw_secret_field(
                        ui,
                        FocusField::PrimaryInput,
                        lang.pick("API 키", "API key"),
                        lang.pick("제공자 API 키 입력", "Provider API key"),
                        secret,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if resp.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }
                    draw_secret_visibility_toggle(
                        ui,
                        show_secret,
                        secret.as_str(),
                        lang.pick("API 키 미리보기", "API key preview"),
                        palette,
                        lang,
                    );
                }
                PromptForm::Add {
                    kind,
                    name,
                    account,
                    site,
                    secret,
                    show_secret,
                    ..
                } => {
                    let r_name = draw_metadata_field(
                        ui,
                        FocusField::Name,
                        lang.pick("이름 *", "Name *"),
                        lang.pick("목록 표시 이름 (비밀값 제외)", "Display name (no secrets)"),
                        name,
                        MAX_NAME_CHARS,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if r_name.lost_focus() && state.enter_pressed_fresh {
                        next_focus = Some(FocusField::Account);
                    }

                    let r_account = draw_metadata_field(
                        ui,
                        FocusField::Account,
                        lang.pick("계정 (선택)", "Account (optional)"),
                        lang.pick("사용자명 또는 이메일", "Username or email"),
                        account,
                        MAX_ACCOUNT_CHARS,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if r_account.lost_focus() && state.enter_pressed_fresh {
                        next_focus = Some(FocusField::Site);
                    }

                    let r_site = draw_metadata_field(
                        ui,
                        FocusField::Site,
                        lang.pick("사이트 (선택)", "Site (optional)"),
                        lang.pick("서비스 주소 또는 도메인", "Service address or domain"),
                        site,
                        MAX_SITE_CHARS,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if r_site.lost_focus() && state.enter_pressed_fresh {
                        next_focus = Some(FocusField::Secret);
                    }

                    let secret_label = match kind {
                        Some(ItemKind::Token) => lang.pick("토큰 값 *", "Token value *"),
                        Some(ItemKind::Password) => lang.pick("비밀번호 *", "Password *"),
                        None => lang.pick("비밀값 *", "Secret value *"),
                    };
                    let r_secret = draw_secret_field(
                        ui,
                        FocusField::Secret,
                        secret_label,
                        secret_label,
                        secret,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if r_secret.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }
                    draw_secret_visibility_toggle(
                        ui,
                        show_secret,
                        secret.as_str(),
                        lang.pick("비밀값 미리보기", "Secret preview"),
                        palette,
                        lang,
                    );
                }
                PromptForm::Edit {
                    secret,
                    show_secret,
                    ..
                } => {
                    let resp = draw_secret_field(
                        ui,
                        FocusField::PrimaryInput,
                        lang.pick("새 값", "New value"),
                        lang.pick("변경할 비밀값 입력", "New secret value"),
                        secret,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if resp.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }
                    draw_secret_visibility_toggle(
                        ui,
                        show_secret,
                        secret.as_str(),
                        lang.pick("새 값 미리보기", "New value preview"),
                        palette,
                        lang,
                    );
                }
                PromptForm::EditPassword {
                    secret,
                    keep_days_input,
                    show_secret,
                    ..
                } => {
                    ui.label(
                        RichText::new(lang.pick(
                            "사이트에서 비밀번호 변경이 완료된 뒤 로컬 저장값을 갱신합니다.",
                            "Update the locally saved password after changing it on the site.",
                        ))
                        .size(12.0)
                        .color(palette.text_muted()),
                    );
                    let resp = draw_secret_field(
                        ui,
                        FocusField::PrimaryInput,
                        lang.pick("새 비밀번호", "New password"),
                        lang.pick("변경된 새 비밀번호 입력", "New password value"),
                        secret,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if resp.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }

                    let keep_resp = draw_keep_days_field(
                        ui,
                        keep_days_input,
                        palette,
                        lang,
                        &mut changed,
                    );
                    if keep_resp.lost_focus() && state.enter_pressed_fresh {
                        action_submit = true;
                    }

                    draw_secret_visibility_toggle(
                        ui,
                        show_secret,
                        secret.as_str(),
                        lang.pick("새 비밀번호 미리보기", "New password preview"),
                        palette,
                        lang,
                    );
                }
                PromptForm::Confirm { .. } => {
                    ui.label(
                        RichText::new(lang.pick(
                            "이 항목을 삭제하면 되돌릴 수 없습니다. 삭제하려면 아래 삭제 버튼을 직접 선택하세요.",
                            "This deletion cannot be undone. Explicitly choose Delete below to confirm.",
                        ))
                        .size(13.0)
                        .color(palette.text_primary()),
                    );
                }
                PromptForm::Reveal {
                    value, revealed, ..
                } => {
                    ui.label(
                        RichText::new(lang.pick(
                            "창이 포커스를 잃으면 값이 자동으로 다시 가려집니다. 클립보드로 복사하지 않습니다.",
                            "The value hides automatically when focus leaves this window. No clipboard copy.",
                        ))
                        .size(12.0)
                        .color(palette.text_muted()),
                    );

                    draw_painted_secret_box(
                        ui,
                        *revealed,
                        value.as_str(),
                        lang.pick("비밀값 표시 영역", "Secret display area"),
                        palette,
                        lang,
                    );

                    let toggle_label = if *revealed {
                        lang.pick("숨기기", "Hide")
                    } else {
                        lang.pick("값 표시", "Show value")
                    };
                    let toggle_btn = ui
                        .add(
                            egui::Button::new(toggle_label)
                                .min_size(Vec2::new(104.0, 30.0)),
                        )
                        .accessible_name(toggle_label);
                    if !state.initial_focus_done
                        || state.requested_focus == Some(FocusField::RevealToggle)
                    {
                        toggle_btn.request_focus();
                        state.initial_focus_done = true;
                        if state.requested_focus == Some(FocusField::RevealToggle) {
                            state.requested_focus = None;
                        }
                    }
                    if toggle_btn.clicked() {
                        *revealed = !*revealed;
                    }
                }
            }

            if changed {
                state.clear_error();
            }

            if let Some(err) = state.error {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(err.message(lang))
                        .size(12.5)
                        .color(palette.danger()),
                );
            }

            ui.add_space(6.0);
            ui.separator();

            draw_footer_actions(
                ui,
                state,
                palette,
                lang,
                &mut action_submit,
                &mut action_cancel,
            );

            if !state.initial_focus_done {
                ctx.memory_mut(|m| m.request_focus(state.form.initial_focus().egui_id()));
                state.initial_focus_done = true;
            }
            if let Some(target) = next_focus.or(state.requested_focus.take()) {
                match target {
                    FocusField::Cancel | FocusField::RevealToggle => {
                        state.requested_focus = Some(target);
                    }
                    _ => {
                        ctx.memory_mut(|m| m.request_focus(target.egui_id()));
                    }
                }
            }
        });

    if action_cancel {
        state.cancel();
    } else if action_submit && !state.submit() && state.requested_focus.is_some() {
        ctx.request_repaint();
    }

    if state.outcome.is_some() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    // Belt-and-suspenders guarantee: zero clipboard or external URL output.
    ctx.output_mut(|o| {
        o.commands.retain(|cmd| {
            !matches!(
                cmd,
                egui::OutputCommand::CopyText(_)
                    | egui::OutputCommand::TextSelectionSettled(_)
                    | egui::OutputCommand::CopyImage(_)
                    | egui::OutputCommand::OpenUrl(_)
            )
        });
    });
}

fn draw_header(
    ui: &mut egui::Ui,
    title: &str,
    kind: Option<ItemKind>,
    palette: &PromptPalette,
    lang: UiLanguage,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(title)
                .size(16.0)
                .strong()
                .color(palette.text_primary()),
        );
        if let Some(kind) = kind {
            let badge = kind.label(lang);
            egui::Frame::new()
                .fill(palette.accent().gamma_multiply(0.18))
                .stroke(Stroke::new(1.0, palette.accent().gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(badge)
                            .size(11.5)
                            .color(palette.text_primary()),
                    );
                });
        }
    });
}

fn draw_target_summary(
    ui: &mut egui::Ui,
    target: &TargetSummary,
    palette: &PromptPalette,
    lang: UiLanguage,
) {
    egui::Frame::new()
        .fill(palette.surface_elevated())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !target.name.is_empty() {
                ui.label(
                    RichText::new(&target.name)
                        .size(14.0)
                        .strong()
                        .color(palette.text_primary()),
                );
            }
            if !target.account.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "{}: {}",
                        lang.pick("계정", "Account"),
                        target.account
                    ))
                    .size(12.0)
                    .color(palette.text_muted()),
                );
            }
            if !target.site.is_empty() {
                ui.label(
                    RichText::new(format!("{}: {}", lang.pick("사이트", "Site"), target.site))
                        .size(12.0)
                        .color(palette.text_muted()),
                );
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_metadata_field(
    ui: &mut egui::Ui,
    field: FocusField,
    label_text: &str,
    accessible_name: &str,
    buf: &mut String,
    max_chars: usize,
    palette: &PromptPalette,
    lang: UiLanguage,
    changed: &mut bool,
) -> egui::Response {
    let char_count = buf.trim().chars().count();
    let label = ui.horizontal(|ui| {
        let lbl = ui.label(
            RichText::new(label_text)
                .size(12.5)
                .color(palette.text_primary()),
        );
        if char_count > max_chars.saturating_sub(16) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let color = if char_count > max_chars {
                    palette.danger()
                } else {
                    palette.text_muted()
                };
                ui.label(
                    RichText::new(match lang {
                        UiLanguage::Ko => format!("{char_count}/{max_chars}자"),
                        UiLanguage::En => format!("{char_count}/{max_chars} chars"),
                    })
                    .size(11.0)
                    .color(color),
                );
            });
        }
        lbl
    });

    // No char_limit: never silently truncate input; validation reports exact overflow.
    let output = egui::TextEdit::singleline(buf)
        .id(field.egui_id())
        .desired_width(f32::INFINITY)
        .show(ui);
    if output.response.changed() {
        *changed = true;
    }
    output
        .response
        .response
        .labelled_by(label.inner.id)
        .accessible_name(accessible_name)
}

#[allow(clippy::too_many_arguments)]
fn draw_secret_field(
    ui: &mut egui::Ui,
    field: FocusField,
    label_text: &str,
    accessible_name: &str,
    buf: &mut SecretBuf,
    palette: &PromptPalette,
    lang: UiLanguage,
    changed: &mut bool,
) -> egui::Response {
    let byte_len = buf.as_str().len();
    let label = ui.horizontal(|ui| {
        let lbl = ui.label(
            RichText::new(label_text)
                .size(12.5)
                .color(palette.text_primary()),
        );
        if byte_len > MAX_SECRET_BYTES.saturating_sub(256) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let color = if byte_len > MAX_SECRET_BYTES {
                    palette.danger()
                } else {
                    palette.text_muted()
                };
                ui.label(
                    RichText::new(match lang {
                        UiLanguage::Ko => format!("{byte_len}/{MAX_SECRET_BYTES}바이트"),
                        UiLanguage::En => format!("{byte_len}/{MAX_SECRET_BYTES} bytes"),
                    })
                    .size(11.0)
                    .color(color),
                );
            });
        }
        lbl
    });

    // Keep password(true) permanently on secret TextEdits so egui never puts
    // plaintext into AccessKit, WidgetInfo, selection, or IME normal context.
    let mut output = egui::TextEdit::singleline(buf.as_mut_string())
        .id(field.egui_id())
        .password(true)
        .desired_width(f32::INFINITY)
        .show(ui);
    // Do not retain plaintext undo snapshots in egui memory.
    output.state.clear_undoer();
    output.state.store(ui.ctx(), output.response.id);

    if output.response.changed() {
        *changed = true;
    }
    output
        .response
        .response
        .labelled_by(label.inner.id)
        .accessible_name(accessible_name)
}

fn draw_create_visibility_toggle(
    ui: &mut egui::Ui,
    show_secret: &mut bool,
    first_text: &str,
    confirm_text: &str,
    palette: &PromptPalette,
    lang: UiLanguage,
) {
    let label = if *show_secret {
        lang.pick("입력값 숨기기", "Hide values")
    } else {
        lang.pick("입력값 표시", "Show values")
    };
    let toggle = ui
        .add(egui::Button::new(label).min_size(Vec2::new(96.0, 26.0)))
        .accessible_name(label);
    if toggle.clicked() {
        *show_secret = !*show_secret;
    }

    if *show_secret {
        ui.label(
            RichText::new(lang.pick("새 암호 미리보기", "New passphrase preview"))
                .size(11.5)
                .color(palette.text_muted()),
        );
        draw_painted_secret_box(
            ui,
            true,
            first_text,
            lang.pick("새 암호 미리보기", "New passphrase preview"),
            palette,
            lang,
        );
        ui.label(
            RichText::new(lang.pick("암호 확인 미리보기", "Confirm passphrase preview"))
                .size(11.5)
                .color(palette.text_muted()),
        );
        draw_painted_secret_box(
            ui,
            true,
            confirm_text,
            lang.pick("암호 확인 미리보기", "Confirm passphrase preview"),
            palette,
            lang,
        );
    }
}

fn draw_secret_visibility_toggle(
    ui: &mut egui::Ui,
    show_secret: &mut bool,
    secret_text: &str,
    accessible_preview_name: &str,
    palette: &PromptPalette,
    lang: UiLanguage,
) {
    let label = if *show_secret {
        lang.pick("입력값 숨기기", "Hide value")
    } else {
        lang.pick("입력값 표시", "Show value")
    };
    let toggle = ui
        .add(egui::Button::new(label).min_size(Vec2::new(96.0, 26.0)))
        .accessible_name(label);
    if toggle.clicked() {
        *show_secret = !*show_secret;
    }

    if *show_secret {
        draw_painted_secret_box(
            ui,
            true,
            secret_text,
            accessible_preview_name,
            palette,
            lang,
        );
    }
}

/// Paints secret text directly on the canvas so it never enters `Label`
/// `WidgetInfo` or the AccessKit tree, and cannot be selected or copied.
fn draw_painted_secret_box(
    ui: &mut egui::Ui,
    revealed: bool,
    secret_text: &str,
    accessible_name: &str,
    palette: &PromptPalette,
    lang: UiLanguage,
) {
    egui::Frame::new()
        .fill(palette.surface_elevated())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            let width = ui.available_width().max(120.0);
            egui::ScrollArea::vertical()
                .max_height(110.0)
                .show(ui, |ui| {
                    let display = if revealed {
                        if secret_text.is_empty() {
                            lang.pick("(비어 있음)", "(empty)")
                        } else {
                            secret_text
                        }
                    } else {
                        "••••••••••••"
                    };
                    let color = if revealed && !secret_text.is_empty() {
                        palette.text_primary()
                    } else {
                        palette.text_muted()
                    };
                    let font = FontId::monospace(13.0);
                    let galley = ui.painter().layout(display.to_owned(), font, color, width);
                    let size = Vec2::new(width, galley.size().y.max(20.0));
                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().galley(rect.min, galley, color);
                    response.accessible_name(accessible_name);
                });
        });
}

fn draw_footer_actions(
    ui: &mut egui::Ui,
    state: &mut PromptState,
    palette: &PromptPalette,
    lang: UiLanguage,
    action_submit: &mut bool,
    action_cancel: &mut bool,
) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        match &state.form {
            PromptForm::Confirm { .. } => {
                // Cancel is focused by default; deletion requires explicit
                // activation and never fires on Enter/Space repeats.
                let delete_label = lang.pick("삭제", "Delete");
                let delete_btn = ui
                    .add(
                        egui::Button::new(
                            RichText::new(delete_label).color(Color32::WHITE).strong(),
                        )
                        .fill(palette.danger())
                        .min_size(Vec2::new(88.0, 32.0)),
                    )
                    .accessible_name(lang.pick("삭제 확인", "Confirm deletion"));
                if delete_btn.clicked() {
                    *action_submit = true;
                }

                let cancel_label = lang.pick("취소", "Cancel");
                let cancel_btn = ui
                    .add(egui::Button::new(cancel_label).min_size(Vec2::new(88.0, 32.0)))
                    .accessible_name(cancel_label);
                if !state.initial_focus_done || state.requested_focus == Some(FocusField::Cancel) {
                    cancel_btn.request_focus();
                    state.initial_focus_done = true;
                    if state.requested_focus == Some(FocusField::Cancel) {
                        state.requested_focus = None;
                    }
                }
                if cancel_btn.clicked() {
                    *action_cancel = true;
                }
            }
            PromptForm::Reveal { .. } => {
                let close_label = lang.pick("닫기", "Close");
                let close_btn = ui
                    .add(
                        egui::Button::new(
                            RichText::new(close_label).color(Color32::WHITE).strong(),
                        )
                        .fill(palette.accent())
                        .min_size(Vec2::new(88.0, 32.0)),
                    )
                    .accessible_name(close_label);
                if close_btn.clicked() {
                    *action_submit = true;
                }
            }
            _ => {
                let submit_label = match &state.form {
                    PromptForm::Password { .. } => lang.pick("잠금 해제", "Unlock"),
                    PromptForm::Create { .. } => lang.pick("생성", "Create"),
                    PromptForm::Api { .. }
                    | PromptForm::Add { .. }
                    | PromptForm::Edit { .. }
                    | PromptForm::EditPassword { .. } => lang.pick("저장", "Save"),
                    PromptForm::Confirm { .. } | PromptForm::Reveal { .. } => unreachable!(),
                };
                let submit_btn = ui
                    .add(
                        egui::Button::new(
                            RichText::new(submit_label).color(Color32::WHITE).strong(),
                        )
                        .fill(palette.accent())
                        .min_size(Vec2::new(92.0, 32.0)),
                    )
                    .accessible_name(submit_label);
                if submit_btn.clicked() {
                    *action_submit = true;
                }

                let cancel_label = lang.pick("취소", "Cancel");
                let cancel_btn = ui
                    .add(egui::Button::new(cancel_label).min_size(Vec2::new(84.0, 32.0)))
                    .accessible_name(cancel_label);
                if cancel_btn.clicked() {
                    *action_cancel = true;
                }
            }
        }
    });
}

fn form_kind(form: &PromptForm) -> Option<ItemKind> {
    match form {
        PromptForm::Add { kind, .. } => *kind,
        PromptForm::Edit { target, .. }
        | PromptForm::EditPassword { target, .. }
        | PromptForm::Confirm { target }
        | PromptForm::Reveal { target, .. } => target.kind,
        _ => None,
    }
}

fn form_target(form: &PromptForm) -> Option<&TargetSummary> {
    match form {
        PromptForm::Edit { target, .. }
        | PromptForm::EditPassword { target, .. }
        | PromptForm::Confirm { target }
        | PromptForm::Reveal { target, .. } => Some(target),
        _ => None,
    }
}

fn draw_keep_days_field(
    ui: &mut egui::Ui,
    keep_days_input: &mut String,
    palette: &PromptPalette,
    lang: UiLanguage,
    changed: &mut bool,
) -> egui::Response {
    let label_text = lang.pick(
        "이전 비밀번호 보관 일수 (1~365일 · 0 = 이전 비밀번호 즉시 삭제)",
        "Keep previous password (1–365 days · 0 = remove previous passwords immediately)",
    );
    let label = ui.label(
        RichText::new(label_text)
            .size(12.0)
            .color(palette.text_primary()),
    );

    let (resp, status_text, is_zero) = ui
        .horizontal(|ui| {
            // No char_limit: never silently truncate input; validation reports out-of-range/format errors.
            let output = egui::TextEdit::singleline(keep_days_input)
                .id(FocusField::KeepDays.egui_id())
                .desired_width(72.0)
                .show(ui);
            if output.response.changed() {
                *changed = true;
            }
            ui.label(
                RichText::new(lang.pick("일", "days"))
                    .size(12.0)
                    .color(palette.text_muted()),
            );

            let (status, zero) = match parse_keep_days(keep_days_input) {
                Ok(0) => (
                    Some(
                        lang.pick(
                            "저장된 이전 비밀번호 즉시 삭제",
                            "Removes saved previous passwords immediately",
                        )
                        .to_owned(),
                    ),
                    true,
                ),
                Ok(days) => (
                    Some(match lang {
                        UiLanguage::Ko => format!("교체된 비밀번호 {days}일 보관"),
                        UiLanguage::En => {
                            if days == 1 {
                                "Keeps replaced password for 1 day".to_owned()
                            } else {
                                format!("Keeps replaced password for {days} days")
                            }
                        }
                    }),
                    false,
                ),
                Err(_) => (None, false),
            };
            (output.response, status, zero)
        })
        .inner;

    if let Some(status) = status_text {
        ui.label(RichText::new(status).size(11.5).color(if is_zero {
            palette.danger()
        } else {
            palette.text_muted()
        }));
    }

    resp.response
        .labelled_by(label.id)
        .accessible_name(lang.pick(
            "이전 비밀번호 보관 일수 (0이면 즉시 삭제, 1에서 365일)",
            "Previous password retention days (0 removes immediately, 1 to 365 days)",
        ))
}
