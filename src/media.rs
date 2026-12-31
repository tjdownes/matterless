// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Decoding of pictures that come from the network. Everything here treats the bytes as hostile: strict size limits, only PNG and
//! JPEG, and a hard cap on the decoded dimensions and memory so a tiny file cannot claim a gigantic image.

use crate::sync::lock;
use std::{io::Cursor, sync::{Mutex, MutexGuard}};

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
    /// Also accept a GIF (only its first frame is used).
    pub gif: bool,
    /// Also accept a WebP (an animated one: its first frame).
    pub webp: bool,
}

pub const AVATAR: Limits = Limits { max_bytes: 1 << 20, max_side: 2048, max_alloc: 32 << 20, out_side: 96, square: true, gif: false, webp: false };
pub const PICTURE: Limits = Limits { max_bytes: 8 << 20, max_side: 4096, max_alloc: 96 << 20, out_side: 1024, square: false, gif: false, webp: true };

/// The viewer's own copy of the one picture it shows, so that zooming shows real detail (at most what the GPU takes).
const LARGE_SIDE: u32 = 4096;

pub fn decode_large(bytes: &[u8], max_texture_side: u32) -> Result<Rgba, String> {
    // (this may be the original file, whose progressive coefficients count too)
    decode(bytes, &Limits { max_alloc: PICTURE.max_alloc.saturating_sub(progressive_extra(bytes)), out_side: LARGE_SIDE.min(max_texture_side), ..PICTURE })
}

/// How the camera was held (an original file says so; the server's preview is already turned).
fn orientation(bytes: &[u8]) -> Option<image::metadata::Orientation> {
    use image::ImageDecoder;
    image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?.orientation().ok()
}

/// A tile of the Files window: the server's preview, kept small (a grid tile is under 200 pt wide).
pub const TILE: Limits = Limits { out_side: 384, ..PICTURE };
/// The server's own thumbnail of an attached image (120 x 100), for the 32 pt pictures of the Files window's list.
pub const THUMB: Limits = Limits { max_bytes: 1 << 20, max_side: 1024, max_alloc: 16 << 20, webp: false, ..TILE };

/// A webhook's picture: fetched like a link picture, kept at avatar size.
pub const ICON: Limits = Limits { out_side: 96, square: true, ..PICTURE };

/// Custom emoji: Mattermost keeps them at most 128 px; anything bigger than 1024 px or 1 MB is refused, the rest is shrunk to 64 px.
/// PNG, JPEG, GIF and WebP (an animated one plays: see `decode_emoji`).
pub const EMOJI: Limits = Limits { max_bytes: 1 << 20, max_side: 1024, max_alloc: 16 << 20, out_side: 64, square: false, gif: true, webp: true };

pub fn decode_avatar(bytes: &[u8]) -> Result<Rgba, String> {
    decode(bytes, &AVATAR)
}

#[cfg(test)]
pub fn decode_picture(bytes: &[u8]) -> Result<Rgba, String> {
    decode(bytes, &PICTURE)
}

/// Held while a picture that may take up to `PICTURE.max_alloc` or more is decoded: several threads fetch such pictures, and a message full of
/// huge ones must not take that much memory on each of them.
static BIG: Mutex<()> = Mutex::new(());

fn one_big() -> MutexGuard<'static, ()> {
    lock(&BIG) // (a decoder that panicked left nothing behind)
}

pub fn decode(bytes: &[u8], lim: &Limits) -> Result<Rgba, String> {
    if bytes.is_empty() || bytes.len() as u64 > lim.max_bytes {
        return Err("picture is empty or too large".into());
    }
    let large = lim.out_side > PICTURE.out_side;
    let _one = (large || lim.max_alloc >= PICTURE.max_alloc).then(one_big);
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let ok = match reader.format() {
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg) => true,
        Some(image::ImageFormat::Gif) => lim.gif, // a GIF emoji: the first frame
        Some(image::ImageFormat::WebP) => lim.webp, // emoji and link pictures come as WebP often
        _ => false,
    };
    if !ok {
        // say what it looks like instead (the first bytes tell a WebP or AVIF from garbage)
        let head: String = bytes.iter().take(12).map(|b| if b.is_ascii_graphic() { *b as char } else { '.' }).collect();
        let (gif, webp) = (if lim.gif { ", GIF" } else { "" }, if lim.webp { ", WebP" } else { "" });
        return Err(format!("not a supported picture (PNG, JPEG{gif}{webp}; it starts with \"{head}\")"));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(lim.max_side);
    limits.max_image_height = Some(lim.max_side);
    limits.max_alloc = Some(lim.max_alloc);
    let mut img = if reader.format() == Some(image::ImageFormat::WebP) {
        decode_webp(bytes, limits, lim)?
    } else {
        reader.limits(limits);
        reader.decode().map_err(|e| e.to_string())?
    };
    if lim.square {
        // Avatars are square: crop the middle square so a wide picture is not stretched.
        let side = img.width().min(img.height());
        img = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    }
    // only ever shrink: `thumbnail` would also enlarge a small picture
    let mut small = if img.width() > lim.out_side || img.height() > lim.out_side { img.thumbnail(lim.out_side, lim.out_side) } else { img };
    if let Some(turn) = large.then(|| orientation(bytes)).flatten() {
        small.apply_orientation(turn);
    }
    let small = small.into_rgba8();
    Ok(Rgba { width: small.width() as usize, height: small.height() as usize, data: small.into_raw() })
}

/// Bytes a progressive JPEG needs beside its result: the decoder keeps every coefficient (2 bytes each) until the last scan and does not
/// count them against `max_alloc`. 0 for any other file.
pub fn progressive_extra(jpeg: &[u8]) -> u64 {
    let (mut at, mut most) = (2, 0); // after the start marker: segments of `ff`, kind, length (2 bytes, which count themselves)
    // like the decoder: whatever stands before the next `ff` is passed over, and so are `ff` and 0 before the kind
    while let Some(ff) = jpeg.get(at..).and_then(|b| b.iter().position(|x| *x == 0xff)) {
        at += ff;
        at += jpeg[at..].iter().take_while(|x| matches!(x, 0xff | 0)).count();
        let Some(&[kind, hi, lo]) = jpeg.get(at..).and_then(|b| b.first_chunk::<3>()) else { break };
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        if kind == 0xda || len < 2 {
            break; // the picture data starts, or nonsense
        }
        if kind == 0xc2 {
            most = most.max(coefficients(&jpeg[at + 3..]));
        }
        at += 1 + len;
    }
    most
}

/// The bytes of coefficients a frame header asks for: precision, height, width, components, then for each: id, sampling (across and down,
/// 4 bits each), table.
fn coefficients(frame: &[u8]) -> u64 {
    let Some(&[_, h1, h0, w1, w0, n]) = frame.first_chunk::<6>() else { return 0 };
    let side = |a, b| u64::from(u16::from_be_bytes([a, b]));
    let parts: Vec<(u64, u64)> = frame[6..].as_chunks::<3>().0.iter().take(n.into()).map(|c| (u64::from(c[1] >> 4).max(1), u64::from(c[1] & 15).max(1))).collect();
    let (across, down) = parts.iter().fold((1, 1), |m, p| (m.0.max(p.0), m.1.max(p.1)));
    let units = side(w1, w0).div_ceil(8 * across) * side(h1, h0).div_ceil(8 * down);
    units * parts.iter().map(|p| p.0 * p.1).sum::<u64>() * 64 * 2
}

/// A WebP, with the same limits as the other formats; an animated one gives its first frame.
fn decode_webp(bytes: &[u8], limits: image::Limits, lim: &Limits) -> Result<image::DynamicImage, String> {
    use image::{AnimationDecoder, ImageDecoder};
    let mut dec = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let (w, h) = dec.dimensions();
    if w == 0 || h == 0 || w > lim.max_side || h > lim.max_side {
        return Err("Image size exceeds limit".into());
    }
    // the library does not hold WebP to `max_alloc` (it only checks the sides): do it here, counting the canvas, a decoding copy and the result
    if u64::from(w) * u64::from(h) * 4 * 3 > lim.max_alloc {
        return Err("Image size exceeds limit".into());
    }
    dec.set_limits(limits).map_err(|e| e.to_string())?;
    if dec.has_animation() {
        let frame = dec.into_frames().next().ok_or("the animation has no frames")?.map_err(|e| e.to_string())?;
        Ok(image::DynamicImage::ImageRgba8(frame.into_buffer()))
    } else {
        image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())
    }
}

/// An animated GIF: its frames (all the same size) and how long each one shows, in milliseconds.
pub struct Animation {
    pub frames: Vec<(Rgba, u32)>,
}

/// Largest GIF file we fetch and decode.
pub const GIF_MAX_BYTES: u64 = 8 << 20;
const GIF_MAX_SIDE: u32 = 2048;
const GIF_MAX_FRAMES: usize = 150;
/// All the decoded frames together stay below this many bytes (the pictures are shrunk to fit).
const GIF_MAX_TOTAL: u64 = 32 << 20;
const GIF_OUT_SIDE: u32 = 480;
const GIF_MIN_SIDE: u32 = 96;

/// The side that keeps `frames` pictures of that size within `GIF_MAX_TOTAL`, between a floor and `GIF_OUT_SIDE`.
fn gif_side(frames: usize) -> u32 {
    let per_frame = GIF_MAX_TOTAL as f64 / (frames.max(1) as f64 * 4.0);
    (per_frame.sqrt() as u32).clamp(GIF_MIN_SIDE, GIF_OUT_SIDE)
}

/// How long a GIF frame shows: browsers treat anything under 20 ms as 100 ms; the longest we honour is 10 s.
fn gif_delay_ms(numer: u32, denom: u32) -> u32 {
    let ms = numer.checked_div(denom).unwrap_or(100);
    if ms < 20 { 100 } else { ms.min(10_000) }
}

/// Decode an animated GIF with hard limits (file size, canvas size, frame count, total memory). A one-frame GIF is fine: it is just a picture.
pub fn decode_gif(bytes: &[u8]) -> Result<Animation, String> {
    use image::{AnimationDecoder, ImageDecoder};
    if bytes.is_empty() || bytes.len() as u64 > GIF_MAX_BYTES {
        return Err("GIF is empty or too large".into());
    }
    let mut dec = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let (w, h) = dec.dimensions();
    if w == 0 || h == 0 || w > GIF_MAX_SIDE || h > GIF_MAX_SIDE {
        return Err("GIF canvas is too large".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(GIF_MAX_SIDE);
    limits.max_image_height = Some(GIF_MAX_SIDE);
    limits.max_alloc = Some(96 << 20);
    dec.set_limits(limits).map_err(|e| e.to_string())?;
    // every frame the decoder gives is a full canvas (up to 16 MB): shrink each one at once, so the peak is the shrunk frames
    // plus one canvas, not 150 canvases
    let mut raw: Vec<(image::RgbaImage, u32)> = Vec::new();
    let mut cur = GIF_OUT_SIDE;
    for frame in dec.into_frames().take(GIF_MAX_FRAMES) {
        let frame = frame.map_err(|e| e.to_string())?;
        let (n, d) = frame.delay().numer_denom_ms();
        raw.push((shrink(frame.into_buffer(), cur), gif_delay_ms(n, d)));
        // what is held never passes the budget: when it would, every frame so far goes to the side that fits twice as many (so this
        // happens a few times, not at every frame)
        if cur > gif_side(raw.len()) {
            cur = gif_side((raw.len() * 2).min(GIF_MAX_FRAMES));
            raw = raw.into_iter().map(|(img, ms)| (shrink(img, cur), ms)).collect();
        }
    }
    if raw.is_empty() {
        return Err("GIF has no frames".into());
    }
    // then as small as the whole animation needs to stay within the memory budget
    let side = gif_side(raw.len());
    let frames = raw
        .into_iter()
        .map(|(img, ms)| {
            let img = shrink(img, side);
            (Rgba { width: img.width() as usize, height: img.height() as usize, data: img.into_raw() }, ms)
        })
        .collect();
    Ok(Animation { frames })
}

/// A custom emoji: a still picture, or the frames of an animated GIF or WebP.
pub enum EmojiPicture {
    Still(Rgba),
    Animated(Animation),
}

/// At most this many frames of an animated emoji are kept (each at most `EMOJI.out_side` px, so about 16 KB a frame).
const EMOJI_FRAMES: usize = 40;

/// The frames of an animated emoji, each shrunk at once; fewer than two frames means it is not really animated.
fn emoji_frames(frames: image::Frames<'_>) -> Result<Animation, String> {
    let mut out = Vec::new();
    for f in frames.take(EMOJI_FRAMES) {
        let f = match f {
            Ok(f) => f,
            Err(_) if !out.is_empty() => break, // a damaged later frame: keep what was read (one frame then shows as a still)
            Err(e) => return Err(e.to_string()),
        };
        let (n, d) = f.delay().numer_denom_ms();
        let img = shrink(f.into_buffer(), EMOJI.out_side);
        out.push((Rgba { width: img.width() as usize, height: img.height() as usize, data: img.into_raw() }, gif_delay_ms(n, d)));
    }
    Ok(Animation { frames: out })
}

/// Decode a custom emoji with `EMOJI`'s limits, keeping the animation of a GIF or WebP (a still picture otherwise, or when the file turns
/// out to have a single frame).
pub fn decode_emoji(bytes: &[u8]) -> Result<EmojiPicture, String> {
    // a file whose animation cannot be read may still have a picture in it: try that before giving up
    decode_emoji_frames(bytes).or_else(|e| decode(bytes, &EMOJI).map(EmojiPicture::Still).map_err(|_| e))
}

fn decode_emoji_frames(bytes: &[u8]) -> Result<EmojiPicture, String> {
    use image::{AnimationDecoder, ImageDecoder};
    if bytes.is_empty() || bytes.len() as u64 > EMOJI.max_bytes {
        return Err("picture is empty or too large".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(EMOJI.max_side);
    limits.max_image_height = Some(EMOJI.max_side);
    limits.max_alloc = Some(EMOJI.max_alloc);
    let animated = match image::guess_format(bytes).ok() {
        Some(image::ImageFormat::Gif) => {
            let mut dec = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
            let (w, h) = dec.dimensions();
            if w == 0 || h == 0 || w > EMOJI.max_side || h > EMOJI.max_side {
                return Err("Image size exceeds limit".into());
            }
            dec.set_limits(limits).map_err(|e| e.to_string())?;
            Some(emoji_frames(dec.into_frames())?)
        }
        Some(image::ImageFormat::WebP) => {
            let mut dec = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
            let (w, h) = dec.dimensions();
            if w == 0 || h == 0 || w > EMOJI.max_side || h > EMOJI.max_side || u64::from(w) * u64::from(h) * 4 * 3 > EMOJI.max_alloc {
                return Err("Image size exceeds limit".into());
            }
            if dec.has_animation() {
                dec.set_limits(limits).map_err(|e| e.to_string())?;
                Some(emoji_frames(dec.into_frames())?)
            } else {
                None
            }
        }
        _ => None,
    };
    match animated {
        Some(a) if a.frames.len() > 1 => Ok(EmojiPicture::Animated(a)),
        _ => decode(bytes, &EMOJI).map(EmojiPicture::Still),
    }
}

/// Shrink a picture to fit `side` pixels (never enlarge it).
fn shrink(img: image::RgbaImage, side: u32) -> image::RgbaImage {
    if img.width() <= side && img.height() <= side {
        return img;
    }
    let k = f64::from(side) / f64::from(img.width().max(img.height()));
    let (nw, nh) = (((f64::from(img.width()) * k) as u32).max(1), ((f64::from(img.height()) * k) as u32).max(1));
    image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle)
}

/// Which frame shows `t` seconds after the animation began (it loops), and how long until the next one: `delays` in milliseconds.
pub fn frame_at(delays: &[u32], t: f64) -> (usize, f64) {
    let total: f64 = delays.iter().map(|d| f64::from(*d)).sum::<f64>() / 1000.0;
    if delays.is_empty() || total <= 0.0 {
        return (0, 1.0);
    }
    let mut at = t.max(0.0) % total;
    for (i, d) in delays.iter().enumerate() {
        let d = f64::from(*d) / 1000.0;
        if at < d {
            return (i, d - at);
        }
        at -= d;
    }
    (delays.len() - 1, 0.1)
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

    #[test]
    fn the_viewers_copy_keeps_the_detail_up_to_the_gpus_limit() {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(2000, 10).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let wide = |side| decode_large(png.get_ref(), side).unwrap().width;
        assert_eq!((decode_picture(png.get_ref()).unwrap().width, wide(8192), wide(1500)), (1024, 2000, 1500));
    }

    #[test]
    fn the_viewers_copy_is_turned_as_the_camera_was_held() {
        let mut jpeg = Cursor::new(Vec::new());
        image::RgbImage::new(20, 10).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let mut jpeg = jpeg.into_inner();
        // an EXIF segment with one entry: orientation (0x112) 6, a quarter turn
        let exif = b"\xff\xe1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let p = decode_large(&jpeg, 8192).unwrap();
        assert_eq!((p.width, p.height), (10, 20));
    }

    #[test]
    fn a_progressive_jpeg_counts_the_coefficients_the_decoder_keeps() {
        let jpeg = |kind: u8, sampling: u8| {
            let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff]; // start, one other segment, a padding byte
            b.extend([0xff, kind, 0, 17, 8, 0, 100, 0, 200, 3, 1, sampling, 0, 2, 0x11, 1, 3, 0x11, 1, 0xff, 0xda]); // 200 x 100
            b
        };
        assert_eq!(progressive_extra(&jpeg(0xc2, 0x22)), 13 * 7 * 6 * 64 * 2, "colour at half size: 6 blocks for each 16 x 16");
        assert_eq!(progressive_extra(&jpeg(0xc2, 0x11)), 25 * 13 * 3 * 64 * 2);
        assert_eq!(progressive_extra(&jpeg(0xc0, 0x22)), 0, "not progressive");
        // what the decoder passes over does not hide the frame header
        for junk in [&[7][..], &[0; 9], &[1, 0xff, 0, 0]] {
            let mut b = jpeg(0xc2, 0x22);
            b.splice(8..8, junk.iter().copied());
            assert_eq!(progressive_extra(&b), 13 * 7 * 6 * 64 * 2, "{junk:?}");
        }
        let whole = jpeg(0xc2, 0);
        for cut in 0..whole.len() {
            progressive_extra(&whole[..cut]); // a cut or senseless header must not panic
        }
        assert_eq!(progressive_extra(b"not a picture"), 0);
    }

    /// A tiny two-frame GIF made by hand: 2x2, red then blue, 100 ms each.
    fn gif_two_frames() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            for color in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
                let img = image::RgbaImage::from_pixel(2, 2, image::Rgba(color));
                let frame = image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(100, 1));
                enc.encode_frame(frame).unwrap();
            }
        }
        out
    }

    #[test]
    fn a_gif_decodes_into_frames_with_delays() {
        let a = decode_gif(&gif_two_frames()).unwrap();
        assert_eq!(a.frames.len(), 2);
        assert_eq!((a.frames[0].0.width, a.frames[0].0.height, a.frames[0].1), (2, 2, 100));
        assert_eq!(&a.frames[0].0.data[..4], &[255, 0, 0, 255]);
        assert_eq!(&a.frames[1].0.data[..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn a_big_canvas_gif_is_shrunk_frame_by_frame() {
        // 1024x1024, 30 frames: every frame ends up within the output side, memory use stays small
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            for i in 0..30u8 {
                let img = image::RgbaImage::from_pixel(1024, 1024, image::Rgba([i * 8, 0, 0, 255]));
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(50, 1))).unwrap();
            }
        }
        let a = decode_gif(&out).unwrap();
        assert_eq!(a.frames.len(), 30);
        assert!(a.frames.iter().all(|(f, ms)| f.width <= GIF_OUT_SIDE as usize && f.height <= GIF_OUT_SIDE as usize && *ms == 50));
    }

    #[test]
    fn a_long_gif_stays_within_the_memory_budget() {
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new_with_speed(&mut out, 30); // (speed 1 would take minutes in a debug build)
            for i in 0..GIF_MAX_FRAMES as u32 + 20 {
                let img = image::RgbaImage::from_fn(300, 300, |x, y| image::Rgba([(x + i) as u8, y as u8, 7, 255]));
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(40, 1))).unwrap();
            }
        }
        let a = decode_gif(&out).unwrap();
        assert_eq!(a.frames.len(), GIF_MAX_FRAMES);
        let total: u64 = a.frames.iter().map(|(f, _)| f.data.len() as u64).sum();
        assert!(total <= GIF_MAX_TOTAL, "{total} bytes");
    }

    #[test]
    fn hostile_gifs_are_refused_not_crashed() {
        assert!(decode_gif(&[]).is_err());
        assert!(decode_gif(b"GIF89a").is_err());
        assert!(decode_gif(b"not a gif at all").is_err());
        let mut cut = gif_two_frames();
        cut.truncate(cut.len() / 2);
        let _ = decode_gif(&cut); // must not panic
        assert!(decode_gif(&vec![0u8; (GIF_MAX_BYTES + 1) as usize]).is_err());
    }

    #[test]
    fn gif_memory_and_timing_rules() {
        assert_eq!(gif_side(1), GIF_OUT_SIDE);
        assert!(gif_side(150) < GIF_OUT_SIDE && gif_side(150) >= GIF_MIN_SIDE);
        assert_eq!(gif_side(100_000), GIF_MIN_SIDE);
        assert!(u64::from(gif_side(150)).pow(2) * 4 * 150 <= GIF_MAX_TOTAL);
        assert_eq!((gif_delay_ms(0, 1), gif_delay_ms(10, 1), gif_delay_ms(50, 1), gif_delay_ms(1, 0), gif_delay_ms(999_999, 1)), (100, 100, 50, 100, 10_000));
    }

    #[test]
    fn frames_are_picked_by_time_and_loop() {
        let d = [100, 200, 100];
        assert_eq!(frame_at(&d, 0.0).0, 0);
        assert_eq!(frame_at(&d, 0.15).0, 1);
        assert_eq!(frame_at(&d, 0.35).0, 2);
        assert_eq!(frame_at(&d, 0.4).0, 0); // looped
        assert!((frame_at(&d, 0.05).1 - 0.05).abs() < 1e-9);
        assert_eq!(frame_at(&[], 3.0), (0, 1.0));
        assert_eq!(frame_at(&d, -5.0).0, 0);
    }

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
    fn big_pictures_are_decoded_one_at_a_time_and_avatars_do_not_wait() {
        let held = one_big();
        let small = png(2, 2, ColorType::L8, 0);
        assert!(decode_avatar(&small).is_ok() && decode_emoji(&small).is_ok());
        let decoding = std::thread::spawn(move || decode_picture(&small).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!decoding.is_finished(), "it waits for the one before");
        drop(held);
        assert!(decoding.join().unwrap());
    }

    /// Run by hand (bead mtl-y4e): the longest GIF, 150 frames of 2048 x 2048.
    #[test]
    #[ignore = "a measurement"]
    fn perf_gif() {
        let mut bytes = Vec::new();
        let mut enc = image::codecs::gif::GifEncoder::new_with_speed(&mut bytes, 30);
        for n in 0..150u8 {
            enc.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(2048, 2048, image::Rgba([n, 0, 0, 255])))).unwrap();
        }
        drop(enc);
        let t = std::time::Instant::now();
        assert_eq!(decode_gif(&bytes).unwrap().frames.len(), 150);
        eprintln!("took {:?} for {} bytes", t.elapsed(), bytes.len());
    }

    /// Run by hand (bead mtl-y4e) under `/usr/bin/time -l` for the memory: four threads with three pictures of 11 megapixels each.
    #[test]
    #[ignore = "a measurement"]
    fn perf_decode_peak() {
        let b = png(4096, 2700, ColorType::Rgba8, 7);
        let t = std::time::Instant::now();
        std::thread::scope(|s| (0..4).for_each(|_| { s.spawn(|| (0..3).for_each(|_| assert!(decode_picture(&b).is_ok()))); }));
        eprintln!("took {:?}", t.elapsed());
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
    fn a_webp_is_read_for_emoji_and_link_pictures_but_not_avatars() {
        let mut out = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(&[255, 0, 0, 255, 0, 0, 255, 255], 2, 1, image::ExtendedColorType::Rgba8).unwrap();
        let e = decode(&out, &EMOJI).unwrap();
        assert_eq!((e.width, e.height, &e.data[..4]), (2, 1, &[255u8, 0, 0, 255][..]));
        assert!(decode(&out, &PICTURE).is_ok());
        assert!(decode(&out, &AVATAR).is_err());
        let cut = &out[..out.len() / 2];
        assert!(decode(cut, &EMOJI).is_err()); // truncated: an error, not a panic
        // a VP8L header claiming 16383 x 16383: refused at once
        let mut huge = b"RIFF\x1a\0\0\0WEBPVP8L\x0e\0\0\0\x2f".to_vec();
        huge.extend((16382u32 | (16382 << 14)).to_le_bytes());
        huge.extend([0u8; 10]);
        assert!(decode(&huge, &PICTURE).is_err() && decode(&huge, &EMOJI).is_err());
        // within the side limit but over the memory budget (4096 x 4096 x 12 bytes > 96 MB)
        let mut wide = huge.clone();
        wide[21..25].copy_from_slice(&(4095u32 | (4095 << 14)).to_le_bytes());
        assert!(decode(&wide, &PICTURE).is_err());
    }

    #[test]
    fn an_animated_gif_emoji_keeps_its_frames_and_a_single_frame_is_a_still() {
        match decode_emoji(&gif_two_frames()).unwrap() {
            EmojiPicture::Animated(a) => assert_eq!((a.frames.len(), a.frames[0].1), (2, 100)),
            EmojiPicture::Still(_) => panic!("expected an animation"),
        }
        let mut one = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut one);
            enc.encode_frame(image::Frame::from_parts(image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])), 0, 0, image::Delay::from_numer_denom_ms(100, 1))).unwrap();
        }
        assert!(matches!(decode_emoji(&one).unwrap(), EmojiPicture::Still(_)));
        let mut png_bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png_bytes).write_image(&[0u8; 16], 2, 2, image::ExtendedColorType::Rgba8).unwrap();
        assert!(matches!(decode_emoji(&png_bytes).unwrap(), EmojiPicture::Still(_)));
        assert!(decode_emoji(b"not a picture").is_err());
        assert!(decode_emoji(&[]).is_err());
    }

    #[test]
    fn custom_emoji_are_small_png_or_jpeg_only() {
        let ok = png(40, 20, ColorType::Rgba8, 7);
        let e = decode(&ok, &EMOJI).unwrap();
        assert_eq!((e.width, e.height), (40, 20)); // never enlarged
        let big = decode(&png(200, 100, ColorType::Rgba8, 7), &EMOJI).unwrap();
        assert_eq!((big.width, big.height), (64, 32)); // shrunk to 64, aspect kept
        assert!(decode(&png(1100, 10, ColorType::Rgba8, 7), &EMOJI).is_err()); // wider than 1024
        // a GIF emoji shows its first frame; attached pictures and avatars still refuse GIF
        let g = decode(&gif_two_frames(), &EMOJI).unwrap();
        assert_eq!((g.width, g.height, &g.data[..4]), (2, 2, &[255u8, 0, 0, 255][..]));
        assert!(decode(&gif_two_frames(), &PICTURE).is_err() && decode(&gif_two_frames(), &AVATAR).is_err());
        assert!(decode(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;", &EMOJI).is_err()); // a broken one is refused
        assert!(decode(&vec![0u8; (EMOJI.max_bytes + 1) as usize], &EMOJI).is_err());
    }
}
