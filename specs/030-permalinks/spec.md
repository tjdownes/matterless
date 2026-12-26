# Feature Specification: Permalinks

**Feature Branch**: `feat/permalinks` (bead `mtl-28k`; also closes the "jump to message" part of `mtl-2u7`)
**Status**: Implemented. Not checked on screen or against a live server (see the commit message).

## User Scenarios & Testing

1. **Copy link** (More actions) copies `{server}/{team name}/pl/{post id}`.
2. A link to this server's message (`.../{team}/pl/{id}`) or channel (`.../{team}/channels/{name}`) in a message opens in the app. Any other link is handled as before.
3. A message link, a search result, a pinned message and a saved message jump to the message: open its channel, scroll to it, mark it for about 3 seconds.

**Acceptance Scenarios**:
1. A message already loaded in the open channel is revealed without a request.
2. Otherwise `GET /posts/{id}` says which channel it is in; a refusal (no permission, deleted) is shown with the server's reason.
3. A message in a channel not in the current team's list (another team, an unjoined public channel) fails with a notice; nothing is joined or switched automatically.
4. Navigating elsewhere (another channel, team, sign-out) while a jump is in progress drops it; a late server answer is ignored.
5. A reply is revealed under its root (scroll to the root, open the thread panel, mark both); if the root is not loaded the reply is shown as a row by itself.

## Requirements

- **FR-001** `permalink::link` builds the link only for a team name and post id made of `A-Za-z0-9_-` (at most 64) and an http(s) server.
- **FR-002** `permalink::parse` accepts a URL only when scheme, host and port (default ports spelled out or not) equal the server's, there is no login, query or fragment, the path starts with the server's own path and then is exactly `{team}/pl/{id}` or `{team}/channels/{name}` (one trailing slash allowed); segments are `plain` (no `%`, dots, slashes). Everything else, including look-alike hosts (`server.evil.com`, `server@evil.com`, `server.com.`), other ports and `http` vs `https`, is not ours. Matching runs before `markdown::filter_open_url`; links that are not ours stay for it, so the "http(s) only, no login" rule is unchanged. `markdown::prepare` is untouched.
- **FR-003** When the channel's newest page lacks the post, the page before it and the page after it are asked for once (`Cmd::Around`, `Client::posts_around`). If they touch the held messages they join them; else they replace them and the list is a window (`src/around.rs`): live posts and refetches of the newest page are not added, and live posts count as unread and are notified (`App::on_screen`); `Cmd::Newer` extends it, an empty page ends it, marks the channel read and asks for the newest page; a post sent from this app or **Jump to latest** starts over from the newest page. The jump gives up when the post is not in the answer, the request fails, or 90 seconds pass.
- **FR-004** Ids are checked with `safe_id`; text shown from errors goes through `clean_to`.
- **FR-005** The jump state is reset on sign-out and team switch; `Resolved` answers are matched by post id and the channel I was in when I asked.
- **FR-006** Scrolling uses `scroll_to_rect` for the first 0.6 s and bypasses the off-screen row culling for the target row.

## Choice of method

The first version paged back from the newest page (one contiguous history, but up to 30 requests and at most 1800 posts back). Since mtl-07j a window around the post is loaded in two requests; the hole between it and the present is why such a list takes no live posts.

## Out of scope

Permalink previews, a screen-reader announcement of the jump.
