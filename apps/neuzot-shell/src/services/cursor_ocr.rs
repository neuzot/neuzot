use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use rusto::{
    DetectTextResult, ImageSource, InitializeConfig, OcrRunOptions, PPV5_MODEL_CONFIG, RustO,
};

use crate::paths;

const CROP_WIDTH: i32 = 720;
const CROP_HEIGHT: i32 = 160;
const HIT_PADDING_PX: f32 = 6.0;
const MAX_NEAREST_DIST_PX: f32 = 36.0;

static OCR_ENGINE: OnceLock<Result<Mutex<RustO>, String>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq)]
pub struct OcrBox {
    pub text: String,
    pub x_min: f32,
    pub y_min: f32,
    pub x_max: f32,
    pub y_max: f32,
}

impl OcrBox {
    fn height(&self) -> f32 {
        (self.y_max - self.y_min).max(1.0)
    }

    fn center(&self) -> (f32, f32) {
        ((self.x_min + self.x_max) * 0.5, (self.y_min + self.y_max) * 0.5)
    }

    fn contains_padded(&self, x: f32, y: f32, pad: f32) -> bool {
        x >= self.x_min - pad
            && x <= self.x_max + pad
            && y >= self.y_min - pad
            && y <= self.y_max + pad
    }

    fn distance_to_point(&self, x: f32, y: f32) -> f32 {
        let dx = if x < self.x_min {
            self.x_min - x
        } else if x > self.x_max {
            x - self.x_max
        } else {
            0.0
        };
        let dy = if y < self.y_min {
            self.y_min - y
        } else if y > self.y_max {
            y - self.y_max
        } else {
            0.0
        };
        (dx * dx + dy * dy).sqrt()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MonitorRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn init_rusto_engine() -> Result<Mutex<RustO>, String> {
    rusto::init();
    let cache_dir = paths::rice_data_file("rusto-models");
    let _ = fs::create_dir_all(&cache_dir);

    let downloaded = rusto::download_model_pipeline(
        Some("ppocrv5-mobile"),
        Some("ko"),
        false,
        false,
        false,
        None,
        false,
        &cache_dir,
    )
    .map_err(|e| format!("rusto 모델 다운로드 실패: {e}"))?;

    let mut det_path: Option<PathBuf> = None;
    let mut rec_path: Option<PathBuf> = None;
    let mut dict_path: Option<PathBuf> = None;

    for p in downloaded {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.ends_with(".txt") || name.contains("dict") {
            dict_path = Some(p);
        } else if name.contains("det") {
            det_path = Some(p);
        } else if name.contains("rec") {
            rec_path = Some(p);
        }
    }

    let det = det_path.ok_or("rusto det 모델 경로 없음")?;
    let rec = rec_path.ok_or("rusto rec 모델 경로 없음")?;
    let dict = dict_path.ok_or("rusto dict 파일 경로 없음")?;

    let mut cfg = InitializeConfig::from_preset(PPV5_MODEL_CONFIG, det, rec, dict);
    // Avoid 6x upscaling small cursor crops (default PPV5 preset uses limit_type="min", 960).
    cfg.det.limit_type = "max".to_string();
    cfg.det.limit_side_len = 736;
    cfg.det.score_mode = "fast".to_string();
    let engine = RustO::initialize(cfg).map_err(|e| format!("rusto 초기화 실패: {e}"))?;
    Ok(Mutex::new(engine))
}

fn get_ocr_engine() -> Result<&'static Mutex<RustO>, String> {
    OCR_ENGINE
        .get_or_init(init_rusto_engine)
        .as_ref()
        .map_err(|e| e.clone())
}

fn query_cursor_and_monitor() -> Result<(f32, f32, Option<MonitorRect>), String> {
    let out = crate::mango_ipc::mmsg_command()
        .args(["get", "cursorpos"])
        .output()
        .map_err(|e| format!("mmsg cursorpos 실행 실패: {e}"))?;
    if !out.status.success() {
        return Err("mmsg cursorpos 실패".into());
    }
    let cur: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("cursorpos 파싱 실패: {e}"))?;
    let cx = cur.get("x").and_then(|v| v.as_f64()).ok_or("cursor x 없음")? as f32;
    let cy = cur.get("y").and_then(|v| v.as_f64()).ok_or("cursor y 없음")? as f32;
    let mon_name = cur.get("monitor").and_then(|v| v.as_str()).unwrap_or("");

    let mon_rect = query_monitor_rect(mon_name);
    Ok((cx, cy, mon_rect))
}

fn query_monitor_rect(mon_name: &str) -> Option<MonitorRect> {
    let out = crate::mango_ipc::mmsg_command()
        .args(["get", "all-monitors"])
        .output()
        .ok()?;
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let mons = val.get("monitors")?.as_array()?;
    let target = mons
        .iter()
        .find(|m| m.get("name").and_then(|v| v.as_str()) == Some(mon_name))
        .or_else(|| mons.iter().find(|m| m.get("active").and_then(|v| v.as_bool()) == Some(true)))
        .or_else(|| mons.first())?;
    Some(MonitorRect {
        x: target.get("x")?.as_i64()? as i32,
        y: target.get("y")?.as_i64()? as i32,
        w: target.get("width")?.as_i64()? as i32,
        h: target.get("height")?.as_i64()? as i32,
    })
}

fn compute_crop_rect(cx: f32, cy: f32, mon: Option<MonitorRect>) -> (i32, i32, i32, i32, f32, f32) {
    let (min_x, min_y, max_x, max_y) = match mon {
        Some(m) => (m.x, m.y, m.x + m.w, m.y + m.h),
        None => (0, 0, i32::MAX / 2, i32::MAX / 2),
    };
    let cw = CROP_WIDTH.min((max_x - min_x).max(64));
    let ch = CROP_HEIGHT.min((max_y - min_y).max(48));

    let desired_x = (cx.round() as i32) - cw / 2;
    let desired_y = (cy.round() as i32) - ch / 2;

    let crop_x = desired_x.clamp(min_x, (max_x - cw).max(min_x));
    let crop_y = desired_y.clamp(min_y, (max_y - ch).max(min_y));

    let rel_x = (cx - crop_x as f32).clamp(0.0, cw as f32);
    let rel_y = (cy - crop_y as f32).clamp(0.0, ch as f32);
    (crop_x, crop_y, cw, ch, rel_x, rel_y)
}

/// Captures a small region around the current Wayland cursor via `grim` and extracts
/// the text line/phrase under the cursor using `rusto-rs` (Pure-Rust PP-OCRv5 Korean+English).
pub fn extract_text_at_cursor() -> Result<Option<String>, String> {
    let (cx, cy, mon) = query_cursor_and_monitor()?;
    let (crop_x, crop_y, cw, ch, rel_x, rel_y) = compute_crop_rect(cx, cy, mon);

    let tmp_path = std::env::temp_dir().join(format!(
        "rice-shell-cursor-ocr-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let geom = format!("{crop_x},{crop_y} {cw}x{ch}");
    let status = Command::new("grim")
        .args(["-g", &geom])
        .arg(&tmp_path)
        .status()
        .map_err(|e| format!("grim 실행 실패: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp_path);
        return Err("grim 화면 캡처 실패".into());
    }

    let engine_lock = get_ocr_engine()?;
    let result = {
        let mut engine = engine_lock
            .lock()
            .map_err(|_| "rusto 엔진 잠금 실패".to_string())?;
        engine.detect_text(&ImageSource::Path(tmp_path.clone()), &OcrRunOptions::default())
    };
    let _ = fs::remove_file(&tmp_path);

    let detected = result.map_err(|e| format!("rusto OCR 추론 실패: {e}"))?;
    let boxes: Vec<OcrBox> = match detected {
        DetectTextResult::Structured(items) => items
            .into_iter()
            .filter_map(|r| {
                let text = r.text.trim().to_string();
                if text.is_empty() {
                    return None;
                }
                Some(OcrBox {
                    text,
                    x_min: r.frame.left,
                    y_min: r.frame.top,
                    x_max: r.frame.left + r.frame.width,
                    y_max: r.frame.top + r.frame.height,
                })
            })
            .collect(),
        _ => Vec::new(),
    };

    Ok(select_text_at_cursor(&boxes, rel_x, rel_y))
}

/// Pure geometric selector: picks the OCR region under (or nearest to) the cursor and
/// merges adjacent boxes on the same horizontal text line into a single phrase/sentence.
pub fn select_text_at_cursor(boxes: &[OcrBox], rel_x: f32, rel_y: f32) -> Option<String> {
    if boxes.is_empty() {
        return None;
    }

    // 1. Direct hit (inside padded box), tie-break by distance to center
    let direct = boxes
        .iter()
        .enumerate()
        .filter(|(_, b)| b.contains_padded(rel_x, rel_y, HIT_PADDING_PX))
        .min_by(|(_, a), (_, b)| {
            let (ax, ay) = a.center();
            let (bx, by) = b.center();
            let da = (ax - rel_x).hypot(ay - rel_y);
            let db = (bx - rel_x).hypot(by - rel_y);
            da.total_cmp(&db)
        })
        .map(|(i, _)| i);

    // 2. Nearest fallback within MAX_NEAREST_DIST_PX
    let anchor_idx = direct.or_else(|| {
        boxes
            .iter()
            .enumerate()
            .map(|(i, b)| (i, b.distance_to_point(rel_x, rel_y)))
            .filter(|&(_, d)| d <= MAX_NEAREST_DIST_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    })?;

    let anchor = &boxes[anchor_idx];
    let anchor_h = anchor.height();

    // Collect boxes on the same horizontal line (sufficient vertical overlap)
    let mut same_line: Vec<&OcrBox> = boxes
        .iter()
        .filter(|b| {
            let overlap = b.y_max.min(anchor.y_max) - b.y_min.max(anchor.y_min);
            let min_h = b.height().min(anchor_h);
            overlap >= min_h * 0.45
        })
        .collect();

    same_line.sort_by(|a, b| a.x_min.total_cmp(&b.x_min));

    // Keep only contiguous segments connected to anchor within a reasonable horizontal gap
    let max_gap = (anchor_h * 3.0).max(48.0);
    let anchor_pos = same_line
        .iter()
        .position(|b| std::ptr::eq(*b, anchor))
        .unwrap_or(0);

    let mut start = anchor_pos;
    while start > 0 {
        let gap = same_line[start].x_min - same_line[start - 1].x_max;
        if gap <= max_gap {
            start -= 1;
        } else {
            break;
        }
    }
    let mut end = anchor_pos;
    while end + 1 < same_line.len() {
        let gap = same_line[end + 1].x_min - same_line[end].x_max;
        if gap <= max_gap {
            end += 1;
        } else {
            break;
        }
    }

    let joined = same_line[start..=end]
        .iter()
        .map(|b| b.text.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    if joined.is_empty() { None } else { Some(joined) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_direct_hit_and_merges_same_line_segments() {
        let boxes = vec![
            OcrBox {
                text: "Previous line".into(),
                x_min: 20.0,
                y_min: 10.0,
                x_max: 200.0,
                y_max: 32.0,
            },
            OcrBox {
                text: "Mouse".into(),
                x_min: 20.0,
                y_min: 60.0,
                x_max: 90.0,
                y_max: 84.0,
            },
            OcrBox {
                text: "Tooltip Translator".into(),
                x_min: 102.0,
                y_min: 61.0,
                x_max: 290.0,
                y_max: 84.0,
            },
            OcrBox {
                text: "Far column".into(),
                x_min: 520.0,
                y_min: 60.0,
                x_max: 650.0,
                y_max: 84.0,
            },
        ];

        let res = select_text_at_cursor(&boxes, 140.0, 72.0);
        assert_eq!(res.as_deref(), Some("Mouse Tooltip Translator"));
    }

    #[test]
    fn falls_back_to_nearest_box_within_threshold_and_ignores_distant() {
        let boxes = vec![OcrBox {
            text: "Hello World".into(),
            x_min: 100.0,
            y_min: 80.0,
            x_max: 240.0,
            y_max: 104.0,
        }];

        assert_eq!(
            select_text_at_cursor(&boxes, 150.0, 65.0).as_deref(),
            Some("Hello World")
        );
        assert_eq!(select_text_at_cursor(&boxes, 150.0, 10.0), None);
    }

    #[test]
    fn crop_rect_clamps_to_monitor_bounds_preserving_relative_cursor() {
        let mon = MonitorRect {
            x: 0,
            y: 0,
            w: 5120,
            h: 2160,
        };
        let (cx, cy, cw, ch, rx, ry) = compute_crop_rect(5110.0, 20.0, Some(mon));
        assert_eq!((cx, cy, cw, ch), (5120 - CROP_WIDTH, 0, CROP_WIDTH, CROP_HEIGHT));
        assert!((rx - (5110.0 - cx as f32)).abs() < 0.01);
        assert!((ry - 20.0).abs() < 0.01);
    }

    #[test]
    #[ignore]
    fn live_cursor_ocr_smoke_test() {
        let t0 = std::time::Instant::now();
        let _ = get_ocr_engine().expect("rusto-rs engine init failed");
        let init_ms = t0.elapsed().as_millis();
        println!("[live] engine init (incl. model download if first run): {init_ms} ms");

        // 1. Live cursor position
        let t1 = std::time::Instant::now();
        let res_cursor = extract_text_at_cursor();
        let cur_ms = t1.elapsed().as_millis();
        println!("[live] cursor OCR ({cur_ms} ms): {res_cursor:?}");

        // 2. Active client center crop (captures actual terminal/app text)
        let tmp = std::env::temp_dir().join("rice-shell-live-center-ocr.png");
        let geom = Command::new("mmsg")
            .args(["get", "focusing-client"])
            .output()
            .ok()
            .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
            .and_then(|v| {
                let x = v.get("x")?.as_i64()? as i32;
                let y = v.get("y")?.as_i64()? as i32;
                let w = v.get("width")?.as_i64()? as i32;
                let h = v.get("height")?.as_i64()? as i32;
                let cx = (x + w / 2 - CROP_WIDTH / 2).max(0);
                let cy = (y + h / 2 - CROP_HEIGHT / 2).max(0);
                Some(format!("{cx},{cy} {CROP_WIDTH}x{CROP_HEIGHT}"))
            })
            .unwrap_or_else(|| "400,400 720x160".to_string());
        let status = Command::new("grim")
            .args(["-g", &geom])
            .arg(&tmp)
            .status()
            .expect("grim failed");
        assert!(status.success());

        let t2 = std::time::Instant::now();
        let engine_lock = get_ocr_engine().unwrap();
        let detected = {
            let mut eng = engine_lock.lock().unwrap();
            eng.detect_text(&ImageSource::Path(tmp.clone()), &OcrRunOptions::default())
                .expect("detect_text failed")
        };
        let inf_ms = t2.elapsed().as_millis();
        let _ = fs::remove_file(&tmp);
        println!("[live] warm inference ({inf_ms} ms, geom={geom}): {detected:?}");
    }
}
