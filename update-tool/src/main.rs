// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Maintainer tool for the signed update manifest (spec 072 phase 2). Not part of the app.
//!
//!   update-tool keygen <dir>                       new key pair: <dir>/update-signing.key (private, 0600) and .pub; prints the public key
//!   update-tool manifest <assets-dir> --version V --notes <file> --published-at YYYY-MM-DDTHH:MM:SSZ [--out latest.json]
//!   update-tool sign <manifest> --key <file|->     writes <manifest>.sig (the key file, or its text on stdin)
//!   update-tool verify <manifest> --pub <key|file> [--sig <file>]
//!
//! What is signed and the file formats are described at the top of `update-core/src/lib.rs`.
#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};
use std::{fs, io::Read, io::Write, path::Path, process::ExitCode};
use update_core::{Asset, Manifest, NOTES_MAX};

type R<T> = Result<T, String>;

const KEY_FILE: &str = "update-signing.key";
const PUB_FILE: &str = "update-signing.pub";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("update-tool: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> R<()> {
    let (cmd, rest) = args.split_first().ok_or(USAGE)?;
    let flag = |name: &str| rest.iter().position(|a| a == name).map(|i| rest.get(i + 1).map(String::as_str).ok_or(format!("{name} needs a value")));
    let need = |name: &str| flag(name).ok_or(format!("{name} is required"))?;
    let target = || rest.first().filter(|a| !a.starts_with("--")).map(String::as_str).ok_or(USAGE.to_string()); // the first argument is always the file or folder
    match cmd.as_str() {
        "keygen" => keygen(Path::new(target()?)),
        "sign" => sign(target()?, need("--key")?),
        "verify" => {
            let m = target()?;
            let sig = flag("--sig").transpose()?.map_or_else(|| format!("{m}.sig"), String::from);
            verify(m, need("--pub")?, &sig)
        }
        "manifest" => {
            let out = flag("--out").transpose()?.unwrap_or("latest.json");
            manifest(Path::new(target()?), need("--version")?, need("--notes")?, need("--published-at")?, out)
        }
        _ => Err(USAGE.into()),
    }
}

const USAGE: &str = "usage: update-tool keygen <dir> | manifest <assets-dir> --version V --notes <file> --published-at T [--out F] | sign <manifest> --key <file|-> | verify <manifest> --pub <key|file> [--sig F]";

fn keygen(dir: &Path) -> R<()> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| format!("no random numbers: {e}"))?;
    let (private, public) = update_core::keypair(seed);
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // create_new: an existing key is never overwritten
    write_new(&dir.join(KEY_FILE), &private, true)?;
    write_new(&dir.join(PUB_FILE), &public, false)?;
    eprintln!("private key: {} (keep it secret, back it up offline, never commit it; for CI it is the secret UPDATE_SIGNING_KEY)\npublic key, for src/update_key.rs:", dir.join(KEY_FILE).display()); // secret-ok
    println!("{public}");
    Ok(())
}

fn write_new(p: &Path, text: &str, private: bool) -> R<()> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    }
    let _ = private;
    o.open(p).and_then(|mut f| writeln!(f, "{text}")).map_err(|e| format!("{}: {e}", p.display()))
}

/// The private key: a file (refused when other users can read it) or `-` for its text on stdin.
fn read_key(src: &str) -> R<String> {
    if src == "-" {
        let mut s = String::new();
        std::io::stdin().take(1024).read_to_string(&mut s).map_err(|e| format!("stdin: {e}"))?;
        return Ok(s);
    }
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&fs::metadata(src).map_err(|e| format!("{src}: {e}"))?.permissions()) & 0o077 != 0 {
        return Err(format!("{src} is readable by other users: chmod 600 it"));
    }
    fs::read_to_string(src).map_err(|e| format!("{src}: {e}"))
}

/// The checks of the app, and that no download is one it would skip without a word (a misspelled name, or a new kind that is not yet in the
/// lists of `update-core`): the people who need that file would be told that there is no newer version.
fn check(bytes: &[u8]) -> R<Manifest> {
    let m = update_core::parse_manifest(bytes)?;
    let all: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    // (the parser also takes a list of the values without their names)
    let listed = all["assets"].as_array().filter(|l| l.iter().all(|e| e.is_object())).ok_or("the manifest and its downloads must be JSON objects")?;
    let known = |e: &serde_json::Value| m.assets.iter().any(|a| e["os"] == a.os && e["arch"] == a.arch && e["kind"] == a.kind);
    let skipped: Vec<_> = listed.iter().filter(|e| !known(e)).map(|e| format!("{} {} {}", e["os"], e["arch"], e["kind"])).collect();
    if skipped.is_empty() { Ok(m) } else { Err(format!("the app does not know the os, arch or kind of these and would skip them: {}", skipped.join(", "))) }
}

fn sign(manifest: &str, key: &str) -> R<()> {
    let bytes = fs::read(manifest).map_err(|e| format!("{manifest}: {e}"))?;
    check(&bytes)?; // never sign something the app would refuse
    let sig = update_core::sign(&read_key(key)?, &bytes)?;
    fs::write(format!("{manifest}.sig"), format!("{sig}\n")).map_err(|e| format!("{manifest}.sig: {e}"))?;
    println!("wrote {manifest}.sig");
    Ok(())
}

fn verify(manifest: &str, public: &str, sig: &str) -> R<()> {
    let public = fs::read_to_string(public).unwrap_or_else(|_| public.to_string()); // a file, or the key itself
    let (bytes, sig) = (fs::read(manifest).map_err(|e| format!("{manifest}: {e}"))?, fs::read(sig).map_err(|e| format!("{sig}: {e}"))?);
    update_core::verify(&public, &bytes, &sig)?;
    let m = check(&bytes)?;
    println!("ok: version {}, {} download(s), signature valid", m.version, m.assets.len());
    Ok(())
}

/// `matterless-<version>-[windows-]<arch>.<ext>` (the .deb uses `_`: `matterless_<version>_amd64.deb`) -> (os, arch, kind); None for a file that is not a download (checksums, source archives, the portable zip). A name with a CPU and any other ending is an error: it looks like a misnamed download.
fn classify(file: &str, version: &str) -> R<Option<(&'static str, &'static str, &'static str)>> {
    let file = file.replacen(&format!("matterless_{version}_"), &format!("matterless-{version}-"), 1);
    let Some(rest) = file.strip_prefix(&format!("matterless-{version}-")) else { return Ok(None) };
    let Some((arch, ext)) = rest.rsplit_once('.') else { return Ok(None) };
    let arch = arch.strip_prefix("windows-").unwrap_or(arch);
    let (os, kind) = match ext {
        "dmg" => ("macos", "dmg"),
        "msi" => ("windows", "msi"),
        "AppImage" => ("linux", "appimage"),
        "deb" => ("linux", "deb"),
        "zip" => return Ok(None),
        _ if matches!(arch, "arm64" | "aarch64" | "x86_64" | "x64" | "amd64") => return Err(format!("{file}: not a kind of download (.dmg, .msi, .AppImage, .deb, spelled so)")),
        _ => return Ok(None),
    };
    let arch = match arch {
        "arm64" | "aarch64" => "aarch64",
        "x86_64" | "x64" | "amd64" => "x86_64",
        _ => return Err(format!("{file}: cannot tell the CPU (name it matterless-{version}-arm64|x86_64.{ext})")),
    };
    Ok(Some((os, arch, kind)))
}

fn manifest(dir: &Path, version: &str, notes: &str, published_at: &str, out: &str) -> R<()> {
    update_core::parse_version(version)?;
    let mut assets = Vec::new();
    let mut files: Vec<_> = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(|e| e.ok()).collect();
    files.sort_by_key(|e| e.file_name()); // the same order every time
    for e in files {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((os, arch, kind)) = classify(&name, version)? else { continue };
        let bytes = fs::read(e.path()).map_err(|e| format!("{name}: {e}"))?;
        let sha256 = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        let url = format!("https://github.com/tjdownes/matterless/releases/download/v{version}/{name}");
        assets.push(Asset { os: os.into(), arch: arch.into(), kind: kind.into(), url, sha256, size: bytes.len() as u64 });
    }
    let notes = fs::read_to_string(notes).map_err(|e| format!("{notes}: {e}"))?;
    let release_notes = if notes.chars().count() > NOTES_MAX { notes.chars().take(NOTES_MAX - 1).chain(['…']).collect() } else { notes };
    let m = Manifest { schema: 1, version: version.into(), published_at: published_at.into(), release_notes, assets };
    let json = serde_json::to_string_pretty(&m).map_err(|e| e.to_string())? + "\n";
    check(json.as_bytes())?;
    fs::write(out, &json).map_err(|e| format!("{out}: {e}"))?;
    println!("wrote {out}: version {version}, {} download(s)", m.assets.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_told_apart() {
        assert_eq!(classify("matterless-0.5.0-arm64.dmg", "0.5.0").unwrap(), Some(("macos", "aarch64", "dmg")));
        assert_eq!(classify("matterless-0.5.0-x64.msi", "0.5.0").unwrap(), Some(("windows", "x86_64", "msi")));
        assert_eq!(classify("matterless-0.5.0-x86_64.AppImage", "0.5.0").unwrap(), Some(("linux", "x86_64", "appimage")));
        assert_eq!(classify("matterless-0.5.0-windows-x86_64.msi", "0.5.0").unwrap(), Some(("windows", "x86_64", "msi")));
        assert_eq!(classify("matterless_0.5.0_amd64.deb", "0.5.0").unwrap(), Some(("linux", "x86_64", "deb")));
        assert_eq!(classify("SHA256SUMS", "0.5.0").unwrap(), None);
        assert_eq!(classify("matterless-0.5.0-third-party-sources.tar", "0.5.0").unwrap(), None);
        assert_eq!(classify("matterless-0.4.0-arm64.dmg", "0.5.0").unwrap(), None);
        assert!(classify("matterless-0.5.0-sparc.dmg", "0.5.0").is_err());
        assert_eq!(classify("matterless-0.5.0-windows-x86_64.zip", "0.5.0").unwrap(), None);
        for misnamed in ["matterless-0.5.0-arm64.DMG", "matterless-0.5.0-windows-x86_64.MSI", "matterless-0.5.0-x86_64.appimage", "matterless_0.5.0_amd64.rpm"] {
            assert!(classify(misnamed, "0.5.0").unwrap_err().contains("not a kind"), "{misnamed}");
        }
    }

    /// The whole chain in a scratch folder: files -> manifest -> sign -> verify, and a changed byte breaks it.
    #[test]
    fn manifest_sign_verify_round_trip() {
        let d = std::env::temp_dir().join(format!("update-tool-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("assets")).unwrap();
        fs::write(d.join("assets/matterless-0.5.0-arm64.dmg"), b"dmg bytes").unwrap();
        fs::write(d.join("assets/SHA256SUMS"), b"ignored").unwrap();
        fs::write(d.join("notes.md"), "## 0.5.0\n- things\n").unwrap();
        let s = |p: &str| d.join(p).to_string_lossy().into_owned();
        let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        run(&a(&["keygen", &s("keys")])).unwrap();
        assert!(run(&a(&["keygen", &s("keys")])).is_err(), "an existing key is never overwritten");
        let public = fs::read_to_string(d.join("keys").join(PUB_FILE)).unwrap();
        run(&a(&["manifest", &s("assets"), "--version", "0.5.0", "--notes", &s("notes.md"), "--published-at", "2026-12-21T10:00:00Z", "--out", &s("latest.json")])).unwrap();
        #[cfg(unix)]
        {
            assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(d.join("keys").join(KEY_FILE)).unwrap().permissions()) & 0o777, 0o600);
            fs::set_permissions(d.join("keys").join(KEY_FILE), std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
            assert!(run(&a(&["sign", &s("latest.json"), "--key", &s("keys/update-signing.key")])).is_err(), "a group-readable key is refused");
            fs::set_permissions(d.join("keys").join(KEY_FILE), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        }
        run(&a(&["sign", &s("latest.json"), "--key", &s("keys/update-signing.key")])).unwrap();
        run(&a(&["verify", &s("latest.json"), "--pub", public.trim()])).unwrap();
        let m = update_core::parse_manifest(&fs::read(d.join("latest.json")).unwrap()).unwrap();
        assert_eq!((m.assets.len(), m.assets[0].size, m.assets[0].sha256.len()), (1, 9, 64));
        let json = fs::read_to_string(d.join("latest.json")).unwrap();
        // a download the app would skip: neither signed nor, signed some other way, found good
        let private = fs::read_to_string(d.join("keys").join(KEY_FILE)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let entry = v["assets"][0].clone();
        let mut odd = entry.clone();
        odd["kind"] = "DMG".into();
        // the values alone, which the app's parser takes too
        let bare = |assets: serde_json::Value| serde_json::json!([v["schema"], v["version"], v["published_at"], v["release_notes"], assets]).to_string();
        let row = serde_json::json!(["macos", "aarch64", "DMG", entry["url"], entry["sha256"], entry["size"]]);
        let rows = |r| serde_json::json!({"schema": 1, "version": "0.5.0", "published_at": v["published_at"], "release_notes": "", "assets": [r]}).to_string();
        for (odd, why) in [
            (json.replace("\"dmg\"", "\"DMG\""), "\"macos\" \"aarch64\" \"DMG\""),
            (bare(serde_json::json!([odd])), "JSON objects"),
            (bare(serde_json::json!([entry, odd])), "JSON objects"),
            (bare(serde_json::json!([entry])), "JSON objects"),
            (rows(row), "JSON objects"),
        ] {
            assert!(update_core::parse_manifest(odd.as_bytes()).is_ok(), "the app takes it: {odd}");
            fs::write(d.join("odd.json"), &odd).unwrap();
            assert!(run(&a(&["sign", &s("odd.json"), "--key", &s("keys/update-signing.key")])).unwrap_err().contains(why), "{odd}");
            fs::write(d.join("odd.json.sig"), update_core::sign(&private, odd.as_bytes()).unwrap()).unwrap();
            assert!(run(&a(&["verify", &s("odd.json"), "--pub", public.trim()])).unwrap_err().contains(why), "{odd}");
        }
        fs::write(d.join("latest.json"), json.replace("things", "thing5")).unwrap();
        assert!(run(&a(&["verify", &s("latest.json"), "--pub", public.trim()])).is_err());
        let _ = fs::remove_dir_all(&d);
    }
}
