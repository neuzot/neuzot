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
