// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Files and pictures: uploads, downloads, and pictures from other sites.

use super::*;

/// Most time to make a connection that `Cancel` cannot end yet.
const CONNECT: Duration = Duration::from_secs(15);
/// Most time for a download of up to `max` bytes, so that one that trickles ends too: ten minutes, and what 256 KB a second need.
pub(super) fn download_secs(max: u64) -> u64 {
    600 + (max >> 18)
}

/// Ends the downloads made for it (`Client::until`) at once, whatever they wait for: also when the server sends nothing.
/// shortcut: a connection that is still being made ends by `CONNECT`; ureq has no handle for it.
#[derive(Default)]
pub struct Cancel {
    on: AtomicBool,
    agent: Mutex<Option<ureq::Agent>>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.on.store(true, Ordering::SeqCst);
        if let Some(a) = self.agent.lock().unwrap_or_else(PoisonError::into_inner).take() {
            a.shutdown();
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }
}

/// Held by whatever wants a download: however it goes (closed, signed out, server switched), the download goes with it.
#[derive(Default)]
pub struct CancelOnDrop(pub Arc<Cancel>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// How far a download is, in bytes. `total` is what the server says, so it may be wrong; 0: it did not say.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

/// Counts what is written.
struct Counted<'a, W>(&'a mut W, &'a AtomicU64);

impl<W: std::io::Write> std::io::Write for Counted<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(b)?;
        self.1.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Resolves names like the system does but keeps only public addresses, and the connection is made to exactly the addresses returned
/// (so there is no gap between "check" and "connect" for DNS rebinding). A name with no public address is "host not found".
#[derive(Debug)]
struct PublicOnly;

impl ureq::unversioned::resolver::Resolver for PublicOnly {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: ureq::unversioned::transport::NextTimeout) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let all = ureq::unversioned::resolver::DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut keep = self.empty();
        for a in all.iter().filter(|a| crate::embeds::public_ip(a.ip())) {
            keep.push(*a);
        }
        if keep.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(keep) }
    }
}

/// A picture fetched straight from the site it is on (the user clicked "Load directly"). No sign-in token or any other header of ours;
/// `https` on port 443 only and a real host name (see `embeds::direct_ok`); only public addresses (`PublicOnly`); no proxy from the
/// environment; no redirects; 8 s; at most `PICTURE.max_bytes` (the picture limits are checked by the decoder).
pub fn direct_image(url: &str) -> R<Vec<u8>> {
    direct_get(url, crate::media::PICTURE.max_bytes)
}

/// The same rules for any small reply from another site (`social` uses it for oEmbed).
pub fn direct_get(url: &str, limit: u64) -> R<Vec<u8>> {
    let url = crate::embeds::direct_ok(url).ok_or("not an address that may be loaded directly")?;
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).max_redirects(0).proxy(None).tls_config(tls).build();
    let agent = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), PublicOnly);
    let mut r = agent.get(url).call()?;
    if !r.status().is_success() {
        return Err(format!("the site answered {}", r.status()).into());
    }
    Ok(r.body_mut().with_config().limit(limit).read_to_vec()?)
}

impl Client {
    /// Upload one file to a channel (the raw-body form of `POST /files`) and return its id. The caller has checked the size. The body is read
    /// from `from` as it is sent, exactly `len` bytes of it.
    pub fn upload(&self, channel: &str, name: &str, from: impl std::io::Read, len: u64) -> R<String> {
        self.upload_as(false, channel, name, from, len)
    }

    /// The same for a bookmark's file (the server keeps those apart from message files).
    pub fn upload_bookmark(&self, channel: &str, name: &str, from: impl std::io::Read, len: u64) -> R<String> {
        self.upload_as(true, channel, name, from, len)
    }

    fn upload_as(&self, bookmark: bool, channel: &str, name: &str, from: impl std::io::Read, len: u64) -> R<String> {
        let mut url = url::Url::parse_with_params(&format!("{}/api/v4/files", self.base), [("channel_id", safe_id(channel)?), ("filename", name)])?;
        if bookmark {
            url.query_pairs_mut().append_pair("bookmark", "true");
        }
        let r = self
            .agent
            .post(url.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", len)
            .send(ureq::SendBody::from_reader(&mut Exactly { from, left: len }))?;
        let v: Value = Self::explain(r)?.body_mut().read_json()?;
        v["file_infos"][0]["id"].as_str().filter(|id| safe_id(id).is_ok()).map(str::to_string).ok_or_else(|| "the server did not accept the file".into())
    }

    /// A user's profile picture, as the server stores it (at most `MAX_AVATAR_BYTES`); the caller decodes it with strict limits.
    pub fn avatar(&self, user: &str) -> R<Vec<u8>> {
        self.bytes(&format!("/users/{}/image", safe_id(user)?), USUAL, crate::media::AVATAR.max_bytes)
    }

    /// Replace my profile picture (`POST /users/{id}/image`, a multipart field called `image`). The caller has checked type and size.
    pub fn set_picture(&self, my_id: &str, bytes: &[u8]) -> R<()> {
        self.send_image(&format!("/users/{}/image", safe_id(my_id)?), None, "picture", bytes).map(drop)
    }

    /// Replace a team's icon (`POST /teams/{id}/image`, the same field). The caller has checked type and size.
    pub fn set_team_icon(&self, team: &str, bytes: &[u8]) -> R<()> {
        self.send_image(&format!("/teams/{}/image", safe_id(team)?), None, "picture", bytes).map(drop)
    }

    /// The server's brand image (`None`: it has none).
    pub fn brand_image(&self) -> R<Option<Vec<u8>>> {
        match self.bytes("/brand/image", USUAL, crate::media::PICTURE.max_bytes) {
            Ok(b) => Ok(Some(b)),
            Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set_brand_image(&self, bytes: &[u8]) -> R<()> {
        self.send_image("/brand/image", None, "picture", bytes).map(drop)
    }

    /// POST a picture as the multipart field `image`, after the JSON field `emoji` when there is one.
    fn send_image(&self, path: &str, emoji: Option<&str>, file: &str, bytes: &[u8]) -> R<ureq::http::Response<ureq::Body>> {
        use std::io::Read;
        const EDGE: &str = "matterless-picture-3f9c1d7a5b8e42f6";
        // sent in three pieces: no second copy of the picture in memory
        let (head, tail) = around_image(EDGE, emoji, file);
        let r = self
            .agent
            .post(format!("{}/api/v4{path}", self.base))
            .config()
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", &format!("multipart/form-data; boundary={EDGE}"))
            .header("Content-Length", head.len() + bytes.len() + tail.len())
            .send(ureq::SendBody::from_reader(&mut head.as_bytes().chain(bytes).chain(tail.as_bytes())))?;
        Self::explain(r)
    }

    /// A team's icon, as the server stores it (at most `MAX_AVATAR_BYTES`); decoded with the avatar limits.
    pub fn team_icon(&self, team: &str) -> R<Vec<u8>> {
        self.bytes(&format!("/teams/{}/image", safe_id(team)?), USUAL, crate::media::AVATAR.max_bytes)
    }

    /// The server's custom emoji (names and ids): pages of `PER_PAGE` sorted by name, at most `MAX_PAGES`. A page that fails after the first
    /// only ends the list early.
    pub fn custom_emojis(&self) -> R<Vec<crate::custom_emoji::Emoji>> {
        use crate::custom_emoji::{MAX_PAGES, PER_PAGE, parse};
        let mut all = vec![];
        for page in 0..MAX_PAGES {
            let v = match self.call("GET", &format!("/emoji?page={page}&per_page={PER_PAGE}&sort=name"), None) {
                Ok(v) => v,
                // custom emoji switched off on the server (501) or no such endpoint: an empty list, not an error
                Err(e) if page == 0 && matches!(status(&e.to_string()), Some(404 | 501)) => return Ok(vec![]),
                Err(e) if page == 0 => return Err(e),
                Err(_) => break,
            };
            all.extend(parse(&v));
            if v.as_array().map_or(0, Vec::len) < PER_PAGE {
                break;
            }
        }
        let mut seen = std::collections::HashSet::new();
        all.retain(|e| seen.insert(e.name.clone()));
        Ok(all)
    }

    /// Add a custom emoji (`POST /emoji`, multipart: the file `image` and the field `emoji` as JSON). `ext` is the picture's kind: the
    /// server reads it from the file name. The caller has checked name, type and size.
    pub fn create_emoji(&self, me: &str, name: &str, ext: &str, bytes: &[u8]) -> R<Value> {
        let emoji = json!({"name": name, "creator_id": safe_id(me)?}).to_string();
        Ok(self.send_image("/emoji", Some(&emoji), &format!("emoji.{ext}"), bytes)?.body_mut().read_json()?)
    }

    pub fn delete_emoji(&self, id: &str) -> R<()> {
        self.call("DELETE", &format!("/emoji/{}", safe_id(id)?), None).map(drop)
    }

    /// The picture of a custom emoji (at most `media::EMOJI.max_bytes`); the caller decodes it with strict limits.
    pub fn emoji_image(&self, id: &str) -> R<Vec<u8>> {
        self.bytes(&format!("/emoji/{}/image", safe_id(id)?), USUAL, crate::media::EMOJI.max_bytes)
    }

    /// The server-made preview (a JPEG, at most 1920 px wide) of an attached image; the caller decodes it with strict limits.
    pub fn file_preview(&self, file: &str) -> R<Vec<u8>> {
        self.bytes(&format!("/files/{}/preview", safe_id(file)?), USUAL, crate::media::PICTURE.max_bytes)
    }

    /// The server-made thumbnail (a JPEG, about 120 x 100) of an attached image.
    pub fn file_thumbnail(&self, file: &str) -> R<Vec<u8>> {
        self.bytes(&format!("/files/{}/thumbnail", safe_id(file)?), USUAL, crate::media::THUMB.max_bytes)
    }

    /// A picture from a link, fetched BY THE SERVER through its image proxy (the other site never sees us); at most `PICTURE.max_bytes`.
    /// A server with the proxy switched off answers with a redirect: reported as an error, never followed, so the token never leaves this server.
    pub fn proxied_image(&self, url: &str) -> R<Vec<u8>> {
        let variants = crate::embeds::proxy_urls(&self.base, url);
        if variants.is_empty() {
            return Err("not a web address".into());
        }
        let mut last: Option<Box<dyn Error>> = None;
        for u in variants {
            match self.proxied_image_at(&u) {
                Ok(b) => return Ok(b),
                // only this exact complaint is worth another way of writing the same request
                Err(e) if e.to_string().contains("cannot be parsed") => {
                    crate::store::debug(|| "image proxy could not parse the request: trying another way to write it".into()); // (no address: it comes from message text)
                    last = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| "the image proxy refused every form of the request".into()))
    }

    fn proxied_image_at(&self, u: &str) -> R<Vec<u8>> {
        // A server whose image proxy is switched off answers with a redirect to the original address: never followed (it would send the
        // sign-in token there, and the other site would see us), reported as its own error so the card can offer a direct load.
        let mut r = self.agent.get(u.to_string()).config().http_status_as_error(false).max_redirects_will_error(false).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        let status = r.status();
        if status.is_redirection() {
            return Err("the server's image proxy is switched off (it answered with a redirect)".into());
        }
        if status.as_u16() == 429 {
            return Err(RateLimited(retry_after(r.headers())).into());
        }
        if !status.is_success() {
            // the server's own words, if it gave any (a JSON {"message": ...} or a short text)
            let body = r.body_mut().with_config().limit(4096).read_to_string().unwrap_or_default();
            let said = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["message"].as_str().map(String::from)).unwrap_or_else(|| body.trim().chars().take(160).collect());
            return Err(crate::clean_to(&format!("the server's image proxy answered {status}{}", if said.is_empty() { String::new() } else { format!(": {said}") }), ERR_MAX).into());
        }
        Ok(r.body_mut().with_config().limit(crate::media::PICTURE.max_bytes).read_to_vec()?)
    }

    /// The same sign-in on connections of its own, which `cancel` ends. What was read then may be cut short without an error: ask `is_on`.
    pub fn until(&self, cancel: &Cancel) -> Client {
        let c = Client { agent: agent(&self.base, self.refused.clone(), Some(CONNECT)), ..self.clone() };
        *cancel.agent.lock().unwrap_or_else(PoisonError::into_inner) = Some(c.agent.clone());
        if cancel.is_on() {
            cancel.cancel(); // it came before there was anything to end
        }
        c
    }

    /// The whole file, at most `max` bytes (a longer one is an error, never a truncated success).
    pub fn file_bytes(&self, file: &str, max: u64) -> R<Vec<u8>> {
        // a big file on a slow link needs more than the usual 30 s
        self.bytes(&format!("/files/{}", safe_id(file)?), Duration::from_secs(120), max)
    }

    /// A link to the file that works without signing in (the server must allow public links).
    pub fn public_link(&self, file: &str) -> R<String> {
        let v: Value = self.get(&format!("/files/{}/link", safe_id(file)?))?;
        v["link"].as_str().and_then(crate::preview::safe_link).ok_or_else(|| "the server did not send a usable link".into())
    }

    /// Stream a whole file into `w`, at most `max` bytes (a longer one is an error, never a truncated success); returns the bytes written.
    pub fn download_to(&self, file: &str, max: u64, w: &mut impl std::io::Write) -> R<u64> {
        self.download_seen(file, max, w, &Progress::default())
    }

    /// `download_to` that can be watched.
    pub fn download_seen(&self, file: &str, max: u64, w: &mut impl std::io::Write, seen: &Progress) -> R<u64> {
        let mut r = self.fetch(&format!("/files/{}", safe_id(file)?), Duration::from_secs(download_secs(max)))?;
        let total = r.body().content_length().unwrap_or(0);
        if total > max {
            return Err(format!("the file is larger than {} MB", max >> 20).into());
        }
        seen.total.store(total, Ordering::Relaxed);
        Ok(std::io::copy(&mut r.body_mut().with_config().limit(max).reader(), &mut Counted(w, &seen.done))?)
    }
}

/// Exactly `left` bytes of a file that may change while it is sent: growth is cut off, and an early end is an error (not a short body
/// the server waits on). Other changes are caught by the caller (`attach::stamp`).
struct Exactly<R> {
    from: R,
    left: u64,
}

impl<R: std::io::Read> std::io::Read for Exactly<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let max = self.left.min(buf.len() as u64) as usize;
        let n = self.from.read(&mut buf[..max])?;
        if n == 0 && max > 0 {
            return Err(std::io::Error::other("the file changed while it was uploading"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// What goes before and after the picture in a `multipart/form-data` body: the field `emoji` if there is one, then the file field `image`.
pub(super) fn around_image(edge: &str, emoji: Option<&str>, file: &str) -> (String, String) {
    let emoji = emoji.map(|e| format!("--{edge}\r\nContent-Disposition: form-data; name=\"emoji\"\r\n\r\n{e}\r\n")).unwrap_or_default();
    (format!("{emoji}--{edge}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{file}\"\r\nContent-Type: application/octet-stream\r\n\r\n"), format!("\r\n--{edge}--\r\n"))
}
