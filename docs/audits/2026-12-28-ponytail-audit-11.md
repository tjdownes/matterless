# Ponytail audit 11, 2026-12-28

Read-only audit of `next` at `134387ff`. It covers the code since audit 10 (base `a5bfea04`: offline cache, file browser, D-Bus, updater; 144 files, +11,039 / -1,128) and the rest of the tree at lower depth (sizes, function lengths, searches). Findings come from reading; nothing was built or run. Line numbers are those of `134387ff`.

**Verdict:** no new bug, data loss or dead code was found. The new code reuses what exists (`store::write_private`, `launcher::ask`, `kit`), and the offline cache has thorough tests. What is left is one long function, two stale lines and some helpers written again.

## Findings

**1. `files_ui` is the longest function in the tree** (P3; `src/files/browser.rs:539-779`, 225 lines without blank and comment lines, no reason given)
- It draws the window, keeps the keyboard, and then applies eleven different requests.
- Smallest change: move the loose flags (`more, retry, save_all, clear, unfilter, all, asked`, lines 544-546) into `Out`, then cut at line 700: everything after `show` becomes `fn files_apply(&mut self, ui, dlg, out)`. The list branch (599-655) can follow as `files_list`. No behaviour change; the tests in the same file cover it.

**2. Two stale lines since spec 078 was merged (pull request 169)** (P3)
- `specs/078-files-browser/spec.md:3`: "Built on `claude/files-redesign-f79aa2`". Say it is merged, not yet released.
- `docs/decisions.md:395`: "spec 078, not merged yet" and "change it in that spec before the merge". Drop both.
- `specs/079-offline-cache/spec.md` has no Status line; add one in the same change (say that the real keychain is still to be tried, `docs/testing.md:189`).

**3. Helpers written again in the new code** (P3; add to mtl-8uxv)
- `offline_dir::lock` (`src/offline_dir.rs:271`, `pub`) is the fourth copy of the same poison-proof lock: `src/worker.rs:312`, `src/helper.rs:65`, `src/latex.rs:93`. Keep this one, or move it to a neutral place, and delete the others.
- "Make one owner-only folder, not recursive": `offline_dir::make` (`:77`), `files::make_open_dir` (`src/files.rs:347-355`), `update_download::private_dir` (`:135-139`), the scratch folder in `src/userdirs.rs:44-47`. Let `make` return `io::Result<()>` and call it from the others.
- Bytes to hex by hand: `src/offline.rs:237`, `src/update_download.rs:78`, `update-tool/src/main.rs:157` (and a test). One `hex` in `update-core`, which all three can reach.

About -20 lines in all.

## Already filed, moved since audit 10

- mtl-nspx: `src/main.rs` 2,178 to 2,205 lines without tests; `with_config` 133 to 143 (the offline start).
- mtl-bsxl: `src/draftsync.rs` 2,859 to 3,194 lines, nearly all of it tests; `draft_sync_tick` 123 to 125.

## Measurements

Counted by script (brace matching, `#[cfg(test)] mod` cut off), not by clippy, so not exactly comparable with audit 10.

| | Audit 10 | Now |
|---|---|---|
| Rust lines, all / without tests | 108,911 / 69,073 | 117,601 / 73,780 |
| Functions over 100 lines (without blank and comment lines) | 30 (clippy) | about 33, two of them test or demo |
| Files over 1,500 lines, all / without tests | 6 / 1 | 7 / 1 (and `src/perfbench.rs`, 1,617, a test-only module) |
| `shortcut:` comments | 113 | 122 |

New functions over 100 lines: `files_ui` 225 (finding 1) and the browser's `item` 122 (one file's tile: one job, keep). The new files stay under 1,500 lines: `files/browser.rs` 1,474, `offline.rs` 1,396, `offline_ui.rs` 1,387, about half of each tests. `browser.rs` is close: move its tests out when it next grows.

## Looked at and kept

- **`offline_dir.rs`:** its own file reading with link and owner checks. `attach::open_file` looks alike, but `open_plain` says why uploads must not use it (Windows). `read`'s `symlink_metadata` check repeats what `open_plain` does on Unix; kept, it is a safety check.
- **`offline_key.rs`:** small; the keychain calls are passed in, so it is tested without one.
- **Offline tests:** bounds, links, a second app, a refused keychain, expiry and sign-out are covered.
- **D-Bus:** `tray.rs` and `away.rs` share `launcher::ask`; the decision (`icon_answers`) is pure and tested. No other code calls the bus by hand.
- **Updater:** `known_asset` and `update-tool`'s `check` are short and tested.
- **The new `shortcut:` comments:** each names its limit; none is met. The older ledger is mtl-i5h3.

## Not read

- `src/offline.rs` after line 800 and the bodies of the tests in `offline_ui.rs` (names and searches only); `src/files/browser.rs` after line 800 and `src/files/tests.rs` (names only).
- The diffs of `perfbench.rs`, `details.rs`, `rowmenu.rs`, `main.rs`, `settings.rs` and `worker.rs`: searched or read in part. `src/testserver/`, `src/admin/testserver/`, `src/interact/testserver.rs`.
- Code that did not change since audit 10: only sizes, function lengths and searches. `vendor/` and the helper programs: not read.
- Documents: the help's "Reading offline" and file browser parts, the top of the changelog and the new decisions were read; the rest was only searched. `tools/check-docs.sh` passes.
- Not run: the app, `cargo build`, tests, clippy (a performance measurement was running), any server, Windows, Linux.
