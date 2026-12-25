// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The real helper over its real pipes, mostly on files made to break it. It must answer properly, refuse, or die; it must never hang,
//! grow without end or answer nonsense. The files are written here byte by byte, so nothing hostile is checked in.

#![cfg(target_os = "macos")] // the helper refuses to work anywhere else

#[allow(dead_code)]
#[path = "../../src/video_proto.rs"]
mod proto;

use proto::*;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SIDE: u32 = 512;

#[derive(Debug, PartialEq)]
enum Answer {
    Page { pages: String, w: usize, h: usize, rgba: Vec<u8> },
    Refused(String),
    /// It ended itself at the memory cap.
    TooLarge,
    /// It ended without a full answer in another way: the processor limit or a crash.
    Died,
}

/// Ask for one page as the app does. Panics when the helper outlives the app's patience, holds too much memory or sends bad data.
fn ask(file: &[u8], page: usize) -> Answer {
    let mut child = Command::new(env!("CARGO_BIN_EXE_matterless-pdf"))
        .args([page.to_string(), SIDE.to_string()])
        .env("MallocLargeCache", "0") // as the app sets it (src/pdf.rs)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let input = file.to_vec();
    std::thread::spawn(move || to.write_all(&(input.len() as u64).to_le_bytes()).and_then(|()| to.write_all(&input)));
    let reader = std::thread::spawn(move || {
        read_hello(&mut from).unwrap();
        let mut got = vec![];
        while let Ok(m) = read_msg(&mut from) {
            got.push(m);
        }
        got
    });
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        let kib = rss_kib(child.id());
        if start.elapsed() > Duration::from_secs(20) || kib > 1 << 20 {
            let _ = child.kill();
            panic!("still running after {:?} with {kib} KiB", start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let got = reader.join().unwrap();
    for (ty, p) in &got {
        validate_reply(*ty, p, SIDE, SIDE).unwrap();
    }
    match &got[..] {
        [(R_META, m), (R_FRAME, f), (R_DONE, _)] => {
            let n = |at: usize| u32::from_le_bytes([f[at], f[at + 1], f[at + 2], f[at + 3]]) as usize;
            Answer::Page { pages: String::from_utf8(m.clone()).unwrap(), w: n(0), h: n(4), rgba: f[16..].to_vec() }
        }
        [(R_ERROR, e)] => Answer::Refused(String::from_utf8(e.clone()).unwrap()),
        _ if child.wait().unwrap().code() == Some(EXIT_TOO_LARGE) => Answer::TooLarge,
        _ => Answer::Died,
    }
}

fn rss_kib(pid: u32) -> u64 {
    let o = Command::new("/bin/ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or(0)
}

/// A file of these objects (numbered from 1; 1 is the catalogue) with a correct cross-reference table.
fn pdf(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let at = out.len();
    out.extend(format!("{table}trailer\n<</Size {}/Root 1 0 R{trailer}>>\nstartxref\n{at}\n%%EOF", objects.len() + 1).bytes());
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    [format!("<</Length {}{dict}>>\nstream\n", data.len()).as_bytes(), data, b"\nendstream"].concat()
}

/// One page that shows `content` (object 4); `more` are the objects from 5 on.
fn page(content: Vec<u8>, bounds: &str, resources: &str, more: Vec<Vec<u8>>) -> Vec<u8> {
    let mut o = vec![
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        b"<</Type/Pages/Kids[3 0 R]/Count 1>>".to_vec(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[{bounds}]/Contents 4 0 R/Resources<<{resources}>>>>").into_bytes(),
        content,
    ];
    o.extend(more);
    pdf(&o, "")
}

const A4: &str = "0 0 595 842";
const FLATE: &str = "/Filter/FlateDecode";

/// `mib` MiB of `byte`, compressed about a thousand times: one compressed MiB, repeated.
fn squeezed(mib: usize, byte: u8) -> Vec<u8> {
    use miniz_oxide::deflate::core::{CompressorOxide, TDEFLFlush, compress_to_output, create_comp_flags_from_zip_params};
    let mut one = vec![];
    // a full flush ends on a byte and forgets what came before, so the block can follow itself (minus the 2-byte header)
    compress_to_output(&mut CompressorOxide::new(create_comp_flags_from_zip_params(6, 15, 0)), &vec![byte; 1 << 20], TDEFLFlush::Full, |b| { one.extend(b); true });
    [&one[..2], &one[2..].repeat(mib), &[3, 0]].concat() // (3, 0: an empty last block)
}

#[test]
fn a_page_is_drawn_to_fit() {
    let file = page(stream("", b"0 0 1 rg 0 0 595 421 re f BT /F 60 Tf 40 600 Td (Hello) Tj ET"), A4, "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>", vec![]);
    let Answer::Page { pages, w, h, rgba } = ask(&file, 0) else { panic!("not drawn") };
    assert_eq!((pages.as_str(), w, h), ("pages=1\n", 361, 512));
    let px = |x: usize, y: usize| &rgba[(y * w + x) * 4..][..4];
    assert_eq!((px(5, 5), px(5, 500)), (&[255, 255, 255, 255][..], &[0, 0, 255, 255][..])); // paper above, blue below
    assert!(rgba[..w * 240 * 4].chunks(4).any(|p| p == [0, 0, 255, 255]), "the text needs a built-in font");
    assert_eq!(ask(&file, 1), Answer::Refused("there is no such page".into()));
}

#[test]
fn what_cannot_be_read_is_refused() {
    let locked = pdf(&[b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), b"<</Type/Pages/Kids[]/Count 0>>".to_vec()],
        &format!("/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O({})/U({})>>", "a".repeat(32), "b".repeat(32)));
    assert_eq!(ask(&locked, 0), Answer::Refused("it is protected with a password".into()));
    for bad in [&b"x"[..], b"%PDF-1.7", &[0; 5000], b"%PDF-1.7\ntrailer<</Root 1 0 R>>"] {
        assert_eq!(ask(bad, 0), Answer::Refused("it is damaged or not a PDF".into()));
    }
    assert_eq!(ask(&[], 0), Answer::Refused("the file size is out of range".into()));
    for size in ["0 0 1 14400", "0 0 1e9 1e9", "0 0 1e38 1e38", "0 0 99999999999999999999999999999999999999999999 1"] {
        assert!(matches!(ask(&page(stream("", b"0 0 9 9 re f"), size, "", vec![]), 0), Answer::Refused(_)), "{size}");
    }
}

#[test]
fn scripts_and_launch_actions_do_nothing() {
    let file = pdf(&[
        b"<</Type/Catalog/Pages 2 0 R/OpenAction<</S/JavaScript/JS(app.alert(1))>>/AA<</WC<</S/Launch/F(/bin/ls)>>>>>>".to_vec(),
        b"<</Type/Pages/Kids[3 0 R]/Count 1>>".to_vec(),
        b"<</Type/Page/MediaBox[0 0 100 100]/AA<</O<</S/URI/URI(http://example.com)>>>>>>".to_vec(),
    ], "");
    assert!(matches!(ask(&file, 0), Answer::Page { rgba, .. } if rgba.iter().all(|b| *b == 255)), "an empty white page");
}

#[test]
fn a_file_cut_anywhere_ends_in_an_answer_or_a_refusal() {
    let whole = page(stream(FLATE, &squeezed(1, b' ')), A4, "", vec![]);
    for cut in (0..whole.len()).step_by(37) {
        ask(&whole[..cut], 0); // panics when it hangs, grows or lies
    }
}

#[test]
fn deep_nesting_does_not_crash_it() {
    for content in ["[".repeat(500_000), "<</A".repeat(200_000), "q ".repeat(500_000), "q 0 0 500 500 re W n ".repeat(100_000)] {
        assert!(matches!(ask(&page(stream("", content.as_bytes()), A4, "", vec![]), 0), Answer::Page { .. }));
    }
}

#[test]
fn thousands_of_pages_are_counted_and_the_last_one_is_drawn() {
    let kids: String = (3..8003).map(|i| format!("{i} 0 R ")).collect();
    let mut o = vec![b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), format!("<</Type/Pages/Count 8000/Kids[{kids}]>>").into_bytes()];
    o.resize(8002, b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]>>".to_vec());
    assert!(matches!(ask(&pdf(&o, ""), 7999), Answer::Page { pages, .. } if pages == "pages=8000\n"));
    // a page tree that contains itself
    let circle = pdf(&[b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), b"<</Type/Pages/Kids[2 0 R 2 0 R]/Count 2>>".to_vec()], "");
    assert!(matches!(ask(&circle, 0), Answer::Refused(_)));
}

#[test]
fn a_small_file_that_unpacks_to_gigabytes_dies_at_the_memory_cap() {
    assert_eq!(ask(&page(stream(FLATE, &squeezed(1500, 0)), A4, "", vec![]), 0), Answer::TooLarge);
    let twice = miniz_oxide::deflate::compress_to_vec_zlib(&squeezed(1500, 0), 6);
    assert!(twice.len() < 100_000);
    assert_eq!(ask(&page(stream("/Filter[/FlateDecode/FlateDecode]", &twice), A4, "", vec![]), 0), Answer::TooLarge);
}

fn picture(w: u32, h: u32, data: &[u8]) -> Vec<u8> {
    stream(&format!("/Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8{FLATE}"), data)
}

#[test]
fn huge_pictures_stay_within_the_memory_cap() {
    let show = |times| stream("", format!("500 0 0 500 0 0 cm {}", "/I Do ".repeat(times)).as_bytes());
    let res = "/XObject<</I 5 0 R>>";
    assert_eq!(ask(&page(show(1), A4, res, vec![picture(i32::MAX as u32, i32::MAX as u32, &squeezed(1, 0))]), 0), Answer::TooLarge);
    // each drawing unpacks 48 MB again; `ask` watches that they do not pile up (they did, to 15 GB, before `MallocLargeCache=0`)
    ask(&page(show(40), A4, res, vec![picture(4000, 4000, &squeezed(46, 0))]), 0);
}

/// Ten forms that each draw the next one ten times.
#[test]
fn endless_drawing_is_ended_by_the_processor_limit() {
    let form = |i: usize| stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 500 500]/Resources<</XObject<</F {} 0 R>>>>", i + 1), "/F Do ".repeat(10).as_bytes());
    let mut forms: Vec<_> = (5..15).map(form).collect();
    forms.push(stream("/Type/XObject/Subtype/Form/BBox[0 0 500 500]", b"0 0 9 9 re f"));
    assert_eq!(ask(&page(stream("", b"/F Do"), A4, "/XObject<</F 5 0 R>>", forms), 0), Answer::Died);
}

/// A crash (here: signals from outside) is a plain exit, so that macOS writes no report of a process that holds someone's document.
#[test]
fn a_crash_is_a_quiet_exit() {
    for signal in ["-SEGV", "-ABRT", "-BUS", "-ILL", "-TRAP"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_matterless-pdf")).args(["0", "9"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(500)); // it waits for its file by then
        assert!(Command::new("/bin/kill").args([signal, &child.id().to_string()]).status().unwrap().success());
        assert_eq!(child.wait().unwrap().code(), Some(4), "{signal}");
    }
}
