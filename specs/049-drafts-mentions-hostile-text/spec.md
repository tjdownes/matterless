# Feature Specification: Drafts, mentions and channel chips, hostile text

**Feature Branch**: `feat/drafts-mentions-hostile` (beads `mtl-8gj` (mentions part), `mtl-ghy`, `mtl-6gr`)
**Status**: Implemented. Not checked on screen or against a live server (see the commit message).

## User Scenarios & Testing

### Story 1 - Drafts
Text in a channel's message box or a thread's reply box is kept per channel/thread across channel switches and restarts, and cleared on send. A channel with a draft shows "Draft" in the sidebar.
1. Typing, switching channel and coming back shows the text again; so does restarting the app.
2. Sending clears it (and the saved copy). A failed send puts the text back (existing behaviour) and it is saved again.
3. A draft written by another account or on another server is never loaded; the file is overwritten on the next change.
4. Sign out deletes the saved drafts; a session ended by the server keeps them.

### Story 2 - Mentions and channel chips
`@user` (people the app has seen), `@channel/@all/@here` and `~channel` (channels I am in) become links in rich messages; a mention of me is bold. A name opens the person's card; a channel opens in the app (the permalink path: `{server}/{team}/channels/{name}`).

### Story 3 - Hostile text
Reordering and invisible characters are removed from names, channel names, team names, profile text and messages when they arrive from the server.

### Story 4 - Disguised links
A link `[text](url)` whose text parses as a web address (`google.com`, `https://x.example/a`, an IP) on a different host from `url` (ignoring `www.`) is not opened at once: a window shows the text, the real site and the address, with Cancel and Open anyway.

### Already there (item "message menu extras")
Copy text, Copy link and Mark as unread exist in More actions (specs 026, 028, 030). Nothing added.

## Requirements

- **FR-001** (`store::Drafts`): at most 50 drafts, each cut to 16,000 characters on a character boundary, blank ones dropped, a changed draft moves to the newest end, the oldest are dropped first; an `owner` (`{server}\n{user id}`) guards who may load them. Keys are `c:<channel id>` and `t:<root id>`; restored keys must pass `safe_id`.
- **FR-002**: drafts live in `Config.drafts` (`#[serde(default)]`), written by the existing private-file writer (folder 0700, file 0600) and the same throttled path as the remembered channel (at most every 2 s, forced on exit and sign-out). Never in the keychain.
- **FR-003** (`text::clean`): always dropped: C0/C1 controls except newline, return and tab; U+AD, U+34F, U+61C, U+200B, U+200E/F, U+2028-202E, U+2060-206F, U+2800, U+3164, U+FFA0, U+FEFF, U+FFF9-FFFB, U+FE00-FE0D, U+E0000-E001F, U+E0100-E01EF and some fillers. ZWJ (U+200D) stays between two emoji; in messages ZWJ and ZWNJ (U+200C) also stay, one at a time, after a letter or mark of a script that is written with them (`joined_script`: Arabic, Indic and the like, never Latin, Greek, Cyrillic, Hebrew or CJK); FE0E/FE0F only after an emoji (or digit, `#`, `*` before a keycap); tag characters only in a flag sequence. Applied where text enters (serde on `Post.message`, usernames, channel/team names, purpose, header, profile text) and again before display; `clean_to` (file names, search text) uses it too.
- **FR-004** (`markdown::styled_names`): rewriting is done on the raw text in the gaps between parser-reported code, code block, link, image, HTML, footnote and reference-definition ranges; a name must start a word (start, whitespace, `( " ' * _`) and not stand inside a bare address (after `://` or `www.` in the same word); the image pass stays last (so `!@bob` cannot become an image); link text is escaped; `~word~` (strikethrough) is left alone; with no known names nothing changes.
- **FR-005**: `@name` links use the scheme `ml-user:` which is taken out of the frame's output (`take_mentions`) and would be dropped by `filter_open_url` anyway; channel chips are ordinary links into this server and go through `permalink::take_links`.
- **FR-006** (`markdown::disguised_links`): computed on the prepared text; the watched destinations are kept in a map cleared with the prepared cache (both cleared together when it exceeds 4,000 entries). Also an address with look-alike letters (`text::lookalike_host`: a word mixing Latin with Cyrillic, Greek, Armenian or Cherokee look-alikes, or a part wholly of them under a Latin ending), wherever it goes. Held back in `ui()` after `take_links` and before `filter_open_url`; on Open anyway the URL is re-issued once and still goes through `filter_open_url` (https/http only).

## Later changes

Messages stay raw and are cleaned only for display (message mode keeps LRM/RLM/ALM, ZWSP, Mongolian and ideographic selectors, script joiners; name mode drops all of them and keeps joiners only in emoji). Link-text addresses need a scheme, `www.`, a path after a dotted host, or a common TLD that is not a file extension. Drafts: setting `forget_drafts`, 30-day age limit, no write without Stay signed in, 5 s write debounce. Known gap: private-use and unassigned code points are not filtered.

## Out of scope / follow-ups

Joining a channel from a `~channel` chip (only channels I am in open; others are plain text), a distinct background for mentions (egui_commonmark cannot style a span), a draft marker for thread replies and for the open channel, saving attachments with a draft, mark-all-read, the bold font weight (rest of `mtl-8gj`).
