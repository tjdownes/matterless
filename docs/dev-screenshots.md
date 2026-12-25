# Demo mode and screenshots (for developers)

The app can run with no server and take its own picture, so a layout can be looked at (and kept in a test) without a Mattermost account.
It is a developer tool and a **build feature**: it is compiled in only with `--features demo` (and always in `cargo test`). A normal `cargo build --release` or the bundle ignores every variable below, so nothing in a shipped app can be switched into demo mode or made to write a picture.

## Demo mode

```bash
MATTERLESS_DEMO=1 cargo run --features demo
```

- Offline: no worker thread runs, so every command (sending, loading, saving a setting) is dropped. The status line says so.
- Nothing stored: the config file is not read or written (the settings start at the defaults), the keychain is not touched, and the window
  position is not remembered (eframe's own state file goes to a new private folder (owner only, unique name) in the temp folder and is deleted with it when the window closes; a screenshot run exits before it is ever written). Pasting a picture does nothing in demo mode.
- Fixtures (`src/demo.rs`) are fed through the same `Evt` path the worker uses, so the real code draws them: the team "Team America", 27
  channels (favorites, private, public), 10 direct and 2 group messages with every presence, unread counts and mentions, a channel
  ("Engineering") with 40 varied posts (markdown, code, table, long text, emoji only, mentions, a link card, a generated picture, reactions,
  an edit, a pinned post), a thread, and saved messages.

## One picture

```bash
MATTERLESS_SCREENSHOT=/abs/path/main.png cargo run --features demo
```

It opens the window, lets the layout settle (about 1.5 s), reads the framebuffer back with egui's own screenshot command (no Screen
Recording permission needed), writes one PNG and exits with 0. **The window is visible for those few seconds** (it needs a real
surface), so it flashes on your screen. A screenshot implies demo mode. The path must be absolute and end in `.png`; nothing else is
written. A bad variable stops the run with code 2.

| Variable | Meaning | Default |
|---|---|---|
| `MATTERLESS_SCREENSHOT_SCENE` | `main`, `update` (the "matterless 0.5.0 is available" bar), `aboutupdate` (About with the update lines), `rich` (code, table, mentions), `rich2` (link card, picture), `rich3` (pin, file, thread link), `settings`, `saved`, `admin` / `adminusers` (the Users page with fixture rows), `adminuser` (one fixture user open, with the actions), `adminteams` (the Teams page with fixture rows), `adminchannels` (the Channels page with fixture rows), `adminhooks` / `adminoutgoing` / `admincommand` (the Incoming Webhooks list, one outgoing webhook and one slash command open), `adminbots` (the Bot Accounts page, one fixture bot open), `adminoauth` / `adminplugins` (one fixture OAuth app / plugin open), `adminteam` / `adminchannel` (one fixture team / channel open, with actions and members), `adminconfig` / `adminsettings` (the SMTP settings page and All Settings with fixture values), `adminedition` / `adminstats` / `adminteamstats` (the Edition and License, Site Statistics and Team Statistics pages with fixture figures), `adminlogs` / `adminpermissions` (the Server Logs and Permissions pages with fixture data), `thread`, `switcher`, `dm` (Direct Messages window with results and two people picked), `dm2` (its empty box with an error), `priority` (the message-priority popover open over a box with chips), `priority2` (labelled messages, acknowledgement, burn-on-read, the author's chips), `confirmburn` (the "Delete for everyone?" question), `rowmenu` / `dmmenu` (a channel's / a direct message's row menu open), `catmenu` / `catmenu2` (the Direct messages / Channels title menu open), `picker`, `splash`, `login`, `scheduled` (the Scheduled list open in the sidebar, and the Schedule window), and one per dialog for the design audit: `about`, `confirm`, `archive`, `leavechan`, `create`, `browse`, `archived`, `details`, `card`, `myprofile`, `security`, `status`, `notif`, `search`, `files`, `threads`, `pinned`, `jointeam`, `leaveteam`, `link`, `catnew`, plus `plusmenu` / `addmenu` (the sidebar header "+" menu / the Add Channels row menu open) `confirmread` (the "Mark all as read" question for a section of 25 channels), `bookmarks` (the channel bookmarks bar), `pdf` (a PDF page in the viewer, drawn by the real helper: `cargo build -p pdf-helper` first), `audio` (the player on a sound file, paused and silent), the team windows `teammenu` (the team menu open), `createteam`, `inviteteam`, `teamsettings` (Info tab, with the demo team's generated icon), `teamaccess` (Settings, Access tab) and `teammembers`, and `createtaken` / `createcat` (the Create tab with a refused web name / with a category chosen) | `main` |
| `MATTERLESS_SCREENSHOT_SCENE` | `main`, `update` (the "matterless 0.5.0 is available" bar), `aboutupdate` (About with the update lines), `rich` (code, table, mentions), `rich2` (link card, picture), `rich3` (pin, file, thread link), `latex` (formulas in blocks and text, a wrong one, prices), `settings`, `saved`, `admin` / `adminusers` (the Users page with fixture rows), `adminuser` (one fixture user open, with the actions), `adminteams` (the Teams page with fixture rows), `adminchannels` (the Channels page with fixture rows), `adminhooks` / `adminoutgoing` / `admincommand` (the Incoming Webhooks list, one outgoing webhook and one slash command open), `adminbots` (the Bot Accounts page, one fixture bot open), `adminoauth` / `adminplugins` (one fixture OAuth app / plugin open), `adminteam` / `adminchannel` (one fixture team / channel open, with actions and members), `adminconfig` / `adminsettings` (the SMTP settings page and All Settings with fixture values), `adminedition` / `adminstats` / `adminteamstats` (the Edition and License, Site Statistics and Team Statistics pages with fixture figures), `adminlogs` / `adminpermissions` (the Server Logs and Permissions pages with fixture data), `thread`, `switcher`, `dm` (Direct Messages window with results and two people picked), `dm2` (its empty box with an error), `priority` (the message-priority popover open over a box with chips), `priority2` (labelled messages, acknowledgement, burn-on-read, the author's chips), `confirmburn` (the "Delete for everyone?" question), `rowmenu` / `dmmenu` (a channel's / a direct message's row menu open), `catmenu` / `catmenu2` (the Direct messages / Channels title menu open), `picker`, `splash`, `login`, `scheduled` (the Scheduled list open in the sidebar, and the Schedule window), and one per dialog for the design audit: `about`, `confirm`, `archive`, `leavechan`, `create`, `browse`, `archived`, `details`, `card`, `myprofile`, `security`, `status`, `notif`, `search`, `files`, `threads`, `pinned`, `jointeam`, `leaveteam`, `link`, `catnew`, plus `plusmenu` / `addmenu` (the sidebar header "+" menu / the Add Channels row menu open) `confirmread` (the "Mark all as read" question for a section of 25 channels), `bookmarks` (the channel bookmarks bar), the team windows `teammenu` (the team menu open), `createteam`, `inviteteam`, `teamsettings` (Info tab, with the demo team's generated icon), `teamaccess` (Settings, Access tab) and `teammembers`, and `createtaken` / `createcat` (the Create tab with a refused web name / with a category chosen) | `main` |
| `MATTERLESS_SCREENSHOT_SIZE` | window size in points, `WIDTHxHEIGHT` (400 to 4000) | `1280x800` |
| `MATTERLESS_THEME` | `dark`, `light`, `denim`, `sapphire`, `quartz`, `indigo`, `onyx` or `custom` (a fixture theme whose text is slightly too pale, so `settings` shows the contrast warning) | `dark` |
| `MATTERLESS_SCREENSHOT_HOVER` | `x,y` in points: the pointer is put there (a hover state, a tooltip) | none |
| `MATTERLESS_SCREENSHOT_SCALE` | pixels per point of the file: `2` keeps a Retina screen's pixels, `1` scales them down | `1` |

Use a scratch `HOME` and `MATTERLESS_NO_KEYCHAIN=1` when you want to be doubly sure nothing real is touched (demo mode does not read
either). Read the PNG to see it, or open it. The pictures in `docs/screenshots/` were made this way (`tools/screenshots.sh`).

## A test that draws the real window

A toy `Ui` is not the real sidebar: a row can fit in one and still land on a divider in the other. `the_real_sidebar_top_row_clears_the_header_divider`
(`src/main.rs`) builds the app in demo mode, runs the real `main_ui` headlessly and checks geometry recorded by the real frame
(`icons::geom_id`). Extend it the same way for the next layout bug.

The `splash` scene is the real start-up splash (`boot::Boot` in its restoring phase, spec 068); `login` is the real form (`Boot` in its login phase).
