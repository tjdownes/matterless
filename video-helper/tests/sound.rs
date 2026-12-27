// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The real helper on files without a picture, over its real pipes.

#[allow(dead_code)]
#[path = "../../src/video_proto.rs"]
mod proto;
mod app;

use proto::*;
use std::io::Write;
use std::process::{Command as Process, Stdio};

/// One second of 16-bit mono sound at 8 kHz, `codec` as the format tag.
fn wav(codec: u16) -> Vec<u8> {
    wav_at(8000, codec)
}

/// The same samples, said to be at `rate`.
fn wav_at(rate: u32, codec: u16) -> Vec<u8> {
    let data: Vec<u8> = (0..8000).flat_map(|i| (((f64::from(i) * 0.3).sin() * 9000.0) as i16).to_le_bytes()).collect();
    let mut v = b"RIFF".to_vec();
    v.extend((36 + data.len() as u32).to_le_bytes());
    v.extend(b"WAVEfmt \x10\0\0\0");
    v.extend(codec.to_le_bytes());
    v.extend([1, 0]);
    v.extend(rate.to_le_bytes());
    v.extend((2 * rate).to_le_bytes());
    v.extend([2, 0, 16, 0]);
    v.extend(b"data");
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    v
}

/// What the helper says to "play from the start at 48 kHz", up to the end of the media, an error or its exit.
fn play(file: &[u8], then: &[Command]) -> Vec<(u8, Vec<u8>)> {
    let mut child = app::helper("play").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let _ = to.write_all(&(file.len() as u64).to_le_bytes()).and_then(|()| to.write_all(file));
    for c in [Command::Play { max_w: 960, max_h: 540, start_ms: 0, audio_rate: 48000 }].iter().chain(then) {
        let (ty, p) = c.encode();
        let _ = write_msg(&mut to, ty, &[&p]);
    }
    read_hello(&mut from).unwrap();
    let mut got = vec![];
    while let Ok((ty, p)) = read_msg(&mut from) {
        validate_reply(ty, &p, 960, 540).unwrap();
        got.push((ty, p));
        if matches!(ty, R_EOF | R_ERROR) {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    got
}

fn frames(got: &[(u8, Vec<u8>)]) -> usize {
    got.iter().filter(|(t, _)| *t == R_AUDIO).map(|(_, p)| (p.len() - 8) / 8).sum()
}

#[test]
fn a_sound_file_plays_without_a_picture() {
    let got = play(&wav(1), &[]);
    let meta = String::from_utf8_lossy(&got[0].1).into_owned();
    assert!(got[0].0 == R_META && meta.contains("duration_ms=1000\nwidth=0\nheight=0\n") && meta.contains("has_audio=1"), "{meta}");
    assert!(got.iter().all(|(t, _)| *t != R_FRAME) && got.last().unwrap().0 == R_EOF);
    assert!((47_000..=48_000).contains(&frames(&got)), "{} frames of one second", frames(&got));
}

#[test]
fn a_sound_file_can_be_seeked() {
    let got = play(&wav(1), &[Command::Seek { ms: 750, exact: true, seq: 1 }]);
    let at = got.iter().position(|(t, p)| *t == R_DONE && parse_marker(p) == Some(1)).unwrap();
    assert!((8_000..=13_000).contains(&frames(&got[at..])), "{} frames of a quarter second", frames(&got[at..]));
}

#[test]
fn what_is_not_a_supported_sound_is_refused() {
    let mut cut = wav(1);
    cut.truncate(30);
    for bad in [b"RIFFnot a wave".to_vec(), vec![0; 4000], cut, wav(2)] { // (2: a codec that is not on the list)
        assert_eq!(play(&bad, &[]).last().map(|(t, _)| *t), Some(R_ERROR));
    }
}

/// Brought up to the device's rate, 8000 samples "at 1 Hz" would be three gigabytes.
#[test]
fn a_tiny_sample_rate_is_refused_before_anything_is_decoded() {
    for rate in [1, 100, 3999] {
        let got = play(&wav_at(rate, 1), &[]);
        assert!(got.len() == 1 && got[0].0 == R_ERROR, "{rate} Hz: {got:?}");
    }
    assert_eq!(play(&wav_at(4000, 1), &[]).last().map(|(t, _)| *t), Some(R_EOF));
}

/// A second of silent MP3 frames behind a tag with a cover picture.
fn mp3_with_cover() -> Vec<u8> {
    let picture = [&b"\0image/jpeg\0\x03\0"[..], &[0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xd9], &[0; 90]].concat();
    let size = |n: usize| [(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127];
    let mut v = [&b"ID3\x04\0\0"[..], &size(picture.len() + 10), b"APIC", &size(picture.len()), &[0, 0], &picture].concat();
    for _ in 0..39 {
        v.extend([0xff, 0xfb, 0x90, 0x00]); // 128 kbit/s at 44.1 kHz: 417 bytes a frame
        v.extend([0; 413]);
    }
    v
}

#[test]
fn a_cover_picture_is_ignored() {
    let got = play(&mp3_with_cover(), &[]);
    let meta = String::from_utf8_lossy(&got[0].1).into_owned();
    assert!(got[0].0 == R_META && meta.contains("width=0\nheight=0\n") && meta.contains("has_audio=1"), "{meta}");
    assert!(got.iter().all(|(t, _)| *t != R_FRAME) && got.last().unwrap().0 == R_EOF && frames(&got) > 40_000);
}

/// Posters are made without a click, so a sound file that calls itself a video must not reach the parsers for sound files.
#[test]
fn a_poster_opens_only_video_formats() {
    for file in [wav(1), mp3_with_cover(), b"fLaC\0\0\0\x22".iter().copied().chain([0; 200]).collect(), b"OggS\0\x02".iter().copied().chain([0; 200]).collect()] {
        let mut child = app::helper("poster").arg("64").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        to.write_all(&(file.len() as u64).to_le_bytes()).and_then(|()| to.write_all(&file)).unwrap();
        read_hello(&mut from).unwrap();
        let (ty, why) = read_msg(&mut from).unwrap();
        child.wait().unwrap();
        // refused when it is opened, not later for want of a picture
        assert!(ty == R_ERROR && why.starts_with(b"not a supported file"), "{}", String::from_utf8_lossy(&why));
    }
}

/// The system's graphics code leaves files of the app open for every program it starts; the sandbox does not cover those.
#[test]
fn what_the_app_has_open_is_closed() {
    let p = app::helper("play");
    let mut child = Process::new("/bin/sh").args(["-c", r#"exec "$@" 7>&2 2>/dev/null"#, "sh"]).arg(p.get_program()).args(p.get_args())
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    // 7 was the only one that wrote to this: it ends, though the helper still waits for its file
    let mut left = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(std::io::Read::read(&mut left, &mut [0]).unwrap()));
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(0));
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    child.wait().unwrap();
}

#[test]
fn without_the_sandbox_nothing_is_read() {
    let mut child = Process::new(env!("CARGO_BIN_EXE_video-helper")).arg("play").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut from = child.stdout.take().unwrap();
    read_hello(&mut from).unwrap();
    // (its input is still open and empty: it does not wait for it)
    let (ty, why) = read_msg(&mut from).unwrap();
    assert!(ty == R_ERROR && why == b"the lock-down does not hold", "{}", String::from_utf8_lossy(&why));
    child.wait().unwrap();
}
