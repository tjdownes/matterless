# Feature Specification: Start-up splash (no login flash)

**Branch**: `fix/startup-no-login-flash`
**Status**: Implemented; the transitions (`src/boot.rs`) are unit-tested, the drawing has not been seen on a real screen.

## Scenarios
1. **Given** a saved sign-in, **Then** the first frame is a splash (logo, "Signing in to host…", spinner), never the login form.
2. **When** it succeeds, **Then** the splash stays until the first channel list arrives (at most 10 s), then the app shows.
3. **When** the server answers 401, **Then** the login form shows with the existing message and the token is cleared (a personal access token is kept).
4. **When** the server cannot be reached, **Then** the form shows "Could not reach host: ..." (any other failure: "Could not sign in to host: ...") and the saved sign-in is kept.
5. After 3 s of waiting "Use a different account" appears; it shows the form, stops the resumed session without revoking its token (`Cmd::Abandon`), and every late answer of that attempt is dropped. After 20 s without any answer the form shows by itself with "Could not reach host: no answer." (token kept).
6. No saved sign-in, or "Stay signed in" off: the form at once.

## Requirements
- Phases: Login, Restoring, Loading, Ready (`boot::Boot`).
- The keychain is read on a thread (`Evt::Stored`); the saved theme is set before the first frame.
- The label is a polite live region; colours from `pal()`.
- Every Login/LoginToken/Resume carries an attempt number; the worker sends `Evt::Attempt(n)` first, the UI drops Me/Teams/Session/ResumeFailed/Err of any attempt that is not the newest (`boot::accept`), and the worker stops an old attempt between its steps.
