//! One device and pipeline per daemon. Only the presentation surface belongs to a gesture.
use crate::{
    actions::slots_for_settings,
    context::AppCategory,
    math::*,
    render::{DialRenderer, slot_to_frame_idx},
    theme::*,
};
use raw_window_handle::{WaylandDisplayHandle, WaylandWindowHandle};
use smithay_client_toolkit::shell::{WaylandSurface, wlr_layer::LayerSurface};
use std::ptr::NonNull;
use wayland_client::{Connection, Proxy};
use wgpu::util::DeviceExt;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

fn shader() -> String {
    let mut src = String::new();
    for (name, value) in [
        ("CENTER", CORE),
        ("CARD", R_CARD),
        ("DIAG", R_DIAG),
        ("INNER", R_INNER),
        ("HALF", SPAN_CARD * 0.5),
    ] {
        src.push_str(&format!("const {name}: f32 = {value:?};\n"));
    }
    for (name, value) in [
        ("ACT", SLOT_ACT_START),
        ("CARD_BG", SLOT_DEF_CARD_START),
        ("DIAG_BG", SLOT_DEF_DIAG_START),
        ("DIVIDER", DIV_PEN),
        ("RING", CORE_RING1),
        ("RING2", CORE_RING2),
        ("CORE_BG", CORE_BG),
        ("LIGHT", CYAN),
    ] {
        src.push_str(&format!("const {name}: u32 = {value}u;\n"));
    }
    src + include_str!("dial.wgsl")
}

// Field order keeps the native handles alive until wgpu has destroyed the swapchain.
struct Target {
    surface: wgpu::Surface<'static>,
    _layer: LayerSurface,
    _connection: Connection,
}

pub struct DialGpu {
    target: Option<Target>,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    context: Option<(AppCategory, String, neuzot_ui::UiLanguage)>,
    labels: [Option<wgpu::BindGroup>; 9],
}

impl DialGpu {
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        if !cfg!(test)
            && std::env::var_os("NEUZOT_TEST_CHILD").is_none()
            && info.device_type == wgpu::DeviceType::Cpu
        {
            return Err("software adapter".into());
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .map_err(|e| e.to_string())?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ping dial"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ping dial"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(FORMAT.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        if let Some(err) = pollster::block_on(scope.pop()) {
            return Err(err.to_string());
        }
        eprintln!("[neuzot-pingdial] Vulkan dial: {}", info.name);
        Ok(Self {
            target: None,
            instance,
            adapter,
            device,
            queue,
            pipeline,
            context: None,
            labels: Default::default(),
        })
    }

    pub fn hide(&mut self) {
        self.target = None;
    }
    pub fn invalidate(&mut self) {
        self.context = None;
        self.labels = Default::default();
    }

    pub(crate) fn attach(&mut self, conn: &Connection, layer: &LayerSurface) -> Result<(), String> {
        let display = NonNull::new(conn.backend().display_ptr().cast()).ok_or("no display")?;
        let window = NonNull::new(layer.wl_surface().id().as_ptr().cast()).ok_or("no surface")?;
        // SAFETY: Target owns clones of both handles for the entire surface lifetime.
        let surface = unsafe {
            self.instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(WaylandDisplayHandle::new(display).into()),
                    raw_window_handle: WaylandWindowHandle::new(window).into(),
                })
        }
        .map_err(|e| e.to_string())?;
        let caps = surface.get_capabilities(&self.adapter);
        let alpha = wgpu::CompositeAlphaMode::PreMultiplied;
        if !caps.formats.contains(&FORMAT) || !caps.alpha_modes.contains(&alpha) {
            return Err("transparent BGRA unavailable".into());
        }
        let mut config = surface
            .get_default_config(&self.adapter, GUI_SIZE, GUI_SIZE)
            .ok_or("no surface config")?;
        config.format = FORMAT;
        config.alpha_mode = alpha;
        surface.configure(&self.device, &config);
        self.target = Some(Target {
            surface,
            _layer: layer.clone(),
            _connection: conn.clone(),
        });
        Ok(())
    }

    fn upload(&self, pixels: &tiny_skia::Pixmap) -> wgpu::BindGroup {
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: Some("dial foreground"),
                size: wgpu::Extent3d {
                    width: GUI_SIZE,
                    height: GUI_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            Default::default(),
            pixels.data(),
        );
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&Default::default()),
                ),
            }],
        })
    }

    pub fn draw(
        &mut self,
        conn: &Connection,
        layer: &LayerSurface,
        renderer: &mut DialRenderer,
        ctx: &crate::context::WindowContext,
        icon: Option<&tiny_skia::Pixmap>,
        idx: i32,
    ) -> Result<(), String> {
        if self.target.is_none() {
            self.attach(conn, layer)?;
        }
        let key = (ctx.category, ctx.app_id.clone(), renderer.language);
        if self.context.as_ref() != Some(&key) {
            self.invalidate();
            self.context = Some(key);
        }
        let state = slot_to_frame_idx(idx);
        if self.labels[state].is_none() {
            let pixmap = renderer.foreground(
                idx,
                &crate::context::format_display_name(&ctx.app_id, ctx.category, renderer.language),
                &slots_for_settings(ctx.category, renderer.language, &renderer.dial),
                icon,
                tiny_skia::Pixmap::new(GUI_SIZE, GUI_SIZE).unwrap(),
            );
            self.labels[state] = Some(self.upload(&pixmap));
        }
        let frame = match self.target.as_ref().unwrap().surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => return Err("could not acquire dial frame".into()),
        };
        self.paint(&frame.texture, state);
        self.queue.present(frame);
        Ok(())
    }

    fn paint(&self, texture: &wgpu::Texture, state: usize) {
        let view = texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, self.labels[state].as_ref().unwrap(), &[]);
            pass.draw(0..3, state as u32..state as u32 + 1);
        }
        self.queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_corners_and_eight_highlights() {
        let mut gpu = match DialGpu::new() {
            Ok(gpu) => gpu,
            Err(e) if e.contains("No suitable") => return,
            Err(e) => panic!("{e}"),
        };
        let size = wgpu::Extent3d {
            width: GUI_SIZE,
            height: GUI_SIZE,
            depth_or_array_layers: 1,
        };
        let output = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let stride = (GUI_SIZE * 4).next_multiple_of(256);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (stride * GUI_SIZE) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let empty = tiny_skia::Pixmap::new(GUI_SIZE, GUI_SIZE).unwrap();
        for state in 0..=8 {
            gpu.labels[state] = Some(gpu.upload(&empty));
            gpu.paint(&output, state);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                output.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: None,
                    },
                },
                size,
            );
            gpu.queue.submit([encoder.finish()]);
            buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let pixels = buf.slice(..).get_mapped_range().unwrap();
            assert_eq!(pixels[3], 0);
            for i in 0..8 {
                let a = slot_center_deg(i).to_radians();
                let x = (CORE + 87. * a.sin()) as usize;
                let y = (CORE - 87. * a.cos()) as usize;
                assert_eq!(pixels[y * stride as usize + x * 4] > 65, state == i + 1);
            }
            drop(pixels);
            buf.unmap();
        }
    }
}
