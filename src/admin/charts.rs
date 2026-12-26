// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The daily bar charts of the Statistics pages (spec 060, bead mtl-b37.24). The answers of `GET /analytics/old` (`post_counts_day`,
//! `user_counts_with_posts_day`, `bot_post_counts_day`: rows of `{name: "2026-12-24", value}`, newest first, days without any left out;
//! checked in `app/analytics.go` and `sqlstore/post_store.go`) are turned into one number per day when they arrive: a frame draws at most
//! `DAYS_MAX` bars per chart.
use crate::kit;
use crate::settings::pal;
use eframe::egui::{self, Align2, FontId, RichText, pos2, vec2};
use jiff::civil::Date;
use serde_json::Value;
use std::collections::BTreeMap;

/// The server sends the 32 days up to yesterday.
const DAYS_MAX: usize = 32;
/// The charts: (title, the analytics name).
pub const KINDS: [(&str, &str); 3] = [("Posts per day", "post_counts_day"), ("People who posted, per day", "user_counts_with_posts_day"), ("Posts by bots, per day", "bot_post_counts_day")];

const WIDTH: f32 = 640.0;
const BARS_H: f32 = 90.0;
/// The line above the bars (the highest number) and the one below (the first and last day).
const TEXT_H: f32 = 18.0;

pub struct Chart {
    title: &'static str,
    /// Every day from the first to the last with its number; `Err`: why there is none.
    days: Result<Vec<(Date, u64)>, String>,
    max: u64,
    /// What the bars say, in words.
    summary: String,
}

/// `last`, the day before it, and so on.
fn back(last: Date) -> impl Iterator<Item = Date> {
    std::iter::successors(Some(last), |d| d.yesterday().ok())
}

fn days(rows: &Value) -> Result<Vec<(Date, u64)>, String> {
    let rows = rows.as_array().ok_or("unexpected answer")?;
    // a server with more users than `AnalyticsSettings.MaxUsersForStatistics` answers one row without a day
    if rows.iter().any(|r| r["name"] == "" && r["value"] == -1.0) {
        return Err("the server has too many users to count this".into());
    }
    let day = |r: &Value| {
        let n = r["value"].as_f64().filter(|n| *n >= 0.0)?;
        Some((Date::strptime("%Y-%m-%d", r["name"].as_str()?).ok()?, n as u64))
    };
    let got: BTreeMap<Date, u64> = rows.iter().take(DAYS_MAX).filter_map(day).collect();
    let (Some((&first, _)), Some((&last, _))) = (got.first_key_value(), got.last_key_value()) else { return Ok(Vec::new()) };
    let mut all: Vec<_> = back(last).take(DAYS_MAX).take_while(|d| *d >= first).map(|d| (d, got.get(&d).copied().unwrap_or(0))).collect();
    all.reverse();
    Ok(all)
}

impl Chart {
    pub fn new(title: &'static str, answer: Result<Value, String>) -> Chart {
        let days = answer.and_then(|v| days(&v));
        let most = days.iter().flatten().max_by_key(|d| d.1);
        let total = days.iter().flatten().fold(0u64, |n, d| n.saturating_add(d.1));
        let summary = most.map_or(String::new(), |(day, n)| format!("{} days up to {}. Most: {n} on {day}. Average: {}.", days.iter().flatten().count(), days.iter().flatten().last().map_or(String::new(), |d| d.0.to_string()), total / days.iter().flatten().count().max(1) as u64));
        Chart { title, max: most.map_or(0, |d| d.1), summary, days }
    }

    pub fn show(&self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label(RichText::new(self.title).strong().color(pal().text));
        let days = match &self.days {
            Ok(d) if d.is_empty() => {
                ui.label(kit::muted("None in the last month."));
                return;
            }
            Ok(d) => d,
            Err(why) => {
                ui.label(kit::muted(&format!("Not available ({why})")));
                return;
            }
        };
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width().min(WIDTH), BARS_H + 2.0 * TEXT_H), egui::Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{}: {}", self.title, self.summary)));
        let (top, base, step) = (rect.top() + TEXT_H, rect.bottom() - TEXT_H, rect.width() / days.len() as f32);
        let at = r.hover_pos().map(|p| (((p.x - rect.left()) / step) as usize).min(days.len() - 1));
        let paint = ui.painter();
        for y in [top, base] {
            paint.hline(rect.x_range(), y, egui::Stroke::new(1.0, pal().border));
        }
        for (i, (_, n)) in days.iter().enumerate().filter(|(_, d)| d.1 > 0) {
            let h = (BARS_H * (*n as f64 / self.max as f64) as f32).max(1.0);
            let (w, mid) = ((step - 2.0).clamp(1.0, 24.0), rect.left() + step * (i as f32 + 0.5));
            let bar = egui::Rect::from_min_max(pos2(mid - w / 2.0, base - h), pos2(mid + w / 2.0, base));
            let round = (w / 2.0).min(4.0).min(h) as u8;
            paint.rect_filled(bar, egui::CornerRadius { nw: round, ne: round, sw: 0, se: 0 }, if at == Some(i) { pal().text } else { pal().accent });
        }
        let text = |at: egui::Pos2, align: Align2, s: String| {
            paint.text(at, align, s, FontId::proportional(12.0), pal().muted);
        };
        text(rect.left_top(), Align2::LEFT_TOP, self.max.to_string());
        text(rect.left_bottom(), Align2::LEFT_BOTTOM, days[0].0.to_string());
        if days.len() > 1 {
            text(rect.right_bottom(), Align2::RIGHT_BOTTOM, days[days.len() - 1].0.to_string());
        }
        if let Some(i) = at {
            r.on_hover_text_at_pointer(format!("{}: {}", days[i].0, days[i].1));
        }
        ui.add(egui::Label::new(kit::caption(&self.summary)).wrap());
        let r = egui::CollapsingHeader::new("Numbers").id_salt(self.title).show(ui, |ui| {
            egui::Grid::new(self.title).num_columns(2).spacing([16.0, 2.0]).show(ui, |ui| {
                for (day, n) in days.iter().rev() {
                    ui.label(day.to_string());
                    ui.label(n.to_string());
                    ui.end_row();
                }
            });
        });
        crate::a11y::name_with(&r.header_response, || format!("Numbers, {}", self.title));
    }
}

/// Demo mode's answers.
pub fn demo() -> Vec<Chart> {
    let last = jiff::civil::date(2026, 12, 23);
    let rows = |scale: u64| back(last).take(30).enumerate().filter(|(i, _)| i % 7 != 4).map(|(i, d)| serde_json::json!({"name": d.to_string(), "value": (i as u64 * 37 % 23 + 9) * scale})).collect();
    KINDS.iter().zip([24, 1, 3]).map(|(k, scale)| Chart::new(k.0, Ok(rows(scale)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn day(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn missing_days_count_as_none_and_hostile_rows_are_skipped() {
        let c = Chart::new("t", Ok(json!([{"name": "2026-12-03", "value": 4}, {"name": "2026-12-01", "value": 2.0}, {"name": "x\u{202e}", "value": 9}, {"name": "2026-12-02", "value": -5}, 7])));
        assert_eq!(c.days, Ok(vec![(day("2026-12-01"), 2), (day("2026-12-02"), 0), (day("2026-12-03"), 4)]));
        assert_eq!((c.max, c.summary.as_str()), (4, "3 days up to 2026-12-03. Most: 4 on 2026-12-03. Average: 2."));
        // two days a thousand years apart are not a thousand years of bars
        assert_eq!(days(&json!([{"name": "2026-12-03", "value": 1}, {"name": "1026-12-03", "value": 1}])).unwrap().len(), DAYS_MAX);
        assert!(days(&json!([{"name": "", "value": -1}])).is_err() && days(&Value::Null).is_err());
        assert_eq!(days(&json!([])), Ok(vec![]));
    }

    #[test]
    fn every_kind_of_chart_draws() {
        let ctx = egui::Context::default();
        let odd = [json!([]), Value::Null, json!([{"name": "2026-12-03", "value": 0}]), json!([{"name": "2026-12-03", "value": 1e300}])];
        for c in demo().into_iter().chain(odd.map(|v| Chart::new("odd", Ok(v)))) {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| c.show(ui));
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
    }
}
