// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drafts that survive a channel switch and a restart (spec 049). The storage rules (bounds, owner) are in `store::Drafts`, with tests; this
//! is the app side. The live text stays where it always was (`App::draft`, `drafts`, a thread's `draft`, `thread_drafts`): once a frame the
//! saved copy is brought in line with it, and the settings file is written by the same throttled path as the remembered channel.
//! (This module is a child of the crate root, so it can reach `App`'s private fields.)

use super::*;

/// A hash of everything the saved drafts are made from (entry order does not matter), so a frame where nothing was typed costs no allocation.
fn fingerprint(owner: &str, current: &str, draft: &str, thread: (&str, &str), keep: bool, drafts: &HashMap<String, String>, thread_drafts: &HashMap<String, String>) -> u64 {
    use std::hash::{Hash, Hasher};
    let h = |parts: &[&str]| {
        let mut d = std::collections::hash_map::DefaultHasher::new();
        parts.hash(&mut d);
        d.finish()
    };
    let mut sum = h(&[owner, current, draft, thread.0, thread.1]).wrapping_add(u64::from(keep));
    sum = drafts.iter().fold(sum, |a, (k, v)| a.wrapping_add(h(&["c", k, v])));
    thread_drafts.iter().fold(sum, |a, (k, v)| a.wrapping_add(h(&["t", k, v])))
}

impl App {
    /// Whom the saved drafts belong to: this server and this user id. `None` until both are known.
    fn drafts_owner(&self) -> Option<String> {
        (self.logged_in && !self.server.is_empty() && !self.my_id().is_empty()).then(|| format!("{}\n{}", self.server, self.my_id()))
    }

    /// Drafts are written only when the setting allows it and "Stay signed in" is on (without it nothing of the session is kept).
    pub fn keeps_drafts(&self) -> bool {
        !self.settings.forget_drafts && self.stay
    }

    /// Bring the saved copy in line with the text in the message boxes (cheap; a write is only asked for when something changed).
    pub fn sync_drafts(&mut self) {
        let Some(owner) = self.drafts_owner() else { return };
        // nothing allocated while nothing changed: a fingerprint of everything the saved copy is made from (entry order does not matter)
        let fp = fingerprint(&owner, self.current.as_deref().unwrap_or(""), &self.draft, self.thread.as_ref().map_or(("", ""), |t| (t.root.as_str(), t.draft.as_str())), self.keeps_drafts(), &self.drafts, &self.thread_drafts);
        if self.drafts_fp == Some(fp) {
            return;
        }
        self.drafts_fp = Some(fp);
        if !self.keeps_drafts() {
            if self.draft_store != store::Drafts::default() {
                self.draft_store = store::Drafts::default(); // nothing unsent stays on the disk
                self.remember_dirty = true;
            }
            return;
        }
        let mut live: Vec<(String, &str)> = Vec::with_capacity(self.drafts.len() + self.thread_drafts.len() + 2);
        if let Some(c) = &self.current {
            live.push((format!("c:{c}"), self.draft.as_str()));
        }
        if let Some(th) = &self.thread {
            live.push((format!("t:{}", th.root), th.draft.as_str()));
        }
        live.extend(self.drafts.iter().filter(|(c, _)| self.current.as_ref() != Some(*c)).map(|(c, t)| (format!("c:{c}"), t.as_str())));
        live.extend(self.thread_drafts.iter().filter(|(r, _)| self.thread.as_ref().is_none_or(|th| th.root != **r)).map(|(r, t)| (format!("t:{r}"), t.as_str())));
        if self.draft_store.update(&owner, &live) {
            self.remember_dirty = true;
        }
    }

    /// After sign-in: put back what this user left unsent on this server. Run before the first channel opens (which takes its draft from here).
    pub fn restore_drafts(&mut self) {
        let Some(owner) = self.drafts_owner() else { return };
        let keep = self.keeps_drafts();
        for d in self.draft_store.for_owner(&owner).into_iter().filter(|_| keep) {
            let id = d.key.get(2..).unwrap_or_default();
            if id.is_empty() || safe_id(id).is_err() {
                continue; // a damaged or edited file never puts odd ids into the app
            }
            let map = if d.key.starts_with("c:") { &mut self.drafts } else if d.key.starts_with("t:") { &mut self.thread_drafts } else { continue };
            map.entry(id.to_string()).or_insert_with(|| d.text.clone());
        }
        self.sync_drafts(); // another owner's drafts are dropped here
    }

    /// Signing out on purpose: nothing unsent stays on the disk.
    pub fn wipe_drafts(&mut self) -> Option<String> {
        self.drafts.clear();
        self.draft.clear();
        self.thread_drafts.clear();
        if let Some(th) = self.thread.as_mut() {
            th.draft.clear();
        }
        self.draft_store = store::Drafts::default();
        self.remember_dirty = false;
        if self.server.is_empty() { None } else { self.config(&self.server).save().err() } // the caller shows a failure: the drafts are then still on the disk
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fingerprint_changes_with_any_text_and_not_with_order() {
        let m = |l: &[(&str, &str)]| l.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        let none = HashMap::new();
        let base = fingerprint("o", "c1", "hi", ("", ""), true, &m(&[("c2", "x"), ("c3", "y")]), &none);
        assert_eq!(base, fingerprint("o", "c1", "hi", ("", ""), true, &m(&[("c3", "y"), ("c2", "x")]), &none));
        assert_ne!(base, fingerprint("o", "c1", "hi!", ("", ""), true, &m(&[("c2", "x"), ("c3", "y")]), &none));
        assert_ne!(base, fingerprint("o", "c1", "hi", ("", ""), true, &m(&[("c2", "x"), ("c3", "z")]), &none));
        assert_ne!(base, fingerprint("o", "c1", "hi", ("", ""), false, &m(&[("c2", "x"), ("c3", "y")]), &none));
        assert_ne!(base, fingerprint("o", "c1", "hi", ("r", "t"), true, &m(&[("c2", "x"), ("c3", "y")]), &none));
        assert_ne!(base, fingerprint("o", "c1", "hi", ("", ""), true, &m(&[("c2", "x"), ("c3", "y")]), &m(&[("r", "t")])));
    }
}
