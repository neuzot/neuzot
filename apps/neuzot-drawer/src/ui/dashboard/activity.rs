use super::panel::{Panel, block, icon_button, ink};
use super::*;
use crate::renderer::TextItem;
use crate::services::agent_metrics::{
    activity::{Status as RunStatus, Task},
    local_stamp,
};
use crate::ui::TextMeasurer;
use std::path::Path;

fn status(task: &Task, now: u64, lang: UiLanguage) -> (&'static str, usize) {
    match task.status_at(now) {
        RunStatus::Running => (lang.pick("진행 중", "Running"), 0),
        RunStatus::Done => (lang.pick("완료", "Done"), 1),
        RunStatus::Stopped => (lang.pick("중단", "Stopped"), 2),
        RunStatus::Failed => (lang.pick("실패", "Failed"), 4),
        RunStatus::Unfinished => (lang.pick("종료 미확인", "Unconfirmed"), 2),
    }
}

fn title(task: &Task, lang: UiLanguage) -> &str {
    if !task.request.is_empty() {
        &task.request
    } else if !task.summary.is_empty() {
        &task.summary
    } else {
        lang.pick("요청 기록 없음", "No request recorded")
    }
}

pub(crate) fn task_label(task: &Task, now: u64, lang: UiLanguage) -> String {
    format!(
        "{} · {} · {} · {} · {}",
        task.agent,
        local_stamp(task.last),
        status(task, now, lang).0,
        title(task, lang),
        task.project
    )
}

fn project_name(task: &Task) -> &str {
    // T3 may launch from a scratch directory outside the project being edited.
    fn repository(path: &str) -> Option<&str> {
        let (root, rest) = path
            .split_once("/Projects/")
            .or_else(|| path.split_once("/.local/state/worktrees/"))
            .or_else(|| path.split_once("/Worktrees/"))?;
        if !root.starts_with('/') {
            return None;
        }
        rest.split('/').next().filter(|s| !s.is_empty())
    }
    if task.project.contains("/scratch/")
        && let Some(project) = task.files.first().and_then(|s| repository(s))
        && task.files.iter().all(|s| repository(s) == Some(project))
    {
        return project;
    }
    Path::new(&task.project)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(&task.project)
}

fn token_count(n: u64) -> String {
    let mut digits = n.to_string();
    for i in (1..digits.len()).rev().skip(2).step_by(3) {
        digits.insert(i, ',');
    }
    digits
}

fn duration(seconds: u64, lang: UiLanguage) -> String {
    let h = seconds / 3600;
    let m = seconds / 60 % 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h}{} {m}{}", lang.pick("시간", "h"), lang.pick("분", "m"))
    } else if m > 0 {
        format!("{m}{} {s}{}", lang.pick("분", "m"), lang.pick("초", "s"))
    } else {
        format!("{s}{}", lang.pick("초", "s"))
    }
}

fn sections(task: &Task, now: u64, lang: UiLanguage) -> Vec<Row> {
    let missing = lang.pick("기록 없음", "Not recorded");
    let running = task.status_at(now) == RunStatus::Running;
    let end = if running { now } else { task.last };
    let elapsed = duration(end.saturating_sub(task.start), lang);
    let tokens = task.tokens.map_or_else(|| "—".into(), token_count);
    let times = format!("{} – {}", local_stamp(task.start), local_stamp(task.last));
    let mut files = task.files.join("\n");
    if files.is_empty() {
        files = task.file_count.map_or_else(
            || missing.to_owned(),
            |n| format!("{n}{}", lang.pick("개", " files")),
        );
    } else if task.file_count.is_none() {
        files.push_str(lang.pick("\n… 일부 파일만 표시", "\n… More files not shown"));
    }
    let value = |s: &str| {
        if s.is_empty() {
            missing.to_owned()
        } else {
            s.to_owned()
        }
    };
    vec![
        row(
            lang.pick("실행 시간 · 토큰", "Duration · Tokens"),
            format!("{elapsed}  ·  {tokens}"),
        ),
        row(lang.pick("시작 – 마지막 기록", "Start – Last event"), times),
        row(lang.pick("요청", "Request"), value(&task.request)),
        row(
            lang.pick("응답 요약", "Response excerpt"),
            value(&task.summary),
        ),
        row(lang.pick("작업 위치", "Workspace"), value(&task.project)),
        row(lang.pick("변경 파일", "Changed files"), files),
    ]
}

fn empty(control: &ControlState, lang: UiLanguage) -> &'static str {
    match &control.activity.feed {
        None => lang.pick("활동 기록 읽는 중…", "Loading activity…"),
        Some(feed) if feed.partial => lang.pick(
            "일부 기록을 읽을 수 없어요",
            "Some records could not be read",
        ),
        Some(_) => lang.pick(
            "최근 7일간 활동 기록 없음",
            "No activity in the last 7 days",
        ),
    }
}

pub(super) fn accessible(control: &ControlState, lang: UiLanguage) -> Vec<Row> {
    let view = &control.activity;
    if let (Some(task), Some(feed)) = (&view.detail, &view.feed) {
        let mut rows = vec![heading(
            task.agent,
            status(task, feed.now, lang).0.to_string(),
        )];
        rows.extend(sections(task, feed.now, lang));
        return rows;
    }
    vec![heading(
        page_title(Page::Activity, lang),
        if view.tasks().is_empty() {
            empty(control, lang).to_owned()
        } else {
            format!("{} · {}", period(true, lang), view.tasks().len())
        },
    )]
}

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    ui: f32,
    measurer: &mut dyn TextMeasurer,
) {
    let u = (f.scale * ui)
        .min(w / 278.)
        .min(h / 380.)
        .max(f.scale * 0.8);
    if w < 155. * u || h < 126. * u {
        return;
    }
    let panel = Panel { control, lang, u };
    let head = 34. * u;
    let foot = 32. * u;
    let view = &control.activity;
    let now = view.feed.as_ref().map_or(0, |feed| feed.now);
    icon_button(
        f,
        [x, y, head, head],
        "chevron-left",
        ClickAction::CloseDashboard,
        false,
        u,
    );
    let (name, tag) = if let Some(task) = &view.detail {
        (task.agent, status(task, now, lang).0.to_owned())
    } else {
        (
            page_title(Page::Activity, lang),
            format!(
                "{}  ·  {}{}",
                period(true, lang),
                view.tasks().len(),
                lang.pick("건", "")
            ),
        )
    };
    let right = (94. * u).min(w * 0.39);
    aligned_label(
        f,
        [x + head + 9. * u, y, w - head - 9. * u - right, head],
        name,
        15. * u,
        true,
        TextAlign::Left,
    );
    aligned_label(
        f,
        [x + w - right, y, right, head],
        &tag,
        11. * u,
        false,
        TextAlign::Center,
    );
    if let Some(task) = &view.detail {
        f.texts.last_mut().unwrap().color = ink(f, status(task, now, lang).1);
    }
    let body = [x, y + head + 8. * u, w, h - head - foot - 16. * u];
    let (count, total) = if let Some(task) = &view.detail {
        panel.activity_detail(f, body, sections(task, now, lang), measurer)
    } else if view.tasks().is_empty() {
        aligned_label(
            f,
            body,
            empty(control, lang),
            12. * u,
            false,
            TextAlign::Center,
        );
        return;
    } else {
        panel.activity_list(f, body, now)
    };
    panel.activity_pager(f, [x, y + h - foot, w, foot], count, total);
}

impl Panel<'_> {
    fn activity_list(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        now: u64,
    ) -> (usize, usize) {
        let Self { control, lang, u } = *self;
        let tasks = control.activity.tasks();
        let count = ((h / (67. * u)) as usize).max(1);
        let start = control.dashboard_offset / count * count;
        let height = (h / count as f32).min(76. * u);
        let pad = 10. * u;
        let tag = (86. * u).min(w * 0.42);
        for (i, task) in tasks.iter().skip(start).take(count).enumerate() {
            let top = y + i as f32 * height;
            let rect = [x, top, w, height];
            let action = ClickAction::ActivityTask(task.id);
            let selected = start + i == control.dashboard_offset;
            f.menu_highlight(rect, action, selected, false, 1.);
            f.hitbox_px(x, top, w, height, action);
            let line = height / 3.7;
            let first = top + (height - 3. * line) * 0.5;
            let meta = format!(
                "{}  ·  {}",
                task.agent,
                age(now.saturating_sub(task.last) / 60, lang)
            );
            aligned_label(
                f,
                [x + pad, first, w - tag - pad, line],
                &meta,
                11. * u,
                false,
                TextAlign::Left,
            );
            let (state, color) = status(task, now, lang);
            aligned_label(
                f,
                [x + w - tag, first, tag, line],
                state,
                10.5 * u,
                true,
                TextAlign::Center,
            );
            f.texts.last_mut().unwrap().color = ink(f, color);
            aligned_label(
                f,
                [x + pad, first + line, w - 2. * pad, line],
                title(task, lang),
                13. * u,
                true,
                TextAlign::Left,
            );
            let project = project_name(task);
            let label = if project.is_empty() {
                local_stamp(task.last)
            } else {
                format!("{}  ·  {project}", local_stamp(task.last))
            };
            aligned_label(
                f,
                [x + pad, first + 2. * line, w - 3. * pad, line],
                &label,
                10.5 * u,
                false,
                TextAlign::Left,
            );
            f.lucide_icon(
                "chevron-right",
                f.theme.text_secondary,
                x + w - 21. * u,
                first + 2. * line,
                14. * u,
            );
            if !selected {
                block(
                    f,
                    [x + pad, top + height - f.scale, w - pad * 2., f.scale],
                    f.theme.hairline_border,
                );
            }
        }
        (count, tasks.len())
    }
    fn activity_detail(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        sections: Vec<Row>,
        measurer: &mut dyn TextMeasurer,
    ) -> (usize, usize) {
        let u = self.u;
        let fs = 13. * u;
        let line = fs * 1.25;
        let pad = 10. * u;
        let width = w - pad * 2.;
        let count = ((h / line) as usize).max(1);
        let mut total = 0;
        let layout: Vec<_> = sections
            .into_iter()
            .map(|section| {
                let n = measurer
                    .measure_wrapped_line_count(&section.value, width, fs)
                    .max(1);
                let start = total;
                total += n + 2;
                (start, section, n)
            })
            .collect();
        total -= 1;
        let offset = self.control.dashboard_offset.min(total - 1) / count * count;
        for (index, section, n) in layout {
            if index >= offset + count || index + n < offset {
                continue;
            }
            let top = y + (index as f32 - offset as f32) * line;
            if index >= offset {
                aligned_label(
                    f,
                    [x + pad, top, width, line],
                    &section.key,
                    11. * u,
                    true,
                    TextAlign::Left,
                );
                f.texts.last_mut().unwrap().color = f.theme.text_accent;
            }
            f.texts.push(TextItem {
                text: section.value,
                spans: vec![],
                left: x + pad,
                top: top + line,
                width,
                height: (n + 1) as f32 * line,
                font_size: fs,
                color: f.theme.text_primary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([y, y + count as f32 * line]),
            });
        }
        (count, total)
    }

    fn activity_pager(
        &self,
        f: &mut UiFrame<'_>,
        [x, y, w, h]: [f32; 4],
        count: usize,
        total: usize,
    ) {
        let Self { control, lang, u } = *self;
        let page = control.dashboard_offset.min(total - 1) / count;
        let pages = total.div_ceil(count);
        let label = if control
            .activity
            .feed
            .as_ref()
            .is_some_and(|feed| feed.partial)
        {
            lang.pick("일부 기록 누락", "Partial data")
        } else {
            lang.pick("5초마다 갱신", "Refreshes every 5s")
        };
        let button = h.min(w / 5.);
        let left = x + w - button * 4.;
        aligned_label(
            f,
            [x, y, left - x, h],
            label,
            10.5 * u,
            false,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [left + button, y, 2. * button, h],
            &format!("{} / {pages}", page + 1),
            11. * u,
            false,
            TextAlign::Center,
        );
        if page > 0 {
            icon_button(
                f,
                [left, y, button, h],
                "chevron-left",
                ClickAction::DashboardOffset((page - 1) * count),
                false,
                u,
            );
        }
        if page + 1 < pages {
            icon_button(
                f,
                [x + w - button, y, button, h],
                "chevron-right",
                ClickAction::DashboardOffset((page + 1) * count),
                false,
                u,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_task(files: &[&str]) -> Task {
        Task {
            id: 1,
            agent: "Codex",
            start: 0,
            last: 0,
            status: RunStatus::Done,
            tokens: None,
            project: "/home/han/.AI/agents/t3/scratch/demo".into(),
            request: String::new(),
            summary: String::new(),
            files: files.iter().map(|s| (*s).into()).collect(),
            file_count: Some(files.len()),
        }
    }

    #[test]
    fn project_name_detects_xdg_and_legacy_worktree_paths() {
        let xdg = scratch_task(&["/home/han/.local/state/worktrees/neuzot/fix/src/lib.rs"]);
        assert_eq!(project_name(&xdg), "neuzot");
        let legacy = scratch_task(&["/home/han/Worktrees/neuzot/fix/src/lib.rs"]);
        assert_eq!(project_name(&legacy), "neuzot");
        let project = scratch_task(&["/home/han/Projects/neuzot/src/lib.rs"]);
        assert_eq!(project_name(&project), "neuzot");
    }
}
