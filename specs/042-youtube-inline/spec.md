# Feature Specification: YouTube videos play in place

**Feature Branch**: `feat/youtube-inline` (extends spec 039)
**Status**: Implemented (not verified on a real screen, see Verification)

## User Scenarios & Testing

### User Story 1 - Play in the list (P2)
1. A click on a YouTube card in the main message list plays the video over the card's 16:9 picture (autoplay). Under the picture, drawn by egui: **Larger**, **Open in browser**, **Stop**, and a line saying playing contacts YouTube and Google and that the wheel scrolls the video over it.
2. **Larger** opens the player window of spec 039 for the same video, starting where the video is: the app asks the page for `document.querySelector('video').currentTime` (answer parsed as a number 0..12 h; 1.5 s limit; not readable: the card's own `start`). **Stop** destroys the web view.
3. Cards outside the main list (thread panel) keep spec 039: click opens the player window.
4. Other systems: unchanged, a click opens the browser.

## Requirements
- **FR-001** One web view in all (`WebPlayer` holds one slot). At most one in-place player (`Inline`: post id + video id) and never together with the player window (`Open`): starting either closes the other first.
- **FR-002** Security as spec 039 FR-002 (private store, navigation allow-list, no pop-ups, no download handler, no IPC handler, permissions denied). The only addition is the one-shot `evaluate_script_with_callback` for the time; the callback gets a string that `youtube::parse_time` accepts only as a finite number from 0 to 12 hours.
- **FR-003** Position. While drawing, the card writes its picture rectangle and the list's visible clip rectangle into a `Slot` (`RefCell`s on `PostView`, like `want_files`); the row writes the hover-bar zone (top right, 240 x 34) into it too. After the frame `App::ui` (`youtube_sync`) takes it and moves the web view in the same frame (bounds x interface zoom, `youtube::bounds`). A row culled by the list writes nothing: hidden.
- **FR-004** Shown only when `youtube::shown` (pure, tested): the picture lies wholly inside the clip rectangle less 4 px and less 12 px on the right (scroll bar), it is within half a pixel of where it was the previous frame (so while scrolling, resizing or content above changes, the view is hidden and a repaint is asked; it appears on the first still frame, which hides the one-frame lag between egui's layout and the native view), no hover-bar zone intersects it; and not `other_windows()` (switcher, viewer, delete confirmation, picker, search, channel/pins/threads/profile windows, native video player) and not `youtube::covered`: any egui popup open, or any visible egui layer other than the panels (windows, menus, tooltips, modals) intersecting the picture. Otherwise `Place::Hide`: `set_visible(false)`, the view lives and the sound goes on. egui meanwhile draws the thumbnail and "Playing (...)".
- **FR-005** Destroyed on: Stop, Larger (replaced by the window), another card, channel or team change, sign-out and the login screen (`close_youtube`), and when the post is no longer in the list or no longer has the video link.
- **FR-006** Keyboard: the view is created unfocused; a pointer press that reaches egui (so was not on the view) hands the keyboard back to the window (`focus_parent`). Starting playback surrenders egui's text focus so the composer does not take keys.
- **FR-007** Over the web view the wheel scrolls the video's page, not the list (egui gets no events there). Esc does not work while the view has the keyboard; the buttons do.

- **FR-008** Known limits: a hidden view keeps playing (also while a window other than the native video player is open, and when the message is far out of the list); only Stop, a channel or team change, or the native attachment player (destroys it) end it. The video also stops if the list's 500-message cap trims its message. The keyboard is handed back to the window before the view is hidden.

## Verification
Unit tests: `shown` (inside, first frame, moved, sub-pixel noise, edges, scroll bar, hover bar, tiny list), `parse_time` (hostile replies), `start=` from the time, bounds with zoom. NOT verified (no screen, no audio here): that the view lands on the card and tracks it, that the hide/show cycle during scrolling looks acceptable, that a hidden WKWebView keeps playing (and does not pause itself by page visibility), that the `currentTime` read works in YouTube's embed page, keyboard hand-back, the stacking of native view over the egui scroll bar and tooltips.

## Out of scope (deferred)
Esc while the view has the keyboard; a hover bar that adapts to the video; Windows and Linux web views; pausing when scrolled away.
