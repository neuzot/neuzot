use neuzot_proto::CompSettings;
use smithay::{
    backend::renderer::{
        element::{
            surface::WaylandSurfaceRenderElement, AsRenderElements, Kind,
        },
        gles::{
            element::PixelShaderElement, GlesError, GlesPixelProgram, GlesRenderer, Uniform,
            UniformName, UniformType,
        },
    },
    desktop::{Space, Window},
    utils::{Logical, Point, Rectangle, Scale, Size},
};

/// Soft SDF rounded-box drop shadow pixel shader (replaces `scenefx` shadow pass).
const SHADOW_FRAG: &str = r#"
precision mediump float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
uniform vec2 inner_size;
uniform float radius;
uniform float spread;
uniform float opacity;

float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

void main() {
    vec2 px = v_coords * size;
    vec2 center = size * 0.5;
    float d = sdRoundedBox(px - center, inner_size * 0.5, radius);
    // Smooth Gaussian-like falloff outside the window box.
    float s = exp(-max(d, 0.0) * max(d, 0.0) / max(spread * spread * 0.35, 1.0));
    float mask = smoothstep(-2.0, 2.0, d) * s * opacity * alpha;
    gl_FragColor = vec4(0.0, 0.0, 0.0, mask);
}
"#;

/// Subtle rounded dark dim overlay for unfocused windows + specular 1px rim for focused windows.
const WINDOW_OVERLAY_FRAG: &str = r#"
precision mediump float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
uniform float radius;
uniform float dim_alpha;
uniform float border_width;
uniform vec4 border_color;

float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

void main() {
    vec2 px = v_coords * size;
    vec2 center = size * 0.5;
    float d = sdRoundedBox(px - center, size * 0.5, radius);

    // Anti-aliased interior mask.
    float inside = 1.0 - smoothstep(-0.75, 0.75, d);
    // Anti-aliased 1px border ring along the inner edge.
    float ring = inside * smoothstep(-border_width - 0.75, -border_width + 0.75, d);

    vec4 dim = vec4(0.0, 0.0, 0.0, dim_alpha * inside);
    vec4 rim = vec4(border_color.rgb * border_color.a, border_color.a) * ring;

    // Premultiplied alpha blend (rim over dim).
    vec4 out_col = rim + dim * (1.0 - rim.a);
    gl_FragColor = out_col * alpha;
}
"#;

smithay::backend::renderer::element::render_elements! {
    pub FxRenderElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Shader=PixelShaderElement,
}

/// Custom GLES2 visual-effect shaders (shadows, rounded focus rim, unfocused dimming).
#[derive(Clone)]
pub struct SceneFxShaders {
    shadow_prog: GlesPixelProgram,
    overlay_prog: GlesPixelProgram,
}

impl SceneFxShaders {
    pub fn new(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        let shadow_prog = renderer.compile_custom_pixel_shader(
            SHADOW_FRAG,
            &[
                UniformName::new("inner_size", UniformType::_2f),
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("spread", UniformType::_1f),
                UniformName::new("opacity", UniformType::_1f),
            ],
        )?;

        let overlay_prog = renderer.compile_custom_pixel_shader(
            WINDOW_OVERLAY_FRAG,
            &[
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("dim_alpha", UniformType::_1f),
                UniformName::new("border_width", UniformType::_1f),
                UniformName::new("border_color", UniformType::_4f),
            ],
        )?;

        Ok(Self {
            shadow_prog,
            overlay_prog,
        })
    }

    /// Builds front-to-back render elements for all windows in `space`, applying:
    /// - Drop shadows (when `settings.shadows_enabled`)
    /// - Unfocused window opacity & subtle dark dim (`settings.unfocused_opacity`)
    /// - Focused window rounded Liquid Glass specular rim (`settings.corner_radius`)
    pub fn collect_window_elements(
        &self,
        renderer: &mut GlesRenderer,
        space: &Space<Window>,
        focused_window: Option<&Window>,
        settings: &CompSettings,
    ) -> Vec<FxRenderElement> {
        let mut out = Vec::new();
        let radius = settings.corner_radius.min(32) as f32;
        let unfocused_alpha = settings.unfocused_opacity.clamp(0.4, 1.0);
        let spread: i32 = 18;

        // Smithay `draw_render_elements` draws back-to-front in reverse iterator order
        // (front-most elements first in the slice).
        for win in space.elements().rev() {
            let loc = space.element_location(win).unwrap_or_default();
            let geo = win.geometry();
            let win_size = Size::from((geo.size.w.max(1), geo.size.h.max(1)));
            let win_rect = Rectangle::new(loc, win_size);
            let is_focused = focused_window.is_some_and(|fw| fw == win);

            // 1. Front overlay: focused specular rim OR unfocused dark dim.
            let (dim_alpha, border_w, border_col) = if is_focused {
                (0.0f32, 1.25f32, [0.58f32, 0.78, 1.0, 0.42])
            } else {
                let d = ((1.0 - unfocused_alpha) * 0.55).clamp(0.0, 0.35);
                (d, 1.0f32, [1.0f32, 1.0, 1.0, 0.08])
            };
            if dim_alpha > 0.001 || border_w > 0.0 {
                out.push(FxRenderElement::Shader(PixelShaderElement::new(
                    self.overlay_prog.clone(),
                    win_rect,
                    None,
                    1.0,
                    vec![
                        Uniform::new("radius", radius),
                        Uniform::new("dim_alpha", dim_alpha),
                        Uniform::new("border_width", border_w),
                        Uniform::new("border_color", border_col),
                    ],
                    Kind::Unspecified,
                )));
            }

            // 2. Window surface itself (with unfocused opacity).
            let alpha = if is_focused { 1.0 } else { unfocused_alpha };
            let win_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = win.render_elements(
                renderer,
                Point::from((loc.x, loc.y)),
                Scale::from(1.0),
                alpha,
            );
            out.extend(win_elems.into_iter().map(FxRenderElement::Surface));

            // 3. Drop shadow underneath the window.
            if settings.shadows_enabled {
                let shadow_rect = Rectangle::new(
                    Point::from((loc.x - spread, loc.y - spread + 4)),
                    Size::from((win_size.w + spread * 2, win_size.h + spread * 2)),
                );
                let shadow_opacity = if is_focused { 0.48f32 } else { 0.28f32 };
                out.push(FxRenderElement::Shader(PixelShaderElement::new(
                    self.shadow_prog.clone(),
                    shadow_rect,
                    None,
                    1.0,
                    vec![
                        Uniform::new("inner_size", [win_size.w as f32, win_size.h as f32]),
                        Uniform::new("radius", radius),
                        Uniform::new("spread", spread as f32),
                        Uniform::new("opacity", shadow_opacity),
                    ],
                    Kind::Unspecified,
                )));
            }
        }

        out
    }

    /// Creates a drop shadow element positioned behind a `wlr-layer-shell` surface (e.g. `neuzot-drawer`).
    pub fn layer_shadow_element(
        &self,
        geo: Rectangle<i32, Logical>,
        radius: f32,
    ) -> PixelShaderElement {
        let spread: i32 = 22;
        let shadow_rect = Rectangle::new(
            Point::from((geo.loc.x - spread, geo.loc.y - spread + 4)),
            Size::from((geo.size.w + spread * 2, geo.size.h + spread * 2)),
        );
        PixelShaderElement::new(
            self.shadow_prog.clone(),
            shadow_rect,
            None,
            1.0,
            vec![
                Uniform::new("inner_size", [geo.size.w as f32, geo.size.h as f32]),
                Uniform::new("radius", radius),
                Uniform::new("spread", spread as f32),
                Uniform::new("opacity", 0.52f32),
            ],
            Kind::Unspecified,
        )
    }
}
