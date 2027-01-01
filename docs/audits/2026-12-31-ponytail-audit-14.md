# Ponytail audit 14, 2026-12-31

Read-only, before release 0.6.3, at `fa8e8df5`, covering `v0.6.2..HEAD`. Findings come from reading.

**Nothing blocks the release.** Audit 13's main findings are fixed; in part only: `show_viewer` is 136 lines and the dialog `frame` 145, against a budget of about 100.

- P4: the `card-was` and `card-pin` ids are built in both `tie` and `frame` (`src/dialog.rs`).
- P4: losing your last channel leaves a delete question, post dialog, history or picker open (`src/channels.rs`, older than this release).
- P4: `tether.rs` keeps one small entry per dialog target opened in a session.
- Moved tests: 2,046 `#[test]` functions before, 2,051 after, none removed.
