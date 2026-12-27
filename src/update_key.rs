// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The public key that the signature of the update manifest (`latest.json.sig`) is checked against (spec 072, phase 2).
//!
//! **The maintainer replaces the value below** with the public key printed by `cargo run -p update-tool -- keygen <dir>` (the base64 of
//! the 32 raw bytes; the matching private key stays in `<dir>`, offline, and in the CI secret `UPDATE_SIGNING_KEY`; never in git).
//! While it is all zeros (the placeholder) the update check is switched off and says so in the log, in About and in Settings, so a
//! build can never trust a key nobody holds. Rotating the key: see spec 072, "Trust model".
pub const UPDATE_PUBLIC_KEY: &str = "ENpx8DM2EQZX4nJQqMqMrL/0Sngxagt7G5DiKgTMjtw=";
