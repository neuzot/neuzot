use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::apps::{AppEntry, AppId, FrecencyEntry};
use crate::config::AppsViewModeConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppsViewMode {
    Grid,
    List,
    Files,
}

impl AppsViewMode {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Grid, Self::List, Self::Files];

    pub fn position(self) -> f32 {
        self as u8 as f32
    }

    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Grid => lang.pick("앱 격자", "App grid"),
            Self::List => lang.pick("앱 목록", "App list"),
            Self::Files => lang.pick("파일 탐색", "Browse files"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Grid => "layout-grid",
            Self::List => "list",
            Self::Files => "folder",
        }
    }
}

impl From<AppsViewModeConfig> for AppsViewMode {
    fn from(v: AppsViewModeConfig) -> Self {
        match v {
            AppsViewModeConfig::List => Self::List,
            AppsViewModeConfig::Grid => Self::Grid,
            AppsViewModeConfig::Files => Self::Files,
        }
    }
}

impl From<AppsViewMode> for AppsViewModeConfig {
    fn from(v: AppsViewMode) -> Self {
        match v {
            AppsViewMode::List => Self::List,
            AppsViewMode::Grid => Self::Grid,
            AppsViewMode::Files => Self::Files,
        }
    }
}

pub struct AppsState {
    pub all_apps: Vec<AppEntry>,
    pub frecency: HashMap<AppId, FrecencyEntry>,
    pub selected: usize,
    pub scroll: usize,
    pub follow_selected: bool,
    pub view_mode: AppsViewMode,
    pub last_app_view: AppsViewMode,
    pub last_grid_cols: usize,
    pub input: rice_input::InputBuffer,
    pub icon_path_cache: HashMap<String, Option<PathBuf>>,
    pub cached_icon_theme: String,
}

/// Prefer the desktop ID. A shared executable or window class alone may
/// describe several launchers, so only accept an unambiguous alias.
pub(crate) fn window_app<'a>(apps: &'a [AppEntry], id: &str) -> Option<&'a AppEntry> {
    let raw = id.trim();
    let id = raw.strip_suffix(".desktop").unwrap_or(raw);
    if id.is_empty() { return None; }
    // Some application IDs (e.g. org.telegram.desktop) include this suffix.
    let by_id = |name: &str| apps.iter().find(|app| app.id.eq_ignore_ascii_case(name));
    if let Some(app) = by_id(raw).or_else(|| raw.strip_suffix(".desktop").and_then(by_id)) {
        return Some(app);
    }
    let mut classes = apps.iter().filter(|app| app.startup_wm_class.eq_ignore_ascii_case(id));
    if let Some(app) = classes.next() {
        return classes.next().is_none().then_some(app);
    }
    let mut aliases = apps.iter().filter(|app| {
        [&app.exec_bin, &app.name, &app.local_name, &app.icon]
            .iter().any(|alias| alias.eq_ignore_ascii_case(id))
    });
    let app = aliases.next()?;
    aliases.next().is_none().then_some(app)
}

pub(crate) fn window_icon(
    cache: &mut HashMap<String, Option<PathBuf>>,
    app: Option<&AppEntry>,
    app_id: &str,
    theme: &str,
) -> Option<PathBuf> {
    if let Some(path) = app.and_then(|app| cached_icon(cache, &app.icon, theme)) {
        return Some(path);
    }

    // A client can choose its window ID. Only desktop entries may supply a path.
    let mut by_name = |name: &str| {
        let name = name.trim();
        if matches!(name, "" | "." | "..")
            || name.len() > 255
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return None;
        }
        cached_icon(cache, name, theme)
    };
    let id = app_id.trim();
    by_name(id).or_else(|| by_name(id.strip_suffix(".desktop")?))
}

pub(crate) fn cached_icon(
    cache: &mut HashMap<String, Option<PathBuf>>,
    icon: &str,
    theme: &str,
) -> Option<PathBuf> {
    if icon.is_empty() { return None; }
    if let Some(path) = cache.get(icon) { return path.clone(); }
    let path = crate::apps::resolve_icon_path(icon, theme);
    cache.insert(icon.to_owned(), path.clone());
    path
}

impl AppsState {
    pub fn new(all_apps: Vec<AppEntry>) -> Self {
        Self {
            all_apps,
            frecency: HashMap::new(),
            selected: 0,
            scroll: 0,
            follow_selected: true,
            view_mode: AppsViewMode::List,
            last_app_view: AppsViewMode::List,
            last_grid_cols: 4,
            input: rice_input::InputBuffer::new(),
            icon_path_cache: HashMap::new(),
            cached_icon_theme: String::new(),
        }
    }

    pub fn with_frecency(mut self, frecency: HashMap<AppId, FrecencyEntry>) -> Self {
        self.frecency = frecency;
        self
    }

    pub fn with_view_mode(mut self, mode: AppsViewMode) -> Self {
        self.set_view_mode(mode);
        self
    }

    pub fn record_launch(&mut self, app_id: &str) {
        self.record_launch_at(app_id, now_unix_secs());
    }

    pub fn record_launch_at(&mut self, app_id: &str, now: u64) {
        let entry = self.frecency.entry(app_id.to_string()).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last_used = now;
    }

    pub fn set_view_mode(&mut self, mode: AppsViewMode) {
        if mode != AppsViewMode::Files {
            if self.last_app_view != mode {
                self.follow_selected = true;
            }
            self.last_app_view = mode;
        }
        self.view_mode = mode;
    }

    pub fn reset_selection(&mut self) {
        self.selected = 0;
        self.scroll = 0;
        self.follow_selected = true;
    }

    pub fn filtered(&self, preedit: &str, show_search: bool) -> Vec<(usize, &AppEntry)> {
        let q_raw = if !show_search {
            String::new()
        } else if !preedit.is_empty() {
            rice_input::format_input_text(&self.input.text, self.input.cursor, preedit).0
        } else {
            self.input.text.clone()
        };
        let q = q_raw.trim().to_lowercase();
        let now = now_unix_secs();

        if q.is_empty() {
            let mut items: Vec<(usize, i32, &AppEntry)> = self
                .all_apps
                .iter()
                .enumerate()
                .map(|(i, app)| {
                    let freq = frecency_bonus(self.frecency.get(&app.id), now);
                    (i, freq, app)
                })
                .collect();
            items.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| a.2.name.to_lowercase().cmp(&b.2.name.to_lowercase()))
            });
            return items.into_iter().map(|(i, _, app)| (i, app)).collect();
        }

        let tokens: Vec<QueryToken> = q
            .split_whitespace()
            .filter(|t| !t.is_empty())
            .map(QueryToken::new)
            .collect();
        if tokens.is_empty() {
            return self.all_apps.iter().enumerate().collect();
        }

        let mut scored: Vec<(usize, i32, &AppEntry)> = self
            .all_apps
            .iter()
            .enumerate()
            .filter_map(|(idx, app)| {
                let mut total = 0i32;
                for tok in &tokens {
                    let s = score_app_for_token(app, tok)?;
                    total += s;
                }
                total += frecency_bonus(self.frecency.get(&app.id), now);
                Some((idx, total, app))
            })
            .collect();

        scored.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.2.name.to_lowercase().cmp(&b.2.name.to_lowercase()))
        });
        scored.into_iter().map(|(i, _, app)| (i, app)).collect()
    }
}

struct QueryToken {
    raw: String,
    is_choseong_only: bool,
    en_qwerty: Option<String>,
}

impl QueryToken {
    fn new(tok: &str) -> Self {
        let is_choseong_only = !tok.is_empty() && tok.chars().all(is_hangul_choseong);
        let en_qwerty = if tok.chars().any(is_hangul_char) {
            let converted = hangul_to_dubeolsik_ascii(tok);
            if !converted.is_empty() && converted != tok {
                Some(converted)
            } else {
                None
            }
        } else {
            None
        };
        Self {
            raw: tok.to_string(),
            is_choseong_only,
            en_qwerty,
        }
    }
}

fn score_app_for_token(app: &AppEntry, tok: &QueryToken) -> Option<i32> {
    let direct = score_app_with_query(app, &tok.raw, tok.is_choseong_only);
    let converted = tok
        .en_qwerty
        .as_deref()
        .and_then(|en| score_app_with_query(app, en, false))
        .map(|s| (s * 9) / 10);

    match (direct, converted) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn score_app_with_query(app: &AppEntry, q: &str, is_choseong_only: bool) -> Option<i32> {
    let mut best: Option<i32> = None;
    let mut consider = |score: Option<i32>| {
        if let Some(s) = score {
            best = Some(best.map_or(s, |cur| cur.max(s)));
        }
    };

    // Primary fields: Name, Name[ko], Exec binary name
    consider(score_primary_field(&app.name, q, is_choseong_only, 0));
    if !app.local_name.is_empty() {
        consider(score_primary_field(&app.local_name, q, is_choseong_only, 0));
    }
    if !app.exec_bin.is_empty() {
        consider(score_primary_field(&app.exec_bin, q, is_choseong_only, -25));
    }

    // Secondary fields: GenericName, Keywords/Categories
    if !app.generic_name.is_empty() {
        consider(score_secondary_field(&app.generic_name, q, is_choseong_only, 320));
    }
    if !app.keywords.is_empty() {
        consider(score_secondary_field(&app.keywords, q, is_choseong_only, 280));
    }

    // Tertiary fields: Comment, full Exec
    if !app.comment.is_empty() {
        consider(score_secondary_field(&app.comment, q, is_choseong_only, 190));
    }
    if !app.exec.is_empty() {
        consider(score_secondary_field(&app.exec, q, false, 150));
    }

    best
}

fn score_primary_field(field: &str, q: &str, is_choseong_only: bool, bias: i32) -> Option<i32> {
    if field.is_empty() || q.is_empty() {
        return None;
    }
    let low = field.to_lowercase();

    // 1. Exact match
    if low == q {
        return Some(1000 + bias);
    }

    // 2. Prefix match (shorter names rank slightly higher)
    if low.starts_with(q) {
        let len_bonus = (40i32 - (low.chars().count() as i32 - q.chars().count() as i32)).clamp(0, 40);
        return Some(740 + len_bonus + bias);
    }

    // 3. Word-boundary prefix match (e.g., "code" in "Visual Studio Code")
    if has_word_boundary_prefix(&low, q) {
        return Some(590 + bias);
    }

    // 4. Hangul choseong match (e.g., "ㅌㅁㄴ" in "터미널")
    if is_choseong_only {
        let cho = extract_choseong_compact(field);
        if cho == q {
            return Some(620 + bias);
        }
        if cho.starts_with(q) {
            return Some(560 + bias);
        }
        if cho.contains(q) {
            return Some(390 + bias);
        }
    }

    // 5. Acronym / initials match (e.g., "vsc" in "Visual Studio Code", "gh" in "GitHub")
    if q.chars().count() >= 2 {
        let acro = extract_acronym(field);
        if acro == q {
            return Some(560 + bias);
        }
        if acro.starts_with(q) {
            return Some(520 + bias);
        }
    }

    // 6. Substring match
    if let Some(pos) = low.find(q) {
        let pos_penalty = (pos as i32).min(40);
        return Some(440 - pos_penalty + bias);
    }

    // 7. Fuzzy subsequence match (for queries >= 2 chars)
    if q.chars().count() >= 2
        && let Some(fuzzy) = fuzzy_subsequence_score(&low, q)
    {
        return Some(fuzzy + bias);
    }

    None
}

fn score_secondary_field(field: &str, q: &str, is_choseong_only: bool, base: i32) -> Option<i32> {
    if field.is_empty() || q.is_empty() {
        return None;
    }
    let low = field.to_lowercase();
    if low == q {
        return Some(base + 80);
    }
    if low.starts_with(q) || has_word_boundary_prefix(&low, q) {
        return Some(base + 45);
    }
    if low.contains(q) {
        return Some(base);
    }
    if is_choseong_only {
        let cho = extract_choseong_compact(field);
        if cho.starts_with(q) {
            return Some(base + 30);
        }
        if cho.contains(q) {
            return Some(base - 20);
        }
    }
    None
}

fn has_word_boundary_prefix(lower_text: &str, q: &str) -> bool {
    let mut prev_sep = true;
    for (byte_idx, ch) in lower_text.char_indices() {
        if prev_sep && lower_text[byte_idx..].starts_with(q) {
            return true;
        }
        prev_sep = matches!(ch, ' ' | '-' | '_' | '.' | '/' | ':' | '(' | '[');
    }
    false
}

fn extract_acronym(original: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = true;
    let mut prev_lower = false;
    for ch in original.chars() {
        let is_sep = matches!(ch, ' ' | '-' | '_' | '.' | '/' | ':' | '(' | ')');
        if is_sep {
            prev_sep = true;
            prev_lower = false;
            continue;
        }
        if prev_sep || (prev_lower && ch.is_uppercase()) {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
        prev_sep = false;
        prev_lower = ch.is_lowercase();
    }
    out
}

fn fuzzy_subsequence_score(target: &str, query: &str) -> Option<i32> {
    let t_chars: Vec<char> = target.chars().collect();
    let q_chars: Vec<char> = query.chars().collect();
    if q_chars.is_empty() || q_chars.len() > t_chars.len() {
        return None;
    }

    let mut ti = 0usize;
    let mut prev_match: Option<usize> = None;
    let mut score = 200i32;
    let mut total_gaps = 0usize;

    for &qc in &q_chars {
        let mut found = None;
        while ti < t_chars.len() {
            if t_chars[ti] == qc {
                found = Some(ti);
                ti += 1;
                break;
            }
            ti += 1;
        }
        let idx = found?;
        if idx == 0 {
            score += 32;
        } else if matches!(t_chars[idx - 1], ' ' | '-' | '_' | '.' | '/') {
            score += 24;
        }
        if let Some(prev) = prev_match {
            if idx == prev + 1 {
                score += 22;
            } else {
                let gap = idx - prev - 1;
                total_gaps += gap;
                score -= (gap as i32 * 5).min(30);
            }
        }
        prev_match = Some(idx);
    }

    // Reject overly sparse noise matches
    if total_gaps > q_chars.len() * 4 + 4 {
        return None;
    }
    Some(score.clamp(120, 380))
}

fn is_hangul_choseong(c: char) -> bool {
    matches!(
        c,
        'ㄱ' | 'ㄲ' | 'ㄴ' | 'ㄷ' | 'ㄸ' | 'ㄹ' | 'ㅁ' | 'ㅂ' | 'ㅃ' | 'ㅅ'
            | 'ㅆ' | 'ㅇ' | 'ㅈ' | 'ㅉ' | 'ㅊ' | 'ㅋ' | 'ㅌ' | 'ㅍ' | 'ㅎ'
    )
}

fn is_hangul_char(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c) || ('\u{3131}'..='\u{3163}').contains(&c)
}

const CHOSEONG_CHARS: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ',
    'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ',
];

fn extract_choseong_compact(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if ('\u{AC00}'..='\u{D7A3}').contains(&c) {
            let code = c as u32 - 0xAC00;
            let cho = (code / (21 * 28)) as usize;
            if let Some(&ch) = CHOSEONG_CHARS.get(cho) {
                out.push(ch);
            }
        } else if is_hangul_choseong(c) {
            out.push(c);
        }
    }
    out
}

fn hangul_to_dubeolsik_ascii(text: &str) -> String {
    const CHO_KEY: [&str; 19] = [
        "r", "r", "s", "e", "e", "f", "a", "q", "q", "t",
        "t", "d", "w", "w", "c", "z", "x", "v", "g",
    ];
    const JUNG_KEY: [&str; 21] = [
        "k", "o", "i", "o", "j", "p", "u", "p", "h", "hk",
        "ho", "hl", "y", "n", "nj", "np", "nl", "b", "m", "ml", "l",
    ];
    const JONG_KEY: [&str; 28] = [
        "", "r", "r", "rt", "s", "sw", "sg", "e", "f", "fr",
        "fa", "fq", "ft", "fx", "fv", "fg", "a", "q", "qt", "t",
        "t", "d", "w", "c", "z", "x", "v", "g",
    ];

    let mut out = String::new();
    for c in text.chars() {
        if ('\u{AC00}'..='\u{D7A3}').contains(&c) {
            let code = c as u32 - 0xAC00;
            let cho = (code / (21 * 28)) as usize;
            let jung = ((code % (21 * 28)) / 28) as usize;
            let jong = (code % 28) as usize;
            out.push_str(CHO_KEY[cho]);
            out.push_str(JUNG_KEY[jung]);
            out.push_str(JONG_KEY[jong]);
        } else if let Some(mapped) = compat_jamo_to_ascii(c) {
            out.push_str(mapped);
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn compat_jamo_to_ascii(c: char) -> Option<&'static str> {
    Some(match c {
        'ㄱ' | 'ㄲ' => "r",
        'ㄴ' => "s",
        'ㄷ' | 'ㄸ' => "e",
        'ㄹ' => "f",
        'ㅁ' => "a",
        'ㅂ' | 'ㅃ' => "q",
        'ㅅ' | 'ㅆ' => "t",
        'ㅇ' => "d",
        'ㅈ' | 'ㅉ' => "w",
        'ㅊ' => "c",
        'ㅋ' => "z",
        'ㅌ' => "x",
        'ㅍ' => "v",
        'ㅎ' => "g",
        'ㅏ' => "k",
        'ㅐ' | 'ㅒ' => "o",
        'ㅑ' => "i",
        'ㅓ' => "j",
        'ㅔ' | 'ㅖ' => "p",
        'ㅕ' => "u",
        'ㅗ' => "h",
        'ㅛ' => "y",
        'ㅜ' => "n",
        'ㅠ' => "b",
        'ㅡ' => "m",
        'ㅣ' => "l",
        _ => return None,
    })
}

fn frecency_bonus(entry: Option<&FrecencyEntry>, now: u64) -> i32 {
    let Some(e) = entry else {
        return 0;
    };
    if e.count == 0 {
        return 0;
    }
    let age = now.saturating_sub(e.last_used);
    let decay = if age <= 3_600 {
        1.0
    } else if age <= 86_400 {
        0.85
    } else if age <= 86_400 * 7 {
        0.65
    } else if age <= 86_400 * 30 {
        0.45
    } else {
        0.25
    };
    let raw = ((e.count as f32).ln_1p() * 35.0 * decay).round() as i32;
    raw.clamp(1, 90)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_prefers_the_launcher_then_the_literal_id_then_the_short_id() {
        let app = AppEntry {
            icon: "launcher".into(),
            ..Default::default()
        };
        let mut cache = HashMap::from([
            ("launcher".into(), Some("app.png".into())),
            ("org.example.desktop".into(), Some("full.png".into())),
            ("org.example".into(), Some("short.png".into())),
        ]);
        let id = "org.example.desktop";
        let icon = |cache: &mut _| window_icon(cache, Some(&app), id, "test");
        assert_eq!(icon(&mut cache), Some("app.png".into()));
        cache.insert("launcher".into(), None);
        assert_eq!(icon(&mut cache), Some("full.png".into()));
        cache.insert(id.into(), None);
        assert_eq!(icon(&mut cache), Some("short.png".into()));
        cache.insert("org.example".into(), None);
        assert_eq!(icon(&mut cache), None);
    }

    #[test]
    fn window_ids_cannot_supply_icon_paths() {
        let mut cache = HashMap::new();
        for id in ["", ".", "..", "/tmp/icon.png", "../other", "a/b", "a\\b", "bad\0id", &"x".repeat(256)] {
            assert_eq!(window_icon(&mut cache, None, id, "test"), None);
        }
        assert!(cache.is_empty());
    }

    fn mk_app(
        name: &str,
        local_name: &str,
        generic_name: &str,
        exec: &str,
        exec_bin: &str,
        comment: &str,
        keywords: &str,
    ) -> AppEntry {
        AppEntry {
            id: name.to_lowercase().replace(' ', "-"),
            desktop_file: std::path::PathBuf::from(format!("/tmp/{name}.desktop")),
            name: name.into(),
            local_name: local_name.into(),
            generic_name: generic_name.into(),
            exec: exec.into(),
            exec_argv: exec.split_whitespace().map(str::to_string).collect(),
            exec_bin: exec_bin.into(),
            comment: comment.into(),
            keywords: keywords.into(),
            icon: String::new(),
            startup_wm_class: String::new(),
        }
    }

    #[test]
    fn ranks_exact_and_prefix_above_comment_matches() {
        let apps = vec![
            mk_app(
                "Alpha Helper",
                "",
                "",
                "alpha-helper",
                "alpha-helper",
                "Launches kitty terminal sessions",
                "",
            ),
            mk_app("Kitty", "키티", "Terminal", "kitty", "kitty", "Fast GPU terminal", "shell"),
            mk_app(
                "Kitty Configurator",
                "",
                "",
                "kitty-cfg",
                "kitty-cfg",
                "Configure kitty",
                "",
            ),
        ];
        let mut st = AppsState::new(apps);
        st.input.text = "kitty".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 3);
        assert_eq!(res[0].1.name, "Kitty");
        assert_eq!(res[1].1.name, "Kitty Configurator");
        assert_eq!(res[2].1.name, "Alpha Helper");
    }

    #[test]
    fn supports_acronym_multi_token_and_fuzzy_queries() {
        let apps = vec![
            mk_app(
                "Visual Studio Code",
                "",
                "Text Editor",
                "/usr/bin/code %F",
                "code",
                "Code Editing. Redefined.",
                "vscode ide",
            ),
            mk_app(
                "Firefox Developer Edition",
                "파이어폭스",
                "Web Browser",
                "firefox-developer-edition",
                "firefox-developer-edition",
                "Browse the Web",
                "internet 브라우저",
            ),
        ];
        let mut st = AppsState::new(apps);

        st.input.text = "vsc".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1.name, "Visual Studio Code");

        st.input.text = "fire dev".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1.name, "Firefox Developer Edition");

        st.input.text = "ffde".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1.name, "Firefox Developer Edition");
    }

    #[test]
    fn supports_korean_choseong_and_dubeolsik_typo_conversion() {
        let apps = vec![
            mk_app("Kitty", "터미널", "Terminal", "kitty", "kitty", "GPU terminal", ""),
            mk_app("Firefox", "파이어폭스", "웹 브라우저", "firefox", "firefox", "", "브라우저"),
        ];
        let mut st = AppsState::new(apps);

        // Choseong search against Name[ko]
        st.input.text = "ㅌㅁㄴ".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1.name, "Kitty");

        // Dubeolsik Hangul keyboard mistype for "kitty" ("ㅏㅑㅅㅅㅛ")
        st.input.text = "ㅏㅑㅅㅅㅛ".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1.name, "Kitty");

        // Dubeolsik Hangul mistype for "fire" ("ㄹㅑㄱㄷ")
        st.input.text = "ㄹㅑㄱㄷ".into();
        let res = st.filtered("", true);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1.name, "Firefox");
    }

    #[test]
    fn frecency_promotes_recently_used_apps_on_empty_query() {
        let apps = vec![
            mk_app("Alpha", "", "", "alpha", "alpha", "", ""),
            mk_app("Zed", "", "", "zed", "zed", "", ""),
        ];
        let zed_id = apps[1].id.clone();
        let mut st = AppsState::new(apps);
        st.record_launch(&zed_id);
        let res = st.filtered("", true);
        assert_eq!(res[0].1.name, "Zed");
        assert_eq!(res[1].1.name, "Alpha");
    }
}
