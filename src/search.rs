// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "Search messages" window (specs 015 and 047): the box with its `from:` and `in:` suggestions, the recent searches and the results.
//! What the words of a search mean is in `searchq`; the answers arrive in `drain_misc`.

use super::*;

#[derive(Default)]
pub(crate) struct PostSearch {
    /// Started by the app (Recent mentions): not added to the recent searches.
    pub(crate) quiet: bool,
    pub(crate) query: String,
    /// The team, terms and scope of the request in flight or answered: an answer for anything else is dropped.
    pub(crate) asked: (String, String, bool),
    /// The page asked last (from 0); only its answer is taken.
    pub(crate) page: u32,
    /// The last page was full, so another may exist.
    pub(crate) more: bool,
    /// Search all teams and archived channels.
    pub(crate) all: bool,
    /// A "Load more" is in flight.
    pub(crate) loading_more: bool,
    /// A failed "Load more" (the results so far stay).
    pub(crate) note: Option<String>,
    /// The highlight terms of the search that was asked.
    pub(crate) marks: Vec<(String, bool)>,
    /// What `from:`/`in:` suggestions were last asked from the server (prefix), and the people it answered.
    pub(crate) people_asked: String,
    /// A people request is in flight (at most one).
    pub(crate) people_busy: bool,
    pub(crate) people: Vec<Me>,
    /// The suggestion chosen with the arrow keys.
    pub(crate) sel: Option<usize>,
    /// The result that gets the keyboard as soon as it is drawn.
    pub(crate) want: Option<usize>,
    /// None while loading or before the first search.
    pub(crate) results: Option<Result<Vec<SearchRow>, String>>,
}

/// One result, prepared once when the answer arrives (cleaned text, channel name) so drawing it is cheap.
pub(crate) struct SearchRow {
    pub(crate) post_id: String,
    pub(crate) bot: botpost::BotProps,
    /// None: a channel that is not in my list, so one of another team or an archived one.
    pub(crate) channel: Option<String>,
    pub(crate) user_id: String,
    pub(crate) at: i64,
    pub(crate) text: String,
    /// Byte ranges of `text` that match the search (on character boundaries).
    pub(crate) marks: Vec<std::ops::Range<usize>>,
}

/// Search result text with the matching ranges (byte ranges on character boundaries, from `searchq::highlight`) drawn highlighted.
fn marked_text(text: &str, marks: &[std::ops::Range<usize>], width: f32) -> egui::text::LayoutJob {
    use egui::text::TextFormat;
    let font = egui::FontId::proportional(13.5);
    let plain = TextFormat { font_id: font.clone(), color: pal().text, ..Default::default() };
    let hit = TextFormat { font_id: font, color: pal().on_accent, background: pal().accent, ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let mut at = 0;
    for m in marks {
        // ranges are checked again so a bad one can never slice inside a character
        if m.start < at || m.end > text.len() || !text.is_char_boundary(m.start) || !text.is_char_boundary(m.end) {
            continue;
        }
        job.append(&text[at..m.start], 0.0, plain.clone());
        job.append(&text[m.clone()], 0.0, hit.clone());
        at = m.end;
    }
    job.append(&text[at..], 0.0, plain);
    job
}

/// The message search, and the last searches.
#[derive(Default)]
pub struct State {
    /// The message search window (Ctrl/Cmd+Shift+F).
    pub open: Option<PostSearch>,
    /// The last searches (bounded, see `searchq`), kept in the config file.
    pub recent: Vec<String>,
    pub owner: String,
}

impl App {
    /// Start (page 0) or continue (a later page) a search with the window's text and scope.
    pub(crate) fn run_search(&mut self, s: &mut PostSearch, page: u32) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        // a later page continues the search that produced the results, not whatever is in the box now
        let (team, terms, all) = if page > 0 {
            s.asked.clone()
        } else {
            let terms = searchq::normalize(&s.query);
            if terms.is_empty() {
                return;
            }
            (team, terms, s.all)
        };
        s.asked = (team.clone(), terms.clone(), all);
        s.page = page;
        s.note = None;
        if page == 0 {
            s.results = None;
            s.more = false;
            s.loading_more = false;
            s.want = None;
            s.marks = searchq::terms(&terms);
            if !s.quiet && searchq::push_recent(&mut self.find.recent, &terms) {
                let _ = self.config(&self.server).save(); // best effort: a recent-searches list is not worth an error
            }
        } else {
            s.loading_more = true;
        }
        self.cmd(Cmd::SearchPosts { team, terms, all, page, tz_offset: dates::now().offset().seconds() });
    }

    /// `from:` and `in:` suggestions for the word being typed: (value to insert, label). People come from the server's answer
    /// (asked in `suggest_people`), channels from the ones I am in. Values are checked so a hostile name cannot add words to the query.
    fn search_suggestions(&self, s: &PostSearch) -> Vec<(String, String)> {
        let safe = |v: &str| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        let Some((op, prefix)) = searchq::completing(&s.query) else { return Vec::new() };
        let p = prefix.to_lowercase();
        match op {
            searchq::Op::From => s.people.iter().filter(|u| safe(&u.username) && u.username.to_lowercase().starts_with(&p)).take(6).map(|u| (u.username.clone(), format!("{}  @{}", clean_name(format!("{} {}", u.first_name, u.last_name).trim()), u.username))).collect(),
            _ => self
                .channels
                .iter()
                .filter(|c| matches!(c.kind.as_str(), "O" | "P") && safe(&c.name) && (c.name.to_lowercase().starts_with(&p) || c.display_name.to_lowercase().contains(&p)))
                .take(6)
                .map(|c| (c.name.clone(), format!("{}  ~{}", clean_name(&c.display_name), c.name)))
                .collect(),
        }
    }

    /// Ctrl/Cmd+Shift+F: search messages on the server (it understands `from:`, `in:`, `on:`, `before:`, `after:`, "quotes", `-word`,
    /// `word*` and `#tag`; see `searchq` for what is read locally).
    pub(crate) fn search_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut s) = self.find.open.take() else { return };
        self.suggest_people(&mut s);
        let sugg = self.search_suggestions(&s);
        // what the suggestions were built for: picking one edits that text, not whatever was typed since
        let ctx = searchq::completing(&s.query).map(|(op, _)| (op, s.query.clone()));
        let edit_id = ui.make_persistent_id("post-search-text");
        let mut acts = Acts::default();
        if ui.memory(|m| m.focused()).is_none_or(|f| f == edit_id) {
            let enter = s.box_keys(ui, sugg.len(), &mut acts);
            // Enter searches again unless this very search is still in flight (so an error can be retried)
            let terms = searchq::normalize(&s.query);
            let busy = s.results.is_none() && self.team_id().is_some_and(|t| s.asked == (t.to_string(), terms.clone(), s.all));
            if enter && !terms.is_empty() && !busy {
                s.quiet = false; // the user's own search now: remembered like any other
                self.run_search(&mut s, 0);
            }
        }
        let resp = crate::dialog::Dialog::new("post-search", "Search messages").size(crate::dialog::Size::Large).grow(true).show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let r = crate::kit::search_field(ui, edit_id, &mut s.query, "Search messages", 512);
                crate::kit::focus_open(ui, &r, first);
                if r.changed() {
                    s.sel = None;
                }
                a11y::announce(ui, &s.spoken(&sugg));
                ui.label(crate::kit::caption("from:user  in:channel  on: before: after: (YYYY-MM-DD)  -exclude  \"phrase\"  word*  #tag"));
                if let Some(p) = searchq::problem(&s.query) {
                    crate::kit::banner(ui, crate::kit::Tone::Warn, &p);
                }
                if !sugg.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (i, (_, label)) in sugg.iter().enumerate() {
                            if ui.add(egui::Button::new(label).small().selected(s.sel == Some(i))).clicked() {
                                acts.accept = Some(i);
                            }
                        }
                        ui.label(crate::kit::caption("Up and Down choose, Tab or Enter picks"));
                    });
                }
                if crate::kit::switch_row(ui, "Include other teams and archived channels", "", &mut s.all).changed() && !s.asked.1.is_empty() {
                    acts.rerun = true;
                }
                if s.query.trim().is_empty() { self.recent_ui(ui, &mut acts) } else { self.results_ui(ui, &mut s, (edit_id, first), &mut acts) }
            });
        });
        if let Some((v, _)) = acts.accept.and_then(|i| sugg.get(i)) && let Some((op, base)) = ctx {
            s.query = searchq::apply(&base, op, v);
            s.people.clear();
            s.people_asked.clear();
            s.sel = None;
            // the cursor goes to the end of the completed text, and stays in the box although Tab was pressed
            let n = s.query.chars().count();
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(n))));
                st.store(ui.ctx(), edit_id);
            }
            ui.memory_mut(|m| {
                m.move_focus(egui::FocusDirection::None);
                m.request_focus(edit_id);
            });
        }
        if let Some(q) = acts.recent {
            s.query = q;
            self.run_search(&mut s, 0);
        } else if acts.rerun {
            self.run_search(&mut s, 0);
        } else if acts.more && !s.loading_more {
            let page = s.page + 1;
            self.run_search(&mut s, page);
        }
        if acts.clear_recent {
            self.find.recent.clear();
            let _ = self.config(&self.server).save();
        }
        match acts.open {
            Some(id) => self.jump_to(id), // the window is closed: it was taken out above
            None if !resp.close => self.find.open = Some(s),
            None => {}
        }
    }

    /// People for `from:`: the server is asked once per typed prefix.
    fn suggest_people(&mut self, s: &mut PostSearch) {
        if let Some((searchq::Op::From, prefix)) = searchq::completing(&s.query)
            && !prefix.is_empty()
            && prefix.len() <= 32
            && prefix != s.people_asked
            && !s.people_busy
        {
            s.people_asked = prefix.to_string();
            s.people_busy = true;
            self.cmd(Cmd::SuggestPeople(prefix.to_string()));
        }
    }

    fn recent_ui(&self, ui: &mut egui::Ui, acts: &mut Acts) {
        if self.find.recent.is_empty() {
            return crate::kit::empty_state(ui, icons::Icon::Search, "Type your words and press Enter");
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::kit::caption("Recent"));
            for q in &self.find.recent {
                if ui.small_button(clean_name(&searchq::chip(q))).on_hover_text(clean_name(q)).clicked() {
                    acts.recent = Some(q.clone());
                }
            }
            acts.clear_recent = ui.small_button("Clear").clicked();
        });
    }

    fn results_ui(&self, ui: &mut egui::Ui, s: &mut PostSearch, (edit, first): (egui::Id, bool), acts: &mut Acts) {
        let posts = match &s.results {
            None if s.asked.1.is_empty() => return crate::kit::empty_state(ui, icons::Icon::Search, "Press Enter to search"),
            None => return drop(ui.label(crate::kit::muted("Searching…"))),
            Some(Err(e)) => return crate::kit::banner(ui, crate::kit::Tone::Error, &format!("The search failed: {e}")),
            Some(Ok(posts)) if posts.is_empty() => return crate::kit::empty_state(ui, icons::Icon::Search, "No messages found"),
            Some(Ok(posts)) => posts,
        };
        crate::kit::scroll_top(egui::ScrollArea::vertical().max_height(ui.available_height().max(120.0)).auto_shrink([false, true]), first).show(ui, |ui| {
            for (n, p) in posts.iter().enumerate() {
                let r = self.result_row(ui, p);
                if s.want == Some(n) {
                    r.request_focus();
                    s.want = None;
                    ui.ctx().request_repaint(); // the arrow keys are the row's from the next frame on
                }
                if r.has_focus() {
                    row_keys(ui, r.id, (n, posts.len()), edit, &mut s.want);
                }
                if r.clicked() {
                    acts.open = Some(p.post_id.clone());
                }
                ui.separator();
            }
            if s.loading_more {
                ui.label(RichText::new("Loading…").color(pal().faint));
            } else if s.more && posts.len() < searchq::MAX_RESULTS {
                let b = ui.button("Load more");
                if b.clicked() {
                    acts.more = true;
                    if b.has_focus() {
                        s.want = Some(posts.len()); // the button goes away: the keyboard goes on with the first new result
                    }
                }
            } else if s.more {
                ui.label(RichText::new(format!("Showing the first {} results: narrow the search to see others.", searchq::MAX_RESULTS)).size(12.0).color(pal().faint));
            }
            if let Some(n) = &s.note {
                ui.label(RichText::new(format!("Could not load more: {n}")).size(12.0).color(pal().error_soft));
            }
            crate::a11y::reveal(ui);
        });
    }

    /// One result: a button with the whole of it as its name. One from elsewhere says so before it is opened, as that changes the team.
    fn result_row(&self, ui: &mut egui::Ui, p: &SearchRow) -> egui::Response {
        let who = p.bot.name(&self.caps).map(str::to_string).unwrap_or_else(|| self.names.get(&p.user_id).map_or_else(|| "…".to_string(), |n| clean_name(n)));
        let who = if p.bot.bot { format!("[BOT] {who}") } else { who };
        let when = when(p.at).map(|d| settings::format_date_time(&d, self.settings.is_12h(&self.lang), true)).unwrap_or_default();
        let head = format!("{}  ·  {who}  ·  {when}", p.channel.as_deref().unwrap_or(ELSEWHERE));
        let drawn = ui.scope(|ui| {
            ui.label(RichText::new(&head).size(11.5).color(pal().faint));
            ui.label(marked_text(&p.text, &p.marks, ui.available_width()));
        });
        let rect = drawn.response.rect;
        let r = ui.interact(rect, ui.make_persistent_id(("search-hit", &p.post_id)), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", clean_to(&head, 160), clean_to(&p.text, 160))));
        a11y::follow(ui, &r);
        if r.has_focus() {
            ui.painter().rect_stroke(rect.expand(2.0), 3.0, egui::Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
        }
        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
        if p.channel.is_none() { r.on_hover_text("A message in another team opens there: the app changes to that team.") } else { r }
    }
}

const ELSEWHERE: &str = "another team or archived channel";

/// What was clicked or pressed in the window.
#[derive(Default)]
struct Acts {
    accept: Option<usize>,
    recent: Option<String>,
    clear_recent: bool,
    rerun: bool,
    more: bool,
    open: Option<String>,
}

impl PostSearch {
    /// The keys of the box, with `sugg` suggestions under it. Returns true for "search".
    fn box_keys(&mut self, ui: &egui::Ui, sugg: usize, acts: &mut Acts) -> bool {
        let key = |k| ui.input_mut(|i| !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, k));
        let (down, up, enter) = (key(egui::Key::ArrowDown), key(egui::Key::ArrowUp), key(egui::Key::Enter));
        self.sel = self.sel.filter(|n| *n < sugg);
        if sugg == 0 {
            if down {
                self.want = Some(0);
            }
            return enter;
        }
        if down {
            self.sel = Some(self.sel.map_or(0, |n| (n + 1).min(sugg - 1)));
        }
        if up {
            self.sel = self.sel.and_then(|n| n.checked_sub(1));
        }
        if self.sel.is_some() && key(egui::Key::Escape) {
            self.sel = None; // the first Esc takes the choice back, the next one closes the window
        }
        if key(egui::Key::Tab) {
            acts.accept = self.sel.or(Some(0));
        } else if enter {
            acts.accept = self.sel;
        }
        enter && self.sel.is_none()
    }

    /// What a screen reader says when it changes: the suggestion chosen, or how the search went.
    fn spoken(&self, sugg: &[(String, String)]) -> String {
        match (self.sel.and_then(|i| sugg.get(i)), &self.results) {
            (Some((_, label)), _) => label.clone(),
            (_, Some(Ok(l))) if l.is_empty() => "No messages found".into(),
            (_, Some(Ok(l))) if l.len() == 1 => "1 message found".into(),
            (_, Some(Ok(l))) => format!("{} messages found", l.len()),
            _ => String::new(),
        }
    }
}

/// Up and Down (Home, End) on result `n` of `len`; Up on the first one goes back to the box.
fn row_keys(ui: &egui::Ui, id: egui::Id, (n, len): (usize, usize), edit: egui::Id, want: &mut Option<usize>) {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
    let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    if key(egui::Key::ArrowDown) {
        *want = Some((n + 1).min(len - 1));
    } else if key(egui::Key::ArrowUp) {
        match n.checked_sub(1) {
            Some(up) => *want = Some(up),
            None => ui.memory_mut(|m| m.request_focus(edit)),
        }
    } else if key(egui::Key::Home) {
        *want = Some(0);
    } else if key(egui::Key::End) {
        *want = Some(len - 1);
    }
    if want.is_some() {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Key;

    fn app() -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frames(&ctx, &mut app, vec![]);
        (ctx, app)
    }

    /// The events in one frame, then a few quiet ones; returns what a screen reader finds, the focused one marked with `*`.
    fn frames(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> Vec<String> {
        ctx.enable_accesskit();
        let mut names = vec![];
        for events in [events, vec![], vec![], vec![]] {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1280.0, 800.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            let tree = out.platform_output.accesskit_update.unwrap();
            names = tree.nodes.iter().filter_map(|(id, n)| n.label().or(n.value()).map(|l| format!("{}{l}", if *id == tree.focus { "*" } else { "" }))).collect();
        }
        names
    }

    fn key(k: Key) -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }).into()
    }

    fn row(id: &str, channel: Option<&str>) -> SearchRow {
        SearchRow { post_id: id.repeat(26), bot: Default::default(), channel: channel.map(String::from), user_id: "u".into(), at: 0, text: format!("text {id}"), marks: vec![] }
    }

    fn found(app: &mut App) {
        app.find.open = Some(PostSearch { query: "text".into(), asked: ("t".into(), "text".into(), true), all: true, results: Some(Ok(vec![row("a", Some("Design")), row("b", None), row("c", Some("Design"))])), ..Default::default() });
    }

    #[test]
    fn the_arrow_keys_walk_the_results_and_enter_opens_the_one_with_the_focus() {
        let (ctx, mut app) = app();
        found(&mut app);
        let focused = |names: &[String]| names.iter().find(|n| n.starts_with('*')).cloned().unwrap_or_default();
        assert!(focused(&frames(&ctx, &mut app, vec![])).contains("Search messages"));
        for (press, on) in [(Key::ArrowDown, "text a"), (Key::ArrowDown, "text b"), (Key::ArrowDown, "text c"), (Key::ArrowDown, "text c"), (Key::Home, "text a"), (Key::End, "text c"), (Key::ArrowUp, "text b")] {
            let names = frames(&ctx, &mut app, key(press));
            assert!(focused(&names).ends_with(on), "{press:?}: {}", focused(&names));
        }
        let names = frames(&ctx, &mut app, vec![]);
        assert!(focused(&names).contains(ELSEWHERE), "it says that the team changes: {names:?}");
        assert!(names.iter().any(|n| n == "3 messages found"));
        frames(&ctx, &mut app, key(Key::Enter));
        assert!(app.find.open.is_none() && matches!(&app.jump, Some(permalink::Jump::Resolving { post, .. }) if *post == "b".repeat(26)), "Enter opens it and does not search again");
        // back to the box
        found(&mut app);
        frames(&ctx, &mut app, vec![]);
        frames(&ctx, &mut app, key(Key::ArrowDown));
        assert!(focused(&frames(&ctx, &mut app, key(Key::ArrowUp))).contains("Search messages"));
        frames(&ctx, &mut app, key(Key::Escape));
        assert!(app.find.open.is_none());
    }

    #[test]
    fn nothing_changes_the_team_until_a_result_is_opened() {
        let (ctx, mut app) = app();
        app.teams.push(serde_json::from_value(serde_json::json!({"id": "o".repeat(26), "name": "ops", "display_name": "Operations\u{202E}"})).unwrap());
        let at = app.team;
        found(&mut app);
        (0..3).for_each(|_| drop(frames(&ctx, &mut app, key(Key::ArrowDown))));
        assert_eq!((app.team, app.jump.is_none()), (at, true));
        app.find.open = None;
        let link = permalink::Link::Post("b".repeat(26));
        app.jump = Some(permalink::Jump::Finding { link: link.clone(), why: String::new(), switched: false, from: app.current.clone(), started: app.now });
        let place = serde_json::json!({"team_id": "o".repeat(26), "channel_id": "x".repeat(26), "has_joined_team": true, "has_joined_channel": true});
        app.on_located(link, Ok(permalink::Place::from_info(&place).unwrap()));
        assert_eq!((app.team, app.status.as_str()), (app.teams.len() - 1, "Opening it in the team Operations…"));
    }

    #[test]
    fn suggestions_are_chosen_with_the_arrows_and_a_plain_enter_still_searches() {
        let (ctx, mut app) = app();
        let open = |app: &mut App| app.find.open = Some(PostSearch { query: "in:de".into(), ..Default::default() });
        let query = |app: &App| app.find.open.as_ref().map(|s| s.query.clone()).unwrap_or_default();
        open(&mut app);
        frames(&ctx, &mut app, vec![]);
        let sugg = app.search_suggestions(app.find.open.as_ref().unwrap());
        assert!(sugg.len() >= 2, "{sugg:?}");
        for (presses, takes) in [(vec![Key::Tab], 0), (vec![Key::ArrowDown, Key::Enter], 0), (vec![Key::ArrowDown, Key::ArrowDown, Key::Tab], 1), (vec![Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::Enter], 0)] {
            open(&mut app);
            frames(&ctx, &mut app, vec![]);
            presses.iter().for_each(|k| drop(frames(&ctx, &mut app, key(*k))));
            assert_eq!(query(&app).trim_end(), format!("in:{}", sugg[takes].0), "{presses:?}");
            assert!(app.find.open.as_ref().unwrap().asked.1.is_empty(), "picking is not searching");
            // typing goes on in the box
            frames(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
            assert!(query(&app).ends_with('x'), "{presses:?}: {}", query(&app));
        }
        open(&mut app);
        frames(&ctx, &mut app, vec![]);
        let names = frames(&ctx, &mut app, key(Key::ArrowDown));
        assert!(names.iter().filter(|n| **n == sugg[0].1).count() >= 2, "the choice is read out: {names:?}");
        frames(&ctx, &mut app, key(Key::Escape));
        assert!(app.find.open.as_ref().is_some_and(|s| s.sel.is_none()), "the first Esc only takes the choice back");
        frames(&ctx, &mut app, key(Key::Enter));
        assert_eq!(app.find.open.as_ref().unwrap().asked.1, "in:de");
        frames(&ctx, &mut app, key(Key::Escape));
        assert!(app.find.open.is_none());
    }
}
