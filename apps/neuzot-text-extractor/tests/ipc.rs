use neuzot_text_extractor::*;
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    time::sleep,
};
#[derive(Default, Clone)]
struct Mock {
    error: Option<Failure>,
    sensitive: bool,
    stale: bool,
    delay: bool,
    miss: bool,
    source: Option<Source>,
    window_id: Option<&'static str>,
    owner: Option<&'static str>,
    snapshots: Arc<AtomicUsize>,
    reads: Arc<AtomicUsize>,
    finished: Arc<AtomicUsize>,
}
impl Provider for Mock {
    async fn snapshot(&self, request: Request) -> Outcome<Snapshot> {
        if self.error == Some(Failure::NoTarget) {
            return Err(Failure::NoTarget);
        }
        let n = self.snapshots.fetch_add(1, SeqCst) as u64 * self.stale as u64;
        Ok(Snapshot {
            identity: Identity {
                pid: None,
                app_id: "app".into(),
                window_id: self.window_id.unwrap_or("42").into(),
            },
            sensitive: self.sensitive,
            target: if request.unit() == Unit::Selection {
                Target::Selection {
                    owner: self.owner.unwrap_or("42").into(),
                    serial: n,
                }
            } else {
                Target::Pointer {
                    global: Point { x: n as f64, y: 0. },
                    local: Point { x: 0., y: 0. },
                    scale: 1.5,
                }
            },
        })
    }
    async fn read(&self, request: Request, _: &Snapshot) -> Outcome<Content> {
        self.reads.fetch_add(1, SeqCst);
        if self.delay {
            sleep(Duration::from_millis(100)).await
        }
        self.finished.fetch_add(1, SeqCst);
        if let Some(e) = self.error {
            return Err(e);
        }
        Ok(Content {
            text: if request.unit() == Unit::Selection {
                " 원문\n"
            } else {
                "단어"
            }
            .into(),
            source: self.source.unwrap_or(Source::Atspi),
            metadata: Metadata {
                bounds: Some(Rect {
                    x: if self.miss { 1. } else { 0. },
                    y: 0.,
                    width: 10.,
                    height: 1.,
                }),
                ..Default::default()
            },
        })
    }
}
fn server(m: &Mock, ms: u64) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ipc");
    tokio::spawn(serve(
        UnixListener::bind(&path).unwrap(),
        m.clone(),
        Duration::from_millis(ms),
    ));
    (dir, path)
}

async fn pinned(path: &std::path::Path, unit: Unit, id: u64) -> Reply {
    let mut s = UnixStream::connect(path).await.unwrap();
    send(&mut s, &json!({"unit":unit, "expected_window_id":id}))
        .await
        .unwrap();
    receive(&mut s, 4096).await.unwrap()
}

#[tokio::test]
async fn wrong_window_rejected_before_read() {
    for wrong_id in ["43", "", "+42", "042", "wl-surface:42"] {
        let m = Mock {
            window_id: Some(wrong_id),
            ..Default::default()
        };
        let (_d, path) = server(&m, 500);
        for unit in [Unit::Selection, Unit::Word] {
            assert_eq!(pinned(&path, unit, 42).await.err(), Some(Failure::Stale));
        }
        assert_eq!(m.reads.load(SeqCst), 0);
    }
    let m = Mock {
        owner: Some("43"),
        ..Default::default()
    };
    let (_d, path) = server(&m, 500);
    assert_eq!(
        pinned(&path, Unit::Selection, 42).await.err(),
        Some(Failure::Stale)
    );
    assert_eq!(m.reads.load(SeqCst), 0);
}

#[tokio::test]
async fn pinned_requests_require_direct_content_and_stable_snapshots() {
    for source in [
        Source::Atspi,
        Source::Browser,
        Source::Primary,
        Source::Pty,
        Source::Ocr,
    ] {
        let m = Mock {
            source: Some(source),
            ..Default::default()
        };
        let (_d, path) = server(&m, 500);
        for unit in [Unit::Selection, Unit::Word] {
            let result = pinned(&path, unit, 42).await;
            if matches!(source, Source::Atspi | Source::Browser) {
                assert_eq!(result.unwrap().identity.window_id, "42");
            } else {
                assert_eq!(result.err(), Some(Failure::Unsupported));
            }
        }
    }
    let m = Mock {
        stale: true,
        ..Default::default()
    };
    let (_d, path) = server(&m, 500);
    for unit in [Unit::Selection, Unit::Word] {
        assert_eq!(pinned(&path, unit, 42).await.err(), Some(Failure::Stale));
    }
}

#[tokio::test]
async fn malformed_window_requests_never_downgrade_to_legacy() {
    use tokio::io::AsyncReadExt;
    let m = Mock::default();
    let (_d, path) = server(&m, 500);
    for bad in [
        json!({"unit":"word"}),
        json!({"word":null}),
        json!({"unit":"word","expected_window_id":0}),
        json!({"unit":"word","expected_window_id":null}),
        json!({"unit":"word","expected_window_id":"42"}),
        json!({"unit":"word","expected_window_id":42,"extra":true}),
    ] {
        let mut s = UnixStream::connect(&path).await.unwrap();
        send(&mut s, &bad).await.unwrap();
        assert!(s.read_u8().await.is_err());
    }
    assert_eq!(
        pinned(&path, Unit::Sentence, 42).await.err(),
        Some(Failure::Unsupported)
    );
    assert_eq!(m.snapshots.load(SeqCst), 0);
}

#[tokio::test]
async fn empty_and_forbidden_never_read() {
    for (m, e) in [
        (
            Mock {
                error: Some(Failure::NoTarget),
                ..Default::default()
            },
            Failure::NoTarget,
        ),
        (
            Mock {
                sensitive: true,
                ..Default::default()
            },
            Failure::Forbidden,
        ),
    ] {
        let (_d, path) = server(&m, 500);
        for unit in [Unit::Selection, Unit::Word] {
            assert_eq!(request(&path, unit).await.err(), Some(e))
        }
        assert_eq!(m.reads.load(SeqCst), 0)
    }
}
#[tokio::test]
async fn preserves_original_and_routes_separately() {
    let (_d, path) = server(&Mock::default(), 500);
    for u in [Unit::Selection, Unit::Word, Unit::Sentence, Unit::Paragraph] {
        let r = request(&path, u).await.unwrap();
        assert_eq!(r.unit, u);
        assert_eq!(
            r.content.text,
            if u == Unit::Selection {
                " 원문\n"
            } else {
                "단어"
            }
        );
    }
}
#[tokio::test]
async fn rejects_stale_and_nearby() {
    let (_d, path) = server(
        &Mock {
            stale: true,
            ..Default::default()
        },
        500,
    );
    for unit in [Unit::Selection, Unit::Word] {
        assert_eq!(request(&path, unit).await.err(), Some(Failure::Stale))
    }
    let (_d, path) = server(
        &Mock {
            miss: true,
            ..Default::default()
        },
        500,
    );
    assert_eq!(
        request(&path, Unit::Word).await.err(),
        Some(Failure::NoTarget)
    )
}
#[tokio::test]
async fn distinct_errors() {
    for e in [
        Failure::Unsupported,
        Failure::Extraction,
        Failure::Forbidden,
    ] {
        let (_d, path) = server(
            &Mock {
                error: Some(e),
                ..Default::default()
            },
            500,
        );
        assert_eq!(request(&path, Unit::Selection).await.err(), Some(e))
    }
}
#[tokio::test]
async fn timeout_drops_work() {
    let m = Mock {
        delay: true,
        ..Default::default()
    };
    let (_d, path) = server(&m, 10);
    assert_eq!(
        request(&path, Unit::Word).await.err(),
        Some(Failure::Timeout)
    );
    sleep(Duration::from_millis(140)).await;
    assert_eq!(m.finished.load(SeqCst), 0);
}
#[tokio::test]
async fn disconnect_cancels_in_flight() {
    let m = Mock {
        delay: true,
        ..Default::default()
    };
    let (_d, path) = server(&m, 500);
    let mut s = UnixStream::connect(path).await.unwrap();
    send(&mut s, &Unit::Word).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while m.reads.load(SeqCst) == 0 {
            tokio::task::yield_now().await
        }
    })
    .await
    .unwrap();
    drop(s);
    sleep(Duration::from_millis(140)).await;
    assert_eq!(m.finished.load(SeqCst), 0);
}
#[tokio::test]
async fn ocr_only_for_explicit_word_and_primary_only_for_selection() {
    let (_dir, path) = server(
        &Mock {
            source: Some(Source::Ocr),
            ..Default::default()
        },
        500,
    );
    for unit in [Unit::Selection, Unit::Sentence, Unit::Paragraph] {
        assert_eq!(request(&path, unit).await.err(), Some(Failure::Forbidden));
    }
    assert_eq!(
        request(&path, Unit::Word).await.unwrap().content.source,
        Source::Ocr
    );
    let (_dir, path) = server(
        &Mock {
            source: Some(Source::Primary),
            ..Default::default()
        },
        500,
    );
    assert_eq!(
        request(&path, Unit::Word).await.err(),
        Some(Failure::Unsupported)
    );
}

#[tokio::test]
async fn oversized_or_unknown_frame_does_not_reach_provider() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let m = Mock::default();
    let (_dir, path) = server(&m, 500);
    for invalid in [true, false] {
        let mut s = UnixStream::connect(&path).await.unwrap();
        if invalid {
            s.write_u32(u32::MAX).await.unwrap()
        } else {
            send(&mut s, &"unknown").await.unwrap()
        }
        assert!(s.read_u8().await.is_err())
    }
    assert_eq!(m.snapshots.load(SeqCst), 0);
    assert!(request(&path, Unit::Selection).await.is_ok());
}
