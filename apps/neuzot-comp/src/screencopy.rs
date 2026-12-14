use std::{
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                Kind,
            },
            gles::{GlesRenderer, GlesTarget, GlesTexture},
            utils::draw_render_elements,
            Bind, Color32F, ExportMem, Frame, Offscreen, Renderer,
        },
    },
    output::Output,
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            backend::GlobalId,
            protocol::{wl_buffer::WlBuffer, wl_shm},
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    utils::{Buffer as BufferCoord, Physical, Point, Rectangle, Size, Transform},
    wayland::shm::{with_buffer_contents, with_buffer_contents_mut},
};
use tracing::{debug, warn};

use crate::state::NeuzotCompState;

pub struct ScreencopyManagerState {
    _global: GlobalId,
}

impl ScreencopyManagerState {
    pub fn new<D>(display: &DisplayHandle) -> Self
    where
        D: GlobalDispatch<ZwlrScreencopyManagerV1, ()> + 'static,
    {
        let global = display.create_global::<D, ZwlrScreencopyManagerV1, _>(3, ());
        Self { _global: global }
    }
}

#[derive(Debug, Clone)]
struct ScreencopyFrameInfo {
    output: Output,
    region: Rectangle<i32, BufferCoord>,
    overlay_cursor: bool,
    copied: bool,
}

pub struct ScreencopyFrameData {
    inner: Mutex<Option<ScreencopyFrameInfo>>,
}

#[derive(Debug, Clone)]
pub struct PendingScreencopy {
    pub frame: ZwlrScreencopyFrameV1,
    pub buffer: WlBuffer,
    pub output: Output,
    pub region: Rectangle<i32, BufferCoord>,
    pub overlay_cursor: bool,
    pub with_damage: bool,
}

fn clamp_region(
    output_size: Size<i32, Physical>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Option<Rectangle<i32, BufferCoord>> {
    if output_size.w <= 0 || output_size.h <= 0 || width <= 0 || height <= 0 {
        return None;
    }
    let x0 = x.clamp(0, output_size.w);
    let y0 = y.clamp(0, output_size.h);
    let x1 = x.saturating_add(width).clamp(0, output_size.w);
    let y1 = y.saturating_add(height).clamp(0, output_size.h);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Rectangle::new(Point::from((x0, y0)), Size::from((w, h))))
}

fn output_physical_size(
    output: &Output,
    fallback: Size<i32, smithay::utils::Logical>,
) -> Size<i32, Physical> {
    output
        .current_mode()
        .map(|m| m.size)
        .unwrap_or_else(|| Size::from((fallback.w, fallback.h)))
}

fn init_screencopy_frame(
    frame_new: New<ZwlrScreencopyFrameV1>,
    data_init: &mut DataInit<'_, NeuzotCompState>,
    output: Output,
    region: Option<Rectangle<i32, BufferCoord>>,
    overlay_cursor: bool,
) {
    let info = region.map(|r| ScreencopyFrameInfo {
        output,
        region: r,
        overlay_cursor,
        copied: false,
    });
    let frame_data = ScreencopyFrameData {
        inner: Mutex::new(info.clone()),
    };
    let frame = data_init.init(frame_new, frame_data);

    let Some(info) = info else {
        frame.failed();
        return;
    };

    let w = info.region.size.w as u32;
    let h = info.region.size.h as u32;
    let stride = w * 4;

    frame.buffer(wl_shm::Format::Argb8888, w, h, stride);
    if frame.version() >= 3 {
        frame.buffer_done();
    }
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for NeuzotCompState {
    fn bind(
        _state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for NeuzotCompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _data: &(),
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwlr_screencopy_manager_v1::Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => {
                let target_output =
                    Output::from_resource(&output).unwrap_or_else(|| state.output.clone());
                let phys = output_physical_size(&target_output, state.output_size);
                let region = clamp_region(phys, 0, 0, phys.w, phys.h);
                if !state.space.outputs().any(|o| o == &target_output) {
                    // Unmapped outputs are never rendered, so a queued copy would
                    // never emit `ready`; fail it immediately instead of hanging.
                    init_screencopy_frame(
                        frame,
                        data_init,
                        target_output,
                        None,
                        overlay_cursor != 0,
                    );
                    return;
                }
                init_screencopy_frame(frame, data_init, target_output, region, overlay_cursor != 0);
            }
            zwlr_screencopy_manager_v1::Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => {
                let target_output =
                    Output::from_resource(&output).unwrap_or_else(|| state.output.clone());
                let phys = output_physical_size(&target_output, state.output_size);
                let region = clamp_region(phys, x, y, width, height);
                if !state.space.outputs().any(|o| o == &target_output) {
                    init_screencopy_frame(
                        frame,
                        data_init,
                        target_output,
                        None,
                        overlay_cursor != 0,
                    );
                    return;
                }
                init_screencopy_frame(frame, data_init, target_output, region, overlay_cursor != 0);
            }
            zwlr_screencopy_manager_v1::Request::Destroy => {}
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ScreencopyFrameData> for NeuzotCompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &ScreencopyFrameData,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let copy_req = match request {
            zwlr_screencopy_frame_v1::Request::Copy { buffer } => Some((buffer, false)),
            zwlr_screencopy_frame_v1::Request::CopyWithDamage { buffer } => Some((buffer, true)),
            zwlr_screencopy_frame_v1::Request::Destroy => {
                state.pending_screencopies.retain(|p| p.frame != *frame);
                None
            }
            _ => None,
        };

        if let Some((buffer, with_damage)) = copy_req {
            let mut guard = data.inner.lock().unwrap();
            let Some(info) = guard.as_mut() else {
                frame.failed();
                return;
            };
            if info.copied {
                frame.post_error(
                    zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                    "copy has already been requested on this screencopy frame",
                );
                return;
            }

            let expected_w = info.region.size.w;
            let expected_h = info.region.size.h;
            let valid = with_buffer_contents(&buffer, |_, _, buf_data| {
                let format_ok = matches!(
                    buf_data.format,
                    wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888
                );
                format_ok
                    && buf_data.width == expected_w
                    && buf_data.height == expected_h
                    && buf_data.stride >= expected_w * 4
            })
            .unwrap_or(false);

            if !valid {
                frame.post_error(
                    zwlr_screencopy_frame_v1::Error::InvalidBuffer,
                    "invalid wl_shm buffer dimensions, stride, or format for screencopy",
                );
                return;
            }

            info.copied = true;
            if !state.space.outputs().any(|o| o == &info.output) {
                frame.failed();
                return;
            }
            let pending = PendingScreencopy {
                frame: frame.clone(),
                buffer,
                output: info.output.clone(),
                region: info.region,
                overlay_cursor: info.overlay_cursor,
                with_damage,
            };
            state.pending_screencopies.push(pending);
            debug!(
                w = expected_w,
                h = expected_h,
                with_damage,
                "Queued zwlr_screencopy_frame_v1 copy"
            );
        }
    }
}

fn current_timestamp() -> (u32, u32, u32) {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let tv_sec_hi = (secs >> 32) as u32;
    let tv_sec_lo = (secs & 0xffff_ffff) as u32;
    let tv_nsec = dur.subsec_nanos();
    (tv_sec_hi, tv_sec_lo, tv_nsec)
}

fn copy_single_screencopy(
    renderer: &mut GlesRenderer,
    framebuffer: &GlesTarget<'_>,
    output_size: Size<i32, Physical>,
    pending: &PendingScreencopy,
) -> Result<(), String> {
    let reg = pending.region;
    let w = reg.size.w;
    let h = reg.size.h;
    if w <= 0 || h <= 0 || reg.loc.x + w > output_size.w || reg.loc.y + h > output_size.h {
        return Err("screencopy region out of framebuffer bounds".into());
    }

    // Smithay applies flip180 before the output transform. With a Normal
    // offscreen target, logical row zero is GL row zero.
    let read_region = reg;

    let (mapping, swap_rb) =
        match renderer.copy_framebuffer(framebuffer, read_region, Fourcc::Argb8888) {
            Ok(m) => (m, false),
            Err(_) => {
                let m = renderer
                    .copy_framebuffer(framebuffer, read_region, Fourcc::Abgr8888)
                    .map_err(|e| format!("copy_framebuffer failed: {e}"))?;
                (m, true)
            }
        };

    let pixels = renderer
        .map_texture(&mapping)
        .map_err(|e| format!("map_texture failed: {e}"))?;

    let src_stride = (w * 4) as usize;
    let expected_src_len = src_stride * (h as usize);
    if pixels.len() < expected_src_len {
        return Err(format!(
            "mapped pixel buffer too small: {} < {}",
            pixels.len(),
            expected_src_len
        ));
    }

    with_buffer_contents_mut(&pending.buffer, |dst_ptr, dst_len, buf_data| {
        let dst_stride = buf_data.stride as usize;
        let offset = buf_data.offset as usize;
        let needed = offset + dst_stride * (h as usize);
        if dst_len < needed {
            return Err("destination wl_shm pool too small".to_string());
        }
        // SAFETY: `with_buffer_contents_mut` provides a valid writable pointer of `dst_len` bytes.
        let dst_slice = unsafe { std::slice::from_raw_parts_mut(dst_ptr, dst_len) };

        for row in 0..(h as usize) {
            let src_off = row * src_stride;
            let dst_off = offset + row * dst_stride;
            let src = &pixels[src_off..src_off + src_stride];
            let dst = &mut dst_slice[dst_off..dst_off + src_stride];
            if swap_rb {
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<4>().0.iter_mut())
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            } else {
                dst.copy_from_slice(src);
            }
        }
        Ok(())
    })
    .map_err(|e| format!("with_buffer_contents_mut failed: {e:?}"))??;

    Ok(())
}

/// Preserve requests for other monitors even when this one disappears.
pub fn fail_output(state: &mut NeuzotCompState, output: &Output) {
    state.pending_screencopies.retain(|p| {
        if p.output != *output {
            return true;
        }
        if p.frame.is_alive() {
            p.frame.failed();
        }
        false
    });
}

/// Fulfills any queued screencopy frames for `output` using the currently bound framebuffer.
fn process_screencopies_from_framebuffer(
    state: &mut NeuzotCompState,
    renderer: &mut GlesRenderer,
    framebuffer: &GlesTarget<'_>,
    output: &Output,
    output_size: Size<i32, Physical>,
    overlay_cursor: bool,
) {
    if state.pending_screencopies.is_empty() {
        return;
    }

    let mut remaining = Vec::new();
    let mut matching = Vec::new();
    for pending in state.pending_screencopies.drain(..) {
        if pending.output == *output && pending.overlay_cursor == overlay_cursor {
            matching.push(pending);
        } else {
            remaining.push(pending);
        }
    }
    state.pending_screencopies = remaining;

    for pending in matching {
        if !pending.frame.is_alive() {
            continue;
        }
        match copy_single_screencopy(renderer, framebuffer, output_size, &pending) {
            Ok(()) => {
                if pending.with_damage && pending.frame.version() >= 2 {
                    pending.frame.damage(
                        0,
                        0,
                        pending.region.size.w as u32,
                        pending.region.size.h as u32,
                    );
                }
                pending
                    .frame
                    .flags(zwlr_screencopy_frame_v1::Flags::empty());
                let (hi, lo, nsec) = current_timestamp();
                pending.frame.ready(hi, lo, nsec);
            }
            Err(err) => {
                warn!(%err, "zwlr_screencopy_frame_v1 copy failed");
                pending.frame.failed();
            }
        }
    }
}

/// Fulfills any queued screencopy frames for `output` by rendering into an offscreen `GlesTexture`.
/// Used by the DRM/KMS backend where the scanout framebuffer is owned internally by `DrmCompositor`.
pub fn process_screencopies_offscreen(
    state: &mut NeuzotCompState,
    renderer: &mut GlesRenderer,
    output: &Output,
    fx: Option<&crate::fx::SceneFxShaders>,
    output_size: Size<i32, Physical>,
    bg_color: Color32F,
) {
    if !state
        .pending_screencopies
        .iter()
        .any(|p| p.output == *output)
    {
        return;
    }

    let buf_size = Size::<i32, BufferCoord>::from((output_size.w, output_size.h));
    let mut offscreen: GlesTexture =
        match Offscreen::<GlesTexture>::create_buffer(renderer, Fourcc::Abgr8888, buf_size) {
            Ok(tex) => tex,
            Err(err) => {
                warn!(%err, "Failed to allocate offscreen texture for screencopy");
                fail_output(state, output);
                return;
            }
        };

    let damage = Rectangle::from_size(output_size);
    let render_res: Result<(), String> = (|| {
        let mut target = renderer
            .bind(&mut offscreen)
            .map_err(|e| format!("bind offscreen failed: {e}"))?;

        if state.locked {
            let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                if let Some(lock_surf) = state.lock_surface.clone() {
                    render_elements_from_surface_tree(
                        renderer,
                        lock_surf.wl_surface(),
                        (0, 0),
                        1.0,
                        1.0,
                        Kind::Unspecified,
                    )
                } else {
                    Vec::new()
                };
            let mut frame = renderer
                .render(&mut target, output_size, Transform::Normal)
                .map_err(|e| format!("offscreen render failed: {e}"))?;
            frame
                .clear(bg_color, &[damage])
                .map_err(|e| format!("offscreen clear failed: {e}"))?;
            if !elements.is_empty() {
                draw_render_elements(&mut frame, 1.0, &elements, &[damage])
                    .map_err(|e| format!("offscreen draw failed: {e}"))?;
            }
            let _ = frame
                .finish()
                .map_err(|e| format!("offscreen finish failed: {e}"))?;
        } else {
            let mut elements = Vec::new();
            crate::backend::drm::append_desktop(&mut elements, state, renderer, output,
                (output_size.w, output_size.h).into(), fx);
            let mut frame = renderer.render(&mut target, output_size, Transform::Normal)
                .map_err(|e| format!("offscreen render failed: {e}"))?;
            frame.clear(bg_color, &[damage]).map_err(|e| format!("offscreen clear failed: {e}"))?;
            draw_render_elements(&mut frame, 1.0, &elements, &[damage])
                .map_err(|e| format!("offscreen draw failed: {e}"))?;
            let _ = frame.finish().map_err(|e| format!("offscreen finish failed: {e}"))?;
        }

        // Deliver clean captures first. Then draw the cursor once for the
        // remaining requests without leaking it into cursor-free captures.
        process_screencopies_from_framebuffer(state, renderer, &target, output, output_size, false);
        if state
            .pending_screencopies
            .iter()
            .any(|p| p.output == *output && p.overlay_cursor)
        {
            let cursor = crate::backend::drm::cursor_elements(
                state,
                renderer,
                output,
            );
            if !cursor.is_empty() {
                let mut frame = renderer
                    .render(&mut target, output_size, Transform::Normal)
                    .map_err(|e| format!("cursor render failed: {e}"))?;
                draw_render_elements(&mut frame, 1.0, &cursor, &[damage])
                    .map_err(|e| format!("cursor draw failed: {e}"))?;
                let _ = frame
                    .finish()
                    .map_err(|e| format!("cursor finish failed: {e}"))?;
            }
            process_screencopies_from_framebuffer(
                state,
                renderer,
                &target,
                output,
                output_size,
                true,
            );
        }
        Ok(())
    })();

    if let Err(err) = render_res {
        warn!(%err, "Offscreen screencopy render failed");
        fail_output(state, output);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_screencopy_regions_safely() {
        let out = Size::from((1920, 1080));
        let full = clamp_region(out, 0, 0, 1920, 1080).unwrap();
        assert_eq!(full.loc, Point::from((0, 0)));
        assert_eq!(full.size, Size::from((1920, 1080)));

        let partial = clamp_region(out, -10, 1000, 100, 200).unwrap();
        assert_eq!(partial.loc, Point::from((0, 1000)));
        assert_eq!(partial.size, Size::from((90, 80)));

        assert!(clamp_region(out, 2000, 0, 100, 100).is_none());
        assert!(clamp_region(out, 0, 0, 0, 100).is_none());
    }
}
