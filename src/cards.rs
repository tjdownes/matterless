// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Bot and integration cards (`props.attachments`), with their buttons and menus (sent by `interact.rs`). Anyone who can post can send them, so every part is parsed leniently,
//! cleaned, capped and drawn as plain text; links must be safe web addresses; a picture follows the link-picture rules (`embeds`).
//! A click is handed back to the caller; nothing is sent from here.

use crate::api::Post;
use crate::commands::notice_text;
use crate::post_view::{PostView, clean_to};
use crate::settings::pal;
use crate::embeds;
use crate::forms::{OPTION_VALUE_MAX, Source, options};
use crate::forms_ui::Menu;
use crate::interact::{self, Click};
use eframe::egui::{self, Color32, RichText};
use serde_json::Value;

const MAX_CARDS: usize = 8;
const MAX_FIELDS: usize = 20;
const TEXT_MAX: usize = 4000;
const VALUE_MAX: usize = 2000;
const LINE_MAX: usize = 200;
const MAX_ACTIONS: usize = 20;
/// The server's encrypted action cookie goes back unchanged, so a longer one drops the action.
const COOKIE_MAX: usize = 64 * 1024;

/// A button (`menu` None) or a menu.
#[derive(Clone, Debug, PartialEq)]
struct Act {
    id: String,
    name: String,
    tooltip: String,
    color: Option<[u8; 3]>,
    disabled: bool,
    cookie: String,
    menu: Option<(Source, Vec<String>)>,
}

fn act(a: &Value) -> Option<Act> {
    let id = a["id"].as_str().filter(|id| interact::valid_action_id(id))?.to_string();
    let cookie = a["cookie"].as_str().unwrap_or("");
    let menu = match a["type"].as_str().unwrap_or("") {
        "" | "button" => None,
        "select" => {
            let source = match a["data_source"].as_str().unwrap_or("") {
                "" => Source::Options(options(&a["options"])),
                "users" => Source::Users,
                "channels" => Source::Channels,
                _ => return None,
            };
            let chosen = a["default_option"].as_str().filter(|d| d.len() <= OPTION_VALUE_MAX && !d.is_empty()).map(String::from).into_iter().collect();
            Some((source, chosen))
        }
        _ => return None,
    };
    let style = a["style"].as_str().unwrap_or("");
    let name = line(&a["name"]);
    (cookie.len() <= COOKIE_MAX && (menu.is_some() || !name.is_empty())).then(|| Act {
        id,
        name: clean_to(&name, 60),
        tooltip: line(&a["tooltip"]),
        color: color(if style == "success" { "good" } else { style }),
        disabled: a["disabled"].as_bool() == Some(true),
        cookie: cookie.to_string(),
        menu,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    color: Option<[u8; 3]>,
    pretext: String,
    author: String,
    author_link: Option<String>,
    title: String,
    title_link: Option<String>,
    text: String,
    fields: Vec<(String, String)>,
    image: Option<String>,
    footer: String,
    fallback: String,
    actions: Vec<Act>,
    /// It had buttons or menus of a kind that is not drawn.
    unsupported: bool,
}

fn line(v: &Value) -> String {
    let s = v.as_str().unwrap_or("");
    let flat: String = s.chars().take(LINE_MAX * 2).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    clean_to(flat.trim(), LINE_MAX)
}

fn block(v: &Value, max: usize) -> String {
    let bounded: String = v.as_str().unwrap_or("").chars().take(max).collect();
    notice_text(&bounded).unwrap_or_default()
}

fn color(s: &str) -> Option<[u8; 3]> {
    match s {
        "good" => Some([0x2e, 0xa0, 0x43]),
        "warning" => Some([0xd2, 0x99, 0x22]),
        "danger" => Some([0xd2, 0x45, 0x45]),
        _ => {
            let hex = s.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            let n = u32::from_str_radix(hex, 16).ok()?;
            Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
        }
    }
}

impl Post {
    /// The text that stands for the post in one line (lists, notifications, search): a card's words when the message is blank.
    pub fn preview_text(&self) -> &str {
        if self.message.trim().is_empty() { summary(&self.props.cards).unwrap_or(&self.message) } else { &self.message }
    }
}

/// The first words any card has to say for itself.
pub fn summary(cards: &[Card]) -> Option<&str> {
    cards.iter().flat_map(|c| [&c.fallback, &c.title, &c.text, &c.pretext]).find(|s| !s.is_empty()).map(String::as_str)
}

/// `props.attachments`; anything odd is left out, and so is a card with nothing to show.
pub fn parse(v: &Value) -> Vec<Card> {
    let web = |v: &Value| v.as_str().and_then(embeds::web);
    let Some(list) = v.as_array() else { return vec![] };
    list.iter()
        .take(MAX_CARDS * 2)
        .filter_map(|a| {
            let fields = a["fields"].as_array().map(|f| {
                f.iter()
                    .take(MAX_FIELDS)
                    .filter_map(|f| {
                        let value = match &f["value"] {
                            v @ Value::String(_) => block(v, VALUE_MAX),
                            v @ (Value::Number(_) | Value::Bool(_)) => v.to_string(),
                            _ => String::new(),
                        };
                        let title = line(&f["title"]);
                        (!title.is_empty() || !value.is_empty()).then_some((title, value))
                    })
                    .collect()
            });
            let mut c = Card {
                color: a["color"].as_str().and_then(color),
                pretext: block(&a["pretext"], TEXT_MAX),
                author: line(&a["author_name"]),
                author_link: web(&a["author_link"]),
                title: line(&a["title"]),
                title_link: web(&a["title_link"]),
                text: block(&a["text"], TEXT_MAX),
                fields: fields.unwrap_or_default(),
                image: web(&a["image_url"]).or_else(|| web(&a["thumb_url"])),
                footer: line(&a["footer"]),
                fallback: line(&a["fallback"]),
                ..Default::default()
            };
            let actions = a["actions"].as_array().map_or(&[][..], Vec::as_slice);
            c.actions = actions.iter().take(MAX_ACTIONS).filter_map(act).collect();
            c.unsupported = c.actions.len() < actions.len();
            let used = !c.actions.is_empty() || c.unsupported;
            let bare = |c: &Card| [&c.pretext, &c.author, &c.title, &c.text, &c.footer].iter().all(|s| s.is_empty()) && c.fields.is_empty() && c.image.is_none();
            if bare(&c) {
                c.text = block(&a["fallback"], TEXT_MAX);
            }
            (!bare(&c) || used).then_some(c)
        })
        .take(MAX_CARDS)
        .collect()
}

/// A rough height in points, leaning low (see `rowcache::raw`).
pub fn height_guess(cards: &[Card]) -> f32 {
    cards.iter().map(|c| 24.0 + 17.0 * (c.text.lines().count() + c.fields.len() * 2 + usize::from(!c.title.is_empty())) as f32 + if c.actions.is_empty() { 0.0 } else { 26.0 }).sum()
}

pub fn draw_post_cards(ui: &mut egui::Ui, p: &Post, v: &PostView) -> Option<Click> {
    let burn = crate::priority::is_burn(p);
    // the sender picks the address: a burn-on-read post must not tell it who opened the message, or when
    let target = (!burn && !v.lean).then_some((p.id.as_str(), p.channel_id.as_str()));
    draw_all(ui, &p.props.cards, v, !burn, target)
}

/// Cards of a note: `post` is "" until the server has said its id, and buttons need it.
pub fn draw(ui: &mut egui::Ui, cards: &[Card], v: &PostView, post: &str, channel: &str) -> Option<Click> {
    draw_all(ui, cards, v, true, (!post.is_empty()).then_some((post, channel)))
}

/// `target`: (post, channel) when the buttons may be used.
fn draw_all(ui: &mut egui::Ui, cards: &[Card], v: &PostView, pictures: bool, target: Option<(&str, &str)>) -> Option<Click> {
    let mut click = None;
    for (i, c) in cards.iter().enumerate() {
        ui.push_id(("card", i), |ui| card(ui, c, v, pictures, target, &mut click));
    }
    click
}

fn actions(ui: &mut egui::Ui, acts: &[Act], v: &PostView, target: Option<(&str, &str)>, click: &mut Option<Click>) {
    ui.horizontal_wrapped(|ui| {
        for (i, a) in acts.iter().enumerate() {
            let busy = target.is_some_and(|(p, _)| v.busy.contains(&(p.to_string(), a.id.clone())));
            let enabled = target.is_some() && !a.disabled && !busy && !v.modal_open;
            ui.add_enabled_ui(enabled, |ui| {
                let picked = match &a.menu {
                    Some((source, chosen)) => {
                        let salt = ui.make_persistent_id(("action", i));
                        let hint = if a.name.is_empty() { "Choose" } else { &a.name };
                        Menu { salt, hint, chosen, multi: false, source, known: &[] }.show(ui, (v.names, v.channels)).map(|(_, v)| Some(v))
                    }
                    None => {
                        let mut text = RichText::new(&a.name);
                        if let Some([r, g, b]) = a.color {
                            text = text.color(Color32::from_rgb(r, g, b)).strong();
                        }
                        let r = ui.button(text);
                        let r = if a.tooltip.is_empty() { r } else { r.on_hover_text(&a.tooltip) };
                        r.clicked().then_some(None)
                    }
                };
                if let (Some(selected), Some((post, channel))) = (picked, target) {
                    *click = Some(Click { post: post.into(), channel: channel.into(), team: String::new(), action: a.id.clone(), cookie: a.cookie.clone(), selected });
                }
            });
            if busy {
                ui.spinner();
            }
        }
    });
}

fn plain(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) {
    if !text.is_empty() {
        ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
    }
}

fn card(ui: &mut egui::Ui, c: &Card, v: &PostView, pictures: bool, target: Option<(&str, &str)>, click: &mut Option<Click>) {
    let width = ui.available_width().clamp(48.0, 520.0);
    plain(ui, &c.pretext, 13.5, pal().body);
    let [r, g, b] = c.color.unwrap_or([0x80, 0x80, 0x80]);
    let shown = embeds::frame().show(ui, |ui| {
        ui.set_max_width(width - 20.0);
        match &c.author_link {
            Some(u) if !c.author.is_empty() => embeds::guarded_link(ui, v, RichText::new(&c.author).size(11.5), &c.author, u),
            _ => plain(ui, &c.author, 11.5, pal().faint),
        }
        match &c.title_link {
            Some(u) if !c.title.is_empty() => embeds::guarded_link(ui, v, RichText::new(&c.title).strong(), &c.title, u),
            _ if !c.title.is_empty() => drop(ui.add(egui::Label::new(RichText::new(&c.title).strong().color(pal().body)).wrap())),
            _ => {}
        }
        plain(ui, &c.text, 13.0, pal().body);
        for (title, value) in &c.fields {
            if !title.is_empty() {
                ui.add(egui::Label::new(RichText::new(title).size(12.0).strong().color(pal().muted)).wrap());
            }
            plain(ui, value, 12.5, pal().body);
        }
        if let Some(u) = c.image.as_deref().filter(|_| pictures && !crate::settings::hide_inline_images()) {
            embeds::picture(ui, v, u, 0, 0, false); // its size is not in the card
        }
        if !c.actions.is_empty() {
            actions(ui, &c.actions, v, target, click);
        }
        plain(ui, &c.footer, 11.0, pal().faint);
        if c.unsupported {
            plain(ui, "Some buttons or menus are not available in this app.", 11.0, pal().faint);
        }
    });
    let bar = shown.response.rect;
    ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(4.0, bar.height())), 2.0, Color32::from_rgb(r, g, b));
}

/// Slack's `<address|words>` as Markdown, as the server writes it into an ephemeral post (its command answer carries the Slack form).
pub fn slack_links(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(['<', '>']) {
        // only the innermost `<` can open a link, so look no further than the next angle bracket
        let tail = &rest[i + 1..];
        let end = tail.find(['<', '>']).filter(|&e| rest.as_bytes()[i] == b'<' && tail.as_bytes()[e] == b'>');
        match end.and_then(|e| tail[..e].split_once('|').map(|l| (e, l))) {
            Some((e, (url, words))) if !url.is_empty() && !words.is_empty() && !url.contains(char::is_whitespace) => {
                out.push_str(&rest[..i]);
                out.push_str(&format!("[{words}]({url})"));
                rest = &tail[e + 1..];
            }
            _ => {
                out.push_str(&rest[..=i]);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_hostile_card_is_cleaned_capped_and_keeps_only_safe_links() {
        let long = "x".repeat(100_000);
        let fields: Vec<Value> = (0..100).map(|i| json!({"title": "n", "value": i})).collect();
        let c = parse(&json!([{"title": "a\u{202e}b\nc", "title_link": "javascript:alert(1)", "author_name": "me", "author_link": "https://u:p@x.com/", "text": long, "fields": fields, "color": "#zzzzzz", "image_url": "file:///etc/passwd", "thumb_url": "https://img.example/a.png", "actions": [{}]}]));
        let c = &c[0];
        assert_eq!((c.title.as_str(), c.title_link.as_deref(), c.author_link.as_deref(), c.color), ("ab c", None, None, None));
        assert!(c.text.chars().count() <= TEXT_MAX && c.fields.len() == MAX_FIELDS && c.actions.is_empty() && c.unsupported);
        assert_eq!(c.image.as_deref(), Some("https://img.example/a.png"));
        assert_eq!(parse(&json!((0..100).map(|_| json!({"text": "t"})).collect::<Vec<_>>())).len(), MAX_CARDS);
        for junk in [json!(null), json!("x"), json!({}), json!([1, null, "a", {}, {"fields": 5}, {"text": 7}])] {
            assert!(parse(&junk).is_empty(), "{junk}");
        }
        assert_eq!(parse(&json!([{"fallback": "f"}]))[0].text, "f");
        assert_eq!(parse(&json!([{"color": "#0A0b0C", "text": "t"}]))[0].color, Some([10, 11, 12]));
    }

    #[test]
    fn actions_keep_what_is_sent_back_whole_and_drop_what_cannot_be_sent() {
        let c = parse(&json!([{"actions": [
            {"id": "a1", "name": "Yes", "style": "success", "cookie": "ck", "integration": {"url": "x"}},
            {"id": "m1", "type": "select", "options": [{"text": "T", "value": "v"}], "default_option": "v"},
            {"id": "u1", "type": "select", "data_source": "users"},
            {"id": "../bad", "name": "n"}, {"name": "no id"}, {"id": "big", "name": "n", "cookie": "x".repeat(COOKIE_MAX + 1)}, {"id": "odd", "type": "slider"},
        ]}]));
        let c = &c[0];
        assert_eq!((c.actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), c.unsupported), (vec!["a1", "m1", "u1"], true));
        assert_eq!((c.actions[0].cookie.as_str(), c.actions[0].color.is_some(), c.actions[1].menu.as_ref().unwrap().1.len()), ("ck", true, 1));
        let many: Vec<Value> = (0..100).map(|i| json!({"id": format!("a{i}"), "name": "n"})).collect();
        assert_eq!(parse(&json!([{"actions": many}]))[0].actions.len(), MAX_ACTIONS);
    }

    #[test]
    fn a_card_only_post_has_a_preview_and_long_lines_are_not_cut_at_300() {
        let url = format!("https://a.com/{}", "q".repeat(600));
        let post = |message: &str, a: Value| -> Post { serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": message, "props": {"attachments": a}})).unwrap() };
        assert_eq!(post("", json!([{"title": "T", "fallback": "F"}])).preview_text(), "F");
        assert_eq!(post(" ", json!([{"title": "T"}])).preview_text(), "T");
        assert_eq!(post("m", json!([{"title": "T"}])).preview_text(), "m");
        assert_eq!(post("", json!([])).preview_text(), "");
        let c = parse(&json!([{"pretext": url, "text": url, "fields": [{"value": url}]}]));
        assert_eq!((&c[0].pretext, &c[0].text, &c[0].fields[0].1), (&url, &url, &url));
    }

    #[test]
    fn slack_links_become_markdown_and_nothing_else_changes() {
        assert_eq!(slack_links("see <https://a.com/x|the page>."), "see [the page](https://a.com/x).");
        for same in ["a < b > c", "<@u1> <!here>", "<a b|x>", "<<<<", "é<ü|>"] {
            assert_eq!(slack_links(same), same);
        }
        assert_eq!(slack_links("<<https://a.com|b>"), "<[b](https://a.com)");
    }
}
