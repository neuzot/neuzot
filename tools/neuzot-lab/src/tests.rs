use super::*;

fn state() -> State {
    serde_json::from_str(
        r#"{
        "goal":"check recovery","stages":["doctor","os","gui"],"source":"v1",
        "jobs":6,"head":"abc","status":"running","attempts":[
          {"stage":"doctor","log":"a","status":"pass","exit":0,"seconds":0.1,"bytes":1},
          {"stage":"os","log":"b","status":"pass"},
          {"stage":"gui","log":"c","status":"running"}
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
    assert_eq!(saved.latest("gui"), Some("interrupted"));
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
    assert!(!run.exhausted("gui"));
}

#[test]
fn rejects_bad_paths_and_stages() {
    assert!(validate("../other").is_err());
    assert!(validate("neuzot-comp;false").is_err());
    assert!(checkpoint(Path::new("/tmp"), Some("../other".into())).is_err());
}

#[test]
fn partial_gui_cannot_pass_full_gate() -> Result<()> {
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
    assert!(!evidence("gui", tmp.path(), log));
    let lifecycle = "PASS drawer, Locus and embedded control lifecycle";
    assert!(!evidence("gui", tmp.path(), lifecycle));
    let complete = format!("PASS XWayland\n{lifecycle}");
    // Legacy lifecycle lines alone no longer prove the full desktop ran.
    assert!(!evidence("gui", tmp.path(), &complete));
    fs::write(dir.join("exit-code"), "1")?;
    assert!(!evidence("gui", tmp.path(), &complete));
    assert!(!evidence("quick", tmp.path(), log));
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
            drawer_stress: true
        }
    ));
    Ok(())
}

#[test]
fn selected_suites_resume_independently() -> Result<()> {
    let Action::Run { stages, .. } = Cli::try_parse_from([
        "lab",
        "run",
        "neuzot-drawer",
        "gui-dashboard",
        "gui-terminal",
    ])?
    .action
    else {
        panic!()
    };
    for stage in &stages {
        validate(stage)?;
    }
    for bad in [
        "gui-",
        "gui-unknown",
        "gui-dashboard/..",
        "gui;echo",
        "gui-terminal-extra",
    ] {
        assert!(validate(bad).is_err());
    }
    let mut run = state();
    run.stages = vec![
        "doctor".into(),
        "gui-dashboard".into(),
        "gui-terminal".into(),
    ];
    run.attempts[1].stage = "gui-dashboard".into();
    run.attempts[2].stage = "gui-terminal".into();
    run.prepare_resume("v1")?;
    assert_eq!(run.latest("gui-dashboard"), Some("pass"));
    assert_eq!(run.latest("gui-terminal"), Some("interrupted"));
    assert_eq!(run.latest("gui"), None);
    assert!(!run.finished());
    Ok(())
}

#[test]
fn python_crash_reporter_does_not_hide_the_gui_failure() {
    let log = "AssertionError: focus\nCan't open '/etc/abrt/plugins/python3.conf': No such file or directory";
    assert_eq!(classify("gui-locus", log), "verification");
    assert_eq!(
        classify("gui-search", "Missing agent-desktop"),
        "dependency"
    );
    assert_eq!(
        classify(
            "gui-terminal",
            "FileNotFoundError: No such file or directory"
        ),
        "dependency"
    );
}
