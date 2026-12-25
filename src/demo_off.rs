// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! In place of `demo.rs` in a build without the `demo` feature: a run that cannot exist, so all code for it is left out.

pub enum Run {}

impl Run {
    pub fn from_env() -> Option<Run> {
        None
    }

    pub fn window_size(&self) -> Option<(f32, f32)> {
        match *self {}
    }
}

impl crate::App {
    pub(crate) fn demo_start(&mut self, _: std::sync::mpsc::SyncSender<crate::proto::Evt>) {}

    pub(crate) fn demo_opens(&self, _: &str) -> bool {
        false
    }

    pub(crate) fn demo_tick(&mut self, _: &eframe::egui::Context) -> bool {
        false
    }
}
