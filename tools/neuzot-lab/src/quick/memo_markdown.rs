pub(crate) mod formats;
mod media;
use super::{Process, frame, native_ime, output, resize_host, wait};
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub(super) const PASS: &str = "PASS memo Markdown";
const DRAWER: &str = "/target/debug/neuzot-drawer";
const NOTE: &str = "# **한글** 메모\n서식 **굵게** 옆에 *기울임* 그리고 ~~취소선~~과 `코드`\n\n- [ ] 확인하기\n- [x] 끝난 일\n\n[참고 문서](https://example.invalid/memo)\n> 인용한 문장\n\n| 기능 | 상태 |\n| --- | --- |\n| 한글 | 좋음 |\n\n```rust\nfn main() { let n = 42; }\n```\n";

fn marker(name: &str, hash: &str) -> String {
    format!("{PASS} {name} pixels={hash}")
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    [
        [("edit", "edit.png"), ("preview", "preview.png")],
        [("preedit", "preedit.png"), ("hangul", "hangul.png")],
        [
            ("reopened", "reopened.png"),
            ("restored-preview", "restored-preview.png"),
        ],
        [
            ("shared-dark", "shared-dark.png"),
            ("shared-light", "shared-light.png"),
        ],
    ]
    .into_iter()
    .all(|pair| frame::verify_pair(dir, log, PASS, pair, marker))
}

fn click(x: u32, y: u32) -> Result<()> {
    output(Command::new("xdotool").args([
        "mousemove",
        &x.to_string(),
        &y.to_string(),
        "sleep",
        "0.12",
        "click",
        "1",
    ]))?;
    thread::sleep(Duration::from_millis(130));
    Ok(())
}

fn expect(path: &Path, expected: &str, label: &str) -> Result<()> {
    wait(label, || {
        Ok((fs::read_to_string(path).ok().as_deref() == Some(expected)).then_some(()))
    })
    .with_context(|| {
        format!(
            "{label}, expected {expected:?}, got {:?}",
            fs::read_to_string(path)
        )
    })?;
    println!("PASS memo bytes {label} length={}", expected.len());
    Ok(())
}

fn keys(names: &[&str]) -> Result<()> {
    output(
        Command::new("xdotool")
            .args(["key", "--delay", "85"])
            .args(names),
    )?;
    Ok(())
}

struct Session<'a> {
    socket: &'a str,
    pass: &'static str,
    dir: PathBuf,
    ipc: PathBuf,
    library: PathBuf,
}

impl Session<'_> {
    fn launch(&self) -> Result<Process> {
        let bin = self.ipc.parent().unwrap().join("memo-bin");
        fs::create_dir_all(&bin)?;
        let shim = bin.join("xdg-open");
        fs::write(
            &shim,
            "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$MEMO_LINK_LOG\"\n",
        )?;
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o700))?;
        let mut drawer = Process(
            Command::new(DRAWER)
                .env_remove("DISPLAY")
                .env("PATH", format!("{}:{}", bin.display(), env::var("PATH")?))
                .env("MEMO_LINK_LOG", self.dir.join("links.txt"))
                .env("NEUZOT_TEST_CHILD", "1")
                .env("WAYLAND_DISPLAY", self.socket)
                .env("WGPU_BACKEND", "vulkan")
                .env("NEUZOT_DRAWER_SOCK", &self.ipc)
                .env("NEUZOT_MEMO_DIR", &self.library)
                .env("WAYLAND_DEBUG", "client")
                .stderr(
                    fs::File::options()
                        .create(true)
                        .append(true)
                        .open(self.dir.join("drawer.wayland.log"))?,
                )
                .spawn()?,
        );
        wait("drawer IPC", || {
            ensure!(drawer.0.try_wait()?.is_none(), "drawer exited");
            Ok((self.ipc.exists()
                && output(
                    Command::new("timeout")
                        .args(["3", DRAWER, "ipc", "drawer", "state"])
                        .env("NEUZOT_DRAWER_SOCK", &self.ipc),
                )
                .ok()
                .as_deref()
                    == Some("open"))
            .then_some(()))
        })?;
        output(
            Command::new("timeout")
                .args(["4", "/target/debug/neuzot-memo"])
                .env("NEUZOT_DRAWER_SOCK", &self.ipc),
        )?;
        thread::sleep(Duration::from_millis(750));
        Ok(drawer)
    }

    fn clipboard(&self, ty: &str, bytes: &[u8]) -> Result<Process> {
        let mut owner = Process(
            Command::new("wl-copy")
                .args(["--foreground", "--type", ty])
                .env("WAYLAND_DISPLAY", self.socket)
                .stdin(Stdio::piped())
                .spawn()?,
        );
        owner
            .0
            .stdin
            .take()
            .context("clipboard owner")?
            .write_all(bytes)?;
        wait("private clipboard publication", || {
            let contents = Command::new("timeout")
                .args(["2", "wl-paste", "--no-newline", "--type", ty])
                .env("WAYLAND_DISPLAY", self.socket)
                .output()?;
            Ok((contents.status.success() && contents.stdout == bytes).then_some(()))
        })?;
        Ok(owner)
    }

    fn paste(&self, text: &str) -> Result<()> {
        let _owner = self.clipboard("text/plain", text.as_bytes())?;
        keys(&["ctrl+v"])?;
        thread::sleep(Duration::from_millis(280));
        Ok(())
    }

    fn replace(&self, note: &Path, text: &str) -> Result<()> {
        keys(&["ctrl+a"])?;
        self.paste(text)?;
        keys(&["ctrl+s"])?;
        expect(note, text, "Ctrl+V text")
    }

    // Ignore the clock, pointer and mode button when comparing two views.
    fn document_pixels(&self, name: &str) -> Result<Vec<[u8; 3]>> {
        let bytes = frame::pixels(&self.dir.join(format!("{name}.png")))?;
        let stride = bytes.len() / (frame::WIDTH * frame::HEIGHT) as usize;
        Ok(bytes
            .chunks_exact(stride * frame::WIDTH as usize)
            .skip(174)
            .take(561)
            .flat_map(|row| row.chunks_exact(stride).skip(237).take(385))
            .map(|p| [p[0], p[1], p[2]])
            .collect())
    }

    fn source_edits(&self, note: &Path) -> Result<()> {
        self.replace(note, "**가** 옆에 *나*\r\n다음 줄")?;
        keys(&[
            "ctrl+Home",
            "Right",
            "Right",
            "shift+Right",
            "ctrl+e",
            "ctrl+e",
            "ctrl+shift+e",
            "q",
            "ctrl+s",
        ])?;
        expect(note, "**q** 옆에 *나*\r\n다음 줄", "selection across modes")?;
        keys(&["ctrl+Home", "Delete", "ctrl+s"])?;
        expect(note, "*q** 옆에 *나*\r\n다음 줄", "literal marker edit")?;
        keys(&["ctrl+z", "End", "p", "Return", "ctrl+s"])?;
        expect(
            note,
            "**q** 옆에 *나*p\r\n\r\n다음 줄",
            "CRLF line end and Return",
        )?;
        keys(&["BackSpace", "Right", "Left", "Delete", "ctrl+s"])?;
        expect(note, "**q** 옆에 *나*p다음 줄", "CRLF delete and arrows")?;
        keys(&["ctrl+shift+e"])?;
        Ok(())
    }

    fn other_tab(&self, note: &Path) -> Result<()> {
        let original = fs::read(note)?;
        click(265, 81)?;
        keys(&["a", "b", "ctrl+a", "ctrl+shift+x"])?;
        wait("AI Ctrl+Shift+X still cuts", || {
            let result = Command::new("timeout")
                .args(["2", "wl-paste", "--no-newline", "--type", "text"])
                .env("WAYLAND_DISPLAY", self.socket)
                .output()?;
            Ok((result.status.success() && result.stdout == b"ab").then_some(()))
        })?;
        click(611, 81)?;
        self.capture("memo-tab")?;
        ensure!(fs::read(note)? == original, "other tab changed a memo");
        println!("PASS memo and AI shortcut isolation");
        Ok(())
    }

    fn selection(&self, note: &Path) -> Result<()> {
        self.replace(note, "한글\n여러 줄")?;
        for (i, formatted) in [
            "**한글**",
            "*한글*",
            "~~한글~~",
            "`한글`",
            "[한글]()",
            "# 한글",
        ]
        .iter()
        .enumerate()
        {
            keys(&["ctrl+Home", "shift+End"])?;
            if i == 0 {
                self.capture("toolbar")?;
            }
            click(258 + i as u32 * 32, 244)?;
            keys(&["ctrl+s"])?;
            expect(note, &format!("{formatted}\n여러 줄"), formatted)?;
            keys(&["ctrl+z"])?;
        }
        keys(&["ctrl+Home", "shift+End", "ctrl+k", "u", "ctrl+s"])?;
        expect(note, "[한글](u)\n여러 줄", "Ctrl+K link caret")?;
        keys(&["ctrl+z", "ctrl+z", "ctrl+a", "ctrl+i"])?;
        expect(note, "*한글\n여러 줄*", "multiline italic")?;
        keys(&["ctrl+z", "ctrl+Home", "shift+End", "ctrl+shift+x"])?;
        expect(note, "- [ ] 한글\n여러 줄", "task before cut")?;
        Ok(())
    }

    fn wrap_and_scroll(&self, note: &Path) -> Result<()> {
        let wrapped = format!("{}\n다음 줄", "가".repeat(31));
        self.replace(note, &wrapped)?;
        keys(&["ctrl+Home"])?;
        output(Command::new("xdotool").args([
            "mousemove",
            "593",
            "224",
            "sleep",
            "0.12",
            "mousedown",
            "1",
            "sleep",
            "0.12",
            "mousemove",
            "420",
            "202",
            "sleep",
            "0.12",
            "mousemove",
            "238",
            "182",
            "sleep",
            "0.12",
            "mouseup",
            "1",
        ]))?;
        self.capture("wrapped")?;
        keys(&["ctrl+b", "ctrl+s"])?;
        expect(
            note,
            &format!("**{wrapped}**"),
            "reversed Korean wrapped selection",
        )?;
        fs::copy(note, self.dir.join("wrapped.md"))?;
        keys(&["ctrl+z", "ctrl+s"])?;
        expect(note, &wrapped, "single undo")?;
        let lines = (0..80)
            .map(|n| format!("문장 {n:02} **한글** 목록\n"))
            .collect::<String>();
        self.replace(note, &lines)?;
        keys(&["ctrl+Home", "Right"])?;
        self.capture("scroll-start")?;
        output(Command::new("xdotool").args([
            "mousemove",
            "500",
            "391",
            "click",
            "--repeat",
            "5",
            "5",
        ]))?;
        self.capture("scroll-edit")?;
        let scrolled = self.document_pixels("scroll-edit")?;
        ensure!(
            scrolled
                .iter()
                .zip(self.document_pixels("scroll-start")?)
                .filter(|(a, b)| **a != *b)
                .count()
                > 800,
            "wheel failed to scroll"
        );
        for frame in ["scroll-preview", "scroll-return"] {
            keys(&["ctrl+e"])?;
            self.capture(frame)?;
            ensure!(
                scrolled == self.document_pixels(frame)?,
                "{frame} lost scroll position"
            );
        }
        expect(note, &lines, "mode round trip")?;
        keys(&["q", "ctrl+s"])?;
        expect(
            note,
            &lines.replacen("문장", "문q장", 1),
            "caret after both mode switches",
        )?;
        Ok(())
    }

    fn hangul(&self, note: &Path, original: &str, committed: &str) -> Result<()> {
        self.replace(note, original)?;
        keys(&["ctrl+Home", "Right", "Right", "Right"])?;
        let config = tempfile::tempdir()?;
        fs::create_dir_all(config.path().join("fcitx5"))?;
        fs::write(config.path().join("fcitx5/profile"), native_ime::PROFILE)?;
        let bus = env::var("DBUS_SESSION_BUS_ADDRESS")?;
        let remote = |args: &[&str]| native_ime::remote(self.socket, &bus, args);
        let mut fcitx = Process(
            Command::new("fcitx5")
                .env_remove("DISPLAY")
                .env("WAYLAND_DISPLAY", self.socket)
                .env("XDG_CONFIG_HOME", config.path())
                .args(["--disable", "xcb,dbusfrontend,ibusfrontend"])
                .env("WAYLAND_DEBUG", "client")
                .stderr(fs::File::create(self.dir.join("fcitx.wayland.log"))?)
                .spawn()?,
        );
        wait("private Hangul service", || {
            ensure!(fcitx.0.try_wait()?.is_none(), "Fcitx exited");
            Ok(remote(&["--check"]).ok().map(|_| ()))
        })?;
        click(259, 184)?;
        keys(&["ctrl+Home", "Right", "Right", "Right"])?;
        remote(&["-s", "hangul"])?;
        remote(&["-o"])?;
        wait("Hangul active", || {
            Ok((remote(&["-n"]).ok().as_deref() == Some("hangul")
                && remote(&[]).ok().as_deref() == Some("2"))
            .then_some(()))
        })?;
        keys(&["g", "k", "s"])?;
        let trace = self.dir.join("drawer.wayland.log");
        wait("actual Hangul preedit", || {
            Ok(fs::read_to_string(&trace)?
                .contains(".preedit_string(\"한\"")
                .then_some(()))
        })?;
        self.capture("preedit")?;
        expect(note, original, "uncommitted Hangul")?;
        keys(&["r", "m", "f", "space"])?;
        expect(note, committed, "Hangul commit and cursor")?;
        self.capture("hangul")?;
        let events = fs::read_to_string(&trace)?;
        ensure!(
            events.contains(".commit_string(\"한\"") && events.contains(".commit_string(\"글\""),
            "missing text-input-v3 commit"
        );
        remote(&["-c"])?;
        println!("PASS memo real Hangul preedit and commit");
        Ok(())
    }

    fn preview_mode(&self) -> Result<()> {
        wait("entered preview", || {
            let value = fs::read(preferences()?)
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
            Ok(value.is_some_and(|v| v["mode"] == "preview").then_some(()))
        })
    }

    fn settings(&self, note: &Path, mut drawer: Process) -> Result<()> {
        let path = preferences()?;
        self.replace(note, "# **복원**\n선택 *확인*")?;
        click(624, 136)?;
        self.capture("menu")?;
        click(528, 183)?;
        click(624, 136)?;
        click(528, 226)?;
        keys(&["ctrl+a"])?;
        self.capture("toolbar-off")?;
        click(557, 136)?;
        let expected =
            serde_json::json!({"mode":"preview","always_show_markers":true,"toolbar":false});
        wait("saved preferences", || {
            Ok((fs::read(&path)
                .ok()
                .and_then(|s| serde_json::from_slice::<serde_json::Value>(&s).ok())
                == Some(expected.clone()))
            .then_some(()))
        })?;
        fs::copy(&path, self.dir.join("preferences.json"))?;
        keys(&["ctrl+n", "a", "ctrl+s", "ctrl+f"])?;
        ensure!(
            fs::read_dir(&self.library)?
                .flatten()
                .filter(|f| f.path().extension().is_some_and(|ext| ext == "md"))
                .count()
                == 2,
            "new note did not share preview"
        );
        output(
            Command::new("timeout")
                .args(["5", DRAWER, "ipc", "quit"])
                .env("NEUZOT_DRAWER_SOCK", &self.ipc),
        )?;
        wait("isolated drawer quit", || Ok(drawer.0.try_wait()?))?;
        let _restarted = self.launch()?;
        keys(&["Return", "q", "ctrl+s"])?;
        self.capture("restored-preview")?;
        expect(
            note,
            "# **복원**\n선택 *확인*",
            "preview restored on restart",
        )?;
        keys(&["ctrl+e", "ctrl+a"])?;
        self.capture("restored-edit")?;
        keys(&[
            "ctrl+Home",
            "Down",
            "Home",
            "shift+Right",
            "shift+Right",
            "ctrl+b",
            "ctrl+s",
        ])?;
        expect(note, "# **복원**\n**선택** *확인*", "restored editing")?;
        keys(&["ctrl+z", "ctrl+s"])?;
        expect(note, "# **복원**\n선택 *확인*", "undo after restart")?;
        println!("PASS memo menu, shared preferences and isolated restart");
        Ok(())
    }

    fn capture(&self, name: &str) -> Result<()> {
        thread::sleep(Duration::from_millis(310));
        let path = self.dir.join(format!("{name}.png"));
        output(
            Command::new("timeout")
                .args(["5", "grim", "-s", "1"])
                .env("WAYLAND_DISPLAY", self.socket)
                .arg(&path),
        )?;
        println!("{} {name} pixels={}", self.pass, frame::frame_hash(&path)?);
        Ok(())
    }
}

fn preferences() -> Result<PathBuf> {
    Ok(env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or(PathBuf::from(env::var("HOME")?).join(".config"))
        .join("rice-shell/memo.json"))
}

fn session<'a>(socket: &'a str, pass: &'static str) -> Result<Session<'a>> {
    resize_host(1280, 800)?;
    let dir = PathBuf::from(env::var("NEUZOT_SMOKE_DIR")?);
    let state = Path::new(&env::var("HOME")?).join(".local/state/rice-shell");
    fs::create_dir_all(&state)?;
    fs::write(
        state.join("drawer.state"),
        "22.00 660 0 basic_dark none left\n",
    )?;
    let s = Session {
        socket,
        pass,
        ipc: Path::new(&env::var("XDG_RUNTIME_DIR")?).join("memo.sock"),
        library: dir.join("memos"),
        dir,
    };
    fs::create_dir(&s.library)?;
    Ok(s)
}

pub(super) fn run(socket: &str) -> Result<()> {
    let s = session(socket, PASS)?;
    let note = s.library.join("한글.md");
    fs::write(&note, NOTE)?;
    let drawer = s.launch()?;
    s.capture("list")?;
    keys(&["Return", "ctrl+Home"])?;
    s.capture("edit")?;
    click(279, 215)?;
    s.capture("inline")?;
    keys(&["ctrl+shift+e"])?;
    s.capture("all")?;
    keys(&["ctrl+shift+e", "ctrl+e"])?;
    s.capture("preview")?;
    let _text = s.clipboard("text/plain", b"must not be pasted")?;
    keys(&[
        "q",
        "ctrl+a",
        "ctrl+x",
        "ctrl+v",
        "ctrl+b",
        "ctrl+shift+x",
        "BackSpace",
        "Return",
        "ctrl+z",
        "ctrl+s",
    ])?;
    thread::sleep(Duration::from_millis(650));
    expect(
        &note,
        NOTE,
        "unchanged after mode switches and preview edits",
    )?;
    fs::copy(&note, s.dir.join("unchanged.md"))?;
    click(263, 316)?;
    expect(
        &s.dir.join("links.txt"),
        "https://example.invalid/memo\n",
        "link destination",
    )?;
    click(249, 255)?;
    let done = NOTE.replacen("[ ]", "[x]", 1);
    expect(&note, &done, "preview checkbox only, autosave")?;
    fs::copy(&note, s.dir.join("checked.md"))?;
    s.capture("checked")?;
    click(487, 136)?;
    click(249, 255)?;
    expect(&note, NOTE, "editing checkbox")?;
    output(Command::new("xdotool").args(["keydown", "ctrl"]))?;
    click(263, 316)?;
    output(Command::new("xdotool").args(["keyup", "ctrl"]))?;
    expect(
        &s.dir.join("links.txt"),
        "https://example.invalid/memo\nhttps://example.invalid/memo\n",
        "Ctrl+click link in editing",
    )?;
    keys(&["ctrl+f"])?;
    s.paste("**한글**")?;
    s.capture("search")?;
    keys(&["Return", "ctrl+Home"])?;
    s.other_tab(&note)?;
    s.source_edits(&note)?;
    s.selection(&note)?;
    keys(&["End", "Return", "a", "Tab"])?;
    expect(
        &note,
        "- [ ] 한글\n  - [ ] a\n여러 줄",
        "continue and indent",
    )?;
    keys(&["shift+Tab", "shift+Home", "ctrl+x"])?;
    expect(&note, "- [ ] 한글\n\n여러 줄", "cut")?;
    keys(&["ctrl+v"])?;
    expect(
        &note,
        "- [ ] 한글\n- [ ] a\n여러 줄",
        "outdent and paste cut",
    )?;
    s.wrap_and_scroll(&note)?;
    s.hangul(&note, "**가나** 옆에 *다음*", "**가한글 나** 옆에 *다음*")?;
    media::run(&s, &note)?;
    s.settings(&note, drawer)?;
    Ok(())
}
