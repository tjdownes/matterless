// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Mentions, channel links and the check before opening a link that hides where it goes (spec 049). The rules that read the message are in
//! `markdown`; this is the app side: the names the rewrite needs, what a click on a mention does, and the question window.
//! (This module is a child of the crate root, so it can reach `App`'s private fields.)

use super::*;
use std::rc::Rc;

/// The `shown` text of a `Links::ask` that came from a slash command or a card's button (there is no link text to compare): the window words itself differently.
pub const COMMAND_ASK: &str = "An integration asked to open this page";

/// How messages name people and channels, and the question before a link that hides where it goes.
#[derive(Default)]
pub struct Links {
    /// The names that messages are styled with, what they were built from, and a number that changes when they do (see `refresh_known`).
    pub known: markdown::Known,
    pub known_key: (u64, u64, usize, usize, usize),
    /// The same with the stamps of the lists instead of hashes of their names.
    pub known_at: (u64, u64, usize, usize, usize),
    pub known_gen: u64,
    /// Links whose text shows another address than their destination (destination -> text), and the one being asked about (text, destination).
    pub guard: std::cell::RefCell<HashMap<String, String>>,
    pub ask: Option<(String, String)>,
    /// The destination the user just confirmed: it passes the guard once.
    pub ok: Option<String>,
}

impl App {
    /// Rebuild the names `markdown::prepare` styles when something that feeds them changed (cheap test each frame). Bumping `known_gen`
    /// makes the prepared messages that were drawn with the old names redo themselves.
    pub fn refresh_known(&mut self) {
        // nothing was touched: no hashing. (A touched list may still hold the same names, as after every new message: then only the hash is redone.)
        let at = (self.names.stamp(), self.channels.stamp(), self.team, self.server.len(), self.my_id().len());
        if at == self.links.known_at {
            return;
        }
        self.links.known_at = at;
        // names are hashed (not just counted) so that a rename shows too; the sum does not depend on the map's order
        let fp = |names: &mut dyn Iterator<Item = &str>| {
            use std::hash::{Hash, Hasher};
            names.fold(0u64, |a, n| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                n.hash(&mut h);
                a.wrapping_add(h.finish())
            })
        };
        let key = (fp(&mut self.names.values().map(String::as_str)), fp(&mut self.channels.iter().map(|c| c.name.as_str())), self.team, self.server.len(), self.my_id().len());
        if key == self.links.known_key {
            return;
        }
        self.links.known_key = key;
        self.links.known_gen += 1;
        let user_name = |n: &&String| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')); // "(unknown)" and odd names never match
        self.links.known = markdown::Known {
            users: Rc::new(self.names.values().filter(user_name).map(|n| n.to_ascii_lowercase()).collect()),
            me: self.me.as_ref().map_or(String::new(), |m| m.username.to_ascii_lowercase()),
            channels: Rc::new(self.channels.iter().filter(|c| matches!(c.kind.as_str(), "O" | "P")).map(|c| c.name.to_ascii_lowercase()).collect()),
            server: self.server.clone(),
            named: vec![],
            team: self.teams.get(self.team).map(|t| t.name.clone()).unwrap_or_default(),
        };
    }

    /// Once per frame, after the message list is drawn: clicks on `@name` links open the person's card, and a click on a link whose text
    /// shows another address than its destination is held back and asked about (`Links::ask`).
    pub fn guard_links(&mut self, ctx: &egui::Context) {
        for name in markdown::take_mentions(ctx) {
            let id = self.names.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)).map(|(id, _)| id.clone());
            if let Some(id) = id {
                self.open_profile(id); // @channel, @all, @here and people not known by name do nothing
            }
        }
        if let Some(tag) = markdown::take_tags(ctx).pop()
            && self.team_id().is_some()
        {
            // close the Saved and Pinned windows: a jump from a result would land behind them
            self.pins.close_lists();
            self.open_search(format!("#{tag}"));
            ctx.request_repaint(); // this runs after the frame was drawn
        }
        let confirmed = self.links.ok.take();
        let asked = markdown::take_disguised(ctx, &self.links.guard.borrow(), confirmed.as_deref());
        if self.links.ask.is_none() {
            self.links.ask = asked;
        }
        if let Some(e) = permalink::take_elsewhere(ctx, &self.servers.others, confirmed.as_deref()) {
            self.ask_elsewhere(e);
        }
    }

    /// "This link goes somewhere else than it says": shows both and opens only on a click on Open.
    pub fn link_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some((shown, dest)) = self.links.ask.clone() else { return };
        let site = url::Url::parse(&dest).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
        let from_command = shown == COMMAND_ASK;
        let imitates = markdown::imitates(&clean_to(&shown, usize::MAX));
        let title = match (from_command, imitates) {
            (true, _) => COMMAND_ASK,
            (_, true) => "This link is written with look-alike letters",
            _ => "This link goes somewhere else than it says",
        };
        let address = markdown::opener_url(&dest).unwrap_or_else(|| dest.clone()); // in the plain letters it is opened with (`xn--…`)
        let answer = kit::confirm(ui, dialog::Dialog::new("confirm_link", title), "Open anyway", true, |ui| {
            if !from_command {
                ui.label(RichText::new("The link shows:").color(pal().muted));
                ui.label(RichText::new(clean_to(&shown, 120)).color(pal().body));
                ui.add_space(4.0);
            }
            ui.label(RichText::new(if from_command { "It would open this site in your browser:" } else { "But it opens this site:" }).color(pal().muted));
            ui.label(RichText::new(kit::middle(&clean_to(&site, 400), 60)).strong().color(pal().warn_text));
            if imitates {
                ui.add(egui::Label::new(RichText::new("Some letters in it belong to another alphabet and only look like the usual ones.").color(pal().muted)).wrap());
            }
            ui.add(egui::Label::new(RichText::new(clean_to(&address, 400)).size(12.0).color(pal().faint)).wrap());
            true
        });
        if answer.is_some() {
            self.links.ask = None;
        }
        if answer == Some(true) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(dest.clone())); // `guard_links` lets this one through, then the usual filter checks it
            self.links.ok = Some(dest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_names_follow_every_change_and_nothing_else_redoes_the_messages() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        (app.me, *app.channels, app.teams) = (Some(demo::me()), demo::channels(), demo::teams());
        app.names.insert("u1".into(), "ann".into());
        let refreshed = |app: &mut App| {
            let was = app.links.known_gen;
            app.refresh_known();
            app.links.known_gen - was
        };
        assert_eq!((refreshed(&mut app), refreshed(&mut app)), (1, 0));
        assert!(app.links.known.users.contains("ann"));
        app.names.insert("u1".into(), "ann.new".into());
        assert_eq!(refreshed(&mut app), 1);
        assert!(app.links.known.users.contains("ann.new") && !app.links.known.users.contains("ann"));
        app.channels.iter_mut().find(|c| c.kind == "O").unwrap().name = "renamed".into();
        assert_eq!(refreshed(&mut app), 1);
        assert!(app.links.known.channels.contains("renamed"));
        app.channels[0].last_post_at += 1; // a new message: no name changed
        assert_eq!(refreshed(&mut app), 0);
        app.team = 1;
        assert_eq!(refreshed(&mut app), 1);
        app.channels.retain(|c| c.name != "renamed");
        assert_eq!(refreshed(&mut app), 1);
        assert!(!app.links.known.channels.contains("renamed"));
    }
}
