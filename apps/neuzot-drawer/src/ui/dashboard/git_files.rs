use super::panel::{block, icon_button, ink, tint};
use super::*;
use crate::renderer::{TextItem, TextSpan};
use crate::services::sidebar_status::git::Diff;
use crate::state::git_files::{Action, FileRow, Filter, GitView, Preview, scope_label};
use crate::ui::{ClickAction::Git, TextMeasurer, files_tab::fit_item};
use glyphon::Color;
use neuzot_ui::shell::ShellMetrics;
use std::collections::VecDeque;
use std::path::Path;

struct Files<'a> {
    view: &'a GitView,
    repos: &'a [Repository],
    lang: UiLanguage,
    m: ShellMetrics,
}

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    ui: f32,
    measurer: &mut dyn TextMeasurer,
) {
    let Some(view) = &control.git else { return };
    let ui = ui
        .min(w / (280. * f.scale))
        .min(h / (380. * f.scale))
        .max(0.8);
    let m = ShellMetrics::new(f.scale, ui, f.theme.is_light > 0.5);
    let files = Files {
        view,
        repos: &control.status.git,
        lang,
        m,
    };
    let b = m.button;
    if w < b || h < b {
        return;
    }
    icon_button(
        f,
        [x, y, b, b],
        "chevron-left",
        Git(Action::Back),
        false,
        f.scale * ui,
    );
    if w < 168. * f.scale || h < 232. * f.scale {
        if w > b + 5. * m.label {
            let rect = [x + b, y, w - b, b];
            aligned_label(
                f,
                rect,
                lang.pick("창을 키워 주세요", "Enlarge the drawer"),
                m.label,
                false,
                TextAlign::Center,
            );
        }
        return;
    }
    let top = y + b + m.tight;
    let body = [x, top, w, y + h - b - m.tight - top];
    let left = x + b + m.gap;
    let (start, capacity, total) = if let Some(preview) = &view.preview {
        let name = filename(&preview.file);
        let room = w - 2. * (b + m.gap);
        mono(
            f,
            [left, y, room, b],
            &name,
            m.body,
            f.theme.text_primary,
            true,
        );
        f.ghost_icon_button(
            &m,
            [x + w - b, y, b, b],
            "copy",
            f.theme.text_primary,
            Git(Action::CopyPreview),
        );
        files.preview(f, body, preview, measurer)
    } else if view.repo_menu.is_some() {
        aligned_label(
            f,
            [left, y, w - b - m.gap, b],
            lang.pick("저장소 선택", "Choose repository"),
            m.heading,
            true,
            TextAlign::Left,
        );
        files.rows(f, body, measurer)
    } else {
        let incoming = Filter::Incoming;
        let label = incoming.label(lang).trim_start_matches('↓').trim_start();
        let count = files.count(incoming);
        let mut label = format!("↓ {label} {count}");
        let right = (9.5 * m.label).min(w * 0.44);
        if git_font_size(&label, right, m.label) < m.label {
            label = format!("↓ {count}");
        }
        let rect = [x + w - right, y, right, b];
        let active = view.filter == incoming;
        control_box(f, rect, Some(Action::Filter(incoming)), active);
        aligned_label(f, rect, &label, m.label, active, TextAlign::Center);
        let room = w - b - right - 2. * m.gap;
        let mut title = lang.pick("Git 변경 파일", "Git changes");
        if git_font_size(title, room, m.heading) < m.heading {
            title = lang.pick("Git 파일", "Git files");
        }
        aligned_label(
            f,
            [left, y, room, b],
            title,
            m.heading,
            true,
            TextAlign::Left,
        );
        let list = files.controls(f, body, measurer);
        files.rows(f, list, measurer)
    };
    files.footer(f, [x, y + h - b, w, b], start, capacity, total);
}

fn control_box(f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], action: Option<Action>, active: bool) {
    let hover = action.map_or(0., |a| f.hover_factor(Git(a), false));
    let border = if active {
        f.theme.accent
    } else {
        f.theme.hairline_border
    };
    let fill = if active || hover > 0. {
        f.theme.bg_surface_high
    } else {
        [0.; 4]
    };
    f.surface(x, y, w, h, f.radius_sm, f.border_w, fill, border, 0., hover);
    if let Some(a) = action {
        f.hitbox_px(x, y, w, h, Git(a));
    }
}

fn filename(row: &FileRow) -> String {
    path_text(Path::new(row.path.file_name().unwrap_or_default()))
}

fn path_text(path: &Path) -> String {
    match path.to_str() {
        Some(s) if !s.chars().any(char::is_control) => s.to_owned(),
        _ => format!("{path:?}"),
    }
}

fn mono(
    f: &mut UiFrame<'_>,
    [x, y, w, h]: [f32; 4],
    text: &str,
    fs: f32,
    color: Color,
    bold: bool,
) {
    let height = 1.25 * fs;
    let text = if wrapped(text, w / fs).nth(1).is_some() {
        fit_item(text, w, fs)
    } else {
        text.replace('\t', "    ")
    };
    f.texts.push(TextItem {
        text: text.clone(),
        spans: vec![TextSpan {
            text,
            bold,
            italic: false,
            mono: true,
            color: None,
        }],
        left: x,
        top: y + (h - height) * 0.5,
        width: w,
        height,
        font_size: fs,
        color,
        bold,
        align: TextAlign::Left,
        clip_y: None,
    });
}

impl Files<'_> {
    fn count(&self, filter: Filter) -> String {
        self.view.counts[filter.index()].map_or_else(|| "—".into(), |n| n.to_string())
    }

    fn repo_name(&self, repo: Option<usize>) -> &str {
        repo.and_then(|idx| self.repos.get(idx))
            .map_or(self.lang.pick("저장소 전체", "All repos"), |r| {
                r.name.as_deref().unwrap_or(self.lang.pick("홈", "Home"))
            })
    }

    fn controls(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        measurer: &mut dyn TextMeasurer,
    ) -> [f32; 4] {
        let Self {
            view,
            repos,
            lang,
            m,
        } = *self;
        let gap = m.tight;
        let card = (w - 3. * gap) / 4.;
        let height = m.button + m.label * 2.;
        for (i, filter) in Filter::ALL.into_iter().enumerate() {
            let left = x + i as f32 * (card + gap);
            let active = filter == view.filter;
            control_box(
                f,
                [left, y, card, height],
                Some(Action::Filter(filter)),
                active,
            );
            let mut label = filter.label(lang);
            if git_font_size(label, card - gap, m.label) < m.label {
                label = match filter {
                    Filter::All => lang.pick("전체", "All"),
                    Filter::Local => lang.pick("미커밋", "Local"),
                    Filter::Outgoing => lang.pick("푸시", "To push"),
                    _ => label,
                };
            }
            let split = height * 0.43;
            aligned_label(
                f,
                [left, y + gap * 0.5, card, split],
                label,
                m.label,
                active,
                TextAlign::Center,
            );
            let value = self.count(filter);
            let size = git_font_size(&value, card - gap, m.body * 1.4).max(m.caption);
            aligned_label(
                f,
                [left, y + split, card, height - split - gap * 0.5],
                &value,
                size,
                true,
                TextAlign::Center,
            );
            let color = match filter {
                Filter::Local => ink(f, 2),
                Filter::Outgoing => ink(f, 1),
                Filter::Both => ink(f, 0),
                _ => f.theme.text_primary,
            };
            f.texts.last_mut().unwrap().color = color;
        }

        let field = y + height + gap;
        let repo_w = w * 0.4;
        let repo = [x, field, repo_w, m.field];
        control_box(f, repo, Some(Action::Repositories), false);
        let room = repo_w - m.icon - gap * 3.;
        aligned_label(
            f,
            [x + m.gap, field, room, m.field],
            self.repo_name(view.repo),
            m.label,
            true,
            TextAlign::Left,
        );
        f.lucide_icon(
            "chevron-down",
            f.theme.text_secondary,
            x + repo_w - m.icon - gap,
            field + (m.field - m.icon) * 0.5,
            m.icon,
        );
        self.search(
            f,
            [x + repo_w + gap, field, w - repo_w - gap, m.field],
            measurer,
        );

        let tools = field + m.field + gap;
        let reset = 4.4 * m.label;
        let compact = w < 21. * m.label;
        let (copy_label, units) = if compact {
            (lang.pick("목록 복사", "Copy all"), 6.)
        } else if lang == UiLanguage::En && w >= 24. * m.label {
            ("Copy all paths", 10.)
        } else {
            (lang.pick("목록 경로 복사", "Copy paths"), 8.1)
        };
        let copy = units * m.label;
        let toggle = (w - reset - copy - 2. * gap).min(14. * m.label);
        let home = match view.repo {
            Some(i) => repos.get(i).is_some_and(|repo| repo.name.is_none()),
            None => matches!(repos, [repo] if repo.name.is_none()),
        };
        if home {
            aligned_label(
                f,
                [x, tools, toggle, m.button],
                lang.pick("추적 파일만 표시", "Tracked only"),
                m.label,
                false,
                TextAlign::Left,
            );
        } else {
            let rect = [x, tools, toggle, m.button];
            control_box(f, rect, Some(Action::Untracked), view.include_untracked);
            let icon = if view.include_untracked {
                "check"
            } else {
                "square"
            };
            let label = if toggle >= 14. * m.label {
                lang.pick("미추적 포함", "Include untracked")
            } else if compact {
                lang.pick("미추적", "Untracked")
            } else {
                lang.pick("미추적 포함", "Untracked")
            };
            let [ix, iy, side] = m.icon_bounds([x + gap, tools, m.icon + gap, m.button]);
            f.lucide_icon(icon, f.theme.text_primary, ix, iy, side);
            let inset = m.icon + gap * 2.;
            aligned_label(
                f,
                [x + inset, tools, toggle - inset, m.button],
                label,
                m.label,
                view.include_untracked,
                TextAlign::Center,
            );
        }
        button(
            f,
            [x + w - copy - reset - gap, tools, reset, m.button],
            lang.pick("초기화", "Reset"),
            Git(Action::Reset),
            m.label,
            false,
        );
        let rect = [x + w - copy, tools, copy, m.button];
        let enabled = !view.busy && !view.rows.is_empty();
        control_box(f, rect, enabled.then_some(Action::CopyAll), false);
        aligned_label(f, rect, copy_label, m.label, enabled, TextAlign::Center);

        let top = tools + m.button + gap;
        let note = view.note(repos, lang);
        let line = 1.25 * m.caption;
        let note_lines = measurer
            .measure_wrapped_line_count(&note, w, m.caption)
            .clamp(1, 3);
        let note_rows = ((y + h - top - 5. * m.label) / line).max(0.).floor();
        let note_h = (note_lines as f32).min(note_rows) * line;
        if note_h >= line {
            f.texts.push(TextItem {
                text: note,
                spans: vec![],
                left: x,
                top: y + h - note_h,
                width: w,
                height: note_h,
                font_size: m.caption,
                color: f.theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: None,
            });
        }
        [x, top, w, y + h - top - note_h - gap]
    }

    fn search(&self, f: &mut UiFrame<'_>, rect: [f32; 4], measurer: &mut dyn TextMeasurer) {
        let Self { view, lang, m, .. } = *self;
        let [x, y, w, h] = rect;
        control_box(f, rect, Some(Action::Search), view.searching);
        let [ix, iy, side] = m.icon_bounds([x + m.tight, y, m.icon + m.tight, h]);
        f.lucide_icon("search", f.theme.text_secondary, ix, iy, side);
        let left = ix + side + m.tight;
        let room = x + w - left - m.gap;
        let fs = m.label;
        let preedit = if view.searching {
            view.preedit.as_str()
        } else {
            ""
        };
        let (mut value, cursor) =
            rice_input::format_input_text(&view.input.text, view.input.cursor, preedit);
        if value.is_empty() && !view.searching {
            let hint = if room >= 13. * fs {
                lang.pick("파일명 · 경로 · 해시", "File, path or hash")
            } else if room >= 8.5 * fs {
                lang.pick("경로 · 해시 검색", "File or hash")
            } else {
                lang.pick("검색", "Search")
            };
            aligned_label(f, [left, y, room, h], hint, fs, false, TextAlign::Left);
            return;
        }
        let mut width = |text: &str| {
            measurer
                .measure_cursor_offset(text, text.len(), 100_000., h, fs)
                .0
        };
        let before = &value[..cursor];
        let mut caret = width(before);
        let mut offset = 0;
        if caret > room {
            let indices: Vec<_> = before.char_indices().map(|(i, _)| i).collect();
            let limit = room - width("…");
            let cut = indices.partition_point(|&pos| width(&before[pos..]) > limit);
            offset = indices.get(cut).copied().unwrap_or(before.len());
            caret = (width("…") + width(&before[offset..])).min(room);
        }
        let line = 1.25 * fs;
        let top = y + (h - line) * 0.5;
        if view.searching {
            if let Some((start, end)) = crate::ui::selection_range_for_display(&view.input, preedit)
            {
                let pad = if offset == 0 { 0. } else { width("…") };
                let mut edge = |i: usize| (pad + width(&value[offset..i.max(offset)])).min(room);
                let x1 = edge(start);
                let x2 = edge(end);
                block(f, [left + x1, top, x2 - x1, line], tint(f, 0, 0.28));
            }
            block(f, [left + caret, top, m.focus_line, line], f.theme.accent);
            if !preedit.is_empty() {
                let length = width(preedit).min(caret);
                block(
                    f,
                    [left + caret - length, top + line, length, f.scale],
                    f.theme.accent,
                );
            }
        }
        if offset > 0 {
            value.replace_range(..offset, "…");
        }
        f.texts.push(TextItem {
            text: value,
            spans: vec![],
            left,
            top,
            width: room,
            height: line,
            font_size: fs,
            color: f.theme.text_primary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });
    }

    fn rows(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        measurer: &mut dyn TextMeasurer,
    ) -> (usize, usize, usize) {
        let Self {
            view,
            repos,
            lang,
            m,
        } = *self;
        let menu = view.repo_menu;
        let extra_line = if w < 60. * m.caption {
            1.4 * m.caption
        } else {
            0.
        };
        let (selected, total, row_height) = match menu {
            Some(index) => (index, repos.len() + 1, m.button + m.caption * 2.),
            None => (
                view.selected,
                view.rows.len(),
                m.body * 1.25 + m.caption * 3. + 2. * m.tight + extra_line,
            ),
        };
        if total == 0 {
            let empty = if view.busy {
                lang.pick("변경 파일 조회 중…", "Loading changed files…")
            } else if view.counts[view.filter.index()].is_none() {
                lang.pick("비교할 수 없습니다", "Comparison unavailable")
            } else if !view.query.is_empty() {
                lang.pick("검색 결과가 없습니다", "No matching files")
            } else {
                lang.pick("표시할 파일이 없습니다", "No files to show")
            };
            aligned_label(f, [x, y, w, h], empty, m.label, false, TextAlign::Center);
            return (0, 1, 0);
        }
        let selected = selected.min(total - 1);
        let capacity = ((h / row_height) as usize).max(1);
        let start = selected / capacity * capacity;
        let height = (h / capacity as f32).min(row_height + m.gap);
        let width = if menu.is_some() {
            w
        } else {
            w - m.button - m.tight
        };
        for index in start..(start + capacity).min(total) {
            let top = y + (index - start) as f32 * height;
            let repo = index.checked_sub(1);
            let action = if menu.is_some() {
                Git(Action::Repository(repo))
            } else {
                Git(Action::File(view.revision, index))
            };
            f.menu_highlight(
                [x, top, width, height],
                action,
                index == selected,
                false,
                1.,
            );
            f.hitbox_px(x, top, width, height, action);
            if index == selected {
                block(
                    f,
                    [x, top + m.tight, m.focus_line, height - 2. * m.tight],
                    f.theme.accent,
                );
            }
            let left = x + m.gap;
            if menu.is_some() {
                let room = w - 3. * m.gap - m.icon;
                let sub = repo.map_or_else(
                    || format!("{}{}", repos.len(), lang.pick("개 저장소", " repositories")),
                    |i| git_status(repos[i].changes, repos[i].tracking, lang, true),
                );
                let line = height * 0.5;
                aligned_label(
                    f,
                    [left, top + m.tight, room, line],
                    self.repo_name(repo),
                    m.body,
                    true,
                    TextAlign::Left,
                );
                aligned_label(
                    f,
                    [left, top + line - m.tight, room, line],
                    &sub,
                    m.caption,
                    false,
                    TextAlign::Left,
                );
                if repo == view.repo {
                    f.lucide_icon(
                        "check",
                        f.theme.text_accent,
                        x + w - m.gap - m.icon,
                        top + (height - m.icon) * 0.5,
                        m.icon,
                    );
                }
            } else {
                let area = [left, top, width - 2. * m.gap, height];
                self.file(f, area, &view.rows[index], measurer);
                let copy = [
                    x + w - m.button,
                    top + (height - m.button) * 0.5,
                    m.button,
                    m.button,
                ];
                f.ghost_icon_button(
                    &m,
                    copy,
                    "copy",
                    f.theme.text_secondary,
                    Git(Action::Copy(view.revision, index)),
                );
            }
            block(
                f,
                [left, top + height - f.scale, w - m.gap, f.scale],
                f.theme.hairline_border,
            );
        }
        (start, capacity, total)
    }

    fn file(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        row: &FileRow,
        measurer: &mut dyn TextMeasurer,
    ) {
        let Self { view, lang, m, .. } = *self;
        let fs = m.caption;
        let title = m.body * 1.25;
        let line = fs * 1.4;
        let badge = fs * 1.6;
        let path = path_text(&row.path);
        let mut parts = wrapped(&path, w / fs);
        let first = parts.next().unwrap_or_default();
        let split = (h >= title + line * 2. + badge && first.len() < path.len()).then(|| {
            let boundary = first.rfind('/').map_or(0, |i| i + 1);
            if boundary > 1 && wrapped(&path[boundary..], w / fs).nth(1).is_none() {
                boundary
            } else {
                first.len()
            }
        });
        let path_h = if split.is_some() { 2. * line } else { line };
        let top = y + (h - title - path_h - badge) * 0.5;
        let mut room = w;
        if let Some(commits) = row.remote.as_ref().map(|r| &r.commits)
            && view.filter != Filter::Incoming
        {
            let mut value = commits
                .first()
                .cloned()
                .unwrap_or_else(|| lang.pick("해시 —", "Hash —").into());
            if commits.len() > 1 {
                value.push_str(&format!(" +{}", commits.len() - 1));
            }
            let width = ((value.len() as f32 * 0.62 + 0.2) * fs).min(w * 0.45);
            let rect = [x + w - width, top, width, title];
            mono(f, rect, &value, fs, f.theme.text_secondary, false);
            room -= width + m.tight;
        }
        mono(
            f,
            [x, top, room, title],
            &filename(row),
            m.body,
            f.theme.text_primary,
            true,
        );
        let (start, end) = path.split_at(split.unwrap_or(path.len()));
        mono(
            f,
            [x, top + title, w, line],
            start,
            fs,
            f.theme.text_secondary,
            false,
        );
        if !end.is_empty() {
            mono(
                f,
                [x, top + title + line, w, line],
                end,
                fs,
                f.theme.text_secondary,
                false,
            );
        }

        let local = row.local_label(lang);
        let remote = row.remote_label(view.filter == Filter::Incoming, lang);
        let danger = row
            .local
            .as_ref()
            .is_some_and(|file| file.conflict || file.xy.contains(&b'D'));
        let mut measure = |s: &str| {
            measurer
                .measure_cursor_offset(s, s.len(), 100_000., badge, fs)
                .0
        };
        let local_w = local.map_or(0., &mut measure);
        let remote_w = remote.as_deref().map_or(0., &mut measure);
        let reserve = if remote.is_some() {
            (remote_w.ceil() + 3. * m.tight).min(w * 0.44)
        } else {
            0.
        };
        let mut left = x;
        let top = top + title + path_h;
        for (label, measured, color, reserve) in [
            (local, local_w, if danger { 4 } else { 2 }, reserve),
            (remote.as_deref(), remote_w, 1, 0.),
        ] {
            let Some(label) = label else { continue };
            let width = (measured.ceil() + 2. * m.tight).min(x + w - left - reserve);
            let fill = tint(f, color, 0.13);
            f.surface(left, top, width, badge, m.tight, 0., fill, [0.; 4], 0., 0.);
            aligned_label(
                f,
                [left, top, width, badge],
                label,
                fs,
                false,
                TextAlign::Center,
            );
            let color = ink(f, color);
            let text = f.texts.last_mut().unwrap();
            if measured <= width - f.scale {
                text.text = label.to_owned();
            }
            text.color = color;
            left += width + m.tight;
        }
        let room = x + w - left;
        if room >= 3. * fs {
            aligned_label(
                f,
                [left, top, room, badge],
                self.repo_name(Some(row.repo)),
                fs,
                false,
                TextAlign::Left,
            );
        }
    }

    fn diff_legend(&self, f: &mut UiFrame<'_>, x: f32, y: f32, width: f32) -> f32 {
        let m = self.m;
        let labels = [
            (self.lang.pick("- 삭제", "- Removed"), f.theme.text_danger),
            (self.lang.pick("+ 추가", "+ Added"), f.theme.text_success),
            (self.lang.pick("@@ 파일·위치", "@@ File/line"), ink(f, 1)),
            (
                self.lang.pick("변경 없는 줄", "Unchanged"),
                f.theme.text_primary,
            ),
        ];
        let units = labels.map(|(text, _)| git_units(text) * 0.36);
        let gap = 2. * m.gap;
        let split = units.iter().sum::<f32>() * m.caption + 3. * gap > width;
        let first = units[0].max(units[1]);
        let size = if split {
            m.caption
                .min((width - gap) / (first + units[2].max(units[3])))
        } else {
            m.caption
        };
        let line = size * 1.45;
        let mut left = x;
        for (i, (text, color)) in labels.into_iter().enumerate() {
            let top = if split && i % 2 == 1 { y + line } else { y };
            let w = units[i] * size;
            mono(f, [left, top, w, line], text, size, color, false);
            if !split {
                left += w + gap;
            } else if i == 1 {
                left += first * size + gap;
            }
        }
        let bottom = y + if split { 2. * line } else { line } + m.tight;
        block(f, [x, bottom, width, f.scale], f.theme.hairline_border);
        bottom + m.gap
    }

    fn preview(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        preview: &Preview,
        measurer: &mut dyn TextMeasurer,
    ) -> (usize, usize, usize) {
        let Self {
            view,
            lang,
            m,
            repos,
        } = *self;
        let cell = (w + m.tight) / preview.scopes.len().max(1) as f32;
        for (i, &scope) in preview.scopes.iter().enumerate() {
            let rect = [x + i as f32 * cell, y, cell - m.tight, m.button];
            let selected = scope == preview.scope;
            control_box(f, rect, Some(Action::Scope(scope)), selected);
            aligned_label(
                f,
                rect,
                scope_label(scope, lang),
                m.label,
                selected,
                TextAlign::Center,
            );
        }

        let file = &preview.file;
        let mut info = vec![path_text(&file.path)];
        let local = file.local.as_ref().and_then(|v| v.old_path.as_ref());
        let remote = file.remote.as_ref().and_then(|v| v.old_path.as_ref());
        if let Some(repo) = repos.get(file.repo) {
            for old in [local, remote.filter(|_| remote != local)]
                .into_iter()
                .flatten()
            {
                let path = path_text(&repo.root.join(old));
                info.push(format!(
                    "{}  {path}",
                    lang.pick("이전 경로", "Previous path")
                ));
            }
        }
        let remote = file.remote_label(view.filter == Filter::Incoming, lang);
        let labels = [
            Some(self.repo_name(Some(file.repo))),
            file.local_label(lang),
            remote.as_deref(),
        ];
        info.push(
            labels
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ·  "),
        );
        if let Some(change) = &file.remote
            && view.filter != Filter::Incoming
        {
            info.push(if change.commits.is_empty() {
                lang.pick("관련 커밋 해시 확인 불가", "Commit hashes unavailable")
                    .into()
            } else {
                change.commits.join("  ")
            });
        }
        let diff = match &preview.diff {
            None => lang.pick("변경 내용 조회 중…", "Loading diff…"),
            Some(Diff::Text(s)) if s.is_empty() => {
                lang.pick("이 범위에 변경 없음", "No changes in this scope")
            }
            Some(Diff::Text(s)) => s.as_str(),
            Some(Diff::Binary) => lang.pick(
                "바이너리 파일은 미리 볼 수 없습니다",
                "Binary file. No preview available.",
            ),
            Some(Diff::TooLarge) => lang.pick(
                "변경 내용이 너무 커서 미리 볼 수 없습니다",
                "Diff too large to preview.",
            ),
            Some(Diff::Untracked) => lang.pick(
                "미추적 파일은 미리 볼 수 없습니다",
                "Untracked file. No preview available.",
            ),
            Some(Diff::Unavailable) => {
                lang.pick("변경 내용을 불러올 수 없습니다", "Could not load the diff.")
            }
        };

        let width = w - 2. * m.gap;
        let mut top = y + m.button + m.gap;
        let has_diff = matches!(&preview.diff, Some(Diff::Text(s)) if !s.is_empty());
        if has_diff {
            top = self.diff_legend(f, x + m.gap, top, width);
        }
        let line = m.label * 1.4;
        let capacity = (((y + h - top) / line) as usize).max(1);
        let room = width / m.label;
        let prefix = info.join("\n") + "\n\n";
        let mut text = preview.text.borrow_mut();
        text.layout(&prefix, diff, [x + m.gap, top, width, line], m.label);
        let header = prefix
            .split_inclusive('\n')
            .map(|s| (s, f.theme.text_primary));
        let mut in_hunk = false;
        let patch = diff.split_inclusive('\n').map(|value| {
            if value.starts_with("diff ") {
                in_hunk = false;
            }
            let color = if value.starts_with("@@") {
                in_hunk = true;
                ink(f, 1)
            } else if has_diff && !in_hunk {
                ink(f, 1)
            } else if value.starts_with('+') {
                f.theme.text_success
            } else if value.starts_with('-') {
                f.theme.text_danger
            } else {
                f.theme.text_primary
            };
            (value, color)
        });
        // Keep the last full window when a resize puts the requested offset past the end.
        let mut lines = VecDeque::with_capacity(capacity);
        let mut total = 0;
        let end = preview.offset.saturating_add(capacity);
        let mut offset = 0;
        for (raw, color) in header.chain(patch) {
            let value = raw
                .strip_suffix("\r\n")
                .or_else(|| raw.strip_suffix('\n'))
                .unwrap_or(raw);
            let mut byte = offset;
            offset += raw.len();
            for part in wrapped(value, room) {
                if total < end {
                    if lines.len() == capacity {
                        lines.pop_front();
                    }
                    lines.push_back((part, color, byte..byte + part.len()));
                }
                byte += part.len();
                total += 1;
            }
        }
        preview.max_offset.set(total.saturating_sub(capacity));
        let start = preview.offset.min(preview.max_offset.get());
        for (i, (value, color, row)) in lines.into_iter().enumerate() {
            let selected = text.highlight(&row);
            text.push_row(row);
            if value.is_empty() {
                continue;
            }
            let rect = [x + m.gap, top + i as f32 * line, width, line];
            mono(f, rect, value, m.label, color, false);
            if let Some(range) = selected {
                let item = f.texts.last().unwrap();
                let (left, top) = (item.left, item.top);
                let rects = measurer.measure_selection_range_rects_rich(
                    &item.spans,
                    &item.text,
                    width,
                    item.height,
                    m.label,
                    false,
                    range.start,
                    range.end,
                );
                let mut accent = f.theme.accent;
                accent[3] = if f.theme.is_light > 0.5 { 0.18 } else { 0.075 };
                for [dx, dy, w, h] in rects {
                    block(f, [left + dx, top + dy, w, h], accent);
                }
            }
        }
        (start, capacity, total)
    }

    fn footer(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        start: usize,
        capacity: usize,
        total: usize,
    ) {
        let Self { view, lang, m, .. } = *self;
        let end = (start + capacity).min(total);
        let mut room = w;
        if total > capacity {
            room -= h * 2. + m.gap;
            let u = m.body / ShellMetrics::BODY;
            if start > 0 {
                let action = Git(Action::Jump(start.saturating_sub(capacity)));
                icon_button(
                    f,
                    [x + w - 2. * h - m.tight, y, h, h],
                    "chevron-left",
                    action,
                    false,
                    u,
                );
            }
            if end < total {
                let next = if view.preview.is_some() {
                    end.min(total - capacity)
                } else {
                    end
                };
                icon_button(
                    f,
                    [x + w - h, y, h, h],
                    "chevron-right",
                    Git(Action::Jump(next)),
                    false,
                    u,
                );
            }
        }
        let notice = view.notice(lang);
        let emphasized = notice.is_some();
        let label = if let Some(message) = notice {
            message
        } else if view.busy && view.preview.is_none() {
            lang.pick("Git 조회 중…", "Reading Git…").to_owned()
        } else if total == 0 && view.counts[view.filter.index()].is_none() {
            lang.pick("— 확인 불가", "— Unavailable").to_owned()
        } else {
            let count = if total > capacity {
                format!("{}–{end} / {total}", start + 1)
            } else {
                total.to_string()
            };
            if view.preview.is_some() {
                format!("{}  ·  {count}", lang.pick("읽기 전용", "Read-only"))
            } else if view.repo_menu.is_some() {
                format!(
                    "{}  ·  {count}",
                    lang.pick("저장소 선택", "Choose repository")
                )
            } else if lang == UiLanguage::Ko {
                format!("{count}개 경로")
            } else if total == 1 {
                "1 path".into()
            } else {
                format!("{count} paths")
            }
        };
        aligned_label(
            f,
            [x, y, room, h],
            &label,
            m.caption,
            emphasized,
            TextAlign::Left,
        );
    }
}

// JetBrains Mono cells are narrower than CJK fallback glyphs.
fn wrapped(text: &str, room: f32) -> impl Iterator<Item = &str> {
    let mut next = Some(text);
    std::iter::from_fn(move || {
        let text = next.take()?;
        let mut width = 0.;
        for (index, c) in text.char_indices() {
            width += match c {
                '\t' => 4. * 0.62,
                c if c.is_ascii() => 0.62,
                _ => 1.05,
            };
            if width > room && index != 0 {
                next = Some(&text[index..]);
                return Some(&text[..index]);
            }
        }
        Some(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::sidebar_status::git::LocalFile;
    use crate::theme::{Theme, ThemeMode};

    #[test]
    fn legend_matches_diff_lines_and_stays_above_scrolled_text() {
        let mut view = GitView::new(&[], None, false);
        view.rows.push(FileRow {
            repo: 0,
            path: "test".into(),
            local: Some(LocalFile {
                path: "test".into(),
                old_path: None,
                xy: *b".M",
                conflict: false,
            }),
            remote: None,
        });
        view.apply(&[], Action::File(view.revision, 0));
        let mut preview = view.preview.take().unwrap();
        for (lang, mode, width, scale) in [
            (UiLanguage::Ko, ThemeMode::Dark, 720., 1.),
            (UiLanguage::En, ThemeMode::Light, 168., 2.),
        ] {
            let theme = Theme::from_mode(mode);
            let files = Files {
                view: &view,
                repos: &[],
                lang,
                m: ShellMetrics::new(scale, 0.8, theme.is_light > 0.5),
            };
            let render = |p: &Preview| {
                let mut frame = UiFrame::new(scale, &theme, None);
                files.preview(
                    &mut frame,
                    [0., 0., width * scale, 320. * scale],
                    p,
                    &mut crate::ui::layout::tests::StubTextMeasurer,
                );
                frame.texts
            };
            preview.offset = 0;
            preview.diff = Some(Diff::Text(format!(
                "diff --git a b\n--- a\n+++ b\n@@ -1 +1 @@\n--- old\n+++ new\n context\n{}+end",
                " text\n".repeat(50)
            )));
            let texts = render(&preview);
            let find = |s: &str| texts.iter().find(|t| t.text == s).unwrap();
            let labels = [
                lang.pick("- 삭제", "- Removed"),
                lang.pick("+ 추가", "+ Added"),
                lang.pick("@@ 파일·위치", "@@ File/line"),
                lang.pick("변경 없는 줄", "Unchanged"),
            ];
            for (label, line) in labels
                .into_iter()
                .zip(["--- old", "+++ new", "+++ b", " context"])
            {
                let t = find(label);
                assert_eq!(t.color, find(line).color);
                assert!(t.left + t.width <= width * scale + 0.1);
                assert!(t.top + t.height <= find("test").top);
            }
            assert_ne!(find("--- a").color, find("--- old").color);
            assert_eq!(find("--- a").color, find("@@ -1 +1 @@").color);
            preview.offset = preview.max_offset.get();
            let last = render(&preview);
            assert!(last.iter().any(|t| t.text == "+end"));
            for label in labels {
                assert!(
                    last.iter()
                        .any(|t| t.text == label && t.top == find(label).top)
                );
            }
            preview.diff = Some(Diff::Binary);
            assert!(
                render(&preview)
                    .iter()
                    .all(|t| !labels.contains(&t.text.as_str()))
            );
        }
    }
}
