//! Decode each 1280 × 800 lab capture and verify its pixels against both logs.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{fs, io::BufReader, path::Path};

pub(super) const WIDTH: u32 = 1280;
pub(super) const HEIGHT: u32 = 800;

pub(super) fn frame_hash(path: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(pixels(path)?)))
}

pub(super) fn pixels(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "expected a screenshot file"
    );
    let mut reader = png::Decoder::new(BufReader::new(fs::File::open(path)?)).read_info()?;
    let info = reader.info();
    ensure!(
        (info.width, info.height) == (WIDTH, HEIGHT),
        "wrong screenshot dimensions"
    );
    ensure!(
        matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
            && info.bit_depth == png::BitDepth::Eight,
        "unexpected screenshot format"
    );
    let mut pixels = vec![0; reader.output_buffer_size().context("invalid PNG size")?];
    let frame = reader.next_frame(&mut pixels)?;
    reader.finish()?;
    let stride = frame.color_type.samples();
    ensure!(
        pixels.chunks_exact(stride).any(|p| p[..3] != pixels[..3]),
        "blank screenshot"
    );
    Ok(pixels)
}

pub(super) fn verify_pair(
    dir: &Path,
    log: &str,
    pass: &str,
    frames: [(&str, &str); 2],
    marker: impl Fn(&str, &str) -> String,
) -> bool {
    let Ok(inner) = fs::read_to_string(dir.join("run.log")) else {
        return false;
    };
    let verified = |line: &str| [log, &inner].iter().all(|s| s.lines().any(|l| l == line));
    if !verified(pass) {
        return false;
    }
    let [first, second] = frames.map(|(label, file)| {
        let hash = frame_hash(&dir.join(file)).ok()?;
        verified(&marker(label, &hash)).then_some(hash)
    });
    matches!((first, second), (Some(a), Some(b)) if a != b)
}

#[cfg(test)]
pub(super) fn screenshot(path: &Path, color: u8) -> Result<String> {
    let mut pixels = vec![0; (WIDTH * HEIGHT * 3) as usize];
    let half = pixels.len() / 2;
    pixels[half..].fill(color);
    let mut encoder = png::Encoder::new(fs::File::create(path)?, WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fastest);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(format!("{:x}", Sha256::digest(pixels)))
}
