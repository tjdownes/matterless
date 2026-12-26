# 059 Settings parity

Owner request: the Settings window must keep one size, and have the settings of the Mattermost client.

## Window
Fixed content size 720x560 (smaller only if the screen is), left menu of sections, right page in a ScrollArea (auto_shrink off). Test: `the_window_is_the_same_size_in_every_section`.

## Sidebar folding
Favorites, Channels and Direct messages of the app's own grouping fold (`fold_mask` in the config, all sections of the account share it). Folded sections still show unread channels and the open one, a mentions pill on the header, and the header's accessible label says expanded or collapsed. Alt+Up/Down skips hidden channels. The categories header from `categories.rs` is reused.

## Settings
Status: wired = already honoured, now = implemented here, grey = shown greyed with the reason. Account = stored on the server (`PUT /users/me/preferences`, or `PUT /users/me/patch` for notify props); values validated, late answers dropped after sign-out, a refused save is shown and reverted.

| Setting | Status |
|---|---|
| Theme | wired (the app's own, Mattermost's presets, and a pasted custom theme); the account's theme is read when "Use my Mattermost theme" is on (bead mtl-qwzp), never written |
| Clock 12/24 (military_time) | now, account (System is local only, and asks the system: bead mtl-7h3) |
| Time zone (`timezone` of my user, `PUT /users/me/patch`; bead mtl-vsd) | now, account: automatic, or a chosen zone that every time in the app follows |
| Message display (message_display) | now, account, maps to density |
| Link previews (link_previews) | now, account |
| Linked pictures (collapse_previews) | now, account (hidden instead of collapsed) |
| Group unreads (show_unread_section) | now, account |
| Send on Ctrl+Enter (send_on_ctrl_enter, 3 values) | now, account |
| Join and leave messages (advanced_settings/join_leave) | now, account |
| Desktop notify level, first name, @channel, mention words, replies | now, account notify_props (read already by `notify::Prefs`) |
| Push, email | now, account; used by other devices only, labelled |
| Teammate name display, collapsed threads, channel display, language, DM limit, sync drafts, unread scroll position, unread count on tab | grey |
| Dock bounce, hardware accel (spell check is built: a switch in Advanced, mtl-3e54) | grey |
| Change password, MFA | skipped (web only; text in Security) |
| Automatic replies, notification sound choice | grey |
