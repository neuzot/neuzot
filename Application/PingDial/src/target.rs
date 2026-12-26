use crate::context::{WindowContext, classify_app};
use neuzot_shell_common::comp_ipc;

fn client_context(window_id: Option<u64>, app_id: String) -> WindowContext {
    let category = classify_app(&app_id);
    WindowContext {
        window_id,
        app_id,
        category,
    }
}

fn drawer_context() -> WindowContext {
    WindowContext {
        window_id: None,
        app_id: String::new(),
        category: crate::context::AppCategory::Drawer,
    }
}

fn parse_dial_target(value: &serde_json::Value) -> Option<WindowContext> {
    match value {
        serde_json::Value::Null => Some(client_context(None, String::new())),
        serde_json::Value::String(kind) if kind == "drawer" => Some(drawer_context()),
        _ => Some(client_context(
            Some(value.get("id")?.as_u64()?),
            value.get("app_id")?.as_str()?.to_owned(),
        )),
    }
}

pub fn press_context(pressed_at_ns: u128) -> Option<WindowContext> {
    let value = comp_ipc::query_comp_json(&format!("dial-target {pressed_at_ns}"))?;
    parse_dial_target(&value)
}

#[test]
fn dial_target_preserves_client_identity_and_blocks_other_layers() {
    use crate::context::AppCategory;
    use serde_json::json;
    let ctx = parse_dial_target(&json!({"id": 12, "app_id": "firefox"})).unwrap();
    assert_eq!(
        (ctx.window_id, ctx.category),
        (Some(12), AppCategory::Browser)
    );
    assert_eq!(
        parse_dial_target(&json!("drawer")).unwrap().category,
        AppCategory::Drawer
    );
    assert!(parse_dial_target(&json!("blocked")).is_none());
    assert!(parse_dial_target(&json!({"app_id":"firefox"})).is_none());
}
