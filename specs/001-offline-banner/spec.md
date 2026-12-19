# Feature Specification: Offline banner

**Feature Branch**: `feat/offline-banner` (bead `mtl-bkp`)
**Created**: 2026-12-19
**Status**: Implemented
**Design**: canvas artboard "Empty and reconnecting"

## User Scenarios & Testing

### User Story 1 - Know when live updates stopped (Priority: P1)

When the live connection drops (sleep, Wi-Fi change, server restart), the user sees an amber banner across the top saying live updates are paused and the app is reconnecting. When the connection is back, the banner disappears by itself.

**Why this priority**: today a dead connection looks identical to a quiet channel.

**Independent Test**: sign in, turn Wi-Fi off for ~2 minutes, observe the banner; turn it on, observe it clear and the open channel refresh.

**Acceptance Scenarios**:
1. **Given** a working connection, **When** it drops or goes silent for ~90 s, **Then** the banner appears.
2. **Given** the banner is showing, **When** a new connection is established and the server answers, **Then** the banner disappears.
3. **Given** the first connection attempt after sign-in fails, **Then** the banner appears (no silent failure).
4. **Given** the banner is showing, **When** the user sends a message, **Then** the app tries to send it over the normal API; if that fails the text is restored and the error shown (the live connection is not needed for sending, but being offline fails both).
5. **Given** a server that accepts the connection and drops it within seconds, **Then** the banner may toggle (it reflects reality) but the channel refetch is deferred until a connection has lasted ~10 s, so it cannot cause a request storm. A server that closes before sending anything never clears the banner.

## Requirements

- **FR-001**: The client MUST track whether the live connection is up and expose it to the UI.
- **FR-002**: The banner MUST say live updates are paused and that the app is reconnecting; it MUST NOT promise that sending works.
- **FR-003**: Signing out or an ended session MUST NOT leave a banner on the login screen.

## Success Criteria

- A user can tell within ~90 s that live updates have stopped, without reading logs.
