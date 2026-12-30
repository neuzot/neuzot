//! Bounded list and detail pages for both native adapters.
use super::Entry;
use neuzot_proto::view::{Action, Frame, Layout, PAGE, Row};

fn action(id: &str, label: &str) -> Action {
    Action { id: id.into(), label: label.into() }
}

pub(super) fn frame(view: u64, rev: u64, query: &str) -> Frame {
    Frame {
        layout: Layout::SearchFirst,
        view, rev,
        field: action("filter", "원문·번역·언어 검색"),
        query: query.into(),
        summary: String::new(),
        buttons: Vec::new(),
        list: action("inspect", "번역 기록"),
        rows: Vec::new(),
    }
}

// Bound by Unicode scalars, including the worst-case four bytes per scalar.
// No untrusted control characters may appear in View1 labels.
fn preview(input: &str, limit: usize) -> String {
    let mut chars = input.chars();
    let mut value: String = chars.by_ref().take(limit)
        .map(|c| if c.is_whitespace() || c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() { value.push('…'); }
    if value.trim().is_empty() { return "—".into(); }
    value
}

pub(super) fn list(entries: &[Entry], frame: &mut Frame) {
    let query = frame.query.trim().to_lowercase();
    for entry in entries {
        let (source, result, language) = &entry.text;
        if !query.is_empty() && ![source, result, language].iter()
            .any(|part| part.to_lowercase().contains(&query))
        {
            continue;
        }
        frame.rows.push(Row {
            id: entry.id.clone(),
            label: preview(source, 96),
            detail: format!("{} · {}", preview(language, 16), preview(result, 128)),
            icon: "accessories-dictionary".into(),
        });
    }
    frame.summary = match frame.rows.len() {
        _ if entries.is_empty() => "저장된 번역이 없습니다".into(),
        0 => "검색 결과가 없습니다".into(),
        n if query.is_empty() => format!("번역 기록 {n}개"),
        n => format!("검색 결과 {n}개"),
    };
}

/// Byte offsets into the exact tuple identified by id. A long source never
/// pushes the translation off the first page. Only visited offsets are kept.
pub(super) struct Detail {
    pub id: String,
    pages: Vec<[usize; 2]>,
    next: Option<[usize; 2]>,
}

impl Detail {
    pub fn new(id: &str) -> Self {
        Self { id: id.into(), pages: vec![[0, 0]], next: None }
    }

    pub fn navigate(&mut self, action: &str) -> bool {
        match action {
            "previous" if self.pages.len() > 1 => { self.pages.pop(); }
            "next" => {
                let Some(next) = self.next.take() else { return false };
                self.pages.push(next);
            }
            _ => return false,
        }
        true
    }

    pub fn render(&mut self, entry: &Entry, frame: &mut Frame) {
        let (source, result, language) = &entry.text;
        let page = self.pages.len();
        let mut offsets = self.pages[page - 1];
        frame.list = action("return", "원문과 번역 · 선택하면 목록으로");
        frame.buttons.push(action("back", "목록"));
        if page > 1 { frame.buttons.push(action("previous", "이전")); }
        let target = format!("번역 · {}", preview(language, 16));
        for (side, (title, text)) in [("원문", source), (target.as_str(), result)].into_iter().enumerate() {
            let offset = &mut offsets[side];
            if *offset == text.len() && page > 1 { continue; }
            for i in 0..PAGE / 2 {
                let id = format!("{}-{side}-{offset}", self.id);
                let label = if i == 0 { title.to_owned() } else { line(text, offset) };
                let detail = line(text, offset);
                frame.rows.push(Row { id, label, detail, icon: String::new() });
                if *offset == text.len() { break; }
            }
        }
        let more = offsets != [source.len(), result.len()];
        self.next = more.then_some(offsets);
        if more { frame.buttons.push(action("next", "다음")); }
        frame.summary = if page == 1 && !more { "기록 상세".into() } else { format!("상세 {page}쪽") };
    }
}

// View1 has two single-line fields per row. Split long paragraphs at a
// character boundary and make line breaks visible, without truncating the
// rest of either document or allocating an unbounded vector of lines.
fn line(text: &str, offset: &mut usize) -> String {
    let mut line = String::new();
    let mut units = 0;
    let mut word_break = None;
    for ch in text[*offset..].chars() {
        units += if ch.is_ascii() { 1 } else { 2 };
        if units > 28 {
            if let Some((end, len)) = word_break {
                *offset = end;
                line.truncate(len);
            }
            break;
        }
        *offset += ch.len_utf8();
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            if ch == '\r' && text[*offset..].starts_with('\n') { *offset += 1; }
            line.push('↵');
            break;
        }
        line.push(if ch.is_control() { ' ' } else { ch });
        if ch.is_whitespace() && units >= 14 { word_break = Some((*offset, line.len())); }
    }
    if !line.is_empty() && line.trim().is_empty() { line = "␣".into(); }
    line
}
