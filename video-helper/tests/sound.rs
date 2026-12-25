// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The real helper on files without a picture, over its real pipes.

#[allow(dead_code)]
#[path = "../../src/video_proto.rs"]
mod proto;

use proto::*;
use std::io::Write;
use std::process::{Command as Process, Stdio};

/// One second of 16-bit mono sound at 8 kHz, `codec` as the format tag.
fn wav(codec: u16) -> Vec<u8> {
    let data: Vec<u8> = (0..8000).flat_map(|i| (((f64::from(i) * 0.3).sin() * 9000.0) as i16).to_le_bytes()).collect();
    let mut v = b"RIFF".to_vec();
    v.extend((36 + data.len() as u32).to_le_bytes());
    v.extend(b"WAVEfmt \x10\0\0\0");
    v.extend(codec.to_le_bytes());
    v.extend([1, 0]);
    v.extend(8000u32.to_le_bytes());
    v.extend(16000u32.to_le_bytes());
    v.extend([2, 0, 16, 0]);
    v.extend(b"data");
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    v
}

/// What the helper says to "play from the start at 48 kHz", up to the end of the media, an error or its exit.
fn play(file: &[u8], then: &[Command]) -> Vec<(u8, Vec<u8>)> {
    let mut child = Process::new(env!("CARGO_BIN_EXE_video-helper")).arg("play").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let _ = to.write_all(&(file.len() as u64).to_le_bytes()).and_then(|()| to.write_all(file));
    for c in [Command::Play { max_w: 960, max_h: 540, start_ms: 0, audio_rate: 48000 }].iter().chain(then) {
        let (ty, p) = c.encode();
        let _ = write_msg(&mut to, ty, &[&p]);
    }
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
