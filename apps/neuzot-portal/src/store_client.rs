use serde::Deserialize;

const STORE_BUS: &str = "org.neuzot.Store";
const STORE_PATH: &str = "/org/neuzot/Store";
const STORE_IFACE: &str = "org.neuzot.Store";

#[derive(Debug, Clone, Deserialize)]
pub struct SpaceInfo {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StoreObjectInfo {
    pub id: i64,
    pub title: String,
    pub backing_path: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub spaces: Vec<String>,
}

/// Blocking D-Bus client used by the synchronous TUI picker (`neuzot-portal picker`).
/// Gracefully returns empty results if `neuzot-store` is unavailable so POSIX fallback always works.
pub struct StoreClient {
    conn: zbus::blocking::Connection,
}

impl StoreClient {
    pub fn connect() -> Option<Self> {
        let conn = zbus::blocking::Connection::session().ok()?;
        Some(Self { conn })
    }

    fn proxy(&self) -> Option<zbus::blocking::Proxy<'_>> {
        zbus::blocking::Proxy::new(&self.conn, STORE_BUS, STORE_PATH, STORE_IFACE).ok()
    }

    pub fn list_spaces(&self) -> Vec<SpaceInfo> {
        let Some(p) = self.proxy() else {
            return Vec::new();
        };
        let Ok(raw) = p.call::<_, _, String>("ListSpaces", &()) else {
            return Vec::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn get_active_space(&self) -> Option<String> {
        let p = self.proxy()?;
        p.call::<_, _, String>("GetActiveSpace", &()).ok()
    }

    pub fn list_objects(&self, space: &str, limit: u32) -> Vec<StoreObjectInfo> {
        let Some(p) = self.proxy() else {
            return Vec::new();
        };
        let Ok(raw) = p.call::<_, _, String>("ListObjects", &(space, limit)) else {
            return Vec::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn search(&self, query: &str, limit: u32) -> Vec<StoreObjectInfo> {
        let Some(p) = self.proxy() else {
            return Vec::new();
        };
        let Ok(raw) = p.call::<_, _, String>("Search", &(query, limit)) else {
            return Vec::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn touch(&self, object_id: i64) {
        if let Some(p) = self.proxy() {
            let _ = p.call::<_, _, ()>("TouchObject", &(object_id,));
        }
    }
}

/// Async helper called by `FileChooserPortal::save_file` to auto-index saved files into `neuzot-store`.
pub async fn register_saved_path_async(conn: &zbus::Connection, path: &std::path::Path) {
    let Ok(proxy) = zbus::Proxy::new(conn, STORE_BUS, STORE_PATH, STORE_IFACE).await else {
        return;
    };
    let title = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let backing = path.to_string_lossy().into_owned();
    let tags: Vec<String> = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| vec![s.to_ascii_lowercase()])
        .unwrap_or_default();
    let _ = proxy
        .call::<_, _, String>(
            "RegisterObject",
            // Empty space string auto-assigns to the currently active Space in neuzot-store.
            &(title.as_str(), backing.as_str(), "application/octet-stream", tags, ""),
        )
        .await;
}

/// Best-effort async helper mirroring the local `portal-edgecases.jsonl` file into `neuzot-store`
/// so edge-case telemetry is searchable via `#edgecase` / `#portal` tags without blocking the portal
/// or losing logs when `neuzot-store` is down.
pub fn mirror_edgecase_to_store(
    conn: zbus::Connection,
    path: std::path::PathBuf,
    event: String,
    app_id: String,
) {
    tokio::spawn(async move {
        let Ok(proxy) = zbus::Proxy::new(&conn, STORE_BUS, STORE_PATH, STORE_IFACE).await else {
            return;
        };
        let backing = path.to_string_lossy().into_owned();
        let mut tags = vec![
            "edgecase".to_string(),
            "portal".to_string(),
            "telemetry".to_string(),
        ];
        if !event.is_empty() {
            tags.push(event);
        }
        if !app_id.is_empty() && app_id != "unknown" {
            tags.push(app_id);
        }
        let _ = proxy
            .call::<_, _, String>(
                "RegisterObject",
                &(
                    "neuzot-portal edgecase log",
                    backing.as_str(),
                    "application/x-ndjson",
                    tags,
                    "",
                ),
            )
            .await;
    });
}
