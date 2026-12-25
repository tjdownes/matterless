// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Windows spell checker (`ISpellChecker`, Windows 8 and later), which runs on this computer. Call from one thread.
#![cfg(windows)]

use windows::Win32::Globalization::{GetUserDefaultLocaleName, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::core::{HSTRING, PCWSTR, PWSTR};

pub struct Checker(ISpellChecker);

impl Checker {
    /// The checker for the user's language, or else US English; `None` when Windows has neither.
    pub fn open() -> Option<Checker> {
        // SAFETY: plain COM calls with valid arguments; the buffer outlives the call that fills it.
        unsafe {
            // fails harmlessly when the window already started COM on this thread
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let mut name = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
            let n = GetUserDefaultLocaleName(&mut name).max(1) as usize;
            let user = HSTRING::from_wide(&name[..n - 1]);
            [user, HSTRING::from("en-US")].iter().find_map(|l| factory.CreateSpellChecker(l).ok()).map(Checker)
        }
    }

    pub fn correct(&self, word: &str) -> bool {
        // SAFETY: the string outlives the calls. `Next` leaves the out value empty when there is no error.
        unsafe {
            let Ok(errors) = self.0.Check(&HSTRING::from(word)) else { return true };
            let mut first = None;
            let _ = errors.Next(&mut first);
            first.is_none()
        }
    }

    pub fn suggest(&self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: every string the enumerator hands over is copied and then freed once with the COM allocator, as documented.
        unsafe {
            let Ok(list) = self.0.Suggest(&HSTRING::from(word)) else { return out };
            while out.len() < 8 {
                let mut item = [PWSTR::null()];
                let mut got = 0;
                let _ = list.Next(&mut item, Some(&mut got));
                if got == 0 || item[0].is_null() {
                    break;
                }
                out.extend(item[0].to_string());
                CoTaskMemFree(Some(item[0].0 as *const _));
            }
        }
        out
    }

    /// Add to the user's Windows dictionary.
    pub fn learn(&self, word: &str) {
        let word = HSTRING::from(word);
        // SAFETY: the string outlives the call.
        unsafe {
            let _ = self.0.Add(PCWSTR(word.as_ptr()));
        }
    }
}
