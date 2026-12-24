use crate::state::scrollbar::{ScrollBar, ScrollTarget};
use crate::OutputTextBox;
use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::services::ai_backend::{AI_BACKENDS, AiEffort, backend_display_name};
use crate::state::DomainState;
use crate::state::ai_state::{AI_SLASH_COMMANDS, AiSelector, AiState, AuthPromptStatus};
use crate::ui::markdown::{
    MdBlock, estimate_wrapped_lines, measure_markdown_height, parse_markdown_streaming,
    render_markdown_blocks,
};
use crate::ui::popover::{
    Dropdown, fit_label, PopoverAnchor, PopoverItem, PopoverList, PopoverPlacement, PopoverRenderCtx,
};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{ButtonStyle, ClickAction, UiFrame, selection_range_for_display};

struct SelectorPopover<'a> {
    lang: crate::config::UiLanguage,
    anchor: PopoverAnchor,
    ai: &'a AiState,
    selector: AiSelector,
    column: [f32; 2],
}

pub(crate) fn selector_items(ai: &AiState, selector: AiSelector, lang: crate::config::UiLanguage) -> Vec<PopoverItem> {
    let info = |label| vec![PopoverItem::new(label, ClickAction::ModalCard).muted(true)];
    let mut items = Vec::new();
    match selector {
        AiSelector::Provider => return AI_BACKENDS.iter().enumerate().map(|(idx, (id, name))| {
            PopoverItem::new(*name, ClickAction::AiSelectBackend(idx))
                .selected(*id == ai.cli_backend)
        }).collect(),
        AiSelector::Permission if ai.cli_backend == "codex" => {
            let path = std::env::current_dir().unwrap_or_default();
            let label = format!("{} · {}", lang.pick("작업공간", "Workspace"), path.display());
            return vec![PopoverItem::new(label, ClickAction::AiSelectSandbox(ai.sandbox.toggled()))];
        }
        AiSelector::Permission => return info(lang.pick("CLI에서 권한을 관리합니다", "Permissions are managed by the CLI")),
        AiSelector::Plugins => {
            if ai.catalog.plugins.is_empty() {
                return info(if ai.catalog_loading {
                    lang.pick("플러그인 조회 중…", "Loading plugins…")
                } else {
                    lang.pick("설치된 플러그인이 없습니다", "No installed plugins")
                });
            }
            let page = ai.plugins_page;
            let pages = ai.catalog.plugins.len().div_ceil(AiState::AI_PAGE_SIZE);
            if page > 0 {
                items.push(PopoverItem::new(lang.pick("↑ 이전", "↑ Previous"), ClickAction::AiPluginsPage(-1)));
            }
            items.extend(ai.catalog.plugins.iter().skip(page * AiState::AI_PAGE_SIZE)
                .take(AiState::AI_PAGE_SIZE)
                .map(|name| PopoverItem::new(name.clone(), ClickAction::ModalCard)));
            if page + 1 < pages {
                items.push(PopoverItem::new(format!("↓ {}  {}/{pages}", lang.pick("다음", "Next"), page + 1), ClickAction::AiPluginsPage(1)));
            }
            return items;
        }
        AiSelector::Model => {}
    }
    if ai.cli_backend == "codex" {
        items.push(
            PopoverItem::new(lang.pick("자동", "Auto"), ClickAction::AiSelectModel(0))
                .selected(ai.profile.codex_model.is_none()),
        );
        items.extend(ai.codex_models.iter().enumerate().map(|(idx, id)| {
            PopoverItem::new(id.name.clone(), ClickAction::AiSelectModel(idx + 1))
                .selected(ai.profile.codex_model.as_ref() == Some(&id.name))
        }));
    } else if ai.cli_backend == "agy" {
        if ai.agy_models.is_empty() {
            return info(if ai.agy_loading { lang.pick("모델 조회 중…", "Loading models…") } else { lang.pick("조회 실패 · 다시 열어 재시도", "Reopen to retry") });
        }
        items.push(
            PopoverItem::new(
                lang.pick("자동", "Auto"),
                ClickAction::AiSelectModel(ai.agy_models.len()),
            )
            .selected(ai.profile.agy_id.is_empty()),
        );
        items.extend(ai.agy_models.iter().enumerate().map(|(idx, model)| {
            PopoverItem::new(model.name.clone(), ClickAction::AiSelectModel(idx)).selected(
                model
                    .variants
                    .iter()
                    .any(|(_, id)| id == &ai.profile.agy_id),
            )
        }));
    } else {
        return info(lang.pick("CLI 기본 모델을 사용합니다", "Using the CLI default"));
    }
    items
}

impl PopoverList for SelectorPopover<'_> {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn active_row_hint(&self) -> Option<usize> {
        self.ai.selector_row
    }

    fn items(&self) -> Vec<PopoverItem> {
        selector_items(self.ai, self.selector, self.lang)
    }

    fn placement(&self) -> PopoverPlacement {
        PopoverPlacement::Dropdown { left: self.column[0], right: self.column[1] }
    }
}

fn effort_label(effort: AiEffort, lang: crate::config::UiLanguage) -> &'static str {
    match effort {
        AiEffort::Low => lang.pick("낮음", "Low"),
        AiEffort::Medium => lang.pick("보통", "Medium"),
        AiEffort::High => lang.pick("높음", "High"),
        AiEffort::XHigh => lang.pick("매우 높음", "Extra high"),
        _ => effort.display_name(),
    }
}

struct EffortPopover<'a> {
    lang: crate::config::UiLanguage,
    anchor: PopoverAnchor,
    ai: &'a AiState,
}

impl PopoverList for EffortPopover<'_> {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        let selected = self.ai.profile.effort(&self.ai.cli_backend);
        let mut items = vec![
            PopoverItem::new(
                self.lang.pick("자동", "Auto"),
                ClickAction::AiSelectEffort(AiEffort::ALL.len()),
            )
            .selected(selected.is_none()),
        ];
        items.extend(
            self.ai
                .effort_choices(&self.ai.cli_backend, &self.ai.profile)
                .into_iter()
                .map(|(idx, eff)| {
                    PopoverItem::new(
                        effort_label(eff, self.lang),
                        ClickAction::AiSelectEffort(idx),
                    )
                    .selected(Some(eff) == selected)
                    .accent(eff.is_high_tier())
                }),
        );
        items
    }

    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (140.0 * scale, 196.0 * scale)
    }
}

// Keep the visible action and the slash command bound to the same prefix.
pub(crate) fn quick_action(prefix: &str, lang: crate::config::UiLanguage) -> (&'static str, &'static str) {
    match prefix {
        "/summary" => ("clipboard", lang.pick("작업 요약", "Summarize")),
        "/review" => ("terminal", lang.pick("코드 검토", "Review code")),
        "/keymap" => ("command", lang.pick("단축키 안내", "Shortcuts")),
        "/improve" => ("sparkles", lang.pick("개선 제안", "Suggest changes")),
        _ => ("command", lang.pick("명령 실행", "Run command")),
    }
}

pub(crate) fn palette_notice(ai: &AiState, lang: crate::config::UiLanguage, no_results: bool) -> Option<&'static str> {
    if !ai.cmd_palette_open || (!no_results && !ai.catalog.skills.is_empty()) {
        return None;
    }
    Some(if ai.catalog_loading {
        lang.pick("스킬 조회 중…", "Loading skills…")
    } else if no_results {
        lang.pick("일치하는 명령이나 스킬이 없습니다", "No matching commands or skills")
    } else {
        lang.pick("설치된 스킬이 없습니다", "No installed skills")
    })
}

struct CommandPalettePopover<'a> {
    lang: crate::config::UiLanguage,
    anchor: PopoverAnchor,
    ai: &'a AiState,
    filtered: &'a [ClickAction],
    selected_row: usize,
}

impl PopoverList for CommandPalettePopover<'_> {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        let page = self.selected_row / AiState::AI_PAGE_SIZE;
        let pages = self.filtered.len().div_ceil(AiState::AI_PAGE_SIZE);
        let mut items = Vec::new();
        if page > 0 {
            items.push(PopoverItem::new(self.lang.pick("이전", "Previous"), ClickAction::AiPalettePage(-1))
                .icon("chevron-up"));
        }
        for &action in self.filtered.iter().skip(page * AiState::AI_PAGE_SIZE).take(AiState::AI_PAGE_SIZE) {
            match action {
                ClickAction::AiQuickPrompt(idx) => {
                    let prefix = AI_SLASH_COMMANDS[idx].2;
                    let (icon, label) = quick_action(prefix, self.lang);
                    items.push(PopoverItem::new(label, action).icon(icon).subtitle(prefix));
                }
                ClickAction::AiInsertSkill(idx) => {
                    let name = &self.ai.catalog.skills[idx];
                    let label = format!("{} · {name}", self.lang.pick("스킬", "Skill"));
                    items.push(PopoverItem::new(label, action).icon("zap"));
                }
                _ => {}
            }
        }
        if page + 1 < pages {
            let label = format!("{}  {}/{pages}", self.lang.pick("다음", "Next"), page + 1);
            items.push(PopoverItem::new(label, ClickAction::AiPalettePage(1)).icon("chevron-down"));
        } else if let Some(label) = palette_notice(self.ai, self.lang, self.filtered.is_empty()) {
            items.push(PopoverItem::new(label, ClickAction::ModalCard).muted(true));
        }
        items
    }

    fn placement(&self) -> PopoverPlacement {
        PopoverPlacement::Above
    }

    fn truncated_label(
        &self, item: &PopoverItem, width: f32, font_size: f32, measurer: &mut dyn crate::ui::TextMeasurer,
    ) -> String {
        let ClickAction::AiInsertSkill(idx) = item.action else {
            return fit_label(&item.label, width, font_size);
        };
        // The trailing part distinguishes skills sharing a long plugin prefix.
        let name = &self.ai.catalog.skills[idx];
        let short = name.rsplit(':').next().unwrap_or(name);
        let prefix = self.lang.pick("스킬", "Skill");
        let label = format!("{prefix} · {short}");
        if measurer.measure_cursor_offset(&label, label.len(), 100_000.0, font_size * 2.0, font_size).0 <= width {
            return label;
        }
        let reversed = short.chars().rev().collect::<String>();
        let suffix: String = fit_label(&reversed, width - 4.0 * font_size, font_size)
            .chars().rev().collect();
        if let Some((_, tail)) = suffix.split_once(['-', '_'])
            && tail.chars().count() * 2 >= suffix.chars().count()
        {
            return format!("{prefix} · …{tail}");
        }
        format!("{prefix} · {suffix}")
    }

    fn width_bounds(&self, _scale: f32) -> (f32, f32) {
        (self.anchor.w, self.anchor.w)
    }

    fn active_row_hint(&self) -> Option<usize> {
        Some(self.selected_row % AiState::AI_PAGE_SIZE + usize::from(self.selected_row >= AiState::AI_PAGE_SIZE))
    }
}

const SCRAMBLE_CHARS: &str = "!@#$%^&*()_+-=[]{}|;:,.<>?/~`░▒▓█▀▄■□▪▫●○◆◇◈◊※†‡";

/// Motion-style ScrambleText: reveals prefix characters linearly over 600ms while
/// scrambling remaining non-space characters with glyph noise.
fn scramble_text(target: &str, progress: f32, tick: u64) -> String {
    if progress >= 1.0 {
        return target.to_string();
    }
    let palette: Vec<char> = SCRAMBLE_CHARS.chars().collect();
    let chars: Vec<char> = target.chars().collect();
    let reveal = (progress.clamp(0.0, 1.0) * (chars.len() as f32)).floor() as usize;
    let mut out = String::with_capacity(target.len() * 2);
    for (i, &ch) in chars.iter().enumerate() {
        if i < reveal || ch == ' ' {
            out.push(ch);
        } else {
            // Fast deterministic xorshift per character & 33ms tick
            let mut x = tick
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add((i as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
                ^ 0x94D0_49BB_1331_11EB;
            x ^= x >> 30;
            x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x ^= x >> 27;
            out.push(palette[(x as usize) % palette.len()]);
        }
    }
    out
}

pub(crate) fn draw_ai_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let lang = domain.theme.ui_config.language;
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    let body_x = ctx.body_x;
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
    let focused = ctx.focused;
    let cursor_vis = ctx.cursor_vis;
    let cursor_bar_col = ctx.cursor_bar_col;
    let sel_bg_col = ctx.sel_bg_col;
    let ime_preedit = ctx.ime_preedit;
    let capsules = &mut *ctx.capsules;
    let icons = &mut *ctx.icons;
    let texts = &mut *ctx.texts;
    let hitboxes = &mut *ctx.hitboxes;
    let measurer = &mut *ctx.measurer;
    let desired_ime_rect_ref = &mut *ctx.desired_ime_rect;
    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    if domain.ai.dashboard_return.is_some() {
        domain.drawer.active_input_box = None;
        super::dashboard::draw_page(
            &mut ui_frame,
            ctx.areas_px,
            &domain.control,
            lang,
            [body_x, body_y, avail_w, body_h],
            ui,
            measurer,
        );
        if domain.control.git.as_ref().is_some_and(|v| v.searching)
            && let Some(hit) = ui_frame.hitboxes.iter().find(|h| {
                h.action == ClickAction::Git(crate::state::git_files::Action::Search)
            })
        {
            *desired_ime_rect_ref = Some([hit.x * s, hit.y * s, hit.w * s, hit.h * s]);
        }
        capsules.extend(ui_frame.capsules);
        icons.extend(ui_frame.icons);
        texts.extend(ui_frame.texts);
        hitboxes.extend(ui_frame.hitboxes);
        return;
    }
    let ui_cfg = &domain.theme.ui_config;
    let is_light = domain.theme.theme.is_light > 0.5;
    let pal = neuzot_ui::GlassPalette::for_mode(is_light);
    let top_bar_h = ctx.metrics.button;
    let hist_lbl = if domain.ai.history_open {
        lang.pick("‹ 대화로", "‹ Back").to_owned()
    } else {
        format!("{} ({})", lang.pick("기록", "History"), domain.ai.sessions.len())
    };
    let hist_w = (84.0 * s * ui).min(avail_w * 0.5);
    ui_frame.button_styled(
        ButtonStyle::Ghost,
        [body_x, body_y, hist_w, top_bar_h, 6.0 * s],
        &hist_lbl,
        (
            ctx.metrics.caption,
            if domain.ai.history_open {
                domain.theme.theme.text_accent
            } else {
                domain.theme.theme.text_secondary
            },
        ),
        crate::ui::ButtonFlags {
            active: domain.ai.history_open,
            force_hover: false,
            bold: domain.ai.history_open,
        },
        ClickAction::AiToggleHistory,
    );

    let new_w = 76.0 * s * ui;
    ui_frame.button_styled(
        ButtonStyle::Ghost,
        [body_x + avail_w - new_w, body_y, new_w, top_bar_h, 6.0 * s],
        lang.pick("+ 새 대화", "+ New chat"),
        (ctx.metrics.caption, domain.theme.theme.text_secondary),
        crate::ui::ButtonFlags {
            active: false,
            force_hover: false,
            bold: false,
        },
        ClickAction::AiClear,
    );

    if domain.ai.retry.is_some() && !domain.ai.generating && !domain.ai.history_open {
        let action = crate::state::request::Action::Retry;
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            [
                body_x + hist_w,
                body_y,
                (avail_w - hist_w - new_w).max(1.0),
                top_bar_h,
                6.0 * s,
            ],
            action.label(lang),
            (ctx.metrics.caption, domain.theme.theme.text_accent),
            crate::ui::ButtonFlags {
                active: false,
                force_hover: false,
                bold: false,
            },
            ClickAction::Request(action),
        );
    }
    let top_div_y = body_y + top_bar_h + 3.0 * s;
    ui_frame.surface(
        body_x,
        top_div_y,
        avail_w,
        1.0 * s,
        0.0,
        0.0,
        pal.divider,
        [0.0; 4],
        0.0,
        0.0,
    );

    let body_y = top_div_y + 6.0 * s;
    let body_h = (body_h - (top_bar_h + 10.0 * s)).max(120.0 * s);

    // Raycast-style AI Chat Session History panel
    if domain.ai.history_open {
        domain.drawer.active_input_box = None;
        let row_h = 44.0 * s * ui;
        let max_rows = ((body_h - 12.0 * s) / row_h).floor().max(1.0) as usize;
        if domain.ai.sessions.is_empty() {
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: lang.pick("아직 저장된 대화가 없습니다.", "No saved chats yet.").to_string(),
                left: body_x + 12.0 * s,
                top: body_y + 28.0 * s,
                width: (avail_w - 24.0 * s).max(80.0 * s),
                height: 40.0 * s,
                font_size: 12.0 * s * ui,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            });
        } else {
            let start = domain.ai.history_viewport(max_rows);
            ui_frame.scroll_indicator(
                body_x + avail_w,
                body_y,
                row_h * max_rows as f32,
                ScrollBar::new(ScrollTarget::AiHistory,
                    domain.ai.sessions.len().saturating_sub(max_rows), max_rows, start),
            );
            for (idx, sess) in domain
                .ai
                .sessions
                .iter()
                .enumerate()
                .skip(start)
                .take(max_rows)
            {
                let ry = body_y + ((idx - start) as f32) * row_h;
                let selected = domain.ai.history_selection() == Some(idx);
                let del_w = 28.0 * s * ui;
                let gutter = if domain.ai.sessions.len() > max_rows { 22.0 } else { 14.0 };
                let load_w = (avail_w - del_w - gutter * s).max(100.0 * s);
                let is_active_sess =
                    domain.ai.active_session_id.as_deref() == Some(sess.id.as_str());
                let is_hov = domain.drawer.hovered_action == Some(ClickAction::AiLoadSession(idx));
                if selected || is_hov {
                    ui_frame.surface(
                        body_x,
                        ry + s,
                        load_w,
                        row_h - 2.0 * s,
                        ui_frame.radius_sm,
                        if selected && focused { s } else { 0.0 },
                        pal.card_bg,
                        domain.theme.theme.accent,
                        0.0,
                        0.0,
                    );
                }
                let title_fs = 12.5 * s * ui;
                let title_width = load_w - 20.0 * s;
                let title_disp = fit_label(&sess.title, title_width, title_fs);
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: title_disp,
                    left: body_x + 10.0 * s,
                    top: ry + 5.0 * s * ui,
                    width: (load_w - 20.0 * s).max(60.0 * s),
                    height: 18.0 * s * ui,
                    font_size: 12.5 * s * ui,
                    color: if is_active_sess {
                        domain.theme.theme.text_accent
                    } else {
                        domain.theme.theme.text_primary
                    },
                    bold: is_active_sess,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                let meta = format!(
                    "{}{} · {} {}",
                    if is_active_sess {
                        lang.pick("현재 대화 · ", "Current · ")
                    } else {
                        ""
                    },
                    sess.model,
                    lang.pick("메시지", "Messages"), sess.messages.len()
                );
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: fit_label(&meta, title_width, 10.5 * s * ui),
                    left: body_x + 10.0 * s,
                    top: ry + 23.0 * s * ui,
                    width: (load_w - 20.0 * s).max(60.0 * s),
                    height: 16.0 * s * ui,
                    font_size: 10.5 * s * ui,
                    color: domain.theme.theme.text_secondary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                ui_frame.hitbox_px(body_x, ry, load_w, row_h, ClickAction::AiLoadSession(idx));

                ui_frame.button_styled(
                    ButtonStyle::Ghost,
                    [
                        body_x + load_w + 4.0 * s,
                        ry + (row_h - 24.0 * s) * 0.5,
                        del_w,
                        24.0 * s,
                        6.0 * s,
                    ],
                    "×",
                    (12.5 * s * ui, domain.theme.theme.text_secondary),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: false,
                    },
                    ClickAction::AiDeleteSession(idx),
                );
            }
        }
        capsules.extend(ui_frame.capsules);
        icons.extend(ui_frame.icons);
        texts.extend(ui_frame.texts);
        hitboxes.extend(ui_frame.hitboxes);
        return;
    }

    let chat_my = ui_cfg.chat_margin_y.clamp(0.0, 48.0) * s;
    let in_pad = (ui_cfg.input_padding.clamp(14.0, 24.0) * s).min(avail_w * 0.06);
    let out_pad = ui_cfg.output_padding.clamp(4.0, 48.0) * s;
    let in_rad = 12.0 * s;

    let has_messages = domain.ai.generating
        || !domain.ai.messages.is_empty()
        || !domain.ai.streaming.trim().is_empty()
        || !domain.ai.error.trim().is_empty()
        || domain.ai.auth_prompt.is_some();
    let has_attachments = !domain.ai.attachments.is_empty();
    // Reserve space for the filename, delivery scope and independent remove target.
    let att_gap = 6.0 * s;
    let att_scale = s * ui.clamp(1.0, 1.25);
    let file_cols = if domain.ai.attachments.len() > 1
        && avail_w - 2.0 * in_pad >= 400.0 * att_scale + att_gap
    {
        2
    } else {
        1
    };
    let file_rows = domain.ai.attachments.len().div_ceil(file_cols);
    let att_h = 24.0 * att_scale;
    let att_stride = att_h + 4.0 * s;
    let att_row_h = file_rows as f32 * att_stride;
    let toolbar_h = 34.0 * s * ui;
    let min_h = in_pad * 1.75 + toolbar_h + 12.0 * s + 28.0 * s * ui;
    use neuzot_ui::shell::ShellMetrics;
    let composer = (ui_cfg.input_h * ui)
        .clamp(ShellMetrics::COMPOSER_MIN, ShellMetrics::COMPOSER_MAX);
    let input_h = (composer * s).max(min_h) + att_row_h;
    let m = ctx.metrics;
    let selector_y = body_y + body_h - m.button;
    let (input_x, input_y, input_w) = (body_x, selector_y - m.tight - input_h, avail_w);

    // Keep the composer and its actions anchored when the first message arrives.
    let input_is_empty = domain.ai.input.text.is_empty() && ime_preedit.is_empty();
    let hero_h = input_y - body_y;
    if !has_messages && hero_h >= 64.0 * s * ui {
        let elapsed = domain.drawer.anim_hero_scramble_epoch.elapsed().as_secs_f32();
        let active = (elapsed - 1.5).max(0.0);
        let words = &ui_cfg.ai_hero_words;
        let looping = ui_cfg.ai_hero_loop_refresh;
        let index = if looping { (active / 5.0) as usize % words.len().max(1) } else { 0 };
        let target = words.get(index).map(String::as_str)
            .filter(|word| !word.trim().is_empty()).unwrap_or("Welcome to the Matrix, Neo.");
        let units = target.chars().map(|ch| if ch.is_ascii() { 0.62 } else { 1.05 }).sum::<f32>();
        let fit = input_w * 0.92 / units.max(1.0);
        let title_fs = (26.0 * s * ui).min(fit).clamp(13.0 * s, 36.0 * s);
        let title = if fit < title_fs { fit_label(target, input_w, title_fs) } else { target.to_owned() };
        let cycle = if looping { active % 5.0 } else { active };
        let progress = if elapsed < 1.5 { 1.0 } else { cycle.min(1.0) };
        let title_h = title_fs * 1.35;
        texts.push(TextItem {
            spans: Vec::new(),
            text: scramble_text(&title, progress, (elapsed * 30.0) as u64 + 1),
            left: input_x,
            top: body_y + (hero_h - title_h) * 0.5
                + (hero_h * 0.12 - 60.0 * s).max(0.0),
            width: input_w,
            height: title_h,
            font_size: title_fs,
            color: domain.theme.theme.text_primary,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
    }
    // Share the outline with the selectors, keeping the editor's hit area unchanged.
    let card_border = pal.card_border;
    ui_frame.surface(
        input_x,
        input_y,
        input_w,
        selector_y + m.button - input_y,
        in_rad,
        1.0 * s,
        pal.card_bg,
        if focused {
            domain.theme.theme.accent
        } else {
            card_border
        },
        0.0,
        0.0,
    );

    let has_sendable = !input_is_empty || has_attachments;
    let input_fs = (ui_cfg.input_font_size * ui).clamp(11.5, 22.0) * s;
    let toolbar_y = input_y + input_h - in_pad * 0.75 - toolbar_h;
    let div_y = toolbar_y - 8.0 * s;
    let att_y = div_y - att_row_h;
    let input_text_left = input_x + in_pad;
    let input_text_top = input_y + in_pad;
    let input_text_w = (input_w - in_pad * 2.0).max(40.0 * s);
    let input_text_h = (att_y - input_text_top - 4.0 * s).max(24.0 * s);
    domain.drawer.active_input_box = Some((
        input_text_left,
        input_text_top,
        input_text_w,
        input_text_h,
        input_fs,
    ));
    let (input_disp, input_cursor_byte) = if input_is_empty {
        let placeholder = if domain.ai.is_waiting_auth_code() {
            lang.pick("인증 코드를 붙여넣고 Enter를 누르세요...", "Paste the code and press Enter").to_string()
        } else {
            lang.pick("메시지를 입력하세요", "Type a message").to_owned()
        };
        (placeholder, 0)
    } else {
        rice_input::format_input_text(&domain.ai.input.text, domain.ai.input.cursor, ime_preedit)
    };
    let (cx, cy) = if input_is_empty {
        domain.ai.input_scroll = 0.0;
        domain.ai.input_scroll_max = 0.0;
        domain.ai.manual_scroll_at = None;
        (0.0, 0.0)
    } else {
        let pos = measurer.measure_cursor_offset(
            &input_disp,
            input_cursor_byte,
            input_text_w,
            100_000.0,
            input_fs,
        );
        let line_h = input_fs * 1.25;
        let lines = measurer.measure_wrapped_line_count(&input_disp, input_text_w, input_fs);
        domain.ai.input_scroll_max = (lines as f32 * line_h - input_text_h).max(0.0);
        let cursor = (domain.ai.input.cursor, domain.ai.input.text.len(), ime_preedit.len());
        if domain.ai.manual_scroll_at != Some(cursor) {
            domain.ai.manual_scroll_at = None;
            domain.ai.input_scroll = domain.ai.input_scroll
                .max(pos.1 + line_h - input_text_h).min(pos.1);
        }
        domain.ai.input_scroll = domain.ai.input_scroll.clamp(0.0, domain.ai.input_scroll_max);
        pos
    };
    let in_scroll = domain.ai.input_scroll;
    ui_frame.scroll_indicator(
        input_x + input_w,
        input_text_top,
        input_text_h,
        ScrollBar::new(
            ScrollTarget::AiInput { preedit_len: ime_preedit.len() },
            domain.ai.input_scroll_max.ceil() as usize,
            input_text_h as usize,
            in_scroll.round() as usize,
        ),
    );
    *desired_ime_rect_ref = Some([
        input_text_left + cx.max(0.0),
        (input_text_top + cy - in_scroll).clamp(input_text_top, input_text_top + input_text_h),
        2.0 * s,
        input_fs * 1.25,
    ]);
    if !input_is_empty
        && let Some((sel_s, sel_e)) = selection_range_for_display(&domain.ai.input, ime_preedit)
    {
        let rects = measurer.measure_selection_range_rects(
            &input_disp,
            input_text_w,
            100_000.0,
            input_fs,
            sel_s,
            sel_e,
        );
        for [rx, ry, rw, rh] in rects {
            let top = (input_text_top + ry - in_scroll).max(input_text_top);
            let bot = (input_text_top + ry - in_scroll + rh).min(input_text_top + input_text_h);
            if bot > top {
                ui_frame.surface(
                    input_text_left + rx - 2.0 * s,
                    top,
                    rw + 4.0 * s,
                    bot - top,
                    3.0 * s,
                    0.0,
                    sel_bg_col,
                    sel_bg_col,
                    0.0,
                    0.0,
                );
            }
        }
    }
    if focused && (cursor_vis || !ime_preedit.is_empty()) {
        let cur_y = input_text_top + cy - in_scroll + input_fs * 0.08;
        let cur_h = input_fs * 1.15;
        if cur_y + cur_h >= input_text_top && cur_y <= input_text_top + input_text_h {
            let clipped_y = cur_y.max(input_text_top);
            let clipped_bot = (cur_y + cur_h).min(input_text_top + input_text_h);
            ui_frame.surface(
                input_text_left + cx,
                clipped_y,
                1.5 * s,
                (clipped_bot - clipped_y).max(2.0 * s),
                0.5 * s,
                0.0,
                cursor_bar_col,
                cursor_bar_col,
                0.0,
                0.0,
            );
        }
    }
    texts.push(TextItem {
        spans: Vec::new(),
        text: input_disp,
        left: input_text_left,
        top: input_text_top - in_scroll,
        width: input_text_w,
        height: 100_000.0,
        font_size: input_fs,
        color: if input_is_empty {
            domain.theme.theme.text_secondary
        } else {
            domain.theme.theme.text_primary
        },
        bold: false,
        align: TextAlign::Left,
        clip_y: Some([input_text_top, input_text_top + input_text_h]),
    });

    // The filename and scope are read-only. Only × removes the attachment.
    if has_attachments {
        let aw = (input_text_w + att_gap) / file_cols as f32 - att_gap;
        let available = aw - att_h - 2.0 * att_gap;
        let att_fs = (11.0 * att_scale).min(available / 14.0).max(11.0 * s);
        let scope_w = 6.4 * att_fs;
        let name_w = (available - scope_w).max(0.0);
        for (aidx, att) in domain.ai.attachments.iter().enumerate() {
            let ax = input_text_left + (aidx % file_cols) as f32 * (aw + att_gap);
            let ay = att_y + (aidx / file_cols) as f32 * att_stride + 2.0 * s;
            let name = super::files_tab::fit_item(&att.label, name_w, att_fs);
            for (text, left, width, color) in [
                (name, ax, name_w, domain.theme.theme.text_primary),
                (att.kind.label(lang).to_owned(), ax + name_w + att_gap, scope_w, domain.theme.theme.text_accent),
            ] {
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text,
                    left,
                    top: ay + (att_h - att_fs * 1.25) * 0.5,
                    width,
                    height: att_fs * 1.35,
                    font_size: att_fs,
                    color,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
            }
            ui_frame.button_styled(
                ButtonStyle::Subtle,
                [ax + aw - att_h, ay, att_h, att_h, 6.0 * s],
                "×",
                (14.0 * att_scale, domain.theme.theme.text_secondary),
                crate::ui::ButtonFlags {
                    active: false,
                    force_hover: false,
                    bold: false,
                },
                ClickAction::AiRemoveAttachment(aidx),
            );
        }
    }

    // 하단 컴포저 툴바: 첨부/명령 버튼, 백엔드·모델 선택기, 추론, 전송
    let btn_h = (toolbar_h * 0.88).clamp(26.0 * s, 42.0 * s);
    let btn_y = toolbar_y + (toolbar_h - btn_h) * 0.5;
    let pill_rad = btn_h * 0.5;
    let accent = domain.theme.theme.accent;
    let sep_col = pal.divider;
    ui_frame.surface(
        input_x + in_pad, selector_y - m.tight * 0.5, input_w - 2.0 * in_pad, s,
        0.0, 0.0, sep_col, [0.0; 4], 0.0, 0.0,
    );

    // 우측 원형 전송/중지 버튼 좌표를 먼저 계산해 좌측 버튼과 겹치지 않게 보장
    let is_auth_inject =
        domain.ai.generating && domain.ai.is_waiting_auth_code() && !input_is_empty;
    let send_h = (toolbar_h * 0.90).clamp(28.0 * s, 42.0 * s);
    let send_w = if is_auth_inject {
        (68.0 * s * ui).clamp(60.0 * s, 84.0 * s)
    } else {
        send_h
    };
    let send_x = input_x + input_w - in_pad - send_w;
    let send_y = toolbar_y + (toolbar_h - send_h) * 0.5;
    let left_limit_x = send_x - 8.0 * s;

    let mut tx = input_text_left - 2.0 * s;

    // 1) 파일 첨부 (Lucide paperclip.svg) 원형 Ghost 아이콘 버튼
    let attach_hov = ui_frame.hover_factor(ClickAction::AiAttachFile, false);
    let attach_fg =
        if domain.drawer.hovered_action == Some(ClickAction::AiAttachFile) || has_attachments {
            domain.theme.theme.text_primary
        } else {
            domain.theme.theme.text_secondary
        };
    ui_frame.surface(
        tx,
        btn_y,
        btn_h,
        btn_h,
        pill_rad,
        0.0,
        [0.0, 0.0, 0.0, 0.0],
        domain.theme.theme.hairline_border,
        0.0,
        attach_hov,
    );
    let tb_icon_sz = m.icon.min(btn_h * 0.54);
    ui_frame.lucide_icon(
        "paperclip",
        attach_fg,
        tx + (btn_h - tb_icon_sz) * 0.5,
        btn_y + (btn_h - tb_icon_sz) * 0.5,
        tb_icon_sz,
    );
    ui_frame.hitbox_px(tx, btn_y, btn_h, btn_h, ClickAction::AiAttachFile);
    if has_attachments {
        let dot_sz = 5.0 * s;
        ui_frame.surface(
            tx + btn_h - dot_sz - 2.5 * s,
            btn_y + 2.5 * s,
            dot_sz,
            dot_sz,
            dot_sz * 0.5,
            0.0,
            accent,
            [0.0; 4],
            0.0,
            0.0,
        );
    }
    tx += btn_h + 2.0 * s;

    // 2) 슬래시 커맨드 팔레트 (Lucide command.svg) 원형 Ghost / 활성 액센트 틴트 버튼
    domain.ai.refresh_slash_query();
    let cmd_open = domain.ai.is_cmd_palette_visible();

    let cmd_fg = if cmd_open {
        domain.theme.theme.text_accent
    } else if domain.drawer.hovered_action == Some(ClickAction::AiToggleCmdPalette) {
        domain.theme.theme.text_primary
    } else {
        domain.theme.theme.text_secondary
    };
    let cmd_icon_sz = tb_icon_sz;
    ui_frame.menu_highlight([tx, btn_y, btn_h, btn_h],
        ClickAction::AiToggleCmdPalette, cmd_open, false, 1.0);
    ui_frame.lucide_icon(
        "command",
        cmd_fg,
        tx + (btn_h - cmd_icon_sz) * 0.5,
        btn_y + (btn_h - cmd_icon_sz) * 0.5,
        cmd_icon_sz,
    );
    ui_frame.hitbox_px(tx, btn_y, btn_h, btn_h, ClickAction::AiToggleCmdPalette);
    tx += btn_h + 6.0 * s;

    let chip_fs = m.label.min(btn_h * 0.46).min(19.0 * s);
    let effort_btn_x = tx;
    let effort_w = (left_limit_x - tx).clamp(0.0, 8.0 * chip_fs);
    let show_effort = matches!(domain.ai.cli_backend.as_str(), "agy" | "codex")
        && (domain.ai.profile.effort(&domain.ai.cli_backend).is_some()
            || !domain
                .ai
                .effort_choices(&domain.ai.cli_backend, &domain.ai.profile)
                .is_empty());
    let effort = format!(
        "{} · {}",
        lang.pick("추론", "Effort"),
        domain
            .ai
            .profile
            .effort(&domain.ai.cli_backend)
            .map_or(lang.pick("자동", "Auto"), |e| effort_label(e, lang))
    );

    // The middle slot stays fixed as its model button changes width.
    use AiSelector::{Model, Permission, Provider, Plugins};
    let provider = backend_display_name(&domain.ai.cli_backend);
    let model = match domain.ai.cli_backend.as_str() {
        "codex" => domain.ai.localized_model_label(lang),
        "agy" => domain.ai.localized_model_label(lang),
        _ => lang.pick("기본 모델", "Default"),
    };
    // Reserve enough room for both labels on narrow drawers without moving the provider.
    let side_w = (input_w * 0.32).min(chip_fs * 11.0);
    let provider_w = side_w - 0.25 * chip_fs;
    let controls_w = side_w.max((input_w * 0.42).min(100.0 * s));
    let model_w = input_w - provider_w - controls_w - 2.0 * m.tight;
    let model_x = input_x + provider_w + m.tight;
    let access_x = model_x + model_w + m.tight;
    let access_w = (controls_w - m.tight) * 0.49;
    let plugins_x = access_x + access_w + m.tight;
    let plugins_w = input_x + input_w - plugins_x;
    for x in [model_x, access_x, plugins_x] {
        ui_frame.surface(x - m.tight * 0.5, selector_y + m.button * 0.28,
            s, m.button * 0.44, s * 0.5, 0.0, sep_col, [0.0; 4], 0.0, 0.0);
    }

    let codex = domain.ai.cli_backend == "codex";
    let write = codex && domain.ai.sandbox == crate::services::ai_backend::CodexSandbox::WorkspaceWrite;
    let toggle = ClickAction::AiSelectSandbox(domain.ai.sandbox.toggled());
    let focused_permission = domain.ai.selector == Some(Permission);
    let hover_permission = codex && ui_frame.is_hovered(toggle) && domain.ai.selector.is_none();
    let access_rect = [access_x, selector_y, access_w, m.button];
    let mut open_selector = None;
    if codex {
        ui_frame.menu_highlight(access_rect, toggle, write, focused_permission, 1.0);
        ui_frame.hitbox_px(access_x, selector_y, access_w, m.button, toggle);
    }
    let track = if codex { (access_w * 0.26).min(23.0 * s) } else { 0.0 };
    let label_w = access_w - track - if codex { 3.0 * s } else { 0.0 };
    let fs = chip_fs.min(label_w / 3.4).max(11.0 * s);
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: if !codex { lang.pick("CLI 관리", "CLI") } else if write { "Write" } else { "Read" }.into(),
        left: access_x, top: selector_y + (m.button - fs * 1.25) * 0.5,
        width: label_w, height: m.button, font_size: fs,
        color: if write { domain.theme.theme.text_accent } else { domain.theme.theme.text_secondary },
        bold: false, align: TextAlign::Center, clip_y: None,
    });
    if codex {
        let track_h = track * 0.58;
        let x = access_x + label_w;
        let y = selector_y + (m.button - track_h) * 0.5;
        let mut tint = if write { accent } else if is_light { [0.0; 4] } else { [1.0; 4] };
        tint[3] = if write { 0.85 } else if is_light { 0.26 } else { 0.15 };
        ui_frame.surface(x, y, track, track_h, track_h * 0.5, 0.0, tint, [0.0; 4], 0.0, 0.0);
        let knob = track_h - 3.0 * s;
        let kx = x + 1.5 * s + if write { track - track_h } else { 0.0 };
        let color = if write && !is_light { [0.02, 0.02, 0.02, 1.0] } else { [1.0; 4] };
        ui_frame.surface(kx, y + 1.5 * s, knob, knob, knob * 0.5, 0.0, color, [0.0; 4], 0.0, 0.0);
    }
    if hover_permission || focused_permission {
        open_selector = Some((Permission, PopoverAnchor::new(access_x, selector_y, access_w, m.button)));
    }
    let plugins_action = ClickAction::AiToggleSelector(Plugins);
    let plugins_open = domain.ai.selector == Some(Plugins);
    ui_frame.menu_button([plugins_x, selector_y, plugins_w, m.button], plugins_action,
        lang.pick("플러그인", "Plugins"), chip_fs.min(plugins_w / 4.15), plugins_open);
    if plugins_open {
        open_selector = Some((Plugins, PopoverAnchor::new(plugins_x, selector_y, plugins_w, m.button)));
    }
    for (x, width, label, kind) in [
        (input_x, provider_w, provider, Some(Provider)),
        (model_x, model_w, model, Some(Model)),
        (effort_btn_x, effort_w, effort.as_str(), None),
    ] {
        let (action, active, y, h) = if let Some(kind) = kind {
            let active = domain.ai.selector == Some(kind);
            (ClickAction::AiToggleSelector(kind), active, selector_y, m.button)
        } else {
            if !show_effort || width < 30.0 * s {
                continue;
            }
            (ClickAction::AiToggleEffortMenu, domain.ai.effort_menu_open, btn_y, btn_h)
        };
        let mut dropdown = Dropdown {
            anchor: PopoverAnchor::new(x, y, width, h),
            action,
            open: active,
            primary: kind == Some(Model),
            fit_content: kind == Some(Model),
        };
        dropdown.draw(&mut ui_frame, measurer, label, chip_fs, m.tight);
        if active && let Some(selector) = kind {
            open_selector = Some((selector, dropdown.anchor));
        }
    }

    // New conversation stays in the header so it cannot be mistaken for deletion.
    let s_hover_f = ui_frame.hover_factor(ClickAction::AiSendOrStop, false);
    let solid_bg = if is_light {
        [0.10, 0.11, 0.13, 0.96]
    } else {
        [0.96, 0.96, 0.97, 0.96]
    };
    let solid_fg = if is_light {
        glyphon::Color::rgb(0xFF, 0xFF, 0xFF)
    } else {
        glyphon::Color::rgb(0x11, 0x12, 0x15)
    };

    if is_auth_inject {
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            solid_bg,
            [0.0; 4],
            0.85,
            s_hover_f,
        );
        let inj_fs = (11.5 * s * ui).clamp(10.5 * s, send_h * 0.44);
        texts.push(TextItem {
            spans: Vec::new(),
            text: lang.pick("코드 전송", "Send code").to_string(),
            left: send_x,
            top: send_y + (send_h - inj_fs * 1.25) * 0.5,
            width: send_w,
            height: send_h,
            font_size: inj_fs,
            color: solid_fg,
            bold: true,
            align: TextAlign::Center,
            clip_y: None,
        });
    } else if domain.ai.generating {
        // 생성 중: 고대비 원형 + Lucide square.svg
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            solid_bg,
            [0.0; 4],
            0.70,
            s_hover_f,
        );
        let sq = (send_h * 0.44).clamp(11.0 * s, 14.0 * s);
        ui_frame.lucide_icon(
            "square",
            solid_fg,
            send_x + (send_w - sq) * 0.5,
            send_y + (send_h - sq) * 0.5,
            sq,
        );
    } else if has_sendable {
        // 입력 있음: 고대비 원형 + Lucide arrow-up.svg
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            solid_bg,
            [0.0; 4],
            if domain.drawer.submit_armed {
                1.0
            } else {
                0.45
            },
            s_hover_f,
        );
        let arr_sz = (send_h * 0.54).clamp(14.0 * s, 22.0 * s);
        ui_frame.lucide_icon(
            "arrow-up",
            solid_fg,
            send_x + (send_w - arr_sz) * 0.5,
            send_y + (send_h - arr_sz) * 0.5,
            arr_sz,
        );
    } else {
        // 입력 비어 있음: 저대비 반투명 원형 + muted Lucide arrow-up.svg
        let idle_bg = if is_light {
            [0.0, 0.0, 0.0, 0.07]
        } else {
            [1.0, 1.0, 1.0, 0.015]
        };
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            idle_bg,
            [0.0; 4],
            0.0,
            s_hover_f * 0.5,
        );
        let arr_sz = (send_h * 0.52).clamp(13.5 * s, 22.0 * s);
        ui_frame.lucide_icon(
            "arrow-up",
            domain.theme.theme.text_secondary,
            send_x + (send_w - arr_sz) * 0.5,
            send_y + (send_h - arr_sz) * 0.5,
            arr_sz,
        );
    }
    ui_frame.hitbox_px(send_x, send_y, send_w, send_h, ClickAction::AiSendOrStop);

    capsules.append(&mut ui_frame.capsules);
    icons.append(&mut ui_frame.icons);
    texts.append(&mut ui_frame.texts);
    hitboxes.append(&mut ui_frame.hitboxes);

    // Liquid Glass 인라인 OAuth 인증 카드 (입력창 바로 위)
    let mut feed_bottom_y = input_y;
    if let Some(auth) = domain.ai.auth_prompt.clone() {
        let auth_pad = 10.0 * s;
        let auth_btn_h = (28.0 * s * ui).clamp(24.0 * s, 34.0 * s);
        let auth_title_fs = (11.5 * s * ui).clamp(10.0 * s, 15.0 * s);
        let auth_hint_fs = (10.5 * s * ui).clamp(9.5 * s, 13.5 * s);
        let auth_h =
            auth_pad * 2.0 + auth_title_fs * 1.3 + auth_hint_fs * 1.25 + 10.0 * s + auth_btn_h;
        let auth_x = input_x;
        let auth_w = input_w;
        let auth_y = (input_y - auth_h - 8.0 * s).max(body_y + 4.0 * s);
        feed_bottom_y = auth_y;

        let mut a_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
            .with_hover_t(domain.drawer.anim_hover_t);
        let mut auth_bg = domain.theme.theme.bg_surface_high;
        auth_bg[3] = auth_bg[3].max(0.92);
        let (status_col, status_title) = match auth.status {
            AuthPromptStatus::WaitingCode => (
                domain.theme.theme.warning,
                format!(
                    "󰌆  {} OAuth · {}",
                    backend_display_name(&domain.ai.cli_backend), lang.pick("인증 대기", "Awaiting sign-in")
                ),
            ),
            AuthPromptStatus::CodeSent => (
                domain.theme.theme.success,
                lang.pick("✓  인증 코드 전송됨", "✓  Code sent").to_string(),
            ),
            AuthPromptStatus::ProcessExited => (
                domain.theme.theme.danger,
                format!(
                    "󰀦  {} {}",
                    backend_display_name(&domain.ai.cli_backend), lang.pick("인증 세션 종료됨", "sign-in ended")
                ),
            ),
        };
        let auth_border = [status_col[0], status_col[1], status_col[2], 0.45];
        a_ui.surface(
            auth_x,
            auth_y,
            auth_w,
            auth_h,
            12.0 * s,
            1.2 * s,
            auth_bg,
            auth_border,
            0.22,
            0.0,
        );

        let dot_sz = 6.5 * s;
        let title_y = auth_y + auth_pad;
        a_ui.surface(
            auth_x + auth_pad,
            title_y + (auth_title_fs * 1.25 - dot_sz) * 0.5,
            dot_sz,
            dot_sz,
            dot_sz * 0.5,
            0.0,
            status_col,
            [0.0; 4],
            0.0,
            0.0,
        );

        let close_sz = 20.0 * s;
        a_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: status_title,
            left: auth_x + auth_pad + dot_sz + 7.0 * s,
            top: title_y,
            width: (auth_w - auth_pad * 2.0 - dot_sz - close_sz - 12.0 * s).max(60.0 * s),
            height: auth_title_fs * 1.35,
            font_size: auth_title_fs,
            color: domain.theme.theme.text_primary,
            bold: true,
            align: TextAlign::Left,
            clip_y: None,
        });

        let close_x = auth_x + auth_w - auth_pad - close_sz;
        let close_y = title_y - 2.0 * s;
        let close_hov = a_ui.hover_factor(ClickAction::AiAuthDismiss, false);
        let close_fg = if domain.drawer.hovered_action == Some(ClickAction::AiAuthDismiss) {
            domain.theme.theme.text_primary
        } else {
            domain.theme.theme.text_secondary
        };
        a_ui.surface(
            close_x,
            close_y,
            close_sz,
            close_sz,
            6.0 * s,
            0.0,
            [0.0, 0.0, 0.0, 0.0],
            domain.theme.theme.hairline_border,
            0.0,
            close_hov,
        );
        let x_sz = (12.5 * s).clamp(11.0 * s, close_sz * 0.68);
        a_ui.lucide_icon(
            "x",
            close_fg,
            close_x + (close_sz - x_sz) * 0.5,
            close_y + (close_sz - x_sz) * 0.5,
            x_sz,
        );
        a_ui.hitbox_px(
            close_x,
            close_y,
            close_sz,
            close_sz,
            ClickAction::AiAuthDismiss,
        );

        let hint_y = title_y + auth_title_fs * 1.3 + 2.0 * s;
        a_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: lang.pick(&auth.hint, match auth.status {
                AuthPromptStatus::WaitingCode if auth.url.is_some() => "Sign in, then paste your code.",
                AuthPromptStatus::WaitingCode => "Paste the code and press Enter.",
                AuthPromptStatus::CodeSent => "Waiting for a response…",
                AuthPromptStatus::ProcessExited => "Finish signing in from the terminal.",
            }).into(),
            left: auth_x + auth_pad,
            top: hint_y,
            width: (auth_w - auth_pad * 2.0).max(60.0 * s),
            height: auth_hint_fs * 1.35,
            font_size: auth_hint_fs,
            color: domain.theme.theme.text_secondary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });

        let btn_y = auth_y + auth_h - auth_pad - auth_btn_h;
        let btn_fs = (11.0 * s * ui).clamp(9.8 * s, auth_btn_h * 0.46);
        let btn_gap = 6.0 * s;
        let auth_ic_sz = (13.0 * s * ui).clamp(11.5 * s, auth_btn_h * 0.52);
        let mut bx = auth_x + auth_pad;
        let max_right = auth_x + auth_w - auth_pad;

        let draw_auth_btn = |a_ui: &mut UiFrame<'_>,
                             style: ButtonStyle,
                             x: f32,
                             y: f32,
                             w: f32,
                             h: f32,
                             icon_name: &'static str,
                             label: &str,
                             bold: bool,
                             action: ClickAction| {
            let active = matches!(style, ButtonStyle::Primary);
            let fg = if active {
                if is_light {
                    glyphon::Color::rgb(0xFF, 0xFF, 0xFF)
                } else {
                    glyphon::Color::rgb(0x11, 0x12, 0x15)
                }
            } else {
                domain.theme.theme.text_primary
            };
            a_ui.button_styled(
                style,
                [x, y, w, h, 8.0 * s],
                "",
                (btn_fs, fg),
                crate::ui::ButtonFlags {
                    active,
                    force_hover: false,
                    bold,
                },
                action,
            );
            let pad_l = 10.0 * s;
            a_ui.lucide_icon(
                icon_name,
                fg,
                x + pad_l,
                y + (h - auth_ic_sz) * 0.5,
                auth_ic_sz,
            );
            let txt_x = x + pad_l + auth_ic_sz + 5.0 * s;
            a_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: label.to_string(),
                left: txt_x,
                top: y + (h - btn_fs * 1.25) * 0.5,
                width: (x + w - txt_x - 6.0 * s).max(20.0 * s),
                height: h,
                font_size: btn_fs,
                color: fg,
                bold,
                align: TextAlign::Left,
                clip_y: None,
            });
        };

        if auth.url.is_some() {
            let lbl = lang.pick("로그인 열기", "Log in");
            let bw = (lbl.chars().count() as f32 * btn_fs * 0.90 + auth_ic_sz + 24.0 * s)
                .clamp(92.0 * s, 148.0 * s);
            if bx + bw <= max_right {
                draw_auth_btn(
                    &mut a_ui,
                    ButtonStyle::Secondary,
                    bx,
                    btn_y,
                    bw,
                    auth_btn_h,
                    "globe",
                    lbl,
                    false,
                    ClickAction::AiAuthOpenUrl,
                );
                bx += bw + btn_gap;
            }
        }

        let can_inject = domain.ai.generating && auth.status != AuthPromptStatus::ProcessExited;
        if can_inject {
            let lbl = lang.pick("클립보드 주입", "Paste code");
            let bw = (lbl.chars().count() as f32 * btn_fs * 0.90 + auth_ic_sz + 26.0 * s)
                .clamp(104.0 * s, 166.0 * s);
            if bx + bw <= max_right {
                draw_auth_btn(
                    &mut a_ui,
                    ButtonStyle::Primary,
                    bx,
                    btn_y,
                    bw,
                    auth_btn_h,
                    "clipboard-paste",
                    lbl,
                    true,
                    ClickAction::AiAuthInjectClipboard,
                );
                bx += bw + btn_gap;
            }
        }

        let term_lbl = lang.pick("터미널 로그인", "Terminal login");
        let term_bw = (term_lbl.chars().count() as f32 * btn_fs * 0.90 + auth_ic_sz + 24.0 * s)
            .clamp(98.0 * s, 158.0 * s)
            .min((max_right - bx).max(70.0 * s));
        if bx + 48.0 * s <= max_right {
            let term_style = if auth.status == AuthPromptStatus::ProcessExited {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Subtle
            };
            draw_auth_btn(
                &mut a_ui,
                term_style,
                bx,
                btn_y,
                term_bw,
                auth_btn_h,
                "terminal",
                term_lbl,
                auth.status == AuthPromptStatus::ProcessExited,
                ClickAction::AiAuthOpenTerminal,
            );
        }

        capsules.extend(a_ui.capsules);
        icons.extend(a_ui.icons);
        texts.extend(a_ui.texts);
        hitboxes.extend(a_ui.hitboxes);
    }

    // 하단 플로팅 [Neon 4.0]  Thinking  • • • 필 (Animated AI Chat Thinking indicator)
    if domain.ai.generating && domain.ai.auth_prompt.is_none() {
        let model_badge = domain.ai.conversation_model.as_deref()
            .unwrap_or_else(|| domain.ai.localized_model_label(lang));
        let pill_h = 30.0 * s * ui;
        let pill_fs = 11.5 * s * ui;
        let badge_fs = 9.5 * s * ui;
        let badge_w =
            (model_badge.chars().count() as f32 * badge_fs * 0.62 + 14.0 * s).max(52.0 * s);
        let badge_h = 18.0 * s * ui;
        let pill_w = (badge_w + 124.0 * s * ui).min(input_w);
        let pill_x = input_x + (input_w - pill_w) * 0.5;
        let pill_y = input_y - pill_h - 10.0 * s;
        feed_bottom_y = pill_y;
        let mut p_ui = UiFrame::new(s, &domain.theme.theme, None);
        let mut pill_bg = domain.theme.theme.bg_surface_high;
        pill_bg[3] = pill_bg[3].max(0.92);
        p_ui.surface(
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_h * 0.5,
            1.4 * s,
            pill_bg,
            card_border,
            0.15,
            0.0,
        );
        let bx = pill_x + 8.0 * s;
        let by = pill_y + (pill_h - badge_h) * 0.5;
        p_ui.surface(
            bx,
            by,
            badge_w,
            badge_h,
            badge_h * 0.5,
            0.0,
            domain.theme.theme.bg_elevated,
            [0.0; 4],
            0.0,
            0.0,
        );
        p_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: model_badge.to_string(),
            left: bx,
            top: by + (badge_h - badge_fs * 1.25) * 0.5,
            width: badge_w,
            height: badge_h,
            font_size: badge_fs,
            color: domain.theme.theme.text_primary,
            bold: true,
            align: TextAlign::Center,
            clip_y: None,
        });
        p_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: "Thinking".to_string(),
            left: bx + badge_w + 8.0 * s,
            top: pill_y + (pill_h - pill_fs * 1.25) * 0.5,
            width: 62.0 * s * ui,
            height: pill_h,
            font_size: pill_fs,
            color: domain.theme.theme.text_secondary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });
        let dot_sz = 4.2 * s;
        let dot_gap = 4.0 * s;
        let dx0 = pill_x + pill_w - 14.0 * s - (dot_sz * 3.0 + dot_gap * 2.0);
        let clk = domain.drawer.anim_clock * 6.5;
        for i in 0..3 {
            let phase = (i as f32) * 0.85;
            let wave = (0.5 + 0.5 * (clk - phase).sin()).powi(2);
            let dy = pill_y + (pill_h - dot_sz) * 0.5 - wave * 3.0 * s;
            p_ui.surface(
                dx0 + (i as f32) * (dot_sz + dot_gap),
                dy,
                dot_sz,
                dot_sz,
                dot_sz * 0.5,
                0.0,
                [accent[0], accent[1], accent[2], 0.35 + 0.65 * wave],
                [0.0; 4],
                0.0,
                0.0,
            );
        }
        capsules.extend(p_ui.capsules);
        texts.extend(p_ui.texts);
    }

    let feed_y = body_y;
    let feed_h = (feed_bottom_y - chat_my - feed_y).max(60.0 * s);
    let out_fs = domain.theme.ui_config.output_font_size * s * ui;
    let line_h = out_fs * 1.25;

    domain.ai.sync_md_cache();

    struct ChatCard {
        msg_idx: Option<usize>,
        is_user: bool,
        is_error: bool,
        is_streaming_card: bool,
        use_last_msg_fade: bool,
        header: String,
        body: String,
        md_blocks: Option<Vec<MdBlock>>,
    }
    let ai_label = domain.ai.conversation_model.clone()
        .unwrap_or_else(|| domain.ai.localized_model_label(lang).into());
    let last_msg_idx = domain.ai.messages.len().checked_sub(1);
    let mut cards: Vec<ChatCard> = Vec::new();
    for (idx, m) in domain.ai.messages.iter().enumerate() {
        let md_blocks = if m.is_user {
            None
        } else {
            domain.ai.md_cache.get(idx).and_then(|c| c.clone())
        };
        let use_last_msg_fade = !m.is_user
            && !domain.ai.generating
            && last_msg_idx == Some(idx)
            && !domain.ai.last_msg_marks.is_empty();
        cards.push(ChatCard {
            msg_idx: if m.is_user { None } else { Some(idx) },
            is_user: m.is_user,
            is_error: false,
            is_streaming_card: false,
            use_last_msg_fade,
            header: if m.is_user {
                String::new()
            } else {
                m.meta
                    .as_ref()
                    .and_then(|meta| meta.report.as_ref().map(|r| r.summary(&meta.route, lang)))
                    .unwrap_or_else(|| m.model.clone().unwrap_or_else(|| ai_label.clone()))
            },
            body: m.body().trim().to_string(),
            md_blocks,
        });
    }
    if domain.ai.generating || !domain.ai.streaming.trim().is_empty() {
        let body = if domain.ai.streaming.trim().is_empty() {
            lang.pick("응답 생성 중...", "Generating…").to_string()
        } else {
            domain.ai.streaming.trim().to_string()
        };
        let md_blocks = Some(parse_markdown_streaming(&body, true));
        cards.push(ChatCard {
            msg_idx: None,
            is_user: false,
            is_error: false,
            is_streaming_card: true,
            use_last_msg_fade: false,
            header: if domain.ai.generating {
                format!("{ai_label} · {}", lang.pick("생성 중", "Generating"))
            } else {
                ai_label.clone()
            },
            body,
            md_blocks,
        });
    }
    if !domain.ai.error.trim().is_empty() {
        let failed = last_msg_idx.filter(|i| {
            let m = &domain.ai.messages[*i];
            m.is_user
                && m.meta
                    .as_ref()
                    .is_some_and(|meta| meta.incomplete && meta.report.is_some())
        });
        cards.push(ChatCard {
            msg_idx: failed,
            is_user: false,
            is_error: true,
            is_streaming_card: false,
            use_last_msg_fade: false,
            header: failed
                .and_then(|i| domain.ai.messages[i].meta.as_ref())
                .and_then(|meta| meta.report.as_ref().map(|r| r.summary(&meta.route, lang)))
                .unwrap_or_else(|| lang.pick("󰀦 오류", "󰀦 Error").to_string()),
            body: domain.ai.error.trim().to_string(),
            md_blocks: None,
        });
    }

    let copy_active_now = domain
        .drawer
        .copied_feedback_until
        .is_some_and(|u| std::time::Instant::now() < u);

    if !cards.is_empty() {
        let feed_inner_x = body_x + out_pad;
        let feed_inner_w = (avail_w - out_pad * 2.0).max(60.0 * s);
        let feed_col_w = feed_inner_w.min(ui_cfg.feed_max_width.clamp(200.0, 4000.0) * s);
        let feed_col_x =
            feed_inner_x + (feed_inner_w - feed_col_w) * ui_cfg.feed_align.clamp(0.0, 1.0);
        let ai_right_pad = (feed_col_w * 0.05).clamp(16.0 * s, 24.0 * s);
        let user_pad_x = 13.0 * s;
        let user_pad_y = 9.0 * s;
        let err_pad = 12.0 * s;
        let ai_header_h = (out_fs * 1.35).max(20.0 * s);
        let max_user_w = (feed_col_w * ui_cfg.user_bubble_ratio.clamp(0.3, 1.0))
            .max(120.0 * s)
            .min(feed_col_w);
        let max_user_text_w = (max_user_w - user_pad_x * 2.0).max(40.0 * s);

        let gap_between = |prev_is_user: bool, next_is_user: bool| -> f32 {
            if prev_is_user == next_is_user {
                6.0 * s
            } else if prev_is_user && !next_is_user {
                10.0 * s
            } else {
                18.0 * s
            }
        };

        struct CardLayout {
            x: f32,
            w: f32,
            h: f32,
            body_left: f32,
            body_top_off: f32,
            body_w: f32,
            body_bot_pad: f32,
        }

        let mut layouts: Vec<CardLayout> = Vec::with_capacity(cards.len());
        let mut total_content_h = 0.0_f32;
        for (i, c) in cards.iter().enumerate() {
            let layout = if c.is_user {
                let mut nat_w = 0.0_f32;
                for line in c.body.split('\n') {
                    if line.is_empty() {
                        continue;
                    }
                    let lw = measurer
                        .measure_cursor_offset(line, line.len(), 100_000.0, 100_000.0, out_fs)
                        .0;
                    if lw > nat_w {
                        nat_w = lw;
                    }
                    if nat_w >= max_user_text_w {
                        nat_w = max_user_text_w;
                        break;
                    }
                }
                let text_w = (nat_w + 4.0 * s).clamp(26.0 * s, max_user_text_w);
                let cw = (text_w + user_pad_x * 2.0).clamp(52.0 * s, max_user_w);
                let cx = feed_col_x + feed_col_w - cw;
                let lines = measurer
                    .measure_wrapped_line_count(&c.body, text_w, out_fs)
                    .max(1);
                let body_h_est = (lines as f32) * line_h;
                let ch = user_pad_y * 2.0 + body_h_est;
                CardLayout {
                    x: cx,
                    w: cw,
                    h: ch,
                    body_left: cx + user_pad_x,
                    body_top_off: user_pad_y,
                    body_w: text_w,
                    body_bot_pad: user_pad_y * 0.8,
                }
            } else if c.is_error {
                let text_w = (feed_col_w - err_pad * 2.0).max(40.0 * s);
                let n = estimate_wrapped_lines(&c.body, text_w, out_fs);
                let body_h_est = (n as f32) * line_h;
                let ch = err_pad * 1.5 + ai_header_h + body_h_est + 4.0 * s;
                CardLayout {
                    x: feed_col_x,
                    w: feed_col_w,
                    h: ch,
                    body_left: feed_col_x + err_pad,
                    body_top_off: err_pad * 0.75 + ai_header_h,
                    body_w: text_w,
                    body_bot_pad: err_pad * 0.6,
                }
            } else {
                let ai_col_w = (feed_col_w - ai_right_pad).max(60.0 * s);
                let body_left = feed_col_x + 4.0 * s;
                let text_w = (ai_col_w - 4.0 * s).max(40.0 * s);
                let body_h_est = if let Some(blocks) = &c.md_blocks {
                    measure_markdown_height(
                        &domain.theme.theme,
                        blocks,
                        text_w,
                        out_fs,
                        s,
                        measurer,
                    )
                } else {
                    let n = measurer
                        .measure_wrapped_line_count(&c.body, text_w, out_fs)
                        .max(1);
                    (n as f32) * line_h
                };
                let ch = ai_header_h + 4.0 * s + body_h_est + 2.0 * s;
                CardLayout {
                    x: feed_col_x,
                    w: ai_col_w,
                    h: ch,
                    body_left,
                    body_top_off: ai_header_h + 4.0 * s,
                    body_w: text_w,
                    body_bot_pad: 2.0 * s,
                }
            };
            total_content_h += layout.h;
            if i + 1 < cards.len() {
                total_content_h += gap_between(c.is_user, cards[i + 1].is_user);
            }
            layouts.push(layout);
        }

        let view_h = (feed_h - out_pad * 2.0).max(40.0 * s);
        let max_scroll_px = (total_content_h - view_h).max(0.0);
        let max_scroll_steps = (max_scroll_px / line_h).ceil() as usize;
        let clamped_scroll = domain.ai.scroll.min(max_scroll_steps);
        domain.ai.scroll = clamped_scroll;

        let scroll_px = domain.drawer.anim_ai_scroll_px.min(max_scroll_px);
        let mut cur_y = feed_y + out_pad + (view_h - total_content_h).min(0.0) + scroll_px;
        let clip_top = feed_y + out_pad * 0.5;
        let clip_bottom = feed_y + feed_h - out_pad * 0.5;

        // Whisper-soft Raycast translucent user bubble (zero border box clutter)
        let user_bg = if is_light {
            [0.0, 0.0, 0.0, 0.055]
        } else {
            [1.0, 1.0, 1.0, 0.068]
        };
        let user_border = [0.0, 0.0, 0.0, 0.0];
        let turn_div_col = if is_light {
            [0.0, 0.0, 0.0, 0.06]
        } else {
            [1.0, 1.0, 1.0, 0.06]
        };

        let mut card_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
            .with_hover_t(domain.drawer.anim_hover_t);
        let card_roles: Vec<bool> = cards.iter().map(|c| c.is_user).collect();
        for (card_idx, (c, lay)) in cards.into_iter().zip(layouts).enumerate() {
            let card_top = cur_y;
            let card_bottom = cur_y + lay.h;
            let next_gap = if card_idx + 1 < card_roles.len() {
                gap_between(c.is_user, card_roles[card_idx + 1])
            } else {
                0.0
            };
            cur_y += lay.h + next_gap;

            // 대화 턴 전환(AI -> 다음 You) 사이 미세 1px 헤어라인 디바이더
            if card_idx > 0 && c.is_user && !card_roles[card_idx - 1] {
                let div_y_turn = card_top - 9.0 * s;
                if div_y_turn >= clip_top && div_y_turn <= clip_bottom {
                    capsules.push(CapsuleInstance {
                        rect: [feed_col_x, div_y_turn, feed_col_w, 1.0 * s],
                        params: [0.0, 0.0, 0.0, 0.0],
                        bg_color: turn_div_col,
                        border_color: [0.0; 4],
                        accent_color: [0.0; 4],
                    });
                }
            }

            if card_bottom < clip_top || card_top > clip_bottom {
                continue;
            }
            let draw_top = card_top.max(clip_top);
            let draw_bottom = card_bottom.min(clip_bottom);
            let draw_h = draw_bottom - draw_top;
            if draw_h < 6.0 * s {
                continue;
            }

            let cx = lay.x;
            let cw = lay.w;
            if c.is_error {
                let d = domain.theme.theme.danger;
                capsules.push(CapsuleInstance {
                    rect: [cx, draw_top, cw, draw_h],
                    params: [12.0 * s, ui_frame.border_w, 0.35, 0.0],
                    bg_color: [d[0], d[1], d[2], 0.14],
                    border_color: domain.theme.theme.hairline_border,
                    accent_color: d,
                });

                let head_fs = (out_fs * 0.86).max(10.0 * s);
                let head_y = card_top + err_pad * 0.75;
                if head_y + ai_header_h > clip_top && head_y < clip_bottom {
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: c.header,
                        left: cx + err_pad,
                        top: head_y,
                        width: (cw - err_pad * 2.0).max(40.0 * s),
                        height: ai_header_h,
                        font_size: head_fs,
                        color: domain.theme.theme.text_danger,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
            } else if c.is_user {
                // 우측 플로팅 Liquid Glass 유리 버블 (헤더 생략)
                capsules.push(CapsuleInstance {
                    rect: [cx, draw_top, cw, draw_h],
                    params: [14.0 * s, 1.0 * s, 0.0, 0.0],
                    bg_color: user_bg,
                    border_color: user_border,
                    accent_color: accent,
                });
            } else {
                // 좌측 보더리스 에디토리얼 AI 응답 (배경 박스 없음 + ✦ 원형 배지 + 모델명 + 우측 복사 버튼)
                let head_fs = (out_fs * 0.84).max(10.0 * s);
                let head_y = card_top;
                if head_y + ai_header_h > clip_top && head_y < clip_bottom {
                    let badge_sz = 18.0 * s;
                    let badge_y = head_y + (ai_header_h - badge_sz) * 0.5;
                    if badge_y >= clip_top && badge_y + badge_sz <= clip_bottom {
                        capsules.push(CapsuleInstance {
                            rect: [cx, badge_y, badge_sz, badge_sz],
                            params: [badge_sz * 0.5, 1.0 * s, 0.0, 0.0],
                            bg_color: [accent[0], accent[1], accent[2], 0.16],
                            border_color: [accent[0], accent[1], accent[2], 0.35],
                            accent_color: accent,
                        });
                        let star_sz = 11.5 * s;
                        icons.push(IconItem::lucide(
                            "sparkles",
                            domain.theme.theme.text_accent,
                            cx + (badge_sz - star_sz) * 0.5,
                            badge_y + (badge_sz - star_sz) * 0.5,
                            star_sz,
                        ));
                    }
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: c.header,
                        left: cx + badge_sz + 7.0 * s,
                        top: head_y + (ai_header_h - head_fs * 1.25) * 0.5,
                        width: (cw - badge_sz - 44.0 * s).max(40.0 * s),
                        height: ai_header_h,
                        font_size: head_fs,
                        color: domain.theme.theme.text_secondary,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }

                if let Some(m_idx) = c.msg_idx {
                    if domain.ai.messages[m_idx]
                        .meta
                        .as_ref()
                        .is_some_and(|m| m.report.is_some())
                        && head_y >= clip_top
                        && head_y + ai_header_h <= clip_bottom
                    {
                        card_ui.hitbox_px(
                            cx,
                            head_y,
                            (cw - 36.0 * s).max(0.0),
                            ai_header_h,
                            ClickAction::Request(crate::state::request::Action::ChatInfo(m_idx)),
                        );
                    }
                    let is_copied = copy_active_now && domain.drawer.copied_msg_idx == Some(m_idx);
                    let cp_sz = (ai_header_h + 2.0 * s).clamp(20.0 * s, 26.0 * s);
                    let cp_x = cx + cw - cp_sz;
                    let cp_y = card_top + (ai_header_h - cp_sz) * 0.5;
                    if !c.is_error && cp_y >= clip_top && cp_y + cp_sz <= clip_bottom {
                        let cp_t = if is_copied {
                            domain.drawer.anim_copy_t.max(0.01)
                        } else {
                            0.0
                        };
                        card_ui.animated_copy_button(
                            cp_x,
                            cp_y,
                            cp_sz,
                            cp_t,
                            ClickAction::CopyAiMessage(m_idx),
                        );
                    }
                }
            }

            let body_top = card_top + lay.body_top_off;
            let body_full_h = (card_bottom - body_top - lay.body_bot_pad).max(12.0 * s);
            if body_top + body_full_h > clip_top && body_top < clip_bottom {
                let body_left = lay.body_left;
                let body_w = lay.body_w;
                if let Some(blocks) = &c.md_blocks {
                    let fade_marks = if c.is_streaming_card {
                        Some(domain.ai.stream_marks.as_slice())
                    } else if c.use_last_msg_fade {
                        Some(domain.ai.last_msg_marks.as_slice())
                    } else {
                        None
                    };
                    let copied_cb = if copy_active_now {
                        domain.drawer.copied_code_block
                    } else {
                        None
                    };
                    render_markdown_blocks(
                        &domain.theme.theme,
                        blocks,
                        body_left,
                        body_top,
                        body_w,
                        out_fs,
                        s,
                        clip_top,
                        clip_bottom,
                        card_idx,
                        c.msg_idx.map(|idx| (idx, lang)),
                        copied_cb,
                        domain.drawer.anim_copy_t,
                        domain.drawer.hovered_action,
                        domain.drawer.anim_hover_t,
                        domain.drawer.output_sel,
                        fade_marks,
                        measurer,
                        &mut *capsules,
                        &mut *icons,
                        &mut *texts,
                        &mut *hitboxes,
                        &mut domain.drawer.output_text_boxes,
                    );
                } else {
                    let plain_box_id = (card_idx + 1) * 10_000;
                    domain.drawer.output_text_boxes.push(OutputTextBox {
                        card_idx: plain_box_id,
                        text: c.body.clone(),
                        left: body_left,
                        top: body_top,
                        width: body_w,
                        bottom: card_bottom - lay.body_bot_pad,
                        font_size: out_fs,
                        clip_top,
                        clip_bottom,
                    });
                    if let Some((sel_s, sel_e)) = domain
                        .drawer
                        .output_sel
                        .and_then(|sel| sel.range_for_box(plain_box_id, c.body.len()))
                    {
                        let rects = measurer.measure_selection_range_rects(
                            &c.body, body_w, 100_000.0, out_fs, sel_s, sel_e,
                        );
                        let sel_col = [
                            domain.theme.theme.accent[0],
                            domain.theme.theme.accent[1],
                            domain.theme.theme.accent[2],
                            0.32,
                        ];
                        for [rx, ry, rw, rh] in rects {
                            let top = (body_top + ry).max(clip_top);
                            let bot = (body_top + ry + rh).min(clip_bottom);
                            if bot > top {
                                capsules.push(CapsuleInstance {
                                    rect: [body_left + rx - 2.0 * s, top, rw + 4.0 * s, bot - top],
                                    params: [3.0 * s, 0.0, 0.0, 0.0],
                                    bg_color: sel_col,
                                    border_color: [0.0; 4],
                                    accent_color: [0.0; 4],
                                });
                            }
                        }
                    }
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: c.body,
                        left: body_left,
                        top: body_top,
                        width: body_w,
                        height: body_full_h,
                        font_size: out_fs,
                        color: domain.theme.theme.text_primary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
            }
        }

        let vis_steps = ((view_h / line_h).floor() as usize).max(1);
        let top_offset = max_scroll_steps.saturating_sub(clamped_scroll);
        card_ui.scroll_indicator(
            body_x + avail_w,
            feed_y,
            feed_h,
            ScrollBar::new(ScrollTarget::AiFeed, max_scroll_steps, vis_steps, top_offset),
        );
        capsules.extend(card_ui.capsules);
        icons.extend(card_ui.icons);
        texts.extend(card_ui.texts);
        hitboxes.extend(card_ui.hitboxes);
    }

    // 슬래시 커맨드 팔레트 팝오버 (PopoverList 상속 + 오버레이 패스)
    let cmd_t = domain.drawer.menu_progress(ClickAction::AiToggleCmdPalette);
    if cmd_open || cmd_t > 0.01 {
        let filtered_cmds = domain.ai.palette_actions().collect::<Vec<_>>();
        let sel_row = domain.ai.cmd_palette_selected.min(filtered_cmds.len().saturating_sub(1));
        let popover = CommandPalettePopover {
            lang,
            anchor: PopoverAnchor::new(input_x, input_y, input_w, input_h),
            ai: &domain.ai,
            filtered: &filtered_cmds,
            selected_row: sel_row,
        };
        let mut pop_ctx = PopoverRenderCtx {
            progress: cmd_t.max(0.02),
            interactive: cmd_open,
            theme: &domain.theme.theme,
            scale: s,
            ui,
            bounds_w: ctx.panel_w,
            bounds_h: ctx.panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules: ctx.overlay_capsules,
            overlay_icons: ctx.overlay_icons,
            overlay_texts: ctx.overlay_texts,
            hitboxes,
        };
        popover.render_measured(&mut pop_ctx, Some(measurer));
    }

    if let Some((selector, anchor)) = open_selector {
        let popover = SelectorPopover {
            lang,
            anchor, selector, ai: &domain.ai,
            column: [input_x, input_x + input_w],
        };
        let mut pop_ctx = PopoverRenderCtx {
            progress: if hover_permission { 1.0 } else {
                domain.drawer.menu_progress(ClickAction::AiToggleSelector(selector)).max(0.02)
            },
            interactive: selector != Permission,
            theme: &domain.theme.theme,
            scale: s,
            ui,
            bounds_w: ctx.panel_w,
            bounds_h: ctx.panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules: ctx.overlay_capsules,
            overlay_icons: ctx.overlay_icons,
            overlay_texts: ctx.overlay_texts,
            hitboxes,
        };
        popover.render_measured(&mut pop_ctx, Some(measurer));
    }

    // 추론 깊이(Effort) 선택 드롭다운 (PopoverList 상속 + Auto 배치 + 오버레이 패스)
    if show_effort && domain.ai.effort_menu_open {
        let popover = EffortPopover {
            lang,
            anchor: PopoverAnchor::new(effort_btn_x, btn_y, effort_w, btn_h),
            ai: &domain.ai,
        };
        let mut pop_ctx = PopoverRenderCtx {
            progress: domain.drawer.menu_progress(ClickAction::AiToggleEffortMenu).max(0.02),
            interactive: true,
            theme: &domain.theme.theme,
            scale: s,
            ui,
            bounds_w: ctx.panel_w,
            bounds_h: ctx.panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules: ctx.overlay_capsules,
            overlay_icons: ctx.overlay_icons,
            overlay_texts: ctx.overlay_texts,
            hitboxes,
        };
        popover.render(&mut pop_ctx);
    }
}
