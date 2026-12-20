# Feature Specification: Custom server emoji, and who reacted

**Feature Branch**: `feat/custom-emoji` | **Bead**: mtl-dua | **Status**: Implemented (not run against a live server or looked at on screen)

## User Scenarios & Testing

1. A reaction with a custom emoji shows its picture on the chip (the `:name:` text until the picture is loaded, and always when it cannot be shown).
2. The reaction picker lists the server's custom emoji under **Custom**; typing searches them by name; choosing one reacts.
3. Typing `:par` in the message box also suggests custom emoji (`:party_parrot:  (custom)`), inserted as `:name: `.
4. Hovering a chip shows `:name:  N`, the first 10 people who used it (you as "You") and "and N more".

## Requirements

- **FR-001**: The list is read once per session (`GET /emoji?page=N&per_page=200&sort=name`, pages 0..9, stops on a short page; a later failing page ends the list early). Entries need a `safe_id` id and a `valid_emoji_name` name; repeated names are dropped. A failed first page is shown only in the picker, with the server's reason, and asked for again each time the picker opens.
- **FR-002**: Pictures: `GET /emoji/{id}/image` on a dedicated thread, only for emoji met while drawing (chips on screen; at most 48 in the picker). Limits `media::EMOJI`: 512 KB body, 1024 px side, 16 MB decoder memory, shrunk to 64 px; PNG, JPEG, GIF and WebP (animated ones: only the first frame is used), body limit now 1 MB; decoder panics count as a failed picture. Failures are silent and never retried in the session. At most 128 textures are kept; the least recently drawn go first (`pictures_to_evict`).
- **FR-003**: `emoji::lookup` and `emoji::search` are unchanged (standard emoji only); custom names live in `custom_emoji.rs`. A standard name always wins over a custom one with the same name.
- **FR-004**: Autocomplete: `complete::merge_emoji` puts prefix matches first (standard before custom), capped at 6.
- **FR-005**: Reaction tooltip: `reactors_text`: up to 10 names, cleaned with `clean_name`; unknown ids are looked up once, when hovered.
- **FR-006**: State is cleared at sign-out (textures dropped); answers arrive through the session's gate and are ignored when signed out; a picture is accepted only for an id that was asked for. The list is server-wide, so a team switch does not reload it.

## Decisions and limits

- **Message text**: custom emoji stay `:name:` text. The egui markdown renderer has no inline images, and `markdown::emoji_outside_code` (fuzzed) turns text into text; a picture would need a second layout path. Not done.
- **Animated GIF/WebP**: they play (picker and chips): `media::decode_emoji` keeps up to 40 frames, each shrunk to 64 px; `custom_emoji::State` keeps at most 32 animations (`MAX_ANIMATED`), picks the frame by the clock (`texture_at`) and asks the app for a repaint when the next frame is due (`take_repaint`). Not animated: custom emoji in message text (they stay `:name:`).
- The quick bar and the recent list offer standard emoji only (`recent::top`).
- Not verified: behaviour against a real server, the look of chips and the picker, GIF emoji on screen.
