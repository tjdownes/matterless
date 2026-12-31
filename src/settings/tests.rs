// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

#[test]
fn latex_is_on_unless_the_config_says_off() {
    // 0.5.0 knew no such switch; development builds after it wrote it in every file, `false` unless it was turned on.
    // A damaged value is no choice, so it is the default: on
    let v050 = r#"{"theme":"Light","sound":true}"#;
    for (file, on) in [("{}", true), (v050, true), (r#"{"show_latex":null}"#, true), (r#"{"show_latex":"false"}"#, true), (r#"{"show_latex":false}"#, false), (r#"{"show_latex":true}"#, true)] {
        let s: Settings = serde_json::from_str(file).unwrap();
        let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(s.latex_on() == on && again == s, "{file}");
    }
}

#[test]
fn an_old_config_without_the_formatting_bar_loads_with_it_off() {
    let s: Settings = serde_json::from_str(r#"{"fold_mask": 3}"#).unwrap();
    assert!(!s.format_bar);
    assert_eq!(s.fold_mask, 3);
    assert!(!serde_json::from_str::<Settings>("{}").unwrap().format_bar);
    assert!(!serde_json::from_str::<Settings>(r#"{"format_bar": "odd"}"#).unwrap().format_bar, "a wrong type falls back to off");
}

use super::*;

/// Every switch of the Settings pages, pressed as a screen reader does: only the field it names changes (or, for the account's
/// notification settings, only that key is sent), and it changes back.
#[test]
fn each_settings_switch_changes_its_own_field_only() {
    use egui::accesskit::{Action, ActionRequest, NodeId, Role, Toggled, TreeId};
    let me: crate::api::Me = serde_json::from_value(serde_json::json!({"id": "u", "username": "me"})).unwrap();
    let start = Settings { tray: true, server_categories: Some(true), show_latex: Some(true), ..Default::default() }; // (the row under the tray's is greyed out without; a choice never made is not "on")
    let frame = |ctx: &egui::Context, s: &mut Settings, tab: Tab, press: Option<NodeId>| {
        ctx.enable_accesskit();
        let events = press.map(|target_node| egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node, data: None })).into_iter().collect();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))), events, ..Default::default() };
        let (mut o, mut tab) = (Outcome::default(), tab);
        let mut out = ctx.run_ui(input, |ui| o = show(ui, s, &mut tab, &Account { me: Some(&me), saving: false, no_push: false, no_email: false }));
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        let switches: Vec<(NodeId, String, bool)> = nodes.iter().filter(|(_, n)| n.role() == Role::Switch && !n.is_disabled()).map(|(id, n)| (*id, n.label().unwrap_or_default().to_string(), n.toggled() == Some(Toggled::True))).collect();
        (o, switches)
    };
    let json = |s: &Settings| serde_json::to_value(s).unwrap().as_object().unwrap().clone();
    let mut found = vec![];
    for (tab, _) in TABS {
        let ctx = egui::Context::default();
        let mut s = start.clone();
        let switches = (0..3).map(|_| frame(&ctx, &mut s, tab, None).1).last().unwrap();
        for (id, label, on) in switches {
            let (o, _) = frame(&ctx, &mut s, tab, Some(id));
            let (old, new) = (json(&start), json(&s));
            let mut changed: Vec<String> = new.iter().filter(|(k, v)| old[*k] != **v).map(|(k, _)| k.clone()).collect();
            assert_eq!(o.changed, !changed.is_empty(), "{label}");
            changed.extend(o.notify.map(|(k, v)| {
                assert!(v == (!on).to_string() || k == "timezone" && crate::dates::zone(&v).is_some(), "{label}: {v}");
                format!("account {k}")
            }));
            assert_eq!(changed.len(), 1, "{label}: {changed:?}");
            if o.changed {
                let (_, now) = frame(&ctx, &mut s, tab, None);
                assert!(now.iter().any(|(i, _, now)| *i == id && *now != on), "{label} shows its new state");
                frame(&ctx, &mut s, tab, Some(id));
                assert_eq!(json(&s), old, "{label} turns back");
            }
            found.push((label, changed.remove(0)));
        }
    }
    let want = [
        ("Use my Mattermost theme", "account_theme"),
        ("Set the time zone automatically (account)", "account timezone"),
        ("Follow the system text size", "ignore_system_text"),
        ("Website link previews (account)", "hide_link_previews"),
        ("Show pictures that messages link to (account)", "hide_inline_images"),
        ("Show LaTeX formulas (experimental)", "show_latex"),
        ("Show join and leave messages (account)", "hide_join_leave"),
        ("Play animations", "still_images"),
        ("Reduce motion", "reduce_motion"),
        ("Show the time on every message", "always_timestamps"),
        ("Group unread channels separately (account)", "ungroup_unreads"),
        ("Show profile pictures and icons in the sidebar", "plain_sidebar"),
        ("Show text labels on the top buttons", "top_labels"),
        ("Use my server's sidebar categories", "server_categories"),
        ("Play a sound", "sound"),
        ("My first name triggers a mention", "account first_name"),
        ("@channel, @all and @here trigger a mention", "account channel"),
        ("Email notifications", "account email"),
        ("Load link pictures straight from their sites when my server has no image proxy", "ask_before_direct_pictures"),
        ("Ask X for previews of its links", "no_social_previews"),
        ("Show the admin console preview", "show_admin_preview"),
        ("Keep drafts between runs", "forget_drafts"),
        ("Keep recent searches between runs", "forget_searches"),
        ("Keep recent messages on this computer for reading offline", "offline_copy"),
        ("Sync drafts with the server (account)", "local_drafts_only"),
        ("Check for updates", "no_update_check"),
        (if cfg!(target_os = "macos") { "Show an icon in the menu bar" } else { "Show an icon in the tray" }, "tray"),
        ("Closing the window keeps the app running there", "close_to_tray"),
        ("Start at login", "start_at_login"),
        ("Check spelling in message boxes", "no_spell_check"),
    ];
    // two rows depend on the computer: a hidden window (not on Wayland) and a spell checker
    let here = |field: &str| (field != "close_to_tray" || crate::tray::can_hide_windows()) && (field != "no_spell_check" || crate::spell::unavailable().is_none());
    let mut want: Vec<_> = want.iter().filter(|w| here(w.1)).map(|(l, f)| (l.to_string(), f.to_string())).collect();
    found.sort();
    want.sort();
    assert_eq!(found, want);
}

#[test]
fn a_switch_for_a_do_not_setting_turns_it_the_right_way() {
    let (ctx, mut off) = (egui::Context::default(), false);
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    let mut frame = |events| {
        let mut changed = false;
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| changed |= switch_not(ui, "Play animations", "", &mut off)).textures_delta.clear();
        (changed, off)
    };
    assert_eq!(frame(vec![key(egui::Key::Tab)]), (false, false));
    assert_eq!(frame(vec![key(egui::Key::Space)]), (true, true));
    assert_eq!(frame(vec![]), (false, true));
    assert_eq!(frame(vec![key(egui::Key::Space)]), (true, false));
}

#[test]
fn the_wait_for_midnight_follows_the_clock_change() {
    // the day Paris puts its clocks back is 25 hours long
    let now = "2026-10-25T00:30[Europe/Paris]".parse().unwrap();
    assert_eq!(until_midnight(&now).as_secs(), 24 * 3600 + 1800 + 1);
}

#[test]
fn day_labels_and_full_dates() {
    let d = |y, m, day| jiff::civil::date(y, m, day);
    let today = d(2026, 1, 1);
    assert_eq!(day_label(today, today), "Today");
    assert_eq!(day_label(d(2025, 12, 31), today), "Yesterday");
    assert_eq!(day_label(d(2025, 12, 30), today), "Tue, Dec 30, 2025");
    assert_eq!(day_label(d(2026, 12, 19), d(2026, 12, 21)), "Sat, Dec 19");
    let t = "2026-12-19T15:05[UTC]".parse().unwrap();
    assert_eq!(full_date(&t, true), "Saturday, December 19, 2026 3:05 PM");
    assert_eq!(full_date(&t, false), "Saturday, December 19, 2026 15:05");
}

#[test]
fn the_window_is_the_same_size_in_every_section() {
    let ctx = egui::Context::default();
    let mut sizes = Vec::new();
    for screen in [egui::vec2(1400.0, 900.0), egui::vec2(500.0, 400.0)] {
        for (t, _) in TABS {
            let mut s = Settings::default();
            let mut tab = t;
            let mut got = egui::Vec2::ZERO;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    got = show(ui, &mut s, &mut tab, &Account { me: None, saving: false, no_push: true, no_email: false }).size;
                });
                out.textures_delta.clear();
            }
            sizes.push((screen, got));
        }
    }
    for (screen, got) in &sizes {
        let want = window_size(*screen);
        assert!(got.x >= want.x && got.y >= want.y && got.x - want.x < 12.0 && got.y - want.y < 12.0, "size on {screen:?}: {got:?}"); // only item spacing on top
        assert_eq!(*got, sizes.iter().find(|(sc, _)| sc == screen).unwrap().1, "same in every section on {screen:?}");
    }
    assert_eq!(window_size(egui::vec2(1400.0, 900.0)), WINDOW);
    assert!(window_size(egui::vec2(100.0, 100.0)).x >= 420.0); // never collapses
}

/// Every section is a named button on the rail, and Up and Down walk along all of them.
#[test]
fn up_and_down_walk_the_named_sections_of_the_rail() {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    let (ctx, mut s, mut tab) = (egui::Context::default(), Settings::default(), Tab::Display);
    ctx.enable_accesskit();
    let mut frame = |tab: &mut Tab, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| drop(show(ui, &mut s, tab, &Account { me: None, saving: false, no_push: true, no_email: true })));
        out.textures_delta.clear();
        out.platform_output.accesskit_update.unwrap().nodes
    };
    frame(&mut tab, vec![]);
    let nodes = frame(&mut tab, vec![]);
    let ids: Vec<_> = TABS.iter().map(|(_, name)| nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::Tab && n.label() == Some(*name)).expect("named").0).collect();
    frame(&mut tab, vec![egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: ids[0], data: None })]);
    let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    for (step, k) in TABS.iter().skip(1).map(|t| (t.0, egui::Key::ArrowDown)).chain(TABS.iter().rev().skip(1).map(|t| (t.0, egui::Key::ArrowUp))) {
        frame(&mut tab, vec![]); // the node asks for the arrows once it has had the focus for a frame
        frame(&mut tab, vec![key(k)]);
        frame(&mut tab, vec![]);
        assert!(tab == step, "{k:?}");
    }
}

#[test]
fn code_fence_decides_where_enter_sends() {
    assert!(!in_code_fence("hello"));
    assert!(in_code_fence("look\n```rust\nfn a() {}"));
    assert!(!in_code_fence("```\nx\n```\ndone"));
    assert!(!in_code_fence("a ``` b")); // not at the start of a line
    assert!(!in_code_fence("```x``` and more")); // one line
    assert!(in_code_fence("~~~\ncode")); // tilde fences
    assert!(in_code_fence("````\n```\ncode")); // a shorter fence inside does not close it
    assert!(!in_code_fence("    ```\ncode")); // indented code, not a fence
    assert!(!in_code_fence("~~~\ncode\n~~~~")); // closed by at least as many
}

#[test]
fn follow_system_hands_the_choice_to_egui() {
    assert_eq!(Theme::System.preference(), egui::ThemePreference::System); // never forced, so an OS change is seen
    assert_eq!(Theme::Dark.preference(), egui::ThemePreference::Dark);
    assert_eq!(Theme::Light.preference(), egui::ThemePreference::Light);
    assert_eq!(Theme::Indigo.preference(), egui::ThemePreference::Dark);
    assert_eq!(Theme::Denim.preference(), egui::ThemePreference::Light);
    assert_eq!(Theme::Onyx.preference(), egui::ThemePreference::Dark);
}

#[test]
fn a_presets_sidebar_colours_end_with_the_sidebar() {
    set_scheme(Theme::Denim.scheme(true));
    egui::__run_test_ui(|ui| {
        let before = ui.visuals().clone();
        sidebar_colors(ui, |ui| {
            assert_eq!(pal(), DENIM_SIDE);
            assert_eq!(ui.visuals().panel_fill, DENIM_SIDE.panel);
        });
        assert_eq!(pal(), MM_LIGHT);
        assert!(*ui.visuals() == before);
    });
    set_light(false);
}

#[test]
fn clock_formats() {
    let t = |h, m| jiff::civil::time(h, m, 0, 0);
    assert_eq!(format_time(t(15, 5), true), "3:05 PM");
    assert_eq!(format_time(t(0, 7), true), "12:07 AM");
    assert_eq!(format_time(t(12, 0), true), "12:00 PM");
    assert_eq!(format_time(t(15, 5), false), "15:05");
    assert_eq!(format_time(t(0, 7), false), "00:07");
}

#[test]
fn list_dates_follow_the_clock() {
    let t = "2026-12-19T15:05[UTC]".parse().unwrap();
    assert_eq!(format_date_time(&t, false, true), "Dec 19, 2026 15:05");
    assert_eq!(format_date_time(&t, true, false), "Dec 19 3:05 PM");
}

#[test]
fn clock_follows_locale() {
    assert!(locale_prefers_12h("en_US.UTF-8"));
    assert!(locale_prefers_12h("")); // unknown: the old behavior
    assert!(locale_prefers_12h("en_US@posix") && locale_prefers_12h("es_MX.UTF-8") && locale_prefers_12h("ko_KR") && locale_prefers_12h("C"));
    assert!(!locale_prefers_12h("arn_CL") && !locale_prefers_12h("hil_PH") && !locale_prefers_12h("kok_IN") && !locale_prefers_12h("es_ES") && !locale_prefers_12h("enm_GB"));
    for twelve in ["en_SG", "en_HK", "en_PK", "es_CO", "el_GR", "bn_BD", "bn_IN", "ta_IN", "ur_PK", "ar_EG", "ar_SA", "ar_DZ", "ar_TN", "ar"] {
        assert!(locale_prefers_12h(twelve), "{twelve}");
    }
    for not in ["en_IE", "en_ZA", "ta_LK", "ar_MA.UTF-8", "ar_IL", "ar_KM"] {
        assert!(!locale_prefers_12h(not), "{not}");
    }
    assert!(!locale_prefers_12h("de_DE.UTF-8"));
    assert!(!locale_prefers_12h("en_GB.UTF-8"));
    let s = |clock| Settings { clock, ..Default::default() };
    assert!(s(Clock::H12).is_12h("de_DE"));
    assert!(!s(Clock::H24).is_12h("en_US"));
    assert!(!s(Clock::System).is_12h("fr_FR.UTF-8"));
}

#[test]
fn locale_variable_precedence() {
    let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    assert_eq!(lang_from(env(&[("LANG", "de_DE"), ("LC_TIME", "en_US"), ("LC_ALL", "fr_FR")])), "fr_FR");
    assert_eq!(lang_from(env(&[("LANG", "de_DE"), ("LC_TIME", "en_US")])), "en_US");
    assert_eq!(lang_from(env(&[("LANG", "de_DE"), ("LC_ALL", "")])), "de_DE"); // empty counts as unset
    assert_eq!(lang_from(env(&[])), "");
}

#[test]
fn unknown_values_from_a_newer_version_do_not_break_the_file() {
    let s: Settings = serde_json::from_str(r#"{"theme":"Sepia","clock":7,"sound":true,"notify":"All"}"#).unwrap();
    assert!(s.theme == Theme::Dark && s.clock == Clock::System && s.sound && s.notify == NotifyMode::All);
}

#[test]
fn pictures_load_without_a_click_only_from_exactly_the_listed_hosts() {
    assert!(!picture_host("https://img.example.com/a.png"), "none by default");
    let (hosts, bad) = picture_hosts("IMG.Example.com, img.example.com; b\u{fc}cher.example https://x.example/ a.example:8443 *.example.org 10.0.0.1");
    assert_eq!(hosts, ["img.example.com", "xn--bcher-kva.example"]);
    assert_eq!(bad, ["https://x.example/", "a.example:8443", "*.example.org", "10.0.0.1"]);
    assert_eq!(picture_hosts(&(0..99).map(|n| format!("h{n}.example ")).collect::<String>()).0.len(), HOSTS_MAX);
    set_view(&Settings { picture_hosts: hosts.join(", "), ..Default::default() });
    for ok in ["https://img.example.com/a.png", "http://IMG.example.com/", "https://img.example.com:443/a", "https://b\u{fc}cher.example/a"] {
        assert!(picture_host(ok), "{ok}");
    }
    for no in ["https://example.com/a", "https://a.img.example.com/", "https://img.example.com.evil.example/", "https://img.example.com@evil.example/", "https://img.example.com:8443/", "https://img.example.com./", "https://\u{456}mg.example.com/", "ftp://img.example.com/a", ""] {
        assert!(!picture_host(no), "{no}");
    }
    set_view(&Settings::default());
    assert!(!picture_host("https://img.example.com/a.png"));
}

#[test]
fn new_accessibility_settings_default_and_tolerate_junk() {
    let s: Settings = serde_json::from_str(r#"{"text_size":"Huge"}"#).unwrap();
    assert!(s.text_size == TextSize::Default && !s.still_images);
    let s: Settings = serde_json::from_str(r#"{"text_size":"Large","still_images":true}"#).unwrap();
    assert!(s.text_size.zoom() > 1.0 && s.still_images);
    assert!(!Settings::default().top_labels); // icons only unless asked
    assert!(!Settings::default().plain_sidebar); // pictures and icons in the sidebar are on by default
    assert!(!Settings::default().show_admin_preview); // the unfinished console stays hidden unless asked for
    assert!(!Settings::default().ask_before_direct_pictures); // link pictures load by themselves unless the user turns it off
    // one bad value falls back to its own default and leaves the other settings alone
    let s: Settings = serde_json::from_str(r#"{"theme":"Light","sound":true,"ask_before_direct_pictures":"banana"}"#).unwrap();
    assert!(!s.ask_before_direct_pictures && s.sound && s.theme == Theme::Light);
}

#[test]
fn old_and_partial_config_still_loads() {
    let s: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(s, Settings::default());
    let s: Settings = serde_json::from_str(r#"{"theme":"Light","sound":true}"#).unwrap();
    assert!(s.theme == Theme::Light && s.sound && s.notify == NotifyMode::Mentions);
    // the server's sidebar categories: on, unless the file says otherwise
    for (file, on) in [("{}", true), (r#"{"server_categories":null}"#, true), (r#"{"server_categories":false}"#, false), (r#"{"server_categories":true}"#, true)] {
        let s: Settings = serde_json::from_str(file).unwrap();
        let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(s.categories_on() == on && again == s, "{file}");
    }
}

#[test]
fn default_palette_is_the_original_dark() {
    let c = |r, g, b| Color32::from_rgb(r, g, b);
    // every value the app drew with before the palette existed
    for (got, want) in [
        (DARK.ground, c(0x14, 0x16, 0x1a)), (DARK.panel, c(0x1b, 0x1e, 0x24)), (DARK.rail, c(0x0f, 0x11, 0x15)), (DARK.raised, c(0x2a, 0x2f, 0x39)),
        (DARK.border, c(0x2d, 0x32, 0x3c)), (DARK.border_strong, c(0x3a, 0x40, 0x4c)), (DARK.text, c(0xe6, 0xe8, 0xec)), (DARK.body, c(0xd5, 0xd9, 0xe0)),
        (DARK.muted, c(0x9a, 0xa1, 0xad)), (DARK.faint, c(0x93, 0x9a, 0xa7)), (DARK.accent, c(0x3f, 0xd0, 0xb4)), (DARK.on_accent, c(0x06, 0x24, 0x1e)),
        (DARK.danger, c(0xe5, 0x73, 0x73)), (DARK.error, c(0xff, 0x8f, 0x8f)), (DARK.error_soft, c(0xe0, 0x6c, 0x6c)),
        (DARK.warn_bg, c(0x3a, 0x2f, 0x12)), (DARK.warn_border, c(0x5c, 0x4a, 0x1c)), (DARK.warn_text, c(0xff, 0xd5, 0x8a)),
        (DARK.strong, Color32::WHITE), (DARK.online, c(0x4c, 0xc3, 0x6b)), (DARK.away, c(0xe0, 0xa8, 0x3a)), (DARK.busy, c(0xe0, 0x5a, 0x5a)),
    ] {
        assert_eq!(got, want);
    }
    for (got, want) in [
        (LIGHT.ground, c(0xf6, 0xf7, 0xf9)), (LIGHT.panel, Color32::WHITE), (LIGHT.rail, c(0xe6, 0xe9, 0xee)), (LIGHT.raised, c(0xe3, 0xe6, 0xec)),
        (LIGHT.border, c(0xd5, 0xd9, 0xe0)), (LIGHT.border_strong, c(0xc2, 0xc7, 0xd0)), (LIGHT.text, c(0x1b, 0x1e, 0x24)), (LIGHT.body, c(0x2b, 0x30, 0x38)),
        (LIGHT.muted, c(0x55, 0x5d, 0x6a)), (LIGHT.faint, c(0x5b, 0x62, 0x6f)), (LIGHT.accent, c(0x08, 0x72, 0x60)), (LIGHT.on_accent, Color32::WHITE),
        (LIGHT.danger, c(0xc6, 0x28, 0x28)), (LIGHT.error, c(0xb3, 0x26, 0x1e)), (LIGHT.error_soft, c(0xb3, 0x26, 0x1e)),
        (LIGHT.warn_bg, c(0xff, 0xf4, 0xd6)), (LIGHT.warn_border, c(0xe8, 0xcf, 0x8a)), (LIGHT.warn_text, c(0x6b, 0x4e, 0x00)),
        (LIGHT.strong, Color32::BLACK), (LIGHT.online, c(0x1e, 0x8e, 0x3e)), (LIGHT.away, c(0x9a, 0x62, 0x00)), (LIGHT.busy, c(0xc6, 0x28, 0x28)),
        (DARK.badge_bg, c(0xc0, 0x39, 0x2b)), (DARK.on_badge, Color32::WHITE), (LIGHT.badge_bg, c(0xc0, 0x39, 0x2b)), (LIGHT.on_badge, Color32::WHITE),
    ] {
        assert_eq!(got, want);
    }
    for (theme, light, p) in [(Theme::Dark, false, DARK), (Theme::Light, true, LIGHT), (Theme::System, false, DARK), (Theme::System, true, LIGHT)] {
        let s = Settings { theme, ..Default::default() }.scheme(light);
        assert!(s.main == p && s.side == p && s.link.is_none() && s.side_light == light, "{theme:?}");
    }
    assert_eq!(visuals(false).panel_fill, DARK.ground);
    assert_eq!(visuals(true).panel_fill, LIGHT.ground);
}
