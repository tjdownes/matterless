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

/// Limits for one kind of picture. Every number is a hard cap: nothing larger is fetched, decoded or kept.
pub struct Limits {
    /// Largest response body.
    pub max_bytes: u64,
    /// Largest picture we will decode (pixels per side) and the memory the decoder may use.
    pub max_side: u32,
    pub max_alloc: u64,
    /// The decoded picture is shrunk to at most this many pixels per side (never enlarged).
    pub out_side: u32,
    /// Crop to the middle square first (avatars).
    pub square: bool,
}

pub const AVATAR: Limits = Limits { max_bytes: 1 << 20, max_side: 2048, max_alloc: 32 << 20, out_side: 96, square: true };
pub const PICTURE: Limits = Limits { max_bytes: 8 << 20, max_side: 4096, max_alloc: 96 << 20, out_side: 1024, square: false };

/// Custom emoji: Mattermost keeps them at most 128 px; anything bigger than 512 px or 512 KB is refused, the rest is shrunk to 64 px.
/// Only PNG and JPEG: an animated GIF is not decoded (the `gif` feature of `image` is off), so it stays `:name:`.
pub const EMOJI: Limits = Limits { max_bytes: 512 << 10, max_side: 512, max_alloc: 16 << 20, out_side: 64, square: false };

pub fn decode_avatar(bytes: &[u8]) -> Result<Rgba, String> {
    decode(bytes, &AVATAR)
}

pub fn decode_picture(bytes: &[u8]) -> Result<Rgba, String> {
    decode(bytes, &PICTURE)
}

pub fn decode(bytes: &[u8], lim: &Limits) -> Result<Rgba, String> {
    if bytes.is_empty() || bytes.len() as u64 > lim.max_bytes {
        return Err("picture is empty or too large".into());
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
        return Err("not a PNG or JPEG picture".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(lim.max_side);
    limits.max_image_height = Some(lim.max_side);
    limits.max_alloc = Some(lim.max_alloc);
    reader.limits(limits);
    let mut img = reader.decode().map_err(|e| e.to_string())?;
    if lim.square {
        // Avatars are square: crop the middle square so a wide picture is not stretched.
        let side = img.width().min(img.height());
        img = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    }
    // only ever shrink: `thumbnail` would also enlarge a small picture
    let small = if img.width() > lim.out_side || img.height() > lim.out_side { img.thumbnail(lim.out_side, lim.out_side) } else { img }.to_rgba8();
    Ok(Rgba { width: small.width() as usize, height: small.height() as usize, data: small.into_raw() })
}

/// The size to draw a picture at: scaled to fit inside `max_w` x `max_h`, keeping the aspect ratio, never enlarged beyond its own size
/// (and at least 1 px). The width and height come from the server, so they are
/// untrusted: zero, negative or absurd values give a fixed placeholder shape instead of a huge or invalid area.
pub fn fit_size(w: i64, h: i64, max_w: f32, max_h: f32) -> (f32, f32) {
    if !(1..=100_000).contains(&w) || !(1..=100_000).contains(&h) {
        return (max_w.min(320.0), max_h.min(200.0));
    }
    let (w, h) = (w as f32, h as f32);
    let scale = (max_w / w).min(max_h / h).min(1.0);
    ((w * scale).max(1.0), (h * scale).max(1.0))
}

/// "1.2 MB" for a byte count that came from the server (negative counts as 0).
pub fn human_size(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    match b {
        b if b < 1024.0 => format!("{b:.0} B"),
        b if b < 1024.0 * 1024.0 => format!("{:.0} KB", b / 1024.0),
        b if b < 1024.0 * 1024.0 * 1024.0 => format!("{:.1} MB", b / (1024.0 * 1024.0)),
        b => format!("{:.1} GB", b / (1024.0 * 1024.0 * 1024.0)),
    }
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
    fn attached_pictures_keep_their_shape_and_have_bigger_limits() {
        let p = decode_picture(&png(2000, 1000, ColorType::Rgb8, 9)).unwrap();
        assert_eq!((p.width, p.height), (1024, 512)); // shrunk, aspect kept, not cropped
        assert!(decode_picture(&png(4096, 1, ColorType::L8, 0)).is_ok());
        assert!(decode_picture(&png(4097, 1, ColorType::L8, 0)).is_err());
        assert!(decode_picture(&vec![0x89; (PICTURE.max_bytes + 1) as usize]).is_err());
    }

    #[test]
    fn layout_sizes_from_the_server_are_clamped() {
        assert_eq!(fit_size(800, 400, 360.0, 280.0), (360.0, 180.0));
        assert_eq!(fit_size(100, 50, 360.0, 280.0), (100.0, 50.0)); // never enlarged
        assert_eq!(fit_size(400, 2000, 360.0, 280.0), (56.0, 280.0));
        for (w, h) in [(0, 0), (-5, 10), (10, -5), (i64::MAX, 1), (1, i64::MAX), (100_001, 5)] {
            assert_eq!(fit_size(w, h, 360.0, 280.0), (320.0, 200.0), "{w}x{h}"); // a lying size gives the fixed placeholder
        }
        let (w, h) = fit_size(100_000, 1, 360.0, 280.0);
        assert!(w.is_finite() && h >= 1.0);
    }

    #[test]
    fn sizes_are_shown_in_human_units() {
        assert_eq!(human_size(-3), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(1_572_864), "1.5 MB");
        assert!(human_size(i64::MAX).ends_with("GB"));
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
        assert!(decode_avatar(&vec![0x89; (AVATAR.max_bytes + 1) as usize]).is_err()); // too many bytes
    }

    #[test]
    fn custom_emoji_are_small_png_or_jpeg_only() {
        let ok = png(40, 20, ColorType::Rgba8, 7);
        let e = decode(&ok, &EMOJI).unwrap();
        assert_eq!((e.width, e.height), (40, 20)); // never enlarged
        let big = decode(&png(200, 100, ColorType::Rgba8, 7), &EMOJI).unwrap();
        assert_eq!((big.width, big.height), (64, 32)); // shrunk to 64, aspect kept
        assert!(decode(&png(600, 10, ColorType::Rgba8, 7), &EMOJI).is_err()); // wider than 512
        assert!(decode(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;", &EMOJI).is_err()); // animated formats are not decoded
        assert!(decode(&vec![0u8; (EMOJI.max_bytes + 1) as usize], &EMOJI).is_err());
    }
}
