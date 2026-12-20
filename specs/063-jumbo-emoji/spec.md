# Feature Specification: Jumbo emoji

**Feature Branch**: `feat/jumbo-emoji`
**Status**: Implemented; the detection is unit-tested, the drawing has not been seen on a real screen.

## User Scenarios & Testing
1. **Given** a message that is only emoji (unicode or `:name:`, whitespace between), **Then** it is drawn at about 2.2 times the body size (scales with Text size).
2. **Given** any other text, link, code, mention, unknown `:name:`, more than 27 emoji, or an attached file, **Then** it is drawn normally.
3. **Given** a server emoji in such a message, **Then** its picture is drawn (animated ones animate, still when reduced motion is on) until loaded it shows `:name:` small.

## Requirements
- **FR-001** `jumbo::is_emoji_only(text, custom) -> Option<Vec<Piece>>` is pure and bounded: text over 512 bytes, over 27 emoji, empty or whitespace only gives None; the unicode match tries at most 12 characters per emoji (ZWJ, skin tones, flags, keycaps, with or without the variation selector); plain ASCII is never an emoji unless a keycap; `:name:` is a built-in name first, else a server emoji (`custom(name)`), else None.
- **FR-002** `jumbo::draw` reuses `custom_emoji::State::texture_at` (existing frame and size caps) and `media::fit_size`. Used by `draw_post` (main list and thread panel only; not search, pins or previews, which draw their own text).

## Out of scope
Inline server emoji inside mixed text; skin-tone shortcodes (`:+1::skin-tone-2:`).
