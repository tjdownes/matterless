# Feature Specification: The message hover bar

**Feature Branch**: `feat/hover-bar`
**Status**: Implemented (looks and sync with the web app not verified on screen/server).

## User Scenarios & Testing

Hovering a message shows a rounded bar at its right (like Mattermost): the three most used reaction emoji, **add reaction**, **save**, **reply**, **more actions**. More actions opens a menu: Edit and Delete (own messages), Pin to channel / Unpin, Copy text.

**Acceptance Scenarios**:
1. Clicking one of the three emoji toggles my reaction at once; the more I use an emoji the earlier it shows; with no history the bar offers thumbs up, grinning face and check mark.
2. The smiley opens the reaction picker; the star saves/unsaves (filled when saved); the arrow opens the thread (only where threads are available: the channel list, not inside a thread panel).
3. The bar stays while the more-actions menu is open even if the pointer leaves the row; it never shows for system messages or while a message is being edited.
4. In a narrow panel buttons drop out in this order: the third, second and first emoji, then save, then reply, then add reaction; more actions is always kept.
5. Icons are drawn with the painter (no font symbols that could be missing).

## Requirements

- **FR-001**: `recent::bump/top` order by use count, ties by recency; list capped at 30; names validated; JSON is `[{"name","usageCount"}]`.
- **FR-002**: On sign-in `GET /users/me/preferences/recent_emojis`; on each added reaction `PUT /users/me/preferences` with category `recent_emojis`, name = my user id. Both best effort on their own threads; a failure leaves the list local. shortcut: category/name follow the web app from memory and are not verified against a live server.
- **FR-003**: Copy text copies the raw message text to the clipboard on click only.
- **FR-004**: `bar_tools` decides what fits and is unit tested.

## Out of scope

Mark unread, "remind me", copy link, "forward", message-menu items for others' messages (flag as inappropriate), keyboard access to the bar, a screen-reader label for the icons (hover text exists).
