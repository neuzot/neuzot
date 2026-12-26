//! Allowed installation locations for session programs. Callers must still
//! verify the identity of a running peer separately.
use std::{fs, io, os::unix::fs::MetadataExt, path::Path};

/// All programs in /usr/bin must be root-owned, even if a legacy bin directory
/// resolves there. Legacy installations may also belong to the session user.
pub fn install_owner(folder: &Path, local: Option<&Path>, user: u32) -> Option<u32> {
    if folder == Path::new("/usr/bin") {
        Some(0)
    } else if local == Some(folder) || folder == Path::new("/usr/local/bin") {
        Some(user)
    } else {
        None
    }
}

pub fn check_executable(path: &Path, owner: u32) -> io::Result<fs::Metadata> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file()
        || metadata.mode() & 0o111 == 0
        || metadata.mode() & 0o022 != 0
        || !(metadata.uid() == 0 || metadata.uid() == owner)
    {
        return Err(io::Error::other("Invalid or missing Neuzot executable"));
    }
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_preflight_requires_exact_install_directory() {
        let local = Path::new("/home/test/.local/bin");
        let owner = |path| install_owner(Path::new(path), Some(local), 1000);
        assert_eq!(owner("/usr/bin").unwrap(), 0);
        assert_eq!(
            install_owner(Path::new("/usr/bin"), Some(Path::new("/usr/bin")), 1000).unwrap(),
            0
        );
        assert_eq!(owner("/usr/local/bin").unwrap(), 1000);
        assert_eq!(owner("/home/test/.local/bin").unwrap(), 1000);
        for path in [
            "/usr/bin-old",
            "/usr/bin/sub",
            "/other/usr/bin",
            "usr/bin",
            "/bin",
        ] {
            assert!(owner(path).is_none(), "{path}");
        }
    }
}
