use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use rusto::{InitializeConfig, OcrRunOptions, PPV5_MODEL_CONFIG, RustO};

use crate::paths;

const CROP_WIDTH: i32 = 1120;
const CROP_HEIGHT: i32 = 160;
const MIN_CONFIDENCE: f32 = 0.65;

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
        (
            (self.x_min + self.x_max) * 0.5,
            (self.y_min + self.y_max) * 0.5,
        )
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x_min && x <= self.x_max && y >= self.y_min && y <= self.y_max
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
    let (cx, cy, mon_name) =
        crate::mango_ipc::query_cursor_pos().ok_or_else(|| "cursorpos 조회 실패".to_string())?;
    let mon_rect = crate::mango_ipc::find_monitor_rect(cx, cy, mon_name.as_deref())
        .map(|(x, y, w, h)| MonitorRect { x, y, w, h });
    Ok((cx as f32, cy as f32, mon_rect))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Selection,
    Word,
}

pub struct Extracted {
    pub text: String,
    pub context: Option<Box<neuzot_shell_common::services::translate_provider::BrowserContext>>,
}

pub fn extract(path: std::ffi::OsString, unit: &str, cancelled: &std::sync::atomic::AtomicBool) -> Option<Extracted> {
    use std::{io::{Read, Write}, os::unix::net::UnixStream, time::{Duration, Instant}};
    let mut stream = UnixStream::connect(path).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(50))).ok()?;
    stream.set_write_timeout(Some(Duration::from_millis(100))).ok()?;
    let data = serde_json::to_vec(unit).ok()?;
    stream.write_all(&(data.len() as u32).to_be_bytes()).ok()?;
    stream.write_all(&data).ok()?;
    let start = Instant::now();
    let mut read = |mut buf: &mut [u8]| {
        while !buf.is_empty() {
            if cancelled.load(std::sync::atomic::Ordering::Acquire) || start.elapsed().as_secs() >= 4 {
                return None;
            }
            match stream.read(buf) {
                Ok(0) => return None,
                Ok(n) => buf = &mut buf[n..],
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(_) => return None,
            }
        }
        Some(())
    };
    let mut header = [0; 4];
    read(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size > 1024 * 1024 { return None; }
    let mut body = vec![0; size];
    read(&mut body)?;
    let result: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let content = &result["Ok"]["content"];
    let text = content["text"].as_str()?;
    if result["Ok"]["unit"] != unit || text.trim().is_empty() || text.contains('\0') {
        return None;
    }
    Some(Extracted {
        text: text.to_owned(),
        context: neuzot_shell_common::services::translate_provider::BrowserContext::from_content(content),
    })
}

pub(crate) fn primary_revision() -> Option<u64> {
    crate::mango_ipc::query_comp_json("cursor")?
        .get("primary_revision")?
        .as_u64()
}

pub(crate) fn current_selection() -> Option<String> {
    let revision = primary_revision()?;
    let out = Command::new("timeout")
        .args([
            "-k",
            "0.1",
            "0.5",
            "wl-paste",
            "--primary",
            "--no-newline",
            "--type",
            "text",
        ])
        .output()
        .ok()?;
    if !out.status.success() || primary_revision() != Some(revision) {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty() && !text.contains('\0')).then(|| text.to_owned())
}

/// Screen capture is reserved for the explicit cursor shortcut.
pub fn resolve(
    scope: Scope,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<Option<(String, &'static str)>, String> {
    use std::sync::atomic::Ordering;
    if scope != Scope::Word {
        return Ok(None);
    }
    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let (cx, cy, mon) = query_cursor_and_monitor()?;
    let (crop_x, crop_y, cw, ch, rel_x, rel_y) = compute_crop_rect(cx, cy, mon);
    let geom = format!("{crop_x},{crop_y} {cw}x{ch}");
    // Use logical pixels even on scaled monitors. Never write screen content to disk.
    let capture = Command::new("timeout")
        .args(["-k", "0.2", "2", "grim", "-s", "1", "-g", &geom, "-"])
        .output()
        .map_err(|e| format!("grim 실행 실패: {e}"))?;
    if !capture.status.success() || capture.stdout.is_empty() {
        return Err("화면을 캡처할 수 없습니다".into());
    }
    let image = image::load_from_memory_with_format(&capture.stdout, image::ImageFormat::Png)
        .map_err(|_| "화면 이미지를 읽을 수 없습니다")?;
    let engine_lock = get_ocr_engine()?;
    let output = {
        let mut engine = engine_lock
            .lock()
            .map_err(|_| "OCR 엔진을 사용할 수 없습니다")?;
        if cancelled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        engine
            .run_on_mat_with_options(
                &rusto_core::Mat::new(image),
                &OcrRunOptions::default().as_words(),
            )
            .map_err(|e| format!("OCR 인식 실패: {e}"))?
    };
    let mut boxes = Vec::new();
    for ((line, score), regions) in output
        .txts
        .iter()
        .zip(&output.scores)
        .zip(&output.word_results)
    {
        if !score.is_finite() || *score < MIN_CONFIDENCE {
            continue;
        }
        // The Korean recognizer emits glyphs, while other models can emit whole words.
        // Keep spaces from the decoded line and geometry from the same inference.
        let spans: Vec<_> = regions
            .iter()
            .filter_map(|(text, _, quad)| {
                let text = text.trim();
                if text.is_empty() {
                    return None;
                }
                let frame = rusto::Frame::from_points(&quad.map(|p| (p.x, p.y)));
                Some(OcrBox {
                    text: text.to_owned(),
                    x_min: frame.left,
                    y_min: frame.top,
                    x_max: frame.left + frame.width,
                    y_max: frame.top + frame.height,
                })
            })
            .collect();
        boxes.extend(align_words(line, &spans));
    }
    Ok(select_text_at_cursor(&boxes, rel_x, rel_y, true).map(|text| (text, "단어")))
}

fn align_words(line: &str, spans: &[OcrBox]) -> Vec<OcrBox> {
    let mut result = Vec::new();
    let mut chars = spans
        .iter()
        .flat_map(|b| b.text.chars().map(move |ch| (ch, b)));
    for token in line.split_whitespace() {
        let mut bounds: Option<OcrBox> = None;
        for expected in token.chars() {
            let Some((ch, span)) = chars.next() else {
                return result;
            };
            if expected != ch {
                return result;
            }
            let rect = bounds.get_or_insert_with(|| span.clone());
            rect.x_min = rect.x_min.min(span.x_min);
            rect.x_max = rect.x_max.max(span.x_max);
            rect.y_min = rect.y_min.min(span.y_min);
            rect.y_max = rect.y_max.max(span.y_max);
        }
        if let Some(mut b) = bounds {
            b.text = token.to_string();
            result.push(b);
        }
    }
    result
}

fn sentence_end(text: &str) -> bool {
    let t = text.trim_end_matches(['"', '’', '”', ')', ']', '»']);
    t.ends_with(['!', '?', '。', '！', '？', '…'])
        || (t.ends_with('.')
            && !matches!(t, "Mr." | "Ms." | "Mrs." | "Dr." | "e.g." | "i.e." | "etc."))
}

/// Require a real word hit before expanding within the same sentence and column.
fn select_text_at_cursor(boxes: &[OcrBox], rel_x: f32, rel_y: f32, word_only: bool) -> Option<String> {
    let anchor = boxes
        .iter()
        .filter(|b| b.contains(rel_x, rel_y) && b.text.chars().any(char::is_alphanumeric))
        .min_by(|a, b| {
            let distance = |b: &OcrBox| (b.center().0 - rel_x).hypot(b.center().1 - rel_y);
            distance(a).total_cmp(&distance(b))
        })?;
    if word_only {
        let word = anchor
            .text
            .trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '+' | '#'));
        return Some(word.to_string());
    }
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
    let max_gap = (anchor_h * 1.15).clamp(8.0, 40.0);
    let anchor_pos = same_line
        .iter()
        .position(|b| std::ptr::eq(*b, anchor))
        .unwrap_or(0);

    let mut start = anchor_pos;
    while start > 0 {
        let gap = same_line[start].x_min - same_line[start - 1].x_max;
        if gap <= max_gap && !sentence_end(&same_line[start - 1].text) {
            start -= 1;
        } else {
            break;
        }
    }
    let mut end = anchor_pos;
    while end + 1 < same_line.len() {
        let gap = same_line[end + 1].x_min - same_line[end].x_max;
        if gap <= max_gap && !sentence_end(&same_line[end].text) {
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

    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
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

        let res = select_text_at_cursor(&boxes, 140.0, 72.0, false);
        assert_eq!(res.as_deref(), Some("Mouse Tooltip Translator"));
    }

    #[test]
    fn glyphs_follow_original_spaces_and_mixed_scripts() {
        let glyphs: Vec<_> = "한글C++테스트."
            .chars()
            .enumerate()
            .map(|(i, c)| OcrBox {
                text: c.to_string(),
                x_min: i as f32 * 10.,
                x_max: (i + 1) as f32 * 10.,
                y_min: 2.,
                y_max: 22.,
            })
            .collect();
        let words = align_words("한글 C++ 테스트.", &glyphs);
        assert_eq!(words.len(), 3);
        assert_eq!(
            select_text_at_cursor(&words, 35., 12., true).as_deref(),
            Some("C++")
        );
        assert_eq!(
            select_text_at_cursor(&words, 35., 12., false).as_deref(),
            Some("한글 C++ 테스트.")
        );
        assert!(align_words("unrelated", &glyphs).is_empty());
    }

    #[test]
    fn rejects_whitespace_even_near_text() {
        let boxes = vec![OcrBox {
            text: "Hello World".into(),
            x_min: 100.0,
            y_min: 80.0,
            x_max: 240.0,
            y_max: 104.0,
        }];

        assert_eq!(
            select_text_at_cursor(&boxes, 150.0, 79.0, false),
            None
        );
        assert_eq!(
            select_text_at_cursor(&boxes, 241.0, 95.0, true),
            None
        );
    }

    #[test]
    fn separates_sentences_and_words_without_crossing_gaps() {
        let boxes = ["이전.", "Hello", "world!", "Next"].map(str::to_owned);
        let boxes: Vec<_> = boxes
            .into_iter()
            .enumerate()
            .map(|(i, text)| OcrBox {
                text,
                x_min: i as f32 * 60.,
                x_max: i as f32 * 60. + 50.,
                y_min: 0.,
                y_max: 18.,
            })
            .collect();
        assert_eq!(
            select_text_at_cursor(&boxes, 125., 9., false).as_deref(),
            Some("Hello world!")
        );
        assert_eq!(
            select_text_at_cursor(&boxes, 125., 9., true).as_deref(),
            Some("world")
        );
        assert_eq!(select_text_at_cursor(&boxes, 116., 9., false), None);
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
        assert_eq!(
            (cx, cy, cw, ch),
            (5120 - CROP_WIDTH, 0, CROP_WIDTH, CROP_HEIGHT)
        );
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
        let res_cursor = resolve(Scope::Word, &std::sync::atomic::AtomicBool::new(false));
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
            eng.detect_text(
                &rusto::ImageSource::Path(tmp.clone()),
                &OcrRunOptions::default(),
            )
            .expect("detect_text failed")
        };
        let inf_ms = t2.elapsed().as_millis();
        let _ = fs::remove_file(&tmp);
        println!("[live] warm inference ({inf_ms} ms, geom={geom}): {detected:?}");
    }
}
