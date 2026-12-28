# Duke Nukem 3D ROM design notes: input, map data, pacing and sound

These notes describe the Game.com *Duke Nukem 3D* cartridge as observed in this
emulator, to plan two emulator-side enhancements the user asked for: aiming by
touchscreen (left / ahead / right thirds of the screen) and a HUD automap. They
also cover the main loop and pacing. They are a reverse-engineered working
model, not recovered source. Addresses, banks and bytes are hexadecimal. Where
a role is inferred rather than shown, it says so.

The [Sound driver](#sound-driver) section covers the sound driver: why the
music stops while sound effects play, why a voice clip is cut off when an
effect fires, and the three sound patches.

## Summary

- **Fire buttons**: A fires **ahead**, B fires **right**, C fires **left**
  (seen on screen: the pistol swings right for B, left for C). D cycles the
  weapon; D held with Up at a door opens it. Up/Down step forward/back, Left/Right
  **strafe** one lane sideways. There is no turning: Duke always faces along
  the current corridor or room.
- **Input state**: the game reads raw buttons through BIOS services `7A`
  (scan keys) and `7B` (read buttons) on every main-loop pass (about 13 per
  vblank) in `21:6057`, and packs them into **`$CD`**: bit 0 Up, 1 Down, 2 Left,
  3 Right, 4 A, 5 B, 6 C, 7 D. Fire is level-triggered: holding A/B/C fires
  again as soon as the previous shot's animation ends (about every 13
  vblanks). Fire is only sampled at the player update (about 9 per second at
  idle), so a press shorter than about 8 vblanks can be missed.
- **Touch**: gameplay ignores the stylus. Taps reach the game as BIOS events
  (`row * 13 + column + 1`) in `$CC`, which gameplay drops. Mapping touches to
  A/B/C in the emulator is therefore safe, and needs no ROM change.
- **Mode byte `$BE`**: `03` = gameplay. `01` title, `02` menus and episode
  intro, `84` door/corridor transition, `05` exit dialog (Menu), `06` death,
  `07` paused, `08` sound toggle.
- **Position**: level `$C0` (episode in the high nibble, level in the low:
  `11`, `21`, `31`), segment `$C2`, lane `$C4` (1..`$C3`), depth `$C6`
  (0..`$C5`-1). There is no heading byte; heading is implied by the segment.
- **Map data**: each level is a **graph of segments** (rooms that are W lanes
  wide and L steps deep, and 1-lane corridors), stored in ROM bank `27` (file
  `04E000`), read through `21:60F7`. 15 level tables, 325 segments, 18 bytes
  each. Only the current segment's record is copied to RAM (`$C3`-`$CB`,
  `0212`-`021B`). The game has no map screen (Menu is only an exit dialog).
- **Pacing**: the loop busy-polls (0% halted), draws in place with no page
  flip, and is paced by 1-unit BIOS software timers. Overclocking does not
  speed it up (4x: 177 draws per 600 vblanks against 175 at 1x). With
  `--dma-timing` it falls short at 1x, badly in a fight (about 12 updates a
  second instead of 20, because the sample player takes half the CPU); each
  hit, door step and weapon change stops the game for 6 timer units, and a
  quick button press can fall between two reads. The
  `duke-nukem-3d/performance` patch (on by default) deals with all three;
  see [The performance patch](#the-performance-patch).

Sound driver (details in [Sound driver](#sound-driver)):

- **Requests.** Gameplay code asks for a sound with `r1 = ID` and
  `call 20:50FE` (plain start) or `call 20:50FA` (start with an anti-pop DAC
  ramp). Both look up a 27-entry table of 24-bit pointers at cart `0x4CC71`,
  call BIOS service `33` (play_sample) to load the streamer state, then start
  the cart's own Timer1 streamer (`20:494E`, handler `20:4811`). Each sample
  is 4-bit ADPCM at 8 kHz, one at a time.
- **No priority.** Neither the cart nor service `33` checks what is already
  playing. Service `33` (`k05:435F`) stops a busy sample (`k02:2398`) and
  overwrites the streamer registers. The one exception is a single call site
  (`21:67EE`) that plays ID `03` only when nothing is playing. In the level 1
  fixture, the episode's 4.45 s opening voice line (ID `11`), which is still
  playing at the fixture's first frame, is cut off by the first pistol shot
  (ID `0A`).
- **The music pauses; it does not just go quiet.** The sequencer tick
  (`20:4A40`) is skipped while `$A8` bit 0 (sample busy) is set
  (`20:493E bbs $A8,#0`). Note pointers and duration counters freeze for the
  length of every sample, then resume where they stopped. With frequent
  gunfire the music stalled about 90% of the time.
- **The silence is on purpose.** At sample start the cart writes
  `SGC = 88` (master + DAC, tone channels off: `20:4999`/`20:49C0`), because on
  this hardware the DAC is only heard in that mode. `49FD`, which writes
  `SGC` too, is in the **end-of-sample** routine, and there it *fails* to switch the music
  back on because of a game bug (`bset r0` instead of `bset r1`, `20:49F6`
  and `20:49FB`). After every sample the tone channels stay muted until each
  channel's next note-on.
- **Patches** (exact bytes in [Patch candidates](#patch-candidates)). All
  three are built in, off by default, and can be switched on under the
  cartridge's patches: `duke-nukem-3d/voice-priority`,
  `duke-nukem-3d/music-resume` and `duke-nukem-3d/music-under-samples`
  ("Music and sounds together", experimental; it carries the music-resume
  edits and patch 4's edit, and turns on the `music-and-samples`
  enhancement, which mixes the samples with the music and lets cut-off
  ones finish). The `duke-level1-sound` fixture and the
  `duke-nukem-3d-sound-patches` scenario cover them, and the ROM test
  `duke_music_plays_under_the_opening_voice` checks that music and voice are
  both heard.
  1. A **voice-priority gate** (`20:5104` hook plus 32 bytes of stub and a
     32-byte priority table in free ROM at `20:5153`, priority byte in unused
     RAM `$01AE`). It runs on real hardware. Tested: the opening line now
     plays to the end (frame 4288) while ten effect requests are dropped.
  2. A two-byte **bug fix** at `20:49F6`/`20:49FB` that restores the tone
     channels when a sample ends. It runs on real hardware, and the
     tone-muted vblanks after samples fell from 32 to 9 in the test run.
  3. **Music under samples**: 3 edits that keep the sequencer running and stop
     the start routine from clearing the tone bits. These need the
     `music-and-samples` audio hook: on real hardware, or in the emulator
     without the hook, they would mute every sample whose start overlaps a note.

## Identity

| Property | Value |
|---|---|
| File | `Duke Nukem 3D (1997) (71-712).tgc` (not included) |
| Size | 2,097,152 bytes |
| CRC32 | `884568D1` |
| Header | file `040000`, title `DUKENUKEM`, id `1B2B`, entry `20:4020` |
| Existing patch | `duke-nukem-3d/no-flicker` (display hold on `20:4389`); `gc-cli patches` lists the others |
| Existing cheat | `duke-nukem-3d/no-damage` (health digits `0208`-`020A`) |
| Fixtures | `duke-title`, `duke-level1` (L.A. Meltdown), `duke-level1-stock` (the unpatched game), `duke-level1-dma`, `duke-lunar-apocalypse`, `duke-shrapnel-city` |
| BIOS | external `E235A589`; sample step table at kernel `0x56D4` (CPU `36D4`) |

Banks: `20` sits at CPU `4000`; `MMU3` (`6000`) is usually `21`, and is switched
to `22`/`23` for some calls; map data is read with `MMU4` = `27` at `8000`. File
offset = `bank * 2000 + (pc - window)`, so `21:6057` is file `042057`, which
`profile` prints as `cart1:042057`.

## Main loop and modes

`20:407C` is the main loop: `jmp @$4087($BE & 1F * 2)`. Each pass runs one
mode handler and comes back to `407C`.

| `$BE` | Handler | Role (how identified) |
|---|---|---|
| `00` | `20:4099` | Start-up, sets mode 1 |
| `01` | `20:40AB` | Title and intro (from power-on, `$BE`=01 at frame 2439) |
| `02` | `20:40F0` → `23:6003` | Menus, skill and episode select, episode intro (`02` from frame 2601 to 4023) |
| `03` | `20:4177` | **Gameplay** (fixtures start here) |
| `04` (`84`) | `20:42CD` | Door / corridor-end / level-end transition (`84` during each door in the walk traces) |
| `05` | `20:4326` | "Do you want to Exit?" dialog (Menu key, event `87`) |
| `06` | `20:4354` | Death (health digits all zero, `20:4282`-`42A2`) |
| `07` | `20:435D` | Paused (Pause key, event `8A`) |
| `08` | `20:4380` | Sound on/off screen (Sound key, event `89`) |

Modes 5, 7 and 8 save the gameplay mode in `$D0` and return to it. For an
overlay or input remap, **gameplay is `$BE == 03`**; `84` is a short transition
that can be treated as gameplay for the map (position is already the new
segment's) but not for fire.

### Gameplay pass (`20:4177`)

```text
4188: call $5074 ; call 21:6057      ; read buttons into $CD/$CE, get event into $CC
4191: cmp $CC,#A0 ; jmp ugt,$434F    ; codes above A0: leave the cart
419A: cmp $CC,$D1 ; br z,$41A9       ; our 1-unit software timer expired
41A9: call 21:6201 (restart timer) ; inc $DA ; call 22:60D0, 22:6A54  ; enemies, per tick
41EA: cmp $DA,#4 ; br ule,$4254      ; player update only every fifth tick
41EF: $DA=0 ; ... movement (Up 21:6621, Down 21:6718, Left 21:67A8, Right 21:67F9)
422E: call 21:7050                   ; fire / weapon switch
4269: call $4389 when $BF bit 7      ; redraw (the no-flicker hold's routine)
```

With the pistol, `41D4`-`41E8` also runs the fire check (only) at `$DA` = 2,
so the pistol responds a little sooner than other weapons.

`21:6201` starts BIOS software timer service `31` for 1 unit and keeps its
event code (`90 + slot`) in `$D1`. Events from `get_event` (service `2F`) land
in `$CC`. `21:60DB` maps system keys `87`-`8A` to the dialogs above. Every
other event (taps, `A0` "sample finished" from the speech player) is
dropped.

## Input

### How buttons are read (`21:6057`)

```text
6057: movw rr0,#$0020 ; call $472B   ; service 7A, scan keys
605F: call $4731                     ; service 7B, read buttons -> r0, r1
6064: movw rr0,#$0040 ; call $472B
606C: $CD = r0 & 0F ; $CD.4 = r0.7 ; $CE = (r0 >> 4) & 7 ; $CD.5-6 = r1.0-1
6088: call $4731                     ; second read
608B: $CE.3 = r0.0 ; $CD.7 = r0.1
6097: r0=1 ; call $459F (service 30) ; call $4599 (service 2F) ; $CC = event
```

`$CD` is rewritten on every pass (about 13 per vblank at 1x), so it always
holds the buttons as they are now. Verified by pressing one button at a time
from `duke-level1`:

| Button | `$CD` |
|---|---|
| Up / Down / Left / Right | `01` / `02` / `04` / `08` |
| A / B / C / D | `10` / `20` / `40` / `80` |

`$CF` debounces D: `21:60BD` clears `$CD` bit 7 after one update, so D acts
once per press (weapon switch). `$CE` holds raw high bits but is reused as
scratch by the fire code; don't read it as input.

### Fire (`21:7050`)

```text
7050: r3 = $CD & F0 ; br z,ret       ; no A-D
705B: bbs r3.3 (D) -> 70BF           ; weapon cycle ($C8 bits 4-5), skips empty weapons
705E: A -> r3=0 ; C -> r3=2 ; else (B) r3=1
706E: if $C8 & 0F != 0 -> ret        ; previous shot still animating
707C: $CE = ($C8 & 30) | table[704C + r3]   ; 704C: 01 81 41
7091..: weapon 1/2/3 ammo check (21:7282 / 729D / 72BC on 020B-0211), sound 50FE
709B: $C8 = $CE ; $BF bit 7 (redraw)
```

So **`$C8`** is the shot state: bits 4-5 the weapon (`10` pistol at the
start), bits 6-7 the direction (`00` ahead/A, `80` right/B, `40` left/C, `C0`
reload), and the low nibble the animation phase (1→2→3→0 over about 13
vblanks). Holding A from `duke-level1`: `$C8` went `12, 13, 10` every 13
vblanks, then `D1`-`D5` (a reload of about 50 vblanks) after six shots (`$D7`
counts them). The ammo digits at `020B`-`020D` fell from 48 to 42.

The directions were confirmed on a contact sheet: after B the pistol is drawn
turned to the right; after C, to the left; after A, straight up the middle.

Sampling: a 5-vblank press of A at fixture frame 2 or 5 fired; the same press
at frame 10 or 40 did not (`$C8` stayed `10`), because no player update fell
inside the press. Player updates came about every 7 vblanks idle (87 per 600
vblanks) and are slower while enemies or doors animate.

### Touch

During gameplay the game never reads the touch grid directly. The BIOS still
queues a tap as an event, `row * 13 + column + 1` in the 13x10 grid (a tap at
(100,60) gave `2E`; at (20,20), `0F`), which `$CC` receives and the gameplay pass
ignores (it is not `$D1`, not `87`-`8A`, and not above `A0`). Buttons and the
stylus are separate in `gc-core` (`bus/input.rs`), so an emulator remap can set
A/B/C while it drops or passes the touch.

## Position and map data

### RAM

| Address | Meaning | Evidence |
|---|---|---|
| `$C0` | Level: episode high nibble, level low (`11` L.A. Meltdown, `21` Lunar Apocalypse, `31` Shrapnel City) | The three fixtures; `21:60F7` indexes the level table with it |
| `$C1` | Segment's room tag from the record (high nibble room number, low nibble part) | Loaded by `21:6148` |
| `$C2` | Current segment index in the level | Walk trace: `00` → `01` → `02` → `03` through doors |
| `$C3` | Segment width in lanes (1 = corridor) | Record byte 0 |
| `$C4` | Lane, 1..`$C3`, left to right | Left/Right change it by 1 |
| `$C5` | Segment length in steps | Record byte 1 |
| `$C6` | Depth, 0 at the entry wall, `$C5`-1 at the far wall | Up/Down change it by 1 |
| `$C7` | Segment flags (record byte 2), see below | |
| `$C9`-`$CB` | Far-wall doors 0-2: lane in bits 0-4, `60` door frame (inferred), `80` locked (needs a key in `$DB`) | `21:66A6`, `21:688B` |
| `0212`-`0214` | Target segment of doors 0-2 (`FE` = level exit, `FF` none) | `21:6153` |
| `0217`-`0219` | Lane you arrive at in the target | `$C4` after each door matched these |
| `0215`/`0216` | Segment behind (from lane 1 / lane `$C3` when stepping back from depth 0) | `21:6745`-`6767` |
| `021B` | Door type (`0A` = can't be opened with D+Up); `FF` in corridors | `21:684B`, `21:6672` |
| `$D8` | Object-list id for the segment (rooms `00`-`0F`, corridors `10`+) | `22:7000` |
| `0370`... | Opened-door list, 3-byte entries (level, segment, door byte) | `21:6184`, `21:61C6` |
| `$BE` | Mode (above); `$BF` per-mode flags (bit 7 redraw, bit 4 door, bit 3 level end, bit 5 corridor turn) | |
| `0208`-`020A` | Health digits (units, tens, hundreds) | cheat |

**Heading**: there is none. `$D6`, which looked like a candidate, is scratch
(written about 2,000 times a second by `21:6CC7`, `21:6493`, `21:69F5`). The view
always looks along the segment from depth 0 to the far wall, so an overlay
gets heading from its own layout of each segment.

Walk from `duke-level1` with no damage (strafe right six times, Up, D+Up at
the door, shoot while walking), `$C2 $C3 $C4 $C5 $C6`:

```text
vblank   1: 00 0B 02 09 00     start: room 0, 11 lanes x 9 steps, lane 2
vblank 136: 00 0B 08 09 00     after six Right presses
vblank 254: 00 0B 08 09 08     at the far wall, door 0 is lane 8 ($C9=68)
vblank 301: $BE=84             D+Up: door transition
vblank 367: 01 0E 07 0C 00     room 1 (14 x 12), arrived at lane 7 (= 0217)
-- second run, from a state saved at room 1's far wall after shooting the enemies --
vblank 133: 01 0E 01 0C 0B     strafed to lane 1, door 0 ($C9=61) -> segment 2
vblank 297: 02 01 01 06 00     corridor, 1 x 6, flags 10
vblank 627: 03 01 01 04 00     corridor end turned into segment 3 (flags 04)
```

### ROM layout (bank `27`, file `04E000`, CPU `8000`)

`21:60F7` maps `MMU4` = `27` and computes:

```text
index   = (($C0 >> 4) - 1) * 5 + ($C0 & 0F) - 1
table   = word_be(8000 + 2 * index)        ; 15 levels, 3 episodes x 5
record  = word_be(table + 2 * $C2)         ; segment pointer
```

Level tables (segment counts): `11` 13, `12` 22, `13` 19, `14` 24, `15` 23,
`21` 29, `22` 33, `23` 33, `24` 24, `25` 16, `31` 8, `32` 27, `33` 12, `34` 17,
`35` 9. In total 325 records, from `8288` to about `9860`, all in the one
8 KiB bank.

Segment record, 18 bytes, read by `21:612F`:

| Byte | RAM | Meaning |
|---|---|---|
| 0 | `$C3` | Width in lanes (1 = corridor) |
| 1 | `$C5` | Length in steps |
| 2 | `$C7` | Flags: bit 2/1/0 = door 0/1/2 on the far wall; `10`/`20` = 1-lane corridor that bends at its end (which way is not settled, see below); `30` = T-junction (Left at its lane leaves by door 1, Right by door 0); bits 6-7 unknown |
| 3 | `$C1` | Room tag (high nibble room, low part: corridors split into `31`, `32`...) |
| 4-6 | `$C9`-`$CB` | Door 0-2 lane and type |
| 7-9 | `0212`-`0214` | Door 0-2 target segment (`FE` = exit to next level) |
| 10-12 | `0217`-`0219` | Lane on arrival in each target |
| 13-14 | `0215`, `0216` | Segment behind (from lane 1, from the last lane) |
| 15 | `021A` | Small per-level number (0-4), probably a graphics set (guess) |
| 16 | `$D8` | Object-list id |
| 17 | `021B` | Door type |
| 18 (segment 0 only) | `$C4` | Start lane (`21:61BB`); segment 0 has 2 extra bytes |

Example, L.A. Meltdown (`11`):

```text
seg 00 @8288: 11x9  flags 04  door lane 8 -> 01 (arrive lane 7)
seg 01 @829C: 14x12 flags C6  door lane 1 -> 02, door lane 12 locked -> 05
seg 02 @82AE:  1x6  flags 10  -> 03
seg 03 @82C0:  1x4  flags 04  door -> 04 (lane 6), back 02
seg 04 @82D2: 12x6  flags C4  door lane 2 -> 07
seg 08 @831A: 12x9  flags CE  door lane 2 -> FE (level exit), lane 11 -> 09
...
```

### Can the graph be laid out to scale?

Probably only partly. A test layout (rooms as lanes x steps cells, doors
continuing straight, corridors with `10`/`20` bending by 90 degrees at their
end) placed every segment of every level, but parts overlapped: with `10` =
right, levels `13`, `34` and `35` had no overlaps and the rest had 6-45
overlapping cells; with `10` = left, `11`, `31`, `34` and `35` were clean and
others much worse. So either the bend rule is not just "turn at the end", or
the levels are not geometrically consistent (they are rails between pictures,
not a 3D map). One corridor-end frame (segment 2 of `11`, flags `10`) looked
like a bend to the right, but that is one picture, not proof. The script is
`target/agents/game-analyst/duke/layout.py` (scratch).

## Pacing and overclock

Profile of `duke-level1`, 600 vblanks idle (`profile --fixture duke-level1
--frames 600`): running 100%, halted 0%, **page flips 0** (the game draws on the
visible page; that is why the no-flicker hold exists). 38% of cycles are the
cart's Timer 1 handler `20:4811`, an ADPCM speech/sound player that outputs a
sample every third interrupt (about 242 interrupts per vblank) and chains to
the BIOS tick every 40 samples. It posts event `A0` when a sample ends.

| Run (600 vblanks) | Draws `20:4389` | Player updates `21:7050` | Loop passes `21:6057` |
|---|---:|---:|---:|
| idle, 1x | 175 | 87 | 7,820 |
| idle, `--dma-timing` 1x | 156 | 78 | 3,535 |
| idle, `--dma-timing` 1.5x | 175 | 87 | 11,386 |
| idle, 4x | 177 | 88 | 74,224 |
| Up held, 1x | 133 | 66 | 4,512 |
| Up held, `--dma-timing` 1x | 106 | 53 | 1,050 |
| Up held, `--dma-timing` 1.5x | 134 | 67 | 4,787 |
| Up held, 4x | 136 | 68 | 51,910 |

(All with the no-damage cheat, so Duke doesn't die while walking.) Extra CPU
only adds idle loop passes; the timers fix the game's speed. A step takes
12-15 vblanks, a shot 13, a pistol reload about 50, all on software timers.
The only delay call seen is service `51` (`21:6224`, 6 units) for the
hit flash, which is also timer-based. No cycle-counted loops were found, so
overclocking is safe. At idle 1.5x is enough to keep the native pace with DMA
timing; a fight needs 2x (next section).

Movement is in whole steps and the view is a set of pre-drawn pictures, so a
60 fps interpolation patch doesn't fit this game. Nothing here needs halving
for a higher frame rate.

### The performance patch

`duke-nukem-3d/performance` ("Smoother play", on by default) holds everything
found to make the game stutter: the CPU speed, three blocking pauses and
button presses lost between reads.

#### Why the game falls behind

The gameplay pass runs one update per expiry of its 1-unit software timer.
The timers count the cart's 200 Hz tick down at 20 Hz, so an update comes
every 3 vblanks at best, and an update that is not finished when the next
20 Hz step passes waits for the one after: late updates are lost, not caught
up. `$DA` changes once per update, so a vblank RAM trace of it gives the
interval between updates.

- **The sample player.** While a sample plays, Timer 1 interrupts at 24 kHz
  and the handler (`20:4811`) does work only on every third one (8 kHz
  output). The timer has an 8-bit count and its prescaler steps from 1
  straight to 1024, so it cannot be set to 8 kHz; the divide by three in
  software is forced, and no ROM edit removes it. In a fight the interrupt
  path took 41-51% of all cycles (`profile`, DMA timing, 1x).
- **Blocking pauses.** Service `51` (delay) stops everything, enemies
  included, for its length. `21:6224` is a shared 6-unit delay (18-24
  vblanks):
  - the hit: `20:42AA` washes the screen out (`467C`), plays the grunt (ID
    `06`) and calls `6224`;
  - a door: `21:6910`-`695C` plays the door sound and opens it in three
    steps, each a redraw and a `6224` (54 vblanks in all at 2x);
  - a weapon change: `21:70E0` waits 6 units of its own (`70E3`) once D has
    picked the next weapon;
  - the walk through a door or a corridor's end: the two-step redraw at
    `21:6246`-`626C` (from `20:42E4`/`42E9` in mode `84`, when a move set
    `$BF` bit 5);
  - the BIOS click pair at `21:60ED` (from `21:69CE`, `6A18` and `6BD5`, on
    the exit and death paths).
- **Buttons read rarely.** `$CD` is refreshed on every pass, but used only
  at the player update (`20:41EF`, every fifth update, so about four times a
  second) and, for the pistol's fire buttons, also at the early check
  (`20:41D4`, the second update of each five). A press that begins and ends
  between two of those is never seen.
- **D has no debounce.** `21:60BD` looks like one but never clears `$CD`
  bit 7 (its `inc $CF; cmp $CF,#1; br nc` always takes the reset). Only the
  6-unit pause after a weapon change keeps a held D from changing again at
  the next update; at 2x a hold of 40 vblanks already changes twice.

#### Measurements

At the `duke-level1` point (booted from power-on, as a patched image cannot
load the state) with DMA timing (the desktop's default) and the no-damage
cheat, walking forward and firing every 25 vblanks, over 1,200 vblanks.
"Late" counts intervals of 4-6 vblanks; a stock hit flash shows as one of
18-24:

| Run | Updates | Late | Hit flashes | Vblanks in flashes |
|---|---:|---:|---:|---:|
| 1x | 231 | 146 (most at 5 vblanks) | 14 | 322 |
| 2x | 321 | 3 | 15 | 285 |
| 1x, 2-unit flash | 275 | 177 | 10 (11-12 vblanks each) | 113 |
| 2x, 2-unit flash | 380 | 3 | 16 (7-8 vblanks each) | 116 |

From the fixture state at 1.5x, 12 of 323 updates were still late; at 2x, 4
of 324; at 3x none and at 4x one.

Other effects of the patch, each against the unpatched game:

| What | Unpatched | Patched |
|---|---|---|
| Rounds fired holding A for 600 vblanks, DMA timing | 22 (1x) | 30 |
| Six 2-vblank taps of A, 37 apart | 1 shot (1x) | 6 shots |
| Six 2-vblank taps of Right, 37 apart | 0 lanes (1x) | 6 lanes |
| First door, from start of opening to back in play | 54 vblanks (2x) | 27 |
| Weapon change (D) | an 18-vblank gap between updates (2x) | none of 9 or more |
| D held for 20 to 120 vblanks | one change up to about 36, then more (2x) | one change |

These runs, and the 1x to 4x figures in [Pacing and overclock](#pacing-and-overclock),
need the patch off, as it replaces any `--overclock` and changes the ROM: use
the `duke-level1-stock` fixture (the same point in the unpatched game), or
boot from power-on with `--no-patch duke-nukem-3d/performance`.

#### What the patch changes

- **CPU speed 200%.** The game cannot run ahead of its timer, so this
  restores the designed pace; in a fight that is quicker than the console,
  which really does slow down there.
- **Pauses.** The hit gets its own 2-unit delay (stub at `20:51C0`), the
  weapon change waits 2 units, and `21:6224` itself waits 3 units, which
  halves each door step, the walk through and the click pair. Enemies are
  stopped during the pauses as before, so only the stops are shorter.
- **Kept presses.** A stub after the button read (`20:51C6`) notes each
  button newly down since the last pass in `$01AF` and adds those bits to
  `$CD` on every pass until they are used: the player update uses them all
  (`20:5220`), and the pistol's early check clears its A, B and C bits
  (`20:5200`). Only new presses are kept, not held buttons, so a press
  that is already acted on is not acted on a second time after release.
  Kept presses are dropped at a level's start (`20:414A`) and on the way
  back from pause, the exit dialog and the sound screen (`20:4374`), so one
  made just before leaving play does not act on return.
- **D once per press.** With the pause after a weapon change shortened, the
  player update's stub (`20:5220`) settles D itself: a D that is held but
  not newly pressed is hidden unless Up is there too (D held with Up still
  opens a door), so a held D changes weapon once. A D that was tapped and
  let go, arriving with Up, changes the weapon and leaves Up for the next
  update; the game would read the pair as the door combination and drop
  both.
  `$01B0` holds the previous pass's buttons. Neither byte is written by the
  game or the BIOS after the BIOS clears RAM at start-up (write trace of
  `01AC`-`01BF` from power-on through the menus, a door, pause, weapon
  changes and the sound screen).

| Offset | Original | New |
|---|---|---|
| `0x4018E` (`20:418E`) | `49 60 57` (call 6057) | `49 51 C6` (call 51C6) |
| `0x401E4` (`20:41E4`) | `08 DA A7 CD` (inc $DA; bclr $CD,#7) | `49 52 00 FF` (call 5200; nop) |
| `0x4014A` (`20:414A`) | `58 00 DA` (mov $DA,#0) | `49 51 F0` (call 51F0) |
| `0x401EF` (`20:41EF`) | `58 00 DA` (mov $DA,#0) | `49 52 20` (call 5220) |
| `0x40374` (`20:4374`) | `58 00 DA` (mov $DA,#0) | `49 51 F0` (call 51F0) |
| `0x402C7` (`20:42C7`) | `49 62 24` (call 6224) | `49 51 C0` (call 51C0) |
| `0x42224` (`21:6224`) | `78 00 06` | `78 00 03` |
| `0x430E3` (`21:70E3`) | `78 00 06` | `78 00 02` |
| `0x411C0` (`20:51C0`) | 6 × `FF` | `78 00 02 98 46 3D` (movw rr0,#2; jmp 463D) |
| `0x411C6` (`20:51C6`) | 42 × `FF` | stub below |
| `0x411F0` (`20:51F0`) | 14 × `FF` | `58 00 DA 0E 00 C0 00 39 80 01 AF 0F 00 F8` (mov $DA,#0; push r0; $01AF = 0; pop r0; ret) |
| `0x41200` (`20:5200`) | 20 × `FF` | `08 DA A7 CD 0E 00 38 80 01 AF 55 8F 00 39 80 01 AF 0F 00 F8` (the replaced pair; $01AF &= 8F; ret) |
| `0x41220` (`20:5220`) | 47 × `FF` | second stub below |

```
51C6: 49 60 57     call $6057            ; read buttons into $CD
51C9: 1E 00        pushw rr0
51CB: 1E 02        pushw rr2
51CD: B0 CD        mov r0, $CD           ; buttons now
51CF: 38 88 01 B0  mov r1, $01B0         ; buttons last pass
51D3: 39 80 01 B0  mov $01B0, r0
51D7: 47 00 01     xor r1, r0
51DA: 45 00 01     and r1, r0            ; r1 = newly down
51DD: 38 90 01 AF  mov r2, $01AF
51E1: 46 01 02     or r2, r1
51E4: 39 90 01 AF  mov $01AF, r2         ; keep them
51E8: 46 02 CD     or $CD, r2            ; and show them to the game
51EB: 1F 02        popw rr2
51ED: 1F 00        popw rr0
51EF: F8           ret

5220: 58 00 DA     mov $DA, #$00         ; the replaced instruction
5223: 1E 00        pushw rr0
5225: 38 80 01 B0  mov r0, $01B0         ; buttons held now
5229: 38 88 01 AF  mov r1, $01AF         ; kept presses
522D: 87 00 0A     bbc r0, #7, $523A     ; D not held
5230: 8F 01 13     bbs r1, #7, $5246     ; D newly pressed: let it act
5233: 88 CD 10     bbs $CD, #0, $5246    ; D held with Up: the door combination
5236: A7 CD        bclr $CD, #7          ; D only held: hide it
5238: D8 0C        br $5246
523A: 87 01 09     bbc r1, #7, $5246     ; no kept D either
523D: 80 CD 06     bbc $CD, #0, $5246    ; kept D without Up: let it act
5240: A0 CD        bclr $CD, #0          ; kept D with Up: D now,
5242: C1 01        mov r1, #$01          ;   Up at the next update
5244: D8 02        br $5248
5246: C1 00        mov r1, #$00          ; every kept press is used
5248: 39 88 01 AF  mov $01AF, r1
524C: 1F 00        popw rr0
524E: F8           ret
```

The stubs are in free ROM past the voice-priority patch's stub and table
(`5153`-`519F`); the patch shares no byte with the sound patches. It should
run on real hardware (apart from the CPU speed), but that has not been tried.

Scenarios: `duke-nukem-3d-performance` (rounds fired, fixture
`duke-level1-dma`), and `-performance-taps`, `-performance-door`,
`-performance-hit-flash`, `-performance-weapon` and `-performance-pause`
(fixture `duke-level1`).

Limits and things left alone:

- A press made while the previous shot is still animating is used up at the
  next read and fires nothing, as in the unpatched game; it is not queued.
- A press that begins and ends inside a blocking pause is still lost: no
  pass runs then, so nothing reads the buttons (the BIOS misses a short
  Pause tap the same way). The pauses are now 7-11 vblanks, not 18-24.
- D no longer repeats while held; in the unpatched game a long hold cycled
  through the weapons.
- Opposite directions tapped between two updates both act.
- Auto-repeat starts sooner: the ahead shot ends in about 6 vblanks, so a
  hold of about 14 vblanks or more fires twice.
- The 1- and 2-second waits (`21:621A`, `621F`, and the level and episode
  screens) are untouched.
- The 8.5-vblank stall in the ramped sample start
  ([Other timing notes](#other-timing-notes)) is untouched: it did not occur
  in these runs, and it is there to let the speaker settle.
- The HUD text is printed again on every update (16 calls of service `2A`
  per draw, about 17% of the cycles in the walking profile). Skipping it
  when nothing changed would help at 1x and on real hardware, but the draw
  routine also redraws the bar under the text, so it needs more tracing.

## Enhancement candidates (ranked)

1. **Touch aiming: done** as `duke-nukem-3d/touch-aim` (`gc-enhance/src/duke.rs`,
   on by default). Built on a core input hook rather than the frontend or a
   `$CD` write: once a vblank `Enhancement::at_vblank` sees game RAM and
   the player's input, and its `InputMap` adds held buttons and hides the
   stylus from what the bus feeds the key matrix, leaving the player's own
   input untouched. While `$BE == 03` a touch in grid columns 0-3 holds C,
   4-8 A and 9-12 B (thirds of the screen), and the touch itself is hidden;
   other modes pass taps through.
   - A held touch holds the button, so the game's own auto-repeat fires
     about every 13 vblanks.
   - A touch released before its shot started stays held until a **new**
     shot starts (`$C8 & 0F` turns non-zero after being seen at zero since
     the touch), at most 21 vblanks. Once a shot has started, release lets go
     at once. A fixed 15-vblank hold was tried first and fired the short
     ahead shot twice (its animation ends in about 7 vblanks, so auto-repeat
     fired again within the hold), and so did holding on after release when
     the shot had already ended during a 14-18 vblank touch.
   - Touches fire as many shots as pad presses of the same length, except
     that the map is worked out at the vblank, so a touch reaches the game
     one vblank later: an 18-vblank touch acts as a 19-vblank press (two
     shots, where the press gives one; auto-repeat starts at about 19).
     Those lengths are for the unpatched game at 1x; with the performance
     patch the ahead shot ends sooner and a press of about 14 vblanks
     already repeats.
   - Scenario `duke-nukem-3d-touch-aim`: a 2-frame tap on each third fires
     one shot each (`$C8` = `52`, `12`, `92`) and no second one, and so does
     a 12-frame touch.
   - Not done: a status-bar tap for D (weapon switch). The touch grid's rows
     are 16 px, so the bar would be row 9 (y >= 144).
2. **HUD automap: prototype** as `duke-nukem-3d/automap` (`gc-enhance/src/duke/automap/`,
   experimental, off by default, display only). Each vblank in gameplay
   (`$BE == 03`) it records the current segment from the game's RAM copy of
   its record (`$C3`, `$C5`, `$C7`, doors `$C9`-`$CB` and targets
   `0212`-`0214`, the way back `0215`/`0216`) and Duke's lane and depth,
   once those bytes are unchanged since the last vblank (so a vblank during
   the copy can't store half a record). When the level changes it reads the
   whole level from the bank `27` tables through `VblankCtx::rom` (`level.rs`:
   every segment reachable from segment 0, each pointer checked to lie in the
   bank; the tables hold no count). A new `$C0` starts a new map; what Duke
   has seen is saved in states, the plan is read again after a load. It
   draws through `Enhancement::overlay`, after any colour pack.
   - A door byte of `FF` with a target is a corridor's open end, not a
     locked door (bit 7 of `FF`).
   - **In play** (`03` and `84`): the current segment to scale in the top
     right corner (up to 3 px a lane and a step, less for segments over 20
     lanes or 14 steps; the largest are 25 lanes and 42 steps), the far wall
     at the top, Duke as an arrow toward it, far-wall doors by lane (a
     T-junction's doors on its sides) and the ways back at the bottom: cyan
     to a segment not visited, grey visited, red locked, green the level exit.
   - **Paused** (`07`): the whole level over the view (the status bar stays),
     what Duke has visited bright and the rest dim. Rooms, the start, and
     corridors that branch, end or hold the exit are dots; a corridor with
     just a way in and a way on lies as a mark along the line between the
     dots at the ends of its chain, so long corridor runs don't stack up as
     rows. Rows go by links from segment 0 (bottom), ordered by door lane, so
     linked dots are in the same row or the next. A second line between the
     same two dots bows out (L.A. Meltdown's room 1 reaches room 8 both
     through the locked door and through the corridor run `09`-`0C`); a line
     between two dots of a row with others between them bows up, clear of
     them (levels `22` and `32`); a corridor loop back to its own dot is a
     loop beside it (levels `31` and `33`). Lines
     are red through a locked door, cyan from a visited dot to an unvisited
     one, grey between visited ones, dim between unvisited ones; Duke's
     segment, dot or corridor mark, is amber and blinks.
   - After a door, the game is back in mode `03` for about 75 vblanks while
     `$C2` still names the old segment (the new room's intro); recording it
     again is harmless, as the record is unchanged.
   - Scenario `duke-nukem-3d-automap` (fixture `duke-automap`): the panel at
     the first door, in room 1, and the pause map in both blink phases.
   - Open: a to-scale layout (above); the meaning of flag bits 6-7 and of
     `10` vs `20` (which way a corridor bends); whether `$C0` can change at a
     level exit while the old record is still in RAM (it could leave one
     stray segment on the new level's map).
3. **Performance: done** as `duke-nukem-3d/performance` (on by default); see
   [The performance patch](#the-performance-patch).

## Open questions

- Which way corridors with flags `10` and `20` bend (one picture suggests
  `10` = right), and what flags bits 6-7 mean on rooms (`C4`, `C6`, `CE`).
- Junction (`30`) exits: from `21:67CB`/`21:681C`, Left at lane 1 takes door 1
  and Right past the last lane takes door 0. Not walked.
- Where `$C0` advances at a level exit (`FE`) was not traced.
- The second extra byte of each level's segment 0 (`0D` for `11`).

## Reproduce

From `emulator/`, with `T=tools/agent-cli.sh` and `R="../Roms/Duke Nukem 3D (1997) (71-712).tgc"`:

```text
$T profile --fixture duke-level1-stock --frames 600 --top 30   # 1x: the performance patch is off
$T ram-trace --fixture duke-level1 --frames 520 --vblank --addresses BE-BF,CC-CE,DA \
   --press 20:a:20 --press 80:b:20 --press 140:c:20 --press 200:d:20 \
   --press 260:up:20 --press 320:down:20 --press 380:left:20 --press 440:right:20 -o inp.csv
$T run --fixture duke-level1 --frames 140 --press 10:a:5 --press 60:b:5 --press 110:c:5 \
   --sheet fire.png --every 5 --cols 7          # B turns the gun right, C left
$T trace --fixture duke-level1 --steps 3000000 --until-write CC --log-writes \
   --tap 10:100:60:10 --tap 40:20:20:10 -o cc.txt   # tap events 2E, 0F
$T ram-trace --fixture duke-level1 --cheat duke-nukem-3d/no-damage --frames 3000 --vblank \
   --addresses BE,C0-CB --press 0:right:12:25:6 --press 160:up:2800 --press 300:d:8:40:60 -o walk.csv
$T disasm "$R" --offset 4E000 --base 8000 --count 40   # bank 27 level table (data)
```

## Sound driver

This section describes the sound driver of the supplied Game.com *Duke Nukem 3D*
cartridge as observed in this emulator. They cover two user-visible problems:
**(a)** the music stops while sound effects play, and **(b)** a voice clip is
cut off when a sound effect fires. They are a reverse-engineered working
model, not recovered source code. Addresses, bank numbers and bytes are
hexadecimal. `20:4811` means CPU address `4811` with cart bank `20` mapped (cart
offset `0x40811`). `k05:435B` means kernel bank 5 mapped at `4000`.

Evidence came from the `duke-level1` fixture (frame 4150, first gameplay
frame of L.A. Meltdown) and from power-on runs replaying the same inputs with
an IPS file (`--patch-file`), because a save state refuses a patched image.
Scratch output is in `target/agents/game-analyst/` (not tracked): `t1.txt`
(stock trace, frames 4150-4614), `t2.txt` (priority patch), `snd_*.csv`
(vblank RAM traces), `samples/sample_XX.wav` (decoded IDs), `spec.png`
(spectrograms), and `prio.ips`, `fix.ips`, `music.ips`, `all.ips` with the
generator `mkips.py`.

### Addressing

- Bank `20` is mapped at `4000-5FFF` (MMU2) throughout the game and holds the
  sound driver, the BIOS-service stubs (`20:4587`-`20:4762`: `pushw rr6;
  mov r7,#n; jmp 20F1`) and the main state machine. `20:5153-5FFF` is
  `FF`-filled free space (3,757 bytes).
- Gameplay code runs from banks `21`, `22` and `23` at `6000-7FFF` (MMU3).
- The sound table and music data are paged in through MMU4 (`8000-9FFF`):
  bank `26` for the sound table, bank `2B` for the music.
- The streamer state lives in register bank `PS0=38` (`r0`-`r15` of that
  bank, in the CPU's separate register file, not in RAM): `rr2` is the data
  pointer in the MMU3 window, `r4` the data bank, `rr6`/`r8` the end
  address/bank, `r1` the ADPCM step state, `r9`/`rr10` the saved Timer1 vector.

### Driver map

| Routine | What it does |
|---|---|
| `20:50FA` | `bset $DF,#0` (ramp on), then `50FE`'s body |
| `20:50FE` | `bclr $DF,#0`; push MMU4/MMU3; `MMU4=26`; `rr4 = 8C71 + 3*r1`; load `r1:rr2` = 24-bit sample address; `call 45B2` (service `33`); `r0=5; call 4804`; pop; ret |
| `20:5125` | `50FA` then wait until idle (`5128`: loop on service `4F` test_busy). Used once: ID `0D` at `21:68C6` |
| `20:512E` | wait until idle, then play (`br 5104`). No caller found |
| `20:50DF` | plays a 319-byte BIOS sample (kernel `0x3FDC6`, a click) through service `33` directly, bypassing `5100` |
| `20:513B` | stop: `r0=4; call 4804` → service `34` → `k02:2398` |
| `20:4804` | sound control: `r0` bit 0 set → the cart's own start `494E`, else BIOS service `34` |
| `k02:233F` → `k05:435B` | service `33`: **if `$A8` bit 0 is set, `call k02:2398` (stop)**; then sets `PS0=38` and rewrites `rr2, r4, rr6, r8` from the sample header (3-byte big-endian length) |
| `k02:2398` | stop: clears `$A8` bits 0-2, restores `$0102`/`$A6`, and, if `SGC & 07 == 0`, ramps `SGDA` down to 0 (`k02:23C0`) and `clr SGC` (`k02:23B9`) |
| `20:494E` | start: saves the Timer1 vector unless already busy, sets `$0102 = 4811`, `TM1D=D0`, `TM1C=80` (24 kHz), `$AC=3`, `$AD=28`, `$B0=80`. Unless `$BC` bit 5: if `SGC & 88 == 0` → `SGC=88` (`4999`), optional DAC ramp 0→7F plus delay (`$DF` bit 0), `SGDA=80`; then `SGC=88` (`49C0`); `bset $A8,#0` |
| `20:4811` | Timer1 handler while a sample plays: every 3rd IRQ (8 kHz) writes `SGDA=$B0` (`20:4820`), decodes the next nibble with the kernel step table `36D4`; at the end (`r4==r8`, `rr2>=rr6`) calls `49C8`, then posts event `A0` (`k02:22FA`); every 40 outputs (200 Hz) jumps into the common tick `488C` |
| `20:488C` | common 200 Hz tick (also the idle Timer1 handler, installed by `20:5048` with `TM1D=18`, `TM1C=81`): `$0112++`, 20 Hz software timers at `$0150` (8 × 3 bytes, post events `90-97`), then **music tick `4A40` only if `$0169 & 11` and `$A8` bit 0 clear (`493E`)** |
| `20:49C8` | end of sample: `TM1` back to `18/81`, restore `$0102`/`$A6`, clear `$A8` bits 0-2 and `$BC` bit 6; if music is active, `SGC = (SGC & 80) \| 08` **plus intended tone bits (bugged)** (`49FD`), `SGDA=80`, `SG0L=SG1L=0`, `$0171=$0172=0`; else ramp DAC down and `clr SGC` |
| `20:4A40` | music tick: `$0176` divides by 5 (40 Hz steps; envelope on the other 4 ticks). Steps channel 0 (`$0173` duration, `$016A` pointer, `4C85`) and channel 1 (`$0174`, `$016C`, `4D17`) |
| `20:4C75` / `20:4D07` | start channel 0 / channel 1 sequence (`rr2` = pattern) |
| `20:4C85` | channel 0 note: `SG0T`, `SGDA=80`, `SGC \|= 09` (+`80` unless `$BC` bit 5), `$0169 = $0169 & F6 \| 09`; rest (`80`): `SGC &= FE`; end (`00`): `SGC &= FC` |
| `20:4D17` | channel 1 note: `SG1T`, `SGC \|= 02`, `$0169 = $0169 & 6F \| 90`; rest: `SGC &= FD` |
| `20:5074` | level music start (from `$E0`); only if no sample is busy and no music is playing |
| `20:4E36` / `20:4EFB` | a second, wave-RAM streamer (writes `SG0W`/`SG1W`), used for the intro. Its stop routine `4E89` restores the tone bits correctly (`bset r1`) |

#### Selected RAM

| Address | Meaning |
|---|---|
| `$A8` | bit 0 sample busy (tested by service `4F`), bit 1 wave streamer, bit 2 nibble phase, bit 6 wave streamer active |
| `$BC` | bit 5 sound master off (skip `SGC` bit 7), bit 6 streamer active |
| `$DF` | bit 0: ramp the DAC up at sample start (`50FA`) |
| `$B0` | next DAC level |
| `$0102`, `$A6` | Timer1 handler vector and its bank (the kernel IRQ stub does `jmp @$0102`) |
| `$0112` | 200 Hz tick counter |
| `$0169` | music flags: bit 0 ch0 sequence on, bit 3 ch0 note sounding, bit 4 ch1 sequence on, bit 7 ch1 note sounding |
| `$016A`/`$016C` | ch0/ch1 pattern pointers (bank `2B`, 3 bytes per note: pitch, volume, duration) |
| `$0171`/`$0172` | envelope levels; `$0173`/`$0174` note countdowns; `$0176` step divider |
| `$01A8-$01AB` | envelope indices and "envelope done" flags |
| `$01AE` | unused (no absolute reference in cart or BIOS, zero over 1,500 gameplay vblanks): proposed priority byte |

### 1. Sound IDs

The table at cart `0x4CC71` (bank `26`, CPU `8C71`) holds 27 3-byte
big-endian cart addresses. Each sample starts with a 3-byte length followed by
that many bytes of 4-bit codes (2 output samples per byte at 8 kHz). Lengths
come from decoding all 27 (`decode.py`). "Class" combines the spectrogram
(harmonic, syllabic speech versus noise), the voiced fraction and the median
pitch (Duke's voice is about 82-111 Hz), and the call sites. **The class has
not been confirmed by listening**; play the WAVs before fixing the table.

| ID | Cart | Bytes | Seconds | Voiced / F0 | Class | Known request sites |
|---|---|---:|---:|---|---|---|
| 00 | 058000 | 3923 | 0.98 | 12% | effect | `21:667D`, `21:66CF` (when `$021B != 0A`), `21:691E` |
| 01 | 058F53 | 703 | 0.18 | - | effect: item pickup | `23:6D7F` (table `6D64` by item `$D6`) |
| 02 | 059212 | 7364 | 1.84 | 91% / 105 Hz | **Duke voice** | none found (menu?) |
| 03 | 05AED6 | 650 | 0.16 | - | effect | `21:67F5`, only when idle (test_busy) |
| 04 | 05B160 | 4724 | 1.18 | 36% / 82 Hz | **Duke voice** (syllabic) | none found |
| 05 | 05C3D4 | 8071 | 2.02 | 66% / 92 Hz | **Duke voice** | `23:6D7F` item type 2 |
| 06 | 05E35B | 2841 | 0.71 | 36% / 82 Hz | Duke pain grunt | `20:42C4` (hit, health > 0), 2 frames after `09` |
| 07 | 05EE74 | 3032 | 0.76 | noise | effect | `22:64D0` random table `64DF` |
| 08 | 05FA4C | 5174 | 1.29 | noise | effect (explosion?) | `22:64C3` random table `64DB` |
| 09 | 060E82 | 4241 | 1.06 | mixed | effect: enemy attack | `22:64B4` |
| 0A | 061F13 | 1365 | 0.34 | noise | effect: **pistol shot** | `21:70B0` |
| 0B | 062468 | 3004 | 0.75 | noise | effect | `21:691E`, `21:7098`, `21:73B4` (ramped) |
| 0C | 063024 | 2758 | 0.69 | noise | effect | `21:70B0` alternative |
| 0D | 063AEA | 656 | 0.16 | noise | effect, **blocking** | `21:68C6` via `5125` |
| 0E | 063D7A | 6418 | 1.60 | 56% / 96 Hz | **Duke voice** | `23:6D7F` item type 3 |
| 0F | 06568C | 14921 | 3.73 | noise | long effect | none found |
| 10 | 0690D5 | 4121 | 1.03 | 74% / 85 Hz | **Duke voice** | `21:68B2` (ramped) |
| 11 | 06A0EE | 17781 | 4.45 | 86% / 111 Hz | **Duke voice: L.A. Meltdown opening line** | `20:4142` (ramped, when `$C0 == 11`) |
| 12 | 06E663 | 3498 | 0.87 | 47% / 87 Hz | Duke voice (likely) | none found |
| 13 | 06F40D | 3511 | 0.88 | sparse | effect (door/mechanism?) | `21:7216` |
| 14 | 0701C4 | 3392 | 0.85 | 20% | effect | none found |
| 15 | 070F04 | 5289 | 1.32 | 66% / 119 Hz | **Duke death** | `21:7746` (health 0, ramped), `23:6CA7` |
| 16 | 0723AD | 968 | 0.24 | - | effect | none found |
| 17 | 072775 | 3622 | 0.91 | 72% / 107 Hz | **Duke voice** | `23:6D7F` item type 4 |
| 18 | 07359B | 5543 | 1.39 | 56% / 82 Hz | **Duke voice** | `22:7AD5` |
| 19 | 074B42 | 6219 | 1.55 | noise / 211 Hz | effect: enemy death | `22:64C3`/`64D0` (2 of 4 table slots) |
| 1A | 07638D | 4108 | 1.03 | 60% / 229 Hz | enemy scream | `22:64C3`/`64D0` |

The fixture's streamer registers at frame 4150 (`R=0E20624A36..6666 37`, i.e.
pointer `0x6C24A`, end `0x6E666`) show ID `11` about 48% played at the first
gameplay frame. 02, 04 and 12 may be the skill-menu voices ("Piece of cake",
"Let's rock", ...); their caller was not located.

### 2. Priority and the overwrite point

There is no priority, queue or busy check on the `50FA`/`50FE` path. The
overwrite happens in the kernel, so a ROM patch has to act before `20:5118
call 45B2`:

```
k05:435F  80 A8 03     bbc $A8,#0,$4365     ; busy?
k05:4362  49 23 98     call $2398           ; stop current sample (ramp DAC to 0, clr SGC)
k05:4365  ...          ; rr2/r4/rr6/r8 of bank 38 rewritten with the new sample
```

`20:494E` then reinstalls `4811`; the old sample is gone. In the stock trace
`t1.txt` (frames 4150-4614, walking and firing every 25 frames), 20 of the
26 requests found the streamer busy and stopped it:

```
frame 4172 caller 21:70B0 r1=0A   -> k05:4362 call $2398   ; pistol cuts voice 11
frame 4178 caller 22:64CC r1=1A   -> k05:4362 call $2398
frame 4194 caller 22:64B4 r1=09   -> k05:4362 call $2398
frame 4196 caller 20:42C4 r1=06   -> k05:4362 call $2398   ; grunt cuts the 09 it follows
```

The only busy-aware callers are `21:67EE` (test_busy before ID `03`) and the
wait loops `5125`/`512E`.

### 3. The music pauses during samples

Vblank RAM trace of the fixture (`snd_vb.csv`; walking, A every 40 frames):

```
frame SGC  A8  $0112 $016A $016C $0173 $0174 $0176
4151  88   05  E1    803F  8213  04    0C    03     ; voice 11 playing
4235  88   01  F8    803F  8213  04    0C    03     ; still frozen 84 frames later
4241  88   00  0D    803F  8213  01    09    05     ; sample over, sequencer moves
4247  89   00  22    8042  8213  05    05    04     ; ch0 note-on re-enables SGC bit 0
4277  88   01  87    8048  8216  02    02    05     ; next sample: frozen again
```

- `$0112` (the 200 Hz tick) advances at the same rate in both modes
  (0x14 per 6 vblanks), so the tick still runs; only the `4A40` call is
  skipped. In `t1.txt`, `488C` ran 1,544 times but `4A40` only 153 times.
- In 620 of 620 busy vblanks `SGC` was `88`. When idle, `SGDA` sits at `80`
  (270 of 280 vblanks), so the DAC contributes nothing between samples.
- **Where the music should come back:** `20:49E4-49FD`. It rebuilds `SGC`
  from `$0169` but sets the bits in the wrong register:

```
20:49ED  B1 40        mov r1, SGC
20:49EF  5F 01 80 08  movm r1, #$80, #$08    ; r1 = (SGC & 80) | 08
20:49F3  83 00 02     bbc r0, #3, $49F8      ; r0 = $0169
20:49F6  A8 00        bset r0, #0            ; BUG: should be bset r1,#0 (A8 01)
20:49F8  87 00 02     bbc r0, #7, $49FD
20:49FB  A9 00        bset r0, #1            ; BUG: should be bset r1,#1 (A9 01)
20:49FD  B9 40        mov SGC, r1            ; always 88
```

  Trace at the end of a sample: `$0169=3B` (bit 3 set), yet `SGC` is written
  `88`. The wave streamer's equivalent (`20:4ED7-4EEB`) uses `r1` correctly.
  The tone channels therefore stay off until each channel's next note-on
  (`4C85` sets bits 0 and 3, `4D17` sets bit 1); 32 of 280 idle vblanks were
  tone-muted for this reason. `SG0L`/`SG1L` and `$0171`/`$0172` are also
  zeroed here; the envelope rewrites them on the next music tick (about 5 ms).

### Patch candidates

Ranked by value over risk. All offsets are cart offsets in bank `20`; the
original bytes are given first. Each was applied with an IPS file and run from
power-on through the `duke-level1` inputs to frame 5050 (`all_sheet.png`:
menus, intro and gameplay unchanged).

#### 1. Voice priority gate (fixes the cut-off; real-hardware safe)

Hook the request path after `push MMU4/MMU3`, so that both `50FE`/`50FA`
and the wait-then-play path `512E` (which branches to `5104`) pass through it.
A request is dropped when a sample is busy and its priority is lower than
the playing one's. Equal or higher priority replaces it, as now.

| Offset | Original | New |
|---|---|---|
| `0x41104` (`20:5104`) | `58 26 28` (mov MMU4,#26) | `98 51 53` (jmp 5153) |
| `0x41153` (`20:5153`) | 32 × `FF` | stub below |
| `0x41180` (`20:5180`) | 32 × `FF` | priority table below |

```
5153: 00 02        clr r2
5155: B3 01        mov r3, r1             ; rr2 = ID
5157: 38 82 51 80  mov r0, $5180(rr2)     ; r0 = priority of the new sound
515B: 80 A8 08     bbc $A8, #0, $5166     ; idle -> accept
515E: 38 A0 01 AE  mov r4, $01AE          ; priority of the playing sound
5162: 10 04        cmp r0, r4
5164: D7 0A        br c, $5170            ; lower -> drop
5166: 39 80 01 AE  mov $01AE, r0          ; accept: remember it
516A: 58 26 28     mov MMU4, #$26         ; replaced instruction
516D: 98 51 07     jmp $5107
5170: 98 51 20     jmp $5120              ; drop: pop MMU3, pop MMU4, ret
```

Bytes: `00 02 B3 01 38 82 51 80 80 A8 08 38 A0 01 AE 10 04 D7 0A 39 80 01 AE
58 26 28 98 51 07 98 51 20`.

Priority table (index = ID `00`-`1F`; 1 effect, 3 voice, 4 never dropped):

```
00-0F: 01 01 03 01 03 03 01 01 01 01 01 01 01 04 03 01
10-1F: 03 03 03 01 01 04 01 03 03 01 01 01 01 01 01 01
```

`0D` is 4 because its caller (`5125`) waits for the sound to finish; dropping
it would turn that wait into a wait on the voice. `15` (death) is 4 so it
always plays. `06` (pain grunt) is 1: a first test with 2 let the 0.7 s grunt
silence pistol shots and pickups, which felt worse.

Evidence (`t2.txt`, the version with `06`=2): from frame 4172 to 4288 every
request (`0A` ×3, `1A`, `09` ×3, `06` ×3, `19`) took `5170` (dropped), and
voice `11` ended normally at `20:486E` on frame 4288, the frame its remaining
9,244 bytes predict. Afterwards requests were accepted as before, including
`4362 call $2398` when an effect replaced an effect.

Risks: the drop path returns with carry set and `r0`, `r2`-`r4` changed (the
original path also changes them; the callers checked push their own
registers or ignore flags). `20:50DF` (BIOS click) bypasses the gate and
leaves `$01AE` stale while it plays, which only affects requests during that
0.08 s click. The table's voice set needs confirming by ear. A queue (replay a
dropped effect afterwards) is not recommended: the end-of-sample code runs in
the Timer1 IRQ, and calling service `33` from there is risky for little gain.

#### 2. Restore the tone channels after a sample (game bug; real-hardware safe)

| Offset | Original | New |
|---|---|---|
| `0x409F6` (`20:49F6`) | `A8 00` (bset r0,#0) | `A8 01` (bset r1,#0) |
| `0x409FB` (`20:49FB`) | `A9 00` (bset r0,#1) | `A9 01` (bset r1,#1) |

With it, idle vblanks with `SGC=88` fell from 32 to 9 (`snd_fix.csv` versus
`snd_stock.csv`). The rest of a held note returns as soon as the sample ends,
instead of at the next note-on. Its volume comes back on the next envelope
tick. Risk: low. This is exactly what the wave streamer's stop code does.

#### 3. Music under samples (needs the emulator audio hook)

Built in as `duke-nukem-3d/music-under-samples`, which names the
`music-and-samples` enhancement (the hook, plus patch 4's overlap) and carries patch 2's edits, so it works on its own
and alongside `duke-nukem-3d/music-resume`. In a 600-frame firing run with
the desktop's speaker output, clipped samples rose from 0.54% (stock) to
1.22%; the music is not attenuated.

Profile, 300 frames from the level 1 start, firing every 25 frames
(`profile --fixture duke-level1` vs `duke-level1-sound`, all three patches):
time in interrupts rose from 56.1% to 61.2%, but the per-update routine
`040389` ran 77 times against 71 in the stock game, so gameplay is not
slowed (the stock run loses time to the ramped start's stall; see below).

| Offset | Original | New | Effect |
|---|---|---|---|
| `0x4093E` (`20:493E`) | `88 A8 03` (bbs $A8,#0,$4944) | `FF FF FF` | music tick runs while a sample plays |
| `0x40999` (`20:4999`) | `58 88 40` (mov SGC,#88) | `56 88 40` (or SGC,#88) | start keeps the tone bits |
| `0x409C0` (`20:49C0`) | `58 88 40` (mov SGC,#88) | `56 88 40` (or SGC,#88) | start keeps the tone bits |

Apply this together with patch 2. Result (`snd_music.csv`, power-on run): `$016A`
advanced from `803F` to `812C` over the same stretch where the stock game only
reached `806C`, with 61 pointer changes while busy (1 in stock). During
samples `SGC` was `8B`/`89`, and `$0112` kept its 200 Hz rate, so the tempo is
unchanged. Side effects:

- On real hardware, and in the emulator without the `music-and-samples`
  hook, `SGC`
  with tone bits set mutes the DAC, so **samples would go silent**. That is
  why the built-in patch names the hook.
- Note-on `4C85` writes `SGDA=80` mid-sample, a one-output-sample glitch
  (125 µs).
- Because `SGC & 88` is non-zero whenever music is on, the ramped start's
  DAC ramp and the delay at `20:49B2` are skipped (see below). Fewer stalls,
  but also no anti-pop ramp, which does not matter in additive mixing.
- The kernel stop `k02:2398` leaves `SGC` alone when tone bits are set, so
  pre-emption no longer clears the tone channels either.

The sequencer runs inside the Timer1 IRQ at 200 Hz either way. In sample mode
that IRQ also fires at 24 kHz, and the `488C` body already runs with `ei` for
its timers, so adding `4A40` (a few hundred cycles every 5 ms) is a small
cost; the profile above confirms it.

#### Conditions for the audio hook

What the core sees from this game:

- **Hardware rule (current model):** the DAC is heard only when
  `SGC & 8F == 88`; otherwise tone channels 0-2 are heard when `SGC` bit 7 and
  bit *n* are set, and the DAC is silent.
- **Duke's writes:** `SGC` always has bit 3 (DAC enable) set while sound is on
  (`88`, `89`, `8B`). Bit 7 is clear only when `$BC` bit 5 is set (sound off).
  When idle, `SGDA` is held at `80` (centre). Note-on ORs `09`/`02`; a rest
  clears bit 0 or 1; channel end clears both. The kernel stop path can leave
  `SGDA=00` and `SGC=00` (sound fully off) for a few hundred cycles.
- **Hook (built as proposed, `Enhancement::mixes_dac_with_tones`, enabled
  by `music-and-samples`; no attenuation):** when bit 7 and bit 3 of `SGC`
  are both set, output the DAC level `(SGDA-80)*2` **plus** the enabled tone
  channels, instead of choosing one. With patch 3 the tones keep their bits
  during samples, so no game RAM has to be read. Outside samples
  `SGDA=80` adds nothing. Scale: one tone channel peaks at ±248
  (nibble × volume 31) and the DAC at ±256, so two tones plus the DAC can
  reach about ±750. The sum is clamped to 16-bit PCM as before (the music is
  not attenuated), and the speaker DC model treats the mixed mode as direct
  DAC output (`Audio::dac_on`), so only the DAC part feeds its anti-pop
  handling.
- Without patch 3 the hook alone does not help: the sequencer is frozen, so
  the most it could do is hold one note for the whole sample.

#### 4. Overlapping sounds (emulator only; built, part of patch 3)

`duke-nukem-3d/music-under-samples` ("Music and sounds together") also does
this: its `music-and-samples` enhancement turns on overlapping samples, so
when service `33` stops a busy sample (`k05:4362`), the emulator keeps
decoding the rest of it into the speaker signal under the new one
(technical-reference.md describes the mechanism). The overlap leaves the
game and its machine state unchanged. One more ROM edit goes with it:

| Offset | Original | New |
|---|---|---|
| `0x427EE` (`21:67EE`) | `49 46 31` (call `4631`, test_busy: carry set when idle) | `FC FF FF` (setc; nop; nop) |

- It makes ID `03` play even while another sound is busy (the `br nc`
  after the call then never skips it), now that it no longer cuts the other
  sound off.
- It combines with the voice priority patch (patch 1): priority drops the
  lower-priority requests during a voice line, and a sound that is still
  cut off finishes under the new one. (Before the two were merged, the
  separate `duke-nukem-3d/overlapping-sounds` patch conflicted with it on
  purpose.)
- The cart's own streamer (`20:4811`) is the BIOS decoder copied, so the
  BIOS-based decoding matches it. A leftover sample does not follow `SGC`
  (without the music patch, Duke clears it at the end of each sample); it
  ends at its own end or on a service `34` stop or pause.
- Checked by `duke_music_and_sounds_overlap_only_in_the_speaker_signal`
  (gc-enhance ROM tests): against the same patched game with host DAC
  mixing instead of the enhancement, the save state and raw mix match, and
  the opening voice line goes on under the first shot.

### Other timing notes

- `20:49B2-49B7`: when a ramped start (`50FA`) finds `SGC & 88 == 0` (sound
  fully off, e.g. right after `k02:2398` stopped a busy sample), it ramps the
  DAC up and then spins `decw rr0` from `C000` with interrupts disabled
  (`di` at `495E`): about 49,152 × 16 = 786k cycles, roughly 8.5 vblanks. That
  is an audible and visible hitch. Overclocking shortens it harmlessly; patch
  3 skips it whenever music is on.
- The game's update rate (about 15.6 updates per second at 1×, paced by the
  per-update routine `cart1:040389`) is covered in
  [cartridge-survey.md](cartridge-survey.md). In an earlier 600-frame profile
  the CPU never halted and the Timer1 IRQ path took 38% of cycles during sample
  playback.

### Reproduce the checks

From `emulator/` (G = `target/agents/game-analyst`). The scratch files and
`mkips.py` are not in the repository; the IPS files it built hold the same
bytes as the patch tables above, which are now built in, so a fresh clone can
use `--patch duke-nukem-3d/...` (or the `duke-level1-sound` fixture) instead
of `--patch-file $G/all.ips`:

```
# stock vblank sound state in gameplay
tools/agent-cli.sh ram-trace --fixture duke-level1 --frames 900 --vblank \
  --addresses 40-49,4E,A8,BC,112,169-176,1A8-1AB \
  --press "0:up:900" --press "30:a:3:40:20" -o $G/snd_vb.csv
# request log (grep " 50FE: | 50FA: " with -B1, " 4362: ", " 486E: ")
tools/agent-cli.sh trace --fixture duke-level1 --cheat duke-nukem-3d/no-damage \
  --steps 6000000 --press "0:up:300" --press "20:a:3:25:40" -o $G/t1.txt
# patched runs must boot from power-on (states refuse a patched image):
IN='--tap 1200:30:40:60 --press 1800:a:5 --press 2200:a:5 --press 2600:a:5
    --press 3000:a:5 --press 3300:a:5 --press 3600:a:5 --press 3900:a:5
    --press 4150:up:900 --press 4180:a:3:40:20'
python -I $G/mkips.py $G/all.ips prio music fix
tools/agent-cli.sh ram-trace --cart "../Roms/Duke Nukem 3D (1997) (71-712).tgc" \
  --patch-file $G/all.ips $IN --frames 5050 --vblank --addresses 40,4E,A8,1AE,169,16A-16B \
  -o $G/snd_all.csv
```

### Sound: open questions

- Confirm the voice/effect split by listening to `samples/sample_XX.wav` and
  find the callers of `02`, `04`, `0F`, `12`, `14` and `16` (menus or other
  episodes).
- Check whether real hardware really mutes the DAC whenever a tone bit is set
  (MAME, the MiSTer core and this emulator agree; there is no recording).
- Patch 3 is marked experimental because it is emulator-only and the voice
  table is unconfirmed by ear. Its cost is measured (see patch 3).
