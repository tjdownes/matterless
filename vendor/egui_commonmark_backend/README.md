# A commonmark viewer for [egui](https://github.com/emilk/egui)

[![Crate](https://img.shields.io/crates/v/egui_commonmark_backend.svg)](https://crates.io/crates/egui_commonmark_backend)

This contains shared code between the crates `egui_commonmark` and `egui_commonmark_macros`.
See [egui_commonmark](https://github.com/lampsitter/egui_commonmark) as a starting point.

## Changed for matterless

Look for "matterless" in `src/`. What is changed and when to drop it: the comment above `[patch.crates-io]` in the app's `Cargo.toml`.
The app sets two hooks in `src/misc.rs`: `BLOCK` (draws a code block itself: formulas) and `HANG` (how far a picture reaches out of its
line, above and below: formulas on the baseline of the text).

## License

Licensed under either of

 * Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
 * MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)

at your option.
