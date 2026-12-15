use super::*;
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct PrivateDir(pub PathBuf);

impl PrivateDir {
    pub fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("session-{}-{nonce}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn example() -> Snapshot {
    let mut workspaces: [Workspace; WORKSPACE_COUNT] = Default::default();
    workspaces[3] = Workspace {
        column_ratio: Some(0.6),
        scroll_offset: 370,
        windows: ["org.example.Editor", "foot", "foot", "Music"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| SavedWindow {
                app_id: id.to_string(),
                focused: i == 1,
                floating: i == 0,
                floating_geo: Some([51, 95, 510, 720]),
                snap: (i == 0).then_some(Snap::Left),
                fullscreen: i == 1,
                maximized: false,
                scroll_width: Some(380),
                row_weight: 1.2,
            })
            .collect(),
    };
    Snapshot {
        version: VERSION,
        layout: LayoutMode::Scroller,
        active_workspace: 4,
        workspaces,
    }
}

#[test]
fn ids_are_metadata_only() {
    for id in [
        "",
        "..",
        "--bad",
        "a/b",
        "x;shutdown",
        "a\nb",
        "$(cmd)",
        "$HOME",
        "app\0",
        "neuzot-keyhub-prompt",
        "NEUZOT-LOCK",
        "neuzot-polkit",
    ] {
        assert!(!valid_id(id), "{id:?}");
    }
    assert!(!valid_id(&"a".repeat(256)));
    for id in [
        "org.example.Editor",
        "foot",
        "com.example.App-1_2",
        "Code OSS",
    ] {
        assert!(valid_id(id));
    }
}

#[test]
fn validate_before_applying_or_replacing_a_checkpoint() {
    let good = example();
    let encoded = serde_json::to_value(&good).unwrap();
    assert_eq!(
        serde_json::from_value::<Snapshot>(encoded.clone()).unwrap(),
        good
    );
    let mut injected = encoded;
    injected["workspaces"][3]["windows"][0]["command"] = "run-me".into();
    assert!(serde_json::from_value::<Snapshot>(injected).is_err());
    let changes: &[fn(&mut Snapshot)] = &[
        |s| s.version += 1,
        |s| s.active_workspace = 0,
        |s| s.active_workspace = WORKSPACE_COUNT + 1,
        |s| s.workspaces[3].column_ratio = Some(f32::INFINITY),
        |s| s.workspaces[3].scroll_offset = -1,
        |s| s.workspaces[3].windows[0].row_weight = f64::NAN,
        |s| s.workspaces[3].windows[0].floating_geo = Some([0, 0, -1, 0]),
        |s| s.workspaces[3].windows[0].scroll_width = Some(i32::MAX),
        |s| s.workspaces[3].windows[0].app_id = "../untrusted".into(),
        |s| s.workspaces[3].windows[0].focused = true,
        |s| s.workspaces[3].windows = vec![s.workspaces[3].windows[0].clone(); MAX_WINDOWS + 1],
    ];
    for invalidate in changes {
        let mut invalid = good.clone();
        invalidate(&mut invalid);
        assert!(invalid.validate().is_err());
    }
}

#[test]
fn arbitrary_arrival_and_duplicate_windows_consume_each_placement_once() {
    let mut plan = Plan::new(example());
    let mut ids = vec![];
    for (id, name) in [
        (20, "foot"),
        (30, "Music"),
        (21, "FOOT"),
        (10, "org.example.Editor"),
    ] {
        let slot = plan.claim(id, name).unwrap();
        assert_eq!(slot.ws, 3);
        assert_eq!(slot.window.focused, id == 20);
        let index = plan.insertion(&slot, ids.iter().copied());
        ids.insert(index, id);
    }
    assert_eq!(ids, [10, 20, 21, 30]);
    assert!(plan.claim(22, "foot").is_none());
    assert!(plan.claim(50, "Unknown").is_none());
}

#[test]
fn restart_during_restore_keeps_missing_slots_without_resurrecting_closed_ones() {
    let original = example();
    let mut plan = Plan::new(original.clone());
    let mut desktop = Workspace {
        column_ratio: Some(0.6),
        ..Default::default()
    };
    let mut arrived = plan.claim(4, "Music").unwrap().window;
    arrived.focused = true;
    desktop.windows.push(arrived);
    plan.keep_pending(3, &mut desktop, &[4]);
    assert_eq!(desktop, original.workspaces[3]);
    let mut closed = Workspace::default();
    plan.keep_pending(3, &mut closed, &[]);
    assert_eq!(closed.windows.len(), 3);
    assert!(!closed.windows.iter().any(|w| w.app_id == "Music"));
    let mut other = Workspace::default();
    plan.keep_pending(2, &mut other, &[]);
    assert!(other.windows.is_empty());
}

#[test]
fn closed_predecessors_and_new_input_survive_another_restart() {
    let mut plan = Plan::new(example());
    let _closed = plan.claim(1, "org.example.Editor").unwrap();
    let mut last = plan.claim(4, "Music").unwrap().window;
    assert!(plan.claim(4, "foot").is_none());
    last.focused = true;
    plan.preserve_input(3, 5);
    assert_eq!(plan.first_unattended_id, 5);
    let mut ws = Workspace {
        windows: vec![last],
        scroll_offset: 42,
        ..Default::default()
    };
    plan.keep_pending(3, &mut ws, &[4]);
    assert_eq!(
        ws.windows.iter().map(|w| &*w.app_id).collect::<Vec<_>>(),
        ["foot", "foot", "Music"]
    );
    assert!(ws.windows[2].focused);
    assert_eq!(ws.scroll_offset, 42);
    let late = plan.claim(2, "foot").unwrap();
    assert!(late.offset.is_none());
    assert!(!late.window.focused && !late.window.fullscreen);
}
