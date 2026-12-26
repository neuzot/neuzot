use std::{env, fs, io, os::unix::fs::symlink, path::Path, process::Command};

use neuzot_translate_popup::{
    legacy::{DEFAULT, Settings, load},
    settings::{popup_enabled, set_popup_enabled},
};
use serde_json::{Value, json};

// The compatibility path deliberately ignores XDG_CONFIG_HOME. Give the
// tested process a private HOME without changing the test runner's environment.
fn in_home(name: &str, check: impl FnOnce(&Path)) {
    let temp = env::temp_dir();
    if let Ok(parent) = env::var("NEUZOT_POPUP_TEST_PARENT") {
        let home = temp.join(format!("popup-{name}-{}", parent.parse::<u32>().unwrap()));
        assert_eq!(env::home_dir().unwrap(), home);
        check(&home.join(".config/neuzot/mouse.json"));
        return;
    }

    let pid = std::process::id();
    let home = temp.join(format!("popup-{name}-{pid}"));
    fs::create_dir(&home).unwrap();
    let result = Command::new(env::current_exe().unwrap())
        .args(["--exact", name])
        .env("NEUZOT_POPUP_TEST_PARENT", pid.to_string())
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("xdg"))
        .output()
        .unwrap();
    fs::remove_dir_all(home).unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn first_disable_creates_a_complete_legacy_file() {
    in_home("first_disable_creates_a_complete_legacy_file", |path| {
        assert_eq!(load().unwrap(), DEFAULT);
        assert!(popup_enabled().unwrap());
        assert!(!path.exists());
        set_popup_enabled(true, false).unwrap();
        let expected = Settings {
            popup_enabled: false,
            ..DEFAULT
        };
        assert_eq!(load().unwrap(), expected);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert!(!popup_enabled().unwrap());
    });
}

#[test]
fn switch_preserves_extensions_and_rejects_stale_edits() {
    in_home(
        "switch_preserves_extensions_and_rejects_stale_edits",
        |path| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut raw = serde_json::to_value(DEFAULT).unwrap();
            raw.as_object_mut().unwrap().remove("dial_enabled");
            raw.as_object_mut().unwrap().remove("popup_enabled");
            fs::write(path, raw.to_string()).unwrap();
            assert_eq!(load().unwrap(), DEFAULT);
            let previous = popup_enabled().unwrap();
            raw["hold_ms"] = json!(440);
            raw["browser"] = json!([9, 8, 7, 6, 5, 4, 3, 2]);
            raw["extension"] = json!({"version": 2});
            fs::write(path, raw.to_string()).unwrap();
            set_popup_enabled(previous, false).unwrap();
            raw["popup_enabled"] = json!(false);
            let saved = fs::read(path).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&saved).unwrap(), raw);
            let error = set_popup_enabled(previous, true).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
            assert_eq!(fs::read(path).unwrap(), saved);
            set_popup_enabled(false, true).unwrap();
            assert!(load().unwrap().popup_enabled);
        },
    );
}

#[test]
fn broken_settings_are_not_replaced() {
    in_home("broken_settings_are_not_replaced", |path| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for bytes in ["{", "{}", "[]", r#"{"popup_enabled":"false"}"#] {
            fs::write(path, bytes).unwrap();
            assert!(set_popup_enabled(true, false).is_err());
            assert_eq!(fs::read(path).unwrap(), bytes.as_bytes());
        }
        let duplicate =
            serde_json::to_string(&DEFAULT)
                .unwrap()
                .replacen('{', r#"{"popup_enabled":false,"#, 1);
        fs::write(path, &duplicate).unwrap();
        assert!(set_popup_enabled(true, false).is_err());
        assert_eq!(fs::read(path).unwrap(), duplicate.as_bytes());
        for settings in [
            Settings {
                hold_ms: 0,
                ..DEFAULT
            },
            Settings {
                browser: [10; 8],
                ..DEFAULT
            },
        ] {
            let bytes = serde_json::to_vec(&Settings {
                popup_enabled: false,
                ..settings
            })
            .unwrap();
            fs::write(path, &bytes).unwrap();
            assert!(!popup_enabled().unwrap());
            assert!(load().is_err());
            assert!(set_popup_enabled(false, true).is_err());
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    });
}

#[test]
fn symlinks_are_never_overwritten() {
    in_home("symlinks_are_never_overwritten", |path| {
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        let source = dir.join("original.json");
        let bytes = serde_json::to_vec(&DEFAULT).unwrap();
        fs::write(&source, &bytes).unwrap();
        symlink(&source, path).unwrap();
        assert!(set_popup_enabled(true, false).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read(&source).unwrap(), bytes);
        fs::remove_file(&source).unwrap();
        assert!(set_popup_enabled(true, false).is_err());
        assert!(path.is_symlink());
        assert!(!source.exists());

        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
        let other = dir.with_file_name("other");
        fs::create_dir(&other).unwrap();
        symlink(&other, dir).unwrap();
        assert!(set_popup_enabled(true, false).is_err());
        assert!(!other.join("mouse.json").exists());
    });
}
