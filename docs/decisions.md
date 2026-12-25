# Decisions made without asking

- **Dialog default focus (mtl-3ax)**: only a primary (non-destructive) footer button is focused on opening; destructive and secondary-only footers focus nothing. Why: Enter as the default action without ever deleting by a repeated Enter. Undo: `Parts::footer` in `src/dialog.rs`.
- **No default for some questions (mtl-3ax)**: `.no_default()` on the @all question, saving over someone else's message, the large-invitation question and server-sent interactive dialogs, joining a channel from a link, Send now, member role changes and mark-all-read. Why: they open from an Enter, can arrive while one types, or are costly to take back after a double Enter. Undo: remove the call.
- **Held keys (mtl-3ax)**: a dialog footer ignores repeated Enter and Space. Undo: the `retain` in `Parts::footer`.
- **Enter in a one-line `kit::Field` presses the footer's primary button (mtl-3ax)**: never a destructive one. Undo: `submits` in `src/kit.rs`.
- **One line changed in the vendored `egui_commonmark_backend` (mtl-3ax)**: a code block is named "Code" for screen readers. Undo: delete the line in `vendor/egui_commonmark_backend/src/elements.rs`.
# Decisions

- **One notices file for all platforms** (bead mtl-53n). Why: every installer and the About window already carry `THIRD-PARTY-NOTICES.md`; per-platform files would need packaging and `include_str!` changes for no legal gain (extra notices are harmless), and a column says which platform uses each crate. Undo: make `tools/third-party-notices.sh` write one file per entry of `SHIPPED`.
- **Licence files in subdirectories of crates are printed** (except under `tests/`). Why: they cover vendored code and data that is compiled in (aws-lc, ring's fiat, chrono-tz, regex-syntax's Unicode tables); printing a few that are not is harmless. Undo: restrict the walk to the crate root.
- **The staleness check lives in `tools/audit.sh`**, not in `tools/check.sh`. Why: it needs the crates of all platforms fetched (network); CI already runs audit.sh on every pull request. Undo: delete its last three commands.
# Judgement calls

- **Mute after a click (mtl-xd9):** for 10 s after the server accepts a mute or unmute, member lists do not override it (a list asked for earlier may arrive late). Chosen over request numbering for size. Undo: remove `FavState::settled`.
- **Profile names (mtl-k2v):** `first_name`, `last_name`, `nickname`, `position` are now cleaned as message text when they arrive (script joiners and direction marks stay, bidi overrides and controls go); every place that shows them cleans them again as a name. Undo: put `deserialize_with = "text"` back on those fields.
- **Unconfirmed sign-out (mtl-18m):** any logout failure except 401 (already ended) is shown on the sign-in screen; nothing is retried. Undo: drop `Evt::LogoutFailed`.
- **Custom emoji (mtl-0mw):** follow `emoji_added` and read the list again after a reconnect; no refresh triggered by unknown names (the two cover additions, and unknown names are attacker-chosen). Undo: remove `State::reread` and the `emoji_added` arm.
- **/leave (mtl-gkz):** already switched channel (the server's `goto_location` is followed), so only the command-list retry and a 30 s limit on a pending page were added; thread-box command notices stay above the channel box (left for a later bead).
# Decisions

- Minimum desktop app version is on the Web Server page, not Customization: the server guards it with the web server permission. Undo: move its line in `src/admin/config_fields.rs`.
- Brand image upload, salt regeneration and invite invalidation are not part of the settings pages: they are actions, not settings, and stay in mtl-b37.29 and mtl-b37.12. Undo: nothing to undo.
- The password page shows one plain sentence instead of copying the web console's error message. Undo: remove `password_rule`.
- **Permission editor (mtl-b37.14):** only a curated list of permissions (`EDITABLE`, levels from the server's `permission.go`) can be ticked; the System Administrator role, `manage_system`, `manage_roles` and System Console permissions are never changed. Why: a tick at the wrong level would hand every member a server-wide right, and an untouched administrator can always undo. Undo: extend `EDITABLE` in `src/admin/schemes_edit.rs`.
- **Typed REMOVE only when guests or members lose rights**, and at most 40 changes per save (the dialog lists each one). Undo: `role_question` and `CHANGES_MAX`.
- **The ticks that were sent are dropped after every save, refused or not** (the other section keeps its own), and the server's values are read again. Why: after a partial or uncertain save old ticks could mislead. Undo: clear them only on `Ok` in `schemes::State::apply`.
- **Creating, assigning and deleting team override schemes left out** (licence-gated, not testable on the owner's server); filed as a bead. Undo: nothing to undo.
- **Guests can only be granted the web console's guest permissions** (`GUEST_GRANTS`); removal stays open. **Typed GRANT** when members get `manage_team`, `manage_team_roles`, `manage_channel_roles`, `promote_guest` or `demote_to_guest`. Undo: `GUEST_GRANTS` and `ROLE_GRANTS` in `src/admin/schemes_edit.rs`.
