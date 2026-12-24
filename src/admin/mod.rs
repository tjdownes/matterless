// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console (spec 060): administer the server from the app, as the web System Console does.
//! This is the shell: a fixed-size window like Settings, with a left menu of collapsible categories and one page on the right.
//! The pages are filled in by their own beads; each placeholder says what will be there. The only changes made to the server are the
//! confirmed ones to a user (`actions.rs`), to a team or channel (`spaces.rs`), to webhooks and slash commands (`hooks.rs`),
//! to bots, new users and sessions (`accounts.rs`), to the server's configuration (`config.rs`), and the user report export
//! (`reports.rs`).
mod accounts;
mod accounts_ui;
mod actions;
mod channels;
mod config;
mod config_fields;
mod config_ui;
mod confirm;
mod hooks;
mod hooks_ui;
mod list;
mod member;
mod pages;
mod perms;
mod reports;
mod schemes;
mod spaces;
mod stats;
mod teams;
mod users;
pub use actions::Secret;
pub use accounts::{Ans as AccountsAns, Req as AccountsReq, fetch as fetch_accounts};

use crate::api::Client;
use crate::settings::{self, pal};
use crate::{App, Cmd};
use eframe::egui::{self, RichText};
pub use perms::{Access, role_names};
use serde_json::json;

pub use actions::{Write, write as write_user};
pub use channels::{Ans as ChannelsAns, Req as ChannelsReq, fetch as fetch_channels};
pub use config::{Ans as ConfigAns, Req as ConfigReq, fetch as fetch_config};
pub use confirm::{Answer, Confirm};
pub use hooks::{Ans as HooksAns, Req as HooksReq, fetch as fetch_hooks};
pub use spaces::{Ans as MembersAns, Fresh as SpaceFresh, Req as MembersReq, Space, Write as SpaceWrite, fetch as fetch_members, write as write_space};
pub use reports::{Ans as ReportsAns, Req as ReportsReq, fetch as fetch_reports};
pub use schemes::{Ans as SchemesAns, Req as SchemesReq, fetch as fetch_schemes};
pub use stats::{Ans as StatsAns, Req as StatsReq, fetch as fetch_stats};
pub use teams::{Ans as TeamsAns, Req as TeamsReq, fetch as fetch_teams};
pub use users::{Ans as UsersAns, Detail as UserDetail, Req as UsersReq, fetch as fetch_users};

const MENU_W: f32 = 210.0;

/// A change waiting for its confirmation.
enum Change {
    User(Write),
    Space(spaces::Write),
}

fn team_target(d: &teams::Detail) -> spaces::Target<'_> {
    spaces::Target { space: Space::Team, id: &d.row.id, stamp: &d.stamp, team: "" }
}

fn channel_target(r: &channels::Row) -> spaces::Target<'_> {
    spaces::Target { space: Space::Channel, id: &r.id, stamp: &r.stamp, team: &r.team }
}

/// Reads who I am and what my roles allow (two small requests). Runs on a worker thread.
pub fn load_access(c: &Client) -> Result<Access, String> {
    let me = c.get_value("/users/me").map_err(|e| e.to_string())?;
    let mut roles = perms::role_names(me["roles"].as_str().unwrap_or(""));
    if roles.is_empty() {
        return Ok(Access::default());
    }
    // my team roles too (best effort: without them the channel-creation permissions stay "unknown")
    let teams = c.get_value("/users/me/teams/members").ok();
    for m in teams.iter().filter_map(|t| t.as_array()).flatten().take(50) {
        roles.extend(perms::role_names(m["roles"].as_str().unwrap_or("")));
    }
    roles.sort();
    roles.dedup();
    // "no create permission" proves something only if a team role was read and none was cut off
    let cut = roles.len() > 20;
    roles.truncate(20);
    let known = !cut && roles.iter().any(|r| r.starts_with("team_"));
    let answer = c.post_value("/roles/names", json!(roles)).map_err(|e| e.to_string())?;
    let a = Access::from_roles(&roles, &answer);
    Ok(if known { a.with_team_roles() } else { a })
}

#[derive(Default)]
pub struct AdminState {
    /// Counts sign-ins: an answer carrying an older number belongs to a sign-in that has ended.
    epoch: u64,
    /// What I may do, once known. Memory only.
    access: Option<Access>,
    asking: bool,
    /// The open page (an id from `pages`); `None` means the console is closed.
    open: Option<&'static str>,
    /// The open confirmation and the change it would send.
    confirm: Option<(Confirm, Change)>,
    /// Changes to the open user.
    user_actions: actions::Actions,
    /// The members of, and changes to, the open team or channel.
    spaces: spaces::State,
    /// The Users page: one page of rows at most, dropped when the console closes.
    users: users::UsersState,
    /// The Teams page: the same, dropped when the console closes.
    teams: teams::TeamsState,
    /// The Channels page: the same.
    channels: channels::ChannelsState,
    /// Incoming and outgoing webhooks and slash commands.
    hooks: hooks_ui::State,
    /// Bot accounts, the new-user form and "revoke everyone".
    accounts: accounts_ui::State,
    /// Edition and License, Site and Team Statistics.
    stats: stats::StatsState,
    /// Server Logs, the downloads and the user report export.
    reports: reports::State,
    /// The permission schemes viewer.
    schemes: schemes::State,
    /// The settings pages, Feature Flags and All Settings.
    config: config_ui::State,
}

impl AdminState {
    /// Empty state for the next sign-in, numbered so that answers meant for this one are recognised.
    pub fn next_session(&self) -> AdminState {
        AdminState { epoch: self.epoch + 1, ..Default::default() }
    }

    /// My permissions, once read (the custom emoji window uses them too).
    pub fn emoji_access(&self) -> Option<&Access> {
        self.access.as_ref()
    }

    fn reset_pages(&mut self) {
        self.users.reset();
        self.user_actions.reset();
        self.teams.reset();
        self.spaces.reset();
        self.channels.reset();
        self.stats.reset();
        self.hooks.reset();
        self.accounts.reset();
        self.reports.reset();
        self.schemes.reset();
        self.config.reset();
    }
}

/// The bit of `Settings::admin_fold` of the category a page is in.
fn category_bit(p: &pages::Page) -> u16 {
    pages::CATEGORIES.iter().position(|c| c.pages.iter().any(|q| q.id == p.id)).map_or(0, |i| 1 << i)
}

/// The next (`step` 1) or previous (-1) entry of a menu list, staying inside it.
fn step_index(at: usize, step: i32, len: usize) -> usize {
    (at as i32 + step).clamp(0, len.saturating_sub(1) as i32) as usize
}

impl App {
    /// Ask what my roles allow (after sign-in, and each time the console is opened).
    pub fn load_admin_access(&mut self) {
        if !self.admin.asking {
            self.admin.asking = true;
            let epoch = self.admin.epoch;
            self.cmd(Cmd::AdminAccess(epoch));
        }
    }

    pub fn on_admin_access(&mut self, epoch: u64, r: Result<Access, String>) {
        if epoch != self.admin.epoch {
            return; // from a sign-in that has ended
        }
        self.admin.asking = false;
        if let Ok(a) = r {
            self.admin.access = Some(a); // on an error keep what is known: the entry stays hidden until an answer arrives
        }
        if !self.admin.access.as_ref().is_some_and(Access::any) {
            self.admin.open = None; // permission taken away while it was open
            self.admin.confirm = None;
        }
        if self.admin.open.is_none() {
            self.admin.reset_pages();
        }
    }

    pub fn on_admin_users(&mut self, epoch: u64, seq: u64, r: Result<UsersAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.users.apply(seq, r);
        }
    }

    /// A change to a user was answered.
    pub fn on_admin_user_wrote(&mut self, epoch: u64, id: String, r: Result<String, String>, d: Option<Box<UserDetail>>) {
        if epoch != self.admin.epoch {
            return;
        }
        self.admin.users.refreshed(&id, d, &r);
        if r.as_ref().is_err_and(|e| e.starts_with("403")) {
            self.load_admin_access(); // my permissions may have changed
        }
        self.admin.user_actions.wrote(id, r);
    }

    pub fn on_admin_members(&mut self, epoch: u64, seq: u64, r: Result<MembersAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.spaces.members(seq, r);
        }
    }

    /// A change to a team or channel was answered.
    pub fn on_admin_space_wrote(&mut self, epoch: u64, space: Space, id: String, r: Result<String, String>, fresh: Option<SpaceFresh>) {
        if epoch != self.admin.epoch {
            return;
        }
        match (space, fresh) {
            (Space::Team, Some(SpaceFresh::Team(d))) => self.admin.teams.refreshed(&id, Some(d), &r),
            (Space::Team, _) => self.admin.teams.refreshed(&id, None, &r),
            (Space::Channel, Some(SpaceFresh::Channel(row, n))) => self.admin.channels.refreshed(&id, Some((row, n))),
            (Space::Channel, _) => self.admin.channels.refreshed(&id, None),
        }
        if r.as_ref().is_err_and(|e| e.starts_with("403")) {
            self.load_admin_access(); // my permissions may have changed
        }
        self.admin.spaces.wrote(id, r);
    }

    pub fn on_admin_teams(&mut self, epoch: u64, seq: u64, r: Result<TeamsAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.teams.apply(seq, r);
        }
    }

    pub fn on_admin_channels(&mut self, epoch: u64, seq: u64, r: Result<ChannelsAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.channels.apply(seq, r);
        }
    }

    pub fn on_admin_hooks(&mut self, epoch: u64, seq: u64, r: Result<HooksAns, String>) {
        if epoch == self.admin.epoch && self.admin.hooks.apply(seq, r) {
            self.load_admin_access(); // my permissions may have changed
        }
    }

    pub fn on_admin_config(&mut self, epoch: u64, seq: u64, r: Result<ConfigAns, String>) {
        if epoch != self.admin.epoch {
            return;
        }
        let save = self.admin.config.awaits_save(seq);
        if self.admin.config.apply(seq, r) {
            self.load_admin_access(); // my permissions may have changed
        }
        // nobody is looking at the settings any more: say how the save went in the status line
        if save && !self.admin.open.is_some_and(config_ui::draws) && let Some(o) = self.admin.config.outcome() {
            self.status = format!("Server settings: {o}");
        }
    }

    /// Demo mode sends nothing: a read is answered with fixtures, a save is refused.
    fn send_admin_config(&mut self, seq: u64, req: ConfigReq) {
        if self.demo.is_some() {
            let answer = match req {
                ConfigReq::Load => Ok(ConfigAns::Loaded(Box::new(config::demo()))),
                ConfigReq::Save(_) => Err("Demo mode: nothing was sent.".into()),
            };
            self.admin.config.apply(seq, answer);
        } else {
            self.cmd(Cmd::AdminConfig { epoch: self.admin.epoch, seq, req });
        }
    }

    /// Demo mode sends nothing: the request is answered here.
    fn send_admin_hooks(&mut self, seq: u64, req: HooksReq) {
        if self.demo.is_some() {
            let answer = hooks::demo_answer(&req);
            self.admin.hooks.apply(seq, answer);
        } else {
            self.cmd(Cmd::AdminHooks { epoch: self.admin.epoch, seq, req });
        }
    }

    pub fn on_admin_accounts(&mut self, epoch: u64, seq: u64, r: Result<AccountsAns, String>) {
        if epoch != self.admin.epoch {
            return;
        }
        if let Some(refused) = self.admin.accounts.apply(seq, r) {
            self.admin.users.restart_list();
            if refused {
                self.load_admin_access();
            }
        }
    }

    /// Demo mode sends nothing: the request is answered here.
    fn send_admin_accounts(&mut self, seq: u64, req: AccountsReq) {
        if self.demo.is_some() {
            let answer = accounts::demo_answer(&req);
            self.admin.accounts.apply(seq, answer);
        } else {
            self.cmd(Cmd::AdminAccounts { epoch: self.admin.epoch, seq, req });
        }
    }

    pub fn on_admin_stats(&mut self, epoch: u64, seq: u64, r: Result<StatsAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.stats.apply(seq, r);
        }
    }

    pub fn on_admin_reports(&mut self, epoch: u64, seq: u64, r: Result<ReportsAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.reports.apply(seq, r);
        }
    }

    pub fn on_admin_schemes(&mut self, epoch: u64, seq: u64, r: Result<SchemesAns, String>) {
        if epoch == self.admin.epoch {
            self.admin.schemes.apply(seq, r);
        }
    }

    /// Demo mode sends nothing: the request is answered here.
    fn send_admin_reports(&mut self, seq: u64, req: ReportsReq) {
        if self.demo.is_some() {
            self.admin.reports.apply(seq, reports::demo_answer(&req));
        } else {
            self.cmd(Cmd::AdminReports { epoch: self.admin.epoch, seq, req });
        }
    }

    fn send_admin_schemes(&mut self, seq: u64, req: SchemesReq) {
        if self.demo.is_some() {
            self.admin.schemes.apply(seq, Ok(schemes::demo_answer(&req)));
        } else {
            self.cmd(Cmd::AdminSchemes { epoch: self.admin.epoch, seq, req });
        }
    }

    /// The Create channel dialog offers public (`private` false) or private channels: only when my roles are known not to allow it is it hidden.
    pub fn may_create_channel(&self, private: bool) -> bool {
        self.admin.access.as_ref().is_none_or(|a| a.can_create_channel(private))
    }

    /// Archived channels offer "Restore…" (the server asks for `manage_team`).
    pub fn may_restore_channel(&self) -> bool {
        self.admin.access.as_ref().is_none_or(Access::can_restore_channel)
    }

    /// The "Admin console" menu entry is shown (the preview switch is on and my roles allow something).
    pub fn admin_entry(&self) -> bool {
        self.settings.show_admin_preview && self.admin.access.as_ref().is_some_and(Access::any)
    }

    /// The console (or its confirmation) is open: it counts as a modal for the keyboard shortcuts and the composer.
    pub fn admin_modal(&self) -> bool {
        self.admin.open.is_some() || self.admin.confirm.is_some() || self.admin.hooks.confirm_open() || self.admin.accounts.confirm_open() || self.admin.reports.confirm_open() || self.admin.config.confirm_open()
    }

    /// Screenshot scenes `adminusers`, `adminedition` and so on: that page with fixture rows.
    pub fn demo_admin(&mut self, page: &'static str) {
        self.open_admin();
        self.admin.open = Some(match page {
            "user" => "users",
            "team" => "teams",
            "channel" => "channels",
            p => p,
        });
        match page {
            "users" => self.admin.users.demo(),
            "user" => {
                self.admin.users.demo();
                self.admin.users.demo_open();
            }
            "teams" => self.admin.teams.demo(),
            "channels" => self.admin.channels.demo(),
            "team" => {
                self.admin.teams.demo();
                self.admin.teams.demo_open();
            }
            "channel" => {
                self.admin.channels.demo();
                self.admin.channels.demo_open();
            }
            "incoming_hooks" => self.admin.hooks.demo(hooks::Kind::Incoming, false),
            "outgoing_hooks" => self.admin.hooks.demo(hooks::Kind::Outgoing, true),
            "commands" => self.admin.hooks.demo(hooks::Kind::Command, true),
            "bots" => self.admin.accounts.demo(),
            "logs" => self.admin.reports.demo(),
            "permissions" => {} // asked for and answered over its first frames
            _ if config_ui::draws(page) => {}
            _ => self.admin.stats.demo(),
        }
    }

    pub fn open_admin(&mut self) {
        if !self.admin_entry() || self.other_windows() {
            return;
        }
        let first = self.admin.access.as_ref().and_then(|a| a.visible().first().map(|p| p.id));
        self.admin.open = first;
        if let Some(p) = first.and_then(pages::find) {
            self.settings.admin_fold &= !category_bit(p); // the category of the open page is unfolded
        }
        self.admin.asking = false; // a fresh read: roles may have changed since sign-in
        self.load_admin_access();
    }

    pub fn show_admin(&mut self, ui: &mut egui::Ui) {
        self.show_admin_window(ui);
        // after the window, so that it is drawn on top of it
        if let Some((mut c, w)) = self.admin.confirm.take() {
            match c.show(ui) {
                Answer::Pending => self.admin.confirm = Some((c, w)),
                Answer::Confirmed => match w {
                    Change::User(w) => self.send_admin_write(w),
                    Change::Space(w) => self.send_admin_space_write(w),
                },
                Answer::Cancelled => {}
            }
        }
        let may = self.admin.open.and_then(pages::find).zip(self.admin.access.as_ref()).is_some_and(|(p, a)| a.can_write(p));
        if let Some((seq, req)) = self.admin.hooks.show_confirm(ui, may) {
            self.send_admin_hooks(seq, req);
        }
        if self.admin.accounts.confirm_open() {
            let access = self.admin.access.clone().unwrap_or_default();
            let bots = pages::find("bots").is_some_and(|p| access.can_write(p));
            let allowed = |w: &accounts::Write| match w {
                accounts::Write::CreateUser { .. } | accounts::Write::RevokeEveryone => access.is_admin(),
                _ => bots,
            };
            if let Some((seq, req)) = self.admin.accounts.show_confirm(ui, allowed) {
                self.send_admin_accounts(seq, req);
            }
        }
        let admin_now = self.admin.open.is_some() && self.admin.access.as_ref().is_some_and(Access::is_admin);
        if let Some((seq, req)) = self.admin.reports.show_confirm(ui, admin_now) {
            self.send_admin_reports(seq, req);
        }
        if let Some((seq, req)) = self.admin.config.show_confirm(ui, may) {
            self.send_admin_config(seq, req);
        }
    }

    /// The confirmation button was pressed: the only place a change leaves from.
    fn send_admin_write(&mut self, mut w: Write) {
        let a = &self.admin;
        let may = a.access.as_ref().zip(a.users.shown()).is_some_and(|(access, d)| actions::still_allowed(&a.user_actions, access, self.my_id(), d, &w));
        if !may {
            let why = "Nothing was changed: your permissions or this user changed while the question was open.";
            self.admin.user_actions.wrote(w.id, Err(why.into()));
            return;
        }
        w.want = actions::want(&self.admin.access.clone().unwrap_or_default(), self.my_id());
        self.admin.user_actions.sending(&w);
        if self.demo.is_some() {
            self.admin.user_actions.wrote(w.id, Err("Demo mode: nothing was sent.".into()));
            return;
        }
        self.cmd(Cmd::AdminUserWrite { epoch: self.admin.epoch, write: Box::new(w) });
    }

    fn send_admin_space_write(&mut self, w: spaces::Write) {
        let a = &self.admin;
        let (page, shown) = match w.space {
            Space::Team => ("teams", a.teams.shown().map(team_target)),
            Space::Channel => ("channels", a.channels.shown().map(channel_target)),
        };
        let can_write = a.access.as_ref().zip(pages::find(page)).is_some_and(|(x, p)| x.can_write(p));
        if !spaces::still_allowed(&a.spaces, can_write, self.my_id(), shown.as_ref(), &w) {
            let why = "Nothing was changed: your permissions or this page changed while the question was open.";
            self.admin.spaces.wrote(w.id, Err(why.into()));
            return;
        }
        self.admin.spaces.busy = true;
        if self.demo.is_some() {
            self.admin.spaces.wrote(w.id, Err("Demo mode: nothing was sent.".into()));
            return;
        }
        self.cmd(Cmd::AdminSpaceWrite { epoch: self.admin.epoch, write: Box::new(w) });
    }

    fn show_admin_window(&mut self, ui: &mut egui::Ui) {
        let (Some(open), Some(access)) = (self.admin.open, self.admin.access.clone()) else { return };
        let visible = access.visible();
        let Some(page) = visible.iter().copied().find(|p| p.id == open).or(visible.first().copied()) else {
            self.admin.open = None;
            return;
        };
        let (mut at, mut fold) = (page.id, self.settings.admin_fold);
        let (twelve, epoch, mut ask) = (self.settings.is_12h(&self.lang), self.admin.epoch, None);
        let (users, teams, channels) = (&mut self.admin.users, &mut self.admin.teams, &mut self.admin.channels);
        let stats = &mut self.admin.stats;
        let (hooks, mut hooks_ask) = (&mut self.admin.hooks, None);
        let (user_actions, mut question) = (&mut self.admin.user_actions, None);
        let (space_state, mut space_out) = (&mut self.admin.spaces, None);
        let (accounts, mut accounts_ask) = (&mut self.admin.accounts, None);
        let (reports, mut reports_ask) = (&mut self.admin.reports, None);
        let (schemes, mut schemes_ask) = (&mut self.admin.schemes, None);
        let (config, mut config_ask) = (&mut self.admin.config, None);
        let (me, server) = (self.me.as_ref().map_or("", |m| m.id.as_str()), self.server.as_str());
        let (close, _) = settings::shell(ui, "admin", "Admin console", |ui, area| {
            settings::side_pane(ui, area, MENU_W, |ui| menu(ui, &visible, &mut at, &mut fold));
            let can_write = access.can_write(pages::find(at).unwrap_or(page));
            settings::page_pane(ui, area, MENU_W, ("admin_page", at), |ui| {
                if at == "users" && accounts.adding_user() {
                    accounts_ui::add_user(ui, accounts, server);
                } else if at == "users" {
                    if access.is_admin() {
                        reports.export_bar(ui, server);
                    }
                    let below = |ui: &mut egui::Ui, d: &UserDetail| question = actions::section(ui, user_actions, &access, me, server, d).map(|(c, w)| (c, Change::User(w)));
                    ask = users::view(ui, users, twelve, below).map(|(seq, mut req)| {
                        if let UsersReq::Detail(_, want) = &mut req {
                            *want = actions::want(&access, me);
                        }
                        Cmd::AdminUsers { epoch, seq, req }
                    });
                    if users.open.is_none() {
                        accounts_ui::users_tools(ui, accounts, server, access.is_admin());
                    }
                } else if at == "bots" {
                    accounts_ask = accounts_ui::bots(ui, accounts, server, can_write);
                } else if at == "teams" {
                    let below = |ui: &mut egui::Ui, d: &teams::Detail| {
                        space_out = spaces::section(ui, space_state, can_write, me, &team_target(d));
                    };
                    ask = teams::view(ui, teams, twelve, below).map(|(seq, req)| Cmd::AdminTeams { epoch, seq, req });
                } else if at == "channels" {
                    let below = |ui: &mut egui::Ui, r: &channels::Row| {
                        space_out = spaces::section(ui, space_state, can_write, me, &channel_target(r));
                    };
                    ask = channels::view(ui, channels, twelve, below).map(|(seq, req)| Cmd::AdminChannels { epoch, seq, req });
                } else if at == "logs" {
                    reports_ask = reports::view(ui, reports, access.is_admin());
                } else if at == "permissions" {
                    let channels_too = pages::find("channels").is_some_and(|p| access.can_read(p));
                    schemes_ask = schemes::view(ui, schemes, channels_too);
                } else if let "edition" | "site_stats" | "team_stats" = at {
                    let view = match at {
                        "edition" => stats::edition,
                        "site_stats" => stats::site,
                        _ => stats::team,
                    };
                    ask = view(ui, stats).map(|(seq, req)| Cmd::AdminStats { epoch, seq, req });
                } else if let Some(kind) = hooks::Kind::from_page(at) {
                    hooks_ask = hooks_ui::view(ui, hooks, kind, server, can_write);
                } else if config_ui::draws(at) {
                    let p = pages::find(at).unwrap_or(page);
                    config_ask = config_ui::view(ui, config, p.id, p.title, server, can_write);
                } else {
                    page_view(ui, pages::find(at).unwrap_or(page), can_write);
                }
            });
        });
        if self.admin.users.shown().is_none() {
            self.admin.user_actions.forget();
        }
        let detail_open = match at {
            "teams" => self.admin.teams.open.is_some(),
            "channels" => self.admin.channels.open.is_some(),
            _ => false,
        };
        if !detail_open {
            self.admin.spaces.forget();
        }
        match space_out {
            Some(spaces::Out::Members(seq, req)) if self.demo.is_none() => self.cmd(Cmd::AdminMembers { epoch, seq, req }),
            Some(out) => {
                // the target of the page that drew the section
                let shown = if at == "teams" { self.admin.teams.shown().map(team_target) } else { self.admin.channels.shown().map(channel_target) };
                match (shown, out) {
                    (Some(t), spaces::Out::Members(..)) => self.admin.spaces.demo(&t),
                    (Some(t), spaces::Out::Ask(act)) => {
                        let (c, w) = spaces::ask(&self.server, &t, act);
                        question = Some((c, Change::Space(w)));
                    }
                    (None, _) => {}
                }
            }
            None => {}
        }
        if question.is_some() {
            self.admin.confirm = question;
        }
        self.admin.open = if close { None } else { pages::find(at).map(|p| p.id) };
        self.admin.hooks.shown_page(at);
        self.admin.accounts.shown_page(at);
        if let Some(p) = pages::find(at) {
            self.admin.config.shown_page(p.id);
        }
        if let Some((seq, req)) = config_ask {
            self.send_admin_config(seq, req);
        }
        if let Some(cmd) = ask {
            if self.demo.is_some()
                && let Cmd::AdminStats { seq, req, .. } = &cmd
            {
                self.admin.stats.apply(*seq, Ok(stats::demo_answer(req))); // demo mode sends nothing: answered here
            }
            self.cmd(cmd);
        }
        if let Some((seq, req)) = hooks_ask {
            self.send_admin_hooks(seq, req);
        }
        if let Some((seq, req)) = accounts_ask {
            self.send_admin_accounts(seq, req);
        }
        if let Some((seq, req)) = reports_ask {
            self.send_admin_reports(seq, req);
        }
        if let Some((seq, req)) = schemes_ask {
            self.send_admin_schemes(seq, req);
        }
        if close {
            self.admin.confirm = None;
            self.admin.reset_pages();
        }
        if fold != self.settings.admin_fold {
            self.settings.admin_fold = fold;
            self.save_settings();
        }
    }
}

/// The menu: each category is a header that folds (state in `fold`, one bit per category), its pages below. Up and Down move between the
/// entries; a page is opened by moving to it, a header is folded or unfolded with Enter or Space.
fn menu(ui: &mut egui::Ui, visible: &[&'static pages::Page], at: &mut &'static str, fold: &mut u16) {
    // the menu scrolls inside its column, so that a long list never makes the window taller
    egui::ScrollArea::vertical().id_salt("admin_menu").auto_shrink([false, false]).show(ui, |ui| menu_items(ui, visible, at, fold));
}

fn menu_items(ui: &mut egui::Ui, visible: &[&'static pages::Page], at: &mut &'static str, fold: &mut u16) {
    let mut entries: Vec<(egui::Response, Option<&'static str>)> = vec![];
    for (ci, cat) in pages::CATEGORIES.iter().enumerate() {
        let shown: Vec<&pages::Page> = cat.pages.iter().filter(|p| visible.iter().any(|v| v.id == p.id)).collect();
        if shown.is_empty() {
            continue;
        }
        let bit = 1u16 << ci;
        let folded = *fold & bit != 0;
        let holds_open = folded && shown.iter().any(|p| p.id == *at); // a folded category still shows where you are
        let colour = if holds_open { pal().accent } else { pal().text };
        let head = ui.add(egui::Button::new(RichText::new(format!("{} {}", if folded { "▸" } else { "▾" }, cat.name)).strong().color(colour)).frame(false));
        head.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, {}{}", cat.name, if folded { "collapsed" } else { "expanded" }, if holds_open { ", contains the open page" } else { "" })));
        if head.clicked() {
            *fold ^= bit;
        }
        entries.push((head, None));
        for p in shown.into_iter().filter(|_| !folded) {
            let sel = ui.selectable_label(*at == p.id, format!("    {}", p.title));
            sel.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, *at == p.id, format!("{}, {}", p.title, cat.name)));
            if sel.clicked() {
                *at = p.id;
            }
            entries.push((sel, Some(p.id)));
        }
    }
    if let Some(i) = entries.iter().position(|(r, _)| r.has_focus()) {
        let step = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i32 - i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i32);
        let to = step_index(i, step, entries.len());
        if to != i {
            entries[to].0.request_focus();
            entries[to].0.scroll_to_me(None);
            if let Some(id) = entries[to].1 {
                *at = id;
            }
        }
    }
}

fn page_view(ui: &mut egui::Ui, page: &pages::Page, can_write: bool) {
    ui.heading(page.title);
    ui.add_space(4.0);
    if !can_write {
        ui.label(RichText::new("Read-only: you may view this page but not change it.").color(pal().muted));
    }
    ui.add_space(6.0);
    ui.label(page.plan);
    ui.add_space(6.0);
    ui.label(RichText::new(format!("Not built yet. Planned in {}.", page.bead)).color(pal().muted));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_the_same_size_on_every_page() {
        let all = Access::from_roles(&["system_admin".to_string()], &serde_json::Value::Null);
        let visible = all.visible();
        for screen in [egui::vec2(1400.0, 900.0), egui::vec2(500.0, 400.0)] {
            for zoom in [0.9, 1.0, 1.3] {
                let ctx = egui::Context::default();
                ctx.set_zoom_factor(zoom);
                let mut sizes = vec![];
                for p in &visible {
                    let (mut at, mut fold) = (p.id, 0u16);
                    let mut got = egui::Vec2::ZERO;
                    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen / zoom)), ..Default::default() }; // points: the native screen divided by the zoom
                    for _ in 0..3 {
                        let mut out = ctx.run_ui(input.clone(), |ui| {
                            got = settings::shell(ui, "admin", "Admin console", |ui, area| {
                                settings::side_pane(ui, area, MENU_W, |ui| menu(ui, &visible, &mut at, &mut fold));
                                settings::page_pane(ui, area, MENU_W, at, |ui| page_view(ui, p, false));
                            })
                            .1;
                        });
                        out.textures_delta.clear();
                    }
                    sizes.push(got);
                }
                assert!(sizes.iter().all(|s| *s == sizes[0]), "same size on every page at zoom {zoom} on {screen:?}: {sizes:?}");
                let want = settings::window_size(screen) / zoom; // constant on the screen: egui scales it by the zoom
                assert!((sizes[0].x - want.x).abs() < 12.0 && (sizes[0].y - want.y).abs() < 14.0, "{:?} vs {want:?}", sizes[0]);
            }
        }
    }

    #[test]
    fn folding_a_category_does_not_resize_the_window() {
        let all = Access::from_roles(&["system_admin".to_string()], &serde_json::Value::Null);
        let visible = all.visible();
        let ctx = egui::Context::default();
        let mut sizes = vec![];
        for fold in [0u16, 0b1_1111_1111, 0b0_0101_0101] {
            let (mut at, mut fold) = ("users", fold);
            let mut got = egui::Vec2::ZERO;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    got = settings::shell(ui, "admin", "Admin console", |ui, area| settings::side_pane(ui, area, MENU_W, |ui| menu(ui, &visible, &mut at, &mut fold))).1;
                });
                out.textures_delta.clear();
            }
            sizes.push(got);
        }
        assert!(sizes.iter().all(|s| *s == sizes[0]), "{sizes:?}");
    }

    #[test]
    fn menu_steps_stay_inside_the_list() {
        assert_eq!(step_index(0, -1, 5), 0);
        assert_eq!(step_index(4, 1, 5), 4);
        assert_eq!(step_index(2, 1, 5), 3);
        assert_eq!(step_index(0, 1, 0), 0);
    }

    #[test]
    fn a_new_session_gets_a_new_number_and_forgets_everything() {
        let s = AdminState { access: Some(Access::default()), open: Some("users"), ..Default::default() };
        let n = s.next_session();
        assert_eq!(n.epoch, 1);
        assert!(n.access.is_none() && n.open.is_none() && !n.asking);
    }
}
