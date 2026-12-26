//! One-time import. Run with cargo run -p neuzot-pingdial --example import-mouse.
//! Add -- --apply to write the proposed user overrides. No daemon calls this.

use std::{env, fs, io};

use neuzot_bindings::settings as bindings;
use neuzot_config::{Resolved, Roots};
use neuzot_pingdial::settings as dial;
use neuzot_translate_popup::legacy;
use serde_json::Value;

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let apply = match (args.next(), args.next()) {
        (None, None) => false,
        (Some(flag), None) if flag == "--apply" => true,
        _ => return Err(io::Error::other("usage: import-mouse [--apply]")),
    };

    let count = import(&Roots::installed()?, legacy::load_existing()?, apply)?;
    match (apply, count) {
        (_, 0) => println!("이관할 변경 사항이 없습니다."),
        (false, _) => println!("{count}개 변경 예정입니다. 저장하려면 --apply를 사용하세요."),
        (true, _) => println!("{count}개 설정을 이관했습니다."),
    }
    Ok(())
}

fn load(roots: &Roots, relative: &str) -> io::Result<Resolved> {
    let destination = roots.user.join(relative);
    for path in destination
        .ancestors()
        .take_while(|p| p.starts_with(&roots.user))
    {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_symlink() => {
                return Err(io::Error::other(format!(
                    "{} unexpected symlink",
                    path.display()
                )));
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let current = roots.load(relative, None);
    if !current.issues.is_empty() {
        return Err(io::Error::other(current.issues.join("\n")));
    }
    Ok(current)
}

fn import(roots: &Roots, source: Option<legacy::Settings>, apply: bool) -> io::Result<usize> {
    let Some(old) = source else { return Ok(0) };
    let mouse = load(roots, bindings::RELATIVE_PATH)?;
    let pingdial = load(roots, dial::RELATIVE_PATH)?;
    let mouse_values: Vec<(String, Value)> = vec![
        ("dial_enabled".into(), old.dial_enabled.into()),
        ("open_px".into(), old.open_px.into()),
        ("hold_ms".into(), old.hold_ms.into()),
        ("side_ms".into(), old.side_ms.into()),
    ];
    let mut dial_values = vec![("dead_px".to_owned(), Value::from(old.dead_px))];
    for (direction, index) in dial::DIR_KEYS.into_iter().zip(old.browser) {
        let id = dial::LEGACY_BROWSER_IDS.get(index).ok_or_else(|| {
            io::Error::other(format!(
                "mouse.json [browser.{direction}] unknown command number"
            ))
        })?;
        dial_values.push((format!("browser.{direction}"), Value::from(*id)));
    }

    // Preflight both owners before the first write. Existing pins survive even
    // when they equal an inherited value. With no user key, get() is OS + Host.
    let mut edits = Vec::new();
    for (relative, current, desired, valid_command) in [
        (
            bindings::RELATIVE_PATH,
            &mouse,
            mouse_values,
            bindings::valid_command as fn(&str, &str) -> bool,
        ),
        (
            dial::RELATIVE_PATH,
            &pingdial,
            dial_values,
            dial::valid_command,
        ),
    ] {
        let path = roots.user.join(relative);
        for (key, value) in desired {
            if !current
                .schema()
                .get(&key)
                .is_some_and(|field| field.accepts(&value))
                || value.as_str().is_some_and(|id| !valid_command(&key, id))
            {
                return Err(io::Error::other(format!(
                    "{} [{key}] incompatible definition",
                    roots.os.join(relative).display()
                )));
            }
            if let Some(existing) = current.user_value(&key) {
                if existing != &value {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        format!(
                            "{} [{key}] conflicts with existing user setting",
                            path.display()
                        ),
                    ));
                }
                continue;
            }
            // A deliberate opt-out must survive a later Host or OS change.
            if current.get(&key) == Some(&value) && !(key == "dial_enabled" && !old.dial_enabled) {
                continue;
            }
            edits.push((relative, current, key, value, valid_command));
        }
    }

    let count = edits.len();
    for (relative, current, key, value, valid_command) in edits {
        println!("{} [{key}] = {value}", roots.user.join(relative).display());
        if apply {
            // Compare the same key again under the owner's write lock. If an
            // edit races this import, already applied keys are safe to rerun.
            roots.update_user(relative, current, &key, Some(value), valid_command)?;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn fixture(check: impl FnOnce(&Roots)) {
        let dir = env::temp_dir().join(format!(
            "mouse-import-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let roots = Roots {
            os: dir.join("os"),
            host: dir.join("host"),
            user: dir.join("user"),
        };
        write(
            &roots.os,
            bindings::RELATIVE_PATH,
            include_str!("../../../Input/Bindings/settings/mouse.json"),
        );
        write(
            &roots.os,
            dial::RELATIVE_PATH,
            include_str!("../settings/pingdial.json"),
        );
        check(&roots);
        fs::remove_dir_all(dir).unwrap();
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn user(roots: &Roots, relative: &str) -> Value {
        serde_json::from_slice(&fs::read(roots.user.join(relative)).unwrap()).unwrap()
    }

    #[test]
    fn missing_source_or_matching_inheritance_creates_no_files() {
        fixture(|roots| {
            assert_eq!(import(roots, Some(legacy::DEFAULT), true).unwrap(), 0);
            write(&roots.host, bindings::RELATIVE_PATH, r#"{"hold_ms":300}"#);
            assert_eq!(import(roots, None, true).unwrap(), 0);
            assert!(!roots.user.exists());
        });
    }

    #[test]
    fn apply_preserves_pins_and_only_adds_differences_and_explicit_opt_out() {
        fixture(|roots| {
            write(
                &roots.host,
                bindings::RELATIVE_PATH,
                r#"{"hold_ms":300,"open_px":60,"dial_enabled":false}"#,
            );
            write(
                &roots.host,
                dial::RELATIVE_PATH,
                r#"{"browser.d":"browser.next-tab","browser.lu":false}"#,
            );
            let pinned = r#"{"side_ms":200,"side.tap":false}"#;
            write(&roots.user, bindings::RELATIVE_PATH, pinned);
            let source = Some(legacy::Settings {
                dial_enabled: false,
                popup_enabled: false,
                hold_ms: 300,
                dead_px: 40,
                browser: [8, 1, 2, 3, 4, 5, 9, 7],
                ..legacy::DEFAULT
            });
            assert_eq!(import(roots, source, false).unwrap(), 7);
            assert_eq!(
                fs::read_to_string(roots.user.join(bindings::RELATIVE_PATH)).unwrap(),
                pinned
            );
            assert!(!roots.user.join(dial::RELATIVE_PATH).exists());
            assert_eq!(import(roots, source, true).unwrap(), 7);
            assert_eq!(
                user(roots, bindings::RELATIVE_PATH),
                json!({
                    "dial_enabled":false,"open_px":47,"side_ms":200,"side.tap":false
                })
            );
            assert_eq!(
                user(roots, dial::RELATIVE_PATH),
                json!({
                    "dead_px":40, "browser.u":"translate.selection", "browser.d":"browser.fullscreen",
                    "browser.l":"translate.cursor", "browser.lu":"browser.unavailable"
                })
            );
            assert_eq!(import(roots, source, true).unwrap(), 0);
        });
    }

    #[test]
    fn conflict_in_second_file_stops_the_whole_plan() {
        fixture(|roots| {
            let pinned = r#"{"browser.r":"translate.cursor"}"#;
            write(&roots.user, dial::RELATIVE_PATH, pinned);
            let source = Some(legacy::Settings {
                dial_enabled: false,
                ..legacy::DEFAULT
            });
            assert_eq!(
                import(roots, source, true).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert_eq!(
                fs::read_to_string(roots.user.join(dial::RELATIVE_PATH)).unwrap(),
                pinned
            );
            assert!(!roots.user.join(bindings::RELATIVE_PATH).exists());
        });
    }

    #[test]
    fn unknown_command_number_is_never_guessed() {
        fixture(|roots| {
            let source = Some(legacy::Settings {
                browser: [10; 8],
                ..legacy::DEFAULT
            });
            assert!(import(roots, source, true).is_err());
            assert!(!roots.user.exists());
        });
    }
}
