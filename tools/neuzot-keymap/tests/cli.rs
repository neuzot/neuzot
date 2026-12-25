use std::{env, fs, os::unix::fs::symlink, process::Command};

#[test]
fn generates_only_in_out_and_preserves_personal_files() {
    let root = env::temp_dir().join(format!("neuzot-keymap-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let out = root.join("out");
    let config = root.join(".config/neuzot");
    fs::create_dir_all(&config).unwrap();
    fs::write(root.join("keymap.toml"), include_str!("../keymap.toml")).unwrap();
    for name in ["KEYMAP.md", "keybinds.json"] {
        fs::write(config.join(name), "personal").unwrap();
    }
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_neuzot-keymap"))
            .args(args)
            .current_dir(&root)
            .env("HOME", &root)
            .env("XDG_CONFIG_HOME", root.join(".config"))
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(invoke(&["--check"]));
    assert!(!invoke(&["--apply"]));
    assert!(!invoke(&["--comp", "--apply"]));
    assert!(!out.exists());

    for mode in ["generate-comp", "--comp"] {
        assert!(invoke(&[mode]));
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    }
    let json = fs::read(out.join("keybinds.json")).unwrap();
    assert!(invoke(&[]));
    assert_eq!(fs::read(out.join("keybinds.json")).unwrap(), json);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
    let qmk = fs::read_to_string(out.join("qmk_hooks.inc")).unwrap();
    assert!(qmk.contains("case KC_UP:") && qmk.contains("case KC_LEFT:"));
    let section = fs::read_to_string(out.join("KEYMAP_SECTION.md")).unwrap();
    assert!(section.contains("neuzot-comp 수신") && section.contains("SUPER,WheelUp"));

    fs::remove_file(out.join("keybinds.json")).unwrap();
    symlink(config.join("keybinds.json"), out.join("keybinds.json")).unwrap();
    assert!(!invoke(&[]));
    fs::remove_dir_all(&out).unwrap();
    symlink(&config, &out).unwrap();
    assert!(!invoke(&["--comp"]));
    for name in ["KEYMAP.md", "keybinds.json"] {
        assert_eq!(fs::read_to_string(config.join(name)).unwrap(), "personal");
    }
    fs::remove_dir_all(root).unwrap();
}
