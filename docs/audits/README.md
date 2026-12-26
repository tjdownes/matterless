# Audits and reviews: how and when

matterless keeps four tenets: **security, performance, integrity, and code that is concise, documented and easy to maintain.** New code is covered by regular audits, not only by the review of the change that added it.

## Cadence (every item is mandatory)

| When | What | Who/how |
|---|---|---|
| Every branch, before it merges into `next` | Hostile review by a fresh read-only reviewer: bugs, races, security, performance (per-frame cost, threads, memory, request volume), integrity, simplicity, docs accuracy. Fix or defer findings as beads. | Reviewer subagent; the commit/merge message says so. |
| After every batch of ~5 merged features (or one week of work, whichever is first) | Whole-repo **Ponytail audit** (`/ponytail-audit`): complexity, dead code, duplication, oversized files and functions, tests missing on risky code. | Report to `docs/audits/YYYY-MM-DD-ponytail-audit.md`; findings become beads labelled `audit`. |
| Same cadence | **Security audit**: threat model over all new and changed code since the last one, plus every file the last one did not read; dependency check (`cargo audit` / `cargo deny` when installed); sandbox/profile review. | `docs/audits/YYYY-MM-DD-security-audit.md`. |
| Same cadence | **Performance audit with measurements**: headless frame time with large synthetic data, memory bounds, request volume, idle repaints, startup, binary size; compare with the budgets below. | `docs/audits/YYYY-MM-DD-performance-audit.md`. |
| Before every release (merge `next` into `main`, tag) | All three audits on the release diff, a whole-release hostile review, `tools/third-party-notices.sh` clean, bundle build and `plutil -lint`, docs and CHANGELOG complete, a clean `cargo test --workspace` and `cargo clippy --all-targets --workspace`. No open P1 `audit` bead. | The owner approves the release; nothing is pushed without asking. |

A new audit starts by reading the previous reports and the open `audit` beads, extends them, and records what it did **not** read.

## Budgets (checked by the performance audit)

- A frame with the main window in a large state (10 000 posts in a channel, 500 DMs, 300 channels) stays under 8 ms; nothing may take more than 16 ms.
- An idle app requests no repaint (no continuous redraw) apart from visible animations and the connection timers.
- Every cache, queue and thread pool has an explicit bound; nothing grows with server data without a cap.
- The stripped release binary (macOS arm64, `matterless` alone) stays under 30 MB (30,000,000 bytes; 25.6 on 2026-12-25). The owner raised it from 26 on 2026-12-25, to leave room for features: what is there is the app (4.4 MB of code), the drawing stack, TLS and the picture decoders, all in use.
- No function over about 100 lines or cognitive complexity over about 25 without a reason in a comment; no file over about 1 500 lines.
- Docs move with the code: `README.md`, `docs/help.md`, `CHANGELOG.md` (Unreleased) and the feature's `specs/NNN-name/spec.md` are updated in the same change.

## Tracking

Findings are beads labelled `audit` (`bd list --label audit`). P1 = exploitable, data loss, measured jank over 16 ms or unbounded growth. A fix is not done until its test or measurement shows it.

## Frame benchmark (headless)

`src/perfbench.rs` builds the real `App` with synthetic state (300 channels, 500 DMs, thousands of posts, a thread of thousands of replies) and times `main_ui` plus tessellation with no window or GPU. The `perf_*` tests are `#[ignore]`d; `resize_lays_out_only_nearby_rows` is a normal test that counts the rows laid out after a width change. Run (release, Apple M-class numbers are in the audit):

```text
export PKG_CONFIG_PATH=/opt/homebrew/opt/ffmpeg/lib/pkgconfig
cargo test --release --no-run          # prints the test binary path
HOME=$(mktemp -d) MATTERLESS_NO_KEYCHAIN=1 target/release/deps/matterless-<hash> --ignored --nocapture --test-threads=1 perf_resize perf_thread perf_sidebar perf_drafts perf_lists
```

Other sessions on the machine make timings swing up to 2x: compare before and after in the same sitting.
