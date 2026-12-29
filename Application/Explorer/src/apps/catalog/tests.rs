use super::*;

#[test]
fn collect_data_dirs_prefers_user_data_then_flatpak_then_usr_share() {
    assert_eq!(
        collect_data_dirs("applications"),
        vec![
            paths::data_home().join("applications"),
            paths::home_dir().join(".local/share/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/usr/share/applications"),
        ]
    );
}

#[test]
fn hidden_override_in_higher_priority_root_shadows_system_entry() {
    let base =
        std::env::temp_dir().join(format!("rice-shell-catalog-test-{}", std::process::id()));
    let user_apps = base.join("user/applications");
    let sys_apps = base.join("sys/applications");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&user_apps).unwrap();
    fs::create_dir_all(&sys_apps).unwrap();

    fs::write(
        sys_apps.join("systemsettings.desktop"),
        "[Desktop Entry]\nType=Application\nName=System Settings\nExec=systemsettings\n",
    )
    .unwrap();
    fs::write(
        sys_apps.join("kitty.desktop"),
        "[Desktop Entry]\nType=Application\nName=kitty\nExec=kitty\n",
    )
    .unwrap();
    fs::write(
        user_apps.join("systemsettings.desktop"),
        "[Desktop Entry]\nHidden=true\n",
    )
    .unwrap();

    let apps = load_desktop_apps_from_roots(&[base.join("user"), base.join("sys")]);
    let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, vec!["kitty"]);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn terminal_true_desktop_entry_wraps_exec_in_kitty_and_keeps_exec_bin() {
    let base = std::env::temp_dir().join(format!(
        "rice-shell-catalog-term-test-{}",
        std::process::id()
    ));
    let sys_apps = base.join("sys/applications");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&sys_apps).unwrap();

    fs::write(
        sys_apps.join("btop.desktop"),
        "[Desktop Entry]\nType=Application\nName=btop++\nExec=btop\nTerminal=true\n",
    )
    .unwrap();

    let apps = load_desktop_apps_from_roots(&[base.join("sys")]);
    assert_eq!(apps.len(), 1);
    let btop = &apps[0];
    assert_eq!(btop.exec_bin, "btop");
    assert_eq!(btop.exec_argv, vec!["kitty", "-e", "btop"]);
    assert_eq!(btop.exec, "kitty -e btop");

    let _ = fs::remove_dir_all(&base);
}
