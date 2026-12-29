use super::*;
use crate::services::file_preview::{Request, channel};
use std::sync::mpsc;

#[test]
fn superseded_child_is_reaped_and_next_selection_is_retained() {
    let (sender, rx) = mpsc::channel();
    let (tx, _events) = channel::sync_channel(1);
    let mut job = Job {
        serial: 8,
        rx: &rx,
        tx: &tx,
        next: None,
        playing: true,
    };
    let file = File::open("/dev/null").unwrap();
    let mut child = Decoder::start(&file, "/usr/bin/sleep", &["30"]).unwrap();
    let pid = child.0.id();
    let load = Request::Load {
        serial: 9,
        path: "/tmp".into(),
        page: 1,
        show_hidden: false,
    };
    sender.send(load.clone()).unwrap();
    assert_eq!(
        child.read(&mut job, &mut [0], Instant::now() + TIMEOUT),
        Err(Error::Unavailable)
    );
    drop(child);
    assert_eq!(job.next, Some(load));
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
}

#[test]
fn decoder_reads_the_pinned_file_and_limits_output() {
    let (_sender, rx) = mpsc::channel();
    let (tx, _events) = channel::sync_channel(1);
    let mut job = Job {
        serial: 1,
        rx: &rx,
        tx: &tx,
        next: None,
        playing: false,
    };
    let tmp = super::super::tests::TempDir::new();
    let path = tmp.0.join("-some image[1].png");
    {
        let encoder = png::Encoder::new(File::create(&path).unwrap(), 2, 1);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[0, 255])
            .unwrap();
    }
    let mut file = File::open(&path).unwrap();
    let mut prefix = [0; 8];
    file.read_exact(&mut prefix).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"replacement").unwrap();
    let image = raster(&mut job, &file, "/usr/bin/cat", &[INPUT]).unwrap();
    assert_eq!((image.width(), image.height()), (2, 1));
    assert_eq!(
        capture(&mut job, &file, "/usr/bin/cat", &[INPUT], 1),
        Err(Error::TooLarge)
    );
}
