//! Raycast-inspired 3-zone Omni-Locus & Spaces UI scene builder.
//!
//! Pure layout function: emits `DrawerScene` (`capsules`, `icons`, `texts`,
//! `overlay_*`, `hitboxes`, `desired_ime_rect`) with zero Wayland/wgpu coupling.

use glyphon::Color as TextColor;

use crate::apps::resolve_icon_path;
use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::state::DomainState;
use crate::state::locus_state::{
    ActionPanelMode, LocusCommandId, LocusItem, LocusRow, LocusScope, LocusState, QueryPrefix,
    command_def, downloads_title,
};
use crate::theme;
use crate::ui::layout::DrawerScene;
use crate::ui::{ClickAction, HitBox, TextMeasurer, selection_range_for_display};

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

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars <= 1 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

// Preserve the distinguishing suffix of long document titles, e.g. branch
// names, and keep embedded line breaks out of the single-line title.
fn window_title(title: &str, app: &str, max_chars: usize) -> String {
    let title = if title.trim().is_empty() { app } else { title };
    let line = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let len = line.chars().count();
    if len <= max_chars || max_chars < 5 {
        return truncate_chars(&line, max_chars);
    }
    let tail = max_chars / 3;
    line.chars().take(max_chars - tail - 1)
        .chain(['…'])
        .chain(line.chars().skip(len - tail))
        .collect()
}

fn mime_lucide_icon(mime: &str, path: &str) -> &'static str {
    let lower = mime.to_ascii_lowercase();
    if lower.contains("html") || lower.contains("url") {
        "globe"
    } else if lower.contains("shellscript")
        || path.ends_with(".sh")
        || path.ends_with(".rs")
        || path.ends_with(".toml")
    {
        "terminal"
    } else if lower.contains("markdown") || path.ends_with(".md") {
        "sparkles"
    } else {
        "paperclip"
    }
}

fn cmd_lucide_icon(id: LocusCommandId) -> &'static str {
    match id {
        LocusCommandId::CreateSpace => "sparkles",
        LocusCommandId::OpenControlCenter => "sliders-horizontal",
        LocusCommandId::OpenShortcuts => "keyboard",
        LocusCommandId::GarbageCollect => "trash",
        LocusCommandId::ToggleTheme => "sliders-horizontal",
        LocusCommandId::OpenDrawer => "panel-right",
        LocusCommandId::OpenClipboard => "copy",
    }
}

fn draw_keycap(
    capsules: &mut Vec<CapsuleInstance>,
    texts: &mut Vec<TextItem>,
    label: &str,
    [right_x, center_y, s]: [f32; 3],
    is_light: bool,
    text_col: TextColor,
    accent: [f32; 4],
) -> f32 {
    let fs = 10.5 * s;
    let char_w = label.chars().count() as f32 * 6.8 * s;
    let kw = (char_w + 11.0 * s).max(20.0 * s);
    let kh = 20.0 * s;
    let kx = right_x - kw;
    let ky = center_y - kh * 0.5;
    let bg = if is_light {
        [0.0, 0.0, 0.0, 0.03]
    } else {
        [1.0, 1.0, 1.0, 0.010]
    };
    let bd = if is_light {
        [0.0, 0.0, 0.0, 0.14]
    } else {
        [1.0, 1.0, 1.0, 0.035]
    };
    push_rect(capsules, [kx, ky, kw, kh], 5.0 * s, 1.0 * s, bg, bd, accent);
    push_text(
        texts,
        label,
        [kx, ky + (kh - fs * 1.25) * 0.5, kw, kh],
        (fs, text_col),
        false,
        TextAlign::Center,
        None,
    );
    kx
}

pub(crate) fn build_locus_scene(
    domain: &mut DomainState,
    (surface_w, surface_h): (u32, u32),
    scale: i32,
    hovered_action: Option<ClickAction>,
    cursor_visible: bool,
    ime_preedit: &str,
    measurer: &mut dyn TextMeasurer,
) -> DrawerScene {
    let lang = domain.theme.ui_config.language;
    let phys_s = scale.max(1) as f32;
    let ui = (domain.drawer.font_size / 13.0).clamp(1.0, 1.65);
    let s = phys_s * ui;
    let w = (surface_w as f32) * phys_s;
    let h = (surface_h as f32) * phys_s;
    let is_light = domain.theme.theme.is_light > 0.5;
    let accent = domain.theme.theme.accent;
    let text_pri = domain.theme.theme.text_primary;
    let text_sec = domain.theme.theme.text_secondary;
    let text_acc = domain.theme.theme.text_accent;

    let mut capsules = Vec::new();
    let mut icons: Vec<IconItem> = Vec::new();
    let mut texts = Vec::new();
    let mut overlay_capsules = Vec::new();
    let mut overlay_icons: Vec<IconItem> = Vec::new();
    let mut overlay_texts = Vec::new();
    let mut hitboxes = Vec::new();
    let mut desired_ime_rect: Option<[f32; 4]> = None;

    // Keep the underlying drawer text from competing with search results.
    let pal = neuzot_ui::GlassPalette::for_mode(is_light);
    let bg_main = if is_light {
        [0.92, 0.92, 0.94, 0.99]
    } else {
        [
            pal.surface_main[0],
            pal.surface_main[1],
            pal.surface_main[2],
            0.99,
        ]
    };
    let border_outer = pal.border_outer;
    let divider_col = pal.divider;
    let row_sel_bg = pal.row_selected;
    let row_sel_border = [0.0, 0.0, 0.0, 0.0];
    let row_hov_bg = pal.row_hover;
    let pill_bg = pal.pill_bg;
    let footer_bg = [0.0, 0.0, 0.0, 0.0];

    push_rect(
        &mut capsules,
        [0.0, 0.0, w, h],
        14.0 * s,
        1.0 * s,
        bg_main,
        border_outer,
        accent,
    );

    // 2. Zone 1: Command Input Header (54px)
    let header_h = 54.0 * s;
    let footer_h = 40.0 * s;
    let pad_x = 14.0 * s;

    // Bottom hairline of header
    push_rect(
        &mut capsules,
        [1.0 * s, header_h - 1.0 * s, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    // The search field and active row use the same cues as the apps tab.
    let mark_sz = 15.0 * s;
    let mark_x = pad_x + 10.0 * s;
    let mark_y = (header_h - mark_sz) * 0.5;
    let downloads = domain.locus.recent_downloads.is_some();
    let scope_active = !matches!(domain.locus.scope, LocusScope::All);
    icons.push(IconItem::lucide(
        if downloads { "folder" } else { "search" },
        if scope_active { text_acc } else { text_sec },
        mark_x,
        mark_y,
        mark_sz,
    ));

    // Right: Raycast-style quiet scope hint + thin [Tab] keycap (e.g. "Inbox  [Tab]")
    let (prefix, _) = domain.locus.parse_query(&domain.locus.input.text);
    let scope_hint = match prefix {
        QueryPrefix::Windows => lang.pick("열린 창", "Windows").to_string(),
        QueryPrefix::Spaces => lang.pick("공간", "Spaces").to_string(),
        QueryPrefix::Flows => lang.pick("흐름", "Flows").to_string(),
        QueryPrefix::Clipboard => lang.pick("클립보드", "Clipboard").to_string(),
        QueryPrefix::Commands => lang.pick("명령", "Commands").to_string(),
        QueryPrefix::Tag => lang.pick("태그", "Tags").to_string(),
        QueryPrefix::Shortcuts => lang.pick("단축키", "Shortcuts").to_string(),
        QueryPrefix::None => match &domain.locus.scope {
            LocusScope::All => truncate_chars(&domain.locus.active_space, 14),
            LocusScope::ActiveSpace => {
                format!("{} {}", lang.pick("공간", "In"), truncate_chars(&domain.locus.active_space, 12))
            }
            LocusScope::Space(name) => format!("{} {}", lang.pick("공간", "In"), truncate_chars(name, 12)),
        },
    };
    let close_w = 42.0 * s;
    let close_x = w - pad_x - close_w;
    let close_hover = hovered_action == Some(ClickAction::LocusClose);
    push_text(
        &mut texts,
        if downloads { lang.pick("뒤로", "Back") } else { lang.pick("닫기", "Close") },
        [close_x, (header_h - 16.0 * s) * 0.5, close_w, 20.0 * s],
        (13.0 * s, if close_hover { text_acc } else { text_pri }),
        true,
        TextAlign::Center,
        None,
    );
    hitboxes.push(HitBox {
        x: close_x,
        y: 5.0 * s,
        w: close_w,
        h: header_h - 10.0 * s,
        action: ClickAction::LocusClose,
    });
    let scope_end = close_x - 8.0 * s;
    let search_right = if downloads { scope_end } else {
        let tab_kx = draw_keycap(
            &mut capsules,
            &mut texts,
            "Tab",
            [scope_end, header_h * 0.5, s],
            is_light,
            text_sec,
            accent,
        );
        let hint_w = (scope_hint.chars()
            .map(|c| if c.is_ascii() { 6.6 } else { 12.0 })
            .sum::<f32>() + 8.0).clamp(36.0, 120.0) * s;
        let hint_x = tab_kx - hint_w - 6.0 * s;
        push_text(
            &mut texts,
            scope_hint,
            [hint_x, (header_h - 12.0 * s * 1.25) * 0.5, hint_w, 20.0 * s],
            (12.0 * s, if scope_active { text_acc } else { text_sec }),
            false,
            TextAlign::Center,
            None,
        );
        hitboxes.push(HitBox {
            x: hint_x,
            y: 10.0 * s,
            w: scope_end - hint_x,
            h: header_h - 20.0 * s,
            action: ClickAction::LocusToggleScope,
        });

        hint_x - 6.0 * s
    };
    let search_active = !downloads && matches!(domain.locus.action_panel, ActionPanelMode::Closed);
    push_rect(
        &mut capsules,
        [pad_x, 9.0*s, search_right - pad_x, 36.0*s],
        8.0*s,
        s,
        pal.card_bg,
        if search_active { accent } else { divider_col },
        accent,
    );
    let input_x = mark_x + mark_sz + 8.0 * s;
    let input_w = (search_right - input_x - 8.0*s).max(1.0);
    let input_fs = 14.0 * s;
    let input_y = (header_h - input_fs * 1.32) * 0.5;

    let is_create_form = matches!(
        domain.locus.action_panel,
        ActionPanelMode::CreateSpace { .. }
    );
    let display_input = if !is_create_form && !ime_preedit.is_empty() {
        rice_input::format_input_text(
            &domain.locus.input.text,
            domain.locus.input.cursor,
            ime_preedit,
        )
        .0
    } else {
        domain.locus.input.text.clone()
    };

    if downloads {
        push_text(
            &mut texts, downloads_title(lang),
            [input_x, input_y, input_w, input_fs * 1.4],
            (input_fs, text_pri), true, TextAlign::Left, None,
        );
    } else if display_input.is_empty() || display_input == "=" {
        let hint = if display_input == "=" && input_w < 220.0*s {
            lang.pick("=  창 검색", "=  Find windows")
        } else if display_input == "=" {
            lang.pick("=  제목, 앱, 작업 공간 검색", "=  Search titles, apps and workspaces")
        } else if input_w < 245.0 * s {
            lang.pick("앱, 파일, 열린 창 검색", "Search apps, files and windows")
        } else {
            lang.pick("= 열린 창  ·  앱, 파일 검색  ·  > 명령", "= Windows  ·  Apps and files  ·  > Commands")
        };
        push_text(
            &mut texts,
            hint,
            [input_x, input_y, input_w, input_fs * 1.4],
            (input_fs, text_sec),
            false,
            TextAlign::Left,
            None,
        );
    } else {
        if !is_create_form
            && let Some((sel_s, sel_e)) =
                selection_range_for_display(&domain.locus.input, ime_preedit)
        {
            let sel_col = [accent[0], accent[1], accent[2], 0.30];
            for [rx, ry, rw, rh] in measurer.measure_selection_range_rects(
                &display_input,
                input_w,
                input_fs * 1.4,
                input_fs,
                sel_s,
                sel_e,
            ) {
                push_rect(
                    &mut capsules,
                    [input_x + rx, input_y + ry, rw, rh],
                    3.0 * s,
                    0.0,
                    sel_col,
                    [0.0; 4],
                    accent,
                );
            }
        }
        push_text(
            &mut texts,
            &display_input,
            [input_x, input_y, input_w, input_fs * 1.4],
            (input_fs, text_pri),
            false,
            TextAlign::Left,
            None,
        );
    }

    if !is_create_form && search_active {
        let cur_byte =
            rice_input::clamp_cursor(&domain.locus.input.text, domain.locus.input.cursor)
                + ime_preedit.len();
        let (cx, cy) = measurer.measure_cursor_offset(
            &display_input,
            cur_byte,
            input_w,
            input_fs * 1.4,
            input_fs,
        );
        let caret_h = input_fs * 1.15;
        let caret_x = input_x + cx;
        let caret_y = input_y + cy + 1.0 * s;
        desired_ime_rect = Some([caret_x / s, caret_y / s, 2.0, caret_h / s]);
        if cursor_visible {
            push_rect(
                &mut capsules,
                [caret_x, caret_y, 1.8 * s, caret_h],
                1.0 * s,
                0.0,
                accent,
                [0.0; 4],
                accent,
            );
        }
    }

    // 3. Zone 2: Body (Grouped Omni-List + optional Inspector or CreateSpace form)
    let body_top = header_h;
    let body_h = (h - header_h - footer_h).max(60.0 * s);
    let body_bottom = body_top + body_h;

    let rows = domain.locus.build_rows(
        lang,
        if is_create_form { "" } else { ime_preedit },
        &domain.apps.all_apps,
        &domain.apps.frecency,
    );
    let selectables = LocusState::selectable_items(&rows);
    domain.locus.clamp_selection(selectables.len());

    let selected_item: Option<LocusItem> = selectables
        .get(domain.locus.selected)
        .map(|(_, it)| (*it).clone());

    if let ActionPanelMode::CreateSpace {
        name,
        intent,
        focus_intent,
    } = &domain.locus.action_panel
    {
        // Compact inline Create Space form inside body
        let card_x = 24.0 * s;
        let card_w = w - 48.0 * s;
        let card_y = body_top + 28.0 * s;
        let card_h = 210.0 * s;
        push_rect(
            &mut capsules,
            [card_x, card_y, card_w, card_h],
            10.0 * s,
            1.0 * s,
            row_hov_bg,
            divider_col,
            accent,
        );
        push_text(
            &mut texts,
            lang.pick("새 공간 만들기", "CREATE NEW SPACE"),
            [
                card_x + 18.0 * s,
                card_y + 16.0 * s,
                card_w - 36.0 * s,
                18.0 * s,
            ],
            (11.0 * s, text_acc),
            true,
            TextAlign::Left,
            None,
        );

        let field_x = card_x + 18.0 * s;
        let field_w = card_w - 36.0 * s;
        let field_h = 36.0 * s;
        let field_fs = 14.0 * s;

        // Name field
        let name_lbl_y = card_y + 42.0 * s;
        push_text(
            &mut texts,
            lang.pick("공간 이름", "Space Name"),
            [field_x, name_lbl_y, field_w, 16.0 * s],
            (11.5 * s, text_sec),
            false,
            TextAlign::Left,
            None,
        );
        let name_box_y = name_lbl_y + 20.0 * s;
        let name_focused = !*focus_intent;
        push_rect(
            &mut capsules,
            [field_x, name_box_y, field_w, field_h],
            7.0 * s,
            1.0 * s,
            if name_focused { row_sel_bg } else { pill_bg },
            if name_focused { accent } else { divider_col },
            accent,
        );
        let name_disp = if name_focused && !ime_preedit.is_empty() {
            rice_input::format_input_text(&name.text, name.cursor, ime_preedit).0
        } else {
            name.text.clone()
        };
        push_text(
            &mut texts,
            if name_disp.is_empty() {
                lang.pick("예시 · 연구, 건축, 디자인", "e.g. Research, Architecture, Design")
            } else {
                &name_disp
            },
            [
                field_x + 10.0 * s,
                name_box_y + (field_h - field_fs * 1.28) * 0.5,
                field_w - 20.0 * s,
                field_h,
            ],
            (
                field_fs,
                if name_disp.is_empty() {
                    text_sec
                } else {
                    text_pri
                },
            ),
            false,
            TextAlign::Left,
            None,
        );
        hitboxes.push(HitBox {
            x: field_x,
            y: name_box_y,
            w: field_w,
            h: field_h,
            action: ClickAction::LocusCreateSpaceFocus(false),
        });

        // Intent field
        let intent_lbl_y = name_box_y + field_h + 14.0 * s;
        push_text(
            &mut texts,
            lang.pick("작업 목적 (선택)", "Intent (optional)"),
            [field_x, intent_lbl_y, field_w, 16.0 * s],
            (11.5 * s, text_sec),
            false,
            TextAlign::Left,
            None,
        );
        let intent_box_y = intent_lbl_y + 20.0 * s;
        let intent_focused = *focus_intent;
        push_rect(
            &mut capsules,
            [field_x, intent_box_y, field_w, field_h],
            7.0 * s,
            1.0 * s,
            if intent_focused { row_sel_bg } else { pill_bg },
            if intent_focused { accent } else { divider_col },
            accent,
        );
        let intent_disp = if intent_focused && !ime_preedit.is_empty() {
            rice_input::format_input_text(&intent.text, intent.cursor, ime_preedit).0
        } else {
            intent.text.clone()
        };
        push_text(
            &mut texts,
            if intent_disp.is_empty() {
                lang.pick("이 공간에서 어떤 작업을 하시나요?", "What are you focusing on in this Space?")
            } else {
                &intent_disp
            },
            [
                field_x + 10.0 * s,
                intent_box_y + (field_h - field_fs * 1.28) * 0.5,
                field_w - 20.0 * s,
                field_h,
            ],
            (
                field_fs,
                if intent_disp.is_empty() {
                    text_sec
                } else {
                    text_pri
                },
            ),
            false,
            TextAlign::Left,
            None,
        );
        hitboxes.push(HitBox {
            x: field_x,
            y: intent_box_y,
            w: field_w,
            h: field_h,
            action: ClickAction::LocusCreateSpaceFocus(true),
        });

        // Caret for focused form field
        let (active_disp, active_buf, box_y) = if name_focused {
            (&name_disp, name, name_box_y)
        } else {
            (&intent_disp, intent, intent_box_y)
        };
        let cur_b =
            rice_input::clamp_cursor(&active_buf.text, active_buf.cursor) + ime_preedit.len();
        let (cx, _) = measurer.measure_cursor_offset(
            active_disp,
            cur_b,
            field_w - 20.0 * s,
            field_h,
            field_fs,
        );
        let caret_x = field_x + 10.0 * s + cx;
        let caret_y = box_y + (field_h - field_fs * 1.1) * 0.5;
        desired_ime_rect = Some([caret_x / s, caret_y / s, 2.0, (field_fs * 1.1) / s]);
        if cursor_visible {
            push_rect(
                &mut capsules,
                [caret_x, caret_y, 1.8 * s, field_fs * 1.1],
                1.0 * s,
                0.0,
                accent,
                [0.0; 4],
                accent,
            );
        }

        // Submit & Cancel buttons below card
        let btn_y = card_y + card_h + 14.0 * s;
        let btn_h = 32.0 * s;
        let create_w = 132.0 * s;
        let create_x = card_x + card_w - create_w;
        push_rect(
            &mut capsules,
            [create_x, btn_y, create_w, btn_h],
            7.0 * s,
            0.0,
            accent,
            [0.0; 4],
            accent,
        );
        push_text(
            &mut texts,
            lang.pick("공간 만들기 ↵", "Create Space ↵"),
            [
                create_x,
                btn_y + (btn_h - 12.5 * s * 1.25) * 0.5,
                create_w,
                btn_h,
            ],
            (12.5 * s, TextColor::rgba(0x14, 0x14, 0x16, 0xFF)),
            true,
            TextAlign::Center,
            None,
        );
        hitboxes.push(HitBox {
            x: create_x,
            y: btn_y,
            w: create_w,
            h: btn_h,
            action: ClickAction::LocusCreateSpaceSubmit,
        });

        let cancel_w = 88.0 * s;
        let cancel_x = create_x - cancel_w - 8.0 * s;
        push_rect(
            &mut capsules,
            [cancel_x, btn_y, cancel_w, btn_h],
            7.0 * s,
            1.0 * s,
            pill_bg,
            divider_col,
            accent,
        );
        push_text(
            &mut texts,
            lang.pick("취소", "Cancel"),
            [
                cancel_x,
                btn_y + (btn_h - 12.5 * s * 1.25) * 0.5,
                cancel_w,
                btn_h,
            ],
            (12.5 * s, text_pri),
            false,
            TextAlign::Center,
            None,
        );
        hitboxes.push(HitBox {
            x: cancel_x,
            y: btn_y,
            w: cancel_w,
            h: btn_h,
            action: ClickAction::LocusCreateSpaceCancel,
        });
    } else {
        // List Pane + Optional Inspector Pane
        let inspector_w = if domain.locus.inspector_open {
            (w * 0.42).round()
        } else {
            0.0
        };
        let list_w = w - inspector_w;

        let sec_h = 26.0 * s;
        let row_h = 40.0 * s;
        let top_pad = 6.0 * s;
        let clip = Some([body_top + 2.0 * s, body_bottom - 2.0 * s]);

        // Compute y-offset of every row to keep selected item comfortably in view
        let mut row_ys = Vec::with_capacity(rows.len());
        let mut acc_y = top_pad;
        let mut selected_row_range: Option<(f32, f32)> = None;
        let mut item_counter = 0usize;
        for row in &rows {
            let rh = match row {
                LocusRow::Section(_) => sec_h,
                LocusRow::Item(LocusItem::Window(_)) => 52.0 * s,
                LocusRow::Item(_) => row_h,
            };
            row_ys.push((acc_y, rh));
            if matches!(row, LocusRow::Item(_)) {
                if item_counter == domain.locus.selected {
                    selected_row_range = Some((acc_y, acc_y + rh));
                }
                item_counter += 1;
            }
            acc_y += rh;
        }

        let mut scroll_px = (domain.locus.scroll as f32) * row_h;
        if let Some((sy0, sy1)) = selected_row_range {
            if sy0 < scroll_px + top_pad {
                scroll_px = (sy0 - top_pad).max(0.0);
            } else if sy1 > scroll_px + body_h - 8.0 * s {
                scroll_px = (sy1 - body_h + 8.0 * s).max(0.0);
            }
            domain.locus.scroll = (scroll_px / row_h).floor() as usize;
        }

        if rows.is_empty() {
            push_text(
                &mut texts,
                lang.pick("일치하는 공간이나 항목, 앱이 없습니다", "No matching spaces, objects, or apps"),
                [
                    20.0 * s,
                    body_top + body_h * 0.42,
                    list_w - 40.0 * s,
                    24.0 * s,
                ],
                (14.0 * s, text_sec),
                false,
                TextAlign::Center,
                clip,
            );
            push_text(
                &mut texts,
                lang.pick("@ 공간 · > 명령 · # 태그로 검색하세요", "Try @ for Spaces, > for Commands, or # for Tags"),
                [
                    20.0 * s,
                    body_top + body_h * 0.42 + 24.0 * s,
                    list_w - 40.0 * s,
                    20.0 * s,
                ],
                (12.0 * s, text_sec),
                false,
                TextAlign::Center,
                clip,
            );
        } else {
            let mut sel_idx = 0usize;
            for (idx, row) in rows.iter().enumerate() {
                let (ry_local, rh) = row_ys[idx];
                let y = body_top + ry_local - scroll_px;
                if y < body_top + 1.0 * s || y + rh > body_bottom - 2.0 * s {
                    if matches!(row, LocusRow::Item(_)) {
                        sel_idx += 1;
                    }
                    continue;
                }

                match row {
                    LocusRow::Section(title) => {
                        push_text(
                            &mut texts,
                            title,
                            [
                                16.0 * s,
                                y + (rh - 11.5 * s * 1.2) * 0.5 + 2.0 * s,
                                list_w - 32.0 * s,
                                rh,
                            ],
                            (11.5 * s, text_sec),
                            false,
                            TextAlign::Left,
                            clip,
                        );
                    }
                    LocusRow::Item(item) => {
                        let cur_idx = sel_idx;
                        sel_idx += 1;
                        let is_selected = cur_idx == domain.locus.selected;
                        let row_action = match item {
                            LocusItem::Window(w) => ClickAction::LocusFocusWindow(w.id),
                            _ => ClickAction::LocusActivateRow(cur_idx),
                        };
                        let is_hovered = hovered_action == Some(row_action);
                        let rx = 8.0 * s;
                        let rw = list_w - 16.0 * s;

                        if is_selected {
                            push_rect(
                                &mut capsules,
                                [rx, y + 1.0 * s, rw, rh - 2.0 * s],
                                8.0 * s,
                                0.0,
                                row_sel_bg,
                                row_sel_border,
                                accent,
                            );
                            let bar_h = (rh * 0.46).max(16.0*s);
                            push_rect(&mut capsules,
                                [rx + 3.0*s, y + (rh-bar_h)*0.5, 3.0*s, bar_h],
                                1.5*s, 0.0, accent, [0.0; 4], accent);
                        } else if is_hovered {
                            push_rect(
                                &mut capsules,
                                [rx, y + 1.0 * s, rw, rh - 2.0 * s],
                                8.0 * s,
                                0.0,
                                row_hov_bg,
                                [0.0; 4],
                                accent,
                            );
                        }

                        // Row icon tile (24x24)
                        let tile_sz = 24.0 * s;
                        let tile_x = rx + 12.0 * s;
                        let tile_y = y + (rh - tile_sz) * 0.5;
                        let title_x = tile_x + tile_sz + 10.0 * s;
                        let title_fs = 13.5 * s;
                        let sub_fs = 12.0 * s;
                        let right_pad = rx + rw - 10.0 * s;

                        match item {
                            LocusItem::Window(w) => {
                                let width = (right_pad - title_x).max(1.0);
                                let title = window_title(&w.title, &w.app_id, (width / title_fs) as usize);
                                push_rect(&mut capsules, [tile_x, tile_y, tile_sz, tile_sz],
                                    6.0*s, 0.0, pill_bg, [0.0; 4], accent);
                                push_text(&mut texts, format!("T{}", w.workspace),
                                    [tile_x, tile_y + (tile_sz - sub_fs*1.25)*0.5, tile_sz, tile_sz],
                                    (sub_fs, if is_selected { text_acc } else { text_sec }),
                                    true, TextAlign::Center, clip);
                                push_text(&mut texts, title,
                                    [title_x, y + 7.0*s, width, title_fs * 1.35],
                                    (title_fs, text_pri), is_selected, TextAlign::Left, clip);
                                let detail = format!("#{}  ·  {}", w.id, w.app_id);
                                push_text(&mut texts, truncate_chars(&detail, (width / sub_fs) as usize),
                                    [title_x, y + 27.0*s, width, sub_fs * 1.35],
                                    (sub_fs, text_sec), false, TextAlign::Left, clip);
                            }
                            LocusItem::ClipEntry(clip_item) => {
                                icons.push(IconItem::lucide(
                                    if clip_item.pinned {
                                        "star"
                                    } else {
                                        "clipboard"
                                    },
                                    if clip_item.pinned { text_acc } else { text_sec },
                                    tile_x + 4.5 * s,
                                    tile_y + 4.5 * s,
                                    15.0 * s,
                                ));
                                let acc_label = if clip_item.pinned {
                                    lang.pick("고정 · 클립", "Pinned · Clip")
                                } else {
                                    lang.pick("클립보드", "Clipboard")
                                };
                                let acc_fs = 11.5 * s;
                                let acc_w = measurer
                                    .measure_cursor_offset(
                                        acc_label,
                                        acc_label.len(),
                                        120.0 * s,
                                        rh,
                                        acc_fs,
                                    )
                                    .0
                                    .clamp(36.0 * s, 110.0 * s);
                                push_text(
                                    &mut texts,
                                    acc_label,
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, text_sec),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );
                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                push_text(
                                    &mut texts,
                                    truncate_chars(&clip_item.preview, 54),
                                    [title_x, y + (rh - title_fs * 1.25) * 0.5, avail_text_w, rh],
                                    (title_fs, text_pri),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );
                            }
                            LocusItem::Snippet(snip) => {
                                icons.push(IconItem::lucide(
                                    "scissors",
                                    text_acc,
                                    tile_x + 4.5 * s,
                                    tile_y + 4.5 * s,
                                    15.0 * s,
                                ));
                                let acc_label = format!("{} · {}", lang.pick("스니펫", "Snippet"), snip.keyword);
                                let acc_fs = 11.5 * s;
                                let acc_w = measurer
                                    .measure_cursor_offset(
                                        &acc_label,
                                        acc_label.len(),
                                        140.0 * s,
                                        rh,
                                        acc_fs,
                                    )
                                    .0
                                    .clamp(44.0 * s, 130.0 * s);
                                push_text(
                                    &mut texts,
                                    acc_label,
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, text_acc),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );
                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                push_text(
                                    &mut texts,
                                    truncate_chars(&snip.name, 42),
                                    [title_x, y + (rh - title_fs * 1.25) * 0.5, avail_text_w, rh],
                                    (title_fs, text_pri),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );
                            }
                            LocusItem::Flow(flow) => {
                                icons.push(IconItem::lucide(
                                    "zap",
                                    text_acc,
                                    tile_x + 4.5 * s,
                                    tile_y + 4.5 * s,
                                    15.0 * s,
                                ));
                                let acc_label =
                                    format!("{} · {}", lang.pick("흐름", "Flow"), truncate_chars(&flow.space_name, 12));
                                let acc_fs = 11.5 * s;
                                let acc_w = measurer
                                    .measure_cursor_offset(
                                        &acc_label,
                                        acc_label.len(),
                                        150.0 * s,
                                        rh,
                                        acc_fs,
                                    )
                                    .0
                                    .clamp(36.0 * s, 140.0 * s);
                                push_text(
                                    &mut texts,
                                    acc_label,
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, text_sec),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );
                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                let title_str = truncate_chars(&flow.name, 26);
                                let title_est = measurer
                                    .measure_cursor_offset(
                                        &title_str,
                                        title_str.len(),
                                        avail_text_w,
                                        rh,
                                        title_fs,
                                    )
                                    .0
                                    .min(avail_text_w * 0.55);
                                push_text(
                                    &mut texts,
                                    title_str,
                                    [
                                        title_x,
                                        y + (rh - title_fs * 1.25) * 0.5,
                                        title_est + 6.0 * s,
                                        rh,
                                    ],
                                    (title_fs, text_pri),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );
                                let sub_str = if flow.description.is_empty() {
                                    format!("{} {}", lang.pick("명령", "Commands"), flow.commands.len())
                                } else {
                                    truncate_chars(&flow.description, 38)
                                };
                                let sub_x = title_x + title_est + 10.0 * s;
                                let sub_w = (right_pad - acc_w - 10.0 * s - sub_x).max(0.0);
                                if sub_w > 24.0 * s {
                                    push_text(
                                        &mut texts,
                                        sub_str,
                                        [sub_x, y + (rh - 12.0 * s * 1.25) * 0.5, sub_w, rh],
                                        (12.0 * s, text_sec),
                                        false,
                                        TextAlign::Left,
                                        clip,
                                    );
                                }
                            }
                            LocusItem::Space(sp) => {
                                let is_active =
                                    sp.name.eq_ignore_ascii_case(&domain.locus.active_space);
                                push_text(
                                    &mut texts,
                                    if is_active { "◆" } else { "○" },
                                    [
                                        tile_x,
                                        tile_y + (tile_sz - 14.0 * s * 1.2) * 0.5,
                                        tile_sz,
                                        tile_sz,
                                    ],
                                    (14.0 * s, if is_active { text_acc } else { text_sec }),
                                    is_active,
                                    TextAlign::Center,
                                    clip,
                                );

                                let workspace_prefix = domain
                                    .locus
                                    .workspace_for_space(&sp.name)
                                    .map(|t| format!("T{t}"));
                                let acc_label = match (is_active, workspace_prefix) {
                                    (true, Some(t)) => format!("{t} · {}", lang.pick("활성", "Active")),
                                    (true, None) => lang.pick("활성", "Active").to_string(),
                                    (false, Some(t)) => t,
                                    (false, None) => lang.pick("공간", "Space").to_string(),
                                };
                                let acc_fs = 11.5 * s;
                                let acc_w = measurer
                                    .measure_cursor_offset(
                                        &acc_label,
                                        acc_label.len(),
                                        120.0 * s,
                                        rh,
                                        acc_fs,
                                    )
                                    .0
                                    .clamp(18.0 * s, 110.0 * s);
                                push_text(
                                    &mut texts,
                                    acc_label,
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, if is_active { text_acc } else { text_sec }),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );

                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                let title_str = truncate_chars(&sp.name, 24);
                                let title_est = measurer
                                    .measure_cursor_offset(
                                        &title_str,
                                        title_str.len(),
                                        avail_text_w,
                                        rh,
                                        title_fs,
                                    )
                                    .0
                                    .min(avail_text_w * 0.55);
                                push_text(
                                    &mut texts,
                                    title_str,
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, avail_text_w, rh],
                                    (title_fs, text_pri),
                                    is_selected,
                                    TextAlign::Left,
                                    clip,
                                );
                                if !sp.intent.is_empty() && avail_text_w - title_est > 48.0 * s {
                                    let sub_x = title_x + title_est + 10.0 * s;
                                    let sub_w =
                                        (right_pad - acc_w - 12.0 * s - sub_x).max(20.0 * s);
                                    let max_c = (sub_w / (6.8 * s)).floor() as usize;
                                    push_text(
                                        &mut texts,
                                        truncate_chars(&sp.intent, max_c),
                                        [sub_x, y + (rh - sub_fs * 1.28) * 0.5, sub_w, rh],
                                        (sub_fs, text_sec),
                                        false,
                                        TextAlign::Left,
                                        clip,
                                    );
                                }
                            }
                            LocusItem::Object(obj) => {
                                let ic = mime_lucide_icon(&obj.mime_type, &obj.backing_path);
                                icons.push(IconItem::lucide(
                                    ic,
                                    if is_selected { text_acc } else { text_sec },
                                    tile_x + 3.0 * s,
                                    tile_y + 3.0 * s,
                                    18.0 * s,
                                ));

                                // Right Space label (clean muted text, no pill box)
                                let mut acc_right = right_pad;
                                if let Some(first_sp) = obj.spaces.first() {
                                    let sp_txt = if obj.spaces.len() > 1 {
                                        format!(
                                            "{} +{}",
                                            truncate_chars(first_sp, 10),
                                            obj.spaces.len() - 1
                                        )
                                    } else {
                                        truncate_chars(first_sp, 12)
                                    };
                                    let acc_fs = 11.5 * s;
                                    let bw = measurer
                                        .measure_cursor_offset(
                                            &sp_txt,
                                            sp_txt.len(),
                                            120.0 * s,
                                            rh,
                                            acc_fs,
                                        )
                                        .0
                                        .clamp(24.0 * s, 115.0 * s);
                                    push_text(
                                        &mut texts,
                                        sp_txt,
                                        [
                                            acc_right - bw,
                                            y + (rh - acc_fs * 1.25) * 0.5,
                                            bw + 4.0 * s,
                                            rh,
                                        ],
                                        (acc_fs, text_sec),
                                        false,
                                        TextAlign::Left,
                                        clip,
                                    );
                                    acc_right -= bw + 10.0 * s;
                                }

                                let avail_text_w = (acc_right - title_x).max(60.0 * s);
                                let max_title_c =
                                    ((avail_text_w * 0.68) / (7.2 * s)).floor() as usize;
                                let title_str = truncate_chars(&obj.title, max_title_c.max(12));
                                let title_est = measurer
                                    .measure_cursor_offset(
                                        &title_str,
                                        title_str.len(),
                                        avail_text_w,
                                        rh,
                                        title_fs,
                                    )
                                    .0
                                    .min(avail_text_w * 0.72);
                                push_text(
                                    &mut texts,
                                    title_str,
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, avail_text_w, rh],
                                    (title_fs, text_pri),
                                    is_selected,
                                    TextAlign::Left,
                                    clip,
                                );

                                if !obj.tags.is_empty() && avail_text_w - title_est > 44.0 * s {
                                    let tag_str = obj
                                        .tags
                                        .iter()
                                        .take(3)
                                        .map(|t| format!("#{t}"))
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    let sub_x = title_x + title_est + 10.0 * s;
                                    let sub_w = (acc_right - sub_x).max(20.0 * s);
                                    let max_c = (sub_w / (6.6 * s)).floor() as usize;
                                    push_text(
                                        &mut texts,
                                        truncate_chars(&tag_str, max_c),
                                        [sub_x, y + (rh - sub_fs * 1.28) * 0.5, sub_w, rh],
                                        (sub_fs, text_sec),
                                        false,
                                        TextAlign::Left,
                                        clip,
                                    );
                                }
                            }
                            LocusItem::App {
                                app_idx,
                                name,
                                subtitle,
                            } => {
                                let icon_theme = domain.apps.cached_icon_theme.as_str();
                                let icon_path = domain
                                    .apps
                                    .all_apps
                                    .get(*app_idx)
                                    .and_then(|a| resolve_icon_path(&a.icon, icon_theme));
                                if let Some(p) = icon_path {
                                    icons.push(IconItem::from_file(p, tile_x, tile_y, tile_sz));
                                } else {
                                    push_rect(
                                        &mut capsules,
                                        [tile_x, tile_y, tile_sz, tile_sz],
                                        6.0 * s,
                                        0.0,
                                        pill_bg,
                                        [0.0; 4],
                                        accent,
                                    );
                                    icons.push(IconItem::lucide(
                                        "square",
                                        text_sec,
                                        tile_x + 4.5 * s,
                                        tile_y + 4.5 * s,
                                        15.0 * s,
                                    ));
                                }

                                let acc_fs = 11.5 * s;
                                let acc_w = measurer
                                    .measure_cursor_offset(lang.pick("앱", "Application"), lang.pick("앱", "Application").len(), 100.0 * s, rh, acc_fs)
                                    .0
                                    .clamp(56.0 * s, 90.0 * s);
                                push_text(
                                    &mut texts,
                                    lang.pick("앱", "Application"),
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, text_sec),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );

                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                let title_str = truncate_chars(name, 26);
                                let title_est = measurer
                                    .measure_cursor_offset(
                                        &title_str,
                                        title_str.len(),
                                        avail_text_w,
                                        rh,
                                        title_fs,
                                    )
                                    .0
                                    .min(avail_text_w * 0.55);
                                push_text(
                                    &mut texts,
                                    title_str,
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, avail_text_w, rh],
                                    (title_fs, text_pri),
                                    is_selected,
                                    TextAlign::Left,
                                    clip,
                                );
                                if !subtitle.is_empty() && avail_text_w - title_est > 44.0 * s {
                                    let sub_x = title_x + title_est + 10.0 * s;
                                    let sub_w =
                                        (right_pad - acc_w - 12.0 * s - sub_x).max(20.0 * s);
                                    let max_c = (sub_w / (6.6 * s)).floor() as usize;
                                    push_text(
                                        &mut texts,
                                        truncate_chars(subtitle, max_c),
                                        [sub_x, y + (rh - sub_fs * 1.28) * 0.5, sub_w, rh],
                                        (sub_fs, text_sec),
                                        false,
                                        TextAlign::Left,
                                        clip,
                                    );
                                }
                            }
                            LocusItem::RecentDownloads | LocusItem::DownloadFile(_) => {
                                let (icon, label) = match item {
                                    LocusItem::DownloadFile(path) => (
                                        "file",
                                        path.file_name().unwrap_or_default().to_string_lossy(),
                                    ),
                                    _ => ("folder", downloads_title(lang).into()),
                                };
                                icons.push(IconItem::lucide(
                                    icon, text_acc, tile_x + 3.0 * s, tile_y + 3.0 * s, 18.0 * s,
                                ));
                                push_text(
                                    &mut texts, label,
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, right_pad - title_x, rh],
                                    (title_fs, text_pri), is_selected, TextAlign::Left, clip,
                                );
                            }
                            LocusItem::JobRun(job) => {
                                icons.push(IconItem::lucide(
                                    "file", text_acc, tile_x + 3.0 * s, tile_y + 3.0 * s, 18.0 * s,
                                ));
                                let status = job.state.label(lang);
                                let status_w = measurer.measure_cursor_offset(
                                    status, status.len(), 120.0 * s, rh, sub_fs,
                                ).0 + 7.0 * s;
                                let available = (right_pad - title_x - status_w - 10.0 * s).max(1.0);
                                let title = truncate_chars(&job.name, (available / (8.0 * s)) as usize);
                                let title_w = measurer.measure_cursor_offset(
                                    &title, title.len(), available, rh, title_fs,
                                ).0;
                                push_text(
                                    &mut texts, title,
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, available, rh],
                                    (title_fs, text_pri), is_selected, TextAlign::Left, clip,
                                );
                                let id_x = title_x + title_w + 10.0 * s;
                                let id_w = right_pad - status_w - id_x - 10.0 * s;
                                if id_w > 64.0 * s {
                                    push_text(
                                        &mut texts, truncate_chars(&job.id, (id_w / (7.0 * s)) as usize),
                                        [id_x, y + (rh - sub_fs * 1.28) * 0.5, id_w, rh],
                                        (sub_fs, text_sec), false, TextAlign::Left, clip,
                                    );
                                }
                                push_text(
                                    &mut texts, status,
                                    [right_pad - status_w, y + (rh - sub_fs * 1.28) * 0.5, status_w, rh],
                                    (sub_fs, text_sec), true, TextAlign::Left, clip,
                                );
                            }
                            LocusItem::Command(cmd_id) => {
                                let def = command_def(*cmd_id);
                                icons.push(IconItem::lucide(
                                    cmd_lucide_icon(*cmd_id),
                                    text_acc,
                                    tile_x + 3.0 * s,
                                    tile_y + 3.0 * s,
                                    18.0 * s,
                                ));

                                let acc_fs = 11.5 * s;
                                let acc_w = measurer
                                    .measure_cursor_offset(lang.pick("명령", "Command"), lang.pick("명령", "Command").len(), 100.0 * s, rh, acc_fs)
                                    .0
                                    .clamp(48.0 * s, 84.0 * s);
                                push_text(
                                    &mut texts,
                                    lang.pick("명령", "Command"),
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, text_sec),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );

                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                let title = def.title(lang);
                                let title_est = measurer.measure_cursor_offset(
                                    title, title.len(), avail_text_w, rh, title_fs,
                                ).0;
                                push_text(
                                    &mut texts,
                                    def.title(lang),
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, avail_text_w, rh],
                                    (title_fs, text_pri),
                                    is_selected,
                                    TextAlign::Left,
                                    clip,
                                );
                                if avail_text_w - title_est > 44.0 * s {
                                    let sub_x = title_x + title_est + 10.0 * s;
                                    let sub_w =
                                        (right_pad - acc_w - 12.0 * s - sub_x).max(20.0 * s);
                                    let max_c = (sub_w / (6.6 * s)).floor() as usize;
                                    push_text(
                                        &mut texts,
                                        truncate_chars(def.subtitle(lang), max_c),
                                        [sub_x, y + (rh - sub_fs * 1.28) * 0.5, sub_w, rh],
                                        (sub_fs, text_sec),
                                        false,
                                        TextAlign::Left,
                                        clip,
                                    );
                                }
                            }
                            LocusItem::GuideHotkey(hk) => {
                                icons.push(IconItem::lucide(
                                    "keyboard",
                                    text_acc,
                                    tile_x + 3.0 * s,
                                    tile_y + 3.0 * s,
                                    18.0 * s,
                                ));

                                let acc_fs = 11.5 * s;
                                let cat_short = truncate_chars(&hk.category, 12);
                                let acc_w = measurer
                                    .measure_cursor_offset(
                                        &cat_short,
                                        cat_short.len(),
                                        120.0 * s,
                                        rh,
                                        acc_fs,
                                    )
                                    .0
                                    .clamp(40.0 * s, 110.0 * s);
                                push_text(
                                    &mut texts,
                                    cat_short,
                                    [
                                        right_pad - acc_w,
                                        y + (rh - acc_fs * 1.25) * 0.5,
                                        acc_w + 4.0 * s,
                                        rh,
                                    ],
                                    (acc_fs, text_sec),
                                    false,
                                    TextAlign::Left,
                                    clip,
                                );

                                let avail_text_w =
                                    (right_pad - acc_w - 10.0 * s - title_x).max(60.0 * s);
                                let key_col_w = (210.0 * s).min(avail_text_w * 0.48);
                                let key_max_c = (key_col_w / (7.2 * s)).floor() as usize;
                                push_text(
                                    &mut texts,
                                    truncate_chars(&hk.keys, key_max_c),
                                    [title_x, y + (rh - title_fs * 1.28) * 0.5, key_col_w, rh],
                                    (title_fs, text_acc),
                                    true,
                                    TextAlign::Left,
                                    clip,
                                );
                                let sub_x = title_x + key_col_w + 10.0 * s;
                                let sub_w = (right_pad - acc_w - 12.0 * s - sub_x).max(20.0 * s);
                                let max_c = (sub_w / (6.6 * s)).floor() as usize;
                                push_text(
                                    &mut texts,
                                    truncate_chars(&hk.desc, max_c),
                                    [sub_x, y + (rh - sub_fs * 1.28) * 0.5, sub_w, rh],
                                    (sub_fs, text_pri),
                                    is_selected,
                                    TextAlign::Left,
                                    clip,
                                );
                            }
                        }

                        hitboxes.push(HitBox {
                            x: rx,
                            y,
                            w: rw,
                            h: rh,
                            action: row_action,
                        });
                    }
                }
            }
        }

        // Optional Right Inspector Pane (42% width)
        if domain.locus.inspector_open {
            let ix = list_w;
            push_rect(
                &mut capsules,
                [ix, body_top, 1.0 * s, body_h],
                0.0,
                0.0,
                divider_col,
                [0.0; 4],
                accent,
            );
            let pad = 16.0 * s;
            let content_x = ix + pad;
            let content_w = (inspector_w - pad * 2.0).max(80.0 * s);
            let mut cy = body_top + 16.0 * s;

            push_text(
                &mut texts,
                lang.pick("상세 정보", "INSPECTOR"),
                [content_x, cy, content_w, 16.0 * s],
                (10.5 * s, text_sec),
                true,
                TextAlign::Left,
                None,
            );
            cy += 22.0 * s;

            if let Some(ref item) = selected_item {
                match item {
                    LocusItem::Object(obj) => {
                        push_text(
                            &mut texts,
                            truncate_chars(&obj.title, 34),
                            [content_x, cy, content_w, 24.0 * s],
                            (15.0 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 26.0 * s;
                        push_text(
                            &mut texts,
                            if obj.mime_type.is_empty() {
                                lang.pick("항목", "object")
                            } else {
                                &obj.mime_type
                            },
                            [content_x, cy, content_w, 18.0 * s],
                            (11.5 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                        cy += 26.0 * s;

                        // Mirrored Spaces
                        push_text(
                            &mut texts,
                            lang.pick("함께 표시하는 공간", "MIRRORED SPACES"),
                            [content_x, cy, content_w, 16.0 * s],
                            (10.0 * s, text_sec),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 18.0 * s;
                        let mut px = content_x;
                        for sp in &obj.spaces {
                            let pw = ((sp.chars().count() as f32 * 6.8 + 16.0) * s).min(content_w);
                            if px + pw > content_x + content_w {
                                px = content_x;
                                cy += 26.0 * s;
                            }
                            push_rect(
                                &mut capsules,
                                [px, cy, pw, 22.0 * s],
                                6.0 * s,
                                1.0 * s,
                                [accent[0], accent[1], accent[2], 0.16],
                                [accent[0], accent[1], accent[2], 0.35],
                                accent,
                            );
                            push_text(
                                &mut texts,
                                sp,
                                [px, cy + 4.0 * s, pw, 18.0 * s],
                                (11.0 * s, text_acc),
                                true,
                                TextAlign::Center,
                                None,
                            );
                            px += pw + 6.0 * s;
                        }
                        cy += 34.0 * s;

                        if !obj.tags.is_empty() {
                            push_text(
                                &mut texts,
                                lang.pick("태그", "TAGS"),
                                [content_x, cy, content_w, 16.0 * s],
                                (10.0 * s, text_sec),
                                true,
                                TextAlign::Left,
                                None,
                            );
                            cy += 18.0 * s;
                            let tags_line = obj
                                .tags
                                .iter()
                                .map(|t| format!("#{t}"))
                                .collect::<Vec<_>>()
                                .join("  ");
                            push_text(
                                &mut texts,
                                truncate_chars(&tags_line, 44),
                                [content_x, cy, content_w, 20.0 * s],
                                (12.0 * s, text_pri),
                                false,
                                TextAlign::Left,
                                None,
                            );
                            cy += 30.0 * s;
                        }

                        push_text(
                            &mut texts,
                            lang.pick("원본 파일 경로", "BACKING POSIX PATH"),
                            [content_x, cy, content_w, 16.0 * s],
                            (10.0 * s, text_sec),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 18.0 * s;
                        push_text(
                            &mut texts,
                            truncate_chars(&obj.backing_path, 76),
                            [content_x, cy, content_w, 44.0 * s],
                            (11.0 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::ClipEntry(clip_item) => {
                        push_text(
                            &mut texts,
                            if clip_item.pinned {
                                lang.pick("★ 고정한 항목", "★ Pinned Clip")
                            } else {
                                lang.pick("⎘ 클립보드 항목", "⎘ Clipboard Item")
                            },
                            [content_x, cy, content_w, 24.0 * s],
                            (14.5 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts,
                            truncate_chars(&clip_item.content, 240),
                            [content_x, cy, content_w, 140.0 * s],
                            (12.0 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::Snippet(snip) => {
                        push_text(
                            &mut texts,
                            format!("✂ {}  ({})", snip.name, snip.keyword),
                            [content_x, cy, content_w, 24.0 * s],
                            (14.5 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts,
                            truncate_chars(&snip.content, 240),
                            [content_x, cy, content_w, 140.0 * s],
                            (12.0 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::Flow(flow) => {
                        push_text(
                            &mut texts,
                            format!("⚡ {}", flow.name),
                            [content_x, cy, content_w, 24.0 * s],
                            (15.5 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts,
                            format!(
                                "{}: {}  ·  {} {}", lang.pick("공간", "Space"),
                                flow.space_name,
                                lang.pick("명령", "Commands"), flow.commands.len()
                            ),
                            [content_x, cy, content_w, 18.0 * s],
                            (11.5 * s, text_acc),
                            false,
                            TextAlign::Left,
                            None,
                        );
                        cy += 24.0 * s;
                        push_text(
                            &mut texts,
                            if flow.description.is_empty() {
                                lang.pick("설명이 없습니다.", "No description.")
                            } else {
                                flow.description.as_str()
                            },
                            [content_x, cy, content_w, 44.0 * s],
                            (12.0 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::Space(sp) => {
                        push_text(
                            &mut texts,
                            format!("◆ {}", sp.name),
                            [content_x, cy, content_w, 24.0 * s],
                            (15.5 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 30.0 * s;
                        push_text(
                            &mut texts,
                            lang.pick("작업 목적", "INTENT"),
                            [content_x, cy, content_w, 16.0 * s],
                            (10.0 * s, text_sec),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 18.0 * s;
                        push_text(
                            &mut texts,
                            if sp.intent.is_empty() {
                                lang.pick("작업 목적이 없습니다.", "No intent description set.")
                            } else {
                                &sp.intent
                            },
                            [content_x, cy, content_w, 48.0 * s],
                            (12.5 * s, text_pri),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::Window(w) => {
                        for label in [truncate_chars(&w.title, 34), truncate_chars(&w.app_id, 34),
                            format!("{} {}  ·  #{}", lang.pick("작업 공간", "Workspace"), w.workspace, w.id)] {
                            push_text(&mut texts, label, [content_x, cy, content_w, 24.0 * s],
                                (14.0 * s, text_pri), true, TextAlign::Left, None);
                            cy += 26.0 * s;
                        }
                    }
                    LocusItem::App { name, subtitle, .. } => {
                        push_text(
                            &mut texts,
                            name,
                            [content_x, cy, content_w, 24.0 * s],
                            (15.5 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts,
                            subtitle,
                            [content_x, cy, content_w, 48.0 * s],
                            (12.5 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::RecentDownloads | LocusItem::DownloadFile(_) => {
                        let label = match item {
                            LocusItem::DownloadFile(path) => path.to_string_lossy(),
                            _ => downloads_title(lang).into(),
                        };
                        push_text(
                            &mut texts, label,
                            [content_x, cy, content_w, 60.0 * s],
                            (13.0 * s, text_pri), true, TextAlign::Left, None,
                        );
                    }
                    LocusItem::JobRun(job) => {
                        push_text(
                            &mut texts, &job.name,
                            [content_x, cy, content_w, 24.0 * s],
                            (15.0 * s, text_pri), true, TextAlign::Left, None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts, job.state.label(lang),
                            [content_x, cy, content_w, 22.0 * s],
                            (12.5 * s, text_sec), true, TextAlign::Left, None,
                        );
                        cy += 24.0 * s;
                        push_text(
                            &mut texts, &job.id,
                            [content_x, cy, content_w, 48.0 * s],
                            (12.5 * s, text_sec), false, TextAlign::Left, None,
                        );
                    }
                    LocusItem::Command(id) => {
                        let def = command_def(*id);
                        push_text(
                            &mut texts,
                            def.title(lang),
                            [content_x, cy, content_w, 24.0 * s],
                            (15.0 * s, text_pri),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts,
                            def.subtitle(lang),
                            [content_x, cy, content_w, 48.0 * s],
                            (12.5 * s, text_sec),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    LocusItem::GuideHotkey(hk) => {
                        push_text(
                            &mut texts,
                            &hk.keys,
                            [content_x, cy, content_w, 24.0 * s],
                            (15.0 * s, text_acc),
                            true,
                            TextAlign::Left,
                            None,
                        );
                        cy += 28.0 * s;
                        push_text(
                            &mut texts,
                            format!("[{}] {}", hk.category, hk.desc),
                            [content_x, cy, content_w, 60.0 * s],
                            (13.0 * s, text_pri),
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                }
            }
        }
    }

    // 4. Zone 3: Raycast Context Footer Bar (40px)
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

    // Left status or flash
    let left_status = if let Some(flash) = domain.locus.active_flash() {
        (format!("✓ {flash}"), text_acc)
    } else if downloads {
        (format!("{} · {}", lang.pick("파일", "Files"), selectables.len()), text_sec)
    } else if prefix == QueryPrefix::Windows {
        (format!("{} · {}", lang.pick("열린 창", "Windows"), selectables.len()), text_sec)
    } else if matches!(selected_item, Some(LocusItem::JobRun(_))) {
        let count = selectables.iter()
            .filter(|(_, item)| matches!(item, LocusItem::JobRun(_))).count();
        (
            format!("{} · {}", lang.pick("작업 실행 기록", "Job Runs"), count),
            text_sec,
        )
    } else if !domain.locus.store_online {
        (
            lang.pick("○ 저장소 오프라인 · 앱과 명령 사용 가능", "○ Store offline · Apps & Commands ready").to_string(),
            text_sec,
        )
    } else {
        (
            format!(
                "◆ {} · {} {}",
                domain.locus.active_space,
                lang.pick("항목", "Objects"), domain.locus.objects.len()
            ),
            text_sec,
        )
    };


    // Right action hints with keycaps
    let mut rx = w - pad_x;

    // Inspector toggle [^I]
    let insp_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "^I",
        [rx, footer_cy, s],
        is_light,
        text_sec,
        accent,
    );
    let insp_lbl_w = 56.0 * s;
    let insp_x = insp_kx - insp_lbl_w - 4.0 * s;
    push_text(
        &mut texts,
        lang.pick("상세", "Details"),
        [insp_x, footer_cy - footer_fs * 0.62, insp_lbl_w, 20.0 * s],
        (
            footer_fs,
            if domain.locus.inspector_open {
                text_acc
            } else {
                text_sec
            },
        ),
        false,
        TextAlign::Center,
        None,
    );
    hitboxes.push(HitBox {
        x: insp_x,
        y: footer_y + 4.0 * s,
        w: rx - insp_x,
        h: footer_h - 8.0 * s,
        action: ClickAction::LocusToggleInspector,
    });
    rx = insp_x - 10.0 * s;

    // Divider
    push_rect(
        &mut capsules,
        [rx, footer_cy - 7.0 * s, 1.0 * s, 14.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );
    rx -= 10.0 * s;

    // Actions [^K]
    let act_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "^K",
        [rx, footer_cy, s],
        is_light,
        text_pri,
        accent,
    );
    let act_lbl_w = 50.0 * s;
    let act_x = act_kx - act_lbl_w - 4.0 * s;
    push_text(
        &mut texts,
        lang.pick("작업", "Actions"),
        [act_x, footer_cy - footer_fs * 0.62, act_lbl_w, 20.0 * s],
        (footer_fs, text_pri),
        false,
        TextAlign::Center,
        None,
    );
    hitboxes.push(HitBox {
        x: act_x,
        y: footer_y + 4.0 * s,
        w: rx - act_x,
        h: footer_h - 8.0 * s,
        action: ClickAction::LocusToggleActions,
    });
    rx = act_x - 10.0 * s;

    // Divider
    push_rect(
        &mut capsules,
        [rx, footer_cy - 7.0 * s, 1.0 * s, 14.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );
    rx -= 10.0 * s;

    // Primary Action [↵]
    let primary_lbl = if is_create_form {
        lang.pick("만들기", "Create")
    } else {
        selected_item
            .as_ref()
            .map(|item| item.primary_action_label(lang))
            .unwrap_or(lang.pick("열기", "Open"))
    };
    let ret_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "↵",
        [rx, footer_cy, s],
        is_light,
        text_pri,
        accent,
    );
    let pri_w = (primary_lbl.chars().map(|c| if c.is_ascii() { 6.8 } else { 12.0 }).sum::<f32>() + 8.0) * s;
    push_text(
        &mut texts,
        primary_lbl,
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

    let status_w = (ret_kx - pri_w - 16.0*s - pad_x).max(0.0);
    if status_w >= footer_fs * 4.0 {
        push_text(
            &mut texts,
            truncate_chars(&left_status.0, (status_w / footer_fs) as usize),
            [pad_x, footer_cy - footer_fs * 0.62, status_w, 20.0 * s],
            (footer_fs, left_status.1),
            domain.locus.active_flash().is_some(),
            TextAlign::Left,
            None,
        );
    }

    // 5. Floating Action Panel Popover (Ctrl+K / Ctrl+M)
    match &domain.locus.action_panel {
        ActionPanelMode::Root { selected } => {
            if let Some(ref item) = selected_item {
                let actions = LocusState::actions_for_item(item, lang);
                let pop_w = 272.0 * s;
                let row_h = 34.0 * s;
                let hdr_h = 28.0 * s;
                let pop_h = hdr_h + (actions.len() as f32) * row_h + 10.0 * s;
                let pop_x = w - pop_w - 10.0 * s;
                let pop_y = footer_y - pop_h - 6.0 * s;
                let pop_bg = if is_light {
                    [0.95, 0.95, 0.97, 0.98]
                } else {
                    [0.022, 0.024, 0.032, 0.98]
                };

                push_rect(
                    &mut overlay_capsules,
                    [pop_x, pop_y, pop_w, pop_h],
                    10.0 * s,
                    1.0 * s,
                    pop_bg,
                    border_outer,
                    accent,
                );
                push_text(
                    &mut overlay_texts,
                    lang.pick("작업", "ACTIONS"),
                    [
                        pop_x + 12.0 * s,
                        pop_y + 8.0 * s,
                        pop_w - 24.0 * s,
                        16.0 * s,
                    ],
                    (10.0 * s, text_sec),
                    true,
                    TextAlign::Left,
                    None,
                );

                for (i, act) in actions.iter().enumerate() {
                    let ay = pop_y + hdr_h + (i as f32) * row_h;
                    let is_sel = i == *selected;
                    if is_sel {
                        push_rect(
                            &mut overlay_capsules,
                            [
                                pop_x + 6.0 * s,
                                ay + 1.0 * s,
                                pop_w - 12.0 * s,
                                row_h - 2.0 * s,
                            ],
                            7.0 * s,
                            1.0 * s,
                            row_sel_bg,
                            row_sel_border,
                            accent,
                        );
                    }
                    push_text(
                        &mut overlay_texts,
                        act.label,
                        [
                            pop_x + 14.0 * s,
                            ay + (row_h - 12.5 * s * 1.25) * 0.5,
                            pop_w - 72.0 * s,
                            row_h,
                        ],
                        (12.5 * s, text_pri),
                        is_sel,
                        TextAlign::Left,
                        None,
                    );
                    draw_keycap(
                        &mut overlay_capsules,
                        &mut overlay_texts,
                        act.shortcut,
                        [pop_x + pop_w - 12.0 * s, ay + row_h * 0.5, s],
                        is_light,
                        text_sec,
                        accent,
                    );
                    hitboxes.push(HitBox {
                        x: pop_x + 6.0 * s,
                        y: ay,
                        w: pop_w - 12.0 * s,
                        h: row_h,
                        action: ClickAction::LocusRunAction(i),
                    });
                }
            }
        }
        ActionPanelMode::MirrorPicker {
            object_id,
            selected,
        } => {
            let existing_spaces: Vec<String> = domain
                .locus
                .objects
                .iter()
                .find(|o| o.id == *object_id)
                .map(|o| o.spaces.clone())
                .unwrap_or_default();
            let pop_w = 272.0 * s;
            let row_h = 34.0 * s;
            let hdr_h = 28.0 * s;
            let visible = domain.locus.spaces.len().clamp(1, 8);
            let pop_h = hdr_h + (visible as f32) * row_h + 10.0 * s;
            let pop_x = w - pop_w - 10.0 * s;
            let pop_y = footer_y - pop_h - 6.0 * s;
            let pop_bg = if is_light {
                [0.98, 0.98, 0.99, 0.98]
            } else {
                [0.105, 0.112, 0.138, 0.97]
            };

            push_rect(
                &mut overlay_capsules,
                [pop_x, pop_y, pop_w, pop_h],
                10.0 * s,
                1.0 * s,
                pop_bg,
                border_outer,
                accent,
            );
            push_text(
                &mut overlay_texts,
                lang.pick("다른 공간에 표시", "MIRROR TO SPACE"),
                [
                    pop_x + 12.0 * s,
                    pop_y + 8.0 * s,
                    pop_w - 24.0 * s,
                    16.0 * s,
                ],
                (10.0 * s, text_acc),
                true,
                TextAlign::Left,
                None,
            );

            for (i, sp) in domain.locus.spaces.iter().take(8).enumerate() {
                let ay = pop_y + hdr_h + (i as f32) * row_h;
                let is_sel = i == *selected;
                let already = existing_spaces
                    .iter()
                    .any(|s_name| s_name.eq_ignore_ascii_case(&sp.name));
                if is_sel {
                    push_rect(
                        &mut overlay_capsules,
                        [
                            pop_x + 6.0 * s,
                            ay + 1.0 * s,
                            pop_w - 12.0 * s,
                            row_h - 2.0 * s,
                        ],
                        7.0 * s,
                        1.0 * s,
                        row_sel_bg,
                        row_sel_border,
                        accent,
                    );
                }
                push_text(
                    &mut overlay_texts,
                    format!("◆ {}", sp.name),
                    [
                        pop_x + 14.0 * s,
                        ay + (row_h - 12.5 * s * 1.25) * 0.5,
                        pop_w - 56.0 * s,
                        row_h,
                    ],
                    (12.5 * s, text_pri),
                    is_sel,
                    TextAlign::Left,
                    None,
                );
                if already {
                    overlay_icons.push(IconItem::lucide(
                        "check",
                        text_acc,
                        pop_x + pop_w - 28.0 * s,
                        ay + (row_h - 14.0 * s) * 0.5,
                        14.0 * s,
                    ));
                }
                hitboxes.push(HitBox {
                    x: pop_x + 6.0 * s,
                    y: ay,
                    w: pop_w - 12.0 * s,
                    h: row_h,
                    action: ClickAction::LocusMirrorPickSpace(i),
                });
            }
        }
        ActionPanelMode::Closed | ActionPanelMode::CreateSpace { .. } => {}
    }

    // Keep unused theme import quiet if needed
    let _ = theme::ACCENT_PRESETS;

    DrawerScene {
        capsules,
        icons,
        texts,
        overlay_capsules,
        overlay_icons,
        overlay_texts,
        hitboxes,
        areas_px: Vec::new(),
        desired_ime_rect,
    }
}


#[cfg(test)]
mod window_tests {
    use super::window_title;

    #[test]
    fn window_labels_keep_distinguishing_suffix_and_fallback() {
        assert_eq!(window_title("   ", "Browser", 10), "Browser");
        assert_eq!(window_title("plan\n2026", "Writer", 12), "plan 2026");
        let first = window_title("문서 작업 환경 - 개인", "Writer", 8);
        let second = window_title("문서 작업 환경 - 회사", "Writer", 8);
        assert_ne!(first, second);
        assert_eq!(first.chars().count(), 8);
        assert!(first.ends_with("개인"));
    }
}
