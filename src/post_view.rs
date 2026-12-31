// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drawing a message: the `PostView` the list and the thread panel build, `draw_post` with its reaction chips, attachments and quick bar,
//! and the helpers that clean text from other people for display.

use crate::icons::Icon;
use crate::api::*;
use crate::botpost;
use crate::cards;
use crate::priority;
use crate::posts::{group_reactions, reply_chip, thread_root};
use crate::settings::pal;
use crate::{PicState, Want, avatar_at, avatar_texture, custom_emoji, embeds, emoji, files, jumbo, latex, markdown, media, permalink, settings, text, video, when, youtube};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Stroke, StrokeKind, vec2};
use std::collections::{HashMap, HashSet};

/// The hover text of a reaction chip: `:name:  count`, the first `REACTORS_SHOWN` people (me as "You"; names are cleaned, as they come from
/// the server) and "and N more"; also the ids of people whose names are not known yet (shown as "...").
pub(crate) const REACTORS_SHOWN: usize = 10;

pub(crate) fn reactors_text(name: &str, users: &[&str], me: &str, names: &HashMap<String, String>) -> (String, Vec<String>) {
    let mut missing = vec![];
    // I come first, so "You" is listed even when many others reacted before me
    let ordered: Vec<&str> = users.iter().copied().filter(|u| *u == me).chain(users.iter().copied().filter(|u| *u != me)).collect();
    let who: Vec<String> = ordered
        .iter()
        .take(REACTORS_SHOWN)
        .map(|u| match names.get(*u) {
            _ if *u == me => "You".to_string(),
            Some(n) => clean_name(n),
            None => {
                missing.push(u.to_string());
                "…".to_string()
            }
        })
        .collect();
    let mut text = format!(":{name}:  {}\n{}", users.len(), who.join(", "));
    if users.len() > REACTORS_SHOWN {
        text.push_str(&format!("\nand {} more", users.len() - REACTORS_SHOWN));
    }
    (text, missing)
}

pub(crate) struct PostView<'a> {
    pub(crate) twelve: bool,
    pub(crate) always_time: bool,
    pub(crate) names: &'a HashMap<String, String>,
    pub(crate) me: &'a str,
    pub(crate) md: &'a std::cell::RefCell<egui_commonmark::CommonMarkCache>,
    /// `markdown::prepare` output per post, so a message is parsed and rewritten once, not every frame.
    pub(crate) prepared: &'a std::cell::RefCell<HashMap<String, Prepared>>,
    /// Names that `prepared` may rewrite as mentions and channel links, and a number that changes with them (a cached entry from an older one is redone).
    pub(crate) known: &'a markdown::Known,
    pub(crate) known_gen: u64,
    /// Links whose text shows another address than where they go: destination -> the text. Filled when a message is prepared (spec 049).
    pub(crate) guard: &'a std::cell::RefCell<HashMap<String, String>>,
    pub(crate) avatars: &'a HashMap<String, PicState>,
    /// Users whose picture is not known yet; the app asks for them once per frame.
    pub(crate) want_avatars: &'a std::cell::RefCell<Vec<String>>,
    /// Attached pictures by file id: what is loaded, which are wanted, and which were drawn this frame (so they are not evicted).
    pub(crate) files: &'a HashMap<String, PicState>,
    pub(crate) want_files: &'a std::cell::RefCell<Vec<(String, Want)>>,
    /// The time now (egui seconds), for animated pictures.
    pub(crate) now: f64,
    /// Length of each video whose poster is known (milliseconds), and whether video previews work at all.
    pub(crate) video_len: &'a HashMap<String, i64>,
    pub(crate) video_ok: bool,
    pub(crate) seen_files: &'a std::cell::RefCell<Vec<String>>,
    /// Link preview pictures the user clicked to load this session.
    pub(crate) previews: &'a std::cell::RefCell<HashSet<String>>,
    /// The message being edited: (post id, text so far, still needs keyboard focus).
    pub(crate) editing: &'a std::cell::RefCell<Option<(String, String, bool)>>,
    /// Ids of the messages I saved.
    pub(crate) flags: &'a HashSet<String>,
    /// The three emoji the quick bar offers.
    pub(crate) recent: &'a [String],
    /// A modal window (switcher, picture viewer, delete confirmation) is open: keys belong to it.
    pub(crate) modal_open: bool,
    /// My rights over other people's messages, by channel id (see `history`).
    pub(crate) rights: &'a std::collections::HashMap<String, (f64, crate::history::Rights)>,
    /// Server address and team URL name, when a link to a message can be copied.
    pub(crate) permalink: Option<(&'a str, &'a str)>,
    /// The messages a jump has just arrived at (marked for a moment).
    pub(crate) reveal: Option<(&'a str, &'a str)>,
    /// The server's custom emoji (reaction chips).
    pub(crate) custom: &'a custom_emoji::State,
    /// Other people's custom statuses, and mine: an emoji beside the name in message headers.
    pub(crate) status: &'a crate::custom_status::State,
    pub(crate) my_status: Option<&'a crate::custom_status::CustomStatus>,
    /// YouTube cards may play in place (the main list only), and the card that does, if any (spec 042).
    pub(crate) inline_ok: bool,
    pub(crate) inline: Option<&'a youtube::Slot>,
    /// The Saved and Pinned windows: no reactions, editing, pinning or deleting, only Save, Reply (open the thread), Copy text and Copy link.
    pub(crate) lean: bool,
    /// Local deadlines of the burn-on-read messages I opened here (see `priority::burn_state`).
    pub(crate) burn: &'a priority::BurnState,
    /// Whether webhooks may replace their posts' name and picture.
    pub(crate) caps: &'a priority::Caps,
    /// Card buttons on their way, and my channels (for channel menus on cards).
    pub(crate) busy: &'a HashSet<(String, String)>,
    pub(crate) channels: &'a [crate::api::Channel],
    /// Unsent replies by root id, except the one in the open thread's box.
    pub(crate) reply_drafts: &'a HashMap<String, String>,
}

impl PostView<'_> {
    /// Does an unsent reply wait in this thread (while the thread is closed)?
    fn has_reply_draft(&self, root: &str) -> bool {
        self.reply_drafts.get(root).is_some_and(|t| !t.trim().is_empty())
    }
}

/// A message as `markdown::prepare` left it, and what it was made from: valid while the text and the known names are unchanged.
pub(crate) struct Prepared {
    pub(crate) text: String,
    pub(crate) known_gen: u64,
    pub(crate) out: String,
    /// Where the server's own emoji (`markdown::emoji_spots`) and the formulas (`latex::prepare`) go.
    pub(crate) spots: Vec<(std::ops::Range<usize>, String)>,
    /// Images written in the message, offered as click-to-load pictures under it (`markdown::image_urls`).
    pub(crate) images: Vec<String>,
    /// `youtube::in_text`
    pub(crate) videos: Vec<youtube::Video>,
}

/// Draw a message body, folded behind "Show more" when it is long (see `markdown::should_fold`). Whether a post is expanded is kept
/// in egui's memory for this session only. The button appears only if something is actually hidden.
fn folded(ui: &mut egui::Ui, post_id: &str, text: &str, body: impl FnOnce(&mut egui::Ui)) {
    const FOLDED_HEIGHT: f32 = 260.0;
    if !markdown::should_fold(text) {
        return body(ui);
    }
    let key = egui::Id::NULL.with(("fold-open", post_id));
    let open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let overflow = if open {
        let top = ui.cursor().top();
        body(ui);
        ui.min_rect().bottom() - top > FOLDED_HEIGHT
    } else {
        let out = egui::ScrollArea::vertical().id_salt(("fold", post_id)).max_height(FOLDED_HEIGHT).auto_shrink([false, true]).scroll_source(egui::scroll_area::ScrollSource::NONE).show(ui, body);
        out.content_size.y > out.inner_rect.height() + 1.0
    };
    if overflow && ui.add(egui::Button::new(RichText::new(if open { "Show less" } else { "Show more…" }).size(12.0).color(pal().accent)).frame(false)).clicked() {
        ui.data_mut(|d| if open { d.remove::<bool>(key); } else { d.insert_temp(key, true); });
    }
}

/// A message's text as Markdown (also the channel header and purpose): hostile characters and images removed, links that show another
/// address than they go to watched. `key` names the cached result of `markdown::prepare`; `named` is `PostProps::channels` of a message.
pub(crate) fn markdown_body(ui: &mut egui::Ui, key: &str, text: &str, named: &[(String, String)], v: &PostView) {
    let plain = latex::is_plain(ui.ctx(), text);
    if plain && !text::dirty(text) {
        ui.add(egui::Label::new(RichText::new(text).color(pal().body)).wrap());
        return;
    }
    let cache = prepared(ui, key, text, named, plain, v);
    let p = &cache[key];
    if plain {
        ui.add(egui::Label::new(RichText::new(&p.out).color(pal().body)).wrap());
    } else if p.spots.is_empty() {
        egui_commonmark::CommonMarkViewer::new().show(ui, &mut v.md.borrow_mut(), &p.out);
    } else {
        // a server emoji is its picture once loaded (asked for here), until then `:name:`; a formula likewise, until then its source
        let (top, width) = (ui.cursor().min, ui.available_width());
        let shown = markdown::pictured(&p.out, &p.spots, |n| latex::uri(ui, n).or_else(|| v.custom.texture_at(n, v.now, false).map(custom_emoji::uri)));
        egui_commonmark::CommonMarkViewer::new().show(ui, &mut v.md.borrow_mut(), &shown);
        // only now is the height known: a message with any part in view animates
        if ui.is_rect_visible(egui::Rect::from_min_max(top, egui::pos2(top.x + width, ui.min_rect().bottom()))) {
            for (_, n) in &p.spots {
                v.custom.texture_at(n, v.now, true);
            }
        }
    }
}

/// The cached `markdown::prepare` of a text under `key` (always there), made anew when it is out of date; its disguised links are watched.
fn prepared<'a>(ui: &egui::Ui, key: &str, text: &str, named: &[(String, String)], plain: bool, v: &PostView<'a>) -> std::cell::RefMut<'a, HashMap<String, Prepared>> {
    let mut cache = v.prepared.borrow_mut();
    let mut guard = v.guard.borrow_mut();
    if guard.len() > 4000 {
        // bounded: both are redone together, so no prepared message can be left without its links being watched
        guard.clear();
        cache.clear();
    }
    // valid while the text and the known names are unchanged (an edit with the same length must still re-render)
    if cache.get(key).is_none_or(|p| p.text != text || p.known_gen != v.known_gen) {
        // a plain text that holds hostile characters is cleaned once here (and drawn as plain text below), not every frame
        let known = named.iter().any(|(n, _)| !v.known.channels.contains(n)).then(|| markdown::Known { named: named.to_vec(), ..v.known.clone() });
        let (prepared, formulas) = if plain { (text::clean(text).into_owned(), Vec::new()) } else { latex::prepare(ui.ctx(), text, known.as_ref().unwrap_or(v.known)) };
        guard.extend(markdown::disguised_links(&prepared));
        let mut spots = if plain { Vec::new() } else { markdown::emoji_spots(&prepared, |n| v.custom.id(n).is_some()) };
        spots.extend(formulas);
        spots.sort_by_key(|(r, _)| r.start);
        let images = if plain { Vec::new() } else { markdown::image_urls(text, &v.known.server) };
        cache.insert(key.to_string(), Prepared { text: text.to_string(), known_gen: v.known_gen, out: prepared, spots, images, videos: youtube::in_text(text) });
    }
    cache
}

/// Markdown on one line, cut to the room there is (the channel header in the top bar): only its text, with links that work and are watched
/// as in a message.
pub(crate) fn markdown_line(ui: &mut egui::Ui, key: &str, text: &str, v: &PostView) {
    let cache = prepared(ui, key, text, &[], latex::is_plain(ui.ctx(), text), v);
    ui.spacing_mut().item_spacing.x = 0.0;
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    for (text, dest) in markdown::pieces(&cache[key].out) {
        if ui.available_width() < 16.0 {
            break; // no room for more than the "…" that is there already
        }
        let shown = RichText::new(text::flat(&text, 300)).size(13.0);
        if dest.is_empty() {
            ui.add(egui::Label::new(shown.color(pal().faint)).selectable(false));
        } else {
            ui.hyperlink_to(markdown::mention_style(&dest, &text, shown), dest);
        }
    }
}

/// The reaction chips under a message: emoji and count, highlighted when I reacted; a click toggles mine.
fn draw_reactions(ui: &mut egui::Ui, p: &Post, v: &PostView, ask: &mut Vec<String>, action: &mut PostAction) {
    if v.lean {
        return;
    }
    let me = v.me;
    let groups = group_reactions(&p.metadata.reactions, me);
    if groups.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (name, count, mine) in groups {
            // a custom emoji of the server is its picture once loaded; until then (and when it cannot be shown) it is shown by name
            let std = emoji::lookup(&name);
            let glyph = std.map_or_else(|| format!(":{name}:"), |e| e.glyph.clone());
            let (fill, edge) = if mine { (pal().accent.gamma_multiply(0.22), pal().accent) } else { (pal().panel, pal().border) };
            let picture = std.is_none().then(|| v.custom.texture_at(&name, v.now, ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, vec2(40.0, 26.0))))).flatten();
            let text = if picture.is_some() { count.to_string() } else { format!("{glyph} {count}") };
            let said = format!("{} {count}", if std.is_some() { &glyph } else { &name }); // (a picture says nothing)
            let resp = chip(ui, &text, &said, mine, picture, fill, edge).on_hover_ui(|ui| {
                let users: Vec<&str> = p.metadata.reactions.iter().filter(|r| r.emoji_name == name).map(|r| r.user_id.as_str()).collect();
                let (text, missing) = reactors_text(&name, &users, me, v.names);
                ask.extend(missing); // unknown names are looked up (once) when someone hovers
                ui.label(text);
            });
            if resp.clicked() {
                action.react = Some((p.id.clone(), name));
            }
        }
    });
}

/// A message that asks for acknowledgement: a button for the readers (it toggles mine), and who acknowledged so far.
fn draw_acks(ui: &mut egui::Ui, p: &Post, v: &PostView, ask: &mut Vec<String>, action: &mut PostAction) {
    if v.lean || !p.metadata.priority.is_some_and(|x| x.ack) {
        return;
    }
    let mine = p.metadata.acks.iter().any(|a| a.user_id == v.me);
    ui.horizontal(|ui| {
        if p.user_id != v.me {
            let text = if mine { "Acknowledged" } else { "Acknowledge" };
            let b = egui::Button::new(RichText::new(text).size(12.5).color(if mine { pal().accent } else { pal().on_accent })).fill(if mine { pal().accent.gamma_multiply(0.12) } else { pal().accent });
            if ui.add_enabled(!v.modal_open, b).on_hover_text(if mine { "Take back my acknowledgement" } else { "Let the sender know you saw this" }).clicked() {
                action.ack = Some((p.id.clone(), !mine));
            }
        }
        let n = p.metadata.acks.len();
        if n > 0 {
            ui.label(RichText::new(format!("{n} acknowledged")).size(12.0).color(pal().muted)).on_hover_ui(|ui| {
                let who: Vec<String> = p.metadata.acks.iter().take(REACTORS_SHOWN).map(|a| match v.names.get(&a.user_id) {
                    _ if a.user_id == v.me => "You".to_string(),
                    Some(n) => clean_name(n),
                    None => {
                        ask.push(a.user_id.clone());
                        "…".to_string()
                    }
                }).collect();
                ui.label(if n > REACTORS_SHOWN { format!("{}\nand {} more", who.join(", "), n - REACTORS_SHOWN) } else { who.join(", ") });
            });
        }
    });
}

/// A reaction chip drawn by hand at a size that depends only on what is in it, never on the pointer: egui's own buttons change their
/// stroke and padding a little when hovered, which made the text creep by a pixel.
fn chip(ui: &mut egui::Ui, text: &str, name: &str, mine: bool, picture: Option<&egui::TextureHandle>, fill: Color32, edge: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.0), pal().text);
    let image = picture.map(|t| media::fit_size(t.resolution()[0] as i64, t.resolution()[1] as i64, 18.0, 18.0));
    let inner_w = galley.size().x + image.map_or(0.0, |(w, _)| w + 4.0);
    let size = vec2(inner_w + 14.0, galley.size().y.max(image.map_or(0.0, |(_, h)| h)) + 8.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if r.hovered() { fill.lerp_to_gamma(pal().strong, 0.08) } else { fill };
        ui.painter().rect(rect, CornerRadius::same(10), fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        let mut x = rect.left() + 7.0;
        if let (Some(t), Some((w, h))) = (picture, image) {
            ui.painter().image(t.id(), egui::Rect::from_min_size(egui::pos2(x, rect.center().y - h / 2.0), vec2(w, h)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            x += w + 4.0;
        }
        ui.painter().galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, pal().text);
    }
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    crate::kit::focus_ring(ui, &r);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, mine, name));
    r
}

/// What a click on a message asked for.
#[derive(Default)]
pub(crate) struct PostAction {
    /// Open this thread.
    pub(crate) thread: Option<String>,
    /// Show this attached picture larger.
    pub(crate) image: Option<FileInfo>,
    /// Play this attached video in the player.
    pub(crate) video: Option<FileInfo>,
    /// Save (false) or open (true) this attachment: (id, name, open).
    pub(crate) file: Option<(String, String, bool)>,
    /// Save this attachment where the user says: (id, name).
    pub(crate) save_as: Option<(String, String)>,
    /// Copy the public link of this file (id).
    pub(crate) link: Option<String>,
    /// Start editing this message: (id, text).
    pub(crate) edit_start: Option<(String, String)>,
    /// Send this edit: (id, new text).
    pub(crate) edit_save: Option<(String, String)>,
    pub(crate) edit_cancel: bool,
    /// Show the earlier versions of this post.
    pub(crate) history: Option<String>,
    /// Ask before deleting this message.
    pub(crate) delete: Option<String>,
    /// The row is in the thread panel (the channel list may show the same message).
    pub(crate) in_thread: bool,
    /// Toggle my reaction: (post id, emoji name).
    pub(crate) react: Option<(String, String)>,
    /// Open the emoji picker for this post.
    pub(crate) pick_reaction: Option<String>,
    /// Pin or unpin (toggle) / save or unsave (toggle) this message.
    pub(crate) pin: Option<String>,
    pub(crate) save: Option<String>,
    /// Make this message and the newer ones unread.
    pub(crate) unread: Option<String>,
    /// Forward this message.
    pub(crate) forward: Option<String>,
    /// Remind me of this message at this time (unix seconds); `None` asks for one.
    pub(crate) remind: Option<(String, Option<i64>)>,
    /// Open this person's profile card.
    pub(crate) profile: Option<String>,
    /// Acknowledge (true) or take back my acknowledgement of (false) this message.
    pub(crate) ack: Option<(String, bool)>,
    /// Open / burn now (asks first) this burn-on-read message.
    pub(crate) reveal: Option<String>,
    pub(crate) burn: Option<String>,
    /// A button or menu choice on a card.
    pub(crate) card: Option<crate::interact::Click>,
}

/// File names come from other people: show them as plain text without control characters.
pub(crate) fn clean_name(name: &str) -> String {
    clean_to(name, 120)
}

pub(crate) use text::flat as clean_to;

/// Attachments under a message: pictures the server made a preview for are drawn (and open larger when clicked); everything else is a
/// plain "name (size)" line, never a link.
fn draw_files(ui: &mut egui::Ui, p: &Post, v: &PostView, action: &mut PostAction) {
    let burn = priority::is_burn(p); // view only: a burn-on-read file is never saved or opened outside the app
    for f in &p.metadata.files {
        let name = clean_name(&f.name);
        // a GIF is recognised by its type or its name (servers differ), and needs no server preview: we fetch the original
        let gif = crate::preview::is_gif(f);
        if crate::preview::is_picture(f) {
            // At most the width that is really available (a thread panel is narrower than the channel).
            let (w, h) = media::fit_size(f.width, f.height, ui.available_width().clamp(48.0, 360.0), 280.0);
            let slot = egui::Rect::from_min_size(ui.cursor().min, vec2(w, h));
            if !ui.is_rect_visible(slot) {
                ui.allocate_space(vec2(w, h)); // off screen: keep the layout, request and draw nothing
                continue;
            }
            // Everything drawn is marked as seen, whatever its state, so it is never evicted and refetched while it is on screen.
            v.seen_files.borrow_mut().push(f.id.clone());
            let animated = gif && f.size <= media::GIF_MAX_BYTES as i64; // (an unknown size is fine: the download itself is capped)
            match v.files.get(&f.id) {
                Some(PicState::Ready(_) | PicState::Animated(_)) => {
                    let t = match v.files.get(&f.id) {
                        Some(PicState::Animated(a)) => {
                            let (t, wait) = a.at(v.now);
                            if let Some(wait) = wait {
                                ui.ctx().request_repaint_after(wait); // the next frame
                            }
                            t
                        }
                        Some(PicState::Ready(t)) => t,
                        _ => continue,
                    };
                    let natural = t.resolution_vec2();
                    // the server's size is missing for a file without a preview (an animated GIF): use the picture's own shape then
                    let (w, h) = if f.width > 0 && f.height > 0 { (w, h) } else { media::fit_size(natural.x as i64, natural.y as i64, ui.available_width().clamp(48.0, 360.0), 280.0) };
                    let r = ui.add(egui::Image::new((t.id(), natural)).fit_to_exact_size(vec2(w, h)).corner_radius(8).sense(Sense::click()));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Open image {name}")));
                    crate::kit::focus_ring(ui, &r);
                    let r = r.on_hover_text(format!("{name} ({})", media::human_size(f.size))).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        action.image = Some(f.clone());
                    }
                    if !burn {
                        r.context_menu(|ui| file_menu(ui, f, action));
                    }
                    continue;
                }
                Some(PicState::Missing) => {} // fall through to the file line
                _ => {
                    if !v.files.contains_key(&f.id) {
                        v.want_files.borrow_mut().push((f.id.clone(), if animated { Want::Gif } else { Want::Picture }));
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), pal().panel);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Loading picture…", FontId::proportional(12.0), pal().faint);
                    continue;
                }
            }
        }
        if f.mime_type.starts_with("video/") && v.video_ok && (1..=video::MAX_PREVIEW_BYTES as i64).contains(&f.size) {
            let (w, h) = (ui.available_width().clamp(48.0, 360.0), 200.0);
            let slot = egui::Rect::from_min_size(ui.cursor().min, vec2(w, h));
            if !ui.is_rect_visible(slot) {
                ui.allocate_space(vec2(w, h));
                continue;
            }
            v.seen_files.borrow_mut().push(f.id.clone());
            match v.files.get(&f.id) {
                Some(PicState::Ready(t)) => {
                    // the box keeps its size whatever the poster's shape, so nothing jumps when it arrives
                    let (rect, r) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::BLACK);
                    let nat = t.resolution_vec2();
                    let k = (w / nat.x.max(1.0)).min(h / nat.y.max(1.0));
                    let shown = egui::Rect::from_center_size(rect.center(), nat * k);
                    crate::widgets::put_at(ui, shown, egui::Image::new((t.id(), nat)).fit_to_exact_size(shown.size()).corner_radius(8));
                    let c = rect.center();
                    ui.painter().circle_filled(c, 22.0, Color32::from_black_alpha(150));
                    ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-7.0, -12.0), c + vec2(-7.0, 12.0), c + vec2(13.0, 0.0)], Color32::WHITE, Stroke::NONE));
                    let secs = v.video_len.get(&f.id).copied().unwrap_or(0) / 1000;
                    if secs > 0 {
                        let g = ui.painter().layout_no_wrap(format!("{}:{:02}", secs / 60, secs % 60), FontId::proportional(11.5), Color32::WHITE);
                        let pos = rect.right_bottom() - g.size() - vec2(8.0, 6.0);
                        ui.painter().rect_filled(egui::Rect::from_min_size(pos, g.size()).expand2(vec2(4.0, 2.0)), CornerRadius::same(4), Color32::from_black_alpha(170));
                        ui.painter().galley(pos, g, Color32::WHITE);
                    }
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Play video {name}")));
                    crate::kit::focus_ring(ui, &r);
                    let r = r.on_hover_text(format!("{name} ({}). Click to play.", media::human_size(f.size))).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        action.video = Some(f.clone());
                    }
                    if !burn {
                        r.context_menu(|ui| file_menu(ui, f, action));
                    }
                    continue;
                }
                Some(PicState::Missing) => {} // unreadable or unsupported: fall through to the file line
                _ => {
                    if !v.files.contains_key(&f.id) {
                        v.want_files.borrow_mut().push((f.id.clone(), Want::Video));
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), pal().panel);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Loading video…", FontId::proportional(12.0), pal().faint);
                    continue;
                }
            }
        }
        let kind = if f.mime_type.starts_with("video/") { "Video" } else { "File" };
        ui.horizontal_wrapped(|ui| {
            let text = format!("{name} ({})", media::human_size(f.size));
            mark(ui, Icon::File, pal().muted);
            let r = ui.label(RichText::new(&text).size(12.5).color(pal().muted));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{kind}: {text}")));
            // viewing is allowed for a burn-on-read file too; `image` opens the viewer, which shows text for a text file
            if crate::preview::can_view(f) && file_button(ui, "Preview", f, "Read it here") {
                action.image = Some(f.clone());
            }
            if v.video_ok && crate::preview::can_play(f, burn) && file_button(ui, "Play", f, "Play it here") {
                action.video = Some(f.clone());
            }
            if let Some(why) = embeds::why(&f.id) {
                ui.label(RichText::new(format!("No preview: {why}")).size(11.0).color(pal().away));
            }
            if burn {
                ui.label(RichText::new("view only").size(11.0).color(pal().faint));
            } else {
                if v.caps.public_link && file_button(ui, "Copy public link", f, crate::preview::LINK_HINT) {
                    action.link = Some(f.id.clone());
                }
                file_buttons(ui, f, action);
            }
        });
    }
}

/// The small icon in front of a marker or a file name; the text beside it says the same to a screen reader.
fn mark(ui: &mut egui::Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    crate::icons::paint(ui.painter(), rect, icon, color);
    ui.add_space(-4.0);
}

/// Save (and, for safe types, Open) buttons for an attachment; a program or script gets a warning and only Save.
fn file_buttons(ui: &mut egui::Ui, f: &FileInfo, action: &mut PostAction) {
    if file_button(ui, "Save", f, "Save to your Downloads folder") {
        action.file = Some((f.id.clone(), f.name.clone(), false));
    }
    if file_button(ui, "Save as…", f, "Choose where to save it") {
        action.save_as = Some((f.id.clone(), f.name.clone()));
    }
    if files::can_open(&f.name) {
        if file_button(ui, "Open", f, "Open with the program your system uses for it") {
            action.file = Some((f.id.clone(), f.name.clone(), true));
        }
    } else if files::is_risky(&f.name) {
        ui.label(RichText::new("Program or script: only Save, never open it unless you trust the sender").size(11.0).color(pal().away));
    }
}

/// One of them: its name says which file, since every file has the same buttons.
fn file_button(ui: &mut egui::Ui, label: &str, f: &FileInfo, tip: &str) -> bool {
    let r = ui.small_button(label).on_hover_text(tip);
    crate::a11y::name_with(&r, || format!("{label}, {}", clean_name(&f.name)));
    r.clicked()
}

/// The right-click menu of a picture or video.
fn file_menu(ui: &mut egui::Ui, f: &FileInfo, action: &mut PostAction) {
    crate::kit::menu(ui);
    if crate::kit::menu_item(ui, "Save") {
        action.file = Some((f.id.clone(), f.name.clone(), false));
    }
    if crate::kit::menu_item(ui, "Save as…") {
        action.save_as = Some((f.id.clone(), f.name.clone()));
    }
    if files::can_open(&f.name) && crate::kit::menu_item(ui, "Open") {
        action.file = Some((f.id.clone(), f.name.clone(), true));
    }
}

/// Longest system notice shown (characters): a header change carries the whole old and new header.
pub(crate) const NOTICE_CHARS: usize = 300;

/// A system notice as one line of plain text: the server's words are trusted no more than anyone's (cleaned, capped, no links or markdown).
/// A header or purpose change is put together from its parts, each cut on its own, so a long old value cannot push the new one out.
pub(crate) fn notice_text(p: &Post) -> String {
    use crate::text::one_line;
    let what = match p.kind.as_str() {
        "system_header_change" => "header",
        "system_purpose_change" => "purpose",
        _ => return one_line(&p.message, NOTICE_CHARS),
    };
    let (old, new) = (one_line(&p.props.old, 80), one_line(&p.props.new, 150));
    match (p.props.about.first(), old.is_empty(), new.is_empty()) {
        (Some(who), false, false) => format!("@{who} updated the channel {what} from: {old} to: {new}"),
        (Some(who), true, false) => format!("@{who} updated the channel {what} to: {new}"),
        (Some(who), false, true) => format!("@{who} removed the channel {what} (was: {old})"),
        _ => one_line(&p.message, NOTICE_CHARS),
    }
}

/// A system notice (joined, left, header changed...): a muted line with its time, no avatar, no actions.
pub(crate) fn draw_notice(ui: &mut egui::Ui, p: &Post, v: &PostView) {
    let id = row_id(ui, p);
    let row = ui.horizontal_top(|ui| {
        time_label(ui, when(p.create_at), v.twelve, 10.0, Some(48.0));
        // a label in two steps, to give its text the id of the row
        let (pos, galley, label) = egui::Label::new(RichText::new(notice_text(p)).color(pal().muted)).wrap().layout_in_ui(ui);
        let text = notice_stop(ui, id, label.rect, label.sense, p);
        egui::text_selection::LabelSelectionState::label_text_selection(ui, &text, pos, galley, pal().muted, Stroke::NONE);
    });
    if v.reveal.is_some_and(|(a, b)| p.id == a || p.id == b) {
        ui.painter().rect_filled(row.response.rect.expand2(vec2(8.0, 3.0)), CornerRadius::same(6), pal().accent.gamma_multiply(0.16));
    }
}

/// The keyboard and screen reader stop of a message (Tab reaches it): its name, and it comes into view when it gets the focus.
fn message_stop(ui: &egui::Ui, id: egui::Id, rect: egui::Rect, p: &Post, v: &PostView) -> egui::Response {
    name_stop(ui, ui.interact(rect, id, Sense::focusable_noninteractive()), p, v)
}

fn name_stop(ui: &egui::Ui, stop: egui::Response, p: &Post, v: &PostView) -> egui::Response {
    stop.widget_info(|| {
        let who = clean_to(p.props.bot.name(v.caps).unwrap_or_else(|| v.names.get(&p.user_id).map_or("?", String::as_str)), 40);
        let who = if p.props.bot.bot { format!("{who} (bot)") } else { who };
        let text: String = p.preview_text().chars().take(400).collect(); // (cut first: this runs for every row while a screen reader is on)
        egui::WidgetInfo::labeled(egui::Role::Article, true, format!("Message from {who}: {}. Tab for actions", if priority::is_burn(p) { "burn-on-read message".to_string() } else { clean_to(&text, 160) }))
    });
    crate::a11y::follow(ui, &stop);
    stop
}

/// The screen reader stop of a system notice: its text.
fn notice_stop(ui: &egui::Ui, id: egui::Id, rect: egui::Rect, sense: Sense, p: &Post) -> egui::Response {
    let stop = ui.interact(rect, id, sense);
    stop.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, notice_text(p)));
    crate::a11y::follow(ui, &stop);
    stop
}

fn stop_salt(p: &Post) -> (&'static str, &str) {
    ("msg-focus", &p.id)
}

/// The id of a row's stop, asked of the list's `Ui`; `draw_post` gets the same one inside its `push_id(&p.id)`.
pub(crate) fn row_id(ui: &egui::Ui, p: &Post) -> egui::Id {
    ui.make_persistent_id(egui::IdSalt::new(&p.id)).with(stop_salt(p))
}

/// A row out of view: a gap of height `h`. With a screen reader connected (`named`) it is still in the tree, by name only, under the id it
/// has when it is drawn, so the reader and the focus stay on it as it scrolls into view.
pub(crate) fn skip_row(ui: &mut egui::Ui, p: &Post, h: f32, named: bool, v: &PostView, ask: &mut Vec<String>) {
    let (_, gap) = ui.allocate_space(vec2(1.0, (h - ui.spacing().item_spacing.y).max(0.0))); // allocate_space adds item spacing itself
    if !named {
        return;
    }
    let rect = egui::Rect::from_min_size(gap.min, vec2(ui.available_width(), gap.height()));
    let id = row_id(ui, p);
    if p.is_system() {
        notice_stop(ui, id, rect, Sense::hover(), p);
        return;
    }
    if !v.names.contains_key(&p.user_id) {
        ask.push(p.user_id.clone());
    }
    message_stop(ui, id, rect, p, v);
}

/// A message's time; hovering it shows the full date. With `gutter`, it is centered in that width (the avatar column).
fn time_label(ui: &mut egui::Ui, t: Option<jiff::ZonedDateTime>, twelve: bool, size: f32, gutter: Option<f32>) {
    let label = egui::Label::new(RichText::new(t.as_ref().map(|d| settings::format_time(d.time(), twelve)).unwrap_or_default()).size(size).color(pal().faint));
    let r = match gutter {
        Some(w) => ui.add_sized([w, 14.0], label.truncate()),
        None => ui.add(label),
    };
    if let Some(d) = t {
        r.on_hover_ui(|ui| drop(ui.label(settings::full_date(&d, twelve))));
    }
}

/// The sender's picture beside a message (a webhook's own, if it has one).
fn sender_picture(ui: &mut egui::Ui, p: &Post, v: &PostView, account: &str) -> egui::Response {
    let (pic, pic_click) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    // no picture of the sender's choosing on a burn-on-read post
    match p.props.bot.icon(v.caps).map(|u| u.filter(|_| !priority::is_burn(p))) {
        Some(url) => {
            if !url.is_some_and(|u| embeds::icon(ui, v, u, pic)) {
                avatar_at(ui, pic, account, account, None);
            }
        }
        None => {
            if !v.avatars.contains_key(&p.user_id) {
                v.want_avatars.borrow_mut().push(p.user_id.clone());
            }
            avatar_at(ui, pic, &p.user_id, account, avatar_texture(v.avatars, &p.user_id));
        }
    }
    pic_click
}

/// The editor in place of a message's text: Enter saves, Shift+Enter is a new line, Esc cancels.
fn edit_box(ui: &mut egui::Ui, p: &Post, v: &PostView, action: &mut PostAction) {
    let mut cell = v.editing.borrow_mut();
    if let Some((_, text, needs_focus)) = cell.as_mut() {
        let eid = ui.make_persistent_id(("edit-message", &p.id));
        let focused = ui.memory(|m| m.has_focus(eid)) && !v.modal_open;
        let enter = focused && ui.input_mut(|i| settings::send_pressed(i, settings::send_mode(), text));
        // a menu over the box (spelling suggestions) closes first
        let esc = focused && !egui::Popup::is_any_open(ui.ctx()) && crate::ui_frame::esc_press(ui).is_some_and(|m| m.is_none());
        // `escape`: or egui takes the focus away on Esc before `focused` is read
        let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, tab: false };
        let out = egui::TextEdit::multiline(text).id(eid).event_filter(keys).desired_width((ui.available_width() - 8.0).max(80.0)).desired_rows(2).show(ui);
        crate::spell::mark(ui, &out, text);
        let r = out.response.response;
        crate::a11y::name(&r, "Edit message");
        if std::mem::take(needs_focus) {
            r.request_focus(); // only when the editor has just opened
        }
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() || enter {
                action.edit_save = Some((p.id.clone(), text.clone()));
            }
            if ui.button("Cancel").clicked() || esc {
                action.edit_cancel = true;
            }
            ui.label(RichText::new("Enter saves, Shift+Enter adds a line, Esc cancels (while the box is focused)").size(11.0).color(pal().faint));
        });
    }
}

/// The "N replies" chip of a message with a thread, or with a reply not sent yet. True when it was clicked.
fn thread_chip(ui: &mut egui::Ui, p: &Post, v: &PostView) -> bool {
    let chip = match reply_chip(p) {
        Some(c) if v.has_reply_draft(thread_root(p)) => Some(format!("{c}  ·  Draft")),
        None if v.has_reply_draft(&p.id) => Some("Draft reply".into()),
        c => c,
    };
    let Some(chip) = chip else { return false };
    let r = ui.add(egui::Label::new(RichText::new(&chip).size(12.0).color(pal().accent)).sense(Sense::click()));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, format!("Open the thread, {chip}")));
    if r.hovered() {
        // it is a link: hand cursor and an underline
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().hline(r.rect.x_range(), r.rect.bottom() - 1.0, Stroke::new(1.0, pal().accent));
    }
    r.on_hover_text("Open the thread").clicked()
}

/// A message below its name line: the text or its editor, files, cards, reactions, the thread chip. Returns the thread to open.
fn post_body(ui: &mut egui::Ui, p: &Post, v: &PostView, ask: &mut Vec<String>, (threads, editing_this): (bool, bool), action: &mut PostAction) -> Option<String> {
    let burn = priority::burn_state(p, v.me, priority::left_ms(&v.burn.burns, &p.id));
    // the Saved and Pinned windows never show a burn-on-read text; nor does a message I wrote once the server blanked it
    let tomb = |ui: &mut egui::Ui, text: &str| drop(ui.label(RichText::new(text).italics().color(pal().faint)));
    if v.lean && priority::is_burn(p) {
        tomb(ui, "Burn-on-read message");
        return None;
    }
    priority::post_labels(ui, p, &burn, v.me, v.burn);
    match burn {
        priority::Burn::Sealed => {
            ui.label(RichText::new(priority::sealed_text(p.props.read_ms, v.burn.secs)).color(pal().muted));
            if ui.add_enabled(!v.modal_open, egui::Button::new(RichText::new("Click to reveal").strong().color(pal().on_accent)).fill(pal().accent)).clicked() {
                action.reveal = Some(p.id.clone());
            }
            return None;
        }
        priority::Burn::Gone => {
            tomb(ui, "This message has burned.");
            return None;
        }
        priority::Burn::Mine if p.message.is_empty() && p.metadata.files.is_empty() => {
            tomb(ui, "This message has burned.");
            return None;
        }
        priority::Burn::Mine if ui.add_enabled(!v.modal_open, egui::Link::new(RichText::new("Delete for everyone").size(11.5).color(pal().accent))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() => {
            action.delete = Some(p.id.clone());
        }
        priority::Burn::Open(_) if ui.add_enabled(!v.modal_open, egui::Link::new(RichText::new("Burn now").size(11.5).color(pal().accent))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() => {
            action.burn = Some(p.id.clone());
        }
        _ => {}
    }
    if editing_this {
        edit_box(ui, p, v, action);
    } else if p.metadata.files.is_empty()
        && !p.is_system()
        && let Some(pieces) = jumbo::is_emoji_only(&p.message, |n| v.custom.id(n).is_some())
    {
        jumbo::draw(ui, &pieces, v.custom, v.now);
    } else if !p.message.is_empty() || p.props.cards.is_empty() {
        folded(ui, &p.id, &p.message, |ui| markdown_body(ui, &p.id, &p.message, &p.props.channels, v));
    }
    if p.edit_at > 0 && !editing_this {
        // the server shows the history to the author only
        let marker = RichText::new("(edited)").size(11.0).color(pal().faint);
        if v.lean || p.user_id != v.me || priority::is_burn(p) {
            ui.label(marker);
        } else {
            let r = ui.add(egui::Label::new(marker).sense(Sense::click()));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, "Edited. Show the earlier versions"));
            if r.hovered() || r.has_focus() {
                ui.painter().hline(r.rect.x_range(), r.rect.bottom() - 1.0, Stroke::new(1.0, pal().faint));
            }
            if r.on_hover_text("Show the earlier versions").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !v.modal_open {
                action.history = Some(p.id.clone());
            }
        }
    }
    if p.is_pinned || v.flags.contains(&p.id) {
        ui.horizontal(|ui| {
            if p.is_pinned {
                mark(ui, Icon::Pin, pal().accent);
                ui.label(RichText::new("Pinned").size(11.0).color(pal().accent));
            }
            if v.flags.contains(&p.id) {
                mark(ui, Icon::Bookmark, pal().away);
                ui.label(RichText::new("Saved").size(11.0).color(pal().away));
            }
        });
    }
    draw_files(ui, p, v, action);
    action.card = cards::draw_post_cards(ui, p, v);
    embeds::draw(ui, p, v, ask);
    draw_reactions(ui, p, v, ask, action);
    draw_acks(ui, p, v, ask, action);
    (threads && thread_chip(ui, p, v)).then(|| thread_root(p).to_string())
}

/// The `tether` kind of a message row: each list has its own, so the copy that was asked in is the one lit.
pub(crate) fn post_kind(in_thread: bool) -> &'static str {
    if in_thread { "thread-post" } else { "post" }
}

/// Draw one message. With `threads`, show the "N replies" chip and a Reply button on hover; returns the thread to open if one was clicked.
/// Ids whose names are unknown are pushed to `ask`.
pub(crate) fn draw_post(ui: &mut egui::Ui, p: &Post, grouped: bool, v: &PostView, ask: &mut Vec<String>, threads: bool) -> PostAction {
    let t = when(p.create_at);
    let name = if p.user_id == v.me { Some("You") } else { v.names.get(&p.user_id).map(String::as_str) };
    if name.is_none() {
        ask.push(p.user_id.clone());
    }
    // a webhook's own name and picture (also over "You": a hook I made posts with my id)
    let as_name = p.props.bot.name(v.caps);
    let name = as_name.or(name);
    let mut open = None;
    let mut action = PostAction { in_thread: !threads, ..Default::default() };
    let width = ui.available_width();
    let editing_this = !v.lean && v.editing.borrow().as_ref().is_some_and(|(id, ..)| *id == p.id);
    let mut who_clicked = None;
    let content = |ui: &mut egui::Ui| {
        let mut body = |ui: &mut egui::Ui| open = post_body(ui, p, v, ask, (threads, editing_this), &mut action);
        if grouped {
            if v.always_time {
                // the time sits in the avatar gutter, which keeps its 48 points either way
                time_label(ui, t, v.twelve, 10.0, Some(48.0));
            } else {
                ui.add_space(48.0);
            }
            ui.vertical(body);
        } else {
            let account = as_name.unwrap_or_else(|| v.names.get(&p.user_id).map_or("?", String::as_str));
            let pic_click = sender_picture(ui, p, v, account);
            // an override name is not the profile that opens, and a screen reader hears that
            let profile_label = || match as_name {
                Some(n) => format!("Bot message shown as {n}. Opens the profile of the account that posted it"),
                None => format!("Profile of {}{}", clean_to(account, 40), if p.props.bot.bot { " (bot)" } else { "" }),
            };
            pic_click.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, profile_label()));
            crate::kit::focus_ring(ui, &pic_click);
            let pic_click = pic_click.on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    // before the name, so no name can push it off a narrow panel
                    if p.props.bot.bot {
                        botpost::tag(ui);
                    }
                    let label = egui::Label::new(RichText::new(name.unwrap_or("…")).strong()).sense(Sense::click());
                    let who = if as_name.is_some() {
                        let room = (ui.available_width() - 70.0).max(40.0); // the time stays visible too
                        ui.scope(|ui| { ui.set_max_width(room); ui.add(label.truncate()) }).inner
                    } else {
                        ui.add(label)
                    };
                    let who = who.on_hover_cursor(egui::CursorIcon::PointingHand);
                    who.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, profile_label()));
                    if (who.clicked() || pic_click.clicked()) && !v.modal_open {
                        who_clicked = Some(p.user_id.clone());
                    }
                    // an override name is not that account's voice: no status beside it
                    let status = if p.user_id == v.me { v.my_status } else { v.status.of(&p.user_id) }.filter(|_| as_name.is_none());
                    if let Some(s) = status {
                        let glyph = crate::custom_status::glyph(&s.emoji);
                        let r = match crate::custom_status::picture(ui, &s.emoji, 15.0, v.custom) {
                            Some(t) => Some(ui.add(egui::Image::new(t).alt_text(&s.emoji))),
                            None => (!glyph.is_empty()).then(|| ui.label(RichText::new(glyph).size(13.0))),
                        };
                        if let Some(r) = r {
                            r.on_hover_ui(|ui| crate::custom_status::show_line(ui, &s.emoji, &s.text, 14.0, v.custom));
                        }
                    }
                    time_label(ui, t, v.twelve, 12.0, None);
                });
                body(ui);
            });
        }
    };
    // The message is a keyboard stop of its own (`name_stop`), registered before what is in it: Tab comes to the message first, then to its own
    // links and buttons, then to its bar.
    let stops = !p.is_system() && !editing_this;
    let sense = if stops { Sense::focusable_noninteractive() } else { Sense::hover() };
    let row = ui.scope_builder(egui::UiBuilder::new().scope_id(ui.make_persistent_id(stop_salt(p))).sense(sense), |ui| {
        ui.set_min_width(width); // the stop is as wide as the list, whatever the text
        ui.horizontal_top(content).response.rect
    });
    action.profile = who_clicked;
    crate::tether::mark(ui, post_kind(!threads), &p.id, row.response.rect.expand2(vec2(8.0, 3.0)));
    if v.reveal.is_some_and(|(a, b)| p.id == a || p.id == b) {
        ui.painter().rect_filled(row.inner.expand2(vec2(8.0, 3.0)), CornerRadius::same(6), pal().accent.gamma_multiply(0.16));
    }
    let mine = p.user_id == v.me && !p.is_system();
    let saved = v.flags.contains(&p.id);
    if stops {
        let rect = egui::Rect::from_min_size(row.inner.left_top(), vec2(width, row.inner.height()));
        // the bar stays while its "more" menu is open, even when the pointer is over the menu
        let menu_id = ui.make_persistent_id(("more-menu", &p.id));
        let flagged = ui.data(|d| d.get_temp::<bool>(menu_id)).unwrap_or(false);
        let menu_open = flagged && egui::Popup::is_any_open(ui.ctx());
        if flagged && !menu_open {
            ui.data_mut(|d| d.remove_temp::<bool>(menu_id)); // the menu closed
        }
        if let Some(s) = v.inline.filter(|s| s.post == p.id) {
            s.avoid(egui::Rect::from_min_size(egui::pos2(rect.right() - 240.0, rect.top()), vec2(240.0, 34.0))); // the hover bar: the web view must not hide it
        }
        // The bar shows while the keyboard is on the message, in it or on the bar, not only under the pointer. Also in the frame after: in the
        // frame of a Tab nothing has the focus until the next control is drawn, which is the bar's first button.
        let stop = name_stop(ui, row.response, p, v);
        let focus_id = ui.make_persistent_id(("bar-focus", &p.id));
        let was_in = ui.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(false);
        // (a click into a code block is not the keyboard)
        let by_key = ui.memory(|m| m.focused().filter(|_| m.focused_via().is_some_and(|via| via != egui::FocusDirection::None)));
        let within = by_key.and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == ui.layer_id() && rect.contains_rect(r.rect));
        let on = stop.has_focus() || within;
        let kbd = on || was_in;
        if stop.has_focus() {
            ui.painter().rect_stroke(rect.expand2(vec2(4.0, 1.0)), CornerRadius::same(6), Stroke::new(1.5, pal().accent), StrokeKind::Inside);
        }
        let mut inside = on;
        if ui.rect_contains_pointer(rect) || menu_open || kbd {
            inside |= quick_bar(ui, p, rect, v, QuickBar { threads, mine, saved, menu_id }, &mut action, &mut open);
        }
        if inside != was_in {
            ui.ctx().request_repaint();
            // only the post that holds the focus keeps an entry (egui never trims its memory: one per post ever drawn would pile up)
            ui.data_mut(|d| if inside { d.insert_temp(focus_id, true); } else { d.remove::<bool>(focus_id); });
        }
    }
    action.thread = open;
    action
}

/// What the quick bar needs to know about the message.
struct QuickBar {
    threads: bool,
    mine: bool,
    saved: bool,
    menu_id: egui::Id,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Recent(usize),
    Add,
    Save,
    Reply,
    More,
}

/// Which tools fit in `room` slots, in the order they are shown: the three most used emoji, add reaction, save, reply, more.
/// When space is short, the least important go first (recent emoji from the last one, then save, then reply, then add reaction).
fn bar_tools(room: usize, recent: usize, threads: bool) -> Vec<Tool> {
    let mut by_priority = vec![Tool::More, Tool::Add];
    if threads {
        by_priority.push(Tool::Reply);
    }
    by_priority.push(Tool::Save);
    by_priority.extend((0..recent).map(Tool::Recent));
    let keep: Vec<Tool> = by_priority.into_iter().take(room).collect();
    let mut shown: Vec<Tool> = (0..recent).map(Tool::Recent).chain([Tool::Add, Tool::Save, Tool::Reply, Tool::More]).filter(|t| keep.contains(t)).collect();
    shown.dedup();
    shown
}

const BAR_BUTTON: f32 = 28.0;

/// The quick bar that appears on a message under the pointer: most used emoji, add reaction, save, reply, more.
/// True when one of its buttons has the keyboard focus.
fn quick_bar(ui: &mut egui::Ui, p: &Post, rect: egui::Rect, v: &PostView, q: QuickBar, action: &mut PostAction, open: &mut Option<String>) -> bool {
    let room = ((rect.width() - 16.0) / BAR_BUTTON).floor().max(0.0) as usize;
    let mut tools = bar_tools(room, v.recent.len().min(3), q.threads);
    if v.lean {
        tools.retain(|t| matches!(t, Tool::Save | Tool::Reply | Tool::More));
    }
    let burn = priority::is_burn(p);
    if burn {
        tools.retain(|t| *t == Tool::More); // the server refuses reactions, replies and edits on it; saving would keep it around
    }
    if tools.is_empty() {
        return false;
    }
    let mut focused = false;
    // as tall as the message row allows (a one-line message is short), so the pointer stays inside the row while on the bar
    let inner = (rect.height() - 2.0).clamp(18.0, 28.0);
    let size = vec2(tools.len() as f32 * BAR_BUTTON + 6.0, inner + 2.0);
    let pill = egui::Rect::from_min_size(egui::pos2(rect.right() - 8.0 - size.x, rect.top() + 1.0), size);
    ui.painter().rect(pill, CornerRadius::same(8), pal().panel, Stroke::new(1.0, pal().border), StrokeKind::Inside);
    let mut more: Option<egui::Response> = None;
    for (i, tool) in tools.iter().enumerate() {
        let slot = egui::Rect::from_min_size(pill.min + vec2(3.0 + i as f32 * BAR_BUTTON, 1.0), vec2(BAR_BUTTON, inner));
        let r = ui.interact(slot, ui.make_persistent_id(("quick", &p.id, i)), Sense::click());
        if r.hovered() {
            ui.painter().rect_filled(slot.shrink(1.0), CornerRadius::same(6), pal().raised);
        }
        let c = slot.center();
        let ink = if r.hovered() { pal().text } else { pal().muted };
        let hint = match *tool {
            Tool::Recent(n) => {
                let name = &v.recent[n];
                let glyph = emoji::lookup(name).map_or("?", |e| e.glyph.as_str());
                ui.painter().text(c, Align2::CENTER_CENTER, glyph, FontId::proportional(16.0), pal().text);
                if r.clicked() {
                    action.react = Some((p.id.clone(), name.clone()));
                }
                format!("React with :{name}:")
            }
            Tool::Add => {
                icon_smile(ui.painter(), c, ink);
                if r.clicked() {
                    action.pick_reaction = Some(p.id.clone());
                }
                "Add a reaction".to_string()
            }
            Tool::Save => {
                icon_star(ui.painter(), c, if q.saved { pal().accent } else { ink }, q.saved);
                if r.clicked() {
                    action.save = Some(p.id.clone());
                }
                if q.saved { "Unsave" } else { "Save" }.to_string()
            }
            Tool::Reply => {
                icon_reply(ui.painter(), c, ink);
                if r.clicked() {
                    *open = Some(thread_root(p).to_string());
                }
                "Reply".to_string()
            }
            Tool::More => {
                icon_dots(ui.painter(), c, ink);
                if r.clicked() {
                    ui.data_mut(|d| d.insert_temp(q.menu_id, true));
                }
                "More actions".to_string()
            }
        };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, hint.clone()));
        crate::kit::focus_ring(ui, &r);
        focused |= r.has_focus();
        #[cfg(test)]
        crate::icons::SEEN.with(|s| s.borrow_mut().push((format!("tool {hint}"), slot)));
        let r = r.on_hover_text(hint);
        if *tool == Tool::More {
            more = Some(r);
        }
    }
    if let Some(r) = more {
        let burn_hidden = burn && (!q.mine || v.lean); // only the author copies a burn-on-read text
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(150.0);
            crate::kit::menu(ui);
            let may = v.rights.get(&p.channel_id).map_or_else(Default::default, |(_, r)| *r);
            let (edit, delete) = may_change(q.mine, burn, may);
            if !v.lean && edit && ui.button("Edit").clicked() {
                action.edit_start = Some((p.id.clone(), p.message.clone()));
            }
            if !v.lean && !burn && ui.button(if p.is_pinned { "Unpin from channel" } else { "Pin to channel" }).clicked() {
                action.pin = Some(p.id.clone());
            }
            if !v.lean && ui.button("Mark as unread").clicked() {
                action.unread = Some(p.id.clone());
            }
            if !v.lean && crate::forward::forwardable(p) && v.permalink.is_some() && ui.button("Forward").clicked() {
                action.forward = Some(p.id.clone());
            }
            if !v.lean && !p.kind.starts_with("system_") {
                ui.menu_button("Remind me", |ui| {
                    crate::kit::menu(ui);
                    for d in &crate::custom_status::DndFor::ALL[1..] {
                        if ui.button(d.label()).clicked() {
                            action.remind = Some((p.id.clone(), d.end(&crate::dates::now())));
                        }
                    }
                    if ui.button("Custom…").clicked() {
                        action.remind = Some((p.id.clone(), None));
                    }
                });
            }
            if !burn_hidden && !p.message.is_empty() && ui.button("Copy text").clicked() {
                ui.ctx().copy_text(p.message.clone());
            }
            if let Some(url) = v.permalink.and_then(|(server, team)| permalink::link(server, team, &p.id))
                && ui.button("Copy link").clicked()
            {
                ui.ctx().copy_text(url);
            }
            if !v.lean && delete && crate::kit::menu_danger(ui, "Delete") {
                action.delete = Some(p.id.clone());
            }
        });
    }
    focused
}

fn icon_smile(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    p.circle_stroke(c, 7.0, Stroke::new(1.4, ink));
    p.circle_filled(c + vec2(-2.6, -1.8), 1.0, ink);
    p.circle_filled(c + vec2(2.6, -1.8), 1.0, ink);
    let arc: Vec<egui::Pos2> = (0..=6).map(|i| {
        let t = i as f32 / 6.0 * std::f32::consts::PI;
        c + vec2(-t.cos() * 3.8, 1.2 + t.sin() * 2.6)
    }).collect();
    p.add(egui::Shape::line(arc, Stroke::new(1.3, ink)));
}

fn icon_star(p: &egui::Painter, c: egui::Pos2, ink: Color32, filled: bool) {
    let pts: Vec<egui::Pos2> = (0..10).map(|i| {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { 7.5 } else { 3.2 };
        c + vec2(a.cos() * r, a.sin() * r + 0.5)
    }).collect();
    p.add(egui::Shape::convex_polygon(pts.clone(), if filled { ink } else { Color32::TRANSPARENT }, Stroke::new(1.3, ink)));
    if !filled {
        // a star is not convex: draw its outline as a closed line as well so the hollow one is complete
        let mut closed = pts;
        closed.push(closed[0]);
        p.add(egui::Shape::line(closed, Stroke::new(1.3, ink)));
    }
}

fn icon_reply(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    let s = Stroke::new(1.5, ink);
    p.add(egui::Shape::line(vec![c + vec2(-3.0, -5.0), c + vec2(-7.0, -1.0), c + vec2(-3.0, 3.0)], s));
    p.add(egui::Shape::line(vec![c + vec2(-7.0, -1.0), c + vec2(1.0, -1.0), c + vec2(6.0, 1.5), c + vec2(6.5, 6.0)], s));
}

fn icon_dots(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    for dx in [-5.5, 0.0, 5.5] {
        p.circle_filled(c + vec2(dx, 0.0), 1.6, ink);
    }
}

/// Whether the menu of a message offers Edit and Delete. A burn-on-read message is never edited, and only its author deletes it.
fn may_change(mine: bool, burn: bool, may: crate::history::Rights) -> (bool, bool) {
    (!burn && (mine || may.edit), mine || (may.delete && !burn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    #[test]
    fn edit_and_delete_are_offered_for_my_messages_and_by_right_for_others() {
        use crate::history::Rights;
        let (none, edit, delete) = (Rights::default(), Rights { edit: true, ..Default::default() }, Rights { delete: true, ..Default::default() });
        for (mine, burn, may, want) in [
            (true, false, none, (true, true)),
            (false, false, none, (false, false)),
            (false, false, edit, (true, false)),
            (false, false, delete, (false, true)),
            (true, true, edit, (false, true)),
            (false, true, Rights { edit: true, delete: true, ..Default::default() }, (false, false)),
        ] {
            assert_eq!(may_change(mine, burn, may), want, "mine {mine} burn {burn} {may:?}");
        }
    }

    #[test]
    fn a_mention_in_the_edit_box_is_plain_text_and_enter_saves() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let frame = |app: &mut crate::App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        let me = app.my_id().to_string();
        let id = app.posts.iter().rev().find(|p| p.user_id == me && !p.is_system()).map(|p| p.id.clone()).expect("a post of mine");
        let name = app.names.values().next().cloned().unwrap();
        app.begin_edit(id.clone(), String::new());
        for _ in 0..4 {
            frame(&mut app, vec![]);
        }
        let typed = format!("ask @{} and @here", &name[..1]);
        frame(&mut app, vec![egui::Event::Text(typed.clone())]);
        frame(&mut app, vec![]);
        assert!(app.comp.open.is_none(), "no list of names that could take the Enter");
        frame(&mut app, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(app.edit.open.borrow().is_none());
        assert_eq!(app.posts.iter().find(|p| p.id == id).unwrap().message, typed);
    }

    #[test]
    fn esc_cancels_the_edit() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let frame = |app: &mut crate::App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        let me = app.my_id().to_string();
        let id = app.posts.iter().rev().find(|p| p.user_id == me && !p.is_system()).map(|p| p.id.clone()).expect("a post of mine");
        app.begin_edit(id, "changed".into());
        for _ in 0..4 {
            frame(&mut app, vec![]);
        }
        assert!(app.edit.open.borrow().is_some());
        frame(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(app.edit.open.borrow().is_none());
    }

    #[test]
    fn file_names_are_shown_safely() {
        assert_eq!(clean_name("report.pdf"), "report.pdf");
        assert_eq!(clean_name("a\nb\tc\u{0}d"), "abcd");
        assert_eq!(clean_name("report\u{202E}fdp.exe"), "reportfdp.exe"); // no right-to-left override
        assert_eq!(clean_name("a\u{200B}b\u{FEFF}c\u{2028}d"), "abcd");
        let long = clean_name(&"x".repeat(100_000));
        assert_eq!(long.chars().count(), 121);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn search_text_is_capped_and_stripped_of_invisible_formatting() {
        assert_eq!(clean_to("paid \u{202E}fdp.exe\u{200B}", 160), "paid fdp.exe");
        assert_eq!(clean_to(&"x".repeat(300), 160).chars().count(), 161);
        assert_eq!(clean_to("", 160), "");
    }

    #[test]
    fn reactor_tooltip_names_up_to_ten_and_counts_the_rest() {
        let names: HashMap<String, String> = [("u1", "alice"), ("u2", "bo\u{202E}b")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let (t, missing) = reactors_text("+1", &["u1", "me", "u2", "u3"], "me", &names);
        assert_eq!(t, ":+1:  4\nYou, alice, bob, …");
        assert_eq!(missing, ["u3"]);
        let many: Vec<String> = (0..13).map(|i| format!("x{i}")).collect();
        let ids: Vec<&str> = many.iter().map(String::as_str).collect();
        let (t, missing) = reactors_text("tada", &ids, "me", &names);
        assert!(t.ends_with("\nand 3 more") && t.starts_with(":tada:  13\n"));
        assert_eq!(missing.len(), 10); // only the ones shown are looked up
    }

    #[test]
    fn quick_bar_drops_the_least_important_tools_first() {
        use Tool::*;
        assert_eq!(bar_tools(7, 3, true), [Recent(0), Recent(1), Recent(2), Add, Save, Reply, More]);
        assert_eq!(bar_tools(6, 3, true), [Recent(0), Recent(1), Add, Save, Reply, More]);
        assert_eq!(bar_tools(4, 3, true), [Add, Save, Reply, More]);
        assert_eq!(bar_tools(3, 3, true), [Add, Reply, More]);
        assert_eq!(bar_tools(2, 3, true), [Add, More]);
        assert_eq!(bar_tools(1, 3, true), [More]);
        assert_eq!(bar_tools(0, 3, true), []);
        assert_eq!(bar_tools(5, 3, false), [Recent(0), Recent(1), Add, Save, More]); // no thread: no reply
        assert_eq!(bar_tools(20, 0, true), [Add, Save, Reply, More]);
    }

    /// Collect every piece of text drawn this frame with its position (shapes nest).
    fn drawn_text(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<(String, egui::Pos2)>) {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
                egui::Shape::Vec(v) => v.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        for c in shapes {
            walk(&c.shape, out);
        }
    }

    /// The owner saw the layout move by a few pixels when hovering a reaction. Hover every part of a message that has reactions and a
    /// reply link: nothing that was drawn without the pointer may move.
    #[test]
    fn hovering_a_message_never_moves_what_is_drawn() {
        hover_check(false, false, false);
    }

    #[test]
    fn hovering_never_moves_what_is_drawn_in_the_light_theme() {
        hover_check(true, false, false);
    }

    #[test]
    fn hovering_never_moves_a_grouped_message_with_its_time_shown() {
        hover_check(false, true, true);
        hover_check(true, true, true);
    }

    /// The sender picks these addresses: opening a burn-on-read post must not tell them, not even with their host in my list.
    #[test]
    fn a_burn_post_asks_for_no_picture_from_elsewhere() {
        let asked = |kind: &str, no_image_proxy: bool| {
            // `w.png`, written in the text, was not clicked: its host is in the list
            settings::set_view(&settings::Settings { picture_hosts: "evil.example".into(), ..Default::default() });
            let post: Post = serde_json::from_value(serde_json::json!({"id": "p1", "user_id": "me", "channel_id": "c1", "message": "![w](https://evil.example/w.png) ![n](https://other.example/n.png)", "type": kind, "create_at": 1,
                "props": {"from_webhook": "true", "override_icon_url": "https://evil.example/i.png", "attachments": [{"text": "t", "image_url": "https://evil.example/c.png"}]},
                "metadata": {"embeds": [{"type": "image", "url": "https://evil.example/e.png"}, {"type": "opengraph", "url": "https://evil.example/", "data": {"title": "T", "images": [{"secure_url": "https://evil.example/o.png"}]}}]}}))
            .unwrap();
            let names = HashMap::new();
            let md = Default::default();
            let (prepared, want_avatars, want_files, seen, editing) = (Default::default(), Default::default(), std::cell::RefCell::new(Vec::new()), Default::default(), Default::default());
            // as if every "Load preview image" had been pressed (without a proxy they load by themselves)
            let previews = std::cell::RefCell::new(["c", "e", "o"].map(|n| format!("https://evil.example/{n}.png")).into_iter().collect());
            let (avatars, files): (HashMap<String, PicState>, HashMap<String, PicState>) = Default::default();
            let (known, guard): (markdown::Known, std::cell::RefCell<HashMap<String, String>>) = Default::default();
            let (video_len, flags, recent, custom) = (Default::default(), Default::default(), Vec::new(), custom_emoji::State::default());
            let caps = crate::priority::Caps { override_name: true, override_icon: true, no_image_proxy, ..Default::default() };
            let view = PostView { twelve: true, always_time: false, names: &names, me: "me", md: &md, prepared: &prepared, known: &known, known_gen: 0, guard: &guard, avatars: &avatars, want_avatars: &want_avatars, files: &files, want_files: &want_files, now: 0.0, video_len: &video_len, video_ok: false, seen_files: &seen, previews: &previews, editing: &editing, flags: &flags, recent: &recent, modal_open: false, rights: &Default::default(), permalink: None, reveal: None, custom: &custom, status: &Default::default(), my_status: None, inline_ok: false, inline: None, lean: false, burn: &Default::default(), caps: &caps, busy: &Default::default(), channels: &[], reply_drafts: &HashMap::new() };
            let ctx = egui::Context::default();
            theme(&ctx);
            let tall = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 4000.0))), ..Default::default() };
            ctx.run_ui(tall, |ui| {
                assert!(draw_post(ui, &post, false, &view, &mut vec![], false).in_thread, "a row drawn without thread chips is the panel's");
            })
            .textures_delta
            .clear();
            want_files.take().into_iter().map(|w| w.0).collect::<Vec<_>>()
        };
        let (plain, direct) = (asked("", false), asked("", true));
        assert!(plain.contains(&"preview:https://evil.example/w.png".into()) && direct.contains(&"direct:https://evil.example/w.png".into()));
        assert!(!plain.iter().chain(&direct).any(|k| k.contains("other.example")), "a host that is not listed waits for a click");
        assert!(plain.len() >= 4 && plain.iter().all(|k| embeds::direct_target(k).is_none()), "through this server's proxy: {plain:?}");
        assert!(!direct.is_empty() && direct.iter().all(|k| embeds::direct_target(k).is_some()), "this server has none: {direct:?}");
        assert!(asked("burn_on_read", false).is_empty() && asked("burn_on_read", true).is_empty());
    }

    #[test]
    fn an_unsent_reply_marks_its_message_and_its_row_in_the_threads_window() {
        use crate::{App, custom_status, demo};
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        let post = |id: &str, replies: i64| -> Post { serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": "hi", "create_at": 1, "reply_count": replies})).unwrap() };
        app.posts = vec![post("none", 0), post("two", 2)];
        app.teams = demo::teams();
        app.open_threads();
        app.demo_threads(crate::threads::Page { rows: vec![crate::threads::Row { id: "two".into(), channel: "c".into(), author: "u".into(), text: "hi".into(), replies: 2, last_reply_at: 1, unread: 0, mentions: 0 }], ..Default::default() });
        let texts = |app: &mut App, threads: bool| {
            let mut out = vec![];
            for _ in 0..2 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
                let mut done = ctx.run_ui(input, |ui| {
                    if threads {
                        return app.threads_ui(ui);
                    }
                    let v = crate::view_of!(app, false, false, None);
                    for p in &app.posts {
                        draw_post(ui, p, false, &v, &mut vec![], true);
                        draw_post(ui, p, false, &v, &mut vec![], false); // as in the thread panel: no chip
                    }
                });
                done.textures_delta.clear();
                out = done.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).filter(|t| t.contains("Draft") || t.contains("replies")).collect();
            }
            out
        };
        assert_eq!(texts(&mut app, false), ["2 replies"]);
        assert!(!texts(&mut app, true).concat().contains("Draft"));
        app.panel.drafts.insert("none".into(), "text".into());
        app.panel.drafts.insert("two".into(), " \n".into());
        assert_eq!(texts(&mut app, false), ["Draft reply", "2 replies"], "a blank draft is none");
        app.panel.drafts.insert("two".into(), "text".into());
        assert_eq!(texts(&mut app, false), ["Draft reply", "2 replies  ·  Draft"]);
        assert!(texts(&mut app, true).concat().contains("  ·  Draft"));
        app.panel.drafts.clear();
        assert_eq!(texts(&mut app, false), ["2 replies"]);
    }

    fn hover_check(light: bool, grouped: bool, always_time: bool) {
        settings::set_light(light); // per thread, so the other tests are not disturbed
        let post: Post = serde_json::from_str(
            r#"{"id":"p1","user_id":"u2","channel_id":"c1","message":"hello there, this is a rather long message so that it wraps over more than one line in the six hundred pixel wide column of the test, and then goes on a little more to be sure","create_at":1700000000000,"reply_count":2,
                "metadata":{"reactions":[{"user_id":"u3","post_id":"p1","emoji_name":"+1"},{"user_id":"me","post_id":"p1","emoji_name":"rofl"},{"user_id":"u3","post_id":"p1","emoji_name":"not_a_known_emoji"}]}}"#,
        )
        .unwrap();
        let names: HashMap<String, String> = [("u2".to_string(), "alice".to_string()), ("u3".to_string(), "bob".to_string())].into();
        let md = std::cell::RefCell::new(egui_commonmark::CommonMarkCache::default());
        let (prepared, want_avatars, want_files, seen, previews, editing) = (Default::default(), Default::default(), Default::default(), Default::default(), Default::default(), Default::default());
        let (avatars, files): (HashMap<String, PicState>, HashMap<String, PicState>) = Default::default();
        let (known, guard): (markdown::Known, std::cell::RefCell<HashMap<String, String>>) = Default::default();
        let video_len: HashMap<String, i64> = Default::default();
        let flags: HashSet<String> = Default::default();
        let recent = vec!["+1".to_string(), "grinning".to_string(), "white_check_mark".to_string()];
        let custom = custom_emoji::State::default();
        let view = PostView { twelve: true, always_time, names: &names, me: "me", md: &md, prepared: &prepared, known: &known, known_gen: 0, guard: &guard, avatars: &avatars, want_avatars: &want_avatars, files: &files, want_files: &want_files, now: 0.0, video_len: &video_len, video_ok: false, seen_files: &seen, previews: &previews, editing: &editing, flags: &flags, recent: &recent, modal_open: false, rights: &Default::default(), permalink: None, reveal: None, custom: &custom, status: &Default::default(), my_status: None, inline_ok: false, inline: None, lean: false, burn: &Default::default(), caps: &Default::default(), busy: &Default::default(), channels: &[], reply_drafts: &HashMap::new() };

        let ctx = egui::Context::default();
        theme(&ctx);
        ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(900.0, 500.0));
        let frame = |pointer: Option<egui::Pos2>| {
            let mut ask = vec![];
            let mut input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
            input.events.push(match pointer {
                Some(p) => egui::Event::PointerMoved(p),
                None => egui::Event::PointerGone,
            });
            let mut out = ctx.run_ui(input, |ui| {
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.set_width(600.0);
                        draw_post(ui, &post, grouped, &view, &mut ask, true);
                    });
                });
            });
            out.textures_delta.clear();
            let mut text = vec![];
            drawn_text(&out.shapes, &mut text);
            text
        };
        for _ in 0..3 {
            frame(None); // settle (egui sizes things over two passes)
        }
        let base = frame(None);
        assert!(base.iter().any(|(t, _)| t.contains("hello")) && base.len() >= 4, "nothing drawn: {base:?}");
        if always_time {
            assert!(base.iter().any(|(t, _)| t.contains("M") && t.contains(':')), "no time drawn on a grouped message: {base:?}");
        }
        let mut worst: Option<(egui::Pos2, String, egui::Pos2, egui::Pos2)> = None;
        for y in (10..200).step_by(5) {
            for x in (10..700).step_by(15) {
                let at = egui::pos2(x as f32, y as f32);
                frame(Some(at));
                let hovered = frame(Some(at));
                for (t, pos) in &base {
                    // the text must still be drawn where it was (hover may add things: a tooltip, the quick bar)
                    if !hovered.iter().any(|(t2, p2)| t2 == t && (p2.x - pos.x).abs() < 0.01 && (p2.y - pos.y).abs() < 0.01) {
                        let moved = hovered.iter().find(|(t2, _)| t2 == t).map(|(_, p)| *p).unwrap_or(egui::Pos2::ZERO);
                        worst.get_or_insert((at, t.clone(), *pos, moved));
                    }
                }
                frame(None);
                frame(None);
            }
        }
        assert!(worst.is_none(), "with the pointer at {:?}, {:?} moved from {:?} to {:?}", worst.as_ref().map(|w| w.0), worst.as_ref().map(|w| &w.1), worst.as_ref().map(|w| w.2), worst.as_ref().map(|w| w.3));
    }
}
