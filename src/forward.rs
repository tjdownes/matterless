// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! "Forward" and "Remind me" for a message (`mtl-1xm`). The pure rules come first, with tests; the windows are an `impl App` block.
//! Forwarding posts the comment and the permalink, and the server quotes the message for those who may read it. As in the web app, only a
//! message of a public channel can go somewhere else: one from a private channel, direct or group message stays where it is.

use super::*;
use jiff::ZonedDateTime;
use jiff::civil::DateTime;

/// The server's longest post, in characters. shortcut: a server with a smaller `MaxPostSize` refuses a long comment with its own error.
pub const MAX_POST: usize = 16383;
const ROWS: usize = 8;
/// The "thread root" under which the @all confirmation holds a forward comment (no post id looks like this).
pub const MASS_ROOT: &str = "forward";
pub(crate) const REMINDER_SET: &str = "Reminder set.";

/// The line above the message box is red for errors; progress ("…") and the last confirmation (`App::notice`) are not errors.
pub fn status_color(status: &str, ok: &str) -> egui::Color32 {
    if status.ends_with('…') || status == ok { pal().muted } else { pal().error }
}

pub fn reminder_status(result: Result<(), String>) -> String {
    result.map_or_else(|e| format!("Could not set the reminder: {e}"), |()| REMINDER_SET.into())
}

/// May a message of channel `source` (of type `kind`) be forwarded to channel `dest`?
pub fn may_forward(kind: &str, source: &str, dest: &str) -> bool {
    kind == "O" || source == dest
}

/// Notices and burn-on-read messages are never forwarded.
pub fn forwardable(p: &Post) -> bool {
    !p.kind.starts_with("system_") && !priority::is_burn(p)
}

/// Comment then link, as the web app. The server quotes only the first link of a post, so a comment with a link of its own goes after ours.
fn message(comment: &str, link: &str) -> String {
    let c = comment.trim();
    if c.is_empty() {
        link.to_string()
    } else if c.contains("://") || c.contains("www.") {
        format!("{link}\n{c}")
    } else {
        format!("{c}\n{link}")
    }
}

/// A typed "YYYY-MM-DD HH:MM" (local time) as unix seconds, only if it is after `now`.
pub fn reminder_time(text: &str, now: &ZonedDateTime) -> Option<i64> {
    let t = DateTime::strptime("%Y-%m-%d %H:%M", text.trim()).ok()?;
    // a time the clock jumps over (daylight saving) means the same time an hour later
    let local = |t| crate::dates::latest(now, t);
    let at = local(t).or_else(|| local(t.checked_add(jiff::Span::new().hours(1)).ok()?))?.timestamp().as_second();
    (at > now.timestamp().as_second()).then_some(at)
}

/// Tomorrow at 9:00, as the picker's field takes it.
pub fn tomorrow_morning() -> String {
    let now = crate::dates::now();
    custom_status::DndFor::Tomorrow.end(&now).map(|t| scheduled::stamp(t * 1000, &now)).unwrap_or_default()
}

/// The date and time field of a picker; `at` is what `reminder_time` made of it. `true`: Enter was pressed on a good time.
pub fn when_field(ui: &mut egui::Ui, when: &mut String, first: bool, at: Option<i64>) -> bool {
    let caption = ui.label(kit::muted(&format!("Date and time (YYYY-MM-DD HH:MM, {})", crate::dates::whose()))).id;
    let r = kit::boxed(ui, false, |ui| ui.add(egui::TextEdit::singleline(when).char_limit(16).margin(kit::BOX_MARGIN))).labelled_by(caption);
    kit::focus_open(ui, &r, first);
    let enter = at.is_some() && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if at.is_none() {
        ui.label(kit::caption("Enter a time in the future."));
    }
    enter
}

/// A window that asks only for a date and time: `warn` stands above the field, `more` draws what is below it. Also returns whether `verb` (or Enter)
/// and Cancel were pressed.
pub fn when_dialog(ui: &egui::Ui, (id, title, verb): (&'static str, &str, &str), when: &mut String, at: Option<i64>, warn: Option<&str>, more: impl FnOnce(&mut egui::Ui)) -> (dialog::Outcome, bool, bool) {
    let (mut go, mut cancel) = (false, false);
    let out = dialog::Dialog::new(id, title).actions().show(ui, |ui, dlg| {
        let first = dlg.first_frame;
        dlg.body(ui, |ui, _| {
            if let Some(w) = warn {
                kit::banner(ui, kit::Tone::Info, w);
            }
            go = when_field(ui, when, first, at);
            more(ui);
        });
        dlg.footer(ui, |ui| {
            go |= kit::primary(ui, verb, at.is_some());
            cancel = kit::secondary(ui, "Cancel", true);
        });
    });
    (out, go, cancel)
}

/// The channels listed (id, label, glyph), for a text and the stamps of the channels and names: labelling thousands in every frame costs too much.
type Rows = (Option<(String, [u64; 2])>, Vec<(String, String, Glyph)>);

/// The forwarded message as the window shows it, with the `edit_at` it was made of: parsing a long one is too slow for every frame.
pub type Preview = Option<(i64, String)>;

pub enum PostDlg {
    /// `error`: why the last press of Forward was refused.
    Forward { post: String, source: String, query: String, dest: Option<String>, comment: String, error: Option<&'static str>, found: Rows, preview: Preview },
    Remind { post: String, when: String },
    /// The windows of scheduled messages (`scheduled.rs`).
    Scheduled(crate::scheduled::Dlg),
}

impl PostDlg {
    pub fn post(&self) -> &str {
        match self {
            PostDlg::Forward { post, .. } | PostDlg::Remind { post, .. } => post,
            PostDlg::Scheduled(d) => d.root(),
        }
    }
}

impl App {
    fn held_post(&self, id: &str) -> Option<&Post> {
        self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id)
    }

    pub(crate) fn open_forward(&mut self, id: String) {
        let Some(p) = self.held_post(&id).filter(|p| forwardable(p)) else { return };
        let Some(c) = self.channels.iter().find(|c| c.id == p.channel_id) else { return };
        let dest = (c.kind != "O").then(|| c.id.clone());
        dialog::forget_discard(&self.ctx, "forward"); // an earlier window may have been dropped while it asked
        self.post_dlg = Some(PostDlg::Forward { post: id, source: c.id.clone(), query: String::new(), dest, comment: String::new(), error: None, found: Default::default(), preview: None });
    }

    /// `at`: unix seconds; `None` asks for a date and time first.
    pub(crate) fn remind(&mut self, post: String, at: Option<i64>) {
        match at {
            Some(at) => {
                let me = self.my_id().to_string();
                self.cmd(Cmd::Remind { me, post, at });
            }
            None => self.post_dlg = Some(PostDlg::Remind { post, when: tomorrow_morning() }),
        }
    }

    /// The name and glyph of a destination, as the quick switcher shows them. A person whose name has not loaded is told apart by id.
    fn dest_row(&self, c: &Channel) -> (String, Glyph) {
        let glyph = match c.kind.as_str() {
            "P" => Glyph::Ring,
            "O" => Glyph::Hash,
            _ => Glyph::Dot,
        };
        let label = match dm_other(&c.name, self.my_id()).filter(|id| c.kind == "D" && !self.names.contains_key(*id)) {
            Some(id) => format!("Direct message (name not loaded, {})", clean_to(id, 6)),
            None => clean_to(&self.label(c), 64),
        };
        (label, glyph)
    }

    /// Send the forward, checking everything again: the channels may have changed while the window was open.
    fn forward(&mut self, post: &str, source: &str, dest: &str, comment: &str) -> Result<(), &'static str> {
        let link = permalink::parts(&self.server, self.teams.get(self.team)).and_then(|(s, t)| permalink::link(s, t, post));
        let ok = self.held_post(post).is_some_and(|p| forwardable(p) && p.channel_id == source)
            && self.channels.iter().find(|c| c.id == source).is_some_and(|c| may_forward(&c.kind, source, dest))
            && self.channels.iter().any(|c| c.id == dest && c.delete_at == 0);
        let Some(msg) = link.filter(|_| ok).map(|l| message(comment, &l)).filter(|m| m.chars().count() <= MAX_POST) else {
            return Err("This message can no longer be forwarded there.");
        };
        self.post_message(dest.to_string(), String::new(), msg, Vec::new(), Default::default());
        if source != dest {
            self.open_channel(dest.to_string());
        }
        Ok(())
    }

    pub(crate) fn show_post_dlg(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.post_dlg.take() else { return };
        if let PostDlg::Scheduled(w) = &mut d {
            if self.sched_dlg(ui, w) {
                self.post_dlg = Some(d);
            }
            return;
        }
        let (mut go, mut cancel) = (false, false);
        let out = match &mut d {
            PostDlg::Scheduled(_) => return, // drawn above
            PostDlg::Remind { when, .. } => {
                let at = reminder_time(when, &crate::dates::now());
                let out;
                (out, go, cancel) = when_dialog(ui, ("remind_at", "Set a reminder", "Set reminder"), when, at, None, |_| {});
                out
            }
            PostDlg::Forward { post, source, query, dest, comment, error, found, preview: made } => {
                let Some(from) = self.channels.iter().find(|c| c.id == *source) else { return };
                let open = from.kind == "O";
                let note = match from.kind.as_str() {
                    "O" => None,
                    "P" => Some(format!("This message is from a private channel and can only be shared in ~{}.", clean_to(&self.label(from), 64))),
                    _ => Some("This message is from a private conversation and can only be shared there.".to_string()),
                };
                let preview = self.held_post(post).map(|p| {
                    let who = self.names.get(&p.user_id).map_or_else(|| "someone".to_string(), |n| clean_to(n, 40));
                    if made.as_ref().is_none_or(|m| m.0 != p.edit_at) {
                        *made = Some((p.edit_at, notify::preview(&markdown::readable(&p.message), 160)));
                    }
                    format!("{who}: {}", made.as_ref().map_or("", |m| &m.1))
                });
                let key = (query.clone(), [self.channels.stamp(), self.names.stamp()]);
                if open && found.0.as_ref() != Some(&key) {
                    let live: Vec<&Channel> = self.channels.iter().filter(|c| c.delete_at == 0).collect();
                    let labels: Vec<String> = live.iter().map(|c| self.label(c)).collect();
                    let rows = filter(&labels, query, ROWS).into_iter().map(|i| (live[i].id.clone(), self.dest_row(live[i]))).map(|(id, (label, glyph))| (id, label, glyph)).collect();
                    *found = (Some(key), rows);
                }
                let chosen = dest.as_ref().and_then(|d| self.channels.iter().find(|c| c.id == *d)).map(|c| self.dest_row(c));
                let limit = MAX_POST.saturating_sub(self.server.len() + 100); // room for the link
                dialog::Dialog::new("forward", "Forward message").actions().dirty(!comment.trim().is_empty()).show(ui, |ui, dlg| {
                    let first = dlg.first_frame;
                    dlg.body(ui, |ui, area| {
                        egui::ScrollArea::vertical().id_salt("forward_body").max_height(area.y).show(ui, |ui| {
                            if let Some(error) = error {
                                kit::banner(ui, kit::Tone::Error, error);
                            }
                            if let Some(note) = &note {
                                kit::banner(ui, kit::Tone::Info, note);
                            } else {
                                let r = kit::search_field(ui, ui.make_persistent_id("forward-q"), query, "Find a channel or person", 512);
                                kit::focus_open(ui, &r, first);
                                for (id, label, glyph) in &found.1 {
                                    if sidebar_row(ui, label, *glyph, dest.as_ref() == Some(id), false, 0, RowFlags::default()).clicked() {
                                        *dest = Some(id.clone());
                                    }
                                }
                            }
                            if let Some((name, glyph)) = &chosen {
                                ui.horizontal(|ui| {
                                    ui.label(kit::caption("To:"));
                                    sidebar_row(ui, name, *glyph, false, false, 0, RowFlags::default());
                                });
                            }
                            let r = kit::boxed(ui, false, |ui| ui.add(egui::TextEdit::multiline(comment).hint_text("Add a comment (optional)").desired_rows(3).desired_width(f32::INFINITY).char_limit(limit).margin(kit::BOX_MARGIN)));
                            crate::a11y::name(&r, "Comment (optional)");
                            if let Some(text) = &preview {
                                ui.label(kit::muted(text));
                            }
                            crate::a11y::reveal(ui);
                        });
                    });
                    dlg.footer(ui, |ui| {
                        go = kit::primary(ui, "Forward", dest.is_some());
                        cancel = kit::secondary(ui, "Cancel", true);
                    });
                })
            }
        };
        match &mut d {
            PostDlg::Remind { post, when } if go => {
                if let Some(at) = reminder_time(when, &crate::dates::now()) {
                    self.remind(post.clone(), Some(at));
                    return;
                }
            }
            PostDlg::Forward { post, source, dest: Some(dest), comment, error, .. } => {
                // the answer of the @all question, asked on an earlier press
                let confirmed = massmention::take_confirmed(&mut self.mass.open, dest, MASS_ROOT);
                if go || confirmed.is_some() {
                    let on = self.mass_channel(dest); // never a command here, so a leading "/" is no exemption
                    if !massmention::hold(&mut self.mass.open, on, confirmed.as_deref(), dest, MASS_ROOT, comment) {
                        match self.forward(post, source, dest, comment) {
                            Ok(()) => return,
                            Err(why) => *error = Some(why),
                        }
                    }
                }
            }
            _ => {}
        }
        if !cancel && !out.close {
            self.post_dlg = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forwarded_message_is_read_once_and_again_only_when_edited() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        (app.me, *app.channels) = (Some(crate::demo::me()), crate::demo::channels());
        app.channels[0].kind = "O".into();
        let a = app.channels[0].id.clone();
        app.posts = vec![serde_json::from_value(serde_json::json!({"id": "p1", "user_id": "u", "channel_id": a, "message": "first"})).unwrap()];
        app.open_forward("p1".into());
        let ctx = app.ctx.clone();
        let made = |app: &mut App| {
            ctx.run_ui(Default::default(), |ui| app.show_post_dlg(ui)).textures_delta.clear();
            let Some(PostDlg::Forward { preview, .. }) = &app.post_dlg else { panic!() };
            preview.as_ref().unwrap().1.clone()
        };
        assert_eq!(made(&mut app), "first");
        app.posts[0].message = "second".into();
        assert_eq!(made(&mut app), "first");
        app.posts[0].edit_at = 2;
        assert_eq!(made(&mut app), "second");
    }

    #[test]
    fn only_a_public_message_leaves_its_channel() {
        assert!(may_forward("O", "a", "b"));
        for kind in ["P", "D", "G", ""] {
            assert!(may_forward(kind, "a", "a") && !may_forward(kind, "a", "b"), "{kind:?}");
        }
    }

    #[test]
    fn the_message_is_the_comment_then_the_link() {
        assert_eq!(message("  ", "L"), "L");
        assert_eq!(message(" see this \n", "L"), "see this\nL");
        assert_eq!(message("see https://x.example", "L"), "L\nsee https://x.example");
    }

    #[test]
    fn a_reminder_time_must_parse_and_be_ahead() {
        let now = "2026-12-22T10:00[UTC]".parse::<ZonedDateTime>().unwrap();
        assert_eq!(reminder_time(" 2026-12-22 10:01 ", &now), Some(now.timestamp().as_second() + 60));
        for bad in ["2026-12-22 10:00", "2026-12-21 23:00", "tomorrow", "2026-13-01 10:00", ""] {
            assert_eq!(reminder_time(bad, &now), None, "{bad:?}");
        }
    }

    #[test]
    fn a_time_the_clock_skips_is_read_an_hour_later() {
        let at = |s: &str| s.parse::<ZonedDateTime>().unwrap();
        assert_eq!(reminder_time("2027-03-14 02:30", &at("2027-03-01T00:00[America/New_York]")), Some(at("2027-03-14T03:30[America/New_York]").timestamp().as_second()));
    }

    #[test]
    fn a_reminder_that_was_set_is_not_shown_as_an_error() {
        assert_eq!(status_color(&reminder_status(Ok(())), REMINDER_SET), pal().muted);
        assert_eq!(status_color(&reminder_status(Err("500".into())), REMINDER_SET), pal().error);
        assert_eq!(status_color("Profile saved.", "Profile saved."), pal().muted);
        assert_eq!(status_color("Could not save.", "Profile saved."), pal().error);
    }

    #[test]
    fn a_channel_wide_mention_in_a_comment_asks_first() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels, app.server) = (Some(crate::demo::me()), crate::demo::channels(), "https://chat.example.com".into());
        app.teams = vec![serde_json::from_value(serde_json::json!({"id": "t", "name": "team", "display_name": "T"})).unwrap()];
        app.team = 0;
        app.caps.confirm_mentions = true;
        app.channels[0].kind = "O".into();
        let a = app.channels[0].id.clone();
        app.posts = vec![serde_json::from_value(serde_json::json!({"id": "p1", "user_id": "u", "channel_id": a, "message": "m"})).unwrap()];
        app.post_dlg = Some(PostDlg::Forward { post: "p1".into(), source: a.clone(), query: String::new(), dest: Some(a.clone()), comment: "/x @all".into(), error: None, found: Default::default(), preview: None });
        let ctx = app.ctx.clone();
        let frame = |app: &mut App, events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                app.show_post_dlg(ui);
                app.mass_ui(ui);
            })
            .textures_delta
            .clear();
        };
        // what a press of Forward does when the rule applies
        let on = app.mass_channel(&a);
        assert!(massmention::hold(&mut app.mass.open, on, None, &a, MASS_ROOT, "/x @all"));
        frame(&mut app, vec![]);
        assert!(app.mass.open.as_ref().is_some_and(massmention::Mass::open) && app.send.unsent.is_empty());
        app.mass_members(&a, 3); // a small channel needs no question: it goes on the next frame
        frame(&mut app, vec![]);
        assert!(app.post_dlg.is_none() && app.mass.open.is_none());
        assert_eq!(app.send.unsent.len(), 1);
    }

    #[test]
    fn a_private_message_is_never_posted_elsewhere() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels, app.server) = (Some(crate::demo::me()), crate::demo::channels(), "https://chat.example.com".into());
        app.teams = vec![serde_json::from_value(serde_json::json!({"id": "t", "name": "team", "display_name": "T"})).unwrap()];
        app.team = 0;
        (app.channels[0].kind, app.channels[1].kind) = ("P".into(), "O".into());
        let (a, b) = (app.channels[0].id.clone(), app.channels[1].id.clone());
        app.posts = vec![serde_json::from_value(serde_json::json!({"id": "p1", "user_id": "u", "channel_id": a, "message": "secret"})).unwrap()];
        assert!(app.forward("p1", &a, &b, "").is_err());
        assert!(app.send.unsent.is_empty());
        assert!(app.forward("p1", &a, &a, "note").is_ok());
        assert_eq!(app.send.unsent.len(), 1);
        assert_eq!((app.send.unsent[0].channel.as_str(), app.send.unsent[0].msg.as_str()), (a.as_str(), "note\nhttps://chat.example.com/team/pl/p1"));
        // both windows draw and stay open without input
        app.open_forward("p1".into());
        app.remind("p1".into(), None);
        for dlg in [app.post_dlg.take(), Some(PostDlg::Forward { post: "p1".into(), source: b.clone(), query: String::new(), dest: None, comment: String::new(), error: None, found: Default::default(), preview: None })] {
            app.post_dlg = dlg;
            let ctx = app.ctx.clone();
            ctx.run_ui(Default::default(), |ui| app.show_post_dlg(ui)).textures_delta.clear();
            assert!(app.post_dlg.is_some());
        }
        app.posts[0].kind = "burn_on_read".into();
        assert!(app.forward("p1", &a, &a, "").is_err());
    }

    #[test]
    fn the_listed_channels_follow_the_text_and_the_channels() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(crate::demo::me()), crate::demo::channels());
        app.channels[0].kind = "O".into();
        let source = app.channels[0].id.clone();
        app.post_dlg = Some(PostDlg::Forward { post: "p1".into(), source, query: String::new(), dest: None, comment: String::new(), error: None, found: Default::default(), preview: None });
        let listed = |app: &mut App, text: &str| {
            if let Some(PostDlg::Forward { query, .. }) = &mut app.post_dlg {
                *query = text.into();
            }
            let ctx = app.ctx.clone();
            ctx.run_ui(Default::default(), |ui| app.show_post_dlg(ui)).textures_delta.clear();
            let Some(PostDlg::Forward { found, .. }) = &app.post_dlg else { panic!() };
            found.1.iter().map(|r| r.1.clone()).collect::<Vec<_>>()
        };
        assert!(!listed(&mut app, "").is_empty());
        assert!(listed(&mut app, "zebra crossing").is_empty());
        app.channels[0].display_name = "Zebra crossing".into();
        assert_eq!(listed(&mut app, "zebra crossing"), ["Zebra crossing"]);
    }
}
