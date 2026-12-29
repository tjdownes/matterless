// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The signed update manifest (spec 072, phase 2): parse it, check its signature, compare versions, allow-list URLs. Pure: no network,
//! no files. The app (`src/update.rs`) and `update-tool` use this same code, so what the tool writes is exactly what the app accepts.
//!
//! **What is signed.** The ed25519 signature covers `DOMAIN` followed by the exact bytes of `latest.json` as published (no
//! canonicalisation, so there is no parser difference to exploit: the bytes checked are the bytes parsed). The signature file
//! `latest.json.sig` holds the base64 of the 64 raw signature bytes. The public key is the base64 of its 32 raw bytes.
//! Order of checks in the app: size caps, signature, parse and validate, freshness, version strictly newer, platform asset.
//! **Room for later releases.** A download whose `os`, `arch` or `kind` is not in this version's lists is skipped, and unknown fields are
//! ignored. Everything else that is not as expected refuses the whole manifest (`docs/releasing.md`, "What a later manifest may add").
//! **Freshness.** The signed `published_at` is the serial: a manifest older than the newest one this copy has seen is refused (a replay).
#![forbid(unsafe_code)]

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use ed25519_dalek::{Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Result<T> = std::result::Result<T, String>;

/// Domain separation: a signature made for anything else with the same key can never pass as a manifest.
const DOMAIN: &[u8] = b"matterless-update-manifest-v1\n";
/// The repository path every download must be under (the releases of this project, nothing else on github.com).
const REPO: &str = "/tjdownes/matterless/releases/";
pub const MANIFEST_MAX: usize = 64 * 1024;
pub const SIG_MAX: usize = 256;
pub const NOTES_MAX: usize = 8000;
pub const ASSET_MAX_BYTES: u64 = 1 << 30;
const ASSETS_MAX: usize = 32;
const SCHEMA: u32 = 1;
/// The systems, processors and kinds of file this version knows, spelled exactly so. Any other text is an unknown one (`known_asset`).
const OSES: [&str; 3] = ["macos", "windows", "linux"];
const ARCHES: [&str; 2] = ["aarch64", "x86_64"];
const KINDS: [&str; 4] = ["dmg", "msi", "appimage", "deb"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Asset {
    /// `std::env::consts::OS` names: macos, windows, linux.
    pub os: String,
    /// `std::env::consts::ARCH` names: aarch64, x86_64.
    pub arch: String,
    /// dmg, msi, appimage or deb.
    pub kind: String,
    pub url: String,
    /// 64 lowercase hex digits.
    pub sha256: String,
    pub size: u64,
}

/// `latest.json`. The field order is the order the tool writes, so its output is the same every time. From `parse_manifest`, `assets` holds
/// only the downloads this version knows, possibly none; inside it, `A` is an `Entry`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest<A = Asset> {
    pub schema: u32,
    pub version: String,
    /// `YYYY-MM-DDTHH:MM:SSZ`, when it was signed. This form sorts by time as plain text, so it is also the serial (`check_fresh`).
    pub published_at: String,
    /// Markdown, at most `NOTES_MAX` characters. Shown as plain text.
    pub release_notes: String,
    pub assets: Vec<A>,
}

/// What the user is offered.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: String,
    pub notes: String,
    pub asset: Asset,
}

/// What a manifest says that is signed, valid and fresh.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The manifest's, whatever it says: the caller keeps it as `Client::seen` for the next check.
    pub published_at: String,
    /// It names a version newer than this copy's. Without an `offer`: one that has no download for this system.
    pub newer: bool,
    pub offer: Option<Offer>,
}

/// Who asks.
pub struct Client<'a> {
    pub version: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    /// The kind of file this copy was installed from, offered before the others of its system; "" when it does not matter.
    pub kind: &'a str,
    /// `published_at` of the newest manifest that got an `Answer` here; anything not in that form counts as none.
    pub seen: &'a str,
    /// The latest `published_at` that is believed: now plus the forgiven difference between two clocks, in the same form.
    pub latest: &'a str,
}

/// Bytes as lowercase hex digits.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The key of a pair made by `keypair`, as base64 of the 32 raw bytes. All zeros is the placeholder the source ships with.
pub fn is_placeholder(public_key: &str) -> bool {
    B64.decode(public_key.trim()).is_ok_and(|k| k.iter().all(|b| *b == 0))
}

fn verifying_key(public_key: &str) -> Result<VerifyingKey> {
    if is_placeholder(public_key) {
        return Err("no update key is set in this build".into());
    }
    let raw: [u8; 32] = B64.decode(public_key.trim()).map_err(|_| "the update key is not base64")?.try_into().map_err(|_| "the update key is not 32 bytes")?;
    VerifyingKey::from_bytes(&raw).map_err(|_| "the update key is not a valid ed25519 key".into())
}

fn message(manifest: &[u8]) -> Vec<u8> {
    [DOMAIN, manifest].concat()
}

/// A key pair from 32 random bytes (the caller supplies them): (private seed, public key), both base64.
pub fn keypair(seed: [u8; 32]) -> (String, String) {
    (B64.encode(seed), B64.encode(SigningKey::from_bytes(&seed).verifying_key().to_bytes()))
}

fn signing_key(private: &str) -> Result<SigningKey> {
    let raw: [u8; 32] = B64.decode(private.trim()).map_err(|_| "the private key is not base64")?.try_into().map_err(|_| "the private key is not 32 bytes")?;
    Ok(SigningKey::from_bytes(&raw))
}

/// The signature file text for `manifest`.
pub fn sign(private: &str, manifest: &[u8]) -> Result<String> {
    use ed25519_dalek::Signer;
    Ok(B64.encode(signing_key(private)?.sign(&message(manifest)).to_bytes()))
}

/// Ok only when `sig` (base64 of 64 bytes, surrounding whitespace allowed) is a strict ed25519 signature of `manifest` by `public_key`.
pub fn verify(public_key: &str, manifest: &[u8], sig: &[u8]) -> Result<()> {
    if manifest.len() > MANIFEST_MAX || sig.len() > SIG_MAX {
        return Err("the update information is too large".into());
    }
    let key = verifying_key(public_key)?;
    let raw: [u8; 64] = B64.decode(sig.trim_ascii()).map_err(|_| "the signature is not base64")?.try_into().map_err(|_| "the signature is not 64 bytes")?;
    key.verify_strict(&message(manifest), &Signature::from_bytes(&raw)).map_err(|_| "the signature does not match".into())
}

/// A strict `MAJOR.MINOR.PATCH` or `MAJOR.MINOR.PATCH-prerelease`: no `v`, no build metadata, no spaces, numbers below a million, 40 bytes at most.
pub fn parse_version(s: &str) -> Result<semver::Version> {
    let v = (s.len() <= 40 && s.is_ascii()).then(|| semver::Version::parse(s).ok()).flatten().ok_or("not a version number")?;
    if !v.build.is_empty() || [v.major, v.minor, v.patch].iter().any(|n| *n >= 1_000_000) {
        return Err("not a version number".into());
    }
    Ok(v)
}

/// `candidate` is strictly newer than `current` (never equal, never older). A pre-release is only offered to a pre-release.
pub fn is_newer(current: &str, candidate: &str) -> Result<bool> {
    let (cur, new) = (parse_version(current)?, parse_version(candidate)?);
    Ok(new > cur && (new.pre.is_empty() || !cur.pre.is_empty()))
}

/// A download address inside the manifest: `https://github.com/tjdownes/matterless/releases/download/v<version>/<file>`, written in
/// exactly this canonical form (no port, login, query, fragment, encoding or `..`), so a signed manifest cannot point at another
/// release or another place.
pub fn download_url_ok(url: &str, version: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else { return false };
    let dir = format!("{REPO}download/v{version}/");
    let file = u.path().strip_prefix(&dir).unwrap_or("");
    u.as_str() == url && u.scheme() == "https" && u.host_str() == Some("github.com") && u.username().is_empty() && u.password().is_none() && u.port().is_none() && u.query().is_none() && u.fragment().is_none()
        && !file.is_empty() && !file.contains(['/', '%', '\\']) && file != "." && file != ".."
}

/// A place a request for the manifest, or a download, may be redirected to: https without a login or port, and either this
/// project's releases on github.com or the host GitHub serves release files from.
pub fn redirect_ok(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else { return false };
    let host_ok = match u.host_str() {
        Some("github.com") => u.path().starts_with(REPO) && !u.path().contains("/../"),
        Some("objects.githubusercontent.com" | "release-assets.githubusercontent.com") => true,
        _ => false,
    };
    host_ok && u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.port().is_none() && u.fragment().is_none()
}

fn shape(s: &str, pattern: &[u8]) -> bool {
    s.len() == pattern.len() && s.bytes().zip(pattern).all(|(b, p)| if *p == b'd' { b.is_ascii_digit() } else { b == *p })
}

fn is_time(s: &str) -> bool {
    shape(s, b"dddd-dd-ddTdd:dd:ddZ")
}

/// What `evaluate` says of a manifest older than `Client::seen`: a replay, or what is left after a release was withdrawn.
pub const OLDER: &str = "the update information is older than what this copy has already seen";

/// Not older than one already seen (an old signed manifest served again would hide a newer release or offer one with known holes), and
/// not from the future (it would make every later manifest look old). So the date to remember is always one the signer wrote, at most a day
/// ahead of this clock. A clock that is far ahead changes nothing by itself: only a manifest with a wrong date of its own could then be
/// remembered, and later ones be refused until that date.
fn check_fresh(published_at: &str, seen: &str, latest: &str) -> Result<()> {
    if published_at > latest {
        return Err("the update information is dated in the future (is this computer's clock right?)".into());
    }
    if is_time(seen) && published_at < seen {
        return Err(OLDER.into());
    }
    Ok(())
}

/// A download as listed, before anything is known of it: only its three names must be there, as text.
#[derive(Deserialize)]
struct Entry {
    os: String,
    arch: String,
    kind: String,
    #[serde(default)]
    url: Value,
    #[serde(default)]
    sha256: Value,
    #[serde(default)]
    size: Value,
}

const BAD_ENTRY: &str = "a download entry in the update information is not valid";

/// None for a download of a system, processor or kind of file that only a later version knows, whatever else it says.
fn known_asset(e: Entry) -> Result<Option<Asset>> {
    if !OSES.contains(&e.os.as_str()) || !ARCHES.contains(&e.arch.as_str()) || !KINDS.contains(&e.kind.as_str()) {
        return Ok(None);
    }
    let (Value::String(url), Value::String(sha256), Some(size)) = (e.url, e.sha256, e.size.as_u64()) else { return Err(BAD_ENTRY.into()) };
    Ok(Some(Asset { os: e.os, arch: e.arch, kind: e.kind, url, sha256, size }))
}

fn check_asset(a: &Asset, version: &str) -> Result<()> {
    let hash = a.sha256.len() == 64 && a.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !hash || a.size == 0 || a.size > ASSET_MAX_BYTES || !download_url_ok(&a.url, version) {
        return Err(BAD_ENTRY.into());
    }
    Ok(())
}

/// The manifest, after every field is checked, without the downloads this version does not know. Call `verify` on the same bytes first.
pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest> {
    if bytes.len() > MANIFEST_MAX {
        return Err("the update information is too large".into());
    }
    let m: Manifest<Entry> = serde_json::from_slice(bytes).map_err(|e| format!("the update information cannot be read: {e}"))?;
    parse_version(&m.version)?;
    if m.schema != SCHEMA || !is_time(&m.published_at) {
        return Err("the update information is not in a form this version understands".into());
    }
    if m.release_notes.chars().count() > NOTES_MAX || m.assets.is_empty() || m.assets.len() > ASSETS_MAX {
        return Err("the update information is not in a form this version understands".into());
    }
    let mut assets: Vec<Asset> = Vec::new();
    for e in m.assets {
        let Some(a) = known_asset(e)? else { continue };
        check_asset(&a, &m.version)?;
        if assets.iter().any(|b| (&b.os, &b.arch, &b.kind) == (&a.os, &a.arch, &a.kind)) {
            return Err("the update information lists a download twice".into());
        }
        assets.push(a);
    }
    Ok(Manifest { schema: m.schema, version: m.version, published_at: m.published_at, release_notes: m.release_notes, assets })
}

/// The download for this system: of kind `prefer`, else the first kind in the order a user of that system expects.
pub fn select<'a>(m: &'a Manifest, os: &str, arch: &str, prefer: &str) -> Option<&'a Asset> {
    let kinds: &[&str] = match os {
        "macos" => &["dmg"],
        "windows" => &["msi"],
        "linux" => &["appimage", "deb"],
        _ => &[],
    };
    std::iter::once(&prefer).chain(kinds).find_map(|k| m.assets.iter().find(|a| a.os == os && a.arch == arch && a.kind == *k))
}

/// The whole decision: signature, parse, fresh, newer than this copy, an asset for this system.
pub fn evaluate(public_key: &str, manifest: &[u8], sig: &[u8], me: &Client) -> Result<Answer> {
    verify(public_key, manifest, sig)?;
    let m = parse_manifest(manifest)?;
    check_fresh(&m.published_at, me.seen, me.latest)?;
    let newer = is_newer(me.version, &m.version)?;
    // a newer version with no download for this system is not offered (and is not an error: a failure would be retried every hour)
    let asset = select(&m, me.os, me.arch, me.kind).filter(|_| newer).cloned();
    Ok(Answer { published_at: m.published_at, newer, offer: asset.map(|asset| Offer { version: m.version, notes: m.release_notes, asset }) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> (String, String) {
        keypair([7; 32])
    }

    fn asset(v: &str, os: &str, arch: &str, kind: &str) -> Asset {
        Asset { os: os.into(), arch: arch.into(), kind: kind.into(), url: format!("https://github.com/tjdownes/matterless/releases/download/v{v}/matterless-{v}-{arch}.{kind}"), sha256: "ab".repeat(32), size: 1234 }
    }

    fn manifest(v: &str) -> Manifest {
        Manifest { schema: 1, version: v.into(), published_at: "2026-12-21T10:00:00Z".into(), release_notes: "Fixes.".into(), assets: vec![asset(v, "macos", "aarch64", "dmg"), asset(v, "linux", "x86_64", "appimage")] }
    }

    fn bytes(m: &Manifest) -> Vec<u8> {
        serde_json::to_vec_pretty(m).unwrap()
    }

    fn signed(m: &Manifest) -> (Vec<u8>, String) {
        let b = bytes(m);
        let s = sign(&keys().0, &b).unwrap();
        (b, s)
    }

    const ME: Client = Client { version: "0.4.0", os: "macos", arch: "aarch64", kind: "", seen: "", latest: "2026-12-22T10:00:00Z" };

    fn offer(m: &[u8], sig: &str, current: &str) -> Result<Option<Offer>> {
        evaluate(&keys().1, m, sig.as_bytes(), &Client { version: current, ..ME }).map(|a| a.offer)
    }

    #[test]
    fn a_signed_newer_manifest_is_offered_with_the_platform_asset() {
        let (b, s) = signed(&manifest("0.5.0"));
        let o = offer(&b, &s, "0.4.0").unwrap().unwrap();
        assert_eq!((o.version.as_str(), o.asset.kind.as_str(), o.notes.as_str()), ("0.5.0", "dmg", "Fixes."));
        assert_eq!(evaluate(&keys().1, &b, format!("  {s}\n").as_bytes(), &Client { os: "linux", arch: "x86_64", ..ME }).unwrap().offer.unwrap().asset.kind, "appimage");
        assert_eq!(evaluate(&keys().1, &b, s.as_bytes(), &Client { os: "windows", arch: "x86_64", ..ME }).unwrap(), Answer { published_at: "2026-12-21T10:00:00Z".into(), newer: true, offer: None }); // newer, but nothing for Windows
    }

    #[test]
    fn nothing_is_offered_for_the_same_or_an_older_version() {
        for v in ["0.4.0", "0.3.9"] {
            let (b, s) = signed(&manifest(v));
            assert_eq!(offer(&b, &s, "0.4.0").unwrap(), None, "{v}");
        }
    }

    #[test]
    fn a_replayed_or_future_manifest_is_refused_whatever_its_version() {
        let at = |v: &str, t: &str| signed(&Manifest { published_at: t.into(), ..manifest(v) });
        let check = |(b, s): &(Vec<u8>, String), seen: &str| evaluate(&keys().1, b, s.as_bytes(), &Client { seen, ..ME }).map(|a| a.offer);
        let (old, new) = (at("0.5.0", "2026-12-20T10:00:00Z"), at("0.6.0", "2026-12-21T10:00:00Z"));
        let seen = "2026-12-21T10:00:00Z".to_string(); // of `new`
        // the older one is signed and newer than the running 0.4.0, and still refused once the newer one was seen
        assert!(check(&old, "").unwrap().is_some() && check(&old, &seen).unwrap_err().contains("older"));
        assert!(check(&at("0.4.0", "2026-12-20T10:00:00Z"), &seen).is_err(), "nor does it say 'up to date'");
        assert!(check(&new, &seen).unwrap().is_some(), "the same one again is fine");
        // one second older; and a config value that is not a time is no serial
        assert!(check(&at("0.7.0", "2026-12-21T09:59:59Z"), &seen).is_err());
        for junk in ["zzz", "9999", "2026-12-21", "\u{ff12}026-12-21T10:00:00Z"] {
            assert!(check(&old, junk).unwrap().is_some(), "{junk}");
        }
        // the future: up to the forgiven difference
        assert!(check(&at("0.6.0", ME.latest), "").unwrap().is_some());
        for t in ["2026-12-22T10:00:01Z", "2027-01-01T00:00:00Z", "2026-99-99T99:99:99Z"] {
            assert!(check(&at("0.6.0", t), "").unwrap_err().contains("future"), "{t}");
        }
        // the date is covered by the signature
        let b = String::from_utf8(old.0.clone()).unwrap().replace("2026-12-20", "2026-12-21");
        assert!(check(&(b.into_bytes(), old.1.clone()), &seen).unwrap_err().contains("signature"));
    }

    /// Release 0.7.0 was withdrawn. What was signed after it offers nothing here, and still ends it.
    #[test]
    fn a_withdrawn_release_is_not_offered_again_after_any_newer_manifest() {
        let ask = |m: &Manifest, seen: &str| {
            let (b, s) = signed(m);
            evaluate(&keys().1, &b, s.as_bytes(), &Client { version: "0.6.0", seen, ..ME })
        };
        let withdrawn = Manifest { published_at: "2026-12-20T10:00:00Z".into(), ..manifest("0.7.0") };
        let first = ask(&withdrawn, "").unwrap();
        assert!(first.newer && first.offer.is_some());
        let signed_again = manifest("0.6.0");
        let not_here = Manifest { assets: vec![asset("0.8.0", "macos", "aarch64", "pkg")], ..manifest("0.8.0") };
        for (later, newer) in [(signed_again, false), (not_here, true)] {
            let a = ask(&later, &first.published_at).unwrap();
            assert_eq!(a, Answer { published_at: "2026-12-21T10:00:00Z".into(), newer, offer: None });
            assert_eq!(ask(&withdrawn, &a.published_at).unwrap_err(), OLDER);
        }
    }

    #[test]
    fn a_wrong_clock_is_never_what_is_remembered() {
        let ask = |t: &str, seen: &str, latest: &str| {
            let (b, s) = signed(&Manifest { published_at: t.into(), ..manifest("0.7.0") });
            evaluate(&keys().1, &b, s.as_bytes(), &Client { seen, latest, ..ME }).map(|a| a.published_at)
        };
        // a clock ten years ahead, then put right: the next manifest is believed
        let seen = ask("2026-12-21T10:00:00Z", "", "2036-12-22T10:00:00Z").unwrap();
        assert_eq!(seen, "2026-12-21T10:00:00Z");
        assert!(ask("2026-12-22T09:00:00Z", &seen, ME.latest).is_ok());
        // a clock ten years behind: nothing is believed until it is right, neither a new manifest nor a replayed old one
        assert!(ask("2026-12-22T09:00:00Z", &seen, "2016-12-22T10:00:00Z").unwrap_err().contains("future"));
        assert_eq!(ask("2016-01-01T00:00:00Z", &seen, "2016-12-22T10:00:00Z").unwrap_err(), OLDER);
        // a manifest dated ten years ahead by its signer is not remembered with a right clock
        assert!(ask("2036-01-01T00:00:00Z", &seen, ME.latest).unwrap_err().contains("future"));
    }

    #[test]
    fn a_manifest_cut_anywhere_is_refused() {
        let (b, s) = signed(&manifest("0.5.0"));
        for n in 0..b.len() {
            assert!(offer(&b[..n], &s, "0.4.0").is_err() && parse_manifest(&b[..n]).is_err(), "{n}");
        }
    }

    #[test]
    fn the_manifest_output_is_deterministic() {
        assert_eq!(bytes(&manifest("1.0.0")), bytes(&manifest("1.0.0")));
        assert!(String::from_utf8(bytes(&manifest("1.0.0"))).unwrap().starts_with("{\n  \"schema\": 1,\n  \"version\": \"1.0.0\""));
    }

    #[test]
    fn a_wrong_or_missing_signature_fails() {
        let (b, s) = signed(&manifest("0.5.0"));
        let other = sign(&keypair([8; 32]).0, &b).unwrap();
        for bad in [other.as_str(), "", "not base64!!", &s[..s.len() - 4], &format!("{s}{s}"), &"A".repeat(300)] {
            assert!(offer(&b, bad, "0.4.0").is_err(), "{bad}");
        }
        // a flipped bit in the signature
        let mut raw = B64.decode(&s).unwrap();
        raw[10] ^= 1;
        assert!(offer(&b, &B64.encode(raw), "0.4.0").is_err());
    }

    #[test]
    fn a_signature_over_other_bytes_fails() {
        let (b, s) = signed(&manifest("0.5.0"));
        let (b2, _) = signed(&manifest("0.6.0"));
        assert!(offer(&b2, &s, "0.4.0").is_err());
        let mut tampered = b.clone();
        tampered.push(b'\n'); // even whitespace changes the bytes
        assert!(offer(&tampered, &s, "0.4.0").is_err());
        // the signature of the bare bytes (no domain prefix) is not accepted
        use ed25519_dalek::Signer;
        let bare = B64.encode(signing_key(&keys().0).unwrap().sign(&b).to_bytes());
        assert!(offer(&b, &bare, "0.4.0").is_err());
    }

    #[test]
    fn the_placeholder_or_a_bad_key_never_verifies() {
        let (b, s) = signed(&manifest("0.5.0"));
        let zero = B64.encode([0u8; 32]);
        assert!(is_placeholder(&zero) && !is_placeholder(&keys().1));
        for k in [zero.as_str(), "", "AAAA", "!!!", &B64.encode([1u8; 31]), &B64.encode([1u8; 33])] {
            assert!(verify(k, &b, s.as_bytes()).is_err(), "{k}");
        }
        // an all-zero signature under the (weak) identity-like key must not verify either
        assert!(verify(&B64.encode([1u8; 32]), &b, B64.encode([0u8; 64]).as_bytes()).is_err());
    }

    #[test]
    fn size_caps_apply_before_anything_else() {
        let big = vec![b' '; MANIFEST_MAX + 1];
        assert!(verify(&keys().1, &big, b"x").is_err() && parse_manifest(&big).is_err());
        let mut m = manifest("0.5.0");
        m.release_notes = "x".repeat(NOTES_MAX + 1);
        assert!(parse_manifest(&bytes(&m)).is_err());
        m.release_notes = "é".repeat(NOTES_MAX); // characters, not bytes
        assert!(parse_manifest(&bytes(&m)).is_ok());
    }

    #[test]
    fn versions_are_strict() {
        for ok in ["0.4.0", "1.2.3", "10.20.30", "1.0.0-rc.1", "0.5.0-beta", "999999.0.0"] {
            assert!(parse_version(ok).is_ok(), "{ok}");
        }
        let long = format!("1.0.0-{}", "a".repeat(40));
        for bad in ["", "1", "1.2", "v1.2.3", "1.2.3.4", " 1.2.3", "1.2.3 ", "01.2.3", "1.02.3", "1.2.3+build", "1.2.3-", "1.2.3-01", "1.2.-3", "-1.2.3", "1.2.x",
            "99999999999999999999.0.0", "1000000.0.0", "0.1000000.0", "１.２.３", "1.2.3-é", "1.2.3\n", "1.2.3\0", &long] {
            assert!(parse_version(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn newer_means_strictly_newer_and_prereleases_stay_with_prerelease_users() {
        assert!(is_newer("0.4.0", "0.4.1").unwrap() && is_newer("0.4.9", "0.10.0").unwrap() && is_newer("0.9.9", "1.0.0").unwrap());
        assert!(!is_newer("0.4.0", "0.4.0").unwrap() && !is_newer("0.4.1", "0.4.0").unwrap() && !is_newer("1.0.0", "0.99.99").unwrap());
        assert!(!is_newer("0.4.0", "0.5.0-rc.1").unwrap()); // a stable user is not offered a release candidate
        assert!(is_newer("0.5.0-rc.1", "0.5.0-rc.2").unwrap() && is_newer("0.5.0-rc.1", "0.5.0").unwrap() && is_newer("0.5.0-rc.2", "0.5.0-rc.10").unwrap());
        assert!(!is_newer("0.5.0", "0.5.0-rc.1").unwrap()); // a release is never replaced by its own candidate
        assert!(is_newer("0.4.0", "garbage").is_err() && is_newer("garbage", "0.5.0").is_err());
    }

    #[test]
    fn download_addresses_are_the_canonical_release_url_only() {
        let ok = "https://github.com/tjdownes/matterless/releases/download/v0.5.0/matterless-0.5.0-arm64.dmg";
        assert!(download_url_ok(ok, "0.5.0"));
        assert!(!download_url_ok(ok, "0.5.1")); // another release
        for bad in [
            "http://github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://github.com.evil.example/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://evil.example/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://user@github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://github.com@evil.example/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://user:pw@github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://github.com:8443/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://github.com:443/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://GitHub.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg?x=1",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg#f",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/../../../../evil/x",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/%2e%2e/x",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/a%2Fb",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/sub/a.dmg",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/\\a.dmg",
            "https://github.com/tjdownes/matterless-evil/releases/download/v0.5.0/a.dmg",
            "https://github.com/other/matterless/releases/download/v0.5.0/a.dmg",
            "https://github.com/tjdownes/matterless/archive/v0.5.0.zip",
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg\n",
            "https://github.com/tj\tdownes/matterless/releases/download/v0.5.0/a.dmg",
            "https://objects.githubusercontent.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "ftp://github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "//github.com/tjdownes/matterless/releases/download/v0.5.0/a.dmg",
            "",
        ] {
            assert!(!download_url_ok(bad, "0.5.0"), "{bad:?}");
        }
    }

    #[test]
    fn redirects_may_only_go_to_github_release_hosts() {
        for ok in [
            "https://github.com/tjdownes/matterless/releases/download/v0.5.0/latest.json",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/1/2?X-Amz-Signature=abc",
            "https://release-assets.githubusercontent.com/github-production-release-asset/53631945/b6232573?sp=r",
        ] {
            assert!(redirect_ok(ok), "{ok}");
        }
        for bad in [
            "http://release-assets.githubusercontent.com/x",
            "https://evil.example/x",
            "https://github.com/evil/repo/releases/download/v1/x",
            "https://github.com/tjdownes/matterless/releases/../../../evil/x",
            "https://user@release-assets.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com:444/x",
            "https://githubusercontent.com/x",
            "https://evil.release-assets.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com.evil.example/x",
            "https://raw.githubusercontent.com/tjdownes/matterless/main/latest.json",
            "file:///etc/passwd",
            "/relative/path",
            "",
        ] {
            assert!(!redirect_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn hostile_manifests_are_refused() {
        let good = manifest("0.5.0");
        assert!(parse_manifest(&bytes(&good)).is_ok());
        let edit = |f: &dyn Fn(&mut Manifest)| {
            let mut m = good.clone();
            f(&mut m);
            bytes(&m)
        };
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("schema", edit(&|m| m.schema = 2)),
            ("version", edit(&|m| m.version = "5".into())),
            ("version url", edit(&|m| m.version = "0.5.1".into())), // assets still name 0.5.0
            ("date", edit(&|m| m.published_at = "yesterday".into())),
            ("no assets", edit(&|m| m.assets.clear())),
            ("too many assets", edit(&|m| m.assets = (0..40).map(|i| Asset { url: format!("https://github.com/tjdownes/matterless/releases/download/v0.5.0/f{i}.deb"), ..asset("0.5.0", "linux", "x86_64", "deb") }).collect())),
            ("duplicate", edit(&|m| m.assets.push(m.assets[0].clone()))),
            ("hash upper", edit(&|m| m.assets[0].sha256 = "AB".repeat(32))),
            ("hash short", edit(&|m| m.assets[0].sha256 = "ab".repeat(31))),
            ("size 0", edit(&|m| m.assets[0].size = 0)),
            ("size huge", edit(&|m| m.assets[0].size = ASSET_MAX_BYTES + 1)),
            ("url host", edit(&|m| m.assets[0].url = "https://evil.example/x.dmg".into())),
            ("url http", edit(&|m| m.assets[0].url = m.assets[0].url.replace("https", "http"))),
            ("truncated", bytes(&good)[..40].to_vec()),
            ("empty", vec![]),
            ("not json", b"hello".to_vec()),
            ("null", b"null".to_vec()),
            ("array", b"[]".to_vec()),
            ("trailing", [bytes(&good), b" {}".to_vec()].concat()),
            ("duplicate field", String::from_utf8(bytes(&good)).unwrap().replacen("\"version\": \"0.5.0\",", "\"version\": \"0.5.0\", \"version\": \"0.9.0\",", 1).into_bytes()),
            ("huge number", String::from_utf8(bytes(&good)).unwrap().replace("\"size\": 1234", "\"size\": 123456789012345678901234567890").into_bytes()),
            ("negative size", String::from_utf8(bytes(&good)).unwrap().replace("\"size\": 1234", "\"size\": -1").into_bytes()),
            ("deep nesting", format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)).into_bytes()),
            ("unicode version", edit(&|m| m.version = "０.5.0".into())),
        ];
        for (name, b) in cases {
            assert!(parse_manifest(&b).is_err(), "{name} was accepted");
        }
        // extra fields are ignored (signed data): one of a newer tool, or the `min_version` older tools could write
        let with_extra = String::from_utf8(bytes(&good)).unwrap().replacen('{', "{\"note\": \"hi\", \"min_version\": \"0.4.0\",", 1);
        assert!(parse_manifest(with_extra.as_bytes()).is_ok());
    }

    /// `manifest("0.7.0")` (its first download is this system's) with `extra`, a list of JSON entries, put before its own downloads.
    fn with_entries(extra: &str) -> Vec<u8> {
        String::from_utf8(bytes(&manifest("0.7.0"))).unwrap().replacen("\"assets\": [", &format!("\"assets\": [{extra},"), 1).into_bytes()
    }

    fn signed_offer(b: &[u8]) -> Result<Option<Offer>> {
        offer(b, &sign(&keys().0, b).unwrap(), "0.6.0")
    }

    #[test]
    fn a_download_of_an_unknown_system_processor_or_kind_is_skipped() {
        let entry = |os, arch, kind| serde_json::to_string(&asset("0.7.0", os, arch, kind)).unwrap();
        let mine = Some(asset("0.7.0", "macos", "aarch64", "dmg"));
        for unknown in [
            entry("linux", "x86_64", "rpm"),
            entry("macos", "aarch64", "pkg"),
            entry("macos", "aarch64", "DMG"), // the lists are exact
            entry("macos", "aarch64", ""),
            entry("freebsd", "x86_64", "deb"),
            entry("macos", "universal", "dmg"),
            entry("linux", "riscv64", "deb"),
            [entry("linux", "x86_64", "rpm"), entry("linux", "x86_64", "rpm")].join(","), // no rule of ours holds for them, "twice" neither
            // whatever else such an entry says or leaves out
            r#"{"os": "macos", "arch": "aarch64", "kind": "store", "url": "https://evil.example/x.dmg", "sha256": 5, "size": -1}"#.into(),
            r#"{"os": "macos", "arch": "aarch64", "kind": "store"}"#.into(),
        ] {
            let b = with_entries(&unknown);
            assert_eq!(signed_offer(&b).unwrap().map(|o| o.asset), mine, "{unknown}");
            assert_eq!(parse_manifest(&b).unwrap(), manifest("0.7.0"), "nothing of it is kept: {unknown}");
        }
    }

    #[test]
    fn a_known_download_with_a_bad_value_still_refuses_the_whole_manifest() {
        let good = serde_json::to_string(&asset("0.7.0", "windows", "x86_64", "msi")).unwrap(); // not this system's: that is no excuse
        assert!(signed_offer(&with_entries(&good)).unwrap().is_some());
        for (from, to) in [
            ("https://github.com/", "https://evil.example/"),
            ("/v0.7.0/", "/v0.6.9/"),
            ("abab", "ABAB"),
            ("abab", "ab"),
            ("\"size\":1234", "\"size\":0"),
            ("\"size\":1234", "\"size\":\"1234\""),
            (",\"size\":1234", ""),
            ("\"size\":1234", "\"size\":1234,\"url\":\"https://evil.example/x.msi\""), // a field twice
            // what cannot be told to be unknown
            ("\"kind\":\"msi\",", ""),
            ("\"kind\":\"msi\"", "\"kind\":null"),
            ("\"kind\":\"msi\"", "\"kind\":\"msi\",\"kind\":\"rpm\""),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            assert!(signed_offer(&with_entries(&bad)).is_err(), "{bad}");
        }
        for bad in ["null", "5", "[]", "{}"] {
            assert!(signed_offer(&with_entries(bad)).is_err(), "{bad}");
        }
        // a known one twice, with an unknown one between
        let twice = format!("{good},{},{good}", good.replace("\"msi\"", "\"msix\""));
        assert!(signed_offer(&with_entries(&twice)).unwrap_err().contains("twice"));
    }

    #[test]
    fn a_field_given_twice_is_refused_however_it_is_spelled() {
        let good = serde_json::to_string(&asset("0.7.0", "windows", "x86_64", "msi")).unwrap();
        for twice in [r#""os":"linux""#, r#""\u006fs":"linux""#, r#""arch":"aarch64""#, r#""kind":"rpm""#, r#""url":"x""#, r#""ur\u006c":"x""#, r#""sha256":"x""#, r#""size":1"#] {
            for bad in [good.replacen('{', &format!("{{{twice},"), 1), good.replace('}', &format!(",{twice}}}"))] {
                assert!(signed_offer(&with_entries(&bad)).unwrap_err().contains("duplicate field"), "{bad}");
            }
        }
    }

    #[test]
    fn a_manifest_of_unknown_downloads_only_offers_nothing_and_unknown_ones_count_for_the_limit() {
        let unknown = |n| Manifest { assets: vec![asset("0.7.0", "linux", "x86_64", "rpm"); n], ..manifest("0.7.0") };
        assert_eq!(signed_offer(&bytes(&unknown(ASSETS_MAX))).unwrap(), None);
        assert!(signed_offer(&bytes(&unknown(ASSETS_MAX + 1))).is_err());
        // the other rules hold for it as for any manifest
        assert!(signed_offer(&bytes(&Manifest { published_at: "2027-01-01T00:00:00Z".into(), ..unknown(1) })).is_err());
        assert!(signed_offer(&bytes(&Manifest { schema: 2, ..unknown(1) })).is_err());
        assert!(offer(&bytes(&unknown(1)), "", "0.6.0").unwrap_err().contains("signature"));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let b = String::from_utf8(bytes(&manifest("0.7.0"))).unwrap().replacen('{', "{\"channel\": {\"name\": [1]},", 1).replace("\"os\":", "\"min_os\": \"14.0\", \"os\":");
        assert_eq!(b.matches("min_os").count(), 2);
        assert_eq!(parse_manifest(b.as_bytes()).unwrap(), manifest("0.7.0"));
        assert!(signed_offer(b.as_bytes()).unwrap().is_some());
    }

    #[test]
    fn a_valid_signature_over_a_bad_manifest_is_still_refused() {
        let mut m = manifest("0.5.0");
        m.assets[0].url = "https://evil.example/x.dmg".into();
        let (b, s) = signed(&m);
        assert!(verify(&keys().1, &b, s.as_bytes()).is_ok());
        assert!(offer(&b, &s, "0.4.0").is_err());
    }

    #[test]
    fn platform_selection_follows_the_system() {
        let mut m = manifest("0.5.0");
        m.assets.push(asset("0.5.0", "linux", "x86_64", "deb"));
        m.assets.push(asset("0.5.0", "windows", "x86_64", "msi"));
        let kind = |os, arch, prefer| select(&m, os, arch, prefer).map(|a| a.kind.as_str());
        assert_eq!(kind("linux", "x86_64", ""), Some("appimage")); // AppImage before .deb
        assert_eq!(kind("linux", "x86_64", "deb"), Some("deb")); // a copy the .deb installed
        assert_eq!(kind("windows", "x86_64", ""), Some("msi"));
        assert_eq!(kind("macos", "aarch64", "deb"), Some("dmg")); // never another system's file
        for (os, arch) in [("macos", "x86_64"), ("linux", "aarch64"), ("freebsd", "x86_64")] {
            assert_eq!(kind(os, arch, "deb"), None);
        }
    }

    #[test]
    fn keys_round_trip_and_the_signature_file_is_base64_of_64_bytes() {
        let (private, public) = keypair([9; 32]);
        assert_eq!(B64.decode(&public).unwrap().len(), 32);
        let s = sign(&private, b"x").unwrap();
        assert_eq!(B64.decode(&s).unwrap().len(), 64);
        assert!(verify(&public, b"x", s.as_bytes()).is_ok() && verify(&public, b"y", s.as_bytes()).is_err());
        assert!(sign("short", b"x").is_err());
    }
}
