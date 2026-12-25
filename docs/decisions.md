# Decisions

- Minimum desktop app version is on the Web Server page, not Customization: the server guards it with the web server permission. Undo: move its line in `src/admin/config_fields.rs`.
- Brand image upload, salt regeneration and invite invalidation are not part of the settings pages: they are actions, not settings, and stay in mtl-b37.29 and mtl-b37.12. Undo: nothing to undo.
- The password page shows one plain sentence instead of copying the web console's error message. Undo: remove `password_rule`.
