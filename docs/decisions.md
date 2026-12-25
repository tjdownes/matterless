# Judgement calls

- **Mute after a click (mtl-xd9):** for 10 s after the server accepts a mute or unmute, member lists do not override it (a list asked for earlier may arrive late). Chosen over request numbering for size. Undo: remove `FavState::settled`.
- **Profile names (mtl-k2v):** `first_name`, `last_name`, `nickname`, `position` are now cleaned as message text when they arrive (script joiners and direction marks stay, bidi overrides and controls go); every place that shows them cleans them again as a name. Undo: put `deserialize_with = "text"` back on those fields.
- **Unconfirmed sign-out (mtl-18m):** any logout failure except 401 (already ended) is shown on the sign-in screen; nothing is retried. Undo: drop `Evt::LogoutFailed`.
- **Custom emoji (mtl-0mw):** follow `emoji_added` and read the list again after a reconnect; no refresh triggered by unknown names (the two cover additions, and unknown names are attacker-chosen). Undo: remove `State::reread` and the `emoji_added` arm.
- **/leave (mtl-gkz):** already switched channel (the server's `goto_location` is followed), so only the command-list retry and a 30 s limit on a pending page were added; thread-box command notices stay above the channel box (left for a later bead).
