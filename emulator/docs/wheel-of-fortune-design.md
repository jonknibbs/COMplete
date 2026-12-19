# Wheel of Fortune puzzle storage

These notes describe how the two Game.com *Wheel of Fortune* cartridges store
their puzzles, worked out in this emulator by tracing the copy into RAM. They
are the groundwork for a modern puzzle pack (PLAN.md item 47). Addresses,
banks and bytes are hexadecimal. Nothing here has been changed in a ROM yet.

## Identity

| Property | Wheel of Fortune | Wheel of Fortune 2 |
|---|---|---|
| File | `Wheel of Fortune (1997) (71-523).tgc` | `Wheel of Fortune 2 (1998) (71-527) [!].tgc` |
| Size | 524,288 bytes | 524,288 bytes |
| Header ID | `2343` | `2344` |
| Cartridge CRC32 | `048347A0` | `B91E2E32` |

Both carts are 512 KiB, so for a cartridge bank `file_offset = ((bank << 13) &
0x7FFFF) + (CPU_address - window_start)`. The puzzle code runs from the bank
holding file `2000-3FFF`, mapped at `6000`, so a CPU address `6xxx` in that
code is file `2xxx`.

The two games share one engine. The puzzle layout, the 36-byte records, the
750-puzzle play order and most routine addresses are the same or close.

## Puzzle records

All 750 puzzles in each game sit in one block from file `58000` to `5E978`.
Each is 36 bytes: three rows of 12 characters, plain ASCII, padded with
spaces. The ROM stores the centring and line breaks as they appear on the
board, so the game does no layout of its own:

```text
"  ACADEMY   " "AWARD WINNER" "HOLLY HUNTER"
```

The characters used are `A-Z`, space and `& ' - .`. Whether the board's font
has other characters is not yet checked.

When a puzzle is chosen, the game copies its 36 bytes to RAM `0209-022C`
(routine `5BE1`), then replaces each space with `F0`. The copy routine moves to
the next bank when its pointer crosses `8000`, so a record may span a bank
boundary.

## Categories

Puzzles are grouped by category. Each category's puzzles are contiguous, and a
puzzle is addressed as category start + number × `24`.

**Category start table.** Three bytes per category: bank, then the offset
within the bank (high, low). The code adds the `6000` window base itself.

| | Wheel of Fortune | Wheel of Fortune 2 |
|---|---|---|
| Start table | file `228B`, 15 entries | file `22D0`, 19 entries |
| Name pointers | file `22B8`, 2-byte CPU addresses | file `2309`, same format |
| Names | file `22D6` | file `232F` |
| Lookup code | `67A4` (file `27A4`) | `6865` (file `2865`) |

Each name is 24 characters, centred with spaces, then a `00` byte. The three
tables follow each other directly, so the names follow the name pointers.

Wheel of Fortune categories and puzzle counts: BEFORE AND AFTER 100, PHRASE
164, THING 165, THINGS 62, PERSON 41, PROPER NAME 13, PEOPLE 35, EVENT 27,
SAME NAME 20, LANDMARK 3, QUOTATION 10, OCCUPATION 17, TITLE 25, PLACE 60,
STAR/ROLE 8.

Wheel of Fortune 2 categories and puzzle counts: BEFORE AND AFTER 23, PHRASE
103, THING 215, THINGS 47, PERSON 23, PROPER NAME 24, PROPER NAMES 6, PEOPLE
56, EVENT 33, SAME NAME 24, LANDMARK 7, QUOTATION 17, FAMILY 8, TITLE AUTHOR
7, OCCUPATION 43, TITLE 31, PLACE 49, FICTIONAL CHARACTER 30, FICTIONAL
CHARACTERS 4.

No table stores the per-category counts. They are implied by the play order.

## Play order and the saved position

A fixed, pre-shuffled list of 750 two-byte entries (category, puzzle number)
decides which puzzle comes next. Every puzzle appears in it exactly once.

| | Wheel of Fortune | Wheel of Fortune 2 |
|---|---|---|
| Play order | file `27F3-2DCF` (CPU `67F3`) | file `28B4-2E90` (CPU `68B4`) |
| Wrap check | `676D: cmpw rr0, #$02ED` | `682E: cmpw rr0, #$02ED` |

The routine at `674E` (`680B` in WoF2) reads a position counter, steps it on
and wraps it after `2ED` (entry 749), then fetches that entry into `D9`
(category) and `DA` (puzzle number). The counter lives in a save slot found by
the game's header ID (`2343` or `2344`), at `FC83` in extended RAM in the traced
run. So the position carries over between sessions: a player keeps getting new
puzzles instead of restarting the list. How long the slot survives on real
hardware is not checked.

## Title animation and a BIOS race

After the legal screen, the title spells "WHEEL OF FORTUNE" on the board in
steps of 18 frames, then asks HOW MANY CONTESTANTS?. Each step waits in the
loop at `4EF0`: stir the random seed from the clock (`673C`), set the
reported events (service `30`, r0 = 1), then get an event (service `2F`). The
caller (`4180`) ends the animation on any event code up to `$82`, so a
press skips it; the step timer posts `$90`.

The animation is sometimes skipped with no input. If the system tick lands
between `3D9A` and `3DA0` in the system-call gate while the main code calls
service `2F`, and the auto-power-off timer expires on that tick, the tick's
call to service `52` takes over the gate (BIOS map, system-call gate). The
main code then runs `52`, which returns r0 unchanged: the `$01` loaded for
service `30` reads as an input event, and the game goes straight to HOW MANY
CONTESTANTS?. The cause is the timing, not any input. Starting the cartridge
with a tap at frame 1200 plays the animation; a tap at 1230 or 1250 skips it
(traced at 1230: the main code asked for `2F` and ran `52`). The experimental
blit interrupt-loss model shifts the timing enough to skip it from a tap at
1200 too. Real hardware should skip it occasionally in the same way.

## Changing the puzzles

**Replace in place.** Overwrite the records with new 36-byte puzzles,
keeping each category's count. No code or table changes, so this works as a
plain IPS or BPS patch (`--patch-file`) or a patch definition file
(`--patch-defs`).

**Add puzzles.** This needs four changes:

1. Write the new records into free space. Both carts have `1689` bytes (160
   records) right after the block at `5E978`, and about 80 KB in all across
   the ROM; the largest run is `5694` bytes at `7A96C`.
2. Point the category start table at the new blocks. A category can move
   anywhere, since the copy crosses banks.
3. Generate a new shuffled play order and raise the `02ED` limit.
4. Find room for the longer play order. Code follows the list in both games,
   so it cannot grow in place. It has to stay reachable through the `4000-7FFF`
   windows. WoF1 has `F35` free bytes at file `30CB` in that bank, which allows
   about 1,960 entries. WoF2 has no free space there, so it needs the order
   moved to another bank (with a bank switch around the lookup) or a more
   compact encoding.

Limits: at most 256 puzzles per category, because the puzzle number is one
byte. Adding a category needs a start entry, a name pointer and a 25-byte
name; the three tables are packed together, so a longer set has to move
somewhere with room. Where the code
holds the category count, and where else (bonus round, high score) puzzles or
categories are referenced, is not yet traced.

**Open questions before a pack ships:**

- Whether the BIOS or game checks a cartridge checksum.
- How an existing save behaves when the play order changes under it (the saved
  position stays valid as long as the new list is at least as long).
- Whether the font has glyphs beyond the characters listed above.

## How this was found

1. `gc-cli dump --fixture wheel-of-fortune-board --region cpu` showed the
   answer, `BIG BROTHERS OF AMERICA`, at RAM `0209` with `F0` for spaces.
2. `gc-cli trace --fixture wheel-of-fortune-menu` with the board taps and
   `--until-write 209-20B` stopped in the copy routine at `5BF4`, reading from
   bank `6E`, page offset `0AD0` (file `5CAD0`).
3. The code before it (`674E-67F2`) gave the category table, the play order
   and the wrap limit. The same byte patterns locate them in WoF2.
