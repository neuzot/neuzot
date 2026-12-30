use super::*;

fn entry() -> AppEntry {
    AppEntry {
        id: "org.Mail".into(),
        name: "Mail".into(),
        local_name: "메일".into(),
        icon: "mail-icon".into(),
        startup_wm_class: "MailWindow".into(),
        desktop_file: "/private/mail.desktop".into(),
        exec: "/private/mail private".into(),
        exec_argv: vec!["/private/mail".into(), "private".into()],
        exec_bin: "mail".into(),
        ..Default::default()
    }
}

#[test]
fn snapshot_has_only_the_seven_public_fields() {
    assert_eq!(
        serde_json::to_value(AppMetadata::from(&entry())).unwrap(),
        serde_json::json!({
            "id": "org.Mail", "name": "Mail", "local_name": "메일", "icon": "mail-icon",
            "startup_wm_class": "MailWindow", "exec_bin": "mail", "launchable": true
        })
    );
}

#[test]
fn only_one_exact_id_with_a_parsed_program_may_launch() {
    let mut apps = [entry()];
    for invalid in [
        "",
        "Mail",
        "org.mail",
        "/private/mail.desktop",
        "org.Mail --option",
    ] {
        assert!(launch_target(&apps, invalid).is_err());
    }
    assert!(launch_target(&apps, "org.Mail").is_ok());
    assert!(launch_target(&[entry(), entry()], "org.Mail").is_err());
    for argv in [vec![], vec![String::new()]] {
        apps[0].exec_argv = argv;
        assert!(!AppMetadata::from(&apps[0]).launchable);
        assert!(launch_target(&apps, "org.Mail").is_err());
    }
}
