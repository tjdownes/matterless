# Ponytail audit 13, 2026-12-31 (before 0.6.2)

Read-only audit of `release/0.6.2` at `9323f2df`, covering `v0.6.1..HEAD` (81 files, +2,492 / -550). Findings come from reading; nothing was built or run.

**Verdict:** nothing blocks the release. No dead code or needless new layer was found by searching (clippy was not run). One document gap and two cheap missing tests are worth doing first; the rest is size and tidying.

## Findings

**1. `src/tether.rs` is not in the README's code map** (P3, docs; `README.md:320`)
- A new source file of 350 lines; "tether" appears nowhere in the README. The `src/preview.rs` row was updated, this one was not added.
- Smallest change: one table row. Do before the release.

**2. The rule that a burn-on-read picture is not downloaded whole has no test** (P3, test; `src/preview.rs:413`)
- `original = !burn && size <= 8 MB && side <= 4096` decides it. The only test of `Cmd::Sharp` (`preview.rs:730`) asserts `original == true` for a normal file.
- Smallest change: in that test, a burn file that must give `original == false` (about 5 lines). Do before the release.

**3. Untested new picture logic** (P4, test; `src/preview.rs:76`, `src/media.rs:116`, `src/mediathreads.rs:118`)
- `real_size` turns the server's size for a camera held upright; it is pure and nothing tests the swap. The EXIF turn of the sharp copy (the media test uses a PNG) and the fallback from a failed original to the server's preview are not tested either (the thread test uses `original: false`).
- Smallest change: three asserts on `real_size` (about 5 lines, fine before the release). The other two can wait.

**4. Two functions grew well past the budget, with no reason given** (P3; `src/preview.rs:234`, `src/dialog.rs:155`)
- `show_viewer` 138 to 199 lines, the dialog's `frame` to 148 (it was under 100).
- Smallest change: take the toolbar and the body of the viewer out of `show_viewer`; take the tether placement and painting out of `frame`. About half an hour each, no behaviour change. After the release.

**5. Two files past the 1,500-line budget** (P3; `src/offline_ui.rs` 1,537, `src/settings.rs` 1,699)
- `offline_ui.rs` is new over it, as audit 12 expected: 962 of its lines are `mod tests` from line 575. Move them to `src/offline_ui/tests.rs` (mechanical).
- `settings.rs` is 1,319 lines without tests and grew with the rail and preview. `shell_sized`, `side_pane` and `page_pane` (lines 1164 to 1197) no longer serve Settings (only `pins.rs` and `security.rs` use them): move them to `dialog.rs`, or move the Settings window (rail, preview, `show`) to its own file. After the release.

**6. Closing the viewer is written out in several places** (P4; `src/preview.rs:431`, `src/drain_posts.rs:561`, `src/navigate.rs:47`, `src/ui_apply.rs:220`)
- This release added `self.fl.zoom = Default::default()` to each; `navigate.rs` and `ui_apply.rs` leave the PDF to the next frame. A new place that forgets the reset keeps a download running until the next frame.
- Smallest change: one `close_viewer()` (viewer, preview, zoom, PDF) used by all four, about -6 lines. After the release.

**7. Stale comments** (P4; `src/settings.rs:1178`, `:1186`)
- `side_pane` and `page_pane` speak of "a `shell` body"; `shell` is gone, it is `shell_sized`. Two words.

## Measurements

Brace matching with `cfg(test)` items and test files cut off, `vendor/` left out, both trees in one script. Not the same script as audit 12, so compare these two columns only.

| | `v0.6.1` | `9323f2df` |
|---|---|---|
| Rust lines, all / without tests | 118,619 / 72,282 | 120,388 / 73,258 |
| Functions over 100 lines (without blank lines) | 33 | 34 |
| Files over 1,500 lines, all / without tests | 3 / 0 | 4 / 0 |
| `shortcut:` comments | 121 | 124 |

Other growth: `icons::paint` 219 to 257 (one match arm per icon, keep), `center_panel` 201 to 207.

## Audit 12's findings

The chunked message check, the two server calls in the tests (`testserver.rs:429-432`), the move of the Files window's tests and the stale dev-screenshots line are done. Its note on `offline_ui.rs` is finding 5.

## Looked at and kept

- `tether.rs`: one `mark` and one `want`, every `tether::key` kind that is asked for has a `mark`. Only the post and the gear are tried in the real window; a mistyped kind elsewhere would only centre the question.
- `Dialog::side` and `Dialog::grow`: `side` has one user, but it is small and belongs to the frame.
- `kit::boxed`, `kit::dropdown`, `kit::lines`, `preview::slot`, `pdf_view::zoom_buttons` each remove copies.
- `markdown::readable` beside `text_of`: they differ on purpose (lines and link addresses); `text_of` has one caller left (`details.rs:33`).
- `icons::step` beside `icons::button`: different screen-reader role.
- The sharp-copy thread: cancelled with the viewer and by `start_over` (`fl.reset`).

## Not read

- `src/teamdlg/tests.rs`, `src/servers/tests.rs`, `Cargo.lock`, `THIRD-PARTY-NOTICES.md`, `docs/licence-audit.md`, the two Tether mockups.
- Code unchanged since `v0.6.1`, except what a finding quotes.
- Not run: the app, cargo, clippy, any server. No Windows or Linux check.
