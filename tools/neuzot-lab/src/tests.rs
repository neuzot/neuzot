use super::*;

fn state() -> State {
    serde_json::from_str(
        r#"{
        "goal":"check recovery","stages":["doctor","os","quick"],"source":"v1",
        "jobs":6,"head":"abc","status":"running","attempts":[
          {"stage":"doctor","log":"a","status":"pass","exit":0,"seconds":0.1,"bytes":1},
          {"stage":"os","log":"b","status":"pass"},
          {"stage":"quick","log":"c","status":"running"}
        ]}"#,
    )
    .unwrap()
}

#[test]
fn checkpoint_recovers_after_interruption() -> Result<()> {
    let dir = tempfile::tempdir()?;
    state().save(dir.path())?;
    let mut saved: State = serde_json::from_reader(File::open(dir.path().join("state.json"))?)?;
    assert!(saved.prepare_resume("v2").is_err());
    saved.prepare_resume("v1")?;
    assert_eq!(saved.latest("os"), Some("pass"));
    assert_eq!(saved.latest("quick"), Some("interrupted"));
    Ok(())
}

#[test]
fn success_does_not_mask_earlier_failure() {
    let mut run = state();
    run.attempts[2].status = "pass".into();
    assert!(run.finished());
    run.attempts[1].status = "verification".into();
    assert!(!run.finished());
}

#[test]
fn retry_budget_counts_only_failed_attempts() {
    let mut run = state();
    for i in 1..=3 {
        run.attempts.push(
            serde_json::from_str(r#"{"stage":"doctor","status":"isolation","log":"x"}"#).unwrap(),
        );
        assert_eq!(run.exhausted("doctor"), i == 3);
    }
    assert!(!run.exhausted("quick"));
}

#[test]
fn rejects_bad_paths_and_stages() {
    assert!(validate("../other").is_err());
    assert!(validate("neuzot-comp;false").is_err());
    assert!(validate("gui").is_err());
    assert!(validate("gui-dashboard").is_err());
    assert!(checkpoint(Path::new("/tmp"), Some("../other".into())).is_err());
}

#[test]
fn graphical_evidence_checks_quick_and_drawer_stress() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("neuzot-gui-1");
    fs::create_dir(&dir)?;
    let log = "PASS quick Wayland";
    fs::write(dir.join("run.log"), log)?;
    fs::write(dir.join("exit-code"), "0")?;
    assert!(!evidence("quick", tmp.path(), log));
    fs::write(dir.join("clients.png"), b"\x89PNG\r\n\x1a\n")?;
    assert!(evidence("quick", tmp.path(), log));
    assert!(!evidence("drawer-stress", tmp.path(), log));
    let stress =
        "1280x800 pid=10\n5120x2160 pid=20\nPASS private idle lock\nPASS drawer IPC stress";
    assert!(!evidence("drawer-stress", tmp.path(), stress));
    for (width, height) in [(1280u32, 800u32), (5120, 2160)] {
        let mut header = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
        header.extend(width.to_be_bytes());
        header.extend(height.to_be_bytes());
        fs::write(dir.join(format!("drawer-{width}.png")), header)?;
    }
    assert!(!evidence("drawer-stress", tmp.path(), stress));
    fs::copy(dir.join("drawer-5120.png"), dir.join("idle-lock.png"))?;
    assert!(evidence("drawer-stress", tmp.path(), stress));
    fs::write(dir.join("exit-code"), "1")?;
    assert!(!evidence("quick", tmp.path(), log));
    Ok(())
}

#[test]
fn session_recovery_is_an_independent_stage() -> Result<()> {
    validate("session-recovery")?;
    assert!(gui::graphical("session-recovery"));
    assert!(matches!(
        Cli::try_parse_from(["lab", "clients", "--session-recovery"])?.action,
        Action::Clients {
            check: Some(quick::Check::SessionRecovery)
        }
    ));
    Ok(())
}

#[test]
fn drawer_stress_is_an_independent_stage() -> Result<()> {
    let Action::Run { stages, .. } = Cli::try_parse_from(["lab", "run", "drawer-stress"])?.action
    else {
        panic!()
    };
    assert_eq!(stages, ["drawer-stress"]);
    validate(&stages[0])?;
    assert!(validate("drawer-stress-extra").is_err());
    let flags = Cli::try_parse_from(["lab", "clients", "--drawer-stress"])?;
    assert!(matches!(
        flags.action,
        Action::Clients {
            check: Some(quick::Check::DrawerStress)
        }
    ));
    Ok(())
}

#[test]
fn extractor_gui_is_an_independent_stage() -> Result<()> {
    validate("extractor-gui")?;
    assert!(gui::graphical("extractor-gui"));
    assert!(matches!(
        Cli::try_parse_from(["lab", "clients", "--extractor-gui"])?.action,
        Action::Clients {
            check: Some(quick::Check::ExtractorGui)
        }
    ));
    Ok(())
}

#[test]
fn keyhub_gui_is_a_distinct_graphical_stage() -> Result<()> {
    validate("keyhub-gui")?;
    assert!(gui::graphical("keyhub-gui"));
    assert!(validate("keyhub-gui-extra").is_err());
    assert!(matches!(
        Cli::try_parse_from(["lab", "clients", "--keyhub-gui"])?.action,
        Action::Clients {
            check: Some(quick::Check::KeyhubGui)
        }
    ));
    assert!(matches!(
        Cli::try_parse_from(["lab", "clients"])?.action,
        Action::Clients { check: None }
    ));
    assert!(Cli::try_parse_from(["lab", "clients", "--keyhub-gui", "--drawer-stress"]).is_err());
    Ok(())
}
