# Desktop design language

The style guide for the desktop app (`crates/gc-desktop`). Every UX change
follows it. The code lives in
`crates/gc-desktop/src/theme.rs`, which is the source of truth for the exact
values; this document explains them and sets the rules for using them.

## Direction: "Handheld LCD"

The app should look like well-made modern software that belongs to a late-90s
handheld. It should not imitate one particular device or brand.

- **Warm charcoal**, not blue-grey, for the dark theme, and warm paper for the
  light theme. Both are matte, with low saturation everywhere except the accent.
- **One accent, the "power LED" amber.** It marks focus, selection, the
  current item and the primary action. It is never used for decoration.
- **The LCD grey-green** is the second identity colour. Keep it for things
  that are about the game screen (screen-related highlights and badges).
- **The game screen is the hero.** The chrome around it stays quiet, so the
  emulated image is always the most saturated thing in the window.

Branding rules: use only original artwork. Use no Tiger logos, wordmarks or
box art in the app's own chrome, and never call the app or its parts by
Tiger's trademarks. The About dialog says the app is independent and
unaffiliated. Cart titles and the emulated output are content, not branding,
and are shown as they are.

## Colour

Tokens are `theme::Tokens` (`theme::DARK`, `theme::LIGHT`).

| Token | Dark | Light | Use |
|---|---|---|---|
| `bg` | `#1E1F1C` | `#E2E0D6` | Deepest surface: text fields, wells, the screen surround |
| `panel` | `#262824` | `#ECEBE4` | Top, side and bottom panels |
| `surface` | `#2C2E29` | `#F7F6F1` | Windows, dialogs, menus, popups |
| `raised` | `#383A34` | `#DDDBD1` | Resting buttons and other widgets |
| `hover` | `#43463E` | `#D1CFC4` | Hovered widgets, open menus |
| `pressed` | `#4E5148` | `#C5C3B7` | Pressed widgets |
| `border` | `#3E413A` | `#C9C7BC` | Hairlines and window outlines |
| `text` | `#E6E4DA` | `#23241F` | Body text |
| `text_weak` | `#A9A79C` | `#5C5D55` | Hints, units, secondary labels |
| `accent` | `#E8A33D` | `#8A5206` | Focus, selection, current item, primary action |
| `on_accent` | `#1E1F1C` | `#FFFFFF` | Text on an accent fill |
| `lcd` | `#9BAA86` | `#4C5B3C` | Screen-related highlights |
| `ok` | `#9BC27A` | `#3A5E21` | Success, connected, running |
| `warn` | `#E3CF6E` | `#654E00` | Warnings and needs-attention notes |
| `error` | `#F38B7C` | `#9C2A21` | Errors and failures |
| `link` | `#E8B866` | `#7A4A0C` | Hyperlinks |

Contrast: every text token is at least 4.5:1 (WCAG AA) on `bg`, `panel` and
`surface`, and body text is at least 7:1 on `raised`. The test
`tests::theme::text_tokens_are_legible_on_every_background` enforces this, so a
palette change that breaks it fails the build.

Rules:

- **Status text uses the semantic colours, never egui's named constants.**
  Use `ui.visuals().warn_fg_color` and `ui.visuals().error_fg_color` (the theme
  sets them to `warn` and `error`), `theme::tokens(ui).ok`, and
  `ui.visuals().weak_text_color()` for neutral or inactive states. Named
  constants such as `Color32::YELLOW` are unreadable on the light theme.
- **Overlays drawn on emulated images** (selection boxes in the Colourizer and
  graphics viewer, the touch grid) may keep fixed high-visibility colours.
  They sit on game pixels, not on the theme's surfaces.
- **Data colours** in the developer tools (memory heatmap, the memory
  viewer's region and change colours, graphics viewer categories) are
  categorical palettes, not theme tokens. Item 29 moves these tools behind
  Developer mode (done); check them on the light theme too (see Follow-ups).
- `ui.weak(..)` and `weak_text_color()` give exactly `text_weak`: the theme
  sets egui's fade colour (`widgets.noninteractive.weak_bg_fill`) so that
  egui's halfway tint lands on it. Disabled widgets fade towards the same
  colour.
- Selection fill is `accent` at 45 % and selection stroke is `accent`. The
  text cursor is `accent`.

## Themes

Preferences > General > Theme offers **Follow system** (the default), **Dark**
and **Light**. It is only in Preferences, not in the menus.
The choice is stored as `theme=` in `desktop.txt`, only when it is not the
default. egui switches between the two installed styles when the system
setting changes. The OS draws the window title bar, so it follows the system
theme rather than the app's choice.

## Typography

| Role | Font | Size |
|---|---|---|
| Body, buttons | Inter Regular | 14 |
| Small | Inter Regular | 11 |
| Heading | Inter SemiBold (`theme::HEADING_FAMILY`) | 18 |
| Monospace (debugger, hex, addresses) | JetBrains Mono Regular | 13 |

Fonts are bundled in `assets/fonts/` under the SIL Open Font License 1.1
(licence texts in `assets/licences/`). egui's own fonts stay installed as
fallbacks for symbols and emoji, and the Phosphor icon font is in both the
proportional and monospace families.

Write sentence case in labels, menus and window titles ("Save state as…",
not "Save State As..."). Use the ellipsis character only for commands that
open a dialog. Show shortcuts in brackets after the label, as the toolbar does
today: "Pause (F5)".

## Spacing and shape

Spacing scale (`theme::space`), in points: **2, 4, 8, 12, 16, 24**. Every
margin and gap uses one of these values.

| Setting | Value |
|---|---|
| Item spacing | 8 × 6 |
| Button padding | 10 × 4 |
| Window margin | 12 |
| Menu margin | 4 |
| Indent | 20 |
| Minimum widget height | 22 |

Corner radii (`theme::radius`): **4** for widgets, **6** for menus and popups,
and **8** for windows. Windows and popups get a soft drop shadow (stronger in
the dark theme). Widgets have no outline at rest; hover adds a faint accent
outline, and pressing gives the full accent outline.

## Toolbar

The menu bar (File, Emulation, Video, Audio, Input, Tools, Help) is one band in
the button colour (`raised`). Its buttons and menus have the same fill, so at
rest they read as plain labels on the band; hover and press show `hover` and
`pressed` with the accent outline, as elsewhere. Popup menus opened from it use
the normal `surface` colours. In Developer mode the run controls follow the
menus on the same band.

## Status bar

Left to right: the cartridge name and the state icons (Paused, Rewinding,
Fast, overclock; each appears only while it applies, in `player_status.rs`),
then the status message for ongoing state (truncated with "…" when space runs
out) and the typing badge. Results of player actions are toasts, not status
text (see the item 33 note under Follow-ups). From the right edge: the FPS monitor and the **input
indicator** (`input_indicator.rs`). The indicator shows what the console
sees this frame, after keyboard, typing and stylus input are combined: a
D-pad cross, A–D as round buttons, Menu/Pause/Sound as icon pills, and a
miniature 13 × 10 touch grid in the `lcd` colour. Held parts fill with
`accent` and draw their label in `on_accent`. Idle parts are `raised` with
`text_weak` labels. Hovering shows the held inputs by name.

## Icons

**Phosphor Icons**, Regular weight (MIT), through `egui-phosphor`. Put an
icon before the label with two spaces, as in `format!("{}  About", INFO)`.
Icons support a label and never replace it, except in tight toolbars where
the button has a tooltip. The Library and Favourite rows are in use (item 30),
and the status bar's Fast icon is the Fast-forward one (item 29). The other rows
are the planned mapping for items 31-34:

| Command | Icon |
|---|---|
| Open cartridge, ROM folder | `FOLDER_OPEN` |
| Run / Pause | `PLAY` / `PAUSE` |
| Step | `ARROW_LINE_RIGHT` |
| Reset | `ARROW_COUNTER_CLOCKWISE` |
| Fast-forward / Rewind | `FAST_FORWARD` / `CLOCK_COUNTER_CLOCKWISE` |
| Save / load state | `FLOPPY_DISK` |
| Screenshot | `CAMERA` |
| Fullscreen | `ARROWS_OUT` |
| Palette, colour packs | `PALETTE` |
| Audio / muted | `SPEAKER_HIGH` / `SPEAKER_SLASH` |
| Input, controls | `GAME_CONTROLLER`, `KEYBOARD` |
| Overclock, speed | `GAUGE`, `LIGHTNING` |
| Patches, enhancements | `PUZZLE_PIECE` |
| Cheats | `MAGIC_WAND` |
| Developer tools | `BUG`, `CPU`, `MEMORY`, `IMAGE` |
| Link cable, modem | `PLUG` |
| Library | `SQUARES_FOUR` / `LIST` |
| Favourite | `STAR` |
| Settings | `GEAR` |
| About, help | `INFO`, `QUESTION` |
| OK / warning / error | `CHECK_CIRCLE` / `WARNING` / `X_CIRCLE` |

## App icon

The icon is an original pixel-art portrait handheld in the theme's colours:
a charcoal body, a grey-green LCD showing a hill and a sun, an amber power LED,
a D-pad and two buttons. `tools/make_app_icon.py` draws it (a 32 × 32 grid
scaled up, with a separate 16 × 16 drawing) and writes
`assets/icon/icon-{16,32,64,128,256}.png` and `icon.ico`. Edit the script
rather than the images. The 256 px PNG is the window and taskbar icon, and
the ICO is embedded in the exe.

## Exe metadata and About

`build.rs` embeds the icon and a version resource (product name, description,
version from `Cargo.toml`, and `Build <commit>` as the comment) in Windows
builds. With the GNU toolchain it runs `windres` itself, because
`winresource`'s call breaks on paths that contain spaces; MSVC builds use
`winresource`. If no resource compiler is found, the build prints a warning
and continues. The build script also sets `GC_BUILD_HASH`, and it reruns
only when the checked-out commit changes.

Help > About shows the icon, the version, the build commit (with a copy
button), a one-line description, the independence notice, and the licences
of the bundled fonts and icons. The dialog states that the app itself is
released under the MIT licence (item 13).

Help > What's new shows the repository's `CHANGELOG.md`, built into the app:
one collapsible section per version, newest first. On the first start after
an update it opens by itself (the `last_seen_version` setting records the
newest version that has run) and says which version the update came from;
the versions since then start expanded, older ones collapsed. A new user
gets the welcome guide instead, and only has the version recorded. Changelog
entries are written for players: one plain line per change, under Added,
Changed or Fixed.

The app checks for updates only once the player has agreed. A new player
answers with a tickbox on the welcome guide's last step (ticked by default),
which counts when they leave with Start playing, just below it. Anyone else,
including a player who left the guide another way, is asked once in a
small window at the bottom right ("Check once a day" or "Don't check").
Preferences > General > Updates changes the answer, and Restore defaults
keeps it. The daily check runs at startup on its own thread and stays quiet
unless it finds a newer version, which a window at the bottom right offers:
View release (opens the release page in the browser), Skip this version (not
offered again by the daily check) or Later. Help > Check for updates always
reports: the offer, a toast that this is the latest version, or a toast that
github.com could not be reached. Nothing is ever downloaded or installed.
These are windows rather than toasts, because toasts take no pointer input.

## Game library

The home screen (item 30) is a set of cards on `surface`, with the selected
card on `raised`. Until a card has a thumbnail or box art, its picture area is
the `lcd` colour with the cartridge's header title, so the area reads as part of
the game. The title sits below the picture, and the status icons follow it: the
check icon for the compatibility list is `ok`, and the colour-pack icon is
`accent`. The favourite star is in the card's top-right corner: `accent` when
set, and a translucent dark star when not. The list view uses the same icons in
its rows. Search, sort, the filters and the grid/list choice are normal widgets
in a wrapped toolbar, with the folder and Rescan on a row below.

## Follow-ups for later items

- Item 29 (done): the developer windows are behind Developer mode. Audit
  their data colours on the light theme (the memory viewer's cyan hex text
  and the heatmap are the obvious cases).
- Item 30 (done): the colour-pack icon uses `accent`, which the rules above
  reserve for focus, selection and the primary action. Decide whether it
  should be `text_weak` or `lcd`.
- Item 31 (done): the device frame (Preferences > Video > Device frame) uses fixed charcoal
  shell colours rather than theme tokens, so it looks the same in both themes.
  The LCD-grid and ghosting effects belong to the output stage, not the theme.
- Item 33 (done): toasts use `surface` with a 3 px left bar in `ok`, `warn` or
  `error`, plus the matching icon. Tooltips with shortcuts are not yet on the
  graphics and memory viewers' controls, or on the game library's buttons.
- Item 34 (done): the Theme choice is only in Preferences > General, so the
  theme is found in one place. Preferences has its own look to check in both
  themes (its pages, search box and Restore defaults buttons).
- Reference screenshots: capture the main window, the game library,
  Preferences and About in both themes. No UI screenshot tooling exists yet,
  so this is still open.
