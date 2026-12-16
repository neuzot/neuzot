use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Notify;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zbus::{Connection, interface};

use crate::backend::{PickerBackend, PickerMode, PickerOutcome, PickerRequest};
use crate::portal::edgecase_log::{audit_options, log_edgecase};
use crate::uri::{filename_from_bytes, path_to_file_uri, resolve_start_dir};

const RESPONSE_OK: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;
const RESPONSE_ERROR: u32 = 2;

struct PortalRequest {
    cancel: Arc<Notify>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl PortalRequest {
    async fn close(&self) {
        self.cancel.notify_one();
    }
}

pub struct FileChooserPortal {
    backend: Arc<dyn PickerBackend>,
}

impl FileChooserPortal {
    pub fn new(backend: Arc<dyn PickerBackend>) -> Self {
        Self { backend }
    }

    async fn run_picker(
        &self,
        conn: &Connection,
        handle: ObjectPath<'_>,
        app_id: &str,
        method: &str,
        parent_window: &str,
        req: PickerRequest,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let cancel = Arc::new(Notify::new());
        let registered = conn
            .object_server()
            .at(
                handle.clone(),
                PortalRequest {
                    cancel: Arc::clone(&cancel),
                },
            )
            .await
            .unwrap_or(false);

        let mode = req.mode;
        let start_dir_str = req.start_dir.display().to_string();
        let result = self.backend.pick(req, cancel).await;

        if registered {
            let _ = conn
                .object_server()
                .remove::<PortalRequest, _>(handle)
                .await;
        }

        match result {
            Ok(PickerOutcome::Selected(paths)) => {
                selected_response(&paths, async {
                    if mode == PickerMode::Save {
                        for p in &paths {
                            crate::store_client::queue_portal_save(conn, p).await;
                        }
                    }
                })
                .await
            }
            Ok(PickerOutcome::Cancelled) => (RESPONSE_CANCELLED, HashMap::new()),
            Err(err) => {
                log_edgecase(
                    Some(conn),
                    "picker_error",
                    app_id,
                    method,
                    json!({
                        "parent_window": parent_window,
                        "start_dir": start_dir_str,
                        "error": err,
                    }),
                );
                (RESPONSE_ERROR, HashMap::new())
            }
        }
    }
}

async fn selected_response(
    paths: &[std::path::PathBuf],
    queue: impl std::future::Future<Output = ()>,
) -> (u32, HashMap<String, OwnedValue>) {
    // One budget for all optional Store work, including proxy creation. A
    // timeout stops waiting; an already sent request can still reach Store.
    let _ = tokio::time::timeout(std::time::Duration::from_millis(200), queue).await;
    let uris: Vec<String> = paths.iter().map(|p| path_to_file_uri(p)).collect();
    let mut results = HashMap::new();
    if let Ok(val) = OwnedValue::try_from(Value::from(uris)) {
        results.insert("uris".to_string(), val);
    }
    (RESPONSE_OK, results)
}

fn opt_bool(
    conn: &Connection,
    options: &HashMap<String, OwnedValue>,
    key: &str,
    app_id: &str,
    method: &str,
) -> bool {
    let Some(v) = options.get(key) else {
        return false;
    };
    match bool::try_from(v) {
        Ok(b) => b,
        Err(_) => {
            log_edgecase(
                Some(conn),
                "parse_mismatch",
                app_id,
                method,
                json!({
                    "key": key,
                    "expected": "b",
                    "actual_signature": v.value_signature().to_string(),
                }),
            );
            false
        }
    }
}

fn opt_string(
    conn: &Connection,
    options: &HashMap<String, OwnedValue>,
    key: &str,
    app_id: &str,
    method: &str,
) -> Option<String> {
    let v = options.get(key)?;
    match <&str>::try_from(v) {
        Ok(s) => Some(s.to_string()),
        Err(_) => {
            log_edgecase(
                Some(conn),
                "parse_mismatch",
                app_id,
                method,
                json!({
                    "key": key,
                    "expected": "s",
                    "actual_signature": v.value_signature().to_string(),
                }),
            );
            None
        }
    }
}

fn opt_bytes(
    conn: &Connection,
    options: &HashMap<String, OwnedValue>,
    key: &str,
    app_id: &str,
    method: &str,
) -> Option<Vec<u8>> {
    let v = options.get(key)?;
    match Vec::<u8>::try_from(v.clone()) {
        Ok(bytes) => Some(bytes),
        Err(_) => {
            log_edgecase(
                Some(conn),
                "parse_mismatch",
                app_id,
                method,
                json!({
                    "key": key,
                    "expected": "ay",
                    "actual_signature": v.value_signature().to_string(),
                }),
            );
            None
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserPortal {
    async fn open_file(
        &self,
        #[zbus(connection)] conn: &Connection,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        audit_options(
            conn,
            app_id,
            "OpenFile",
            &options,
            &["directory", "multiple", "current_folder"],
        );
        let directory = opt_bool(conn, &options, "directory", app_id, "OpenFile");
        let multiple = opt_bool(conn, &options, "multiple", app_id, "OpenFile");
        let folder = opt_bytes(conn, &options, "current_folder", app_id, "OpenFile");
        let start_dir = resolve_start_dir(folder.as_deref(), None);

        let req = PickerRequest {
            mode: if directory {
                PickerMode::Directory
            } else {
                PickerMode::Open
            },
            title: title.to_string(),
            start_dir,
            multiple,
            default_name: None,
        };
        self.run_picker(conn, handle, app_id, "OpenFile", parent_window, req)
            .await
    }

    async fn save_file(
        &self,
        #[zbus(connection)] conn: &Connection,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        audit_options(
            conn,
            app_id,
            "SaveFile",
            &options,
            &["current_folder", "current_file", "current_name"],
        );
        let folder = opt_bytes(conn, &options, "current_folder", app_id, "SaveFile");
        let file = opt_bytes(conn, &options, "current_file", app_id, "SaveFile");
        let start_dir = resolve_start_dir(folder.as_deref(), file.as_deref());
        let default_name = opt_string(conn, &options, "current_name", app_id, "SaveFile")
            .or_else(|| filename_from_bytes(file.as_deref()));

        let req = PickerRequest {
            mode: PickerMode::Save,
            title: title.to_string(),
            start_dir,
            multiple: false,
            default_name,
        };
        self.run_picker(conn, handle, app_id, "SaveFile", parent_window, req)
            .await
    }

    async fn save_files(
        &self,
        #[zbus(connection)] conn: &Connection,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        audit_options(conn, app_id, "SaveFiles", &options, &["current_folder"]);
        let folder = opt_bytes(conn, &options, "current_folder", app_id, "SaveFiles");
        let start_dir = resolve_start_dir(folder.as_deref(), None);

        let req = PickerRequest {
            mode: PickerMode::Directory,
            title: title.to_string(),
            start_dir,
            multiple: false,
            default_name: None,
        };
        self.run_picker(conn, handle, app_id, "SaveFiles", parent_window, req)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unresponsive_store_does_not_hold_or_change_selected_uris() {
        let paths = ["/tmp/a b.txt".into(), "/tmp/c.txt".into()];
        let (code, mut results) = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            selected_response(&paths, std::future::pending()),
        )
        .await
        .expect("optional Store work held the portal response");
        assert_eq!(code, RESPONSE_OK);
        let uris = Vec::<String>::try_from(results.remove("uris").unwrap()).unwrap();
        assert_eq!(uris, ["file:///tmp/a%20b.txt", "file:///tmp/c.txt"]);
    }
}
