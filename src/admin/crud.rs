// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the OAuth apps, Plugins, Bot Accounts, webhook and slash command pages share: a list with one open entry, one confirmed change at a
//! time, and what its answer does to the page. Also the box that shows a new secret once.
use super::actions::Secret;
use super::confirm::{Answer, Confirm};
use super::list::{Ask, Item, Paged, Pager};
use crate::settings::pal;
use eframe::egui::{self, RichText};

pub(super) const MASK: &str = "••••••••••••";
/// Changes are numbered apart from the pager's reads.
const WRITES: u64 = 1 << 62;

#[derive(Clone, Default)]
pub struct Query {
    /// Unused (the server has no search for these): the shared pager wants a term.
    pub term: String,
    pub page: u32,
}

impl Paged for Query {
    fn parts(&mut self) -> (&mut String, &mut u32) {
        (&mut self.term, &mut self.page)
    }
}

/// What a detail request answers; most pages use the list row itself.
pub(super) trait Entry<R> {
    fn row(&self) -> R;
}

impl<R: Item> Entry<R> for R {
    fn row(&self) -> R {
        self.clone()
    }
}

pub enum Req<W> {
    List(Query),
    Detail(String),
    Write(Box<W>),
}

pub enum Ans<R, D = R> {
    List { rows: Vec<R>, more: bool },
    Detail(Box<D>),
    /// A change the server accepted: what was done, the entry as it is now (none: it is gone or could not be read) and a new secret (this once).
    Wrote { done: &'static str, row: Option<Box<D>>, secret: Option<Secret> },
    /// Sent, but no usable answer: it may or may not have been done.
    Unsure(String),
}

/// A new secret, held in memory only: until "Done", or until the page is left after it was on screen. The server is not asked for it again.
#[derive(Default)]
pub struct Once {
    /// (whose, the secret)
    held: Option<(String, Secret)>,
    reveal: bool,
    /// It has been on screen, so leaving the page drops it.
    seen: bool,
}

impl Once {
    pub fn set(&mut self, whose: String, secret: Secret) {
        *self = Once { held: Some((whose, secret)), ..Default::default() };
    }

    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    /// It is on screen: leaving would lose it.
    pub fn shown(&self) -> bool {
        self.held() && self.seen
    }

    pub fn drop_seen(&mut self) {
        if self.seen {
            *self = Once::default();
        }
    }

    /// `kind`: "token", "client secret".
    pub fn show(&mut self, ui: &mut egui::Ui, kind: &str) {
        let Some((whose, secret)) = &self.held else { return };
        self.seen = true;
        let mut done = false;
        ui.add_space(6.0);
        ui.label(RichText::new(format!("New {kind} for {whose}. Copy it now: it is not shown again.")).color(pal().warn_text).strong());
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::Label::new(if self.reveal { secret.0.as_str() } else { MASK }).wrap());
            if ui.button(if self.reveal { "Hide" } else { "Show" }).clicked() {
                self.reveal = !self.reveal;
            }
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(secret.0.clone());
            }
            done = ui.button("Done").clicked();
        });
        ui.add_space(6.0);
        if done {
            *self = Once::default();
        }
    }
}

/// A change on its way (or asked about): its number, the entry it is about (empty: a new one) and that entry in words.
struct Sent {
    seq: u64,
    id: String,
    what: String,
}

/// What an answer to a change means for the page around it.
#[derive(Debug, PartialEq)]
pub struct Settled {
    /// The open form was what was sent: close it.
    pub close_form: bool,
    /// The server refused for lack of permission.
    pub refused: bool,
}

pub struct Page<R, W, D = R> {
    pub(super) pager: Pager<Query, R, D>,
    /// The open question and the change it would send.
    ask: Option<(Confirm, W, Sent)>,
    /// The change on its way: no second one until it is answered.
    sent: Option<Sent>,
    count: u64,
    notice: Option<Result<String, String>>,
    pub(super) once: Once,
}

impl<R, W, D> Default for Page<R, W, D> {
    fn default() -> Self {
        Page { pager: Pager::default(), ask: None, sent: None, count: 0, notice: None, once: Once::default() }
    }
}

impl<R: Item, W, D: Entry<R>> Page<R, W, D> {
    /// The console closed: everything is dropped but a change on its way and a secret nobody has seen yet (it cannot be fetched again).
    pub fn reset(&mut self) {
        let old = std::mem::take(self);
        (self.pager, self.sent, self.count, self.once) = (old.pager, old.sent, old.count, old.once);
        self.pager.reset();
        self.once.drop_seen();
    }

    pub fn idle(&self) -> bool {
        self.sent.is_none()
    }

    /// Something else is shown: the last outcome and an open question do not belong to it.
    pub fn quiet(&mut self) {
        (self.notice, self.ask) = (None, None);
    }

    pub fn confirm_open(&self) -> bool {
        self.ask.is_some()
    }

    /// The change the open question is about.
    pub fn asked(&self) -> Option<&W> {
        self.ask.as_ref().map(|a| &a.1)
    }

    /// Ask about change `w` to entry `id` (empty: a new one), `what` in words.
    pub fn ask(&mut self, c: Confirm, w: W, id: &str, what: String) {
        self.ask = Some((c, w, Sent { seq: 0, id: id.to_string(), what }));
    }

    /// The question, over the console. Returns the request once confirmed; `may` is asked again at the click.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: bool) -> Option<(u64, Req<W>)> {
        let (mut c, w, about) = self.ask.take()?;
        match c.show(ui) {
            Answer::Pending => self.ask = Some((c, w, about)),
            Answer::Cancelled => {}
            Answer::Confirmed if !may || !self.idle() => self.notice = Some(Err("Nothing was changed: your permissions changed, or another change is still on its way.".into())),
            Answer::Confirmed => return Some(self.send(w, about)),
        }
        None
    }

    fn send(&mut self, w: W, about: Sent) -> (u64, Req<W>) {
        self.count += 1;
        let seq = WRITES + self.count;
        (self.sent, self.notice) = (Some(Sent { seq, ..about }), None);
        (seq, Req::Write(Box::new(w)))
    }

    /// An answer from the worker; `Some` when it answered a change. `form` is the entry the open form edits (empty: a new one).
    pub fn apply(&mut self, seq: u64, r: Result<Ans<R, D>, String>, form: Option<&str>, explain: fn(&str) -> String) -> Option<Settled> {
        if let Some(sent) = self.sent.take_if(|s| s.seq == seq) {
            return Some(self.settle(sent, r, form, explain));
        }
        match r {
            Ok(Ans::List { rows, more }) => self.pager.listed(seq, rows, more, false),
            Ok(Ans::Detail(d)) => {
                self.pager.found(seq, d.row().id(), Ok(*d));
            }
            Ok(Ans::Wrote { .. } | Ans::Unsure(_)) => {}
            Err(e) => self.pager.failed(seq, explain(&e)),
        }
        None
    }

    /// The answer only touches what it belongs to: something else may be open by now.
    fn settle(&mut self, sent: Sent, r: Result<Ans<R, D>, String>, form: Option<&str>, explain: fn(&str) -> String) -> Settled {
        let what = sent.what;
        let own_form = form == Some(sent.id.as_str());
        let own_open = self.pager.open.as_ref().is_some_and(|o| o.id() == sent.id);
        self.pager.restart_list(); // after a refusal too: the entry may be gone
        match r {
            Ok(Ans::Wrote { done, row, secret }) => {
                self.notice = Some(Ok(format!("{done} ({what})")));
                if let Some(s) = secret {
                    self.once.set(what, s);
                }
                match row {
                    Some(d) if own_open || (own_form && self.pager.open.is_none()) => self.pager.show(Some((d.row(), *d))),
                    None if own_open => self.pager.show(None),
                    _ => {}
                }
            }
            Ok(Ans::Unsure(e)) => {
                self.notice = Some(Err(format!("No clear answer from the server ({e}): the change ({what}) may have been made. Check the list before trying again.")));
                if own_open {
                    self.pager.show(None);
                }
            }
            Ok(_) => {}
            Err(e) => {
                self.notice = Some(Err(format!("{what}: {}", explain(&e))));
                return Settled { close_form: false, refused: e.starts_with("403") };
            }
        }
        Settled { close_form: own_form, refused: false }
    }

    /// Above the page's content: read-only, the outcome of the last change, and "Working…".
    pub fn status(&self, ui: &mut egui::Ui, can_write: bool) {
        let muted = |ui: &mut egui::Ui, t: &str| drop(ui.label(RichText::new(t).color(pal().muted)));
        if !can_write {
            muted(ui, "Read-only: you may view this but not change it.");
        }
        match &self.notice {
            Some(Ok(m)) => drop(ui.colored_label(pal().accent, m)),
            Some(Err(m)) => drop(ui.colored_label(pal().danger, m)),
            None => {}
        }
        if !self.idle() {
            muted(ui, "Working…");
        }
    }

    /// The request a list or a clicked row is due.
    pub fn request(&mut self, (seq, ask): (u64, Ask<Query>)) -> (u64, Req<W>) {
        match ask {
            Ask::List(q) => (seq, Req::List(q)),
            Ask::Detail(id) => {
                self.quiet();
                (seq, Req::Detail(id))
            }
        }
    }

    /// Back to the list. False: it was showing.
    pub fn back(&mut self) -> bool {
        self.pager.detail = None;
        self.pager.open.take().is_some()
    }

    /// Screenshot scenes and tests: the list, its first entry open.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self, answer: impl Fn(&Req<W>) -> Result<Ans<R, D>, String>) {
        let same = |e: &str| e.to_string();
        let (seq, _) = self.pager.ask_list();
        self.apply(seq, answer(&Req::List(Query::default())), None, same);
        if let Some(r) = self.pager.rows.first().cloned() {
            let id = r.id().to_string();
            let (seq, _) = self.pager.ask_detail(r);
            self.apply(seq, answer(&Req::Detail(id)), None, same);
        }
    }

    /// Tests: `w` was confirmed.
    #[cfg(test)]
    pub fn sent(&mut self, w: W, id: &str) -> u64 {
        self.sent_as(w, id, "it")
    }

    #[cfg(test)]
    pub fn sent_as(&mut self, w: W, id: &str, what: &str) -> u64 {
        self.send(w, Sent { seq: 0, id: id.into(), what: what.into() }).0
    }

    #[cfg(test)]
    pub fn notice(&self) -> Option<&Result<String, String>> {
        self.notice.as_ref()
    }
}

/// Tests: a local server that gives these answers (status, body) in turn, and what it was asked ("GET /path body").
#[cfg(test)]
pub(super) fn serve(replies: Vec<(u16, &'static str)>) -> (crate::api::Client, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let client = crate::api::Client::from_token(&format!("http://{}", l.local_addr().unwrap()), "t").unwrap();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let log = asked.clone();
    std::thread::spawn(move || {
        for (status, body) in replies {
            let mut c = BufReader::new(l.accept().unwrap().0);
            let mut head = vec![];
            loop {
                let mut line = String::new();
                if c.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                head.push(line.trim_end().to_string());
            }
            let len = head.iter().filter_map(|h| h.split_once(": ")).find(|h| h.0.eq_ignore_ascii_case("content-length")).map_or(0, |h| h.1.parse().unwrap());
            let mut sent = vec![0; len];
            if len > 0 {
                c.read_exact(&mut sent).unwrap();
            } else if head.iter().any(|h| h.eq_ignore_ascii_case("transfer-encoding: chunked")) {
                loop {
                    let mut size = String::new();
                    c.read_line(&mut size).unwrap();
                    let n = usize::from_str_radix(size.trim(), 16).unwrap();
                    let mut chunk = vec![0; n + 2];
                    c.read_exact(&mut chunk).unwrap();
                    sent.extend_from_slice(&chunk[..n]);
                    if n == 0 {
                        break;
                    }
                }
            }
            let line = head[0].trim_end_matches(" HTTP/1.1").replace("/api/v4", "");
            let body_sent = serde_json::from_slice::<serde_json::Value>(&sent).map_or_else(|_| String::new(), |v| v.to_string());
            log.lock().unwrap().push(format!("{line} {body_sent}").trim_end().to_string());
            write!(c.get_mut(), "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (client, asked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Row(&'static str);
    impl Item for Row {
        fn id(&self) -> &str {
            self.0
        }
    }

    fn open(p: &mut Page<Row, ()>, id: &'static str) {
        (p.pager.open, p.pager.detail) = (Some(Row(id)), Some(Ok(Row(id))));
    }

    fn wrote(row: Option<&'static str>, secret: Option<&str>) -> Result<Ans<Row>, String> {
        Ok(Ans::Wrote { done: "Done.", row: row.map(|r| Box::new(Row(r))), secret: secret.map(|s| Secret(s.into())) })
    }

    fn text(e: &str) -> String {
        e.into()
    }

    #[test]
    fn an_answer_touches_only_its_own_entry_and_form() {
        let mut p = Page::<Row, ()>::default();
        // a new entry opens from its form
        let seq = p.sent((), "");
        assert_eq!(p.apply(seq, wrote(Some("a"), None), Some(""), text), Some(Settled { close_form: true, refused: false }));
        assert!(p.pager.open.as_ref().is_some_and(|o| o.0 == "a") && p.idle());
        // gone Back and opened another meanwhile: that one stays, and so does its form
        let seq = p.sent((), "a");
        open(&mut p, "b");
        assert_eq!(p.apply(seq, wrote(Some("a"), None), Some("b"), text), Some(Settled { close_form: false, refused: false }));
        assert!(p.pager.open.as_ref().is_some_and(|o| o.0 == "b"));
        // gone, or not readable: no stale entry with buttons
        let seq = p.sent((), "b");
        p.apply(seq, wrote(None, None), None, text);
        assert!(p.pager.open.is_none() && p.pager.detail.is_none());
    }

    #[test]
    fn an_older_detail_answer_does_not_undo_a_change() {
        let mut p = Page::<Row, ()>::default();
        let (read, _) = p.pager.ask_detail(Row("a"));
        let seq = p.sent((), "a");
        p.apply(seq, wrote(Some("a"), None), None, text);
        p.apply(read, Err("older".into()), None, text);
        assert!(matches!(&p.pager.detail, Some(Ok(_))), "still what the change left");
    }

    #[test]
    fn a_refused_change_reads_the_list_again() {
        let mut p = Page::<Row, ()>::default();
        p.pager.fill(vec![Row("a")]);
        let seq = p.sent((), "a");
        p.apply(seq, Err("404 Not Found: gone".into()), None, text);
        let texts = super::super::list::Texts { title: "", what: "rows", hint: "" };
        let mut due = None;
        let mut out = egui::Context::default().run_ui(egui::RawInput::default(), |ui| due = super::super::list::list(ui, &mut p.pager, &texts, |_, _| false, |_| None, |_, _| None));
        out.textures_delta.clear();
        assert!(matches!(due, Some((_, Ask::List(_)))));
    }

    #[test]
    fn a_refusal_keeps_the_form_and_a_lost_answer_does_not() {
        let mut p = Page::<Row, ()>::default();
        let seq = p.sent((), "a");
        p.reset();
        assert!(!p.idle(), "closing the console allows no second change");
        assert_eq!(p.apply(seq, Err("403 Forbidden: no".into()), Some("a"), text), Some(Settled { close_form: false, refused: true }));
        open(&mut p, "a");
        let seq = p.sent((), "a");
        assert_eq!(p.apply(seq, Ok(Ans::Unsure("timeout".into())), Some("a"), text), Some(Settled { close_form: true, refused: false }));
        assert!(p.pager.open.is_none() && matches!(&p.notice, Some(Err(m)) if m.contains("may have been made")));
        assert_eq!(p.apply(seq, wrote(None, None), None, text), None, "answered once");
    }

    #[test]
    fn a_secret_is_masked_and_kept_only_until_it_was_seen() {
        let mut p = Page::<Row, ()>::default();
        let seq = p.sent((), "a");
        p.apply(seq, wrote(None, Some("topsecret")), None, text);
        p.reset();
        assert!(p.once.held() && !p.once.shown(), "not seen yet: kept, or it would be lost");
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| p.once.show(ui, "client secret"));
        out.textures_delta.clear();
        let drawn = format!("{:?}", out.shapes);
        assert!(drawn.contains(MASK) && !drawn.contains("topsecret"));
        assert!(p.once.shown());
        p.reset();
        assert!(!p.once.held());
    }
}
