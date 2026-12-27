use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::time::Duration;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::execute;
use crossterm::style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use neuzot_file_system::{Directory, DirectoryWatch, Kind};

use crate::backend::PickerMode;

#[derive(Debug, Clone)]
pub struct PickerCliArgs {
    pub mode: PickerMode,
    pub start_dir: PathBuf,
    pub out_file: PathBuf,
    pub null_terminated: bool,
    pub multiple: bool,
    pub title: String,
    pub default_name: OsString,
}

impl PickerCliArgs {
    pub(crate) fn initial_dir(&self) -> PathBuf {
        if self.start_dir.is_dir() {
            std::path::absolute(&self.start_dir).unwrap_or_else(|_| self.start_dir.clone())
        } else {
            crate::uri::resolve_start_dir(None, None)
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) is_dir: bool,
}

fn list_entries(cwd: &std::path::Path, mode: PickerMode, show_hidden: bool) -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Some(parent) = cwd.parent() {
        entries.push(Entry {
            name: "..".to_string(),
            path: parent.to_path_buf(),
            is_dir: true,
        });
    }

    if let Ok((_, rows)) = Directory::read(cwd) {
        entries.extend(rows.into_iter().filter_map(|row| {
            let is_dir = row.kind() == Kind::Folder;
            if !row.matches("", show_hidden)
                || row.kind() == Kind::Other
                || (mode == PickerMode::Directory && !is_dir)
            {
                return None;
            }
            Some(Entry {
                name: row.name().into_owned(),
                path: row.path().to_owned(),
                is_dir,
            })
        }));
    }
    entries
}

fn filter_entries(entries: &[Entry], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| q.is_empty() || fuzzy_contains(&e.name.to_lowercase(), &q))
        .map(|(i, _)| i)
        .collect()
}

pub(crate) struct PickerState {
    pub args: PickerCliArgs,
    pub cwd: PathBuf,
    pub entries: Vec<Entry>,
    pub filtered_entries: Vec<usize>,
    pub selected: Option<usize>,
    pub scroll: usize,
    pub query: String,
    pub save_name: OsString,
    pub save_existing: bool,
    pub editing_save_name: bool,
    pub show_hidden: bool,
    pub marked: BTreeSet<PathBuf>,
    pub result: Option<Option<Vec<PathBuf>>>,
    pub watch: DirectoryWatch,
    pub stale: bool,
}

impl PickerState {
    pub fn new(args: PickerCliArgs) -> Self {
        let cwd = args.initial_dir();
        let save_name = args.default_name.clone();
        let editing_save_name = args.mode == PickerMode::Save;

        let mut st = Self {
            args,
            save_existing: editing_save_name && cwd.join(&save_name).is_file(),
            cwd,
            entries: Vec::new(),
            filtered_entries: Vec::new(),
            selected: None,
            scroll: 0,
            query: String::new(),
            save_name,
            editing_save_name,
            show_hidden: false,
            marked: BTreeSet::new(),
            result: None,
            watch: DirectoryWatch::default(),
            stale: false,
        };
        st.reload_entries();
        st
    }

    pub fn reload_entries(&mut self) {
        self.watch.arm(&self.cwd);
        self.entries = list_entries(&self.cwd, self.args.mode, self.show_hidden);
        self.apply_file_filter();
    }

    pub fn apply_file_filter(&mut self) {
        self.filtered_entries = filter_entries(&self.entries, &self.query);
        self.selected = (!self.filtered_entries.is_empty()).then_some(0);
        self.scroll = 0;
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.filtered_entries
            .get(self.selected?)
            .and_then(|&i| self.entries.get(i))
    }

    // Reordering must never turn Enter into a command on a different file.
    pub fn refresh(&mut self) {
        let old = self.selected_entry().cloned();
        let had_selection = old.is_some();
        let marked = self.marked.len();
        let scroll = self.scroll;
        self.reload_entries();
        self.selected = old.and_then(|old| {
            self.filtered_entries.iter().position(|&i| {
                let row = &self.entries[i];
                row.path == old.path && row.is_dir == old.is_dir
            })
        });
        self.scroll = scroll.min(self.filtered_entries.len().saturating_sub(1));
        self.marked.retain(|p| p.is_file());
        self.stale |= (had_selection && self.selected.is_none()) || marked != self.marked.len();
    }

    pub fn refresh_if_changed(&mut self) -> bool {
        if !self.watch.take_changed() {
            return false;
        }
        self.refresh();
        true
    }

    pub fn up(&mut self) {
        if let Some(parent) = self.cwd.parent() {
            self.enter_dir(parent.to_path_buf());
        }
    }

    fn enter_dir(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.cwd = dir;
            self.save_existing =
                self.args.mode == PickerMode::Save && self.cwd.join(&self.save_name).is_file();
            self.query.clear();
            self.reload_entries();
        } else {
            self.refresh();
            self.stale = true;
        }
    }

    pub fn move_selection(&mut self, delta: isize, wrap: bool) {
        let count = self.filtered_entries.len() as isize;
        self.selected = if count == 0 {
            None
        } else if let Some(current) = self.selected {
            let next = current as isize + delta;
            let index = if wrap {
                next.rem_euclid(count)
            } else {
                next.clamp(0, count - 1)
            };
            Some(index as usize)
        } else {
            Some(self.scroll)
        };
    }

    pub fn reveal_selection(&mut self, visible: usize) {
        self.scroll = self
            .scroll
            .min(self.filtered_entries.len().saturating_sub(visible));
        if let Some(selected) = self.selected {
            self.scroll = self
                .scroll
                .min(selected)
                .max((selected + 1).saturating_sub(visible));
        }
    }

    pub fn toggle_mark_selected(&mut self) {
        if self.args.multiple
            && let Some(entry) = self.selected_entry().filter(|e| !e.is_dir)
        {
            let path = entry.path.clone();
            if !self.marked.remove(&path) {
                self.marked.insert(path);
            }
        }
    }

    pub fn backspace_save_name(&mut self) {
        let mut bytes = std::mem::take(&mut self.save_name).into_vec();
        if bytes.is_empty() {
            return;
        }
        // A native filename can have a non-UTF-8 prefix. Only edit the last character.
        let end = bytes.len();
        let start = (end.saturating_sub(4)..end)
            .rev()
            .find(|&i| std::str::from_utf8(&bytes[i..]).is_ok())
            .unwrap_or(end - 1);
        bytes.truncate(start);
        self.save_name = OsString::from_vec(bytes);
        self.save_existing = false;
    }

    pub fn confirm_save(&mut self) {
        if !self.save_name.is_empty() {
            self.result = Some(Some(vec![self.cwd.join(&self.save_name)]));
        }
    }

    pub fn confirm_primary(&mut self) {
        match self.args.mode {
            PickerMode::Directory => self.result = Some(Some(vec![self.cwd.clone()])),
            PickerMode::Save => self.confirm_save(),
            PickerMode::Open if !self.marked.is_empty() => {
                self.result = Some(Some(self.marked.iter().cloned().collect()));
            }
            PickerMode::Open => self.activate_selected(),
        }
    }

    pub fn activate_selected(&mut self) {
        if self.args.mode == PickerMode::Save && self.editing_save_name {
            self.confirm_save();
            return;
        }
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        if entry.is_dir {
            self.enter_dir(entry.path);
        } else if self.args.mode == PickerMode::Save {
            self.save_name = entry.path.file_name().unwrap_or_default().to_owned();
            self.save_existing = true;
            self.editing_save_name = true;
        } else if self.marked.is_empty() {
            self.result = Some(Some(vec![entry.path]));
        } else {
            self.result = Some(Some(self.marked.iter().cloned().collect()));
        }
    }

    // A newly typed save target can be absent. A selected overwrite target cannot.
    pub fn reject_stale_result(&mut self) -> bool {
        if let Some(Some(paths)) = &self.result
            && (!self.args.mode.accepts(paths)
                || (self.save_existing && !paths.iter().all(|p| p.is_file())))
        {
            self.result = None;
            self.refresh();
            self.stale = true;
            return true;
        }
        false
    }

    pub fn write_selection(&self, paths: &[PathBuf]) -> io::Result<()> {
        // The portal requests NULs for native paths. Keep line output for direct callers.
        let separator = if self.args.null_terminated { 0 } else { b'\n' };
        let mut body = Vec::new();
        for p in paths {
            body.extend_from_slice(p.as_os_str().as_bytes());
            body.push(separator);
        }
        fs::write(&self.args.out_file, body)
    }
}

fn fuzzy_contains(haystack: &str, needle: &str) -> bool {
    if haystack.contains(needle) {
        return true;
    }
    let mut chars = needle.chars();
    let mut current = match chars.next() {
        Some(c) => c,
        None => return true,
    };
    for h in haystack.chars() {
        if h == current {
            match chars.next() {
                Some(next) => current = next,
                None => return true,
            }
        }
    }
    false
}

pub fn run_picker(args: PickerCliArgs) -> io::Result<bool> {
    let mut state = PickerState::new(args);
    let mut stdout = io::stdout();
    terminal::enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen, Hide)?;

    let outcome = run_loop(&mut stdout, &mut state);

    execute!(stdout, Show, LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;

    match outcome? {
        Some(paths) => {
            state.write_selection(&paths)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn run_loop(stdout: &mut io::Stdout, st: &mut PickerState) -> io::Result<Option<Vec<PathBuf>>> {
    render(stdout, st)?;
    loop {
        let input = event::poll(Duration::from_millis(250))?;
        if input && let Event::Key(key) = event::read()? {
            handle_key(st, key);
        }
        if !st.reject_stale_result()
            && let Some(done) = st.result.take()
        {
            return Ok(done);
        }
        if st.refresh_if_changed() || input {
            render(stdout, st)?;
        }
    }
}

fn handle_key(st: &mut PickerState, key: KeyEvent) {
    st.stale = false;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => st.result = Some(None),
        KeyCode::Char('c') if ctrl => st.result = Some(None),
        KeyCode::Char('.') if ctrl => {
            st.show_hidden = !st.show_hidden;
            st.reload_entries();
        }
        KeyCode::Tab if st.args.mode == PickerMode::Save => {
            st.editing_save_name = !st.editing_save_name;
        }
        KeyCode::F(5) => st.refresh(),
        KeyCode::Char('s') if ctrl => st.confirm_primary(),
        KeyCode::Enter => st.activate_selected(),
        _ if st.editing_save_name => match key.code {
            KeyCode::Backspace => st.backspace_save_name(),
            KeyCode::Up | KeyCode::Down => st.editing_save_name = false,
            KeyCode::Char(c) if !ctrl => {
                st.save_name.push(c.to_string());
                st.save_existing = false;
            }
            _ => {}
        },
        KeyCode::Up => st.move_selection(-1, false),
        KeyCode::Char('k') if ctrl => st.move_selection(-1, false),
        KeyCode::Down => st.move_selection(1, false),
        KeyCode::Char('j') if ctrl => st.move_selection(1, false),
        KeyCode::Char(' ') | KeyCode::Tab if st.args.multiple => {
            if st.selected_entry().is_some_and(|e| !e.is_dir) {
                st.toggle_mark_selected();
                st.move_selection(1, false);
            }
        }
        KeyCode::Backspace if !st.query.is_empty() => {
            st.query.pop();
            st.apply_file_filter();
        }
        KeyCode::Backspace | KeyCode::Left => st.up(),
        KeyCode::Char('h') if ctrl => st.up(),
        KeyCode::Char(c) if !ctrl => {
            st.query.push(c);
            st.apply_file_filter();
        }
        _ => {}
    }
}

fn render(stdout: &mut io::Stdout, st: &mut PickerState) -> io::Result<()> {
    let (cols, rows) = terminal::size().unwrap_or((80, 24));
    let cols = cols as usize;
    let rows = rows as usize;
    let header_lines = 3usize;
    let footer_lines = if st.args.mode == PickerMode::Save {
        3
    } else {
        2
    };
    let list_height = rows.saturating_sub(header_lines + footer_lines).max(1);

    st.reveal_selection(list_height);

    let ice = Color::Rgb {
        r: 120,
        g: 190,
        b: 255,
    };
    let muted = Color::Rgb {
        r: 130,
        g: 145,
        b: 165,
    };
    let accent = Color::Rgb {
        r: 170,
        g: 225,
        b: 255,
    };

    execute!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;

    let lang = neuzot_ui::UiLanguage::current();
    let mode_tag = match st.args.mode {
        PickerMode::Open if st.args.multiple => lang.pick("파일 열기 (다중 선택)", "OPEN FILES"),
        PickerMode::Open => lang.pick("파일 열기", "OPEN FILE"),
        PickerMode::Save => lang.pick("파일 저장", "SAVE FILE"),
        PickerMode::Directory => lang.pick("폴더 선택", "SELECT DIR"),
    };
    let title = if st.args.title.is_empty() {
        lang.pick("느좃 선택기", "Neuzot 0S Picker")
    } else {
        &st.args.title
    };

    let subtitle = st.cwd.display();

    execute!(
        stdout,
        SetForegroundColor(ice),
        SetAttribute(Attribute::Bold),
        Print(truncate(&format!("  [{mode_tag}] {title}"), cols)),
        SetAttribute(Attribute::Reset),
        MoveTo(0, 1),
        SetForegroundColor(muted),
        Print(truncate(&format!("  {subtitle}"), cols)),
        MoveTo(0, 2),
        SetForegroundColor(accent),
        Print(truncate(
            &format!("  {} > {}", lang.pick("검색", "Search"), st.query),
            cols
        )),
        ResetColor
    )?;

    for row in 0..list_height {
        let idx = st.scroll + row;
        let y = (header_lines + row) as u16;
        execute!(stdout, MoveTo(0, y))?;
        let Some(&entry_idx) = st.filtered_entries.get(idx) else {
            continue;
        };
        let entry = &st.entries[entry_idx];
        let is_cur = Some(idx) == st.selected && !st.editing_save_name;
        let mark_str = if st.marked.contains(&entry.path) {
            "*"
        } else {
            " "
        };
        let prefix = if is_cur { ">" } else { " " };
        let icon = if entry.is_dir { "/" } else { "" };
        let line = format!(" {prefix}{mark_str} {}{icon}", entry.name);
        if is_cur {
            execute!(
                stdout,
                SetForegroundColor(ice),
                SetAttribute(Attribute::Bold),
                Print(truncate(&line, cols)),
                SetAttribute(Attribute::Reset),
                ResetColor
            )?;
        } else if entry.is_dir {
            execute!(
                stdout,
                SetForegroundColor(accent),
                Print(truncate(&line, cols)),
                ResetColor
            )?;
        } else {
            execute!(stdout, Print(truncate(&line, cols)))?;
        }
    }

    let footer_y = (rows.saturating_sub(footer_lines)) as u16;
    if st.args.mode == PickerMode::Save {
        let focus_hint = if st.editing_save_name {
            lang.pick("[입력 중]", "[TYPING]")
        } else {
            lang.pick("[Tab으로 편집]", "[Tab to edit]")
        };
        execute!(
            stdout,
            MoveTo(0, footer_y),
            SetForegroundColor(if st.editing_save_name { ice } else { muted }),
            Print(truncate(
                &format!(
                    "  {} {focus_hint}: {}_",
                    lang.pick("다른 이름으로 저장", "Save as"),
                    st.save_name.to_string_lossy()
                ),
                cols
            )),
            ResetColor
        )?;
    }

    let help = match st.args.mode {
        PickerMode::Open if st.args.multiple => lang.pick(
            "  Tab 선택 | Ctrl+S 열기 | ←/BS 상위 | Ctrl+. 숨김 | Esc 취소",
            "  Tab mark | Ctrl+S open | Left/BS up | Ctrl+. hidden | Esc cancel",
        ),
        PickerMode::Open => lang.pick(
            "  Enter 열기 | ←/BS 상위 | Ctrl+. 숨김 | Esc 취소",
            "  Enter open | Left/BS up | Ctrl+. hidden | Esc cancel",
        ),
        PickerMode::Save => lang.pick(
            "  Tab 목록/파일명 전환 | Enter/Ctrl+S 저장 | Esc 취소",
            "  Tab toggle list/filename | Enter/Ctrl+S save | Esc cancel",
        ),
        PickerMode::Directory => lang.pick(
            "  Enter 폴더 열기 | Ctrl+S 현재 폴더 선택 | Esc 취소",
            "  Enter open folder | Ctrl+S select current folder | Esc cancel",
        ),
    };
    let help_y = (rows.saturating_sub(1)) as u16;
    execute!(
        stdout,
        MoveTo(0, help_y),
        SetForegroundColor(muted),
        Print(truncate(
            if st.stale {
                lang.pick(
                    "  경로가 바뀌었습니다. 다시 선택하세요.",
                    "  Path changed. Select again.",
                )
            } else {
                help
            },
            cols
        )),
        ResetColor
    )?;
    stdout.flush()
}

fn truncate(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    s.chars().take(max_cols).collect()
}

pub fn parse_picker_args(args: &[impl AsRef<OsStr>]) -> Result<PickerCliArgs, String> {
    let mut mode = PickerMode::Open;
    let mut start_dir = PathBuf::from(".");
    let mut out_file: Option<PathBuf> = None;
    let mut null_terminated = false;
    let mut multiple = false;
    let mut title = String::new();
    let mut default_name = OsString::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_ref().to_string_lossy().as_ref() {
            "--mode" => {
                i += 1;
                let v = args
                    .get(i)
                    .and_then(|arg| arg.as_ref().to_str())
                    .ok_or("--mode requires a value")?;
                mode = PickerMode::parse(v).ok_or_else(|| format!("invalid mode: {v}"))?;
            }
            "--start-dir" => {
                i += 1;
                start_dir =
                    PathBuf::from(args.get(i).ok_or("--start-dir requires a value")?.as_ref());
            }
            "--out" => {
                i += 1;
                out_file = Some(PathBuf::from(
                    args.get(i).ok_or("--out requires a value")?.as_ref(),
                ));
            }
            "--null" => null_terminated = true,
            "--multiple" => multiple = true,
            "--title" => {
                i += 1;
                title = args
                    .get(i)
                    .ok_or("--title requires a value")?
                    .as_ref()
                    .to_string_lossy()
                    .into_owned();
            }
            "--default-name" => {
                i += 1;
                default_name = args
                    .get(i)
                    .ok_or("--default-name requires a value")?
                    .as_ref()
                    .to_owned();
            }
            other => return Err(format!("unknown picker arg: {other}")),
        }
        i += 1;
    }

    let out_file = out_file.ok_or("--out is required")?;
    Ok(PickerCliArgs {
        mode,
        start_dir,
        out_file,
        null_terminated,
        multiple,
        title,
        default_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_match_handles_subsequence() {
        assert!(fuzzy_contains("2026-12-02-roadmap.md", "road"));
        assert!(fuzzy_contains("2026-12-02-roadmap.md", "26rm"));
        assert!(!fuzzy_contains("alpha.txt", "xyz"));
    }

    #[test]
    fn parses_cli_flags() {
        let raw: Vec<String> = vec![
            "--mode",
            "save",
            "--start-dir",
            "/tmp",
            "--out",
            "/tmp/out.txt",
            "--default-name",
            "hello.rs",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let parsed = parse_picker_args(&raw).unwrap();
        assert_eq!(parsed.mode, PickerMode::Save);
        assert_eq!(parsed.start_dir, PathBuf::from("/tmp"));
        assert_eq!(parsed.default_name, "hello.rs");
    }
}
