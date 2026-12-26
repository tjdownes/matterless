// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Permalinks (spec 030): build a link to a message, recognise links to this server in messages, and jump to a message (load the
//! messages around it: `around`; scroll to it, mark it for a moment). The pure rules are at the top, with tests; the handlers are an `impl App` block
//! (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use url::Url;


/// A jump that has not finished after this many seconds is dropped.
const TIMEOUT: f64 = 90.0;
/// How long the message stays marked, and how long the list keeps scrolling to it (layout can still shift while pictures load).
const MARK_SECS: f64 = 3.0;
const SCROLL_SECS: f64 = 0.6;

/// A team or channel name or a post id as it appears in a link: letters, digits, `-` and `_` only (so no `%` escapes, dots or slashes).
fn plain(seg: &str) -> bool {
    !seg.is_empty() && seg.len() <= 64 && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn plain_user(name: &str) -> bool {
    plain(&name.replace('.', "-"))
}

/// The link to copy for a message: `{server}/{team name}/pl/{post id}`. `None` when the team name or id is not usable.
pub fn link(server: &str, team: &str, post: &str) -> Option<String> {
    (plain(team) && plain(post) && Url::parse(server).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))).then(|| format!("{}/{team}/pl/{post}", server.trim_end_matches('/')))
}

/// The link that opens a channel: `{server}/{team name}/channels/{channel name}` (what `parse` turns back into `Link::Channel`).
pub fn channel_link(server: &str, team: &str, name: &str) -> Option<String> {
    (plain(team) && plain(name) && Url::parse(server).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))).then(|| format!("{}/{team}/channels/{name}", server.trim_end_matches('/')))
}

/// The link that opens a direct message with someone: `{server}/{team name}/messages/@{username}`.
pub fn dm_link(server: &str, team: &str, username: &str) -> Option<String> {
    (plain(team) && plain_user(username) && Url::parse(server).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))).then(|| format!("{}/{team}/messages/@{username}", server.trim_end_matches('/')))
}

/// The server address and the team's URL name, when a link to a message can be made (for the message menu).
pub fn parts<'a>(server: &'a str, team: Option<&'a Team>) -> Option<(&'a str, &'a str)> {
    let team = team?;
    link(server, &team.name, "x").map(|_| (server, team.name.as_str()))
}

const MM_SCHEME: &str = "mattermost://";

/// What a link to this server points at.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Post(String),
    Channel { team: String, name: String },
    /// Direct messages with this username (`…/messages/@name`). Conversations belong to no team, so the link's is not kept.
    Person(String),
}

/// Recognise `{server}/{team}/pl/{post id}`, `{server}/{team}/channels/{name}`, `{server}/{team}/messages/@{username}` and
/// `{server}/{team}/messages/{name}` of a group or direct message (40 letters and digits, or two user ids). Scheme, host and port must equal the server's exactly
/// (the parser lowercases the host and drops a default port; a login in the address, a query or a fragment is refused), the path must start
/// with the server's own path (a server under `/chat`) and then have exactly those segments (one trailing slash is fine). Anything else is
/// `None` and the link is handled as any other link.
pub fn parse(server: &str, url: &str) -> Option<Link> {
    let s = Url::parse(server).ok()?;
    // `mattermost://host/team/pl/id` is the same link with the app's scheme: read it as the server's own scheme, so the host, port and
    // path rules below apply unchanged (a link for another host is refused like any other).
    let swapped;
    let url = match url.get(..MM_SCHEME.len()).filter(|p| p.eq_ignore_ascii_case(MM_SCHEME)) {
        Some(_) => {
            swapped = format!("{}://{}", s.scheme(), &url[MM_SCHEME.len()..]);
            swapped.as_str()
        }
        None => url,
    };
    let u = Url::parse(url).ok()?;
    if !matches!(s.scheme(), "http" | "https")
        || u.scheme() != s.scheme()
        || u.host().is_none()
        || u.host() != s.host()
        || u.port_or_known_default() != s.port_or_known_default()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return None;
    }
    let base: Vec<&str> = s.path_segments()?.filter(|x| !x.is_empty()).collect();
    let mut segs: Vec<&str> = u.path_segments()?.collect();
    if segs.last() == Some(&"") {
        segs.pop();
    }
    match segs.strip_prefix(base.as_slice())? {
        [team, "pl", id] if plain(team) && plain(id) => Some(Link::Post((*id).to_string())),
        [team, "channels", name] if plain(team) && plain(name) => Some(Link::Channel { team: (*team).to_string(), name: (*name).to_string() }),
        [team, "messages", who] if plain(team) => match who.strip_prefix('@') {
            Some(user) => plain_user(user).then(|| Link::Person(user.to_ascii_lowercase())),
            None => (plain(who) && matches!(who.len(), 40 | 54)).then(|| Link::Channel { team: (*team).to_string(), name: (*who).to_string() }),
        },
        _ => None,
    }
}

/// Take every "open this URL" request that points into this server out of the frame's output and return them (the rest stay for
/// `markdown::filter_open_url`). Run before that filter.
pub fn take_links(ctx: &egui::Context, server: &str) -> Vec<Link> {
    let mut found = vec![];
    if server.is_empty() {
        return found;
    }
    ctx.output_mut(|o| {
        o.commands.retain(|c| match c {
            egui::OutputCommand::OpenUrl(u) => match parse(server, &u.url) {
                Some(l) => {
                    found.push(l);
                    false
                }
                None => true,
            },
            _ => true,
        })
    });
    found.truncate(1); // one click, one jump
    found
}

/// A link into another server of my list, and what it points at there.
#[derive(Clone, Debug, PartialEq)]
pub struct Elsewhere {
    /// Its address as my list has it.
    server: String,
    link: Link,
    /// The link as written.
    url: String,
}

/// The server of my list `url` points into, by the same exact rules as for the one on screen (`parse`).
pub fn elsewhere(others: &[store::Profile], url: &str) -> Option<Elsewhere> {
    others.iter().find_map(|o| Some(Elsewhere { link: parse(&o.server, url)?, server: o.server.clone(), url: url.to_string() }))
}

/// Take the "open this URL" requests that point into another server of my list out of the output (after `take_links`, like it). The one I
/// chose to open in the browser (`confirmed`) stays.
pub fn take_elsewhere(ctx: &egui::Context, others: &[store::Profile], confirmed: Option<&str>) -> Option<Elsewhere> {
    let mut found = None;
    ctx.output_mut(|o| {
        o.commands.retain(|c| match c {
            egui::OutputCommand::OpenUrl(u) if confirmed != Some(u.url.as_str()) => match elsewhere(others, &u.url) {
                Some(e) => {
                    found.get_or_insert(e);
                    false
                }
                None => true,
            },
            _ => true,
        })
    });
    found
}

/// `link` as a `mattermost://` link into `server` (a message and a person are found without the team, so its place is `_`).
fn app_link(server: &str, link: &Link) -> String {
    let place = server.split_once("://").map_or(server, |s| s.1);
    match link {
        Link::Post(id) => format!("{MM_SCHEME}{place}/_/pl/{id}"),
        Link::Channel { team, name } if matches!(name.len(), 40 | 54) => format!("{MM_SCHEME}{place}/{team}/messages/{name}"),
        Link::Channel { team, name } => format!("{MM_SCHEME}{place}/{team}/channels/{name}"),
        Link::Person(name) => format!("{MM_SCHEME}{place}/_/messages/@{name}"),
    }
}

/// Take every "open this URL" request with the `mattermost://` scheme out of the output (run after `take_links`, so what is left
/// is for another server or not a link we understand: it must never be handed to the system, which could start anything registered
/// for that scheme) and return a note for the status line.
pub fn take_foreign(ctx: &egui::Context, server: &str) -> Option<String> {
    let mut note = None;
    ctx.output_mut(|o| {
        o.commands.retain(|c| match c {
            egui::OutputCommand::OpenUrl(u) if is_app_link(&u.url) => {
                note = Some(foreign_note(server, &u.url));
                false
            }
            _ => true,
        })
    });
    note
}

/// "That link is for <host>, not this server": names the other host (plain letters, digits, `.`, `-`, `:` only, cut short).
pub fn foreign_note(server: &str, url: &str) -> String {
    let host: String = url[MM_SCHEME.len()..].split(['/', '?', '#']).next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')).take(60).collect();
    let this = Url::parse(server).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    if host.is_empty() || this.is_empty() || host.eq_ignore_ascii_case(&this) {
        "That mattermost:// link is not one this app can open.".into()
    } else {
        format!("That link is for {host}, not {this}: mattermost:// links open only for the servers in your list.")
    }
}

/// Where a link points, as the server describes it (for a channel that is not in my list).
#[derive(Debug, PartialEq)]
pub struct Place {
    /// Empty for a direct or group message.
    pub team: String,
    /// For `Link::Person`: the user's id.
    pub channel: String,
    pub name: String,
    pub open: bool,
    pub in_team: bool,
    pub in_channel: bool,
}

impl Place {
    /// From `GET /posts/{id}/info`; `None` when the ids are not usable.
    pub fn from_info(v: &serde_json::Value) -> Option<Self> {
        let s = |k: &str| v[k].as_str().unwrap_or("");
        let (team, channel) = (s("team_id"), s("channel_id"));
        ((team.is_empty() || safe_id(team).is_ok()) && safe_id(channel).is_ok()).then(|| Self {
            team: team.into(),
            channel: channel.into(),
            name: clean_to(s("channel_display_name"), 64),
            open: s("channel_type") == "O",
            // a direct or group message has no team to be in
            in_team: team.is_empty() || v["has_joined_team"] == true,
            in_channel: v["has_joined_channel"] == true,
        })
    }
}

/// A join waiting for my yes.
pub struct Join {
    team: String,
    channel: String,
    name: String,
    link: Link,
    from: Option<String>,
}

/// The state of a jump to a message or channel.
pub enum Jump {
    /// Moved to another team, or the list was behind: `link` is followed again when that team's channel list arrives.
    Switching { team: String, link: Link, started: f64 },
    /// Asked the server where a link points; `why` is shown if it does not say.
    Finding { link: Link, why: String, switched: bool, from: Option<String>, started: f64 },
    /// Asking me whether to join the channel.
    Confirm(Join),
    /// Asking me whether to switch to the server the link is for.
    Elsewhere(Elsewhere),
    /// I said yes (when): done before the next frame, as it replaces the whole `App` (`leave_for_link`).
    Leaving(Elsewhere, f64),
    /// The join is on its way.
    Joining { channel: String, link: Link, from: Option<String>, started: f64 },
    /// Asked the server which channel the message is in (and when it was written).
    Resolving { post: String, switched: bool, from: Option<String>, started: f64 },
    /// The channel is open; once its first page is here without the message, the messages around it are asked for (`asked`).
    Seeking { channel: String, post: String, asked: bool, started: f64 },
    /// The message is a reply: its thread panel is open and the reply not in it yet. The channel shows the root meanwhile.
    InThread { root: String, post: String, started: f64 },
    /// The message is held: the channel scrolls to `scroll` (the thread's root for a reply), the thread panel to `post`. Both are marked.
    Reveal { post: String, scroll: String, started: f64 },
}

impl Jump {
    /// A question is open: nothing else may take its place.
    pub fn asking(&self) -> bool {
        matches!(self, Jump::Confirm(_) | Jump::Elsewhere(_) | Jump::Leaving(..))
    }

    /// The ids to mark while a jump has just arrived.
    pub fn mark(&self, now: f64) -> Option<(&str, &str)> {
        match self {
            Jump::Reveal { post, scroll: root, started } | Jump::InThread { post, root, started } if now - started < MARK_SECS => Some((post, root)),
            _ => None,
        }
    }

    /// The row the channel's list should keep scrolling to.
    pub fn scroll(&self, now: f64) -> Option<&str> {
        match self {
            Jump::Reveal { scroll: row, started, .. } | Jump::InThread { root: row, started, .. } if now - started < SCROLL_SECS => Some(row),
            _ => None,
        }
    }

    /// The same for the thread panel.
    pub fn thread_scroll(&self, now: f64) -> Option<&str> {
        match self {
            Jump::Reveal { post, started, .. } if now - started < SCROLL_SECS => Some(post),
            _ => None,
        }
    }
}

/// The most posts of a thread the server is asked for.
const THREAD_ALL: usize = THREAD_MAX_PAGES * THREAD_PAGE;
/// A link that waits for a refused server switch is dropped after this many seconds.
const LEAVE_SECS: f64 = 60.0;
const LOADING: &str = "Opening the message…";
const HIDDEN: &str = "it is a join or leave notice, and those are hidden (Settings > Display > Show join and leave messages)";
const NOT_LISTED: &str = "it is in a channel that is not in your list";
const NOT_MEMBER: &str = "That link is for a team you are not a member of.";
/// One link moves me to another team once at most, whatever the server says next.
const SWITCHED: &str = "the server now says it is in yet another team";

impl App {
    /// Open a link that points into this server.
    pub fn open_link(&mut self, l: Link) {
        self.follow(l, false);
    }

    /// `switched`: this link has already moved me to another team.
    fn follow(&mut self, l: Link, switched: bool) {
        match l {
            Link::Post(id) => self.jump_post(id, switched),
            Link::Person(name) => {
                self.jump = None;
                self.clear_progress();
                match self.names.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)).map(|(id, _)| id.clone()) {
                    Some(id) => self.open_person(id),
                    None => self.find(Link::Person(name), "the server knows nobody by that name, or you may not see them".into(), switched),
                }
            }
            Link::Channel { team, name } => {
                self.jump = None; // a newer link replaces whatever was on its way
                self.clear_progress();
                // a direct or group message is in every team's list
                if let Some(c) = self.channels.iter().find(|c| c.name == name && matches!(c.kind.as_str(), "D" | "G")).map(|c| c.id.clone()) {
                    self.show_channel(c);
                } else if self.teams.get(self.team).is_none_or(|t| t.name != team) {
                    match self.teams.iter().position(|t| t.name == team) {
                        Some(i) if !switched => self.switch_for(i, Link::Channel { team, name }),
                        Some(_) => self.fail_link(&Link::Channel { team, name }, SWITCHED),
                        None => self.status = NOT_MEMBER.into(),
                    }
                } else if let Some(c) = self.channels.iter().find(|c| c.name == name).map(|c| c.id.clone()) {
                    self.show_channel(c);
                } else {
                    self.find(Link::Channel { team, name }, "that channel cannot be found".into(), switched);
                }
            }
        }
    }

    /// Open a channel a link points to. A direct or group message closed in the sidebar is listed there again.
    fn show_channel(&mut self, id: String) {
        if self.current.as_deref() != Some(&id) {
            self.open_channel(id.clone());
        }
        self.reopen_conversation(&id);
    }

    /// Open my direct messages with someone. If there are none yet, open the person's card, which offers to start them: a link must not
    /// make a conversation on the server by itself.
    fn open_person(&mut self, id: String) {
        let me = self.my_id();
        match self.channels.iter().find(|c| c.kind == "D" && dm_other(&c.name, me) == Some(id.as_str())).map(|c| c.id.clone()) {
            Some(c) => self.show_channel(c),
            None => self.open_profile(id),
        }
    }

    /// Open team `i` and follow `link` once its channel list is here.
    fn switch_for(&mut self, i: usize, link: Link) {
        self.select_team(i);
        self.status = format!("Opening it in the team {}…", clean_to(&self.teams[i].display_name, 60));
        self.jump = Some(Jump::Switching { team: self.teams[i].id.clone(), link, started: self.now });
    }

    /// The channel list arrived: go on with a link that moved me to this team.
    pub fn resume_link(&mut self) {
        if matches!(&self.jump, Some(Jump::Switching { team, .. }) if self.team_id() == Some(team.as_str()))
            && let Some(Jump::Switching { link, .. }) = self.jump.take()
        {
            self.status.clear();
            self.follow(link, true);
            if let Some((channel, root)) = self.notif.then_thread.take()
                && self.current == Some(channel)
            {
                self.open_thread(root);
                self.thread_jump = true;
            }
        }
    }

    /// Ask the server where a link points (its channel is not in my list).
    fn find(&mut self, link: Link, why: String, switched: bool) {
        let Some(team) = self.team_id().map(String::from) else { return };
        self.status = "Opening the link…".into();
        self.jump = Some(Jump::Finding { link: link.clone(), why, switched, from: self.current.clone(), started: self.now });
        self.cmd(Cmd::Locate { team, link });
    }

    /// The server's answer to `Cmd::Locate`: go to the other team, ask about joining, or say why not.
    pub fn on_located(&mut self, link: Link, result: Result<Place, String>) {
        let Some(Jump::Finding { link: want, why, switched, from, .. }) = &self.jump else { return };
        if *want != link || *from != self.current {
            return;
        }
        let (why, switched) = (why.clone(), *switched);
        // (a server without `/posts/{id}/info` answers with an error: the first reason says more)
        let Ok(p) = result else { return self.fail_link(&link, &why) };
        self.jump = None;
        self.status.clear();
        if matches!(link, Link::Person(_)) {
            self.open_person(p.channel);
        } else if !p.in_team {
            self.status = NOT_MEMBER.into();
        } else if !p.team.is_empty() && self.team_id() != Some(p.team.as_str()) {
            match self.teams.iter().position(|t| t.id == p.team) {
                Some(i) if !switched => self.switch_for(i, link),
                Some(_) => self.fail_link(&link, SWITCHED),
                None => self.status = NOT_MEMBER.into(),
            }
        } else if p.in_channel || self.channels.iter().any(|c| c.id == p.channel) {
            // the list is behind (a new conversation, say) or the channel is archived: follow the link once more with a new list, and only once
            let Some(team) = self.team_id().map(String::from) else { return };
            self.cmd(Cmd::Channels(team.clone()));
            if switched {
                self.fail_link(&link, &why);
            } else {
                self.status = "Opening the link…".into();
                self.jump = Some(Jump::Switching { team, link, started: self.now });
            }
        } else if p.open && !p.team.is_empty() {
            self.jump = Some(Jump::Confirm(Join { team: p.team, channel: p.channel, name: p.name, link, from: self.current.clone() }));
        } else {
            self.fail_link(&link, "it is in a private channel you are not in");
        }
    }

    /// The question before joining a channel a link points into.
    pub fn join_link_ui(&mut self, ui: &mut egui::Ui) {
        let Some(Jump::Confirm(j)) = &self.jump else { return };
        let title = format!("Join # {}?", j.name);
        let team = self.teams.iter().find(|t| t.id == j.team).map_or("", |t| t.display_name.as_str());
        let what = format!("The link points into a public channel of the team {} that you have not joined. Joining adds you as a member, and others in it can see that.", clean_to(team, 64));
        let (mut go, mut cancel) = (false, false);
        // no default: it opens when the server answers, perhaps while one is typing
        let out = crate::dialog::Dialog::new("join_link", &title).keep_on_backdrop().no_default().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| drop(ui.label(crate::kit::muted(&what))));
            dlg.footer(ui, |ui| {
                go = crate::kit::primary(ui, "Join channel", true);
                cancel = crate::kit::secondary(ui, "Cancel", true);
            });
        });
        if go {
            self.join_confirmed();
        } else if cancel || out.close {
            self.jump = None;
        }
    }

    pub fn ask_elsewhere(&mut self, e: Elsewhere) {
        self.clear_progress();
        self.jump = Some(Jump::Elsewhere(e));
        self.ctx.request_repaint(); // (asked after the frame was drawn)
    }

    /// "This link is for another server": names it as my list does, with its address, and switches only on a click.
    pub fn elsewhere_ui(&mut self, ui: &mut egui::Ui) {
        let Some(Jump::Elsewhere(e)) = &self.jump else { return };
        let e = e.clone();
        let name = self.servers.others.iter().find(|o| o.server == e.server).map_or("", |o| o.name.as_str());
        let (mut go, mut browser, mut cancel) = (false, false, false);
        // no default: a link from another app opens it, perhaps while one is typing
        let out = crate::dialog::Dialog::new("other_server", "This link is for another server").keep_on_backdrop().no_default().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                ui.label(crate::kit::muted("Open it by switching to this server of your list?"));
                if !name.is_empty() {
                    ui.label(RichText::new(clean_to(name, 64)).strong().color(pal().body));
                }
                ui.label(RichText::new(crate::kit::middle(&clean_to(&e.server, 400), 60)).strong().color(pal().body));
                ui.add(egui::Label::new(RichText::new(clean_to(&e.url, 400)).size(12.0).color(pal().faint)).wrap());
            });
            dlg.footer(ui, |ui| {
                go = crate::kit::primary(ui, "Switch and open", true);
                browser = !is_app_link(&e.url) && crate::kit::secondary(ui, "Open in browser", true);
                cancel = crate::kit::secondary(ui, "Cancel", true);
            });
        });
        if go {
            self.jump = Some(Jump::Leaving(e, self.now));
            if self.servers.settling() {
                self.status = "The link opens when your saved sign-ins have been changed: answer the keychain prompt first.".into();
            }
            ui.ctx().request_repaint();
        } else if browser {
            self.jump = None;
            ui.ctx().open_url(egui::OpenUrl::new_tab(e.url.clone())); // `guard_links` lets this one through
            self.link_ok = Some(e.url);
        } else if cancel || out.close {
            self.jump = None;
        }
    }

    /// Switch to the server of a link I chose to open there, and leave the link for its session, like one from outside: it waits for the
    /// sign-in and the channel list. Only the link goes along; that server is asked with its own token. A refused switch says why.
    pub fn leave_for_link(&mut self) {
        let Some(Jump::Leaving(_, started)) = &self.jump else { return };
        if self.busy || self.servers.settling() {
            // refused now: the link waits a while (`elsewhere_ui` said so)
            if self.now - started > LEAVE_SECS {
                self.jump = None;
                self.status = "The link to the other server waited too long and was dropped. Click it again.".into();
            }
            return self.ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        let Some(Jump::Leaving(e, _)) = self.jump.take() else { return };
        self.switch_server(servers::Act::Switch(e.server.clone()));
        if self.server.is_empty() && self.url == e.server {
            self.ext_pending.push(&app_link(&e.server, &e.link), std::time::Instant::now());
        }
    }

    fn join_confirmed(&mut self) {
        let Some(Jump::Confirm(j)) = self.jump.take_if(|j| matches!(j, Jump::Confirm(_))) else { return };
        self.status = "Joining the channel…".into();
        self.jump = Some(Jump::Joining { channel: j.channel.clone(), link: j.link, from: j.from, started: self.now });
        self.cmd(Cmd::Join { team: j.team, id: j.channel });
    }

    /// A join finished. True when it was the one a link asked for and has been dealt with here.
    pub fn on_link_joined(&mut self, id: &str, result: &Result<Option<Channel>, String>) -> bool {
        if !matches!(&self.jump, Some(Jump::Joining { channel, .. }) if channel == id) {
            return false;
        }
        let Some(Jump::Joining { link, from, .. }) = self.jump.take() else { return false };
        self.status.clear();
        match result {
            Ok(Some(c)) if c.id == id => {
                if !self.channels.iter().any(|x| x.id == c.id) {
                    self.channels.push(c.clone());
                    self.chan_rev = self.chan_rev.wrapping_add(1);
                }
                // gone elsewhere meanwhile: the channel is joined, but I am not pulled away
                if from == self.current {
                    self.open_channel(c.id.clone());
                    if let Link::Post(post) = link {
                        self.jump_post(post, true);
                    }
                }
            }
            Ok(_) => self.status = "The server sent something else.".into(),
            Err(e) => self.status = clean_to(&format!("Could not join: {e}"), 240),
        }
        if let Some(t) = self.team_id().map(String::from) {
            self.cmd(Cmd::Channels(t)); // the server's list decides what the sidebar shows
        }
        true
    }

    /// Show a message: from a link, a search result, a pinned or a saved message. Held posts need no request; otherwise the server says
    /// which channel it is in (a refusal is shown with its reason), that channel opens and its history loads back to the message.
    pub fn jump_to(&mut self, post: String) {
        self.jump_post(post, false);
    }

    fn jump_post(&mut self, post: String, switched: bool) {
        if safe_id(&post).is_err() {
            self.status = "That link does not point at a message.".into();
            return;
        }
        if self.posts.iter().any(|p| p.id == post) {
            self.jump = None;
            self.clear_progress();
            self.reveal(post);
            return;
        }
        self.status = LOADING.into();
        self.jump = Some(Jump::Resolving { post: post.clone(), switched, from: self.current.clone(), started: self.now });
        self.cmd(Cmd::Resolve(post));
    }

    pub fn reveal(&mut self, post: String) {
        // a reply whose root is in the list is shown under the root: scroll there and open the thread (a notice made in a thread is listed here)
        let root = self.posts.iter().find(|p| p.id == post && !p.is_system()).map(|p| p.root_id.clone()).filter(|r| !r.is_empty() && self.posts.iter().any(|p| p.id == *r));
        if let Some(root) = root {
            return self.reveal_reply(root, post);
        }
        let me = self.me.as_ref().map_or("", |m| m.username.as_str());
        if !channel_posts(&self.posts, self.settings.hide_join_leave.then_some(me)).iter().any(|p| p.id == post) {
            let hidden = self.posts.iter().any(|p| p.id == post && p.is_join_leave());
            return self.fail(if hidden { HIDDEN } else { "it is a notice without text" });
        }
        if self.status == LOADING {
            self.status.clear();
        }
        self.row_heights.remove(&post);
        self.jump = Some(Jump::Reveal { scroll: post.clone(), post, started: self.now });
    }

    /// Show a reply in its thread's panel. The panel opens with the newest replies: `thread_step` asks for more if it is not among them.
    fn reveal_reply(&mut self, root: String, post: String) {
        match self.thread.as_mut().filter(|t| t.root == root) {
            None => {
                self.open_thread(root.clone());
                self.thread_jump = true;
            }
            Some(t) if !t.posts.iter().any(|p| p.id == post) => {
                t.error.clear();
                self.fetch_thread();
            }
            Some(_) => {}
        }
        self.jump = Some(Jump::InThread { root, post, started: self.now });
        self.thread_step();
    }

    /// The reply a jump waits for is in the open thread: go to it.
    fn thread_step(&mut self) {
        let Some(Jump::InThread { root, post, .. }) = &self.jump else { return };
        if self.thread.as_ref().is_some_and(|t| t.root == *root && t.posts.iter().any(|p| p.id == *post)) {
            let (scroll, post) = (root.clone(), post.clone());
            self.clear_progress();
            self.thread_heights.remove(&post);
            self.jump = Some(Jump::Reveal { scroll, post, started: self.now });
        }
    }

    /// The server's answer for the open thread `root` is in it (`cut`: without its older replies). For a jump to a reply that is not there the
    /// whole thread is asked for.
    pub fn thread_arrived(&mut self, root: &str, cut: bool) {
        self.thread_step();
        if !matches!(&self.jump, Some(Jump::InThread { root: r, .. }) if r == root) {
            return;
        }
        match self.thread.as_mut().filter(|_| cut) {
            Some(t) => {
                t.cap = THREAD_ALL;
                self.fetch_thread();
            }
            None => self.fail("it is not in its thread (it may have been deleted)"),
        }
    }

    /// Ask for the open thread (again), as much of it as the panel wants. All of it is read one page per request: a message I send goes in
    /// between, and closing the panel ends it.
    pub fn fetch_thread(&mut self) {
        let Some(t) = &mut self.thread else { return };
        let (root, cap) = (t.root.clone(), t.cap);
        let whole = cap >= THREAD_ALL;
        t.filling = whole.then(Vec::new);
        self.cmd(if whole { Cmd::ThreadPage { root, from: None } } else { Cmd::Thread(root, cap) });
    }

    /// The next page of a thread read as a whole. The panel changes only when all of it is here.
    /// shortcut: a reaction to a message on a page already read shows with the next refetch (edits are applied, see `on_edited`)
    pub fn on_thread_page(&mut self, root: &str, from: Option<(String, i64)>, result: Result<Vec<Post>, String>) {
        let Some(t) = self.thread.as_mut().filter(|t| t.root == root) else { return };
        let Some(pages) = &mut t.filling else { return };
        let end = |pages: &[Post]| pages.last().map(|p| (p.id.clone(), p.create_at));
        if end(pages) != from {
            return;
        }
        let mut page = match result {
            Ok(p) => p,
            Err(e) => return self.on_thread_failed(root.to_string(), e),
        };
        let short = page.len() < THREAD_PAGE;
        page.sort_by_key(|p| p.create_at);
        let have: HashSet<&str> = pages.iter().map(|p| p.id.as_str()).collect();
        page.retain(|p| !have.contains(p.id.as_str()));
        let finished = short || page.is_empty(); // (nothing new: also a server that ignores the paging)
        pages.extend(page);
        if !finished && pages.len() < THREAD_ALL {
            let from = end(pages);
            return self.cmd(Cmd::ThreadPage { root: root.to_string(), from });
        }
        let mut posts = t.filling.take().unwrap_or_default();
        // an edit that arrived while its page was on the way
        for h in &t.posts {
            if let Some(p) = posts.iter_mut().find(|p| p.id == h.id && p.edit_at < h.edit_at) {
                apply_edit(std::slice::from_mut(p), h, true);
            }
        }
        let cap = t.cap;
        self.on_thread_posts(root.to_string(), cap, crate::api::ThreadFetch { posts, cut: false, newest_missing: !finished });
    }

    /// Drop a "…ing" status line of mine; anything else there stays.
    fn clear_progress(&mut self) {
        if self.status.ends_with('…') {
            self.status.clear();
        }
    }

    pub fn fail(&mut self, why: &str) {
        self.jump = None;
        self.status = format!("Could not open the message: {}", clean_to(why, 200));
    }

    /// `fail` for either kind of link.
    fn fail_link(&mut self, link: &Link, why: &str) {
        self.fail(why);
        match link {
            Link::Post(_) => {}
            Link::Person(_) => self.status = format!("Could not open the direct messages: {}", clean_to(why, 200)),
            Link::Channel { .. } => self.status = format!("Could not open the channel: {}. Public channels are listed in Browse channels (Ctrl/Cmd+Shift+L).", clean_to(why, 200)),
        }
    }

    /// The server's answer to `Cmd::Resolve`. Dropped unless it is the one we wait for and I am still where I was.
    pub fn on_resolved(&mut self, id: String, result: Result<Post, String>) {
        let Some(Jump::Resolving { post, switched, from, .. }) = &self.jump else { return };
        let switched = *switched;
        if *post != id || *from != self.current {
            return;
        }
        let p = match result {
            Ok(p) if p.id == id && safe_id(&p.channel_id).is_ok() => p,
            Ok(_) => return self.fail("the server sent something else"),
            Err(e) => return self.find(Link::Post(id), e, switched),
        };
        if !self.channels.iter().any(|c| c.id == p.channel_id) {
            return self.find(Link::Post(id), NOT_LISTED.into(), switched);
        }
        if self.current.as_deref() != Some(&p.channel_id) {
            self.open_channel_for_message(p.channel_id.clone());
        }
        self.reopen_conversation(&p.channel_id);
        // collapsed reply threads: a reply is never in the channel's pages, so open its thread
        if self.caps.crt && !p.root_id.is_empty() {
            let notice = p.is_system(); // the thread panel lists none
            self.reveal_reply(p.root_id, id);
            if notice {
                self.fail("it is a notice in this thread, which is not listed");
            }
            return;
        }
        self.jump = Some(Jump::Seeking { channel: p.channel_id, post: id, asked: false, started: self.now });
    }

    /// Is a jump waiting for the messages around `id`?
    pub fn seeking(&self, id: &str) -> bool {
        matches!(&self.jump, Some(Jump::Seeking { post, .. }) if post == id)
    }

    pub fn seeking_any(&self) -> bool {
        matches!(self.jump, Some(Jump::Seeking { .. }))
    }

    /// Once per frame.
    pub fn jump_tick(&mut self) {
        self.jump_step();
        self.settle_window();
    }

    /// Move a jump along, drop it when I went elsewhere or it ran out.
    fn jump_step(&mut self) {
        let Some(j) = self.jump.take() else { return };
        if !j.asking() {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(200)); // an open question needs no ticking
        }
        match j {
            Jump::Switching { started, .. } if self.now - started > TIMEOUT => self.clear_progress(),
            Jump::Finding { from, started, .. } | Jump::Joining { from, started, .. } if from != self.current || self.now - started > TIMEOUT => self.clear_progress(),
            Jump::Confirm(j) if j.from != self.current => {}
            Jump::Resolving { from, started, .. } if from != self.current || self.now - started > TIMEOUT => {
                if self.status == LOADING {
                    self.status.clear();
                }
            }
            // (the panel was closed, or shows why the thread could not be loaded)
            Jump::InThread { root, started, .. } if self.now - started > TIMEOUT || self.thread.as_ref().is_none_or(|t| t.root != root || !t.error.is_empty()) => self.clear_progress(),
            Jump::Reveal { started, .. } if self.now - started >= MARK_SECS => {}
            Jump::Seeking { channel, .. } if self.current.as_deref() != Some(channel.as_str()) => {
                if self.status == LOADING {
                    self.status.clear();
                }
            }
            Jump::Seeking { post, .. } if self.posts.iter().any(|p| p.id == post) => self.reveal(post),
            Jump::Seeking { started, .. } if self.now - started > TIMEOUT => self.fail("it took too long"),
            Jump::Seeking { channel, post, asked: false, started } if self.history_known => {
                self.cmd(Cmd::Around { channel: channel.clone(), post: post.clone() });
                self.jump = Some(Jump::Seeking { channel, post, asked: true, started });
            }
            other => self.jump = Some(other),
        }
    }
}

fn is_app_link(url: &str) -> bool {
    url.get(..MM_SCHEME.len()).is_some_and(|p| p.eq_ignore_ascii_case(MM_SCHEME))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const S: &str = "https://chat.example.com";
    const ID: &str = "abcdefghijklmnopqrstuvwxyz";

    fn pl(url: &str) -> Option<Link> {
        parse(S, url)
    }

    #[test]
    fn a_dm_link_names_the_person_and_refuses_odd_names() {
        assert_eq!(dm_link(S, "team-a", "ann.lee").as_deref(), Some("https://chat.example.com/team-a/messages/@ann.lee"));
        assert_eq!(pl(&dm_link(S, "team-a", "Ann.Lee").unwrap()), Some(Link::Person("ann.lee".into())));
        let group = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(pl(&format!("{S}/t/messages/{group}")), Some(Link::Channel { team: "t".into(), name: group.into() }));
        for bad in ["@", "@a%2fb", "@a b", "@@a", "town-square", "@bob/x", ""] {
            assert_eq!(pl(&format!("{S}/t/messages/{bad}")), None, "{bad}");
        }
        assert_eq!(dm_link(S, "team-a", "a/../b"), None);
        assert_eq!(dm_link("ftp://x", "team-a", "ann"), None);
    }

    #[test]
    fn a_channel_link_parses_back_into_the_channel() {
        let u = channel_link(S, "team-a", "town-square").unwrap();
        assert_eq!(u, "https://chat.example.com/team-a/channels/town-square");
        assert_eq!(pl(&u), Some(Link::Channel { team: "team-a".into(), name: "town-square".into() }));
        assert_eq!(channel_link(S, "team a", "x"), None);
        assert_eq!(channel_link(S, "t", "../x"), None);
        assert_eq!(channel_link("", "t", "x"), None);
    }

    fn post(id: &str, at: i64) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": "m", "create_at": at})).unwrap()
    }

    #[test]
    fn the_copied_link_has_the_web_apps_shape() {
        assert_eq!(link(S, "my-team", ID).as_deref(), Some("https://chat.example.com/my-team/pl/abcdefghijklmnopqrstuvwxyz"));
        assert_eq!(link("https://h.example:8065/chat", "t", "p1").as_deref(), Some("https://h.example:8065/chat/t/pl/p1"));
        assert_eq!(link("http://localhost:8065", "t", "p1").as_deref(), Some("http://localhost:8065/t/pl/p1"));
        for (team, id) in [("", ID), ("a/b", ID), ("t", ""), ("t", "a/b"), ("t", "a b"), ("t?x", ID), ("t", "a#b"), ("t", "%41")] {
            assert_eq!(link(S, team, id), None, "{team:?} {id:?}");
        }
        assert_eq!(link("ftp://x", "t", "p"), None);
        assert_eq!(link("", "t", "p"), None);
    }

    #[test]
    fn links_to_this_server_are_recognised_with_the_usual_variations() {
        let post_link = Some(Link::Post(ID.into()));
        assert_eq!(pl(&format!("{S}/team/pl/{ID}")), post_link);
        assert_eq!(pl(&format!("{S}/team/pl/{ID}/")), post_link); // trailing slash
        assert_eq!(pl(&format!("HTTPS://CHAT.EXAMPLE.COM/team/pl/{ID}")), post_link); // scheme and host are not case sensitive
        assert_eq!(pl(&format!("https://chat.example.com:443/team/pl/{ID}")), post_link); // default port spelled out
        assert_eq!(pl(&format!("{S}/team/channels/town-square")), Some(Link::Channel { team: "team".into(), name: "town-square".into() }));
        assert_eq!(pl(&format!("{S}/team/channels/town-square/")), Some(Link::Channel { team: "team".into(), name: "town-square".into() }));
    }

    #[test]
    fn look_alike_and_odd_links_are_not_ours() {
        let id = ID;
        let bad = [
            format!("https://chat.example.com.evil.example/team/pl/{id}"),
            format!("https://evil.example/team/pl/{id}"),
            format!("https://chat.example.com@evil.example/team/pl/{id}"),
            format!("https://evil.example@chat.example.com/team/pl/{id}"), // a login in the address
            format!("https://user:pw@chat.example.com/team/pl/{id}"),
            format!("https://chat.example.com:8443/team/pl/{id}"), // other port
            format!("http://chat.example.com/team/pl/{id}"),       // other scheme
            format!("https://chat.example.com./team/pl/{id}"),     // trailing dot host
            format!("https://sub.chat.example.com/team/pl/{id}"),
            format!("https://chat.example.com\\@evil.example/team/pl/{id}"),
            format!("{S}/team/pl/{id}?x=1"),
            format!("{S}/team/pl/{id}#frag"),
            format!("{S}/team/PL/{id}"),
            format!("{S}/team/pl/{id}/extra"),
            format!("{S}/team/pl"),
            format!("{S}/pl/{id}"),
            format!("{S}/team/pl/%41{id}"),
            format!("{S}/team/pl/{id}%2f.."),
            format!("{S}/te%61m/pl/{id}"),
            format!("{S}/team/pl/../../other/pl/{id}x/y"),
            format!("{S}//team/pl/{id}"),
            format!("{S}/team/channels/"),
            format!("{S}/team/channels/a%2fb"),
            format!("{S}/team/channels/a/b"),
            "https://evil.example/team/messages/@bob".to_string(),
            "javascript:alert(1)".to_string(),
            "file:///etc/passwd".to_string(),
            "not a url".to_string(),
            String::new(),
        ];
        for b in &bad {
            assert_eq!(pl(b), None, "{b}");
        }
        // an empty or unusable server never matches anything
        assert_eq!(parse("", &format!("{S}/team/pl/{ID}")), None);
        assert_eq!(parse("ftp://chat.example.com", "ftp://chat.example.com/team/pl/x"), None);
        // dot segments are resolved by the parser as a browser would, so they cannot smuggle a different path
        assert_eq!(pl(&format!("{S}/team/x/../pl/{ID}")), Some(Link::Post(ID.into())));
    }

    #[test]
    fn mattermost_scheme_links_open_for_this_server_only() {
        let post_link = Some(Link::Post(ID.into()));
        assert_eq!(pl(&format!("mattermost://chat.example.com/team/pl/{ID}")), post_link);
        assert_eq!(pl("MATTERMOST://Chat.Example.com/team/channels/town-square"), Some(Link::Channel { team: "team".into(), name: "town-square".into() }));
        assert_eq!(pl(&format!("mattermost://other.example/team/pl/{ID}")), None); // another host
        assert_eq!(pl(&format!("mattermost://chat.example.com:8443/team/pl/{ID}")), None); // another port
        assert_eq!(pl(&format!("mattermost://u:p@chat.example.com/team/pl/{ID}")), None);
        assert_eq!(pl(&format!("mattermost://chat.example.com/team/pl/{ID}?x=1")), None);
        assert_eq!(parse("http://localhost:8065", "mattermost://localhost:8065/t/pl/p1"), Some(Link::Post("p1".into()))); // the server's own scheme
        assert_eq!(parse("https://h.example/chat", "mattermost://h.example/chat/t/pl/p1"), Some(Link::Post("p1".into())));
        assert_eq!(pl("mattermost:"), None);
        assert_eq!(pl("mattermos://chat.example.com/team/pl/p1"), None);
    }

    #[test]
    fn foreign_mattermost_links_are_dropped_with_a_note() {
        let ctx = egui::Context::default();
        let mut out = egui::PlatformOutput::default();
        out.commands.push(egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab("mattermost://evil.example/t/pl/p1")));
        out.commands.push(egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab("https://example.com/")));
        ctx.output_mut(|o| *o = out);
        let note = take_foreign(&ctx, S).unwrap();
        assert!(note.contains("evil.example") && note.contains("chat.example.com"), "{note}");
        assert_eq!(ctx.output(|o| o.commands.len()), 1); // the https link stays for the usual filter
        assert!(take_foreign(&ctx, S).is_none());
        assert!(foreign_note(S, "mattermost://chat.example.com/x").contains("not one this app can open")); // our own host: no "for X, not X"
        assert!(foreign_note("", "mattermost://a.example/x").contains("not one this app can open"));
        assert!(foreign_note(S, "mattermost://<b>x</b>/").contains("bx") && !foreign_note(S, "mattermost://<b>x</b>/").contains('<'));
    }

    #[test]
    fn a_server_under_a_path_and_a_port() {
        let s = "https://h.example:8443/chat";
        assert_eq!(parse(s, "https://h.example:8443/chat/t/pl/p1"), Some(Link::Post("p1".into())));
        assert_eq!(parse(s, "https://h.example:8443/t/pl/p1"), None); // outside the server's own path
        assert_eq!(parse(s, "https://h.example/chat/t/pl/p1"), None);
        assert_eq!(parse(s, "https://h.example:8443/chatter/t/pl/p1"), None);
        assert_eq!(parse(s, "https://h.example:8443/chat/chat/pl/p1"), Some(Link::Post("p1".into()))); // a team may be called "chat"
        assert_eq!(parse("http://localhost:8065", "http://localhost:8065/t/pl/p1"), Some(Link::Post("p1".into())));
    }

    #[test]
    fn only_links_into_this_server_leave_the_output() {
        let ctx = egui::Context::default();
        let open = |u: &str| egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab(u));
        ctx.output_mut(|o| {
            o.commands.push(open(&format!("{S}/team/pl/{ID}")));
            o.commands.push(open("https://other.example/x"));
            o.commands.push(open(&format!("https://chat.example.com@evil.example/team/pl/{ID}")));
        });
        assert_eq!(take_links(&ctx, S), vec![Link::Post(ID.into())]);
        let left = ctx.output_mut(|o| o.commands.len());
        assert_eq!(left, 2); // the others stay for the safe-URL filter
        assert!(take_links(&ctx, "").is_empty());
    }

    #[test]
    fn a_reveal_marks_for_a_moment_and_scrolls_for_less() {
        let j = Jump::Reveal { post: "p".into(), scroll: "r".into(), started: 10.0 };
        assert_eq!(j.mark(11.0), Some(("p", "r")));
        assert_eq!(j.scroll(10.1), Some("r"));
        assert_eq!(j.scroll(11.0), None);
        assert_eq!(j.mark(10.0 + MARK_SECS), None);
        assert!(Jump::Seeking { channel: "c".into(), post: "p".into(), asked: true, started: 0.0 }.mark(0.0).is_none());
    }

    #[test]
    fn post_info_with_unusable_ids_is_refused() {
        use serde_json::json;
        assert_eq!(Place::from_info(&json!({"channel_id": "../x", "team_id": "t"})), None);
        assert_eq!(Place::from_info(&json!({"channel_id": "c", "team_id": "a/b"})), None);
        assert_eq!(Place::from_info(&json!({})), None);
        let p = Place::from_info(&json!({"channel_id": "c", "team_id": "", "channel_type": "D", "channel_display_name": "a\u{202E}b\n"})).unwrap();
        assert!(p.in_team && !p.open && !p.in_channel && p.name == "ab");
        assert!(!Place::from_info(&json!({"channel_id": "c", "team_id": "t", "has_joined_team": "true"})).unwrap().in_team);
    }

    /// A demo window after one frame.
    fn app() -> App {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        app
    }

    fn channel(id: &str) -> Channel {
        serde_json::from_value(serde_json::json!({"id": id, "type": "O", "name": "secret-plans", "display_name": "Plans"})).unwrap()
    }

    fn place(app: &App, open: bool) -> Place {
        Place { team: app.team_id().unwrap().into(), channel: "c-new".into(), name: "Plans".into(), open, in_team: true, in_channel: false }
    }

    #[test]
    fn a_link_to_an_unjoined_channel_joins_only_after_a_yes() {
        let mut app = app();
        let link = Link::Channel { team: app.teams[app.team].name.clone(), name: "secret-plans".into() };
        let before = app.current.clone();
        app.open_link(link.clone());
        assert!(matches!(app.jump, Some(Jump::Finding { .. })));
        app.on_located(link.clone(), Ok(place(&app, false)));
        assert!(app.jump.is_none() && app.status.contains("private"), "{}", app.status);
        app.open_link(link.clone());
        app.on_located(link.clone(), Ok(place(&app, true)));
        assert!(matches!(app.jump, Some(Jump::Confirm(_))) && app.any_modal() && app.current == before);
        app.join_confirmed();
        app.join_confirmed(); // a second click does nothing
        assert!(matches!(app.jump, Some(Jump::Joining { .. })) && !app.any_modal());
        let team = app.team_id().unwrap().to_string();
        app.on_chan_done(team, channels::ChanAct::Join, "c-new".into(), Ok(Some(channel("c-new"))));
        assert!(app.jump.is_none() && app.current.as_deref() == Some("c-new"));
        // an answer nobody waits for changes nothing
        app.on_located(link, Ok(place(&app, true)));
        assert!(app.jump.is_none());
    }

    /// I said yes to opening `url` on its server.
    pub fn agreed(app: &mut App, url: &str) {
        app.jump = elsewhere(&app.servers.others, url).map(|e| Jump::Leaving(e, app.now));
    }

    fn others() -> Vec<store::Profile> {
        ["https://b.test", "https://c.test:8443/chat"].map(|s| store::Profile { server: s.into(), ..Default::default() }).into()
    }

    #[test]
    fn a_link_for_another_server_of_the_list_is_known_only_by_its_exact_address() {
        let at = |url: &str| elsewhere(&others(), url).map(|e| (e.server, e.link));
        assert_eq!(at("https://b.test/t/pl/abc"), Some(("https://b.test".into(), Link::Post("abc".into()))));
        assert_eq!(at("mattermost://c.test:8443/chat/t/messages/@Ann"), Some(("https://c.test:8443/chat".into(), Link::Person("ann".into()))));
        for url in ["http://b.test/t/pl/abc", "https://b.test.evil.example/t/pl/abc", "https://evil-b.test/t/pl/abc", "https://b.test@evil.example/t/pl/abc", "https://b.test:444/t/pl/abc", "https://b.tеst/t/pl/abc", "https://c.test:8443/t/pl/abc", "https://b.test/t/pl/abc?x=1", "https://b.test/"] {
            assert_eq!(at(url), None, "{url}");
        }
        // what is handed to the other server's session reads as the same link there
        for link in [Link::Post("abc".into()), Link::Person("ann.lee".into()), Link::Channel { team: "t".into(), name: "dev".into() }, Link::Channel { team: "t".into(), name: "a".repeat(40) }] {
            for o in others() {
                assert_eq!(parse(&o.server, &app_link(&o.server, &link)), Some(link.clone()));
            }
        }
    }

    #[test]
    fn a_link_for_another_server_switches_only_after_a_yes() {
        let clicked = |app: &mut App, url: &str| {
            let ctx = app.ctx.clone();
            ctx.begin_pass(Default::default());
            ctx.open_url(egui::OpenUrl::new_tab(url));
            app.guard_links(&ctx);
            let left = ctx.output(|o| o.commands.len());
            let _ = ctx.end_pass();
            left
        };
        let url = "https://b.test/t/pl/abc";
        let mut app = app();
        (app.stay, app.server, app.user) = (true, "https://a.test".into(), "ann".into());
        app.servers.others = others();
        assert_eq!(clicked(&mut app, "https://elsewhere.example/t/pl/abc"), 1, "not of my list: the browser, as before");
        assert!(app.jump.is_none());
        assert_eq!(clicked(&mut app, url), 0, "the browser waits for the answer");
        assert!(app.chan_modal() && matches!(&app.jump, Some(Jump::Elsewhere(e)) if e.server == "https://b.test"));
        app.jump_tick();
        app.leave_for_link();
        assert_eq!(app.server, "https://a.test", "nothing happens before the answer");
        // "Open in browser"
        (app.jump, app.link_ok) = (None, Some(url.into()));
        assert!(clicked(&mut app, url) == 1 && app.jump.is_none());

        clicked(&mut app, url);
        let Some(Jump::Elsewhere(e)) = app.jump.take() else { panic!() };
        app.jump = Some(Jump::Leaving(e, 0.0));

        app.leave_for_link();
        assert!(app.server.is_empty() && app.url == "https://b.test" && app.jump.is_none());
        assert_eq!(app.ext_pending.take(true, std::time::Instant::now()).as_deref(), Some("mattermost://b.test/_/pl/abc"));
    }

    #[test]
    fn a_link_into_a_conversation_missing_from_the_list_is_followed_once_more() {
        let mut app = app();
        let mut dm = channel("d-new");
        (dm.kind, dm.name) = ("G".into(), "0123456789abcdef0123456789abcdef01234567".into());
        let link = Link::Channel { team: app.teams[app.team].name.clone(), name: dm.name.clone() };
        let there = || Place { team: String::new(), channel: "d-new".into(), name: String::new(), open: false, in_team: true, in_channel: true };
        let list = app.channels.to_vec();
        app.open_link(link.clone());
        app.on_located(link.clone(), Ok(there()));
        assert!(matches!(app.jump, Some(Jump::Switching { .. })));
        app.on_channels(list.clone()); // still without it
        app.on_located(link.clone(), Ok(there()));
        assert!(app.jump.is_none() && app.status.starts_with("Could not open"), "only once: {}", app.status);

        app.open_link(link.clone());
        app.on_located(link, Ok(there()));
        app.on_channels(list.into_iter().chain([dm]).collect());
        assert!(app.jump.is_none() && app.current.as_deref() == Some("d-new"), "{}", app.status);
    }

    #[test]
    fn a_link_to_a_person_opens_our_messages_or_their_card() {
        let mut app = app();
        let dm = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
        let id = dm_other(&dm.name, app.my_id()).unwrap().to_string();
        let name = app.names[&id].clone();
        app.open_link(Link::Person(name.clone()));
        assert!(app.current.as_deref() == Some(&dm.id) && app.jump.is_none() && !app.any_modal());

        // not known by name: the server is asked, and there is no conversation yet
        app.open_link(Link::Person("new.person".into()));
        assert!(matches!(app.jump, Some(Jump::Finding { .. })));
        app.on_located(Link::Person("new.person".into()), Ok(Place { team: String::new(), channel: "u-new".into(), ..place(&app, false) }));
        assert!(app.jump.is_none() && app.any_modal() && app.current.as_deref() == Some(&dm.id));
        app.open_link(Link::Person("nobody".into()));
        app.on_located(Link::Person("nobody".into()), Err("404".into()));
        assert!(app.status.contains("direct messages") && app.status.contains("nobody by that name"), "{}", app.status);
    }

    #[test]
    fn a_link_to_another_team_switches_and_goes_on_when_its_channels_arrive() {
        let mut app = app();
        app.open_link(Link::Channel { team: "nobody".into(), name: "x".into() });
        assert!(app.jump.is_none() && app.status == NOT_MEMBER);
        app.open_link(Link::Channel { team: "ops".into(), name: "secret-plans".into() });
        assert!(app.team_id() == Some("t-ops") && matches!(app.jump, Some(Jump::Switching { .. })));
        app.on_channels(vec![channel("c-ops")]);
        assert!(app.jump.is_none() && app.current.as_deref() == Some("c-ops"));
    }

    #[test]
    fn with_collapsed_threads_a_link_to_a_reply_opens_the_thread_and_marks_the_reply() {
        let mut app = app();
        app.caps.crt = true;
        let channel = app.current.clone().unwrap();
        let reply: Post = serde_json::from_value(serde_json::json!({"id": "reply1", "user_id": "u", "channel_id": channel, "root_id": "root1", "message": "m", "create_at": 5})).unwrap();
        app.open_link(Link::Post("reply1".into()));
        app.on_resolved("reply1".into(), Ok(reply.clone()));
        assert!(app.thread.as_ref().is_some_and(|t| t.root == "root1") && app.thread_jump);
        app.jump_tick();
        assert!(matches!(app.jump, Some(Jump::InThread { .. })), "waits for the replies");
        // the newest replies of a long thread, without it: read from the start, a page at a time
        let newest = Post { id: "reply9".into(), create_at: 9, ..reply.clone() };
        let fetch = |posts: &[&Post], cut| crate::api::ThreadFetch { posts: posts.iter().map(|p| (*p).clone()).collect(), cut, newest_missing: false };
        app.on_thread_posts("root1".into(), THREAD_CAP, fetch(&[&newest], true));
        let root = Post { id: "root1".into(), root_id: String::new(), create_at: 1, ..reply.clone() };
        let middle = Post { id: "reply5".into(), create_at: 5, ..reply.clone() };
        app.on_thread_page("root1", Some(("x".into(), 1)), Ok(vec![])); // not the page asked for
        let page = |from: i64| -> Vec<Post> { (from..from + THREAD_PAGE as i64).map(|i| Post { id: format!("n{i}"), create_at: i + 10, ..reply.clone() }).collect() };
        let mut first = page(0);
        (first[0], first[1]) = (root, reply.clone());
        let at = |p: &Post| Some((p.id.clone(), p.create_at));
        app.on_thread_page("root1", None, Ok(first.clone()));
        assert!(matches!(app.jump, Some(Jump::InThread { .. })), "only when all of it is here");
        app.on_edited(Post { message: "edited".into(), edit_at: 99, ..first[5].clone() });
        app.on_thread_page("root1", at(&first[THREAD_PAGE - 1]), Ok(vec![middle, newest.clone()]));
        let th = app.thread.as_ref().unwrap();
        assert!(th.posts.len() == THREAD_PAGE + 2 && !th.cut && th.filling.is_none());
        assert_eq!(th.posts.iter().find(|p| p.id == "n5").unwrap().message, "edited");
        assert_eq!(app.jump.as_ref().and_then(|j| j.thread_scroll(app.now)), Some("reply1"));
        assert_eq!(app.jump.as_ref().and_then(|j| j.mark(app.now)), Some(("reply1", "root1")));
        // a reconnect reads it all again, page by page, and keeps what is shown until then
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        app.on_resync();
        let asked: Vec<Cmd> = sent.try_iter().filter(|c| matches!(c, Cmd::Thread(..) | Cmd::ThreadPage { .. })).collect();
        assert!(matches!(&asked[..], [Cmd::ThreadPage { from: None, .. }]));
        app.on_thread_posts("root1".into(), THREAD_CAP, fetch(&[&newest], true)); // a late answer for the newest replies only
        assert_eq!(app.thread.as_ref().unwrap().posts.len(), THREAD_PAGE + 2);
        // a message deleted meanwhile, the one the next page was asked after: read from the start again
        app.on_thread_page("root1", None, Ok(first.clone()));
        app.drop_post(first[THREAD_PAGE - 1].id.clone(), String::new());
        assert!(matches!(sent.try_iter().last(), Some(Cmd::ThreadPage { from: None, .. })));
        app.on_thread_page("root1", None, Ok(first.clone()));
        app.on_thread_page("root1", at(&first[THREAD_PAGE - 1]), Ok(vec![newest.clone()]));
        assert_eq!(app.thread.as_ref().unwrap().posts.len(), THREAD_PAGE, "with what was deleted meanwhile gone");
        assert!(app.status.is_empty(), "{}", app.status);

        app.open_link(Link::Post("gone".into()));
        app.on_resolved("gone".into(), Ok(Post { id: "gone".into(), ..reply.clone() }));
        app.on_thread_page("root1", None, Ok(vec![reply.clone(), newest.clone()]));
        assert!(app.jump.is_none() && app.status.contains("not in its thread"), "{}", app.status);
    }

    #[test]
    fn a_link_to_a_notice_that_is_not_listed_says_why() {
        let mut app = app();
        let channel = app.current.clone().unwrap();
        let notice = |id: &str, kind: &str, message: &str, root: &str| Post { kind: kind.into(), message: message.into(), root_id: root.into(), channel_id: channel.clone(), ..post(id, 1) };
        app.posts = vec![notice("join", "system_join_channel", "ann joined", ""), notice("blank", "system_generic", " ", ""), notice("inside", "system_generic", "x", "join")];
        app.jump_to("join".into());
        assert!(matches!(app.jump, Some(Jump::Reveal { .. })) && app.status.is_empty(), "{}", app.status);
        app.jump_to("inside".into());
        assert_eq!(app.jump.as_ref().and_then(|j| j.scroll(app.now)), Some("inside"));
        app.settings.hide_join_leave = true;
        app.jump_to("join".into());
        assert!(app.jump.is_none() && app.status.contains("Show join and leave messages"), "{}", app.status);
        app.jump_to("blank".into());
        assert!(app.jump.is_none() && app.status.contains("without text"), "{}", app.status);

        app.caps.crt = true;
        let far = Post { id: "far".into(), root_id: "r".into(), ..app.posts[2].clone() };
        app.open_link(Link::Post("far".into()));
        app.on_resolved("far".into(), Ok(far));
        assert!(app.jump.is_none() && app.thread.is_some() && app.status.contains("notice in this thread"), "{}", app.status);
    }

    #[test]
    fn without_collapsed_threads_the_panel_scrolls_to_the_reply_once_it_is_loaded() {
        let mut app = app();
        let channel = app.current.clone().unwrap();
        let at = |id: &str, root: &str, at: i64| Post { root_id: root.into(), channel_id: channel.clone(), ..post(id, at) };
        app.posts = vec![at("r", "", 1), at("a", "r", 2)];
        app.jump_to("a".into());
        let j = app.jump.as_ref().unwrap();
        assert_eq!((j.scroll(app.now), j.thread_scroll(app.now)), (Some("r"), None), "the thread is on its way");
        app.on_thread_posts("r".into(), THREAD_CAP, crate::api::ThreadFetch { posts: app.posts.clone(), ..Default::default() });
        let j = app.jump.as_ref().unwrap();
        assert_eq!((j.scroll(app.now), j.thread_scroll(app.now)), (Some("r"), Some("a")));
    }

    #[test]
    fn one_link_switches_teams_once_and_a_channel_failure_says_channel() {
        let mut app = app();
        let link = Link::Post("p-far".into());
        app.find(link.clone(), "why".into(), false);
        app.on_located(link.clone(), Ok(Place { team: "t-ops".into(), ..place(&app, true) }));
        assert!(matches!(app.jump, Some(Jump::Switching { .. })));
        app.on_channels(vec![channel("c-ops")]);
        app.on_resolved("p-far".into(), Err("no".into()));
        app.on_located(link, Ok(Place { team: "t-america".into(), ..place(&app, true) }));
        assert!(app.jump.is_none() && app.team_id() == Some("t-ops") && app.status.contains("another team"), "{}", app.status);

        let link = Link::Channel { team: "ops".into(), name: "gone".into() };
        app.open_link(link.clone());
        app.open_link(Link::Channel { team: "ops".into(), name: "secret-plans".into() });
        assert!(app.jump.is_none() && app.status.is_empty(), "{}", app.status);
        app.open_link(link.clone());
        app.on_located(link, Err("404".into()));
        assert!(app.status.starts_with("Could not open the channel") && app.status.contains("Browse channels"));
    }
}
