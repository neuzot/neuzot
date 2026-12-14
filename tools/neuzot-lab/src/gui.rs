//! Selectable parts of the existing desktop test. A part is a separate lab
//! stage with its own sandbox, checkpoint and evidence, never a full GUI pass.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub struct Suite {
    pub name: &'static str,
    description: &'static str,
    // All suites start the real compositor. Build only additional clients here.
    pub bins: &'static [&'static str],
    marker: &'static str,
    frames: &'static [&'static str],
}

const DRAWER: &[&str] = &["drawer", "keyhub"];
const DOCK: &[&str] = &["drawer", "keyhub", "keymap"];
const POPUP: &[&str] = &["drawer", "keyhub", "mouse-popup"];

const SUITES: &[Suite] = &[
    Suite {
        name: "gui-dashboard",
        description: "Sidebar, Git counts, model and quota in Korean and English (agent-desktop)",
        bins: DRAWER,
        marker: "PASS dashboard ko/en, missing Git, branch counts, model and quota",
        frames: &["dashboard-ko.png", "dashboard-en.png", "dashboard-git.png"],
    },
    Suite {
        name: "gui-search",
        description: "Live Apps, keyboard search, undo and draft selection (agent-desktop)",
        bins: DRAWER,
        marker: "PASS localized search resume, Escape before sidebar, clear, undo and AI draft selection",
        frames: &[
            "apps-live.png",
            "apps-filtered-en.png",
            "apps-filtered-ko.png",
        ],
    },
    Suite {
        name: "gui-memo",
        description: "Launch, write, filter and reopen portable memos (agent-desktop)",
        bins: &["drawer", "keyhub", "memo"],
        marker: "PASS drawer memo launcher, search, multiline autosave and reopen",
        frames: &["memo-list-ko.png", "memo-editor-en.png"],
    },
    Suite {
        name: "gui-files",
        description: "Local files, trash, quick actions and private Store browsing (agent-desktop)",
        bins: &["drawer", "keyhub", "store"],
        marker: "PASS Files local changes, trash, quick actions, Store recovery and drafts",
        frames: &[
            "files-local-ko.png",
            "files-narrow-en.png",
            "files-long-en.png",
            "files-edit-en.png",
            "files-conflict.png",
            "files-offline.png",
            "files-attached.png",
            "files-store.png",
            "files-trash.png",
        ],
    },
    Suite {
        name: "gui-ai",
        description: "AI provider, model, permission and Skills menus",
        bins: DRAWER,
        marker: "PASS AI Chat Codex model selection",
        frames: &["ai-model.png", "ai-write.png", "agy-models.png"],
    },
    Suite {
        name: "gui-sidebar",
        description: "Minimap, control center, KeyHub, language and tab drafts",
        bins: DRAWER,
        marker: "PASS Korean and English display language, tab switch and save",
        frames: &[
            "sidebar-placed.png",
            "sidebar-keyhub-en.png",
            "sidebar-keyhub-ko.png",
            "ai-draft.png",
        ],
    },
    Suite {
        name: "gui-sidebar-5k",
        description: "5K sidebar, notification badges, hover and right anchor",
        bins: &["drawer", "keyhub", "notify"],
        marker: "PASS 5120x2160 sidebar minimap and hover",
        frames: &[
            "sidebar-wide-map.png",
            "sidebar-wide-cleared.png",
            "sidebar-wide-right-apps.png",
            "sidebar-wide-right-files.png",
        ],
    },
    Suite {
        name: "gui-locus",
        description: "Locus, window search, focus and pointer routing",
        bins: DRAWER,
        marker: "PASS outside press, hover and drawer keyboard reacquisition",
        frames: &["picker-open.png", "window-picker.png"],
    },
    Suite {
        name: "gui-terminal",
        description: "PTY mouse reporting, double click, drag and selection",
        bins: DRAWER,
        marker: "PASS terminal double click, drag endpoints and no duplicate highlight",
        frames: &["terminal.png", "double-click.png", "drag.png"],
    },
    Suite {
        name: "gui-osd",
        description: "Mute feedback, pointer passthrough and live language changes",
        bins: DOCK,
        marker: "PASS live language reload in control center, shortcuts and Locus",
        frames: &[
            "mic-unknown-ko.png",
            "mic-unknown-en.png",
            "shortcuts-en.png",
        ],
    },
    Suite {
        name: "gui-dock",
        description: "1280px dock, window geometry, scrollbars and draft recovery",
        bins: DOCK,
        marker: "PASS dock-1280 compact, move, resize, overlap, tile, snap, draft, maximize",
        frames: &[
            "dock-1280-apps-drag.png",
            "dock-1280-draft-drag.png",
            "dock-1280-keys-drag.png",
        ],
    },
    Suite {
        name: "gui-dock-5k",
        description: "5K dock, resize, app launch, alerts and shortcuts",
        bins: DOCK,
        marker: "PASS dock-5120 compact, move, resize, overlap, tile, snap, draft, maximize",
        frames: &[
            "dock-5120-launched.png",
            "dock-5120-alerts.png",
            "dock-5120-keys-drag.png",
        ],
    },
    Suite {
        name: "gui-popup",
        description: "Translation popup startup, empty selection and capture failure",
        bins: POPUP,
        marker: "PASS popup without drawer or dial bypasses stale selection",
        frames: &["no-selection.png", "cursor-error.png"],
    },
    Suite {
        name: "gui-ocr",
        description: "Cursor translation, scroll and blank capture (cached OCR models)",
        bins: POPUP,
        marker: "PASS word and blank OCR with cached models via private Wayland capture",
        frames: &["cursor-word.png", "cursor-scroll.png", "cursor-blank.png"],
    },
    Suite {
        name: "gui-extractor",
        description: "AT-SPI, DOM, Wayland and XWayland selection and cursor (installed extractor pair)",
        bins: &["keyhub", "mouse-popup", "keymap"],
        marker: "PASS extractor shortcuts and AT-SPI",
        frames: &[
            "extract-word.png",
            "dom-cache-2.png",
            "primary-wayland-1.png",
            "primary-wayland-2.png",
            "primary-x11-1.png",
        ],
    },
    Suite {
        name: "gui-dialogs",
        description: "File picker and authentication prompt localization and cancellation",
        bins: &["portal", "polkit"],
        marker: "PASS localized file picker and authentication prompt cancellation",
        frames: &[
            "portal-ko.png",
            "portal-en.png",
            "polkit-ko.png",
            "polkit-en.png",
        ],
    },
    Suite {
        name: "gui-mouse",
        description: "Mouse settings and dial preview in Korean and English",
        bins: &["mouse", "mouse-settings"],
        marker: "PASS mouse settings and dial preview",
        frames: &["mouse.png", "mouse-en.png", "dial.png", "dial-en.png"],
    },
    Suite {
        name: "gui-compositor",
        description: "Key bindings, wallpaper, capture, layouts, Wayland and XWayland",
        bins: &["keymap"],
        marker: "PASS XWayland",
        frames: &["pointer.png"],
    },
];

pub fn list() {
    println!("tools/lab run <stage> [more stages...] --goal <goal>");
    println!("gui                 Full desktop verification");
    println!("Partial checks (each runs in a fresh sandbox):");
    println!("quick               Wayland and X11 clients, focus and capture");
    println!("drawer-stress       IPC latency, resource lifetime and idle lock");
    for suite in SUITES {
        println!("{:19} {}", suite.name, suite.description);
    }
}

pub fn find(stage: &str) -> Option<&'static Suite> {
    SUITES.iter().find(|s| s.name == stage)
}

pub fn graphical(stage: &str) -> bool {
    matches!(stage, "gui" | "quick" | "drawer-stress") || find(stage).is_some()
}

impl Suite {
    fn check(&self, dir: &Path, log: &str, full: bool) -> Result<()> {
        let skip = format!("SKIP {} requires ", self.name);
        let passed = log.lines().any(|line| line == self.marker);
        if log.lines().any(|line| line.starts_with(&skip)) {
            ensure!(
                full && !passed
                    && matches!(
                        self.name,
                        "gui-dashboard" | "gui-search" | "gui-memo" | "gui-files" | "gui-ocr" | "gui-extractor"
                    ),
                "unexpected skip for {}",
                self.name
            );
            return Ok(());
        }
        ensure!(passed, "missing marker: {}", self.marker);
        let (width, height) = if self.name.ends_with("-5k") {
            (5120u32, 2160u32)
        } else {
            (1280, 800)
        };
        for name in self.frames {
            let mut file = File::open(dir.join(name)).with_context(|| format!("missing {name}"))?;
            let mut header = [0; 24];
            file.read_exact(&mut header)?;
            ensure!(
                header[..16] == *b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
                    && header[16..20] == width.to_be_bytes()
                    && header[20..24] == height.to_be_bytes(),
                "invalid {name}, expected {width}x{height} PNG"
            );
            let mut end = [0; 12];
            file.seek(SeekFrom::End(-12))?;
            file.read_exact(&mut end)?;
            ensure!(end == *b"\0\0\0\0IEND\xaeB`\x82", "truncated {name}");
        }
        Ok(())
    }
}

pub fn check(stage: &str, dir: &Path) -> Result<()> {
    let bytes = fs::read(dir.join("run.log"))?;
    let log = String::from_utf8_lossy(&bytes);
    let scope = format!("GUI scope: {stage}");
    ensure!(
        log.lines()
            .filter(|line| line.starts_with("GUI scope: "))
            .eq([scope.as_str()]),
        "expected {scope}"
    );
    if let Some(suite) = find(stage) {
        return suite.check(dir, &log, false);
    }
    ensure!(stage == "gui", "unknown GUI stage: {stage}");
    ensure!(
        log.lines()
            .any(|line| line == "PASS drawer, Locus and embedded control lifecycle"),
        "missing full desktop lifecycle"
    );
    for suite in SUITES {
        suite.check(dir, &log, true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence;

    fn frames(dir: &Path, suite: &Suite) -> Result<()> {
        let (width, height) = if suite.name.ends_with("-5k") {
            (5120u32, 2160u32)
        } else {
            (1280, 800)
        };
        let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        data.extend(width.to_be_bytes());
        data.extend(height.to_be_bytes());
        data.extend(b"\0\0\0\0IEND\xaeB`\x82");
        for frame in suite.frames {
            fs::write(dir.join(frame), &data)?;
        }
        Ok(())
    }

    #[test]
    fn every_selection_needs_its_own_marker_frames_and_exit_code() -> Result<()> {
        for suite in SUITES {
            let tmp = tempfile::tempdir()?;
            let dir = tmp.path().join("neuzot-gui-case");
            fs::create_dir(&dir)?;
            let log = format!("GUI scope: {}\n{}\n", suite.name, suite.marker);
            fs::write(dir.join("run.log"), &log)?;
            fs::write(dir.join("exit-code"), "0")?;
            assert!(!evidence(suite.name, tmp.path(), &log));
            frames(&dir, suite)?;
            assert!(evidence(suite.name, tmp.path(), &log), "{}", suite.name);
            assert!(!evidence("gui", tmp.path(), &log));
            fs::write(dir.join("exit-code"), "1")?;
            assert!(!evidence(suite.name, tmp.path(), &log));
            fs::write(
                dir.join("run.log"),
                format!(
                    "GUI scope: {}\nSKIP {} requires a tool",
                    suite.name, suite.name
                ),
            )?;
            assert!(check(suite.name, &dir).is_err());
        }
        Ok(())
    }

    #[test]
    fn screenshots_cannot_replace_an_unambiguous_run_log() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let suite = find("gui-terminal").unwrap();
        frames(dir, suite)?;
        let marker = suite.marker;
        for log in [
            format!("GUI scope: gui\n{marker}"),
            format!("GUI scope: gui-terminal\nGUI scope: gui-sidebar\n{marker}"),
            "GUI scope: gui-terminal\nPASS quick Wayland".to_owned(),
            format!("GUI scope: gui-terminal\n{marker} (incomplete)"),
        ] {
            fs::write(dir.join("run.log"), log)?;
            assert!(check(suite.name, dir).is_err());
        }
        Ok(())
    }

    #[test]
    fn full_suite_only_accepts_explicit_optional_skips() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let mut log =
            "GUI scope: gui\nPASS drawer, Locus and embedded control lifecycle\n".to_owned();
        for suite in SUITES {
            if suite.name != "gui-dashboard" {
                frames(dir, suite)?;
                log.push_str(suite.marker);
                log.push('\n');
            }
        }
        let file = dir.join("run.log");
        fs::write(&file, &log)?;
        assert!(check("gui", dir).is_err());
        log.push_str("SKIP gui-dashboard requires agent-desktop\n");
        fs::write(&file, &log)?;
        check("gui", dir)?;
        fs::write(
            &file,
            log.replace(
                find("gui-terminal").unwrap().marker,
                "SKIP gui-terminal requires grim",
            ),
        )?;
        assert!(check("gui", dir).is_err());
        fs::write(&file, log)?;
        fs::copy(dir.join("terminal.png"), dir.join("sidebar-wide-map.png"))?;
        assert!(check("gui", dir).is_err());
        frames(dir, find("gui-sidebar-5k").unwrap())?;
        fs::write(dir.join("terminal.png"), b"\x89PNG\r\n\x1a\n")?;
        assert!(check("gui", dir).is_err());
        Ok(())
    }
}
