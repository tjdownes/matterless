# Feature Specification: Color emoji

**Feature Branch**: `feat/color-emoji` (bead `mtl-dua`)
**Status**: Implemented (custom server emoji and reactions are separate beads)

## User Scenarios & Testing

### User Story 1 - Emoji look like emoji (Priority: P1)

Emoji in messages (typed as characters or as `:shortcodes:`) are drawn in full color instead of flat grey glyphs.

**Acceptance Scenarios**:
1. **Given** a computer with a system color emoji font (Apple Color Emoji, Segoe UI Emoji, Noto Color Emoji), **Then** emoji in messages, threads, names and the composer are drawn in color.
2. **Given** no such font, **Then** emoji may show as empty boxes (not verified on such a machine).
3b. Symbols that Inter or the built-in text fonts also contain (❤ ⚠ ★ ✓ → © ™) stay flat; that is the price of keeping ordinary text unaffected.
3. Normal text is unaffected: the bundled Inter font stays first in line for every character it has.

## Requirements

- **FR-001**: Nothing is bundled or downloaded and the project contains no `unsafe` code: epaint's `color_fonts` feature is enabled and eframe's own system font lookup (`egui_system_font_provider`) finds the operating system's color emoji font, so no emoji artwork license applies to this project.
- **FR-002**: The system font is only a fallback for characters the bundled and built-in fonts lack, so ordinary text is unaffected.
- **FR-003**: egui 0.38 shapes grapheme clusters, so flags, skin tones and ZWJ sequences should come out as one emoji (measured on glyph advances; not yet checked on screen).

## Out of scope

Custom server emoji (images), reactions, the emoji picker (see beads).
