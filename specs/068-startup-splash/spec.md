# Feature Specification: Start-up splash (no login flash)

**Branch**: `fix/startup-no-login-flash`
**Status**: Implemented; the transitions (`src/boot.rs`) are unit-tested, the drawing has not been seen on a real screen.

## Scenarios
1. **Given** a saved sign-in, **Then** the first frame is a splash (logo, "Signing in to host…", spinner), never the login form.
2. **When** it succeeds, **Then** the splash stays until the first channel list arrives (at most 10 s), then the app shows.
3. **When** the server answers 401, **Then** the login form shows with the existing message and the token is cleared (a personal access token is kept).
4. **When** the server cannot be reached, **Then** the form shows "Could not reach host: ..." and the saved sign-in is kept.
5. After 3 s of waiting "Use a different account" appears; it shows the form and drops a late answer.
6. No saved sign-in, or "Stay signed in" off: the form at once.

## Requirements
- Phases: Login, Restoring, Loading, Ready (`boot::Boot`).
- The keychain is read on a thread (`Evt::Stored`); the saved theme is set before the first frame.
- The label is a polite live region; colours from `pal()`.
