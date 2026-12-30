#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Format {
    Image(&'static str),
    Pdf,
    Video,
}

// Never ask a general-purpose decoder to identify arbitrary text, playlists,
// scripts or URLs. Select the image coder explicitly from the file signature.
pub(super) fn format(bytes: &[u8]) -> Option<Format> {
    use Format::*;
    Some(match bytes {
        [137, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Image("png"),
        [255, 216, 255, ..] => Image("jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Image("gif"),
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Image("bmp"),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Image("tiff"),
        [b'R', b'I', b'F', b'F', ..] => match bytes.get(8..12)? {
            b"WEBP" => Image("webp"),
            b"AVI " => Video,
            _ => return None,
        },
        [0, 0, _, _, b'f', b't', b'y', b'p', ..] => match bytes.get(8..12)? {
            b"avif" | b"avis" | b"heic" | b"heix" | b"mif1" | b"msf1" => Image("heic"),
            _ => Video,
        },
        [b'%', b'P', b'D', b'F', b'-', ..] => Pdf,
        [0x1a, 0x45, 0xdf, 0xa3, ..]
        | [b'O', b'g', b'g', b'S', ..]
        | [b'F', b'L', b'V', 1, ..]
        | [0, 0, 1, 0xba, ..] => Video,
        _ => return None,
    })
}

