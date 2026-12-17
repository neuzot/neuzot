//! A transient layer-shell client. The notification service never waits for the compositor.
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cosmic_text::{
    Align, Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping, SwashCache,
};
use neuzot_shell_common::{
    paths,
    theme::{ThemeMode, parse_css_color, saved_appearance},
};
use neuzot_ui::{Color, ThemeTokens, UiLanguage};
use rustix::fs::{MemfdFlags, memfd_create};
use tiny_skia::{Paint, PathBuilder, Pixmap, Rect, Transform};
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;
use tokio::time::{sleep, sleep_until, timeout};
use wayland_client::backend::WaylandError;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as layer,
};

use crate::sink::{Content, Frame};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 56;
const TOP: i32 = 16;
type Frames = watch::Receiver<Option<Frame>>;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn start(rx: Frames) {
    let runtime = tokio::runtime::Handle::current();
    if let Err(error) = std::thread::Builder::new()
        .name("notify-display".into())
        .spawn(move || runtime.block_on(worker(rx)))
    {
        eprintln!("[neuzot-notify] display worker: {error}");
    }
}

fn latest(rx: &mut Frames) -> Option<Frame> {
    rx.borrow_and_update()
        .clone()
        .filter(|f| f.until > Instant::now())
}

async fn worker(mut rx: Frames) {
    let mut fonts = FontSystem::new();
    while rx.has_changed().is_ok() {
        if latest(&mut rx).is_none() {
            if rx.changed().await.is_err() {
                return;
            }
            continue;
        }
        let mut delay = Duration::from_millis(100);
        loop {
            match present(&mut rx, &mut fonts).await {
                Ok(()) => break,
                Err(error) if delay == Duration::from_millis(100) => {
                    eprintln!("[neuzot-notify] display unavailable: {error}");
                }
                Err(_) => {}
            }
            sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(1));
            if rx.has_changed().is_err() || latest(&mut rx).is_none() {
                break;
            }
        }
    }
}

#[derive(Default)]
struct Overlay {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<shell::ZwlrLayerShellV1>,
    configured: bool,
    closed: bool,
    scale: Option<u32>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Overlay {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(6), qh, ()))
                }
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "zwlr_layer_shell_v1" => state.shell = Some(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for Overlay {
    fn event(
        state: &mut Self,
        surface: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::PreferredBufferScale { factor } = event {
            let scale = factor.clamp(1, 8);
            state.scale = Some(scale as u32);
            surface.set_buffer_scale(scale);
        }
    }
}

impl Dispatch<layer::ZwlrLayerSurfaceV1, ()> for Overlay {
    fn event(
        state: &mut Self,
        role: &layer::ZwlrLayerSurfaceV1,
        event: layer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            layer::Event::Configure { serial, .. } => {
                role.ack_configure(serial);
                state.configured = true;
            }
            layer::Event::Closed => state.closed = true,
            _ => {}
        }
    }
}

delegate_noop!(Overlay: ignore wl_compositor::WlCompositor);
delegate_noop!(Overlay: ignore wl_region::WlRegion);
delegate_noop!(Overlay: ignore shell::ZwlrLayerShellV1);
delegate_noop!(Overlay: ignore wl_shm::WlShm);
delegate_noop!(Overlay: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Overlay: ignore wl_buffer::WlBuffer);

struct Client {
    queue: EventQueue<Overlay>,
    socket: AsyncFd<std::os::fd::OwnedFd>,
    state: Overlay,
    surface: wl_surface::WlSurface,
    shm: wl_shm::WlShm,
    attached: Option<wl_buffer::WlBuffer>,
}

// Never block in a registry roundtrip or wait indefinitely for initial configure.
async fn dispatch(
    queue: &mut EventQueue<Overlay>,
    socket: &AsyncFd<std::os::fd::OwnedFd>,
    state: &mut Overlay,
) -> Result<()> {
    queue.flush()?;
    if let Some(read) = queue.prepare_read() {
        let mut ready = socket.readable().await?;
        match read.read() {
            Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {
                ready.clear_ready()
            }
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
    }
    queue.dispatch_pending(state)?;
    if state.closed {
        return Err("overlay closed".into());
    }
    Ok(())
}

impl Client {
    async fn open() -> Result<Self> {
        let mut path =
            PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").ok_or("no WAYLAND_DISPLAY")?);
        if !path.is_absolute() {
            path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("no XDG_RUNTIME_DIR")?)
                .join(path);
        }
        let stream = tokio::net::UnixStream::connect(path).await?;
        let connection = Connection::from_socket(stream.into_std()?)?;
        let fd = connection.as_fd().try_clone_to_owned()?;
        // SAFETY: AsyncFd exclusively owns this duplicate until deregistration.
        let socket = unsafe { AsyncFd::register(fd) }?;
        let mut queue = connection.new_event_queue();
        let qh = queue.handle();
        connection.display().get_registry(&qh, ());
        let mut state = Overlay::default();
        let (compositor, shell, shm) = loop {
            dispatch(&mut queue, &socket, &mut state).await?;
            if let (Some(c), Some(s), Some(m)) = (&state.compositor, &state.shell, &state.shm) {
                break (c, s, m.clone());
            }
        };
        let surface = compositor.create_surface(&qh, ());
        let empty = compositor.create_region(&qh, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        let role = shell.get_layer_surface(
            &surface,
            None,
            shell::Layer::Overlay,
            "neuzot-notify".into(),
            &qh,
            (),
        );
        role.set_anchor(layer::Anchor::Top);
        role.set_size(WIDTH, HEIGHT);
        role.set_margin(TOP, 0, 0, 0);
        role.set_exclusive_zone(-1);
        role.set_keyboard_interactivity(layer::KeyboardInteractivity::None);
        surface.commit();
        while !state.configured {
            dispatch(&mut queue, &socket, &mut state).await?;
        }
        Ok(Self {
            queue,
            socket,
            state,
            surface,
            shm,
            attached: None,
        })
    }

    fn show(&mut self, pixels: &[u8], rx: &Frames, until: Instant) -> Result<()> {
        // Each commit gets immutable storage, even while an earlier buffer is still in use.
        let mut file = File::from(memfd_create("neuzot-notify", MemfdFlags::CLOEXEC)?);
        file.write_all(pixels)?;
        let qh = self.queue.handle();
        let pool = self
            .shm
            .create_pool(file.as_fd(), pixels.len() as i32, &qh, ());
        let scale = self.state.scale.unwrap_or(1);
        let width = (WIDTH * scale) as i32;
        let buffer = pool.create_buffer(
            0,
            width,
            (HEIGHT * scale) as i32,
            width * 4,
            wl_shm::Format::Argb8888,
            &qh,
            (),
        );
        pool.destroy();
        // Font fallback and shaping may have outlived or been superseded by another request.
        if current(rx, until) {
            self.surface.attach(Some(&buffer), 0, 0);
            self.surface.damage(0, 0, WIDTH as i32, HEIGHT as i32);
            self.surface.commit();
            if let Some(previous) = self.attached.replace(buffer) {
                previous.destroy();
            }
        } else {
            buffer.destroy();
        }
        self.queue.flush()?;
        Ok(())
    }
}

fn current(rx: &Frames, until: Instant) -> bool {
    matches!(rx.has_changed(), Ok(false)) && until > Instant::now()
}

async fn present(rx: &mut Frames, fonts: &mut FontSystem) -> Result<()> {
    // Dropping this connection removes the layer on expiry, cancellation or any I/O error.
    let mut client = timeout(Duration::from_millis(750), Client::open()).await??;
    while let Some(frame) = latest(rx) {
        let scale = client.state.scale.unwrap_or(1);
        let saved =
            std::fs::read_to_string(paths::rice_state_file("drawer.state")).unwrap_or_default();
        let theme = appearance(&saved);
        let pixels = render(fonts, &frame.content, UiLanguage::current(), scale, &theme);
        client.show(&pixels, rx, frame.until)?;
        loop {
            tokio::select! {
                biased;
                changed = rx.changed() => {
                    if changed.is_err() { return Ok(()); }
                    break;
                }
                _ = sleep_until(frame.until.into()) => return Ok(()),
                event = dispatch(&mut client.queue, &client.socket, &mut client.state) => {
                    event?;
                    if client.state.scale.unwrap_or(1) != scale {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

fn label(content: &Content, lang: UiLanguage) -> String {
    match content {
        Content::Notification(text) if text.is_empty() => lang.pick("알림", "Notification").into(),
        Content::Notification(text) | Content::Toast(text) => text.clone(),
        Content::Volume(_, true) => lang.pick("음소거", "Muted").into(),
        Content::Volume(value, false) => format!("{} {value}%", lang.pick("음량", "Volume")),
        Content::Brightness(value) => format!("{} {value}%", lang.pick("밝기", "Brightness")),
        Content::AudioUnknown(true) => lang
            .pick("마이크 상태 확인 불가", "Microphone state unknown")
            .into(),
        Content::AudioUnknown(false) => lang.pick("음량 확인 불가", "Volume unavailable").into(),
        Content::BrightnessUnknown => lang.pick("밝기 확인 불가", "Brightness unavailable").into(),
        Content::Microphone(true) => lang.pick("마이크 음소거", "Microphone muted").into(),
        Content::Microphone(false) => lang.pick("마이크 켜짐", "Microphone on").into(),
        Content::Copy => "✓".into(),
        Content::Korean => lang.pick("한국어", "Korean").into(),
        Content::English => lang.pick("영어", "English").into(),
    }
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba(color.r, color.g, color.b, color.a).unwrap());
    paint
}

fn appearance(saved: &str) -> ThemeTokens {
    let fields: Vec<_> = saved.split_whitespace().collect();
    let (mode, accent) = saved_appearance(&fields);
    let mut theme = if mode == ThemeMode::Light {
        ThemeTokens::liquid_glass_light()
    } else {
        ThemeTokens::liquid_glass_dark()
    };
    if let Some(hex) = accent.filter(|hex| hex.is_ascii())
        && let Some((r, g, b, _)) = parse_css_color(&hex)
    {
        theme.accent = Color::from_hex(u32::from_be_bytes([0, r, g, b]), 1.0);
    }
    theme
}

fn render(
    fonts: &mut FontSystem,
    content: &Content,
    lang: UiLanguage,
    scale: u32,
    theme: &ThemeTokens,
) -> Vec<u8> {
    let mut image = Pixmap::new(WIDTH * scale, HEIGHT * scale).unwrap();
    let s = scale as f32;
    let (w, h, r) = (
        image.width() as f32,
        image.height() as f32,
        theme.radius_md * s,
    );
    let mut path = PathBuilder::new();
    path.move_to(r, 0.0);
    path.line_to(w - r, 0.0);
    path.quad_to(w, 0.0, w, r);
    path.line_to(w, h - r);
    path.quad_to(w, h, w - r, h);
    path.line_to(r, h);
    path.quad_to(0.0, h, 0.0, h - r);
    path.line_to(0.0, r);
    path.quad_to(0.0, 0.0, r, 0.0);
    path.close();
    let path = path.finish().unwrap();
    let identity = Transform::identity();
    image.fill_path(
        &path,
        &paint(theme.surface_elevated),
        Default::default(),
        identity,
        None,
    );
    let stroke = tiny_skia::Stroke {
        width: s,
        ..Default::default()
    };
    image.stroke_path(&path, &paint(theme.border_subtle), &stroke, identity, None);

    let pad = theme.space_lg * s;
    let width = w - 2.0 * pad;
    let level = match content {
        Content::Volume(_, true) => Some(0),
        Content::Volume(v, false) | Content::Brightness(v) => Some(*v),
        _ => None,
    };
    if let Some(level) = level {
        let mut bar = |length, color| {
            if let Some(rect) = Rect::from_xywh(pad, h - pad, length, theme.space_sm * s) {
                image.fill_rect(rect, &paint(color), identity, None);
            }
        };
        bar(width, theme.border_subtle);
        bar(width * f32::from(level.min(100)) / 100.0, theme.accent);
    }

    let (size, line) = if *content == Content::Copy {
        (22.0, 28.0)
    } else {
        (14.0, 20.0)
    };
    let mut text = Buffer::new(fonts, Metrics::new(size * s, line * s));
    text.set_size(Some(width), Some(40.0 * s));
    text.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(2)));
    text.set_text(
        &label(content, lang),
        &Attrs::new(),
        Shaping::Advanced,
        Some(Align::Center),
    );
    text.shape_until_scroll(fonts, false);
    let y0 = if level.is_some() {
        10.0 * s
    } else {
        (h - text.layout_runs().count() as f32 * line * s) * 0.5
    };
    let fg = match content {
        Content::Copy if theme.text_primary.r > 0.5 => Color::from_hex(0xFFE066, 1.0),
        Content::Volume(_, true)
        | Content::Microphone(true)
        | Content::AudioUnknown(_)
        | Content::BrightnessUnknown => theme.danger,
        _ => theme.text_primary,
    };
    let channel = |v: f32| (v * 255.0).round() as u8;
    let color = cosmic_text::Color::rgb(channel(fg.r), channel(fg.g), channel(fg.b));
    text.draw(fonts, &mut SwashCache::new(), color, |x, y, dx, dy, c| {
        if let Some(rect) = Rect::from_xywh(x as f32 + pad, y as f32 + y0, dx as f32, dy as f32) {
            let mut ink = Paint::default();
            ink.set_color_rgba8(c.r(), c.g(), c.b(), c.a());
            image.fill_rect(rect, &ink, identity, None);
        }
    });
    // tiny-skia stores premultiplied RGBA; wl_shm ARGB8888 is native endian.
    let mut bytes = image.take();
    for p in bytes.as_chunks_mut::<4>().0 {
        let argb = u32::from_be_bytes([p[3], p[0], p[1], p[2]]);
        p.copy_from_slice(&argb.to_ne_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use UiLanguage::{En, Ko};

    #[test]
    fn respects_saved_light_mode_and_accent_without_a_running_drawer() {
        let theme = appearance("14 440 0 light #127ab0 right");
        assert_eq!(
            theme.text_primary,
            ThemeTokens::liquid_glass_light().text_primary
        );
        assert_eq!(theme.accent, Color::from_hex(0x127ab0, 1.0));
        assert_eq!(
            appearance("").accent,
            ThemeTokens::liquid_glass_dark().accent
        );
    }

    #[test]
    fn labels_follow_language_at_presentation_without_translating_app_text() {
        for (content, ko, en) in [
            (Content::Notification(String::new()), "알림", "Notification"),
            (Content::Volume(40, true), "음소거", "Muted"),
            (Content::Volume(40, false), "음량 40%", "Volume 40%"),
            (Content::Brightness(80), "밝기 80%", "Brightness 80%"),
            (Content::Copy, "✓", "✓"),
            (Content::Korean, "한국어", "Korean"),
            (Content::English, "영어", "English"),
            (Content::Toast("한 A".into()), "한 A", "한 A"),
            (Content::Notification("한 A".into()), "한 A", "한 A"),
        ] {
            assert_eq!(label(&content, Ko), ko);
            assert_eq!(label(&content, En), en);
            assert_eq!(label(&content, Ko), ko);
        }
    }

    #[test]
    fn replacement_cancellation_expiry_and_shutdown_invalidate_pending_draws() {
        let until = Instant::now() + Duration::from_secs(60);
        let frame = Frame {
            content: Content::Copy,
            until,
        };
        let (tx, mut rx) = watch::channel(Some(frame.clone()));
        assert_eq!(latest(&mut rx), Some(frame));
        assert!(current(&rx, until));
        let newer = Frame {
            content: Content::Brightness(60),
            until,
        };
        tx.send(Some(newer.clone())).unwrap();
        assert!(!current(&rx, until));
        assert_eq!(latest(&mut rx), Some(newer));
        tx.send(None).unwrap();
        assert!(!current(&rx, until));
        assert_eq!(latest(&mut rx), None);
        tx.send(Some(Frame {
            content: Content::Copy,
            until: Instant::now(),
        }))
        .unwrap();
        assert_eq!(latest(&mut rx), None);
        assert!(!current(&rx, Instant::now()));
        drop(tx);
        assert!(!current(&rx, until));
    }
}
