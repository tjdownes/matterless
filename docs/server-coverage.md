# What the test server proves

Every row of the three parity matrices that is "have" or "partial" (393 rows), and what checks it. The tests named here run against a local Mattermost
([testing.md](testing.md)); `cargo test` leaves them out. A row can name a test that shows only a part of it: the words in brackets say which part, or what is missing.

- **server-tested**: a test does it against the server, mostly in the whole app without a screen, and reads the result from the server or in a second person's app.
- **unit-tested only**: the named file has unit tests for it. "Client only": the server has no part in it, so there is nothing more to show here.
- **cannot be here**: it needs what this computer's test server does not have, or a person.
- **not tested**: no automatic test names it.

| Rows | Before the coverage pass (2026-12-26) | Now |
|---|---|---|
| server-tested | 123 | 292 |
| unit-tested only | 241 | 72 |
| cannot be here | 21 | 21 |
| not tested | 8 | 8 |

A new row in a matrix gets its line here in the same commit; a renamed test is renamed here too.

## The client ([matrix](../specs/073-client-parity/parity-matrix.md))

| Row | Here | By what, or why not |
|---|---|---|
| Formatting bar: bold, italic, strike, heading, link, code, code block, quote, lists | unit-tested only | `src/format.rs`: client only |
| Markdown preview | not tested | client only, and no unit test names it |
| Formatting keyboard shortcuts (Cmd+B, Cmd+I, and others) | unit-tested only | `src/format.rs`: what they do; the keys are client only |
| Emoji picker (categories, search, recent, custom) | server-tested | `an_emoji_of_ours_is_added_used_and_deleted`, `custom_emoji` (the picker's recent and custom ones; its categories and search are client only) |
| Emoji autocomplete `:na` | unit-tested only | `src/complete.rs`: client only (the custom names come from the server's list) |
| Skin-tone choice for emoji | server-tested | `display_settings_of_the_account_reach_the_other_device` |
| `@user`, `@channel`, `@all`, `@here` autocomplete | server-tested | `the_message_box_offers_people_the_server_knows` (people; the group words are client only) |
| `~channel` autocomplete | unit-tested only | `src/complete.rs`: client only: channels I have |
| Confirm before @all/@channel/@here in a big channel | server-tested | `everyone_in_a_big_channel_is_told_only_after_a_question` |
| Slash commands: list, autocomplete, run, ephemeral answer | server-tested | `commands_and_webhooks_show_in_the_channel`, `slash_command` |
| Slash commands that open a dialog (integrations) | server-tested | `every_kind_of_field_reaches_the_integration`, `a_form_that_talks_to_the_integration_before_it_is_sent` |
| Scheduled posts (schedule, weekly repeat, list, edit, delete, send now) | server-tested | `a_message_is_scheduled_changed_sent_now_and_deleted`, `a_scheduled_message_can_start_and_stop_repeating_every_week`, `scheduled_posts_keep_priority_and_burn_on_read` |
| Drafts kept locally (channel and thread), restored after restart | server-tested | `a_draft_survives_a_quit_and_a_lost_connection`, `drafts_of_a_channel_and_a_thread` |
| Drafts synced with the server (other devices) | server-tested | `drafts_travel_between_two_apps`, `two_devices_typing_one_draft`, `words_taken_out_elsewhere_can_be_restored` |
| File upload: picker, drop, upload at once, progress, retry, limits | server-tested | `files_are_sent_looked_at_and_saved_unchanged`, `a_file_the_server_refuses_says_why_and_can_be_tried_again`, `a_draft_with_a_file_is_sent_from_the_other_device` (the system's file dialog and a drop need a person) |
| Paste a picture from the clipboard | cannot be here | a person's clipboard; the upload is the one tested above |
| Paste files copied in Finder (macOS) | cannot be here | a person's clipboard; the upload is the one tested above |
| Edit own message (Up in empty box, menu, Esc cancels) | server-tested | `a_message_is_sent_edited_and_deleted` (from the menu; the Up key is client only) |
| Delete own message (confirm) | server-tested | `a_message_is_sent_edited_and_deleted` |
| Edit or delete other people's messages | server-tested | `an_administrator_changes_and_deletes_the_message_of_another` |
| Ephemeral answer to a slash command | server-tested | `commands_and_webhooks_show_in_the_channel` |
| Ephemeral posts pushed by the server (bots, hints) | server-tested | `commands_and_webhooks_show_in_the_channel` (the live copy of a command's answer; one pushed by a bot is not tried) |
| Message priority and acknowledgement (set) | server-tested | `an_urgent_message_is_acknowledged`, `scheduled_posts_keep_priority_and_burn_on_read` |
| Burn-on-read (set) | server-tested | `a_burn_on_read_message_is_revealed_and_burned` |
| Typing indicator, channel (send and show) | server-tested | `typing_is_seen_by_the_others_in_the_channel_and_in_the_thread` |
| Typing indicator, thread reply box | server-tested | `typing_is_seen_by_the_others_in_the_channel_and_in_the_thread` |
| Up arrow edits the last message | not tested | client only, and no unit test names it |
| Ctrl+Up/Down recalls earlier sent texts | unit-tested only | `src/recall.rs`: client only |
| Send with Enter or Ctrl+Enter | server-tested | `display_settings_of_the_account_reach_the_other_device` (that it is kept; the keys are client only) |
| Spell check in the box | cannot be here | the system's spell checker, not built into a test |
| Reactions: add, remove, counts, who reacted, live | server-tested | `reactions_come_and_go_for_everyone` |
| Quick reactions in the hover bar (three most used) | unit-tested only | `src/recent.rs`: client only; what is most used is kept by the server: custom_emoji |
| Reply in a thread (right panel), live replies | server-tested | `a_thread_is_answered_followed_and_left` |
| Collapsed reply threads: Threads list, follow, unfollow, unread | server-tested | `a_thread_is_answered_followed_and_left`, `thread_unread_counts_and_marks` |
| Collapsed reply threads: replies hidden from the channel list | server-tested | `a_thread_is_answered_followed_and_left` |
| Pin and unpin | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Save (flag) and unsave | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Mark as unread | server-tested | `marked_unread_from_a_message_on` |
| Copy link and copy text | cannot be here | the clipboard is not written in a test; the link itself is opened in a_link_to_an_old_message_shows_it_among_its_neighbours |
| Open a permalink in the same team | server-tested | `a_link_to_an_old_message_shows_it_among_its_neighbours` |
| Open a permalink to another team or an unjoined public channel | server-tested | `a_link_to_a_channel_i_am_not_in_asks_before_it_joins`, `a_team_is_made_joined_ordered_and_left` |
| Edit history (click Edited) | server-tested | `a_message_is_sent_edited_and_deleted` |
| "(edited)" marker | server-tested | `a_message_is_sent_edited_and_deleted` |
| Reminders (Remind me) | server-tested | `a_reminder_is_taken_by_the_server` (that it is taken; the reminder itself comes by the server's own schedule) |
| Forward a message | server-tested | `a_message_is_forwarded_only_out_of_public_channels` |
| Message priority label, Acknowledge, who acknowledged | server-tested | `an_urgent_message_is_acknowledged` |
| Burn-on-read: reveal, countdown, burn now, author view | server-tested | `a_burn_on_read_message_is_revealed_and_burned` |
| System messages: joined, left, added, removed, renamed, header, purpose | server-tested | `notices_and_previews_are_shown`, `the_details_of_a_channel_change_for_everyone_in_it` |
| Date separators (Today, Yesterday, date) | unit-tested only | `src/dates.rs`: client only |
| Unread line "New messages" and Jump to latest | server-tested | `one_summary_tells_what_was_missed_while_offline`, `a_link_to_an_old_message_shows_it_among_its_neighbours` |
| Load earlier messages | server-tested | `older_messages_are_loaded_page_by_page` |
| Markdown: headings, emphasis, lists, quotes, links, rules | unit-tested only | `src/markdown.rs`: client only |
| Markdown tables and task lists | unit-tested only | `src/markdown.rs`: client only |
| Code blocks with copy; syntax colours | unit-tested only | `src/highlight.rs`: client only |
| LaTeX (code block `latex`, inline) | server-tested | `latex_settings_reach_the_app` |
| Show more / Show less on long messages | unit-tested only | `src/rowcache.rs`: client only |
| Large emoji-only messages | unit-tested only | `src/jumbo.rs`: client only |
| Custom emoji inside message text (pictures) | server-tested | `an_emoji_of_ours_is_added_used_and_deleted` |
| Emoji in text from colour font, `:name:` | unit-tested only | `src/emoji.rs`: client only |
| `@mention` and `~channel` links, mention highlight | unit-tested only | `src/markdown.rs`: client only |
| Hashtags as links that search | server-tested | `the_search_understands_its_operators` (the search; the click is client only) |
| Images attached to a post, click to enlarge | server-tested | `files_are_sent_looked_at_and_saved_unchanged` |
| Pictures linked in message text (Markdown images) | server-tested | `image_links_with_the_image_proxy_on` |
| Animated GIF | server-tested | `custom_emoji` (a moving emoji; the drawing is client only) |
| Video poster and playback | cannot be here | needs the video helper and a person's eyes and ears; the file comes like any other |
| File attachments: Save, Open | server-tested | `files_are_sent_looked_at_and_saved_unchanged` (saving; opening starts another program) |
| Link previews (OpenGraph cards) | server-tested | `notices_and_previews_are_shown` |
| YouTube card and in-place player | cannot be here | needs YouTube, a service outside |
| Permalink quote preview | server-tested | `notices_and_previews_are_shown` |
| Bot message attachments (coloured cards) | server-tested | `a_form_that_talks_to_the_integration_before_it_is_sent` |
| Buttons and menus on bot cards | server-tested | `a_form_that_talks_to_the_integration_before_it_is_sent` |
| BOT tag, overridden username and icon | server-tested | `commands_and_webhooks_show_in_the_channel` |
| Hostile text cleaning, link-target warning | unit-tested only | `src/text.rs`: client only |
| Message bar on hover (react, save, reply, more) | server-tested | `a_message_is_sent_edited_and_deleted`, `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Header bar: name, header or purpose, buttons | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Channel intro at the top ("Beginning of...") | unit-tested only | `src/perfbench.rs`: client only |
| Details window: type, members, add and remove | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Members list beyond 200, roles shown | unit-tested only | `src/details.rs`: a channel of over 200 people is not made on the server |
| Edit header and purpose | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Rename, change public/private, archive, restore | server-tested | `the_details_of_a_channel_change_for_everyone_in_it`, `a_channel_is_made_found_joined_left_archived_and_restored`, `channel_management_and_a_group_message_made_a_channel` |
| Convert a group message to a channel | server-tested | `a_group_message_is_made_a_channel_in_its_details`, `channel_management_and_a_group_message_made_a_channel` |
| Channel admin role (give, remove) | server-tested | `the_details_of_a_channel_change_for_everyone_in_it`, `channel_management_and_a_group_message_made_a_channel` |
| Notification preferences per channel | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device` |
| Mute a channel | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Favorite a channel | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Pinned messages window | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Files list of the channel | server-tested | `files_of_one_channel`, `many_files_of_a_private_channel_and_archived`, `files_are_sent_looked_at_and_saved_unchanged` |
| Channel bookmarks bar | server-tested | `channel_bookmarks` |
| Join and leave messages (show or hide) | server-tested | `notices_and_previews_are_shown` (showing; hiding them is client only) |
| Browse, create, join, leave channel | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored` |
| Threads list for the team, newest reply first | server-tested | `thread_unread_counts_and_marks` |
| Unread count pill on Threads | server-tested | `thread_unread_counts_and_marks` |
| Follow, unfollow, mark all read | server-tested | `thread_unread_counts_and_marks`, `a_thread_is_answered_followed_and_left` |
| Unreads / All tabs, jump to a thread's latest reply | server-tested | `thread_unread_counts_and_marks` (the lists; the jump is client only) |
| Thread panel: reply, close, load earlier replies | server-tested | `a_thread_is_answered_followed_and_left` (without "Load earlier replies") |
| Recent mentions | server-tested | `recent_mentions_list_what_names_me` |
| Saved messages window, filters, unsave, undo | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` (without the filters and Undo) |
| Pinned messages window | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Recent searches | server-tested | `the_search_understands_its_operators` |
| Search and its operators | server-tested | `the_search_understands_its_operators`, `a_day_in_the_search_is_my_day` |
| Presence dots for DM partners, live | server-tested | `presence_and_do_not_disturb_are_seen_by_others_and_kept` |
| Set own status: online, away, offline | server-tested | `presence_and_do_not_disturb_are_seen_by_others_and_kept` |
| Do not disturb with duration, end time shown | server-tested | `presence_and_do_not_disturb_are_seen_by_others_and_kept` |
| Custom status: emoji, text, clear after | server-tested | `a_custom_status_is_seen_everywhere_until_it_ends` |
| Custom status of others on their card | server-tested | `a_custom_status_is_seen_everywhere_until_it_ends` |
| Custom status in sidebar rows and message headers | server-tested | `a_custom_status_is_seen_everywhere_until_it_ends` (what the apps know; the rows are client only) |
| Custom status until a date and time, recent statuses of the account | server-tested | `a_custom_status_is_seen_everywhere_until_it_ends` |
| Custom status with a custom emoji | server-tested | `a_status_with_the_servers_own_emoji_is_drawn_as_its_picture` |
| Automatic Away after inactivity | cannot be here | needs a computer nobody touches |
| Desktop notification for DMs and mentions | server-tested | `only_what_i_asked_for_is_told` (up to what the system is handed) |
| Rules: keywords, first name, @channel, thread replies, levels | server-tested | `only_what_i_asked_for_is_told` (without the first name) |
| Per-channel notification level | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device`, `only_what_i_asked_for_is_told`, `a_channels_notification_setting_changes_what_notifies` |
| Sound | cannot be here | needs a person's ears |
| Click opens the channel | cannot be here | the system's notification has to be clicked |
| Dock, taskbar, launcher and title unread badge | cannot be here | needs a person's eyes (Dock, taskbar) |
| Messages that arrived while offline notify | server-tested | `one_summary_tells_what_was_missed_while_offline` |
| Live update of notification settings from other devices | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device` (of a channel) |
| Detect blocked system notifications | cannot be here | needs the system's notification settings |
| Tray icon, start at login | cannot be here | needs a person's eyes, and a new login |
| Profile card (from mention, author, member list, DM row, switcher) | server-tested | `my_profile_is_changed_and_shown_on_my_card` |
| Edit own name, nickname, position | server-tested | `my_profile_is_changed_and_shown_on_my_card` |
| Change profile picture | server-tested | `my_picture_is_changed_and_seen_by_others` |
| Change username or email | server-tested | `my_username_password_and_email` |
| Change password | server-tested | `my_username_password_and_email` |
| Multi-factor setup and removal | server-tested | `multi_factor_sign_in_and_its_removal` |
| Active sessions, revoke | server-tested | `another_place_is_signed_out_and_then_this_app` |
| Personal access tokens: create, revoke, new secret | server-tested | `access_tokens_and_their_longest_life`, `a_token_gets_a_new_secret_but_not_from_an_app_that_signed_in_with_one` |
| Sign in with password and MFA code | server-tested | `multi_factor_sign_in_and_its_removal` (the sign-in request; the form is client only) |
| Sign in with a personal access token | server-tested | `access_tokens_and_their_longest_life` |
| Sign in through SSO in a browser (OAuth, SAML button) | cannot be here | needs a single sign-on service; that it is offered: single_sign_on_services_offered |
| Stay signed in (token in the OS keychain), sign out | server-tested | `after_a_sign_out_the_next_account_sees_nothing_of_the_first` (the sign-out; the keychain is not touched in a test) |
| Language, time zone, display settings | server-tested | `the_time_zone_of_the_account_is_saved_and_followed`, `display_settings_of_the_account_reach_the_other_device` (the app is in English only) |
| Quick switcher (Ctrl/Cmd+K) | server-tested | `the_switcher_finds_channels_and_people` |
| Previous and next channel (Alt+Up/Down), next unread (Alt+Shift+Up/Down) | unit-tested only | `src/navkeys.rs`: client only |
| Browse channels, new DM, search, saved, unread filter, teams 1 to 9 | unit-tested only | `src/navkeys.rs`: client only |
| Settings and the shortcuts list (Cmd+, and Cmd+/) | unit-tested only | `src/navkeys.rs`: client only |
| Edit last message (Up) | not tested | client only, and no unit test names it |
| Recall sent texts (Ctrl+Up) | unit-tested only | `src/recall.rs`: client only |
| Escape marks the channel read | unit-tested only | `src/navkeys.rs`: client only; reading a channel: favorites_mutes_and_read_marks_follow_to_the_other_device |
| Mark all read (Shift+Esc) | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` (from its question; the key is client only) |
| Recent mentions (Ctrl+Shift+M), upload (Ctrl+U), account settings (Ctrl+Shift+A) | unit-tested only | `src/navkeys.rs`: client only |
| Reply to last message (Shift+Up), thread panel toggle (Ctrl+.), emoji picker (Ctrl+Shift+E) | unit-tested only | `src/navkeys.rs`: client only |
| Focus the message box, history back and forward, react to last message, previous and next team, channel info | unit-tested only | `src/navkeys.rs`: client only |
| Up / Down in the Threads list, Enter opens; Cmd/Ctrl+Shift+T opens it | unit-tested only | `src/threads.rs`: client only |
| Names for buttons, rows, avatars (screen reader tree) | unit-tested only | `src/a11y.rs`: client only |
| New message and "Connection lost" announced | unit-tested only | `src/a11y.rs`: client only |
| Verified with VoiceOver and other readers | cannot be here | needs a person with a screen reader |
| Keyboard-only use: Tab order, Esc closes, menus | unit-tested only | `src/a11y.rs`: client only |
| Focus returns to the box after a window closes | unit-tested only | `src/a11y.rs`: client only |
| Contrast AA in both themes (tested) | unit-tested only | `src/custom_theme.rs`: client only |
| Text size (four steps) | unit-tested only | `src/settings.rs`: client only |
| Reduce motion (setting) | unit-tested only | `src/motion.rs`: client only |
| Follow the OS reduced-motion and text-size settings | cannot be here | the system's settings |
| Full accessibility review | cannot be here | needs a person |
| Dark, Light, follow system | unit-tested only | `src/settings.rs`: client only |
| Mattermost preset themes (Denim, Sapphire, Quartz, Indigo, Onyx) and custom colours (paste a theme) | unit-tested only | `src/custom_theme.rs`: client only |
| Use the theme set in the account | server-tested | `the_theme_of_the_account_is_drawn_and_can_be_read` |
| Compact and standard message display | server-tested | `display_settings_of_the_account_reach_the_other_device` (that it is kept; the drawing is client only) |
| Several teams: rail, badges, switch, Cmd+1 to 9, last channel per team | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Create, join, leave, invite, settings, members | server-tested | `a_team_is_made_joined_ordered_and_left`, `the_windows_of_a_team_change_it_for_its_members` |
| Live team events | server-tested | `the_windows_of_a_team_change_it_for_its_members` |
| Drag to reorder teams | server-tested | `a_team_is_made_joined_ordered_and_left` (the order; the drag is client only) |
| Several servers at once | server-tested | `live_connection_of_another_server`, `live_connections_of_two_servers` (one server under two names) |
| `https://server/team/pl/{id}` and channel links open in the app | server-tested | `a_link_to_an_old_message_shows_it_among_its_neighbours`, `a_team_is_made_joined_ordered_and_left` |
| `mattermost://` links (macOS, Windows, Linux) | cannot be here | the system hands these over; what follows is the link above |
| `/team/messages/@user` direct-message links | server-tested | `a_link_to_a_channel_i_am_not_in_asks_before_it_joins` |
| Link to another team or unjoined channel: switch or join | server-tested | `a_link_to_a_channel_i_am_not_in_asks_before_it_joins`, `a_team_is_made_joined_ordered_and_left` |
| Picture viewer (larger view, Save) | server-tested | `files_are_sent_looked_at_and_saved_unchanged` |
| Next and previous picture in a post | not tested | client only, and no unit test names it |
| PDF, text, code and audio preview inside the app | server-tested | `files_are_sent_looked_at_and_saved_unchanged` (a text file; PDF and sound need their helper programs) |
| Copy public link | server-tested | `a_public_link_works_without_an_account_only_while_it_is_allowed` |
| Native save-as dialog | cannot be here | the system's dialog |
| Files of a channel, search | server-tested | `files_of_one_channel`, `files_are_sent_looked_at_and_saved_unchanged` |
| Measured frame cost, row height cache, no repaint when idle | unit-tested only | `src/perfbench.rs`: measured by the performance audits |
| Paged history, bounded memory (posts, pictures, rows) | unit-tested only | `src/perfbench.rs`: measured by the performance audits |
| Reconnect with a "Connection lost" banner and resync | server-tested | `after_a_lost_connection_the_messages_and_counts_are_there` |
| Reconnect back-off with jitter, 429 Retry-After | unit-tested only | `src/worker.rs`: a server that refuses on purpose is a test server of our own (`testhttp`) |
| Live connection through a web proxy | unit-tested only | `src/wsproxy.rs`: needs a proxy, which `testhttp` plays |
| Sidebar cost with thousands of channels | unit-tested only | `src/perfbench.rs`: measured by the performance audits |
| Optimistic send, Retry or Delete on a failed post; message cache for reading offline | server-tested | `a_message_that_failed_is_sent_again_or_dropped` (without the cache for reading offline) |

## The left panel ([matrix](../specs/069-left-panel-parity/parity-matrix.md))

| Row | Here | By what, or why not |
|---|---|---|
| Team rail (squares, one per team; hidden when only one team, the team name shows in the sidebar header instead) | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Unread / mention badge per team | server-tested | `a_team_is_made_joined_ordered_and_left`, `team_windows_and_archived_channels` |
| "+" on the rail: Join another team (list of open teams) | server-tested | `a_team_is_made_joined_ordered_and_left` (with a link; the list of open teams is not tried) |
| Team name menu (header chevron): Invite people, Team settings, Manage members, Leave team, Create a team, Learn about teams | server-tested | `the_windows_of_a_team_change_it_for_its_members`, `a_team_is_made_joined_ordered_and_left` |
| Join another team in the menu (web shows it only when open teams exist) | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Rail right-click / hover menu | unit-tested only | `src/rowmenu.rs`: client only; what it does is tested by the rows below |
| Create a team (name, URL, open invite) | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Invite people: To box (name or email), Invite, Copy invite link | server-tested | `the_windows_of_a_team_change_it_for_its_members`, `mails_and_their_links` (by name and by email) |
| Team settings: Info (name, description max 50, team icon, remove image) | server-tested | `the_windows_of_a_team_change_it_for_its_members` |
| Team settings: Access (Public or Private team, allowed email domains, Invite code + Regenerate) | server-tested | `the_windows_of_a_team_change_it_for_its_members`, `team_windows_and_archived_channels` |
| Manage members (list, roles, remove) | server-tested | `the_windows_of_a_team_change_it_for_its_members` |
| Leave team (confirm) | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Drag to reorder teams | server-tested | `a_team_is_made_joined_ordered_and_left` (the order; the drag is client only) |
| Cmd+1..9 switch team | unit-tested only | `src/navkeys.rs`: client only |
| Header "+" ("Browse or create channels") menu: Create new channel, Browse channels, Open a direct message, Create new user group, Create new category, Invite people | not tested | client only, and no unit test names it |
| "Add Channels" row at the end of Channels | not tested | client only, and no unit test names it |
| "Invite Members" row at the end of Direct messages | not tested | client only, and no unit test names it |
| Find channel box / Jump to (Cmd+K): recent first; channels, DMs, Threads, people | server-tested | `the_switcher_finds_channels_and_people` |
| Filter by unread (toggle, Cmd+Shift+U): hides all but unread and the open channel | unit-tested only | `src/sidebar.rs`: client only |
| Threads entry | server-tested | `thread_unread_counts_and_marks` |
| Drafts entry (count) | server-tested | `drafts_travel_between_two_apps` |
| Saved messages / Recent mentions (icons in the top bar) | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows`, `recent_mentions_list_what_names_me` |
| Fold / unfold by clicking the title (folded still shows unread and the open channel) | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Unread count shown on a folded header | unit-tested only | `src/categories.rs`: client only |
| Hover "..." button on every header | unit-tested only | `src/categories.rs`: client only |
| Mark category as read | unit-tested only | `src/categories.rs`: the request is the one of favorites_mutes_and_read_marks_follow_to_the_other_device |
| Mute / Unmute category | server-tested | `a_muted_category_mutes_its_channels_on_both_devices` |
| Sort: Alphabetically, Recent activity, Manually (check on the active one) | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Sort for Direct messages: Alphabetically, Recent activity (no Manually) | unit-tested only | `src/categories.rs`: the request is the one of the row above |
| Direct messages "Show": 10, 15, 20, 40 (how many recent DMs) | unit-tested only | `src/sidebar.rs`: client only |
| Create New Category (name dialog "Name your category", hint "Drag channels into this category", Cancel/Create) | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Rename category (custom only) | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Delete category (custom only; channels go back home) | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| "Open a direct message" item in the DM header menu | unit-tested only | `src/categories.rs`: client only |
| Hover "+" on the Direct messages header ("Write a direct message", Cmd+Shift+K) | not tested | client only, and no unit test names it |
| Drag and drop channels between and inside categories; drag categories | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` (the moves; the drag is client only) |
| Server categories on by default | server-tested | `the_servers_categories_are_the_sidebar_unless_switched_off`, `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Default grouping when categories are off keeps working | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Right-click menu | unit-tested only | `src/rowmenu.rs`: client only; what it does is tested by the rows below |
| Hover "..." button | unit-tested only | `src/rowmenu.rs`: client only |
| Favorite / Unfavorite | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Mute / Unmute channel | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Mark as Unread / Mark as read | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Move to... incl. New Category | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Copy Link | cannot be here | the clipboard is not written in a test |
| Add Members | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Notification preferences | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device` |
| Leave channel (confirm) | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored` |
| Unread badge, mention count, bold when unread, muted dimmed | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` (the counts; the drawing is client only) |
| Channel icons (globe public, lock private, archive box) | unit-tested only | `src/icons.rs`: client only |
| Presence dot, custom status emoji, "(you)" | server-tested | `presence_and_do_not_disturb_are_seen_by_others_and_kept`, `a_custom_status_is_seen_everywhere_until_it_ends` (what the apps know; the drawing is client only) |
| Favorite / Mute / Move to | unit-tested only | `src/categories.rs`: the requests are those of a channel's row |
| Mark as unread | unit-tested only | `src/unread.rs`: the request is the one of a channel's row |
| Close Conversation | server-tested | `conversations_are_opened_closed_and_come_back` |
| View profile (from row) | server-tested | `my_profile_is_changed_and_shown_on_my_card` (the card; the row's menu is client only) |
| Group message rows (numbered badge) | server-tested | `conversations_are_opened_closed_and_come_back` (the conversation; the badge is client only) |
| Sort Recent activity / Alphabetical; Show N | unit-tested only | `src/sidebar.rs`: client only |
| Favorite star next to the name | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| View Info | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Mute Channel | server-tested | `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Notification Preferences | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device` |
| Channel Settings (rename, URL, header, purpose, privacy, archive, bookmarks) | server-tested | `the_details_of_a_channel_change_for_everyone_in_it`, `a_channel_is_made_found_joined_left_archived_and_restored` |
| Bookmarks Bar submenu | server-tested | `channel_bookmarks` (the requests; the menu is client only) |
| Members (side panel: Channel admins / Members, Manage, Add) | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Move to... (from the header) | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| Leave Channel / Archive Channel (red) | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored` |
| Member count button, pinned, files, "Start call" | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows`, `files_are_sent_looked_at_and_saved_unchanged` (the windows it opens) |
| **Direct Messages** (built, `.1`; my own conversation and deactivated people I have one with open at a click; double-click-to-go is not offered) | server-tested | `conversations_are_opened_closed_and_come_back` |
| **Create a new channel** | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored` |
| **Create New Category** | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices` |
| **Browse Channels** | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored`, `team_windows_and_archived_channels` |
| **Find Channels** (Cmd+K) | server-tested | `the_switcher_finds_channels_and_people` |
| **Invite people to <team>** | server-tested | `the_windows_of_a_team_change_it_for_its_members`, `mails_and_their_links` |
| **Team Settings** | server-tested | `the_windows_of_a_team_change_it_for_its_members` |
| **Create a team** | server-tested | `a_team_is_made_joined_ordered_and_left` |
| **Leave team** confirm | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Open from author / @mention | unit-tested only | `src/profile.rs`: client only: the click |
| Open from a sidebar DM row, the member list, the switcher, the DM header picture or name | unit-tested only | `src/profile.rs`: client only: the click |
| Message (creates or opens the DM) | server-tested | `my_profile_is_changed_and_shown_on_my_card` |
| Message myself (own popover) | server-tested | `conversations_are_opened_closed_and_come_back` |
| Add to channel | unit-tested only | `src/profile.rs`: adding someone is tested from the channel's details |
| Local time, custom status, last online, role badge, email (if shown) | server-tested | `my_profile_is_changed_and_shown_on_my_card` (without local time and last online) |
| Mention / Copy @username (matterless extras) | cannot be here | the clipboard is not written in a test |
| Cmd+K | unit-tested only | `src/navkeys.rs`: client only |
| Cmd+Shift+K | unit-tested only | `src/navkeys.rs`: client only |
| Cmd+Shift+L | unit-tested only | `src/navkeys.rs`: client only |
| Cmd+Shift+U | unit-tested only | `src/navkeys.rs`: client only |
| Alt+Up / Alt+Down | unit-tested only | `src/navkeys.rs`: client only |
| Alt+Shift+Up / Down | unit-tested only | `src/navkeys.rs`: client only |
| Cmd+Shift+A (settings in older versions), Cmd+Shift+M (recent mentions), Cmd+Shift+E (emoji picker), Cmd+/ (shortcut list) | unit-tested only | `src/navkeys.rs`: client only |
| Cmd+1..9 | unit-tested only | `src/navkeys.rs`: client only |

## The admin console ([matrix](../specs/060-admin-console/parity-matrix.md))

| Row | Here | By what, or why not |
|---|---|---|
| Login, MFA, token login, SSO via token | server-tested | `multi_factor_sign_in_and_its_removal`, `access_tokens_and_their_longest_life` (single sign-on needs a service) |
| Channels list, unread, mark read/unread | server-tested | `posts_threads_and_unread_counts`, `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Post, edit, delete own post | server-tested | `a_message_is_sent_edited_and_deleted` |
| Reactions | server-tested | `reactions_come_and_go_for_everyone` |
| Threads panel (reply thread) | server-tested | `a_thread_is_answered_followed_and_left` |
| Collapsed reply threads, Threads view, follow | server-tested | `thread_unread_counts_and_marks`, `a_thread_is_answered_followed_and_left` |
| Search (words, from:, in:, on:, before:, after:) | server-tested | `the_search_understands_its_operators`, `a_day_in_the_search_is_my_day` |
| File search | server-tested | `files_of_one_channel` |
| Markdown, emoji, code blocks | unit-tested only | `src/markdown.rs`: client only |
| Attachments, images, video preview | server-tested | `files_are_sent_looked_at_and_saved_unchanged` (without video) |
| Send files (attach, drop, paste) | server-tested | `files_are_sent_looked_at_and_saved_unchanged` |
| Custom emoji display (chips, picker, message text) | server-tested | `an_emoji_of_ours_is_added_used_and_deleted` |
| Autocomplete @user ~channel :emoji: /command | server-tested | `commands_and_webhooks_show_in_the_channel`, `the_message_box_offers_people_the_server_knows` (commands and people; channels and emoji are client only) |
| Slash commands (built-in + server) | server-tested | `commands_and_webhooks_show_in_the_channel` |
| Typing indicators, presence dots | server-tested | `typing_is_seen_by_the_others_in_the_channel_and_in_the_thread`, `presence_and_do_not_disturb_are_seen_by_others_and_kept` |
| Set own status (online/away/DND/offline) | server-tested | `presence_and_do_not_disturb_are_seen_by_others_and_kept` |
| Custom status (emoji, text, expiry) | server-tested | `a_custom_status_is_seen_everywhere_until_it_ends` |
| Profile popover, own profile (name, picture, position) | server-tested | `my_profile_is_changed_and_shown_on_my_card`, `my_picture_is_changed_and_seen_by_others` |
| Profile > Security: change password | server-tested | `my_username_password_and_email` |
| Profile > Security: MFA setup/remove | server-tested | `multi_factor_sign_in_and_its_removal` |
| Profile > Security: sessions list/revoke | server-tested | `another_place_is_signed_out_and_then_this_app` |
| Profile > Security: personal access tokens (create/list/revoke/disable) | server-tested | `access_tokens_and_their_longest_life` |
| Change email | server-tested | `my_username_password_and_email` |
| Notification settings (global + per channel) | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device`, `only_what_i_asked_for_is_told` |
| Display settings (theme, clock, timezone, density) | server-tested | `the_time_zone_of_the_account_is_saved_and_followed`, `the_theme_of_the_account_is_drawn_and_can_be_read`, `display_settings_of_the_account_reach_the_other_device` |
| Sidebar categories, favorites, mute, reorder | server-tested | `categories_are_made_filled_sorted_and_deleted_on_both_devices`, `favorites_mutes_and_read_marks_follow_to_the_other_device` |
| Pinned messages | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Saved (flagged) messages | server-tested | `a_message_is_pinned_and_saved_and_found_in_the_windows` |
| Recent mentions | server-tested | `recent_mentions_list_what_names_me` |
| Drafts (persisted, synced) | server-tested | `drafts_travel_between_two_apps` |
| Scheduled messages | server-tested | `a_message_is_scheduled_changed_sent_now_and_deleted`, `scheduled_posts_keep_priority_and_burn_on_read` |
| Post reminders ("Remind") | server-tested | `a_reminder_is_taken_by_the_server` |
| Forward a message | server-tested | `a_message_is_forwarded_only_out_of_public_channels` |
| Message priority + persistent notifications + acknowledgement | server-tested | `an_urgent_message_is_acknowledged`, `scheduled_posts_keep_priority_and_burn_on_read` |
| Channel bookmarks | server-tested | `channel_bookmarks` |
| Browse channels (public) | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored` |
| Browse archived channels, unarchive | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored`, `team_windows_and_archived_channels` |
| Create channel, join, leave, archive | server-tested | `a_channel_is_made_found_joined_left_archived_and_restored` |
| Create group message / DM | server-tested | `conversations_are_opened_closed_and_come_back` |
| Convert GM to private channel | server-tested | `a_group_message_is_made_a_channel_in_its_details`, `channel_management_and_a_group_message_made_a_channel` |
| Convert channel public <-> private | server-tested | `the_details_of_a_channel_change_for_everyone_in_it`, `channel_management_and_a_group_message_made_a_channel` |
| Rename channel (name, URL) | server-tested | `the_details_of_a_channel_change_for_everyone_in_it`, `channel_management_and_a_group_message_made_a_channel` |
| Channel details, header, purpose, members, add/remove | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Channel member roles (make channel admin) | server-tested | `the_details_of_a_channel_change_for_everyone_in_it` |
| Channel notification preferences | server-tested | `the_notification_settings_of_a_channel_reach_the_server_and_another_device` |
| Team menu: Invite people (email, invite link) | server-tested | `the_windows_of_a_team_change_it_for_its_members`, `mails_and_their_links` |
| Team menu: Team settings (name, description, icon, open invite, allowed domains) | server-tested | `the_windows_of_a_team_change_it_for_its_members` |
| Team menu: Manage members (roles, remove) | server-tested | `the_windows_of_a_team_change_it_for_its_members` |
| Team menu: Leave team, create team, join with invite link | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Teams rail, badges, order | server-tested | `a_team_is_made_joined_ordered_and_left` |
| Integrations: incoming webhooks | server-tested | `webhooks`, `commands_and_webhooks_show_in_the_channel` |
| Integrations: outgoing webhooks | server-tested | `webhooks`, `the_other_program_gets_the_token_the_page_shows` |
| Integrations: slash commands (create, edit, regenerate token, delete) | server-tested | `slash_command`, `the_other_program_gets_the_token_the_page_shows` |
| Integrations: OAuth 2.0 apps | server-tested | `oauth_app_round_trip` |
| Integrations: Bot accounts (create, edit, disable, token) | server-tested | `bots_and_their_tokens`, `a_bots_tokens_and_owner` |
| Custom emoji: upload, delete, list | server-tested | `an_emoji_of_ours_is_added_used_and_deleted`, `custom_emoji` |
| Keyboard shortcuts | unit-tested only | `src/navkeys.rs`: client only |
| Do Not Disturb with expiry | server-tested | `presence_and_do_not_disturb_are_seen_by_others_and_kept` |
| Desktop notifications, badge, tray, autostart | server-tested | `only_what_i_asked_for_is_told` (the decision; badge, tray and login item need a person) |
| Link previews, YouTube | server-tested | `notices_and_previews_are_shown` (YouTube is a service outside) |
| Bot message attachment cards | server-tested | `a_form_that_talks_to_the_integration_before_it_is_sent` |
| Multiple servers | server-tested | `live_connection_of_another_server`, `live_connections_of_two_servers` (one server under two names) |
| Edition and License | server-tested | `the_figures_and_the_log_are_the_servers` |
| Workspace Optimization | server-tested | `the_figures_and_the_log_are_the_servers`, `connection_tests_and_database` (that it loads; the verdicts only as unit tests) |
| System Statistics | server-tested | `the_figures_and_the_log_are_the_servers` |
| Team Statistics | server-tested | `the_figures_and_the_log_are_the_servers` |
| Server Logs | server-tested | `the_figures_and_the_log_are_the_servers` |
| Reports > User report / Export | cannot be here | the export needs a Professional licence |
| Support packet | unit-tested only | `src/admin/reports.rs`: the free Entry licence may allow it; the packet holds the whole server's state and was not asked for |
| Users list | server-tested | `a_user_is_found_and_changed_on_the_users_page` (the search; the filters only as unit tests) |
| User detail ("User Configuration") | server-tested | `a_user_is_found_and_changed_on_the_users_page`, `users_teams_and_sessions` |
| Deactivate / activate | server-tested | `a_user_is_found_and_changed_on_the_users_page`, `users_teams_and_sessions` |
| Change role (Member, System Admin, plus manager roles) | server-tested | `a_user_is_found_and_changed_on_the_users_page`, `users_teams_and_sessions` (the manager roles need a licence) |
| Reset password (send email or set) | server-tested | `a_user_is_found_and_changed_on_the_users_page`, `mails_and_their_links` |
| Remove MFA | server-tested | `multi_factor_sign_in_and_its_removal` |
| Verify email | server-tested | `users_teams_and_sessions` |
| Revoke sessions (one / all) | server-tested | `a_user_is_found_and_changed_on_the_users_page`, `users_teams_and_sessions` (all users' was run once by hand: it would sign the other tests out) |
| Create user | server-tested | `users_teams_and_sessions` |
| Update user fields (name, email, username, position) | server-tested | `users_teams_and_sessions` |
| Add user to team, change team role, remove from team | server-tested | `users_teams_and_sessions` |
| Teams list | server-tested | `a_team_and_a_channel_are_changed_on_their_pages` |
| Team detail | server-tested | `a_team_and_a_channel_are_changed_on_their_pages`, `team_actions` |
| Channels list | server-tested | `a_team_and_a_channel_are_changed_on_their_pages` |
| Channel detail | server-tested | `a_team_and_a_channel_are_changed_on_their_pages`, `channel_actions`, `channel_moderation_round_trip` |
| Permissions: schemes | server-tested | `team_override_schemes` (that the server refuses it: making one needs a licence) |
| Permissions: system scheme editor | server-tested | `permission_editor_round_trip`, `permission_defaults_and_reset` |
| System Admins / Roles (system roles page) | server-tested | `users_teams_and_sessions` (who holds which; what they allow needs a licence) |
| Web Server | server-tested | `settings_of_every_page_are_saved_and_read_back`, `settings_with_the_restart_hint_do_nothing_before_it` |
| Database | server-tested | `settings_of_every_page_are_saved_and_read_back`, `connection_tests_and_database` |
| File Storage | server-tested | `settings_of_every_page_are_saved_and_read_back`, `connection_tests_and_database` (S3 against a stand-in only: `a_file_storage_test_succeeds_with_the_typed_and_the_saved_secret_and_fails_after_30_s`) |
| Image Proxy | server-tested | `image_links_with_the_image_proxy_on` |
| SMTP | server-tested | `settings_of_every_page_are_saved_and_read_back`, `a_saved_secret_is_emptied_and_the_others_stay`, `connection_tests_and_database` |
| Push Notification Server | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page; a push needs a phone) |
| Rate Limiting | server-tested | `settings_of_every_page_are_saved_and_read_back`, `settings_with_the_restart_hint_do_nothing_before_it` |
| Logging | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Session Lengths | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Performance Monitoring | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Developer | server-tested | `settings_of_every_page_are_saved_and_read_back`, `every_kind_of_field_reaches_the_integration` |
| Environment overrides | server-tested | `environment_actions` |
| Customization | server-tested | `settings_of_every_page_are_saved_and_read_back`, `the_brand_image_is_uploaded_shown_and_removed`, `theme_settings` |
| Localization | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Users and Teams | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Notifications (under Environment in the sidebar) | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| System-wide Notifications (announcement banner) | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Emoji | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Posts | server-tested | `settings_of_every_page_are_saved_and_read_back`, `latex_settings_reach_the_app` |
| File Sharing and Downloads | server-tested | `settings_of_every_page_are_saved_and_read_back`, `a_file_the_server_refuses_says_why_and_can_be_tried_again` |
| Public Links | server-tested | `a_public_link_works_without_an_account_only_while_it_is_allowed`, `environment_actions` |
| Notices | unit-tested only | `src/admin/config.rs`: switching them on makes the server call Mattermost; that they exist: every_setting_of_the_pages_exists |
| Signup | server-tested | `settings_of_every_page_are_saved_and_read_back`, `environment_actions` |
| Email | server-tested | `mails_and_their_links` |
| Password | server-tested | `settings_of_every_page_are_saved_and_read_back`, `a_refused_setting_is_named_and_told_beside_its_box` |
| MFA | server-tested | `multi_factor_sign_in_and_its_removal` |
| Plugin Management | server-tested | `plugins_are_listed_started_stopped_and_removed`, `plugin_switches` |
| Bot Accounts | server-tested | `bots_and_their_tokens` |
| Integration Management | server-tested | `settings_of_every_page_are_saved_and_read_back`, `access_tokens_and_their_longest_life`, `oauth_app_round_trip` |
| GIF | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| CORS | server-tested | `settings_of_every_page_are_saved_and_read_back`, `settings_with_the_restart_hint_do_nothing_before_it` |
| Embedding | unit-tested only | `src/admin/config.rs`: on the CORS page; saving it goes the way of the others there |
| Audit Logging (Beta: File Enabled, File Name, Advanced Logging; needs restart) | unit-tested only | `src/admin/config.rs`: read only here |
| Features | server-tested | `settings_of_every_page_are_saved_and_read_back` (one setting of the page) |
| Feature Flags | server-tested | `the_figures_and_the_log_are_the_servers` |
