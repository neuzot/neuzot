use neuzot_explorer::apps::{AppEntry, FrecencyEntry, now_unix_secs, ranked};
use neuzot_proto::view::{Action, Frame, PAGE, Reply, Row};
use std::collections::HashMap;

pub struct Catalog {
    pub apps: Vec<AppEntry>,
    pub history: HashMap<String, FrecencyEntry>,
    pub generation: u64,
}

fn action(id: &str, label: &str) -> Action {
    Action { id: id.into(), label: label.into() }
}

fn text(s: &str, chars: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(chars).collect()
}

impl Catalog {
    pub fn screen(&self, view: u64, rev: u64, query: String, offset: usize, window: bool) -> (Frame, usize) {
        let mut results = ranked(&self.apps, &self.history, &query, now_unix_secs());
        let mut seen = std::collections::HashSet::new();
        results.retain(|(_, app)| {
            !app.id.trim().is_empty() && app.id.len() <= 512 && !app.id.chars().any(char::is_control)
                && !text(&app.name, 100).trim().is_empty() && seen.insert(app.id.clone())
        });
        let total = results.len();
        let start = offset.min(total.saturating_sub(1) / PAGE * PAGE);
        let rows = results.into_iter().skip(start).take(PAGE).map(|(_, app)| {
            let icon = app.icon.as_str();
            Row {
                id: app.id.clone(),
                label: text(&app.name, 100),
                detail: text(&app.comment, 150),
                // A path from a service must not be opened by the UI host.
                icon: if icon.len() > 255 || icon.contains(['/', '\\']) || matches!(icon, "." | "..")
                    || icon.chars().any(char::is_control) { String::new() } else { icon.into() },
            }
        }).collect::<Vec<_>>();
        let mut buttons = Vec::new();
        // Drawer exposes a native Files tab with editing, preview and drag/drop.
        if window { buttons.push(action("files", "파일")); }
        if start > 0 { buttons.push(action("prev", "이전")); }
        if start + rows.len() < total { buttons.push(action("next", "다음")); }
        let summary = if total == 0 {
            "검색 결과 없음".into()
        } else {
            format!("{}–{} / {total}", start + 1, start + rows.len())
        };
        (Frame {
            layout: Default::default(),
            view, rev, query, summary, buttons, rows,
            field: action("filter", "앱 검색"),
            list: action("open", "앱 실행"),
        }, start)
    }
}

pub fn changes(frame: &Frame, base: u64) -> Reply {
    let patch = Reply::Rows {
        view: frame.view, rev: frame.rev, base, query: frame.query.clone(),
        summary: frame.summary.clone(), buttons: frame.buttons.clone(), rows: frame.rows.clone(),
    };
    if serde_json::to_vec(&patch).is_ok_and(|s| s.len() <= 32 * 1024) {
        patch
    } else {
        Reply::Snapshot { frame: frame.clone() }
    }
}
