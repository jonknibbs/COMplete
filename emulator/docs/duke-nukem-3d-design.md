# Duke Nukem 3D ROM design notes: input, map data and pacing

These notes describe the Game.com *Duke Nukem 3D* cartridge as observed in this
emulator, to plan two emulator-side enhancements the user asked for: aiming by
touchscreen (left / ahead / right thirds of the screen) and a HUD automap. They
also cover the main loop and pacing. They are a reverse-engineered working
model, not recovered source. Addresses, banks and bytes are hexadecimal. Where
a role is inferred rather than shown, it says so.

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
  `--dma-timing` it falls slightly short at 1x (156); 1.5x restores 175, as
  `enhancement-status.md` already says.

## Identity

| Property | Value |
|---|---|
| File | `Duke Nukem 3D (1997) (71-712).tgc` (not included) |
| Size | 2,097,152 bytes |
| CRC32 | `884568D1` |
| Header | file `040000`, title `DUKENUKEM`, id `1B2B`, entry `20:4020` |
| Existing patch | `duke-nukem-3d/no-flicker` (display hold on `20:4389`) |
| Existing cheat | `duke-nukem-3d/no-damage` (health digits `0208`-`020A`) |
| Fixtures | `duke-title`, `duke-level1` (L.A. Meltdown), `duke-lunar-apocalypse`, `duke-shrapnel-city` |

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
overclocking is safe; 1.5x is enough to keep the native pace with DMA timing.

Movement is in whole steps and the view is a set of pre-drawn pictures, so a
60 fps interpolation patch doesn't fit this game. Nothing here needs halving
for a higher frame rate.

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
   - Scenario `duke-nukem-3d-touch-aim`: a 2-frame tap on each third fires
     one shot each (`$C8` = `52`, `12`, `92`) and no second one, and so does
     a 16-frame touch.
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
3. **Overclock 1.5x**, low risk, already recommended: it brings the
   `--dma-timing` pace back to the timer-limited 17.5 draws per second. More
   gives nothing.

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
$T profile --fixture duke-level1 --frames 600 --top 30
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
