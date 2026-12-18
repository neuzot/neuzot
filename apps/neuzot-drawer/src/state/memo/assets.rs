use super::unique_id;
use crate::services::file_preview::image_format;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(crate) const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 32;

pub(crate) fn local_path(root: &Path, url: &str) -> Option<PathBuf> {
    Some(root.join(parse_path(url)?))
}

fn parse_path(url: &str) -> Option<PathBuf> {
    let mut path = url.trim().split(['?', '#']).next()?;
    if let Some((scheme, rest)) = path.split_once(':')
        && scheme.eq_ignore_ascii_case("file")
    {
        path = if let Some(authority) = rest.strip_prefix("//") {
            let (host, path) = authority.split_at(authority.find('/')?);
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            path
        } else {
            rest
        };
        if !path.starts_with('/') {
            return None;
        }
    }

    // Decode once, keeping Unix filename bytes and literal '+' intact.
    let mut bytes = path.bytes();
    let mut decoded = Vec::with_capacity(path.len());
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    if decoded.is_empty()
        || decoded.contains(&0)
        || decoded.starts_with(b"//")
        || decoded.starts_with(b"\\\\")
        || decoded.split(|&b| b == b'/').next()?.contains(&b':')
    {
        return None;
    }
    Some(PathBuf::from(OsString::from_vec(decoded)))
}

pub(crate) fn import_bytes(root: &Path, data: &[u8]) -> io::Result<String> {
    if data.len() > MAX_BYTES {
        return Err(ErrorKind::FileTooLarge.into());
    }
    store(root, &[data])
}

pub(crate) fn import_uris(root: &Path, data: &[u8]) -> io::Result<String> {
    if data.len() > MAX_BYTES {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let list = std::str::from_utf8(data).map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
    let mut images = Vec::new();
    let mut remaining = MAX_BYTES;
    for uri in list.lines().map(str::trim) {
        if uri.is_empty() || uri.starts_with('#') {
            continue;
        }
        if images.len() == MAX_FILES {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let path = parse_path(uri)
            .filter(|path| path.is_absolute())
            .ok_or(ErrorKind::InvalidData)?;
        // Pin before opening for input so a device or FIFO is never activated.
        let target = File::options()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(path)?;
        let meta = target.metadata()?;
        if !meta.is_file() {
            return Err(ErrorKind::InvalidData.into());
        }
        if meta.len() > remaining as u64 {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let mut bytes = Vec::new();
        File::open(format!("/proc/self/fd/{}", target.as_raw_fd()))?
            .take(remaining as u64 + 1)
            .read_to_end(&mut bytes)?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or(ErrorKind::FileTooLarge)?;
        images.push(bytes);
    }
    if images.is_empty() {
        return Err(ErrorKind::InvalidData.into());
    }
    store(root, &images)
}

fn store(root: &Path, images: &[impl AsRef<[u8]>]) -> io::Result<String> {
    // Reject an unsupported member before writing any part of a drop.
    let mut files = Vec::with_capacity(images.len());
    for image in images {
        let bytes = image.as_ref();
        let extension = image_format(bytes).ok_or(ErrorKind::InvalidData)?;
        files.push((format!("{:032x}.{extension}", unique_id()?), bytes));
    }

    DirBuilder::new().recursive(true).mode(0o700).create(root)?;
    let assets = root.join("assets");
    if let Err(error) = DirBuilder::new().mode(0o700).create(&assets)
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    // Pin the real directory across concurrent renames or symlink swaps.
    let directory = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(assets)?;
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let mut links = Vec::with_capacity(files.len());
    for (name, bytes) in files {
        let path = pinned.join(&name);
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        links.push(format!("![](assets/{name})"));
    }
    Ok(links.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfirst";
    const GIF: &[u8] = b"GIF89asecond";

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("memo-assets-{:032x}", unique_id().unwrap()));
            DirBuilder::new().mode(0o700).create(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn saved(root: &Path, link: &str) -> PathBuf {
        assert!(link.starts_with("!["));
        let (_, url) = link.split_once("](").unwrap();
        let relative = Path::new(url.strip_suffix(')').unwrap());
        assert_eq!(relative.parent(), Some(Path::new("assets")));
        root.join(relative)
    }

    #[test]
    fn resolves_local_references_and_decodes_exactly_once() {
        let root = Path::new("/notes");
        assert_eq!(
            local_path(root, "assets/%ED%95%9C%20글+%2520%23%3F.png#view"),
            Some(root.join("assets/한 글+%20#?.png"))
        );
        for url in [
            "/사진/a b",
            "file:/사진/a%20b",
            "file:///사진/a b",
            "FILE://LOCALHOST/사진/a%20b",
        ] {
            assert_eq!(local_path(root, url), Some(PathBuf::from("/사진/a b")));
        }
    }

    #[test]
    fn remote_and_invalid_references_have_no_local_target() {
        for url in [
            "",
            "#here",
            "https://host/image",
            "data:image/png,x",
            "smb://host/x",
            "//host/x",
            r"\\host\x",
            "%2f%2fhost/x",
            "file://host/x",
            "file://localhost@host/x",
            "file://localhost//host/x",
            "file:relative",
            "x%00.png",
            "x%2",
            "x%zz",
        ] {
            assert_eq!(local_path(Path::new("/notes"), url), None, "{url}");
        }
    }

    #[test]
    fn clipboard_creates_distinct_private_copies_in_a_new_library() {
        let temp = Temp::new();
        let root = temp.0.join("memo");
        let first = saved(&root, &import_bytes(&root, PNG).unwrap());
        let second = saved(&root, &import_bytes(&root, PNG).unwrap());
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), PNG);
        assert_eq!(fs::read(&second).unwrap(), PNG);
        for path in [root.join("assets"), first, second] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn drop_keeps_order_and_uses_signatures_instead_of_source_names() {
        let temp = Temp::new();
        let root = &temp.0;
        fs::write(root.join("한 글+#%.jpg"), PNG).unwrap();
        fs::write(root.join("다른 그림"), GIF).unwrap();
        let dir = root.display();
        let list = format!(
            "# comment\r\nfile://localhost{dir}/%ED%95%9C%20글+%23%25.jpg\r\n\r\nfile://{dir}/다른 그림\r\n"
        );
        let markdown = import_uris(root, list.as_bytes()).unwrap();
        let paths: Vec<_> = markdown.lines().map(|line| saved(root, line)).collect();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].extension().unwrap(), "png");
        assert_eq!(paths[1].extension().unwrap(), "gif");
        assert_eq!(fs::read(&paths[0]).unwrap(), PNG);
        assert_eq!(fs::read(&paths[1]).unwrap(), GIF);
    }

    #[test]
    fn invalid_or_oversized_drop_does_not_copy_earlier_images() {
        let temp = Temp::new();
        let root = &temp.0;
        fs::write(root.join("good"), PNG).unwrap();
        fs::write(root.join("bad.png"), b"plain text").unwrap();
        symlink("good", root.join("link")).unwrap();
        File::create(root.join("large"))
            .unwrap()
            .set_len(MAX_BYTES as u64)
            .unwrap();
        let dir = root.display();
        let drop_pair =
            |next: &str| import_uris(root, format!("file://{dir}/good\n{next}").as_bytes());
        for next in ["bad.png", "link", "."] {
            assert!(drop_pair(&format!("file://{dir}/{next}")).is_err());
        }
        assert!(drop_pair(&format!("file://elsewhere{dir}/good")).is_err());
        assert_eq!(
            drop_pair(&format!("file://{dir}/large"))
                .unwrap_err()
                .kind(),
            ErrorKind::FileTooLarge
        );
        assert!(import_uris(root, b"# empty\r\n").is_err());
        assert!(import_bytes(root, b"not an image").is_err());
        assert!(!root.join("assets").exists());
    }

    #[test]
    fn limits_apply_to_clipboard_bytes_and_the_number_of_drop_items() {
        let temp = Temp::new();
        let root = &temp.0;
        fs::write(root.join("image"), PNG).unwrap();
        let list = format!("file://{}/image\n", root.display()).repeat(MAX_FILES + 1);
        assert_eq!(
            import_uris(root, list.as_bytes()).unwrap_err().kind(),
            ErrorKind::FileTooLarge
        );
        assert_eq!(
            import_bytes(root, &vec![0; MAX_BYTES + 1])
                .unwrap_err()
                .kind(),
            ErrorKind::FileTooLarge
        );
        assert!(!root.join("assets").exists());
    }

    #[test]
    fn a_symlink_cannot_redirect_asset_writes() {
        let temp = Temp::new();
        let outside = temp.0.join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, temp.0.join("assets")).unwrap();
        assert!(import_bytes(&temp.0, PNG).is_err());
        assert!(fs::read_dir(outside).unwrap().next().is_none());
    }
}
