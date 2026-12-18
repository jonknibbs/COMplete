# Jeopardy! clue storage

These notes describe how the Game.com *Jeopardy!* cartridge stores its
categories, clues and accepted responses, worked out in this emulator by
tracing the board as it is drawn. They are the groundwork for a modern clue
pack (PLAN.md item 47). Addresses, banks and bytes are hexadecimal. Nothing
here has been changed in a ROM yet.

## Identity

| Property | Value |
|---|---|
| File | `Jeopardy! (1998) (71-726).tgc` |
| Size | 1,048,576 bytes |
| Header ID | `2371` |
| Cartridge CRC32 | `8C512912` |

The cartridge is 1 MiB, so for a cartridge bank `file_offset = ((bank << 13) &
0xFFFFF) + (CPU_address - window_start)`. The clue data uses banks with bit 7
set (`CD` for file `9A000`); the mask removes it.

## Overview

The clues are plain ASCII, mostly upper case, in one area from file `80000`
to `BBD7E` (245,118 bytes): 450 categories of five clues each, 2,250 clues in
all. A table of 3-byte addresses lists the categories the game can use. A board
is six consecutive entries of that table, so neighbouring categories in the
data appear together on a board (for example RIVERS, LAKES, GET A HOBBY, THE
NEW TESTAMENT, THE LAND DOWN UNDER, RR CROSSING). Category names repeat: there
are 374 distinct names.

## Category and clue format

```text
category  = name 00 clue clue clue clue clue
clue      = text 01 response (02 response)* 02 04
response  = who what text
```

- **Name and clue text** are ASCII with no length byte and no line breaks; the
  game wraps them. The longest name is 30 characters, the longest clue 142
  (average 78).
- **Clue order** is the dollar order: the first clue is the $100 one.
- **`01`** ends the clue text. **`02`** separates responses, and **`02 04`**
  ends the clue. The last clue in the data ends with `02` and then the `FF`
  fill.
- **Each response** starts with two code bytes. The first is the question
  word, the second the verb:

  | First | Meaning | Count | | Second | Meaning | Count |
  |---|---|---|---|---|---|---|
  | `00` | who | 1,424 | | `00` | is | 2,717 |
  | `02` | what | 2,452 | | `01` | was | 768 |
  | | | | | `02` | are | 348 |
  | | | | | `03` | were | 43 |

  For example `00 01 MADAME DU BARRY?` ("Who was…") and `02 02 THE GREAT
  LAKES?` ("What are…"). These meanings come from the data; how the game
  displays or checks them has not been traced.
- **Responses are what the player can type** to be judged correct, so a clue
  lists every accepted wording: 1,108 clues have one response, most of the
  rest two to five, and a few list every order and spelling (`FAITH, HOPE &
  CHARITY?` has 72). The longest response is 46 characters.

Characters used: space, `! " $ % & ' ( ) * + , - . / 0-9 : ; ?`, `A-Z`, and a
few lower-case letters (`LOUIS XV's`). The font's full coverage is not checked.

## Category table

File `48BE` (CPU `88BE`, read through the `8000` window): 421 entries of
3 bytes, big-endian. Each is a 21-bit address with the bank in its top 8 bits
and the page offset in its low 13: entry `19 B9 9B` is bank `CD`, offset `199B`,
file `9B99B` (RIVERS). Routine `613A` (bank `84`) turns entry `n` into a bank and
a CPU address in the `8000` window.

The entries are in data order, but 29 categories are missing: exactly the
ones that cross an 8 KB bank boundary. The reader maps one bank at a time, so
those categories never appear in play. 421 categories (2,105 clues) are
playable.

A second table of 24 addresses follows (`16 80 00`, file `68000`, ...). It
points at what look like compressed pictures, not text.

## How a board is chosen

At `426C` the game takes a free-running byte at `$0112` (incremented on a
regular tick at `586C`), adds a random number from 0 to 19 (`4D4F`), and
retries until the result is below `190` (400). Routine `55FA` then fills the
board list at RAM `0293` with six consecutive entry numbers, wrapping from
400 to 1. A seventh (`02A1`) is written elsewhere, probably the Final
Jeopardy! category. Routine `4F80` makes a separate random pick below 400 and
walks to a clue start, probably for Final Jeopardy!

Because `$0112` is one byte, the first board can start no later than entry
274, so the first round may only ever use entries 0 to 279. Whether other
rounds reach the rest, and what entries 400 to 420 are used for, is not yet
checked. The limit `0190` is in the code at `4279`, `4F93` and `5609`.

## Changing the clues

**Replace in place.** Rewrite categories in the existing area and keep the
table pointing at their starts. Text lengths are free, since nothing stores a
length, but each category must stay inside one 8 KB bank. The simplest pack
keeps 421 table entries and repacks the data so no category crosses a bank
(pad with `FF` before the boundary). That makes all of them playable.

**Add categories.** The ROM has about 360 KB free, including `20282` bytes
straight after the data at `BBD7E` and `23FFE` at `DC002`. That is room for
about 500 more categories at the current average size (545 bytes). The table
cannot grow in place (the picture table follows it) and the selection code
assumes fewer than 400 usable entries, so more categories need:

1. The table moved to free space, with the `88BE` base in `613A` and its bank
   changed.
2. The `0190` limits raised, and the board pick changed to cover the larger
   range, since one byte plus 0-19 reaches only entry 274.

A pack should also keep related categories apart, or deliberately group them,
since a board is six neighbours.

**Open questions before a pack ships:**

- Whether the BIOS or game checks a cartridge checksum.
- How rounds after the first, and Final Jeopardy!, choose their categories,
  and which table entries they can reach.
- How the game uses the who/what and verb codes, and whether typing matches
  exactly (spaces, `&` against `AND`) or loosely.
- The longest clue and name that fit on screen, and the font's characters.
- Whether the game saves anything about which boards were played.

## How this was found

1. `gc-cli run --fixture jeopardy-board` showed the board. Its category names
   are plain ASCII in the ROM, next to each other around `9BB00`.
2. `gc-cli trace --fixture jeopardy-menu` with the board taps and `--log-writes`
   on RAM `0262` showed each name copied by `6325`. A trace from a save state
   just before it led to `613A` and the 3-byte table entry.
3. Searching the ROM for the 3-byte address of RIVERS found the table at
   `48BE`. Watching RAM `0293-029E` found the board list and the selection
   code at `4231-427F`.
4. A parser following the grammar above walks all 450 categories from `80000`
   without a gap.
