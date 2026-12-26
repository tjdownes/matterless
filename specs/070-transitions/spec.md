# 070 Transitions

**Status**: Implemented; what was left out is listed below.

Owner request: use transitions wherever possible so moving between screens and shifting things is subtler.

## Design
- `src/motion.rs`: durations (BASE 160 ms, SLOW 240 ms, SWITCH 140 ms), `ease_out_cubic`, `fade` (bool to 0..1), `enter` (0..1 each time a key changes), `apply_style`.
- Reduce motion: the existing "Play animations" switch is about GIFs and animated emoji, a different thing, so a new Display setting **Reduce motion** (`Settings::reduce_motion`, off by default) was added. On: every duration is 0, egui's `animation_time` is 0, nothing repaints for motion.
- `apply_style` sets egui's global `animation_time` to 160 ms, which also drives egui's own Area fade-in (all Modals/Windows/menus/popups: Settings, Admin, Saved/Pinned, channel browser, switcher, profile, confirms, emoji picker), widget hover fades and panel animations.
- Repaints: only while a transition runs (`animate_*` and `enter` request one only when 0 < t < 1). Ids are fixed names or stable widget ids, so state is bounded; nothing per message row.

## What animates
| Area | Effect | Time |
|---|---|---|
| Splash / login / main screen | fade in of the screen now shown (`m_screen` is keyed 0 splash, 1 login, 2 main, so splash -> main fades too) | 240 ms |
| Channel / team switch | message list fades in (opacity only, no layout move) | 140 ms |
| Thread panel open / thread change | panel fades in | 160 ms |
| Dialogs, menus, popups, pickers | egui Area fade-in | 160 ms |
| Hover highlights of egui widgets | egui hover fade | 160 ms |
| Category fold / unfold | the arrow turns | 160 ms |

## Notes
- The native YouTube webview is a separate OS view and ignores fades.
- `enter` requests repaints only while t < 1. Channel fade key = channel + whether posts are loaded, so it replays when the first posts arrive. Thread fade state is cleared on close so reopening fades again.
- icons.rs tooltip-delay trick (global_style_mut twice per hovered frame) left as is.

## Added in slice 2
| Area | Effect | Time |
|---|---|---|
| Modal dialogs (all but the YouTube player) | backdrop fades in, dialog rises 8 px (`motion::modal`; closing is instant) | 160 ms |
| Category fold, and the fixed sections (Favorites, Channels, Direct messages) | the rows that fold away shrink/grow in height and fade (`motion::collapse` through `categories::fold_list`, one helper for both); unread and open-channel rows stay put; the arrow turns | 160 ms |
| Composer attachment cards, command notice line | fade in | 160 ms |
| Up to three live posts at the bottom (also my own send) | each row fades in (`motion::Fresh`; batches, older pages and channel switches never fade rows) | 160 ms |
| Sidebar rows, top icon row | hover highlight fades (`motion::hover`: only the hovered row and the last three left hold state) | 100 ms |
| Autocomplete list | egui Area fade-in (already on, from the global animation time) | 160 ms |

## Not done (follow-up)
Thread panel slide (a width animation re-lays out the message list each frame; it fades instead), reaction chip add/remove (would need per-chip state on every visible post), status line and toasts, presence dot and progress bar tweens, smooth scroll to bottom (egui's `stick_to_bottom` has no animation), removal of attachment cards (instant).

## Tests
`motion::tests`: easing endpoints and monotonic, `appear` restart after a gap, `collapse` takes the right share of its height (within 1 px, spacing included), keeps widget ids and measures invisibly the first time, `Fresh` (single tail post, batches, channel switch, queue of three, reduced), `hover` (fade in and out, idle afterwards, reduced), zero durations when reduced, reduced motion returns the target at once with no repaint requested, a transition requests repaints and then `repaint_delay` is `Duration::MAX` once settled.

## Visual review (unverified by eye)
Check: channel switch fade is not flickery with the unread jump; thread open; login/logout fade; Reduce motion makes all of it instant.
