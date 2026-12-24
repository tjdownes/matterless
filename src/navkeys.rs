// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The keys of the web and desktop clients for moving around: focus the message box, back and forward through the channels I visited,
//! previous and next team, react to the newest message, channel info.

use super::*;

/// Most channels kept to go back to.
const VISITS_MAX: usize = 50;

/// The channels visited since sign-in, as (team id, channel id), and where in that list I am.
#[derive(Default)]
pub(crate) struct Visits {
    list: Vec<(String, String)>,
    at: usize,
}

impl Visits {
    /// A channel was opened. Going somewhere new after going back forgets what was ahead.
    pub(crate) fn visit(&mut self, team: &str, channel: &str) {
        if self.list.get(self.at).is_some_and(|(t, c)| t == team && c == channel) {
            return;
        }
        self.list.truncate(self.at + 1);
        self.list.push((team.into(), channel.into()));
        if self.list.len() > VISITS_MAX {
            self.list.remove(0);
        }
        self.at = self.list.len() - 1;
    }

    /// I am no longer in the channel: take it out of the list, staying at the same place.
    pub(crate) fn forget(&mut self, channel: &str) {
        let before = self.list.iter().take(self.at).filter(|(_, c)| c == channel).count();
        self.list.retain(|(_, c)| c != channel);
        self.at = (self.at - before).min(self.list.len().saturating_sub(1));
    }

    /// The next place back or forward that `ok` accepts; the ones it refuses are forgotten.
    fn step(&mut self, back: bool, ok: impl Fn(&str, &str) -> bool) -> Option<(String, String)> {
        loop {
            let next = if back { self.at.checked_sub(1)? } else { self.at + 1 };
            let (team, channel) = self.list.get(next)?;
            if ok(team, channel) {
                self.at = next;
                return Some(self.list[next].clone());
            }
            self.list.remove(next);
            if back {
                self.at -= 1;
            }
        }
    }
}

impl App {
    /// Called by `shortcuts` while no window has the keyboard. `in_reply`: the reply box has the cursor.
    pub(crate) fn nav_keys(&mut self, ui: &egui::Ui, in_reply: bool) {
        use egui::{Key, Modifiers as M};
        let mac = cfg!(target_os = "macos");
        let pressed = |m: M, k: Key| ui.input_mut(|i| i.consume_key(m, k));
        // Cmd+Alt+Up / Down: the previous / next team on the rail, wrapping
        let (up, down) = (pressed(M::COMMAND | M::ALT, Key::ArrowUp), pressed(M::COMMAND | M::ALT, Key::ArrowDown));
        let n = self.teams.len();
        if (up || down) && n > 1 {
            self.select_team((self.team + if down { 1 } else { n - 1 }) % n);
        }
        // the desktop client's History menu keys
        let (back, forward) = if mac {
            (pressed(M::COMMAND, Key::OpenBracket), pressed(M::COMMAND, Key::CloseBracket))
        } else if ui.input(|i| i.modifiers.shift) {
            (false, false) // Alt+Shift+Left / Right selects words
        } else {
            (pressed(M::ALT, Key::ArrowLeft), pressed(M::ALT, Key::ArrowRight))
        };
        if back || forward {
            self.go_history(back);
        }
        // Cmd+L (the web client's Ctrl+Shift+L is Browse channels here): the cursor to the message box
        if ui.input_mut(|i| !i.modifiers.shift && !i.modifiers.alt && i.consume_key(M::COMMAND, Key::L))
            && let Some(id) = self.box_ids[0]
        {
            ui.ctx().memory_mut(|m| m.request_focus(id));
        }
        // Cmd+Shift+\ (the logical key with Shift may be `|`)
        let react = pressed(M::COMMAND | M::SHIFT, Key::Backslash) || pressed(M::COMMAND | M::SHIFT, Key::Pipe);
        if react && !egui::Popup::is_any_open(ui.ctx()) {
            self.react_to_last(in_reply);
        }
        if pressed(M::COMMAND | if mac { M::SHIFT } else { M::ALT }, Key::I) {
            self.open_details();
        }
    }

    /// The emoji picker for the newest message of the thread (`in_reply`) or the channel.
    fn react_to_last(&mut self, in_reply: bool) {
        let usable = |p: &&Post| !p.is_system() && !priority::is_burn(p) && safe_id(&p.id).is_ok();
        let post = match &self.thread {
            Some(th) if in_reply => th.posts.iter().rev().find(usable),
            _ => channel_posts(&self.posts, None).into_iter().rev().find(usable),
        };
        if let Some(id) = post.map(|p| p.id.clone()) {
            self.picker = Some((PickFor::Reaction(id), String::new(), true));
        }
    }

    /// Back or forward through the visited channels, switching team when needed.
    fn go_history(&mut self, back: bool) {
        let (Some(here), Some(team)) = (self.current.clone(), self.team_id().map(String::from)) else { return }; // (None: a team is still loading)
        let (teams, channels) = (&self.teams, &self.channels);
        let ok = |t: &str, c: &str| if t == team { c != here && channels.iter().any(|x| x.id == c) } else { teams.iter().any(|x| x.id == t) };
        let Some((to_team, to)) = self.visits.step(back, ok) else { return };
        if to_team == team {
            self.open_channel(to);
        } else if let Some(i) = self.teams.iter().position(|t| t.id == to_team) {
            self.last_channels.insert(to_team, to); // the team's channel list opens this one when it arrives
            self.select_team(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_go_back_forward_skip_the_gone_and_are_capped() {
        let mut v = Visits::default();
        assert_eq!(v.step(true, |_, _| true), None);
        for c in ["a", "a", "b", "c"] {
            v.visit("t", c);
        }
        let ch = |x: Option<(String, String)>| x.map(|x| x.1);
        assert_eq!(ch(v.step(true, |_, c| c != "b")).as_deref(), Some("a")); // b is gone: skipped and forgotten
        assert_eq!(ch(v.step(true, |_, _| true)), None);
        assert_eq!(ch(v.step(false, |_, _| true)).as_deref(), Some("c"));
        assert_eq!(ch(v.step(false, |_, _| true)), None);
        v.step(true, |_, _| true);
        v.visit("t", "d"); // somewhere new: c is no longer ahead
        assert_eq!(ch(v.step(false, |_, _| true)), None);
        assert_eq!(ch(v.step(true, |_, _| true)).as_deref(), Some("a"));
        for n in 0..100 {
            v.visit("t", &n.to_string());
        }
        assert_eq!((v.list.len(), v.at), (VISITS_MAX, VISITS_MAX - 1));

        // a channel I left is taken out without moving me or cutting what is ahead
        let mut v = Visits::default();
        for (t, c) in [("t", "a"), ("u", "gone"), ("t", "b"), ("t", "c")] {
            v.visit(t, c);
        }
        v.step(true, |_, _| true); // at b
        v.forget("gone");
        assert_eq!(ch(v.step(false, |_, _| true)).as_deref(), Some("c"));
        v.forget("c"); // the one I am at, the last
        assert_eq!(ch(v.step(true, |_, _| true)).as_deref(), Some("a"));
        v.forget("a");
        v.forget("b");
        assert_eq!(ch(v.step(false, |_, _| true)), None);
        assert_eq!((v.list.len(), v.at), (0, 0));
    }

    #[test]
    fn the_keys_in_the_demo_window() {
        use egui::{Key, Modifiers as M};
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let frame = |app: &mut App, events: Vec<egui::Event>| ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.main_ui(ui)).textures_delta.clear();
        let press = |app: &mut App, key: Key, modifiers: M| {
            for (pressed, m) in [(true, modifiers), (false, M::NONE)] {
                frame(app, vec![egui::Event::ModifiersChanged(m), egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }]);
            }
            frame(app, vec![]);
        };
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        let (tx, _sent) = std::sync::mpsc::channel();
        app.tx = tx; // nothing answers from here on
        let first = app.current.clone().unwrap();
        let other = app.channels.iter().find(|c| c.id != first).unwrap().id.clone();

        press(&mut app, Key::L, M::COMMAND);
        assert_eq!(ctx.memory(|m| m.focused()), app.box_ids[0]);

        // the newest message gets the picker, also when Shift turns the key into `|`
        let last = channel_posts(&app.posts, None).into_iter().rev().find(|p| !p.is_system()).expect("demo messages").id.clone();
        for key in [Key::Backslash, Key::Pipe] {
            press(&mut app, key, M::COMMAND | M::SHIFT);
            assert!(matches!(app.picker, Some((PickFor::Reaction(ref id), ..)) if *id == last));
            app.picker = None;
        }

        let (back, fwd, bm) = if cfg!(target_os = "macos") { (Key::OpenBracket, Key::CloseBracket, M::COMMAND) } else { (Key::ArrowLeft, Key::ArrowRight, M::ALT) };
        press(&mut app, back, bm); // nowhere to go yet
        assert_eq!(app.current.as_ref(), Some(&first));
        app.open_channel(other.clone());
        press(&mut app, back, bm);
        assert_eq!(app.current.as_ref(), Some(&first));
        press(&mut app, fwd, bm);
        assert_eq!(app.current.as_ref(), Some(&other));
        press(&mut app, back, bm);

        let info = M::COMMAND | if cfg!(target_os = "macos") { M::SHIFT } else { M::ALT };
        press(&mut app, Key::I, info);
        assert!(app.details.is_some());
        app.details = None;

        // back into another team switches to it and leaves the channel for its list to open
        let (there, here_team) = (app.teams[(app.team + 1) % app.teams.len()].id.clone(), app.team_id().unwrap().to_string());
        app.visits = Visits::default();
        app.visits.visit(&there, "c1");
        app.visits.visit(&here_team, &first);
        press(&mut app, back, bm);
        assert_eq!(app.team_id(), Some(there.as_str()));
        assert_eq!(app.last_channels.get(&there).map(String::as_str), Some("c1"));

        // leaving a channel takes it out of the history
        app.visits.visit("t", "left");
        app.forget_channel("left");
        assert!(app.visits.list.iter().all(|(_, c)| c != "left"));

        // a forward / reminder window or a team window keeps the moving keys: what was typed there stays
        app.open_channel(other.clone());
        let (team, here) = (app.team, app.current.clone());
        let blocked = |app: &mut App| {
            press(app, back, bm);
            press(app, Key::ArrowDown, M::COMMAND | M::ALT);
            press(app, Key::Num2, M::COMMAND);
            assert_eq!((app.team, &app.current), (team, &here));
        };
        app.post_dlg = Some(forward::PostDlg::Remind { post: last.clone(), when: "typed".into() });
        blocked(&mut app);
        assert!(app.post_dlg.is_some());
        app.post_dlg = None;
        app.open_create_team();
        assert!(app.team_modal());
        blocked(&mut app);
        app.team_dlg = None;

        // teams wrap both ways, and Cmd+Alt+arrows are not channel steps or recall
        let n = app.teams.len();
        assert!(n > 1);
        let start = app.team;
        press(&mut app, Key::ArrowUp, M::COMMAND | M::ALT);
        assert_eq!(app.team, (start + n - 1) % n);
        press(&mut app, Key::ArrowDown, M::COMMAND | M::ALT);
        assert_eq!(app.team, start);
    }
}
