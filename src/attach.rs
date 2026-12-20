// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Attaching files to a message (spec 058): the checks shared by drag and drop, the Attach button and paste, the native file picker (on its
//! own thread, because the dialog blocks) and turning a pasted image into a PNG file. (A child of the crate root, so it sees its constants.)

use super::{MAX_ATTACH, MAX_UPLOAD, clean_name, media, upload_name};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc::Sender};

/// A file waiting to go with a message: path, shown name, size.
pub type Att = (PathBuf, String, u64);

/// Where a finished pick or paste belongs: a channel's composer (by channel id) or a thread's (by root post id).
#[derive(Clone, Debug, PartialEq)]
pub enum Dest {
    Channel(String),
    Thread(String),
}

/// The answer of a picker or a paste job. `epoch` is the sign-in it started under: an answer from an older one is dropped.
pub struct Done {
    pub dest: Dest,
    pub epoch: u64,
    pub result: Result<Vec<PathBuf>, String>,
    /// Files made by us (pasted images): deleted again when nobody takes them.
    pub ours: bool,
}

/// Images larger than this many pixels are refused before anything is encoded (a decompression-bomb guard for the clipboard).
const MAX_PIXELS: u64 = 32_000_000;

/// Add one file to a composer's list, or say why not. Used by drag and drop, the picker and paste alike.
pub fn add(list: &mut Vec<Att>, path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err("Links are not attached; choose the file itself.".into()),
        Ok(m) if m.is_file() && m.len() <= MAX_UPLOAD && list.len() < MAX_ATTACH => {
            if !list.iter().any(|a| a.0 == path) {
                list.push((path.to_path_buf(), clean_name(&upload_name(path)), m.len()));
            }
            Ok(())
        }
        Ok(m) if m.is_file() && m.len() > MAX_UPLOAD => Err(format!("{} is bigger than {}.", clean_name(&upload_name(path)), media::human_size(MAX_UPLOAD as i64))),
        Ok(m) if m.is_file() => Err(format!("At most {MAX_ATTACH} files go with one message.")),
        _ => Err("Only files can be attached (not folders).".into()),
    }
}

/// Where pasted images are kept until they are sent: a private folder in the user's cache (owner only).
fn paste_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("matterless").join("paste"))
}

/// True for a file in the paste folder (the only files the app deletes by itself).
pub fn is_pasted(p: &Path) -> bool {
    paste_dir().is_some_and(|d| p.starts_with(d) && !p.components().any(|c| c == std::path::Component::ParentDir))
}

/// Delete a pasted file (not any other file).
pub fn forget(p: &Path) {
    if is_pasted(p) {
        let _ = std::fs::remove_file(p);
    }
}

/// At start: pasted images left over from an earlier run (a crash, a failed send) are removed once a day old (another running copy of the
/// app keeps its fresh ones).
pub fn clean_stale() {
    let Some(d) = paste_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    let old = std::time::Duration::from_secs(24 * 3600);
    for e in d.flatten() {
        if e.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a > old) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// PNG bytes for straight (not premultiplied) RGBA pixels. Refuses a wrong buffer length, an empty image, more than `MAX_PIXELS` and a result
/// over the upload limit.
pub fn encode_png(rgba: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let pixels = (w as u64).saturating_mul(h as u64);
    if pixels == 0 || w > u32::MAX as usize || h > u32::MAX as usize {
        return Err("The clipboard picture is empty.".into());
    }
    if pixels > MAX_PIXELS {
        return Err(format!("The clipboard picture is too big ({} million pixels; at most {}).", pixels / 1_000_000, MAX_PIXELS / 1_000_000));
    }
    if rgba.len() as u64 != pixels * 4 {
        return Err("The clipboard picture could not be read.".into());
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8).map_err(|e| format!("Could not encode the picture: {e}"))?;
    if out.len() as u64 > MAX_UPLOAD {
        return Err(format!("The picture is bigger than {} once encoded.", media::human_size(MAX_UPLOAD as i64)));
    }
    Ok(out)
}

/// Write PNG bytes to a new owner-only file `image-<date>-<time>.png` in `dir` (made if needed, owner only); never overwrites.
fn save_png(dir: &Path, png: &[u8], stamp: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        use std::os::unix::fs::PermissionsExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        // a folder that already existed with looser rights is tightened; if it is not ours this fails and nothing is saved
        if std::fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    for n in 0..100 {
        let name = if n == 0 { format!("image-{stamp}.png") } else { format!("image-{stamp}-{}.png", n + 1) };
        let path = dir.join(name);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        match o.open(&path) {
            Ok(mut f) => {
                f.write_all(png)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many pasted pictures with the same name"))
}

/// Open the system's file picker on its own thread (it blocks); the chosen files (none when cancelled) come back as a `Done`.
pub fn pick(ctx: &egui::Context, tx: &Sender<Done>, dest: Dest, epoch: u64) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        // an answer is always sent, even if the dialog panics: the window counts open pickers
        let files = std::panic::catch_unwind(|| rfd::FileDialog::new().set_title("Attach files").pick_files()).ok().flatten().unwrap_or_default();
        let _ = tx.send(Done { dest, epoch, result: Ok(files), ours: false });
        ctx.request_repaint();
    });
}

/// Turn a pasted picture into a PNG file on its own thread (encoding a large one takes a moment).
pub fn paste(ctx: &egui::Context, tx: &Sender<Done>, dest: Dest, epoch: u64, img: Arc<egui::ColorImage>) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let [w, h] = img.resolution();
        let result = if (w as u64).saturating_mul(h as u64) > MAX_PIXELS {
            Err(encode_png(&[], w, h).unwrap_err()) // the one place that words the refusal
        } else {
            let mut rgba: Vec<u8> = Vec::with_capacity(w * h * 4);
            rgba.extend(img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()));
            drop(img);
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
            encode_png(&rgba, w, h).and_then(|png| {
                drop(rgba);
                let dir = paste_dir().ok_or_else(|| "No place to keep the picture.".to_string())?;
                save_png(&dir, &png, &stamp).map_err(|e| format!("Could not save the picture: {e}"))
            })
        };
        let _ = tx.send(Done { dest, epoch, result: result.map(|p| vec![p]), ours: true });
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("matterless-attach-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn add_checks_kind_count_and_duplicates() {
        let d = scratch("add");
        let f = d.join("a.txt");
        std::fs::write(&f, b"hi").unwrap();
        let mut list = Vec::new();
        assert!(add(&mut list, &f).is_ok());
        assert!(add(&mut list, &f).is_ok());
        assert_eq!(list.len(), 1, "the same file is added once");
        assert_eq!(list[0].1, "a.txt");
        assert_eq!(list[0].2, 2);
        assert!(add(&mut list, &d).unwrap_err().contains("not folders"));
        #[cfg(unix)]
        {
            let l = d.join("link");
            std::os::unix::fs::symlink(&f, &l).unwrap();
            assert!(add(&mut list, &l).unwrap_err().contains("Links"));
        }
        assert!(add(&mut list, &d.join("missing")).is_err());
        for n in 0..MAX_ATTACH {
            let g = d.join(format!("f{n}"));
            std::fs::write(&g, b"x").unwrap();
            let _ = add(&mut list, &g);
        }
        assert_eq!(list.len(), MAX_ATTACH);
        let extra = d.join("extra");
        std::fs::write(&extra, b"x").unwrap();
        assert!(add(&mut list, &extra).unwrap_err().contains("At most"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn png_encoding_is_bounded_and_valid() {
        let px = vec![200u8; 4 * 3 * 2];
        let png = encode_png(&px, 3, 2).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(encode_png(&px, 0, 2).is_err());
        assert!(encode_png(&px, 3, 3).is_err(), "wrong buffer length");
        // refused on size alone, before the buffer matters (no allocation of that many pixels here)
        assert!(encode_png(&[], 6000, 6000).unwrap_err().contains("too big"));
        assert!(encode_png(&[], usize::MAX, usize::MAX).is_err());
    }

    #[test]
    fn saved_pictures_never_overwrite_and_are_private() {
        let d = scratch("save").join("paste");
        let a = save_png(&d, b"1", "20260101-000000").unwrap();
        let b = save_png(&d, b"2", "20260101-000000").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"1");
        assert!(b.file_name().unwrap().to_string_lossy().ends_with("-2.png"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn only_the_paste_folder_is_deleted_by_forget() {
        let d = scratch("forget");
        let f = d.join("keep.txt");
        std::fs::write(&f, b"x").unwrap();
        forget(&f);
        assert!(f.exists(), "a user's own file is never deleted");
        assert!(!is_pasted(&f));
        if let Some(d) = paste_dir() {
            assert!(is_pasted(&d.join("a.png")));
            assert!(!is_pasted(&d.join("..").join("a.png")));
        }
    }
}
