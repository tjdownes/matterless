# Feature Specification: A real emoji picker

**Feature Branch**: `feat/emoji-picker` (owner feedback of 2026-12-20: "only shows a few emojis")
**Status**: Implemented; not seen on screen by the author. Search results are capped (300 standard, 100 custom); a new query starts at the top; Enter in the search box picks the first hit.

## User Scenarios & Testing

The reaction picker shows every emoji in scrollable categories (Smileys & Emotion, People & Body, Animals & Nature, Food & Drink, Travel & Places, Activities, Objects, Symbols, Flags), a "Frequently used" section first (the emoji I react with most, shared with the quick bar) and the server's custom emoji last. A tab bar of category icons jumps to a category; typing searches every emoji and the custom ones by any of their names; Enter picks the first hit; Esc closes.

## Requirements

- **FR-001**: The list is virtual (`ScrollArea::show_rows`): only the rows in view are built, so about 1900 emoji cost the same as a screenful; a custom emoji's picture is requested only when its row comes into view (`custom.texture` registers the request).
- **FR-002**: Categories come from the `emojis` crate groups (`emoji::GROUPS`, `emoji::in_group`); skin-tone variants and the few emoji the Mattermost name list lacks are not offered (spec 024); each emoji appears once (tested).
- **FR-003**: Choosing an emoji sends Mattermost's name for it (`Emoji::send`), as before.
- **FR-004**: Also in this change: the "N replies" link shows a hand cursor and an underline on hover; buttons no longer grow by a pixel on hover (`expansion = 0` in the theme). egui only paints that growth (it does not move other widgets), so this removes a visible wobble of the reaction chips but may not be the whole cause of the shift the owner saw: to be re-checked on screen.

## Out of scope

Skin-tone selection, recently used custom emoji, keyboard navigation inside the grid, emoji in the message box (`:` suggestions exist).
