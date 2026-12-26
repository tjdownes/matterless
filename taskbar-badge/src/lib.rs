// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The unread badge on the Windows taskbar button: a small red circle with the count, set with `ITaskbarList3::SetOverlayIcon`.
//! The icon is drawn here into a bitmap (no image assets). Everything but `set_overlay` and `system` is plain safe Rust with tests that run anywhere;
//! `set_overlay` is a no-op off Windows. `system` (Windows only) reads the idle time and two accessibility settings. The `unsafe` code is in
//! these two (the other crates with some: `url-handler`, `spell-win` and the helper programs `latex-helper`, `pdf-helper` and `video-helper`).

/// Side of the overlay icon in pixels (Windows scales it to the small-icon size; 32 keeps it sharp at 200 percent).
const SIZE: usize = 32;
/// Each font pixel is drawn this many icon pixels wide and tall.
const SCALE: usize = 3;

/// 3x5 pixel glyphs, one row per entry, bit 2 = left column.
fn glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 1, 1],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        '+' => [0, 2, 7, 2, 0],
        _ => return None,
    })
}

/// What is written in the circle for a badge label (`3`, `99+`, `•`): one digit, `9+` above 9, nothing (a plain dot) for the bullet.
pub fn overlay_text(label: &str) -> &str {
    match label.trim_end_matches('+').parse::<u32>() {
        Ok(n) if n > 9 || label.ends_with('+') => "9+",
        Ok(_) => label,
        Err(_) => "",
    }
}

/// Screen-reader description of the badge.
pub fn description(label: &str) -> String {
    match label {
        "•" => "Unread messages".into(),
        "1" => "1 unread mention".into(),
        n => format!("{n} unread mentions"),
    }
}

/// The overlay icon as premultiplied BGRA, `SIZE * SIZE * 4` bytes: a red circle (soft edge) with white text, or a white dot.
pub fn overlay_bitmap(label: &str) -> Vec<u8> {
    let text = overlay_text(label);
    let glyphs: Vec<[u8; 5]> = text.chars().filter_map(glyph).collect();
    // A glyph is 3 wide with 1 gap; centre the run, and the 5 rows, in the icon.
    let w = (glyphs.len() * 4).saturating_sub(1) * SCALE;
    let (x0, y0) = ((SIZE - w) / 2, (SIZE - 5 * SCALE) / 2);
    let mut px = vec![0u8; SIZE * SIZE * 4];
    let c = SIZE as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            let cover = (c - d + 0.5).clamp(0.0, 1.0);
            let on_text = x >= x0 && x < x0 + w && y >= y0 && y < y0 + 5 * SCALE && {
                let (gx, gy) = ((x - x0) / SCALE, (y - y0) / SCALE);
                gx % 4 < 3 && glyphs[gx / 4][gy] >> (2 - gx % 4) & 1 == 1
            };
            let dot = glyphs.is_empty() && d < c / 3.0;
            // Premultiplied BGRA: red (0xDD3333) or white, scaled by coverage.
            let (b, g, r) = if on_text || dot { (255.0, 255.0, 255.0) } else { (0x33 as f32, 0x33 as f32, 0xDD as f32) };
            let i = (y * SIZE + x) * 4;
            px[i..i + 4].copy_from_slice(&[(b * cover) as u8, (g * cover) as u8, (r * cover) as u8, (255.0 * cover) as u8]);
        }
    }
    px
}

/// Show `label` as the overlay badge on the taskbar button of the window `hwnd` (empty clears it). Call on the UI thread that owns the
/// window. Failures (no taskbar button yet, Explorer restarting) are ignored: the next change sets it again. No-op off Windows.
pub fn set_overlay(hwnd: isize, label: &str) {
    #[cfg(windows)]
    imp::set_overlay(hwnd, label);
    #[cfg(not(windows))]
    let _ = (hwnd, label);
}

/// What Windows knows about the user, each a quick local call.
#[cfg(windows)]
pub mod system {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTTIME};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    use windows::core::{PCWSTR, w};

    /// The short time as set in Settings > Time & language > Language & region ("h:mm tt", "HH:mm").
    pub fn short_time() -> Option<String> {
        let mut text = [0u16; 80]; // the longest there can be, its NUL included
        // SAFETY: no locale name means the user's own; the call writes at most `text.len()` units into `text`, which lives through it.
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SSHORTTIME, Some(&mut text[..])) };
        let n = usize::try_from(n).ok()?.checked_sub(1)?; // 0: it failed; else the length with the NUL
        Some(String::from_utf16_lossy(text.get(..n)?))
    }

    /// Milliseconds since the last input anywhere in this session.
    pub fn idle_ms() -> Option<u32> {
        let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: `last` is a valid LASTINPUTINFO with its size set, as the call asks, and lives through it.
        unsafe { GetLastInputInfo(&mut last).as_bool().then(|| GetTickCount().wrapping_sub(last.dwTime)) } // both wrap after 49.7 days
    }

    /// Settings > Accessibility > Visual effects > Animation effects is off.
    pub fn reduced_motion() -> Option<bool> {
        let mut on = 1i32;
        // SAFETY: this action writes one BOOL (an i32) to the pointer, which is valid for the whole call.
        let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        read.is_ok().then_some(on == 0)
    }

    /// Settings > Accessibility > Text size, in percent (100 to 225). Windows has no value until someone changes it.
    pub fn text_percent() -> Option<u32> {
        let (mut value, mut size) = (100u32, 4u32);
        // SAFETY: only a REG_DWORD is accepted, which is `size` (4) bytes, written to `value`; both live through the call.
        let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor"), RRF_RT_REG_DWORD, None, Some((&raw mut value).cast()), Some(&mut size)) };
        match read {
            ERROR_SUCCESS => Some(value),
            ERROR_FILE_NOT_FOUND => Some(100),
            _ => None,
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{SIZE, description, overlay_bitmap};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIcon, DestroyIcon, HICON};
    use windows::core::PCWSTR;

    pub fn set_overlay(hwnd: isize, label: &str) {
        let hwnd = HWND(hwnd as *mut _);
        let wide: Vec<u16> = description(label).encode_utf16().chain([0]).collect();
        let bgra = overlay_bitmap(label);
        let and_mask = [0u8; SIZE * SIZE / 8]; // all zero: the colour bitmap's alpha decides what shows
        // SAFETY: every pointer passed below is valid for the whole call: `bgra` holds SIZE*SIZE 32-bit pixels and `and_mask` SIZE*SIZE
        // bits (rows are 32-bit aligned because SIZE is 32), as CreateIcon reads them; `wide` is NUL-terminated and outlives
        // SetOverlayIcon, which copies the text; `hwnd` is only passed through (a stale handle makes the call fail, not crash). The icon is
        // destroyed once the shell has its own copy. COM is initialised for this thread first (winit already did: a second call is harmless).
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let Ok(list) = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) else { return };
            if list.HrInit().is_err() {
                return;
            }
            if label.is_empty() {
                let _ = list.SetOverlayIcon(hwnd, HICON::default(), PCWSTR::null());
                return;
            }
            let Ok(icon) = CreateIcon(None, SIZE as i32, SIZE as i32, 1, 32, and_mask.as_ptr(), bgra.as_ptr()) else { return };
            let _ = list.SetOverlayIcon(hwnd, icon, PCWSTR(wide.as_ptr()));
            let _ = DestroyIcon(icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_one_digit_then_nine_plus() {
        assert_eq!(overlay_text("1"), "1");
        assert_eq!(overlay_text("9"), "9");
        assert_eq!(overlay_text("10"), "9+");
        assert_eq!(overlay_text("99+"), "9+");
        assert_eq!(overlay_text("•"), "");
        assert_eq!(overlay_text(""), "");
    }

    #[test]
    fn descriptions_read_well() {
        assert_eq!(description("•"), "Unread messages");
        assert_eq!(description("1"), "1 unread mention");
        assert_eq!(description("99+"), "99+ unread mentions");
    }

    fn alpha(px: &[u8], x: usize, y: usize) -> u8 {
        px[(y * SIZE + x) * 4 + 3]
    }

    #[test]
    fn bitmap_is_a_circle_with_text() {
        for l in ["3", "9+", "•"] {
            let px = overlay_bitmap(l);
            assert_eq!(px.len(), SIZE * SIZE * 4);
            assert_eq!(alpha(&px, 0, 0), 0, "{l}: corner is transparent");
            assert_eq!(alpha(&px, SIZE / 2, 2), 255, "{l}: the circle is opaque near its top");
        }
        // The centre of a dot is white; of the plain circle edge-ish area it is red.
        let dot = overlay_bitmap("•");
        let i = (SIZE / 2 * SIZE + SIZE / 2) * 4;
        assert_eq!(&dot[i..i + 4], &[255, 255, 255, 255]);
        assert_eq!(&dot[(2 * SIZE + SIZE / 2) * 4..][..4], &[0x33, 0x33, 0xDD, 255]);
        // Text puts some white pixels in the circle, and "9+" more than "3".
        let white = |l| overlay_bitmap(l).chunks(4).filter(|p| p == &[255, 255, 255, 255]).count();
        assert!(white("3") > 10 && white("9+") > white("3"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_answers() {
        assert!(system::idle_ms().is_some());
        assert!(system::text_percent().is_some_and(|p| (100..=225).contains(&p)));
        assert!(system::reduced_motion().is_some());
    }

    #[test]
    fn every_glyph_is_three_wide() {
        for c in "0123456789+".chars() {
            assert!(glyph(c).unwrap().iter().all(|r| *r < 8), "{c}");
        }
    }
}
