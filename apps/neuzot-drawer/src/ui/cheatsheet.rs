use crate::cheatsheet::{KeybindItem, KeybindSection};
use crate::renderer::{TextAlign, TextItem};
use crate::state::DomainState;
use crate::state::scrollbar::{ScrollBar, ScrollTarget};
use crate::ui::{ClickAction, UiFrame};

// Prefer the original chord. On narrow cards remove separator padding
// before adjusting its size. Never truncate the key that distinguishes it.
pub(super) fn keycap(combo: &str, available: f32, font: f32, scale: f32) -> (String, f32, f32) {
    let units = |label: &str| {
        label
            .chars()
            .map(|ch| if ch.is_ascii() { 0.62 } else { 1.0 })
            .sum::<f32>()
            .max(1.0)
    };
    let pad = 14.0 * scale;
    let label = if units(combo) * font + pad <= available {
        combo.to_owned()
    } else {
        combo.replace(" + ", "+")
    };
    let size = font.min((available - pad).max(1.0) / units(&label));
    let width = (units(&label) * size + pad)
        .max(38.0 * scale)
        .min(available);
    (label, size, width)
}

type Card<'a> = (&'a KeybindSection, usize, &'a [KeybindItem]);

fn cards(domain: &DomainState) -> impl Iterator<Item = Card<'_>> {
    // Use logical pixels. Subtract the outer padding, header and card chrome
    // using the same metrics as the frame, then split oversized groups.
    let ui = (domain.drawer.font_size / 13.0).clamp(0.8, 1.8);
    let body = domain.drawer.height as f32 - 54.0 - (32.0 + 40.0) * ui;
    let rows = (body / (24.0 * ui)).floor().clamp(1.0, 10.0) as usize;
    domain.kbd.cheatsheet_sections.iter().flat_map(move |sec| {
        sec.items
            .chunks(rows)
            .enumerate()
            .map(move |(i, items)| (sec, i * rows, items))
    })
}

fn columns(domain: &DomainState) -> usize {
    let ui = (domain.drawer.font_size / 13.0).clamp(0.8, 1.8);
    if domain.drawer.width as f32 >= 600.0 * ui + 46.0 {
        2
    } else {
        1
    }
}

// Plan in logical pixels. The last scroll position is the first one that
// fits every remaining card, so the thumb is stable and no blank tail follows.
fn positions(domain: &DomainState, cards: &[Card<'_>]) -> impl Iterator<Item = (usize, f32, f32)> {
    let cols = columns(domain);
    let ui = (domain.drawer.font_size / 13.0).clamp(0.8, 1.8);
    let mut next_y = [28.0 + 32.0 * ui; 2];
    cards.iter().map_while(move |(_, _, items)| {
        let col = usize::from(cols == 2 && next_y[1] < next_y[0]);
        let y = next_y[col];
        let height = (40.0 + items.len() as f32 * 24.0) * ui + 10.0;
        next_y[col] += height + 10.0;
        (y + height <= domain.drawer.height as f32 - 16.0).then_some((col, y, height))
    })
}

fn last_start(domain: &DomainState, cards: &[Card<'_>]) -> usize {
    (0..cards.len())
        .find(|&start| positions(domain, &cards[start..]).count() == cards.len() - start)
        .unwrap_or_else(|| cards.len().saturating_sub(1))
}

pub(crate) fn scroll_limit(domain: &DomainState) -> usize {
    last_start(domain, &cards(domain).collect::<Vec<_>>())
}

/// Build the shortcut overlay using the same card boundaries as the scroll handler.
pub(crate) fn build_cheatsheet_frame<'a>(domain: &'a DomainState) -> UiFrame<'a> {
    let lang = domain.theme.ui_config.language;
    let s = domain.drawer.scale.max(1) as f32;
    let ui = (domain.drawer.font_size / 13.0).clamp(0.8, 1.8);
    let w = (domain.drawer.width as f32) * s;
    let h = (domain.drawer.height as f32) * s;
    let pad = 16.0 * s;
    let th = &domain.theme.theme;

    let mut frame =
        UiFrame::new(s, th, domain.drawer.hovered_action).with_hover_t(domain.drawer.anim_hover_t);

    frame.surface(
        0.0,
        0.0,
        w,
        h,
        frame.radius_lg,
        frame.border_w,
        th.bg_base,
        th.hairline_border,
        0.0,
        0.0,
    );

    let header_h = 32.0 * s * ui;
    let short_title = w < (440.0 * ui + 250.0) * s;
    let show_progress = w >= (220.0 * ui + 250.0) * s;
    frame.texts.push(TextItem {
        spans: Vec::new(),
        text: if short_title {
            lang.pick("키보드 단축키", "Keyboard shortcuts")
        } else {
            lang.pick(
                "키보드 단축키  ·  Esc 닫기  ·  ↑↓ 스크롤",
                "Keyboard shortcuts  ·  Esc close  ·  ↑↓ scroll",
            )
        }
        .to_string(),
        left: pad,
        top: pad + (header_h - 14.0 * s * ui * 1.25) * 0.5,
        width: (w - 2.0 * pad - header_h - if show_progress { 178.0 * s } else { 8.0 * s })
            .max(1.0),
        height: header_h,
        font_size: 14.0 * s * ui,
        color: th.text_accent,
        bold: true,
        align: TextAlign::Left,
        clip_y: None,
    });

    let close_w = header_h;
    let close_x = w - pad - close_w;
    frame.pill_button(
        close_x,
        pad,
        close_w,
        header_h,
        "×",
        15.0 * s * ui,
        th.text_primary,
        false,
        false,
        true,
        ClickAction::CloseDrawer,
    );

    let cols = columns(domain);
    let col_gap = 14.0 * s;
    let col_w = (w - pad * 2.0 - col_gap * ((cols - 1) as f32)) / (cols as f32);
    let cards: Vec<_> = cards(domain).collect();
    let card_count = cards.len();
    let last = last_start(domain, &cards);
    let skip = domain.kbd.cheatsheet_scroll.min(last);
    let item_fs = 11.0 * s * ui;
    let title_fs = 12.2 * s * ui;
    let row_step = 24.0 * s * ui;
    let mut shown_cards = 0usize;

    let page = &cards[skip..];
    for ((col, y, height), &(sec, offset, items)) in positions(domain, page).zip(page) {
        let card_x = pad + (col as f32) * (col_w + col_gap);
        let card_y = y * s;
        let card_h = height * s;
        shown_cards += 1;

        frame.surface(
            card_x,
            card_y,
            col_w,
            card_h,
            frame.radius_md,
            1.0 * s,
            th.bg_elevated,
            th.hairline_border,
            0.0,
            0.0,
        );
        let title_w = (col_w - (24.0 * s)).max(40.0 * s);
        let title = if items.len() < sec.items.len() {
            format!(
                "{} · {}–{} / {}",
                sec.title,
                offset + 1,
                offset + items.len(),
                sec.items.len()
            )
        } else {
            sec.title.clone()
        };
        frame.texts.push(TextItem {
            spans: Vec::new(),
            text: truncate_cs(&title, title_w, title_fs),
            left: card_x + (12.0 * s),
            top: card_y + (10.0 * s),
            width: title_w,
            height: 22.0 * s * ui,
            font_size: title_fs,
            color: th.text_accent,
            bold: true,
            align: TextAlign::Left,
            clip_y: Some([card_y + 8.0 * s, card_y + 34.0 * s * ui]),
        });

        let inner_x = card_x + (12.0 * s);
        let inner_w = (col_w - (24.0 * s)).max(80.0 * s);
        let combo_max_w = inner_w * 0.62;
        let keycap_fs = (item_fs * 0.92).max(9.5 * s);
        let keycap_h = (row_step - 4.0 * s).max(16.0 * s);
        for (idx, item) in items.iter().enumerate() {
            let (combo_txt, keycap_fs, badge_w) = keycap(&item.combo, combo_max_w, keycap_fs, s);
            let desc_w = (inner_w - badge_w - 10.0 * s).max(1.0);
            let ry = card_y + (38.0 * s * ui) + (idx as f32) * row_step;
            let row_clip = Some([ry - 1.0 * s, ry + row_step - 1.0 * s]);

            // 좌측: 기능 (제목 — Bold, text_primary)
            frame.texts.push(TextItem {
                spans: Vec::new(),
                text: truncate_cs(&item.desc, desc_w, item_fs),
                left: inner_x,
                top: ry + (row_step - item_fs * 1.2) * 0.5,
                width: desc_w,
                height: row_step,
                font_size: item_fs,
                color: th.text_primary,
                bold: true,
                align: TextAlign::Left,
                clip_y: row_clip,
            });

            // 우측: 키맵 배지 (내용 — 우측 정렬 키캡 pill)
            let badge_x = inner_x + inner_w - badge_w;
            let badge_y = ry + (row_step - keycap_h) * 0.5;
            frame.surface(
                badge_x,
                badge_y,
                badge_w,
                keycap_h,
                5.0 * s,
                1.0 * s,
                th.bg_surface_high,
                th.hairline_border,
                0.0,
                0.0,
            );
            frame.texts.push(TextItem {
                spans: Vec::new(),
                text: combo_txt,
                left: badge_x,
                top: badge_y + (keycap_h - keycap_fs * 1.2) * 0.5,
                width: badge_w,
                height: keycap_h,
                font_size: keycap_fs,
                color: th.text_accent,
                bold: true,
                align: TextAlign::Center,
                clip_y: row_clip,
            });
        }
    }

    if show_progress && card_count > 0 {
        let count = |list: &[Card<'_>]| list.iter().map(|(_, _, items)| items.len()).sum::<usize>();
        let before = count(&cards[..skip]);
        let end = before + count(&page[..shown_cards]);
        let prog_lbl = format!("{}–{} / {}", (before + 1).min(end), end, count(&cards));
        let prog_fs = (10.5 * s * ui).clamp(10.0 * s, 14.0 * s);
        let prog_w = ((prog_lbl.chars().count() as f32) * prog_fs * 0.72 + 18.0 * s)
            .clamp(84.0 * s, 160.0 * s);
        let prog_x = close_x - prog_w - 8.0 * s;
        frame.surface(
            prog_x,
            pad + 2.0 * s,
            prog_w,
            header_h - 4.0 * s,
            (header_h - 4.0 * s) * 0.5,
            1.0 * s,
            th.bg_elevated,
            th.hairline_border,
            0.0,
            0.0,
        );
        frame.texts.push(TextItem {
            spans: Vec::new(),
            text: prog_lbl,
            left: prog_x,
            top: pad + (header_h - prog_fs * 1.2) * 0.5,
            width: prog_w,
            height: header_h,
            font_size: prog_fs,
            color: th.text_secondary,
            bold: true,
            align: TextAlign::Center,
            clip_y: None,
        });
    }

    frame.scroll_indicator(
        w - (1.0 * s),
        pad + header_h + (4.0 * s),
        (h - pad * 2.0 - header_h - (4.0 * s)).max(60.0 * s),
        ScrollBar::new(ScrollTarget::Shortcuts, last, card_count - last, skip),
    );

    frame
}

fn truncate_cs(s: &str, max_px: f32, font_size: f32) -> String {
    let mut width = 0.0_f32;
    let mut end_byte = 0usize;
    let avg_ascii = font_size * 0.58;
    let avg_wide = font_size * 0.98;
    for (idx, ch) in s.char_indices() {
        let cw = if ch.is_ascii() { avg_ascii } else { avg_wide };
        if width + cw > max_px {
            let trimmed = s[..end_byte].trim_end();
            return format!("{trimmed}…");
        }
        width += cw;
        end_byte = idx + ch.len_utf8();
    }
    s.to_string()
}
