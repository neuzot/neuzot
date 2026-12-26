//! Direct hits only. No downloads, files containing screen content, or nearest-word search.
use super::*;
use rusto::{InitializeConfig, OcrRunOptions, PPV5_MODEL_CONFIG, RustO};
use std::path::PathBuf;

fn engine() -> Outcome<RustO> {
    let dir = PathBuf::from(std::env::var_os("NEUZOT_OCR_MODELS").ok_or(Failure::Unsupported)?);
    let det = dir.join("ppocrv5_mobile_det.rten");
    let rec = dir.join("ppocrv5_rec_korean.rten");
    let dict = dir.join("ppocrv5_dict_korean.txt");
    if ![&det, &rec, &dict].iter().all(|f| f.is_file()) {
        return Err(Failure::Unsupported);
    }
    rusto::init();
    let mut config = InitializeConfig::from_preset(PPV5_MODEL_CONFIG, det, rec, dict);
    config.det.limit_type = "max".into();
    config.det.limit_side_len = 736;
    config.det.score_mode = "fast".into();
    RustO::initialize(config).map_err(|_| Failure::Extraction)
}
fn recognize(bytes: Vec<u8>, origin: Point, point: Point) -> Outcome<Content> {
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|_| Failure::Extraction)?;
    let output = engine()?
        .run_on_mat_with_options(
            &rusto_core::Mat::new(image),
            &OcrRunOptions::default().as_words(),
        )
        .map_err(|_| Failure::Extraction)?;
    for ((line, score), regions) in output
        .txts
        .iter()
        .zip(output.scores)
        .zip(output.word_results)
    {
        if !(0.65..=1.).contains(&score) {
            continue;
        }
        // Follow decoded whitespace while aligning Korean glyph and whole-word models.
        let mut chars = regions.iter().flat_map(|(s, _, quad)| {
            let b = rusto::Frame::from_points(&quad.map(|p| (p.x, p.y)));
            s.trim()
                .chars()
                .map(move |c| (c, b.left, b.top, b.left + b.width, b.top + b.height))
        });
        'words: for word in line.split_whitespace() {
            let (mut x, mut y, mut r, mut d) = (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            );
            for expected in word.chars() {
                let Some((ch, l, t, right, bottom)) = chars.next() else {
                    break 'words;
                };
                if ch != expected {
                    break 'words;
                }
                x = x.min(l);
                y = y.min(t);
                r = r.max(right);
                d = d.max(bottom);
            }
            let bounds = Rect {
                x: origin.x + x as f64,
                y: origin.y + y as f64,
                width: (r - x) as f64,
                height: (d - y) as f64,
            };
            if bounds.contains(&point) {
                return Ok(Content {
                    text: word.into(),
                    source: Source::Ocr,
                    metadata: Metadata {
                        confidence: Some(score),
                        bounds: Some(bounds),
                        ..Default::default()
                    },
                });
            }
        }
    }
    Err(Failure::NoTarget)
}

pub async fn image_word(area: Rect, point: Point) -> Outcome<Content> {
    if !area.contains(&point) {
        return Err(Failure::NoTarget);
    }
    if std::env::var_os("NEUZOT_OCR_MODELS").is_none() {
        return Err(Failure::Unsupported);
    }
    let x = area.x.ceil().max(point.x.floor() - 560.);
    let y = area.y.ceil().max(point.y.floor() - 80.);
    let w = (area.x + area.width - x).floor().min(1120.);
    let h = (area.y + area.height - y).floor().min(160.);
    if w < 1. || h < 1. {
        return Err(Failure::NoTarget);
    }
    static PERMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = PERMIT.try_acquire().map_err(|_| Failure::Timeout)?;
    let geometry = format!("{x},{y} {w}x{h}");
    let bytes = desktop::output(
        tokio::process::Command::new("grim").args(["-s", "1", "-g", &geometry, "-"]),
        1048576,
    )
    .await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        recognize(bytes, Point { x, y }, point)
    })
    .await
    .map_err(|_| Failure::Extraction)?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires local RustO models and Python Pillow"]
    fn synthetic_image() {
        let bytes = std::process::Command::new("python3")
            .args([
                "-c",
                r#"
import sys,subprocess
from PIL import Image, ImageDraw, ImageFont
font=ImageFont.truetype(subprocess.check_output(["fc-match","-f","%{file}","sans"],text=True),34)
im=Image.new("RGB",(1120,160),"white")
ImageDraw.Draw(im).text((560,80),"Hello amazing world",anchor="mm",font=font,fill="black")
im.save(sys.stdout.buffer,format="PNG")
"#,
            ])
            .output()
            .unwrap()
            .stdout;
        let origin = Point { x: 0., y: 0. };
        let hit = recognize(bytes.clone(), origin.clone(), Point { x: 560., y: 80. }).unwrap();
        assert_eq!(hit.text, "amazing");
        assert_eq!(
            recognize(bytes, origin, Point { x: 10., y: 80. }).err(),
            Some(Failure::NoTarget)
        )
    }
}
