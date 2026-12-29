use super::*;

fn reply_error(sender: &str, error: &str) -> zbus::Error {
    let call = zbus::Message::method_call(wire::CATALOG_PATH, wire::SNAPSHOT)
        .unwrap()
        .build(&(wire::CATALOG_VERSION,))
        .unwrap();
    zbus::Message::error(
        &call.header(),
        format!("org.freedesktop.DBus.Error.{error}"),
    )
    .unwrap()
    .sender(sender)
    .unwrap()
    .build(&"ignored")
    .unwrap()
    .into()
}

#[test]
fn only_daemon_non_delivery_can_enable_local_catalog() {
    let daemon = "org.freedesktop.DBus";
    for error in [
        "ServiceUnknown",
        "NameHasNoOwner",
        "Spawn.ServiceNotFound",
        "Spawn.ExecFailed",
    ] {
        assert!(unavailable(&reply_error(daemon, error)), "{error}");
        assert!(!unavailable(&reply_error(":1.42", error)), "{error}");
    }
    for error in [
        "AccessDenied",
        "Spawn.PermissionsInvalid",
        "TimedOut",
        "NoReply",
        "UnknownMethod",
        "UnknownObject",
        "InvalidArgs",
        "Failed",
        "Disconnected",
    ] {
        assert!(!unavailable(&reply_error(daemon, error)), "{error}");
    }
    assert!(!unavailable(&zbus::Error::InvalidReply));
}

fn entry(id: &str) -> AppMetadata {
    AppMetadata {
        id: id.into(),
        name: "Mail".into(),
        local_name: "메일".into(),
        icon: "mail-icon".into(),
        startup_wm_class: "MailWindow".into(),
        exec_bin: "mail-client".into(),
        launchable: true,
    }
}

#[test]
fn exact_desktop_entry_wins_and_remote_launch_carries_only_its_id() {
    let catalog = Catalog {
        apps: vec![entry("org.mail"), entry("org.mail.desktop")],
        local: None,
    };
    let target = catalog
        .notification(SenderIdentity::new("org.Mail.desktop", "other"))
        .unwrap();
    let launch = target.launcher().unwrap();
    assert_eq!(launch.id, "org.mail.desktop");
    assert!(launch.local.is_none());
    assert!(target.matches_window("org.mail.desktop"));
    assert!(!target.matches_window("org.mail"));
    assert!(catalog.window_app("MailWindow").is_none());
    assert!(
        catalog
            .notification(SenderIdentity::new("", "Mail"))
            .unwrap()
            .launcher()
            .is_none()
    );
}

#[test]
fn aliases_are_for_legacy_senders_only_and_require_a_unique_program() {
    let mut catalog = Catalog {
        apps: vec![entry("org.mail")],
        local: None,
    };
    assert_eq!(
        catalog.window_app("MailWindow").unwrap().icon(),
        "mail-icon"
    );
    for alias in ["Mail", "메일", "MAILWINDOW", "mail-client"] {
        let legacy = catalog
            .notification(SenderIdentity::new("", alias))
            .unwrap();
        assert_eq!(legacy.launcher().unwrap().id, "org.mail");
        assert!(legacy.matches_window("org.mail.desktop"));
        let explicit = catalog
            .notification(SenderIdentity::new(alias, "org.mail"))
            .unwrap();
        assert!(explicit.launcher().is_none());
    }
    catalog.apps[0].launchable = false;
    let target = catalog
        .notification(SenderIdentity::new("org.mail.desktop", ""))
        .unwrap();
    assert!(target.matches_window("MailWindow"));
    assert!(target.launcher().is_none());
}

#[test]
fn local_fallback_rejects_an_unparsed_command_even_with_a_desktop_path() {
    let local = LocalCatalog(vec![AppEntry {
        id: "org.mail".into(),
        desktop_file: "/nonexistent/org.mail.desktop".into(),
        exec: "malformed".into(),
        ..Default::default()
    }]);
    assert_eq!(
        local.start("org.mail").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        local.start("missing").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn conflicting_ids_do_not_fall_through_to_a_weaker_match() {
    let catalog = Catalog {
        apps: vec![entry("Mail.desktop"), entry("mail.desktop"), entry("mail")],
        local: None,
    };
    let target = catalog
        .notification(SenderIdentity::new("Mail.desktop", "mail"))
        .unwrap();
    assert!(target.launcher().is_none());
    assert!(catalog.window_app("Mail.desktop").is_none());
}
