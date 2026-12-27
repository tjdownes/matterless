// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The settings pages, the Feature Flags page and the All Settings page, all drawn from `config.rs`. Edits are kept per setting until they
//! are saved, discarded or the console closes; secrets typed and not saved are dropped on leaving the page.
//! shortcut: egui and the per-frame copies of a typed secret are not overwritten (as for a temporary password, `actions.rs`).
use super::actions::Secret;
use super::brand;
use super::config::{Ans, CLEAR, Change, Field, Input, Loaded, PAGES, Req, changes, diff_line, needs_restart, password_rule};
use super::confirm::{Answer, Confirm};
use super::env_actions::{self, Action};
use super::list::{FORM_W, friendly, sticky};
use crate::kit;
use crate::post_view::clean_to;
use crate::settings::pal;
use eframe::egui::{self, RichText};
use std::collections::HashMap;

const FORBIDDEN: &str = "The server does not let you do this. Ask a system administrator for permission.";
const RISK: &str = "Some of these changes can lock people (including you) out or break the server. Check each line.";

/// The page with the button that revokes non-compliant tokens.
const TOKENS_PAGE: &str = "integrations";

#[derive(Default)]
pub struct State {
    /// Counts requests: only the answer to the newest one is used.
    seq: u64,
    loading: bool,
    saving: bool,
    loaded: Option<Loaded>,
    edits: HashMap<&'static str, Secret>,
    /// Why the last request failed.
    error: Option<String>,
    /// The setting the server refused the last save for, and its words: shown beside it until it is edited or something else is sent.
    refused: Option<(&'static str, String)>,
    /// What the last save did.
    notice: Option<String>,
    /// The page drawn last.
    page: &'static str,
    /// The open question and the request it would send.
    confirm: Option<(Confirm, Req)>,
    /// The settings on their way, and whether they need a server restart.
    sent: (Vec<&'static str>, bool),
    /// Tokens that break the maximum lifetime, just counted: the question about revoking them is due.
    tokens: Option<u64>,
    /// The brand image, on the Customization page.
    pub brand: brand::State,
}

/// The pages that show their settings in a folded section above a list of their own.
pub fn folded(page: &str) -> bool {
    matches!(page, "plugins" | "bots")
}

/// The pages this module draws.
pub fn draws(page: &str) -> bool {
    page == "flags" || page == "all_settings" || PAGES.iter().any(|p| p.0 == page)
}

impl State {
    /// The console closed: everything is dropped but the count, and a save on its way, whose answer must still be told.
    pub fn reset(&mut self) {
        let seq = if self.saving { self.seq } else { self.seq + 1 };
        *self = State { seq, saving: self.saving, sent: std::mem::take(&mut self.sent), ..Default::default() };
    }

    /// `seq` is the save on its way.
    pub fn awaits_save(&self, seq: u64) -> bool {
        self.saving && seq == self.seq
    }

    /// What the last save came to, in one line.
    pub fn outcome(&self) -> Option<&str> {
        self.error.as_deref().or(self.notice.as_deref())
    }

    pub fn shown_page(&mut self, page: &'static str) {
        if page != self.page {
            self.edits.retain(|path, _| !PAGES.iter().flat_map(|p| p.1).any(|f| f.path == *path && matches!(f.input, Input::Secret)));
            (self.page, self.notice, self.confirm, self.tokens) = (page, None, None, None);
        }
    }

    /// Edits that closing the console would lose: not a secret typed and erased again, not what is on its way to the server.
    fn pending(&self) -> impl Iterator<Item = &&'static str> {
        let secret = |path: &str| PAGES.iter().flat_map(|p| p.1).any(|f| f.path == path && matches!(f.input, Input::Secret));
        self.edits.iter().filter(move |(path, v)| !(v.0.is_empty() && secret(path)) && !(self.saving && self.sent.0.contains(path))).map(|e| e.0)
    }

    pub fn unsaved(&self) -> bool {
        self.pending().next().is_some()
    }

    /// The pages holding unsaved edits, for the menu.
    pub fn edited_pages(&self) -> Vec<&'static str> {
        PAGES.iter().filter(|p| self.pending().any(|path| p.1.iter().any(|f| f.path == *path))).map(|p| p.0).collect()
    }

    /// Page `page` holds a typed secret, which leaving the page drops.
    pub fn secret_on(&self, page: &str) -> bool {
        PAGES.iter().filter(|p| p.0 == page).flat_map(|p| p.1).any(|f| matches!(f.input, Input::Secret) && self.pending().any(|path| *path == f.path))
    }

    /// Tests: as if `value` had been typed into the setting at `path`.
    #[cfg(test)]
    pub fn type_draft(&mut self, path: &'static str, value: &str) {
        self.edits.insert(path, Secret(value.into()));
    }

    /// Tests: a save is on its way; its number.
    #[cfg(test)]
    pub fn sent(&mut self) -> u64 {
        self.request(Req::Save(Vec::new())).0
    }

    pub fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    fn request(&mut self, req: Req) -> (u64, Req) {
        self.seq += 1;
        (self.error, self.refused) = (None, None);
        match req {
            Req::Load | Req::CountTokens | Req::Brand(brand::Req::Load) => self.loading = true,
            Req::Save(_) => self.saving = true,
            // counts as a write on its way: nothing else is sent meanwhile, and its outcome is still told after closing
            Req::Run(_) | Req::RevokeTokens(_) | Req::Brand(_) => (self.saving, self.sent, self.notice) = (true, Default::default(), None),
        }
        (self.seq, req)
    }

    /// The picker gave a file for the brand image. With another question open the file is dropped.
    pub fn brand_picked(&mut self, server: &str, path: std::path::PathBuf) {
        if self.confirm.is_none() {
            self.confirm = Some(brand::ask_set(server, path));
        }
    }

    /// An answer from the worker. True when the server refused, so that my permissions are read again.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> bool {
        if seq != self.seq {
            return false;
        }
        let saved = std::mem::take(&mut self.saving);
        self.loading = false;
        match r {
            Ok(Ans::Loaded(l)) => self.loaded = Some(*l),
            Ok(Ans::Brand(image)) => self.brand.loaded(image),
            Ok(Ans::BrandChanged(done)) => {
                self.notice = Some(done.into());
                self.brand.forget();
            }
            Ok(Ans::BrandUnsure(e)) => {
                self.error = Some(e);
                self.brand.forget();
            }
            Ok(Ans::Refused(path, e)) => {
                self.error = Some(format!("{e} Nothing was saved."));
                self.refused = Some((path, e));
            }
            Ok(Ans::Revoked(Some(n))) => self.notice = Some(format!("Personal access tokens revoked: {n}.")),
            Ok(Ans::Revoked(None)) => self.notice = Some("The server accepted this but did not say how many tokens it revoked. Press the button again to count what is left.".into()),
            Ok(Ans::Tokens(_)) if self.page != TOKENS_PAGE => {} // the page was left: no question about it on another one
            Ok(Ans::Tokens(0)) => self.notice = Some("No personal access token breaks the saved maximum lifetime (or none is set): nothing to revoke.".into()),
            Ok(Ans::Tokens(n)) => self.tokens = Some(n),
            Ok(Ans::Ran(action, after)) => {
                self.notice = Some(action.done().into());
                // read again on the next frame when it could not be read here
                if action.changes_config() {
                    self.loaded = after.map(|l| *l);
                }
            }
            Ok(Ans::Saved(after, ignored)) => {
                let restart = if self.sent.1 { " Some of these may take effect only after a server restart." } else { "" };
                self.notice = Some(match &after {
                    None => "Saved, but the settings could not be read back. Reload to see them.".into(),
                    Some(_) if !ignored.is_empty() => format!("The server did not change: {}. Your roles may not allow it.{restart}", ignored.join(", ")),
                    Some(_) => format!("Saved.{restart}"),
                });
                self.sent.0.iter().for_each(|path| drop(self.edits.remove(path)));
                self.loaded = after.map(|l| *l);
            }
            Err(e) => {
                let forbidden = crate::api::status(&e) == Some(403);
                let e = friendly(&e, FORBIDDEN);
                // after a failed save nobody knows for sure what the server holds: the edits stay, the values are read again on request
                self.error = Some(if saved && !self.sent.0.is_empty() { format!("{e} Check with Reload before saving again.") } else { e });
                return forbidden;
            }
        }
        false
    }

    /// The question before a save; `may` is whether the page may still be changed. Returns the request when confirmed.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: bool) -> Option<(u64, Req)> {
        let (mut c, w) = self.confirm.take()?;
        let may = if matches!(w, Req::Brand(_)) { self.brand.may } else { may };
        match c.show(ui) {
            Answer::Pending => self.confirm = Some((c, w)),
            Answer::Cancelled => {}
            Answer::Confirmed if !may || self.saving || self.loading => self.error = Some("Nothing was sent: your permissions changed, or another request is still on its way.".into()),
            Answer::Confirmed => {
                if let Req::Save(w) = &w {
                    self.sent = (w.iter().map(|c| c.field.path).collect(), needs_restart(w));
                }
                return Some(self.request(w));
            }
        }
        None
    }
}

/// The dialog for `changes` on page `title`: every changed setting, the risks, and a word to type when there is one.
fn question(server: &str, title: &str, changes: &[Change]) -> Confirm {
    let mut lines: Vec<String> = changes.iter().map(diff_line).collect();
    let mut risks: Vec<&str> = changes.iter().filter_map(|c| c.field.risk).collect();
    risks.dedup();
    lines.extend(risks.iter().map(|r| format!("Warning: {r}")));
    let effect = "Writes only the settings below to the server's configuration; they apply to everyone.";
    let c = Confirm::new(server, "Save", &format!("{title} settings"), effect).button("Save changes").details(lines);
    if risks.is_empty() { c } else { c.risk(RISK).typed("APPLY") }
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(pal().muted)).wrap());
}

/// One setting. The edit is kept only while it differs from nothing: a value put back to the server's is not a change.
fn row(ui: &mut egui::Ui, field: &'static Field, loaded: &Loaded, edits: &mut HashMap<&'static str, Secret>, refused: &mut Option<(&'static str, String)>, can_write: bool) {
    let error = refused.as_ref().filter(|r| r.0 == field.path).map_or("", |r| &r.1);
    let Some(was) = loaded.text(field) else {
        muted(ui, &format!("{}: not available", field.label));
        return;
    };
    let locked = loaded.locked(field.path);
    let secret = matches!(field.input, Input::Secret);
    let enabled = can_write && !locked && !matches!(field.input, Input::Fixed);
    // a secret's box starts empty: what is there is never shown
    // (this frame's copies may hold a typed secret: both are overwritten when dropped)
    let (mut now, mut before) = (Secret::default(), Secret::default());
    now.0.push_str(edits.get(field.path).map_or(if secret { "" } else { &was }, |s| &s.0));
    before.0.push_str(&now.0);
    let mut help = if locked { "Locked: set by an environment variable." } else { "" }.to_string();
    if secret {
        help = format!("{}. {}", if was.is_empty() { "Not set" } else { "Set" }, if help.is_empty() { "Leave empty to keep it." } else { &help });
    }
    match field.input {
        Input::Secret if now.0 == CLEAR => {
            ui.label(kit::caption(field.label));
            muted(ui, "Will be emptied when you save.");
            kit::in_row(ui, field.label, |ui| {
                if kit::secondary(ui, "Keep it", true) {
                    now.0.clear();
                }
            });
            help = error.to_string();
        }
        Input::Flag => {
            let mut on = now.0 == "true";
            if ui.add_enabled(enabled, egui::Checkbox::new(&mut on, field.label)).changed() {
                now.0 = on.to_string();
            }
        }
        Input::Choice(options) => {
            let name = |v: &str| options.iter().find(|o| o.0 == v).map_or(v, |o| o.1).to_string();
            let label = ui.label(kit::caption(field.label));
            ui.add_enabled_ui(enabled, |ui| {
                egui::ComboBox::from_id_salt(field.path).selected_text(name(&now.0)).width(260.0).show_ui(ui, |ui| {
                    for (v, l) in options {
                        ui.selectable_value(&mut now.0, v.to_string(), *l);
                    }
                })
                .response
                .labelled_by(label.id)
            });
        }
        Input::Fixed => {
            let shown = match was.as_str() {
                "" => "(empty)",
                "true" => "On",
                "false" => "Off",
                w if w.starts_with('*') => "set",
                w => w,
            };
            muted(ui, &format!("{}: {shown}", field.label));
        }
        _ => {
            let mut f = kit::Field::new(field.label, &mut now.0).enabled(enabled).max(4000).help(&help).error(error);
            if secret {
                f = f.password();
            }
            if matches!(field.input, Input::Long | Input::List) {
                f = f.rows(3);
            }
            f.show(ui);
            help.clear();
            if secret && enabled && !was.is_empty() && now.0.is_empty() {
                kit::in_row(ui, field.label, |ui| {
                    if kit::secondary(ui, "Empty it", true) {
                        now.0.push_str(CLEAR);
                    }
                });
            }
        }
    }
    if !error.is_empty() && matches!(field.input, Input::Flag | Input::Choice(_) | Input::Fixed) {
        ui.label(RichText::new(error).size(kit::CAPTION).color(pal().error)); // (a text box shows it itself)
    }
    if !help.is_empty() {
        ui.label(kit::caption(&help));
    }
    if now.0 != before.0 {
        refused.take_if(|r| r.0 == field.path);
        // put back to the server's value: not an edit, so that a later reload cannot turn it into a change nobody made
        if !secret && now.0 == was {
            edits.remove(field.path);
        } else {
            edits.insert(field.path, now);
        }
    }
}

/// Draws page `page` under its heading; returns the request that is due.
pub fn view(ui: &mut egui::Ui, st: &mut State, page: &'static str, title: &str, server: &str, can_write: bool) -> Option<(u64, Req)> {
    st.shown_page(page);
    if let Some(e) = &st.error {
        ui.add(egui::Label::new(RichText::new(e).color(pal().warn_text)).wrap());
    }
    if st.loaded.is_none() && !st.loading && st.error.is_none() && !st.saving {
        return Some(st.request(Req::Load));
    }
    let mut reload = false;
    ui.horizontal(|ui| {
        reload = kit::secondary(ui, "Reload", !st.loading && !st.saving);
        if st.loading || st.saving {
            ui.spinner();
            muted(ui, if st.saving { "Working..." } else { "Reading the settings..." });
        }
    });
    if reload {
        st.brand.forget();
        return Some(st.request(Req::Load));
    }
    if let Some(n) = st.tokens.take().filter(|_| can_write) {
        st.confirm = Some(env_actions::ask_revoke(server, n));
    }
    if let Some(n) = &st.notice {
        ui.add(egui::Label::new(RichText::new(n).color(pal().body)).wrap());
    }
    if page == "customization" && st.brand.due() && st.loaded.is_some() && !st.loading && !st.saving && st.error.is_none() {
        return Some(st.request(Req::Brand(brand::Req::Load)));
    }
    let State { loaded, edits, saving, loading, confirm, refused, brand, .. } = st;
    let loaded = loaded.as_ref()?;
    ui.add_space(6.0);
    if page == "flags" {
        muted(ui, "Read-only: feature flags are set on the server.");
        egui::Grid::new("admin_flags").num_columns(2).striped(true).show(ui, |ui| {
            for (name, value) in loaded.flags() {
                ui.label(clean_to(name, 80));
                ui.label(value);
                ui.end_row();
            }
        });
    } else if page == "all_settings" {
        muted(ui, "Read-only. Secrets show only as set; the settings of single plugins are left out.");
        for (section, rows) in &loaded.rows {
            ui.collapsing(section, |ui| {
                for (k, v) in rows {
                    ui.add(egui::Label::new(format!("{k}: {v}")).wrap());
                }
            });
        }
    } else {
        ui.set_max_width(ui.available_width().min(FORM_W));
        let fields = PAGES.iter().find(|p| p.0 == page)?.1;
        if !can_write {
            muted(ui, "Read-only: you may view this page but not change it.");
        }
        for field in fields {
            row(ui, field, loaded, edits, refused, can_write);
            ui.add_space(4.0);
        }
        if page == "customization"
            && let Some(q) = brand.section(ui, server, !*saving && !*loading)
        {
            *confirm = Some(q);
        }
        let due = changes(loaded, fields, edits);
        if page == "password"
            && let Ok(typed) = &due
            && let Some(rule) = password_rule(loaded, typed)
        {
            muted(ui, &rule);
        }
        if !can_write {
            return None;
        }
        let actions = Action::on_page(page);
        let mut pressed = None;
        if !actions.is_empty() {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for &a in actions {
                    if kit::secondary(ui, a.label(), !*saving && !*loading) {
                        pressed = Some(a);
                    }
                }
            });
        }
        if page == TOKENS_PAGE && kit::secondary(ui, "Revoke non-compliant tokens...", !*saving && !*loading) {
            st.notice = None;
            return Some(st.request(Req::CountTokens));
        }
        if let Some(a) = pressed {
            match changes(loaded, fields, edits).and_then(|c| env_actions::ask(server, a, loaded, c)) {
                Ok(q) => *confirm = Some(q),
                Err(e) => st.error = Some(e),
            }
        }
        ui.add_space(6.0);
        let problem = match &due {
            Err(e) => Some(e.clone()),
            Ok(c) => super::config::refused(loaded, c),
        };
        if let Some(p) = &problem {
            ui.add(egui::Label::new(RichText::new(p).color(pal().warn_text)).wrap());
        }
        let ready = problem.is_none() && !*saving && !*loading && due.as_ref().is_ok_and(|c| !c.is_empty());
        let (mut save, mut discard) = (false, false);
        let count = fields.iter().filter(|f| edits.contains_key(f.path)).count();
        sticky(ui, |ui| {
            save = kit::primary(ui, "Save changes...", ready);
            discard = kit::secondary(ui, "Discard", count > 0);
            if count > 0 {
                ui.label(kit::caption(&format!("{count} unsaved on this page")));
            }
        });
        if discard {
            *refused = None;
            fields.iter().for_each(|f| drop(edits.remove(f.path)));
        }
        if save && let Ok(c) = due {
            *confirm = Some((question(server, title, &c), Req::Save(c)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::config::{demo, fetch};
    use super::*;

    #[test]
    fn tokens_are_counted_before_the_question_about_revoking_them() {
        let ctx = egui::Context::default();
        for (count, asks) in [(0, false), (2, true)] {
            let mut st = State { loaded: Some(demo()), page: "integrations", ..Default::default() };
            let (seq, _) = st.request(Req::CountTokens);
            assert!(!st.apply(seq, Ok(Ans::Tokens(count))) && !st.loading);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| assert!(view(ui, &mut st, "integrations", "t", "s", true).is_none()));
            out.textures_delta.clear();
            assert_eq!((st.confirm_open(), st.notice.is_some()), (asks, !asks));
        }
        for count in [0, 2] {
            let mut st = State { loaded: Some(demo()), page: "integrations", ..Default::default() };
            let (seq, _) = st.request(Req::CountTokens);
            st.shown_page("smtp");
            st.apply(seq, Ok(Ans::Tokens(count)));
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(view(ui, &mut st, "smtp", "t", "s", true)));
            out.textures_delta.clear();
            assert!(!st.confirm_open() && st.notice.is_none() && !st.loading, "a late count asks nothing on another page");
        }
        let mut st = State { page: "integrations", ..Default::default() };
        let (seq, _) = st.request(Req::RevokeTokens(3));
        st.apply(seq, Ok(Ans::Revoked(Some(2))));
        assert_eq!(st.outcome(), Some("Personal access tokens revoked: 2."));
    }

    #[test]
    fn late_answers_are_ignored_and_a_refusal_asks_for_permissions() {
        let mut st = State::default();
        let (first, _) = st.request(Req::Load);
        let (second, _) = st.request(Req::Load);
        assert!(!st.apply(first, Ok(Ans::Loaded(Box::new(demo())))) && st.loaded.is_none() && st.loading);
        assert!(st.apply(second, Err("403 Forbidden: no".into())));
        assert!(st.error.is_some() && !st.loading);
        st.reset();
        st.apply(second, Ok(Ans::Loaded(Box::new(demo()))));
        assert!(st.loaded.is_none(), "answer from before the console closed");
        let _ = fetch; // the requests themselves need a server
    }

    #[test]
    fn a_refused_setting_says_why_beside_itself_until_it_is_edited() {
        let ctx = egui::Context::default();
        let mut st = State { page: "web_server", loaded: Some(demo()), ..Default::default() };
        st.type_draft("ServiceSettings.SiteURL", "nonsense");
        let (seq, _) = st.request(Req::Save(Vec::new()));
        assert!(!st.apply(seq, Ok(Ans::Refused("ServiceSettings.SiteURL", "400 Bad Request: not a URL.".into()))));
        assert!(st.unsaved() && !st.saving, "what was typed stays");
        let shown = |st: &mut State| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(view(ui, st, "web_server", "t", "s", true)));
            out.textures_delta.clear();
            out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "400 Bad Request: not a URL.")).count()
        };
        assert_eq!(shown(&mut st), 1);
        st.refused = Some(("ServiceSettings.WebserverMode", "400 Bad Request: not a URL.".into())); // a choice, which has no line of its own for it
        st.loaded = Some(Loaded::new(serde_json::json!({"ServiceSettings": {"WebserverMode": "gzip"}}), serde_json::Value::Null));
        assert_eq!(shown(&mut st), 1);
        st.request(Req::Load);
        assert!(st.refused.is_none());
    }

    #[test]
    fn nothing_is_sent_while_another_request_is_on_its_way_or_without_permission() {
        for (busy, may) in [(false, true), (true, true), (false, false)] {
            let mut st = State::default();
            st.brand.may = may;
            if busy {
                st.request(Req::Load);
            }
            st.brand_picked("s", "/tmp/a.png".into());
            let ctx = egui::Context::default();
            let key = |key, pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Default::default() };
            let mut sent = None;
            // Tab to Close, Cancel and the button, Enter; the page itself may be written in every case
            for k in [None, Some(egui::Key::Tab), Some(egui::Key::Tab), Some(egui::Key::Tab), Some(egui::Key::Enter)] {
                let events = k.map(|k| vec![key(k, true), key(k, false)]).unwrap_or_default();
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| sent = st.show_confirm(ui, true));
                out.textures_delta.clear();
            }
            assert!(!st.confirm_open(), "the button was pressed");
            assert_eq!((sent.is_some(), st.error.is_some()), (!busy && may, busy || !may), "busy {busy}, may {may}");
        }
    }

    #[test]
    fn the_brand_image_is_read_after_the_settings_and_again_after_a_change() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        let due = |st: &mut State| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, st, "customization", "t", "s", true));
            out.textures_delta.clear();
            asked
        };
        let (seq, _) = due(&mut st).unwrap();
        st.apply(seq, Ok(Ans::Loaded(Box::new(demo()))));
        st.type_draft("TeamSettings.SiteName", "New");
        let (seq, req) = due(&mut st).unwrap();
        assert!(matches!(req, Req::Brand(brand::Req::Load)) && due(&mut st).is_none());
        st.apply(seq, Ok(Ans::Brand(Ok(brand::demo()))));
        assert!(due(&mut st).is_none());
        st.brand_picked("s", "/tmp/a.png".into());
        let (c, w) = st.confirm.take().unwrap();
        assert!(c.details == ["File: a.png"] && matches!(w, Req::Brand(brand::Req::Set(_))));
        let (seq, _) = st.request(w);
        st.apply(seq, Ok(Ans::BrandChanged("done")));
        assert!(matches!(due(&mut st), Some((_, Req::Brand(brand::Req::Load)))) && st.unsaved(), "typed settings stay");
        // a change nobody confirmed: the old picture is not left on screen, and Reload reads it
        let (seq, _) = st.request(Req::Brand(brand::Req::Load));
        st.apply(seq, Ok(Ans::Brand(Ok(brand::demo()))));
        let (seq, _) = st.request(Req::Brand(brand::Req::Remove));
        st.apply(seq, Ok(Ans::BrandUnsure("may have".into())));
        assert!(st.brand.due() && st.error.is_some() && due(&mut st).is_none());
        // a failed read is told once, not asked again in every frame
        st.apply(st.seq, Err("500: x".into()));
        assert!(due(&mut st).is_none() && st.error.is_some());
    }

    #[test]
    fn closing_during_a_save_keeps_its_answer() {
        let mut st = State::default();
        let (seq, _) = st.request(Req::Save(Vec::new()));
        st.reset();
        assert!(st.awaits_save(seq));
        st.apply(seq, Err("500: broke".into()));
        assert!(st.outcome().is_some_and(|o| o.contains("broke")) && !st.awaits_save(seq));
    }

    #[test]
    fn a_save_says_what_the_server_kept_and_secrets_are_dropped_on_leaving() {
        let mut st = State { page: "smtp", ..Default::default() };
        st.edits.insert("EmailSettings.SMTPPassword", Secret("x".into()));
        st.edits.insert("EmailSettings.SMTPPort", Secret("1".into()));
        st.shown_page("password");
        assert_eq!(st.edits.keys().collect::<Vec<_>>(), [&"EmailSettings.SMTPPort"]);
        st.shown_page("smtp");
        st.sent.0 = vec!["EmailSettings.SMTPPort"];
        st.shown_page("password"); // the answer may arrive on another page
        let (seq, _) = st.request(Req::Save(Vec::new()));
        st.apply(seq, Ok(Ans::Saved(Some(Box::new(demo())), vec!["SMTP port"])));
        assert!(st.notice.as_deref().is_some_and(|n| n.contains("did not change: SMTP port")) && st.edits.is_empty() && !st.saving);
    }

    #[test]
    fn an_action_keeps_the_edits_and_reloads_only_what_it_may_have_changed() {
        let mut st = State::default();
        let (seq, _) = st.request(Req::Load);
        st.apply(seq, Ok(Ans::Loaded(Box::new(demo()))));
        st.edits.insert("EmailSettings.SMTPPort", Secret("1".into()));
        let ask = |action| env_actions::ask("chat", action, &demo(), Vec::new()).unwrap().1;
        let (seq, _) = st.request(ask(Action::PurgeCaches));
        st.apply(seq, Ok(Ans::Ran(Action::PurgeCaches, None)));
        assert!(st.loaded.is_some() && st.edits.len() == 1 && st.notice.is_some() && !st.saving);
        let (seq, _) = st.request(ask(Action::ReloadConfig));
        st.apply(seq, Err("500: broke".into()));
        assert!(st.error.as_deref() == Some("500: broke"), "no advice about saving after an action: {:?}", st.error);
        let (seq, _) = st.request(ask(Action::ReloadConfig));
        st.apply(seq, Ok(Ans::Ran(Action::ReloadConfig, None)));
        assert!(st.loaded.is_none() && st.edits.len() == 1, "read again on the next frame");
    }

    #[test]
    fn a_risky_change_needs_a_typed_word_and_a_secret_is_not_listed() {
        let l = demo();
        let fields = PAGES.iter().find(|p| p.0 == "smtp").unwrap().1;
        let edits = [("EmailSettings.SMTPPassword", Secret("hunter2".into()))].into_iter().collect();
        let c = changes(&l, fields, &edits).unwrap();
        let q = question("chat", "SMTP", &c);
        assert!(!q.ready() && q.prompt().is_some());
        assert!(q.details.iter().all(|d| !d.contains("hunter2")), "{:?}", q.details);
        assert!(q.details.iter().any(|d| d == "EmailSettings.SMTPPassword: changed"));
        let safe = PAGES.iter().find(|p| p.0 == "emoji").unwrap().1;
        let l = Loaded::new(serde_json::json!({"ServiceSettings": {"EnableCustomEmoji": false}}), serde_json::Value::Null);
        let c = changes(&l, safe, &[("ServiceSettings.EnableCustomEmoji", Secret("true".into()))].into_iter().collect()).unwrap();
        assert!(question("chat", "Emoji", &c).ready());
    }

    #[test]
    fn a_secret_to_be_emptied_says_so_and_counts_as_unsaved() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        let (seq, _) = st.request(Req::Load);
        st.apply(seq, Ok(Ans::Loaded(Box::new(Loaded::new(serde_json::json!({"EmailSettings": {"SMTPPassword": "x"}}), serde_json::Value::Null)))));
        let texts = |st: &mut State| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(view(ui, st, "smtp", "T", "chat", true)));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>()
        };
        assert!(texts(&mut st).iter().any(|t| t == "Empty it") && !st.unsaved());
        st.type_draft("EmailSettings.SMTPPassword", CLEAR);
        let seen = texts(&mut st);
        assert!(seen.iter().any(|t| t == "Keep it") && seen.iter().any(|t| t.contains("Will be emptied")) && st.unsaved(), "{seen:?}");
        assert_eq!(st.edits["EmailSettings.SMTPPassword"].0, CLEAR);
    }

    #[test]
    fn every_page_draws() {
        let ctx = egui::Context::default();
        for page in PAGES.iter().map(|p| p.0).chain(["flags", "all_settings"]) {
            let mut st = State::default();
            let (seq, _) = st.request(Req::Load);
            st.apply(seq, Ok(Ans::Loaded(Box::new(demo()))));
            st.brand.loaded(Err("None."));
            let mut due = false;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| due = view(ui, &mut st, page, "T", "chat", true).is_some());
            out.textures_delta.clear();
            assert!(!due && st.edits.is_empty(), "{page}: drawing must not edit");
        }
    }
}
