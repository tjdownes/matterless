# Decisions

- **One notices file for all platforms** (bead mtl-53n). Why: every installer and the About window already carry `THIRD-PARTY-NOTICES.md`; per-platform files would need packaging and `include_str!` changes for no legal gain (extra notices are harmless), and a column says which platform uses each crate. Undo: make `tools/third-party-notices.sh` write one file per entry of `SHIPPED`.
- **Licence files in subdirectories of crates are printed** (except under `tests/`). Why: they cover vendored code and data that is compiled in (aws-lc, ring's fiat, chrono-tz, regex-syntax's Unicode tables); printing a few that are not is harmless. Undo: restrict the walk to the crate root.
- **The staleness check lives in `tools/audit.sh`**, not in `tools/check.sh`. Why: it needs the crates of all platforms fetched (network); CI already runs audit.sh on every pull request. Undo: delete its last three commands.
