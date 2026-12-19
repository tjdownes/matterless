# Feature Specification: Trust the computer's certificate store

**Feature Branch**: `feat/system-trust` (bead `mtl-d0q`)
**Created**: 2026-12-19
**Status**: Implemented

## User Scenarios & Testing

### User Story 1 - Connect to a server with a company certificate (Priority: P1)

Many self-hosted Mattermost servers use a certificate signed by the company's own authority, installed on employees' computers. The app trusts whatever the operating system trusts, for both normal requests and the live connection.

**Acceptance Scenarios**:
1. **Given** a server certificate signed by a CA installed in the OS trust store, **Then** sign-in and live updates work.
2. **Given** a publicly signed certificate, **Then** nothing changes.
3. **Given** a certificate the OS does not trust (self-signed, expired, wrong host), **Then** the connection is refused: there is no "ignore certificate errors" switch.

## Requirements

- **FR-001**: Both HTTP (ureq) and WebSocket (tungstenite/rustls) use the OS verifier (`rustls-platform-verifier`).
- **FR-002**: No option to disable certificate checks is added.

## Notes (from review)

- Revocation checking is whatever the OS does: best-effort on Windows (an unknown status is accepted, a known revocation is refused), and on macOS the OS may fetch intermediate certificates or revocation data over the network.
- On Linux the trust store also honours `SSL_CERT_FILE` / `SSL_CERT_DIR`, as "what this computer trusts" implies.
- `ws://` is only possible for localhost and never uses TLS.
