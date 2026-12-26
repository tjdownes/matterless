// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console (spec 060): administer the server from the app, as the web System Console does.
//! The screen (spec 075) is in `screen.rs`: a menu of collapsible categories where the channel list is, and one page in the rest.
//! The pages are filled in by their own beads; each placeholder says what will be there. The only changes made to the server are the
//! confirmed ones to a user (`actions.rs`), to a team or channel (`spaces.rs`), to webhooks and slash commands (`hooks.rs`),
//! to bots, new users and sessions (`accounts.rs`), to the server's configuration (`config.rs`), to roles and channel moderation
//! (`schemes_edit.rs`), to team override schemes (`schemes_team.rs`), to OAuth apps and plugins (`oauth_apps.rs`, `plugins.rs`), and the user report
//! export (`reports.rs`).
//!
//! Rules for every change made to the server (security audit 2026-12-20, finding 17). What the app shows follows from what the server says
//! about your roles, so it protects nothing: the server decides. What the app owes the user:
//! - an id from the server goes into a path only through `api::safe_id`, so a hostile one cannot turn the request into another;
//! - a `Confirm` names the server, the object and the effect before anything is sent; what destroys something or gives power away also
//!   asks for a typed word (`Confirm::typed`).
mod accounts;
mod accounts_ui;
mod actions;
mod brand;
mod channels;
mod charts;
mod checks;
mod config;
mod config_fields;
mod config_ui;
mod confirm;
mod crud;
mod env_actions;
mod hooks;
mod hooks_ui;
mod list;
mod member;
mod oauth_apps;
mod pages;
mod perms;
mod plugins;
mod reports;
mod schemes;
mod schemes_edit;
mod schemes_team;
mod screen;
mod spaces;
mod stats;
mod system_roles;
mod teams;
#[cfg(test)]
pub(crate) mod testserver;
mod users;
pub use actions::Secret;
pub use accounts::{Ans as AccountsAns, Req as AccountsReq, fetch as fetch_accounts};

use crate::api::Client;
use crate::settings::{self, pal};
pub use screen::Leave;
use crate::{App, Cmd};
use eframe::egui::{self, RichText};
pub use perms::{Access, role_names};
use serde_json::json;

pub use actions::{Write, write as write_user};
pub use channels::{Ans as ChannelsAns, Req as ChannelsReq, fetch as fetch_channels};
pub use config::{Ans as ConfigAns, Req as ConfigReq, fetch as fetch_config};
pub use confirm::{Answer, Confirm};
pub use hooks::{Ans as HooksAns, Req as HooksReq, fetch as fetch_hooks};
pub use oauth_apps::{Ans as OauthAns, Req as OauthReq, fetch as fetch_oauth};
pub use plugins::{Ans as PluginsAns, Req as PluginsReq, fetch as fetch_plugins};
pub use spaces::{Ans as MembersAns, Fresh as SpaceFresh, Req as MembersReq, Space, Write as SpaceWrite, fetch as fetch_members, write as write_space};
pub use reports::{Ans as ReportsAns, Req as ReportsReq, fetch as fetch_reports};
pub use schemes::{Ans as SchemesAns, Req as SchemesReq, fetch as fetch_schemes};
pub use stats::{Ans as StatsAns, Req as StatsReq, fetch as fetch_stats};
pub use teams::{Ans as TeamsAns, Req as TeamsReq, fetch as fetch_teams};
pub use users::{Ans as UsersAns, Detail as UserDetail, Req as UsersReq, fetch as fetch_users};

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
    system_roles: system_roles::State,
    /// The Teams page: the same, dropped when the console closes.
    teams: teams::TeamsState,
    /// The Channels page: the same.
    channels: channels::ChannelsState,
    /// Incoming and outgoing webhooks and slash commands.
    hooks: hooks_ui::State,
    oauth: oauth_apps::State,
    plugins: plugins::State,
    /// Bot accounts, the new-user form and "revoke everyone".
    accounts: accounts_ui::State,
    /// Edition and License, Site and Team Statistics.
    stats: stats::StatsState,
    /// Server Logs, the downloads and the user report export.
    reports: reports::State,
    /// The permission schemes and channel moderation.
    schemes: schemes::State,
    /// The settings pages, Feature Flags and All Settings.
    config: config_ui::State,
    /// The "Discard changes?" question, when something typed would be lost.
    ask_leave: Option<Leave>,
    /// The console was just opened: its menu takes the keyboard.
    focus_menu: bool,
    /// A text box had the focus when the screen was last drawn (Esc only leaves it).
    typing: bool,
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
        self.system_roles.reset();
        self.user_actions.reset();
        self.teams.reset();
        self.spaces.reset();
        self.channels.reset();
        self.stats.reset();
        self.hooks.reset();
        self.oauth.reset();
        self.plugins.page.reset();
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
        if !self.admin.access.as_ref().is_some_and(Access::any) && self.admin.open.is_some() {
            self.status = "The Admin console closed: your account may no longer use it.".into();
            self.close_admin(false); // permission taken away while it was open
        }
        if self.admin.open.is_none() {
            self.admin.reset_pages();
        }
    }

    pub fn on_admin_users(&mut self, epoch: u64, seq: u64, r: Result<UsersAns, String>) {
        if epoch != self.admin.epoch {
            return;
        }
        match seq & system_roles::MINE {
            0 => self.admin.users.apply(seq, r),
            mine => self.admin.system_roles.apply(seq ^ mine, r),
        }
    }

    /// A change to a user was answered.
    pub fn on_admin_user_wrote(&mut self, epoch: u64, id: String, r: Result<String, String>, d: Option<Box<UserDetail>>) {
        if epoch != self.admin.epoch {
            return;
        }
        self.admin.users.refreshed(&id, d, &r);
        self.admin.system_roles.list.restart_list();
        if r.as_ref().is_err_and(|e| crate::api::status(e) == Some(403)) {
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
        if r.as_ref().is_err_and(|e| crate::api::status(e) == Some(403)) {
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
        if save {
            self.admin.plugins.page.pager.restart_list(); // plugins may just have been turned on or off
        }
        if self.admin.config.apply(seq, r) {
            self.load_admin_access(); // my permissions may have changed
        }
        // nobody may be looking at the settings any more (some pages fold them, or show an open entry instead): say how it went in the status line
        if save && !self.admin.open.is_some_and(|p| config_ui::draws(p) && !config_ui::folded(p)) && let Some(o) = self.admin.config.outcome() {
            self.status = format!("Server settings: {o}");
        }
    }

    /// A file was chosen for the brand image: ask before it is sent, unless the page was left meanwhile.
    pub fn brand_picked(&mut self, path: std::path::PathBuf) {
        if self.admin.open == Some("customization") {
            self.admin.config.brand_picked(&self.server, path);
        }
    }

    /// Demo mode sends nothing: a read is answered with fixtures, a save is refused.
    fn send_admin_config(&mut self, seq: u64, req: ConfigReq) {
        if self.demo.is_some() {
            let answer = match req {
                ConfigReq::Load => Ok(ConfigAns::Loaded(Box::new(config::demo()))),
                ConfigReq::Brand(brand::Req::Load) => Ok(ConfigAns::Brand(Ok(brand::demo()))),
                ConfigReq::Save(_) | ConfigReq::Brand(_) | ConfigReq::Run(_) | ConfigReq::CountTokens | ConfigReq::RevokeTokens(_) => Err("Demo mode: nothing was sent.".into()),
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

    pub fn on_admin_oauth(&mut self, epoch: u64, seq: u64, r: Result<OauthAns, String>) {
        if epoch == self.admin.epoch && self.admin.oauth.apply(seq, r) {
            self.load_admin_access(); // my permissions may have changed
        }
    }

    /// Demo mode sends nothing: the request is answered here.
    fn send_admin_oauth(&mut self, seq: u64, req: OauthReq) {
        if self.demo.is_some() {
            self.admin.oauth.apply(seq, oauth_apps::demo_answer(&req));
        } else {
            self.cmd(Cmd::AdminOauth { epoch: self.admin.epoch, seq, req });
        }
    }

    pub fn on_admin_plugins(&mut self, epoch: u64, seq: u64, r: Result<PluginsAns, String>) {
        if epoch == self.admin.epoch && self.admin.plugins.apply(seq, r) {
            self.load_admin_access(); // my permissions may have changed
        }
    }

    /// Demo mode sends nothing: the request is answered here.
    fn send_admin_plugins(&mut self, seq: u64, req: PluginsReq) {
        if self.demo.is_some() {
            self.admin.plugins.apply(seq, plugins::demo_answer(&req));
        } else {
            self.cmd(Cmd::AdminPlugins { epoch: self.admin.epoch, seq, req });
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
        if epoch == self.admin.epoch && self.admin.schemes.apply(seq, r) {
            self.load_admin_access(); // my permissions may have changed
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
            self.admin.schemes.apply(seq, schemes::demo_answer(&req));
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
        self.admin.open.is_some() || self.admin.ask_leave.is_some() || self.admin.confirm.is_some() || self.admin.hooks.confirm_open() || self.admin.oauth.page.confirm_open() || self.admin.plugins.page.confirm_open() || self.admin.accounts.confirm_open() || self.admin.reports.confirm_open() || self.admin.config.confirm_open() || self.admin.schemes.confirm_open()
    }

    /// Screenshot scenes `adminusers`, `adminedition` and so on: that page with fixture rows.
    #[cfg(any(test, feature = "demo"))]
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
            "oauth_apps" => self.admin.oauth.page.demo(oauth_apps::demo_answer),
            "plugins" => self.admin.plugins.page.demo(plugins::demo_answer),
            "logs" => self.admin.reports.demo(),
            "permissions" | "system_roles" => {} // asked for and answered over its first frames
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
        self.admin.focus_menu = true;
        self.admin.typing = false;
        if let Some(p) = first.and_then(pages::find) {
            self.settings.admin_fold &= !category_bit(p); // the category of the open page is unfolded
        }
        self.admin.asking = false; // a fresh read: roles may have changed since sign-in
        self.load_admin_access();
    }

    /// The console's questions, drawn over its screen.
    pub fn show_admin(&mut self, ui: &mut egui::Ui) {
        self.ask_to_leave(ui);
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
        if let Some((seq, req)) = self.admin.oauth.page.show_confirm(ui, may) {
            self.send_admin_oauth(seq, req);
        }
        if let Some((seq, req)) = self.admin.plugins.page.show_confirm(ui, may) {
            self.send_admin_plugins(seq, req);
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
        let access = self.admin.access.clone().unwrap_or_default();
        let may_on = |page| self.admin.open.is_some() && pages::find(page).is_some_and(|p| access.can_write(p));
        let write = may_on("permissions");
        let edit = write && (!self.admin.schemes.on_override() || access.may("sysconsole_write_user_management_system_roles"));
        let moderate = may_on("channels");
        if let Some((seq, req)) = self.admin.schemes.show_confirm(ui, |r| match r {
            SchemesReq::SaveModerations(..) => moderate,
            SchemesReq::Team(_) => write,
            _ => edit,
        }) {
            self.send_admin_schemes(seq, req);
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
