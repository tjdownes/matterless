// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The real helper on videos that the `ffmpeg` program makes for the test (nothing is checked in or downloaded). Without that program these
//! tests pass without testing anything, and say so; in CI they fail.

#[allow(dead_code)]
#[path = "../../src/video_proto.rs"]
mod proto;
mod app;

use proto::*;
use std::fs::File;
use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout, Command as Process, Stdio};

/// `args` are ffmpeg's, up to the format of the output.
fn made(args: &str) -> Option<Vec<u8>> {
    let o = Process::new("ffmpeg").args(["-v", "error"]).args(args.split(' ')).args(["-movflags", "frag_keyframe+empty_moov", "-f", "mp4", "-"]).output();
    let Ok(o) = o else {
        assert!(std::env::var_os("CI").is_none(), "CI needs the ffmpeg program");
        eprintln!("no ffmpeg program: not tested");
        return None;
    };
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Some(o.stdout)
}

struct Helper(Child, ChildStdin, ChildStdout);

impl Helper {
    fn play(file: &[u8]) -> Helper {
        Helper::start(file.len() as u64, file, Stdio::inherit()).shown()
    }

    fn start(len: u64, bytes: &[u8], stderr: impl Into<Stdio>) -> Helper {
        Helper::run(&mut app::helper("play"), len, bytes, stderr)
    }

    fn run(helper: &mut Process, len: u64, bytes: &[u8], stderr: impl Into<Stdio>) -> Helper {
        let mut child = helper.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(stderr).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut h = Helper(child, to, from);
        h.1.write_all(&len.to_le_bytes()).and_then(|()| h.1.write_all(bytes)).unwrap();
        read_hello(&mut h.2).unwrap();
        h
    }

    fn shown(mut self) -> Helper {
        self.tell(Command::Play { max_w: 960, max_h: 540, start_ms: 0, audio_rate: 0 });
        self
    }

    fn tell(&mut self, c: Command) {
        let (ty, p) = c.encode();
        write_msg(&mut self.1, ty, &[&p]).unwrap();
    }

    /// Reads up to the first message that `last` accepts.
    fn until(&mut self, last: impl Fn(u8, &[u8]) -> bool) -> Vec<(u8, Vec<u8>)> {
        let mut got = vec![];
        loop {
            let (ty, p) = read_msg(&mut self.2).unwrap();
            validate_reply(ty, &p, 960, 540).unwrap();
            assert_ne!(ty, R_ERROR, "{}", String::from_utf8_lossy(&p));
            let end = last(ty, &p);
            got.push((ty, p));
            if end {
                return got;
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A minute with one keyframe: to show the end, all of it is decoded.
#[test]
fn a_long_seek_says_that_it_works_and_gives_way_to_the_next() {
    let Some(file) = made("-f lavfi -i testsrc=s=1920x1080:r=30 -t 60 -an -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 100000 -keyint_min 100000 -sc_threshold 0 -crf 45") else { return };
    let mut h = Helper::play(&file);
    let marker = |n| move |ty, p: &[u8]| ty == R_DONE && parse_marker(p) == Some(n);
    h.tell(Command::Seek { ms: 59_000, exact: true, seq: 1 });
    h.until(marker(1));
    let got = h.until(|ty, _| ty == R_FRAME);
    let (working, picture) = (got.len() - 1, &got[got.len() - 1].1);
    assert!(working > 0 && got[..working].iter().all(|m| *m == (R_DONE, vec![])), "{working}");
    assert!((59_000..59_100).contains(&i64::from_le_bytes(picture[8..16].try_into().unwrap())));
    // asked for something else meanwhile: that comes first
    h.tell(Command::Seek { ms: 59_000, exact: true, seq: 2 });
    h.until(marker(2));
    h.tell(Command::Seek { ms: 0, exact: true, seq: 3 });
    assert!(h.until(marker(3)).iter().all(|(ty, _)| *ty != R_FRAME));
}

/// A file that is open for reading only and has no name any more, as the app hands it over.
fn nameless(name: &str, fill: impl FnOnce(&mut File)) -> File {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fill(&mut File::create(&path).unwrap());
    let f = File::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    f
}

#[test]
fn an_open_file_plays_and_seeks_like_bytes_in_memory() {
    let Some(media) = made("-f lavfi -i testsrc=s=320x240:r=30 -t 4 -an -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 30") else { return };
    let mut h = Helper::start(FROM_FILE, &[], nameless("plays", |f| f.write_all(&media).unwrap())).shown();
    h.until(|ty, _| ty == R_FRAME);
    h.tell(Command::Seek { ms: 3000, exact: true, seq: 1 });
    h.until(|ty, p| ty == R_DONE && parse_marker(p) == Some(1));
    let got = h.until(|ty, _| ty == R_FRAME);
    assert_eq!(i64::from_le_bytes(got[got.len() - 1].1[8..16].try_into().unwrap()) / 100, 30);
}

#[test]
fn an_empty_or_too_large_file_is_refused_unread() {
    for len in [0, MAX_FILE + 1] {
        let mut h = Helper::start(FROM_FILE, &[], nameless(&format!("size-{len}"), |f| f.set_len(len).unwrap())); // (sparse: takes no room)
        let (ty, why) = read_msg(&mut h.2).unwrap();
        assert!(ty == R_ERROR && String::from_utf8_lossy(&why).contains("size"), "{len}");
    }
}

#[test]
fn a_jump_does_not_work_for_ever() {
    let Some(file) = made("-f lavfi -i testsrc=s=1920x1080:r=30 -t 60 -an -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 100000 -keyint_min 100000 -sc_threshold 0 -crf 45") else { return };
    let mut h = Helper::run(app::helper("play").arg("--no-patience"), file.len() as u64, &file, Stdio::inherit()).shown();
    h.tell(Command::Seek { ms: 59_000, exact: true, seq: 1 });
    let why = loop {
        let (ty, p) = read_msg(&mut h.2).unwrap();
        assert_ne!(ty, R_EOF);
        if ty == R_ERROR {
            break p;
        }
    };
    assert_eq!(why, b"it takes too much work to get to this spot");
}

/// Television is often 1080i.
#[test]
fn interlaced_hdr_plays_and_has_a_poster() {
    let Some(file) = made("-f lavfi -i testsrc=s=1920x1080:r=25 -t 1 -an -vf format=yuv420p10le,setfield=tff -c:v libx264 -preset ultrafast -flags +ildct+ilme -x264-params tff=1 -color_primaries bt2020 -color_trc arib-std-b67 -colorspace bt2020nc") else { return };
    let got = Helper::play(&file).until(|ty, _| ty == R_EOF);
    assert_eq!(got.iter().filter(|(ty, _)| *ty == R_FRAME).count(), 25);
    let mut h = Helper::run(app::helper("poster").arg("640"), file.len() as u64, &file, Stdio::inherit());
    h.until(|ty, _| ty == R_FRAME);
}
