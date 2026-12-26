use super::*;
use std::os::unix::fs::{DirBuilderExt, symlink};

#[test]
fn text_keeps_complete_utf8_lines_and_rejects_binary() {
    let large = format!("{}한글", "a".repeat(TEXT_BYTES - 1));
    let Content::Text {
        text: prefix,
        kind,
        truncated,
    } = text(Path::new("한글.RS"), large.as_bytes()).unwrap()
    else {
        panic!()
    };
    assert_eq!(kind, TextKind::Code);
    assert!(truncated);
    assert_eq!(prefix.len(), TEXT_BYTES - 1);

    let md = format!("\u{feff}{}", "# 제목\r\n".repeat(TEXT_LINES + 1));
    let Content::Text {
        text: prefix,
        kind,
        truncated,
    } = text(Path::new("readme.md"), md.as_bytes()).unwrap()
    else {
        panic!()
    };
    assert!(truncated);
    assert_eq!(kind, TextKind::Markdown);
    assert_eq!(prefix, "# 제목\n".repeat(TEXT_LINES));
    for bytes in [b"abc\0def".as_slice(), &[0xff, 0xfe], &[0xf0, 0x9f]] {
        assert_eq!(
            text(Path::new("raw.txt"), bytes).unwrap_err(),
            Error::Unsupported
        );
    }
}

#[test]
fn headers_select_only_known_media() {
    use media::Format::*;
    assert_eq!(media::format(b"\x89PNG\r\n\x1a\n"), Some(Image("png")));
    assert_eq!(media::format(b"RIFF....WEBP"), Some(Image("webp")));
    assert_eq!(media::format(b"\0\0\0\x18ftypavif"), Some(Image("heic")));
    assert_eq!(media::format(b"\0\0\0\x18ftypmp42"), Some(Video));
    assert_eq!(media::format(b"%PDF-1.7"), Some(Pdf));
    for bytes in [b"#EXTM3U\n".as_slice(), b"fileftyptext", b"<svg", b"RIFF"] {
        assert_eq!(media::format(bytes), None);
    }
}

pub(super) struct TempDir(pub(super) PathBuf);
impl TempDir {
    pub(super) fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "drawer-preview-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn folder_preview_follows_visibility_and_refuses_special_files() {
    let temp = TempDir::new();
    let dir = &temp.0;
    fs::create_dir(dir.join("z-dir")).unwrap();
    fs::write(dir.join(".hidden"), b"").unwrap();
    fs::write(dir.join("a"), b"hi").unwrap();
    let (_sender, rx) = mpsc::channel();
    let (tx, events) = channel::sync_channel(1);
    let mut job = Job {
        serial: 4,
        rx: &rx,
        tx: &tx,
        next: None,
        playing: false,
    };
    for show_hidden in [false, true] {
        job.preview(dir, Some(1), show_hidden, false).unwrap();
        let reply = events.try_recv().unwrap();
        assert_eq!(reply.serial, 4);
        let Event::Folder {
            directory,
            entries,
            truncated,
        } = reply.event
        else {
            panic!()
        };
        assert!(!truncated);
        assert_eq!(directory.path(), dir);
        assert_eq!(entries[0].name(), "z-dir");
        assert_eq!(entries[0].path(), dir.join("z-dir"));
        assert_eq!(entries[0].kind(), neuzot_file_system::Kind::Folder);
        assert_eq!(entries.len(), 2 + usize::from(show_hidden));
        assert_eq!(
            entries.iter().any(|row| row.name() == ".hidden"),
            show_hidden
        );
    }
    symlink("/dev/null", dir.join("link")).unwrap();
    assert_eq!(
        job.preview(&dir.join("link"), Some(1), false, false),
        Err(Error::Unsupported)
    );
    assert_eq!(
        job.preview(&dir.join("missing"), Some(1), false, false),
        Err(Error::Unavailable)
    );
}

#[test]
fn memo_requests_never_open_a_directory_document_or_video() {
    let temp = TempDir::new();
    let (_sender, rx) = mpsc::channel();
    let (tx, events) = channel::sync_channel(1);
    let mut job = Job {
        serial: 1,
        rx: &rx,
        tx: &tx,
        next: None,
        playing: false,
    };
    assert_eq!(
        job.preview(&temp.0, Some(1), false, true),
        Err(Error::Unsupported)
    );
    let path = temp.0.join("disguised.png");
    for contents in [b"%PDF-1.7".as_slice(), b"\0\0\0\x18ftypmp42", b"hello"] {
        fs::write(&path, contents).unwrap();
        assert_eq!(
            job.preview(&path, Some(1), false, true),
            Err(Error::Unsupported)
        );
    }
    assert!(events.try_recv().is_err());
    job.preview(&path, Some(1), false, false).unwrap();
    assert!(matches!(
        events.try_recv().unwrap().event,
        Event::Loaded(Ok(Content::Text { .. }))
    ));
}

#[test]
fn columns_keep_native_paths_even_when_display_names_collide() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let temp = TempDir::new();
    let paths = [b"a\xfe", b"a\xff"].map(|name| temp.0.join(OsStr::from_bytes(name)));
    for path in &paths {
        fs::write(path, b"test").unwrap();
    }
    let (tx, rx) = channel::sync_channel(1);
    let sender = spawn(tx);
    sender
        .send(Request::Folder {
            serial: 1,
            path: temp.0.clone(),
            show_hidden: false,
        })
        .unwrap();
    let Event::Folder { entries, .. } = rx.recv().unwrap().event else {
        panic!()
    };
    assert_eq!(entries[0].name(), entries[1].name());
    assert_eq!(entries[0].path(), paths[0].as_path());
    assert_eq!(entries[1].path(), paths[1].as_path());
    sender
        .send(Request::Folder {
            serial: 2,
            path: paths[0].clone(),
            show_hidden: false,
        })
        .unwrap();
    assert!(matches!(
        rx.recv().unwrap().event,
        Event::Loaded(Err(Error::Unavailable))
    ));
}

#[test]
fn playback_is_serial_bound_and_late_frames_are_dropped() {
    let (sender, rx) = mpsc::channel();
    let (tx, events) = channel::sync_channel(1);
    let mut job = Job {
        serial: 8,
        rx: &rx,
        tx: &tx,
        next: None,
        playing: false,
    };
    sender
        .send(Request::Playback {
            serial: 7,
            playing: true,
        })
        .unwrap();
    job.check(Duration::ZERO).unwrap();
    assert!(!job.playing);
    sender
        .send(Request::Playback {
            serial: 8,
            playing: true,
        })
        .unwrap();
    job.check(Duration::ZERO).unwrap();
    assert!(job.playing);
    let frame = || Event::Frame(RasterImage::new(1, 1, vec![0; 4]).unwrap());
    job.send(frame()).unwrap();
    job.send(frame()).unwrap();
    assert_eq!(events.try_recv().unwrap().serial, 8);
    sender
        .send(Request::Playback {
            serial: 8,
            playing: false,
        })
        .unwrap();
    job.send(frame()).unwrap();
    assert!(!job.playing);
    assert!(events.try_recv().is_err());
    sender.send(Request::Cancel).unwrap();
    assert!(job.wait_for_play().is_err());
    assert_eq!(job.next, Some(Request::Cancel));
}

#[test]
fn registered_formats_are_code_without_changing_markdown_text_or_binary_policy() {
    use neuzot_formats::Format;
    for &format in Format::ALL {
        let path = Path::new("한글").with_extension(format.extension().to_uppercase());
        let Content::Text {
            kind, text: body, ..
        } = text(&path, "한글 **그대로**".as_bytes()).unwrap()
        else {
            panic!("missing preview for {}", format.label())
        };
        assert_eq!(body, "한글 **그대로**");
        assert_eq!(
            kind,
            match format {
                Format::Markdown => TextKind::Markdown,
                Format::Plain => TextKind::Plain,
                _ => TextKind::Code,
            }
        );
        assert!(text(&path, b"\0").is_err());
    }
}
