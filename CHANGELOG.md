# Changelog

What changed in each release of COMplete, newest first. The app shows this
under Help > What's new.

Each change that players would notice gets one line under Unreleased in the
pull request that makes it, in plain words, under Added, Changed or Fixed.
Changes to the build, tests or docs alone are left out. At release time,
Unreleased becomes the new version and its date, and a new, empty Unreleased
starts (see "Packaging" in emulator/README.md).

## Unreleased

### Added

- Preferences > Audio > Sound style: Original (the console's own sound),
  Enhanced (the new default: no pops or clicks, no harsh noise on high notes,
  no whine on voices and effects, a little stereo, and sound effects that
  were silent under music, such as Defender's, now heard) or Custom, to choose
  each option. It is in the Audio menu too. New options: Band-limited,
  Smooth samples, Smooth music waves (experimental) and Stereo width. If you
  had changed a sound option before, your choices are kept as Custom.
- Let cut-off samples finish (experimental, in the Custom sound style): a
  voice or effect that a new sound cuts off mid-word plays on under it.
- "Let cut-off sounds finish" patches (experimental) for Duke Nukem 3D,
  Fighters MegaMix and Mortal Kombat Trilogy: sounds no longer cut each
  other off. In Mortal Kombat Trilogy the announcer's "Finish him/her" and
  round-won lines now come on the knockout hit, not after it.

### Changed

- Audio > Output > Speaker now sounds like a real console's speaker, measured
  from recordings of one, instead of an estimate.

### Fixed

- Digitised speech no longer pops between words (the "game.com" voice at
  power-on, for example) in the Enhanced sound style.
- No more crackle in the sound at high emulation speeds (8x, for example).

## 0.2.4 - 2026-12-19

### Added

- Help > What's new shows this list of changes, and opens once by itself
  after an update.
- Check for updates: once a day if you agree (the app asks first), or any
  time from Help > Check for updates. A newer version is offered with a link
  to its release page; nothing is downloaded or installed.

## 0.2.3 - 2026-12-18

### Added

- Video > Frame pacing: Sync to display (on by default) keeps scrolling
  smooth on 60, 120 and 240 Hz screens, and optional frame blending.
- Duke Nukem 3D: fire by touching the screen (left, ahead or right), on by
  default.
- Duke Nukem 3D: an experimental automap patch, off by default.
- Duke Nukem 3D: optional patches so voices are not cut off and the music
  keeps playing during sound effects.
- Sound: an option to mix recorded sound with music, and Smooth note edges,
  which removes the faint pop between music notes.

### Fixed

- Duke Nukem 3D: the weapon, ammo and health text no longer flickers.

## 0.2.2 - 2026-12-17

### Fixed

- Jeopardy! two-player link play connects instead of stopping with LINKAGE
  ERROR.
- Monopoly: two linked consoles that choose COMPETE.COM together connect.
- Link play: Play both here starts the two consoles slightly apart, as two
  real consoles would be.

### Changed

- Each download comes with a SHA256SUMS file and a build provenance record,
  so you can check it is the build the project made.

## 0.2.1 - 2026-12-16

### Changed

- Recommended CPU speeds for each game that runs well overclocked.
- Better sampled sound in the quiz, board and casino games.

## 0.2.0 - 2026-12-11

### Added

- Link play: two consoles joined by an emulated Compete.com cable, over the
  network or side by side in one window (Play both here).
- 12 new built-in cheats, including no damage in Duke Nukem 3D, Resident
  Evil 2 and The Lost World, and infinite lives in Sonic Jam, Centipede and
  Frogger. Cheats can now change values longer than one byte.
- Downloads for Linux and macOS.

## 0.1.0 - 2026-12-08

The first public build (a pre-release).

### Added

- Emulation of the console's CPU, graphics, timers, sound and screen,
  checked against MAME and footage of real hardware.
- Save states and battery saves.
- Overclocking and high refresh modes, with enhancements for some games.
- Colour pack support for a colourised picture.
- Link-port emulation, including the Internet cartridge's modem.
- Debugging tools: CPU profiler, memory viewer and graphics viewer.
