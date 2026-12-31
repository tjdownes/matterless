# 080: Tether dialogs (slice 1)

Bead mtl-o0mq.1. Mockups: `docs/design/tether/c-tether-*.html`. Rules: `docs/design/design-system.md`.

## What

1. One frame for every `dialog::Dialog`: 20 pt corners with one sharp one, deep shadow, a soft halo (accent, or danger when the action
   destroys), 20 pt title, no header or footer line unless the size is fixed. It opens by fading and sliding 14 pt; instant with Reduce motion.
2. A dialog may name a target (`Dialog::target(tether::key(kind, id))`). While that thing is on screen it stays lit and a line ties it to the
   card. The card sits beside, above or below it and never over it.
3. Rename and Remove server use `Dialog`.

## Rules

- The target is a stable id, never a click position. Whatever draws the thing calls `tether::mark`. Not marked in this pass (scrolled away,
  deleted, sidebar hidden, another window over it): centred card, full veil, no line. The action stays bound to the id.
- No room on any side: centred. Common at 640x440.
- The veil is painted by the app; egui's clear backdrop stays, so the lit thing cannot be clicked. A click on it is a click outside the dialog.
- A card that still reaches its moving target (new messages) stays where it is.
- The first pass that asks for a new target calls `request_discard`, so no centred frame flashes first.
- Destructive confirms focus nothing, as before; held keys are ignored; `.no_default()` and footer Tab order are unchanged.

## Targets

Message (delete, burn, saving over someone's edit), sidebar channel (leave, archive), team tile (leave), category header (delete), server
button (remove server), member row (role changes, remove), custom emoji row, session row (sign out), scheduled message (delete, send now).

Not yet: Admin console confirms, access tokens (they stay centred).

## Slice 2: Settings (mtl-o0mq.2)

Mockup `c-tether-settings.html`. 820 x 560, tied to the sidebar's gear (centred when it is not drawn or there is no room). A rail of six
round nodes down the whole left side (`Dialog::side`), Up and Down move along it, the header's caption names the section. Display has a
live preview of two messages (clock, spacing, time on every message); it heads the page when there is no room beside it. A small target
in a corner gets the card above or below it (`tether::place`).

## Later slices

Control restyling.
