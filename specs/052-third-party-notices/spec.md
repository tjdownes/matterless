# Feature Specification: Third-party notices and licence audit

**Feature Branch**: `feat/third-party-notices` (bead `mtl-5re`)
**Status**: Implemented. The About window view is not checked on screen.

## User Scenarios & Testing

### Story 1 - A release can carry the required notices
Whoever builds a binary release gets `THIRD-PARTY-NOTICES.md` (crates, bundled fonts, emoji data, with licence texts) and `LICENSE` inside the app bundle, and the README states where the corresponding source is.

### Story 2 - The user can read them in the app
About window, **Third-party licences**: a scrollable view of the notices; Back or Esc returns, Esc again closes About.

### Story 3 - The list cannot go stale unnoticed
A test compares `Cargo.lock` with the notices.

## Requirements

- **FR-001**: `tools/third-party-notices.sh` writes `THIRD-PARTY-NOTICES.md` and `docs/licence-audit.md` from `cargo metadata --locked --offline` for each shipped target (macOS arm64, Linux x86_64, Windows x86_64) and the crate sources, deterministically, with python3 stdlib only. It fails on a crate without a licence field or licence text, on an unparsable expression, and on a licence atom it has not been taught to judge.
- **FR-002**: Crates reachable through normal dependencies from the programs an installer ships are listed as "in the binaries", with their platforms; build/dev-only crates and crates only unshipped platforms use are listed separately (the latter by name and version, without a licence check). One file, the union, goes into every installer.
- **FR-003**: Licence texts come from the crate sources, including those of vendored code and data in subdirectories, deduplicated; crates with no licence file of their own get the standard text of the licence relied on plus their authors from the crate metadata.
- **FR-004**: `OR` expressions are resolved to the option relied on (MIT first, then Apache-2.0, ...). `AND` takes the worst part. `GPL-2.0-only` as an `OR` option is never relied on.
- **FR-005**: The file is embedded with `include_str!` (about 0.95 MB). The viewer draws only visible rows (`show_rows`); a line longer than the window is cut.
- **FR-006** (`about::tests`): every `Cargo.lock` crate with a `source` appears in the notices as `| name | version |`.
- **FR-007**: `tools/bundle-macos.sh` copies the notices next to `LICENSE` into `Contents/Resources`; the Linux and Windows packaging scripts install them too.
- **FR-008**: `tools/audit.sh` (CI) regenerates the files and fails when they differ from the checked-in ones.

## Out of scope
Notices for platforms without an installer, the Rust standard library's notice, FFmpeg's own licence texts (not bundled), legal review.
