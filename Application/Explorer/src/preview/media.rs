//! Decoders receive a pinned regular file on stdin, never a user-controlled
//! command argument. Keep only one child alive, promptly reaping it on cancel.
use super::{Error, service::{Decoded as Content, Output as Event, Job}, wire::Frame as RasterImage};
use std::fs::File;
use std::io::{self, Read};
use std::os::{fd::AsRawFd, unix::process::CommandExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const INPUT: &str = "/proc/self/fd/0";
const TIMEOUT: Duration = Duration::from_secs(8);
const PNG_LIMIT: usize = 12 * 1024 * 1024;
const VIDEO: &[&str] = &[
    "-q",
    "filesrc",
    "location=/proc/self/fd/0",
    "!",
    "decodebin",
    "force-sw-decoders=true",
    "!",
    "videoflip",
    "video-direction=auto",
    "!",
    "videoconvert",
    "!",
    "videoscale",
    "!",
];

use super::signature::Format;

pub(super) fn load(
    job: &mut Job<'_>,
    file: &File,
    format: Format,
    size: u64,
    page: u32,
) -> Result<Content, Error> {
    match format {
        Format::Image(_) if size > 128 * 1024 * 1024 => Err(Error::TooLarge),
        Format::Pdf if size > 512 * 1024 * 1024 => Err(Error::TooLarge),
        Format::Image(coder) => {
            let source = format!("{coder}:{INPUT}[0]");
            let args = [
                "-limit",
                "thread",
                "2",
                "-limit",
                "memory",
                "256MiB",
                "-limit",
                "map",
                "256MiB",
                "-limit",
                "disk",
                "0",
                "-limit",
                "width",
                "32768",
                "-limit",
                "height",
                "32768",
                "-define",
                "jpeg:size=3200x3200",
                &source,
                "-auto-orient",
                "-thumbnail",
                "1600x1600>",
                "-colorspace",
                "sRGB",
                "-strip",
                "-define",
                "png:compression-level=1",
                "png32:-",
            ];
            raster(job, file, "/usr/bin/magick", &args).map(Content::Image)
        }
        Format::Pdf => {
            let info = capture(job, file, "/usr/bin/pdfinfo", &[INPUT], 128 * 1024)?;
            let pages = String::from_utf8_lossy(&info)
                .lines()
                .rev()
                .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<u32>().ok())
                .filter(|&pages| (1..=pages).contains(&page))
                .ok_or(Error::Failed)?;
            let page = page.to_string();
            let args = [
                "-singlefile",
                "-f",
                &page,
                "-l",
                &page,
                "-scale-to",
                "1600",
                "-png",
                INPUT,
            ];
            let image = raster(job, file, "/usr/bin/pdftoppm", &args)?;
            Ok(Content::Pdf { image, pages })
        }
        Format::Video => {
            let mut args = VIDEO.to_vec();
            args.extend([
                "video/x-raw,format=RGBA,width=[1,768],height=[1,768],pixel-aspect-ratio=1/1",
                "!",
                "pngenc",
                "snapshot=true",
                "compression-level=1",
                "!",
                "fdsink",
                "fd=1",
            ]);
            // Some installations have only the standalone thumbnail codec.
            let image = raster(job, file, "/usr/bin/gst-launch-1.0", &args).or_else(|error| {
                if !matches!(error, Error::Decoder | Error::Failed) {
                    return Err(error);
                }
                raster(
                    job,
                    file,
                    "/usr/bin/ffmpegthumbnailer",
                    &["-i", INPUT, "-s", "768", "-c", "png", "-o", "-"],
                )
            })?;
            Ok(Content::Video(image))
        }
    }
}

fn raster(
    job: &mut Job<'_>,
    file: &File,
    program: &str,
    args: &[&str],
) -> Result<RasterImage, Error> {
    let bytes = capture(job, file, program, args, PNG_LIMIT)?;
    let mut decoder = png::Decoder::new(&bytes[..]);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| Error::Failed)?;
    let (w, h) = reader.info().size();
    if w > 1600 || h > 1600 {
        return Err(Error::TooLarge);
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|_| Error::Failed)?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.into_iter().flat_map(|v| [v, v, v, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Err(Error::Failed),
    };
    RasterImage::new(w, h, rgba).ok_or(Error::Failed)
}

// GStreamer normalizes timestamps to 12 fps. Pace the pipe here, so a pause
// backpressures the decoder and resume continues at the exact next frame.
pub(super) fn play(job: &mut Job<'_>, file: &File, (w, h): (u32, u32)) -> Result<(), Error> {
    let caps = format!(
        "video/x-raw,format=RGBA,width={w},height={h},pixel-aspect-ratio=1/1,framerate=12/1"
    );
    let mut args = VIDEO.to_vec();
    args.extend(["videorate", "!", &caps, "!", "fdsink", "fd=1", "sync=false"]);
    let mut decoder = Decoder::start(file, "/usr/bin/gst-launch-1.0", &args)?;
    let mut next = Instant::now();
    let mut played = false;
    loop {
        job.wait_for_play()?;
        let until = Instant::now() + TIMEOUT;
        let mut frame = vec![0; (w * h * 4) as usize];
        let mut used = 0;
        while used < frame.len() {
            let n = decoder.read(job, &mut frame[used..], until)?;
            if n == 0 {
                if used != 0 || !played {
                    return Err(Error::Failed);
                }
                return decoder.finish(job, until);
            }
            used += n;
        }
        job.check(next.saturating_duration_since(Instant::now()))?;
        job.wait_for_play()?;
        job.send(Event::Frame(
            RasterImage::new(w, h, frame).ok_or(Error::Failed)?,
        ))?;
        next = Instant::now() + Duration::from_secs_f64(1.0 / 12.0);
        played = true;
    }
}

fn capture(
    job: &mut Job<'_>,
    file: &File,
    program: &str,
    args: &[&str],
    max: usize,
) -> Result<Vec<u8>, Error> {
    job.check(Duration::ZERO)?;
    let mut decoder = Decoder::start(file, program, args)?;
    let until = Instant::now() + TIMEOUT;
    let mut out = Vec::new();
    let mut chunk = [0; 32768];
    loop {
        let n = decoder.read(job, &mut chunk, until)?;
        if n == 0 {
            decoder.finish(job, until)?;
            return Ok(out);
        }
        if out.len() + n > max {
            return Err(Error::TooLarge);
        }
        out.extend_from_slice(&chunk[..n]);
    }
}

struct Decoder {
    child: Child,
    reaped: bool,
}

impl Decoder {
    fn start(file: &File, program: &str, args: &[&str]) -> Result<Self, Error> {
        let mut cmd = Command::new(program);
        // Each decoder starts at zero, independent of probing and previous decoders.
        let input = File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .map_err(|_| Error::Unavailable)?;
        cmd.args(args)
            .process_group(0)
            .current_dir("/")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let parent = std::process::id() as libc::pid_t;
        // SAFETY: the post-fork hook only uses syscall wrappers and errno.
        // Cap the entire helper even for malformed documents or video frames.
        unsafe {
            cmd.pre_exec(move || {
                let limit = libc::rlimit {
                    rlim_cur: 2 << 30,
                    rlim_max: 2 << 30,
                };
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                    || libc::setrlimit(libc::RLIMIT_AS, &limit) != 0
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ECHILD));
                }
                Ok(())
            });
        }
        cmd.spawn().map(|child| Self { child, reaped: false }).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Error::Decoder,
            _ => Error::Failed,
        })
    }

    fn read(&mut self, job: &mut Job<'_>, buf: &mut [u8], until: Instant) -> Result<usize, Error> {
        let out = self.child.stdout.as_mut().ok_or(Error::Failed)?;
        let mut fd = libc::pollfd {
            fd: out.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        while Instant::now() < until {
            job.check(Duration::ZERO)?;
            // SAFETY: the pipe remains open with a single reader during poll.
            let ready = unsafe { libc::poll(&mut fd, 1, 25) };
            if ready > 0 {
                return out.read(buf).map_err(|_| Error::Failed);
            }
            if ready < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Err(Error::Failed);
            }
        }
        Err(Error::Failed)
    }

    fn finish(&mut self, job: &mut Job<'_>, until: Instant) -> Result<(), Error> {
        while Instant::now() < until {
            if let Some(status) = self.child.try_wait().map_err(|_| Error::Failed)? {
                self.reaped = true;
                return if status.success() {
                    Ok(())
                } else {
                    Err(Error::Failed)
                };
            }
            job.check(Duration::from_millis(5))?;
        }
        Err(Error::Failed)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        if !self.reaped {
            // SAFETY: the unreaped child started in its own group. Its PID is
            // reserved until wait, so cancellation cannot target a later job.
            unsafe { libc::killpg(self.child.id() as libc::pid_t, libc::SIGKILL) };
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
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
}
