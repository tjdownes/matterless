// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The real helper on videos that the `ffmpeg` program makes for the test (nothing is checked in or downloaded). Without that program these
//! tests pass without testing anything, and say so.

#[allow(dead_code)]
#[path = "../../src/video_proto.rs"]
mod proto;

use proto::*;
use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout, Command as Process, Stdio};

/// `args` are ffmpeg's, up to the format of the output.
fn made(args: &str) -> Option<Vec<u8>> {
    let o = Process::new("ffmpeg").args(["-v", "error"]).args(args.split(' ')).args(["-movflags", "frag_keyframe+empty_moov", "-f", "mp4", "-"]).output();
    let Ok(o) = o else {
        eprintln!("no ffmpeg program: not tested");
        return None;
    };
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Some(o.stdout)
}

struct Helper(Child, ChildStdin, ChildStdout);

impl Helper {
    fn play(file: &[u8]) -> Helper {
        let mut child = Process::new(env!("CARGO_BIN_EXE_video-helper")).arg("play").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut h = Helper(child, to, from);
        h.1.write_all(&(file.len() as u64).to_le_bytes()).and_then(|()| h.1.write_all(file)).unwrap();
        read_hello(&mut h.2).unwrap();
        h.tell(Command::Play { max_w: 960, max_h: 540, start_ms: 0, audio_rate: 0 });
        h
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
