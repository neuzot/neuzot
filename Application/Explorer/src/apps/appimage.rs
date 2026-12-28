use std::{
    collections::HashSet,
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
};

const PREFIX: &str = "neuzot-appimage-";
const MARK: &str = "[Desktop Entry]\nX-Neuzot-AppImage=true\n";

// Never run the downloaded ELF (even with --appimage-extract) during discovery.
fn member(image: &Path, pattern: &str, limit: u64) -> Option<Vec<u8>> {
    let mut child = Command::new("timeout")
        .args(["-k", "1", "4", "7z", "x", "-so", "-bd", "--"])
        .arg(image)
        .arg(pattern)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut data = Vec::new();
    let result = child.stdout.take()?.take(limit + 1).read_to_end(&mut data);
    let status = child.wait().ok()?;
    result.ok()?;
    (matches!(status.code(), Some(0 | 1)) && !data.is_empty() && data.len() as u64 <= limit)
        .then_some(data)
}

fn icon(image: &Path) -> Option<Vec<u8>> {
    let mut bytes = member(image, ".DirIcon", 4 << 20)?;
    // 7z streams a symlink as the target's relative archive path.
    for _ in 0..3 {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(bytes);
        }
        let target = std::str::from_utf8(&bytes).ok()?;
        if target.len() > 1024 || target.contains(['*', '?', '\n', '\r']) {
            break;
        }
        bytes = member(image, target, 4 << 20)?;
    }
    None
}

fn publish(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = file.write_all(data).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn register(image: &Path, entries: &Path, id: &str) -> io::Result<bool> {
    let Some(path) = image
        .to_str()
        .filter(|p| !p.contains(['\n', '\r', '\\', '%']))
    else {
        return Ok(false);
    };
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(image)?;
    let meta = file.metadata()?;
    let mut header = [0; 11];
    if !meta.is_file()
        || (&file).read_exact(&mut header).is_err()
        || &header[..4] != b"\x7fELF"
        || !matches!(&header[8..], b"AI\x02" | b"AI\x01")
    {
        return Ok(false);
    }
    if meta.mode() & 0o100 == 0 {
        if meta.nlink() != 1 || meta.mode() & 0o6000 != 0 {
            return Ok(false);
        }
        file.set_permissions(fs::Permissions::from_mode(meta.mode() | 0o100))?;
    }
    let entry = entries.join(format!("{id}.desktop"));
    let stamp = format!(
        "{MARK}X-Neuzot-Source={}:{}:{}:{}\n",
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec()
    );
    if entry.try_exists()? {
        if !entry.symlink_metadata()?.is_file() { return Ok(false); }
        let old = fs::read_to_string(&entry)?;
        if !old.starts_with(MARK) || old.starts_with(&stamp) {
            return Ok(true);
        }
    }
    let desktop = member(image, "*.desktop", 65536)
        .and_then(|d| String::from_utf8(d).ok())
        .unwrap_or_default();
    let name = desktop
        .lines()
        .find_map(|l| l.strip_prefix("Name="))
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.len() <= 256 && !n.contains(['\r', '\\']))
        .unwrap_or_else(|| image.file_stem().unwrap().to_str().unwrap());
    let png = entries.join(format!("{id}.png"));
    let extracted_icon = icon(image);
    // A download or replacement can finish between extracting the metadata
    // and extracting the icon. Publish only a consistent file generation.
    let current = image.symlink_metadata()?;
    if !current.is_file() || current.ino() != meta.ino() || current.dev() != meta.dev()
        || current.len() != meta.len() || current.mtime() != meta.mtime()
        || current.mtime_nsec() != meta.mtime_nsec()
    {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "image changed during indexing"));
    }
    let icon_name = if let Some(bytes) = extracted_icon {
        publish(&png, &bytes)?;
        png.to_string_lossy()
    } else {
        "application-x-executable".into()
    };
    let exec = path
        .replace('"', r#"\""#)
        .replace('$', r"\$")
        .replace('`', r"\`");
    let body = format!(
        "{stamp}Type=Application\nName={name}\nExec=\"{exec}\"\nIcon={icon_name}\nTerminal=false\n"
    );
    publish(&entry, body.as_bytes())?;
    Ok(true)
}

pub(super) fn sync(images: &Path, entries: &Path) -> io::Result<()> {
    let mut live = HashSet::new();
    for item in fs::read_dir(images)? {
        let item = item?;
        let image = item.path();
        if !item.file_type()?.is_file()
            || !image
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
        {
            continue;
        }
        let mut hash = DefaultHasher::new();
        image.hash(&mut hash);
        let id = format!("{PREFIX}{:016x}", hash.finish());
        match register(&image, entries, &id) {
            // A half-written replacement must not remove the last good entry.
            Ok(false) => {},
            Err(e) => eprintln!("[apps] {}: {e}", image.display()),
            Ok(true) => {}
        }
        live.insert(id);
    }
    for item in fs::read_dir(entries)? {
        let item = item?;
        let path = item.path();
        if let Some(id) = path.file_stem().and_then(|s| s.to_str())
            && id.starts_with(PREFIX)
            && path.extension().is_some_and(|e| e == "desktop")
            && !live.contains(id)
            && item.file_type()?.is_file()
            && fs::read_to_string(&path).is_ok_and(|s| s.starts_with(MARK))
        {
            let icon = path.with_extension("png");
            let owned_icon = fs::read_to_string(&path)?.lines()
                .any(|line| line.strip_prefix("Icon=") == icon.to_str() && line.starts_with("Icon="));
            fs::remove_file(&path)?;
            if owned_icon { let _ = fs::remove_file(icon); }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drop_rename_remove_preserves_other_entries() {
        let root = std::env::temp_dir().join(format!("nz-image-{}", std::process::id()));
        let images = root.join("Applications");
        let entries = root.join("applications");
        fs::create_dir_all(&images).unwrap();
        fs::create_dir_all(&entries).unwrap();
        let unrelated = entries.join("neuzot-appimage-manual.desktop");
        fs::write(&unrelated, "[Desktop Entry]\nName=Manual").unwrap();
        let image = images.join("Example App.AppImage");
        fs::write(&image, b"\x7fELF\x02\x01\x01\x00AI\x02").unwrap();
        fs::write(images.join("invalid.appimage"), "not an image").unwrap();
        sync(&images, &entries).unwrap();
        let apps = super::super::catalog::load_desktop_apps_from_roots(std::slice::from_ref(&root));
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Example App");
        assert_eq!(apps[0].exec_argv, [image.to_str().unwrap()]);
        let renamed = images.join("New.appimage");
        fs::rename(image, &renamed).unwrap();
        sync(&images, &entries).unwrap();
        assert!(!apps[0].desktop_file.exists());
        assert_eq!(fs::read_dir(&entries).unwrap().count(), 2);
        fs::remove_file(renamed).unwrap();
        sync(&images, &entries).unwrap();
        assert_eq!(fs::read_dir(&entries).unwrap().count(), 1);
        assert!(unrelated.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
