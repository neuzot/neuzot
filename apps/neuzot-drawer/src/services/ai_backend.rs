pub use neuzot_shell_common::services::ai_backend::*;
use crate::state::ai_state::{AiAttachment, AttachmentKind};
use std::{fs::File,io::Read,os::unix::fs::OpenOptionsExt,path::Path};

/// Reads a selected file for AI prompt attachment:
/// - UTF-8 text/code files <= 64KB: stores full file text as attachment content.
/// - UTF-8 text/code files > 64KB: stores 64KB UTF-8-safe excerpt + full file path note.
/// - Binary / non-UTF-8 / image files: stores `[Attached file path: /path/to/file]`.
pub fn load_file_attachment(path: &Path) -> Result<AiAttachment, String> {
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("file")
        .to_string();

    // A path can be replaced by a FIFO after selection. Never wait for its writer.
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path).map_err(|e| format!("파일 열기 실패 ({label}): {e}"))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(crate::config::UiLanguage::current()
            .pick("일반 파일만 첨부할 수 있습니다", "Only regular files can be attached").into());
    }
    let mut buf = Vec::new();
    file.take((MAX_TEXT_ATTACHMENT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("파일 읽기 실패 ({label}): {e}"))?;

    let truncated = buf.len() > MAX_TEXT_ATTACHMENT_BYTES;
    let slice = if truncated {
        &buf[..MAX_TEXT_ATTACHMENT_BYTES]
    } else {
        &buf[..]
    };

    let text_image = path.extension().is_some_and(|ext| {
        ["svg", "svgz", "pbm", "pgm", "ppm", "pnm", "pam", "xbm", "xpm"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    });
    let utf8_text = if slice.contains(&0)
        || text_image
        || crate::services::file_preview::image_format(slice).is_some()
    {
        None
    } else {
        match std::str::from_utf8(slice) {
            Ok(s) => Some(s),
            Err(e) if truncated && e.error_len().is_none() => {
                std::str::from_utf8(&slice[..e.valid_up_to()]).ok()
            }
            Err(_) => None,
        }
    };

    let (kind, content) = match utf8_text {
        Some(text) if !truncated => (AttachmentKind::FullText, text.to_string()),
        Some(excerpt) => (
            AttachmentKind::Excerpt,
            format!("{excerpt}\n\n... [Truncated at 64KB — full file path: {}]", path.display()),
        ),
        None => (
            AttachmentKind::PathOnly,
            format!("[Attached file path: {}]", path.display()),
        ),
    };

    Ok(AiAttachment { kind, label, content })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn load_file_attachment_handles_small_text_large_utf8_and_binary() {
        let dir = std::env::temp_dir().join(format!(
            "rice-shell-att-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        // 1) UTF-8 text file <= 64KB
        let small_path = dir.join("hello.rs");
        std::fs::write(&small_path, "fn main() {\n    println!(\"안녕\");\n}\n").unwrap();
        let small = load_file_attachment(&small_path).unwrap();
        assert_eq!(small.kind, AttachmentKind::FullText);
        assert_eq!(small.label, "hello.rs");
        assert!(small.content.contains("println!(\"안녕\")"));
        assert!(!small.content.contains("Truncated"));

        // 2) UTF-8 text file > 64KB with multibyte Korean boundary
        let large_path = dir.join("large_korean.txt");
        let large_text = "가나다라마바사\n".repeat(4000); // > 80KB
        assert!(large_text.len() > MAX_TEXT_ATTACHMENT_BYTES);
        std::fs::write(&large_path, &large_text).unwrap();
        let large = load_file_attachment(&large_path).unwrap();
        assert_eq!(large.kind, AttachmentKind::Excerpt);
        assert_eq!(large.label, "large_korean.txt");
        assert!(large.content.starts_with("가나다라마바사"));
        assert!(large.content.contains("Truncated at 64KB"));
        assert!(large.content.contains(&large_path.display().to_string()));

        // 3) Binary / image file
        let bin_path = dir.join("shot.png");
        std::fs::write(&bin_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF])
            .unwrap();
        let bin = load_file_attachment(&bin_path).unwrap();
        assert_eq!(bin.kind, AttachmentKind::PathOnly);
        assert_eq!(bin.label, "shot.png");
        assert_eq!(
            bin.content,
            format!("[Attached file path: {}]", bin_path.display())
        );

        // SVG and plain-text Netpbm are images even when they are valid UTF-8.
        for (name, body) in [
            (
                "drawing.SVG",
                r#"<svg xmlns="http://www.w3.org/2000/svg"><text>private</text></svg>"#,
            ),
            ("image.ppm", "P3\n1 1\n255\n128 0 0\n"),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, body).unwrap();
            let image = load_file_attachment(&path).unwrap();
            assert_eq!(image.kind, AttachmentKind::PathOnly);
            assert_eq!(
                image.content,
                format!("[Attached file path: {}]", path.display())
            );
        }

        // The actual provider prompt must quote the complete file as data.
        let route = policy::Selection::default_for("gemini", policy::Task::Review);
        let prompt = context::ChatInput {
            request: "코드 리뷰해줘",
            history: &[],
            attachments: std::slice::from_ref(&small),
            references: &[],
            selection: &route,
            language: crate::config::UiLanguage::Ko,
        }
        .compose()
        .unwrap();
        let record = prompt
            .text
            .lines()
            .find_map(|l| l.strip_prefix("[첨부] "))
            .unwrap();
        assert_eq!(serde_json::from_str::<AiAttachment>(record).unwrap(), small);
        assert!(prompt.text.ends_with("코드 리뷰해줘"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
