//! Software rendering for the lock screen.
//!
//! The buffer is XRGB8888 with bytes ordered as `[blue, green, red, 0xff]`.

type Rgb = (u8, u8, u8);

// Calibrated Raycast obsidian glass palette (matches neuzot-ui::GlassPalette dark)
const BG_TOP: Rgb = (0x0D, 0x0E, 0x12);
const BG_BOTTOM: Rgb = (0x14, 0x16, 0x1B);

const CARD_WIDTH: u32 = 360;
const CARD_HEIGHT: u32 = 220;
const GLASS: Rgb = (0x20, 0x22, 0x28);
const BORDER: Rgb = (0x38, 0x3B, 0x44);

const RING_RADIUS: f32 = 46.0;
const RING_THICKNESS: f32 = 4.0;

const MAX_DOTS: usize = 16;
const DOT_COLOR: Rgb = (0xEA, 0xE8, 0xE3);

/// Visual state of the lock screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockVisualState {
    Idle,
    Typing,
    Verifying,
    Failed,
}

impl LockVisualState {
    fn ring_color(self) -> Rgb {
        match self {
            LockVisualState::Idle => (0x4C, 0x50, 0x5A),
            LockVisualState::Typing => (0xEB, 0xDB, 0xB2),
            LockVisualState::Verifying => (0xD4, 0xB5, 0x73),
            LockVisualState::Failed => (0xE0, 0x6C, 0x75),
        }
    }
}

fn lerp_u8(from: u8, to: u8, t: f32) -> u8 {
    let value = from as f32 + (to as f32 - from as f32) * t;
    value.round().clamp(0.0, 255.0) as u8
}

fn lerp_rgb(from: Rgb, to: Rgb, t: f32) -> Rgb {
    (
        lerp_u8(from.0, to.0, t),
        lerp_u8(from.1, to.1, t),
        lerp_u8(from.2, to.2, t),
    )
}

fn blend_rgb(base: Rgb, overlay: Rgb, alpha: f32) -> Rgb {
    lerp_rgb(base, overlay, alpha.clamp(0.0, 1.0))
}

fn background_color(y: u32, height: u32) -> Rgb {
    if height <= 1 {
        BG_TOP
    } else {
        let t = y as f32 / (height - 1) as f32;
        lerp_rgb(BG_TOP, BG_BOTTOM, t)
    }
}

#[inline]
fn put_pixel(buf: &mut [u8], width: u32, height: u32, x: i64, y: i64, color: Rgb) {
    if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
        return;
    }

    let index = (y as usize * width as usize + x as usize) * 4;
    if let Some(pixel) = buf.get_mut(index..index + 4) {
        pixel[0] = color.2;
        pixel[1] = color.1;
        pixel[2] = color.0;
        pixel[3] = 0xff;
    }
}

/// Renders one lock-screen frame into an XRGB8888 buffer.
pub fn render_lock_frame(
    buf: &mut [u8],
    width: u32,
    height: u32,
    state: LockVisualState,
    dot_count: usize,
) {
    if width == 0 || height == 0 {
        return;
    }

    let needed = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if buf.len() < needed {
        return;
    }

    // Dark Liquid Glass vertical gradient.
    for y in 0..height {
        let background = background_color(y, height);
        for x in 0..width {
            put_pixel(buf, width, height, i64::from(x), i64::from(y), background);
        }
    }

    // Centered translucent glass card with a subtle ice-blue border.
    let card_width = CARD_WIDTH.min(width);
    let card_height = CARD_HEIGHT.min(height);
    let card_x = (width - card_width) / 2;
    let card_y = (height - card_height) / 2;
    let card_right = card_x + card_width - 1;
    let card_bottom = card_y + card_height - 1;

    for y in card_y..=card_bottom {
        let background = background_color(y, height);
        let vertical = if card_height <= 1 {
            0.0
        } else {
            (y - card_y) as f32 / (card_height - 1) as f32
        };

        for x in card_x..=card_right {
            let on_border = x == card_x || x == card_right || y == card_y || y == card_bottom;

            let color = if on_border {
                blend_rgb(background, BORDER, 0.55)
            } else {
                blend_rgb(background, GLASS, 0.34 + 0.12 * vertical)
            };

            put_pixel(buf, width, height, i64::from(x), i64::from(y), color);
        }
    }

    let center_x = width as f32 / 2.0;
    let center_y = height as f32 / 2.0 - 18.0;
    let outer_radius = RING_RADIUS + RING_THICKNESS / 2.0;
    let inner_radius = RING_RADIUS - RING_THICKNESS / 2.0;
    let ring_color = state.ring_color();

    // Centered status ring.
    let ring_min_x = (center_x - outer_radius - 1.0).floor() as i64;
    let ring_max_x = (center_x + outer_radius + 1.0).ceil() as i64;
    let ring_min_y = (center_y - outer_radius - 1.0).floor() as i64;
    let ring_max_y = (center_y + outer_radius + 1.0).ceil() as i64;

    for y in ring_min_y..=ring_max_y {
        for x in ring_min_x..=ring_max_x {
            let dx = x as f32 + 0.5 - center_x;
            let dy = y as f32 + 0.5 - center_y;
            let distance = (dx * dx + dy * dy).sqrt();

            if distance >= inner_radius && distance <= outer_radius {
                put_pixel(buf, width, height, x, y, ring_color);
            }
        }
    }

    // Password dots below the ring.
    let visible_dots = dot_count.min(MAX_DOTS);
    if visible_dots > 0 {
        let dot_radius = 4.0;
        let spacing = 18.0;
        let total_width = (visible_dots.saturating_sub(1)) as f32 * spacing;
        let start_x = center_x - total_width / 2.0;
        let dot_y = center_y + outer_radius + 24.0;

        let dots_min_y = (dot_y - dot_radius - 1.0).floor() as i64;
        let dots_max_y = (dot_y + dot_radius + 1.0).ceil() as i64;

        for index in 0..visible_dots {
            let dot_x = start_x + index as f32 * spacing;
            let dots_min_x = (dot_x - dot_radius - 1.0).floor() as i64;
            let dots_max_x = (dot_x + dot_radius + 1.0).ceil() as i64;

            for y in dots_min_y..=dots_max_y {
                for x in dots_min_x..=dots_max_x {
                    let dx = x as f32 + 0.5 - dot_x;
                    let dy = y as f32 + 0.5 - dot_y;

                    if dx * dx + dy * dy <= dot_radius * dot_radius {
                        put_pixel(buf, width, height, x, y, DOT_COLOR);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LockVisualState, render_lock_frame};

    #[test]
    fn renders_non_zero_pixels() {
        let width = 400_u32;
        let height = 300_u32;
        let mut buffer = vec![0_u8; width as usize * height as usize * 4];

        render_lock_frame(&mut buffer, width, height, LockVisualState::Typing, 5);

        assert!(buffer.iter().any(|&byte| byte != 0));
        assert!(
            buffer
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 0xff)
        );
    }
}
