use neuzot_proto::CompSettings;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{surface::WaylandSurfaceRenderElement, AsRenderElements},
            gles::{
                GlesError, GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName,
                UniformType,
            },
            utils::draw_render_elements,
            Bind, Color32F, Frame, Offscreen, Renderer, Texture,
        },
    },
    desktop::{layer_map_for_output, Space, Window},
    output::Output,
    utils::{Buffer as BufferCoord, Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::shell::wlr_layer::Layer,
};

use crate::fx::{FxRenderElement, SceneFxShaders};

const KAWASE_DOWNSAMPLE_FRAG: &str = r#"
//_DEFINES
#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
precision mediump float;
varying vec2 v_coords;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
uniform vec2 halfpixel;
uniform float offset;

void main() {
    vec2 uv = v_coords;
    vec4 sum = texture2D(tex, uv) * 4.0;
    sum += texture2D(tex, uv - halfpixel.xy * offset);
    sum += texture2D(tex, uv + halfpixel.xy * offset);
    sum += texture2D(tex, uv + vec2(halfpixel.x, -halfpixel.y) * offset);
    sum += texture2D(tex, uv - vec2(halfpixel.x, -halfpixel.y) * offset);
    vec4 color = sum / 8.0;
    #if defined(NO_ALPHA)
    color.a = 1.0;
    #endif
    gl_FragColor = color * alpha;
}
"#;

const KAWASE_UPSAMPLE_FRAG: &str = r#"
//_DEFINES
#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
precision mediump float;
varying vec2 v_coords;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
uniform vec2 halfpixel;
uniform float offset;

void main() {
    vec2 uv = v_coords;
    vec4 sum = texture2D(tex, uv + vec2(-halfpixel.x * 2.0, 0.0) * offset);
    sum += texture2D(tex, uv + vec2(-halfpixel.x, halfpixel.y) * offset) * 2.0;
    sum += texture2D(tex, uv + vec2(0.0, halfpixel.y * 2.0) * offset);
    sum += texture2D(tex, uv + vec2(halfpixel.x, halfpixel.y) * offset) * 2.0;
    sum += texture2D(tex, uv + vec2(halfpixel.x * 2.0, 0.0) * offset);
    sum += texture2D(tex, uv + vec2(halfpixel.x, -halfpixel.y) * offset) * 2.0;
    sum += texture2D(tex, uv + vec2(0.0, -halfpixel.y * 2.0) * offset);
    sum += texture2D(tex, uv + vec2(-halfpixel.x, -halfpixel.y) * offset) * 2.0;
    vec4 color = sum / 12.0;
    #if defined(NO_ALPHA)
    color.a = 1.0;
    #endif
    gl_FragColor = color * alpha;
}
"#;

/// GLES2 Dual Kawase background blur engine (matching `scenefx` Liquid Glass blur).
pub struct DualKawaseBlur {
    downsample_prog: GlesTexProgram,
    upsample_prog: GlesTexProgram,
    cached_size: Size<i32, BufferCoord>,
    cached_passes: usize,
    backdrop_tex: Option<GlesTexture>,
    mips: Vec<GlesTexture>,
    blurred_tex: Option<GlesTexture>,
}

impl DualKawaseBlur {
    pub fn new(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        let uniforms = [
            UniformName::new("halfpixel", UniformType::_2f),
            UniformName::new("offset", UniformType::_1f),
        ];
        let downsample_prog =
            renderer.compile_custom_texture_shader(KAWASE_DOWNSAMPLE_FRAG, &uniforms)?;
        let upsample_prog =
            renderer.compile_custom_texture_shader(KAWASE_UPSAMPLE_FRAG, &uniforms)?;

        Ok(Self {
            downsample_prog,
            upsample_prog,
            cached_size: Size::from((0, 0)),
            cached_passes: 0,
            backdrop_tex: None,
            mips: Vec::new(),
            blurred_tex: None,
        })
    }

    fn ensure_buffers(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<i32, BufferCoord>,
        passes: usize,
    ) -> Result<(), GlesError> {
        let passes = passes.clamp(1, 4);
        if self.cached_size == size
            && self.cached_passes == passes
            && self.backdrop_tex.is_some()
            && self.blurred_tex.is_some()
            && self.mips.len() == passes
        {
            return Ok(());
        }

        // A partial allocation must not masquerade as the previous valid cache.
        self.cached_passes = 0;
        self.backdrop_tex = Some(Offscreen::<GlesTexture>::create_buffer(
            renderer,
            Fourcc::Abgr8888,
            size,
        )?);
        self.blurred_tex = Some(Offscreen::<GlesTexture>::create_buffer(
            renderer,
            Fourcc::Abgr8888,
            size,
        )?);

        self.mips.clear();
        let mut mw = size.w;
        let mut mh = size.h;
        for _ in 0..passes {
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
            self.mips.push(Offscreen::<GlesTexture>::create_buffer(
                renderer,
                Fourcc::Abgr8888,
                Size::from((mw, mh)),
            )?);
        }

        self.cached_size = size;
        self.cached_passes = passes;
        Ok(())
    }

    /// Runs the Dual Kawase downsample + upsample chain on `backdrop_tex` -> `blurred_tex`.
    fn run_kawase_passes(
        &mut self,
        renderer: &mut GlesRenderer,
        passes: usize,
        radius: u32,
    ) -> Result<(), GlesError> {
        let passes = passes.clamp(1, self.mips.len());
        let offset = (radius.clamp(1, 32) as f32) * 0.5;

        // Downsample: backdrop -> mips[0] -> ... -> mips[passes - 1]
        for i in 0..passes {
            let src_tex = if i == 0 {
                self.backdrop_tex.as_ref().unwrap().clone()
            } else {
                self.mips[i - 1].clone()
            };
            let dst_size = self.mips[i].size();
            let dst_phys = Size::from((dst_size.w, dst_size.h));
            let src_rect = Rectangle::from_size(src_tex.size().to_f64());
            let dst_rect = Rectangle::from_size(dst_phys);
            let halfpixel = [
                0.5 / (dst_size.w.max(1) as f32),
                0.5 / (dst_size.h.max(1) as f32),
            ];

            let mut fb = renderer.bind(&mut self.mips[i])?;
            let mut frame = renderer.render(&mut fb, dst_phys, Transform::Normal)?;
            frame.render_texture_from_to(
                &src_tex,
                src_rect,
                dst_rect,
                &[dst_rect],
                &[],
                Transform::Normal,
                1.0,
                Some(&self.downsample_prog),
                &[
                    Uniform::new("halfpixel", halfpixel),
                    Uniform::new("offset", offset),
                ],
            )?;
            let _ = frame.finish()?;
        }

        // Upsample: mips[passes - 1] -> ... -> mips[0] -> blurred_tex
        for i in (0..passes).rev() {
            let src_tex = self.mips[i].clone();
            let dst_tex = if i == 0 {
                self.blurred_tex.as_mut().unwrap()
            } else {
                &mut self.mips[i - 1]
            };
            let dst_size = dst_tex.size();
            let dst_phys = Size::from((dst_size.w, dst_size.h));
            let src_rect = Rectangle::from_size(src_tex.size().to_f64());
            let dst_rect = Rectangle::from_size(dst_phys);
            let halfpixel = [
                0.5 / (dst_size.w.max(1) as f32),
                0.5 / (dst_size.h.max(1) as f32),
            ];

            let mut fb = renderer.bind(dst_tex)?;
            let mut frame = renderer.render(&mut fb, dst_phys, Transform::Normal)?;
            frame.render_texture_from_to(
                &src_tex,
                src_rect,
                dst_rect,
                &[dst_rect],
                &[],
                Transform::Normal,
                1.0,
                Some(&self.upsample_prog),
                &[
                    Uniform::new("halfpixel", halfpixel),
                    Uniform::new("offset", offset),
                ],
            )?;
            let _ = frame.finish()?;
        }

        Ok(())
    }

    /// Renders `space` windows + blurred backdrop behind Top/Overlay `wlr-layer-shell` surfaces
    /// (such as `neuzot-drawer` and `neuzot-notify`) directly into `target_fb`.
    ///
    /// Returns `Ok(true)` if blur compositing was performed, or `Ok(false)` if there were no
    /// Top/Overlay layer surfaces (caller can use the fast direct `render_output` path).
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_layer_blur(
        &mut self,
        renderer: &mut GlesRenderer,
        target_fb: &mut smithay::backend::renderer::gles::GlesTarget<'_>,
        output: &Output,
        space: &Space<Window>,
        focused_window: Option<&Window>,
        fx: Option<&SceneFxShaders>,
        settings: &CompSettings,
        phys_size: Size<i32, Physical>,
        transform: Transform,
        bg_color: Color32F,
        wallpaper: &crate::wallpaper::Wallpaper,
    ) -> Result<bool, GlesError> {
        let passes = settings.blur_passes;
        let radius = settings.blur_radius;
        // Collect Top & Overlay layer surfaces and their geometries.
        let top_layers: Vec<(smithay::desktop::LayerSurface, Rectangle<i32, Physical>)> = {
            let map = layer_map_for_output(output);
            map.layers()
                .rev()
                .filter(|l| matches!(l.layer(), Layer::Overlay | Layer::Top))
                .filter_map(|l| {
                    map.layer_geometry(l)
                        .map(|geo| (l.clone(), geo.to_physical(1)))
                })
                .collect()
        };

        if top_layers.is_empty() {
            return Ok(false);
        }

        let buf_size = Size::from((phys_size.w.max(1), phys_size.h.max(1)));
        self.ensure_buffers(renderer, buf_size, passes.max(1) as usize)?;

        let full_damage = Rectangle::from_size(phys_size);

        // Draw front-to-back lists, preserving wallpaper and bottom layers.
        let mut backdrop = if let Some(fx) = fx {
            let zone = layer_map_for_output(output).non_exclusive_zone();
            fx.collect_window_elements(renderer, space, focused_window, settings, zone)
        } else {
            space
                .elements()
                .rev()
                .flat_map(|win| {
                    let loc = space.element_location(win).unwrap_or_default();
                    let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                        win.render_elements(renderer, loc.to_physical(1), 1.0.into(), 1.0);
                    elements.into_iter().map(FxRenderElement::Surface)
                })
                .collect()
        };
        {
            let map = layer_map_for_output(output);
            for layer in [Layer::Bottom, Layer::Background].into_iter()
                .flat_map(|kind| map.layers_on(kind).rev())
            {
                let Some(geo) = map.layer_geometry(layer) else {
                    continue;
                };
                let elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    layer.render_elements(renderer, geo.loc.to_physical(1), 1.0.into(), 1.0);
                backdrop.extend(elems.into_iter().map(FxRenderElement::Surface));
            }
        }
        {
            let mut fb = renderer.bind(self.backdrop_tex.as_mut().unwrap())?;
            let mut frame = renderer.render(&mut fb, phys_size, Transform::Normal)?;
            frame.clear(bg_color, &[full_damage])?;
            if let Some(background) = wallpaper.element((phys_size.w, phys_size.h).into()) {
                draw_render_elements::<GlesRenderer, _, _>(&mut frame, 1.0, &[background], &[full_damage])?;
            }
            draw_render_elements(&mut frame, 1.0, &backdrop, &[full_damage])?;
            let _ = frame.finish()?;
        }

        // 2. Blur `backdrop_tex` -> `blurred_tex` via Dual Kawase.
        self.run_kawase_passes(renderer, passes.max(1) as usize, radius)?;

        // 3. Collect Top/Overlay layer render elements (with drop shadows underneath).
        let mut layer_elements: Vec<FxRenderElement> = Vec::new();
        for (layer, geo) in &top_layers {
            let elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                layer.render_elements(renderer, geo.loc, 1.0.into(), 1.0);
            layer_elements.extend(elems.into_iter().map(FxRenderElement::Surface));
            if settings.shadows_enabled {
                if let Some(fx_shaders) = fx {
                    let log_geo = Rectangle::<i32, Logical>::new(
                        Point::from((geo.loc.x, geo.loc.y)),
                        Size::from((geo.size.w, geo.size.h)),
                    );
                    layer_elements.push(FxRenderElement::Shader(
                        fx_shaders.layer_shadow_element(log_geo, settings.corner_radius as f32),
                    ));
                }
            }
        }

        // 4. Composite onto target framebuffer:
        //    crisp backdrop -> blurred backdrop behind each layer rect -> translucent layer surface.
        let backdrop_tex = self.backdrop_tex.as_ref().unwrap();
        let blurred_tex = self.blurred_tex.as_ref().unwrap();
        let full_src = Rectangle::from_size(backdrop_tex.size().to_f64());

        let mut frame = renderer.render(target_fb, phys_size, transform)?;
        frame.clear(bg_color, &[full_damage])?;
        frame.render_texture_from_to(
            backdrop_tex,
            full_src,
            full_damage,
            &[full_damage],
            &[],
            Transform::Normal,
            1.0,
            None,
            &[],
        )?;

        for (_, geo) in &top_layers {
            let src_clip = Rectangle::new(
                Point::from((geo.loc.x as f64, geo.loc.y as f64)),
                Size::from((geo.size.w as f64, geo.size.h as f64)),
            );
            frame.render_texture_from_to(
                blurred_tex,
                src_clip,
                *geo,
                &[Rectangle::from_size(geo.size)],
                &[],
                Transform::Normal,
                1.0,
                None,
                &[],
            )?;
        }

        draw_render_elements(&mut frame, 1.0, &layer_elements, &[full_damage])?;
        let _ = frame.finish()?;

        Ok(true)
    }
}
