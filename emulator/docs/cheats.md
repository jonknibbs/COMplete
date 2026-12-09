# Cheats

This document describes how cheats work in COMplete, lists the built-in cheats
and how each was found, and explains how to add a new one. The user-facing
summary (menu, file location, file format) is in the README's **Cheats**
section.

## Overview of the multi-byte cheats change

The change that added multi-byte cheats and twelve new built-in cheats made the
following changes:

| Area | Change |
|---|---|
| Core (`gc-core/src/cheats.rs`) | `Cheat::value: u8` became `Cheat::bytes: Vec<u8>`. A cheat freezes 1 to 16 consecutive bytes from its address. `Cheat::writes()` lists each address and byte, and returns `None` when the bytes are empty, overflow the address space, or leave on-chip RAM (`0080`–`03FF`) or extended RAM (`E000`–`FFFF`). |
| Core (`System::set_cheats`) | Validates every cheat through `writes()` and rejects two enabled cheats that freeze the same byte of the same cartridge, including partial overlaps. On error the active cheats are unchanged. Each cheat expands to one freeze per byte. |
| Core tests | The system's cheat tests moved from `system.rs` to `system/tests/cheats.rs`. |
| Host (`gc-host/src/cheats.rs`) | The file format's value field takes 2 to 32 hex digits (1 to 16 bytes). `value_text()` formats a cheat's bytes for display. `load_file_with_builtin()` reads a capped cheats file and merges it with the built-in list; the desktop and the CLI share it. Twelve new built-in cheats (below). |
| CLI | `--cheats-file FILE` adds definitions from a file to the built-in ones, so a candidate address can be tried without rebuilding. `--cheat` now works with `--fixture`, and a scenario or fixture built on another fixture may add `cheats`: cheats are not saved in states, so they are turned on again after the state loads. An id named twice is enabled once. |
| CLI (`ram-trace`) | Accepts extended RAM addresses (`E000`–`FFFF`) as well as on-chip RAM, and `--vblank` records a row every vblank instead of at each display-page flip, for games that draw to one page. |
| Desktop | The cheat tooltip shows all of a cheat's bytes. |
| Scenarios | One per new cheat: `*-no-damage` and `*-infinite-lives` in `tests/scenarios/`. |

## How cheats are applied

A `Cheat` names a cartridge by the CRC32 and size of its unpatched file, a RAM
address and the bytes to hold there. `System::set_cheats` turns the enabled
cheats into freezes, which share one list with the auto power-off override.

Before each CPU step whose PC is mapped to the matching cartridge, the system
writes the frozen bytes back. So:

- A cheat holds while the game's own code runs, including single-stepping.
- It does not run while BIOS or RAM code runs, so a value may change inside a
  BIOS call before the next cartridge instruction restores it.
- It follows the cartridge, not the slot: ejecting the cartridge stops it, and
  it survives resets and state loads.
- A cheat applies to every game on its cartridge. This matters on
  multi-game carts such as Williams Arcade Classics.

Cheats are a run-time setting, not part of the machine state: save states do
not record them, and they start disabled each time the desktop app opens.

## Built-in cheats

All are in `BUILTIN` in `gc-host/src/cheats.rs`. Each was checked on the exact
cartridge image named by its CRC32: without the cheat the player loses health
or a life by the frame shown; with it they do not.

| Id | Address | Value | What it holds | Verified with |
|---|---|---|---|---|
| `batman-and-robin/no-damage` | `02C0` | `14` | Health, full | Batman fixtures |
| `batman-and-robin/infinite-lives` | `02C1` | `03` | Lives | Batman fixtures |
| `castlevania-sotn/no-damage` | `0273` | `64` | Alucard's HP, 100 | Standing among skeletons: 100 → 34 in 6,000 frames without |
| `duke-nukem-3d/no-damage` | `0208`–`020A` | `00 00 01` | Health as decimal digits (units, tens, hundreds), 100 | Walking forward: dead at about frame 470 without |
| `fighters-megamix/no-damage` | `0233` | `40` | Player 1's health, full (`0234` is the bar, which follows it) | Idle: round lost at about frame 710 without; time over with |
| `mortal-kombat-trilogy/no-damage` | `0272` | `3F` | Player 1's health, full (goes below zero on a knockout) | Idle: round lost at about frame 690 without |
| `lost-world/no-damage` | `0214` | `00` | Damage taken; a life is lost at `64` (100) | Walking right: life lost at about frame 950 without |
| `resident-evil-2/no-damage` | `0238` | `64` | Health, 100 (a zombie bite takes 10) | From the title: dead at about frame 1,143 without |
| `sonic-jam/infinite-lives` | `0210` | `03` | Lives | Waiting out the 10-minute limit: a life lost at about frame 30,000 without |
| `centipede/infinite-lives` | `00D8` | `03` | Lives | Lives go 3 → 0 without |
| `frogger/infinite-lives` | `020B` | `03` | Lives | Lives go 3 → 0 without |
| `williams-arcade-classics/joust-robotron-lives` | `00C6` | `03` | Lives in Joust and Robotron | Per-game play fixtures |
| `williams-arcade-classics/defender-lives` | `00DB` | `03` | Lives in Defender and Defender II | Per-game play fixtures |
| `williams-arcade-classics/sinistar-lives` | `00D5` | `03` | Lives in Sinistar | Per-game play fixtures |

The fighting games' cheats protect player 1 only. On Williams Arcade Classics,
turn on only the cheat for the game being played: the other games' addresses
hold other data.

Carts without a cheat: Henry is a memory game with no health or lives; quiz,
board, casino, word and utility carts are out of scope; Indy 500 has no damage
model found so far.

## Finding a new cheat

1. **Watch the loss happen.** From a gameplay fixture, take a contact sheet while
   the player takes hits: `gc-cli run --fixture F --frames N --sheet x.png
   --every K`. Note the frames where health drops and a life is lost.
2. **Find candidate bytes.** `gc-cli ram-trace --fixture F --addresses 80-3FF
   -o trace.csv` records on-chip RAM at each page flip; add `--vblank` for a
   game that draws to one page, and `E000-FFFF` ranges for extended RAM. Keep
   bytes that hold steady between hits, step at each hit and reset on a new
   life; for lives, bytes that drop by one per death. When several bytes look
   alike, freeze each to an unusual value and watch the HUD.
3. **Try it without rebuilding.** Write the candidate in the file format below
   and run `gc-cli run --fixture F --cheats-file cand.txt --cheat ID ...`. The
   HUD should stay full and the player should survive past the frame they died
   at before.
4. **Ship it.** Add the line to `BUILTIN` with a comment saying what the byte
   is and its full value, add a row to the README table and to the table
   above, and add a scenario (below).

Prefer the single byte the game tests for death. A game that keeps a number in
several bytes (Duke Nukem 3D's decimal digits) takes one multi-byte cheat.

### File format

One cheat per line; `#` starts a comment; numeric fields are hexadecimal
without `0x`:

```text
# id|unpatched CRC32|cartridge size|RAM address|byte values|display name
example/digits|1234ABCD|8000|E200|000001|Example three-digit counter
```

The value is 2 to 32 hex digits: the first byte goes at the address, the next
at the following address, and so on. All the bytes must stay within on-chip RAM
(`0080`–`03FF`) or extended RAM (`E000`–`FFFF`). IDs are letters, digits, `-`,
`_` and `/`, and must be unique; a user file cannot reuse a built-in id. The
file is capped in size, and parse errors name the line.

## Testing

Each cheat has a scenario that starts from a gameplay fixture, enables the
cheat with `cheats = [...]`, plays past the frame where the player died
without it, and checks the frozen address with `ram = [...]` and the frame with
`hash`. The `ram` check passes whenever the cheat is on; the hash is what shows
the player is still alive, and each scenario's description says what happens
without the cheat. Sonic Jam's scenario runs 31,500 frames, so it is marked
`slow` and runs only in fullcheck.

Unit tests cover `Cheat::writes` (`gc-core/src/cheats.rs`), applying, replacing
and rejecting cheats (`gc-core/src/system/tests/cheats.rs`), the parser with
truncated, corrupt and oversized input (`gc-host/src/cheats.rs`), and the
desktop menu (`gc-desktop/src/tests/cart_panel.rs`). The cheats parser is also
a fuzz target.

## Ideas

- Lives for The Lost World (no RAM byte was seen going 2 → 1), armour for Duke
  Nukem 3D, and player 2's health in the fighting games.
- CastleVania's maximum HP may grow with levels; holding 100 still prevents
  death.
- Not yet tested: a `ram-trace --vblank` unit test, and a fixture that adds
  cheats on top of a parent fixture.
