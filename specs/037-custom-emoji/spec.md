# Feature Specification: Custom server emoji, and who reacted

**Feature Branch**: `feat/custom-emoji` | **Bead**: mtl-dua | **Status**: Implemented (not run against a live server or looked at on screen)

## User Scenarios & Testing

1. A reaction with a custom emoji shows its picture on the chip (the `:name:` text until the picture is loaded, and always when it cannot be shown).
2. The reaction picker lists the server's custom emoji under **Custom**; typing searches them by name; choosing one reacts.
3. Typing `:par` in the message box also suggests custom emoji (`:party_parrot:  (custom)`), inserted as `:name: `.
4. Hovering a chip shows `:name:  N`, the first 10 people who used it (you as "You") and "and N more".

## Requirements

- **FR-001**: The list is read once per session (`GET /emoji?page=N&per_page=200&sort=name`, pages 0..9, stops on a short page; a later failing page ends the list early). Entries need a `safe_id` id and a `valid_emoji_name` name; repeated names are dropped. A failed first page is shown only in the picker, with the server's reason, and asked for again each time the picker opens.
- **FR-002**: Pictures: `GET /emoji/{id}/image` on a dedicated thread, only for emoji met while drawing (chips on screen; at most 48 in the picker). Limits `media::EMOJI`: 512 KB body, 1024 px side, 16 MB decoder memory, shrunk to 64 px; PNG, JPEG, GIF and WebP (animated ones: only the first frame is used), body limit now 1 MB; decoder panics count as a failed picture. Failures are silent; only network, 408, 429 and 5xx failures are retried (after 30 s, 2 min and 10 min). At most 128 textures are kept; the least recently drawn go first (`pictures_to_evict`).
- **FR-003**: `emoji::lookup` and `emoji::search` are unchanged (standard emoji only); custom names live in `custom_emoji.rs`. A standard name always wins over a custom one with the same name.
- **FR-004**: Autocomplete: `complete::merge_emoji` puts prefix matches first (standard before custom), capped at 6.
- **FR-005**: Reaction tooltip: `reactors_text`: up to 10 names, cleaned with `clean_name`; unknown ids are looked up once, when hovered.
- **FR-006**: State is cleared at sign-out (textures dropped); answers arrive through the session's gate and are ignored when signed out; a picture is accepted only for an id that was asked for. The list is server-wide, so a team switch does not reload it.

## Decisions and limits

- **Message text** (mtl-2fh): `markdown::emoji_spots` finds server emoji names in the prepared Markdown (not in code, links, HTML or reference definitions; at most 64 a message), and at draw time the loaded ones become `![:name:](ml-emoji://texture/w/h)` images, which `custom_emoji::Loader` resolves to the textures already held: the viewer fetches nothing. Spots are dropped for a message where pictures would change its links or leave any other image. Pictures are asked for, cached and evicted as for chips. The preview of the message box draws them the same way (mtl-037u).
- **Animated GIF/WebP**: they play (picker, chips, message text): `media::decode_emoji` keeps up to 40 frames, each shrunk to 64 px; `custom_emoji::State` keeps at most 32 animations (`MAX_ANIMATED`), picks the frame by the clock (`texture_at`) and asks the app for a repaint when the next frame is due (`take_repaint`).
- **Managing** (mtl-b37.20, `emoji_admin.rs`): "Custom emoji…" in the picker. Add: `POST /emoji` (multipart `image` and `emoji` = `{name, creator_id}`), `create_emojis`; delete: `DELETE /emoji/{id}`, `delete_emojis`, plus `delete_others_emojis` for another's; asked first. Limits from the server: 512 KiB request, 1028 px a side, 70 GIF frames (left to the server). The list is updated from the server's answer; the `emoji_added` WebSocket event is not handled.
- The quick bar and the recent list offer standard emoji only (`recent::top`).
- Not verified: behaviour against a real server, the look of chips and the picker, GIF emoji on screen.
