# Feature Specification: Message formatting parity

**Feature Branch**: `feat/message-formatting`
**Status**: Implemented; drawing not checked by eye (see CHANGELOG)

## User Scenarios & Testing

### User Story 1 - Mattermost markdown (P1)
1. Headings, bold, italic, strikethrough, inline code, fenced code (with a language tag), quotes, ordered, unordered and task lists, GFM tables, rules and autolinks are drawn (egui_commonmark 0.27 already does all of this; the parser options are the same ones `markdown.rs` analyses).
2. Fenced code uses egui's built-in highlighter (Rust, Python, TOML and similar keywords; other languages stay monochrome). No `syntect`: it would add about 15 crates and several MB for a feature the owner can ask for later (bead).
3. Every code block has the viewer's Copy button (copies the selection, or the whole block).

### User Story 2 - Show more / Show less (P1)
1. A message of more than 700 characters or 15 lines starts folded to about 260 px with **Show more**; **Show less** folds it again. The button appears only if something is hidden.
2. State is per post id, for the session only (egui memory), shared by the channel and thread views.

### User Story 3 - Hostile messages (P1)
1. Quotes/lists nested deeper than 12 levels, or a table of more than 300 cells or 20 columns, are shown verbatim in a code block instead of being laid out.
2. Messages over 8000 characters stay plain text (existing). Images stay links, links open only through `safe_url`.
3. Tests: 1 MB of backticks, brackets, `![`, `>`, tables with thousands of columns, 200-deep lists; each under 2 s and image-free.
