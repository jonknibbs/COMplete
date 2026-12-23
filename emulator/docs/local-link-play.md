# Two to four consoles in one desktop window

Status: built for two consoles (branch `feature/local-link-play`), then for three or four in a
ring (branch `feature/link-ring`, 2026-12-21; section 3.7). Follows `link-play-research.md`, whose
steps 1-4 are done: the in-process cable (`gc_host::link::cable`), `gc-cli link`, the network
link and lockstep.

Goal: play a link game on one PC without a second emulator: Tools > Link play gets a third
choice beside Host and Join, **Play here** (first called Play both here), which starts one to
three more consoles joined to the first by the in-process cable. Each player has their own
screen and controller. Below, A is the first console and B the second; C and D, with three or
four, follow B's rules.

## 1. What it reuses

The in-process cable (`gc_host::link::cable`) and the CLI's two-console stepper, which moved to
`gc_host::link::clock` so the CLI and the desktop run the same code. Lockstep over the network
already gives exactly the cable's result (link-play-research 5.2), so the local link behaves as
a cable does in `gc-cli link`.

## 2. Speed

Measured on this PC, `gc-cli link --fixture fighters-megamix-mode --frames 1800 --delay-ms 6`
(no sheet), 30 s of game time:

| Slice (cycles) | Wall time | Speed |
|---|---|---|
| 512 | 6.4 s | 4.7x real time |
| 2048 | 5.3 s | 5.7x |
| 8192 | 5.1 s | 5.9x |

So the 512-cycle slice costs about 20% over running the two consoles unsliced, and the pair
runs comfortably at full speed with room for presentation, colour packs and fast-forward
(about 2x at most). In one process there is no network, so the cable delay can be as short as
one slice: the default can be 1 ms or less, well inside every game's tolerance (section 4.1
of the research; Fighters MegaMix needs 6 ms or less).

## 3. Design (as built)

### 3.1 Where it lives

- `gc_host::link::clock::LinkClock`: the stepper moved from the CLI. `run_frame(&mut [a, b], exchange)`
  runs both (or every console of a ring) to A's next vblank, exchanging every slice; B's frames end at their own vblank, out
  of phase with A. `gc-cli link` uses it, with output and wire logs unchanged.
- `gc_core::System::twin`: a second console identical to the first (BIOS, carts with their
  patches, enhancements, host settings and machine state; not cheats, breakpoints or the
  colour pack, which `gc_host::colour_pack::install` copies).
- `gc-desktop/src/local_link.rs`: `LocalLink` holds the other consoles (each a `Guest`: its
  machine, input, presenter and texture), the clock, the cable (delay 0: each event arrives at
  the next exchange, 512 cycles or about 0.09 ms later), and who has the keyboard. It is the `Connection::Local` variant in
  `link_play_window.rs`, so `DesktopApp` has no new field. `emulate_frame` already asks
  `link_play.run_frame(system)` first; for a local link that call steps both consoles.
- Unplug in the Link play window, or closing it, drops the other consoles.

### 3.2 Console B

- **Start**: Play here makes B a twin of A as it is now, so both are at the same menu.
  Start it at the game's title or link menu. B then runs `clock::PHASE` cycles (about 0.4
  frame) ahead before the cable is plugged in, as `gc-cli link --phase` does by default:
  two real consoles never share a frame phase. Without it, two pads pressing search on the
  same frame made both MKT consoles claim the same role, with mirrored fighter-select
  screens and no fight (link-play-research 4.1, "Role races"); with it they connect and
  fight in sync.
- **Cart, BIOS, patches**: A's (Monopoly's `monopoly/compete-menu` patch comes along).
  Cheats are A's only.
- **Battery RAM**: B starts with A's and does not save it.
- **A reset, state load or rewind of A**: the cable is plugged in afresh (as if pulled out
  and back in); B carries on. Whether the game survives that is up to the game. Stepping A
  in the debugger does the same, since B does not step with it.
- **A new cartridge or BIOS in A** (insert, eject, a BIOS change): B is unplugged, since it
  would still be running the old game.
- **Settings changed after the start** (CPU speed, DMA timing, LCD pens, colour pack on or
  off) reach A only; B keeps those it was copied with. Unplug and Play here again to
  copy them.

### 3.3 Screens

Side by side in the main window (chosen 2026-12-09): A on the left, B on the right, each in
half the screen area, with the same scaling, device frame, pixel grid, picture adjustment and
filter. `ui::ScreenStyle` places and paints both screens. Overlays (pause, touch grid, pad
cursor) are drawn on A only.

### 3.4 Input

- **Selected screen**: clicking a screen selects it and an outline marks it. The keyboard
  plays the selected console. The click is also a touch on that console's screen, as any
  click on a screen is; in a game driven by the stylus, click somewhere harmless.
- **Controllers**: the first connected pad plays A, the second B, and so on; pads past the
  last console play the last one, so with two consoles every pad after the first plays B
  (`Gamepads::buttons_per_player`, `LocalLink::route_buttons`). Only the first pad moves and taps the stylus cursor,
  on A's screen. Without a local link all pads play A, as before.
- **Stylus**: the mouse touches B's screen by the same rule as A's (`stylus::press_blocked`:
  the press began on that screen, not on a window or menu over it).

### 3.5 Sound

There is one audio output, and it plays A. B's samples are dropped each frame.

### 3.6 What waits for later

- A cart picker for B, for games that need a different cart in each console.
- Sound from B, or both mixed.
- B's battery RAM in its own file.
- Pair save states (both machines and the cable's in-flight events), which would also allow
  link fixtures in the desktop.
- A split keyboard (two key sets).
- A second-window layout for B.
- Debugger and tool windows show A only.
- Settings changed after the start passed on to B (3.2).
- A pad stylus cursor for B.
- Colour pack provenance copied to B: B starts with none, so a pack-coloured screen that the
  game does not redraw may show uncoloured on B until it does.

### 3.7 Three or four consoles

A number beside Play here picks 2, 3 or 4 consoles. With more than two the cable is a ring
(`link-play-research.md` section 7): each console's output reaches only the next, and the
last's reaches A. Retail games link two only, so this is for homebrew made for a ring, such as
the studio's ring demo (`demo/carts/ring.tgc`).

- **Start**: each console is a twin of A started `clock::PHASE` cycles after the one before,
  so four sit at phases 0, 0.4, 0.8 and 1.2 frames.
- **Screens**: two rows of two, A top left, then B top right, C bottom left and D bottom
  right (`local_link::layout`). With three the bottom right stays empty. The keyboard plays
  the clicked screen, as with two.
- **Everything else** is as for B: silent, battery RAM not saved, settings copied at the
  start, unplugged when A's cartridge or BIOS changes.

## 4. Tests

- `gc-cli link` summaries and the 25,467-line wire log of the Fighters MegaMix run in
  link-play-research 4.2 are byte-identical before and after the move to `LinkClock`.
- `gc_host::link::clock`: linked frames end at A's vblank with B out of phase; rebasing.
- `gc_core::system::twin`: a twin's state equals the original's, and stays equal as both run.
- `local_link`: bytes cross the cable with two to four consoles, each starts `PHASE` cycles
  after the one before, a reset of A replugs, button routing, the layout.
- `link_play_window`: Play here starts the link with the chosen number of consoles, and
  frames run through it until unplugged.
- `tests/link_play.rs`: Play here with four consoles draws four screens.
- Real games, headless (2026-12-16): on the pair clock with a zero-delay cable and B 0.4 frame
  ahead, MKT, Fighters MegaMix, Joust, Scrabble, Jeopardy! and Monopoly (with
  `monopoly/compete-menu`) all work in two consoles. Jeopardy!'s sign-in and Monopoly's first
  turn are also ROM tests on two consoles (`gc-host/tests/link_games.rs`), as is the patch's fix
  for both consoles choosing COMPETE.COM together (link-play-research 4.3). These
  runs used the pair clock headless.
- The desktop window, by hand (by 2026-12-21): real link games play in Play both here.
- MKT through the same pair clock and zero-delay cable (2026-12-16):
  `gc-cli link --fixture mkt-menu --press 10:right:4 --press 40:a:4 --press-a 400:a:4
  --press-b 430:right:4 --press-b 460:a:4 --frames 2000`. Right then A is VS KOMBAT. Both
  connect, pick Reptile and Jade, and fight with matching timers and health. With
  `--phase 0` (B started identical, as before `PHASE`) searches 1-5 frames apart still
  work, but a same-frame search leaves both on fighter select for ever.

## 5. Steps

1. Move the stepper into `gc_host::link::clock`. Done.
2. Add `LocalLink`: console B as a twin, drawn beside A, keyboard to the selected screen,
   per-pad controllers. Done. Headless, six real link games work on the pair clock
   (section 4), and they play by hand in the desktop window.
3. The items in 3.6, as wanted.

## 6. Decisions

1. B's screen: side by side in the main window (user, 2026-12-09).
2. Keyboard: plays the selected screen; split keyboard later if wanted.
3. Three or four consoles: a 2x2 grid in the main window, controller n for console n (2026-12-21).

## Alternative considered: a second desktop process

Tools > Link play could instead start a second `gc-desktop` and join it over localhost in
lockstep, which already works. It was rejected for these reasons:

- Both processes would read every controller, because gilrs sees every pad in each process.
- Both would write the same settings and battery files.
- Pausing, closing and crashes would have to be coordinated across processes.
- It saves little code, because the cable and stepper already exist in-process.
