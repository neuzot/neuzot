use bytemuck::{Pod, Zeroable};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
};
use std::ffi::c_void;
use std::fs::File;
use std::io::BufReader;
use std::ptr::NonNull;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct ZoomUniform {
    viewport: [f32; 2],
    pan: [f32; 2],
    zoom: f32,
    _pad: [f32; 3],
}

struct ZoomRenderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group_nearest: wgpu::BindGroup,
    bind_group_linear: wgpu::BindGroup,
}

impl ZoomRenderer {
    fn new(
        display_ptr: *mut c_void,
        surface_ptr: *mut c_void,
        width: u32,
        height: u32,
        img_w: u32,
        img_h: u32,
        img_rgba: &[u8],
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let raw_display_handle = Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
            NonNull::new(display_ptr).ok_or("null wl_display")?,
        )));
        let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(
            NonNull::new(surface_ptr).ok_or("null wl_surface")?,
        ));
        let surface = unsafe {
            instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle,
                    raw_window_handle,
                })
                .map_err(|e| format!("create_surface_unsafe: {e}"))?
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("request_adapter: {e}"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("zoom-device"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| format!("request_device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let tex = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("zoom_capture_tex"),
                size: wgpu::Extent3d {
                    width: img_w.max(1),
                    height: img_h.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            img_rgba,
        );
        let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let uniform = ZoomUniform {
            viewport: [config.width as f32, config.height as f32],
            pan: [0.0, 0.0],
            zoom: 2.0,
            _pad: [0.0; 3],
        };
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("zoom_uniform"),
            contents: bytemuck::bytes_of(&uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("zoom_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let make_bg = |sampler: &wgpu::Sampler| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zoom_bg"),
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&tex_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        };

        let bind_group_nearest = make_bg(&sampler_nearest);
        let bind_group_linear = make_bg(&sampler_linear);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("zoom_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader/zoom.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("zoom_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("zoom_pipeline"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            uniform_buf,
            bind_group_nearest,
            bind_group_linear,
        })
    }

    fn resize(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.config.width != w || self.config.height != h {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    fn render(&mut self, pan: [f32; 2], zoom: f32, pixel_mode: bool) {
        let u = ZoomUniform {
            viewport: [self.config.width as f32, self.config.height as f32],
            pan,
            zoom,
            _pad: [0.0; 3],
        };
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("zoom_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(
                0,
                if pixel_mode {
                    &self.bind_group_nearest
                } else {
                    &self.bind_group_linear
                },
                &[],
            );
            pass.draw(0..6, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
    }
}

struct ZoomState {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    conn: Connection,
    renderer: Option<ZoomRenderer>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,

    img_w: u32,
    img_h: u32,
    img_rgba: Vec<u8>,

    width: u32,
    height: u32,
    scale: i32,
    configured: bool,
    should_quit: bool,

    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    pixel_mode: bool,
    dragging: bool,
    last_pos: (f32, f32),
    cursor_pos: (f32, f32),
    dirty: bool,
}

impl ZoomState {
    fn clamp_pan(&mut self) {
        let s = self.scale.max(1) as f32;
        let vw = self.width as f32 * s;
        let vh = self.height as f32 * s;
        let max_x = ((vw * self.zoom - vw) * 0.5).max(0.0);
        let max_y = ((vh * self.zoom - vh) * 0.5).max(0.0);
        self.pan_x = self.pan_x.clamp(-max_x, max_x);
        self.pan_y = self.pan_y.clamp(-max_y, max_y);
    }

    fn set_zoom_at(&mut self, new_zoom: f32, cursor_x: f32, cursor_y: f32) {
        let s = self.scale.max(1) as f32;
        let clamped = new_zoom.clamp(1.0, 16.0);
        let factor = clamped / self.zoom;
        let cx = cursor_x * s - (self.width as f32 * s * 0.5);
        let cy = cursor_y * s - (self.height as f32 * s * 0.5);
        self.pan_x = (self.pan_x - cx) * factor + cx;
        self.pan_y = (self.pan_y - cy) * factor + cy;
        self.zoom = clamped;
        self.clamp_pan();
        self.dirty = true;
    }

    fn draw(&mut self) {
        if !self.configured {
            return;
        }
        if let Some(ref mut r) = self.renderer {
            r.render([self.pan_x, self.pan_y], self.zoom, self.pixel_mode);
        }
        self.dirty = false;
    }
}

impl CompositorHandler for ZoomState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        self.scale = new_factor.max(1);
        if let Some(ref mut r) = self.renderer {
            r.resize(
                self.width * self.scale as u32,
                self.height * self.scale as u32,
            );
        }
        self.dirty = true;
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for ZoomState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for ZoomState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.should_quit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let w = if configure.new_size.0 == 0 {
            1920
        } else {
            configure.new_size.0
        };
        let h = if configure.new_size.1 == 0 {
            1080
        } else {
            configure.new_size.1
        };
        self.width = w;
        self.height = h;
        self.configured = true;

        let phys_w = w * self.scale.max(1) as u32;
        let phys_h = h * self.scale.max(1) as u32;

        if self.renderer.is_none() {
            let dp = self.conn.backend().display_ptr() as *mut c_void;
            let sp = layer.wl_surface().id().as_ptr() as *mut c_void;
            match ZoomRenderer::new(
                dp,
                sp,
                phys_w,
                phys_h,
                self.img_w,
                self.img_h,
                &self.img_rgba,
            ) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    eprintln!("ZoomRenderer init error: {e}");
                    self.should_quit = true;
                    return;
                }
            }
        } else if let Some(ref mut r) = self.renderer {
            r.resize(phys_w, phys_h);
        }

        layer.wl_surface().set_buffer_scale(self.scale.max(1));
        self.dirty = true;
        self.draw();
    }
}

impl SeatHandler for ZoomState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
        if cap == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ZoomState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Key {
            key,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } = event
        {
            match key {
                1 => state.should_quit = true, // Esc
                25 => {
                    // P: Pixel vs Smooth
                    state.pixel_mode = !state.pixel_mode;
                    state.dirty = true;
                }
                11 | 19 => {
                    // 0 or R: Reset
                    state.zoom = 1.0;
                    state.pan_x = 0.0;
                    state.pan_y = 0.0;
                    state.dirty = true;
                }
                _ => {}
            }
        }
    }
}

impl PointerHandler for ZoomState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let s = self.scale.max(1) as f32;
        for ev in events {
            match ev.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    let pos = (ev.position.0 as f32, ev.position.1 as f32);
                    self.cursor_pos = pos;
                    if self.dragging {
                        self.pan_x += (pos.0 - self.last_pos.0) * s;
                        self.pan_y += (pos.1 - self.last_pos.1) * s;
                        self.last_pos = pos;
                        self.clamp_pan();
                        self.dirty = true;
                    }
                }
                PointerEventKind::Press { button: 272, .. } => {
                    self.dragging = true;
                    self.last_pos = (ev.position.0 as f32, ev.position.1 as f32);
                }
                PointerEventKind::Release { button: 272, .. } => {
                    self.dragging = false;
                }
                PointerEventKind::Press { button: 273, .. } => {
                    self.should_quit = true; // Right click exits
                }
                PointerEventKind::Axis { vertical, .. }
                    if (vertical.discrete != 0 || vertical.absolute.abs() > 0.0) =>
                {
                    let up = if vertical.discrete != 0 {
                        vertical.discrete < 0
                    } else {
                        vertical.absolute < 0.0
                    };
                    let factor = if up { 1.25 } else { 0.8 };
                    let (cx, cy) = self.cursor_pos;
                    self.set_zoom_at(self.zoom * factor, cx, cy);
                }
                _ => {}
            }
        }
    }
}

impl ProvidesRegistryState for ZoomState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_dispatch2!(ZoomState);
delegate_registry!(ZoomState);

fn load_png_rgba(path: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let file = File::open(path).map_err(|e| format!("open {path}: {e}"))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| format!("png info: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("png frame: {e}"))?;
    buf.truncate(info.buffer_size());

    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return Err(format!("Unsupported PNG color type: {:?}", info.color_type)),
    };
    Ok((info.width, info.height, rgba))
}

pub fn run_zoom() {
    let (img_w, img_h, img_rgba) =
        load_png_rgba("/tmp/screen-zoom-cap.png").expect("Failed to load /tmp/screen-zoom-cap.png");

    let conn = Connection::connect_to_env().expect("Failed to connect to Wayland display");
    let (globals, event_queue) = wayland_client::globals::registry_queue_init(&conn)
        .expect("Failed to init Wayland registry");
    let qh = event_queue.handle();

    let compositor_state =
        CompositorState::bind(&globals, &qh).expect("wl_compositor not available");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("wlr_layer_shell not available");

    let surface = compositor_state.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("rice-shell-zoom"),
        None,
    );
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.commit();

    let mut state = ZoomState {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        conn: conn.clone(),
        renderer: None,
        pointer: None,
        keyboard: None,
        img_w,
        img_h,
        img_rgba,
        width: 1920,
        height: 1080,
        scale: 1,
        configured: false,
        should_quit: false,
        zoom: 2.0,
        pan_x: 0.0,
        pan_y: 0.0,
        pixel_mode: true,
        dragging: false,
        last_pos: (0.0, 0.0),
        cursor_pos: (960.0, 540.0),
        dirty: false,
    };

    let mut event_loop: EventLoop<ZoomState> =
        EventLoop::try_new().expect("Failed to create EventLoop");
    WaylandSource::new(conn, event_queue)
        .insert(event_loop.handle())
        .expect("Failed to insert WaylandSource");

    while !state.should_quit {
        event_loop
            .dispatch(None, &mut state)
            .expect("EventLoop dispatch failed");
        if state.dirty {
            state.draw();
        }
    }
}
