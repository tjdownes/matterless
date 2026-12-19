# Feature Specification: Sign in with a personal access token

**Feature Branch**: `feat/token-login` (bead `mtl-9nx`)
**Created**: 2026-12-19
**Status**: Implemented

## User Scenarios & Testing

### User Story 1 - Use matterless with an SSO-only account (Priority: P1)

An account that signs in through Google, GitLab or SAML has no password. The user creates a personal access token in Mattermost (Profile → Security → Personal Access Tokens) and pastes it, with the server address, into a second login form.

**Acceptance Scenarios**:
1. **Given** the login screen, **When** the user picks "Use a personal access token instead", **Then** a Server + Token form replaces the username/password/MFA form (and back again).
2. **Given** a valid token, **Then** sign-in works and "stay signed in" stores it in the keychain like a session token.
3. **Given** a token sign-in, **When** the user signs out, **Then** the token is removed from this computer but is NOT revoked or logged out on the server (a token belongs to the user's account settings, not to this session).
4. **Given** a rejected token (wrong, revoked, or tokens disabled by the admin), **Then** a message naming those possibilities is shown; empty or whitespace-containing tokens are refused up front.
5. **Given** the app last signed in with a token, **Then** the login screen opens in token mode and a saved token resumes automatically.
6. **Given** a token sign-in fails midway, **Then** nothing is revoked.

## Requirements

- **FR-001**: The token is never written to the settings file or logs, only the keychain; the field is masked.
- **FR-002**: Whether a saved credential is a token or a session is stored with the secret in the keychain (`pat:`/`tok:` prefix), so the two cannot disagree; the settings file only remembers which form to show.
- **FR-003**: Same https-only address rules as password login.
