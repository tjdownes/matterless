// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The real helper over its real pipes, mostly on files made to break it. It must answer properly, refuse, or die; it must never hang,
//! grow without end or answer nonsense. The files are written here byte by byte, so nothing hostile is checked in.

#![cfg(any(target_os = "macos", target_os = "linux"))] // the helper refuses to work anywhere else

#[allow(dead_code)]
#[path = "../../src/video_proto.rs"]
mod video_proto;
#[path = "../../src/pdf_proto.rs"]
mod pdf_proto;

use pdf_proto::{Gap, WORD_BYTES, WORDS_MAX, Word, parse};
use video_proto::*;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SIDE: u32 = 512;

#[derive(Debug, PartialEq)]
enum Answer {
    Page { meta: String, w: usize, h: usize, rgba: Vec<u8>, words: Vec<Word> },
    /// The words of each page.
    Text(String, Vec<Vec<Word>>),
    Refused(String),
    /// It ended itself at the memory cap.
    TooLarge,
    /// The processor limit ended it.
    TooLong,
    /// It ended without a full answer in another way: a crash.
    Died,
}

/// As the app starts it: on macOS in the sandbox (`src/video.rs`).
fn program() -> Command {
    let helper = std::path::Path::new(env!("CARGO_BIN_EXE_matterless-pdf")).canonicalize().unwrap();
    let mut c = Command::new(if cfg!(target_os = "macos") { "/usr/bin/sandbox-exec".as_ref() } else { helper.as_path() });
    if cfg!(target_os = "macos") {
        c.arg("-D").arg(format!("HELPER={}", helper.display())).args(["-f", concat!(env!("CARGO_MANIFEST_DIR"), "/../src/helper.sb")]).arg(&helper);
    }
    c
}

/// More processor time than the helper may ever use (its own limit is 10 s). By the processor's clock, so a busy machine changes nothing.
const CPU_MAX: f64 = 15.0;
/// Only for one that waits for ever without working: far longer than ten seconds of work take on a busy machine.
const STUCK: Duration = Duration::from_secs(300);

/// Ask for one page as the app does. Panics when the helper works on past its limit, hangs, holds too much memory or sends bad data.
fn ask(file: &[u8], page: usize) -> Answer {
    ask_for(file, &[&page.to_string(), &SIDE.to_string()])
}

fn ask_for(file: &[u8], what: &[&str]) -> Answer {
    let p = program();
    // the helper's alarm goes by the clock and would come before the processor limit on a busy machine: a signal ignored here stays ignored
    let mut child = Command::new("/bin/sh").args(["-c", r#"trap '' ALRM; exec "$@""#, "sh"]).arg(p.get_program()).args(p.get_args())
        .args(what)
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
        let (kib, cpu) = usage(child.id());
        if cpu > CPU_MAX || kib > 1 << 20 || start.elapsed() > STUCK {
            let _ = child.kill();
            panic!("still running after {cpu} s of work in {:?} with {kib} KiB", start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let got = reader.join().unwrap();
    for (ty, p) in &got {
        validate_reply(*ty, p, MAX_SIDE, MAX_SIDE).unwrap();
    }
    let text = |p: &[u8]| String::from_utf8(p.to_vec()).unwrap();
    match &got[..] {
        [(R_META, m), (R_FRAME, f), (R_TEXT, t), (R_DONE, _)] => {
            let n = |at: usize| u32::from_le_bytes([f[at], f[at + 1], f[at + 2], f[at + 3]]) as usize;
            Answer::Page { meta: text(m), w: n(0), h: n(4), rgba: f[16..].to_vec(), words: parse(t).unwrap() }
        }
        [(R_META, m), pages @ .., (R_DONE, _)] if pages.iter().all(|(ty, _)| *ty == R_TEXT) => Answer::Text(text(m), pages.iter().map(|(_, t)| parse(t).unwrap()).collect()),
        [(R_ERROR, e)] => Answer::Refused(text(e)),
        _ => match child.wait().unwrap() {
            s if s.code() == Some(EXIT_TOO_LARGE) => Answer::TooLarge,
            s if matches!(std::os::unix::process::ExitStatusExt::signal(&s), Some(9 | 24)) => Answer::TooLong, // SIGXCPU; SIGKILL on Linux
            _ => Answer::Died,
        },
    }
}

/// Memory in KiB and processor time in seconds; nothing for one that has just ended.
fn usage(pid: u32) -> (u64, f64) {
    let o = Command::new("/bin/ps").args(["-o", "rss=,time=", "-p", &pid.to_string()]).output().unwrap();
    let o = String::from_utf8_lossy(&o.stdout);
    let mut parts = o.split_whitespace();
    let kib = parts.next().map_or(0, |k| k.parse().unwrap());
    (kib, parts.next().map_or(0.0, seconds))
}

/// `0:09.81` (macOS) or `00:00:09` (Linux).
fn seconds(time: &str) -> f64 {
    time.split(':').fold(0.0, |s, part| s * 60.0 + part.parse::<f64>().unwrap())
}

#[test]
fn processor_time_is_read() {
    assert_eq!((seconds("0:09.81"), seconds("00:01:09")), (9.81, 69.0));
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
    let Answer::Page { meta, w, h, rgba, words } = ask(&file, 0) else { panic!("not drawn") };
    assert_eq!((meta.as_str(), w, h), ("pages=1\nwidth=59500\nheight=84200\n", 361, 512));
    assert_eq!(said(&words), "\nHello");
    let px = |x: usize, y: usize| &rgba[(y * w + x) * 4..][..4];
    assert_eq!((px(5, 5), px(5, 500)), (&[255, 255, 255, 255][..], &[0, 0, 255, 255][..])); // paper above, blue below
    assert!(rgba[..w * 240 * 4].chunks(4).any(|p| p == [0, 0, 255, 255]), "the text needs a built-in font");
    assert_eq!(ask(&file, 1), Answer::Refused("there is no such page".into()));
}

/// Zoomed in, only the part that is asked for is drawn, at its real size.
#[test]
fn a_part_of_a_large_page_is_drawn() {
    let file = page(stream("", b"0 0 1 rg 300 0 200 500 re f"), "0 0 500 500", "", vec![]);
    let part = |side: &str, x: &str, y: &str| {
        let Answer::Page { w, h, rgba, .. } = ask_for(&file, &["0", side, x, y]) else { panic!("not drawn") };
        assert_eq!((w, h, rgba.len()), (2048, 2048, 2048 * 2048 * 4));
        rgba[1000 * w * 4..][..w * 4].chunks(4).position(|p| p[0] == 0) // the first blue one of a row
    };
    assert_eq!(part("5000", "2000", "1000"), Some(1000));
    assert_eq!(part("5000", "4294967295", "4294967295"), Some(48)); // (the last part begins at 2952)
    assert_eq!(part("4294967295", "9000", "0"), Some(831)); // no larger than `FULL_MAX`: 300 of 500 is 9830.4
    assert_eq!(part("5000", "0", "0"), None);
}

/// The words with what is between them.
fn said(words: &[Word]) -> String {
    words.iter().map(|w| ["", " ", "\n"][w.gap as usize].to_string() + &w.text).collect()
}

const FONT: &str = "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>";

fn words_of(content: &str, resources: &str, more: Vec<Vec<u8>>) -> Vec<Word> {
    let Answer::Page { words, .. } = ask(&page(stream("", content.as_bytes()), A4, resources, more), 0) else { panic!("not drawn") };
    words
}

#[test]
fn words_have_places_and_lines() {
    let near = |w: &Word, at: [f64; 4]| {
        let size = [595.0, 842.0, 595.0, 842.0];
        assert!((0..4).all(|i| (f64::from(w.at[i]) / 65535.0 * size[i] - at[i]).abs() < 2.0), "{w:?} is not at {at:?}");
    };
    // two lines; a word made of two pieces and one far away on the same line; the same text again, as an outline; text beside the page
    let words = words_of("BT /F 20 Tf 100 700 Td (Hello big) Tj 0 -30 Td [(wo) -20 (rld) -2000 (far)] TJ ET BT 2 Tr /F 20 Tf 100 500 Td (Once) Tj ET BT /F 9 Tf 900 500 Td (hidden) Tj ET", FONT, vec![]);
    assert_eq!(said(&words), "\nHello big\nworld far\nOnce");
    near(&words[0], [100.0, 126.0, 145.0, 146.0]);
    near(&words[2], [100.0, 156.0, 148.0, 176.0]);
    // written upwards, and text nobody sees (as scanners put it over the picture)
    let words = words_of("BT /F 20 Tf 3 Tr 0 1 -1 0 300 100 Tm (up there) Tj ET", FONT, vec![]);
    assert_eq!(said(&words), "\nup there");
    near(&words[0], [284.0, 720.0, 304.0, 742.0]);
    // a page that is turned: the place is the one on the turned page
    let turned = pdf(&[b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), b"<</Type/Pages/Kids[3 0 R]/Count 1>>".to_vec(),
        format!("<</Type/Page/Rotate 90/MediaBox[100 100 300 200]/Contents 4 0 R/Resources<<{FONT}>>>>").into_bytes(), stream("", b"BT /F 10 Tf 100 100 Td (a) Tj ET")], "");
    let Answer::Page { meta, words, .. } = ask(&turned, 0) else { panic!("not drawn") };
    assert_eq!(meta, "pages=1\nwidth=10000\nheight=20000\n");
    assert!(words[0].at[0] == 0 && words[0].at[1] == 0 && words[0].at[2] < 65535 / 8, "{words:?}");
}

#[test]
fn hostile_text_is_bounded_and_plain() {
    // a font whose one character says that it is a long text with an escape, a line break and a null
    let long = "0041".repeat(30);
    let cmap = format!("begincmap 1 begincodespacerange <00> <ff> endcodespacerange 2 beginbfchar <41> <001b000a0000{long}> <42> <202e0062> endbfchar endcmap");
    let font = "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica/ToUnicode 5 0 R>>>>";
    let words = words_of("BT /F 9 Tf 9 700 Td (A) Tj 0 -20 Td (B) Tj ET", font, vec![stream("", cmap.as_bytes())]);
    assert_eq!(said(&words), "\nAAAAAAAA\n\u{202E}b"); // (the app drops what turns text around)
    // more words than a page may have, and one that never ends
    let words = words_of(&format!("BT /F 1 Tf 9 700 Td {} ET", "(a b c d e f g h i j ) Tj ".repeat(3000)), FONT, vec![]);
    assert!(words.len() <= WORDS_MAX && words.len() > 100, "{}", words.len());
    let words = words_of(&format!("BT /F 1 Tf 9 700 Td {} ET", "(a b c d e f g h i j ) Tj 0 0.01 Td ".repeat(3000)), FONT, vec![]);
    assert_eq!(words.len(), WORDS_MAX);
    let words = words_of(&format!("BT /F .1 Tf 9 700 Td ({}) Tj ET", "a".repeat(1000)), FONT, vec![]);
    assert!(words.len() == 8 && words.iter().all(|w| w.text.len() <= WORD_BYTES) && words[1].gap == Gap::Nothing);
    // sizes that are no numbers any more
    for size in ["1e38", "-1e38", "1e-38", "0"] {
        words_of(&format!("BT /F {size} Tf 1e38 0 0 1e38 1e38 1e38 Tm (abc) Tj ET"), FONT, vec![]);
    }
}

/// Page after page, until the end or the limit; a page without an end is left with what it had, and the ones after it follow.
#[test]
fn the_text_of_many_pages_comes_in_runs() {
    let book = |n: usize, second: &str| {
        let kids: String = (0..n).map(|i| format!("{} 0 R ", i + 20)).collect();
        let mut o = vec![b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), format!("<</Type/Pages/Count {n}/Kids[{kids}]/MediaBox[0 0 99 99]/Resources<<{FONT}/XObject<</F 5 0 R>>>>>>").into_bytes(), stream("", b"BT /F 9 Tf 9 9 Td (some words) Tj ET"), stream("", second.as_bytes())];
        o.extend((5..15).map(|i| stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 9 9]/Resources<</XObject<</F {} 0 R>>>>", i + 1), "/F Do ".repeat(10).as_bytes())));
        o.push(stream("/Type/XObject/Subtype/Form/BBox[0 0 9 9]", b"0 0 9 9 re f"));
        o.resize(19, b"null".to_vec());
        o.extend((0..n).map(|i| format!("<</Type/Page/Parent 2 0 R/Contents {} 0 R>>", if i == 1 { 4 } else { 3 }).into_bytes()));
        pdf(&o, "")
    };
    let text = |file: &[u8], from: &str| match ask_for(file, &[from, "text"]) {
        Answer::Text(meta, pages) => (meta, pages.iter().map(|p| said(p)).collect::<Vec<_>>()),
        other => panic!("{other:?}"),
    };
    let all = "\nsome words".to_string();
    assert_eq!(text(&book(3, ""), "0"), ("pages=3\n".into(), vec![all.clone(), String::new(), all.clone()]));
    assert_eq!(text(&book(3, ""), "2").1, std::slice::from_ref(&all));
    assert_eq!(ask_for(&book(3, ""), &["3", "text"]), Answer::Refused("there is no such page".into()));
    let (_, got) = text(&book(3, "BT /F 9 Tf 9 9 Td (before) Tj ET /F Do"), "1");
    assert_eq!(got[0], "\nbefore");
    assert!(got.len() == 1 || got[1] == all); // (the run is over a second after it began)
    let (_, got) = text(&book(8000, ""), "0");
    assert!(got.len() > 10 && got.len() <= 8000);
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
    assert!(matches!(ask(&pdf(&o, ""), 7999), Answer::Page { meta, .. } if meta.starts_with("pages=8000\n")));
    // a page tree that contains itself
    let circle = pdf(&[b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), b"<</Type/Pages/Kids[2 0 R 2 0 R]/Count 2>>".to_vec()], "");
    assert!(matches!(ask(&circle, 0), Answer::Refused(_)));
}

#[test]
fn a_small_file_that_unpacks_to_gigabytes_dies_at_the_memory_cap() {
    // (a debug build on a slow machine can reach the processor limit first, which holds as well)
    let ended = |file: Vec<u8>| assert!(matches!(ask(&file, 0), Answer::TooLarge | Answer::TooLong));
    ended(page(stream(FLATE, &squeezed(1500, 0)), A4, "", vec![]));
    let twice = miniz_oxide::deflate::compress_to_vec_zlib(&squeezed(1500, 0), 6);
    assert!(twice.len() < 100_000);
    ended(page(stream("/Filter[/FlateDecode/FlateDecode]", &twice), A4, "", vec![]));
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
    assert_eq!(ask(&page(stream("", b"/F Do"), A4, "/XObject<</F 5 0 R>>", forms), 0), Answer::TooLong);
}

/// A crash (here: signals from outside) is a plain exit, so that macOS writes no report of a process that holds someone's document.
#[test]
fn a_crash_is_a_quiet_exit() {
    for signal in ["-SEGV", "-ABRT", "-BUS", "-ILL", "-TRAP"] {
        let mut child = program().args(["0", "9"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        read_hello(child.stdout.as_mut().unwrap()).unwrap(); // it runs
        std::thread::sleep(Duration::from_millis(500)); // it waits for its file by then
        assert!(Command::new("/bin/kill").args([signal, &child.id().to_string()]).status().unwrap().success());
        assert_eq!(child.wait().unwrap().code(), Some(4), "{signal}");
    }
}

/// The app's own files are not marked "close on exec" everywhere: the system's graphics code leaves some open.
#[test]
fn what_the_app_has_open_is_closed() {
    let p = program();
    let mut child = Command::new("/bin/sh").args(["-c", r#"exec "$@" 0 9 7>&2 2>/dev/null"#, "sh"]).arg(p.get_program()).args(p.get_args())
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    // 7 was the only one that wrote to this: it ends, though the helper still waits for its file
    let mut left = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(std::io::Read::read(&mut left, &mut [0]).unwrap()));
    assert_eq!(rx.recv_timeout(STUCK), Ok(0));
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    child.wait().unwrap();
}

/// No sandbox, no pages: it says so before it reads anything.
#[cfg(target_os = "macos")]
#[test]
fn it_does_not_work_without_the_sandbox() {
    let o = Command::new(env!("CARGO_BIN_EXE_matterless-pdf")).args(["0", "9"]).stdin(Stdio::null()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("the lock-down does not hold"));
}

/// The filter is in force before any input is read. (Opening a file is refused, but does not end it.)
#[cfg(target_os = "linux")]
#[test]
fn a_forbidden_system_call_ends_the_process() {
    for (call, end) in [("open", None), ("unlink", Some(31)), ("socket", Some(31)), ("kill", Some(31)), ("fork", Some(31)), ("exec", Some(31))] {
        let o = program().args(["0", "9", &format!("--break-out={call}")]).stdin(Stdio::null()).output().unwrap();
        assert_eq!((std::os::unix::process::ExitStatusExt::signal(&o.status), o.stdout.len() == 5 + VERSION.len()), (end, end.is_some()), "{call}"); // 31: SIGSYS, after no more than the greeting
    }
}
