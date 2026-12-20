# Feature Specification: Emoji names like Mattermost

**Feature Branch**: `feat/emoji`
**Status**: Implemented with Mattermost's own names (emoji-datasource, MIT, downloaded once with the owner's OK on 2026-12-19 and bundled as `assets/emoji-names.tsv`, 41 KB, 1919 emoji).

## User Scenarios & Testing

`:rolling_on_the_floor_laughing:` (the name Mattermost uses) shows as 🤣 in messages and reactions instead of as text; so do the many emoji that have no GitHub-style shortcode. The reaction picker and the `:emoji` suggestions find emoji by either kind of name and can pick every emoji.

**Acceptance Scenarios**:
1. A message with `:rolling_on_the_floor_laughing:`, `:rofl:` or `:+1:` shows the emoji; a reaction with such a name shows as a chip with the emoji.
2. Searching "rolling on" or "rofl" in the picker finds 🤣; choosing an emoji with no GitHub shortcode works (it used to fail with an empty name).
3. Names Mattermost does not know (custom server emoji) still show as `:name:`.

## Requirements

- **FR-001**: `emoji::lookup` accepts a Mattermost name (`rolling_on_the_floor_laughing`, `smiling_face_with_3_hearts`, `star-struck`), a GitHub shortcode (`rofl`), a Unicode-style name or a small alias list; case-insensitive; names over 64 characters are refused. Mattermost names win when two emoji share a spelling.
- **FR-001a**: Names resolve in three passes: Mattermost's first names, its other names, then extra spellings, so an extra spelling never beats a Mattermost name (tested for every name in the list).
- **FR-002**: `Emoji::send` is Mattermost's first name for the emoji (the one other clients know); emoji the list lacks fall back to the GitHub shortcode or the Unicode name. Every name is within `valid_emoji_name`'s rules and finds its emoji again (tested for all of them).
- **FR-003**: Search and `:` suggestions cover every spelling, prefix matches first; skin-tone variants and the few emoji the Mattermost list does not have (seven newer ones: they can be read but their name would be invented) are not offered. Names are matched case-insensitively and ignoring punctuation, which is more lenient than Mattermost.
- **FR-004**: Markdown shortcodes up to 64 characters are replaced (was 32).
- **FR-005**: The data file is generated from iamcal/emoji-data `emoji.json` (name list + code points only); its MIT notice is `assets/emoji-data-LICENSE.txt`. To refresh it: download `emoji.json`, keep `short_names` and `unified` per emoji, tab-separated, one line each.

## Out of scope

Skin-tone modifiers (`:+1::skin-tone-2:`), custom server emoji images (separate bead).
