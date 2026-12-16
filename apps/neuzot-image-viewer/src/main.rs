use eframe::egui::{self, Color32, Key, Pos2, Rect, Vec2};
use image::RgbaImage;
use neuzot_image_viewer::{OpenError, read_image};
use neuzot_ui::UiLanguage;
use std::{path::PathBuf, process::ExitCode};

enum Load {
    NoFile,
    Pixels(RgbaImage),
    Error(OpenError),
}

struct Viewer {
    lang: UiLanguage,
    load: Load,
    texture: Option<egui::TextureHandle>,
    zoom: Option<f32>,
    pan: Vec2,
}

fn message(lang: UiLanguage, error: OpenError) -> &'static str {
    match error {
        OpenError::Unreadable => lang.pick(
            "일반 파일을 읽을 수 없습니다.",
            "Cannot read this regular file.",
        ),
        OpenError::Unsupported => lang.pick(
            "PNG와 JPEG만 열 수 있습니다.",
            "Only PNG and JPEG are supported.",
        ),
        OpenError::TooLarge => lang.pick(
            "이미지가 표시 한도를 넘었습니다.",
            "Image exceeds the display limit.",
        ),
        OpenError::InvalidImage => lang.pick(
            "이미지를 해석할 수 없습니다.",
            "The image could not be decoded.",
        ),
    }
}

fn fit_zoom(pane: Vec2, pixels: Vec2, points_per_pixel: f32) -> f32 {
    (pane.x / (pixels.x * points_per_pixel))
        .min(pane.y / (pixels.y * points_per_pixel))
        .clamp(0.0001, 1.)
}

impl Viewer {
    fn set_zoom(&mut self, current: f32, factor: f32) {
        self.zoom = Some((current * factor).clamp(0.0001, 16.));
    }

    fn reset(&mut self, zoom: Option<f32>) {
        self.zoom = zoom;
        self.pan = Vec2::ZERO;
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let lang = self.lang;
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if let Load::Pixels(_) = self.load {
            let Load::Pixels(pixels) = std::mem::replace(&mut self.load, Load::NoFile) else {
                unreachable!()
            };
            // Native resolution is retained; report unsupported GPU texture
            // dimensions instead of uploading an invalid texture.
            let max = ctx.input(|i| i.max_texture_side);
            let size = [pixels.width() as usize, pixels.height() as usize];
            if size.into_iter().any(|n| n > max) {
                self.load = Load::Error(OpenError::TooLarge);
            } else {
                self.texture = Some(ctx.load_texture(
                    "viewed-image",
                    egui::ColorImage::from_rgba_unmultiplied(size, &pixels.into_raw()),
                    egui::TextureOptions::LINEAR,
                ));
            }
        }

        egui::CentralPanel::default().show(ui, |ui| {
            let Some(texture) = self.texture.as_ref() else {
                ui.centered_and_justified(|ui| {
                    ui.label(match self.load {
                        Load::Error(e) => message(lang, e),
                        _ => lang.pick(
                            "파일 탐색기에서 PNG 또는 JPEG를 열어 주세요.",
                            "Open a PNG or JPEG from your file browser.",
                        ),
                    });
                });
                return;
            };
            let id = texture.id();
            let pixels = texture.size_vec2();
            let points_per_pixel = 1. / ctx.pixels_per_point();
            let toolbar = 38.;
            let available = ui.available_size();
            let estimated_fit = fit_zoom(
                egui::vec2(available.x, (available.y - toolbar).max(1.)),
                pixels,
                points_per_pixel,
            );
            let current = self.zoom.unwrap_or(estimated_fit);
            ui.allocate_ui_with_layout(
                egui::vec2(available.x, toolbar),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    if ui
                        .button(lang.pick("맞춤", "Fit"))
                        .on_hover_text("Ctrl+0")
                        .clicked()
                    {
                        self.reset(None);
                    }
                    if ui
                        .button("100%")
                        .on_hover_text(lang.pick("원본 크기 · 1", "Actual size · 1"))
                        .clicked()
                    {
                        self.reset(Some(1.));
                    }
                    if ui
                        .button("−")
                        .on_hover_text(lang.pick("축소", "Zoom out"))
                        .clicked()
                    {
                        self.set_zoom(current, 1. / 1.25);
                    }
                    if ui
                        .button("+")
                        .on_hover_text(lang.pick("확대", "Zoom in"))
                        .clicked()
                    {
                        self.set_zoom(current, 1.25);
                    }
                    // Keep all controls in view even in a narrow tile.
                    if ui.available_width() >= 142. {
                        ui.separator();
                        ui.label(format!(
                            "{:.0} × {:.0}  ·  {:.0}%",
                            pixels.x,
                            pixels.y,
                            self.zoom.unwrap_or(estimated_fit) * 100.
                        ));
                    }
                },
            );
            let (response, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::drag());
            let pane = response.rect;
            let fit = fit_zoom(pane.size(), pixels, points_per_pixel);
            ctx.input(|i| {
                let ctrl = i.modifiers.ctrl || i.modifiers.command;
                if (ctrl && i.key_pressed(Key::Num0)) || i.key_pressed(Key::Home) {
                    self.reset(None);
                }
                if i.key_pressed(Key::Num1) {
                    self.reset(Some(1.));
                }
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    self.set_zoom(self.zoom.unwrap_or(fit), 1.25);
                }
                if i.key_pressed(Key::Minus) {
                    self.set_zoom(self.zoom.unwrap_or(fit), 1. / 1.25);
                }
                let zoom = i.zoom_delta();
                if response.hovered() && zoom.is_finite() && zoom > 0. && zoom != 1. {
                    self.set_zoom(self.zoom.unwrap_or(fit), zoom.clamp(0.5, 2.));
                }
            });
            let image_size = pixels * (self.zoom.unwrap_or(fit) * points_per_pixel);
            let bounds = ((image_size - pane.size()) * 0.5).max(Vec2::ZERO);
            self.pan = (self.pan + response.drag_delta()).clamp(-bounds, bounds);

            // Respect the active theme without creating a second set of system preferences.
            let canvas = if ui.visuals().dark_mode {
                Color32::from_gray(22)
            } else {
                Color32::from_gray(228)
            };
            painter.rect_filled(pane, 7., canvas);
            let target = Rect::from_center_size(pane.center() + self.pan, image_size);
            painter.with_clip_rect(pane).image(
                id,
                target,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                Color32::WHITE,
            );
        });
    }
}

fn parse_path() -> Result<(bool, Option<PathBuf>), ()> {
    let mut args = std::env::args_os().skip(1).peekable();
    let check = args.next_if(|x| x == "--check").is_some();
    let end_options = args.next_if(|x| x == "--").is_some();
    let file = args.next().map(PathBuf::from);
    if args.next().is_some()
        || (check && file.is_none())
        || (!end_options
            && file
                .as_ref()
                .is_some_and(|p| p.as_os_str().as_encoded_bytes().starts_with(b"-")))
    {
        return Err(());
    }
    Ok((check, file))
}

fn main() -> ExitCode {
    let Ok((check, file)) = parse_path() else {
        eprintln!("Usage: neuzot-image-viewer [--check] [--] [FILE]");
        return ExitCode::from(2);
    };
    let lang = UiLanguage::current();
    let load = match file.as_deref().map(read_image) {
        Some(Ok(pixels)) => Load::Pixels(pixels),
        Some(Err(error)) => Load::Error(error),
        None => Load::NoFile,
    };
    if check {
        return match load {
            Load::Pixels(pixels) => {
                println!("{}x{}", pixels.width(), pixels.height());
                ExitCode::SUCCESS
            }
            Load::Error(error) => {
                eprintln!("{}", message(lang, error));
                ExitCode::FAILURE
            }
            Load::NoFile => ExitCode::from(2),
        };
    }
    let title = lang.pick("느좃 이미지 뷰어", "Neuzot Image Viewer");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // A compact fallback while a Wayland compositor sets its own
            // placement and size; do not assume a desktop work area.
            .with_inner_size([560., 360.])
            .with_min_inner_size([200., 150.])
            .with_app_id("org.neuzot.ImageViewer"),
        ..Default::default()
    };
    match eframe::run_native(
        title,
        options,
        Box::new(move |_| {
            Ok(Box::new(Viewer {
                lang,
                load,
                texture: None,
                zoom: None,
                pan: Vec2::ZERO,
            }))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!(
                "{}",
                lang.pick(
                    "이미지 창을 열 수 없습니다.",
                    "Cannot open the image window."
                )
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_preserves_native_scale_and_handles_hidpi() {
        assert_eq!(
            fit_zoom(egui::vec2(400., 200.), egui::vec2(800., 400.), 1.),
            0.5
        );
        assert_eq!(
            fit_zoom(egui::vec2(400., 200.), egui::vec2(800., 400.), 0.5),
            1.
        );
        assert_eq!(
            fit_zoom(egui::vec2(400., 200.), egui::vec2(80., 40.), 1.),
            1.
        );
    }
}
