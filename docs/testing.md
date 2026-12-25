# Testing against a local Mattermost server

`cargo test` never needs a server. `src/testserver.rs` holds integration tests that drive the app's own client (`src/api.rs`) against a
throwaway Mattermost on this computer. They are `#[ignore]`d and not part of CI.

Run so far only against Mattermost 12.2.1 on an Apple Silicon Mac (the amd64 image under emulation starts in about 35 seconds).

## Use

Needs Docker with Compose, `curl`, `openssl` and `python3`.

```bash
tools/testserver/server.sh pull   # once: downloads the images (the only command that downloads anything)
tools/testserver/server.sh up     # start at http://127.0.0.1:18065 and seed it
tools/testserver/server.sh test   # run the tests
tools/testserver/server.sh down   # stop, keep the data
tools/testserver/server.sh wipe   # stop and delete the data and passwords
```

- The images are `mattermost/mattermost-enterprise-edition:12.2.1` (amd64 only, about 1 GB; emulated, so slower, on an arm64 Mac) and
  `postgres:17`. With no licence file the server gives itself the free Entry licence, which scheduled posts and channel moderation need.
- The port is bound to 127.0.0.1 only, and the Compose project is `matterless-testserver`, so `wipe` removes nothing else.
- Seeded: `admin` (system admin), `alice`, `bob`, team `test`, channel `project`, three posts. Their random passwords are in
  `~/.matterless-testserver/seed.json`, the database's in `~/.matterless-testserver/env`: outside every checkout, because the one server is shared by all of them.
  `tools/check-secrets.sh` refuses to commit files with those names, and the script's `curl` calls never use a proxy.
- The tests run only with `MATTERLESS_TEST_SERVER` set (`server.sh test` sets it) and refuse any address other than
  `http://localhost` or `http://127.0.0.1`. They do not touch the keychain or the app's files.
- Covered: sign in and out, send, edit and delete, a thread, unread and mention counts, a direct message, draft sync, a scheduled post,
  live events, reading and patching one server setting (put back afterwards), roles and channel moderation.
