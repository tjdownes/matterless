# Feature Specification: Desktop notifications

**Feature Branch**: `feat/notifications` (bead `mtl-htv`)
**Created**: 2026-12-19
**Status**: Implemented (dock badge split out as `mtl-grx`)

## User Scenarios & Testing

### User Story 1 - Hear about mentions and direct messages (Priority: P1)

When someone sends me a direct or group message (including the first message from someone new) or mentions me, and I am not already looking at that channel, I get a desktop notification with the sender and the start of the message. The window title shows how many mentions are waiting.

**Acceptance Scenarios**:
1. **Given** the app is in the background, **When** a DM arrives, **Then** a notification shows the sender and up to ~120 characters.
2. **Given** the window is focused on channel A, **When** a mention arrives in channel B, **Then** a notification is shown.
3. **Given** the window is focused on channel A, **When** a message arrives in A, **Then** no notification.
4. **Given** my own message echoes back, **Then** no notification.
5. **Given** Alerts is switched off (sidebar footer), **Then** no notifications; the setting persists across launches.
6. **Given** a burst of messages in one channel, **Then** at most one notification per channel every 3 seconds.
7. **Given** unread mentions exist, **Then** the window title is "(N) matterless".

## Requirements

- **FR-001**: Only direct/group messages and whole-word `@username` mentions notify (the server's @channel/keyword rules are not mirrored).
- **FR-002**: The notification text is the sender and message start; users can turn alerts off.
- **FR-003**: A failed notification (no permission, no daemon) never affects the app.

## Out of scope

Sounds, per-channel mute, dock/tray badge (`mtl-grx`), clicking a notification to open the channel.
