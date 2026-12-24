# Feature Specification: Message formatting (markdown and emoji)

**Feature Branch**: `feat/markdown` (bead `mtl-1g2`)
**Created**: 2026-12-19
**Status**: Implemented (attachments/images split out)

## User Scenarios & Testing

### User Story 1 - Read formatted messages (Priority: P1)

Messages with `**bold**`, `*italic*`, `` `code` ``, code blocks, lists, quotes, headings and links are drawn formatted; `:smile:` shows the emoji. Plain messages look exactly as before.

**Acceptance Scenarios**:
1. **Given** a message with markdown, **Then** it renders formatted in the channel and in threads.
2. **Given** a plain message, **Then** it is drawn as plain text (no markdown pass).
3. **Given** line breaks typed by the author, **Then** they are kept (single newline = line break, as in Mattermost).
4. **Given** `:name:` outside code, **Then** the emoji replaces it; unknown names and times like `10:30:45` are left alone; code is never altered.
5. **Given** a link, **When** clicked, **Then** only `http`/`https` addresses open; `file:`, `javascript:`, app schemes and `user@host` disguised URLs are refused; hovering shows the real address (`url_in_tooltip`).
6. **Given** an image in a message (`![alt](url)`), **Then** it is shown as a link, and nothing is fetched automatically (no tracking pixels).
7. **Given** a long channel, **Then** rows far outside the visible area are not laid out.

## Requirements

- **FR-001**: Formatting uses CommonMark via `egui_commonmark` built without its image loaders (`load-images` off, no network fetch feature), so no image can be loaded or read from disk by a message. Before rendering, every image in the text is rewritten as a link using the same parser the viewer uses (not string matching).
- **FR-004**: Messages over 8 000 characters (not bytes) are shown as plain text.
- **FR-002**: A single central filter drops any "open URL" request that is not a safe web link.
- **FR-003**: Bold text is drawn heavier (the weight axis of the bundled variable Inter) and brighter.

## Out of scope

Attachments and inline images (new bead), tables beyond CommonMark, autolinking bare URLs. (Syntax highlighting and `@mention`/`~channel` styling were out of scope here and were added later.)
