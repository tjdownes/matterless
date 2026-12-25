// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Browse, create, join, leave and archive channels; start group messages (spec 023). The pure rules are at the top, with tests; the
//! windows are `impl App` blocks (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use std::time::Duration;

/// How long the filter / people box must be still before the server is asked.
const DEBOUNCE: f64 = 0.35;

/// ASCII letters for the accented Latin letters people type (the web client transliterates them too); `None` for any other character.
/// shortcut: Latin letters only, other scripts become hyphens and the user types the web name; upgrade with a transliteration crate if wanted.
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ß' => "ss",
        'ţ' | 'ť' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

/// The URL name (`name` in the API) for a display name: lowercase `a-z 0-9 _ -`, accents dropped (`é` is `e`), every other run of characters
/// (spaces, punctuation, other scripts) becomes one `-`, no leading or trailing `-`/`_`, at most 64 characters, at least 2. `None` when nothing
/// usable is left (an all-symbol or non-Latin name): the dialog then asks for a web name.
pub(crate) fn slug(display: &str) -> Option<String> {
    let mut out = String::new();
    for c in display.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if let Some(f) = fold(c) {
            out.push_str(f);
        } else if ('\u{300}'..='\u{36F}').contains(&c) {
            continue; // a combining accent (decomposed text): part of the letter before it
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let cut = |s: &str| s.trim_matches(['-', '_']).to_string();
    let mut s = cut(&out);
    s.truncate(64); // all ASCII by now
    let s = cut(&s);
    (s.len() >= 2).then_some(s)
}

/// The message under the web name when it collides with a channel (also what the server's refusal is shown as).
pub(crate) const TAKEN: &str = "A channel with that name already exists";
/// Names every team has: refused at once, without asking the server.
const RESERVED: [&str; 2] = ["town-square", "off-topic"];

/// Why `url` cannot be the web name of a new channel (format, a reserved name, or one of `taken`, the channels I know of), `None` when it can.
pub fn url_problem(url: &str, taken: &[&str]) -> Option<String> {
    check_url_name(url).err().or_else(|| {
        let u = url.trim();
        (RESERVED.contains(&u) || taken.contains(&u)).then(|| TAKEN.to_string())
    })
}

/// The kind a new channel gets: `want_private` if I may create it, else the other kind; `None` when I may create neither.
pub fn effective_private(want_private: bool, can_public: bool, can_private: bool) -> Option<bool> {
    match (can_public, can_private) {
        (false, false) => None,
        (true, false) => Some(false),
        (false, true) => Some(true),
        (true, true) => Some(want_private),
    }
}

/// The address a channel will have, as shown under its name: server host without the scheme, team name, web name.
pub fn url_preview(server: &str, team: &str, url: &str) -> String {
    let host = server.trim().trim_end_matches('/');
    let host = host.strip_prefix("https://").or_else(|| host.strip_prefix("http://")).unwrap_or(host);
    format!("{host}/{team}/channels/{url}")
}

/// The entries of the sidebar's "+" menu (spec 069): the first three also open from the "Add Channels" row (`header` false).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Plus {
    NewChannel,
    Browse,
    DirectMessage,
    NewCategory,
    Invite,
}

impl Plus {
    fn label(self) -> &'static str {
        match self {
            Self::NewChannel => "Create new channel",
            Self::Browse => "Browse channels",
            Self::DirectMessage => "Open a direct message",
            Self::NewCategory => "Create new category",
            Self::Invite => "Invite people",
        }
    }
    /// The shortcut shown at the right of the line, if it has one.
    fn shortcut(self) -> Option<String> {
        let key = match self {
            Self::Browse => "L",
            Self::DirectMessage => "K",
            _ => return None,
        };
        Some(format!("{}+Shift+{key}", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }))
    }
}

/// The lines of the header "+" menu (`header`) or the shorter "Add Channels" menu, in order. The category line only exists while categories are in use.
pub fn plus_items(header: bool, categories: bool) -> Vec<Plus> {
    let mut v = vec![Plus::NewChannel, Plus::Browse, Plus::DirectMessage];
    if header {
        if categories {
            v.push(Plus::NewCategory);
        }
        v.push(Plus::Invite);
    }
    v
}

/// One channel in the browser, with server text already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct ChanRow {
    pub id: String,
    pub title: String,
    /// The title in lower case: what the rows are merged and filtered by.
    key: String,
    /// Cleaned web name.
    pub name: String,
    pub purpose: String,
    pub private: bool,
    pub archived: bool,
}

fn chan_row(c: Channel) -> ChanRow {
    let title = clean_to(if c.display_name.trim().is_empty() { &c.name } else { &c.display_name }, 64);
    ChanRow { key: title.to_lowercase(), title, name: clean_to(&c.name, 64), purpose: clean_to(&c.purpose.split_whitespace().collect::<Vec<_>>().join(" "), 120), private: c.kind == "P", archived: c.delete_at > 0, id: c.id }
}

/// The "Channel type" filter of the browser.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum TypeFilter {
    #[default]
    All,
    Public,
    Private,
    Archived,
}

/// What the browser lists, in order. `public` keeps the server's order; my private channels and the archived ones (both filtered here, by
/// `term`) are merged in by title. While there are more public pages (`more`) nothing is merged in past the last public row, so rows do not
/// jump down as pages arrive. A channel changed while the window is open is listed once: the archived list beats my channels, and both
/// beat an older public page.
#[allow(clippy::too_many_arguments)]
fn view<'a>(kind: TypeFilter, show_archived: bool, hide_joined: bool, term: &str, public: &'a [ChanRow], mine: &'a [ChanRow], arch: &'a [ChanRow], joined: &HashSet<&str>, more: bool) -> Vec<&'a ChanRow> {
    let term = term.to_lowercase();
    let hit = |r: &ChanRow| term.is_empty() || r.key.contains(&term) || r.name.to_lowercase().contains(&term) || r.purpose.to_lowercase().contains(&term);
    let of_kind = |r: &ChanRow| match kind {
        TypeFilter::Public => !r.private,
        TypeFilter::Private => r.private,
        TypeFilter::All | TypeFilter::Archived => true,
    };
    let public = if matches!(kind, TypeFilter::All | TypeFilter::Public) { public } else { &[] };
    let all_mine = mine;
    let mine = if matches!(kind, TypeFilter::All | TypeFilter::Private) { mine } else { &[] };
    let arch = if kind == TypeFilter::Archived || show_archived { arch } else { &[] };
    let last = public.last().filter(|_| more).map(|r| r.key.as_str());
    let archived: HashSet<&str> = arch.iter().map(|r| r.id.as_str()).collect();
    let newer: HashSet<&str> = all_mine.iter().chain(arch).map(|r| r.id.as_str()).collect();
    let mine = mine.iter().filter(|r| !archived.contains(r.id.as_str()));
    let mut extra: Vec<&ChanRow> = mine.chain(arch).filter(|r| of_kind(r) && hit(r) && last.is_none_or(|l| r.key.as_str() <= l)).collect();
    extra.sort_by(|a, b| a.key.cmp(&b.key));
    let mut extra = extra.into_iter().peekable();
    let mut out = Vec::with_capacity(public.len() + extra.len());
    for p in public.iter().filter(|p| !newer.contains(p.id.as_str())) {
        while let Some(e) = extra.next_if(|e| e.key < p.key) {
            out.push(e);
        }
        out.push(p);
    }
    out.extend(extra);
    out.retain(|r| !(hide_joined && joined.contains(r.id.as_str())));
    out
}

/// "N results"; `partial` (something is still to come) adds a `+`, and says nothing while there is nothing to count.
fn result_count(n: usize, partial: bool) -> String {
    match (n, partial) {
        (0, true) => String::new(),
        (1, false) => "1 result".into(),
        (n, partial) => format!("{n}{} results", if partial { "+" } else { "" }),
    }
}

/// The line under a channel's name.
fn row_note(joined: bool, members: Option<i64>, r: &ChanRow) -> String {
    let count = members.map(|n| if n == 1 { "1 member".to_string() } else { format!("{n} members") });
    let parts = [r.archived.then(|| "Archived".to_string()), joined.then(|| "Joined".to_string()), count, (!r.purpose.is_empty()).then(|| r.purpose.clone())];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Add what the server answered to `rows`: public channels only, ids that are safe in a URL, each channel once, text cleaned, at most `BROWSE_MAX` rows in all.
fn add_browse_rows(rows: &mut Vec<ChanRow>, list: Vec<Channel>) {
    let mut seen: HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
    let room = BROWSE_MAX.saturating_sub(rows.len());
    let new = list
        .into_iter()
        .filter(|c| c.kind == "O" && safe_id(&c.id).is_ok() && seen.insert(c.id.clone()))
        .map(chan_row)
        .take(room);
    rows.extend(new);
}

/// The next page is wanted when the rows on screen end within 30 of the last one kept.
fn near_end(end: usize, len: usize) -> bool {
    end + 30 >= len
}

/// A number nobody used before, for telling windows and requests apart.
pub(crate) fn next_seq() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The word to type to archive a channel: its name, or `ARCHIVE` when the name is empty or has characters nobody can see or type.
pub(crate) fn confirm_word(name: &str) -> String {
    let n = name.trim();
    let odd = |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{061C}' | '\u{00AD}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}');
    if n.is_empty() || n.chars().any(odd) { "ARCHIVE".into() } else { n.into() }
}

/// A display name as the server accepts it: trimmed, 2 to 64 characters.
pub fn check_display_name(s: &str) -> Result<String, String> {
    let t = s.trim();
    match t.chars().count() {
        0..=1 => Err("The display name needs at least 2 characters.".into()),
        2..=64 => Ok(t.to_string()),
        _ => Err("The display name can have at most 64 characters.".into()),
    }
}

/// A URL name as the server accepts it: 2 to 64 of `a-z 0-9 _ -`, starting and ending with a letter or digit.
pub fn check_url_name(s: &str) -> Result<String, String> {
    let t = s.trim();
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !(2..=64).contains(&t.len()) {
        return Err("The web name needs 2 to 64 characters.".into());
    }
    if !t.bytes().all(|b| ok(b) || b == b'-' || b == b'_') {
        return Err("The web name can only have lowercase letters, digits, - and _.".into());
    }
    if !ok(t.as_bytes()[0]) || !ok(t.as_bytes()[t.len() - 1]) {
        return Err("The web name must start and end with a letter or digit.".into());
    }
    Ok(t.to_string())
}

/// The body of a rename: only the names that changed, `None` when neither did, an error when one is not acceptable.
pub fn rename_body(old_display: &str, old_name: &str, display: &str, name: &str) -> Result<Option<serde_json::Value>, String> {
    let mut m = serde_json::Map::new();
    if display.trim() != old_display.trim() {
        m.insert("display_name".into(), check_display_name(display)?.into());
    }
    if name.trim() != old_name.trim() {
        m.insert("name".into(), check_url_name(name)?.into());
    }
    Ok((!m.is_empty()).then_some(serde_json::Value::Object(m)))
}

/// The server's archived channels as rows: public and private ones, safe ids, each once, sorted by name, at most `BROWSE_MAX`.
fn archived_rows(list: Vec<Channel>) -> Vec<ChanRow> {
    let mut seen = HashSet::new();
    let mut rows: Vec<ChanRow> = list
        .into_iter()
        .filter(|c| (c.kind == "O" || c.kind == "P") && safe_id(&c.id).is_ok() && seen.insert(c.id.clone()))
        .map(|c| ChanRow { archived: true, ..chan_row(c) })
        .take(BROWSE_MAX)
        .collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    rows
}

/// Where to go after leaving `leaving`: town square if it is there, else the first public channel, private channel, or anything else.
/// Does a channel event, naming this user and team (or none), make my list stale?
pub(crate) fn stale_for(user: Option<&str>, team: Option<&str>, me: &str, my_team: Option<&str>) -> bool {
    user.is_none_or(|u| u == me) && team.is_none_or(|t| Some(t) == my_team)
}

pub(crate) fn next_after_leave(channels: &[Channel], leaving: &str) -> Option<String> {
    let rank = |c: &Channel| match (c.name.as_str(), c.kind.as_str()) {
        ("town-square", _) => 0,
        (_, "O") => 1,
        (_, "P") => 2,
        _ => 3,
    };
    channels.iter().filter(|c| c.id != leaving).min_by_key(|c| (rank(c), c.display_name.to_lowercase())).map(|c| c.id.clone())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ChanAct {
    Join,
    Create,
    Leave,
    Archive,
    Restore,
}

impl ChanAct {
    fn verb(self) -> &'static str {
        match self {
            Self::Join => "join the channel",
            Self::Create => "create the channel",
            Self::Leave => "leave the channel",
            Self::Archive => "archive the channel",
            Self::Restore => "restore the channel",
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Mode {
    #[default]
    Browse,
    Create,
}

/// The "Browse channels" window: the list and the "Create New Channel" form sharing one state.
#[derive(Default)]
pub struct ChanDlg {
    mode: Mode,
    focus: bool,
    /// An action is in flight: its buttons are off until the answer (or error) arrives.
    busy: bool,
    error: String,
    /// When the filter or people box last changed (egui clock).
    changed_at: f64,
    query: String,
    /// (team, terms) of the browse request in flight or answered: an answer for anything else is dropped.
    asked: (String, String),
    /// The number of that request (answers carry it) and the next page to ask; `more`: a full page came back, so there may be another.
    pub(crate) seq: u64,
    page: u32,
    more: bool,
    /// A page is being fetched; why the last page failed (the rows already listed stay).
    loading: bool,
    more_err: String,
    list: Option<Result<Vec<ChanRow>, String>>,
    name: String,
    /// The web name (`/team/channels/<url>`): follows the display name until `url_edited`; `url_edit` shows its box.
    url: String,
    url_edit: bool,
    url_edited: bool,
    purpose: String,
    private: bool,
    /// The category the new channel goes to, `None` for its home (Channels) one.
    cat: Option<String>,
    /// The list's filters.
    kind: TypeFilter,
    show_archived: bool,
    hide_joined: bool,
    /// My private channels as rows, and the (team, `chan_rev`) they were made from.
    mine: Vec<ChanRow>,
    mine_of: Option<(String, u64)>,
    /// Member counts by channel id, and the ids already asked for (a failed request is not repeated while the window is open).
    counts: HashMap<String, i64>,
    counted: HashSet<String>,
    /// Archived channels of this team (asked when the filters first want them) and the one waiting for "Restore" to be confirmed.
    arch: Option<Result<Vec<ChanRow>, String>>,
    /// Why that list is not complete (empty: it is).
    arch_note: String,
    arch_asked: String,
    /// Number of the archived-list request in flight (an older answer is dropped) and of this window (a restore answer for another is dropped).
    arch_seq: u64,
    pub(crate) win: u64,
    confirm_restore: Option<String>,
}

impl ChanDlg {
    /// After the filters changed: a failed list is asked again, and the archived list is read again on switching to Archived.
    fn filters_changed(&mut self, was: TypeFilter) {
        (self.confirm_restore, self.error) = (None, String::new());
        if self.kind != was && matches!(self.list, Some(Err(_))) {
            self.asked = Default::default();
        }
        if matches!(self.arch, Some(Err(_))) {
            (self.arch, self.arch_asked) = (None, String::new());
        } else if self.kind != was && self.kind == TypeFilter::Archived {
            self.arch_asked.clear();
        }
    }

    /// The ids of `rows` whose member count was not asked for yet, in requests of at most a page; they count as asked from now on.
    fn uncounted(&mut self, rows: &[ChanRow]) -> Vec<Vec<String>> {
        let new: Vec<String> = rows.iter().filter(|r| safe_id(&r.id).is_ok() && self.counted.insert(r.id.clone())).map(|r| r.id.clone()).collect();
        new.chunks(BROWSE_PAGE).map(<[String]>::to_vec).collect()
    }
}

/// The leave / archive confirmation.
pub struct ChanConfirm {
    id: String,
    /// Cleaned display name.
    name: String,
    private: bool,
    archive: bool,
    /// Archiving asks for the name to be typed.
    typed: String,
    busy: bool,
    error: String,
}

impl App {
    pub fn chan_modal(&self) -> bool {
        // (the About window and the category name dialog count too: they are modal windows and every modal guard asks this)
        self.chans.is_some() || self.dm.is_some() || self.confirm_chan.is_some() || matches!(self.jump, Some(permalink::Jump::Confirm(_))) || self.about || self.details.is_some() || self.cats_modal() || self.teams_dlg.is_some() || self.confirm_team.is_some() || self.rows.confirm_read.is_some() || self.rows.confirm_all.is_some() || self.mass.as_ref().is_some_and(massmention::Mass::open) || self.interact.open.is_some()
    }

    pub fn open_chans(&mut self) {
        self.chans = Some(ChanDlg { focus: true, win: next_seq(), ..Default::default() });
    }

    /// The window on its Create New Channel form (the sidebar's "+" menu and the Add Channels row).
    pub fn open_chans_create(&mut self) {
        self.chans = Some(ChanDlg { focus: true, mode: Mode::Create, win: next_seq(), ..Default::default() });
    }

    /// A line of the sidebar "+" menu or the "Add Channels" menu was chosen.
    pub fn plus_apply(&mut self, p: Plus) {
        match p {
            Plus::NewChannel => self.open_chans_create(),
            Plus::Browse => self.open_chans(),
            Plus::DirectMessage => self.open_dm(),
            Plus::NewCategory => self.cats_apply(crate::categories::CatAct::New),
            Plus::Invite => self.team_act(self.team, crate::teams::MenuAct::Invite),
        }
    }

    /// The lines of the "+" menu; chosen ones are left in `acts`.
    pub fn plus_menu(&self, ui: &mut egui::Ui, header: bool, acts: &mut crate::categories::SideActs) {
        ui.set_min_width(240.0);
        crate::kit::menu(ui);
        for (i, it) in plus_items(header, self.cats.active()).into_iter().enumerate() {
            if header && i == 3 {
                crate::kit::menu_separator(ui);
            }
            let mut b = egui::Button::new(it.label());
            if let Some(k) = it.shortcut() {
                b = b.shortcut_text(crate::kit::caption(&k));
            }
            let r = ui.add(b);
            if r.clicked() {
                acts.plus = Some(it);
                ui.close();
            }
        }
    }

    /// The row at the end of the Channels section; its menu is the first lines of the "+" menu.
    pub fn add_channels_row(&self, ui: &mut egui::Ui, acts: &mut crate::categories::SideActs) {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), crate::sidebar::ROW_H), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Add Channels"));
        let h = crate::motion::hover(ui.ctx(), "side_row", r.id, r.hovered());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(6), pal().raised.gamma_multiply(0.5 * h));
        p.text(rect.left_center() + vec2(18.0, 0.0), Align2::CENTER_CENTER, "+", FontId::proportional(16.0), pal().faint);
        p.text(rect.left_center() + vec2(34.0, 0.0), Align2::LEFT_CENTER, "Add Channels", FontId::proportional(14.0), pal().muted);
        if r.has_focus() {
            p.rect_stroke(rect.shrink(1.0), CornerRadius::same(6), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
        }
        if self.demo_opens("addmenu") {
            egui::Popup::open_id(ui.ctx(), r.id.with("menu")); // (a screenshot scene)
        }
        if self.menus_blocked() {
            egui::Popup::close_id(ui.ctx(), r.id.with("menu"));
        } else {
            egui::Popup::menu(&r).id(r.id.with("menu")).show(|ui| self.plus_menu(ui, false, acts));
        }
    }

    /// Screenshot scenes: the window on its Create New Channel form (`taken`: web name refused; `cat`: with a category chosen) or listing the Archived type.
    pub(crate) fn demo_chans(&mut self, scene: &str) {
        self.open_chans();
        if let Some(d) = self.chans.as_mut() {
            (d.mode, d.kind) = if scene == "archived" { (Mode::Browse, TypeFilter::Archived) } else { (Mode::Create, TypeFilter::All) };
            d.arch_asked = crate::demo::team_id().into();
            d.arch = Some(Ok(vec![ChanRow { id: "c-old".into(), title: "launch-2025".into(), key: "launch-2025".into(), name: "launch-2025".into(), purpose: String::new(), private: false, archived: true }]));
            d.name = "Design review".into();
            match scene {
                "taken" => (d.name, d.error, d.url_edit) = ("Design".into(), TAKEN.into(), true),
                "cat" => (d.name, d.cat) = ("Launch plan".into(), Some(format!("{:x<26}", "catproj"))),
                _ => {}
            }
        }
    }

    pub fn ask_leave(&mut self, id: String, name: String, private: bool, archive: bool) {
        self.confirm_chan = Some(ChanConfirm { id, name, private, archive, typed: String::new(), busy: false, error: String::new() });
    }

    /// The answer to one page of a browse request (dropped unless it is the page the window asked for now).
    pub fn on_browse(&mut self, team: String, term: String, page: u32, seq: u64, result: Result<Vec<Channel>, String>) {
        let Some(d) = self.chans.as_mut().filter(|d| d.seq == seq && d.page == page && d.asked == (team, term)) else { return };
        d.loading = false;
        match result {
            Err(e) if page == 0 => d.list = Some(Err(clean_to(&e, 200))),
            Err(e) => d.more_err = clean_to(&e, 200),
            Ok(list) => {
                let mut rows = d.list.take().and_then(Result::ok).unwrap_or_default();
                let (before, full) = (rows.len(), list.len() >= BROWSE_PAGE);
                add_browse_rows(&mut rows, list);
                d.more = d.asked.1.is_empty() && full && rows.len() > before; // a page that adds nothing ends the list
                if !d.asked.1.is_empty() {
                    rows.sort_by_key(|r| r.title.to_lowercase()); // the search answers once, in no order
                }
                d.more &= rows.len() < BROWSE_MAX;
                let win = d.win;
                let ask = d.uncounted(&rows);
                (d.page, d.list) = (page + 1, Some(Ok(rows)));
                self.ask_counts(win, ask);
            }
        }
    }

    fn ask_counts(&self, win: u64, chunks: Vec<Vec<String>>) {
        for ids in chunks {
            self.cmd(Cmd::ChanCounts { win, ids });
        }
    }

    /// Member counts for rows of the window that asked (dropped if it is gone).
    pub fn on_chan_counts(&mut self, win: u64, counts: Vec<(String, i64)>) {
        if let Some(d) = self.chans.as_mut().filter(|d| d.win == win) {
            d.counts.extend(counts);
        }
    }

    /// A restore finished (dropped unless this window asked for it).
    pub fn on_restored(&mut self, team: String, id: String, win: u64, result: Result<Channel, String>) {
        if !self.logged_in {
            return;
        }
        let shown = self.chans.as_ref().is_some_and(|d| d.win == win);
        match result {
            Err(e) => {
                let e = clean_to(&format!("Could not restore the channel: {e}"), 240);
                match self.chans.as_mut().filter(|_| shown) {
                    Some(d) => (d.busy, d.error) = (false, e),
                    None => self.status = e,
                }
            }
            Ok(c) => {
                let name = clean_to(if c.display_name.is_empty() { &c.name } else { &c.display_name }, 64);
                if let Some(d) = self.chans.as_mut().filter(|_| shown) {
                    d.busy = false;
                    d.confirm_restore = None;
                    if let Some(Ok(rows)) = d.arch.as_mut() {
                        rows.retain(|r| r.id != id);
                    }
                    d.arch_asked.clear(); // an answer still on its way may list the channel: ask again
                }
                self.notice(format!("Restored # {name}. It is back in the sidebar if you are a member."));
                if self.team_id() == Some(team.as_str()) {
                    self.chan_owed = true;
                }
            }
        }
    }

    /// At most one channel-list refetch a second, however many channel events arrive.
    pub fn chan_refetch_tick(&mut self, ctx: &egui::Context) {
        if !self.chan_owed {
            return;
        }
        if !self.logged_in {
            self.chan_owed = false;
        } else if self.now - self.chan_fetched_at >= 1.0 {
            self.chan_owed = false;
            self.chan_fetched_at = self.now;
            if let Some(t) = self.team_id().map(String::from) {
                self.cmd(Cmd::Channels(t));
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// The answer to an archived-channels request (dropped unless the window is still asking for that team).
    pub fn on_archived(&mut self, team: String, seq: u64, result: Result<(Vec<Channel>, Option<String>), String>) {
        if let Some(d) = self.chans.as_mut().filter(|d| d.arch_asked == team && d.arch_seq == seq) {
            d.arch_note.clear();
            let rows = result.map(|(list, note)| {
                d.arch_note = clean_to(&note.unwrap_or_default(), 200);
                archived_rows(list)
            });
            let rows = rows.map_err(|e| clean_to(&e, 200));
            let (win, ask) = (d.win, rows.as_ref().map_or_else(|_| Vec::new(), |r| d.uncounted(r)));
            d.arch = Some(rows);
            self.ask_counts(win, ask);
        }
    }

    /// Everything kept for a channel I am no longer in: unread marks (the badge sums them), drafts, attachments, dialogs.
    pub(crate) fn forget_channel(&mut self, id: &str) {
        self.unread.remove(id);
        self.drafts.remove(id);
        self.dsync.base.remove(&format!("c:{id}")); // dropped, not deleted: the server hides it
        self.send.kept.remove(id);
        self.attach_stash.remove(id);
        self.send.unsent.retain(|u| u.channel != id);
        self.visits.forget(id);
        if self.confirm_chan.as_ref().is_some_and(|c| c.id == id) {
            self.confirm_chan = None;
        }
        self.close_notif_dialog_for(Some(id));
    }

    /// The open channel is gone from `self.channels`: its unsent text is dropped (returns whether there was any), then the next
    /// channel opens, or the view is emptied when there is none. The one cleanup for leaving, archiving and losing a channel.
    pub(crate) fn leave_current(&mut self) -> bool {
        let had = !self.draft.trim().is_empty() || !self.attachments.is_empty();
        (self.draft, self.attachments) = Default::default();
        self.send.opts = Default::default(); // the dropped text's settings are not kept for a return
        match next_after_leave(&self.channels, "") {
            Some(n) => self.open_channel(n),
            None => {
                self.drop_editor();
                self.close_thread();
                (self.current, self.comp) = (None, None);
                (self.details, self.jump) = (None, None);
                self.fl.close();
                self.unread_state.reset(false);
                self.posts.clear();
            }
        }
        had
    }

    /// A join, create, leave, archive or group request finished.
    pub fn on_chan_done(&mut self, team: String, act: ChanAct, id: String, result: Result<Option<Channel>, String>) {
        if !self.logged_in {
            return; // an answer from a session that has ended
        }
        let here = self.team_id() == Some(team.as_str());
        if act == ChanAct::Join && here && self.on_link_joined(&id, &result) {
            return;
        }
        match result {
            Err(e) => {
                let e = if act == ChanAct::Create && e.to_lowercase().contains("already exists") { TAKEN.to_string() } else { clean_to(&format!("Could not {}: {e}", act.verb()), 240) };
                // each failure goes to the window that made the request, and to the status line if that is closed
                let mut shown = false;
                match act {
                    ChanAct::Join | ChanAct::Create | ChanAct::Restore => {
                        if let Some(d) = self.chans.as_mut() {
                            (d.busy, d.error, shown) = (false, e.clone(), true);
                        }
                    }
                    ChanAct::Leave | ChanAct::Archive => {
                        if let Some(c) = self.confirm_chan.as_mut().filter(|c| c.id == id) {
                            (c.busy, c.error, shown) = (false, e.clone(), true);
                        }
                    }
                }
                if !shown {
                    self.status = e;
                }
                if act == ChanAct::Join && let Some(t) = self.team_id().map(String::from) {
                    self.cmd(Cmd::Channels(t)); // the join may have worked even though the follow-up read failed
                }
            }
            Ok(Some(c)) if here => {
                if safe_id(&c.id).is_err() {
                    self.status = "The server sent an unusable channel id.".into();
                    return;
                }
                if !self.channels.iter().any(|x| x.id == c.id) {
                    self.channels.push(c.clone());
                    self.chan_rev = self.chan_rev.wrapping_add(1);
                }
                // Only a window that is still open wants the channel opened (it was closed with Esc: do not pull the user away).
                if let Some(d) = self.chans.take() {
                    if act == ChanAct::Create && let Some(cat) = d.cat {
                        self.cats_move(&c.id, &cat); // shortcut: silent if a category write is in flight or the category is gone: the channel stays in Channels
                    }
                    self.open_channel(c.id);
                }
                if let Some(t) = self.team_id().map(String::from) {
                    self.cmd(Cmd::Channels(t)); // the server's list decides what the sidebar shows
                }
            }
            Ok(Some(_)) => self.chans = None, // the team was switched meanwhile: the new team's list is loaded by the switch
            Ok(None) => {
                if self.confirm_chan.as_ref().is_some_and(|c| c.id == id) {
                    self.confirm_chan = None;
                }
                if !here {
                    return;
                }
                self.channels.retain(|c| c.id != id);
                self.chan_rev = self.chan_rev.wrapping_add(1);
                if self.current.as_deref() == Some(id.as_str()) {
                    self.leave_current();
                }
                self.forget_channel(&id);
                self.cmd(Cmd::Channels(team));
            }
        }
    }

    /// Ctrl/Cmd+Shift+L: browse and join public channels, create one, or start a group message.
    pub fn chans_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.chans.take() else { return };
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let now = self.now;
        let settled = now - d.changed_at >= DEBOUNCE;
        if d.mode == Mode::Browse {
            let terms = d.query.trim().to_string();
            if d.asked != (team.clone(), terms.clone()) && (terms.is_empty() || settled) {
                d.asked = (team.clone(), terms.clone());
                (d.list, d.seq, d.page, d.more, d.loading, d.more_err) = (None, next_seq(), 0, false, true, String::new());
                self.cmd(Cmd::BrowseChannels { team: team.clone(), term: terms, page: 0, seq: d.seq });
            }
            if (d.kind == TypeFilter::Archived || d.show_archived) && d.arch_asked != team {
                d.arch_asked = team.clone();
                d.arch_seq = next_seq();
                self.cmd(Cmd::ArchivedChannels { team: team.clone(), seq: d.arch_seq });
            }
            if d.mine_of.as_ref() != Some(&(team.clone(), self.chan_rev)) {
                d.mine_of = Some((team.clone(), self.chan_rev));
                d.mine = self.channels.iter().filter(|c| c.kind == "P" && safe_id(&c.id).is_ok()).cloned().map(chan_row).collect();
                d.mine.sort_by(|a, b| a.key.cmp(&b.key));
                let mine = std::mem::take(&mut d.mine);
                let ask = d.uncounted(&mine);
                d.mine = mine;
                self.ask_counts(d.win, ask);
            }
            if d.query.trim() != d.asked.1 {
                ui.ctx().request_repaint_after(Duration::from_millis(400)); // wake up when the debounce has passed
            }
        }
        let joined: HashSet<&str> = self.channels.iter().map(|c| c.id.as_str()).collect();
        let mut act: Option<ChanAct> = None;
        let mut join_id = String::new();
        let mut to_dm = false;
        let mut want_more = false;
        let (mut ask_restore, mut cancel_restore) = (None::<String>, false);
        // what a row of a joined channel was clicked for
        let mut go: Option<crate::rowmenu::RowAct> = None;
        let mut open: Option<String> = None;
        let taken: Vec<&str> = self.channels.iter().filter(|c| c.kind == "O" || c.kind == "P").map(|c| c.name.as_str()).collect();
        let (can_pub, can_priv) = (self.may_create_channel(false), self.may_create_channel(true));
        let can_restore = self.may_restore_channel();
        let cats: Vec<(&str, &str)> = if self.cats.active() { self.cats.list.iter().filter(|c| crate::categories::can_move_to(c.kind, "O")).map(|c| (c.id.as_str(), c.name.as_str())).collect() } else { Vec::new() };
        let home = crate::categories::home_id(&self.cats.list, "O").map(str::to_string);
        let team_name = self.teams.get(self.team).map_or("", |t| t.name.as_str()).to_string();
        let server = self.server.clone();
        let mut ready = false;
        let dirty = d.mode == Mode::Create && !(d.name.trim().is_empty() && d.purpose.trim().is_empty());
        let title = if d.mode == Mode::Create { "Create a new channel" } else { "Browse channels" };
        let resp = crate::dialog::Dialog::new("chans", title).keep_on_backdrop().dirty(dirty).size(crate::dialog::Size::Medium).height(580.0).actions().show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let focus = std::mem::take(&mut d.focus);
                match d.mode {
                    Mode::Browse => {
                        let r = crate::kit::search_field(ui, ui.make_persistent_id("chans-q"), &mut d.query, "Search channels", 100);
                        if r.changed() {
                            d.changed_at = now;
                        }
                        if focus {
                            r.request_focus();
                        }
                        let before = (d.kind, d.show_archived, d.hide_joined);
                        crate::kit::tabs(ui, &mut d.kind, &[(TypeFilter::All, "All"), (TypeFilter::Public, "Public"), (TypeFilter::Private, "Private"), (TypeFilter::Archived, "Archived")]);
                        let empty = Vec::new();
                        let public = d.list.as_ref().and_then(|l| l.as_ref().ok()).unwrap_or(&empty);
                        let arch = d.arch.as_ref().and_then(|l| l.as_ref().ok()).unwrap_or(&empty);
                        let pages = matches!(d.kind, TypeFilter::All | TypeFilter::Public);
                        // shortcut: the rows are merged and filtered again every frame (5000 public rows at most, only while this window is open); keep the result when it shows
                        let rows = view(d.kind, d.show_archived, d.hide_joined, &d.asked.1, public, &d.mine, arch, &joined, d.more);
                        // the list that the chosen type waits for
                        let wait = match d.kind {
                            TypeFilter::Archived => Some(("archived channels", &d.arch)),
                            TypeFilter::Private => None,
                            _ => Some(("channels", &d.list)),
                        };
                        let waiting = wait.is_some_and(|w| !matches!(w.1, Some(Ok(_))));
                        let arch_loading = (d.kind == TypeFilter::Archived || d.show_archived) && d.arch.is_none();
                        ui.horizontal(|ui| {
                            ui.label(crate::kit::caption(&result_count(rows.len(), waiting || arch_loading || (pages && d.more))));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.checkbox(&mut d.hide_joined, "Hide joined");
                                if d.kind != TypeFilter::Archived {
                                    let mut hide = !d.show_archived;
                                    if ui.checkbox(&mut hide, "Hide archived").changed() {
                                        d.show_archived = !hide;
                                    }
                                }
                            });
                        });
                        // what is drawn after the list is reserved first, so it never runs into the footer
                        let total = public.len();
                        let paging = pages && matches!(d.list, Some(Ok(_))) && (d.more || d.loading || !d.more_err.is_empty() || total >= BROWSE_MAX);
                        let arch_err = d.arch.as_ref().and_then(|l| l.as_ref().err()).filter(|_| d.show_archived && d.kind != TypeFilter::Archived);
                        let arch_note = !d.arch_note.is_empty() && (d.show_archived || d.kind == TypeFilter::Archived);
                        let after = if arch_note { crate::kit::BANNER_H } else { 0.0 } + if d.error.is_empty() { 0.0 } else { crate::kit::BANNER_H } + if paging { crate::kit::BANNER_H } else { 0.0 } + if arch_err.is_some() { crate::kit::BANNER_H } else { 0.0 };
                        // the list still loading (or refused) is said above; the rows already here are drawn all the same
                        match wait {
                            Some((_, None)) => drop(ui.label(crate::kit::muted("Loading…"))),
                            Some((what, Some(Err(e)))) => crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not list {what}: {e}")),
                            _ => {}
                        }
                        let list_h = crate::kit::list_height(ui, after);
                        if rows.is_empty() && !waiting && !arch_loading && !(pages && (d.more || d.loading)) {
                            crate::kit::empty_state(ui, Icon::Compass, "No channels found");
                        }
                        // only the rows on screen are drawn; the next page is asked for when the end is near (or nothing is left to show)
                        let ready = pages && d.more && !d.loading && d.more_err.is_empty();
                        crate::kit::scroll_top(egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]), first).show_rows(ui, 44.0, rows.len(), |ui, range| {
                            want_more |= ready && near_end(range.end, rows.len());
                            for r in &rows[range] {
                                let in_it = !r.archived && joined.contains(r.id.as_str());
                                let asking = r.archived && d.confirm_restore.as_deref() == Some(r.id.as_str());
                                let note = if asking { format!("{}: restore that channel for its members?", r.name) } else { row_note(in_it, d.counts.get(&r.id).copied(), r) };
                                let clicked = crate::kit::list_row(ui, &r.title, 44.0, false, |ui, row| {
                                    row.actions(ui, |ui| {
                                        if asking {
                                            if crate::kit::primary(ui, "Restore", !d.busy) {
                                                (act, join_id) = (Some(ChanAct::Restore), r.id.clone());
                                            }
                                            cancel_restore |= crate::kit::secondary(ui, "Cancel", true);
                                        } else if r.archived {
                                            if can_restore && crate::kit::secondary(ui, "Restore…", !d.busy) {
                                                ask_restore = Some(r.id.clone());
                                            }
                                        } else if in_it {
                                            if crate::kit::secondary(ui, "Add members…", true) {
                                                go = Some(crate::rowmenu::RowAct::AddMembers(r.id.clone()));
                                            }
                                        } else if crate::kit::secondary(ui, "Join", !d.busy) {
                                            (act, join_id) = (Some(ChanAct::Join), r.id.clone());
                                        }
                                    });
                                    row.text(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            ui.add(egui::Label::new(RichText::new(format!("{} {}", if r.private { "🔒" } else { "#" }, r.title)).strong().color(pal().text)).truncate());
                                            if !note.is_empty() {
                                                ui.add(egui::Label::new(crate::kit::caption(&note)).truncate());
                                            }
                                        });
                                    });
                                })
                                .clicked();
                                if clicked && in_it {
                                    open = Some(r.id.clone());
                                }
                            }
                        });
                        if paging {
                            if d.loading {
                                ui.label(crate::kit::caption("Loading more channels…"));
                            } else if !d.more_err.is_empty() {
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(crate::kit::caption(&format!("Could not load more: {}", d.more_err))).truncate());
                                    want_more |= crate::kit::secondary(ui, "Try again", true);
                                });
                            } else if total >= BROWSE_MAX {
                                ui.label(crate::kit::caption(&format!("Only the first {BROWSE_MAX} channels are listed: type more of the name to narrow them.")));
                            }
                        }
                        if arch_note {
                            ui.add(egui::Label::new(crate::kit::caption(&d.arch_note)).truncate());
                        }
                        if let Some(e) = arch_err {
                            crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not list archived channels: {e}"));
                        }
                        if !d.error.is_empty() {
                            crate::kit::banner(ui, crate::kit::Tone::Error, &d.error);
                        }
                        // (last: the rows above borrow what this resets)
                        if (d.kind, d.show_archived, d.hide_joined) != before {
                            d.filters_changed(before.0);
                            ui.ctx().request_repaint(); // the request goes out at the top of the next frame
                        }
                    }
                    Mode::Create => {
                        let list_h = crate::kit::list_height(ui, 0.0);
                        egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
                            let kind = effective_private(d.private, can_pub, can_priv);
                            let before = (d.name.clone(), d.url.clone(), d.private);
                            let display = d.name.trim().to_string();
                            let name_err = if display.is_empty() { String::new() } else { check_display_name(&display).err().unwrap_or_default() };
                            let server_err = if d.error.starts_with(TAKEN) { "" } else { d.error.as_str() }; // the server's other refusals (no permission) belong to the name
                            let r = crate::kit::Field::new("Channel name", &mut d.name).max(64).error(if name_err.is_empty() { server_err } else { &name_err }).show(ui);
                            crate::kit::focus_open(ui, &r, first || focus);
                            let mut enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if !d.url_edited {
                                d.url = slug(d.name.trim()).unwrap_or_default();
                                d.url_edit |= d.name.trim().chars().count() >= 2 && d.url.is_empty(); // nothing usable in the name: the web name is typed
                            }
                            let shown = !(d.name.trim().is_empty() && !d.url_edited);
                            let url_err = if !shown { String::new() } else { url_problem(&d.url, &taken).or_else(|| d.error.starts_with(TAKEN).then(|| TAKEN.to_string())).unwrap_or_default() };
                            let preview = url_preview(&server, &team_name, &d.url);
                            if d.url_edit {
                                let r = crate::kit::Field::new("Web name", &mut d.url).max(64).help(&preview).error(&url_err).show(ui);
                                enter |= crate::kit::entered_keep(ui, &r);
                                if r.changed() {
                                    d.url.make_ascii_lowercase();
                                    d.url_edited = !d.url.is_empty(); // emptied: it follows the name again
                                }
                            } else {
                                ui.allocate_ui_with_layout(vec2(ui.available_width(), 20.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.link(RichText::new("Edit").size(crate::kit::CAPTION)).on_hover_text("Edit the web name").clicked() {
                                        d.url_edit = true;
                                    }
                                    ui.add(egui::Label::new(crate::kit::caption(&preview)).truncate());
                                });
                                if !url_err.is_empty() {
                                    ui.label(RichText::new(&url_err).size(crate::kit::CAPTION).color(pal().error));
                                }
                            }
                            match kind {
                                None => crate::kit::banner(ui, crate::kit::Tone::Error, "You do not have permission to create channels."),
                                Some(private) => {
                                    d.private = private;
                                    if can_pub && can_priv {
                                        if crate::kit::radio_row(ui, !d.private, "Public channel", "Anyone can join").clicked() {
                                            d.private = false;
                                        }
                                        if crate::kit::radio_row(ui, d.private, "Private channel", "Only invited members").clicked() {
                                            d.private = true;
                                        }
                                    } else {
                                        ui.label(crate::kit::caption(if private { "New channels you create are private: only invited members can join." } else { "New channels you create are public: anyone can join." }));
                                    }
                                }
                            }
                            crate::kit::Field::new("Purpose (optional)", &mut d.purpose).max(250).rows(2).show(ui);
                            if !cats.is_empty() {
                                let pick = d.cat.clone().or_else(|| home.clone());
                                let shown = cats.iter().find(|(id, _)| Some(*id) == pick.as_deref()).map_or("Channels", |(_, n)| *n);
                                ui.add_space(crate::kit::sp::S1);
                                ui.label(crate::kit::caption("Add to category"));
                                egui::ComboBox::from_id_salt("chan-cat").selected_text(shown).width(ui.available_width()).show_ui(ui, |ui| {
                                    for (id, name) in &cats {
                                        if ui.selectable_label(Some(*id) == pick.as_deref(), *name).clicked() {
                                            d.cat = Some(id.to_string());
                                        }
                                    }
                                });
                            }
                            if (d.name.clone(), d.url.clone(), d.private) != before {
                                d.error.clear(); // what was refused may be fine now
                            }
                            ready = kind.is_some() && check_display_name(&d.name).is_ok() && url_problem(&d.url, &taken).is_none() && !d.busy;
                            if enter && ready {
                                act = Some(ChanAct::Create);
                            }
                        });
                    }
                }
            });
            dlg.footer(ui, |ui| {
                let before = d.mode;
                if d.mode == Mode::Create {
                    if crate::kit::primary(ui, "Create channel", ready) {
                        act = Some(ChanAct::Create);
                    }
                    if crate::kit::secondary(ui, "Back to browse", true) {
                        d.mode = Mode::Browse;
                    }
                } else if (can_pub || can_priv) && crate::kit::primary(ui, "Create New Channel", true) {
                    d.mode = Mode::Create;
                }
                if d.mode != before {
                    (d.focus, d.error, d.confirm_restore) = (true, String::new(), None);
                    if matches!(d.list, Some(Err(_))) {
                        d.asked = Default::default(); // a failed list is asked again when it is shown again
                    }
                    d.arch_asked.clear(); // and the archived one is read again
                }
                // the old "New group message" tab: people are picked in the Direct Messages window now
                to_dm = crate::kit::secondary(ui, "Direct messages…", true);
            });
        });
        if want_more && d.more && !d.loading {
            (d.loading, d.more_err) = (true, String::new());
            self.cmd(Cmd::BrowseChannels { team: team.clone(), term: d.asked.1.clone(), page: d.page, seq: d.seq });
        }
        if ask_restore.is_some() {
            d.confirm_restore = ask_restore;
        }
        if cancel_restore {
            d.confirm_restore = None;
        }
        match act {
            Some(ChanAct::Join) => self.cmd(Cmd::Join { team, id: join_id }),
            Some(ChanAct::Restore) => self.cmd(Cmd::Restore { team, id: join_id, win: d.win }),
            Some(ChanAct::Create) if ready => self.cmd(Cmd::CreateChannel { team, name: d.url.trim().to_string(), display: d.name.trim().to_string(), purpose: d.purpose.trim().to_string(), private: d.private }),
            _ => act = None,
        }
        if act.is_some() {
            (d.busy, d.error) = (true, String::new());
        }
        if to_dm {
            self.open_dm();
        } else if let Some(a) = go {
            self.row_apply(ui.ctx(), a); // closes this window: the channel opens with its details, where people are added
        } else if let Some(id) = open {
            self.open_channel(id);
        } else if !resp.close {
            self.chans = Some(d);
        }
    }

    /// Confirm leaving or archiving the open channel.
    pub fn chan_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut c) = self.confirm_chan.take() else { return };
        let team = self.team_id().map(str::to_string);
        let mut go = false;
        let mut cancel = false;
        let title = if c.archive { format!("Archive # {} for everyone?", c.name) } else { format!("Leave {} channel # {}?", if c.private { "private" } else { "public" }, c.name) };
        let out = crate::dialog::Dialog::new("confirm_chan", &title).keep_on_backdrop().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                if c.archive {
                    ui.label(crate::kit::muted("Nobody can post in it any more and it leaves everyone's sidebar. This cannot be undone from here."));
                    let prompt = format!("Type {} to confirm", confirm_word(&c.name));
                    crate::kit::Field::new(&prompt, &mut c.typed).max(130).show(ui);
                } else {
                    let how = if c.private { "It is private: you can only come back if someone adds you again." } else { "You can join it again from Browse channels." };
                    ui.label(crate::kit::muted(&format!("You stop getting its messages. {how}")));
                }
                if !c.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &c.error);
                }
            });
            dlg.footer(ui, |ui| {
                let ready = !c.busy && (!c.archive || c.typed.trim() == confirm_word(&c.name)); // after the body: it has the text of this frame
                go = crate::kit::danger(ui, if c.archive { "Archive channel" } else { "Leave channel" }, ready);
                cancel = crate::kit::secondary(ui, "Cancel", true);
            });
        });
        let go = go && !c.busy && (!c.archive || c.typed.trim() == confirm_word(&c.name));
        if go && let Some(team) = team {
            c.busy = true;
            c.error.clear();
            self.cmd(if c.archive { Cmd::Archive { team, id: c.id.clone() } } else { Cmd::Leave { team, id: c.id.clone() } });
        }
        if !cancel && !out.close {
            self.confirm_chan = Some(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chan(id: &str, name: &str, kind: &str) -> Channel {
        serde_json::from_value(serde_json::json!({"id": id, "display_name": name, "name": name, "type": kind})).unwrap()
    }

    #[test]
    fn archiving_asks_for_the_name_or_a_fixed_word() {
        assert_eq!(confirm_word(" design "), "design");
        assert_eq!(confirm_word(""), "ARCHIVE");
        assert_eq!(confirm_word("de\u{200B}sign"), "ARCHIVE");
        for c in ['\u{061C}', '\u{00AD}', '\u{FE0F}', '\u{E0100}'] {
            assert_eq!(confirm_word(&format!("a{c}b")), "ARCHIVE", "{c:?}");
        }
    }

    #[test]
    fn url_names_come_from_display_names() {
        assert_eq!(slug("Design Review").as_deref(), Some("design-review"));
        assert_eq!(slug("  Q4 -- Plans!! ").as_deref(), Some("q4-plans"));
        assert_eq!(slug("snake_case ok").as_deref(), Some("snake_case-ok"));
        assert_eq!(slug("__x__y__").as_deref(), Some("x__y"));
        assert_eq!(slug("Café Ünï").as_deref(), Some("cafe-uni"));
        assert_eq!(slug("Straße Ærø").as_deref(), Some("strasse-aero"));
        assert_eq!(slug("cafe\u{301} au lait").as_deref(), Some("cafe-au-lait")); // decomposed accent
        assert_eq!(slug("Ł"), None); // one letter: too short
    }

    #[test]
    fn unusable_names_give_none() {
        for s in ["", "   ", "日本語", "!!!", "a", "-a-", "😀😀"] {
            assert_eq!(slug(s), None, "{s:?}");
        }
        assert_eq!(slug("ab").as_deref(), Some("ab"));
    }

    #[test]
    fn long_names_are_cut_to_64_without_a_trailing_hyphen() {
        let s = slug(&"x".repeat(200)).unwrap();
        assert_eq!(s.len(), 64);
        let s = slug(&format!("{} {}", "a".repeat(63), "b".repeat(10))).unwrap(); // the cut lands on the hyphen
        assert_eq!(s, "a".repeat(63));
        assert!(slug(&format!("{}日", "a".repeat(100))).unwrap().len() == 64);
    }

    #[test]
    fn slug_output_is_always_a_valid_server_name() {
        for s in ["Hello, World", "ＡＢＣ ｄｅｆ", "a\u{202E}b c", "İstanbul", "x\u{0}y\nz", "UPPER lower 123", "_a_"] {
            if let Some(n) = slug(s) {
                assert!((2..=64).contains(&n.len()), "{n}");
                assert!(n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'), "{n}");
                assert!(n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.ends_with(|c: char| c.is_ascii_alphanumeric()), "{n}");
            }
        }
    }

    #[test]
    fn a_web_name_is_refused_when_reserved_or_taken() {
        let taken = ["design", "ops"];
        assert_eq!(url_problem("new-one", &taken), None);
        for t in ["design", "town-square", "off-topic"] {
            assert_eq!(url_problem(t, &taken).as_deref(), Some(TAKEN), "{t}");
        }
        assert!(url_problem("a", &taken).is_some() && url_problem("-ab", &taken).is_some() && url_problem("Ab", &taken).is_some());
        assert_eq!(url_problem(" design ", &taken).as_deref(), Some(TAKEN)); // the name sent is trimmed
    }

    #[test]
    fn the_kind_follows_what_i_may_create() {
        assert_eq!(effective_private(true, true, true), Some(true));
        assert_eq!(effective_private(false, true, true), Some(false));
        assert_eq!(effective_private(true, true, false), Some(false));
        assert_eq!(effective_private(false, false, true), Some(true));
        assert_eq!(effective_private(false, false, false), None);
    }

    #[test]
    fn the_preview_has_the_host_team_and_name() {
        assert_eq!(url_preview("https://chat.example.com/", "eng", "ops"), "chat.example.com/eng/channels/ops");
        assert_eq!(url_preview("http://localhost:8065", "t", ""), "localhost:8065/t/channels/");
    }

    #[test]
    fn the_plus_menus_have_the_web_lines_in_order() {
        use Plus::*;
        assert_eq!(plus_items(true, true), [NewChannel, Browse, DirectMessage, NewCategory, Invite]);
        assert_eq!(plus_items(true, false), [NewChannel, Browse, DirectMessage, Invite], "no category line outside categories mode");
        assert_eq!(plus_items(false, true), [NewChannel, Browse, DirectMessage], "the Add Channels row has the first three");
        assert!(Browse.shortcut().unwrap().ends_with("+Shift+L") && DirectMessage.shortcut().unwrap().ends_with("+Shift+K") && NewChannel.shortcut().is_none());
    }

    #[test]
    fn names_are_checked_like_the_server() {
        assert_eq!(check_display_name("  Ab ").as_deref(), Ok("Ab"));
        assert!(check_display_name("a").is_err() && check_display_name("   ").is_err() && check_display_name(&"x".repeat(65)).is_err());
        assert!(check_display_name(&"é".repeat(64)).is_ok()); // characters, not bytes
        for ok in ["ab", "a-b_c9", &"x".repeat(64)] {
            assert!(check_url_name(ok).is_ok(), "{ok}");
        }
        for bad in ["a", "Ab", "a b", "-ab", "ab_", "日本", "a/../b", &"x".repeat(65)] {
            assert!(check_url_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_rename_sends_only_what_changed() {
        assert_eq!(rename_body("Old", "old", " Old ", "old"), Ok(None));
        assert_eq!(rename_body("Old", "old", "New", "old").unwrap().unwrap(), serde_json::json!({"display_name": "New"}));
        assert_eq!(rename_body("Old", "old", "New", "new").unwrap().unwrap(), serde_json::json!({"display_name": "New", "name": "new"}));
        assert_eq!(rename_body("X", "old", "X", "old"), Ok(None)); // an unchanged short or odd old name is not an error
        assert!(rename_body("Old", "old", "N", "new").is_err() && rename_body("Old", "old", "New", "N e w").is_err());
    }

    #[test]
    fn archived_rows_keep_public_and_private_safe_unique_sorted_clean() {
        let mut evil = chan("e1", "x", "P");
        evil.display_name = "Zeta\u{202E}\nchan".into();
        let rows = archived_rows(vec![chan("b1", "beta", "O"), evil, chan("d1", "dm", "D"), chan("a1", "Alpha", "P"), chan("b1", "beta", "O"), chan("bad/id", "x", "O")]);
        assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.private)).collect::<Vec<_>>(), [("a1", true), ("b1", false), ("e1", true)]);
        assert_eq!(rows[2].title, "Zetachan");
    }

    #[test]
    fn the_filters_decide_what_is_listed() {
        let rows = |v: &[(&str, &str)]| v.iter().map(|(n, k)| chan_row(chan(n, n, k))).collect::<Vec<_>>();
        let public = rows(&[("b", "O"), ("d", "O")]);
        let mine = rows(&[("a", "P"), ("c", "P"), ("z", "P")]);
        let arch = archived_rows(vec![chan("e", "e", "O"), chan("aa", "aa", "P")]);
        let joined: HashSet<&str> = ["a", "c", "d", "z"].into();
        let ids = |kind, show, hide, term: &str, more| view(kind, show, hide, term, &public, &mine, &arch, &joined, more).iter().map(|r| r.id.clone()).collect::<Vec<_>>().join(" ");
        use TypeFilter::*;
        assert_eq!(ids(All, false, false, "", false), "a b c d z");
        assert_eq!(ids(All, false, false, "", true), "a b c d", "nothing past the last public row while pages remain");
        assert_eq!(ids(All, true, false, "", false), "a aa b c d e z");
        assert_eq!(ids(All, false, true, "", false), "b");
        assert_eq!(ids(Public, true, false, "", false), "b d e");
        assert_eq!(ids(Private, false, false, "", true), "a c z");
        assert_eq!(ids(Private, true, false, "", false), "a aa c z");
        assert_eq!(ids(Archived, false, false, "", false), "aa e");
        assert_eq!(ids(Private, false, false, "Z", false), "z", "my own rows are filtered here; the public ones by the server");
    }

    #[test]
    fn a_changed_channel_is_listed_once() {
        let public = vec![chan_row(chan("a", "a", "O")), chan_row(chan("b", "b", "O"))]; // older than what follows
        let mine = vec![chan_row(chan("a", "a", "P")), chan_row(chan("c", "c", "P"))];
        let arch = archived_rows(vec![chan("b", "b", "O"), chan("c", "c", "P")]);
        let none = HashSet::new();
        let ids = |kind, show| view(kind, show, false, "", &public, &mine, &arch, &none, false).iter().map(|r| (r.id.as_str(), r.private, r.archived)).collect::<Vec<_>>();
        assert_eq!(ids(TypeFilter::All, true), [("a", true, false), ("b", false, true), ("c", true, true)]);
        assert_eq!(ids(TypeFilter::Public, false), [("b", false, false)], "a became private: not public any more");
    }

    #[test]
    fn changing_filters_asks_failed_lists_again() {
        let failed = || Some(Err("x".to_string()));
        let asked = ("t".to_string(), String::new());
        let mut d = ChanDlg { list: failed(), arch: failed(), asked: asked.clone(), arch_asked: "t".into(), ..Default::default() };
        d.filters_changed(TypeFilter::All); // a checkbox: the public list waits for a type change
        assert!(d.asked == asked && d.arch.is_none() && d.arch_asked.is_empty());
        d.kind = TypeFilter::Public;
        d.filters_changed(TypeFilter::All);
        assert_eq!(d.asked, Default::default());
        (d.kind, d.arch, d.arch_asked) = (TypeFilter::Archived, Some(Ok(vec![])), "t".into());
        d.filters_changed(TypeFilter::Public);
        assert!(d.arch_asked.is_empty() && d.arch.is_some(), "read again, the old rows stay meanwhile");
    }

    #[test]
    fn the_count_is_marked_while_more_is_coming() {
        assert_eq!([result_count(0, true), result_count(0, false), result_count(1, false), result_count(1, true), result_count(5, true)], ["", "0 results", "1 result", "1+ results", "5+ results"]);
    }

    #[test]
    fn a_row_says_archived_joined_and_how_many() {
        let mut r = chan_row(chan("a", "a", "O"));
        assert_eq!(row_note(false, None, &r), "");
        assert_eq!(row_note(true, Some(1), &r), "Joined · 1 member");
        r.purpose = "why".into();
        r.archived = true;
        assert_eq!(row_note(false, Some(12), &r), "Archived · 12 members · why");
    }

    #[test]
    fn member_counts_are_asked_once_in_page_sized_requests() {
        let mut d = ChanDlg::default();
        let rows: Vec<ChanRow> = page_of(0, BROWSE_PAGE + 1).into_iter().map(chan_row).collect();
        assert_eq!(d.uncounted(&rows).iter().map(Vec::len).collect::<Vec<_>>(), [BROWSE_PAGE, 1]);
        assert!(d.uncounted(&rows).is_empty());
    }

    #[test]
    fn browse_rows_keep_public_safe_unique_channels_clean_and_capped() {
        let mut evil = chan("e1", "x", "O");
        evil.display_name = "Zeta\u{202E}\nchan".into();
        evil.purpose = format!("line one\n  line two {}", "p".repeat(500));
        let list = vec![chan("b1", "beta", "O"), chan("p1", "secret", "P"), chan("a1", "Alpha", "O"), chan("b1", "beta", "O"), chan("bad id/..", "x", "O"), chan("d1", "dm", "D"), evil];
        let mut rows = vec![];
        add_browse_rows(&mut rows, list);
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["b1", "a1", "e1"], "the server's order is kept");
        assert_eq!(rows[2].title, "Zetachan");
        assert!(rows[2].purpose.starts_with("line one line two p") && rows[2].purpose.chars().count() == 121);
        add_browse_rows(&mut rows, vec![chan("a1", "Alpha", "O"), chan("c1", "gamma", "O")]); // a later page: a repeat is not listed twice
        assert_eq!(rows.len(), 4);
        let many: Vec<Channel> = (0..BROWSE_MAX + 10).map(|n| chan(&format!("m{n}"), "m", "O")).collect();
        add_browse_rows(&mut rows, many);
        assert_eq!(rows.len(), BROWSE_MAX);
        add_browse_rows(&mut rows, vec![chan("z9", "z", "O")]);
        assert_eq!(rows.len(), BROWSE_MAX, "the cap holds on later pages");
    }

    fn page_of(from: usize, n: usize) -> Vec<Channel> {
        (from..from + n).map(|i| chan(&format!("p{i}"), &format!("c{i}"), "O")).collect()
    }

    #[test]
    fn browse_pages_load_on_demand_and_stale_answers_are_dropped() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        run(&mut app, &ctx, 1280.0, 3);
        app.open_chans();
        let team = app.team_id().unwrap().to_string();
        let ask = |app: &App| { let d = app.chans.as_ref().unwrap(); (d.seq, d.page, d.asked.1.clone()) };
        app.chans.as_mut().unwrap().asked = (team.clone(), String::new());
        let seq = next_seq();
        let d = app.chans.as_mut().unwrap();
        (d.seq, d.loading) = (seq, true);
        app.on_browse(team.clone(), String::new(), 0, seq, Ok(page_of(0, BROWSE_PAGE)));
        let d = app.chans.as_ref().unwrap();
        assert!(d.more && !d.loading && d.page == 1);
        // the same page again, a page of another request and a page out of turn change nothing
        app.on_browse(team.clone(), String::new(), 0, seq, Ok(page_of(1000, 5)));
        app.on_browse(team.clone(), String::new(), 1, seq + 1, Ok(page_of(1000, 5)));
        app.on_browse(team.clone(), String::new(), 2, seq, Ok(page_of(1000, 5)));
        assert_eq!(app.chans.as_ref().unwrap().list.as_ref().unwrap().as_ref().unwrap().len(), BROWSE_PAGE);
        // a failed later page keeps the rows and can be asked again; a short page ends the list
        app.on_browse(team.clone(), String::new(), 1, seq, Err("boom".into()));
        let d = app.chans.as_ref().unwrap();
        assert!(d.more && d.more_err == "boom" && d.page == 1 && d.list.as_ref().unwrap().is_ok());
        app.on_browse(team.clone(), String::new(), 1, seq, Ok(page_of(BROWSE_PAGE, 7)));
        let d = app.chans.as_ref().unwrap();
        assert!(!d.more && d.page == 2 && d.list.as_ref().unwrap().as_ref().unwrap().len() == BROWSE_PAGE + 7);
        // a new filter is a new request: the old answers no longer fit
        app.chans.as_mut().unwrap().query = "ab".into();
        app.chans.as_mut().unwrap().changed_at = -10.0;
        run(&mut app, &ctx, 1280.0, 3);
        let (seq2, page, term) = ask(&app);
        assert!(seq2 != seq && page == 0 && term == "ab");
        app.on_browse(team.clone(), String::new(), 2, seq, Ok(page_of(0, 3)));
        assert!(app.chans.as_ref().unwrap().list.is_none());
        app.on_browse(team, "ab".into(), 0, seq2, Ok(vec![chan("z1", "Zed", "O"), chan("a1", "alpha", "O")]));
        let d = app.chans.as_ref().unwrap();
        assert!(!d.more, "a search has no more pages");
        assert_eq!(d.list.as_ref().unwrap().as_ref().unwrap().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a1", "z1"]);
    }

    #[test]
    fn the_next_page_is_asked_for_near_the_end_of_the_rows() {
        assert!(near_end(0, 0), "an empty list asks");
        assert!(near_end(10, 40) && near_end(39, 40) && near_end(5, 20), "few rows: always near the end");
        assert!(!near_end(10, 500) && near_end(470, 500), "many rows: only near the end");
    }

    #[test]
    fn a_page_that_adds_nothing_ends_the_list() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        run(&mut app, &ctx, 1280.0, 3);
        app.open_chans();
        let team = app.team_id().unwrap().to_string();
        let seq = next_seq();
        let d = app.chans.as_mut().unwrap();
        (d.asked, d.seq, d.loading) = ((team.clone(), String::new()), seq, true);
        app.on_browse(team.clone(), String::new(), 0, seq, Ok(page_of(0, BROWSE_PAGE)));
        assert!(app.chans.as_ref().unwrap().more);
        app.on_browse(team, String::new(), 1, seq, Ok(page_of(0, BROWSE_PAGE))); // a full page of repeats (a proxy that ignores `page`)
        let d = app.chans.as_ref().unwrap();
        assert!(!d.more && d.list.as_ref().unwrap().as_ref().unwrap().len() == BROWSE_PAGE);
    }

    #[test]
    fn after_leaving_prefer_town_square_then_public_then_private() {
        let cs = vec![chan("1", "zz", "O"), chan("2", "town-square", "O"), chan("3", "aa", "P"), chan("4", "dm", "D")];
        assert_eq!(next_after_leave(&cs, "1").as_deref(), Some("2"));
        assert_eq!(next_after_leave(&cs, "2").as_deref(), Some("1"));
        assert_eq!(next_after_leave(&cs[2..], "3").as_deref(), Some("4"));
        assert_eq!(next_after_leave(&cs[2..3], "3"), None);
        assert_eq!(next_after_leave(&[], "x"), None);
    }

    /// The real window, `frames` frames, at `width` x 800; returns what `icons::SEEN` recorded in the last one.
    fn run(app: &mut App, ctx: &egui::Context, width: f32, frames: usize) -> Vec<(String, egui::Rect)> {
        for _ in 0..frames {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            std::thread::sleep(Duration::from_millis(25)); // a window rises in 0.16 s: let it settle before its place is compared
            let time = Some(START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64());
            let input = egui::RawInput { time, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
            app.demo_tick(ctx);
        }
        crate::icons::SEEN.with(|s| s.borrow().clone())
    }

    #[test]
    fn the_header_plus_clears_the_team_name_and_about_even_for_a_long_team_name() {
        for name in ["Team America", "A very long team name that has to be cut off before the plus button, however long it is"] {
            let ctx = egui::Context::default();
            let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
            run(&mut app, &ctx, 1280.0, 3);
            assert!(app.logged_in);
            app.teams[app.team].display_name = name.into();
            let seen = run(&mut app, &ctx, 1280.0, 3);
            let get = |n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r).unwrap_or_else(|| panic!("{n} was not drawn"));
            let (plus, team) = (get("Create or browse"), get("team name"));
            let (side, about_left) = (64.0, 64.0 + 260.0 - 62.0);
            assert_eq!((plus.width(), plus.height()), (28.0, 28.0));
            assert!(team.right() <= plus.left() - 3.0, "{name}: the team name {team:?} runs into the plus {plus:?}");
            assert!(plus.right() <= about_left - 3.0, "{name}: the plus {plus:?} touches About (at {about_left})");
            assert!(plus.left() >= side && plus.top() >= 0.0 && plus.bottom() <= crate::sidebar::SIDEBAR_HEAD, "{plus:?} leaves the header");
        }
    }

    #[test]
    fn the_create_window_keeps_its_size_whatever_it_shows() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        run(&mut app, &ctx, 1280.0, 3);
        let close = |seen: Vec<(String, egui::Rect)>| seen.iter().find(|(l, _)| l == "Close").map(|(_, r)| *r).expect("a close button");
        app.open_chans_create();
        let empty = close(run(&mut app, &ctx, 1280.0, 12));
        {
            let d = app.chans.as_mut().unwrap();
            d.name = "x".into(); // too short: an error line appears
            d.url_edit = true;
        }
        let with_error = close(run(&mut app, &ctx, 1280.0, 12));
        app.chans.as_mut().unwrap().name = "Design review".into();
        app.chans.as_mut().unwrap().error = TAKEN.into();
        let taken = close(run(&mut app, &ctx, 1280.0, 12));
        app.chans.as_mut().unwrap().mode = Mode::Browse;
        app.chans.as_mut().unwrap().show_archived = true;
        let browse = close(run(&mut app, &ctx, 1280.0, 12));
        assert!(empty == with_error && empty == taken && empty == browse, "the window moved: {empty:?} {with_error:?} {taken:?} {browse:?}");
    }

    #[test]
    fn enter_in_either_name_box_creates_the_channel() {
        for web_name in [false, true] {
            let ctx = egui::Context::default();
            let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
            let send = |app: &mut App, ctx: &egui::Context, events| {
                let time = Some(ctx.input(|i| i.time)); // `run` has a real clock: egui panics if it goes back
                let input = egui::RawInput { events, time, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
                ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
            };
            run(&mut app, &ctx, 1280.0, 3);
            app.open_chans_create();
            app.chans.as_mut().unwrap().url_edit = web_name;
            run(&mut app, &ctx, 1280.0, 3);
            app.chans.as_mut().unwrap().name = "Design review".into();
            let seen = run(&mut app, &ctx, 1280.0, 3);
            if web_name {
                let at = seen.iter().find(|(l, _)| l == "field Web name").unwrap().1.center();
                let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                for e in [egui::Event::PointerMoved(at), click(true), click(false)] {
                    send(&mut app, &ctx, vec![e]);
                }
                run(&mut app, &ctx, 1280.0, 2);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            app.tx = tx;
            let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            send(&mut app, &ctx, vec![key(true), key(false)]);
            assert!(rx.try_iter().any(|c| matches!(c, Cmd::CreateChannel { .. })), "web name box: {web_name}");
            if web_name {
                // Enter that cannot create yet leaves the keyboard where it was
                app.chans.as_mut().unwrap().busy = false;
                app.chans.as_mut().unwrap().name.clear();
                let before = ctx.memory(|m| m.focused());
                send(&mut app, &ctx, vec![key(true), key(false)]);
                send(&mut app, &ctx, vec![]);
                assert!(before.is_some() && ctx.memory(|m| m.focused()) == before);
            }
        }
    }

    #[test]
    fn choosing_a_plus_line_opens_its_window() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        run(&mut app, &ctx, 1280.0, 3);
        app.plus_apply(Plus::NewChannel);
        assert!(app.chans.as_ref().is_some_and(|d| d.mode == Mode::Create && d.focus));
        app.chans = None;
        app.plus_apply(Plus::Browse);
        assert!(app.chans.as_ref().is_some_and(|d| d.mode == Mode::Browse));
        app.chans = None;
        app.plus_apply(Plus::DirectMessage);
        assert!(app.dm.is_some());
        app.plus_apply(Plus::Invite);
        // (the invite dialog itself needs a team and is covered by the teamdlg tests: here the entry only has to run)
    }

    fn lost_app() -> (App, Vec<Channel>) {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        let all = vec![chan("A", "alpha", "O"), chan("B", "town-square", "O")];
        app.server_chans = all.iter().map(|c| c.id.clone()).collect();
        *app.channels = all.clone();
        app.current = Some("A".into());
        (app, all)
    }

    #[test]
    fn a_channel_that_vanishes_moves_me_on_and_is_forgotten() {
        let (mut app, all) = lost_app();
        app.draft = "half typed".into();
        app.unread.insert("A".into(), (3, 1));
        app.drafts.insert("A".into(), "old".into());
        app.on_channels(vec![all[1].clone()]);
        assert_eq!(app.current.as_deref(), Some("B"));
        assert!(!app.unread.contains_key("A") && !app.drafts.contains_key("A") && app.draft.is_empty());
        assert!(app.status.contains("removed, archived or deleted") && app.status.contains("dropped"), "{}", app.status);
    }

    #[test]
    fn losing_the_only_channel_empties_the_view() {
        let (mut app, all) = lost_app();
        app.channels.truncate(1);
        app.server_chans = ["A".to_string()].into();
        app.posts.push(serde_json::from_value(serde_json::json!({"id": "p1", "channel_id": "A", "user_id": "u", "message": "hi"})).unwrap());
        app.draft = "x".into();
        app.on_channels(vec![]);
        assert!(app.current.is_none() && app.posts.is_empty() && app.draft.is_empty());
        let _ = all;
    }

    #[test]
    fn a_channel_opened_here_survives_an_older_list() {
        let (mut app, all) = lost_app();
        let x = chan("X", "fresh", "O");
        app.channels.push(x.clone()); // what a join, create or direct message does
        app.open_channel("X".into());
        app.on_channels(all); // asked before the join: no X
        assert_eq!(app.current.as_deref(), Some("X"));
        assert!(app.channels.iter().any(|c| c.id == "X"));
        app.on_channels(vec![chan("A", "alpha", "O"), x]); // now the server knows it
        app.on_channels(vec![chan("A", "alpha", "O")]); // and later it is gone
        assert_eq!(app.current.as_deref(), Some("A"));
    }

    #[test]
    fn channel_events_for_other_users_or_teams_do_not_refetch() {
        assert!(stale_for(None, None, "me", Some("t1")));
        assert!(stale_for(Some("me"), Some("t1"), "me", Some("t1")));
        assert!(!stale_for(Some("other"), None, "me", Some("t1")));
        assert!(!stale_for(Some("me"), Some("t2"), "me", Some("t1")));
    }
}
