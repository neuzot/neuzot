//! Off-thread RGBA images. The same allocation can be drawn at several
//! sizes without decoding, copying or hashing its pixels on the render loop.
use std::{
    fmt,
    hash::{Hash, Hasher},
    sync::{Arc, OnceLock},
};

#[derive(Clone)]
pub struct RasterImage(Arc<Pixels>);

struct Pixels {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

// The GPU decodes texture RGB from sRGB before blending. Multiplying the
// encoded bytes directly would give translucent photos dark fringes. Build
// the 64 KiB lookup table only when an image actually has transparency.
fn premultiplied_srgb() -> &'static [[u8; 256]] {
    static TABLE: OnceLock<Vec<[u8; 256]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let linear: [f32; 256] = std::array::from_fn(|i| {
            let c = i as f32 / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        (0..=255)
            .map(|a| {
                linear.map(|c| {
                    let l = c * (a as f32 / 255.);
                    let s = if l <= 0.0031308 {
                        l * 12.92
                    } else {
                        1.055 * l.powf(1. / 2.4) - 0.055
                    };
                    (255. * s).round() as u8
                })
            })
            .collect()
    })
}

impl fmt::Debug for RasterImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RasterImage")
            .field("width", &self.width())
            .field("height", &self.height())
            .finish_non_exhaustive()
    }
}

impl PartialEq for RasterImage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for RasterImage {}
impl Hash for RasterImage {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl RasterImage {
    /// Accept straight RGBA8 from a decoder and prepare it for the same
    /// premultiplied blend pipeline used for icons.
    pub fn new(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Self> {
        if !(1..=2048).contains(&width)
            || !(1..=2048).contains(&height)
            || rgba.len() != (width * height * 4) as usize
        {
            return None;
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            if pixel[3] < 255 {
                let transfer = &premultiplied_srgb()[pixel[3] as usize];
                for c in &mut pixel[..3] {
                    *c = transfer[*c as usize];
                }
            }
        }
        Some(Self(Arc::new(Pixels {
            width,
            height,
            bytes: rgba,
        })))
    }

    pub fn width(&self) -> u32 {
        self.0.width
    }
    pub fn height(&self) -> u32 {
        self.0.height
    }
    pub(super) fn pixels(&self) -> &[u8] {
        &self.0.bytes
    }

    /// Image extent in the caller's units. A zoom of one fits the viewport.
    pub fn scaled_size(&self, [w, h]: [f32; 2], zoom: f32) -> [f32; 2] {
        let (iw, ih) = (self.width() as f32, self.height() as f32);
        let scale = (w.max(0.) / iw).min(h.max(0.) / ih) * zoom.max(0.);
        [iw * scale, ih * scale]
    }

    /// Clip by adjusting texture coordinates. The texture is unchanged by
    /// zooming or panning, and no pixels spill outside the supplied box.
    pub(crate) fn placement(
        &self,
        [x, y, w, h]: [f32; 4],
        zoom: f32,
        pan: [f32; 2],
    ) -> ([f32; 4], [f32; 4]) {
        let [iw, ih] = self.scaled_size([w, h], zoom);
        let (width, height) = (iw.min(w.max(0.)), ih.min(h.max(0.)));
        let u = width / iw.max(f32::EPSILON);
        let v = height / ih.max(f32::EPSILON);
        let offset = |fraction: f32, pan: f32| (1. - fraction) * (pan.clamp(-1., 1.) + 1.) * 0.5;
        let rect = [x + (w - width) * 0.5, y + (h - height) * 0.5, width, height];
        (rect, [offset(u, pan[0]), offset(v, pan[1]), u, v])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_invalid_images_and_premultiply_in_linear_space() {
        assert!(RasterImage::new(u32::MAX, 2, vec![]).is_none());
        assert!(RasterImage::new(0, 1, vec![]).is_none());
        assert!(RasterImage::new(2, 1, vec![0; 7]).is_none());
        let image = RasterImage::new(2, 1, vec![255, 0, 0, 128, 0, 0, 255, 255]).unwrap();
        assert_eq!(image.pixels()[0], 188);
        assert_eq!(image.pixels()[3..], [128, 0, 0, 255, 255]);
        assert_eq!(image.clone(), image);
    }

    #[test]
    fn fit_and_crop_preserve_aspect_and_stay_inside_the_viewport() {
        let image = RasterImage::new(2, 1, vec![255; 8]).unwrap();
        let bounds = [20., 10., 100., 100.];
        let (rect, fit) = image.placement(bounds, 1., [0.; 2]);
        assert_eq!(rect, [20., 35., 100., 50.]);
        assert_eq!(fit, [0., 0., 1., 1.]);
        let (rect, right) = image.placement(bounds, 2., [1., 0.]);
        assert_eq!(rect, bounds);
        assert_eq!(right, [0.5, 0., 0.5, 1.]);
        let (rect, top_left) = image.placement(bounds, 4., [-1., -1.]);
        assert_eq!(rect, bounds);
        assert_eq!(top_left, [0., 0., 0.25, 0.5]);
    }
}
