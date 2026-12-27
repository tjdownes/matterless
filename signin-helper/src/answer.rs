// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Which address is the server's answer to a sign-in: one rule for the window on Linux (`nav`) and the app (`src/sso.rs`, which includes this file).

use url::Url;

/// The one value of `key` in the query (`None` when it is missing or given twice).
pub fn one(u: &Url, key: &str) -> Option<String> {
    let mut all = u.query_pairs().filter(|(k, _)| k == key);
    let v = all.next()?.1.into_owned();
    all.next().is_none().then_some(v)
}

/// The one-time code in `u` (an http or https address), as it came, when `u` is the answer to the sign-in with `token`: the origin of `server`,
/// no user or password, the answer page below the server's subpath `base`, and our token and a code exactly once each.
pub fn code(u: &Url, server: &Url, base: &str, token: &str) -> Option<String> {
    let ours = u.origin() == server.origin()
        && u.username().is_empty()
        && u.password().is_none()
        && u.path() == format!("{base}/login/desktop")
        && one(u, "client_token")? == token;
    if ours { one(u, "server_token") } else { None }
}
