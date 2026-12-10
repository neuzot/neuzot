//! Shared colour tokens and gradient stop tables for the mouse dial.

/// Convert a packed ARGB value into a `tiny_skia::Color`.
pub fn argb(hex: u32) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        ((hex >> 24) & 0xff) as u8,
    )
}

/// Convert a packed ARGB value into a `cosmic_text::Color`.
pub fn argb_cosmic(hex: u32) -> cosmic_text::Color {
    cosmic_text::Color::rgba(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        ((hex >> 24) & 0xff) as u8,
    )
}

pub const SLOT_ACT_START: u32 = 0xFA1E5268;
pub const SLOT_ACT_END: u32 = 0x001E5268;
pub const SLOT_DEF_CARD_START: u32 = 0xE8141A22;
pub const SLOT_DEF_CARD_END: u32 = 0x00141A22;
pub const SLOT_DEF_DIAG_START: u32 = 0xD8181E26;
pub const SLOT_DEF_DIAG_END: u32 = 0x00181E26;

pub const CORE_BG: u32 = 0xEB0A1822;
pub const CORE_RING1: u32 = 0xFFC8AA6E;
pub const CORE_RING2: u32 = 0x55E2D6B5;
pub const DIV_PEN: u32 = 0x55C8AA6E;

pub const CYAN: u32 = 0xFF00B4D8;
pub const IVORY: u32 = 0xFFE2D6B5;
pub const RED: u32 = 0xFFFF3A3A;
pub const YELLOW: u32 = 0xFFFFB800;
pub const GREEN: u32 = 0xFF00D68F;
pub const GRAY: u32 = 0x99B0C4DE;

/// Alpha feathering profile for cardinal sector fills.
pub const CARD_STOPS: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.38, 0.0),
    (0.62, 0.10),
    (0.74, 0.35),
    (0.84, 0.70),
    (0.93, 0.94),
    (1.0, 1.0),
];

/// Alpha feathering profile for diagonal sector fills.
pub const DIAG_STOPS: [(f32, f32); 6] = [
    (0.0, 0.0),
    (0.40, 0.0),
    (0.65, 0.12),
    (0.80, 0.35),
    (0.92, 0.65),
    (1.0, 0.88),
];

pub const CARD_POSITIONS: [f32; 7] = [0.0, 0.38, 0.62, 0.74, 0.84, 0.93, 1.0];
pub const CARD_FACTORS: [f32; 7] = [0.0, 0.0, 0.10, 0.35, 0.70, 0.94, 1.0];
pub const DIAG_POSITIONS: [f32; 6] = [0.0, 0.40, 0.65, 0.80, 0.92, 1.0];
pub const DIAG_FACTORS: [f32; 6] = [0.0, 0.0, 0.12, 0.35, 0.65, 0.88];

pub fn lerp_argb(start: u32, end: u32, factor: f32) -> tiny_skia::Color {
    let t = factor.clamp(0.0, 1.0);
    let mix = |s: u32, e: u32| -> u8 { (s as f32 + (e as f32 - s as f32) * t).round() as u8 };
    tiny_skia::Color::from_rgba8(
        mix((start >> 16) & 0xff, (end >> 16) & 0xff),
        mix((start >> 8) & 0xff, (end >> 8) & 0xff),
        mix(start & 0xff, end & 0xff),
        mix((start >> 24) & 0xff, (end >> 24) & 0xff),
    )
}
