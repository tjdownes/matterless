// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! video-helper: decodes untrusted media. The app runs this under a deny-default sandbox, one process per file.
//! `video-helper poster <side>`: one poster frame, then exit. `video-helper play`: wait for commands (play, seek, pause, stop) and stream
//! frames and sound. Input: stdin (see `video_proto.rs`). Output: stdout. It never opens a path, a URL or a socket: FFmpeg reads only from
//! memory, or from one file that the app opened, and before the first byte the process gives up the rest and tries it out (`limits`). When the app goes away stdin ends and the helper exits.

#[allow(dead_code)] // the app uses the reading half
#[path = "../../src/video_proto.rs"]
mod proto;
#[path = "../../latex-helper/src/inherited.rs"]
mod inherited;
#[cfg(target_os = "macos")]
#[path = "../../latex-helper/src/sandbox.rs"]
mod sandbox;

use ffmpeg_next as ff;
use ff::ffi;
use ff::format::context::{Input, StreamIo};
use ff::{Dictionary, Packet, frame, media::Type};
use proto::*;
use session::{Look, Session};
use std::fs::File;
use std::io::{self, Cursor, Read, Seek};
use std::os::fd::FromRawFd;
use std::sync::mpsc::{self, TryRecvError};

mod limits;
mod scale;
mod session;

// Whitelists match both codec ids and decoder implementation names (libdav1d); the container list must name every alias.
pub(crate) struct Allowed {
    formats: &'static str,
    codecs: &'static str,
}
/// Posters are made without a click, as soon as a video is on screen: only what a video needs.
const FOR_POSTER: Allowed = Allowed { formats: "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm", codecs: "h264,hevc,vp8,vp9,av1,libdav1d,aac,opus,vorbis,mp3,mp3float" };
/// The player opens on a click, on sound files too.
pub(crate) const FOR_PLAY: Allowed = Allowed {
    formats: "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,mp3,aac,ogg,wav,flac",
    codecs: "h264,hevc,vp8,vp9,av1,libdav1d,aac,opus,vorbis,mp3,mp3float,flac,alac,pcm_u8,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le",
};
const MAX_DIM: i32 = 8192;
const MAX_PIXELS: i64 = 8192 * 4608;
const MAX_STREAMS: u32 = 16;
const MAX_FPS: f64 = 240.0;
pub(crate) const MAX_PACKETS: u32 = 4000;
const MAX_ALLOC: usize = 1 << 30;

struct Meta {
    duration_ms: i64,
    width: i32,
    height: i32,
    look: Look,
}

/// The stream with the moving picture. The cover of a sound file is a video stream too, to FFmpeg: it is never decoded.
pub(crate) fn picture_stream(ic: &Input) -> Option<ff::Stream<'_>> {
    ic.streams().best(Type::Video).filter(|s| !is_cover(s))
}

fn is_cover(s: &ff::Stream) -> bool {
    s.disposition().contains(ff::format::stream::Disposition::ATTACHED_PIC)
}

/// Open with every demuxer feature that could reach outside the data switched off.
fn open(media: impl Read + Seek + Send + 'static, allowed: &Allowed) -> Result<Input, String> {
    let mut io = StreamIo::from_read_seek(media).map_err(|e| format!("io: {e}"))?;
    // shortcut: unsafe is confined to this helper (a few plain struct reads and two swscale calls); this block exists because ffmpeg-next cannot pass per-stream probe options
    unsafe {
        let mut ps = ffi::avformat_alloc_context();
        if ps.is_null() {
            return Err("out of memory".into());
        }
        (*ps).pb = io.as_mut_ptr();
        (*ps).flags |= ffi::AVFMT_FLAG_CUSTOM_IO;
        let mut o = Dictionary::new();
        o.set("format_whitelist", allowed.formats);
        o.set("codec_whitelist", allowed.codecs);
        o.set("protocol_whitelist", "crypto"); // nested opens (mp4 data references, playlists) all fail
        o.set("probesize", "5000000");
        o.set("analyzeduration", "2000000");
        o.set("max_streams", &MAX_STREAMS.to_string());
        o.set("max_probe_packets", "200");
        let mut opts = o.disown();
        let res = ffi::avformat_open_input(&mut ps, std::ptr::null(), std::ptr::null(), &mut opts);
        drop(Dictionary::own(opts));
        if res < 0 {
            return Err(format!("not a supported file: {}", ff::Error::from(res)));
        }
        let n = (*ps).nb_streams as usize;
        let mut per: Vec<*mut ffi::AVDictionary> = (0..n)
            .map(|_| {
                let mut d = Dictionary::new();
                d.set("max_pixels", &MAX_PIXELS.to_string());
                d.set("codec_whitelist", allowed.codecs);
                d.disown()
            })
            .collect();
        let r = ffi::avformat_find_stream_info(ps, per.as_mut_ptr());
        for p in per {
            drop(Dictionary::own(p));
        }
        if r < 0 {
            ffi::avformat_close_input(&mut ps);
            return Err(format!("cannot read the file: {}", ff::Error::from(r)));
        }
        Ok(Input::wrap_with_custom_io(ps, io))
    }
}

fn validate(ic: &Input, allowed: &Allowed) -> Result<Meta, String> {
    if ic.nb_streams() >= MAX_STREAMS {
        return Err("too many streams".into());
    }
    let dur = ic.duration();
    if dur as f64 / 1e6 > 24.0 * 3600.0 {
        return Err("duration is absurd".into());
    }
    for s in ic.streams().filter(|s| !is_cover(s)) {
        let p = s.parameters();
        if matches!(p.medium(), Type::Video | Type::Audio) && !allowed.codecs.split(',').any(|c| c == p.id().name()) {
            return Err(format!("codec {} is not allowed", p.id().name()));
        }
        if p.medium() == Type::Video {
            let (w, h) = dims(&p);
            if w <= 0 || h <= 0 || w > MAX_DIM || h > MAX_DIM || i64::from(w) * i64::from(h) > MAX_PIXELS {
                return Err(format!("absurd size {w}x{h}"));
            }
        }
    }
    // no picture (0 x 0) is fine as long as there is sound
    let (mut width, mut height) = (0, 0);
    if let Some(s) = picture_stream(ic) {
        let fr = s.avg_frame_rate();
        let fps = if fr.denominator() != 0 { f64::from(fr.numerator()) / f64::from(fr.denominator()) } else { 0.0 };
        if fps.is_nan() || fps > MAX_FPS {
            return Err(format!("absurd frame rate {fps}"));
        }
        (width, height) = dims(&s.parameters());
    } else if ic.streams().best(Type::Audio).is_none() {
        return Err("no picture and no sound".into());
    }
    let mut look = Look { rotation: 0, sar: (1, 1) };
    if let Some(s) = picture_stream(ic) {
        let sar = unsafe { (*s.parameters().as_ptr()).sample_aspect_ratio }; // a plain struct read, like `dims`
        look.sar = (sar.num, sar.den);
        for sd in s.side_data() {
            if sd.kind() == ff::codec::packet::side_data::Type::DisplayMatrix && sd.data().len() >= 36 {
                let d = sd.data();
                let mut m = [0i32; 9];
                for (i, v) in m.iter_mut().enumerate() {
                    *v = i32::from_le_bytes([d[i * 4], d[i * 4 + 1], d[i * 4 + 2], d[i * 4 + 3]]);
                }
                look.rotation = session::rotation_from_matrix(&m);
            }
        }
    }
    Ok(Meta { duration_ms: if dur > 0 { dur / 1000 } else { 0 }, width, height, look })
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
    let st = picture_stream(&ic).ok_or("no video stream")?;
    let (idx, tb) = (st.index(), st.time_base());
    let tb = f64::from(tb.numerator()) / f64::from(tb.denominator().max(1));
    let mut opts = Dictionary::new();
    opts.set("max_pixels", &MAX_PIXELS.to_string());
    opts.set("codec_whitelist", FOR_POSTER.codecs);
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
    let (w, h) = fit(f.width(), f.height(), max);
    Ok((w, h, pts, scale::Scaler::default().rgba(f, w, h)?))
}

/// The media, from stdin or the open file, with FFmpeg set up with its limits.
fn open_media(allowed: &Allowed) -> Result<Input, String> {
    limits::set()?;
    ff::init().map_err(|e| e.to_string())?;
    ff::util::log::set_level(ff::util::log::Level::Quiet);
    unsafe { ffi::av_max_alloc(MAX_ALLOC) };
    let mut stdin = io::stdin().lock();
    let mut len = [0u8; 8];
    stdin.read_exact(&mut len).map_err(|e| e.to_string())?;
    let len = u64::from_le_bytes(len);
    if len == FROM_FILE {
        // SAFETY: the app put the file there; nothing here writes to stderr, and nothing else uses the number
        let file = unsafe { File::from_raw_fd(2) };
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        return if (1..=MAX_FILE).contains(&size) { open(file, allowed) } else { Err("media size is out of range".into()) };
    }
    if len == 0 || len > MAX_MEDIA {
        return Err("media size is out of range".into());
    }
    let mut data = Vec::with_capacity(len as usize);
    stdin.take(len).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 != len {
        return Err("media was cut short".into());
    }
    open(Cursor::new(data), allowed)
}

fn poster_main(max: u32) -> Result<(), String> {
    let ic = open_media(&FOR_POSTER)?;
    let meta = validate(&ic, &FOR_POSTER)?;
    // frame 0 is often black: take the picture a tenth of the way in, at most one second
    let at = (meta.duration_ms / 10).min(1000);
    let (w, h, pts, rgba) = poster(ic, at, max)?;
    let mut out = io::stdout().lock();
    let text = format!("duration_ms={}\nwidth={}\nheight={}\n", meta.duration_ms, meta.width, meta.height);
    write_msg(&mut out, R_META, &[text.as_bytes()]).map_err(|e| e.to_string())?;
    write_msg(&mut out, R_FRAME, &[&w.to_le_bytes(), &h.to_le_bytes(), &pts.to_le_bytes(), &rgba]).map_err(|e| e.to_string())?;
    write_msg(&mut out, R_DONE, &[]).map_err(|e| e.to_string())
}

/// `Ok(())` also when the app simply went away (stdin ended): there is nobody to tell.
fn play_main() -> Result<(), String> {
    let ic = open_media(&FOR_PLAY)?;
    let meta = validate(&ic, &FOR_PLAY)?;
    let mut sess = Session::new(ic, meta.look)?;
    let mut out = io::BufWriter::with_capacity(1 << 20, io::stdout().lock());
    let send = |out: &mut io::BufWriter<io::StdoutLock>, ty: u8, parts: &[&[u8]]| write_msg(out, ty, parts).is_ok();
    let text = format!(
        "duration_ms={}\nwidth={}\nheight={}\nrotation={}\nhas_audio={}\n",
        meta.duration_ms, meta.width, meta.height, meta.look.rotation, u8::from(sess.has_audio())
    );
    if !send(&mut out, R_META, &[text.as_bytes()]) {
        return Ok(());
    }
    // commands on their own thread, so a seek is heard even while this thread waits for a full pipe to drain; `None`: stdin ended or garbage
    let (tx, rx) = mpsc::channel::<Option<Command>>();
    std::thread::spawn(move || {
        let mut r = io::BufReader::new(io::stdin().lock());
        loop {
            match read_msg(&mut r).and_then(|(t, p)| Command::parse(t, &p).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))) {
                Ok(c) => {
                    if tx.send(Some(c)).is_err() {
                        break;
                    }
                }
                Err(_) => {
                    let _ = tx.send(None);
                    break;
                }
            }
        }
    });
    // nothing is decoded before Play
    loop {
        match rx.recv() {
            Ok(Some(Command::Play { max_w, max_h, start_ms, audio_rate })) => {
                let audio_rate = if audio_rate == 0 || !sess.has_audio() { 0 } else { audio_rate.clamp(8000, 192_000) };
                sess.configure(max_w.clamp(2, MAX_SIDE), max_h.clamp(2, MAX_SIDE), audio_rate);
                if start_ms > 0 {
                    sess.seek(start_ms.min(MAX_PTS_MS), true)?;
                }
                break;
            }
            Ok(Some(Command::Stop)) | Ok(None) | Err(_) => return Ok(()),
            Ok(Some(_)) => {}
        }
    }
    // (without a picture `preview` stays set after a seek while paused: sound is then decoded ahead until the app stops reading, which is harmless)
    let (mut paused, mut preview, mut at_eof) = (false, false, false);
    loop {
        limits::renew()?;
        // while paused (but not owing a picture after a seek) or at the end, only a command can make progress
        let cmd = if at_eof || (paused && !preview) {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => return Ok(()),
            }
        } else {
            match rx.try_recv() {
                Ok(c) => c,
                Err(TryRecvError::Empty) => {
                    match sess.next() {
                        Ok(Some(session::Item::Working)) => {
                            if !send(&mut out, R_DONE, &[]) {
                                return Ok(());
                            }
                        }
                        Ok(Some(session::Item::Video { w, h, pts_ms, rgba })) => {
                            preview = false;
                            if !send(&mut out, R_FRAME, &[&w.to_le_bytes(), &h.to_le_bytes(), &pts_ms.to_le_bytes(), &rgba]) {
                                return Ok(());
                            }
                        }
                        Ok(Some(session::Item::Audio { pts_ms, samples })) => {
                            let bytes: Vec<u8> = samples.iter().flat_map(|f| f.to_le_bytes()).collect();
                            if !send(&mut out, R_AUDIO, &[&pts_ms.to_le_bytes(), &bytes]) {
                                return Ok(());
                            }
                        }
                        Ok(None) => {
                            if !send(&mut out, R_EOF, &[]) {
                                return Ok(());
                            }
                            at_eof = true;
                        }
                        Err(e) => {
                            send(&mut out, R_ERROR, &[e.as_bytes()]);
                            return Ok(());
                        }
                    }
                    continue;
                }
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        };
        match cmd {
            None | Some(Command::Stop) => return Ok(()),
            Some(Command::Pause) => paused = true,
            Some(Command::Resume) => paused = false,
            Some(Command::Seek { ms, exact, seq }) => {
                let r = sess.seek(ms.clamp(0, MAX_PTS_MS), exact);
                // everything the app read before this marker belongs to an older position
                if !send(&mut out, R_DONE, &[&seek_marker(seq)]) {
                    return Ok(());
                }
                match r {
                    Ok(()) => (at_eof, preview) = (false, true),
                    Err(e) => {
                        send(&mut out, R_ERROR, &[e.as_bytes()]);
                        return Ok(());
                    }
                }
            }
            Some(Command::Play { .. }) => {} // already playing
        }
    }
}

fn main() {
    let _ = write_msg(&mut io::stdout().lock(), R_HELLO, &[VERSION.as_bytes()]);
    if inherited::close().is_none() {
        std::process::exit(1);
    }
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("poster") => {
            // if the app dies mid-decode nobody kills us: stop ourselves after a while
            // SAFETY: a plain system call; the signal ends the process
            unsafe { libc::alarm(30) };
            let max: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(960).clamp(2, MAX_SIDE);
            if let Err(e) = poster_main(max) {
                let _ = write_msg(&mut io::stdout().lock(), R_ERROR, &[e.as_bytes()]);
            }
        }
        Some("play") => {
            if let Err(e) = play_main() {
                let _ = write_msg(&mut io::stdout().lock(), R_ERROR, &[e.as_bytes()]);
            }
        }
        _ => std::process::exit(2),
    }
}
