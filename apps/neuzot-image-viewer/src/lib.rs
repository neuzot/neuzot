use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use rustix::fs::{Mode, OFlags, open};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 24_000_000;
const MAX_DECODER_BYTES: u64 = 192 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenError {
    Unreadable,
    Unsupported,
    TooLarge,
    InvalidImage,
}

pub fn read_image(path: &Path) -> Result<RgbaImage, OpenError> {
    // Do not follow leaf symlinks or wait for an input pipe. The same
    // descriptor is inspected and read, even if the path is replaced.
    if !path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err(OpenError::Unreadable);
    }
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| OpenError::Unreadable)?;
    let file = File::from(fd);
    let metadata = file.metadata().map_err(|_| OpenError::Unreadable)?;
    if !metadata.is_file() {
        return Err(OpenError::Unreadable);
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(OpenError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| OpenError::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(OpenError::TooLarge);
    }
    decode(&bytes)
}

fn read_error(error: image::ImageError) -> OpenError {
    match error {
        image::ImageError::Limits(_) => OpenError::TooLarge,
        _ => OpenError::InvalidImage,
    }
}

fn decode(bytes: &[u8]) -> Result<RgbaImage, OpenError> {
    let format = match bytes {
        [137, b'P', b'N', b'G', 13, 10, 26, 10, ..] => ImageFormat::Png,
        [255, 216, 255, ..] => ImageFormat::Jpeg,
        _ => return Err(OpenError::Unsupported),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODER_BYTES);
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(read_error)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(OpenError::TooLarge);
    }
    let orientation = decoder.orientation().map_err(read_error)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(read_error)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn reads_both_formats_by_signature_instead_of_name() {
        let tmp = tempfile::tempdir().unwrap();
        let image = ImageBuffer::from_fn(32, 16, |_, _| Rgb([240u8, 140, 40]));
        let png = tmp.path().join("- a [photo]; .txt");
        let jpg = tmp.path().join("photo.png");
        image.save_with_format(&png, ImageFormat::Png).unwrap();
        image.save_with_format(&jpg, ImageFormat::Jpeg).unwrap();
        let decoded = read_image(&png).unwrap();
        assert_eq!(decoded.dimensions(), (32, 16));
        assert_eq!(decoded.get_pixel(0, 0).0, [240, 140, 40, 255]);
        let decoded = read_image(&jpg).unwrap();
        assert_eq!(decoded.dimensions(), (32, 16));
        assert!((i16::from(decoded.get_pixel(0, 0).0[0]) - 240).abs() < 4);
    }

    #[test]
    fn rejects_plaintext_and_malformed_supported_formats() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("image.png");
        fs::write(&path, "not an image").unwrap();
        assert_eq!(read_image(&path), Err(OpenError::Unsupported));
        fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        assert_eq!(read_image(&path), Err(OpenError::InvalidImage));
        fs::write(&path, b"\xff\xd8\xff").unwrap();
        assert_eq!(read_image(&path), Err(OpenError::InvalidImage));
    }

    #[test]
    fn refuses_link_and_directory_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("target.png");
        fs::write(&path, b"synthetic").unwrap();
        let link = tmp.path().join("linked.png");
        symlink(&path, &link).unwrap();
        assert_eq!(read_image(&link), Err(OpenError::Unreadable));
        assert_eq!(read_image(tmp.path()), Err(OpenError::Unreadable));
        let fifo = tmp.path().join("pipe.png");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        assert_eq!(read_image(&fifo), Err(OpenError::Unreadable));
    }

    #[test]
    fn refuses_large_encoded_file_and_large_image_header() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("large.png");
        File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert_eq!(read_image(&path), Err(OpenError::TooLarge));
        let image = ImageBuffer::from_fn(MAX_SIDE + 1, 1, |_, _| Rgb([240u8, 140, 40]));
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            image.save_with_format(&path, format).unwrap();
            assert_eq!(read_image(&path), Err(OpenError::TooLarge), "{format:?}");
        }
    }
}
