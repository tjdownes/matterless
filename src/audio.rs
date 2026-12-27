// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Sound output for the video player, through the default output device (cpal). The decoded sound arrives from the video helper as
//! interleaved stereo f32 at the device rate and waits in a `Ring`; the device callback takes it from there. The callback never
//! allocates, holds the ring's lock for a few microseconds and never waits long for it, so nobody may sleep or block while holding it.
//! The number of frames the device has consumed is the playback clock.

use cpal::ErrorKind;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// How much sound may wait in the ring.
const RING_SECONDS: usize = 8;
/// How long the device callback tries to get the ring (its buffers are a few milliseconds long); then it plays silence.
const CALLBACK_WAIT: Duration = Duration::from_micros(500);

/// What `Ring::push` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Push {
    /// The ring moved on to a later seek: this sound is stale and must be dropped.
    Stale,
    /// This many samples (two per frame) were taken; fewer than offered means the ring is full.
    Took(usize),
}

/// Interleaved stereo samples waiting for the device, plus where in the video they belong.
pub struct Ring {
    buf: VecDeque<f32>,
    cap_samples: usize,
    /// Seek generation: sound pushed with another number is stale.
    generation: u32,
    /// Position (ms) of the first sample played since the last flush.
    base_ms: i64,
    have_base: bool,
    /// Frames the device has taken since the last flush.
    played: u64,
    rate: u32,
    paused: bool,
    /// Throw sound away instead of keeping it (no usable device): the helper must never block on a ring nobody empties.
    discard: bool,
}

impl Ring {
    pub fn new(rate: u32) -> Ring {
        let rate = rate.max(1);
        let cap_samples = rate as usize * 2 * RING_SECONDS;
        // all of it now: growing would copy megabytes while the device waits for the lock
        Ring { buf: VecDeque::with_capacity(cap_samples), cap_samples, generation: 0, base_ms: 0, have_base: false, played: 0, rate, paused: true, discard: false }
    }

    /// Start over at `target_ms` under generation `generation`. The position stays at the target until the first sound of the new place arrives.
    pub fn flush(&mut self, generation: u32, target_ms: i64) {
        self.buf.clear();
        self.generation = generation;
        self.base_ms = target_ms;
        self.have_base = false;
        self.played = 0;
    }

    pub fn push(&mut self, generation: u32, pts_ms: i64, samples: &[f32]) -> Push {
        if generation != self.generation {
            return Push::Stale;
        }
        if self.discard {
            return Push::Took(samples.len());
        }
        let n = (samples.len() & !1).min(self.cap_samples - self.buf.len().min(self.cap_samples));
        if n == 0 {
            return Push::Took(if samples.len() < 2 { samples.len() } else { 0 });
        }
        if !self.have_base {
            self.base_ms = pts_ms;
            self.have_base = true;
        }
        self.buf.extend(&samples[..n]);
        Push::Took(n)
    }

    /// One stereo frame for the device, `None` when paused or when nothing is waiting (the device then plays silence).
    pub fn pop_frame(&mut self) -> Option<(f32, f32)> {
        if self.paused {
            return None;
        }
        let l = self.buf.pop_front()?;
        let r = self.buf.pop_front().unwrap_or(0.0);
        self.played += 1;
        Some((l, r))
    }

    /// Where the listener is: the device has taken `played` frames, `latency` of them are still on their way to the speaker.
    pub fn position_ms(&self, latency_frames: u64) -> i64 {
        self.base_ms + (self.played.saturating_sub(latency_frames) * 1000 / u64::from(self.rate)) as i64
    }

    pub fn buffered_frames(&self) -> usize {
        self.buf.len() / 2
    }

    pub fn set_paused(&mut self, p: bool) {
        self.paused = p;
    }

    pub fn set_discard(&mut self) {
        self.discard = true;
        self.buf.clear();
    }
}

/// A sample that is safe to play: not-a-number and infinite values become silence, the rest stays within full scale.
fn safe_sample(s: f32) -> f32 {
    if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 }
}

pub fn lock(r: &Mutex<Ring>) -> MutexGuard<'_, Ring> {
    r.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The ring for the device callback, which must not wait for a thread that does not run: `None` when it stays taken.
fn lock_briefly(r: &Mutex<Ring>) -> Option<MutexGuard<'_, Ring>> {
    let start = Instant::now();
    loop {
        match r.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) if start.elapsed() < CALLBACK_WAIT => std::hint::spin_loop(),
            Err(TryLockError::WouldBlock) => return None,
        }
    }
}

/// Whether the stream is of no more use after this error. It plays on after a late buffer, a switch to another device (headphones), and a
/// refused thread priority.
fn is_fatal(e: ErrorKind) -> bool {
    !matches!(e, ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied)
}

/// Loudness for a volume slider position: squared, so the middle of the slider is about half as loud to the ear.
pub fn gain_for(volume: f32, muted: bool) -> f32 {
    if muted { 0.0 } else { volume.clamp(0.0, 1.0).powi(2) }
}

/// The open device. Closing it takes tens of milliseconds, so it stays with the thread that opened it.
pub struct Device<S = cpal::Stream> {
    _stream: S,
    released: Receiver<()>,
}

impl<S> Device<S> {
    /// Wait until its `AudioOut` is gone, then close the device.
    pub fn close_after_use(self) {
        let _ = self.released.recv(); // nothing is ever sent: this ends when the other side is dropped
    }
}

/// What the player holds of an open device. Dropping it never blocks; it makes the `Device`'s thread close the device.
pub struct AudioOut {
    _hold: Sender<()>,
    pub ring: Arc<Mutex<Ring>>,
    pub rate: u32,
    volume: Arc<AtomicU32>,
    latency_frames: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
}

impl AudioOut {
    /// Open the default output device. `Err` says why not (the video then plays without sound). Slow (100 ms, seldom more than a second):
    /// not for the UI thread.
    pub fn open() -> Result<(AudioOut, Device), String> {
        let dev = cpal::default_host().default_output_device().ok_or("there is no sound output device")?;
        let cfg = dev.default_output_config().map_err(|e| format!("the sound device cannot be used: {e}"))?;
        if cfg.sample_format() != cpal::SampleFormat::F32 {
            return Err("the sound device does not take 32-bit float samples".into());
        }
        let (rate, ch) = (cfg.sample_rate() as u32, usize::from(cfg.channels()));
        if !(8000..=192_000).contains(&rate) || ch == 0 {
            return Err("the sound device has an unusual setup".into());
        }
        let ring = Arc::new(Mutex::new(Ring::new(rate)));
        let volume = Arc::new(AtomicU32::new(0f32.to_bits()));
        let latency_frames = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let (r2, v2, l2, f2) = (ring.clone(), volume.clone(), latency_frames.clone(), failed.clone());
        let step = 1.0 / (0.03 * rate as f32); // a change of volume takes about 30 ms: no clicks
        let mut gain = 0.0f32;
        let stream = dev
            .build_output_stream(
                cfg.config(),
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let target = f32::from_bits(v2.load(Ordering::Relaxed));
                    let t = info.timestamp();
                    l2.store((t.playback.duration_since(t.callback).as_secs_f64() * f64::from(rate)) as u64, Ordering::Relaxed);
                    let mut ring = lock_briefly(&r2);
                    for fr in data.chunks_mut(ch) {
                        gain += (target - gain).clamp(-step, step);
                        let (l, r) = ring.as_mut().and_then(|r| r.pop_frame()).unwrap_or((0.0, 0.0));
                        // the samples come from the untrusted helper: never NaN, never louder than full scale
                        let (l, r) = (safe_sample(l), safe_sample(r));
                        fr.fill(0.0);
                        match fr.len() {
                            1 => fr[0] = (l + r) * 0.5 * gain,
                            n if n == ch => {
                                fr[0] = l * gain;
                                fr[1] = r * gain;
                            }
                            _ => {}
                        }
                    }
                },
                move |e| {
                    if is_fatal(e.kind()) {
                        f2.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
            .map_err(|e| format!("the sound device would not start: {e}"))?;
        stream.play().map_err(|e| format!("the sound device would not start: {e}"))?;
        let (hold, released) = channel();
        Ok((AudioOut { _hold: hold, ring, rate, volume, latency_frames, failed }, Device { _stream: stream, released }))
    }

    pub fn set_gain(&self, volume: f32, muted: bool) {
        self.volume.store(gain_for(volume, muted).to_bits(), Ordering::Relaxed);
    }

    pub fn position_ms(&self) -> i64 {
        lock(&self.ring).position_ms(self.latency_frames.load(Ordering::Relaxed))
    }

    /// The device is gone (unplugged, say): sound stops, the player carries on without it.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(frames: usize, v: f32) -> Vec<f32> {
        vec![v; frames * 2]
    }

    #[test]
    fn plays_what_was_pushed_in_order_and_counts_frames() {
        let mut r = Ring::new(1000);
        r.set_paused(false);
        assert_eq!(r.pop_frame(), None); // nothing yet: silence
        assert_eq!(r.push(0, 500, &[0.1, 0.2, 0.3, 0.4]), Push::Took(4));
        assert_eq!(r.buffered_frames(), 2);
        assert_eq!(r.pop_frame(), Some((0.1, 0.2)));
        assert_eq!(r.position_ms(0), 501); // 500 + 1 frame at 1 kHz
        assert_eq!(r.pop_frame(), Some((0.3, 0.4)));
        assert_eq!(r.pop_frame(), None);
        assert_eq!(r.position_ms(0), 502);
    }

    #[test]
    fn the_position_waits_for_the_first_sound_and_allows_for_latency() {
        let mut r = Ring::new(1000);
        r.set_paused(false);
        r.flush(1, 10_000);
        assert_eq!(r.position_ms(0), 10_000); // the seek target until sound arrives
        r.push(1, 10_020, &stereo(100, 0.5));
        for _ in 0..50 {
            r.pop_frame();
        }
        assert_eq!(r.position_ms(0), 10_070);
        assert_eq!(r.position_ms(30), 10_040); // 30 frames are still in the device's buffer
        assert_eq!(r.position_ms(1_000_000), 10_020); // never before the first sound
    }

    #[test]
    fn a_pause_keeps_the_sound_and_the_position() {
        let mut r = Ring::new(1000);
        r.push(0, 0, &stereo(10, 1.0));
        assert_eq!(r.pop_frame(), None); // starts paused
        r.set_paused(false);
        r.pop_frame();
        r.set_paused(true);
        assert_eq!((r.pop_frame(), r.position_ms(0), r.buffered_frames()), (None, 1, 9));
    }

    #[test]
    fn stale_sound_is_refused_and_a_flush_empties_the_ring() {
        let mut r = Ring::new(1000);
        r.push(0, 0, &stereo(10, 1.0));
        r.flush(3, 5000);
        assert_eq!(r.buffered_frames(), 0);
        assert_eq!(r.push(0, 0, &stereo(10, 1.0)), Push::Stale);
        assert_eq!(r.push(2, 0, &stereo(10, 1.0)), Push::Stale);
        assert_eq!(r.push(3, 5100, &stereo(10, 1.0)), Push::Took(20));
    }

    #[test]
    fn the_ring_is_bounded_and_whole_frames_only() {
        let mut r = Ring::new(100); // 8 s = 800 frames = 1600 samples
        assert_eq!(r.push(0, 0, &stereo(700, 0.0)), Push::Took(1400));
        assert_eq!(r.push(0, 0, &stereo(300, 0.0)), Push::Took(200)); // only what fits
        assert_eq!(r.push(0, 0, &stereo(1, 0.0)), Push::Took(0)); // full
        r.set_paused(false);
        r.pop_frame();
        assert_eq!(r.push(0, 0, &[1.0, 2.0, 3.0]), Push::Took(2)); // an odd sample is never taken
        assert_eq!(r.push(0, 0, &[]), Push::Took(0));
    }

    #[test]
    fn a_discarding_ring_takes_everything_and_keeps_nothing() {
        let mut r = Ring::new(100);
        r.push(0, 0, &stereo(10, 0.0));
        r.set_discard();
        assert_eq!(r.buffered_frames(), 0);
        assert_eq!(r.push(0, 0, &stereo(5000, 0.0)), Push::Took(10_000));
        assert_eq!(r.buffered_frames(), 0);
        assert_eq!(r.push(1, 0, &stereo(1, 0.0)), Push::Stale);
    }

    #[test]
    fn the_device_callback_gives_up_on_a_ring_that_stays_taken() {
        let r = Mutex::new(Ring::new(1000));
        assert!(lock_briefly(&r).is_some());
        let _held = lock(&r);
        assert!(lock_briefly(&r).is_none()); // (waiting would never end here)
    }

    #[test]
    fn a_late_buffer_or_new_headphones_do_not_end_the_sound() {
        assert!([ErrorKind::Xrun, ErrorKind::DeviceChanged, ErrorKind::RealtimeDenied].iter().all(|e| !is_fatal(*e)));
        assert!([ErrorKind::DeviceNotAvailable, ErrorKind::StreamInvalidated, ErrorKind::Other].iter().all(|e| is_fatal(*e)));
    }

    /// The device is closed when the player lets go of it, on the thread that opened it, which then ends.
    #[test]
    fn letting_go_closes_the_device_on_its_own_thread() {
        struct Stream(Sender<std::thread::ThreadId>);
        impl Drop for Stream {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }
        let ((hold, released), (closed, by)) = (channel::<()>(), channel());
        let t = std::thread::spawn(move || Device { _stream: Stream(closed), released }.close_after_use());
        assert!(by.recv_timeout(Duration::from_millis(100)).is_err(), "open while it is held");
        drop(hold);
        assert_eq!(by.recv_timeout(Duration::from_secs(20)), Ok(t.thread().id()));
        t.join().unwrap();
    }

    #[test]
    fn samples_from_the_helper_are_made_safe() {
        assert_eq!(safe_sample(0.5), 0.5);
        assert_eq!(safe_sample(7.0), 1.0);
        assert_eq!(safe_sample(-7.0), -1.0);
        assert_eq!(safe_sample(f32::NAN), 0.0);
        assert_eq!(safe_sample(f32::INFINITY), 0.0);
        assert_eq!(safe_sample(f32::NEG_INFINITY), 0.0);
    }

    #[test]
    fn gain_is_squared_and_mute_wins() {
        assert_eq!(gain_for(1.0, false), 1.0);
        assert_eq!(gain_for(0.5, false), 0.25);
        assert_eq!(gain_for(1.0, true), 0.0);
        assert_eq!(gain_for(7.0, false), 1.0);
        assert_eq!(gain_for(-1.0, false), 0.0);
    }
}
