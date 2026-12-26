// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Download an offered update and check it against the signed size and sha256 (spec 072, bead mtl-6w3h). `Verified` can only be made
//! here, so the install step (`update_install`) gets a file that matched at download time; the same user's programs can change it
//! afterwards, so it calls `recheck` right before use. Nothing here installs or runs anything.

use crate::update::{Step, agent, follow, open};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use update_core::{ASSET_MAX_BYTES, Asset, Offer};

/// For each request (every redirect starts its own).
// shortcut: a cancel is seen between reads, so a server that stalls holds a pool thread this long, and a link too slow for it fails.
const TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Folders of ours in the temp folder (`update_install::startup` sweeps old ones).
pub(crate) const TEMP: &str = "matterless-update-";
const NOT_VERIFIED: &str = "the downloaded update does not match its signed size and checksum";

/// A downloaded file whose size and sha256 matched the offer. It is alone in a new owner-only folder; whoever installs it removes both.
/// Owner-only is enforced on Unix; elsewhere it is as private as the temp folder.
#[derive(Debug)]
pub struct Verified {
    path: PathBuf,
}

impl Verified {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Remove the file and its folder.
    pub fn remove(self) {
        let _ = fs::remove_file(&self.path);
        if let Some(dir) = self.path.parent() {
            let _ = fs::remove_dir(dir);
        }
    }

    /// A file in the new folder `dir`, as if it had just been downloaded.
    #[cfg(test)]
    pub(crate) fn for_test(dir: &Path, bytes: &[u8]) -> Self {
        fs::create_dir(dir).unwrap();
        let path = dir.join("update");
        fs::write(&path, bytes).unwrap();
        Verified { path }
    }
}

/// The file at `path` still has the signed size and sha256.
pub fn recheck(path: &Path, asset: &Asset) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|_| NOT_VERIFIED)?;
    let (len, sha256) = hash_to(file, asset.size, &mut std::io::sink(), &AtomicBool::new(false))?;
    if len == asset.size && sha256 == asset.sha256 { Ok(()) } else { Err(NOT_VERIFIED.into()) }
}

/// Copy at most one byte more than `size` into `to`; the number of bytes and their sha256.
fn hash_to(from: impl Read, size: u64, to: &mut impl Write, cancel: &AtomicBool) -> Result<(u64, String), String> {
    let (mut from, mut hash, mut len, mut buf) = (from.take(size.saturating_add(1)), Sha256::new(), 0u64, vec![0u8; 64 * 1024]);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err("the update download was cut off".into()),
        };
        hash.update(&buf[..n]);
        to.write_all(&buf[..n]).map_err(|e| format!("cannot save the update: {e}"))?;
        len += n as u64;
    }
    Ok((len, hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

/// Fetch the offer's file into a new private folder under the temp folder. `offer` must come from `update::check` (signature verified).
/// A failed download removes what it wrote; quitting mid-download does not.
pub fn download(offer: &Offer, cancel: &AtomicBool) -> Result<Verified, String> {
    if cfg!(test) {
        return Err("a test run downloads no update".into());
    }
    let agent = agent(TIMEOUT);
    download_with(offer, &std::env::temp_dir(), cancel, |url| {
        Ok(match open(&agent, url)? {
            Step::Body(b) => Step::Body(b.into_reader()),
            Step::Redirect(to) => Step::Redirect(to),
        })
    })
}

fn download_with<R: Read>(offer: &Offer, parent: &Path, cancel: &AtomicBool, get: impl FnMut(&str) -> Result<Step<R>, String>) -> Result<Verified, String> {
    // the first address must be this release's own file; `follow` then only allows GitHub's release hosts
    if !update_core::download_url_ok(&offer.asset.url, &offer.version) {
        return Err("the update download address is not allowed".into());
    }
    save(follow(&offer.asset.url, get)?, &offer.asset, parent, cancel)
}

/// Stream `from` to disk, never more than one byte past the signed size, and keep it only if size and sha256 both match.
fn save(from: impl Read, asset: &Asset, parent: &Path, cancel: &AtomicBool) -> Result<Verified, String> {
    // the name is ours: nothing from the manifest or the server becomes part of a path
    let name = match asset.kind.as_str() {
        "dmg" => "update.dmg",
        "msi" => "update.msi",
        "appimage" => "update.AppImage",
        "deb" => "update.deb",
        _ => return Err("this kind of update is not known".into()),
    };
    if asset.size == 0 || asset.size > ASSET_MAX_BYTES {
        return Err(NOT_VERIFIED.into());
    }
    let dir = private_dir(parent, TEMP).map_err(|e| format!("cannot make a folder for the update: {e}"))?;
    let path = dir.join(name);
    match write_checked(from, asset, &path, cancel) {
        Ok(()) => Ok(Verified { path }),
        Err(e) => {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir(&dir);
            Err(e)
        }
    }
}

/// A folder that did not exist, under an unguessable name, readable by the owner only.
pub(crate) fn private_dir(parent: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    let mut r = [0u8; 16];
    getrandom::fill(&mut r).map_err(std::io::Error::other)?;
    let dir = parent.join(format!("{prefix}{:032x}", u128::from_ne_bytes(r)));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = fs::DirBuilder::new(); // not recursive: an existing folder or link is an error
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(&dir)?;
    Ok(dir)
}

fn write_checked(from: impl Read, asset: &Asset, path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let disk = |e: std::io::Error| format!("cannot save the update: {e}");
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut file = o.open(path).map_err(disk)?;
    let (len, sha256) = hash_to(from, asset.size, &mut file, cancel)?;
    if len != asset.size || sha256 != asset.sha256 {
        return Err(NOT_VERIFIED.into());
    }
    file.sync_all().map_err(disk)
}

#[cfg(test)]
mod tests {
    use super::*;

    static GO: AtomicBool = AtomicBool::new(false);

    /// sha256 of "abc" (FIPS 180-2 test vector).
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"; // secret-ok

    fn offer() -> Offer {
        let url = "https://github.com/tjdownes/matterless/releases/download/v0.9.0/m.dmg".into();
        Offer { version: "0.9.0".into(), published_at: String::new(), notes: String::new(), asset: Asset { os: "macos".into(), arch: "aarch64".into(), kind: "dmg".into(), url, sha256: ABC.into(), size: 3 } }
    }

    #[test]
    fn a_test_run_downloads_no_update() {
        assert!(download(&offer(), &GO).is_err_and(|e| e.contains("test run")));
    }

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("matterless-dl-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }
        fn is_empty(&self) -> bool {
            fs::read_dir(&self.0).unwrap().next().is_none()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn matching_bytes_are_kept_privately_after_a_redirect() {
        let d = Scratch::new("ok");
        let mut hops = 0;
        let v = download_with(&offer(), &d.0, &GO, |_| {
            hops += 1;
            Ok(if hops == 1 { Step::Redirect("https://release-assets.githubusercontent.com/x".into()) } else { Step::Body(&b"abc"[..]) })
        })
        .unwrap();
        assert_eq!((fs::read(v.path()).unwrap(), hops), (b"abc".to_vec(), 2));
        assert_eq!(v.path().file_name().unwrap(), "update.dmg");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(v.path()), mode(v.path().parent().unwrap())), (0o600, 0o700));
        }
    }

    #[test]
    fn a_wrong_size_or_checksum_leaves_nothing() {
        let d = Scratch::new("bad");
        for body in [&b""[..], b"ab", b"abd", b"abcd"] {
            assert_eq!(save(body, &offer().asset, &d.0, &GO).unwrap_err(), NOT_VERIFIED, "{body:?}");
            assert!(d.is_empty(), "{body:?}");
        }
        // the right bytes under a signed size that is wrong
        for size in [0, 2, 4, ASSET_MAX_BYTES + 1, u64::MAX] {
            assert!(save(&b"abc"[..], &Asset { size, ..offer().asset }, &d.0, &GO).is_err() && d.is_empty(), "{size}");
        }
        assert!(save(&b"abc"[..], &Asset { kind: "../x".into(), ..offer().asset }, &d.0, &GO).is_err() && d.is_empty());
    }

    #[test]
    fn an_endless_or_broken_download_stops_and_leaves_nothing() {
        let d = Scratch::new("cut");
        assert_eq!(save(std::io::repeat(b'a'), &offer().asset, &d.0, &GO).unwrap_err(), NOT_VERIFIED); // returns at all: capped
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::ConnectionReset.into())
            }
        }
        assert!(save((&b"ab"[..]).chain(Broken), &offer().asset, &d.0, &GO).is_err());
        assert!(d.is_empty());
    }

    #[test]
    fn a_cancelled_download_leaves_nothing() {
        let d = Scratch::new("cancel");
        assert_eq!(save(&b"abc"[..], &offer().asset, &d.0, &AtomicBool::new(true)).unwrap_err(), "cancelled");
        assert!(d.is_empty());
    }

    #[test]
    fn an_address_outside_the_release_is_never_requested() {
        let d = Scratch::new("url");
        let mut o = offer();
        o.asset.url = "https://release-assets.githubusercontent.com/x".into(); // fine as a redirect, not as the signed address
        let r = download_with(&o, &d.0, &GO, |_| -> Result<Step<&[u8]>, String> { panic!("requested") });
        assert!(r.is_err() && d.is_empty());
        let r = download_with(&offer(), &d.0, &GO, |_| Ok(Step::<&[u8]>::Redirect("https://evil.example/x".into())));
        assert!(r.is_err() && d.is_empty());
    }
}
