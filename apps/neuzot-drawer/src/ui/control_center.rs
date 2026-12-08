//! Raycast-inspired Unified Control Center UI (`SurfaceMode::ControlCenter`).
//!
//! Uses the same calibrated linear-RGBA Liquid Glass obsidian palette as
//! `ui/locus.rs` for visual unity across Neuzot 0S surfaces.

use glyphon::Color as TextColor;

use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::state::DomainState;
use crate::state::control_state::ControlSection;
use crate::ui::layout::DrawerScene;
use crate::ui::{ClickAction, HitBox};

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
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    font_size: f32,
    color: TextColor,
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
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn draw_keycap(
    capsules: &mut Vec<CapsuleInstance>,
    texts: &mut Vec<TextItem>,
    label: &str,
    right_x: f32,
    center_y: f32,
    s: f32,
    is_light: bool,
    text_col: TextColor,
    accent: [f32; 4],
) -> f32 {
    let fs = 10.5 * s;
    let kw = ((label.chars().count() as f32 * 6.8) + 11.0).max(20.0) * s;
    let kh = 20.0 * s;
    let kx = right_x - kw;
    let ky = center_y - kh * 0.5;
    let bg = if is_light {
        [0.0, 0.0, 0.0, 0.06]
    } else {
        [1.0, 1.0, 1.0, 0.07]
    };
    let bd = if is_light {
        [0.0, 0.0, 0.0, 0.12]
    } else {
        [1.0, 1.0, 1.0, 0.12]
    };
    push_rect(capsules, [kx, ky, kw, kh], 5.0 * s, 1.0 * s, bg, bd, accent);
    push_text(
        texts,
        label,
        kx,
        ky + (kh - fs * 1.25) * 0.5,
        kw,
        kh,
        fs,
        text_col,
        true,
        TextAlign::Center,
        None,
    );
    kx
}

pub(crate) fn build_control_center_scene(domain: &mut DomainState) -> DrawerScene {
    domain.control.clamp_selection();

    let phys_s = domain.drawer.scale.max(1) as f32;
    let ui = (domain.drawer.font_size / 13.0).clamp(1.0, 1.65);
    let s = phys_s * ui;
    let w = (domain.drawer.width as f32) * phys_s;
    let h = (domain.drawer.height as f32) * phys_s;
    let is_light = domain.theme.theme.is_light > 0.5;
    let accent = domain.theme.theme.accent;
    let text_pri = domain.theme.theme.text_primary;
    let text_sec = domain.theme.theme.text_secondary;
    let text_acc = domain.theme.theme.text_accent;

    let pal = neuzot_ui::GlassPalette::for_mode(is_light);
    let bg_main = pal.surface_main;
    let border_outer = pal.border_outer;
    let divider_col = pal.divider;
    let card_bg = pal.card_bg;
    let row_sel_bg = pal.row_selected;
    let row_sel_border = [0.0, 0.0, 0.0, 0.0];
    let pill_bg = pal.pill_bg;
    let footer_bg = pal.footer_bg;

    let mut capsules = Vec::new();
    let mut icons: Vec<IconItem> = Vec::new();
    let mut texts = Vec::new();
    let mut hitboxes = Vec::new();

    // Main panel
    push_rect(
        &mut capsules,
        [0.0, 0.0, w, h],
        14.0 * s,
        1.0 * s,
        bg_main,
        border_outer,
        accent,
    );

    let header_h = 54.0 * s;
    let footer_h = 40.0 * s;
    let pad_x = 16.0 * s;

    // Header bottom divider
    push_rect(
        &mut capsules,
        [1.0 * s, header_h - 1.0 * s, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    // Header Left: Icon + Title
    let ic_sz = 16.0 * s;
    icons.push(IconItem::lucide(
        "sliders-horizontal",
        text_acc,
        pad_x,
        (header_h - ic_sz) * 0.5,
        ic_sz,
    ));
    push_text(
        &mut texts,
        "Control Center",
        pad_x + ic_sz + 10.0 * s,
        (header_h - 15.0 * s * 1.25) * 0.5,
        160.0 * s,
        24.0 * s,
        15.0 * s,
        text_pri,
        true,
        TextAlign::Left,
        None,
    );

    // Header Right: Unified Recessed Glass Segmented Control (auto-sized for all sections)
    let seg_count = ControlSection::ALL.len() as f32;
    let seg_pad = 3.0 * s;
    let seg_h = 26.0 * s;
    let track_h = seg_h + seg_pad * 2.0;
    let track_y = (header_h - track_h) * 0.5;
    let seg_y = track_y + seg_pad;
    let seg_w = 78.0 * s;
    let seg_gap = 2.0 * s;
    let total_seg_w = seg_w * seg_count + seg_gap * (seg_count - 1.0) + seg_pad * 2.0;
    let track_x = w - pad_x - total_seg_w;

    push_rect(
        &mut capsules,
        [track_x, track_y, total_seg_w, track_h],
        9.0 * s,
        1.0 * s,
        pal.segmented_track,
        divider_col,
        accent,
    );

    for (idx, sec) in ControlSection::ALL.iter().enumerate() {
        let sx = track_x + seg_pad + (idx as f32) * (seg_w + seg_gap);
        let active = domain.control.section == *sec;
        if active {
            push_rect(
                &mut capsules,
                [sx, seg_y, seg_w, seg_h],
                6.5 * s,
                1.0 * s,
                pal.segmented_thumb,
                pal.segmented_thumb_border,
                accent,
            );
        }
        push_text(
            &mut texts,
            sec.label(),
            sx,
            seg_y + (seg_h - 11.5 * s * 1.25) * 0.5,
            seg_w,
            seg_h,
            11.5 * s,
            if active { text_pri } else { text_sec },
            active,
            TextAlign::Center,
            None,
        );
        hitboxes.push(HitBox {
            x: sx,
            y: seg_y,
            w: seg_w,
            h: seg_h,
            action: ClickAction::ControlSelectSection(idx),
        });
    }

    // Body region
    let body_top = header_h + 12.0 * s;
    let body_bottom = h - footer_h - 6.0 * s;
    let content_x = pad_x;
    let content_w = w - pad_x * 2.0;

    match domain.control.section {
        ControlSection::Audio => {
            let mut y = body_top;
            // Master Output Hero Card
            let card_h = 82.0 * s;
            push_rect(
                &mut capsules,
                [content_x, y, content_w, card_h],
                10.0 * s,
                1.0 * s,
                card_bg,
                divider_col,
                accent,
            );
            if let Some(sink) = domain.control.default_sink().cloned() {
                let vol_pct = (sink.volume * 100.0).round() as i32;
                let inner_x = content_x + 14.0 * s;
                let inner_w = content_w - 28.0 * s;
                push_text(
                    &mut texts,
                    "Master Output",
                    inner_x,
                    y + 10.0 * s,
                    140.0 * s,
                    16.0 * s,
                    10.0 * s,
                    text_sec,
                    true,
                    TextAlign::Left,
                    None,
                );
                push_text(
                    &mut texts,
                    truncate_chars(&sink.name, 46),
                    inner_x,
                    y + 26.0 * s,
                    inner_w - 220.0 * s,
                    22.0 * s,
                    13.5 * s,
                    text_pri,
                    true,
                    TextAlign::Left,
                    None,
                );

                // Quick buttons on right: [-5%] [+5%] [Mute]
                let btn_h = 26.0 * s;
                let btn_y = y + 16.0 * s;
                let mute_w = 66.0 * s;
                let mute_x = content_x + content_w - 14.0 * s - mute_w;
                push_rect(
                    &mut capsules,
                    [mute_x, btn_y, mute_w, btn_h],
                    7.0 * s,
                    1.0 * s,
                    if sink.muted {
                        [0.85, 0.25, 0.30, 0.25]
                    } else {
                        pill_bg
                    },
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    if sink.muted { "Muted" } else { "Mute" },
                    mute_x,
                    btn_y + (btn_h - 11.5 * s * 1.25) * 0.5,
                    mute_w,
                    btn_h,
                    11.5 * s,
                    if sink.muted { text_pri } else { text_sec },
                    sink.muted,
                    TextAlign::Center,
                    None,
                );
                hitboxes.push(HitBox {
                    x: mute_x,
                    y: btn_y,
                    w: mute_w,
                    h: btn_h,
                    action: ClickAction::ControlAudioMute(sink.id),
                });

                let step_w = 42.0 * s;
                let plus_x = mute_x - step_w - 6.0 * s;
                push_rect(
                    &mut capsules,
                    [plus_x, btn_y, step_w, btn_h],
                    7.0 * s,
                    1.0 * s,
                    pill_bg,
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    "+5%",
                    plus_x,
                    btn_y + (btn_h - 11.5 * s * 1.25) * 0.5,
                    step_w,
                    btn_h,
                    11.5 * s,
                    text_pri,
                    false,
                    TextAlign::Center,
                    None,
                );
                hitboxes.push(HitBox {
                    x: plus_x,
                    y: btn_y,
                    w: step_w,
                    h: btn_h,
                    action: ClickAction::ControlAudioVol(sink.id, 5),
                });

                let minus_x = plus_x - step_w - 6.0 * s;
                push_rect(
                    &mut capsules,
                    [minus_x, btn_y, step_w, btn_h],
                    7.0 * s,
                    1.0 * s,
                    pill_bg,
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    "-5%",
                    minus_x,
                    btn_y + (btn_h - 11.5 * s * 1.25) * 0.5,
                    step_w,
                    btn_h,
                    11.5 * s,
                    text_pri,
                    false,
                    TextAlign::Center,
                    None,
                );
                hitboxes.push(HitBox {
                    x: minus_x,
                    y: btn_y,
                    w: step_w,
                    h: btn_h,
                    action: ClickAction::ControlAudioVol(sink.id, -5),
                });

                // Volume progress bar
                let bar_y = y + 58.0 * s;
                let bar_h = 8.0 * s;
                let bar_w = inner_w - 48.0 * s;
                push_rect(
                    &mut capsules,
                    [inner_x, bar_y, bar_w, bar_h],
                    4.0 * s,
                    0.0,
                    pill_bg,
                    [0.0; 4],
                    accent,
                );
                let fill_w = (bar_w * (sink.volume / 1.0).clamp(0.0, 1.0)).max(6.0 * s);
                let fill_col = if sink.muted {
                    [0.45, 0.45, 0.50, 0.45]
                } else {
                    accent
                };
                push_rect(
                    &mut capsules,
                    [inner_x, bar_y, fill_w, bar_h],
                    4.0 * s,
                    0.0,
                    fill_col,
                    [0.0; 4],
                    accent,
                );
                push_text(
                    &mut texts,
                    format!("{vol_pct}%"),
                    inner_x + bar_w + 8.0 * s,
                    bar_y - 4.0 * s,
                    40.0 * s,
                    18.0 * s,
                    12.0 * s,
                    text_pri,
                    true,
                    TextAlign::Center,
                    None,
                );
            } else {
                push_text(
                    &mut texts,
                    "Probing PipeWire audio devices...",
                    content_x + 14.0 * s,
                    y + 30.0 * s,
                    content_w - 28.0 * s,
                    22.0 * s,
                    13.0 * s,
                    text_sec,
                    false,
                    TextAlign::Left,
                    None,
                );
            }
            y += card_h + 14.0 * s;

            // Sinks list
            let row_h = 38.0 * s;
            let mut global_idx = 0usize;
            push_text(
                &mut texts,
                "Output Devices",
                content_x + 4.0 * s,
                y,
                content_w,
                18.0 * s,
                10.5 * s,
                text_sec,
                true,
                TextAlign::Left,
                None,
            );
            y += 22.0 * s;
            for sink in &domain.control.snapshot.sinks {
                if y + row_h > body_bottom {
                    break;
                }
                let is_sel = domain.control.selected == global_idx;
                if is_sel {
                    push_rect(
                        &mut capsules,
                        [content_x, y, content_w, row_h - 2.0 * s],
                        8.0 * s,
                        0.0,
                        row_sel_bg,
                        row_sel_border,
                        accent,
                    );
                }
                push_text(
                    &mut texts,
                    if sink.is_default { "●" } else { "○" },
                    content_x + 14.0 * s,
                    y + (row_h - 12.0 * s * 1.25) * 0.5,
                    18.0 * s,
                    row_h,
                    12.0 * s,
                    if sink.is_default { text_acc } else { text_sec },
                    true,
                    TextAlign::Center,
                    None,
                );
                push_text(
                    &mut texts,
                    truncate_chars(&sink.name, 54),
                    content_x + 38.0 * s,
                    y + (row_h - 13.0 * s * 1.25) * 0.5,
                    content_w - 170.0 * s,
                    row_h,
                    13.0 * s,
                    text_pri,
                    is_sel || sink.is_default,
                    TextAlign::Left,
                    None,
                );
                let vol_lbl = if sink.muted {
                    "MUTED".to_string()
                } else {
                    format!("{}%", (sink.volume * 100.0).round() as i32)
                };
                push_text(
                    &mut texts,
                    vol_lbl,
                    content_x + content_w - 124.0 * s,
                    y + (row_h - 11.5 * s * 1.25) * 0.5,
                    50.0 * s,
                    row_h,
                    11.5 * s,
                    text_sec,
                    false,
                    TextAlign::Center,
                    None,
                );
                if sink.is_default {
                    let bw = 58.0 * s;
                    let bh = 20.0 * s;
                    push_rect(
                        &mut capsules,
                        [content_x + content_w - bw - 10.0 * s, y + (row_h - bh) * 0.5, bw, bh],
                        6.0 * s,
                        1.0 * s,
                        [accent[0], accent[1], accent[2], 0.024],
                        [accent[0], accent[1], accent[2], 0.07],
                        accent,
                    );
                    push_text(
                        &mut texts,
                        "Default",
                        content_x + content_w - bw - 10.0 * s,
                        y + (row_h - 10.5 * s * 1.25) * 0.5,
                        bw,
                        row_h,
                        10.5 * s,
                        text_acc,
                        false,
                        TextAlign::Center,
                        None,
                    );
                }
                hitboxes.push(HitBox {
                    x: content_x,
                    y,
                    w: content_w,
                    h: row_h,
                    action: ClickAction::ControlActivateItem(global_idx),
                });
                global_idx += 1;
                y += row_h;
            }

            // Sources list
            if !domain.control.snapshot.sources.is_empty() && y + 26.0 * s + row_h <= body_bottom {
                y += 10.0 * s;
                push_text(
                    &mut texts,
                    "Input Devices",
                    content_x + 4.0 * s,
                    y,
                    content_w,
                    18.0 * s,
                    10.5 * s,
                    text_sec,
                    true,
                    TextAlign::Left,
                    None,
                );
                y += 22.0 * s;
                for src in &domain.control.snapshot.sources {
                    if y + row_h > body_bottom {
                        break;
                    }
                    let is_sel = domain.control.selected == global_idx;
                    if is_sel {
                        push_rect(
                            &mut capsules,
                            [content_x, y, content_w, row_h - 2.0 * s],
                            8.0 * s,
                            0.0,
                            row_sel_bg,
                            row_sel_border,
                            accent,
                        );
                    }
                    push_text(
                        &mut texts,
                        if src.is_default { "●" } else { "○" },
                        content_x + 14.0 * s,
                        y + (row_h - 12.0 * s * 1.25) * 0.5,
                        18.0 * s,
                        row_h,
                        12.0 * s,
                        if src.is_default { text_acc } else { text_sec },
                        true,
                        TextAlign::Center,
                        None,
                    );
                    push_text(
                        &mut texts,
                        truncate_chars(&src.name, 54),
                        content_x + 38.0 * s,
                        y + (row_h - 13.0 * s * 1.25) * 0.5,
                        content_w - 170.0 * s,
                        row_h,
                        13.0 * s,
                        text_pri,
                        is_sel,
                        TextAlign::Left,
                        None,
                    );
                    let vol_lbl = if src.muted {
                        "MUTED".to_string()
                    } else {
                        format!("{}%", (src.volume * 100.0).round() as i32)
                    };
                    push_text(
                        &mut texts,
                        vol_lbl,
                        content_x + content_w - 124.0 * s,
                        y + (row_h - 11.5 * s * 1.25) * 0.5,
                        50.0 * s,
                        row_h,
                        11.5 * s,
                        text_sec,
                        false,
                        TextAlign::Center,
                        None,
                    );
                    hitboxes.push(HitBox {
                        x: content_x,
                        y,
                        w: content_w,
                        h: row_h,
                        action: ClickAction::ControlActivateItem(global_idx),
                    });
                    global_idx += 1;
                    y += row_h;
                }
            }
        }
        ControlSection::Network => {
            let mut y = body_top;
            let row_h = 44.0 * s;
            push_text(
                &mut texts,
                "NETWORK INTERFACES (NETWORKMANAGER)",
                content_x + 4.0 * s,
                y,
                content_w,
                18.0 * s,
                10.5 * s,
                text_sec,
                true,
                TextAlign::Left,
                None,
            );
            y += 24.0 * s;

            if domain.control.snapshot.net_devices.is_empty() {
                push_text(
                    &mut texts,
                    "No active network interfaces detected.",
                    content_x + 12.0 * s,
                    y + 12.0 * s,
                    content_w,
                    22.0 * s,
                    13.0 * s,
                    text_sec,
                    false,
                    TextAlign::Left,
                    None,
                );
            } else {
                for (i, dev) in domain.control.snapshot.net_devices.iter().enumerate() {
                    if y + row_h > body_bottom {
                        break;
                    }
                    let is_sel = domain.control.selected == i;
                    let connected = dev.state == "connected";
                    push_rect(
                        &mut capsules,
                        [content_x, y, content_w, row_h - 4.0 * s],
                        8.0 * s,
                        1.0 * s,
                        if is_sel { row_sel_bg } else { card_bg },
                        if is_sel { row_sel_border } else { divider_col },
                        accent,
                    );
                    icons.push(IconItem::lucide(
                        "globe",
                        if connected { text_acc } else { text_sec },
                        content_x + 14.0 * s,
                        y + (row_h - 4.0 * s - 16.0 * s) * 0.5,
                        16.0 * s,
                    ));
                    let title = if dev.connection.is_empty() {
                        format!("{} ({})", dev.device, dev.kind)
                    } else {
                        format!("{} · {}", dev.connection, dev.device)
                    };
                    push_text(
                        &mut texts,
                        truncate_chars(&title, 48),
                        content_x + 40.0 * s,
                        y + (row_h - 4.0 * s - 13.5 * s * 1.25) * 0.5,
                        content_w - 170.0 * s,
                        row_h,
                        13.5 * s,
                        text_pri,
                        is_sel || connected,
                        TextAlign::Left,
                        None,
                    );
                    let bw = 88.0 * s;
                    let bh = 22.0 * s;
                    push_rect(
                        &mut capsules,
                        [
                            content_x + content_w - bw - 10.0 * s,
                            y + (row_h - 4.0 * s - bh) * 0.5,
                            bw,
                            bh,
                        ],
                        6.0 * s,
                        0.0,
                        if connected {
                            [accent[0], accent[1], accent[2], 0.20]
                        } else {
                            pill_bg
                        },
                        [0.0; 4],
                        accent,
                    );
                    push_text(
                        &mut texts,
                        &dev.state,
                        content_x + content_w - bw - 10.0 * s,
                        y + (row_h - 4.0 * s - 11.0 * s * 1.25) * 0.5,
                        bw,
                        row_h,
                        11.0 * s,
                        if connected { text_acc } else { text_sec },
                        connected,
                        TextAlign::Center,
                        None,
                    );
                    y += row_h + 4.0 * s;
                }
            }

            if let Some(wifi_on) = domain.control.snapshot.wifi_enabled {
                let btn_w = 148.0 * s;
                let btn_h = 32.0 * s;
                push_rect(
                    &mut capsules,
                    [content_x, y + 8.0 * s, btn_w, btn_h],
                    8.0 * s,
                    1.0 * s,
                    pill_bg,
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    if wifi_on { "Disable Wi-Fi" } else { "Enable Wi-Fi" },
                    content_x,
                    y + 8.0 * s + (btn_h - 12.0 * s * 1.25) * 0.5,
                    btn_w,
                    btn_h,
                    12.0 * s,
                    text_pri,
                    true,
                    TextAlign::Center,
                    None,
                );
                hitboxes.push(HitBox {
                    x: content_x,
                    y: y + 8.0 * s,
                    w: btn_w,
                    h: btn_h,
                    action: ClickAction::ControlToggleWifi,
                });
            }
        }
        ControlSection::Bluetooth => {
            let mut y = body_top;
            let bt = &domain.control.snapshot.bluetooth;
            if !bt.adapter_present {
                let card_h = 84.0 * s;
                push_rect(
                    &mut capsules,
                    [content_x, y, content_w, card_h],
                    10.0 * s,
                    1.0 * s,
                    card_bg,
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    "No Bluetooth Adapter Detected",
                    content_x + 18.0 * s,
                    y + 20.0 * s,
                    content_w - 36.0 * s,
                    22.0 * s,
                    14.0 * s,
                    text_pri,
                    true,
                    TextAlign::Left,
                    None,
                );
                push_text(
                    &mut texts,
                    "/sys/class/bluetooth is empty on this host. Connect a USB Bluetooth dongle and press R to refresh.",
                    content_x + 18.0 * s,
                    y + 46.0 * s,
                    content_w - 36.0 * s,
                    20.0 * s,
                    12.0 * s,
                    text_sec,
                    false,
                    TextAlign::Left,
                    None,
                );
            } else {
                let btn_w = 156.0 * s;
                let btn_h = 30.0 * s;
                push_rect(
                    &mut capsules,
                    [content_x, y, btn_w, btn_h],
                    7.0 * s,
                    1.0 * s,
                    if bt.powered {
                        [accent[0], accent[1], accent[2], 0.20]
                    } else {
                        pill_bg
                    },
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    if bt.powered {
                        "Bluetooth: On"
                    } else {
                        "Bluetooth: Off"
                    },
                    content_x,
                    y + (btn_h - 12.0 * s * 1.25) * 0.5,
                    btn_w,
                    btn_h,
                    12.0 * s,
                    if bt.powered { text_acc } else { text_sec },
                    true,
                    TextAlign::Center,
                    None,
                );
                hitboxes.push(HitBox {
                    x: content_x,
                    y,
                    w: btn_w,
                    h: btn_h,
                    action: ClickAction::ControlToggleBtPower,
                });
                y += btn_h + 16.0 * s;

                let row_h = 38.0 * s;
                for (i, dev) in bt.devices.iter().enumerate() {
                    if y + row_h > body_bottom {
                        break;
                    }
                    let is_sel = domain.control.selected == i;
                    if is_sel {
                        push_rect(
                            &mut capsules,
                            [content_x, y, content_w, row_h - 2.0 * s],
                            8.0 * s,
                            1.0 * s,
                            row_sel_bg,
                            row_sel_border,
                            accent,
                        );
                    }
                    push_text(
                        &mut texts,
                        &dev.name,
                        content_x + 14.0 * s,
                        y + (row_h - 13.0 * s * 1.25) * 0.5,
                        content_w - 140.0 * s,
                        row_h,
                        13.0 * s,
                        text_pri,
                        is_sel || dev.connected,
                        TextAlign::Left,
                        None,
                    );
                    push_text(
                        &mut texts,
                        if dev.connected { "Connected" } else { "Paired" },
                        content_x + content_w - 96.0 * s,
                        y + (row_h - 11.5 * s * 1.25) * 0.5,
                        84.0 * s,
                        row_h,
                        11.5 * s,
                        if dev.connected { text_acc } else { text_sec },
                        dev.connected,
                        TextAlign::Center,
                        None,
                    );
                    hitboxes.push(HitBox {
                        x: content_x,
                        y,
                        w: content_w,
                        h: row_h,
                        action: ClickAction::ControlActivateItem(i),
                    });
                    y += row_h;
                }
            }
        }
        ControlSection::Display => {
            let mut y = body_top;
            if let Some(out) = domain.control.snapshot.displays.first() {
                let card_h = 62.0 * s;
                push_rect(
                    &mut capsules,
                    [content_x, y, content_w, card_h],
                    10.0 * s,
                    1.0 * s,
                    card_bg,
                    divider_col,
                    accent,
                );
                push_text(
                    &mut texts,
                    format!("{} · {}", out.name, out.model),
                    content_x + 14.0 * s,
                    y + 12.0 * s,
                    content_w - 28.0 * s,
                    20.0 * s,
                    14.0 * s,
                    text_pri,
                    true,
                    TextAlign::Left,
                    None,
                );
                let cur_mode = out
                    .modes
                    .iter()
                    .find(|m| m.current)
                    .map(|m| m.label())
                    .unwrap_or_else(|| "Unknown mode".to_string());
                push_text(
                    &mut texts,
                    format!("Active mode: {cur_mode}"),
                    content_x + 14.0 * s,
                    y + 36.0 * s,
                    content_w - 28.0 * s,
                    18.0 * s,
                    12.0 * s,
                    text_acc,
                    false,
                    TextAlign::Left,
                    None,
                );
                y += card_h + 14.0 * s;

                push_text(
                    &mut texts,
                    "AVAILABLE MODES (WLR-RANDR)",
                    content_x + 4.0 * s,
                    y,
                    content_w,
                    18.0 * s,
                    10.5 * s,
                    text_sec,
                    true,
                    TextAlign::Left,
                    None,
                );
                y += 22.0 * s;

                let row_h = 36.0 * s;
                for (i, mode) in out.modes.iter().take(8).enumerate() {
                    if y + row_h > body_bottom {
                        break;
                    }
                    let is_sel = domain.control.selected == i;
                    if is_sel {
                        push_rect(
                            &mut capsules,
                            [content_x, y, content_w, row_h - 2.0 * s],
                            8.0 * s,
                            0.0,
                            row_sel_bg,
                            row_sel_border,
                            accent,
                        );
                    }
                    push_text(
                        &mut texts,
                        mode.label(),
                        content_x + 16.0 * s,
                        y + (row_h - 13.0 * s * 1.25) * 0.5,
                        content_w - 160.0 * s,
                        row_h,
                        13.0 * s,
                        text_pri,
                        is_sel || mode.current,
                        TextAlign::Left,
                        None,
                    );
                    if mode.current || mode.preferred {
                        let badge = if mode.current { "Current" } else { "Preferred" };
                        let bw = 68.0 * s;
                        let bh = 20.0 * s;
                        push_rect(
                            &mut capsules,
                            [
                                content_x + content_w - bw - 10.0 * s,
                                y + (row_h - bh) * 0.5,
                                bw,
                                bh,
                            ],
                            6.0 * s,
                            0.0,
                            if mode.current {
                                [accent[0], accent[1], accent[2], 0.20]
                            } else {
                                pill_bg
                            },
                            [0.0; 4],
                            accent,
                        );
                        push_text(
                            &mut texts,
                            badge,
                            content_x + content_w - bw - 10.0 * s,
                            y + (row_h - 10.5 * s * 1.25) * 0.5,
                            bw,
                            row_h,
                            10.5 * s,
                            if mode.current { text_acc } else { text_sec },
                            mode.current,
                            TextAlign::Center,
                            None,
                        );
                    }
                    hitboxes.push(HitBox {
                        x: content_x,
                        y,
                        w: content_w,
                        h: row_h,
                        action: ClickAction::ControlActivateItem(i),
                    });
                    y += row_h;
                }
            } else {
                push_text(
                    &mut texts,
                    "Probing Wayland displays via wlr-randr...",
                    content_x + 12.0 * s,
                    y + 12.0 * s,
                    content_w,
                    22.0 * s,
                    13.0 * s,
                    text_sec,
                    false,
                    TextAlign::Left,
                    None,
                );
            }
        }
        ControlSection::Notifications => {
            let mut y = body_top;
            // 1. Media Now-Playing Bar
            let media_h = 62.0 * s;
            push_rect(
                &mut capsules,
                [content_x, y, content_w, media_h],
                10.0 * s,
                1.0 * s,
                card_bg,
                divider_col,
                accent,
            );
            let (m_title, m_sub, is_playing) = match &domain.control.snapshot.media {
                Some(m) => (
                    truncate_chars(&m.title, 40),
                    format!(
                        "{} · {}",
                        if m.artist.is_empty() { "Unknown Artist" } else { &m.artist },
                        m.player
                    ),
                    m.status.eq_ignore_ascii_case("playing"),
                ),
                None => (
                    "No Active Media".to_string(),
                    "MPRIS · playerctl idle".to_string(),
                    false,
                ),
            };
            push_text(
                &mut texts,
                m_title,
                content_x + 14.0 * s,
                y + 12.0 * s,
                content_w - 170.0 * s,
                20.0 * s,
                13.5 * s,
                text_pri,
                false,
                TextAlign::Left,
                None,
            );
            push_text(
                &mut texts,
                truncate_chars(&m_sub, 44),
                content_x + 14.0 * s,
                y + 34.0 * s,
                content_w - 170.0 * s,
                18.0 * s,
                11.5 * s,
                text_sec,
                false,
                TextAlign::Left,
                None,
            );
            let btn_w = 34.0 * s;
            let btn_h = 28.0 * s;
            let btn_y = y + (media_h - btn_h) * 0.5;
            let mut bx = content_x + content_w - 14.0 * s - (btn_w * 3.0 + 12.0 * s);
            for (icon_name, act) in [
                ("skip-back", ClickAction::ControlMediaPrev),
                (if is_playing { "pause" } else { "play" }, ClickAction::ControlMediaPlayPause),
                ("skip-forward", ClickAction::ControlMediaNext),
            ] {
                push_rect(
                    &mut capsules,
                    [bx, btn_y, btn_w, btn_h],
                    7.0 * s,
                    1.0 * s,
                    pill_bg,
                    divider_col,
                    accent,
                );
                let ic = 13.0 * s;
                icons.push(IconItem::lucide(
                    icon_name,
                    text_pri,
                    bx + (btn_w - ic) * 0.5,
                    btn_y + (btn_h - ic) * 0.5,
                    ic,
                ));
                hitboxes.push(HitBox { x: bx, y: btn_y, w: btn_w, h: btn_h, action: act });
                bx += btn_w + 6.0 * s;
            }
            y += media_h + 12.0 * s;

            // 2. Notifications Header + DND Toggle + Clear All
            push_text(
                &mut texts,
                "Notifications",
                content_x + 4.0 * s,
                y + 4.0 * s,
                200.0 * s,
                20.0 * s,
                11.5 * s,
                text_sec,
                false,
                TextAlign::Left,
                None,
            );
            let clear_w = 68.0 * s;
            let dnd_w = 96.0 * s;
            let ctrl_h = 24.0 * s;
            let clear_x = content_x + content_w - clear_w;
            let dnd_x = clear_x - dnd_w - 8.0 * s;
            let dnd_on = domain.control.snapshot.dnd_enabled;
            push_rect(
                &mut capsules,
                [dnd_x, y, dnd_w, ctrl_h],
                6.0 * s,
                1.0 * s,
                if dnd_on { [accent[0], accent[1], accent[2], 0.14] } else { pill_bg },
                if dnd_on { [accent[0], accent[1], accent[2], 0.36] } else { divider_col },
                accent,
            );
            push_text(
                &mut texts,
                if dnd_on { "DND: On" } else { "DND: Off" },
                dnd_x,
                y + (ctrl_h - 11.0 * s * 1.25) * 0.5,
                dnd_w,
                ctrl_h,
                11.0 * s,
                if dnd_on { text_acc } else { text_sec },
                false,
                TextAlign::Center,
                None,
            );
            hitboxes.push(HitBox {
                x: dnd_x,
                y,
                w: dnd_w,
                h: ctrl_h,
                action: ClickAction::ControlToggleDnd,
            });
            push_rect(
                &mut capsules,
                [clear_x, y, clear_w, ctrl_h],
                6.0 * s,
                1.0 * s,
                pill_bg,
                divider_col,
                accent,
            );
            push_text(
                &mut texts,
                "Clear",
                clear_x,
                y + (ctrl_h - 11.0 * s * 1.25) * 0.5,
                clear_w,
                ctrl_h,
                11.0 * s,
                text_sec,
                false,
                TextAlign::Center,
                None,
            );
            hitboxes.push(HitBox {
                x: clear_x,
                y,
                w: clear_w,
                h: ctrl_h,
                action: ClickAction::ControlClearNotifications,
            });
            y += ctrl_h + 10.0 * s;

            // 3. Notification History List
            let row_h = 44.0 * s;
            if domain.control.snapshot.notifications.is_empty() {
                push_text(
                    &mut texts,
                    "No recent notifications.",
                    content_x + 8.0 * s,
                    y + 12.0 * s,
                    content_w,
                    22.0 * s,
                    13.0 * s,
                    text_sec,
                    false,
                    TextAlign::Left,
                    None,
                );
            } else {
                for (i, n) in domain.control.snapshot.notifications.iter().take(12).enumerate() {
                    if y + row_h > body_bottom {
                        break;
                    }
                    let is_sel = domain.control.selected == i;
                    if is_sel {
                        push_rect(
                            &mut capsules,
                            [content_x, y, content_w, row_h - 2.0 * s],
                            8.0 * s,
                            0.0,
                            row_sel_bg,
                            row_sel_border,
                            accent,
                        );
                    }
                    push_text(
                        &mut texts,
                        truncate_chars(&n.summary, 48),
                        content_x + 12.0 * s,
                        y + 6.0 * s,
                        content_w - 130.0 * s,
                        18.0 * s,
                        13.0 * s,
                        text_pri,
                        false,
                        TextAlign::Left,
                        None,
                    );
                    if !n.body.trim().is_empty() {
                        push_text(
                            &mut texts,
                            truncate_chars(n.body.trim(), 60),
                            content_x + 12.0 * s,
                            y + 24.0 * s,
                            content_w - 130.0 * s,
                            16.0 * s,
                            11.5 * s,
                            text_sec,
                            false,
                            TextAlign::Left,
                            None,
                        );
                    }
                    let app_lbl = truncate_chars(&n.app_name, 16);
                    push_text(
                        &mut texts,
                        app_lbl,
                        content_x + content_w - 110.0 * s,
                        y + (row_h - 11.0 * s * 1.25) * 0.5,
                        100.0 * s,
                        row_h,
                        11.0 * s,
                        text_sec,
                        false,
                        TextAlign::Center,
                        None,
                    );
                    y += row_h;
                }
            }
        }
    }

    // Footer Bar (40px)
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
    let left_txt = if let Some(flash) = domain.control.active_flash() {
        (format!("✓ {flash}"), text_acc)
    } else {
        let summary = match domain.control.section {
            ControlSection::Audio => format!(
                "PipeWire · {} sinks · {} sources",
                domain.control.snapshot.sinks.len(),
                domain.control.snapshot.sources.len()
            ),
            ControlSection::Network => format!(
                "NetworkManager · {} interfaces",
                domain.control.snapshot.net_devices.len()
            ),
            ControlSection::Bluetooth => {
                if domain.control.snapshot.bluetooth.adapter_present {
                    format!(
                        "BlueZ · {} paired devices",
                        domain.control.snapshot.bluetooth.devices.len()
                    )
                } else {
                    "BlueZ · No adapter".to_string()
                }
            }
            ControlSection::Display => format!(
                "wlr-randr · {} output(s)",
                domain.control.snapshot.displays.len()
            ),
            ControlSection::Notifications => format!(
                "neuzot-notify · {} alerts · DND {}",
                domain.control.snapshot.notifications.len(),
                if domain.control.snapshot.dnd_enabled { "On" } else { "Off" }
            ),
        };
        (summary, text_sec)
    };
    push_text(
        &mut texts,
        left_txt.0,
        pad_x,
        footer_cy - footer_fs * 0.62,
        w * 0.44,
        20.0 * s,
        footer_fs,
        left_txt.1,
        domain.control.active_flash().is_some(),
        TextAlign::Left,
        None,
    );

    // Right keycaps
    let mut rx = w - pad_x;
    let esc_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "Esc",
        rx,
        footer_cy,
        s,
        is_light,
        text_sec,
        accent,
    );
    let close_w = 42.0 * s;
    push_text(
        &mut texts,
        "Close",
        esc_kx - close_w - 4.0 * s,
        footer_cy - footer_fs * 0.62,
        close_w,
        20.0 * s,
        footer_fs,
        text_sec,
        false,
        TextAlign::Center,
        None,
    );
    rx = esc_kx - close_w - 14.0 * s;

    let ref_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "R",
        rx,
        footer_cy,
        s,
        is_light,
        text_sec,
        accent,
    );
    let ref_w = 50.0 * s;
    push_text(
        &mut texts,
        "Refresh",
        ref_kx - ref_w - 4.0 * s,
        footer_cy - footer_fs * 0.62,
        ref_w,
        20.0 * s,
        footer_fs,
        text_sec,
        false,
        TextAlign::Center,
        None,
    );
    rx = ref_kx - ref_w - 14.0 * s;

    if domain.control.section == ControlSection::Audio {
        let m_kx = draw_keycap(
            &mut capsules,
            &mut texts,
            "M",
            rx,
            footer_cy,
            s,
            is_light,
            text_pri,
            accent,
        );
        let m_w = 36.0 * s;
        push_text(
            &mut texts,
            "Mute",
            m_kx - m_w - 4.0 * s,
            footer_cy - footer_fs * 0.62,
            m_w,
            20.0 * s,
            footer_fs,
            text_pri,
            false,
            TextAlign::Center,
            None,
        );
        rx = m_kx - m_w - 14.0 * s;

        let v_kx = draw_keycap(
            &mut capsules,
            &mut texts,
            "←/→",
            rx,
            footer_cy,
            s,
            is_light,
            text_pri,
            accent,
        );
        let v_w = 26.0 * s;
        push_text(
            &mut texts,
            "Vol",
            v_kx - v_w - 4.0 * s,
            footer_cy - footer_fs * 0.62,
            v_w,
            20.0 * s,
            footer_fs,
            text_pri,
            false,
            TextAlign::Center,
            None,
        );
        rx = v_kx - v_w - 14.0 * s;
    }

    let ret_kx = draw_keycap(
        &mut capsules,
        &mut texts,
        "↵",
        rx,
        footer_cy,
        s,
        is_light,
        text_pri,
        accent,
    );
    let act_lbl = match domain.control.section {
        ControlSection::Audio => "Set Default",
        ControlSection::Display => "Apply Mode",
        ControlSection::Bluetooth => "Connect",
        ControlSection::Network => "Select",
        ControlSection::Notifications => "Toggle DND",
    };
    let act_w = (act_lbl.chars().count() as f32 * 6.8 + 8.0) * s;
    push_text(
        &mut texts,
        act_lbl,
        ret_kx - act_w - 4.0 * s,
        footer_cy - footer_fs * 0.62,
        act_w,
        20.0 * s,
        footer_fs,
        text_pri,
        true,
        TextAlign::Center,
        None,
    );

    DrawerScene {
        capsules,
        icons,
        texts,
        overlay_capsules: Vec::new(),
        overlay_icons: Vec::new(),
        overlay_texts: Vec::new(),
        hitboxes,
        desired_ime_rect: None,
    }
}
