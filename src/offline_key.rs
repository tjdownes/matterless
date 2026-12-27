// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The encryption of the saved copies (`offline`): AES-256-GCM with one random key for this user of this computer, which is in the
//! keychain and in memory, never in a file. Without it nothing is written and nothing can be read.

use crate::offline_dir::lock;
use crate::store;
use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use std::path::Path;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

const KEY_LEN: usize = 32;
/// What a file has more than its text: the nonce before it and the tag after it.
pub const EXTRA: usize = NONCE_LEN + 16;

type Key = Arc<RandomizedNonceKey>;

/// The key as the switch in Settings wants it, and what the keychain said.
struct Keeper {
    /// Held while the keychain is asked: it may ask the user first. Never by the window's thread.
    asking: Mutex<()>,
    now: Mutex<Now>,
}

struct Now {
    wanted: bool,
    /// `None`: not asked yet. An error is not asked about again until the switch is used.
    key: Option<Result<Key, String>>,
}

static KEEPER: Keeper = Keeper::new();

impl Keeper {
    const fn new() -> Self {
        Self { asking: Mutex::new(()), now: Mutex::new(Now { wanted: false, key: None }) }
    }

    fn want(&self, on: bool) {
        let mut now = lock(&self.now);
        if now.wanted != on {
            *now = Now { wanted: on, key: None };
        }
    }

    /// Whatever the order of the threads that come here, the last `want` counts.
    fn settle(&self, get: impl Fn() -> Result<Option<Vec<u8>>, String>, set: impl FnOnce(&[u8]) -> Result<(), String>, clear: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let _one = lock(&self.asking);
        {
            let now = lock(&self.now);
            match &now.key {
                Some(known) => return known.as_ref().map(|_| ()).map_err(Clone::clone),
                None if !now.wanted => {
                    drop(now);
                    return clear();
                }
                None => {}
            }
        }
        let key = fetch(get, set).map_err(|e| format!("Messages are not kept for reading offline: {e}"));
        let said = key.as_ref().map(|_| ()).map_err(Clone::clone);
        let mut now = lock(&self.now);
        if now.wanted {
            now.key = Some(key);
        }
        said
    }
}

/// The key in the keychain; a new one if there is none, or a damaged one. What is there after saving counts: another running app may have made
/// one at the same moment. shortcut: one that saves later still wins, and the next start deletes what was sealed with the other.
fn fetch(get: impl Fn() -> Result<Option<Vec<u8>>, String>, set: impl FnOnce(&[u8]) -> Result<(), String>) -> Result<Key, String> {
    let saved = || Ok::<_, String>(get()?.map(Zeroizing::new).filter(|b| b.len() == KEY_LEN));
    if let Some(b) = saved()? {
        return cipher(&b);
    }
    let mut b = Zeroizing::new([0; KEY_LEN]);
    getrandom::fill(&mut *b).map_err(|e| e.to_string())?;
    set(&*b)?;
    cipher(&saved()?.ok_or("the keychain did not keep their key")?)
}

fn cipher(key: &[u8]) -> Result<Key, String> {
    RandomizedNonceKey::new(&AES_256_GCM, key).map(Arc::new).map_err(|_| "the key cannot be used".into())
}

/// Whether copies are to be kept. Off: the key is forgotten here at once, and by the keychain with the next `settle`.
pub fn want(on: bool) {
    KEEPER.want(on);
}

pub fn wanted() -> bool {
    lock(&KEEPER.now).wanted
}

/// Fetch the key, make it the first time, or delete it. Not on the window's thread.
pub fn settle() -> Result<(), String> {
    #[cfg(test)]
    if TEST.get() == State::Ready {
        return Ok(()); // (as `state` and `key` say: also for a whole app with its start, in the server tests)
    }
    KEEPER.settle(store::copy_key_get, store::copy_key_set, store::copy_key_clear)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Ready,
    /// The keychain has not answered.
    Pending,
    Refused,
}

#[cfg(test)]
thread_local! {
    /// What a test says the keychain said: a test run never asks it.
    pub static TEST: std::cell::Cell<State> = const { std::cell::Cell::new(State::Ready) };
}

pub fn state() -> State {
    #[cfg(test)]
    return TEST.get();
    #[cfg(not(test))]
    match lock(&KEEPER.now).key {
        Some(Ok(_)) => State::Ready,
        None => State::Pending,
        Some(Err(_)) => State::Refused,
    }
}

fn key() -> Option<Key> {
    #[cfg(test)]
    return cipher(&[7; KEY_LEN]).ok();
    #[cfg(not(test))]
    lock(&KEEPER.now).key.as_ref()?.as_ref().ok().cloned()
}

/// What a file is sealed for: its server's folder, its user's and its name. In the place of another it cannot be opened.
fn place(file: &Path) -> Vec<u8> {
    let mut names: Vec<_> = file.components().rev().take(3).map(|c| c.as_os_str().to_string_lossy()).collect();
    names.reverse();
    names.join("/").into_bytes()
}

/// `data` as `file` is to hold it. The nonce is a new random one each time.
pub fn seal(file: &Path, data: Vec<u8>) -> Option<Vec<u8>> {
    seal_with(&*key()?, file, data)
}

fn seal_with(key: &RandomizedNonceKey, file: &Path, mut data: Vec<u8>) -> Option<Vec<u8>> {
    let nonce = key.seal_in_place_append_tag(Aad::from(place(file)), &mut data).ok()?;
    Some([nonce.as_ref().as_slice(), &data].concat())
}

/// What `seal` was given; nothing if one bit of it, its place or the key is another.
pub fn open(file: &Path, data: Vec<u8>) -> Option<Vec<u8>> {
    open_with(&*key()?, file, data)
}

fn open_with(key: &RandomizedNonceKey, file: &Path, mut data: Vec<u8>) -> Option<Vec<u8>> {
    let (nonce, sealed) = data.split_at_mut_checked(NONCE_LEN)?;
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    key.open_in_place(nonce, Aad::from(place(file)), sealed).ok().map(|text| text.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_sealed_file_opens_only_unchanged_in_its_place_and_with_its_key() {
        let (key, other) = (cipher(&[1; KEY_LEN]).unwrap(), cipher(&[2; KEY_LEN]).unwrap());
        let file = Path::new("/x/offline/server/u-me/c-one.bin");
        let sealed = seal_with(&key, file, b"the password is hunter2".to_vec()).unwrap();
        assert_eq!(sealed.len(), 23 + EXTRA);
        assert!(!sealed.windows(7).any(|w| w == b"hunter2"));
        assert_eq!(open_with(&key, file, sealed.clone()).unwrap(), b"the password is hunter2");
        assert_eq!(open_with(&key, Path::new("/moved/offline/server/u-me/c-one.bin"), sealed.clone()).unwrap().len(), 23);
        for n in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[n] ^= 1;
            assert!(open_with(&key, file, bad).is_none(), "byte {n}");
            assert!(open_with(&key, file, sealed[..n].to_vec()).is_none(), "cut to {n}");
        }
        assert!(open_with(&other, file, sealed.clone()).is_none());
        for place in ["/x/offline/server/u-me/c-two.bin", "/x/offline/server/u-you/c-one.bin", "/x/offline/elsewhere/u-me/c-one.bin"] {
            assert!(open_with(&key, Path::new(place), sealed.clone()).is_none(), "{place}");
        }
        // the same text again: another nonce, another file
        let nonces: std::collections::HashSet<Vec<u8>> = (0..1000).map(|_| seal_with(&key, file, vec![]).unwrap()[..NONCE_LEN].to_vec()).collect();
        assert_eq!(nonces.len(), 1000);
    }

    #[test]
    fn the_key_is_made_once_and_goes_with_the_switch() {
        let chain = RefCell::new(None::<Vec<u8>>);
        let asked = RefCell::new(0);
        let settle = |k: &Keeper| k.settle(|| { *asked.borrow_mut() += 1; Ok(chain.borrow().clone()) }, |b| { *chain.borrow_mut() = Some(b.to_vec()); Ok(()) }, || { *chain.borrow_mut() = None; Ok(()) });
        let has = |k: &Keeper| matches!(lock(&k.now).key, Some(Ok(_)));
        let k = Keeper::new();
        k.want(true);
        assert!(!has(&k) && chain.borrow().is_none(), "nothing before the keychain has it");
        settle(&k).unwrap();
        let first = chain.borrow().clone().unwrap();
        assert!(has(&k) && first.len() == KEY_LEN && first != [0; KEY_LEN]);
        assert_eq!(*asked.borrow(), 2, "read back once");
        settle(&k).unwrap();
        assert_eq!(*asked.borrow(), 2);
        // the next start finds it; a damaged one is replaced
        let next = Keeper::new();
        next.want(true);
        settle(&next).unwrap();
        assert_eq!(chain.borrow().as_ref(), Some(&first));
        *chain.borrow_mut() = Some(vec![1; 5]);
        let next = Keeper::new();
        next.want(true);
        settle(&next).unwrap();
        assert!(chain.borrow().as_ref().is_some_and(|b| b.len() == KEY_LEN && *b != first));
        // off: gone here at once, then from the keychain
        next.want(false);
        assert!(!has(&next) && chain.borrow().is_some());
        settle(&next).unwrap();
        assert!(chain.borrow().is_none() && !has(&next));
        // switched off while the keychain asks the user: no key is left in use
        let k = Keeper::new();
        k.want(true);
        k.settle(|| { k.want(false); Ok(first.clone().into()) }, |_| Ok(()), || Ok(())).unwrap();
        assert!(!has(&k));
    }

    #[test]
    fn the_key_that_the_keychain_has_after_saving_is_used() {
        // another app saved its own right after this one
        let chain = RefCell::new(None::<Vec<u8>>);
        let key = fetch(|| Ok(chain.borrow().clone()), |_| { *chain.borrow_mut() = Some(vec![9; KEY_LEN]); Ok(()) }).unwrap();
        let file = Path::new("/x/s/u/c");
        assert!(open_with(&cipher(&[9; KEY_LEN]).unwrap(), file, seal_with(&key, file, b"text".to_vec()).unwrap()).is_some());
        assert!(fetch(|| Ok(None), |_| Ok(())).is_err(), "not kept: not used");
    }

    #[test]
    fn a_refused_keychain_means_no_key_and_is_asked_once() {
        let k = Keeper::new();
        k.want(true);
        let refuse = || k.settle(|| Err("denied".into()), |_| panic!("no key is made"), || panic!("nor deleted"));
        assert_eq!(refuse(), Err("Messages are not kept for reading offline: denied".into()));
        assert!(k.settle(|| panic!("asked again"), |_| Ok(()), || Ok(())).is_err());
        // nor is one used that could not be saved
        k.want(false);
        k.want(true);
        assert!(k.settle(|| Ok(None), |_| Err("full".into()), || Ok(())).is_err());
        assert!(matches!(lock(&k.now).key, Some(Err(_))));
        // a test run has a key of its own and no keychain, as with MATTERLESS_NO_KEYCHAIN=1
        assert!(super::settle().is_ok());
        assert!(store::copy_key_get().is_err() && store::copy_key_set(&[1]).is_err() && store::copy_key_clear().is_ok());
    }
}
