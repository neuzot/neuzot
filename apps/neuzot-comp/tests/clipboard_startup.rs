use std::process::Command;

#[test]
fn startup_has_no_retired_clipboard_helper() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new("bash")
        .arg("tools/check-clipboard-startup.sh")
        .arg("--project")
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success());
}
