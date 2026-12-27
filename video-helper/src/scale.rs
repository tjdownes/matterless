// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Decoded frames as RGBA for an ordinary (sRGB) screen, at the size that is shown.

use crate::MAX_DIM;
use ff::format::Pixel;
use ff::software::scaling;
use ff::util::color::{self, TransferCharacteristic as Transfer};
use ff::{ffi, frame};
use ffmpeg_next as ff;

type Key = (Pixel, u32, u32, Pixel, u32, u32, Matrix, bool);

/// Keeps the scaler of the last frame for the next one.
#[derive(Default)]
pub struct Scaler {
    plain: Option<(scaling::Context, Key)>,
    hdr: Option<ToneMap>,
}

impl Scaler {
    /// `f` as tightly packed RGBA of `w` x `h`.
    pub fn rgba(&mut self, f: &frame::Video, w: u32, h: u32) -> Result<Vec<u8>, String> {
        let (sw, sh, fmt) = (f.width(), f.height(), f.format());
        if sw == 0 || sh == 0 || sw as i32 > MAX_DIM || sh as i32 > MAX_DIM {
            return Err("frame size".into());
        }
        // HDR is made small first, in 16 bits: tone mapping costs far more for a pixel than this does
        let hdr = is_hdr(f);
        let to = if hdr { Pixel::RGBA64LE } else { Pixel::RGBA };
        let full = f.color_range() == color::Range::JPEG || matches!(fmt, Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P | Pixel::YUVJ440P);
        let matrix = if hdr { Matrix::Bt2020 } else { matrix_for(f.color_space(), sw, sh) };
        let key = (fmt, sw, sh, to, w, h, matrix, full);
        if self.plain.as_ref().is_none_or(|(_, k)| *k != key) {
            let mut c = scaling::Context::get(fmt, sw, sh, to, w, h, scaling::Flags::BILINEAR).map_err(|e| format!("scale: {e}"))?;
            set_matrix(&mut c, matrix, full);
            self.plain = Some((c, key));
        }
        let mut out = frame::Video::new(to, w, h);
        self.plain.as_mut().ok_or("scaler")?.0.run(f, &mut out).map_err(|e| format!("scale: {e}"))?;
        if hdr {
            if self.hdr.is_none() {
                self.hdr = Some(ToneMap::new().ok_or("out of memory")?);
            }
            out = self.hdr.as_mut().ok_or("scaler")?.run(f, out)?;
        }
        let (stride, data) = (out.stride(0), out.data(0));
        let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
        for y in 0..h as usize {
            rgba.extend_from_slice(data.get(y * stride..y * stride + w as usize * 4).ok_or("scaled frame is short")?);
        }
        Ok(rgba)
    }
}

/// HDR10 and HDR10+ (PQ), and HLG.
fn is_hdr(f: &frame::Video) -> bool {
    matches!(f.color_transfer_characteristic(), Transfer::SMPTE2084 | Transfer::ARIB_STD_B67)
}

/// swscale's own conversion between colour volumes ("perceptual": tone mapping, then the smaller gamut), from what the frame says about
/// itself, mastering display included. Only its newer interface does that, and only for a context that was never set up by hand.
struct ToneMap(*mut ffi::SwsContext);

impl ToneMap {
    fn new() -> Option<ToneMap> {
        // SAFETY: a new context of its own, checked before its plain fields are written
        unsafe {
            let c = ffi::sws_alloc_context();
            if c.is_null() {
                return None;
            }
            (*c).threads = 1;
            (*c).intent = ffi::SwsIntent::SWS_INTENT_PERCEPTUAL as _;
            Some(ToneMap(c))
        }
    }

    /// `rgb` is `f` as BT.2020 RGB with the brightness still coded as in the file.
    fn run(&mut self, f: &frame::Video, mut rgb: frame::Video) -> Result<frame::Video, String> {
        let mut out = frame::Video::new(Pixel::RGBA, rgb.width(), rgb.height());
        // SAFETY: valid frames; copying what a frame says about itself leaves its size and its pixels alone
        if unsafe { ffi::av_frame_copy_props(rgb.as_mut_ptr(), f.as_ptr()) } < 0 {
            return Err("out of memory".into());
        }
        // swscale refuses an interlaced frame for one that is not, and in this small picture there are no lines of the file left
        // SAFETY: a plain field of a valid frame
        unsafe { (*rgb.as_mut_ptr()).flags &= !ffi::AV_FRAME_FLAG_INTERLACED };
        // HDR10+ describes every scene anew, and a new description costs a quarter of a second
        rgb.remove_side_data(ff::frame::side_data::Type::DYNAMIC_HDR_PLUS);
        rgb.set_color_primaries(color::Primaries::BT2020);
        out.set_color_primaries(color::Primaries::BT709);
        out.set_color_transfer_characteristic(Transfer::IEC61966_2_1);
        for f in [&mut rgb, &mut out] {
            f.set_color_space(color::Space::RGB);
            f.set_color_range(color::Range::JPEG);
        }
        // SAFETY: two valid frames, and a context nothing else uses
        let r = unsafe { ffi::sws_scale_frame(self.0, out.as_mut_ptr(), rgb.as_ptr()) };
        if r < 0 { Err(format!("scale: {}", ff::Error::from(r))) } else { Ok(out) }
    }
}

impl Drop for ToneMap {
    fn drop(&mut self) {
        // SAFETY: made by `sws_alloc_context`, freed once
        unsafe { ffi::sws_free_context(&mut self.0) }
    }
}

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

    /// A 16 x 16 frame of one 10-bit limited-range colour.
    fn plain(y: u16, cb: u16, cr: u16, transfer: Transfer) -> frame::Video {
        let mut f = frame::Video::new(Pixel::YUV420P10LE, 16, 16);
        for (plane, v) in [y, cb, cr].into_iter().enumerate() {
            f.data_mut(plane).as_chunks_mut::<2>().0.fill(v.to_le_bytes());
        }
        f.set_color_transfer_characteristic(transfer);
        f.set_color_range(color::Range::MPEG);
        f
    }

    fn shown(y: u16, cb: u16, cr: u16, transfer: Transfer) -> [u8; 4] {
        let rgba = Scaler::default().rgba(&plain(y, cb, cr, transfer), 8, 8).unwrap();
        assert_eq!(rgba.len(), 8 * 8 * 4);
        rgba[4 * 36..][..4].try_into().unwrap()
    }

    /// The 10-bit code of a brightness in cd/m2: SMPTE ST 2084, limited range.
    fn pq(nits: f64) -> u16 {
        let y = (nits / 10_000.0).powf(2610.0 / 16384.0);
        (((3424.0 / 4096.0 + 2413.0 / 128.0 * y) / (1.0 + 2392.0 / 128.0 * y)).powf(2523.0 / 32.0) * 876.0 + 64.0).round() as u16
    }

    /// What a file claims about the screen it was made on, as (numerator, denominator).
    fn mastered(mut f: frame::Video, peak: (i32, i32)) -> frame::Video {
        // `AVMasteringDisplayMetadata` (no binding): 16 numbers for the colours, the least and the most light, and whether each of the two is set
        let m: [i32; 22] = std::array::from_fn(|i| match i {
            16 => 1,
            17 => 1000,
            18 => peak.0,
            19 => peak.1,
            _ => i32::from(i == 21),
        });
        let mut data = f.new_side_data(ff::frame::side_data::Type::MasteringDisplayMetadata, size_of_val(&m)).unwrap();
        // SAFETY: the new side data has exactly this size
        unsafe { (*data.as_mut_ptr()).data.cast::<[i32; 22]>().write_unaligned(m) };
        f
    }

    #[test]
    fn hdr_brightness_is_brought_down_to_the_screen() {
        assert_eq!((pq(0.0), pq(100.0), pq(10_000.0)), (64, 509, 940)); // ITU-R BT.2100 and BT.2408
        let grey = |code, transfer| {
            let [r, g, b, a] = shown(code, 512, 512, transfer);
            assert!(r.abs_diff(g) <= 1 && b.abs_diff(g) <= 1 && a == 255, "{code}: {r} {g} {b} {a}");
            g
        };
        let levels = [0.0, 1.0, 10.0, 100.0, 203.0, 1000.0, 4000.0, 10_000.0].map(|n| grey(pq(n), Transfer::SMPTE2084));
        assert!(levels[0] == 0 && levels[7] >= 254 && levels.is_sorted_by(|a, b| a < b), "{levels:?}");
        assert!((110..160).contains(&levels[3]) && levels[2] < 60, "{levels:?}"); // as SDR it was washed out: 10 cd/m2 at 75 of 255
        let hlg = [0, 219, 438, 657, 876].map(|v| grey(v + 64, Transfer::ARIB_STD_B67));
        assert!(hlg[0] == 0 && hlg[4] >= 253 && hlg.is_sorted_by(|a, b| a < b), "{hlg:?}");
    }

    /// 1000 cd/m2 is white in a film made on such a screen. Without that, up to 10,000 has to fit.
    #[test]
    fn the_mastering_display_counts_and_a_lying_one_does_no_harm() {
        let at = |nits, peak| Scaler::default().rgba(&mastered(plain(pq(nits), 512, 512, Transfer::SMPTE2084), peak), 8, 8).unwrap()[0];
        assert!(at(1000.0, (1000, 1)) >= 250 && at(1000.0, (10_000, 1)) < 220 && at(100.0, (1000, 1)) > at(100.0, (10_000, 1)));
        for peak in [(0, 1), (1, 0), (0, 0), (-5, 1), (i32::MAX, 1), (1, i32::MAX), (i32::MIN, -1)] {
            at(1000.0, peak);
        }
    }

    #[test]
    fn interlaced_hdr_looks_like_any_other() {
        for transfer in [Transfer::SMPTE2084, Transfer::ARIB_STD_B67] {
            let mut f = plain(500, 512, 512, transfer);
            // SAFETY: a plain field of a valid frame
            unsafe { (*f.as_mut_ptr()).flags |= ffi::AV_FRAME_FLAG_INTERLACED };
            assert_eq!(Scaler::default().rgba(&f, 8, 8).unwrap()[..4], shown(500, 512, 512, transfer));
        }
    }

    #[test]
    fn hdr_colours_come_out_as_themselves() {
        // BT.2020 red, green and blue at half the signal, in Y'CbCr (BT.2020 non-constant luminance, 10 bit)
        let code = |r: f64, g: f64, b: f64| {
            let y = 0.2627 * r + 0.678 * g + 0.0593 * b;
            ((y * 876.0 + 64.0) as u16, ((b - y) / 1.8814 * 896.0 + 512.0) as u16, ((r - y) / 1.4746 * 896.0 + 512.0) as u16)
        };
        for (i, (y, cb, cr)) in [code(0.5, 0.0, 0.0), code(0.0, 0.5, 0.0), code(0.0, 0.0, 0.5)].into_iter().enumerate() {
            let c = shown(y, cb, cr, Transfer::SMPTE2084);
            assert!((0..3).all(|k| k == i || c[k] + 40 < c[i]), "{i}: {c:?}");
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
