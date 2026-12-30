//! MyDic keeps the existing Markdown filenames and wikilink notation.
//! Each save holds the same lock across the source note and all linked notes.
use crate::store::write_lock;
use neuzot_translation::mydic::{Note, Reply, Request};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

// File and update limits do not change when the transport evolves.
const NOTE_LIMIT: usize = 2 * 1024 * 1024;
const BACKLINK_BUDGET: usize = 16 * 1024 * 1024;
const MAX_HIGHLIGHTS: usize = 1024;

fn stem(term: &str) -> String {
    let cleaned: String = term.trim().chars().map(|c| {
        if c.is_alphanumeric() || matches!(c, '-' | '_') || (c as u32) >= 0xAC00 {
            c
        } else {
            '_'
        }
    }).take(64).collect();
    match cleaned.trim_matches('_') {
        "" => "untitled".to_owned(),
        name => name.to_owned(),
    }
}

fn path(dir: &Path, term: &str) -> PathBuf {
    dir.join(format!("{}.md", stem(term)))
}

fn wikilink(term: &str) -> String {
    // A selected phrase can span lines. Keep each link on a single line so
    // a later save finds the exact same backlink bullet.
    let label = term.trim().replace(['\r', '\n'], " ");
    let target = stem(term);
    if target == label {
        format!("[[{target}]]")
    } else {
        format!("[[{target}|{label}]]")
    }
}

fn highlight_label(raw: &str) -> &str {
    let s = raw.trim().trim_matches('=').trim();
    if let Some(inner) = s.strip_prefix("[[").and_then(|v| v.strip_suffix("]]")) {
        return inner.split_once('|').map_or(inner, |(_, label)| label).trim();
    }
    s
}

fn read(path: &Path) -> io::Result<Option<String>> {
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
        Ok(file) => file,
    };
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut raw = String::new();
    file.take((NOTE_LIMIT + 1) as u64).read_to_string(&mut raw)?;
    if raw.len() > NOTE_LIMIT {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(Some(raw))
}

// Distinct terms may collapse to the same legacy filename. Never rewrite a
// different note, an unrelated document or an incomplete MyDic entry.
fn check_note(raw: &str, term: &str) -> io::Result<()> {
    let title = raw.strip_prefix("# ").and_then(|text| text.strip_prefix(term.trim()));
    if !title.is_some_and(|tail| tail.starts_with('\n') || tail.starts_with("\r\n")) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let has_summary = raw.lines()
        .skip_while(|line| line.trim() != "## Summary")
        .skip(1)
        .take_while(|line| !line.trim().starts_with("## "))
        .any(|line| !line.trim().is_empty());
    if !has_summary {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

fn replace(path: &Path, content: &str) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if content.len() > NOTE_LIMIT {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let temp = path.with_file_name(format!(
        ".mydic-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = File::options().write(true).create_new(true).mode(0o600).open(&temp)?;
    let result = file.write_all(content.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn lookup(dir: &Path, term: &str) -> io::Result<Reply> {
    let Some(raw) = read(&path(dir, term))? else {
        return Ok(Reply::Missing);
    };
    check_note(&raw, term)?;
    let mut highlights = Vec::new();
    let mut summary_lines = Vec::new();
    let mut section = "";
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(header) = trimmed.strip_prefix("## ") {
            section = header.trim();
            continue;
        }
        match section {
            "Summary" => summary_lines.push(line),
            "Highlights" | "Links & Highlights" => {
                if let Some(rest) = trimmed.strip_prefix("- ") {
                    let label = highlight_label(rest);
                    if !label.is_empty() && !highlights.contains(&label) {
                        if highlights.len() == MAX_HIGHLIGHTS {
                            return Err(io::ErrorKind::InvalidData.into());
                        }
                        highlights.push(label);
                    }
                }
            }
            _ => {}
        }
    }
    let mut summary = summary_lines.join("\n").trim().to_owned();
    let mut linked = HashSet::new();
    for &label in &highlights {
        summary = summary.replace(&format!("=={}==", wikilink(label)), label);
        summary = summary.replace(&format!("=={label}=="), label);
        if path(dir, label).symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            linked.insert(label.to_owned());
        }
    }
    Ok(Reply::Found {
        summary,
        highlights: highlights.into_iter().map(str::to_owned).collect(),
        linked,
    })
}

fn with_backlink(raw: &str, source_stem: &str, bullet: &str) -> Option<String> {
    let mut updated = String::with_capacity(raw.len());
    let mut in_backlinks = false;
    let mut section_end = None;
    let mut found = false;
    for line in raw.split_inclusive('\n') {
        if let Some(title) = line.trim().strip_prefix("## ") {
            if in_backlinks {
                section_end.get_or_insert(updated.len());
            }
            in_backlinks = title.trim() == "Backlinks";
        } else if in_backlinks
            && let Some(link) = line.trim().strip_prefix("- [[").and_then(|s| s.strip_suffix("]]"))
            && link.split_once('|').map_or(link, |(target, _)| target).trim() == source_stem
        {
            if found {
                continue;
            }
            found = true;
        }
        updated.push_str(line);
    }
    if !found {
        let offset = section_end.unwrap_or(updated.len());
        let mut addition = String::new();
        if !updated[..offset].ends_with('\n') {
            addition.push('\n');
        }
        if section_end.is_none() && !in_backlinks {
            addition.push_str("\n## Backlinks\n");
        }
        addition.push_str(bullet);
        addition.push('\n');
        updated.insert_str(offset, &addition);
    }
    (updated != raw).then_some(updated)
}

fn save(dir: &Path, note: Note, before_write: impl FnOnce() -> io::Result<()>) -> io::Result<Reply> {
    let term = note.term.trim();
    let mut body = note.summary.trim().to_owned();
    if term.is_empty() || body.is_empty() || note.highlights.len() > MAX_HIGHLIGHTS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if body.len() + term.len() + note.context.len() + note.tone.len()
        + note.highlights.iter().map(String::len).sum::<usize>() > NOTE_LIMIT
    {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut seen = HashSet::new();
    let highlights: Vec<_> = note.highlights.iter().map(|h| h.trim())
        .filter(|h| !h.is_empty() && seen.insert(*h))
        .collect();
    for &label in &highlights {
        let linked = format!("=={}==", wikilink(label));
        if !body.contains(&linked) && body.contains(label) {
            body = body.replacen(label, &linked, 1);
        }
    }
    let mut md = format!("# {term}\n\n");
    if !note.context.is_empty() {
        md.push_str(&format!("- Tags: {}\n", note.context));
    }
    md.push_str(&format!("- Mode: LLM Wiki ({})\n\n## Summary\n\n{body}\n", note.tone));
    if !highlights.is_empty() {
        md.push_str("\n## Links & Highlights\n");
        for label in &highlights {
            md.push_str(&format!("- =={}==\n", wikilink(label)));
        }
    }

    fs::create_dir_all(dir)?;
    let _lock = write_lock(&dir.join(".mydic.lock"))?;
    let source = path(dir, term);
    if let Some(previous) = read(&source)? {
        check_note(&previous, term)?;
        // Incoming links and user-defined sections survive a new summary.
        let mut keep = false;
        for line in previous.split_inclusive('\n') {
            if let Some(header) = line.trim().strip_prefix("## ") {
                keep = !matches!(header.trim(), "Summary" | "Highlights" | "Links & Highlights");
                if keep && !md.ends_with("\n\n") {
                    md.push('\n');
                }
            }
            if keep {
                md.push_str(line);
            }
        }
    }
    // Read and validate the linked notes before changing the source. Bound
    // the aggregate work even when a request names many large existing files.
    let mut budget = BACKLINK_BUDGET;
    let mut changes = Vec::new();
    let source_stem = stem(term);
    let bullet = format!("- {}", wikilink(term));
    for label in highlights {
        let target = path(dir, label);
        if target == source {
            continue;
        }
        let Some(raw) = read(&target)? else { continue };
        check_note(&raw, label)?;
        let updated = with_backlink(&raw, &source_stem, &bullet);
        let size = raw.len().max(updated.as_ref().map_or(0, String::len));
        if size > NOTE_LIMIT || size > budget {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        budget -= size;
        if let Some(updated) = updated {
            changes.push((target, updated));
        }
    }
    check_note(&md, term)?;
    // Guard the whole update once, before the first file is replaced.
    before_write()?;
    replace(&source, &md)?;
    for (target, content) in changes {
        replace(&target, &content)?;
    }
    lookup(dir, term)
}

pub(crate) fn handle(request: Request, before_write: impl FnOnce() -> io::Result<()>) -> io::Result<Reply> {
    let home = std::env::var_os("HOME").map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or(io::ErrorKind::NotFound)?;
    let dir = home.join("Documents").join("MyDic");
    match request {
        Request::Read(term) => lookup(&dir, &term),
        Request::Save(note) => save(&dir, note, before_write),
    }
}
