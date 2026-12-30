// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The messages between the threads: `Cmd` (UI to worker), `Evt` (worker and WebSocket to UI) and `Key` (a picture the media threads may fetch).

use crate::history;
use crate::{
    admin,
    api::{self, Channel, Me, Member, Post, Reaction, Team, UnreadAt},
    attach::Att,
    categories, channels::ChanAct, commands, complete, custom_emoji, custom_status, details::Loaded, files, media, notify, serverprefs,
    teams::{self, TeamAct, TeamEvent}, threads,
};
use std::{collections::HashMap, sync::Arc};

pub(crate) enum Cmd {
    /// Scheduled messages (`scheduled.rs`).
    Sched(crate::scheduled::Op),
    Bookmarks { channel: String, req: crate::bookmarks::Req },
    /// Remind me of a post at `at` (unix seconds).
    Remind { me: String, post: String, at: i64 },
    /// `attempt`: the attempt's number (`App::gate`); a cancelled or replaced attempt is dropped by the UI and stops early in the worker.
    Login { url: String, user: String, pass: String, mfa: String, attempt: u64 },
    LoginToken { url: String, token: String, attempt: u64 },
    /// Which browser sign-in services does the server offer (`sso`)?
    SsoOptions { url: String, attempt: u64 },
    /// Finish a browser sign-in with its one-time code.
    LoginSso { url: String, code: String, attempt: u64 },
    /// `offline`: there is a saved copy to read (spec 079), so an unreachable server starts the session anyway (`Evt::Offline`).
    Resume { url: String, token: String, pat: bool, attempt: u64, offline: bool },
    /// Read the account of a session that started so: it answers with `Me`, `Teams`, `TeamsOrderRead` and `Caps`, like a sign-in.
    Account,
    /// Stop the session just started by a restore the user gave up on, without revoking its token on the server.
    Abandon,
    Logout,
    Channels(String),
    /// My "collapsed reply threads" choice changed: the client asks for the other counts from now on.
    SetCrt(bool),
    Posts(String),
    /// What was deleted in a channel after a server time (ms); the answer is `Evt::Deleted` with the same `drops`.
    Deleted { channel: String, since: i64, drops: u32 },
    /// `files` are all uploaded already (their ids go with the post).
    Send { channel: String, root: String, msg: String, files: Vec<Att>, opts: crate::priority::SendOpts, pending_id: String, send_id: u64 },
    /// Upload one attached file now (spec 062): `uid` names it in the answers.
    Upload { uid: u64, attempt: u32, channel: String, path: std::path::PathBuf, name: String },
    /// A thread: the root id and how many posts to keep (root included, newest replies win).
    Thread(String, usize),
    /// One page of a thread, after the post `from` (id, time).
    ThreadPage { root: String, from: Option<(String, i64)> },
    Older { channel: String, before: String },
    /// The messages around `post` (it included): `around`.
    Around { channel: String, post: String },
    Newer { channel: String, after: String },
    Media(Key),
    /// The viewer's sharp copy of the picture it shows (`Evt::Sharp`).
    Sharp(crate::mediathreads::Sharp),
    /// Fetch the whole video or sound file (or take it from the cache) for the player.
    PlayVideo { id: String, size: u64, burn: bool, closed: Arc<crate::api::Cancel> },
    /// The messages of these files burned or were deleted: forget their videos.
    ForgetVideos(Vec<String>),
    EditPost { id: String, message: String },
    DeletePost(String),
    /// Add or remove my reaction.
    React { reaction: Reaction, add: bool },
    /// Acknowledge (or take back) a post; open a burn-on-read post; burn one now.
    Ack { me: String, post: String, add: bool },
    Reveal(String),
    Burn(String),
    /// A channel's member count and the server's clock (for the author's burn-on-read view).
    MemberCount(String),
    Users(Vec<String>),
    Read(String),
    /// Make this message and the newer ones unread for me (my id, post id, its channel).
    SetUnread { me: String, id: String, channel: String },
    /// Mark the newest post of a channel (not the open one) and the posts after it unread: finds the post, then `SetUnread`.
    SetUnreadLast { me: String, channel: String },
    /// Show or hide a conversation in my sidebar: the `direct_channel_show` / `group_channel_show` preference (`name`: the other person's id, or the channel id).
    ConvShow { me: String, cat: &'static str, name: String, show: bool, seq: u64 },
    /// Tell the server I am typing: channel id, thread root id ("" for the channel box).
    Typing(String, String),
    /// People (`@`) or channels (`~`) matching `prefix` for the message box; `seq` tells the answer apart from older ones.
    Complete { seq: u64, kind: complete::Kind, team: String, channel: String, prefix: String },
    /// Ask for the presence of these people.
    Statuses(Vec<String>),
    /// Set my own presence (my id, "online" / "away" / "dnd" / "offline").
    SetStatus(String, String),
    /// Do Not Disturb (my id, end in unix seconds or None), spec 051.
    SetDnd(String, Option<i64>),
    /// Set my custom status (the request body, and the emoji and text for "recent"), then read me again.
    SetCustom(serde_json::Value),
    ClearCustom,
    Search(String),
    /// Pin (`true`) or unpin a message.
    Pin { id: String, pin: bool },
    /// Save or unsave a message for me (my id, post id, on).
    Flag { me: String, id: String, on: bool },
    /// Which channel a message is in (for a jump to it).
    Resolve(String),
    /// Where a link points (the team it was asked from, the link).
    Locate { team: String, link: crate::permalink::Link },
    /// The pinned messages of a channel.
    PinnedList(String),
    /// One page of my saved messages in a team.
    SavedList { team: String, page: u32 },
    /// Unread counts of every team; my teams read again; the open teams I could join; join or leave a team (spec 053).
    TeamUnread,
    /// Which channels of this team are muted.
    TeamMuted(String),
    TeamsRefresh,
    /// Save my team order (my id, comma-separated team ids).
    TeamsOrder { me: String, order: String },
    BrowseTeams,
    JoinTeam { team: String, user: String },
    /// Join the team an invite link or code is for.
    JoinInvite { code: teams::InviteCode },
    LeaveTeam { team: String, user: String },
    /// A request of the team menu's windows (`teamdlg.rs`); the answer carries `seq` and `team` back.
    TeamReq { seq: u64, team: String, req: crate::teamdlg::TeamReq },
    /// The ids of my saved messages.
    Flags,
    /// Read my roles and what they allow in the Admin console.
    AdminAccess,
    /// My rights over other people's messages in a channel (`team` is "" for a direct or group message).
    Rights { seq: u64, user: String, team: String, channel: String },
    /// Earlier versions of a post of mine.
    History { seq: u64, post: String },
    /// A read of the Admin console's Users page (request number, what to read).
    AdminUsers { seq: u64, req: admin::UsersReq },
    /// A confirmed change to a user.
    AdminUserWrite(Box<admin::Write>),
    /// A read of the Admin console's Edition or Statistics pages (request number, what to read).
    AdminStats { seq: u64, req: admin::StatsReq },
    /// The Server Logs page, its downloads and the user report export (request number, what to read).
    AdminReports { seq: u64, req: admin::ReportsReq },
    /// A read of the Permissions page (request number, what to read).
    AdminSchemes { seq: u64, req: admin::SchemesReq },
    AdminConfig { seq: u64, req: admin::ConfigReq },
    /// A read of the Admin console's Teams page (request number, what to read).
    AdminTeams { seq: u64, req: admin::TeamsReq },
    /// A read of the Admin console's Channels page (request number, what to read).
    AdminChannels { seq: u64, req: admin::ChannelsReq },
    AdminMembers { seq: u64, req: admin::MembersReq },
    /// A confirmed change to a team or channel.
    AdminSpaceWrite(Box<admin::SpaceWrite>),
    /// A read or a confirmed change of the Admin console's webhook and slash command pages.
    AdminHooks { seq: u64, req: admin::HooksReq },
    /// A read or a confirmed change of bot accounts, or of a new user or everyone's sessions.
    AdminAccounts { seq: u64, req: admin::AccountsReq },
    /// A read or a confirmed change of the Admin console's OAuth apps, or of its plugins.
    AdminOauth { seq: u64, req: admin::OauthReq },
    AdminPlugins { seq: u64, req: admin::PluginsReq },
    /// Favorite or unfavorite a channel (my id, channel id, on).
    Favorite { me: String, id: String, on: bool },
    /// Mute or unmute a channel (channel id, on).
    Mute { id: String, on: bool },
    /// My drafts of a team, then one draft written or (`None`) deleted.
    DraftsFetch(String),
    DraftSave { key: crate::draftsync::BoxKey, channel: String, root: String, draft: Option<crate::draftsync::Remote> },
    /// Save my notification settings for a channel (`prev` is what to show again if the server refuses).
    NotifyProps { id: String, body: serde_json::Value, prev: notify::ChannelProps },
    /// My notification settings for one channel, asked before its dialog shows them.
    NotifyLoad(String),
    /// Read my own user again (the connection was down): answered like a live change, by `Evt::UserProps`.
    MyProps,
    /// My channels of all teams, for notifications about the teams not open. The number comes back with the answer.
    Away(u64),
    /// The ids of my favorite channels.
    Favs,
    /// All my preferences (spec 059).
    Prefs,
    /// Write preferences of one category.
    PrefsPut { me: String, cat: &'static str, items: Vec<serverprefs::Item> },
    /// Save my notification settings (the whole `notify_props`).
    NotifyPatch { key: String, value: String },
    /// My sidebar categories in a team (my id, team id).
    Cats { me: String, team: String, life: u64 },
    /// Change my sidebar categories (own thread, own result event).
    CatWrite { me: String, team: String, op: categories::CatOp, life: u64 },
    /// My recently used emoji / store them (best effort, own threads).
    Recent,
    SaveRecent(String, String),
    /// Search messages: team id, the terms as typed, whether to search all teams and archived channels, and the page (from 0).
    SearchPosts { team: String, terms: String, all: bool, page: u32, tz_offset: i32 },
    /// People for `from:` suggestions: best effort, an error is not shown.
    SuggestPeople(String),
    Dm(String),
    /// People for the Direct Messages window (team, term, request number); failures come back as `DmPeople` errors.
    DmSearch { team: String, term: String, seq: u64 },
    /// Open or create a direct (1 person) or group (2 to 7) message from that window (request number = the window's).
    DmOpen { ids: Vec<String>, seq: u64 },
    /// A person's full profile for the card.
    Profile(String),
    /// The Security window asks or changes something (its opening number, what).
    Security(u64, crate::security::Req),
    /// Upload this file as my profile picture (my id, file).
    SetPicture(String, std::path::PathBuf),
    /// When this person was last active (for the profile card).
    ProfileSeen(String),
    /// In which channels of this team I may add members (for the card's "Add to channel").
    MayAddTo(String),
    /// Open a direct message from the profile card (failures go to the card).
    Direct(String),
    /// Change my own profile (the body has only the changed fields).
    PatchMe(serde_json::Value),
    /// One page of the browser's list; `seq` is the window's request number (a newer one cancels a queued older one).
    BrowseChannels { team: String, term: String, page: u32, seq: u64 },
    /// Member counts of the browser's rows, one request (`win`: the window that asked).
    ChanCounts { win: u64, ids: Vec<String> },
    Join { team: String, id: String },
    CreateChannel { team: String, name: String, display: String, purpose: String, private: bool },
    Leave { team: String, id: String },
    Archive { team: String, id: String },
    /// Load the details window of a channel (channel id, request number).
    Details { id: String, seq: u64, pages: usize, known: Vec<Me> },
    /// Presence of channel members just listed: apart from `Statuses`, so it never takes the place of the presence poll.
    MemberStatuses(Vec<String>),
    /// The custom statuses of these people, again.
    CustomStatuses(Vec<String>),
    /// Change a channel's header and/or purpose (the patch body).
    Patch { id: String, win: u64, body: serde_json::Value },
    Privacy { id: String, win: u64, private: bool },
    ConvertGroup { id: String, win: u64, team: String, name: String, display: String },
    MemberRole { channel: String, win: u64, user: Me, admin: bool },
    ArchivedChannels { team: String, seq: u64 },
    Restore { team: String, id: String, win: u64 },
    AddMember { channel: String, win: u64, user: Me },
    RemoveMember { channel: String, win: u64, user: Me },
    /// The slash commands of a team (best effort).
    CommandList(String),
    /// Collapsed reply threads (spec 035), each on its own thread: a page of the threads I follow (request number, `before` thread id or "").
    ThreadsList { team: String, seq: u64, before: String, unread: bool },
    /// Whether I follow a thread.
    ThreadInfo { team: String, id: String },
    ThreadFollow { team: String, id: String, on: bool },
    ThreadRead { team: String, id: String, at: i64 },
    /// Mark a reply and the ones after it unread in its thread.
    ThreadUnread { team: String, id: String, post: String },
    ThreadsReadAll(String),
    /// Run a slash command typed in a channel or a thread (`root` is "" in a channel).
    Command { team: String, channel: String, root: String, command: String },
    /// A card button or menu choice (`interact.rs`).
    PostAction(Box<crate::interact::Click>),
    /// Send (or cancel) an integration's form; `seq` comes back with the answer.
    DialogSubmit { seq: u64, body: serde_json::Value },
    /// The choices of a menu (`interact.rs`), and a press of a button in a form; both answer with their own event.
    DialogLookup { seq: u64, what: crate::interact::Lookup },
    DialogExecute { seq: u64, body: serde_json::Value },
    /// Read the server's custom emoji list (once per session; again when the picker finds it failed).
    CustomEmoji,
    /// Upload a custom emoji (`emoji_admin.rs`).
    EmojiAdd { me: String, name: String, path: std::path::PathBuf },
    EmojiDelete(String),
    /// Download a file (into `dir`, else Downloads) under a safe name; `open` says the caller opens it afterwards.
    SaveFile { saving: Arc<crate::files::Saving>, name: String, dir: Option<std::path::PathBuf>, ask: bool, life: u64 },
    /// One page of the files of a channel.
    ChannelFiles { team: String, channel: String, name: String, words: String, page: u32, seq: u64 },
    PostKinds { ids: Vec<String>, seq: u64 },
    /// The text of a file for the preview, and its public link (`life`, `seq`: see `files::State`).
    FileText { id: String, life: u64 },
    /// Draw a page of the PDF in the viewer; `None`: the viewer closed.
    Pdf(Option<crate::pdf::Job>),
    PublicLink { id: String, life: u64, seq: u64 },
}

/// Completion rows from the server: what is inserted, and the label.
pub(crate) type CompRows = Vec<(String, String)>;

pub(crate) enum Evt {
    /// The sharp copy of the viewer's picture, by file id; None: there is none.
    Sharp(String, Option<eframe::egui::ColorImage>),
    /// The update check ended (spec 072): `manual` when the user asked from About. Needs no sign-in.
    Update { manual: bool, result: Result<update_core::Answer, String> },
    /// The download and checks of an update ended; the flag says which request (a cancelled one's answer is dropped).
    UpdateStaged(std::sync::Arc<std::sync::atomic::AtomicBool>, Result<crate::update::Install, String>),
    Session { server: String, token: String },
    /// Another server (spec 077): its address, whether something is unread there, and the mentions.
    ServerUnread(String, (bool, i64)),
    /// Another server's connection ended for good, and why (a few words for the list).
    ServerEnded(String, &'static str),
    /// A channel or team that was lost on another server: its address, whom the event names (`None`: me, or everybody), and what.
    ServerLost(String, Option<String>, crate::servers_live::Gone),
    /// A message on another server that may deserve a notification.
    ServerPost(Box<crate::servers_live::Note>),
    /// The server's address as used, and its browser sign-in services.
    SsoOptions(Result<(String, Vec<crate::sso::Provider>), String>),
    /// What the keychain (or the development session file) holds for the saved server: read off the UI thread at start-up.
    Stored(Result<Option<(String, bool)>, String>),
    /// A saved token was rejected (`expired`) or could not be tried (offline etc.).
    ResumeFailed { url: String, error: String, expired: bool, pat: bool, unreachable: bool },
    /// The server could not be reached (`error`), and the session on `url` started without its word.
    Offline { url: String, error: String },
    /// The worker starts handling attempt `attempt`: the events up to the next marker (`Me`, `Teams`, `Session`, `ResumeFailed`, `Err`) belong to it.
    Attempt(u64),
    /// The server accepted nothing: give the text back so it is not lost.
    SendFailed { channel: String, root: String, msg: String, error: String, send_id: u64 },
    /// An attached file reached the server (its id) or did not (why).
    Uploaded { uid: u64, attempt: u32, result: Result<String, String> },
    /// The thumbnail of an attached picture.
    Thumb { uid: u64, image: media::Rgba },
    /// A thread as fetched for this root and this cap (an answer for a cap that is no longer the panel's is stale).
    ThreadPosts(String, usize, crate::api::ThreadFetch),
    ThreadFailed(String, String),
    /// A decoded picture, or why it could not be fetched or decoded.
    Picture(Key, Result<media::Rgba, String>),
    /// The picture just answered with an error failed for a reason that may pass (network, a busy or failing server): ask again later.
    PictureLater(Key),
    /// An animated GIF decoded (or not: then the still preview is asked for instead).
    Animation(String, Result<media::Animation, String>),
    /// An animated custom emoji (by emoji id).
    EmojiAnim(String, media::Animation),
    /// The whole file of the video in the player (or why it could not be fetched).
    VideoMedia(String, Result<crate::video::Media, String>),
    /// A video's poster frame and length (the length is sent first, the poster follows as `Picture`).
    VideoLength(String, i64),
    /// The server's custom emoji list, or the server's reason it could not be read.
    CustomEmoji(Result<Vec<custom_emoji::Emoji>, String>),
    /// A post changed text (our own edit, or anyone's, live).
    PostEdited(Post),
    /// A post the server showed to me alone (it is not stored).
    Ephemeral(Post),
    /// (post id, thread root id or "" when not known)
    PostDeleted(String, String),
    /// The posts deleted while the live connection was down (id, thread root), and the `Deletes::drops` they were asked at.
    Deleted(u32, Vec<(String, String)>),
    EditFailed { id: String, message: String, error: String },
    /// Someone (maybe me) added (`true`) or removed a reaction.
    ReactionChanged(bool, Reaction),
    /// Someone's acknowledgement changed (live, or my own request answered).
    AckChanged(bool, crate::priority::Ack),
    Sched(crate::scheduled::Ans),
    /// A live event says my scheduled messages changed.
    SchedStale,
    Bookmarks { channel: String, ans: crate::bookmarks::Ans },
    /// A live event: this channel's bookmarks changed.
    BookmarksStale(String),
    /// What the server offers for priority and burn-on-read.
    Caps(crate::priority::Caps),
    /// A burn-on-read post was opened: the post and the server's clock (ms) from the answer.
    Revealed(Box<Post>, Option<i64>),
    /// Burn-on-read, author's view: members of a channel (0 = unknown) and the server's clock (ms) from the same answer.
    BurnInfo { channel: String, members: i64, server_now: Option<i64> },
    /// Someone opened my burn-on-read post / everyone did and it is deleted for everyone at this time.
    BurnRead(String, Vec<String>),
    BurnAllRead(String, i64),
    /// An acknowledge / reveal / burn request for this post is over (answered or failed): its button works again.
    ActDone(String, &'static str),
    /// A line for the status bar (a small action failed).
    Notice(String),
    /// Signing out did not reach the server (why): the session may still be valid there.
    LogoutFailed(String),
    /// A custom emoji was added on the server (`emoji_added`).
    EmojiLive(custom_emoji::Emoji),
    /// My recently used emoji from the server.
    Recent(Vec<(String, u32)>),
    /// The server refused my status change.
    StatusFailed(String),
    /// A custom status set or cleared: me as the server has it now, or the reason it refused.
    CustomDone { result: Result<Option<Me>, String>, set: Option<serde_json::Value> },
    /// Presence answers and live changes: (user id, status text).
    Statuses(Vec<(String, String, Option<i64>)>),
    /// A live user update carrying `props`: (user id, custom status, the user when it brings notification settings).
    UserProps(String, Option<custom_status::CustomStatus>, Option<Box<Me>>),
    /// Someone is typing (`api::typing_scope`, user id, when the event arrived).
    Typing(String, String, std::time::Instant),
    ReactionFailed { reaction: Reaction, add: bool, error: String },
    /// A reaction request was accepted by the server.
    ReactionDone(Reaction),
    /// (channel, the post id the page was requested before, posts)
    Older(String, String, Vec<Post>),
    OlderFailed(String, String, String),
    ThreadPage { root: String, from: Option<(String, i64)>, result: Result<Vec<Post>, String> },
    /// The posts, and whether there are older ones.
    Around { channel: String, post: String, result: Result<(Vec<Post>, bool), String> },
    Newer { channel: String, after: String, result: Result<Vec<Post>, String> },
    /// The WebSocket came back after a gap: refetch what may have been missed.
    Resync,
    /// Burn-on-read was switched on or off on the server: read before each draft list, whose gaps mean something else then.
    BurnOffered(bool, u32),
    DraftsFetched { team: String, result: Result<Vec<crate::draftsync::ServerDraft>, String> },
    /// `result`: the server's time of the stored version.
    DraftSaved { key: crate::draftsync::BoxKey, sent: Option<crate::draftsync::Remote>, result: Result<i64, String> },
    DraftLive(bool, Box<crate::draftsync::ServerDraft>),
    /// The live connection was refused by the server: the session is over.
    SessionEnded,
    /// Live connection attempts in a row that failed (0 = it is up).
    Retry(u32),
    /// A desktop notification was clicked: open this channel and bring the window forward.
    OpenChannel { user: String, channel: String, root: String },
    /// A batch of name lookups failed (offline, timeout): ask again later.
    NamesFailed(Vec<String>),
    Me(Me),
    AdminAccess(Result<admin::Access, String>),
    Rights { seq: u64, user: String, channel: String, result: Result<history::Rights, String> },
    History { seq: u64, result: Result<Vec<history::Version>, String> },
    AdminUsers { seq: u64, result: Result<admin::UsersAns, String> },
    AdminStats { seq: u64, result: Result<admin::StatsAns, String> },
    AdminReports { seq: u64, result: Result<admin::ReportsAns, String> },
    AdminSchemes { seq: u64, result: Result<admin::SchemesAns, String> },
    AdminConfig { seq: u64, result: Result<admin::ConfigAns, String> },
    /// A change to user `id` ended; `detail` is the user read afterwards.
    AdminUserWrote { id: String, result: Result<String, String>, detail: Option<Box<admin::UserDetail>> },
    AdminTeams { seq: u64, result: Result<admin::TeamsAns, String> },
    AdminChannels { seq: u64, result: Result<admin::ChannelsAns, String> },
    AdminMembers { seq: u64, result: Result<admin::MembersAns, String> },
    AdminSpaceWrote { space: admin::Space, id: String, result: Result<String, String>, fresh: Option<admin::SpaceFresh> },
    AdminHooks { seq: u64, result: Result<admin::HooksAns, String> },
    AdminAccounts { seq: u64, result: Result<admin::AccountsAns, String> },
    AdminOauth { seq: u64, result: Result<admin::OauthAns, String> },
    AdminPlugins { seq: u64, result: Result<admin::PluginsAns, String> },
    Teams(Vec<Team>),
    TeamUnread(HashMap<String, (i64, i64)>),
    /// A message in a channel (not a direct or group message) as its event tells it, for the other teams' counts. Before its `PostedLive`.
    TeamPost(teams::TeamPost),
    TeamMuted(String, std::collections::HashSet<String>),
    TeamsNow(Vec<Team>, Option<String>),
    /// The saved team order as the server has it; None: it could not be read.
    TeamsOrderRead(Option<String>),
    TeamsOrderSaved { order: String, error: Option<String> },
    TeamsFailed(String),
    TeamBrowse(Result<Vec<teams::JoinRow>, String>),
    TeamDone { act: TeamAct, team: String, result: Result<(), String> },
    TeamAns { seq: u64, team: String, req: crate::teamdlg::TeamReq, result: Result<serde_json::Value, String> },
    TeamEvent(TeamEvent),
    Channels(String, Vec<Channel>),
    /// My memberships in a team's channels, and when they were asked for (before the `Channels` that go with them).
    Members(String, Vec<Member>, std::time::Instant),
    /// A channel was marked read: where my read mark stood before (None if the server did not say).
    Viewed(String, Option<i64>),
    /// I read channels, here or on another device: (channel, time of the last post read).
    ReadThere(String, Vec<(String, i64)>),
    /// My read mark of a channel moved back (live, from any device).
    UnreadAt(String, UnreadAt),
    /// "Mark as unread" ended: (post id, channel, where the read mark stands now or the server's reason).
    UnreadResult { id: String, channel: String, result: Result<UnreadAt, String> },
    People(String, Vec<Me>),
    DmPeople { seq: u64, result: Result<Vec<Me>, String> },
    DmDone { seq: u64, result: Result<Channel, String> },
    /// A pin or unpin request ended: `error` is the server's reason when it was refused.
    PinResult { id: String, pin: bool, error: Option<String> },
    FlagResult { id: String, on: bool, error: Option<String> },
    /// The message a jump asked for, or the server's reason.
    Resolved { post: String, result: Result<Post, String> },
    Located { link: crate::permalink::Link, result: Result<crate::permalink::Place, String> },
    PinnedList { channel: String, result: Result<Vec<Post>, String> },
    /// A save or open of a file ended: the path it got, or the reason.
    Saved { saving: Arc<crate::files::Saving>, life: u64, result: Result<(std::path::PathBuf, bool), String> },
    ChannelFiles { channel: String, page: u32, seq: u64, result: Result<files::Page, String> },
    /// The messages of files in the Files window, for their kind only.
    PostKinds { seq: u64, ids: Vec<String>, result: Result<Vec<Post>, String> },
    FilesFound { channel: String, seq: u64, result: Result<files::Page, String> },
    FileText { id: String, life: u64, result: Result<Vec<String>, String> },
    Pdf { id: String, life: u64, ask: crate::pdf::Ask, result: Result<crate::pdf::Answer, String> },
    PublicLink { life: u64, seq: u64, result: Result<String, String> },
    SavedList { team: String, page: u32, result: Result<Vec<Post>, String> },
    Flags(Result<Vec<String>, String>),
    Prefs(Result<Vec<serde_json::Value>, String>),
    PrefsPut { cat: &'static str, items: Vec<serverprefs::Item>, error: Option<String> },
    NotifyPatched(Result<api::Me, String>),
    /// A favorite or mute request ended: `error` is the server's reason when it was refused.
    /// `ConvShow` ended (`name`, `show` as asked; `error` is the server's reason when it was refused).
    ConvShow { name: String, show: bool, seq: u64, error: Option<String> },
    /// A preference changed on the server (live event); `true`: they were deleted.
    PrefsLive(Vec<serde_json::Value>, bool),
    FavoriteResult { id: String, on: bool, error: Option<String> },
    MuteResult { id: String, on: bool, error: Option<String> },
    /// A user's notification settings for a channel changed (live): (channel, user, settings).
    MemberMuted(String, String, notify::ChannelProps),
    NotifyResult { id: String, prev: notify::ChannelProps, error: Option<String> },
    /// The answer to `Cmd::Away`; `None`: it failed.
    Away(u64, Option<HashMap<String, crate::notifprefs::Away>>),
    NotifyLoaded { id: String, result: Result<notify::ChannelProps, String> },
    Favs(Result<Vec<String>, String>),
    /// My sidebar categories of a team, or why they could not be read (the sidebar then keeps its own grouping).
    Cats { team: String, life: u64, result: Result<categories::Fetched, String> },
    /// A category change ended.
    CatDone { team: String, life: u64, error: Option<String> },
    /// A category event arrived on the live connection for this team.
    CatsStale(String),
    /// Message search answer for these terms.
    SuggestedPeople(String, Vec<Me>),
    /// The server's answer to `Cmd::Complete`: rows (insert, label) for people in the channel / channels, and for people outside it. None when it failed.
    Completed { seq: u64, found: Option<(CompRows, CompRows)> },
    SearchResults { team: String, terms: String, all: bool, page: u32, result: Result<(Vec<Post>, bool), String> },
    /// Public channels of `team` matching `term` ("" = the list), for the browse window.
    Browse { team: String, term: String, page: u32, seq: u64, result: Result<Vec<Channel>, String> },
    /// Member counts by channel id for the browser window `win` (empty when the request failed).
    ChanCounts { win: u64, counts: Vec<(String, i64)> },
    /// A join/create/leave/archive/group request finished: the channel (join, create, group) or nothing (leave, archive).
    ChanDone { team: String, act: ChanAct, id: String, result: Result<Option<Channel>, String> },
    /// The details window's channel and members (or the server's reason), for the request with this number.
    Details { id: String, seq: u64, result: Result<Loaded, String> },
    Patched { id: String, win: u64, result: Result<Channel, String> },
    Converted { id: String, win: u64, result: Result<Channel, String> },
    Archived { team: String, seq: u64, result: Result<(Vec<Channel>, Option<String>), String> },
    Restored { team: String, id: String, win: u64, result: Result<Channel, String> },
    /// The channel list is out of date; the user, team and channel it names, if any (ignored when it names another user or team), and whether
    /// that user, or everybody, lost the channel.
    ChannelsStale(Option<String>, Option<String>, Option<String>, bool),
    /// An add, remove or admin change of a channel member ended: `error` is the server's reason when it was refused.
    MemberDone { channel: String, win: u64, user: Me, act: crate::details::MemberAct, error: Option<String> },
    /// A group message was (or could not be) turned into a channel of `team`.
    GroupConverted { id: String, win: u64, team: String, result: Result<Channel, String> },
    Dm(Channel),
    /// A profile card's answer (user id, the user or the server's reason).
    Profile { id: String, result: Result<Me, String> },
    ProfileDmFailed { id: String, error: String },
    ProfileSeen { id: String, at: i64 },
    /// Where in the team I may add members (channel id, `profile::MayAdd`).
    MayAddTo(String, Result<HashMap<String, crate::profile::MayAdd>, String>),
    Security(u64, crate::security::Reply),
    /// My own profile save ended (the updated user or the server's reason).
    MyProfile(Result<Me, String>),
    PictureSet(Result<(), String>),
    /// The new emoji as the server answered it, or why not (and whether it may have been added all the same).
    EmojiAdded(Result<serde_json::Value, (String, bool)>),
    EmojiDeleted(String, Result<(), (String, bool)>),
    CommandList(String, Vec<commands::Command>),
    /// A page of followed threads for the request with this number (or the server's reason).
    ThreadsList { team: String, seq: u64, before: String, result: Result<threads::Page, String> },
    /// Whether I follow a thread (None: could not tell).
    ThreadInfo { team: String, id: String, following: Option<bool> },
    /// A follow / read request ended: `error` is the server's reason when it was refused.
    ThreadDone { team: String, act: threads::Act, id: String, error: Option<String> },
    /// A live event says some followed thread changed.
    ThreadsStale,
    /// A command ran: (team, channel, its trigger, what the server answered).
    CommandDone(String, (String, String), String, commands::Outcome),
    /// An integration asks for a form.
    Dialog(Box<crate::interact::Request>),
    ActionDone(Box<crate::interact::Click>, Result<serde_json::Value, String>),
    DialogAnswer(u64, Result<serde_json::Value, String>),
    DialogLookup(u64, Result<Vec<crate::forms::Choice>, String>),
    /// The trigger id of the form that the button opens.
    DialogExecuted(u64, Result<String, String>),
    Posts(String, Vec<Post>),
    Posted(Post, u64),
    /// A post from the live connection, with its channel type.
    PostedLive(Post, String),
    Names(Vec<(String, String)>),
    /// Of the people just asked for by id: whose account is deactivated.
    Deactivated(Vec<String>),
    /// The custom statuses that came with a name lookup (only people who have one).
    CustomStatuses(Vec<(String, Option<crate::custom_status::CustomStatus>)>),
    Err(String),
}

/// The id or address a key is for.
impl AsRef<str> for Key {
    fn as_ref(&self) -> &str {
        match self {
            Key::Avatar(s) | Key::TeamIcon(s, _) | Key::Picture(s) | Key::Tile(s) | Key::Thumb(s) | Key::Emoji(s) | Key::Video(s) | Key::Gif(s) => s,
        }
    }
}

/// A picture we may fetch from the signed-in server.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Key {
    /// A user's profile picture (by user id).
    Avatar(String),
    /// A team's icon (by team id and the `last_team_icon_update` it was asked for, so a changed icon is a new key).
    TeamIcon(String, i64),
    /// The preview of an attached image (by file id).
    Picture(String),
    /// A grid tile of the Files window (by file id): the preview, decoded small and kept apart (`Pics::tiles`).
    Tile(String),
    /// A list line's picture in the Files window (by file id): the server's thumbnail, kept with the tiles.
    Thumb(String),
    /// A custom emoji's picture (by emoji id).
    Emoji(String),
    /// The poster frame of an attached video (by file id): fetched whole, decoded in the sandboxed helper process.
    Video(String),
    /// An animated GIF (by file id): the original file is fetched and every frame decoded, with hard limits.
    Gif(String),
}
