// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The playback decoder: video frames (scaled, rotated, color-converted to RGBA) and audio (resampled to stereo f32 at the device rate),
//! one item at a time in file order. Everything here works on hostile input: packets without output are counted, sizes are checked.

use crate::{FOR_PLAY, MAX_DIM, MAX_PACKETS, MAX_PIXELS, picture_stream};
use ff::format::context::Input;
use ff::format::{Pixel, Sample, sample::Type as SType};
use ff::software::{resampling, scaling};
use ff::util::color;
use ff::{ChannelLayout, Dictionary, Packet, frame, media::Type};
use ffmpeg_next as ff;
use std::collections::VecDeque;

pub enum Item {
    Video { w: u32, h: u32, pts_ms: i64, rgba: Vec<u8> },
    Audio { pts_ms: i64, samples: Vec<f32> },
}

/// What the picture needs besides the pixels: how to turn the frame upright and square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Clockwise degrees (0, 90, 180, 270) the picture must be turned for display.
    pub rotation: u32,
    /// Sample aspect ratio (width : height of one pixel); 1:1 when unknown.
    pub sar: (i32, i32),
}

/// Audio chunk size handed to the app; a decoder frame can be bigger after resampling.
const AUDIO_CHUNK_FRAMES: usize = 8192;
/// Sound below this rate is not played: the lowest anybody uses is 8000 Hz, and brought up to the device's rate a lower one would grow without
/// measure.
const MIN_AUDIO_RATE: u32 = 4000;
/// Most stereo frames one decoder frame may become. The largest FLAC block at the lowest rate, for a 192 kHz device, is 3.1 million.
const MAX_RESAMPLED: u64 = 1 << 22;
/// Decoded output may hold off a seek's target for this many more packets than a plain read (a long group of pictures).
const SEEK_PACKET_FACTOR: u32 = 5;

pub struct Session {
    ic: Input,
    start_ms: i64,
    /// `None` for a sound file, like `vdec`.
    vidx: Option<usize>,
    aidx: Option<usize>,
    vdec: Option<ff::decoder::Video>,
    adec: Option<ff::decoder::Audio>,
    vtb: f64,
    atb: f64,
    look: Look,
    max_w: u32,
    max_h: u32,
    audio_rate: u32,
    scaler: Option<(scaling::Context, ScalerKey)>,
    resampler: Option<resampling::Context>,
    pending: VecDeque<Item>,
    skip_until_ms: i64,
    pkts_since_output: u32,
    eof_sent: bool,
    last_vpts: i64,
}

type ScalerKey = (Pixel, u32, u32, u32, u32, Matrix, bool);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// The YUV to RGB matrix: what the file says, else the usual guess (HD is BT.709, SD is BT.601).
pub fn matrix_for(space: color::Space, w: u32, h: u32) -> Matrix {
    use color::Space::*;
    match space {
        BT709 => Matrix::Bt709,
        BT470BG | SMPTE170M | SMPTE240M | FCC => Matrix::Bt601,
        BT2020NCL | BT2020CL => Matrix::Bt2020,
        _ if w >= 1280 || h > 576 => Matrix::Bt709,
        _ => Matrix::Bt601,
    }
}

/// Clockwise degrees from a display matrix (nine i32: 16.16 fixed point, the last three 2.30), snapped to a quarter turn.
pub fn rotation_from_matrix(m: &[i32; 9]) -> u32 {
    let f = |i: usize| f64::from(m[i]) / 65536.0;
    let (s0, s1) = (f(0).hypot(f(3)), f(1).hypot(f(4)));
    if s0 == 0.0 || s1 == 0.0 {
        return 0;
    }
    let deg = (f(1) / s1).atan2(f(0) / s0).to_degrees();
    ((deg / 90.0).round() as i32).rem_euclid(4) as u32 * 90
}

/// Size of the shown picture (even numbers, at most `max_w` x `max_h`, never enlarged beyond the SAR-corrected size) after the pixel shape
/// and the rotation are taken into account.
pub fn display_size(sw: u32, sh: u32, look: Look, max_w: u32, max_h: u32) -> (u32, u32) {
    let (n, d) = if look.sar.0 > 0 && look.sar.1 > 0 { (look.sar.0 as u64, look.sar.1 as u64) } else { (1, 1) };
    let pw = (u64::from(sw) * n / d).clamp(1, u64::from(sw) * 16); // a silly SAR must not make a huge picture
    let ph = u64::from(sh);
    let (ow, oh) = if look.rotation % 180 == 90 { (ph, pw) } else { (pw, ph) };
    let k = (max_w as f64 / ow as f64).min(max_h as f64 / oh as f64).min(1.0);
    let even = |v: f64| ((v as u32) & !1).max(2);
    (even(ow as f64 * k), even(oh as f64 * k))
}

/// Turn tightly packed RGBA (`w` x `h`) clockwise by 0, 90, 180 or 270 degrees; the result is `h` x `w` for a quarter turn.
pub fn rotate_rgba(src: &[u8], w: usize, h: usize, deg: u32) -> Vec<u8> {
    if deg == 0 || src.len() != w * h * 4 {
        return src.to_vec();
    }
    let mut out = vec![0u8; src.len()];
    let ow = if deg == 180 { w } else { h };
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match deg {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let (s, d) = ((y * w + x) * 4, (ny * ow + nx) * 4);
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

fn open_dec(ic: &Input, idx: usize) -> Result<ff::codec::decoder::Opened, String> {
    let st = ic.stream(idx).ok_or("no stream")?;
    let id = st.parameters().id();
    let codec = ff::codec::decoder::find(id).ok_or(format!("no decoder for {}", id.name()))?;
    let ctx = ff::codec::Context::from_parameters(st.parameters()).map_err(|e| e.to_string())?;
    let mut o = Dictionary::new();
    o.set("max_pixels", &MAX_PIXELS.to_string());
    o.set("codec_whitelist", FOR_PLAY.codecs);
    ctx.decoder().open_as_with(codec, o).map_err(|e| format!("decoder: {e}"))
}

/// Room for `samples` at `rate` brought up to `out_rate`, with the `held` ones that still wait in the resampler. None: refuse it, a decoder may
/// report another rate than the file's header, and a new one with every frame.
fn resampled(samples: usize, rate: u32, out_rate: u32, held: u64) -> Option<usize> {
    let room = samples as u64 * u64::from(out_rate) / u64::from(rate.max(1)) + held + 64;
    (rate >= MIN_AUDIO_RATE && room <= MAX_RESAMPLED).then_some(room as usize)
}

fn tb(num: i32, den: i32) -> f64 {
    f64::from(num) / f64::from(den.max(1))
}

impl Session {
    pub fn new(ic: Input, look: Look) -> Result<Session, String> {
        let (vidx, vtb) = picture_stream(&ic).map_or((None, 0.0), |s| (Some(s.index()), tb(s.time_base().numerator(), s.time_base().denominator())));
        let vdec = vidx.map(|i| open_dec(&ic, i)?.video().map_err(|e| e.to_string())).transpose()?;
        // a file whose sound cannot be decoded still plays, silently
        let audio = ic.streams().best(Type::Audio).and_then(|st| {
            let (i, t) = (st.index(), tb(st.time_base().numerator(), st.time_base().denominator()));
            open_dec(&ic, i).ok()?.audio().ok().filter(|d| d.rate() >= MIN_AUDIO_RATE).map(|d| (i, t, d))
        });
        // container start time in AV_TIME_BASE units; positions shown to the user count from there
        let start = unsafe { (*ic.as_ptr()).start_time };
        let start_ms = if start == ff::ffi::AV_NOPTS_VALUE { 0 } else { (start / 1000).clamp(-crate::proto::MAX_PTS_MS, crate::proto::MAX_PTS_MS) };
        let (aidx, atb, adec) = match audio {
            Some((i, t, d)) => (Some(i), t, Some(d)),
            None if vdec.is_none() => return Err("the sound cannot be decoded".into()),
            None => (None, 0.0, None),
        };
        Ok(Session {
            ic, start_ms, vidx, aidx, vdec, adec, vtb, atb, look, max_w: 960, max_h: 540, audio_rate: 0, scaler: None, resampler: None,
            pending: VecDeque::new(), skip_until_ms: i64::MIN, pkts_since_output: 0, eof_sent: false, last_vpts: 0,
        })
    }

    pub fn has_audio(&self) -> bool {
        self.adec.is_some()
    }

    /// Frame size limit and the sound rate (0: no sound at all, audio packets are then not even decoded).
    pub fn configure(&mut self, max_w: u32, max_h: u32, audio_rate: u32) {
        self.max_w = max_w;
        self.max_h = max_h;
        self.audio_rate = audio_rate;
        self.scaler = None;
        self.resampler = None;
    }

    /// Jump to the keyframe at or before `ms`; with `exact`, everything older than `ms` is decoded and thrown away.
    pub fn seek(&mut self, ms: i64, exact: bool) -> Result<(), String> {
        let ts = (ms.max(0) + self.start_ms) * 1000; // AV_TIME_BASE
        self.ic.seek(ts, ..ts).map_err(|e| format!("seek: {e}"))?;
        if let Some(d) = &mut self.vdec {
            d.flush();
        }
        if let Some(d) = &mut self.adec {
            d.flush();
        }
        self.pending.clear();
        self.resampler = None;
        self.skip_until_ms = if exact { ms } else { i64::MIN };
        self.eof_sent = false;
        self.pkts_since_output = 0;
        Ok(())
    }

    fn push_video(&mut self, f: &frame::Video) -> Result<(), String> {
        let pts = match f.timestamp() {
            Some(t) => ((t as f64 * self.vtb * 1000.0) as i64).saturating_sub(self.start_ms),
            None => self.last_vpts + 33,
        };
        let pts = pts.clamp(-1_000_000, crate::proto::MAX_PTS_MS);
        self.last_vpts = pts;
        if pts < self.skip_until_ms {
            return Ok(());
        }
        let (sw, sh, fmt) = (f.width(), f.height(), f.format());
        if sw == 0 || sh == 0 || sw as i32 > MAX_DIM || sh as i32 > MAX_DIM {
            return Err("frame size".into());
        }
        let (fw, fh) = display_size(sw, sh, self.look, self.max_w, self.max_h);
        let (tw, th) = if self.look.rotation % 180 == 90 { (fh, fw) } else { (fw, fh) };
        let matrix = matrix_for(f.color_space(), sw, sh);
        let full = f.color_range() == color::Range::JPEG || matches!(fmt, Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P | Pixel::YUVJ440P);
        let key = (fmt, sw, sh, tw, th, matrix, full);
        if self.scaler.as_ref().is_none_or(|(_, k)| *k != key) {
            let mut c = scaling::Context::get(fmt, sw, sh, Pixel::RGBA, tw, th, scaling::Flags::BILINEAR).map_err(|e| format!("scale: {e}"))?;
            set_matrix(&mut c, matrix, full);
            self.scaler = Some((c, key));
        }
        let mut out = frame::Video::new(Pixel::RGBA, tw, th);
        self.scaler.as_mut().ok_or("scaler")?.0.run(f, &mut out).map_err(|e| format!("scale: {e}"))?;
        let (stride, data) = (out.stride(0), out.data(0));
        let mut rgba = Vec::with_capacity(tw as usize * th as usize * 4);
        for y in 0..th as usize {
            rgba.extend_from_slice(data.get(y * stride..y * stride + tw as usize * 4).ok_or("scaled frame is short")?);
        }
        let rgba = rotate_rgba(&rgba, tw as usize, th as usize, self.look.rotation);
        self.pending.push_back(Item::Video { w: fw, h: fh, pts_ms: pts, rgba });
        Ok(())
    }

    fn push_audio(&mut self, f: &mut frame::Audio) -> Result<(), String> {
        if self.audio_rate == 0 {
            return Ok(());
        }
        let Some(t) = f.timestamp() else { return Ok(()) };
        let pts = ((t as f64 * self.atb * 1000.0) as i64).saturating_sub(self.start_ms).clamp(-1_000_000, crate::proto::MAX_PTS_MS);
        if pts < self.skip_until_ms {
            return Ok(());
        }
        if f.channel_layout().is_empty() {
            f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
        }
        let rebuild = self.resampler.as_ref().is_none_or(|r| r.input().format != f.format() || r.input().rate != f.rate() || r.input().channel_layout != f.channel_layout());
        if rebuild {
            self.resampler = Some(
                resampling::Context::get(f.format(), f.channel_layout(), f.rate(), Sample::F32(SType::Packed), ChannelLayout::STEREO, self.audio_rate)
                    .map_err(|e| format!("resample: {e}"))?,
            );
        }
        let r = self.resampler.as_mut().ok_or("resampler")?;
        // room for all of it: an empty frame would get the input's length, and at a higher output rate the rest would pile up inside the resampler and never be heard
        let held = r.delay().map_or(0, |d| d.output.max(0) as u64);
        let room = resampled(f.samples(), f.rate(), self.audio_rate, held).ok_or("the sound has an absurd rate")?;
        let mut out = frame::Audio::new(Sample::F32(SType::Packed), room, ChannelLayout::STEREO);
        r.run(f, &mut out).map_err(|e| format!("resample: {e}"))?;
        let frames = out.samples();
        let bytes = out.data(0).get(..frames * 8).ok_or("resampled audio is short")?;
        let samples: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        for (i, chunk) in samples.chunks(AUDIO_CHUNK_FRAMES * 2).enumerate() {
            let at = pts + (i * AUDIO_CHUNK_FRAMES) as i64 * 1000 / i64::from(self.audio_rate);
            self.pending.push_back(Item::Audio { pts_ms: at, samples: chunk.to_vec() });
        }
        Ok(())
    }

    fn drain_video(&mut self) -> Result<(), String> {
        let mut f = frame::Video::empty();
        while self.vdec.as_mut().is_some_and(|d| d.receive_frame(&mut f).is_ok()) {
            let g = std::mem::replace(&mut f, frame::Video::empty());
            self.push_video(&g)?;
        }
        Ok(())
    }

    fn drain_audio(&mut self) -> Result<(), String> {
        let mut f = frame::Audio::empty();
        while self.adec.as_mut().is_some_and(|d| d.receive_frame(&mut f).is_ok()) {
            let mut g = std::mem::replace(&mut f, frame::Audio::empty());
            self.push_audio(&mut g)?;
        }
        Ok(())
    }

    /// The next decoded item in file order; `None` at the end of the media.
    pub fn next(&mut self) -> Result<Option<Item>, String> {
        loop {
            if let Some(i) = self.pending.pop_front() {
                self.pkts_since_output = 0;
                return Ok(Some(i));
            }
            if self.eof_sent {
                return Ok(None);
            }
            let mut pkt = Packet::empty();
            match pkt.read(&mut self.ic) {
                Ok(()) => {
                    self.pkts_since_output += 1;
                    let cap = if self.skip_until_ms > 0 { MAX_PACKETS * SEEK_PACKET_FACTOR } else { MAX_PACKETS };
                    if self.pkts_since_output > cap {
                        return Err("too many packets without a picture or sound".into());
                    }
                    let si = pkt.stream();
                    if Some(si) == self.vidx {
                        if self.vdec.as_mut().is_some_and(|d| d.send_packet(&pkt).is_ok()) {
                            self.drain_video()?;
                        }
                    } else if Some(si) == self.aidx && self.audio_rate != 0 && self.adec.as_mut().is_some_and(|d| d.send_packet(&pkt).is_ok()) {
                        self.drain_audio()?;
                    }
                }
                Err(ff::Error::Eof) => {
                    if let Some(d) = &mut self.vdec {
                        let _ = d.send_eof();
                        self.drain_video()?;
                    }
                    if self.audio_rate != 0 && let Some(d) = &mut self.adec {
                        let _ = d.send_eof();
                        self.drain_audio()?;
                    }
                    self.eof_sent = true;
                }
                Err(e) => return Err(format!("read: {e}")),
            }
        }
    }
}

/// Tell the scaler which YUV matrix and range the source uses (it assumes BT.601 and limited range otherwise).
fn set_matrix(c: &mut scaling::Context, m: Matrix, full: bool) {
    use ff::ffi::{SWS_CS_BT2020, SWS_CS_DEFAULT, SWS_CS_ITU601, SWS_CS_ITU709, sws_getCoefficients, sws_setColorspaceDetails};
    let cs = match m {
        Matrix::Bt601 => SWS_CS_ITU601,
        Matrix::Bt709 => SWS_CS_ITU709,
        Matrix::Bt2020 => SWS_CS_BT2020,
    };
    // the result is ignored on purpose: for an RGB source there is no matrix to set and the call just says no
    unsafe {
        sws_setColorspaceDetails(c.as_mut_ptr(), sws_getCoefficients(cs), i32::from(full), sws_getCoefficients(SWS_CS_DEFAULT), 1, 0, 1 << 16, 1 << 16);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: i32 = 65536;

    fn m(a: i32, b: i32, c: i32, d: i32) -> [i32; 9] {
        [a * FIX, b * FIX, 0, c * FIX, d * FIX, 0, 0, 0, 1 << 30]
    }

    #[test]
    fn rotation_comes_from_the_display_matrix() {
        assert_eq!(rotation_from_matrix(&m(1, 0, 0, 1)), 0);
        assert_eq!(rotation_from_matrix(&m(0, 1, -1, 0)), 90); // what a phone held upright writes
        assert_eq!(rotation_from_matrix(&m(-1, 0, 0, -1)), 180);
        assert_eq!(rotation_from_matrix(&m(0, -1, 1, 0)), 270);
        assert_eq!(rotation_from_matrix(&[0; 9]), 0); // singular
    }

    #[test]
    fn display_size_handles_rotation_and_pixel_shape() {
        let l = |rotation, sar| Look { rotation, sar };
        assert_eq!(display_size(1920, 1080, l(0, (1, 1)), 960, 540), (960, 540));
        assert_eq!(display_size(640, 360, l(0, (1, 1)), 960, 540), (640, 360)); // never enlarged
        assert_eq!(display_size(1920, 1080, l(90, (1, 1)), 960, 540), (302, 540)); // portrait
        assert_eq!(display_size(720, 480, l(0, (32, 27)), 960, 540), (852, 480)); // anamorphic DVD
        assert_eq!(display_size(720, 480, l(0, (0, 0)), 960, 540), (720, 480)); // unknown SAR
        assert_eq!(display_size(720, 480, l(0, (-1, 5)), 960, 540), (720, 480));
        let (w, h) = display_size(100, 100, l(0, (i32::MAX, 1)), 960, 540);
        assert!(w <= 960 && h <= 540 && w >= 2 && h >= 2 && w % 2 == 0 && h % 2 == 0);
        let (w, h) = display_size(1, 1, l(270, (1, 1)), 960, 540);
        assert_eq!((w, h), (2, 2));
    }

    #[test]
    fn rotating_moves_pixels_clockwise() {
        // 3 wide, 2 tall: top row a b c, bottom row d e f
        let px = |c: u8| [c, 0, 0, 255];
        let src: Vec<u8> = "abcdef".bytes().flat_map(px).collect();
        let order = |v: &[u8]| v.chunks(4).map(|p| p[0] as char).collect::<String>();
        assert_eq!(order(&rotate_rgba(&src, 3, 2, 0)), "abcdef");
        assert_eq!(order(&rotate_rgba(&src, 3, 2, 90)), "daebfc"); // 2 wide, 3 tall
        assert_eq!(order(&rotate_rgba(&src, 3, 2, 180)), "fedcba");
        assert_eq!(order(&rotate_rgba(&src, 3, 2, 270)), "cfbead");
        assert_eq!(rotate_rgba(&src[..8], 3, 2, 90), src[..8]); // wrong length: unchanged, no panic
    }

    #[test]
    fn sound_that_would_grow_without_measure_is_refused() {
        assert_eq!(resampled(1024, 48_000, 48_000, 0), Some(1088));
        assert_eq!(resampled(65_535, 4000, 192_000, 100), Some(65_535 * 48 + 164)); // the largest FLAC block
        for (samples, rate) in [(1024, 0), (1024, 1), (1024, 3999), (usize::MAX >> 20, 8000), (1 << 20, 8000)] {
            assert_eq!(resampled(samples, rate, 192_000, 0), None, "{samples} at {rate}");
        }
    }

    #[test]
    fn color_matrix_follows_the_file_else_the_size() {
        assert_eq!(matrix_for(color::Space::BT709, 320, 240), Matrix::Bt709);
        assert_eq!(matrix_for(color::Space::SMPTE170M, 1920, 1080), Matrix::Bt601);
        assert_eq!(matrix_for(color::Space::BT2020NCL, 640, 480), Matrix::Bt2020);
        assert_eq!(matrix_for(color::Space::Unspecified, 1920, 1080), Matrix::Bt709);
        assert_eq!(matrix_for(color::Space::Unspecified, 720, 480), Matrix::Bt601);
    }
}
