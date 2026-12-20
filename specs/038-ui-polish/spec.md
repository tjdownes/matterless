# Feature Specification: UI polish: player controls, animated GIFs, sidebar footer

**Feature Branch**: `feat/ui-polish` (owner feedback of 2026-12-20)
**Status**: Implemented; not seen on screen by the author.

## User Scenarios & Testing

1. **Video player**: icon controls like any player: play/pause/replay, back 10 s, forward 10 s, the time, the seek bar, a speaker (mute) with a volume slider, full screen, a close button on the picture. A click on the picture plays/pauses; a double click goes full screen; Esc leaves full screen first and then closes; leaving the player (close, channel switch, sign-out) never leaves the window in full screen.
2. **Animated GIFs** play in the message list and in the larger view. A GIF above the limits or a failed decode shows the server's still preview as before.
3. **Sidebar footer**: pinned to the bottom of the left panel however short the channel list is; row one: picture (status dot, click for the menu), name (click for the profile); row two: an **Alerts** on/off switch and **Sign out** at the right.

## Requirements

- **FR-001**: Icons are painted (no font symbols). The skip buttons jump 10 s; the arrow keys keep 5 s. `Player` drops full screen in `Drop`.
- **FR-002**: GIFs: only `image/gif` of at most 8 MB with a known size are fetched in full (`Key::Gif`, on the picture thread); canvas at most 2048 px, only the first 150 frames play, delays under 20 ms read as 100 ms and at most 10 s, each frame is shrunk as it is read (peak memory stays near the shrunk frames plus one canvas) and then again so all together stay within 32 MB; one-frame GIFs are plain pictures; at most 4 animations stay decoded; GIFs without a server preview are still fetched (side between 96 and 480 px); decode errors and panics fall back to the still preview. Animated entries count in the picture cache like pictures (`PicState::Animated`, evicted the same way). The `image` crate's `gif` feature (crates `gif`, `color_quant`, MIT/Apache-2.0) is enabled for this.
- **FR-003**: The footer has a fixed height (`SIDEBAR_FOOT`); the channel list fills the rest and scrolls.

## Out of scope

Playback speed, picture-in-picture, GIF pause on hover, animated emoji, WebP/APNG animation.
