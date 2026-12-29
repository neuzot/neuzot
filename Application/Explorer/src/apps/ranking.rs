use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use super::{AppEntry, AppId, FrecencyEntry};

pub fn ranked<'a>(
    apps: &'a [AppEntry],
    frecency: &HashMap<AppId, FrecencyEntry>,
    q_raw: &str,
    now: u64,
) -> Vec<(usize, &'a AppEntry)> {
    let q = q_raw.trim().to_lowercase();

    if q.is_empty() {
        let mut items: Vec<(usize, i32, &AppEntry)> = apps
            .iter()
            .enumerate()
            .map(|(i, app)| {
                let freq = frecency_bonus(frecency.get(&app.id), now);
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
        return apps.iter().enumerate().collect();
    }

    let mut scored: Vec<(usize, i32, &AppEntry)> = apps
        .iter()
        .enumerate()
        .filter_map(|(idx, app)| {
            let mut total = 0i32;
            for tok in &tokens {
                let s = score_app_for_token(app, tok)?;
                total += s;
            }
            total += frecency_bonus(frecency.get(&app.id), now);
            Some((idx, total, app))
        })
        .collect();

    scored.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.2.name.to_lowercase().cmp(&b.2.name.to_lowercase()))
    });
    scored.into_iter().map(|(i, _, app)| (i, app)).collect()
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

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

