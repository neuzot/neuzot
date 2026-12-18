//! Real keyboard, pointer, clipboard and file checks for standalone documents
//! and fenced sections in the same private session as the Markdown harness.
use super::{DRAWER, Session, click, expect, frame, keys, output, session, wait};
use anyhow::{Result, ensure};
use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    thread,
    time::Duration,
};

pub(crate) const PASS: &str = "PASS memo formats";
const JSON: &str = r#"{"project":"한글 메모","build":{"target":"linux","stable":true},"tags":["alpha","beta"],"n":123456789012345678901}"#;
const FLOW: &str = "flowchart TD\n  A[메모 작성] --> B{검사}\n  B -->|성공| C[저장]\n  B -->|오류| D[수정]\n  D --> B\n";

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    [
        [
            ("json-source", "json-source.png"),
            ("json-tree", "json-tree.png"),
        ],
        [
            ("json-tree", "json-tree.png"),
            ("json-collapsed", "json-collapsed.png"),
        ],
        [
            ("json-source", "json-source.png"),
            ("json-fold", "json-fold.png"),
        ],
        [("preedit", "preedit.png"), ("hangul", "hangul.png")],
        [
            ("json-error", "json-error.png"),
            ("json-fixed", "json-fixed.png"),
        ],
        [
            ("table-edit", "table-edit.png"),
            ("table-view", "table-view.png"),
        ],
        [
            ("fence-source", "fence-source.png"),
            ("fence-tree", "fence-tree.png"),
        ],
        [
            ("diagram-dark", "diagram-dark.png"),
            ("diagram-light", "diagram-light.png"),
        ],
        [
            ("diagram-error", "diagram-error.png"),
            ("diagram-recovered", "diagram-recovered.png"),
        ],
    ]
    .into_iter()
    .all(|pair| {
        frame::verify_pair(dir, log, PASS, pair, |label, hash| {
            format!("{PASS} {label} pixels={hash}")
        })
    })
}

impl Session<'_> {
    fn open_name(&self, name: &str) -> Result<()> {
        // Search the actual filename so the test is independent of mtimes.
        keys(&["ctrl+f", "ctrl+a"])?;
        self.paste(name)?;
        keys(&["Return", "ctrl+Home"])?;
        thread::sleep(Duration::from_millis(210));
        Ok(())
    }

    fn changed(&self, before: &str, after: &str, threshold: usize) -> Result<()> {
        let a = self.document_pixels(before)?;
        let b = self.document_pixels(after)?;
        let count = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        ensure!(
            count > threshold,
            "{before} -> {after} only changed {count} document pixels"
        );
        println!("PASS memo view {before} -> {after} pixels={count}");
        Ok(())
    }

    fn json(&self) -> Result<()> {
        let file = self.library.join("config.json");
        self.open_name("config.json")?;
        keys(&["ctrl+shift+f"])?;
        wait("formatted original file", || {
            Ok(fs::read_to_string(&file)?
                .contains("\n  \"project\": \"한글 메모\",")
                .then_some(()))
        })?;
        let pretty = fs::read_to_string(&file)?;
        ensure!(pretty.contains("123456789012345678901"));
        fs::write(self.dir.join("formatted.json"), &pretty)?;
        keys(&["ctrl+Home"])?;
        self.capture("json-source")?;
        click(265, 185)?;
        self.capture("json-fold")?;
        self.changed("json-source", "json-fold", 1500)?;
        keys(&["ctrl+shift+bracketright"])?;
        self.capture("json-open")?;
        self.changed("json-fold", "json-open", 1500)?;
        keys(&["ctrl+shift+bracketleft"])?;
        self.capture("json-fold-key")?;
        self.changed("json-open", "json-fold-key", 1500)?;
        click(265, 185)?;
        keys(&["ctrl+e"])?;
        self.preview_mode()?;
        self.capture("json-tree")?;
        click(266, 188)?;
        self.capture("json-collapsed")?;
        self.changed("json-tree", "json-collapsed", 1500)?;
        keys(&[
            "q",
            "Delete",
            "Return",
            "ctrl+shift+f",
            "ctrl+x",
            "ctrl+z",
            "ctrl+s",
        ])?;
        self.paste("preview is read only")?;
        expect(&file, &pretty, "preview rejected edits and folding writes")?;
        keys(&["ctrl+e", "ctrl+z", "ctrl+s"])?;
        expect(&file, JSON, "one undo restores exact JSON bytes")?;
        keys(&["ctrl+shift+l"])?;
        self.capture("picker")?;
        keys(&["Home", "Right", "Return", "ctrl+s"])?;
        self.capture("override")?;
        expect(
            &file,
            JSON,
            "Text override preserves existing JSON path and bytes",
        )?;
        self.open_name("config.json")?;
        self.replace(&file, "{\n  \"제목\": \"한글\",\n  \"count\": ]\n}")?;
        self.capture("json-error")?;
        keys(&["ctrl+shift+f", "ctrl+s"])?;
        expect(
            &file,
            "{\n  \"제목\": \"한글\",\n  \"count\": ]\n}",
            "invalid JSON refuses formatting",
        )?;
        keys(&["ctrl+Home", "ctrl+e", "F8", "Delete", "5", "ctrl+s"])?;
        expect(
            &file,
            "{\n  \"제목\": \"한글\",\n  \"count\": 5\n}",
            "F8 lands on the offending byte following Korean text",
        )?;
        self.capture("json-fixed")?;
        keys(&["ctrl+a", "ctrl+shift+x", "ctrl+s"])?;
        expect(
            &file,
            "{\n  \"제목\": \"한글\",\n  \"count\": 5\n}",
            "task chord never cuts JSON",
        )?;
        self.hangul(&file, r#"["가나"]"#, r#"["가한글 나"]"#)?;
        self.replace(&file, JSON)?;
        Ok(())
    }

    fn new_document(&self) -> Result<()> {
        keys(&["ctrl+n"])?;
        let sample = "{\"draft\":[1,2]}";
        self.paste(sample)?;
        keys(&["ctrl+s"])?;
        let path = wait("blank paste assigned JSON extension", || {
            Ok(fs::read_dir(&self.library)?
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.extension().is_some_and(|s| s == "json")
                        && fs::read_to_string(p).ok().as_deref() == Some(sample)
                }))
        })?;
        self.capture("auto-detect")?;
        expect(&path, sample, "detected blank note")?;
        keys(&["ctrl+n", "ctrl+shift+l", "Home", "Return"])?;
        self.paste(sample)?;
        keys(&["ctrl+Home", "ctrl+a", "ctrl+shift+k"])?;
        self.capture("fence-picker")?;
        keys(&["Return", "ctrl+s"])?;
        let original = format!("\x60\x60\x60json\n{sample}\n\x60\x60\x60");
        let path = wait("wrap with deliberate format choice", || {
            Ok(fs::read_dir(&self.library)?
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.extension().is_some_and(|s| s == "md")
                        && fs::read_to_string(p).ok().as_deref() == Some(&original)
                }))
        })?;
        keys(&["ctrl+Home", "Down", "ctrl+shift+f"])?;
        wait("format fence body", || {
            Ok(fs::read_to_string(&path)?
                .contains("\n  \"draft\": [\n")
                .then_some(()))
        })?;
        self.capture("fence-source")?;
        let source = fs::read_to_string(&path)?;
        ensure!(source.starts_with("\x60\x60\x60json\n") && source.ends_with("\n\x60\x60\x60"));
        keys(&["ctrl+e"])?;
        self.capture("fence-tree")?;
        self.changed("fence-source", "fence-tree", 1100)?;
        keys(&["ctrl+e", "ctrl+z", "ctrl+s"])?;
        expect(&path, &original, "undo only fence body")?;
        keys(&["ctrl+z", "ctrl+s"])?;
        expect(&path, sample, "undo only language wrapper")?;
        Ok(())
    }

    fn preview_file(&self, name: &str, frame_name: &str) -> Result<()> {
        let file = self.library.join(name);
        let text = fs::read_to_string(&file)?;
        self.open_name(name)?;
        if name == "data.csv" {
            self.capture("table-edit")?;
        }
        keys(&["ctrl+e"])?;
        self.preview_mode()?;
        self.capture(frame_name)?;
        keys(&["ctrl+e", "ctrl+s"])?;
        expect(&file, &text, name)?;
        Ok(())
    }

    fn sql(&self) -> Result<()> {
        let file = self.library.join("records.sql");
        let text = fs::read_to_string(&file)?;
        self.open_name("records.sql")?;
        keys(&["ctrl+shift+f"])?;
        wait("format SQL", || {
            Ok(fs::read_to_string(&file)?.contains("\n  id,").then_some(()))
        })?;
        self.capture("sql")?;
        keys(&["ctrl+z", "ctrl+s"])?;
        expect(&file, &text, "SQL exact undo")
    }

    fn diagrams(&self) -> Result<()> {
        let file = self.library.join("flow.mmd");
        self.open_name("flow.mmd")?;
        self.capture("diagram-source")?;
        keys(&["ctrl+e"])?;
        for (mode, name) in [("dark", "diagram-dark"), ("light", "diagram-light")] {
            output(
                Command::new("timeout")
                    .args(["4", DRAWER, "ipc", "theme", mode])
                    .env("NEUZOT_DRAWER_SOCK", &self.ipc),
            )?;
            thread::sleep(Duration::from_millis(620));
            self.capture(name)?;
        }
        self.changed("diagram-source", "diagram-dark", 6000)?;
        self.changed("diagram-dark", "diagram-light", 100_000)?;
        keys(&["ctrl+e"])?;
        expect(&file, FLOW, "diagram modes preserve original")?;
        self.replace(&file, "flowchart LR\nsubgraph test\n A-->B")?;
        keys(&["ctrl+e"])?;
        self.capture("diagram-error")?;
        keys(&["ctrl+e", "ctrl+z", "ctrl+s", "ctrl+e"])?;
        thread::sleep(Duration::from_millis(620));
        expect(&file, FLOW, "Mermaid recovery")?;
        self.capture("diagram-recovered")?;
        self.changed("diagram-error", "diagram-recovered", 6000)?;
        keys(&["ctrl+e"])?;
        self.preview_file("sequence.md", "diagram-fence")
    }
}

pub(crate) fn run(socket: &str) -> Result<()> {
    let s = session(socket, PASS)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    let client = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    ensure!(listener.accept()?.1 == client.local_addr()?);
    listener.set_nonblocking(true)?;
    let html = format!(
        r#"<article><h1>로컬 문서</h1><p>Neuzot &amp; Markdown</p><ul><li>첫 단계</li><li>두 번째 단계</li></ul><blockquote>네트워크 없이 읽습니다.</blockquote><script>fetch("http://{addr}/script")</script><img src="http://{addr}/img"></article>"#
    );
    let request = format!(
        "POST /memo HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\r\n{{\"id\":2,\"title\":\"한글\"}}"
    );
    for (name, text) in [
        ("intro.txt", "첫 번째 작은 메모\n**일반 텍스트**"),
        (
            "main.rs",
            "fn main() {\n    let greeting = \"한글\";\n    println!(\"{greeting}\");\n}\n",
        ),
        (
            "server.py",
            "def greeting(name):\n    # 인사말\n    return f'Hello, {name}'\n",
        ),
        (
            "view.js",
            "export function title(note) {\n  return note.title ?? '제목';\n}\n",
        ),
        (
            "note.ts",
            "interface Note {\n  id: number;\n  title: string;\n}\n",
        ),
        (
            "offline.sh",
            "#!/bin/sh\n# This is plain text. Never execute.\nprintf '%s' '한글'\n",
        ),
        (
            "response.http",
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"result\":\"확인\"}",
        ),
        (
            "reply.jsonrpc",
            r#"{"jsonrpc":"2.0","result":{"name":"한글"},"id":7}"#,
        ),
        ("cargo.toml", "[drawer]\nscale = 1.2\nactive = true\n"),
        (
            "menu.xml",
            "<menu><name>메모</name><item id=\"2\">두 번째</item></menu>",
        ),
        ("people.jsonl", "{\"name\":\"준\"}\n{\"name\":\"희\"}\n"),
        (
            "jobs.yml",
            "build:\n  flags: [fast, local]\n  enabled: true\n",
        ),
        ("plan.tsv", "단계\t작업\n01\t분석\n02\t구현\n"),
        ("flow.mmd", FLOW),
        (
            "sequence.md",
            "# 승인 절차\n\n\x60\x60\x60mermaid\nsequenceDiagram\n  사용자->>Drawer: 메모 열기\n  Drawer-->>사용자: 화면 표시\n\x60\x60\x60\n",
        ),
        ("guide.html", &html),
        (
            "records.sql",
            "SELECT id,title FROM notes WHERE done=0 ORDER BY id;",
        ),
        ("local.http", &request),
        ("query.graphql", "query GetViewer { viewer { name id } }"),
        (
            "call.jsonrpc",
            "{\"jsonrpc\":\"2.0\",\"method\":\"memo.list\",\"params\":{\"limit\":20},\"id\":7}",
        ),
        (
            "data.csv",
            "번호,이름,메모\r\n1,한국어,\"쉼표, 포함\"\r\n2,English,\"line one\r\nline two\"\r\n3,Neuzot,확인\r\n",
        ),
        ("config.json", JSON),
    ] {
        fs::write(s.library.join(name), text)?;
    }
    let _drawer = s.launch()?;
    s.capture("formats-list")?;
    s.json()?;
    s.new_document()?;
    s.sql()?;
    for (name, frame) in [
        ("data.csv", "table-view"),
        ("jobs.yml", "yaml"),
        ("intro.txt", "text"),
        ("people.jsonl", "jsonl"),
        ("plan.tsv", "tsv"),
        ("cargo.toml", "toml"),
        ("menu.xml", "xml"),
        ("main.rs", "rust"),
        ("server.py", "python"),
        ("view.js", "javascript"),
        ("note.ts", "typescript"),
        ("offline.sh", "shell"),
        ("response.http", "http-response"),
        ("reply.jsonrpc", "rpc-response"),
        ("local.http", "http"),
        ("call.jsonrpc", "json-rpc"),
        ("query.graphql", "graphql"),
        ("guide.html", "html"),
    ] {
        s.preview_file(name, frame)?;
    }
    s.changed("table-edit", "table-view", 3000)?;
    s.diagrams()?;
    ensure!(
        matches!(listener.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock),
        "unexpected network request from memo preview"
    );
    ensure!(
        !s.dir.join("links.txt").exists(),
        "unexpected external link activation"
    );
    println!("PASS memo static HTML and protocol previews, no loopback traffic or launches");
    Ok(())
}
