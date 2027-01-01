# Security audit 14, 2026-12-31

Read-only, before release 0.6.3, at `fa8e8df5`, covering `v0.6.2..HEAD`. The diff is mostly test modules moved to their own files; the behaviour changes are the D-Bus update, the video helper's memory cap and three dialog and viewer fixes.

**0 P1, 0 P2, 0 P3.** Nothing blocks the release.

- `zbus` 5.19.2 to 5.19.3 and 6.10.0 to 6.12.0 fixes RUSTSEC-2026-0752. No new crate names; the duplicate `zocket` 0.2.1 is gone.
- `tools/audit.sh` and `tools/check-secrets.sh --all` passed (exit 0).
- New `unsafe` in the project: `footprint()` in `video-helper/src/limits.rs` (`proc_pid_rusage`; on failure it falls back to the old measure) and an `mlock` in a test.
- The app's own watch on that helper still reads resident memory from `ps`, which misses compressed pages (`mtl-vyfl`, P4). The helper checks its footprint between steps only.

## Not read
The new `zbus` code (6.10 to 6.12 is about 7,600 changed lines) and `zocket` 0.3.0: only file lists, manifests and changed `unsafe` lines. No real Linux desktop or Windows. Open audit beads carried, not re-checked: `mtl-rp1r`, `mtl-2a45`, `mtl-ooj9`, `mtl-2aon`, `mtl-zn3a`, `mtl-b37.26`.
