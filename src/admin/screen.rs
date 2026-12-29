// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console's screen (spec 075): its menu where the channel list is, the open page in the rest of the window, and the rules for
//! leaving it. Everything that would drop something typed goes through `leave_admin` or `admin_go`, which ask first.
use super::*;
use crate::icons::{self, Icon};
use crate::kit;

/// Width of the menu column.
const MENU_W: f32 = 220.0;
/// Under this window width (in points, so the text size counts) there is no menu column: a picker in the header instead.
const NARROW: f32 = 800.0;

/// What waits for "Discard changes?".
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Leave {
    /// Close the console.
    Close,
    /// Another page of it.
    Page(&'static str),
    /// From a form or an open item back to its list.
    Back,
    /// Quit the app (the window's close button, Cmd+Q).
    Quit,
}

impl App {
    /// The console is what the window shows.
    pub fn admin_open(&self) -> bool {
        self.admin.open.is_some()
    }

    /// The console has taken the chat's place, or the window is hidden to the tray or not being drawn: nothing in the open channel or thread is being
    /// read. What to draw goes by `admin.open` alone.
    pub fn chat_hidden(&self) -> bool {
        self.admin_open() || self.tray.hidden || self.tray.withheld
    }

    /// A dialog, picker or other window is open over the console (its own questions included).
    pub fn over_admin(&mut self) -> bool {
        let open = self.admin.open.take();
        let over = self.any_modal();
        self.admin.open = open;
        over
    }

    /// Is anything typed on the console that closing it would lose?
    fn admin_drafts(&self) -> bool {
        let a = &self.admin;
        a.config.unsaved() || a.accounts.drafts() || a.hooks.drafts() || a.oauth.drafts() || a.schemes.drafts() || self.page_item_drafts()
    }

    /// Typed into the open user, team or channel.
    fn page_item_drafts(&self) -> bool {
        let a = &self.admin;
        a.user_actions.drafts(a.users.shown())
            || a.spaces.drafts(a.teams.shown().map(team_target))
            || a.spaces.drafts(a.channels.shown().map(channel_target))
    }

    /// What going back to the list of page `at` would drop.
    fn drafts_behind_back(&self, at: &str) -> bool {
        let a = &self.admin;
        match at {
            "users" => a.accounts.user_draft() || a.user_actions.drafts(a.users.shown()),
            "teams" => a.spaces.drafts(a.teams.shown().map(team_target)),
            "channels" => a.spaces.drafts(a.channels.shown().map(channel_target)),
            "bots" => a.accounts.bot_draft(),
            "oauth_apps" => a.oauth.draft(),
            _ => hooks::Kind::from_page(at).is_some() && a.hooks.drafts(),
        }
    }

    /// What going from page `from` to another page would drop (edited settings survive that; typed secrets do not).
    fn drafts_behind_page(&self, from: &str) -> bool {
        let a = &self.admin;
        match from {
            "users" => a.accounts.user_draft() || a.accounts.token_shown() || a.user_actions.password_typed(),
            "teams" => a.spaces.drafts(a.teams.shown().map(team_target)),
            "channels" => a.spaces.drafts(a.channels.shown().map(channel_target)),
            "bots" => a.accounts.bot_draft() || a.accounts.token_shown(),
            "oauth_apps" => a.oauth.drafts(),
            _ => a.config.secret_on(from) || hooks::Kind::from_page(from).is_some() && a.hooks.drafts(),
        }
    }

    /// Would quitting now drop something typed?
    pub fn quit_would_drop(&self) -> bool {
        self.admin.open.is_some() && self.admin_drafts()
    }

    /// The app was asked to quit. False: something typed would be lost, so it stays and asks.
    pub fn may_quit(&mut self) -> bool {
        if !self.quit_would_drop() {
            return true;
        }
        if self.admin.ask_leave.is_none() && self.over_admin() {
            self.status = "Close the open window first, then quit.".into();
        } else {
            self.admin.ask_leave = Some(Leave::Quit);
        }
        false
    }

    /// Ask to close the console. `shows_channel`: the open channel is what appears, so it becomes read. False: it stays open (a question
    /// is up, or one was just asked).
    pub fn leave_admin(&mut self, shows_channel: bool) -> bool {
        if self.admin.open.is_none() {
            return true;
        }
        if self.over_admin() {
            return false;
        }
        if self.admin_drafts() {
            self.admin.ask_leave = Some(Leave::Close);
            return false;
        }
        self.close_admin(shows_channel);
        true
    }

    /// Close it now, dropping what is held. With `shows_channel` the open channel and thread are read, unless marked unread by hand.
    pub(super) fn close_admin(&mut self, shows_channel: bool) {
        self.admin.open = None;
        self.admin.confirm = None;
        self.admin.ask_leave = None;
        self.admin.reset_pages();
        if !shows_channel {
            return;
        }
        self.read_shown();
    }

    /// The open channel and thread are on screen again: read, unless marked unread by hand (or the list shows the past).
    pub fn read_shown(&mut self) {
        if !self.window_focused {
            return self.read_later();
        }
        self.unread_state.away_line = false; // the absence is over
        if let Some(channel) = self.current.clone()
            && !self.unread_state.hold
            && self.list.window.is_none()
        {
            // always: what arrived may have added no local count (system messages, a muted channel)
            self.unread.remove(&channel);
            self.cmd(Cmd::Read(channel));
        }
        if let Some(root) = self.thread.as_ref().map(|t| t.root.clone())
            && self.caps.crt
        {
            self.thread_seen(&root);
        }
    }

    /// Go where `to` says, asking first if that would drop something typed.
    fn admin_go(&mut self, to: Leave) {
        let Some(at) = self.admin.open else { return };
        match to {
            Leave::Close | Leave::Quit => drop(self.leave_admin(true)),
            Leave::Page(page) if page == at => {}
            Leave::Page(_) if self.drafts_behind_page(at) => self.admin.ask_leave = Some(to),
            Leave::Back if self.drafts_behind_back(at) => self.admin.ask_leave = Some(to),
            Leave::Page(page) => self.admin.open = Some(page),
            Leave::Back => drop(self.admin_step_back()),
        }
    }

    /// From a form or an open item to its list. False: the list was already showing.
    fn admin_step_back(&mut self) -> bool {
        let a = &mut self.admin;
        match a.open.unwrap_or("") {
            "users" if a.accounts.adding_user() => a.accounts.close_user_form(),
            "users" if a.users.open.is_some() => {
                (a.users.open, a.users.detail) = (None, None);
                a.user_actions.forget();
            }
            "teams" if a.teams.open.is_some() => {
                (a.teams.open, a.teams.detail) = (None, None);
                a.spaces.forget();
            }
            "channels" if a.channels.open.is_some() => {
                (a.channels.open, a.channels.detail) = (None, None);
                a.spaces.forget();
            }
            "bots" => return a.accounts.back(),
            "oauth_apps" => return a.oauth.back(),
            "plugins" => return a.plugins.page.back(),
            "logs" => return a.reports.close_line(),
            at => return hooks::Kind::from_page(at).is_some() && a.hooks.back(),
        }
        true
    }

    /// Esc, when nothing over the console had a use for it: back a level, then out.
    pub fn admin_escape(&mut self) {
        let Some(at) = self.admin.open else { return };
        if self.drafts_behind_back(at) {
            self.admin.ask_leave = Some(Leave::Back);
        } else if !self.admin_step_back() {
            self.admin_go(Leave::Close);
        }
    }

    /// May Esc act on the console this frame? Asked before anything is drawn: what Esc closes is gone afterwards.
    pub fn admin_takes_escape(&mut self, ctx: &egui::Context) -> bool {
        // (a text box gives up the focus before we are asked, so what it was at the end of the last frame counts)
        self.admin.open.is_some() && !self.admin.typing && !self.over_admin() && !egui::Popup::is_any_open(ctx)
    }

    /// "Discard changes?", over the console.
    pub(super) fn ask_to_leave(&mut self, ui: &mut egui::Ui) {
        let Some(to) = self.admin.ask_leave else { return };
        let (mut discard, mut keep) = (false, false);
        let out = crate::dialog::Dialog::new("admin_leave", "Discard changes?").actions().keep_on_backdrop().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| drop(ui.add(egui::Label::new(kit::muted("What you typed on this page of the Admin console and have not saved will be lost. A token or secret that is on screen cannot be shown again.")).wrap())));
            dlg.footer(ui, |ui| {
                discard = kit::danger(ui, "Discard", true);
                keep = kit::secondary(ui, "Keep editing", true);
            });
        });
        if discard {
            self.admin.ask_leave = None;
            match to {
                Leave::Close => self.close_admin(true),
                Leave::Page(page) => {
                    self.admin.spaces.forget();
                    self.admin.accounts.discard();
                    self.admin.hooks.back();
                    self.admin.open = Some(page);
                    self.after_page(page);
                }
                Leave::Back => {
                    self.admin_step_back();
                }
                Leave::Quit => {
                    self.close_admin(false);
                    self.tray.signals.quit(ui.ctx());
                }
            }
        } else if keep || out.close {
            self.admin.ask_leave = None;
        }
    }

    /// The pages that keep something only while shown drop it.
    fn after_page(&mut self, at: &'static str) {
        self.admin.user_actions.shown_page(at);
        self.admin.hooks.shown_page(at);
        self.admin.accounts.shown_page(at);
        self.admin.oauth.shown_page(at);
        self.admin.config.shown_page(at);
    }

    /// The menu (or the header's picker) and the open page, in place of the channel list and the chat.
    pub fn admin_screen(&mut self, ui: &mut egui::Ui) {
        let (Some(open), Some(access)) = (self.admin.open, self.admin.access.clone()) else { return };
        let visible = access.visible();
        let Some(page) = visible.iter().copied().find(|p| p.id == open).or(visible.first().copied()) else {
            self.close_admin(false);
            return;
        };
        self.admin.open = Some(page.id); // a permission may have gone: drafts and Esc act on the page that is drawn
        let narrow = ui.ctx().content_rect().width() < NARROW;
        let edited = self.admin.config.edited_pages();
        let (mut at, mut fold, mut close) = (page.id, self.settings.admin_fold, false);
        let focus = std::mem::take(&mut self.admin.focus_menu);
        if !narrow {
            settings::sidebar_colors(ui, |ui| {
                egui::Panel::left("admin_menu_panel").exact_size(MENU_W).resizable(false).frame(egui::Frame::new().fill(pal().panel).inner_margin(8.0)).show(ui, |ui| {
                    close |= ui.add(egui::Button::new(RichText::new("‹ Back to chat").color(pal().accent)).frame(false).min_size(egui::vec2(0.0, 28.0))).clicked();
                    ui.label(RichText::new("Admin console").size(16.0).strong().color(pal().text));
                    ui.add_space(4.0);
                    menu(ui, &visible, &mut at, &mut fold, &edited, focus);
                });
            });
        }
        egui::Panel::top("admin_head").frame(egui::Frame::new().fill(pal().ground).inner_margin(egui::Margin::symmetric(16, 8))).show(ui, |ui| {
            ui.horizontal(|ui| {
                if narrow {
                    close |= kit::secondary(ui, "‹ Chat", true);
                    let title = page.title;
                    let picker = egui::ComboBox::from_id_salt("admin_picker").selected_text(title).width(220.0).show_ui(ui, |ui| {
                        for p in &visible {
                            let dot = if edited.contains(&p.id) { " •" } else { "" };
                            if ui.selectable_label(at == p.id, format!("{}{dot}", p.title)).clicked() {
                                at = p.id;
                            }
                        }
                    });
                    picker.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Admin page: {title}")));
                    if focus {
                        picker.response.request_focus();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= icons::action(ui, Icon::Close, "Close the Admin console", "Close (Esc)").clicked();
                    ui.add(egui::Label::new(RichText::new(&self.server).color(pal().muted)).truncate());
                });
            });
        });
        if !self.status.is_empty() {
            egui::Panel::bottom("admin_status").frame(egui::Frame::new().fill(pal().ground).inner_margin(egui::Margin::symmetric(16, 6))).show(ui, |ui| {
                ui.colored_label(crate::forward::status_color(&self.status, &self.ok_status), &self.status);
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().ground).inner_margin(egui::Margin { left: 16, right: 8, top: 8, bottom: 8 })).show(ui, |ui| {
            // one scroll area for the page: tables keep their header and pager in view inside it
            let area = egui::ScrollArea::vertical().id_salt(("admin_page", page.id)).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width((ui.available_width() - 8.0).max(0.0));
                self.admin_page(ui, page, &access);
                crate::a11y::reveal(ui);
            });
            #[cfg(test)] // how far the page runs past its right edge
            ui.data_mut(|d| d.insert_temp(egui::Id::unique("admin_overflow"), area.content_size.x - area.inner_rect.width()));
            #[cfg(not(test))]
            let _ = area;
        });
        self.settings_fold(fold);
        self.admin.typing = ui.ctx().text_edit_focused();
        if close {
            self.admin_go(Leave::Close);
        } else if at != page.id {
            self.admin_go(Leave::Page(at));
        }
        if let Some(at) = self.admin.open {
            self.after_page(at);
        }
    }

    fn settings_fold(&mut self, fold: u16) {
        if fold != self.settings.admin_fold {
            self.settings.admin_fold = fold;
            self.save_settings();
        }
    }

    /// From another page to this user on the Users page. Returns the request that reads them.
    fn open_user(&mut self, row: users::Row, access: &Access) -> Option<Cmd> {
        let a = &mut self.admin;
        let same = a.users.shown().is_some_and(|d| d.row.id == row.id);
        if !same && a.user_actions.drafts(a.users.shown()) {
            self.status = "The user open on the Users page has unsaved changes: save or discard them first.".into();
            return None;
        }
        a.open = Some("users");
        if same {
            return None; // with what was typed for them
        }
        let (seq, _) = a.users.ask_detail(row.clone());
        let me = self.me.as_ref().map_or("", |m| m.id.as_str());
        Some(Cmd::AdminUsers { seq, req: UsersReq::Detail(row.id, actions::want(access, me)) })
    }

    /// Draws one page and sends what it asks for.
    fn admin_page(&mut self, ui: &mut egui::Ui, page: &'static pages::Page, access: &Access) {
        let draft = self.drafts_behind_back(page.id);
        ui.data_mut(|d| d.insert_temp(list::draft_id(), draft));
        let twelve = self.settings.is_12h(&self.lang);
        let asked = self.admin.draw_page(ui, page, access, (self.me.as_ref().map_or("", |m| m.id.as_str()), self.server.as_str()), twelve);
        if ui.data_mut(|d| d.remove_temp::<bool>(list::asked_id())).is_some() {
            self.admin.ask_leave = Some(Leave::Back);
        }
        self.send_asked(ui, page.id, access, asked);
    }

    /// Sends what the page `at` asked for, or opens its question.
    fn send_asked(&mut self, ui: &egui::Ui, at: &str, access: &Access, mut asked: Asked) {
        match asked.space {
            Some(spaces::Out::Members(seq, req)) if self.demo.is_none() => self.cmd(Cmd::AdminMembers { seq, req }),
            Some(out) => {
                // the target of the page that drew the section
                let shown = if at == "teams" { self.admin.teams.shown().map(team_target) } else { self.admin.channels.shown().map(channel_target) };
                match (shown, out) {
                    (Some(t), spaces::Out::Members(..)) => self.admin.spaces.demo(&t),
                    (Some(t), spaces::Out::Ask(act)) => {
                        let (c, w) = spaces::ask(&self.server, &t, act);
                        asked.question = Some((c, Change::Space(w)));
                    }
                    (None, _) => {}
                }
            }
            None => {}
        }
        if asked.question.is_some() {
            self.admin.confirm = asked.question;
        }
        if std::mem::take(&mut self.admin.config.brand.pick) {
            self.attach.pickers += 1;
            crate::attach::pick(ui.ctx(), &self.attach_tx, crate::attach::Dest::Brand);
        }
        if let Some(row) = asked.holder {
            asked.cmd = self.open_user(row, access);
        }
        if let Some((seq, req)) = asked.config {
            self.send_admin_config(seq, req);
        }
        if let Some(cmd) = asked.cmd {
            if self.demo.is_some()
                && let Cmd::AdminStats { seq, req, .. } = &cmd
            {
                self.admin.stats.apply(*seq, Ok(stats::demo_answer(req))); // demo mode sends nothing: answered here
            }
            if self.demo.is_some()
                && let Cmd::AdminUsers { seq, req: UsersReq::Holders(q), .. } = &cmd
            {
                self.on_admin_users(*seq, Ok(system_roles::demo_answer(q)));
            }
            self.cmd(cmd);
        }
        if let Some((seq, req)) = asked.hooks {
            self.send_admin_hooks(seq, req);
        }
        if let Some((seq, req)) = asked.oauth {
            self.send_admin_oauth(seq, req);
        }
        if let Some((seq, req)) = asked.plugins {
            self.send_admin_plugins(seq, req);
        }
        if let Some((seq, req)) = asked.accounts {
            self.send_admin_accounts(seq, req);
        }
        if let Some((seq, req)) = asked.reports {
            self.send_admin_reports(seq, req);
        }
        if let Some((seq, req)) = asked.schemes {
            self.send_admin_schemes(seq, req);
        }
    }
}

/// What the page on screen asks for in one frame, each for its own `send_admin_*`.
#[derive(Default)]
struct Asked {
    cmd: Option<Cmd>,
    question: Option<(Confirm, Change)>,
    space: Option<spaces::Out>,
    /// Someone in the list of role holders, to be opened on the Users page.
    holder: Option<users::Row>,
    config: Option<(u64, ConfigReq)>,
    hooks: Option<(u64, HooksReq)>,
    oauth: Option<(u64, OauthReq)>,
    plugins: Option<(u64, PluginsReq)>,
    accounts: Option<(u64, AccountsReq)>,
    reports: Option<(u64, ReportsReq)>,
    schemes: Option<(u64, SchemesReq)>,
}

impl AdminState {
    /// Draws one page; `me` is my id, `server` its name in the questions.
    fn draw_page(&mut self, ui: &mut egui::Ui, page: &'static pages::Page, access: &Access, (me, server): (&str, &str), twelve: bool) -> Asked {
        let (at, can_write, mut out) = (page.id, access.can_write(page), Asked::default());
        match at {
            "users" if self.accounts.adding_user() => accounts_ui::add_user(ui, &mut self.accounts, server),
            "users" => {
                let (actions, accounts, reports) = (&mut self.user_actions, &mut self.accounts, &mut self.reports);
                let filter = self.users.q.clone();
                let tools = |ui: &mut egui::Ui| {
                    if access.is_admin() {
                        reports.export_bar(ui, server, &filter);
                    }
                    accounts_ui::users_tools(ui, accounts, server, access.is_admin());
                };
                let below = |ui: &mut egui::Ui, d: &UserDetail| out.question = actions::section(ui, actions, access, me, server, d).map(|(c, w)| (c, Change::User(w)));
                out.cmd = users::view(ui, &mut self.users, twelve, tools, below).map(|(seq, mut req)| {
                    if let UsersReq::Detail(_, want) = &mut req {
                        *want = actions::want(access, me);
                    }
                    Cmd::AdminUsers { seq, req }
                });
            }
            "system_roles" => match system_roles::view(ui, &mut self.system_roles, access, pages::find("users").is_some_and(|p| access.can_read(p))) {
                Some(system_roles::Out::Fetch(seq, req)) => out.cmd = Some(Cmd::AdminUsers { seq, req }),
                Some(system_roles::Out::Open(row)) => out.holder = Some(row),
                None => {}
            },
            "bots" => {
                let settings = |ui: &mut egui::Ui| out.config = folded_settings(ui, &mut self.config, page, "Server-wide bot settings", server, can_write);
                out.accounts = accounts_ui::bots(ui, &mut self.accounts, server, can_write, settings);
            }
            "oauth_apps" => out.oauth = oauth_apps::view(ui, &mut self.oauth, server, can_write, access.is_admin()),
            "plugins" => {
                let settings = |ui: &mut egui::Ui| out.config = folded_settings(ui, &mut self.config, page, "Server-wide plugin settings", server, can_write);
                out.plugins = plugins::view(ui, &mut self.plugins, server, can_write, settings);
            }
            "teams" => {
                let spaces = &mut self.spaces;
                let below = |ui: &mut egui::Ui, d: &teams::Detail| out.space = spaces::section(ui, spaces, can_write, me, &team_target(d));
                out.cmd = teams::view(ui, &mut self.teams, twelve, below).map(|(seq, req)| Cmd::AdminTeams { seq, req });
            }
            "channels" => {
                let spaces = &mut self.spaces;
                let below = |ui: &mut egui::Ui, r: &channels::Row| out.space = spaces::section(ui, spaces, can_write, me, &channel_target(r));
                out.cmd = channels::view(ui, &mut self.channels, twelve, below).map(|(seq, req)| Cmd::AdminChannels { seq, req });
            }
            "logs" => out.reports = reports::view(ui, &mut self.reports, access.is_admin()),
            "permissions" => {
                let channels = pages::find("channels");
                let can = schemes::Can { channels: channels.is_some_and(|p| access.can_read(p)), edit: can_write, edit_override: access.may("sysconsole_write_user_management_system_roles"), moderate: channels.is_some_and(|p| access.can_write(p)) };
                out.schemes = schemes::view(ui, &mut self.schemes, can, server);
            }
            "edition" | "site_stats" | "team_stats" | "workspace" => {
                let view = match at {
                    "edition" => stats::edition,
                    "site_stats" => stats::site,
                    "workspace" => stats::workspace,
                    _ => stats::team,
                };
                out.cmd = view(ui, &mut self.stats).map(|(seq, req)| Cmd::AdminStats { seq, req });
            }
            _ => {
                if let Some(kind) = hooks::Kind::from_page(at) {
                    out.hooks = hooks_ui::view(ui, &mut self.hooks, kind, server, can_write);
                } else if config_ui::draws(at) {
                    ui.heading(page.title);
                    self.config.brand.may = access.may("edit_brand");
                    out.config = config_ui::view(ui, &mut self.config, at, page.title, server, can_write);
                } else {
                    page_view(ui, page, can_write);
                }
            }
        }
        if self.users.shown().is_none() {
            self.user_actions.forget();
        }
        if !(at == "teams" && self.teams.open.is_some() || at == "channels" && self.channels.open.is_some()) {
            self.spaces.forget();
        }
        out
    }
}

/// The server settings of a page that has more than settings, folded: read only when unfolded.
fn folded_settings(ui: &mut egui::Ui, config: &mut config_ui::State, page: &'static pages::Page, head: &str, server: &str, can_write: bool) -> Option<(u64, ConfigReq)> {
    egui::CollapsingHeader::new(head).show(ui, |ui| config_ui::view(ui, config, page.id, page.title, server, can_write)).body_returned.flatten()
}

/// The menu, scrolling in its column: each category is a header that folds (state in `fold`, one bit per category), its pages below. Up and
/// Down move between the entries; a page is opened by moving to it, a header is folded or unfolded with Enter or Space. A page in `edited`
/// holds unsaved settings.
pub(super) fn menu(ui: &mut egui::Ui, visible: &[&'static pages::Page], at: &mut &'static str, fold: &mut u16, edited: &[&str], focus: bool) {
    egui::ScrollArea::vertical().id_salt("admin_menu").auto_shrink([false, false]).show(ui, |ui| {
        menu_items(ui, visible, at, fold, edited, focus);
        crate::a11y::reveal(ui);
    });
}

fn menu_items(ui: &mut egui::Ui, visible: &[&'static pages::Page], at: &mut &'static str, fold: &mut u16, edited: &[&str], focus: bool) {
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
        let head = ui.add(egui::Button::new(RichText::new(format!("{} {}", if folded { "▸" } else { "▾" }, cat.name)).strong().color(colour)).frame(false).min_size(egui::vec2(0.0, 28.0)));
        head.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, {}{}", cat.name, if folded { "collapsed" } else { "expanded" }, if holds_open { ", contains the open page" } else { "" })));
        if head.clicked() {
            *fold ^= bit;
        }
        entries.push((head, None));
        for p in shown.into_iter().filter(|_| !folded) {
            let dirty = edited.contains(&p.id);
            let sel = ui.add(egui::Button::selectable(*at == p.id, format!("    {}{}", p.title, if dirty { " •" } else { "" })).min_size(egui::vec2(ui.available_width(), 28.0)));
            sel.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, *at == p.id, format!("{}, {}{}", p.title, cat.name, if dirty { ", unsaved changes" } else { "" })));
            if focus && *at == p.id {
                sel.request_focus();
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Post, demo};
    use egui::{Key, Modifiers};

    /// The demo app as a system administrator, with the console open on `page`.
    fn app(ctx: &egui::Context, page: &'static str) -> App {
        let mut app = demo::app(ctx, "main");
        for _ in 0..8 {
            frame(&mut app, ctx, (1280.0, 800.0), vec![]);
        }
        app.settings.show_admin_preview = true;
        app.on_admin_access(Ok(Access::from_roles(&["system_admin".to_string()], &serde_json::Value::Null)));
        app.demo_admin(page);
        for _ in 0..4 {
            frame(&mut app, ctx, (1280.0, 800.0), vec![]);
        }
        app
    }

    /// One frame of a `size` window; the texts drawn.
    fn frame(app: &mut App, ctx: &egui::Context, size: (f32, f32), events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos)),
                _ => None,
            })
            .collect()
    }

    fn press(app: &mut App, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
        let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        frame(app, ctx, (1280.0, 800.0), vec![event(true)]);
        frame(app, ctx, (1280.0, 800.0), vec![event(false)]);
        frame(app, ctx, (1280.0, 800.0), vec![]);
    }

    fn reads(sent: &std::sync::mpsc::Receiver<Cmd>) -> usize {
        sent.try_iter().filter(|c| matches!(c, Cmd::Read(ch) if ch == demo::MAIN)).count()
    }

    #[test]
    fn no_page_is_wider_than_a_small_window() {
        for size in [(900.0, 500.0), (692.0, 385.0), (1920.0, 1080.0)] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx, "users");
            for scene in ["users", "user", "teams", "team", "channels", "channel", "incoming_hooks", "outgoing_hooks", "commands", "bots", "oauth_apps", "plugins", "smtp", "customization", "all_settings", "edition", "site_stats", "team_stats", "workspace", "logs", "permissions", "system_roles"] {
                app.admin.open = None;
                app.demo_admin(scene);
                let mut texts = vec![];
                for _ in 0..6 {
                    texts = frame(&mut app, &ctx, size, vec![]);
                }
                if matches!(scene, "team" | "channel") {
                    app.admin.spaces.lengthen_names();
                    for _ in 0..3 {
                        texts = frame(&mut app, &ctx, size, vec![]);
                    }
                    // (painted only where the window is tall enough to show them; laid out either way)
                    assert!(size.1 < 1000.0 || texts.iter().any(|t| t.0.starts_with("A very long")), "{scene}: no member rows");
                }
                // what is wider than the page cannot be reached: it only scrolls up and down
                let over: f32 = ctx.data(|d| d.get_temp(egui::Id::unique("admin_overflow"))).unwrap();
                assert!(over <= 0.5, "{scene} at {size:?}: {over} too wide");
                if scene == "site_stats" && size.0 == 900.0 {
                    // every tile is on screen: they are in rows, not one line running off the edge
                    assert!(texts.iter().any(|t| t.0 == "Teams") && texts.iter().filter(|t| t.0.contains("connections")).count() >= 3, "{texts:?}");
                }
                assert!(app.chat_hidden() && !texts.is_empty(), "{scene}");
                let narrow = size.0 < NARROW;
                assert_eq!(texts.iter().any(|t| t.0 == "‹ Back to chat"), !narrow, "{scene}: the menu column");
            }
        }
    }

    #[test]
    fn what_was_typed_is_asked_about_before_it_is_dropped() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "smtp");
        assert!(app.admin.open == Some("smtp"));
        app.admin.config.type_draft("EmailSettings.SMTPPort", "1");
        assert_eq!(app.admin.config.edited_pages(), ["smtp"]);
        // an edited setting survives another page; closing asks
        app.admin_go(Leave::Page("users"));
        assert!(app.admin.open == Some("users") && app.admin.ask_leave.is_none());
        app.admin_go(Leave::Close);
        assert!(app.admin.open.is_some() && app.admin.ask_leave == Some(Leave::Close));
        // Esc on the question keeps editing (a dialog takes keys from its second frame on)
        frame(&mut app, &ctx, (1280.0, 800.0), vec![]);
        press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.admin.open.is_some() && app.admin.ask_leave.is_none() && app.admin.config.unsaved());
        // Cmd+K asks too, and the switcher stays closed
        press(&mut app, &ctx, Key::K, Modifiers::COMMAND);
        assert!(app.admin.ask_leave == Some(Leave::Close) && app.switcher.is_none());
        app.admin.ask_leave = None;
        // a typed secret does not survive its page
        app.admin_go(Leave::Page("smtp"));
        app.admin.config.type_draft("EmailSettings.SMTPPassword", "x");
        app.admin_go(Leave::Page("users"));
        assert_eq!(app.admin.ask_leave, Some(Leave::Page("users")));
        app.admin.ask_leave = None;
        // one typed and erased again is nothing to lose
        app.admin.config.type_draft("EmailSettings.SMTPPassword", "");
        app.admin.config.type_draft("EmailSettings.SMTPPort", "");
        app.admin_go(Leave::Page("users"));
        assert!(app.admin.open == Some("users") && app.admin.ask_leave.is_none());
    }

    /// Clicks the text `what` of the last frame; the texts drawn a second later.
    fn click(app: &mut App, ctx: &egui::Context, what: &str) -> Vec<(String, egui::Pos2)> {
        let size = (1280.0, 800.0);
        let at = frame(app, ctx, size, vec![]).iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no {what}")).1 + egui::vec2(4.0, 4.0);
        for pressed in [true, false] {
            frame(app, ctx, size, vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        (0..60).map(|_| frame(app, ctx, size, vec![])).last().unwrap()
    }

    #[test]
    fn bot_settings_are_above_the_list_and_only_there() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "bots");
        assert!(frame(&mut app, &ctx, (1280.0, 800.0), vec![]).iter().all(|t| t.0 != "Server-wide bot settings"), "a bot is open");
        app.admin.accounts.back();
        assert!(frame(&mut app, &ctx, (1280.0, 800.0), vec![]).iter().all(|t| t.0 != "Allow creating bot accounts"), "folded");
        let open = click(&mut app, &ctx, "Server-wide bot settings");
        let y = |what: &str| open.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no {what}")).1.y;
        assert!(y("Allow creating bot accounts") < y("Disable bots when the owner is deactivated") && y("Save changes...") < y("buildbot"));
        app.admin.config.type_draft("ServiceSettings.EnableBotAccountCreation", "false");
        assert_eq!(app.admin.config.edited_pages(), ["bots"]);
        // saved with a bot open: told in the status line
        let seq = app.admin.config.sent();
        app.on_admin_config(seq, Ok(ConfigAns::Saved(None, Vec::new())));
        assert!(app.status.starts_with("Server settings: Saved"), "{}", app.status);
    }

    #[test]
    fn plugin_settings_are_above_the_list_and_unsaved_ones_are_asked_about() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "plugins");
        app.admin.plugins.page.back();
        let size = (1280.0, 800.0);
        frame(&mut app, &ctx, size, vec![]);
        let at = |texts: &[(String, egui::Pos2)], what: &str| texts.iter().find(|t| t.0 == what).map(|t| t.1);
        let closed = frame(&mut app, &ctx, size, vec![]);
        let head = at(&closed, "Server-wide plugin settings").unwrap();
        assert!(at(&closed, "Enable plugins").is_none() && head.y < at(&closed, "Board").unwrap().y);
        let open = click(&mut app, &ctx, "Server-wide plugin settings");
        assert!(at(&open, "Enable plugins").is_some() && at(&open, "Plugin uploads (set on the server): Off").is_some(), "{open:?}");
        app.admin.config.type_draft("PluginSettings.Enable", "false");
        assert_eq!(app.admin.config.edited_pages(), ["plugins"]);
        app.admin_go(Leave::Close);
        assert_eq!(app.admin.ask_leave, Some(Leave::Close));
    }

    #[test]
    fn a_settings_save_reads_the_plugin_list_again_and_is_told_with_the_section_folded() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "plugins");
        app.admin.plugins.page.back();
        app.admin.plugins.page.pager.rows.clear();
        frame(&mut app, &ctx, (1280.0, 800.0), vec![]);
        assert!(app.admin.plugins.page.pager.rows.is_empty(), "not read again by itself");
        let seq = app.admin.config.sent();
        app.on_admin_config(seq, Ok(ConfigAns::Saved(None, Vec::new())));
        assert!(app.status.starts_with("Server settings: Saved"), "{}", app.status);
        frame(&mut app, &ctx, (1280.0, 800.0), vec![]);
        assert!(!app.admin.plugins.page.pager.rows.is_empty());
    }

    #[test]
    fn quitting_asks_before_it_drops_what_was_typed() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "smtp");
        assert!(app.may_quit(), "nothing typed");
        app.admin.config.type_draft("EmailSettings.SMTPPort", "1");
        // the window's close button: cancelled, and the question is up
        let mut close = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, (1280.0, 800.0).into())), ..Default::default() };
        close.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
        let mut out = ctx.run_ui(close, |ui| {
            app.close_guard(ui.ctx());
            app.main_ui(ui);
        });
        out.textures_delta.clear();
        assert!(out.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::CancelClose));
        assert_eq!(app.admin.ask_leave, Some(Leave::Quit));
        assert!(!app.may_quit() && app.admin.config.unsaved(), "asking again changes nothing");
        // another question over the console comes first
        app.admin.ask_leave = None;
        let stamp = vec![String::new(); 8];
        let (question, write) = spaces::ask("s", &spaces::Target { space: Space::Team, id: "t1", stamp: &stamp, team: "" }, spaces::Act::Archive);
        app.admin.confirm = Some((question, Change::Space(write)));
        assert!(!app.may_quit() && app.admin.ask_leave.is_none() && app.status.contains("quit"), "{}", app.status);
        // "Discard" closes the window after all
        app.admin.confirm = None;
        assert!(!app.may_quit());
        let size = (1280.0, 800.0);
        frame(&mut app, &ctx, size, vec![]);
        let texts = frame(&mut app, &ctx, size, vec![]);
        let at = texts.iter().rfind(|t| t.0 == "Discard").expect("the question").1 + egui::vec2(4.0, 4.0);
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(&mut app, &ctx, size, vec![egui::Event::PointerMoved(at), click(true)]);
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())), events: vec![click(false)], ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        assert!(out.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Close));
        assert!(app.may_quit() && !app.chat_hidden());
    }

    #[test]
    fn esc_goes_back_a_level_then_out() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "user");
        assert!(app.admin.users.open.is_some());
        let stamp = vec![String::new(); 8];
        let (question, write) = spaces::ask("s", &spaces::Target { space: Space::Team, id: "t1", stamp: &stamp, team: "" }, spaces::Act::Archive);
        app.admin.confirm = Some((question, Change::Space(write)));
        frame(&mut app, &ctx, (1280.0, 800.0), vec![]);
        press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.admin.confirm.is_none() && app.admin.users.open.is_some(), "only the question closes");
        press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.admin.users.open.is_none() && app.chat_hidden());
        press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(!app.chat_hidden());
    }

    #[test]
    fn a_holder_of_a_role_opens_on_the_users_page() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "system_roles");
        frame(&mut app, &ctx, (1280.0, 800.0), vec![]);
        let access = app.admin.access.clone().unwrap();
        let (tj, ivy) = (app.admin.system_roles.list.rows[0].clone(), users::row(&serde_json::json!({"id": "u1", "username": "ivy"})).unwrap());
        assert!(app.admin.users.rows.is_empty(), "the answer went to its own page");
        assert!(matches!(app.open_user(tj.clone(), &access), Some(Cmd::AdminUsers { req: UsersReq::Detail(id, _), .. }) if id == "u0"));
        assert_eq!((app.admin.open, app.admin.users.open.as_ref().map(|r| r.id.as_str())), (Some("users"), Some("u0")));
        // typed changes to the user already open there are kept
        app.demo_admin("user");
        app.admin.user_actions.type_password("u1", "secret");
        app.admin.open = Some("system_roles");
        assert!(app.open_user(tj, &access).is_none() && app.admin.open == Some("system_roles") && app.status.contains("unsaved"));
        assert!(app.open_user(ivy, &access).is_none() && app.admin.open == Some("users") && app.admin.user_actions.password_typed());
    }

    #[test]
    fn a_users_typed_password_does_not_outlive_the_page() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "user");
        let user = app.admin.users.open.as_ref().unwrap().id.clone();
        app.admin.user_actions.type_password(&user, "secret");
        app.admin_go(Leave::Page("teams"));
        assert_eq!((app.admin.open, app.admin.ask_leave), (Some("users"), Some(Leave::Page("teams"))), "asks first");
        // however the page changes
        (app.admin.open, app.admin.ask_leave) = (Some("teams"), None);
        frame(&mut app, &ctx, (1280.0, 800.0), vec![]);
        assert!(!app.admin.user_actions.password_typed() && app.admin.users.open.is_some(), "the user stays open");
        app.admin_escape();
        assert!(app.admin.open.is_none(), "and nothing is asked about it on another page");
    }

    #[test]
    fn what_the_console_covers_is_not_read() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "users");
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let post = |id: &str| serde_json::from_value::<Post>(serde_json::json!({"id": id, "user_id": "u9", "channel_id": demo::MAIN, "message": "hello", "create_at": i64::MAX})).unwrap();
        app.unread.remove(demo::MAIN);
        app.on_posted(post("new1"), None);
        assert_eq!((reads(&sent), app.unread.get(demo::MAIN).map(|u| u.0)), (0, Some(1)));
        app.auto_read(demo::MAIN);
        assert_eq!(reads(&sent), 0);
        assert!(app.posts.iter().any(|p| p.id == "new1"), "the list is up to date on return");
        // a channel switched to behind the console (a link, the open one archived) is not read either
        app.open_channel(demo::MAIN.into());
        assert_eq!(reads(&sent), 0);
        assert!(app.leave_admin(true));
        assert_eq!((reads(&sent), app.unread.get(demo::MAIN)), (1, None));
        // leaving for somewhere else reads nothing
        app.demo_admin("users");
        app.on_posted(post("new2"), None);
        assert!(app.leave_admin(false));
        assert_eq!((reads(&sent), app.unread.get(demo::MAIN).map(|u| u.0)), (0, Some(1)));
    }

    #[test]
    fn the_message_list_is_where_it_was_after_a_visit() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "users");
        app.leave_admin(true);
        let size = (1280.0, 800.0);
        let at = egui::pos2(800.0, 400.0);
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 300.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::NONE };
        frame(&mut app, &ctx, size, vec![egui::Event::PointerMoved(at), wheel]);
        let mut before = vec![];
        for _ in 0..60 {
            before = frame(&mut app, &ctx, size, vec![]);
        }
        app.demo_admin("users");
        for _ in 0..4 {
            frame(&mut app, &ctx, size, vec![]);
        }
        app.leave_admin(true);
        let mut after = vec![];
        for _ in 0..4 {
            after = frame(&mut app, &ctx, size, vec![]);
        }
        assert!(!app.list.at_bottom, "the wheel did not scroll the list");
        let list = |t: &[(String, egui::Pos2)]| t.iter().filter(|t| t.1.x > 340.0 && t.1.y > 80.0 && t.1.y < 640.0).map(|t| (t.0.clone(), t.1.y.round() as i32)).collect::<Vec<_>>();
        assert_eq!(list(&before), list(&after));
    }

    #[test]
    fn a_link_to_the_channel_behind_the_console_reads_it() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "users");
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let name = app.channels.iter().find(|c| c.id == demo::MAIN).unwrap().name.clone();
        app.server = "https://chat.example.com".into();
        let url = format!("mattermost://chat.example.com/{}/channels/{name}", app.teams[app.team].name);
        assert!(app.ext.pending.push(&url, std::time::Instant::now()));
        app.open_external_links(&ctx);
        app.tray_tick(&ctx); // (as `logic` does next)
        assert!(!app.chat_hidden(), "{}", app.status);
        assert_eq!(reads(&sent), 1);
    }

    #[test]
    fn a_link_opened_before_the_window_is_active_reads_its_channel_once_it_is() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "users");
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let name = app.channels.iter().find(|c| c.id == demo::MAIN).unwrap().name.clone();
        app.current = app.channels.iter().find(|c| c.id != demo::MAIN).map(|c| c.id.clone());
        app.server = "https://chat.example.com".into();
        let url = format!("mattermost://chat.example.com/{}/channels/{name}", app.teams[app.team].name);
        assert!(app.ext.pending.push(&url, std::time::Instant::now()));
        app.window_focused = false;
        app.open_external_links(&ctx);
        app.tray_tick(&ctx);
        assert_eq!((app.current.as_deref(), reads(&sent)), (Some(demo::MAIN), 0), "{}", app.status);
        app.window_focused = true;
        app.tray_tick(&ctx);
        assert_eq!(reads(&sent), 1);
    }

    #[test]
    fn a_clicked_notification_leaves_the_console() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx, "users");
        let me = app.my_id().to_string();
        app.on_open_channel(me.clone(), demo::MAIN.into(), String::new());
        assert!(!app.chat_hidden());
        app.demo_admin("users");
        app.admin.config.type_draft("EmailSettings.SMTPPort", "1");
        app.on_open_channel(me, demo::MAIN.into(), String::new());
        assert!(app.chat_hidden() && app.admin.ask_leave == Some(Leave::Close));
    }
}
