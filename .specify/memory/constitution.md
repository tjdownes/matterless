# matterless Constitution

matterless is a native Rust desktop client for Mattermost. These principles are the rules every feature, spec, plan and commit is checked against.

## Core Principles

### I. Native and small
The client is a Rust program with a native UI (egui). It does not embed the Mattermost web app. Add a dependency only when writing the code ourselves would be longer or less safe; say why in the plan.

### II. The server is the source of truth
All state comes from the Mattermost REST API and WebSocket. The client keeps no copy of messages on disk EXCEPT an optional one for reading offline (spec 078). That copy:
- is off by default, and only the user switches it on, in Settings on this computer;
- is encrypted and authenticated (AES-256-GCM, a new random nonce for each write) with a random key that lives in the OS keychain and in memory, never in a file. No keychain (switched off, refused, or the development session file in its place) means no copy: nothing is written in plain text instead;
- is bounded in size (messages, threads and bytes per channel, channels per account) and in age: 14 days after the server last answered for the account it is deleted the next time the app runs (as long as the app is not started, nothing deletes it);
- is per server and user, in owner-only files, and never holds a burn-on-read message;
- is deleted on sign-out (that account's) and when it is switched off (every account's); the key goes when it is switched off, and if the system refuses that or has not answered when the app ends, the deletion is tried again at the next start. After a sign-out the key stays, and still opens copies of the files made elsewhere before;
- is shown only without a connection, is marked as a copy, and never decides anything.

Anything it must remember (server, username, session token) is stored as described in Principle III. The other exception is the user's own unsent drafts: text typed but not yet sent is kept in the owner-only config file (bounded, per user and server, deleted on sign-out, switchable off in Settings) so it survives a restart. Your last few search texts (also bounded, per user and server, deleted on sign-out, under the same switch) are kept the same way.

### III. Secrets stay out of plain files (NON-NEGOTIABLE)
Passwords and MFA codes are never stored. The session token lives in the OS keychain. The only exception is an explicit development opt-in (`MATTERLESS_TOKEN_FILE=1`) that keeps it in an owner-only file; it is never the default, never switchable from the UI, and documented as weaker. The config file holds the server, username, remembered ids and unsent drafts, and nothing secret (drafts are private text, not credentials; the file is owner-only). Logging never prints tokens or message bodies.

### IV. Hostile review before every commit (NON-NEGOTIABLE)
No change is committed until a reviewer whose job is to break it (bugs, races, security holes, data loss, stale docs) has gone through the diff. Real findings are fixed, or deferred as a beads issue with a reason, before the commit. Generated commits (for example from a tool's init command) get the same review afterwards.

### V. Docs move with the code
Every commit that changes behavior updates the affected docs in the same commit: `README.md`, `docs/help.md`, `CHANGELOG.md`.

### VI. Tested where it can break
Pure logic (parsing, filtering, formatting, storage) has unit tests. UI that cannot be unit-tested is checked by running the app against a real server, and the check is recorded in the commit or PR description.

### VII. Tidy repository
Branches and worktrees are removed once merged or abandoned. Work items live in beads (`bd`); feature specs live in Spec Kit (`specify`). No ad-hoc TODO lists.

## Workflow

Branches: `main` is production (only releases are merged into it). `next` is the development branch and the primary branch: all work starts from it and returns to it. Feature branches are named `feat/<topic>` or `fix/<topic>`, created from `next`, and merged back into `next`.

1. A feature starts as a Spec Kit spec, with its tasks tracked as beads issues.
2. Work happens on a short-lived branch from `next`.
3. Before committing: tests pass, docs updated, hostile review done (Principle IV).
4. After merging into `next`: delete the branch and any worktree.
5. A release is a merge of `next` into `main`, after a hostile review of the whole release diff.

## Governance

This constitution supersedes other practice. Amendments are made by editing this file, bumping the version, and recording why in `CHANGELOG.md`.

**Version**: 1.4.0 | **Ratified**: 2026-12-19 | **Last Amended**: 2026-12-27
