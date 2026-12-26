use std::{fs, path::Path, process::Command};

fn check(path: &Path, strict: bool) {
    let name = path.file_name().unwrap().to_string_lossy();
    if name.starts_with('.')
        || name.ends_with('~')
        || name.ends_with(".md")
        || name.ends_with(".bak")
        || matches!(
            &*name,
            "target" | "out" | "build" | "backup" | "backups" | "node_modules"
        )
        || path.ends_with("Compositor/tests/clipboard_startup.rs")
    {
        return;
    }
    let kind = path.symlink_metadata().unwrap().file_type();
    if kind.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            check(&entry.unwrap().path(), strict);
        }
    } else if kind.is_file() {
        let bytes = fs::read(path).unwrap();
        if bytes.contains(&0) {
            return;
        }
        let text = String::from_utf8_lossy(&bytes);
        let retired = [
            "clipboard-session",
            "NEUZOT_CLIPBOARD_RESTORE_HINT",
            "clipboard_session::",
        ];
        // Other clients may still use the clipboard library.
        let adapter = [
            "mod clipboard_session",
            "wl_clipboard_rs",
            "wl-clipboard-rs",
        ];
        for pattern in retired
            .into_iter()
            .chain(adapter.into_iter().filter(|_| strict))
        {
            assert!(
                !text.contains(pattern),
                "{} contains {pattern}",
                path.display()
            );
        }
    }
}

#[test]
fn startup_has_no_retired_clipboard_helper() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version=1",
            "--no-deps",
            "--offline",
            "--locked",
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for package in metadata["packages"].as_array().unwrap() {
        let manifest = Path::new(package["manifest_path"].as_str().unwrap());
        let strict = matches!(
            package["name"].as_str(),
            Some("neuzot-comp" | "neuzot-store")
        );
        check(manifest, strict);
        for dir in [
            "src",
            "tests",
            "examples",
            "build.rs",
            "install",
            "activation",
            "integration",
            "browser",
        ] {
            let path = manifest.parent().unwrap().join(dir);
            if path.try_exists().unwrap() {
                check(&path, strict);
            }
        }
    }
    for path in [
        "Cargo.toml",
        "os/rootfs",
        "os/user",
        "os/scripts",
        "os/rpm",
        "os/Containerfile",
    ] {
        check(&root.join(path), false);
    }
}
