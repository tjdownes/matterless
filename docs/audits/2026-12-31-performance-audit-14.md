# Performance audit 14, 2026-12-31

Read-only, before release 0.6.3, at `fa8e8df5`, covering `v0.6.2..HEAD`. Measured with the headless benchmarks (`perf_resize`, `perf_thread`, `perf_sidebar`, `perf_drafts`, `perf_lists`; release build, Apple silicon, one run).

**No findings.** The budgets hold and the numbers match audit 13.

| What | 0.6.3 |
|---|---|
| Steady frame, 500 / 10,000 posts | 0.20 / 0.46 ms |
| Cold first frame, 10,000 posts | 5.7 ms |
| Window drag, 10,000 posts, median / max | 1.27 / 2.26 ms |
| Thread of 3,000 replies, steady | 0.36 ms |
| Sidebar, 3,500 channels, steady | 0.24 ms |
| Idle sidebar, 300 s | 4 requests (presence) |
| Binary, stripped | 27,242,128 bytes (budget 30,000,000) |

`perf_drafts` with 100 drafts of 262,000 characters takes 25 ms once, as since audit 10.

## Not measured
A real window and GPU, idle repaints of the demo scenes, Windows and Linux. The diff adds no thread, request or repaint.
