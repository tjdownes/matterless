// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The one frame every dialog is drawn in (docs/design/design-system.md): a header with the title and the close icon, a body that
//! scrolls (or, in a fixed size, is exactly the area left) and an optional pinned footer with the actions.
//! Modal guards (`*_modal()`) stay state based, so a dialog needs no registration here.

use crate::icons::{self, Icon};
use crate::kit::sp;
use crate::settings::pal;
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

/// A fixed-height footer: 12 above and below a 32 high button.
const FOOT_H: f32 = 56.0;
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
}

/// What a dialog frame reports: it was closed (close button, Esc or, unless kept, a click outside), and where its content is.
#[derive(Clone, Copy)]
pub struct Outcome {
    pub close: bool,
    pub rect: egui::Rect,
}

impl<'a> Dialog<'a> {
    pub fn new(id: &'static str, title: &'a str) -> Self {
        Self { id, title, subtitle: "", size: Size::Small, height: None, keep_on_backdrop: false, actions: false, width: None }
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
    /// A click outside does not close it (it holds edits that would be lost). Esc and the close button still do.
    pub fn keep_on_backdrop(mut self) -> Self {
        self.keep_on_backdrop = true;
        self
    }

    /// The dialog has a footer with actions (`Parts::footer`).
    pub fn actions(mut self) -> Self {
        self.actions = true;
        self
    }

    /// Draws the frame and calls `content` with the parts: `d.body(ui, ..)` and, with `.actions()`, `d.footer(ui, ..)`, in that order.
    /// The two parts are separate closures so that both can use the dialog's state.
    pub fn show(self, host: &egui::Ui, content: impl FnOnce(&mut egui::Ui, &Parts)) -> Outcome {
        let p = pal();
        let ctx = host.ctx();
        // sized in the units of the default text size, so that the Text size setting does not change a dialog
        let zoom = ctx.zoom_factor().max(0.5);
        let screen = ctx.content_rect().size();
        let want = self.size.dims();
        let size = fit(vec2(self.width.unwrap_or(want.x), if want.y > 0.0 { want.y } else { self.height.unwrap_or(0.0) }), screen * zoom) / zoom;
        let max_h = (screen.y * zoom - SCREEN_GAP).max(MIN_H) / zoom;
        let mut close = false;
        let mut got = egui::Rect::NOTHING;
        let resp = crate::motion::modal(ctx, host.make_persistent_id(self.id))
            .frame(egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.border)).corner_radius(12).shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: egui::Color32::from_black_alpha(90) }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0); // the chrome sits flush; the body and footer set their own gaps
                ui.set_width(size.x);
                let head_w = size.x - sp::S4 - sp::S3;
                let head = egui::Frame::new().inner_margin(Margin { left: sp::S4 as i8, right: sp::S3 as i8, top: sp::S3 as i8, bottom: sp::S3 as i8 }).show(ui, |ui| {
                    ui.set_width(head_w);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(head_w - 28.0 - sp::S2);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(egui::Label::new(RichText::new(self.title).size(crate::kit::TITLE).strong().color(p.text)).wrap());
                            if !self.subtitle.is_empty() {
                                ui.add(egui::Label::new(crate::kit::caption(self.subtitle)).wrap());
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close |= icons::action(ui, Icon::Close, "Close", "Close (Esc)").clicked());
                    });
                });
                crate::kit::rule(ui, size.x);
                let foot_h = if self.actions { FOOT_H + 1.0 } else { 0.0 };
                let fixed = size.y > 0.0;
                let body_h = if fixed { size.y - head.response.rect.height() - foot_h - 1.0 } else { max_h - head.response.rect.height() - foot_h - 1.0 };
                content(ui, &Parts { id: self.id, open: opening(ctx, self.id), width: size.x, body_h, fixed });
                got = ui.min_rect();
            });
        resp.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Dialog, true, self.title));
        let esc = resp.is_top_modal && !resp.any_popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        close |= esc || (resp.backdrop_response.clicked() && !self.keep_on_backdrop);
        Outcome { close, rect: got }
    }
}

/// How many times the dialog `id` has been opened: it goes up when a frame passed without it being drawn.
fn opening(ctx: &egui::Context, id: &str) -> u64 {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with::<(u64, u64)>(egui::Id::NULL.with(("dialog-opened", id)), || (pass, 0));
        if pass > e.0 + 1 {
            e.1 += 1;
        }
        e.0 = pass;
        e.1
    })
}

/// The measurements `Dialog::show` hands to its content.
pub struct Parts {
    id: &'static str,
    /// Counts the times this dialog was opened, so a shared id starts at the top each time.
    open: u64,
    width: f32,
    body_h: f32,
    fixed: bool,
}

impl Parts {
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
            let top = egui::Frame::new().inner_margin(Margin { left: sp::S4 as i8, right: sp::S4 as i8, top: sp::S4 as i8, bottom: 0 });
            egui::ScrollArea::vertical().id_salt((self.id, "body", self.open)).max_height(self.body_h - sp::S4).auto_shrink([false, true]).show(ui, |ui| {
                top.show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(sp::S2, sp::S2);
                    ui.set_width(area.x);
                    add(ui, area);
                });
            });
            ui.add_space(sp::S4);
        }
    }

    /// The pinned footer; it draws right to left, so add the primary action first, then Cancel.
    pub fn footer(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
        crate::kit::rule(ui, self.width);
        let (rect, _) = ui.allocate_exact_size(vec2(self.width, FOOT_H), egui::Sense::hover());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(sp::S4, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = sp::S2;
        add(&mut child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
