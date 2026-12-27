# Feature Specification: Everyday client parity with the Mattermost web app

**Feature Branch**: `docs/client-parity-matrix` (documentation only; no code)
**Status**: matrix written 2026-12-21 from the code and docs; not walked against a live web client. Rule from the owner: parity except plugins and enterprise.

## Goal

One list of what the everyday (non-admin) Mattermost web client does and what matterless does, so the gaps are visible, ranked and each has a bead. It covers the areas the other parity specs do not: composer, message list, channel view, threads and mentions, presence, notifications, profile and account, keyboard shortcuts, accessibility, themes, teams, deep links, file preview, performance and offline behaviour.

Not repeated here, linked instead: search (`specs/047-search-parity`), settings (`specs/059-settings-parity`), left panel (`specs/069-left-panel-parity`), admin console (`specs/060-admin-console`).

## Method

1. List the web app's everyday features per area from the Mattermost product docs and the REST API reference (api.mattermost.com, `server/channels/api4`). Endpoints are `docs`, not tested.
2. Decide each status from this repository only: grep `src/` for the symbol, read `docs/help.md`, `CHANGELOG.md`, `README.md` and the spec of the feature. `have` always names the spec, help section or file it came from.
3. For every `missing` or `partial` row, find the open bead (`bd list | grep -i <topic>`) or create one (label `parity`, priority = phase).
4. Count by script from the tables: score = (have + half of partial) / in-scope rows.

## How to read `parity-matrix.md`

- Status is the first word of the Status cell: `have`, `partial`, `missing`, `out` (plugin, enterprise, mobile only, or not in the web app). `out` rows are not counted.
- Phase P1/P2/P3 equals the bead's priority. `have` and `out` have none.
- The last column holds the evidence for `have` and the bead for gaps. Several older beads are still open although their feature is built; they are cited as specs, not as gaps.
- The score at the end is a planning figure, not a measurement: the feature list is mine, rows differ in size, and nothing was run against a server in this pass (see the note under the summary).

## Follow-up

When a gap is built, change its row to `have` in the same commit, name the spec, and recount. A walk of the web client (read-only, as for specs 060 and 069) would make the list and the score more trustworthy.
