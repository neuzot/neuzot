pub const GUI_SIZE: u32 = 380;
pub const CORE: f32 = 190.0;
pub const R_CARD: f32 = 172.0;
pub const R_DIAG: f32 = 140.0;
pub const R_INNER: f32 = 72.0;
pub const R_SYMBOL: f32 = 114.0;
pub const SPAN_CARD: f32 = 54.0;
pub const SPAN_DIAG: f32 = 36.0;

pub const DIR_KEYS: [&str; 8] = ["u", "ru", "r", "rd", "d", "ld", "l", "lu"];

pub fn is_cardinal(idx: usize) -> bool {
    idx.is_multiple_of(2)
}

pub fn slot_span_deg(idx: usize) -> f32 {
    if is_cardinal(idx) {
        SPAN_CARD
    } else {
        SPAN_DIAG
    }
}

pub fn slot_center_deg(idx: usize) -> f32 {
    idx as f32 * 45.0
}

pub fn resolve_slot(dx: f32, dy: f32, dead_px: u16) -> i32 {
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < f32::from(dead_px) {
        return -1;
    }

    let mut deg = dx.atan2(-dy).to_degrees();
    if deg < 0.0 {
        deg += 360.0;
    }

    // Asymmetric ranges:
    // 0: [333,360) U [0,27), 1: [27,63), 2: [63,117), 3: [117,153),
    // 4: [153,207), 5: [207,243), 6: [243,297), 7: [297,333)
    if deg >= 333.0 || deg < 27.0 {
        0
    } else if deg < 63.0 {
        1
    } else if deg < 117.0 {
        2
    } else if deg < 153.0 {
        3
    } else if deg < 207.0 {
        4
    } else if deg < 243.0 {
        5
    } else if deg < 297.0 {
        6
    } else {
        7
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_slot(dx: f32, dy: f32) -> i32 {
        super::resolve_slot(dx, dy, 35)
    }

    #[test]
    fn deadzone_returns_none() {
        assert_eq!(resolve_slot(0.0, 0.0), -1);
        assert_eq!(resolve_slot(10.0, 0.0), -1);
        assert_eq!(resolve_slot(0.0, -34.9), -1);
        assert_eq!(resolve_slot(24.0, 24.0), -1); // dist ~33.94
    }

    #[test]
    fn resolves_all_eight_directions() {
        // 0: up (12 o'clock)
        assert_eq!(resolve_slot(0.0, -100.0), 0);
        // 1: up-right
        assert_eq!(resolve_slot(70.0, -70.0), 1);
        // 2: right
        assert_eq!(resolve_slot(100.0, 0.0), 2);
        // 3: down-right
        assert_eq!(resolve_slot(70.0, 70.0), 3);
        // 4: down
        assert_eq!(resolve_slot(0.0, 100.0), 4);
        // 5: down-left
        assert_eq!(resolve_slot(-70.0, 70.0), 5);
        // 6: left
        assert_eq!(resolve_slot(-100.0, 0.0), 6);
        // 7: up-left
        assert_eq!(resolve_slot(-70.0, -70.0), 7);
    }

    #[test]
    fn boundary_angles() {
        let r = 100.0;
        let angle_to_dx_dy = |deg: f32| -> (f32, f32) {
            let rad = deg.to_radians();
            (r * rad.sin(), -r * rad.cos())
        };

        // 26.9 -> slot 0, 27.0 -> slot 1
        let (dx, dy) = angle_to_dx_dy(26.9);
        assert_eq!(resolve_slot(dx, dy), 0);
        let (dx, dy) = angle_to_dx_dy(27.0);
        assert_eq!(resolve_slot(dx, dy), 1);

        // 62.9 -> slot 1, 63.0 -> slot 2
        let (dx, dy) = angle_to_dx_dy(62.9);
        assert_eq!(resolve_slot(dx, dy), 1);
        let (dx, dy) = angle_to_dx_dy(63.0);
        assert_eq!(resolve_slot(dx, dy), 2);

        // 332.9 -> slot 7, 333.0 -> slot 0
        let (dx, dy) = angle_to_dx_dy(332.9);
        assert_eq!(resolve_slot(dx, dy), 7);
        let (dx, dy) = angle_to_dx_dy(333.0);
        assert_eq!(resolve_slot(dx, dy), 0);

        // 0.0 -> slot 0
        let (dx, dy) = angle_to_dx_dy(0.0);
        assert_eq!(resolve_slot(dx, dy), 0);
    }

    #[test]
    fn slot_helpers() {
        assert!(is_cardinal(0));
        assert!(!is_cardinal(1));
        assert_eq!(slot_span_deg(0), 54.0);
        assert_eq!(slot_span_deg(1), 36.0);
        assert_eq!(slot_center_deg(0), 0.0);
        assert_eq!(slot_center_deg(2), 90.0);
        assert_eq!(slot_center_deg(7), 315.0);
    }
}
