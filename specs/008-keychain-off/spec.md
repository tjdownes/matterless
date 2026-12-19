# Feature Specification: Keychain off switch

**Feature Branch**: `feat/keychain-off` (bead `mtl-2f3`)
**Status**: Implemented

## User Scenarios

### User Story 1 - Use the app when the keychain is in the way (Priority: P1)

macOS may reject the keychain password or prompt on every rebuilt development binary. With `MATTERLESS_NO_KEYCHAIN=1` the app never touches the keychain.

**Acceptance Scenarios**:
1. **Given** the variable is set (not empty, not `0`), **Then** no keychain read, write or delete happens at launch, login, or sign-out.
2. **Given** it is set, **Then** the login screen's "Stay signed in" box is disabled and says why; the settings file is still written (server, username).
3. **Given** it is not set, **Then** behaviour is unchanged.

## Requirements
- **FR-001**: The switch is read from the environment on each keychain call (no cached state).
- **FR-002**: When off, nothing is stored anywhere except the settings file's server/username/flags; no token is kept.

## Development session file (added after review)

- `MATTERLESS_TOKEN_FILE=1`: the saved sign-in is kept in `session.json` (settings folder, folder 0700, file 0600, written atomically) instead of the keychain. Reason: a rebuilt unsigned development binary is a new program to the keychain, and the owner's keychain password prompt could not be satisfied.
- `MATTERLESS_NO_KEYCHAIN` wins if both are set (never store anything).
- Weaker than the keychain (any program running as the user can read the file): constitution principle III (v1.2.0) allows it only as this explicit opt-in.
- With the keychain off, the settings never say "stay signed in" and sign-out writes that down, so a normal launch later cannot resume an old keychain item by surprise.

### Acceptance scenarios for the session file
1. **Given** `MATTERLESS_TOKEN_FILE=1`, **When** the user logs in with "Stay signed in", **Then** the sign-in is saved in `session.json` (0600 in a 0700 folder) and the next launch signs in without any prompt.
2. **When** the user signs out, **Then** their entry is removed and the file is deleted if it becomes empty.
3. **Given** a damaged `session.json`, **Then** the app reports it and never overwrites it.
4. **Given** the keychain switch is off (`MATTERLESS_NO_KEYCHAIN`), **When** the user logs in or signs out, **Then** the settings are saved as "do not stay signed in" (a deliberate choice: an old keychain item can not be cleared in this mode, and must not be resumed later by surprise).
5. **Given** a normal (keychain) sign-out, **Then** a leftover entry for that server in `session.json` is also removed.
