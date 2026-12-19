mod api;
use api::*;
use chrono::{Local, TimeZone};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind, vec2};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

enum Cmd {
    Login { url: String, user: String, pass: String, mfa: String },
    Channels(String),
    Posts(String),
    Send(String, String),
    User(String),
    Read(String),
    Search(String),
    Dm(String),
}

enum Evt {
    Me(Me),
    Teams(Vec<Team>),
    Channels(Vec<Channel>),
    Members(Vec<Member>),
    People(String, Vec<Me>),
    Dm(Channel),
    Posts(String, Vec<Post>),
    Posted(Post),
    User(String, String),
    Err(String),
}

#[derive(Clone)]
struct Out(Sender<Evt>, egui::Context);

impl Out {
    fn send(&self, e: Evt) {
        let _ = self.0.send(e);
        self.1.request_repaint();
    }
}

fn worker(rx: Receiver<Cmd>, out: Out) {
    let mut client = None;
    for cmd in rx {
        if let Err(e) = handle(cmd, &mut client, &out) {
            out.send(Evt::Err(e.to_string()));
        }
    }
}

fn handle(cmd: Cmd, client: &mut Option<Client>, out: &Out) -> Result<(), Box<dyn Error>> {
    if let Cmd::Login { url, user, pass, mfa } = cmd {
        let c = Client::login(&url, &user, &pass, &mfa)?;
        out.send(Evt::Me(c.me()?));
        out.send(Evt::Teams(c.teams()?));
        let (c2, o2) = (c.clone(), out.clone());
        thread::spawn(move || ws_loop(c2, |p| o2.send(Evt::Posted(p))));
        *client = Some(c);
        return Ok(());
    }
    let c = client.as_ref().ok_or("not logged in")?;
    match cmd {
        Cmd::Channels(t) => {
            out.send(Evt::Channels(c.channels(&t)?));
            out.send(Evt::Members(c.members(&t)?));
        }
        Cmd::Read(ch) => c.mark_read(&ch)?,
        Cmd::Search(q) => out.send(Evt::People(q.clone(), c.search_users(&q)?)),
        Cmd::Dm(id) => out.send(Evt::Dm(c.direct(&id)?)),
        Cmd::Posts(ch) => out.send(Evt::Posts(ch.clone(), c.posts(&ch)?)),
        Cmd::Send(ch, m) => c.send(&ch, &m)?,
        Cmd::User(id) => out.send(Evt::User(id.clone(), c.username(&id)?)),
        Cmd::Login { .. } => unreachable!(),
    }
    Ok(())
}

// Palette from the design canvas ("matterless: wireframes and mock-ups").
const GROUND: Color32 = Color32::from_rgb(0x14, 0x16, 0x1a);
const PANEL: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x24);
const RAIL: Color32 = Color32::from_rgb(0x0f, 0x11, 0x15);
const RAISED: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x39);
const BORDER: Color32 = Color32::from_rgb(0x2d, 0x32, 0x3c);
const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xec);
const BODY: Color32 = Color32::from_rgb(0xd5, 0xd9, 0xe0);
const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa1, 0xad);
const FAINT: Color32 = Color32::from_rgb(0x8b, 0x93, 0xa1);
const ACCENT: Color32 = Color32::from_rgb(0x3f, 0xd0, 0xb4);
const ON_ACCENT: Color32 = Color32::from_rgb(0x06, 0x24, 0x1e);
const AVATARS: [Color32; 6] = [
    Color32::from_rgb(0x7c, 0xc4, 0xff),
    Color32::from_rgb(0xff, 0xb8, 0x6b),
    Color32::from_rgb(0xb6, 0x9c, 0xff),
    Color32::from_rgb(0x6f, 0xdc, 0x9f),
    Color32::from_rgb(0xff, 0x9e, 0xb5),
    Color32::from_rgb(0xe8, 0xd4, 0x6a),
];

fn theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = GROUND;
    v.window_fill = PANEL;
    v.extreme_bg_color = PANEL;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    v.widgets.noninteractive.fg_stroke.color = TEXT;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    ctx.set_visuals(v);
}

fn initials(s: &str) -> String {
    let w: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let i: String = if w.len() >= 2 {
        w.iter().take(2).filter_map(|w| w.chars().next()).collect()
    } else {
        w.first().map(|w| w.chars().take(2).collect()).unwrap_or_default()
    };
    i.to_uppercase()
}

fn avatar_color(user_id: &str) -> Color32 {
    AVATARS[user_id.bytes().map(usize::from).sum::<usize>() % AVATARS.len()]
}

/// A direct channel is named "<id>__<id>"; return the id that isn't mine (mine if it's a note-to-self).
fn dm_other<'a>(name: &'a str, me: &'a str) -> Option<&'a str> {
    let mut ids = name.split("__");
    let (a, b) = (ids.next()?, ids.next()?);
    Some(if a == me { b } else { a })
}

/// Indexes of `labels` matching `query` (case-insensitive substring), prefix matches first, at most `limit`.
fn filter(labels: &[String], query: &str, limit: usize) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<usize> = (0..labels.len()).filter(|&i| labels[i].to_lowercase().contains(&q)).collect();
    hits.sort_by_key(|&i| !labels[i].to_lowercase().starts_with(&q));
    hits.truncate(limit);
    hits
}

fn when(ms: i64) -> Option<chrono::DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

#[derive(PartialEq, Clone, Copy)]
enum Glyph {
    Hash,
    Ring,
    Dot,
}

/// One 32px sidebar row, painted by hand to match the mock-up. True when clicked.
fn sidebar_row(ui: &mut egui::Ui, label: &str, glyph: Glyph, active: bool, unread: bool, badge: i64) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let bg = if active { RAISED } else if resp.hovered() { RAISED.gamma_multiply(0.5) } else { Color32::TRANSPARENT };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(6), bg);
    let c = rect.left_center() + vec2(18.0, 0.0);
    match glyph {
        Glyph::Hash => drop(p.text(c, Align2::CENTER_CENTER, "#", FontId::proportional(15.0), FAINT)),
        Glyph::Ring => drop(p.circle_stroke(c, 4.0, Stroke::new(1.5, FAINT))),
        Glyph::Dot => drop(p.circle_filled(c, 4.5, FAINT)),
    }
    let col = if active || unread { TEXT } else { MUTED };
    p.text(rect.left_center() + vec2(34.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(14.0), col);
    if badge > 0 {
        let g = p.layout_no_wrap(badge.to_string(), FontId::proportional(11.0), ON_ACCENT);
        let pill = egui::Rect::from_center_size(rect.right_center() - vec2(10.0 + g.size().x / 2.0 + 6.0, 0.0), vec2(g.size().x + 14.0, 17.0));
        p.rect_filled(pill, CornerRadius::same(9), ACCENT);
        p.galley(pill.center() - g.size() / 2.0, g, ON_ACCENT);
    }
    resp.clicked()
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(title.to_uppercase()).size(11.0).color(FAINT).strong());
    });
}

fn avatar(ui: &mut egui::Ui, id: &str, name: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(8), avatar_color(id));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(name), FontId::proportional(size * 0.38), Color32::from_rgb(0x0d, 0x10, 0x14));
}

fn day_divider(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let font = FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap(text.into(), font, FAINT).size().x;
    let (y, mid) = (rect.center().y, rect.center().x);
    let line = Stroke::new(1.0, BORDER);
    ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(mid - w / 2.0 - 12.0, y)], line);
    ui.painter().line_segment([egui::pos2(mid + w / 2.0 + 12.0, y), egui::pos2(rect.right(), y)], line);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), FAINT);
}

fn field(ui: &mut egui::Ui, label: &str, text: &mut String, password: bool) -> egui::Response {
    ui.label(RichText::new(label).size(12.0).color(MUTED));
    let r = ui.add(egui::TextEdit::singleline(text).password(password).desired_width(f32::INFINITY).margin(Margin::symmetric(12, 11)));
    ui.add_space(8.0);
    r
}

struct App {
    tx: Sender<Cmd>,
    rx: Receiver<Evt>,
    url: String,
    user: String,
    pass: String,
    mfa: String,
    logged_in: bool,
    me: Option<Me>,
    teams: Vec<Team>,
    team: usize,
    channels: Vec<Channel>,
    current: Option<String>,
    posts: Vec<Post>,
    names: HashMap<String, String>,
    asked: HashSet<String>,
    draft: String,
    status: String,
    switcher: Option<Switcher>,
    /// channel id -> (unread messages, mentions)
    unread: HashMap<String, (i64, i64)>,
}

#[derive(Default)]
struct Switcher {
    query: String,
    sel: usize,
    asked: String,
    people: Vec<Me>,
}

#[derive(Clone, Copy)]
enum Hit {
    Chan(usize),
    Person(usize),
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        theme(&ctx);
        let (ctx_tx, rx) = channel();
        let (tx, cmd_rx) = channel();
        let out = Out(ctx_tx, ctx);
        thread::spawn(move || worker(cmd_rx, out));
        Self {
            tx,
            rx,
            url: String::new(),
            user: String::new(),
            pass: String::new(),
            mfa: String::new(),
            logged_in: false,
            me: None,
            teams: vec![],
            team: 0,
            channels: vec![],
            current: None,
            posts: vec![],
            names: HashMap::new(),
            asked: HashSet::new(),
            draft: String::new(),
            status: String::new(),
            switcher: None,
            unread: HashMap::new(),
        }
    }

    fn cmd(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    fn my_id(&self) -> &str {
        self.me.as_ref().map_or("", |m| m.id.as_str())
    }

    fn lookup(&mut self, id: &str) {
        if self.asked.insert(id.to_string()) {
            self.cmd(Cmd::User(id.to_string()));
        }
    }

    fn label(&self, c: &Channel) -> String {
        if c.kind == "D" {
            if let Some(id) = dm_other(&c.name, self.my_id()) {
                return self.names.get(id).cloned().unwrap_or_else(|| "…".into());
            }
        }
        if c.display_name.is_empty() { c.name.clone() } else { c.display_name.clone() }
    }

    fn select_team(&mut self, i: usize) {
        self.team = i;
        self.channels.clear();
        self.current = None;
        self.posts.clear();
        self.cmd(Cmd::Channels(self.teams[i].id.clone()));
    }

    fn open_channel(&mut self, id: String) {
        self.current = Some(id.clone());
        self.posts.clear();
        self.unread.remove(&id);
        self.cmd(Cmd::Read(id.clone()));
        self.cmd(Cmd::Posts(id));
    }

    /// Ctrl/Cmd+K: filter this team's channels and DMs by name, and search the server for people to message.
    fn switcher_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut sw) = self.switcher.take() else { return };
        let me = self.my_id().to_string();
        let items: Vec<(String, String, Glyph)> = self
            .channels
            .iter()
            .map(|c| (self.label(c), c.id.clone(), match c.kind.as_str() { "P" => Glyph::Ring, "O" => Glyph::Hash, _ => Glyph::Dot }))
            .collect();
        let labels: Vec<String> = items.iter().map(|i| i.0.clone()).collect();
        let q = sw.query.trim().to_string();
        if q.len() >= 2 && q != sw.asked {
            sw.asked = q.clone();
            self.cmd(Cmd::Search(q.clone()));
        } else if q.len() < 2 {
            sw.asked.clear();
            sw.people.clear();
        }
        // People you already have a direct channel with show up as channels above.
        let has_dm = |id: &str| self.channels.iter().any(|c| c.kind == "D" && dm_other(&c.name, &me) == Some(id));
        let people: Vec<Me> = sw.people.iter().filter(|u| u.id != me && !has_dm(&u.id)).take(5).cloned().collect();
        let mut rows: Vec<Hit> = filter(&labels, &sw.query, 8).into_iter().map(Hit::Chan).collect();
        rows.extend((0..people.len()).map(Hit::Person));

        let (down, up, enter) = ui.input_mut(|i| {
            (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        });
        if down {
            sw.sel += 1;
        }
        if up {
            sw.sel = sw.sel.saturating_sub(1);
        }
        sw.sel = sw.sel.min(rows.len().saturating_sub(1));
        let mut chosen = enter.then(|| rows.get(sw.sel).copied()).flatten();

        let resp = egui::Modal::new(ui.make_persistent_id("switcher"))
            .frame(egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, Color32::from_rgb(0x3a, 0x40, 0x4c))).corner_radius(12).inner_margin(Margin::same(8)))
            .show(ui.ctx(), |ui| {
                ui.set_width(520.0);
                let r = ui.add(egui::TextEdit::singleline(&mut sw.query).frame(egui::Frame::NONE).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 10)).hint_text("Jump to a channel or person…"));
                r.request_focus();
                ui.separator();
                for (n, h) in rows.iter().enumerate() {
                    let first_person = matches!(h, Hit::Person(_)) && (n == 0 || matches!(rows[n - 1], Hit::Chan(_)));
                    if first_person {
                        section(ui, "People");
                    }
                    let clicked = match h {
                        Hit::Chan(i) => sidebar_row(ui, &items[*i].0, items[*i].2, n == sw.sel, false, 0),
                        Hit::Person(i) => sidebar_row(ui, &people[*i].username, Glyph::Dot, n == sw.sel, false, 0),
                    };
                    if clicked {
                        chosen = Some(*h);
                    }
                }
                if rows.is_empty() {
                    ui.label(RichText::new("No matches").color(FAINT));
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Up/Down to move, Enter to open, Esc to close").size(12.0).color(FAINT));
            });
        match chosen {
            Some(Hit::Chan(i)) => self.open_channel(items[i].1.clone()),
            Some(Hit::Person(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.cmd(Cmd::Dm(people[i].id.clone()));
            }
            None if !resp.should_close() => self.switcher = Some(sw),
            None => {}
        }
    }

    fn drain(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Evt::Me(m) => {
                    self.asked.insert(m.id.clone());
                    self.names.insert(m.id.clone(), m.username.clone());
                    self.me = Some(m);
                }
                Evt::Teams(t) => {
                    self.logged_in = true;
                    self.status.clear();
                    self.teams = t;
                    if !self.teams.is_empty() {
                        self.select_team(0);
                    }
                }
                Evt::Channels(c) => {
                    let me = self.my_id().to_string();
                    for ch in c.iter().filter(|c| c.kind == "D") {
                        if let Some(o) = dm_other(&ch.name, &me) {
                            self.lookup(o);
                        }
                    }
                    self.channels = c;
                }
                Evt::Posts(ch, p) if self.current.as_deref() == Some(&ch) => self.posts = p,
                Evt::Members(ms) => {
                    for m in ms {
                        let total = self.channels.iter().find(|c| c.id == m.channel_id).map_or(0, |c| c.total_msg_count);
                        let unread = (total - m.msg_count).max(0);
                        if unread > 0 {
                            self.unread.insert(m.channel_id, (unread, m.mention_count));
                        }
                    }
                }
                Evt::Posted(p) => {
                    let mine = p.user_id == self.my_id();
                    if self.current.as_deref() == Some(&p.channel_id) {
                        if !mine {
                            self.cmd(Cmd::Read(p.channel_id.clone()));
                        }
                        if !self.posts.iter().any(|x| x.id == p.id) {
                            self.posts.push(p);
                        }
                    } else if !mine {
                        // shortcut: a mention is "@username" in the text or any direct message; the server's own rules (@channel, keywords) are not mirrored.
                        let dm = self.channels.iter().any(|c| c.id == p.channel_id && c.kind == "D");
                        let tag = format!("@{}", self.me.as_ref().map_or("", |m| m.username.as_str()));
                        let e = self.unread.entry(p.channel_id).or_default();
                        e.0 += 1;
                        e.1 += i64::from(dm || p.message.contains(&tag));
                    }
                }
                Evt::People(q, users) => {
                    if let Some(sw) = self.switcher.as_mut().filter(|sw| sw.asked == q) {
                        sw.people = users;
                    }
                }
                Evt::Dm(c) => {
                    if !self.channels.iter().any(|x| x.id == c.id) {
                        self.channels.push(c.clone());
                    }
                    self.open_channel(c.id);
                }
                Evt::User(id, n) => {
                    self.names.insert(id, n);
                }
                Evt::Err(e) => self.status = e,
                _ => {}
            }
        }
    }

    fn login_screen(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() - 470.0).max(0.0) / 2.0);
                ui.allocate_ui(vec2(380.0, 470.0), |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.label(RichText::new("matterless").size(26.0).strong());
                        ui.add_space(4.0);
                        ui.label(RichText::new("Sign in to your Mattermost server. Your password is only sent to the server you enter.").color(MUTED));
                        ui.add_space(18.0);
                        field(ui, "Server", &mut self.url, false);
                        field(ui, "Username or email", &mut self.user, false);
                        let pw = field(ui, "Password", &mut self.pass, true);
                        let mf = field(ui, "MFA code (if enabled)", &mut self.mfa, false);
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let btn = egui::Button::new(RichText::new("Log in").color(ON_ACCENT).strong()).fill(ACCENT).min_size(vec2(ui.available_width(), 44.0));
                        if ui.add(btn).clicked() || ((pw.lost_focus() || mf.lost_focus()) && enter) {
                            self.status = "logging in…".into();
                            let (pass, mfa) = (std::mem::take(&mut self.pass), std::mem::take(&mut self.mfa));
                            self.cmd(Cmd::Login { url: self.url.clone(), user: self.user.clone(), pass, mfa });
                        }
                        ui.add_space(8.0);
                        let col = if self.status.ends_with('…') { MUTED } else { Color32::from_rgb(0xff, 0x8f, 0x8f) };
                        ui.label(RichText::new(&self.status).color(col));
                    });
                });
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.drain();
        if !self.logged_in {
            return self.login_screen(ui);
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
            self.switcher = if self.switcher.is_some() { None } else { Some(Switcher::default()) };
        }
        let mut pick_team = None;
        let mut pick_channel = None;

        egui::Panel::left("rail")
            .exact_size(64.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(RAIL).inner_margin(Margin::symmetric(12, 14)))
            .show(ui, |ui| {
                for (i, t) in self.teams.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                    let active = i == self.team;
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(10), if active { RAISED } else { PANEL });
                    p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, BORDER), StrokeKind::Inside);
                    p.text(rect.center(), Align2::CENTER_CENTER, initials(&t.display_name), FontId::proportional(14.0), TEXT);
                    if active {
                        p.rect_filled(egui::Rect::from_min_size(rect.left_top() + vec2(-10.0, 10.0), vec2(4.0, 20.0)), CornerRadius::same(2), ACCENT);
                    }
                    if resp.on_hover_text(&t.display_name).clicked() {
                        pick_team = Some(i);
                    }
                    ui.add_space(4.0);
                }
            });

        egui::Panel::left("sidebar").exact_size(260.0).resizable(false).frame(egui::Frame::new().fill(PANEL)).show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let team = self.teams.get(self.team).map_or("", |t| t.display_name.as_str());
            ui.painter().text(rect.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, team, FontId::proportional(15.0), TEXT);
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, BORDER));

            ui.add_space(12.0);
            let jump = egui::Button::new(RichText::new(if cfg!(target_os = "macos") { "Jump to…            Cmd K" } else { "Jump to…            Ctrl K" }).color(FAINT).size(13.0)).fill(GROUND).stroke(Stroke::new(1.0, BORDER)).min_size(vec2(ui.available_width() - 24.0, 34.0));
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                if ui.add(jump).clicked() {
                    self.switcher = Some(Switcher::default());
                }
            });
            let mut chans: Vec<(String, &Channel)> = self.channels.iter().filter(|c| c.kind == "O" || c.kind == "P").map(|c| (self.label(c), c)).collect();
            let mut dms: Vec<(String, &Channel)> = self.channels.iter().filter(|c| c.kind == "D" || c.kind == "G").map(|c| (self.label(c), c)).collect();
            let mut unreads: Vec<(String, &Channel)> = vec![];
            for list in [&mut chans, &mut dms] {
                let (u, rest): (Vec<_>, Vec<_>) = list.drain(..).partition(|(_, c)| self.unread.contains_key(&c.id));
                unreads.extend(u);
                *list = rest;
            }
            for list in [&mut unreads, &mut chans, &mut dms] {
                list.sort_by_key(|(l, _)| l.to_lowercase());
            }

            egui::ScrollArea::vertical().max_height(ui.available_height() - 52.0).show(ui, |ui| {
                ui.add_space(2.0);
                let groups = [("Unreads", &unreads), ("Channels", &chans), ("Direct messages", &dms)];
                for (title, list) in groups {
                    if list.is_empty() && title == "Unreads" {
                        continue;
                    }
                    section(ui, title);
                    for (l, c) in list {
                        let g = match c.kind.as_str() {
                            "P" => Glyph::Ring,
                            "O" => Glyph::Hash,
                            _ => Glyph::Dot,
                        };
                        let (n, m) = self.unread.get(&c.id).copied().unwrap_or_default();
                        if sidebar_row(ui, l, g, self.current.as_deref() == Some(&c.id), n > 0, m) {
                            pick_channel = Some(c.id.clone());
                        }
                    }
                }
            });

            let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
            ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, BORDER));
            let name = self.me.as_ref().map_or("", |m| m.username.as_str());
            let a = egui::Rect::from_min_size(foot.left_top() + vec2(14.0, 12.0), vec2(28.0, 28.0));
            ui.painter().rect_filled(a, CornerRadius::same(7), avatar_color(self.my_id()));
            ui.painter().text(a.center(), Align2::CENTER_CENTER, initials(name), FontId::proportional(12.0), Color32::from_rgb(0x0d, 0x10, 0x14));
            ui.painter().text(foot.left_center() + vec2(52.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), TEXT);
        });

        let cur = self.current.as_ref().and_then(|id| self.channels.iter().find(|c| &c.id == id));
        let title = cur.map(|c| format!("{} {}", if c.kind == "D" { "@" } else { "#" }, self.label(c)));
        let purpose = cur.map(|c| c.purpose.clone()).unwrap_or_default();

        egui::Panel::top("chead")
            .exact_size(56.0)
            .frame(egui::Frame::new().fill(GROUND).inner_margin(Margin::symmetric(24, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(title.as_deref().unwrap_or("matterless")).size(16.0).strong());
                    ui.add_space(6.0);
                    ui.label(RichText::new(&purpose).size(13.0).color(FAINT));
                });
            });

        let mut send = false;
        egui::Panel::bottom("compose").frame(egui::Frame::new().fill(GROUND).inner_margin(Margin { left: 24, right: 24, top: 0, bottom: 20 })).show(ui, |ui| {
            if !self.status.is_empty() {
                ui.colored_label(Color32::from_rgb(0xff, 0x8f, 0x8f), &self.status);
            }
            egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                ui.add_enabled_ui(self.current.is_some(), |ui| {
                    ui.horizontal(|ui| {
                        let hint = format!("Message {}", title.as_deref().unwrap_or(""));
                        let w = ui.available_width() - 70.0;
                        // Enter sends, Shift+Enter is a newline.
                        let id = ui.make_persistent_id("composer");
                        let enter = self.switcher.is_none() && ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                        let r = ui.add(egui::TextEdit::multiline(&mut self.draft).id(id).frame(egui::Frame::NONE).desired_width(w).desired_rows(1).hint_text(hint));
                        let btn = egui::Button::new(RichText::new("Send").color(ON_ACCENT).strong()).fill(ACCENT);
                        if ui.add(btn).clicked() || enter {
                            send = true;
                            r.request_focus();
                        }
                    });
                });
            });
        });
        if send && !self.draft.trim().is_empty() {
            if let Some(ch) = self.current.clone() {
                let msg = std::mem::take(&mut self.draft);
                self.cmd(Cmd::Send(ch, msg));
            }
        }

        let mut ask = vec![];
        egui::CentralPanel::default().frame(egui::Frame::new().fill(GROUND).inner_margin(Margin::symmetric(24, 12))).show(ui, |ui| {
            if self.current.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a channel to start").size(18.0).color(MUTED)));
                return;
            }
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
                let mut prev: Option<&Post> = None;
                for p in &self.posts {
                    let (t, pt) = (when(p.create_at), prev.and_then(|q| when(q.create_at)));
                    let new_day = t.map(|d| d.date_naive()) != pt.map(|d| d.date_naive());
                    if prev.is_none() || new_day {
                        ui.add_space(8.0);
                        day_divider(ui, &t.map(|d| d.format("%a, %b %-d").to_string()).unwrap_or_default());
                        ui.add_space(8.0);
                    }
                    let name = if p.user_id == self.my_id() { Some("You") } else { self.names.get(&p.user_id).map(String::as_str) };
                    if name.is_none() {
                        ask.push(p.user_id.clone());
                    }
                    let grouped = !new_day && prev.is_some_and(|q| q.user_id == p.user_id && p.create_at - q.create_at < 300_000);
                    ui.horizontal_top(|ui| {
                        if grouped {
                            ui.add_space(48.0);
                            ui.add(egui::Label::new(RichText::new(&p.message).color(BODY)).wrap());
                        } else {
                            avatar(ui, &p.user_id, self.names.get(&p.user_id).map_or("?", String::as_str), 36.0);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(name.unwrap_or("…")).strong());
                                    ui.label(RichText::new(t.map(|d| d.format("%-I:%M %p").to_string()).unwrap_or_default()).size(12.0).color(FAINT));
                                });
                                ui.add(egui::Label::new(RichText::new(&p.message).color(BODY)).wrap());
                            });
                        }
                    });
                    ui.add_space(if grouped { 2.0 } else { 14.0 });
                    prev = Some(p);
                }
            });
        });
        for id in ask {
            self.lookup(&id);
        }

        if let Some(i) = pick_team {
            self.select_team(i);
        }
        if let Some(id) = pick_channel {
            self.open_channel(id);
        }
        self.switcher_ui(ui);
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]), ..Default::default() };
    eframe::run_native("matterless", opts, Box::new(|cc| Ok(Box::new(App::new(cc.egui_ctx.clone())))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_from_names_and_usernames() {
        assert_eq!(initials("Team America"), "TA");
        assert_eq!(initials("tj"), "TJ");
        assert_eq!(initials("maya.ortiz"), "MO");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn filter_is_case_insensitive_and_prefix_first() {
        let l: Vec<String> = ["off-topic", "Design-review", "desktop", "ops"].map(String::from).into();
        assert_eq!(filter(&l, "", 10), [0, 1, 2, 3]);
        assert_eq!(filter(&l, "DES", 10), [1, 2]);
        assert_eq!(filter(&l, "o", 2), [0, 3]); // prefixes (off-topic, ops) before substrings
        assert!(filter(&l, "zzz", 10).is_empty());
    }

    #[test]
    fn dm_other_picks_the_other_user() {
        assert_eq!(dm_other("aaa__bbb", "aaa"), Some("bbb"));
        assert_eq!(dm_other("aaa__bbb", "bbb"), Some("aaa"));
        assert_eq!(dm_other("aaa__aaa", "aaa"), Some("aaa")); // note to self
        assert_eq!(dm_other("not-a-dm", "aaa"), None);
    }
}
