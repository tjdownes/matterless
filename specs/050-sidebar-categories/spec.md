# Feature Specification: Sidebar categories

**Feature Branch**: `feat/sidebar-categories` (bead `mtl-b20`)
**Status**: Implemented, on by default since `mtl-yab0.16` (Settings > Sidebar "Use my server's sidebar categories"); used by the owner against one server; the look of the whole panel is still to be checked by eye. It writes to the account: `PUT .../categories`, `PUT .../categories/order`, `POST`, `DELETE`.

## User Scenarios & Testing

### User Story 1 - See the server's categories (P1)
1. **Given** the server supports categories, **When** a team opens, **Then** the sidebar lists its categories in the server's order, each with its channels sorted as the category says (alpha, recent, manual).
2. **Given** the call fails or returns nothing, **Then** the sidebar uses the previous Favorites / Unreads / Channels / Direct messages grouping.
3. **When** another device changes a category (`sidebar_category_created|updated|deleted|order_updated`) or the socket reconnects, **Then** the list is fetched again.

### User Story 2 - Fold and sort (P1)
1. Clicking a title folds it (saved as `collapsed`); a folded category still shows unread channels and the open channel.
2. The title's right-click menu sets alpha, recent or manual sorting (saved as `sorting`).

### User Story 3 - Organise (P2)
1. Create, rename, delete custom categories (a name dialog; delete asks first and moves channels back to their home category).
2. **Move to…** from a channel's menu; Move up / Move down for channels (manual order) and for categories.
3. Favorite / Unfavorite move the channel into / out of the Favorites category (one source of truth).

## Requirements
- **FR-001**: All server data is bounded and checked (`categories::parse`); a channel is shown exactly once and never vanishes (`layout`).
- **FR-002**: Changes are optimistic; after the last write in flight ends the list is fetched again (this also undoes a refused change); an older fetch never overwrites a write in flight.
- **FR-003**: Pure logic (parse, layout, moves, bodies, refetch state) lives in `src/categories.rs` with unit tests.
- **FR-005**: One write at a time, in order, built when sent; never send ids of channels left this session; keep unknown ids; the order PUT holds every id the server listed; names at most 22 characters and unique; a muted category is only marked.
- **FR-004**: The name dialog counts as a modal window in every keyboard guard (through `chan_modal`).

## Out of scope
Drag and drop, muting a category, the "unreads first" option, per-category channel counts.
