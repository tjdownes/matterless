// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The one frame every dialog is drawn in (docs/design/design-system.md): a header with the title and the close icon, a body that
//! scrolls (or, in a fixed size, is exactly the area left) and an optional pinned footer with the actions.
//! Modal guards (`*_modal()`) stay state based, so a dialog needs no registration here.

use crate::icons::{self, Icon};
use crate::kit::sp;
use crate::settings::pal;
use crate::tether;
use eframe::egui::{self, Margin, RichText, Stroke, Vec2, vec2};

/// Width classes; `Large` and `Xl` are also a fixed height (the window never resizes with its content).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    Small,
    Medium,
    Large,
    Xl,
}

impl Size {
    pub const fn dims(self) -> Vec2 {
        match self {
            Size::Small => vec2(420.0, 0.0),
            Size::Medium => vec2(560.0, 0.0),
            Size::Large => vec2(720.0, 560.0),
            Size::Xl => vec2(1000.0, 760.0),
        }
    }
}

/// A fixed-height footer: 12 above and below a 36 high button.
const FOOT_H: f32 = 60.0;
/// Window margin kept free around the dialog.
const SCREEN_GAP: f32 = 40.0;
const MIN: Vec2 = vec2(420.0, 320.0);
/// A fixed-height dialog may be this low in a very small window (its body scrolls).
const MIN_H: f32 = 200.0;

/// `want` shrunk to fit a window of `screen` points (never below `MIN`).
pub fn fit(want: Vec2, screen: Vec2) -> Vec2 {
    let room = screen - Vec2::splat(SCREEN_GAP);
    vec2(want.x.min(room.x).max(MIN.x.min(want.x)), if want.y > 0.0 { want.y.min(room.y).max(MIN_H) } else { 0.0 })
}

pub struct Dialog<'a> {
    id: &'static str,
    title: &'a str,
    subtitle: &'a str,
    size: Size,
    height: Option<f32>,
    keep_on_backdrop: bool,
    actions: bool,
    width: Option<f32>,
    dirty: bool,
    no_default: bool,
    floating: bool,
    destroys: bool,
    target: Option<egui::Id>,
    side: f32,
    grow: bool,
}

/// What a dialog frame reports: it was closed (close button, Esc or, unless kept, a click outside), and where its content is.
#[derive(Clone, Copy)]
pub struct Outcome {
    pub close: bool,
    pub rect: egui::Rect,
}

impl<'a> Dialog<'a> {
    pub fn new(id: &'static str, title: &'a str) -> Self {
        Self { id, title, subtitle: "", size: Size::Small, height: None, keep_on_backdrop: false, actions: false, width: None, dirty: false, no_default: false, floating: false, destroys: false, target: None, side: 0.0, grow: false }
    }
    pub fn size(mut self, s: Size) -> Self {
        self.size = s;
        self
    }
    /// A caption under the title.
    pub fn subtitle(mut self, s: &'a str) -> Self {
        self.subtitle = s;
        self
    }
    /// A width of its own (the emoji grid): the body is this wide inside its padding.
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w + 2.0 * sp::S4);
        self
    }
    /// A fixed height for a Small or Medium dialog whose content changes (tabs, a list that loads).
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }
    /// Its height (the size class's, or `height`) is the most it may have: it is as high as its content, grows as a list loads and never
    /// gets lower while it is open.
    /// shortcut: the card stays centred, so growing moves its top up and its footer down by half each; pin the top edge if that gets in anyone's way.
    pub fn grow(mut self, on: bool) -> Self {
        self.grow = on;
        self
    }
    /// A click outside does not close it (it holds edits that would be lost). Esc and the close button still do.
    pub fn keep_on_backdrop(mut self) -> Self {
        self.keep_on_backdrop = true;
        self
    }

    /// It holds edits: closing it (x, Esc) first asks "Discard changes?".
    pub fn dirty(mut self, d: bool) -> Self {
        self.dirty = d;
        self
    }
    /// Nothing is focused on opening and Enter in a box does not press the primary button: for questions that a second Enter,
    /// a moment after the one that opened them, must not answer.
    pub fn no_default(mut self) -> Self {
        self.no_default = true;
        self
    }
    /// Its action destroys something: the lit ring, line and halo are in the danger colour.
    pub fn destroys(mut self) -> Self {
        self.destroys = true;
        self
    }
    /// The thing it acts on (`tether::key`): kept lit, with the card tied to it, while it is in view.
    pub fn target(mut self, key: egui::Id) -> Self {
        self.target = Some(key);
        self
    }
    /// Drawn above the window without blocking it: the box that has the keyboard keeps it (egui takes it from everything under a modal).
    pub fn floating(mut self, on: bool) -> Self {
        self.floating = on;
        self
    }
    /// The dialog has a footer with actions (`Parts::footer`).
    pub fn actions(mut self) -> Self {
        self.actions = true;
        self
    }

    /// A strip this wide down the whole left side, left of the header too (`Parts::side`). For a fixed size only.
    pub fn side(mut self, w: f32) -> Self {
        self.side = w;
        self
    }
    /// Draws the frame and calls `content` with the parts: `d.body(ui, ..)` and, with `.actions()`, `d.footer(ui, ..)`, in that order.
    /// The two parts are separate closures so that both can use the dialog's state.
    pub fn show(self, host: &egui::Ui, content: impl FnOnce(&mut egui::Ui, &Parts)) -> Outcome {
        let mut out = self.frame(host, content);
        out.close = self.discard_guard(host, out.close);
        out
    }

    /// The frame alone: header, body, footer, and whether it was asked to close.
    fn frame(&self, host: &egui::Ui, content: impl FnOnce(&mut egui::Ui, &Parts)) -> Outcome {
        let p = pal();
        let ctx = host.ctx();
        // sized in the units of the default text size, so that the Text size setting does not change a dialog
        let zoom = ctx.zoom_factor().max(0.5);
        let screen = ctx.content_rect().size();
        let want = self.size.dims();
        let size = fit(vec2(self.width.unwrap_or(want.x), if want.y > 0.0 { want.y } else { self.height.unwrap_or(0.0) }), screen * zoom) / zoom;
        let mut max_h = (screen.y * zoom - SCREEN_GAP).max(MIN_H) / zoom;
        // a growing one is content-high, up to the height it would have had
        let grows = self.grow && size.y > 0.0;
        let size = if grows {
            max_h = max_h.min(size.y);
            vec2(size.x, 0.0)
        } else {
            size
        };
        let mut close = false;
        let mut got = egui::Rect::NOTHING;
        let first_frame = opening(ctx, self.id);
        if first_frame && !self.floating {
            // the focus must not stay behind the dialog: egui's Tab cannot leave a widget under a modal, and typing would land in it
            ctx.memory_mut(|m| {
                if let Some(old) = m.focused() {
                    m.surrender_focus(old);
                }
            });
        }
        let id = host.make_persistent_id(self.id);
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        let window = ctx.content_rect();
        let t = crate::motion::appear(ctx, id.with("m_appear"), crate::motion::BASE);
        let lit = if self.destroys { p.danger } else { p.accent };
        // the card is placed by the size it had a moment ago
        let size_key = id.with("card-size");
        let measured: Option<Vec2> = ctx.data(|d| d.get_temp(size_key));
        let tied = self.target.filter(|_| !self.floating).and_then(|key| tether::want(ctx, key, layer)).map(|r| r.expand(3.0));
        let was_key = id.with("card-was");
        let was: Option<egui::Rect> = ctx.data(|d| d.get_temp(was_key)).filter(|_| t >= 1.0);
        // a destructive card, once settled, stays where it is while open: a click meant for Cancel must not land on the action
        let held = self.target.filter(|_| self.destroys && !self.floating);
        let pin_key = id.with("card-pin");
        let pin = held.filter(|_| !first_frame).and_then(|key| {
            let (at_key, at_window, at) = ctx.data(|d| d.get_temp::<(egui::Id, egui::Rect, egui::Pos2)>(pin_key))?;
            (at_key == key && at_window == window).then_some(at)
        });
        if first_frame {
            ctx.data_mut(|d| d.remove::<(egui::Id, egui::Rect, egui::Pos2)>(pin_key));
        }
        let tied = tied.zip(measured).and_then(|(hole, card)| {
            let place = match pin {
                Some(at) => Some(egui::Rect::from_min_size(at, card)).filter(|r| window.contains_rect(*r)).and_then(|r| tether::link(hole, r)), // None: pushed off its pin, covered or out of reach
                None => tether::place(hole, card, window, was),
            };
            Some((hole, place?))
        });
        ctx.data_mut(|d| match &tied {
            Some((_, at)) => drop(d.insert_temp(was_key, at.card)),
            None => d.remove::<egui::Rect>(was_key),
        });
        let at = tied.as_ref().map(|t| &t.1);
        let corner = at.map_or(tether::corner(false, false), |a| a.corner);
        let dark = ctx.theme() == egui::Theme::Dark;
        let shadow = egui::Shadow { offset: [0, 18], blur: 48, spread: 0, color: egui::Color32::from_black_alpha(if dark { 160 } else { 60 }) };
        let frame = egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.border_strong)).corner_radius(corner).shadow(shadow);
        let area = egui::Modal::default_area(id);
        let area = match pin.or(at.map(|a| a.card.min)) {
            Some(min) => area.anchor(egui::Align2::LEFT_TOP, min - window.min + tether::slide(at, t)),
            None => area.anchor(egui::Align2::CENTER_CENTER, tether::slide(None, t)),
        };
        // the veil is painted here, not by egui: it has a hole. egui's own backdrop stays, clear, so nothing under it can be reached
        let modal = egui::Modal::new(id).area(area).backdrop_color(egui::Color32::TRANSPARENT);
        if !self.floating {
            let veil = egui::Color32::from_black_alpha((f32::from(tether::veil(dark)) * t) as u8);
            tether::dim(&ctx.layer_painter(layer), window, tied.as_ref().map(|t| t.0), veil);
        }
        let mut title = None;
        if !self.floating {
            crate::a11y::keep_focus(ctx, modal.area.layer());
        }
        let draw = |ui: &mut egui::Ui| {
            crate::a11y::window(ui, self.title);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0); // the chrome sits flush; the body and footer set their own gaps
            // every scroll area in a dialog fades into the panel where there is more to see (egui's fade, at full strength)
            ui.spacing_mut().scroll.fade.strength = 1.0;
            ui.set_width(size.x);
            let width = size.x - self.side;
            let strip = egui::Rect::from_min_size(ui.cursor().min, vec2(self.side, size.y));
            if self.side > 0.0 {
                let round = egui::CornerRadius { ne: 0, se: 0, ..corner };
                ui.painter().rect_filled(strip, round, p.rail);
            }
            let column = |ui: &mut egui::Ui| {
            ui.set_width(width);
            let head_w = width - sp::S4 - sp::S3;
            let head = egui::Frame::new().inner_margin(Margin { left: sp::S4 as i8, right: sp::S3 as i8, top: sp::S3 as i8, bottom: sp::S3 as i8 }).show(ui, |ui| {
                ui.set_width(head_w);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(head_w - 28.0 - sp::S2);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if self.subtitle.is_empty() {
                            ui.add_space(3.0); // a title alone is level with the close button
                        }
                        let r = ui.add(egui::Label::new(RichText::new(self.title).size(crate::kit::TITLE).strong().color(p.text)).wrap());
                        title = Some(r.id);
                        if !self.subtitle.is_empty() {
                            ui.add(egui::Label::new(crate::kit::caption(self.subtitle)).wrap());
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close |= icons::action(ui, Icon::Close, "Close", "Close (Esc)").clicked());
                });
            });
            let fixed = size.y > 0.0;
            // a line under the header only where the body scrolls under it by design
            if fixed { crate::kit::rule(ui, width) } else { ui.add_space(1.0) }
            let foot_h = if self.actions { FOOT_H + 1.0 } else { 0.0 };
            let body_h = if fixed { size.y - head.response.rect.height() - foot_h - 1.0 } else { max_h - head.response.rect.height() - foot_h - 1.0 };
            content(ui, &Parts { id: self.id, first_frame, no_default: self.no_default, width, body_h, fixed, side: strip, grow: grows });
            };
            if self.side > 0.0 {
                ui.horizontal_top(|ui| {
                    ui.add_space(self.side);
                    ui.vertical(column);
                });
            } else {
                column(ui);
            }
            got = ui.min_rect();
        };
        if self.floating {
            // the same nesting as egui's `Modal`: a press that ends the floating must find the same ids under the pointer when it is released
            let sense = egui::Sense::CLICK | egui::Sense::DRAG;
            let area = modal.area.show(ctx, |ui| {
                ui.new_child(egui::UiBuilder::new().sense(egui::Sense::hover()));
                ui.scope_builder(egui::UiBuilder::new().sense(sense), |ui| drop(frame.show(ui, draw)));
            });
            // (no modal, so `a11y::window` did not name it)
            area.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Dialog, true, self.title));
            return Outcome { close, rect: got };
        }
        let resp = modal.frame(frame).show(ctx, draw);
        let shown = resp.response.rect;
        if measured != Some(shown.size()) {
            ctx.data_mut(|d| d.insert_temp(size_key, shown.size()));
            if self.target.is_some() || grows {
                ctx.request_repaint(); // it is placed again with the size it has now
            }
        }
        if let Some(key) = held.filter(|_| pin.is_none() && !first_frame && t >= 1.0 && measured == Some(shown.size())) {
            ctx.data_mut(|d| d.insert_temp(pin_key, (key, window, shown.min)));
        }
        #[cfg(test)]
        {
            icons::SEEN.with(|s| s.borrow_mut().push((format!("card {}", self.id), shown)));
            if let Some((hole, _)) = &tied {
                icons::SEEN.with(|s| s.borrow_mut().push((format!("lit {}", self.id), *hole)));
            }
        }
        let painter = ctx.layer_painter(layer);
        tether::glow(&painter, shown, corner, lit, 0.6 * t);
        if let Some((hole, at)) = &tied {
            tether::lead(&painter, *hole, at, lit, p.panel, t);
        }
        // a screen reader says the title when the focus moves in; a question that focuses nothing says it by itself. Decided as it opens:
        // Tab leaves nothing focused for a moment on each round, and a title that turns live again is said again
        let key = egui::Id::NULL.with(("dialog-title-live", self.id));
        if first_frame {
            let none = ctx.memory(|m| m.focused().is_none());
            ctx.data_mut(|d| d.insert_temp(key, none));
        }
        if let Some(id) = title.filter(|_| ctx.data(|d| d.get_temp(key)).unwrap_or(false)) {
            ctx.accesskit_node_builder(id, |n| n.set_live(egui::accesskit::Live::Polite));
        }
        let esc = resp.is_top_modal && !resp.any_popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        close |= esc || (resp.backdrop_response.clicked() && !self.keep_on_backdrop);
        Outcome { close, rect: got }
    }

    /// A close request on a dirty dialog becomes the question "Discard changes?"; returns whether the dialog really closes.
    fn discard_guard(&self, host: &egui::Ui, wants_close: bool) -> bool {
        let ctx = host.ctx();
        let mut close = wants_close;
        // edits are never dropped by a stray Esc: ask first (only dialogs that say they are dirty)
        let ask = egui::Id::NULL.with(("discard-ask", self.id));
        let asking = ctx.data(|d| d.get_temp::<bool>(ask)).unwrap_or(false);
        if asking {
            close = false;
        } else if close && self.dirty {
            ctx.data_mut(|d| d.insert_temp(ask, true));
            close = false;
        }
        if asking || ctx.data(|d| d.get_temp::<bool>(ask)).unwrap_or(false) {
            let (mut discard, mut keep) = (false, false);
            let o = Dialog::new("discard_changes", "Discard changes?").actions().frame(host, |ui, dlg| {
                dlg.body(ui, |ui, _| drop(ui.label(crate::kit::muted("What you changed in this window will be lost."))));
                dlg.footer(ui, |ui| {
                    discard = crate::kit::danger(ui, "Discard", true);
                    keep = crate::kit::secondary(ui, "Keep editing", true);
                });
            });
            if discard {
                close = true;
            }
            if discard || keep || o.close {
                ctx.data_mut(|d| d.insert_temp(ask, false));
            }
        }
        close
    }
}

/// Forget a pending "Discard changes?" of the dialog `id`, for one that was closed by code instead of by an answer.
pub fn forget_discard(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|d| d.remove::<bool>(egui::Id::NULL.with(("discard-ask", id))));
}

/// True on the first frame of an opening of the dialog `id` (a frame passed without it being drawn, or it was never drawn).
fn opening(ctx: &egui::Context, id: &str) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let key = egui::Id::NULL.with(("dialog-last-pass", id));
        let first = d.get_temp::<u64>(key).is_none_or(|last| pass > last + 1);
        d.insert_temp(key, pass);
        first
    })
}

/// The measurements `Dialog::show` hands to its content.
pub struct Parts {
    id: &'static str,
    /// The first frame of an opening: a text box takes the focus now (`kit::focus_open`), a list starts at the top (`kit::scroll_top`).
    pub first_frame: bool,
    no_default: bool,
    width: f32,
    body_h: f32,
    fixed: bool,
    side: egui::Rect,
    grow: bool,
}

impl Parts {
    /// The strip asked for with `Dialog::side`.
    pub fn side(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
        add(&mut ui.new_child(egui::UiBuilder::new().max_rect(self.side).layout(egui::Layout::top_down(egui::Align::Center))));
    }
    /// The body: 16 pt padding all round. A fixed-size dialog gives `add` exactly the area left (it lays itself out in it: side panes,
    /// its own scroll areas); the others scroll when the content is taller than the window.
    pub fn body(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui, Vec2)) {
        let frame = egui::Frame::new().inner_margin(Margin::same(sp::S4 as i8));
        let area = vec2(self.width - 2.0 * sp::S4, self.body_h - 2.0 * sp::S4);
        if self.fixed {
            // an exact rectangle (allocate_ui_with_layout would shrink to the content): short content leaves it empty, long content scrolls inside it
            let (rect, _) = ui.allocate_exact_size(vec2(self.width, self.body_h), egui::Sense::hover());
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
            frame.show(&mut child, |ui| {
                ui.spacing_mut().item_spacing = vec2(sp::S2, sp::S2);
                ui.set_min_size(area);
                ui.set_max_size(area);
                add(ui, area);
            });
        } else {
            // the bottom padding is outside the scroll area: a body that is not as tall as it measured itself is never cut flush
            let top = egui::Frame::new().inner_margin(Margin { left: sp::S4 as i8, right: sp::S4 as i8, top: sp::S1 as i8, bottom: 0 }); // no rule above: the title's padding is enough
            // egui offers an area no more room than it took the last time, which would keep a list that has loaded as low as "Loading…" was
            let room = egui::Rect::from_min_size(ui.cursor().min, vec2(self.width, self.body_h - sp::S4));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(egui::Layout::top_down(egui::Align::Min)));
            let grown = egui::Id::NULL.with(("dialog-grown", self.id));
            if self.first_frame {
                child.ctx().data_mut(|d| d.remove::<f32>(grown));
            }
            crate::kit::scroll_top(egui::ScrollArea::vertical().id_salt((self.id, "body")).max_height(self.body_h - sp::S4).auto_shrink([false, true]), self.first_frame).show(&mut child, |ui| {
                top.show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(sp::S2, sp::S2);
                    ui.set_width(area.x);
                    let kept = if self.grow { ui.ctx().data(|d| d.get_temp::<f32>(grown)).unwrap_or(0.0) } else { 0.0 };
                    let top = ui.cursor().top();
                    add(ui, area);
                    if self.grow && !ui.is_sizing_pass() {
                        let kept = kept.max(ui.min_rect().bottom() - top).min(self.body_h - sp::S4 - sp::S1);
                        ui.ctx().data_mut(|d| d.insert_temp(grown, kept));
                        ui.expand_to_include_y(top + kept);
                    }
                });
                crate::a11y::reveal(ui);
            });
            ui.allocate_rect(child.min_rect(), egui::Sense::hover());
            ui.add_space(sp::S4);
        }
    }

    /// The pinned footer; it draws right to left, so add the primary action first, then Cancel.
    /// On opening, if no box took the focus, the primary button has it, so Enter is the default action. A destructive one never does.
    pub fn footer(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
        if self.fixed { crate::kit::rule(ui, self.width) } else { ui.add_space(1.0) }
        let (rect, _) = ui.allocate_exact_size(vec2(self.width, FOOT_H), egui::Sense::hover());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(sp::S4, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = sp::S2;
        // the footer's buttons are the large ones
        (child.spacing_mut().interact_size.y, child.spacing_mut().button_padding.x) = (36.0, 20.0);
        let ctx = ui.ctx();
        // a held Enter or Space must not press the button the dialog has just focused (egui counts key repeats as presses)
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter | egui::Key::Space, repeat: true, .. })));
        let submit = crate::kit::take_submitted(ctx) && !self.no_default;
        let foot = crate::kit::Foot { submit, ..Default::default() };
        ctx.data_mut(|d| d.insert_temp(crate::kit::foot_id(), Some(foot)));
        let leave = self.tab_left_to_right(ui);
        add(&mut child);
        let foot = ctx.data_mut(|d| d.remove_temp::<Option<crate::kit::Foot>>(crate::kit::foot_id())).flatten().unwrap_or_default();
        // a screen reader walks them left to right too
        ctx.accesskit_node_builder(child.unique_id(), |n| n.set_children(n.children().iter().rev().copied().collect::<Vec<_>>()));
        if let Some(&right) = foot.ids.first() {
            ctx.memory_mut(|m| {
                if leave {
                    m.move_focus(egui::FocusDirection::Next);
                }
                m.interested_in_focus(right, ui.layer_id()); // the last one: Tab goes on to what follows, Shift+Tab from there comes here
            });
        }
        ctx.data_mut(|d| d.insert_temp(self.tab_id(), foot.ids));
        if self.first_frame && !self.no_default && ctx.memory(|m| m.focused().is_none()) && let Some(id) = foot.primary {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    fn tab_id(&self) -> egui::Id {
        egui::Id::NULL.with(("dialog-foot-ids", self.id))
    }

    /// egui's Tab follows the order things are drawn in, and the footer is drawn from the right. Before it is drawn this moves the focus the
    /// other way between its buttons (those of the last frame), and takes a focus that comes from above to the leftmost one. True when Tab
    /// leaves the footer at its right end: the caller hands the focus on once the buttons are drawn.
    fn tab_left_to_right(&self, ui: &egui::Ui) -> bool {
        let ctx = ui.ctx();
        let ids: Vec<egui::Id> = if self.first_frame { vec![] } else { ctx.data(|d| d.get_temp(self.tab_id())).unwrap_or_default() };
        let Some(&left) = ids.last() else { return false };
        let tab = |with: egui::Modifiers| ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if modifiers.matches_exact(with))));
        let (next, prev) = (tab(egui::Modifiers::NONE), tab(egui::Modifiers::SHIFT));
        ctx.memory_mut(|m| {
            let at = m.focused().and_then(|f| ids.iter().position(|&id| id == f));
            let to = match at {
                Some(k) if next => k.checked_sub(1),
                Some(k) if prev && k + 1 < ids.len() => Some(k + 1),
                _ => None,
            };
            let leave = next && at == Some(0);
            if to.is_some() || leave {
                m.move_focus(egui::FocusDirection::None);
            }
            if let Some(to) = to {
                m.request_focus(ids[to]);
            }
            m.interested_in_focus(left, ui.layer_id());
            leave
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialog_fades_only_an_edge_with_more_behind_it() {
        let ctx = egui::Context::default();
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
        let fades = |id: &'static str, rows: usize| {
            let mut shapes = vec![];
            for n in 0..4 {
                let time = Some(f64::from(n) + if id == "long" { 10.0 } else { 0.0 }); // the card has arrived
                let mut out = ctx.run_ui(egui::RawInput { screen_rect, time, ..Default::default() }, |ui| {
                    Dialog::new(id, "T").show(ui, |ui, d| d.body(ui, |ui, _| (0..rows).for_each(|i| drop(ui.label(format!("row {i}"))))));
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            // the fade is the only untextured mesh with the panel's colour at one edge
            shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Mesh(m) if m.texture_id == Default::default() && m.vertices.iter().any(|v| v.color.a() > 200))).count()
        };
        assert_eq!((fades("short", 3), fades("long", 200)), (0, 1), "nothing above yet, more below");
    }

    #[test]
    fn a_growing_dialog_grows_with_its_list_to_its_height_and_never_gets_lower_while_open() {
        let ctx = egui::Context::default();
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
        let run = |rows: Option<usize>| {
            let mut h = 0.0;
            for _ in 0..4 {
                let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| {
                    let Some(rows) = rows else { return };
                    h = Dialog::new("g", "Grows").size(Size::Medium).height(500.0).grow(true).actions().show(ui, |ui, d| {
                        d.body(ui, |ui, _| {
                            let list = egui::ScrollArea::vertical().max_height(crate::kit::list_height(ui, 0.0)).auto_shrink([false, true]);
                            list.show(ui, |ui| (0..rows).for_each(|i| drop(ui.label(format!("row {i}")))));
                        });
                        d.footer(ui, |ui| { crate::kit::primary(ui, "Go", true); });
                    })
                    .rect
                    .height();
                });
                out.textures_delta.clear();
            }
            h
        };
        let (loading, loaded, full, filtered) = (run(Some(1)), run(Some(8)), run(Some(80)), run(Some(1)));
        assert!(loading < loaded && loaded < full, "{loading} {loaded} {full}");
        assert!((full - 500.0).abs() < 4.0, "its height is the most: {full}");
        assert_eq!(filtered, full, "it never gets lower while it is open");
        run(None);
        run(None);
        assert_eq!(run(Some(1)), loading, "opened again, it is as low as its content");
    }

    #[test]
    fn a_small_window_shrinks_a_dialog_but_never_below_the_minimum() {
        assert_eq!(fit(Size::Large.dims(), vec2(1400.0, 900.0)), vec2(720.0, 560.0));
        assert_eq!(fit(Size::Xl.dims(), vec2(800.0, 600.0)), vec2(760.0, 560.0));
        assert_eq!(fit(Size::Large.dims(), vec2(100.0, 100.0)), vec2(420.0, MIN_H));
        assert_eq!(fit(Size::Large.dims(), vec2(900.0, 360.0)).y, 320.0, "a window smaller than the old minimum still gets a dialog that fits");
        assert_eq!(fit(Size::Small.dims(), vec2(1400.0, 900.0)).y, 0.0, "a content-high dialog stays content-high");
    }

    /// Draws a dialog twice in a real context; returns (frame rect, close button rect, footer bottom).
    fn draw(screen: Vec2, size: Size, height: Option<f32>, lines: usize) -> (egui::Rect, egui::Rect, f32) {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
        let (mut rect, mut foot) = (egui::Rect::NOTHING, 0.0);
        for _ in 0..3 {
            icons::SEEN.with(|s| s.borrow_mut().clear());
            let mut out = ctx.run_ui(input.clone(), |ui| {
                let mut d = Dialog::new("t", "Title").subtitle("sub").size(size).actions();
                if let Some(h) = height {
                    d = d.height(h);
                }
                rect = d
                    .show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, area| {
                            let rows = |ui: &mut egui::Ui| (0..lines).for_each(|i| drop(ui.label(format!("line {i}"))));
                            if size == Size::Large || height.is_some() { { egui::ScrollArea::vertical().max_height(area.y).show(ui, rows); } } else { rows(ui) }
                        });
                        dlg.footer(ui, |ui| foot = ui.max_rect().bottom());
                    })
                    .rect;
            });
            out.textures_delta.clear();
        }
        let close = icons::SEEN.with(|s| s.borrow().iter().find(|(n, _)| n == "Close").map(|(_, r)| *r)).expect("a close button");
        (rect, close, foot)
    }

    #[test]
    fn a_fixed_dialog_is_the_same_size_whatever_its_content_and_keeps_its_footer_inside() {
        for screen in [vec2(1400.0, 900.0), vec2(500.0, 400.0)] {
            let (few, _, f1) = draw(screen, Size::Large, None, 2);
            let (many, _, f2) = draw(screen, Size::Large, None, 200);
            assert_eq!(few.size(), many.size(), "never resizes with its content on {screen:?}");
            assert!(many.width() <= screen.x && many.height() <= screen.y, "fits the window {screen:?}: {:?}", many.size());
            assert!((f1 - few.bottom()).abs() < 1.5 && (f2 - many.bottom()).abs() < 1.5, "footer is pinned to the bottom edge ({f1} {f2} {})", many.bottom());
        }
        assert_eq!(draw(vec2(1400.0, 900.0), Size::Large, None, 2).0.size(), vec2(720.0, 560.0));
    }

    #[test]
    fn a_content_high_dialog_grows_to_the_window_then_scrolls_with_the_footer_still_visible() {
        let screen = vec2(900.0, 500.0);
        let (few, _, _) = draw(screen, Size::Small, None, 2);
        let (many, _, foot) = draw(screen, Size::Small, None, 300);
        assert!(few.height() < many.height());
        assert!(many.height() <= screen.y, "never taller than the window: {}", many.height());
        assert!(foot <= many.bottom() + 1.0 && foot >= many.bottom() - 60.0, "footer inside the frame");
        assert_eq!(few.width(), 420.0);
    }

    #[test]
    fn the_close_button_sits_in_the_top_right_corner() {
        let (rect, close, _) = draw(vec2(1400.0, 900.0), Size::Medium, Some(400.0), 3);
        assert_eq!(rect.height(), 400.0, "a fixed height is exact");
        assert!(close.right() <= rect.right() - 8.0 && close.right() >= rect.right() - 20.0, "{close:?} in {rect:?}");
        assert!(close.top() >= rect.top() && close.bottom() <= rect.top() + 64.0);
        assert!(close.width() >= 28.0 && close.height() >= 28.0, "a 28 pt hit area");
    }

    #[test]
    fn the_bottom_padding_of_a_body_with_its_own_scroll_area_is_kept() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1100.0, 1000.0))), ..Default::default() };
        let (mut rect, mut last) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        for _ in 0..4 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                rect = Dialog::new("t", "T")
                    .show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, _| {
                            egui::ScrollArea::vertical().max_height(100.0).auto_shrink([false, false]).show(ui, |ui| (0..50).for_each(|i| drop(ui.label(format!("{i}")))));
                            last = ui.label("end").rect;
                        })
                    })
                    .rect;
            });
            out.textures_delta.clear();
        }
        assert!(rect.bottom() - last.bottom() >= 15.0, "16 pt below the last widget: {}", rect.bottom() - last.bottom());
    }

    #[test]
    fn the_footer_stays_on_screen_at_the_smallest_window_height() {
        // a fixed dialog on a window as high as the minimum, then one smaller: the dialog never starts above 0 and its footer is inside the screen
        for h in [320.0, 400.0] {
            let screen = vec2(900.0, h);
            let (rect, _, foot) = draw(screen, Size::Large, None, 200);
            assert!(rect.height() <= h.max(MIN.y), "{h}: {:?}", rect.size());
            assert!(foot <= rect.bottom() + 1.0, "footer inside its dialog at {h}");
        }
        let (rect, _, foot) = draw(vec2(900.0, 500.0), Size::Small, None, 500);
        assert!(rect.height() <= 500.0 - SCREEN_GAP + 1.0 && foot <= rect.bottom() + 1.0, "content-high dialog: window minus margin, footer pinned");
    }

    #[test]
    fn a_banner_after_a_full_list_stays_clear_of_the_footer() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
        let (mut banner, mut foot) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        for _ in 0..4 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                Dialog::new("t", "T").size(Size::Large).actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        egui::ScrollArea::vertical().max_height(crate::kit::list_height(ui, crate::kit::BANNER_H)).show(ui, |ui| (0..200).for_each(|i| drop(ui.label(format!("row {i}")))));
                        banner = ui.scope(|ui| crate::kit::banner(ui, crate::kit::Tone::Error, "failed")).response.rect;
                    });
                    dlg.footer(ui, |ui| foot = ui.max_rect());
                });
            });
            out.textures_delta.clear();
        }
        assert!(banner.bottom() <= foot.top(), "banner {banner:?} above footer {foot:?}");
    }

    #[test]
    fn accesskit_sees_the_dialog_role() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
        let mut found = false;
        for _ in 0..3 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                Dialog::new("t", "Title here").show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x"))));
            });
            out.textures_delta.clear();
            if let Some(u) = out.platform_output.accesskit_update {
                found |= u.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Dialog && n.label() == Some("Title here"));
            }
        }
        assert!(found, "a node with the Dialog role and the title as its name");
        let named = |_| {
            let mut out = ctx.run_ui(input.clone(), |ui| { Dialog::new("f", "Form").floating(true).show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x")))); });
            out.textures_delta.clear();
            out.platform_output.accesskit_update.is_some_and(|u| u.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Dialog && n.label() == Some("Form")))
        };
        assert!((0..3).any(named), "a form held open for typing has its name too");
    }

    fn run(ctx: &egui::Context, events: Vec<egui::Event>, f: impl FnMut(&mut egui::Ui)) {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, f);
        out.textures_delta.clear();
    }

    #[test]
    fn opening_a_dialog_takes_the_focus_from_the_message_box_so_typing_lands_in_it() {
        let ctx = egui::Context::default();
        let (mut composer, mut query) = (String::new(), String::new());
        let composer_id = egui::Id::NULL.with("composer");
        let draw = |ui: &mut egui::Ui, composer: &mut String, query: &mut String, open: bool| {
            let r = ui.add(egui::TextEdit::multiline(composer).id(composer_id));
            if !open {
                r.request_focus();
                return;
            }
            Dialog::new("switcher", "Find").show(ui, |ui, dlg| {
                let first = dlg.first_frame;
                dlg.body(ui, |ui, _| {
                    let r = crate::kit::search_field(ui, ui.make_persistent_id("q"), query, "find", 512);
                    crate::kit::focus_open(ui, &r, first);
                });
            });
        };
        for _ in 0..3 {
            run(&ctx, vec![], |ui| draw(ui, &mut composer, &mut query, false));
        }
        run(&ctx, vec![], |ui| draw(ui, &mut composer, &mut query, true)); // opens: surrenders the composer's focus
        run(&ctx, vec![egui::Event::Text("a".into())], |ui| draw(ui, &mut composer, &mut query, true));
        assert_eq!((query.as_str(), composer.as_str()), ("a", ""), "the keystroke went to the dialog, not behind it");
    }

    #[test]
    fn widget_ids_inside_a_body_are_the_same_in_every_opening() {
        let ctx = egui::Context::default();
        let mut ids = vec![];
        for round in 0..2 {
            for _ in 0..3 {
                run(&ctx, vec![], |ui| {
                    Dialog::new("t", "T").show(ui, |ui, d| d.body(ui, |ui, _| {
                        let id = ui.label("x").id;
                        if ids.len() == round {
                            ids.push(id);
                        }
                    }));
                });
            }
            for _ in 0..3 {
                run(&ctx, vec![], |_| {}); // closed for a few frames
            }
        }
        assert_eq!(ids[0], ids[1]);
    }

    #[test]
    fn closing_a_dirty_dialog_asks_before_discarding() {
        let ctx = egui::Context::default();
        let esc = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        let mut closed = vec![];
        for (n, events) in [vec![], vec![], esc(), vec![]].into_iter().enumerate() {
            run(&ctx, events, |ui| {
                let o = Dialog::new("t", "T").dirty(true).show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x"))));
                closed.push((n, o.close));
            });
        }
        assert!(closed.iter().all(|(_, c)| !c), "Esc on edits asks first, it does not close: {closed:?}");
        let ask = ctx.data(|d| d.get_temp::<bool>(egui::Id::NULL.with(("discard-ask", "t"))));
        assert_eq!(ask, Some(true));
        let mut clean = vec![];
        run(&ctx, esc(), |ui| clean.push(Dialog::new("u", "U").show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x")))).close));
        run(&ctx, esc(), |ui| clean.push(Dialog::new("u", "U").show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x")))).close));
        assert!(clean.contains(&true), "a clean dialog closes at once");
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]
    }

    /// The accessible name of the focused widget.
    fn focused_name(ctx: &egui::Context, events: Vec<egui::Event>, f: &mut impl FnMut(&mut egui::Ui)) -> String {
        ctx.enable_accesskit();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, f);
        out.textures_delta.clear();
        let u = out.platform_output.accesskit_update.expect("accesskit is on");
        u.nodes.iter().find(|(id, _)| *id == u.focus).and_then(|(_, n)| n.label().map(str::to_string)).unwrap_or_default()
    }

    /// A button behind a dialog that holds the focus as it opens; returns (name focused after opening, names Tab visits, presses).
    fn open_over_a_focused_button(danger: bool, no_default: bool) -> (String, std::collections::BTreeSet<String>, [u32; 2]) {
        let ctx = egui::Context::default();
        let (mut open, mut presses) = (false, [0u32; 2]);
        let mut frame = |events: Vec<egui::Event>, open: bool| {
            focused_name(&ctx, events, &mut |ui| {
                let r = ui.button("behind");
                if !open {
                    r.request_focus();
                    return;
                }
                let mut d = Dialog::new("t", "T").actions();
                if no_default {
                    d = d.no_default();
                }
                d.show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| drop(ui.label("x")));
                    dlg.footer(ui, |ui| {
                        let go = if danger { crate::kit::danger(ui, "Go", true) } else { crate::kit::primary(ui, "Go", true) };
                        presses[0] += u32::from(go);
                        presses[1] += u32::from(crate::kit::secondary(ui, "Cancel", true));
                    });
                });
            })
        };
        frame(vec![], open);
        open = true;
        frame(vec![], open);
        let first = frame(vec![], open);
        frame(key(egui::Key::Enter), open);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..8 {
            frame(key(egui::Key::Tab), open);
            seen.insert(frame(vec![], open));
        }
        (first, seen, presses)
    }

    #[test]
    fn a_dialog_focuses_only_a_safe_default_and_keeps_tab_inside() {
        let inside: std::collections::BTreeSet<String> = ["Cancel", "Close", "Go"].map(str::to_string).into();
        for (danger, no_default, first, presses) in [(false, false, "Go", [1, 0]), (true, false, "", [0, 0]), (false, true, "", [0, 0])] {
            assert_eq!(open_over_a_focused_button(danger, no_default), (first.to_string(), inside.clone(), presses), "danger {danger}, no_default {no_default}");
        }
    }

    /// A live title is said again whenever it turns live: it is so from the opening on, or never, however often Tab goes round.
    #[test]
    fn a_title_is_live_for_the_whole_opening_only_when_the_dialog_focuses_nothing() {
        for (danger, boxed, expect) in [(true, false, true), (false, false, false), (true, true, false)] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut text = String::new();
            for n in 0..14 { // (egui only measures the window in frame 0: it is not in the tree yet)
                let events = if n > 2 && n % 2 == 1 { key(egui::Key::Tab) } else { vec![] };
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    Dialog::new("t", "Sure?").actions().show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, _| {
                            if boxed {
                                let r = crate::kit::Field::new("Name", &mut text).show(ui);
                                crate::kit::focus_open(ui, &r, dlg.first_frame);
                            }
                        });
                        dlg.footer(ui, |ui| _ = if danger { crate::kit::danger(ui, "Go", true) } else { crate::kit::primary(ui, "Go", true) });
                    });
                });
                out.textures_delta.clear();
                let nodes = out.platform_output.accesskit_update.expect("accesskit is on").nodes;
                let live = nodes.iter().any(|(_, n)| n.live() == Some(egui::accesskit::Live::Polite));
                assert_eq!(live, expect && n > 0, "danger {danger}, a box {boxed}, frame {n}");
            }
        }
    }

    #[test]
    fn enter_in_a_one_line_box_presses_the_primary_button_once() {
        for (ready, expect) in [(true, 1), (false, 0)] {
            let ctx = egui::Context::default();
            let (mut text, mut sent) = (String::new(), 0);
            let mut frame = |events| {
                run(&ctx, events, |ui| {
                    Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, _| {
                            let r = crate::kit::Field::new("Name", &mut text).show(ui);
                            crate::kit::focus_open(ui, &r, dlg.first_frame);
                        });
                        dlg.footer(ui, |ui| sent += u32::from(crate::kit::primary(ui, "Save", ready)));
                    });
                })
            };
            frame(vec![]);
            frame(vec![]);
            frame(key(egui::Key::Enter));
            frame(vec![]);
            assert_eq!(sent, expect, "ready {ready}");
        }
    }

    #[test]
    fn tab_and_a_screen_reader_go_through_the_footer_from_left_to_right() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut children = vec![];
        let mut frame = |tab: Option<bool>| {
            ctx.enable_accesskit();
            let modifiers = if tab == Some(true) { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            let events = tab.map(|_| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers }).into_iter().collect();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        let r = crate::kit::Field::new("Name", &mut text).show(ui);
                        crate::kit::focus_open(ui, &r, dlg.first_frame);
                    });
                    dlg.footer(ui, |ui| {
                        crate::kit::primary(ui, "Save", true);
                        crate::kit::secondary(ui, "Off", false);
                        crate::kit::secondary(ui, "Other", true);
                        crate::kit::secondary(ui, "Cancel", true);
                    });
                });
            });
            out.textures_delta.clear();
            let u = out.platform_output.accesskit_update.expect("accesskit is on");
            let node = |id| u.nodes.iter().find(|(i, _)| *i == id).map(|(_, n)| n);
            let name = |id| node(id).map(|n| if n.role() == egui::accesskit::Role::TextInput { "Name" } else { n.label().unwrap_or_default() }.to_string()).unwrap_or_default();
            children = u.nodes.iter().map(|(_, n)| n.children().iter().map(|c| name(*c)).collect::<Vec<_>>()).find(|c| c.contains(&"Save".to_string())).unwrap_or_default();
            name(u.focus)
        };
        (0..3).for_each(|_| drop(frame(None)));
        let mut walk = |shift| -> Vec<String> {
            (0..6)
                .map(|_| {
                    frame(Some(shift));
                    frame(None)
                })
                .collect()
        };
        assert_eq!(walk(false), ["Cancel", "Other", "Save", "Close", "Name", "Cancel"]);
        assert_eq!(walk(true), ["Name", "Close", "Save", "Other", "Cancel", "Name"]);
        assert_eq!(children, ["Cancel", "Other", "Off", "Save"]);
    }

    /// `kit::confirm`: Enter answers only a question that destroys nothing, nothing answers while it is busy, and Esc is Cancel.
    #[test]
    fn a_confirm_dialog_is_answered_only_on_purpose() {
        use egui::Key::{Enter, Escape, Space, Tab};
        let yes = Some(true);
        for (destroys, ready, keys, want) in [
            (false, true, vec![Enter], yes),
            (true, true, vec![Enter], None),
            (true, true, vec![Space], None),
            (true, true, vec![Tab, Tab, Tab, Enter], yes), // Close, Cancel, then the action
            (true, true, vec![Tab, Tab, Enter], Some(false)),
            (true, false, vec![Tab, Tab, Tab, Enter], Some(false)), // busy: the action is no Tab stop, so this is Close again
            (false, false, vec![Enter], None),
            (false, false, vec![Escape], Some(false)),
            (true, true, vec![Escape], Some(false)),
        ] {
            let (ctx, mut answers) = (egui::Context::default(), vec![]);
            let mut frame = |events| {
                run(&ctx, events, |ui| {
                    let answer = crate::kit::confirm(ui, Dialog::new("t", "Sure?"), "Go", destroys, |ui| {
                        ui.label("x");
                        ready
                    });
                    answers.extend(answer);
                })
            };
            (0..3).for_each(|_| frame(vec![]));
            for k in &keys {
                frame(key(*k));
                frame(vec![]);
            }
            assert_eq!(answers, want.into_iter().collect::<Vec<_>>(), "destroys {destroys}, ready {ready}, {keys:?}");
        }
    }

    #[test]
    fn enter_in_a_box_never_presses_a_destructive_button() {
        let ctx = egui::Context::default();
        let (mut text, mut sent) = (String::new(), 0);
        let mut frame = |events| {
            run(&ctx, events, |ui| {
                Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        let r = crate::kit::Field::new("Type dev to confirm", &mut text).show(ui);
                        crate::kit::focus_open(ui, &r, dlg.first_frame);
                    });
                    dlg.footer(ui, |ui| sent += u32::from(crate::kit::danger(ui, "Archive", true)));
                });
            })
        };
        for events in [vec![], vec![], key(egui::Key::Enter), vec![], key(egui::Key::Enter), vec![]] {
            frame(events);
        }
        assert_eq!(sent, 0);
    }

    #[test]
    fn buttons_in_a_list_row_are_named_after_the_row() {
        let ctx = egui::Context::default();
        let mut names = vec![];
        for _ in 0..3 {
            ctx.enable_accesskit();
            let mut out = ctx.run_ui(Default::default(), |ui| {
                crate::kit::list_row(ui, "Ann Lee", 44.0, false, false, |ui, row| row.actions(ui, |ui| { crate::kit::secondary(ui, "Remove", true); }));
                crate::kit::secondary(ui, "Remove", true);
            });
            out.textures_delta.clear();
            if let Some(u) = out.platform_output.accesskit_update {
                names = u.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Button).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
                names.sort();
            }
        }
        assert_eq!(names, ["Ann Lee", "Remove", "Remove, Ann Lee"]);
    }

    #[test]
    fn a_held_key_does_not_press_the_focused_button() {
        for k in [egui::Key::Enter, egui::Key::Space] {
            let ctx = egui::Context::default();
            let mut sent = 0;
            let mut frame = |events| {
                run(&ctx, events, |ui| {
                    Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, _| drop(ui.label("x")));
                        dlg.footer(ui, |ui| sent += u32::from(crate::kit::primary(ui, "Go", true)));
                    });
                })
            };
            // pressed and never released: what follows is the system's key repeat
            frame(key(k));
            for _ in 0..3 {
                frame(key(k));
            }
            assert_eq!(sent, 0, "{k:?}");
        }
    }

    #[test]
    fn one_enter_in_a_box_answers_one_dialog_only() {
        let ctx = egui::Context::default();
        let (mut text, mut sent) = (String::new(), [0u32; 2]);
        let mut frame = |events: Vec<egui::Event>| {
            let second = !events.is_empty(); // the other dialog opens in the very frame of the Enter
            run(&ctx, events, |ui| {
                Dialog::new("a", "A").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        let r = crate::kit::Field::new("Name", &mut text).show(ui);
                        crate::kit::focus_open(ui, &r, dlg.first_frame);
                    });
                    dlg.footer(ui, |ui| sent[0] += u32::from(crate::kit::primary(ui, "Save", true)));
                });
                if second {
                    Dialog::new("b", "B").actions().show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, _| drop(ui.label("x")));
                        dlg.footer(ui, |ui| sent[1] += u32::from(crate::kit::primary(ui, "Go", true)));
                    });
                }
            })
        };
        frame(vec![]);
        frame(vec![]);
        frame(key(egui::Key::Enter));
        assert_eq!(sent, [1, 0]);
    }

    /// A question over a dialog gives the focus back to the button that opened it, and a new opening does not start on the old one.
    #[test]
    fn the_focus_returns_to_the_dialog_under_the_one_that_closed() {
        let ctx = egui::Context::default();
        let mut ids = [egui::Id::NULL; 2];
        let mut frame = |events, under: bool, over: bool| {
            run(&ctx, events, |ui| {
                if under {
                    Dialog::new("a", "A").actions().show(ui, |ui, dlg| {
                        dlg.body(ui, |ui, _| ids = [ui.button("one").id, ui.button("two").id]);
                    });
                }
                if over {
                    Dialog::new("b", "B").actions().show(ui, |ui, dlg| dlg.footer(ui, |ui| { crate::kit::primary(ui, "Go", true); }));
                }
            });
            (ids, ctx.memory(|m| m.focused()))
        };
        (0..3).for_each(|_| { frame(vec![], true, false); });
        let two = (0..5).find_map(|_| Some(frame(key(egui::Key::Tab), true, false)).filter(|(ids, f)| *f == Some(ids[1]))).expect("Tab reaches it").1;
        (0..3).for_each(|_| { frame(vec![], true, true); });
        assert_ne!(frame(key(egui::Key::Tab), true, true).1, two, "the question has the keyboard");
        (0..4).for_each(|_| { frame(vec![], true, false); });
        assert_eq!(frame(vec![], true, false).1, two);
        (0..3).for_each(|_| { frame(vec![], false, false); });
        assert_eq!((0..4).map(|_| frame(vec![], true, false).1).last(), Some(None), "a new opening");
    }
}
