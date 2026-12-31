// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

#[test]
fn a_team_window_counts_as_another_window() {
    let mut app = crate::demo::app(&egui::Context::default(), "main");
    assert!(!app.any_modal());
    app.open_team_dlg(String::new(), String::new(), Kind::Create(Create::default()), None);
    assert!(app.any_modal() && app.other_windows(), "or another window could open over it");
}

#[test]
fn slugs_are_lowercase_ascii_with_single_hyphens() {
    assert_eq!(slugify("My Team!"), "my-team");
    assert_eq!(slugify("  --Rock & Roll--  "), "rock-roll");
    assert_eq!(slugify("Équipe_42"), "equipe-42");
    assert_eq!(slugify("日本"), "");
    assert_eq!(slugify(&"a".repeat(100)).len(), 64);
}

#[test]
fn url_names_are_checked_and_reserved_ones_refused() {
    assert_eq!(slug_error("my-team"), None);
    assert!(slug_error("a").is_some());
    assert!(slug_error(&"a".repeat(65)).is_some());
    assert!(slug_error("My-Team").is_some());
    assert!(slug_error("a_b").is_some());
    assert!(slug_error("-ab").is_some());
    assert!(slug_error("ab-").is_some());
    assert!(slug_error("admin").is_some());
    assert!(slug_error("api").is_some());
}

#[test]
fn creating_a_team_builds_the_body_or_says_why_not() {
    assert_eq!(create_body(" Lab ", "lab", true).unwrap(), json!({"display_name": "Lab", "name": "lab", "type": "O"}));
    assert_eq!(create_body("Lab", "lab", false).unwrap()["type"], "I");
    assert!(create_body("  ", "lab", true).is_err());
    assert!(create_body(&"x".repeat(65), "lab", true).is_err());
    assert!(create_body("Lab", "login", true).is_err());
}

#[test]
fn addresses_are_split_checked_deduped_and_capped() {
    let p = parse_emails("a@b.co, A@B.co;c@d.org\n e@f.io");
    assert_eq!(p.ok, ["a@b.co", "c@d.org", "e@f.io"]);
    assert!(p.bad.is_empty() && !p.over);
    let p = parse_emails("nope, x@y, @z.com, ok@ok.com, a b@c.com");
    assert_eq!(p.ok, ["ok@ok.com", "b@c.com"], "a space splits \"a b@c.com\" into a bad piece and a good one");
    assert_eq!(p.bad.len(), 3, "only the first few bad pieces are kept for the message");
    let many: String = (0..30).map(|i| format!("u{i}@x.com ")).collect();
    let p = parse_emails(&many);
    assert_eq!((p.ok.len(), p.over), (MAX_INVITES, true));
    assert!(emails_problem(&p).contains("at most 20"));
    assert!(emails_problem(&Emails::default()).contains("at least one"));
    assert_eq!(emails_problem(&parse_emails("a@b.co")), "");
}

#[test]
fn hostile_addresses_are_refused() {
    for bad in ["a@b", "a@@b.co", "a@b..co", "a..b@c.co", ".a@c.co", "a@-b.co", "a@b.c", "a@b.co>", "<a@b.co>", "a\u{0}@b.co", "a@b.co\r\nBcc: x@y.co", "ä@b.co"] {
        assert!(!email_ok(bad), "{bad:?}");
    }
    assert!(!email_ok(&format!("{}@b.co", "a".repeat(65))));
    assert!(!email_ok(&format!("a@{}.co", "b".repeat(64))));
    assert!(email_ok("first.last+tag@sub.example.co.uk"));
    assert_eq!(parse_emails(&"x".repeat(5000)).bad[0].len(), 40, "a huge piece is cut for the message");
}

#[test]
fn invite_errors_name_missing_mail_set_up() {
    assert!(invite_error("500 SMTP connection failed").contains("Copy the invite link"));
    assert!(invite_error("Email invitations are disabled").contains("cannot send email"));
    assert!(invite_error("403 no permission").starts_with("Could not send"));
}

#[test]
fn the_invite_link_is_built_from_a_checked_id() {
    assert_eq!(invite_link("https://chat.example.com/", "abc123").unwrap(), "https://chat.example.com/signup_user_complete/?id=abc123");
    assert_eq!(invite_link("https://x", ""), None);
    assert_eq!(invite_link("https://x", "a/../b"), None);
    assert_eq!(invite_link("", "abc"), None);
}

#[test]
fn domains_are_normalized_or_refused() {
    assert_eq!(parse_domains("Example.com, @example.org example.com").unwrap(), "example.com,example.org");
    assert_eq!(parse_domains("").unwrap(), "");
    assert!(parse_domains("localhost").is_err());
    assert!(parse_domains("a.com, b c@d.com").is_err());
    assert!(parse_domains(&(0..21).map(|i| format!("d{i}.com ")).collect::<String>()).is_err());
}

#[test]
fn a_patch_holds_only_what_changed_and_is_checked() {
    let a = Fields { name: "Lab".into(), desc: "x".into(), open: false, domains: String::new() };
    assert!(patch_body(&a, &a).is_err());
    let mut b = a.clone();
    b.name = " New ".into();
    b.open = true;
    b.domains = "A.com b.org".into();
    assert_eq!(patch_body(&a, &b).unwrap(), json!({"display_name": "New", "allow_open_invite": true, "allowed_domains": "a.com,b.org"}));
    b = a.clone();
    b.desc = "y".repeat(51);
    assert!(patch_body(&a, &b).is_err());
    b = a.clone();
    b.name = " ".into();
    assert!(patch_body(&a, &b).is_err());
    b = a.clone();
    b.domains = "nonsense".into();
    assert!(patch_body(&a, &b).is_err());
    let old = Fields { desc: "z".repeat(80), ..a.clone() };
    let mut c = old.clone();
    c.open = true;
    assert_eq!(patch_body(&old, &c).unwrap(), json!({"allow_open_invite": true}), "an old long description is not rewritten");
}

#[test]
fn admin_entries_are_for_team_admins_and_system_admins() {
    let member = |roles: &str, scheme: bool| json!({"roles": roles, "scheme_admin": scheme});
    assert!(is_admin(&member("team_user team_admin", false), &Value::Null));
    assert!(is_admin(&member("team_user", true), &Value::Null));
    assert!(!is_admin(&member("team_user", false), &json!({"roles": "system_user"})));
    assert!(is_admin(&member("team_user", false), &json!({"roles": "system_user system_admin"})));
    assert!(!is_admin(&member("team_admin_not", false), &Value::Null), "whole words only");
}

#[test]
fn requests_are_built_from_checked_ids() {
    let (m, p, b) = http("t1", &TeamReq::Invite(vec!["a@b.co".into()])).unwrap();
    assert_eq!((m, p.as_str(), b), ("POST", "/teams/t1/invite/email", Some(json!(["a@b.co"]))));
    assert_eq!(http("t1", &TeamReq::Regenerate).unwrap().1, "/teams/t1/regenerate_invite_id");
    let (m, p, b) = http("t1", &TeamReq::SetAdmin { user: "u1".into(), admin: true }).unwrap();
    assert_eq!((m, p.as_str(), b), ("PUT", "/teams/t1/members/u1/schemeRoles", Some(json!({"scheme_admin": true, "scheme_user": true}))));
    assert_eq!(http("t1", &TeamReq::Remove { user: "u1".into() }).unwrap(), ("DELETE", "/teams/t1/members/u1".into(), None));
    let (m, p, b) = http("t1", &TeamReq::AddPeople(vec!["u1".into(), "u2".into()])).unwrap();
    assert_eq!((m, p.as_str(), b), ("POST", "/teams/t1/members/batch?graceful=true", Some(json!([{"team_id": "t1", "user_id": "u1"}, {"team_id": "t1", "user_id": "u2"}]))));
    assert!(http("t1", &TeamReq::AddPeople(vec!["../u".into()])).is_err());
    assert_eq!(http("t1", &TeamReq::FindPeople { term: "ann".into() }).unwrap().2.unwrap()["not_in_team_id"], "t1");
    assert_eq!(http("", &TeamReq::Create(json!({"name": "x"}))).unwrap().1, "/teams");
    assert_eq!(http("t1", &TeamReq::RemoveIcon).unwrap(), ("DELETE", "/teams/t1/image".into(), None));
    assert!(http("../x", &TeamReq::Info).is_err());
    assert!(http("t1", &TeamReq::Remove { user: "u/../1".into() }).is_err());
    assert!(http("t1", &TeamReq::SetAdmin { user: "".into(), admin: false }).is_err());
}

#[test]
fn member_rows_are_clean_safe_sorted_and_marked() {
    let v = json!({
        "members": [{"user_id": "u1", "roles": "team_user team_admin"}, {"user_id": "u2", "roles": "team_user"}],
        "users": [
            {"id": "u2", "username": "zed", "first_name": "Zed", "last_name": ""},
            {"id": "u1", "username": "ann\u{202e}x", "first_name": "Ann", "last_name": "Lee"},
            {"id": "u1", "username": "dup"},
            {"id": "../bad", "username": "bad"},
            {"id": "u3"}
        ]
    });
    let rows = member_rows(&v);
    assert_eq!(rows.len(), 2);
    assert!(rows[0].user.starts_with("ann") && !rows[0].user.contains('\u{202e}') && rows[0].admin && rows[0].full == "Ann Lee");
    assert_eq!((rows[1].user.as_str(), rows[1].admin), ("zed", false));
}

#[test]
fn a_system_admin_who_is_not_a_member_still_manages_the_team() {
    let sys = json!({"roles": "system_user system_admin"});
    let usr = json!({"roles": "system_user"});
    assert_eq!(role_answer(Err("404".into()), &sys), Ok(true));
    assert!(role_answer(Err("404".into()), &usr).is_err());
    assert_eq!(role_answer(Ok(json!({"roles": "team_user"})), &usr), Ok(false));
    assert_eq!(role_answer(Ok(json!({"roles": "team_admin"})), &usr), Ok(true));
}

fn row(id: &str, admin: bool) -> MemberRow {
    MemberRow { id: id.into(), user: id.into(), full: String::new(), admin }
}

#[test]
fn the_last_team_admin_cannot_be_demoted_or_removed() {
    let rows = vec![row("a", true), row("b", false)];
    assert_eq!(last_admin(&rows, &rows[0], MemAct::DropAdmin, true), Guard::Refuse);
    assert_eq!(last_admin(&rows, &rows[0], MemAct::Remove, true), Guard::Refuse);
    assert_eq!(last_admin(&rows, &rows[0], MemAct::DropAdmin, false), Guard::Warn, "an incomplete list only warns");
    assert_eq!(last_admin(&rows, &rows[1], MemAct::Remove, true), Guard::Ok);
    assert_eq!(last_admin(&rows, &rows[1], MemAct::MakeAdmin, true), Guard::Ok);
    let two = vec![row("a", true), row("b", true)];
    assert_eq!(last_admin(&two, &two[0], MemAct::DropAdmin, true), Guard::Ok);
}

fn app() -> App {
    let mut a = App::new(egui::Context::default(), Default::default(), None);
    a.teams = vec![Team { id: "t1".into(), name: "t1".into(), display_name: "One".into(), delete_at: 0, last_team_icon_update: 0 }];
    a
}

fn members_dlg(a: &mut App, rows: Vec<MemberRow>) {
    a.open_team_dlg("t1".into(), "One".into(), Kind::Members(Members { rows, loaded: true, ..Default::default() }), None);
}

fn members(a: &App) -> &Members {
    match &a.team_state.dlg.as_ref().expect("window").kind {
        Kind::Members(m) => m,
        _ => panic!("not the members window"),
    }
}

fn page(users: &[&str]) -> Value {
    json!({"members": [], "users": users.iter().map(|u| json!({"id": u, "username": u})).collect::<Vec<_>>(), "more": false})
}

#[test]
fn answers_for_another_window_team_or_page_are_dropped() {
    let mut a = app();
    members_dlg(&mut a, vec![row("u1", false)]);
    let seq = a.team_state.seq;
    let ask = |p, t: &str| TeamReq::Members { page: p, term: t.into() };
    a.on_team_ans(seq + 1, "t1".into(), ask(0, ""), Ok(page(&["x"])));
    a.on_team_ans(seq, "t2".into(), ask(0, ""), Ok(page(&["x"])));
    a.on_team_ans(seq, "t1".into(), ask(3, ""), Ok(page(&["x"])));
    a.on_team_ans(seq, "t1".into(), ask(0, "old search"), Ok(page(&["x"])));
    assert_eq!(members(&a).rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["u1"], "none of the four stale answers changed the list");
    a.on_team_ans(seq, "t1".into(), ask(0, ""), Ok(page(&["x", "y"])));
    assert_eq!(members(&a).rows.len(), 2);
    a.team_state.dlg = None;
    a.on_team_ans(seq, "t1".into(), ask(0, ""), Ok(page(&["x"]))); // no window: nothing to do, no panic
}

#[test]
fn removing_a_member_drops_the_row_and_reads_the_first_page_again() {
    let mut a = app();
    members_dlg(&mut a, vec![row("u1", false), row("u2", false)]);
    let seq = a.team_state.seq;
    a.on_team_ans(seq, "t1".into(), TeamReq::Remove { user: "u1".into() }, Ok(Value::Null));
    let m = members(&a);
    assert_eq!(m.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["u2"]);
    assert!(m.busy && m.want == (0, String::new()), "the page is asked for again");
    a.on_team_ans(seq, "t1".into(), TeamReq::Remove { user: "u2".into() }, Err("403 no".into()));
    assert!(members(&a).error.contains("Could not remove"));
}

#[test]
fn a_search_asked_while_busy_is_sent_when_the_answer_arrives() {
    let mut a = app();
    members_dlg(&mut a, vec![]);
    let seq = a.team_state.seq;
    if let Some(TeamDlg { kind: Kind::Members(m), .. }) = a.team_state.dlg.as_mut() {
        (m.busy, m.queued) = (true, Some((0, "ann".into())));
    }
    a.on_team_ans(seq, "t1".into(), TeamReq::Members { page: 0, term: String::new() }, Ok(page(&["x"])));
    assert_eq!(members(&a).want, (0, "ann".into()));
    assert!(members(&a).busy && members(&a).queued.is_none());
}

#[test]
fn the_member_list_is_capped() {
    let mut a = app();
    members_dlg(&mut a, (0..MEMBERS_MAX - 10).map(|i| row(&format!("r{i}"), false)).collect());
    let seq = a.team_state.seq;
    if let Some(TeamDlg { kind: Kind::Members(m), .. }) = a.team_state.dlg.as_mut() {
        m.want = (5, String::new());
    }
    let ids: Vec<String> = (0..50).map(|i| format!("u{i}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    a.on_team_ans(seq, "t1".into(), TeamReq::Members { page: 5, term: String::new() }, Ok(page(&refs)));
    assert_eq!(members(&a).rows.len(), MEMBERS_MAX);
}

#[test]
fn a_role_answer_counts_for_my_teams_and_a_failure_hides_the_entries() {
    let mut a = app();
    let role = |me: &str| TeamReq::MyRole { me: me.into() };
    a.on_team_ans(0, "t1".into(), role("m"), Ok(json!({"admin": true})));
    assert_eq!(a.team_state.admin.get("t1"), Some(&true));
    a.on_team_ans(0, "gone".into(), role("m"), Ok(json!({"admin": true})));
    assert!(!a.team_state.admin.contains_key("gone"), "only my teams are remembered");
    a.on_team_ans(0, "t1".into(), role("m"), Err("500".into()));
    assert!(!a.team_state.admin.contains_key("t1"), "a failed read clears a stale yes");
}

#[test]
fn a_team_created_after_its_window_was_closed_is_told() {
    let mut a = app();
    a.on_team_ans(7, String::new(), TeamReq::Create(json!({})), Ok(json!({"id": "t9", "display_name": "Lab"})));
    assert_eq!(a.status, "Team Lab was created.");
    a.status.clear();
    a.on_team_ans(7, String::new(), TeamReq::Create(json!({})), Ok(json!({"id": "../x"})));
    assert!(a.status.is_empty(), "an unusable id says nothing");
}

#[test]
fn settings_text_from_the_server_is_cleaned_on_load() {
    let mut a = app();
    let s = Settings { tab: Tab::Info, orig: Fields::default(), cur: Fields::default(), loaded: false, busy: false, regen: false, ask_icon: None, error: String::new(), note: String::new() };
    a.open_team_dlg("t1".into(), "One".into(), Kind::Settings(s), None);
    let seq = a.team_state.seq;
    a.on_team_ans(seq, "t1".into(), TeamReq::Info, Ok(json!({"display_name": "L\u{202e}ab", "description": "d\u{202e}x\n".to_string() + &"y".repeat(100), "allowed_domains": "A.com, evil\u{202e}.com,<b>", "allow_open_invite": true})));
    let Kind::Settings(d) = &a.team_state.dlg.as_ref().unwrap().kind else { panic!() };
    assert!(!d.cur.name.contains('\u{202e}') && !d.cur.desc.contains('\u{202e}') && d.cur.desc.chars().count() == DESC_MAX);
    assert_eq!(d.cur.domains, "", "a list with a bad entry is not shown (and so not rewritten)");
    assert!(d.cur.open && d.loaded);
}

#[test]
fn a_picked_icon_goes_to_its_team_once_and_a_refusal_is_shown() {
    let mut a = app();
    a.open_team_dlg("t1".into(), "One".into(), Kind::Settings(Settings { loaded: true, ..access_settings() }), None);
    let (seq, busy) = (a.team_state.seq, |a: &App| matches!(&a.team_state.dlg.as_ref().unwrap().kind, Kind::Settings(d) if d.busy));
    a.team_icon_picked("t2", "x.png".into());
    assert!(!busy(&a), "picked for another team");
    a.team_icon_picked("t1", "x.png".into());
    assert!(busy(&a));
    a.on_team_ans(seq, "t1".into(), TeamReq::SetIcon("x.png".into()), Err("403 no".into()));
    let Kind::Settings(d) = &a.team_state.dlg.as_ref().unwrap().kind else { panic!() };
    assert!(!d.busy && d.note.is_empty() && d.error == "Could not change the icon: 403 no");
}

#[test]
fn another_icon_asks_first_and_none_is_taken_while_one_is_on_its_way() {
    let mut a = app();
    a.teams[0].last_team_icon_update = 5;
    let (tx, rx) = std::sync::mpsc::channel();
    a.tx = tx;
    a.open_team_dlg("t1".into(), "One".into(), Kind::Settings(Settings { loaded: true, ..access_settings() }), None);
    let asks = |a: &App| match &a.team_state.dlg.as_ref().unwrap().kind {
        Kind::Settings(d) => d.ask_icon.is_some(),
        _ => panic!(),
    };
    a.team_icon_picked("t1", "x.png".into());
    assert!(asks(&a) && rx.try_iter().count() == 0, "nothing is sent before the yes");
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
    let frame = |a: &mut App, events: Vec<egui::Event>| ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| a.team_dlg_ui(ui)).textures_delta.clear();
    for _ in 0..3 {
        crate::icons::SEEN.with(|s| s.borrow_mut().clear()); // the last frame's places: the window finds its size first
        frame(&mut a, vec![]);
    }
    let at = seen("button Replace icon").expect("the question").center();
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    frame(&mut a, vec![egui::Event::PointerMoved(at), press(true)]);
    frame(&mut a, vec![press(false)]);
    let sent = |c: Cmd| matches!(c, Cmd::TeamReq { req: TeamReq::SetIcon(p), .. } if p == std::path::Path::new("x.png"));
    assert_eq!((rx.try_iter().map(sent).collect::<Vec<_>>(), asks(&a)), (vec![true], false));
    a.team_icon_picked("t1", "y.png".into());
    assert!(!asks(&a) && rx.try_iter().count() == 0, "a second pick while the first is on its way");
}

#[test]
fn answers_after_the_window_was_closed_are_told() {
    let mut a = app();
    a.names.extend([("u1".to_string(), "ann".to_string()), ("u2".to_string(), "fay".to_string())]);
    let ids = || TeamReq::AddPeople(vec!["u1".into(), "u2".into()]);
    a.on_team_ans(7, "t1".into(), ids(), Ok(json!([{"user_id": "u1", "error": null}, {"user_id": "u2", "error": {"message": "too many"}}])));
    assert_eq!(a.status, "One: Not added: @fay: too many Added @ann.");
    a.on_team_ans(7, "t1".into(), ids(), Ok(json!([{"user_id": "u1"}, {"user_id": "u2"}])));
    assert_eq!(a.status, "One: Added @ann, @fay.");
    for req in [TeamReq::SetIcon("x.png".into()), TeamReq::RemoveIcon] {
        a.status.clear();
        a.on_team_ans(7, "t1".into(), req, Err("403 no".into()));
        assert_eq!(a.status, "Could not change the icon of One: 403 no");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    a.tx = tx;
    a.on_team_ans(7, "t1".into(), TeamReq::RemoveIcon, Ok(Value::Null));
    assert!(matches!(rx.try_iter().next(), Some(Cmd::TeamsRefresh)), "the rail shows the change");
}

// ---- real window geometry ----

/// Draws `f` three times in a window of `screen` points; returns the dialog's rect.
fn draw(screen: egui::Vec2, mut f: impl FnMut(&egui::Ui) -> egui::Rect) -> egui::Rect {
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
    let mut rect = egui::Rect::NOTHING;
    for _ in 0..3 {
        let mut out = ctx.run_ui(input.clone(), |ui| rect = f(ui));
        out.textures_delta.clear();
    }
    rect
}

fn dummy_rows(n: usize) -> Vec<MemberRow> {
    (0..n).map(|i| MemberRow { id: format!("u{i}"), user: format!("user{i}"), full: "A Very Long Full Name Indeed".into(), admin: i % 3 == 0 }).collect()
}

#[test]
fn every_team_window_fits_the_window_it_opens_in() {
    for screen in [egui::vec2(1400.0, 900.0), egui::vec2(520.0, 420.0)] {
        let fits = |r: egui::Rect, what: &str| assert!(r.width() <= screen.x && r.height() <= screen.y && r.min.x >= -0.5 && r.min.y >= -0.5, "{what} fits {screen:?}: {r:?}");
        let mut c = Create { name: "Research Lab".into(), slug: "research-lab".into(), error: "Could not create the team: the name is taken. ".repeat(3), ..Default::default() };
        fits(draw(screen, |ui| create_ui_rect(ui, &mut c)), "create");
        let mut i = Invite { tab: InvTab::Email, text: "a@b.co\n".repeat(8), error: "This server cannot send email (it is not set up for it).".into(), loaded: true, link: "abc".into(), ..Default::default() };
        let email = draw(screen, |ui| invite_ui_rect(ui, &mut i));
        fits(email, "invite");
        let mut a = Invite { add: crate::teamadd::Add::demo(), ..Default::default() };
        assert_eq!(draw(screen, |ui| invite_ui_rect(ui, &mut a)).size(), email.size(), "both tabs of the invite window");
        let mut s = Settings { tab: Tab::Access, orig: Fields::default(), cur: Fields { name: "Lab".into(), desc: "d".into(), open: true, domains: "a.com, b.org".into() }, loaded: true, busy: false, regen: false, ask_icon: None, error: "Could not save: refused".into(), note: String::new() };
        fits(draw(screen, |ui| settings_ui_rect(ui, &mut s)), "settings");
        let mut m = Members { rows: dummy_rows(120), more: true, loaded: true, error: "Could not list members: refused".into(), ..Default::default() };
        let one = draw(screen, |ui| members_ui_rect(ui, &mut m));
        fits(one, "members");
        let mut few = Members { rows: dummy_rows(1), loaded: true, ..Default::default() };
        assert!(draw(screen, |ui| members_ui_rect(ui, &mut few)).height() <= one.height(), "a few members make a window no higher than many");
    }
}

/// Draws `f` in `screen` and the theme; returns the visible shapes (not the frame or the rule) that straddle the footer's top edge or
/// whose text is clipped by it: a body widget drawn over the footer.
fn over_footer(screen: egui::Vec2, light: bool, mut f: impl FnMut(&egui::Ui) -> egui::Rect) -> Vec<egui::Rect> {
    crate::settings::set_light(light);
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
    let (mut dlg, mut shapes) = (egui::Rect::NOTHING, vec![]);
    for _ in 0..3 {
        let mut out = ctx.run_ui(input.clone(), |ui| dlg = f(ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let top = dlg.bottom() - 56.0 - 1.0; // the footer is 56 high under its rule
    shapes
        .iter()
        .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
        .filter(|r| r.is_positive() && r.width() < dlg.width() - 2.0 && dlg.contains_rect(*r) && r.min.y < top - 0.5 && r.max.y > top + 0.5)
        .collect()
}

#[test]
fn nothing_in_a_team_window_is_drawn_over_its_footer() {
    for screen in [egui::vec2(1400.0, 900.0), egui::vec2(520.0, 420.0)] {
        for light in [false, true] {
            let at = format!("{screen:?} light={light}");
            let mut c = Create { name: "Research Lab".into(), slug: "research-lab".into(), error: "Could not create the team: the name is taken. ".repeat(3), ..Default::default() };
            assert_eq!(over_footer(screen, light, |ui| create_ui_rect(ui, &mut c)), vec![], "create {at}");
            let mut i = Invite { tab: InvTab::Email, text: "a@b.co\n".repeat(8), error: "This server cannot send email (it is not set up for it).".into(), loaded: true, link: "abc".into(), note: "Copied".into(), ..Default::default() };
            assert_eq!(over_footer(screen, light, |ui| invite_ui_rect(ui, &mut i)), vec![], "invite {at}");
            let mut a = Invite { add: crate::teamadd::Add::demo(), ..Default::default() };
            assert_eq!(over_footer(screen, light, |ui| invite_ui_rect(ui, &mut a)), vec![], "add people {at}");
            for tab in [Tab::Info, Tab::Access] {
                let mut s = Settings { tab, orig: Fields::default(), cur: Fields { name: "Lab".into(), desc: "d".into(), open: true, domains: "a.com, b.org".into() }, loaded: true, busy: false, regen: false, ask_icon: None, error: "Could not save: refused".into(), note: "The invite link was regenerated.".into() };
                assert_eq!(over_footer(screen, light, |ui| settings_ui_rect(ui, &mut s)), vec![], "settings {tab:?} {at}");
            }
            let mut m = Members { rows: dummy_rows(120), more: true, loaded: true, error: "Could not list members: refused".into(), ..Default::default() };
            assert_eq!(over_footer(screen, light, |ui| members_ui_rect(ui, &mut m)), vec![], "members {at}");
        }
    }
    crate::settings::set_light(false);
}

fn access_settings() -> Settings {
    Settings { tab: Tab::Access, orig: Fields::default(), cur: Fields { name: "Lab".into(), desc: "d".into(), open: true, domains: "a.com, b.org".into() }, loaded: true, busy: false, regen: false, ask_icon: None, error: String::new(), note: "The invite link was regenerated.".into() }
}

fn seen(name: &str) -> Option<egui::Rect> {
    crate::icons::SEEN.with(|v| v.borrow().iter().find(|(n, _)| n == name).map(|(_, r)| *r))
}

#[test]
fn the_invite_link_group_is_aligned_with_the_field_column_and_clear_of_the_footer() {
    for light in [false, true] {
        crate::settings::set_light(light);
        for tab in [Tab::Access, Tab::Info] {
            let mut s = Settings { tab, ..access_settings() };
            crate::icons::SEEN.with(|v| v.borrow_mut().clear());
            let dlg = draw(egui::vec2(1400.0, 900.0), |ui| {
                crate::icons::SEEN.with(|v| v.borrow_mut().clear());
                settings_ui_rect(ui, &mut s)
            });
            let foot = dlg.bottom() - 57.0;
            if tab == Tab::Access {
                let button = seen("button Regenerate invite link").unwrap();
                assert!(button.bottom() + 8.0 <= foot, "button {button:?} needs 8 pt above the footer line at {foot}");
                let (label, field) = (seen("label Invite link").unwrap(), seen("field Allowed email domains").unwrap());
                assert!((label.left() - field.left()).abs() <= 0.5 && (button.left() - label.left()).abs() <= 0.5, "left edges: label {label:?}, button {button:?}, field {field:?}");
                assert!(label.bottom() <= button.top(), "button {button:?} under its label {label:?}");
            }
            let group = seen(if tab == Tab::Access { "group Invite link" } else { "group icon row" }).expect("the last group was drawn");
            assert!(group.bottom() + 8.0 <= foot, "{tab:?}: the group {group:?} needs 8 pt above the footer line at {foot}");
        }
    }
    crate::settings::set_light(false);
}

/// Tab into the button of a small window (the body scrolls): it ends up inside the visible body, not under the footer or out of sight.
#[test]
fn tab_into_the_regenerate_button_scrolls_it_into_view() {
    let ctx = egui::Context::default();
    let mut s = access_settings();
    let mut dlg = egui::Rect::NOTHING;
    let mut t = 0.0;
    let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut found = None;
    for n in 0..100 {
        t += 0.1;
        let events = if found.is_none() && n >= 3 && n % 4 == 3 { vec![tab(true), tab(false)] } else { vec![] };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(520.0, 420.0))), time: Some(t), events, ..Default::default() };
        crate::icons::SEEN.with(|v| v.borrow_mut().clear());
        let mut out = ctx.run_ui(input, |ui| dlg = settings_ui_rect(ui, &mut s));
        out.textures_delta.clear();
        if found.is_none() {
            found = seen("focused button Regenerate invite link").map(|_| n);
        }
    }
    assert!(found.is_some(), "Tab never reached the button");
    let b = seen("button Regenerate invite link").unwrap();
    assert!(seen("focused button Regenerate invite link").is_some(), "still focused");
    assert!(b.bottom() <= dlg.bottom() - 57.0 && b.top() >= dlg.top() + 60.0, "the focused button {b:?} is outside the visible body of {dlg:?}");
}

fn create_ui_rect(ui: &egui::Ui, d: &mut Create) -> egui::Rect {
    create_ui(ui, d).rect
}
fn invite_ui_rect(ui: &egui::Ui, d: &mut Invite) -> egui::Rect {
    invite_ui(ui, d, "Team", "https://x.example", &mut None).1
}
fn settings_ui_rect(ui: &egui::Ui, d: &mut Settings) -> egui::Rect {
    settings_ui(ui, d, "Team", true, None).rect
}
fn members_ui_rect(ui: &egui::Ui, d: &mut Members) -> egui::Rect {
    members_ui(ui, d, "Team", "me").rect
}

#[test]
fn a_question_over_the_member_list_keeps_typed_text_out_of_the_search_box() {
    let mut a = crate::demo::app(&egui::Context::default(), "main");
    for _ in 0..3 {
        crate::demo::frame(&mut a, vec![]);
    }
    a.demo_team("teammembers", false);
    crate::demo::frame(&mut a, vec![]);
    a.demo_team("teammembers", true);
    for _ in 0..3 {
        crate::demo::frame(&mut a, vec![]);
    }
    assert!(a.ctx.memory(|m| m.focused()).is_some(), "the search box has the keyboard");
    let Some(TeamDlg { kind: Kind::Members(d), .. }) = a.team_state.dlg.as_mut() else { panic!("the member list") };
    d.confirm = Some((MemAct::Remove, d.rows[1].clone()));
    crate::demo::frame(&mut a, vec![]);
    for _ in 0..6 {
        crate::demo::frame(&mut a, vec![egui::Event::Text("z".into())]);
        assert_eq!(a.ctx.memory(|m| m.focused()), None);
    }
    assert!(members(&a).term.is_empty() && members(&a).confirm.is_some(), "{:?}", members(&a).term);
    // the row stays lit although it is in a window under the question
    assert!(crate::icons::SEEN.with(|s| s.borrow().iter().any(|(n, _)| n == "lit confirm_member")));
}
