# matterless

A native desktop client for [Mattermost](https://mattermost.com), written in Rust with [egui](https://github.com/emilk/egui). It talks to your server's REST API and WebSocket directly and does not embed the web app.

Status: early. It covers sign-in (including MFA), channels and direct messages, live messages, unread badges, a quick switcher and sending. See [docs/help.md](docs/help.md) for how to use it and `bd list` for what is planned.

## Build and run

You need a recent stable Rust toolchain.

```bash
cargo run
```

Other commands:

```bash
MATTERLESS_NO_KEYCHAIN=1 cargo run   # never touch the system keychain (log in every time)
MATTERLESS_TOKEN_FILE=1 cargo run    # development only: keep the sign-in in a private file instead of the keychain
cargo test      # unit tests
cargo clippy    # lints
```

## Layout

| Path | What it is |
|---|---|
| `src/main.rs` | The window: layout, theme, event loop, background worker |
| `src/api.rs` | Mattermost REST and WebSocket client, data types |
| `src/store.rs` | Saved server/username (config file) and session token (OS keychain) |
| `assets/` | Bundled Inter font and its license |
| `docs/` | User help |
| `.specify/` | Spec Kit: constitution, templates (features are specified here) |
| `.beads/` | beads: the task backlog (`bd ready`, `bd list`) |

The design mock-ups live in a design canvas; the main window follows them.

## How the app is built

The UI runs on the main thread. One worker thread makes all network calls and a second thread holds the WebSocket. They talk to the UI over channels, so the UI never blocks on the network.

## Security notes

- Only `https://` servers are accepted (`http://` for localhost), so the password and token never travel in the clear.
- The password and MFA code are never stored. The session token (or personal access token) is kept in the OS keychain (or, only when you start the app with `MATTERLESS_TOKEN_FILE=1` for development, in an owner-only file); the settings file holds only the server address and username, and is readable by you alone (on macOS and Linux; the app creates its settings folder with owner-only access).
- Certificates are checked against the operating system's trust store (so a company CA installed on the computer works); there is no switch to ignore certificate errors.

## Branches

`main` is production; `next` is the development branch (the primary branch). Work happens on `feat/<topic>` or `fix/<topic>` branches cut from `next` and merged back into it. `next` is merged into `main` for releases.

## Project rules

See [.specify/memory/constitution.md](.specify/memory/constitution.md). In short: no secrets in plain files, a hostile review before every commit, docs updated in the same commit, and branches cleaned up.

## License

The bundled Inter font is under the SIL Open Font License (see `assets/Inter-LICENSE.txt`). A license for matterless itself has not been chosen yet.
