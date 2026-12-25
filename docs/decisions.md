# Decisions made without asking

- **Dialog default focus (mtl-3ax)**: only a primary (non-destructive) footer button is focused on opening; destructive and secondary-only footers focus nothing. Why: Enter as the default action without ever deleting by a repeated Enter. Undo: `Parts::footer` in `src/dialog.rs`.
- **No default for some questions (mtl-3ax)**: `.no_default()` on the @all question, saving over someone else's message, the large-invitation question and server-sent interactive dialogs (the first three open from an Enter; the last can arrive while one types). Undo: remove the call.
- **Enter in a one-line `kit::Field` presses the footer's primary button (mtl-3ax)**: never a destructive one. Undo: `submits` in `src/kit.rs`.
- **One line changed in the vendored `egui_commonmark_backend` (mtl-3ax)**: a code block is named "Code" for screen readers. Undo: delete the line in `vendor/egui_commonmark_backend/src/elements.rs`.
