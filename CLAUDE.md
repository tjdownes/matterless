# Project Instructions for AI Agents

This file provides instructions and context for AI coding agents working on this project.

<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:1105d646 -->
## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

**Architecture in one line:** issues live in a local Dolt DB; sync uses `refs/dolt/data` on your git remote; `.beads/issues.jsonl` is a passive export. See https://github.com/gastownhall/beads/blob/main/docs/core-concepts/sync-concepts.md for details and anti-patterns.

## Agent Context Profiles

The managed Beads block is task-tracking guidance, not permission to override repository, user, or orchestrator instructions.

- **Conservative (default)**: Use `bd` for task tracking. Do not run git commits, git pushes, or Dolt remote sync unless explicitly asked. At handoff, report changed files, validation, and suggested next commands.
- **Minimal**: Keep tool instruction files as pointers to `bd prime`; use the same conservative git policy unless active instructions say otherwise.
- **Team-maintainer**: Only when the repository explicitly opts in, agents may close beads, run quality gates, commit, and push as part of session close. A current "do not commit" or "do not push" instruction still wins.

## Session Completion

This protocol applies when ending a Beads implementation workflow. It is subordinate to explicit user, repository, and orchestrator instructions.

1. **File issues for remaining work** - Create beads for anything that needs follow-up
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **Handle git/sync by active profile**:
   ```bash
   # Conservative/minimal/default: report status and proposed commands; wait for approval.
   git status

   # Team-maintainer opt-in only, unless current instructions forbid it:
   git pull --rebase
   git push
   git status
   ```
5. **Hand off** - Summarize changes, validation, issue status, and any blocked sync/commit/push step

**Critical rules:**
- Explicit user or orchestrator instructions override this Beads block.
- Do not commit or push without clear authority from the active profile or the current user request.
- If a required sync or push is blocked, stop and report the exact command and error.
<!-- END BEADS INTEGRATION -->


## Project rules (matterless)

These come from the user and override the generic Beads text above where they differ (for example: the user wants durable memory notes kept, and commits only when asked).

- **Hostile review before every commit.** A fresh reviewer tries to break the diff (bugs, races, security, data loss, stale docs). Fix or defer real findings (as a bead with a reason) before committing.
- **Project tenets: security, performance, integrity, concise code.** Every review and every build brief covers them: security, performance (per-frame cost, threads, memory, request volume), integrity (races, stale state, data loss) and simplicity (Ponytail: no complex code, nothing that could be deleted, small functions, reuse what exists, `shortcut:` comments for known limits). The audit cadence is mandatory and written down in `docs/audits/README.md`: a hostile review of every branch, and after every ~5 merged features (or a week) a whole-repo Ponytail audit, a security audit and a measured performance audit, plus all three and a whole-release review before every release. File findings as beads (label `audit`), keep the reports in `docs/audits/`. Start of each session: check when the last audits ran (`ls docs/audits/`) and run the overdue ones.
- **Lint and test before every commit and push.** `tools/check.sh` (clippy on all targets with all warnings as errors, plus `cargo test --workspace`, in parallel: the same as CI) runs from the pre-commit hook when code changed and from the pre-push hook always (`.beads/hooks/`); fix failures instead of using `--no-verify`, so CI never has to find them. After a merge that touched documents, `tools/check-docs.sh` shows what "keep both sides" left twice or outdated.
- **Tests never touch the user's things.** Get folders from `crate::userdirs`, and put any new call that reaches the user (keychain, dialog, notification, clipboard, tray) behind a `cfg!(test)` guard and in `clippy.toml` (docs/testing.md).
- **No secrets in git.** Never commit tokens, passwords, keys, `.env` files, the app's `config.json` or `session.json`, or screenshots of a signed-in server. `.gitignore` blocks the usual names, `tools/check-secrets.sh` runs in the pre-commit hook (`.beads/hooks/pre-commit`) and in CI (`--all`); a reviewed false positive ends its line with `# secret-ok`. If a secret was ever pushed, rotate it first, then clean the history.
- **Docs move with the code.** Update `README.md`, `docs/help.md` and `CHANGELOG.md` in the same commit as the change.
- **Branches:** `main` = production, `next` = development and the primary branch. Work on `feat/<topic>` or `fix/<topic>` branches cut from `next`, merge back into `next`. Merge `next` into `main` only for a release, after a hostile review of the release diff.
- **Pull requests (owner rule, 2026-12-20):** every change to `next` and every `next` → `main` release goes through a GitHub PR; never merge locally into, or push directly to, `next` or `main`. Push the branch and open the PR only after the owner agrees; never enable auto-merge unless asked.
- **Keep git tidy.** Check `git worktree list` and `git branch` after each unit of work; delete merged or abandoned branches and worktrees.
- **Features and tasks:** specs in Spec Kit (`.specify/`, read `.specify/memory/constitution.md` first), tasks in beads (`bd`). `bd` and `specify` are pinned on this Mac; never upgrade or reinstall them.
- **Commits:** the owner said in chat (2026-12-19) to keep building autonomously, with reviews before commits: commit on feature branches after the hostile review passes. Never push without telling the owner first. Note that `bd init` once committed on its own; check `git log` after tool setup commands.
- **All project work lives under `~/Projects`.**

## Build & Test

```bash
cargo build     # the app and matterless-latex; cargo run alone does not build the helper programs (all of them: --workspace, needs FFmpeg)
cargo run       # start the app
cargo run --features demo   # also honours MATTERLESS_DEMO / MATTERLESS_SCREENSHOT* (docs/dev-screenshots.md); release builds never do
cargo test      # unit tests
cargo clippy    # lints
tools/audit.sh  # cargo audit + cargo deny (deny.toml)
```

## Architecture Overview

egui UI on the main thread; one worker thread does the ordered REST calls (send, edit, page loads); each sign-in runs on its own thread; each session has its own pool of 6 threads for the slow or independent ones (`bg`, `bg_rest` in `src/worker.rs`; 2 are kept for what someone waits for), and the app has 2 more for updates and spelling; one thread holds the WebSocket, plus one per other signed-in server (`src/servers_live.rs`); they talk over channels. Risky work runs in helper programs next to the app: `video-helper` (video and sound), `matterless-pdf`, `matterless-latex`, `matterless-signin` (Linux sign-in window). See `README.md` (the UI is `main_ui` in `src/main.rs` calling one method per panel in `src/ui_*.rs`; worker events are applied by `drain` in `src/drain.rs` with the handlers in `src/drain_*.rs`).

## Conventions & Patterns

- License: GPL-3.0-or-later, copyright TJ Downes. Every new source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later` and `// Copyright (C) 2026 TJ Downes`. Do not add a dependency whose license is incompatible with the GPL. The owner may offer separate commercial licenses, so all code must remain the owner's to relicense: no code copied from other projects without checking its license first.

- Secrets: password and MFA code are never stored; the session token (or personal access token) lives in the OS keychain (`src/store.rs`), except in the explicit development opt-in `MATTERLESS_TOKEN_FILE=1` (owner-only `session.json`) or when `MATTERLESS_NO_KEYCHAIN=1` (nothing stored).
- Palette and layout follow the design canvas; colors are the palettes in `src/settings.rs` (used through `pal()`); custom ones are derived in `src/custom_theme.rs`.
- Pure logic gets unit tests next to it.
