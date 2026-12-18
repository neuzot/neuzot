use std::sync::Arc;
use tokio::sync::Mutex;
use zbus::{fdo, interface, zvariant::OwnedFd};

use crate::db::{MissingDestination, StoreDb};

pub struct NeuzotStoreService {
    db: Arc<Mutex<StoreDb>>,
    save_queue: Mutex<()>,
    desktop: crate::desktop::Desktop,
}

impl NeuzotStoreService {
    pub fn new(db: Arc<Mutex<StoreDb>>) -> Self {
        Self {
            db,
            save_queue: Mutex::new(()),
            desktop: crate::desktop::Desktop::new(),
        }
    }
}

#[interface(name = "org.neuzot.Store")]
impl NeuzotStoreService {
    async fn subscribe_desktop(&self, topic: &str, sources: Vec<OwnedFd>) -> fdo::Result<OwnedFd> {
        self.desktop.subscribe(topic, sources)
    }

    async fn refresh_desktop_devices(&self) {
        self.desktop.refresh_devices();
    }

    async fn list_spaces(&self) -> String {
        let db = self.db.lock().await;
        match db.list_spaces() {
            Ok(list) => serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string()),
            Err(_) => "[]".to_string(),
        }
    }

    async fn create_space(&self, name: &str, intent: &str) -> fdo::Result<String> {
        let db = self.db.lock().await;
        let space = db.create_space(name, intent).map_err(fdo::Error::Failed)?;
        serde_json::to_string(&space).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    async fn list_objects(&self, space: &str, limit: u32) -> String {
        let db = self.db.lock().await;
        let filter = if space.trim().is_empty() {
            None
        } else {
            Some(space)
        };
        match db.list_objects(filter, limit as usize) {
            Ok(list) => serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string()),
            Err(_) => "[]".to_string(),
        }
    }

    async fn search(&self, query: &str, limit: u32) -> String {
        let db = self.db.lock().await;
        match db.search(query, limit as usize) {
            Ok(list) => serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string()),
            Err(_) => "[]".to_string(),
        }
    }

    async fn queue_portal_save(&self, backing_path: &str) -> fdo::Result<()> {
        // Serialize only queue requests, never Store reads. A timed-out
        // blocking probe can finish later but cannot enqueue or hold the DB.
        static PROBES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
        tokio::time::timeout(std::time::Duration::from_millis(150), async {
            let _queue = self.save_queue.lock().await;
            let space = self
                .db
                .lock()
                .await
                .get_active_space()
                .map_err(fdo::Error::Failed)?;
            let Ok(permit) = PROBES.try_acquire() else {
                return Ok(());
            };
            let path = backing_path.to_owned();
            let dest = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                MissingDestination::probe(path)
            })
            .await
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
            if let Some(dest) = dest {
                self.db
                    .lock()
                    .await
                    .queue_portal_save(dest, &space)
                    .map_err(fdo::Error::Failed)?;
            }
            Ok(())
        })
        .await
        .unwrap_or(Ok(()))
    }

    async fn register_object(
        &self,
        title: &str,
        backing_path: &str,
        mime_type: &str,
        tags: Vec<String>,
        space: &str,
    ) -> fdo::Result<String> {
        let db = self.db.lock().await;
        let obj = db
            .upsert_object(title, backing_path, mime_type, &tags, space)
            .map_err(fdo::Error::Failed)?;
        serde_json::to_string(&obj).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    async fn mirror_object(&self, object_id: i64, space: &str) -> fdo::Result<()> {
        let db = self.db.lock().await;
        db.mirror_object(object_id, space)
            .map_err(fdo::Error::Failed)
    }

    async fn touch_object(&self, object_id: i64) -> fdo::Result<()> {
        let db = self.db.lock().await;
        db.touch_object(object_id).map_err(fdo::Error::Failed)
    }

    async fn get_active_space(&self) -> String {
        let db = self.db.lock().await;
        db.get_active_space()
            .unwrap_or_else(|_| "Inbox".to_string())
    }

    async fn set_active_space(&self, name: &str) -> fdo::Result<String> {
        let db = self.db.lock().await;
        db.set_active_space(name).map_err(fdo::Error::Failed)
    }

    async fn garbage_collect(&self) -> fdo::Result<u32> {
        let db = self.db.lock().await;
        db.gc_missing_objects()
            .map(|n| n as u32)
            .map_err(fdo::Error::Failed)
    }

    async fn list_flows(&self, space: &str) -> String {
        let db = self.db.lock().await;
        let filter = if space.trim().is_empty() {
            None
        } else {
            Some(space)
        };
        match db.list_flows(filter) {
            Ok(list) => serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string()),
            Err(_) => "[]".to_string(),
        }
    }

    async fn create_flow(
        &self,
        space: &str,
        name: &str,
        description: &str,
        commands_json: &str,
    ) -> fdo::Result<String> {
        let cmds: Vec<String> = serde_json::from_str(commands_json).unwrap_or_default();
        let db = self.db.lock().await;
        let flow = db
            .create_flow(space, name, description, &cmds)
            .map_err(fdo::Error::Failed)?;
        serde_json::to_string(&flow).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    async fn delete_flow(&self, flow_id: i64) -> fdo::Result<bool> {
        let db = self.db.lock().await;
        db.delete_flow(flow_id).map_err(fdo::Error::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn desktop_query_matches_the_first_subscribed_value() {
        use neuzot_proto::{BUS_STORE, PATH_STORE};
        use neuzot_shell_common::desktop::{self, Appearance};

        // Give the public session client its own bus without modifying the
        // environment of other tests or inheriting any user settings.
        const CHILD: &str = "NEUZOT_PRIVATE_VIEW_TEST";
        if std::env::var_os(CHILD).is_none() {
            let run = std::process::Command::new("dbus-run-session")
                .arg("--")
                .arg(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(std::thread::current().name().unwrap())
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", "/dev/null")
                .env("GSETTINGS_BACKEND", "memory")
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(run.success());
            return;
        }
        assert_eq!(std::env::var("HOME").as_deref(), Ok("/dev/null"));
        let db = Arc::new(Mutex::new(StoreDb::open_in_memory().unwrap()));
        let _server = zbus::connection::Builder::session()
            .unwrap()
            .name(BUS_STORE)
            .unwrap()
            .serve_at(PATH_STORE, NeuzotStoreService::new(Arc::clone(&db)))
            .unwrap()
            .build()
            .await
            .unwrap();
        // Neither path can depend on the persistent Store database.
        let _held = db.lock().await;
        let queried = desktop::query::<Appearance>().await.unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let _view = desktop::subscribe(move |value: Appearance| tx.try_send(value).is_ok());
        let received = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
        assert_eq!(received, Some(queried));
    }

    #[test]
    fn blocked_probe_releases_db_and_cannot_enqueue_after_timeout() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        let db = Arc::new(Mutex::new(StoreDb::open_in_memory().unwrap()));
        let service = NeuzotStoreService::new(Arc::clone(&db));
        let path = std::env::temp_dir().join(format!("store-timeout-{}", std::process::id()));
        runtime.block_on(async {
            // Occupy the only blocking worker instead of using a real slow mount.
            let (release, held) = std::sync::mpsc::channel();
            let worker =
                tokio::task::spawn_blocking(move || held.recv_timeout(Duration::from_secs(3)));
            let request = service.queue_portal_save(path.to_str().unwrap());
            tokio::pin!(request);
            tokio::select! {
                biased;
                _ = &mut request => panic!("probe should be pending"),
                _ = std::future::ready(()) => {}
            }
            assert!(db.try_lock().is_ok(), "probe retained the DB lock");
            tokio::time::timeout(Duration::from_secs(2), request)
                .await
                .unwrap()
                .unwrap();
            release.send(()).unwrap();
            worker.await.unwrap().unwrap();
        });
        // Wait for any detached probe to return before checking for side effects.
        drop(runtime);
        std::fs::write(&path, "not associated with this request").unwrap();
        StoreDb::observe_portal_saves(|| db.blocking_lock()).unwrap();
        assert!(
            db.blocking_lock()
                .list_objects(None, 10)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_file(path).unwrap();
    }
}
