//! Shared Liquid Glass UI layout, theme tokens, draw commands and hit testing.

#[cfg(any(feature = "accessibility", test))]
pub mod accessibility;
pub mod charts;
pub mod layout;
mod language;
pub use language::UiLanguage;
pub mod motion;
pub mod shell;
pub mod node;
pub mod theme;

#[cfg(feature = "glass-renderer")]
pub mod glass;
#[cfg(feature = "glass-renderer")]
pub mod lucide;
#[cfg(any(feature = "glass-renderer", test))]
mod raster;

pub use layout::{DrawCommand, LayoutOutput, Rect, compute_layout};
pub use motion::{Spring, SpringConfig, ease_out_cubic, ease_out_expo, exp_decay};
pub use node::{Align, Direction, Justify, NodeKind, UiNode};
pub use theme::{Color, GlassPalette, ThemeTokens, linear_from_srgb_alpha};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_layout_positions_fixed_children_with_gap_and_padding() {
        let theme = ThemeTokens::liquid_glass_dark();
        let root = UiNode::row()
            .id("root")
            .size(300.0, 100.0)
            .padding(10.0)
            .gap(5.0)
            .child(UiNode::solid(Color::rgba(1.0, 0.0, 0.0, 1.0), 0.0).id("a").size(40.0, 20.0))
            .child(UiNode::solid(Color::rgba(0.0, 1.0, 0.0, 1.0), 0.0).id("b").size(40.0, 20.0));

        let output = compute_layout(&root, 300.0, 100.0, &theme).expect("layout must succeed");
        let find = |id: &str| {
            output
                .hit_targets
                .iter()
                .find(|(name, _)| name == id)
                .map(|(_, rect)| *rect)
                .expect("hit target")
        };

        let a = find("a");
        let b = find("b");
        assert_eq!(a, Rect { x: 10.0, y: 10.0, width: 40.0, height: 20.0 });
        assert_eq!(b, Rect { x: 55.0, y: 10.0, width: 40.0, height: 20.0 });
        assert_eq!(output.commands.len(), 2);
    }

    #[test]
    fn column_layout_with_flex_grow_distributes_remaining_height() {
        let theme = ThemeTokens::liquid_glass_light();
        let root = UiNode::column()
            .id("root")
            .size(100.0, 200.0)
            .child(UiNode::container().id("header").size(100.0, 40.0))
            .child(UiNode::container().id("body").width(100.0).grow(1.0));

        let output = compute_layout(&root, 100.0, 200.0, &theme).expect("layout must succeed");
        let find = |id: &str| {
            output
                .hit_targets
                .iter()
                .find(|(name, _)| name == id)
                .map(|(_, rect)| *rect)
                .expect("hit target")
        };

        let header = find("header");
        let body = find("body");
        assert_eq!(header.height, 40.0);
        assert_eq!(body.y, 40.0);
        assert_eq!(body.height, 160.0);
        assert_eq!(body.width, 100.0);
    }

    #[test]
    fn hit_test_returns_topmost_match_and_none_outside_bounds() {
        let mut output = LayoutOutput {
            commands: Vec::new(),
            hit_targets: vec![
                (
                    "back".to_string(),
                    Rect { x: 0.0, y: 0.0, width: 100.0, height: 100.0 },
                ),
                (
                    "front".to_string(),
                    Rect { x: 10.0, y: 10.0, width: 20.0, height: 20.0 },
                ),
            ],
        };
        assert_eq!(output.hit_test(15.0, 15.0), Some("front"));
        assert_eq!(output.hit_test(5.0, 5.0), Some("back"));
        assert_eq!(output.hit_test(200.0, 200.0), None);

        let theme = ThemeTokens::liquid_glass_dark();
        let root = UiNode::row()
            .id("outer")
            .size(100.0, 100.0)
            .child(UiNode::solid(Color::from_hex(0x000000, 1.0), 0.0).id("inner").size(50.0, 50.0));
        output = compute_layout(&root, 100.0, 100.0, &theme).expect("layout must succeed");
        assert_eq!(output.hit_test(10.0, 10.0), Some("inner"));
        assert_eq!(output.hit_test(80.0, 80.0), Some("outer"));
        assert_eq!(output.hit_test(-1.0, -1.0), None);
    }

    #[test]
    fn glass_card_and_text_emit_expected_commands_with_theme_tokens() {
        let theme = ThemeTokens::liquid_glass_dark();
        let root = UiNode::column()
            .id("screen")
            .size(200.0, 120.0)
            .padding(8.0)
            .gap(4.0)
            .child(UiNode::glass_card(theme.radius_md).id("card").size(120.0, 40.0))
            .child(UiNode::text("Hello", 16.0, theme.text_primary).id("label"));

        let output = compute_layout(&root, 200.0, 120.0, &theme).expect("layout must succeed");

        let glass = output
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::GlassRect { rect: _, radius, tint, border } => {
                    Some((*radius, *tint, *border))
                }
                _ => None,
            })
            .expect("glass rect command");
        assert_eq!(glass.0, theme.radius_md);
        assert_eq!(glass.1, theme.surface_glass);
        assert_eq!(glass.2, theme.border_subtle);

        let text = output
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::Text { rect: _, content, font_size, color } => {
                    Some((content.clone(), *font_size, *color))
                }
                _ => None,
            })
            .expect("text command");
        assert_eq!(text.0, "Hello");
        assert_eq!(text.1, 16.0);
        assert_eq!(text.2, theme.text_primary);

        assert_eq!(output.hit_test(20.0, 20.0), Some("card"));
        assert_eq!(output.hit_test(20.0, 60.0), Some("label"));
    }

    #[test]
    fn raycast_dark_glass_palette_prevents_srgb_alpha_blowout() {
        let p = GlassPalette::raycast_dark();
        let dark_overlays = [
            p.border_outer[3],
            p.divider[3],
            p.card_bg[3],
            p.card_border[3],
            p.row_selected[3],
            p.row_hover[3],
            p.pill_bg[3],
            p.chip_bg[3],
            p.chip_border[3],
            p.keycap_bg[3],
            p.keycap_border[3],
            p.input_bg[3],
        ];
        for a in dark_overlays {
            assert!(
                a > 0.0 && a <= 0.04,
                "dark sRGB linear overlay alpha {a} exceeds calibrated 0.04 ceiling"
            );
        }
        assert!(p.surface_main[3] <= 0.82, "surface must remain frosted translucent");
        assert_eq!(p.footer_bg[3], 0.0, "dark footer must be seamless");
        assert!((linear_from_srgb_alpha(0.15) - 0.0154).abs() < 0.002);
    }
}
