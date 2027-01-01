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

- Game library: "Get homebrew games" also downloads COMpete Against Everyone!,
  a quiz game for one player or two over a link cable.

### Changed

- Linux: sound goes to PipeWire when its ALSA plugin is installed, even if
  ALSA's default device is set to something else.

### Fixed

- Linux: sound plays in stereo. It played in mono on devices that offer both,
  so Stereo width did nothing.

## 0.2.10 - 2027-01-01

### Added

- No BIOS files are needed any more: COMplete comes with its own open BIOS and
  uses it until you choose your console's. If you already chose BIOS files,
  nothing changes. File > BIOS > Use the open BIOS switches to it.

### Changed

- The BIOS no longer asks "DATA FOUND.. PRESS A TO KEEP" when the app starts
  or on Reset: your high scores and phone book are kept without asking (it
  still asks while consoles are linked). To be asked again, tick Preferences >
  General > Ask to keep saved data at power-on; to clear them, then choose
  Emulation > Reset and press B.
- Preferences > Enhancements > Disable BIOS auto power-off, on by default, now
  works with the open BIOS too.
- Save states load only with the BIOS they were made with. Saving to a slot
  that holds one made with another BIOS now keeps the old one too.
- When the console is switched off, the black screen now says which key
  switches it on.
- The game now waits while the welcome guide is open, except in network link
  play.

### Fixed

- With Patch files set to Ask first, allowing a patch no longer loses "Boot
  straight into the game" or Emulation > Boot into game.

## 0.2.9 - 2026-12-31

### Added

- Game library: "Get homebrew games" downloads Ants vs Marbles, COMdemned,
  COMplete FPS and Lowtide into your games folder, with the colour packs for
  Ants vs Marbles and Lowtide. Press it again later for new games and new
  versions.
- Duke Nukem 3D: a "Smoother play" patch, on by default. Fights no longer
  slow down while sounds play, the pauses when Duke is hit, changes weapon
  or opens a door are much shorter, and far fewer quick button taps are
  missed. Save states made before this need the patch switched off.

### Changed

- Most games take at least a fifth less processor time to run, and Batman and
  Robin over a third less.
- Loading a save state still puts back the high scores, phone book and
  calendar of every game. If that would replace newer ones, they are now
  copied to the `battery-ram-copies` folder first, which keeps up to 100
  copies.

### Fixed

- The app now says so when it cannot save high scores and the phone book;
  before, they could be lost without a word. A power cut while they are being
  saved is also less likely to lose them.
- Save states and rewind no longer fail with "Mixed with music" on when a state
  is made during very loud sound.
- Link play over the network no longer waits for ever when the other player's
  game stops answering: the window says so after a few seconds, and the link
  ends after a minute. Pausing does not end the link, unless the other player
  has 0.2.8 or earlier and stays paused for a minute.
- Hosting link play: something else connecting to the port no longer takes the
  other player's place.
- A cartridge opened while the app is already running is no longer, very
  rarely, ignored.

## 0.2.8 - 2026-12-28

### Changed

- Games take about a quarter less processor time to run, which helps most in
  the high-refresh patches and when fast-forwarding.
- Showing the game's picture and saving states (including the ones kept for
  rewind) take much less processor time.
- Colour packs take less than half the processor time to colour the picture.

### Fixed

- Game library: two copies of the same cartridge no longer show red "use of
  widget ID" warnings, and clicking one no longer selects both.

## 0.2.7 - 2026-12-28

### Added

- Fast-forward: hold the backtick key (above Tab) or a controller's right
  trigger, or tick Emulation > Fast-forward. It runs at 2×, 3×, 4× or 8×,
  without sound.
- Slow motion (F1 or a controller's left trigger), at half or quarter speed.
- Frame advance (F12): pauses, then runs one frame at each press.

### Changed

- The backtick key, F1 and F12 can no longer be bound to console buttons. If
  your keyboard controls used one of them, all the keys go back to their
  defaults; set them again in Input > Controls.
- With the original BIOS, the console no longer switches itself off when left
  idle. To have it do so as the real one does, untick Preferences >
  Enhancements > Disable BIOS auto power-off.

### Fixed

- Disable BIOS auto power-off now also works in homebrew games that count
  idle time themselves, which went to a black screen after a few minutes.

## 0.2.6 - 2026-12-25

### Added

- Link play: Play here (formerly Play both here) can link three or four
  consoles in one window, a controller each, for homebrew made for a ring
  of link cables. Retail games still link two.
- Keyboard typing works in the COMplete open BIOS: your name in Settings, the
  Terminal, Board posts and the Calculator.
- Preferences > General > Startup: Boot straight into the game starts the
  slot 1 cartridge at every power-on, without the BIOS intro and menu.
- A download for the Raspberry Pi 4 and 5 (linux-arm64), for 64-bit
  Raspberry Pi OS 12 or later. It should run on other 64-bit ARM Linux too.
  It has not yet been tried on a real Raspberry Pi.

### Changed

- Boot into game, and starting a game from the library, is several times
  quicker with the original BIOS and the COMplete open BIOS: the BIOS leaves
  out its intro and launches the cartridge as soon as it has started up.
- Games need less processor time, about a third less with Enhanced sound. The
  sound itself is unchanged.

### Fixed

- Batman and Robin 60 fps patch: the title, the menus and the three
  crosshair stages no longer run too fast. The patch now speeds the CPU up
  only in the side-scrolling stages, which run at 60 fps through the whole
  game, as Batman or as Robin.
- Video > LCD effects > Pixel grid draws dark lines between the pixels, like
  the gaps on the real LCD, instead of light ones.
- Fighters MegaMix: the round clock no longer runs about 13% fast during busy
  fights. The new "Round timer at hardware speed" patch, on by default, slows
  it as the console does.

## 0.2.5 - 2026-12-19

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
- Fighters MegaMix patches "Music and sounds together" (experimental) and
  "Bring the music back after a sound": the music no longer stops for every
  hit and voice, and sounds no longer cut each other off.
- Mortal Kombat Trilogy patch "Let cut-off sounds finish" (experimental):
  sounds no longer cut each other off, and the announcer's "Finish him/her"
  and round-won lines come on the knockout hit, not after it.

### Changed

- Duke Nukem 3D's "Keep music playing under voices and effects" patch is now
  "Music and sounds together": sounds also no longer cut each other off, and
  one effect the game skipped while another sound played is heard. Save
  states made with the old version of this patch on will not load.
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
