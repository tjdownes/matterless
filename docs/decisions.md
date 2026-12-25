# Decisions

- **Multi-server: one signed-in server at a time** (mtl-v69). Why: live connections to all would need every cache keyed by server; a new `App` per switch isolates them by construction. Undo/extend: the follow-up bead adds background connections.
- **The others are polled once a minute for unread** instead of no indication. Why: small, and asked for. Undo: drop `State::watch` in `src/servers.rs`.
- **Settings are shared by all servers**; drafts, searches and last channel are per server. Why: settings are mostly about this device. Server account preferences apply on each sign-in, so one a server never set keeps the last value. Undo: move `settings` into `store::Profile`.
- **One account per server address.** Why: the keychain entry is keyed by address already; changing it would sign existing users out.
- **Only a server you are not on can be removed**, and a switch is refused (not confirmed) when something typed would be lost. Why: smallest safe behaviour. Undo: `remove_server` and `switch_blocker`.
- **With more than one server, signing in to a new address keeps the old entry** (with one, it replaces it as before). Why: never drop a listed server silently.
