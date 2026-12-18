use bytemuck::{Pod, Zeroable};
use glyphon::{
    Attrs, Buffer, Cache, Family, FontSystem, Metrics, Shaping, SwashCache, TextArea, TextAtlas,
    TextBounds, TextRenderer, Viewport, Weight,
    cosmic_text::{Align, Style},
};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::OnceLock;
use wgpu::util::DeviceExt;

use crate::theme::ThemeTokens;

pub use crate::raster::RasterImage;

/// Minimal theme parameters required by the Liquid Glass WGSL shader.
pub trait GlassSurfaceTheme {
    fn specular_strength(&self) -> f32;
    fn is_light(&self) -> f32;
}

impl GlassSurfaceTheme for ThemeTokens {
    fn specular_strength(&self) -> f32 {
        0.35
    }

    fn is_light(&self) -> f32 {
        if self.surface_glass.r > 0.5 && self.surface_glass.g > 0.5 && self.surface_glass.b > 0.5 {
            1.0
        } else {
            0.0
        }
    }
}

/// Abstraction over GPU/font text measurement so UI layouts can be built and
/// tested headlessly without an initialized Wayland surface or `GlassRenderer`.
pub trait TextMeasurer {
    fn measure_cursor_offset(
        &mut self,
        text: &str,
        byte_pos: usize,
        max_w: f32,
        max_h: f32,
        font_size: f32,
    ) -> (f32, f32);

    fn measure_selection_range_rects(
        &mut self,
        text: &str,
        max_w: f32,
        max_h: f32,
        font_size: f32,
        start: usize,
        end: usize,
    ) -> Vec<[f32; 4]>;

    /// Measure per-line selection rectangles using the exact rich-text spans and
    /// attributes that will be rendered. Plain-text measurement diverges from the
    /// rendered layout for bold/italic/inline-code text, which leaves the right
    /// edge of the last selected glyph outside the highlight capsule.
    #[allow(clippy::too_many_arguments)]
    fn measure_selection_range_rects_rich(
        &mut self,
        _spans: &[TextSpan],
        text: &str,
        max_w: f32,
        max_h: f32,
        font_size: f32,
        _bold: bool,
        start: usize,
        end: usize,
    ) -> Vec<[f32; 4]> {
        self.measure_selection_range_rects(text, max_w, max_h, font_size, start, end)
    }

    /// UTF-8 cluster bounds in the item's local coordinates, including soft wraps.
    fn text_clusters(&mut self, item: &TextItem) -> Vec<TextCluster>;

    fn measure_wrapped_line_count(&mut self, text: &str, max_w: f32, font_size: f32) -> usize;

    fn measure_rich_text_height(
        &mut self,
        spans: &[TextSpan],
        max_w: f32,
        font_size: f32,
        line_mult: f32,
    ) -> f32;

    fn clear_icon_cache(&mut self);
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GlobalsUniform {
    pub viewport_size: [f32; 2],
    pub specular_strength: f32,
    pub is_light: f32,
    pub pointer_pos: [f32; 2],
    pub _pad: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct CapsuleInstance {
    /// [x, y, width, height] (physical px)
    pub rect: [f32; 4],
    /// [corner_radius, border_width, active_factor, hover_factor]
    pub params: [f32; 4],
    pub bg_color: [f32; 4],
    pub border_color: [f32; 4],
    pub accent_color: [f32; 4],
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub color: Option<glyphon::Color>,
}

#[derive(Clone, Debug)]
pub struct TextCluster {
    pub bytes: std::ops::Range<usize>,
    pub x: f32,
    pub width: f32,
    pub top: f32,
    pub rtl: bool,
}

#[derive(Clone)]
pub struct TextItem {
    pub text: String,
    pub spans: Vec<TextSpan>,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub color: glyphon::Color,
    pub bold: bool,
    pub align: TextAlign,
    pub clip_y: Option<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconSource {
    File(PathBuf),
    Lucide { name: &'static str, color: u32 },
    Raster(RasterImage),
}

pub struct IconItem {
    pub source: IconSource,
    pub left: f32,
    pub top: f32,
    pub size: f32,
    height: f32,
    uv: [f32; 4],
}

impl IconItem {
    /// Map the entire raster to a flexible plot area. Use `raster` for artwork
    /// or charts (such as a donut) that must preserve their aspect ratio.
    pub fn plot(image: &RasterImage, [left, top, size, height]: [f32; 4]) -> Self {
        Self {
            source: IconSource::Raster(image.clone()),
            left,
            top,
            size,
            height,
            uv: [0., 0., 1., 1.],
        }
    }

    /// Intersect the destination and texture coordinates with a vertical viewport.
    pub fn clip_y(mut self, top: f32, bottom: f32) -> Option<Self> {
        let start = self.top.max(top);
        let end = (self.top + self.height).min(bottom);
        if end <= start {
            return None;
        }
        self.uv[1] += self.uv[3] * (start - self.top) / self.height;
        self.uv[3] *= (end - start) / self.height;
        self.top = start;
        self.height = end - start;
        Some(self)
    }

    /// Draw one lane of a shared bar plot so labels can sit between the bars.
    pub fn plot_row(image: &RasterImage, bounds: [f32; 4], index: usize, count: usize) -> Self {
        let mut item = Self::plot(image, bounds);
        let fraction = 1. / count.max(1) as f32;
        item.uv = [0., index as f32 * fraction, 1., fraction];
        item
    }

    pub fn raster(image: &RasterImage, bounds: [f32; 4], zoom: f32, pan: [f32; 2]) -> Self {
        let ([left, top, size, height], uv) = image.placement(bounds, zoom, pan);
        Self { source: IconSource::Raster(image.clone()), left, top, size, height, uv }
    }

    pub fn from_file(path: PathBuf, left: f32, top: f32, size: f32) -> Self {
        Self {
            source: IconSource::File(path),
            left,
            top,
            size,
            height: size,
            uv: [0., 0., 1., 1.],
        }
    }

    pub fn lucide(
        name: &'static str,
        color: glyphon::Color,
        left: f32,
        top: f32,
        size: f32,
    ) -> Self {
        Self {
            source: IconSource::Lucide {
                name,
                color: crate::lucide::color_to_u32(color),
            },
            left,
            top,
            size,
            height: size,
            uv: [0., 0., 1., 1.],
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct IconInstance {
    rect: [f32; 4],
    uv: [f32; 4],
}

const ICON_WGSL: &str = r#"
struct Globals {
    viewport_size: vec2<f32>,
    specular_strength: f32,
    is_light: f32,
    pointer_pos: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var icon_tex: texture_2d<f32>;
@group(1) @binding(1) var icon_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @location(0) rect: vec4<f32>, @location(1) crop: vec4<f32>) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let uv = corners[vid];
    let px = rect.xy + uv * rect.zw;
    let ndc = vec2<f32>(
        (px.x / globals.viewport_size.x) * 2.0 - 1.0,
        1.0 - (px.y / globals.viewport_size.y) * 2.0,
    );
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = crop.xy + uv * crop.zw;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(icon_tex, icon_samp, in.uv);
}
"#;

// Only retain the previous frame. Position, clip and default color are
// applied by TextArea at draw time and do not affect glyph shaping.
#[derive(Default)]
struct FrameTextCache(Vec<(TextItem, Buffer)>);

impl FrameTextCache {
    fn update(&mut self, fonts: &mut FontSystem, items: &[TextItem]) -> usize {
        self.0.truncate(items.len());
        let mut shaped = 0;
        for (idx, item) in items.iter().enumerate() {
            if let Some((old, _)) = self.0.get(idx)
                && old.font_size == item.font_size
                && old.width == item.width
                && old.height == item.height
                && old.bold == item.bold
                && old.align == item.align
                && old.text == item.text
                && old.spans == item.spans
            {
                continue;
            }
            let buffer = GlassRenderer::shape_buffer(
                fonts, &item.text, &item.spans, item.font_size,
                item.width, item.height, item.bold, item.align,
            );
            let entry = (item.clone(), buffer);
            if idx == self.0.len() {
                self.0.push(entry);
            } else {
                self.0[idx] = entry;
            }
            shaped += 1;
        }
        shaped
    }
}

pub struct GlassRenderer {
    text_cache: FrameTextCache,
    overlay_cache: FrameTextCache,
    retry_frame: bool,
    // Text rendering (glyphon + cosmic-text) — dropped before surface/device
    text_renderer: TextRenderer,
    overlay_text_renderer: TextRenderer,
    atlas: TextAtlas,
    viewport: Viewport,
    swash_cache: SwashCache,
    font_system: FontSystem,

    // Icon rendering — dropped before surface/device
    icon_cache: HashMap<(IconSource, u32), Option<wgpu::BindGroup>>,
    transient_icons: Vec<(IconSource, u32)>,
    icon_sampler: wgpu::Sampler,
    icon_bind_group_layout: wgpu::BindGroupLayout,
    icon_pipeline: wgpu::RenderPipeline,

    // Core pipelines & buffers — dropped before surface/device
    globals_bind_group: wgpu::BindGroup,
    globals_buffer: wgpu::Buffer,
    pipeline: wgpu::RenderPipeline,
    config: wgpu::SurfaceConfiguration,

    // Surface must drop before device/queue (and before wl_surface is destroyed)
    surface: wgpu::Surface<'static>,
    queue: wgpu::Queue,
    device: wgpu::Device,
    pub pointer_pos: [f32; 2],
}

impl Drop for GlassRenderer {
    fn drop(&mut self) {
        // Ensure all submitted GPU commands & Wayland swapchain presents complete
        // before wgpu::Surface and its underlying wl_surface are destroyed.
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

struct SharedGpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

static SHARED_GPU: OnceLock<SharedGpu> = OnceLock::new();

impl GlassRenderer {
    pub fn new(
        display_ptr: *mut c_void,
        surface_ptr: *mut c_void,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let raw_display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
            NonNull::new(display_ptr).ok_or("null wl_display")?,
        ));
        let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(
            NonNull::new(surface_ptr).ok_or("null wl_surface")?,
        ));

        let (surface, adapter, device, queue) = if let Some(shared) = SHARED_GPU.get() {
            let surface = unsafe {
                shared
                    .instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: Some(raw_display_handle),
                        raw_window_handle,
                    })
                    .map_err(|e| format!("create_surface_unsafe failed: {e}"))?
            };
            (
                surface,
                shared.adapter.clone(),
                shared.device.clone(),
                shared.queue.clone(),
            )
        } else {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let surface = unsafe {
                instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: Some(raw_display_handle),
                        raw_window_handle,
                    })
                    .map_err(|e| format!("create_surface_unsafe failed: {e}"))?
            };
            let adapter =
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: false,
                    ..Default::default()
                }))
                .map_err(|e| format!("request_adapter failed: {e}"))?;
            let (device, queue) =
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    label: Some("rice-shell-device"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                    ..Default::default()
                }))
                .map_err(|e| format!("request_device failed: {e}"))?;

            let _ = SHARED_GPU.set(SharedGpu {
                instance,
                adapter: adapter.clone(),
                device: device.clone(),
                queue: queue.clone(),
            });
            (surface, adapter, device, queue)
        };

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
        {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else {
            caps.alpha_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquid_glass_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader/liquid_glass.wgsl").into()),
        });

        let globals = GlobalsUniform {
            viewport_size: [config.width as f32, config.height as f32],
            specular_strength: 0.14,
            is_light: 0.0,
            pointer_pos: [-1000.0, -1000.0],
            _pad: [0.0, 0.0],
        };
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("globals_buffer"),
            contents: bytemuck::bytes_of(&globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals_bg"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("liquid_glass_pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CapsuleInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 48,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 64,
                    shader_location: 4,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("liquid_glass_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(instance_layout)],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(&device);
        let viewport = Viewport::new(&device, &cache);
        let mut atlas = TextAtlas::new(&device, &queue, &cache, format);
        let text_renderer =
            TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);
        let overlay_text_renderer =
            TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);

        let icon_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("icon_shader"),
            source: wgpu::ShaderSource::Wgsl(ICON_WGSL.into()),
        });
        let icon_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("icon_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let icon_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("icon_pl"),
            bind_group_layouts: &[Some(&bind_group_layout), Some(&icon_bind_group_layout)],
            immediate_size: 0,
        });
        let icon_instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<IconInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
        };
        let icon_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("icon_pipeline"),
            layout: Some(&icon_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &icon_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(icon_instance_layout)],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &icon_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let icon_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("icon_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        Ok(Self {
            retry_frame: false,
            transient_icons: Vec::new(),
            text_cache: FrameTextCache::default(),
            overlay_cache: FrameTextCache::default(),
            surface,
            device,
            queue,
            config,
            pipeline,
            globals_buffer,
            globals_bind_group,
            icon_pipeline,
            icon_bind_group_layout,
            icon_sampler,
            icon_cache: HashMap::new(),
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderer,
            overlay_text_renderer,
            pointer_pos: [-1000.0, -1000.0],
        })
    }

    pub fn clear_icon_cache(&mut self) {
        self.transient_icons.clear();
        self.icon_cache.clear();
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.config.width != w || self.config.height != h {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Measure the number of wrapped visual lines for `text` at `width` and `font_size`.
    pub fn measure_wrapped_line_count(&mut self, text: &str, width: f32, font_size: f32) -> usize {
        if text.is_empty() {
            return 1;
        }
        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size, font_size * 1.25),
        );
        buf.set_size(Some(width), Some(100_000.0));
        buf.set_text(
            text,
            &Attrs::new()
                .family(Family::Name("Noto Sans CJK KR"))
                .weight(Weight::NORMAL),
            Shaping::Advanced,
            None,
        );
        buf.shape_until_scroll(&mut self.font_system, false);
        buf.layout_runs().count().max(1)
    }

    /// Measure the `(x, y)` offset (relative to the `TextItem`'s top-left) of a byte cursor
    /// inside `text` using the exact same `glyphon::Buffer` shaping parameters as `render`.
    pub fn measure_cursor_offset(
        &mut self,
        text: &str,
        cursor_byte: usize,
        width: f32,
        height: f32,
        font_size: f32,
    ) -> (f32, f32) {
        if text.is_empty() || cursor_byte == 0 {
            return (0.0, 0.0);
        }
        let cursor_byte = cursor_byte.min(text.len());
        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size, font_size * 1.25),
        );
        buf.set_size(Some(width), Some(height));
        buf.set_text(
            text,
            &Attrs::new()
                .family(Family::Name("Noto Sans CJK KR"))
                .weight(Weight::NORMAL),
            Shaping::Advanced,
            None,
        );
        buf.shape_until_scroll(&mut self.font_system, false);

        let mut line_starts = Vec::new();
        line_starts.push(0usize);
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }

        let mut fallback = (0.0f32, 0.0f32);
        for run in buf.layout_runs() {
            let line_base = line_starts.get(run.line_i).copied().unwrap_or(0);
            let line_end = line_starts
                .get(run.line_i + 1)
                .map(|&s| s.saturating_sub(1))
                .unwrap_or(text.len());
            if cursor_byte < line_base || cursor_byte > line_end {
                continue;
            }
            for g in run.glyphs {
                let gs = line_base + g.start;
                let ge = line_base + g.end;
                if cursor_byte == gs {
                    return (g.x, run.line_top);
                }
                if cursor_byte > gs && cursor_byte <= ge {
                    return (g.x + g.w, run.line_top);
                }
            }
            if run
                .glyphs
                .first()
                .is_none_or(|g| line_base + g.start <= cursor_byte)
            {
                fallback = (run.line_w, run.line_top);
            }
        }
        fallback
    }

    /// Measure per-line `[x, y, w, h]` selection rectangles (relative to the `TextItem`'s top-left)
    /// covering `[start_byte, end_byte)` in `text`.
    pub fn measure_selection_range_rects(
        &mut self,
        text: &str,
        width: f32,
        height: f32,
        font_size: f32,
        start_byte: usize,
        end_byte: usize,
    ) -> Vec<[f32; 4]> {
        if text.is_empty() || start_byte >= end_byte {
            return Vec::new();
        }
        let start_byte = start_byte.min(text.len());
        let end_byte = end_byte.min(text.len());
        let buf = Self::shape_buffer(
            &mut self.font_system,
            text,
            &[],
            font_size,
            width,
            height,
            false,
            TextAlign::Left,
        );
        layout_selection_rects(&buf, text, width, font_size, start_byte, end_byte)
    }

    /// Rich-text variant of [`Self::measure_selection_range_rects`]. Uses the
    /// same span attributes (bold/italic/mono/colour) as `FrameTextCache`, so
    /// highlight bounds line up with the glyphs that are actually painted.
    #[allow(clippy::too_many_arguments)]
    pub fn measure_selection_range_rects_rich(
        &mut self,
        spans: &[TextSpan],
        text: &str,
        width: f32,
        height: f32,
        font_size: f32,
        bold: bool,
        start_byte: usize,
        end_byte: usize,
    ) -> Vec<[f32; 4]> {
        if text.is_empty() || start_byte >= end_byte {
            return Vec::new();
        }
        let start_byte = start_byte.min(text.len());
        let end_byte = end_byte.min(text.len());
        let buf = Self::shape_buffer(
            &mut self.font_system,
            text,
            spans,
            font_size,
            width,
            height,
            bold,
            TextAlign::Left,
        );
        layout_selection_rects(&buf, text, width, font_size, start_byte, end_byte)
    }

    /// Hit-test a local `(rel_x, rel_y)` point (relative to `TextItem` top-left) to a UTF-8 byte index in `text`.
    pub fn hit_test_cursor(
        &mut self,
        text: &str,
        width: f32,
        height: f32,
        font_size: f32,
        rel_x: f32,
        rel_y: f32,
    ) -> usize {
        if text.is_empty() {
            return 0;
        }
        let buf = Self::shape_buffer(
            &mut self.font_system,
            text,
            &[],
            font_size,
            width,
            height,
            false,
            TextAlign::Left,
        );
        hit_test_buffer(&buf, text, font_size, rel_x, rel_y)
    }

    pub fn measure_rich_text_height(
        &mut self,
        spans: &[TextSpan],
        max_width: f32,
        font_size: f32,
        line_height_mult: f32,
    ) -> f32 {
        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size, font_size * line_height_mult),
        );
        buf.set_size(Some(max_width.max(font_size)), Some(100_000.0));
        let default_attrs = Attrs::new().family(Family::Name("Noto Sans CJK KR"));
        let rich = spans.iter().map(|sp| {
            let mut attrs = Attrs::new().family(if sp.mono {
                Family::Name("JetBrains Mono")
            } else {
                Family::Name("Noto Sans CJK KR")
            });
            if sp.bold {
                attrs = attrs.weight(Weight::BOLD);
            }
            if sp.italic {
                attrs = attrs.style(Style::Italic);
            }
            if let Some(col) = sp.color {
                attrs = attrs.color(col);
            }
            (sp.text.as_str(), attrs)
        });
        buf.set_rich_text(rich, &default_attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        let runs = buf.layout_runs().count().max(1);
        runs as f32 * (font_size * line_height_mult)
    }

    /// A transient acquisition failure needs another frame even without input.
    /// Occluded surfaces resume on their next window event.
    pub fn needs_frame_retry(&self) -> bool {
        self.retry_frame
    }

    pub fn input_ready_before_retry(fd: &impl std::os::fd::AsFd) -> Result<bool, String> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 32_000_000,
        };
        match poll(&mut fds, Some(&timeout)) {
            Ok(n) => Ok(n > 0),
            Err(rustix::io::Errno::INTR) => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn render(
        &mut self,
        theme: &impl GlassSurfaceTheme,
        capsules: &[CapsuleInstance],
        icons: &[IconItem],
        texts: &[TextItem],
    ) -> Result<bool, String> {
        self.render_with_overlay(theme, capsules, icons, texts, &[], &[], &[])
    }

    fn prepare_icon_batch(
        &mut self,
        icons: &[IconItem],
        label: &str,
    ) -> (Option<wgpu::Buffer>, Vec<(IconSource, u32)>) {
        let mut icon_instances: Vec<IconInstance> = Vec::with_capacity(icons.len());
        let mut icon_keys: Vec<(IconSource, u32)> = Vec::with_capacity(icons.len());
        for item in icons {
            let (target_px, cache_px) = match &item.source {
                IconSource::File(path) => {
                    let px = (item.size.round().max(16.0) as u32).clamp(16, 256);
                    let key_px = if path.extension().and_then(|e| e.to_str()) == Some("svg") {
                        px
                    } else {
                        0
                    };
                    (px, key_px)
                }
                IconSource::Lucide { .. } => {
                    let px = (item.size.round().max(10.0) as u32).clamp(10, 256);
                    (px, px)
                }
                IconSource::Raster(_) => (0, 0),
            };
            let cache_key = (item.source.clone(), cache_px);
            if !self.icon_cache.contains_key(&cache_key) {
                let bg = self.load_icon_bind_group(&item.source, target_px);
                if matches!(item.source, IconSource::Raster(_)) {
                    self.transient_icons.push(cache_key.clone());
                }
                self.icon_cache.insert(cache_key.clone(), bg);
            }
            if matches!(self.icon_cache.get(&cache_key), Some(Some(_))) {
                icon_instances.push(IconInstance {
                    rect: [item.left, item.top, item.size, item.height],
                    uv: item.uv,
                });
                icon_keys.push(cache_key);
            }
        }

        let icon_buffer = if !icon_instances.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(label),
                        contents: bytemuck::cast_slice(&icon_instances),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        } else {
            None
        };
        (icon_buffer, icon_keys)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_with_overlay(
        &mut self,
        theme: &impl GlassSurfaceTheme,
        capsules: &[CapsuleInstance],
        icons: &[IconItem],
        texts: &[TextItem],
        overlay_capsules: &[CapsuleInstance],
        overlay_icons: &[IconItem],
        overlay_texts: &[TextItem],
    ) -> Result<bool, String> {
        let globals = GlobalsUniform {
            viewport_size: [self.config.width as f32, self.config.height as f32],
            specular_strength: theme.specular_strength(),
            is_light: theme.is_light(),
            pointer_pos: self.pointer_pos,
            _pad: [0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        self.viewport.update(
            &self.queue,
            glyphon::Resolution {
                width: self.config.width,
                height: self.config.height,
            },
        );

        fn build_areas<'a>(items: &[TextItem], cache: &'a FrameTextCache) -> Vec<TextArea<'a>> {
            items
                .iter()
                .zip(cache.0.iter())
                .map(|(item, (_, buf))| {
                    let raw_top = item.top as i32;
                    let raw_bottom = (item.top + item.height) as i32;
                    let (bound_top, bound_bottom) = if let Some([min_y, max_y]) = item.clip_y {
                        (raw_top.max(min_y as i32), raw_bottom.min(max_y as i32))
                    } else {
                        (raw_top, raw_bottom)
                    };
                    TextArea {
                        buffer: buf,
                        left: item.left,
                        top: item.top,
                        scale: 1.0,
                        bounds: TextBounds {
                            left: item.left as i32,
                            top: bound_top,
                            right: (item.left + item.width) as i32,
                            bottom: bound_bottom.max(bound_top),
                        },
                        default_color: item.color,
                        custom_glyphs: &[],
                    }
                })
                .collect()
        }

        self.text_cache.update(&mut self.font_system, texts);
        let text_areas = build_areas(texts, &self.text_cache);
        self.text_renderer
            .prepare(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                text_areas,
                &mut self.swash_cache,
            )
            .map_err(|e| format!("text prepare failed: {e:?}"))?;

        let has_overlay =
            !overlay_capsules.is_empty() || !overlay_icons.is_empty() || !overlay_texts.is_empty();
        self.overlay_cache.update(&mut self.font_system, overlay_texts);
        if !overlay_texts.is_empty() {
            let ov_areas = build_areas(overlay_texts, &self.overlay_cache);
            self.overlay_text_renderer
                .prepare(
                    &self.device,
                    &self.queue,
                    &mut self.font_system,
                    &mut self.atlas,
                    &self.viewport,
                    ov_areas,
                    &mut self.swash_cache,
                )
                .map_err(|e| format!("overlay text prepare failed: {e:?}"))?;
        }

        self.retry_frame = false;
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.retry_frame = true;
                eprintln!("surface lost/outdated — reconfiguring (redraw required)");
                self.surface.configure(&self.device, &self.config);
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                self.retry_frame = true;
                eprintln!("surface acquire timeout — skipping frame (redraw required)");
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("surface validation error".to_string());
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        // Keep in-memory pixels only while visible. Static icons still use
        // the normal cache, and a video cannot accumulate previous frames.
        self.transient_icons.retain(|key| {
            let visible = icons.iter().chain(overlay_icons).any(|i| i.source == key.0);
            if !visible {
                self.icon_cache.remove(key);
            }
            visible
        });
        let (icon_buffer, icon_keys) = self.prepare_icon_batch(icons, "icon_instances");
        let (overlay_icon_buffer, overlay_icon_keys) = if !overlay_icons.is_empty() {
            self.prepare_icon_batch(overlay_icons, "overlay_icon_instances")
        } else {
            (None, Vec::new())
        };

        let instance_buffer = if !capsules.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("capsule_instances"),
                        contents: bytemuck::cast_slice(capsules),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        } else {
            None
        };

        let overlay_instance_buffer = if !overlay_capsules.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("overlay_capsule_instances"),
                        contents: bytemuck::cast_slice(overlay_capsules),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        } else {
            None
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rice_shell_encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("liquid_glass_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });

            // 1. Base pass: capsules -> icons -> texts
            if let Some(ref ibuf) = instance_buffer {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, ibuf.slice(..));
                pass.draw(0..6, 0..capsules.len() as u32);
            }

            if let Some(ref vbuf) = icon_buffer {
                pass.set_pipeline(&self.icon_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, vbuf.slice(..));
                for (idx, key) in icon_keys.iter().enumerate() {
                    if let Some(Some(bg)) = self.icon_cache.get(key) {
                        pass.set_bind_group(1, bg, &[]);
                        pass.draw(0..6, idx as u32..(idx as u32 + 1));
                    }
                }
            }

            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .map_err(|e| format!("text render failed: {e:?}"))?;

            // 2. Overlay pass: overlay_capsules -> overlay_icons -> overlay_texts
            if has_overlay {
                if let Some(ref ibuf) = overlay_instance_buffer {
                    pass.set_pipeline(&self.pipeline);
                    pass.set_bind_group(0, &self.globals_bind_group, &[]);
                    pass.set_vertex_buffer(0, ibuf.slice(..));
                    pass.draw(0..6, 0..overlay_capsules.len() as u32);
                }

                if let Some(ref vbuf) = overlay_icon_buffer {
                    pass.set_pipeline(&self.icon_pipeline);
                    pass.set_bind_group(0, &self.globals_bind_group, &[]);
                    pass.set_vertex_buffer(0, vbuf.slice(..));
                    for (idx, key) in overlay_icon_keys.iter().enumerate() {
                        if let Some(Some(bg)) = self.icon_cache.get(key) {
                            pass.set_bind_group(1, bg, &[]);
                            pass.draw(0..6, idx as u32..(idx as u32 + 1));
                        }
                    }
                }

                if !overlay_texts.is_empty() {
                    self.overlay_text_renderer
                        .render(&self.atlas, &self.viewport, &mut pass)
                        .map_err(|e| format!("overlay text render failed: {e:?}"))?;
                }
            }
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        self.atlas.trim();

        Ok(true)
    }

    fn load_icon_bind_group(&self, source: &IconSource, target_px: u32) -> Option<wgpu::BindGroup> {
        let (w, h, rgba) = match source {
            IconSource::File(path) => decode_icon_rgba(path, target_px)?,
            IconSource::Lucide { name, color } => {
                crate::lucide::rasterize_lucide(name, target_px, *color)?
            }
            IconSource::Raster(image) => {
                return self.upload_rgba(image.width(), image.height(), image.pixels());
            }
        };
        self.upload_rgba(w, h, &rgba)
    }

    fn upload_rgba(&self, w: u32, h: u32, rgba: &[u8]) -> Option<wgpu::BindGroup> {
        if w == 0 || h == 0 || rgba.len() != (w as usize).checked_mul(h as usize)?.checked_mul(4)? {
            return None;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("app_icon_tex"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("app_icon_bg"),
            layout: &self.icon_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.icon_sampler),
                },
            ],
        }))
    }
}

fn decode_icon_rgba(path: &Path, target_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    match ext.as_str() {
        "svg" => {
            let data = std::fs::read(path).ok()?;
            let opt = resvg::usvg::Options::default();
            let tree = resvg::usvg::Tree::from_data(&data, &opt).ok()?;
            let size = tree.size();
            let scale = (target_px as f32 / size.width().max(1.0))
                .min(target_px as f32 / size.height().max(1.0));
            let tx = (target_px as f32 - size.width() * scale) * 0.5;
            let ty = (target_px as f32 - size.height() * scale) * 0.5;
            let transform =
                resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
            let mut pixmap = resvg::tiny_skia::Pixmap::new(target_px, target_px)?;
            resvg::render(&tree, transform, &mut pixmap.as_mut());
            Some((target_px, target_px, pixmap.take()))
        }
        "png" => {
            let file = std::fs::File::open(path).ok()?;
            let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
            decoder
                .set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut reader = decoder.read_info().ok()?;
            let mut buf = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut buf).ok()?;
            let raw = &buf[..info.buffer_size()];
            let px_count = (info.width * info.height) as usize;
            let mut rgba = Vec::with_capacity(px_count * 4);
            match info.color_type {
                png::ColorType::Rgba => {
                    for ch in raw.as_chunks::<4>().0.iter() {
                        let a = ch[3] as u16;
                        rgba.push(((ch[0] as u16 * a + 127) / 255) as u8);
                        rgba.push(((ch[1] as u16 * a + 127) / 255) as u8);
                        rgba.push(((ch[2] as u16 * a + 127) / 255) as u8);
                        rgba.push(ch[3]);
                    }
                }
                png::ColorType::Rgb => {
                    for ch in raw.as_chunks::<3>().0.iter() {
                        rgba.extend_from_slice(&[ch[0], ch[1], ch[2], 255]);
                    }
                }
                png::ColorType::GrayscaleAlpha => {
                    for ch in raw.as_chunks::<2>().0.iter() {
                        let a = ch[1] as u16;
                        let g = ((ch[0] as u16 * a + 127) / 255) as u8;
                        rgba.extend_from_slice(&[g, g, g, ch[1]]);
                    }
                }
                png::ColorType::Grayscale => {
                    for &g in raw {
                        rgba.extend_from_slice(&[g, g, g, 255]);
                    }
                }
                png::ColorType::Indexed => return None,
            }
            Some((info.width, info.height, rgba))
        }
        _ => None,
    }
}

impl TextMeasurer for GlassRenderer {
    fn text_clusters(&mut self, item: &TextItem) -> Vec<TextCluster> {
        item.clusters(&mut self.font_system)
    }

    fn measure_cursor_offset(
        &mut self,
        text: &str,
        byte_pos: usize,
        max_w: f32,
        max_h: f32,
        font_size: f32,
    ) -> (f32, f32) {
        GlassRenderer::measure_cursor_offset(self, text, byte_pos, max_w, max_h, font_size)
    }

    fn measure_selection_range_rects(
        &mut self,
        text: &str,
        max_w: f32,
        max_h: f32,
        font_size: f32,
        start: usize,
        end: usize,
    ) -> Vec<[f32; 4]> {
        GlassRenderer::measure_selection_range_rects(
            self, text, max_w, max_h, font_size, start, end,
        )
    }

    fn measure_selection_range_rects_rich(
        &mut self,
        spans: &[TextSpan],
        text: &str,
        max_w: f32,
        max_h: f32,
        font_size: f32,
        bold: bool,
        start: usize,
        end: usize,
    ) -> Vec<[f32; 4]> {
        GlassRenderer::measure_selection_range_rects_rich(
            self, spans, text, max_w, max_h, font_size, bold, start, end,
        )
    }

    fn measure_wrapped_line_count(&mut self, text: &str, max_w: f32, font_size: f32) -> usize {
        GlassRenderer::measure_wrapped_line_count(self, text, max_w, font_size)
    }

    fn measure_rich_text_height(
        &mut self,
        spans: &[TextSpan],
        max_w: f32,
        font_size: f32,
        line_mult: f32,
    ) -> f32 {
        GlassRenderer::measure_rich_text_height(self, spans, max_w, font_size, line_mult)
    }

    fn clear_icon_cache(&mut self) {
        GlassRenderer::clear_icon_cache(self)
    }
}

impl GlassRenderer {
    /// Build a shaped cosmic-text buffer using exactly the attributes the renderer
    /// paints with, so measurement and rendering share one layout.
    #[allow(clippy::too_many_arguments)]
    fn shape_buffer(
        font_system: &mut FontSystem,
        text: &str,
        spans: &[TextSpan],
        font_size: f32,
        width: f32,
        height: f32,
        bold: bool,
        align: TextAlign,
    ) -> Buffer {
        let mut buf = Buffer::new(font_system, Metrics::new(font_size, font_size * 1.25));
        buf.set_size(Some(width), Some(height));
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let align = match align {
            TextAlign::Left => None,
            TextAlign::Center => Some(Align::Center),
            TextAlign::Right => Some(Align::Right),
        };
        let default_attrs = Attrs::new()
            .family(Family::Name("Noto Sans CJK KR"))
            .weight(weight);
        if spans.is_empty() {
            buf.set_text(text, &default_attrs, Shaping::Advanced, align);
        } else {
            let rich = spans.iter().map(|sp| {
                let mut attrs = Attrs::new().family(if sp.mono {
                    Family::Name("JetBrains Mono")
                } else {
                    Family::Name("Noto Sans CJK KR")
                });
                if sp.bold || bold {
                    attrs = attrs.weight(Weight::BOLD);
                }
                if sp.italic {
                    attrs = attrs.style(Style::Italic);
                }
                if let Some(col) = sp.color {
                    attrs = attrs.color(col);
                }
                (sp.text.as_str(), attrs)
            });
            buf.set_rich_text(rich, &default_attrs, Shaping::Advanced, align);
        }
        buf.shape_until_scroll(font_system, false);
        buf
    }

    /// Hit-test `(rel_x, rel_y)` against the same rich-text layout used for rendering.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_test_cursor_rich(
        &mut self,
        spans: &[TextSpan],
        text: &str,
        width: f32,
        height: f32,
        font_size: f32,
        bold: bool,
        rel_x: f32,
        rel_y: f32,
    ) -> usize {
        if text.is_empty() {
            return 0;
        }
        let buf = Self::shape_buffer(
            &mut self.font_system,
            text,
            spans,
            font_size,
            width,
            height,
            bold,
            TextAlign::Left,
        );
        hit_test_buffer(&buf, text, font_size, rel_x, rel_y)
    }
}

impl TextItem {
    pub fn clusters(&self, fonts: &mut FontSystem) -> Vec<TextCluster> {
        let buf = GlassRenderer::shape_buffer(
            fonts,
            &self.text,
            &self.spans,
            self.font_size,
            self.width,
            self.height,
            self.bold,
            self.align,
        );
        let mut result = Vec::new();
        let mut line = 0;
        let mut base = 0;
        for run in buf.layout_runs() {
            while line < run.line_i {
                let s = &buf.lines[line];
                base += s.text().len() + s.ending().as_str().len();
                line += 1;
            }
            for g in run.glyphs {
                result.push(TextCluster {
                    bytes: base + g.start..base + g.end,
                    x: g.x,
                    width: g.w,
                    top: run.line_top,
                    rtl: g.level.is_rtl(),
                });
            }
        }
        result
    }
}

fn layout_selection_rects(
    buf: &Buffer,
    text: &str,
    width: f32,
    font_size: f32,
    start_byte: usize,
    end_byte: usize,
) -> Vec<[f32; 4]> {
    let line_h = font_size * 1.25;
    let mut line_starts = Vec::new();
    line_starts.push(0usize);
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }

    let mut rects = Vec::new();
    for run in buf.layout_runs() {
        let line_base = line_starts.get(run.line_i).copied().unwrap_or(0);
        if run.glyphs.is_empty() {
            if start_byte <= line_base && end_byte > line_base {
                rects.push([0.0, run.line_top, (font_size * 0.35).min(width), line_h]);
            }
            continue;
        }
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        for g in run.glyphs {
            let gs = line_base + g.start;
            let ge = line_base + g.end;
            if ge > start_byte && gs < end_byte {
                min_x = min_x.min(g.x);
                max_x = max_x.max(g.x + g.w);
            }
        }
        if min_x < max_x {
            let clamped_x = min_x.max(0.0);
            let rw = (max_x - clamped_x).min(width - clamped_x).max(2.0);
            rects.push([clamped_x, run.line_top, rw, line_h]);
        }
    }
    rects
}

fn hit_test_buffer(buf: &Buffer, text: &str, font_size: f32, rel_x: f32, rel_y: f32) -> usize {
    let line_h = font_size * 1.25;
    let mut line_starts = Vec::new();
    line_starts.push(0usize);
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }

    let runs: Vec<_> = buf.layout_runs().collect();
    if runs.is_empty() {
        return 0;
    }
    let target_run = runs
        .iter()
        .find(|r| rel_y < r.line_top + line_h)
        .unwrap_or_else(|| runs.last().unwrap());

    let line_base = line_starts.get(target_run.line_i).copied().unwrap_or(0);
    if target_run.glyphs.is_empty() {
        return line_base.min(text.len());
    }
    if rel_x <= 0.0 {
        return (line_base + target_run.glyphs[0].start).min(text.len());
    }
    for g in target_run.glyphs {
        if rel_x < g.x + g.w * 0.5 {
            return (line_base + g.start).min(text.len());
        }
    }
    let last = target_run.glyphs.last().unwrap();
    (line_base + last.end).min(text.len())
}

#[cfg(test)]
mod measurement_tests {
    use super::*;

    #[test]
    fn frame_retry_wakes_without_input_and_detects_ready_events() {
        use std::io::Write;
        let (mut tx, rx) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(!GlassRenderer::input_ready_before_retry(&rx).unwrap());
        tx.write_all(b"event").unwrap();
        assert!(GlassRenderer::input_ready_before_retry(&rx).unwrap());
    }

    fn span(text: &str, bold: bool) -> TextSpan {
        TextSpan {
            text: text.to_string(),
            bold,
            italic: false,
            mono: false,
            color: None,
        }
    }

    #[test]
    fn text_cache_reuses_only_unchanged_layouts() {
        let mut fonts = FontSystem::new();
        let mut cache = FrameTextCache::default();
        let mut items: Vec<_> = (0..80).map(|i| TextItem {
            text: format!("터미널 output {i}"),
            spans: vec![],
            left: 0.0, top: i as f32 * 20.0,
            width: 440.0, height: 20.0, font_size: 14.0,
            color: glyphon::Color::rgb(255, 255, 255),
            bold: false, align: TextAlign::Left, clip_y: None,
        }).collect();
        assert_eq!(cache.update(&mut fonts, &items), 80);
        items[0].top += 2.0;
        items[1].color = glyphon::Color::rgb(0, 0, 0);
        assert_eq!(cache.update(&mut fonts, &items), 0);
        items[0].text.push('!');
        items[1].spans.push(span("bold", true));
        items[2].width -= 10.0;
        items[3].align = TextAlign::Center;
        assert_eq!(cache.update(&mut fonts, &items), 4);
        items[1].spans[0].italic = true;
        assert_eq!(cache.update(&mut fonts, &items), 1);
        cache.update(&mut fonts, &[]);
        assert!(cache.0.is_empty());
    }

    #[test]
    fn rich_selection_rects_match_rendered_glyph_advances() {
        let mut font_system = FontSystem::new();
        let spans = vec![
            span("plain ", false),
            span("bold", true),
            span(" tail", false),
        ];
        let text: String = spans.iter().map(|sp| sp.text.as_str()).collect();

        let rich_buf = GlassRenderer::shape_buffer(
            &mut font_system,
            &text,
            &spans,
            14.0,
            400.0,
            1_000.0,
            false,
            TextAlign::Left,
        );
        let plain_buf = GlassRenderer::shape_buffer(
            &mut font_system,
            &text,
            &[],
            14.0,
            400.0,
            1_000.0,
            false,
            TextAlign::Left,
        );
        let rich = layout_selection_rects(&rich_buf, &text, 400.0, 14.0, 0, text.len());
        let plain = layout_selection_rects(&plain_buf, &text, 400.0, 14.0, 0, text.len());

        assert!(!rich.is_empty() && !plain.is_empty());
        let right = |rects: &[[f32; 4]]| rects[0][0] + rects[0][2];
        assert!(
            right(&rich) > right(&plain),
            "rich layout must be wider than plain: rich={} plain={}",
            right(&rich),
            right(&plain)
        );
    }
}
