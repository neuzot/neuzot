use super::super::files::Action;
use neuzot_file_system::{Directory, Entry, Kind};
use std::path::Path;

pub struct Column {
    pub id: u64,
    pub directory: Directory,
    pub rows: Vec<Entry>,
    pub truncated: bool,
    pub selected: Option<usize>,
    pub scroll: usize,
    pub visible: usize,
    pub bounds: [f32; 4],
}

impl Column {
    pub fn max_scroll(&self) -> usize {
        self.rows.len().saturating_sub(self.visible)
    }

    pub fn shows(&self, index: usize) -> bool {
        self.bounds[2] > 0.
            && (self.scroll..self.scroll + self.visible).contains(&index)
            && index < self.rows.len()
    }

    pub fn reveal(&mut self, index: usize) {
        if self.visible == 0 {
            return;
        }
        let end = (index + 1).saturating_sub(self.visible);
        self.scroll = self.scroll.min(index).max(end).min(self.max_scroll());
    }

    pub fn layout(&mut self, bounds: [f32; 4], visible: usize) {
        self.bounds = bounds;
        if self.visible != visible {
            self.visible = visible;
            if let Some(index) = self.selected {
                self.reveal(index);
            }
        }
        self.scroll = self.scroll.min(self.max_scroll());
    }
}

#[derive(Default)]
pub struct Columns(Vec<Column>);

impl Columns {
    pub fn panes(&self) -> &[Column] {
        &self.0
    }

    pub fn panes_mut(&mut self) -> &mut [Column] {
        &mut self.0
    }

    pub fn get(&self, id: u64) -> Option<&Column> {
        self.0.iter().find(|col| col.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Column> {
        self.0.iter_mut().find(|col| col.id == id)
    }

    pub fn active(&self) -> Option<(&Column, usize)> {
        self.0
            .iter()
            .rev()
            .find_map(|col| Some((col, col.selected?)))
    }

    pub fn action(&self) -> Option<Action> {
        let (col, index) = self.active()?;
        Some(Action::SelectPreview(col.id, index))
    }

    pub fn next_folder(&self) -> Option<&Path> {
        let last = self.0.last()?;
        let item = last.rows.get(last.selected?)?;
        (item.kind() == Kind::Folder).then(|| item.path())
    }

    pub fn push(&mut self, id: u64, directory: Directory, rows: Vec<Entry>, truncated: bool) {
        self.0.push(Column {
            id,
            directory,
            rows,
            truncated,
            selected: None,
            scroll: 0,
            visible: 0,
            bounds: [0.; 4],
        });
    }

    pub fn parent(&mut self) {
        self.0.truncate(1);
        if let Some(first) = self.0.first_mut() {
            first.selected = None;
        }
    }

    pub fn select(&mut self, id: u64, index: usize) {
        let Some(depth) = self.0.iter().position(|col| col.id == id) else {
            return;
        };
        let col = &mut self.0[depth];
        if index >= col.rows.len() {
            return;
        }
        let same = col.selected == Some(index);
        col.selected = Some(index);
        col.reveal(index);
        if same && self.0.len() > depth + 1 {
            self.0[depth + 1].selected = None;
            self.0.truncate(depth + 2);
        } else {
            self.0.truncate(depth + 1);
        }
    }

    pub fn return_to(&mut self, id: u64) {
        let Some(depth) = self.0.iter().position(|col| col.id == id) else {
            return;
        };
        self.0.truncate(depth + 1);
        self.0[depth].selected = None;
        if let Some(parent) = depth.checked_sub(1).map(|i| &mut self.0[i])
            && let Some(index) = parent.selected
        {
            parent.reveal(index);
        }
    }

    pub fn key(&mut self, key: u32) -> bool {
        match key {
            105 => {
                let Some((col, _)) = self.active() else {
                    return false;
                };
                self.return_to(col.id);
                true
            }
            106 => {
                let Some(col) = self.0.last() else {
                    return false;
                };
                if col.selected.is_none() && col.shows(col.scroll) {
                    self.select(col.id, col.scroll);
                }
                true
            }
            103 | 108 | 104 | 109 => {
                let Some((col, index)) = self.active() else {
                    return false;
                };
                let step = if matches!(key, 104 | 109) {
                    col.visible.max(1)
                } else {
                    1
                };
                let next = if matches!(key, 103 | 104) {
                    index.saturating_sub(step)
                } else {
                    (index + step).min(col.rows.len() - 1)
                };
                if index != next {
                    self.select(col.id, next);
                } else if let Some(col) = self.get_mut(col.id) {
                    col.reveal(index);
                }
                true
            }
            _ => false,
        }
    }
}
