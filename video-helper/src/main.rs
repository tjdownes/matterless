// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! video-helper: decodes one poster frame from untrusted media. The app runs this under a deny-default sandbox, one process per file.
//! Input: stdin (see `video_proto.rs`). Output: stdout. It never opens a path, a URL or a socket: FFmpeg reads only from memory.

#[allow(dead_code)] // the app uses the reading half
#[path = "../../src/video_proto.rs"]
mod proto;

use ffmpeg_next as ff;
use ff::ffi;
use ff::format::context::{Input, StreamIo};
use ff::format::Pixel;
use ff::software::scaling;
use ff::{Dictionary, Packet, frame, media::Type};
use proto::*;
use std::io::{self, Cursor, Read};

// Whitelists match both codec ids and decoder implementation names (libdav1d); the container list must name every alias.
const FORMATS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm";
const CODECS: &str = "h264,hevc,vp8,vp9,av1,libdav1d,aac,opus,vorbis,mp3,mp3float";
const MAX_DIM: i32 = 8192;
const MAX_PIXELS: i64 = 8192 * 4608;
const MAX_STREAMS: u32 = 16;
const MAX_FPS: f64 = 240.0;
const MAX_PACKETS: u32 = 4000;
const MAX_ALLOC: usize = 1 << 30;

struct Meta {
    duration_ms: i64,
    width: i32,
    height: i32,
}

/// Open from memory with every demuxer feature that could reach outside the data switched off.
fn open(data: Vec<u8>) -> Result<Input, String> {
    let mut io = StreamIo::from_read_seek(Cursor::new(data)).map_err(|e| format!("io: {e}"))?;
    // shortcut: this is the only unsafe in the project; it exists because ffmpeg-next cannot pass per-stream probe options
    unsafe {
        let mut ps = ffi::avformat_alloc_context();
        if ps.is_null() {
            return Err("out of memory".into());
        }
        (*ps).pb = io.as_mut_ptr();
        (*ps).flags |= ffi::AVFMT_FLAG_CUSTOM_IO;
        let mut o = Dictionary::new();
        o.set("format_whitelist", FORMATS);
        o.set("codec_whitelist", CODECS);
        o.set("protocol_whitelist", "crypto"); // nested opens (mp4 data references, playlists) all fail
        o.set("probesize", "5000000");
        o.set("analyzeduration", "2000000");
        o.set("max_streams", &MAX_STREAMS.to_string());
        o.set("max_probe_packets", "200");
        let mut opts = o.disown();
        let res = ffi::avformat_open_input(&mut ps, std::ptr::null(), std::ptr::null(), &mut opts);
        drop(Dictionary::own(opts));
        if res < 0 {
            return Err(format!("not a supported video: {}", ff::Error::from(res)));
        }
        let n = (*ps).nb_streams as usize;
        let mut per: Vec<*mut ffi::AVDictionary> = (0..n)
            .map(|_| {
                let mut d = Dictionary::new();
                d.set("max_pixels", &MAX_PIXELS.to_string());
                d.set("codec_whitelist", CODECS);
                d.disown()
            })
            .collect();
        let r = ffi::avformat_find_stream_info(ps, per.as_mut_ptr());
        for p in per {
            drop(Dictionary::own(p));
        }
        if r < 0 {
            ffi::avformat_close_input(&mut ps);
            return Err(format!("cannot read the video: {}", ff::Error::from(r)));
        }
        Ok(Input::wrap_with_custom_io(ps, io))
    }
}

fn validate(ic: &Input) -> Result<Meta, String> {
    if ic.nb_streams() >= MAX_STREAMS {
        return Err("too many streams".into());
    }
    let dur = ic.duration();
    if dur as f64 / 1e6 > 24.0 * 3600.0 {
        return Err("duration is absurd".into());
    }
    let mut video = None;
    for s in ic.streams() {
        let p = s.parameters();
        if matches!(p.medium(), Type::Video | Type::Audio) && !CODECS.split(',').any(|c| c == p.id().name()) {
            return Err(format!("codec {} is not allowed", p.id().name()));
        }
        if p.medium() == Type::Video {
            let (w, h) = dims(&p);
            if w <= 0 || h <= 0 || w > MAX_DIM || h > MAX_DIM || i64::from(w) * i64::from(h) > MAX_PIXELS {
                return Err(format!("absurd size {w}x{h}"));
            }
        }
    }
    if let Some(s) = ic.streams().best(Type::Video) {
        let fr = s.avg_frame_rate();
        let fps = if fr.denominator() != 0 { f64::from(fr.numerator()) / f64::from(fr.denominator()) } else { 0.0 };
        if fps.is_nan() || fps > MAX_FPS {
            return Err(format!("absurd frame rate {fps}"));
        }
        let p = s.parameters();
        video = Some(dims(&p));
    }
    let (width, height) = video.ok_or("no video stream")?;
    Ok(Meta { duration_ms: if dur > 0 { dur / 1000 } else { 0 }, width, height })
}

fn dims(p: &ff::codec::Parameters) -> (i32, i32) {
    // a plain struct read; the parameters were produced by libavformat
    unsafe { ((*p.as_ptr()).width, (*p.as_ptr()).height) }
}

fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w.max(2) & !1, h.max(2) & !1);
    }
    let s = f64::from(max) / f64::from(w.max(h));
    (((f64::from(w) * s) as u32 & !1).max(2), ((f64::from(h) * s) as u32 & !1).max(2))
}

/// One frame near `at_ms`, scaled to fit `max` pixels per side, as tightly packed RGBA.
fn poster(mut ic: Input, at_ms: i64, max: u32) -> Result<(u32, u32, i64, Vec<u8>), String> {
    let st = ic.streams().best(Type::Video).ok_or("no video stream")?;
    let (idx, tb) = (st.index(), st.time_base());
    let tb = f64::from(tb.numerator()) / f64::from(tb.denominator().max(1));
    let mut opts = Dictionary::new();
    opts.set("max_pixels", &MAX_PIXELS.to_string());
    opts.set("codec_whitelist", CODECS);
    let codec = ff::codec::decoder::find(st.parameters().id()).ok_or("no decoder")?;
    let ctx = ff::codec::Context::from_parameters(st.parameters()).map_err(|e| e.to_string())?;
    let mut dec = ctx.decoder().open_as_with(codec, opts).map_err(|e| format!("decoder: {e}"))?.video().map_err(|e| e.to_string())?;
    if at_ms > 0 {
        let ts = at_ms * 1000;
        ic.seek(ts, ..ts).map_err(|e| format!("seek: {e}"))?;
    }
    let mut packets = 0u32;
    let mut f = frame::Video::empty();
    loop {
        let mut pkt = Packet::empty();
        match pkt.read(&mut ic) {
            Ok(()) => {
                packets += 1;
                if packets > MAX_PACKETS {
                    return Err("too many packets without a picture".into());
                }
                if pkt.stream() == idx && dec.send_packet(&pkt).is_ok() {
                    while dec.receive_frame(&mut f).is_ok() {
                        let pts = (f.timestamp().unwrap_or(0) as f64 * tb * 1000.0) as i64;
                        if pts < at_ms {
                            continue; // still catching up from the keyframe
                        }
                        return convert(&f, pts, max);
                    }
                }
            }
            Err(ff::Error::Eof) => {
                let _ = dec.send_eof();
                return if dec.receive_frame(&mut f).is_ok() { convert(&f, 0, max) } else { Err("no picture in the video".into()) };
            }
            Err(e) => return Err(format!("read: {e}")),
        }
    }
}

fn convert(f: &frame::Video, pts: i64, max: u32) -> Result<(u32, u32, i64, Vec<u8>), String> {
    let (sw, sh) = (f.width(), f.height());
    if sw == 0 || sh == 0 || sw as i32 > MAX_DIM || sh as i32 > MAX_DIM {
        return Err("frame size".into());
    }
    let (dw, dh) = fit(sw, sh, max);
    let mut sws = scaling::Context::get(f.format(), sw, sh, Pixel::RGBA, dw, dh, scaling::Flags::BILINEAR).map_err(|e| format!("scale: {e}"))?;
    let mut out = frame::Video::new(Pixel::RGBA, dw, dh);
    sws.run(f, &mut out).map_err(|e| format!("scale: {e}"))?;
    let (stride, data) = (out.stride(0), out.data(0));
    let mut rgba = Vec::with_capacity(dw as usize * dh as usize * 4);
    for y in 0..dh as usize {
        rgba.extend_from_slice(&data[y * stride..y * stride + dw as usize * 4]);
    }
    Ok((dw, dh, pts, rgba))
}

fn run() -> Result<(), String> {
    let max: u32 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(960).clamp(2, MAX_SIDE);
    let mut stdin = io::stdin().lock();
    let mut len = [0u8; 8];
    stdin.read_exact(&mut len).map_err(|e| e.to_string())?;
    let len = u64::from_le_bytes(len);
    if len == 0 || len > MAX_MEDIA {
        return Err("media size is out of range".into());
    }
    let mut data = Vec::with_capacity(len as usize);
    stdin.take(len).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 != len {
        return Err("media was cut short".into());
    }
    ff::init().map_err(|e| e.to_string())?;
    ff::util::log::set_level(ff::util::log::Level::Quiet);
    unsafe { ffi::av_max_alloc(MAX_ALLOC) };
    let ic = open(data)?;
    let meta = validate(&ic)?;
    // frame 0 is often black: take the picture a tenth of the way in, at most one second
    let at = (meta.duration_ms / 10).min(1000);
    let (w, h, pts, rgba) = poster(ic, at, max)?;
    let mut out = io::stdout().lock();
    let text = format!("duration_ms={}\nwidth={}\nheight={}\n", meta.duration_ms, meta.width, meta.height);
    write_msg(&mut out, R_META, &[text.as_bytes()]).map_err(|e| e.to_string())?;
    write_msg(&mut out, R_FRAME, &[&w.to_le_bytes(), &h.to_le_bytes(), &pts.to_le_bytes(), &rgba]).map_err(|e| e.to_string())?;
    write_msg(&mut out, R_DONE, &[]).map_err(|e| e.to_string())
}

fn main() {
    // if the app dies mid-decode nobody kills us: stop ourselves after a while
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(30));
        std::process::exit(2);
    });
    if let Err(e) = run() {
        let _ = write_msg(&mut io::stdout().lock(), R_ERROR, &[e.as_bytes()]);
    }
}
