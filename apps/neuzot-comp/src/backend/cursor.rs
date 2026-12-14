//! Neuzot's 24px cursor set. Geometry and hotspots share one coordinate space.
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::Transform,
};
use std::{cell::RefCell, collections::HashMap, time::Instant};

type P = (f32, f32);
const N: usize = 24;
const S: usize = 4;
const W: usize = N * S;
const INK: [u8; 3] = [26, 26, 26];
const ICE: [u8; 3] = [255, 255, 255];
const ACCENT: [u8; 3] = [59, 171, 225];

struct Canvas(Vec<[u8; 3]>);
impl Canvas {
    fn paint(&mut self, color: [u8; 3], contains: impl Fn(f32, f32) -> bool) {
        for (i, c) in self.0.iter_mut().enumerate() {
            if contains(
                ((i % W) as f32 + 0.5) / S as f32,
                ((i / W) as f32 + 0.5) / S as f32,
            ) {
                *c = color;
            }
        }
    }
    fn line(&mut self, a: P, b: P, r: f32, color: [u8; 3]) {
        let (u, v) = (b.0 - a.0, b.1 - a.1);
        let len = (u * u + v * v).max(0.001);
        self.paint(color, |x, y| {
            let (x, y) = (x - a.0, y - a.1);
            let t = ((x * u + y * v) / len).clamp(0., 1.);
            (x - t * u).powi(2) + (y - t * v).powi(2) <= r * r
        })
    }
    fn strokes(&mut self, lines: &[(P, P)]) {
        for (r, c) in [(2.1, ICE), (1., INK)] {
            for &(a, b) in lines {
                self.line(a, b, r, c);
            }
        }
    }
    fn shape(&mut self, points: &[P]) {
        self.rounded_shape(points, 0.76);
    }
    fn rounded_shape(&mut self, points: &[P], radius: f32) {
        let edges = points.iter().zip(points.iter().cycle().skip(1));
        // Draw the outline first to round corners without thinning the fill.
        for (&a, &b) in edges.clone() {
            self.line(a, b, radius + 1.09, ICE);
        }
        self.paint(INK, |x, y| {
            let mut inside = false;
            for (&(a, b), &(c, d)) in edges.clone() {
                if (b > y) != (d > y) && x < a + (y - b) * (c - a) / (d - b) {
                    inside = !inside;
                }
            }
            inside
        });
        for (&a, &b) in edges {
            self.line(a, b, radius, INK);
        }
    }
    fn ring(&mut self, center: P, r: f32, phase: Option<u8>) {
        self.paint(ICE, |x, y| {
            ((x - center.0).hypot(y - center.1) - r).abs() < 2.2
        });
        self.paint(INK, |x, y| {
            ((x - center.0).hypot(y - center.1) - r).abs() < 1.1
        });
        if let Some(frame) = phase {
            let angle = f32::from(frame) * std::f32::consts::TAU / 16.;
            self.paint(ACCENT, |x, y| {
                let (u, v) = (x - center.0, y - center.1);
                (u.hypot(v) - r).abs() < 1.25 && u * angle.cos() + v * angle.sin() > 0.35 * r
            });
        }
    }
    fn resize(&mut self, axis: P) {
        let p = |x: f32, y: f32| (12. + x * axis.0 - y * axis.1, 12. + x * axis.1 + y * axis.0);
        self.shape(&[
            p(-9., 0.),
            p(-5., -4.),
            p(-5., -0.5),
            p(5., -0.5),
            p(5., -4.),
            p(9., 0.),
            p(5., 4.),
            p(5., 0.5),
            p(-5., 0.5),
            p(-5., 4.),
        ]);
    }
    fn pixels(self) -> Vec<u8> {
        // Premultiplied RGBA for DRM ABGR8888 on little-endian hosts.
        let mut sums = vec![0u16; N * N * 4];
        for (i, rgb) in self.0.into_iter().enumerate() {
            if rgb == [0; 3] {
                continue;
            }
            let j = (i / W / S * N + i % W / S) * 4;
            for k in 0..3 {
                sums[j + k] += u16::from(rgb[k]);
            }
            sums[j + 3] += 255;
        }
        sums.into_iter().map(|v| ((v + 8) / 16) as u8).collect()
    }
}

fn raster(icon: CursorIcon, phase: u8) -> (Vec<u8>, (i32, i32)) {
    use CursorIcon::*;
    let mut c = Canvas(vec![[0; 3]; W * W]);
    let mut hot = (12, 12);
    match icon {
        Grab => c.shape(&[
            (6., 13.),
            (4., 6.),
            (5., 4.),
            (7., 4.),
            (9., 10.),
            (9., 3.),
            (10., 2.),
            (12., 2.),
            (13., 9.),
            (14., 4.),
            (16., 3.),
            (17., 5.),
            (17., 11.),
            (19., 7.),
            (21., 7.),
            (22., 9.),
            (20., 19.),
            (17., 22.),
            (9., 22.),
            (2., 14.),
            (2., 12.),
            (4., 11.),
        ]),
        Pointer | Grabbing => {
            let y = match icon {
                Pointer => 2.,
                _ => 9.,
            };
            hot = if icon == Pointer { (9, 2) } else { (12, 12) };
            c.shape(&[
                (7., 13.),
                (7., y + 1.),
                (8., y),
                (10., y),
                (11., y + 1.),
                (11., 9.),
                (13., 8.),
                (15., 9.),
                (17., 9.),
                (18., 11.),
                (20., 11.),
                (21., 13.),
                (20., 19.),
                (18., 22.),
                (9., 22.),
                (3., 14.),
                (3., 12.),
                (5., 11.),
            ]);
        }
        Text | VerticalText => {
            let p = |a, b| if icon == Text { (a, b) } else { (b, a) };
            c.strokes(&[
                (p(12., 3.), p(12., 21.)),
                (p(8., 3.), p(16., 3.)),
                (p(8., 21.), p(16., 21.)),
            ]);
        }
        Wait => c.ring((12., 12.), 8., Some(phase)),
        NotAllowed | NoDrop => {
            c.ring((12., 12.), 8.5, None);
            c.strokes(&[((6., 6.), (18., 18.))]);
        }
        EResize | WResize | EwResize | ColResize => c.resize((1., 0.)),
        NResize | SResize | NsResize | RowResize => c.resize((0., 1.)),
        NeResize | SwResize | NeswResize => c.resize((0.707, -0.707)),
        NwResize | SeResize | NwseResize => c.resize((0.707, 0.707)),
        Move | AllScroll | AllResize => {
            let mut lines = [((12., 12.), (12., 12.)); 12];
            for (i, (a, b)) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)]
                .into_iter()
                .enumerate()
            {
                let p = |x: f32, y: f32| (12. + a * x - b * y, 12. + b * x + a * y);
                lines[3 * i] = (p(0., 0.), p(9., 0.));
                lines[3 * i + 1] = (p(6.5, -2.5), p(9., 0.));
                lines[3 * i + 2] = (p(6.5, 2.5), p(9., 0.));
            }
            c.strokes(&lines);
        }
        Crosshair | Cell => {
            for (a, b) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                c.strokes(&[((12. + a * 4., 12. + b * 4.), (12. + a * 9., 12. + b * 9.))]);
            }
        }
        ZoomIn | ZoomOut => {
            hot = (9, 9);
            c.strokes(&[((14., 14.), (21., 21.))]);
            c.ring((9., 9.), 6.5, None);
            let minus = ((6.5, 9.), (11.5, 9.));
            if icon == ZoomIn {
                c.strokes(&[minus, ((9., 6.5), (9., 11.5))]);
            } else {
                c.strokes(&[minus]);
            }
        }
        _ => {
            hot = (3, 2);
            // Keep the hotspot on the rounded nose of the pointer.
            c.rounded_shape(
                &[
                    (4., 3.2),
                    (18.5, 12.),
                    (12.4, 13.4),
                    (11., 14.2),
                    (7., 20.),
                ],
                1.8,
            );
            let dot = (17.5, 17.5);
            match icon {
                Progress => c.ring(dot, 3.7, Some(phase)),
                Copy | Alias | ContextMenu | Help | DndAsk => {
                    c.line(dot, dot, 6., ICE);
                    c.line(dot, dot, 4.9, INK);
                    let mut mark = |a, b| c.line(a, b, 0.85, ICE);
                    match icon {
                        Copy => {
                            mark((14.5, 17.5), (20.5, 17.5));
                            mark((17.5, 14.5), (17.5, 20.5));
                        }
                        Alias => {
                            mark((15., 20.), (20., 15.));
                            mark((16., 15.), (20., 15.));
                            mark((20., 15.), (20., 19.));
                        }
                        ContextMenu => {
                            for y in [15., 17.5, 20.] {
                                mark((15., y), (20., y));
                            }
                        }
                        _ => {
                            mark((15.5, 15.), (18., 14.));
                            mark((18., 14.), (20., 16.));
                            mark((20., 16.), (17.5, 18.));
                            mark((17.5, 20.5), (17.5, 20.5));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    (c.pixels(), hot)
}

pub(super) struct Sprite {
    pub buffer: MemoryRenderBuffer,
    pub hot: (i32, i32),
}
#[derive(Default)]
struct Cache {
    frames: HashMap<(CursorIcon, u8), Sprite>,
}
thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    static START: Instant = Instant::now();
}
pub(super) fn with_sprite<T>(icon: CursorIcon, draw: impl FnOnce(&Sprite) -> T) -> T {
    let frame = if matches!(icon, CursorIcon::Progress | CursorIcon::Wait) {
        START.with(|start| ((start.elapsed().as_millis() / 60) % 16) as u8)
    } else {
        0
    };
    CACHE.with_borrow_mut(|cache| {
        draw(cache.frames.entry((icon, frame)).or_insert_with(|| {
            let (pixels, hot) = raster(icon, frame);
            Sprite {
                buffer: MemoryRenderBuffer::from_slice(
                    &pixels,
                    Fourcc::Abgr8888,
                    (N as i32, N as i32),
                    1,
                    Transform::Normal,
                    None,
                ),
                hot,
            }
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use CursorIcon::*;
    #[test]
    fn cursor_alpha_and_hotspots() {
        for icon in [
            Default, Pointer, Text, Wait, Progress, Crosshair, Move, ZoomIn, NwseResize, Grab,
            NotAllowed,
        ] {
            let (p, (x, y)) = raster(icon, 0);
            assert!((0..24).contains(&x) && (0..24).contains(&y));
            assert_eq!(p.len(), 24 * 24 * 4);
            assert!(p.chunks_exact(4).all(|v| v[..3].iter().all(|c| *c <= v[3])));
            assert!(p.chunks_exact(4).any(|v| v[3] == 255));
            assert_eq!(p[3], 0);
        }
        assert_ne!(raster(Wait, 0), raster(Wait, 4));
        assert_eq!(raster(Default, 0).1, (3, 2));
    }
}
