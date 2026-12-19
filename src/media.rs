// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Decoding of pictures that come from the network. Everything here treats the bytes as hostile: strict size limits, only PNG and
//! JPEG, and a hard cap on the decoded dimensions and memory so a tiny file cannot claim a gigantic image.

use std::io::Cursor;

/// A decoded picture: RGBA, 8 bits per channel.
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// Largest avatar response we accept.
pub const MAX_AVATAR_BYTES: u64 = 1 << 20;
/// Largest picture we are willing to decode (pixels per side) and the memory the decoder may use.
const MAX_SIDE: u32 = 2048;
const MAX_ALLOC: u64 = 32 << 20;
/// Avatars are drawn at most this big (device pixels), so they are shrunk to it.
const AVATAR_SIDE: u32 = 96;

pub fn decode_avatar(bytes: &[u8]) -> Result<Rgba, String> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_AVATAR_BYTES {
        return Err("picture is empty or too large".into());
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
        return Err("not a PNG or JPEG picture".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| e.to_string())?;
    // Avatars are square: crop the middle square (so a wide picture is not stretched), then only ever shrink, because
    // `thumbnail` would also enlarge a small picture.
    let side = img.width().min(img.height());
    let img = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    let small = if side > AVATAR_SIDE { img.thumbnail(AVATAR_SIDE, AVATAR_SIDE) } else { img }.to_rgba8();
    Ok(Rgba { width: small.width() as usize, height: small.height() as usize, data: small.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ColorType, ImageEncoder, codecs::png::PngEncoder};

    fn png(w: u32, h: u32, color: ColorType, fill: u8) -> Vec<u8> {
        let channels = match color {
            ColorType::L8 => 1,
            ColorType::Rgba8 => 4,
            _ => 3,
        };
        let pixels = vec![fill; (w * h) as usize * channels];
        let mut out = vec![];
        PngEncoder::new(&mut out).write_image(&pixels, w, h, color.into()).unwrap();
        out
    }

    #[test]
    fn a_normal_picture_is_decoded_and_shrunk() {
        let big = png(400, 300, ColorType::Rgba8, 200);
        let a = decode_avatar(&big).unwrap();
        assert!(a.width <= 96 && a.height <= 96 && a.width > 0 && a.height > 0);
        assert_eq!(a.data.len(), a.width * a.height * 4);
        let small = decode_avatar(&png(8, 8, ColorType::Rgb8, 10)).unwrap();
        assert_eq!((small.width, small.height), (8, 8)); // never enlarged
    }

    #[test]
    fn avatars_come_out_square_and_jpeg_works_too() {
        let wide = decode_avatar(&png(300, 100, ColorType::Rgb8, 90)).unwrap();
        assert_eq!((wide.width, wide.height), (96, 96)); // cropped to the middle square, not stretched
        let tiny_wide = decode_avatar(&png(20, 10, ColorType::Rgb8, 90)).unwrap();
        assert_eq!((tiny_wide.width, tiny_wide.height), (10, 10));
        let mut jpeg = vec![];
        let pixels = vec![128u8; 200 * 200 * 3];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).write_image(&pixels, 200, 200, ColorType::Rgb8.into()).unwrap();
        let j = decode_avatar(&jpeg).unwrap();
        assert_eq!((j.width, j.height), (96, 96));
    }

    #[test]
    fn the_side_limit_is_exact() {
        assert!(decode_avatar(&png(2048, 1, ColorType::L8, 0)).is_ok());
        assert!(decode_avatar(&png(2049, 1, ColorType::L8, 0)).is_err());
        assert!(decode_avatar(&png(1, 2049, ColorType::L8, 0)).is_err());
    }

    #[test]
    fn a_tiny_file_that_claims_a_huge_picture_is_refused() {
        let bomb = png(3000, 3000, ColorType::L8, 0); // a few KB on the wire, 9 MB decoded, over the side limit
        assert!(bomb.len() < 100_000);
        assert!(decode_avatar(&bomb).is_err());
    }

    #[test]
    fn garbage_html_and_other_formats_are_refused() {
        assert!(decode_avatar(b"").is_err());
        assert!(decode_avatar(b"<html>not a picture</html>").is_err());
        assert!(decode_avatar(&[0u8; 64]).is_err());
        assert!(decode_avatar(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").is_err()); // GIF is not accepted
        let mut cut = png(64, 64, ColorType::Rgba8, 5);
        cut.truncate(cut.len() / 2);
        assert!(decode_avatar(&cut).is_err()); // truncated
        assert!(decode_avatar(&vec![0x89; (MAX_AVATAR_BYTES + 1) as usize]).is_err()); // too many bytes
    }
}
