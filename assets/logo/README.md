<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!-- Copyright (C) 2026 TJ Downes -->
# matterless logo

A dashed speech bubble: a message that does not weigh anything yet. It plays on the name (Mattermost minus the weight) and stays readable down to 16 px.

matterless is an independent, unofficial client. This logo is an original work and is **not** Mattermost's logo, nor based on it or on any other company's mark. Do not add "official" cues to it.

## Files

| File | Use |
|---|---|
| `logo.svg` | The mark alone, teal, transparent background (for dark backgrounds) |
| `logo-wordmark.svg` | Mark plus lowercase "matterless", light text, for dark backgrounds |
| `logo-wordmark-light.svg` | Same for light backgrounds (darker teal, near-black text) |
| `logo-mono.svg` | The mark in one colour (black); recolour by editing `stroke` |
| `app-icon.svg` | 1024×1024 full-bleed rounded-square master (corner radius 229) |
| `app-icon-<size>.png` | PNG exports of the app icon at 1024, 512, 256, 128, 64, 32 and 16 px |
| `app-icon.icns` | macOS icon built from the master with `iconutil` |

The wordmark text is outlined (paths), set in the bundled Inter (see `assets/Inter-LICENSE.txt`): "matter" at weight 600, "less" at weight 300, tracking -0.025 em. No font is needed to display it.

## Colours

| Role | Hex |
|---|---|
| Teal (the app accent; mark on dark) | `#3fd0b4` |
| Dark teal (mark on white; teal is too pale there) | `#0e8a74` |
| App icon background | `#1b1e24` fading to `#14161a` |
| Wordmark text on dark | `#e6e8ec` |
| Wordmark text on light | `#14161a` |

## Clear space and size

Keep a margin of at least one fifth of the mark's height free of other elements on every side. Do not use the mark below 16 px; below 24 px prefer the app-icon artwork over the bare mark.

## Licence

Copyright (C) 2026 TJ Downes. An original work, released under the same GPL-3.0-or-later as the project unless the owner says otherwise.

## Regenerating the PNGs and `.icns`

```bash
for s in 1024 512 256 128 64 32 16; do rsvg-convert -w $s -h $s app-icon.svg -o app-icon-$s.png; done
# .icns: render icon_16x16, icon_16x16@2x, ... icon_512x512@2x from app-icon.svg into a folder named app.iconset, then:
iconutil -c icns app.iconset -o app-icon.icns
```

## Using it in the app (not done yet)

Nothing in the Rust code or `Cargo.toml` uses these files. The window icon could be set through eframe's `ViewportBuilder::with_icon` with the 256 px PNG (decoded to RGBA); a macOS bundle would take `app-icon.icns` through `cargo-bundle` or an `Info.plist` `CFBundleIconFile`. That is a separate task.
