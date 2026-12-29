//! Native state and visual hints for the provider's file controls.
use super::files::{Action, FilesState, Notice};
pub use crate::files::controls::{Button, Controls, Editor, Form};
use neuzot_config::language::UiLanguage;
use neuzot_file_system::{Entry, Kind};

impl<L: Default> FilesState<L> {
    pub fn active_control(&self, action: Action) -> bool {
        match action {
            Action::ToggleHidden => self.show_hidden,
            Action::TogglePreview => self.preview.enabled,
            Action::TogglePlayback => self.preview.playing,
            _ => false,
        }
    }

    pub fn glyph(&self, action: Action) -> &'static str {
        use Action::*;
        match action {
            Home => "home", Up => "arrow-up",
            NewFile => "file-plus", NewFolder => "folder-plus",
            ToggleHidden => "eye-off", Refresh => "refresh-cw", TogglePreview => "eye",
            CopyPath if self.notice == Some(Notice::Copied) => "check",
            CopyPath => "copy", Terminal => "terminal", Rename => "pencil", Trash => "trash",
            _ => "circle",
        }
    }

    pub fn selection_hint(&self, lang: UiLanguage) -> String {
        let Some(row) = self.target() else { return String::new() };
        if row.is_link() {
            format!("{} · {}", lang.pick("링크", "Link"), row.name())
        } else {
            row.size().map_or_else(|| row.name().into_owned(),
                |size| format!("{} · {}", size_label(size), row.name()))
        }
    }
}

pub fn entry_icon(entry: &Entry) -> &'static str {
    if entry.is_link() {
        "link"
    } else if entry.kind() == Kind::Folder {
        "folder"
    } else {
        "file"
    }
}

pub fn size_label(bytes: u64) -> String {
    let mut value = bytes as f64;
    for suffix in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1000. || suffix == "TB" {
            return if suffix == "B" || value >= 10. {
                format!("{value:.0} {suffix}")
            } else {
                format!("{value:.1} {suffix}")
            };
        }
        value /= 1000.;
    }
    unreachable!()
}

