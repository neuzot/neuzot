use std::{
    env, fs,
    io::{BufReader, Read, Seek},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
};

use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                texture::{TextureBuffer, TextureRenderElement},
                Kind,
            },
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Logical, Rectangle, Size, Transform},
};
use tracing::warn;

pub type Background = TextureRenderElement<GlesTexture>;

pub struct Wallpaper {
    check: SyncSender<()>,
    decoded: Receiver<Option<RgbaImage>>,
    texture: Option<(TextureBuffer<GlesTexture>, (u32, u32))>,
}

fn selection(config: &Path, directory: &Path) -> Option<PathBuf> {
    if let Ok(file) = fs::File::open(config) {
        let mut name = String::new();
        file.take(4097).read_to_string(&mut name).ok()?;
        let path = PathBuf::from(name.trim_end_matches(['\r', '\n']));
        if path.is_absolute() && path.is_file() {
            return Some(path);
        }
    }
    fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|path| {
            matches!(
                ImageFormat::from_path(path),
                Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
            ) && path.is_file()
        })
        .min()
}

fn decode(input: impl Read + Seek) -> Result<RgbaImage, Box<dyn std::error::Error>> {
    let mut reader = ImageReader::new(BufReader::new(input)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    ) {
        return Err("unsupported wallpaper format".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader.decode()?.into_rgba8();
    // Smithay blends premultiplied RGBA against the desktop clear color.
    for pixel in pixels.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        if alpha != 255 {
            for c in &mut pixel.0[..3] {
                *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
            }
        }
    }
    Ok(pixels)
}

fn crop((w, h): (u32, u32), target: Size<i32, Logical>) -> Rectangle<f64, Logical> {
    let (w, h) = (w as f64, h as f64);
    let factor = (w / target.w as f64).min(h / target.h as f64);
    let width = target.w as f64 * factor;
    let height = target.h as f64 * factor;
    Rectangle::new(
        ((w - width) / 2.0, (h - height) / 2.0).into(),
        (width, height).into(),
    )
}

impl Wallpaper {
    pub fn new() -> Self {
        let (check, requests) = mpsc::sync_channel(1);
        let (send, decoded) = mpsc::sync_channel(1);
        let result = thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
                    return;
                };
                let config = env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| home.join(".config"))
                    .join("neuzot/current_wallpaper");
                let directory = home.join("Pictures/wallpapers");
                let mut previous = None;
                while requests.recv().is_ok() {
                    let current = selection(&config, &directory).and_then(|path| {
                        let meta = fs::metadata(&path).ok()?;
                        Some((path, meta.modified().ok()?, meta.len()))
                    });
                    if previous == current {
                        continue;
                    }
                    previous = current;
                    let image = previous.as_ref().and_then(|(path, _, len)| {
                        if *len > 64 * 1024 * 1024 {
                            warn!("Wallpaper file exceeds 64 MiB");
                            return None;
                        }
                        match std::panic::catch_unwind(|| decode(fs::File::open(path)?)) {
                            Ok(Ok(pixels)) => Some(pixels),
                            Ok(Err(err)) => {
                                warn!(%err, "Wallpaper decode failed");
                                None
                            }
                            Err(_) => {
                                warn!("Wallpaper decoder panicked");
                                None
                            }
                        }
                    });
                    if send.send(image).is_err() {
                        break;
                    }
                }
            });
        if let Err(err) = result {
            warn!(%err, "Wallpaper worker unavailable");
        }
        let wallpaper = Self {
            check,
            decoded,
            texture: None,
        };
        wallpaper.poll();
        wallpaper
    }

    pub fn poll(&self) {
        let _ = self.check.try_send(());
    }

    pub fn upload(&mut self, renderer: &mut GlesRenderer) {
        let Ok(image) = self.decoded.try_recv() else {
            return;
        };
        self.texture = image.and_then(|image| {
            let (w, h) = image.dimensions();
            TextureBuffer::from_memory(
                renderer,
                image.as_raw(),
                Fourcc::Abgr8888,
                (w as i32, h as i32),
                false,
                1,
                Transform::Normal,
                None,
            )
            .map_err(|err| warn!(%err, "Wallpaper texture upload failed"))
            .ok()
            .map(|texture| (texture, (w, h)))
        });
    }

    pub fn element(&self, size: Size<i32, Logical>) -> Option<Background> {
        let (texture, dimensions) = self.texture.as_ref()?;
        if size.w <= 0 || size.h <= 0 {
            return None;
        }
        Some(TextureRenderElement::from_texture_buffer(
            (0.0, 0.0),
            texture,
            None,
            Some(crop(*dimensions, size)),
            Some(size),
            Kind::Unspecified,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn fill_crops_without_stretching() {
        let portrait = crop((1920, 1080), (600, 1080).into());
        assert_eq!(
            portrait,
            Rectangle::new((660., 0.).into(), (600., 1080.).into())
        );
        let wide = crop((800, 800), (1600, 900).into());
        assert_eq!(wide, Rectangle::new((0., 175.).into(), (800., 450.).into()));
    }

    #[test]
    fn decodes_supported_images_and_rejects_corruption() {
        let image = image::RgbImage::from_pixel(4, 3, image::Rgb([20, 30, 40]));
        for format in [ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Png] {
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, format).unwrap();
            bytes.set_position(0);
            assert_eq!(decode(bytes).unwrap().dimensions(), (4, 3));
        }
        assert!(decode(Cursor::new(b"broken")).is_err());
    }
}
