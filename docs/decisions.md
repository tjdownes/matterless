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
- Test and maintenance buttons sit under the settings of their page and need write permission for that page; the server makes the final check. Undo: `Action::on_page` in `src/admin/env_actions.rs`.
- A connection test sends the whole email or file settings section as the server just gave it, with the typed values over it (the server wants every field). Untyped secrets stay the server's mask, which the server replaces or refuses itself. Undo: `test_body`.
- File storage is tested with `/file/s3_test`, not `/file/test`: the old path also exists on older servers. Undo: one line in `env_actions::run`.
- The public link salt is made here (32 characters from the system's random numbers) and written with a settings patch, since the server has no endpoint for it. The server never shows it back, so success means the patch was accepted. Undo: remove `Action::NewSalt`.
- Only email invite invalidation and salt regeneration ask for a typed word (they cannot be undone); reload, purge and recycle ask with a warning. Undo: `.typed(...)` in `env_actions::ask`.
