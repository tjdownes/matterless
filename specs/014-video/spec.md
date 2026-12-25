# Feature Specification: Video attachments

**Feature Branch**: `feat/video-*` (epic bead `mtl-w4k`, spike bead `mtl-bp9`)
**Status**: Specified from the spike (verdict GO). Phase 1 (poster frames) and phase 2 (in-window playback with sound, seek, volume) implemented; phase 3 is partly done (rotation, pixel shape, color matrix and HDR tone mapping are in the helper; coverage-guided fuzzing and the LGPL FFmpeg build are not).

## User Scenarios & Testing

### User Story 1 - Video preview (Priority: P1, phase 1)

A video attached to a message shows a poster frame with a play badge, the duration and the file name, like pictures do.

1. **Given** a message with an mp4/mov/webm/mkv attachment, **Then** a poster frame (taken at min(1 s, duration/10)) with a play badge and duration appears, loaded only while visible.
2. **Given** a damaged, oversized or unsupported file, **Then** a plain file line is shown and nothing else is affected.
3. **Given** an audio-only file, **Then** a plain file line is shown (a duration line is not built yet).

### User Story 2 - Play in the window (Priority: P1, phase 2)

Clicking the poster opens a player inside the app window: play/pause, seek bar, volume/mute, time, Esc to close. Sound plays through the default output.

1. Video and sound stay in sync (audio is the master clock).
2. Seeking is exact; dragging the bar shows keyframes, then refines when released.
3. Only one video plays at a time. Closing the player or switching channel stops the helper.

## Requirements

- **FR-001 (isolation)**: Decoding runs in a separate `video-helper` process, one per attachment, never in the app process. The app crashing or hanging because of a hostile file must be impossible: SEGV, hang and memory bomb in the helper only yield a "can't play this" line.
- **FR-002 (input)**: FFmpeg reads the media only from memory through a custom AVIO: the helper never receives a path or URL. Phase 1: the app sends the downloaded bytes (at most 16 MiB are previewed) on the helper's stdin. Phase 2 sends its commands on the same stdin after the media (framed messages), so no extra descriptor is needed. For playback of more than 16 MiB (up to the limit in Settings, at most 1 GiB) the length on stdin is a marker and the media is one unlinked temporary file, open for reading only, that the helper gets as its stderr: still no path.
- **FR-003 (hardening)**: format whitelist (mov/mp4/m4a/3gp/matroska/webm), `protocol_whitelist=crypto`, codec whitelist (h264, hevc, vp8, vp9, av1 via libdav1d, aac, opus, vorbis, mp3 via mp3float), `max_pixels`, `av_max_alloc`, caps on dimensions, fps, duration, stream count (refuse when count reaches the limit) and frames per seek.
- **FR-004 (sandbox)**: On macOS the helper runs under a deny-default sandbox profile (no file, network, exec; `src/helper.sb`, and FFmpeg's libraries from the bundle or `src/ffmpeg.sb`). Before it reads anything the helper sets its limits for open files, file size, processes and core files to 0, allows itself 10 s of processor time for each step, and checks that a file, a socket and a child process are refused; otherwise it ends (`video-helper/src/limits.rs`). Spawned with `env_clear()` and stderr to null (or the open media file, FR-002). Rust opens its own descriptors close-on-exec, so only 0, 1, 2 pass (a sandbox does not stop use of a leaked socket); the app crate stays free of `unsafe`.
- **FR-005 (limits)**: `RLIMIT_AS` does not work on macOS 27, so memory is capped by `av_max_alloc` plus a parent watchdog (kill above 1.5 GiB RSS, polled every 10 ms) and a wall-clock timeout. `RLIMIT_CPU`, `RLIMIT_CORE`, `RLIMIT_NOFILE` are set.
- **FR-006 (untrusted output)**: Everything the helper sends is validated by the parent (frame dimensions vs length, audio length, message type, size) before use; invalid output kills the helper.
- **FR-007 (protocol)**: Framed `[type][u32 len][payload]` over stdin/stdout. Commands: Probe, Poster, Play, Seek, Pause, Resume, Stop. Replies: Meta, Frame (RGBA), Audio (f32 stereo, device rate), Error, Eof, Done. Frames travel over the pipe (measured 2 GB/s; no shared memory).
- **FR-008 (A/V)**: Audio device clock is master (frames consumed by the cpal callback minus output latency); no-audio files use a wall clock. Volume is a ramped gain in the audio callback.
- **FR-009 (decode)**: One decoder thread; posters are scaled to fit 640 px, playback frames to 960x540.
- **FR-010 (correctness gaps to close before shipping)**: rotation metadata (phone videos), sample aspect ratio, color matrix (BT.709 vs 601), HDR tone handling.
- **FR-011 (build/licensing)**: Link FFmpeg dynamically. Homebrew's build is GPL v3+ (compatible with this app's GPL-3.0-or-later). Release binaries should use a self-built decode-only LGPL FFmpeg; codec patent exposure (H.264/HEVC/AAC) needs legal advice before shipping binaries. Add notices to the About screen and third-party notices (`mtl-ed8`, `mtl-5re`).

## Measured (Apple M5 Max, synthetic content; real footage 1.5–3x slower)

- Poster + metadata through the helper: 19–39 ms per file (spawn ≈ 19–24 ms, sandbox ≈ +5 ms).
- Playback 1080p→540p H.264: 285 fps single thread (≈ 10% of a core at 30 fps).
- Exact seek: 5–360 ms, proportional to distance from the previous keyframe.
- Fuzz: 12,800 mutated files, 0 crashes/hangs/memory kills (shallow mutations, a harness check, not a proof of safety).

## Phases

1. **Phase 1**: helper, protocol, hardening, sandbox, poster + metadata, video tile in message list.
2. **Phase 2** (done): in-window player, audio (cpal), seek, volume.
3. **Phase 3** (rotation, SAR, color matrix, HDR done; the rest open): rotation/SAR/color matrix, HDR, deeper fuzzing (coverage-guided), LGPL FFmpeg build for releases.

## Out of scope

Streaming from the server without a download, subtitles, picture-in-picture, GIF/animated image playback (separate bead), recording.

Full spike report (tables, sandbox profile, build steps): kept in the maintainer's scratch space; key numbers are above.
