# Quiz Wiz question storage

These notes describe how the Game.com *Quiz Wiz - Cyber Trivia* cartridge
stores its questions, worked out in this emulator by tracing the decode into
RAM. They are the groundwork for a modern question pack (PLAN.md item 47).
Addresses, banks and bytes are hexadecimal. Nothing here has been changed in a
ROM yet.

## Identity

| Property | Value |
|---|---|
| File | `Quiz Wiz - Cyber Trivia (1997) (71-524).tgc` |
| Size | 1,048,576 bytes |
| Header ID | `2351` |
| Cartridge CRC32 | `0E018F6A` |

The cartridge is 1 MiB, so for a cartridge bank `file_offset = ((bank << 13) &
0xFFFFF) + (CPU_address - window_start)`. The question data uses banks with bit
7 set (`CD` for file `9A000`); the mask removes it.

## Overview

There are 4,000 questions, 800 in each of five categories, in one area from
file `9B637` to `FE61E` (about 400 KB). Each category is a chain of
variable-length records. The game keeps a current position in each chain and
steps to the next record after each question. It goes back to the start of a
category when it reaches the end marker. Nothing counts the questions or
indexes them, so a category can hold any number of questions.

| Category | Start (file) | Questions |
|---|---|---|
| A: Sports | `9B637` | 800 |
| B: Famous People | `AFC8C` | 800 |
| C: Film and TV | `C51BD` | 800 |
| D: Potpourri | `D8C7E` | 800 |
| E: General Knowledge | `EAF66` | 800 |

The category names on the CATEGORIES screen are drawn as pictures, not text.
The letters are the game's own numbering: `$D0` holds the current category
as `41`-`45`.

## Category start table

File `9B628`, just before the first question: five 3-byte entries, one per
category, each a bank followed by a 16-bit offset in the bank, low byte first:

```text
CD 37 16   D7 8C 1C   E2 BD 11   EC 7E 0C   F5 66 0F
```

At boot (`40BE`), the game reads the table through its byte reader with `F7 =
CD`, `F8 = 1628` and stores the starts at `$0210`-`$021E`. It also either fills the
current positions (`$C1`-`$D3`) from the same table, or restores them from its
save slot (found by header ID `2351`, the call at `405D`). So a player keeps
getting new questions between sessions. Which path the boot takes, and how long
the save survives on real hardware, is not yet checked.

## Record format

```text
23            '#', start of record
LL HH         record length in bytes, including these 4 header bytes
AA            correct answer, ASCII 'A'-'D'
packed text   (length - 4) bytes, a multiple of 3
```

The end of a category is the first byte after a record that is not `#`. The
first four categories end with `%` (`25`); the last ends at `00`. Routine
`57F2`/`5808` checks for `#` and the caller goes back to the category start
when it is missing. So a stale saved position that doesn't land on a `#`
resets to the start of that category, not into garbage.

**Text packing.** Every 3 bytes hold four 6-bit codes, most significant
first (routine `5838-58AA`, writing to RAM from `0243`):

```text
c0 = b0 >> 2
c1 = (b0 & 3) << 4 | b1 >> 4
c2 = (b1 & F) << 2 | b2 >> 6
c3 = b2 & 3F
```

Codes `00-3E` look up the main table at file `7C147` (CPU `8147`). Code `3F` is
an escape: the next code looks up the escape table at file `7C000` (CPU
`8000`) instead (`58AE`).

| Table | Characters |
|---|---|
| Main | `a-i` (`01-09`), space (`0A`), `k-p`, `"` (`11`), `r-z`, `0-5`, `A-P`, `?` (`31`), `R S T`, `. ,` (`35`, `36`), `W`, `'` (`38`), `6-9`; `3E` gives `00`, the string end; `00` and `3D` give `01` |
| Escape | `* _ - ( ) $ & ! / j : % ; #` (`01-0E`), `q` (`11`), `Q` (`31`), `U V` (`35`, `36`), `X Y Z` (`38-3A`) |

The tables hold the same letters at the same codes where both have them: the
escape table fills the gaps the main table gives to punctuation (`j` at `0A`,
`q` at `11`, and so on).

So `j q Q U V X Y Z` and most punctuation cost two codes. Every character
the existing questions use is in one of the tables. There are no accented
letters.

The decoded text is five `00`-terminated strings: the question, then answers A
to D. When the strings end partway through a 3-byte group, the rest of it is
filler, usually `01` and leftover bytes from the authoring tool. The game
ignores them.

**Line layout.** The text is pre-wrapped, with no line-break codes. A
question is laid out in 21-character lines and an answer in 20-character
lines. Where a word wraps, the space is dropped, so the stored text reads
`the gameof basketball?` for "the game / of basketball?". A line that ends
before its last column is padded with spaces (`Which team has the   longest
current      sellout`). A pack tool has to do this
wrapping. The existing questions run from 1 to 8 lines (most 3-5), the answers
from 1 to 5 (almost all 1). Records average 101 bytes; the largest is 205.

The correct answers are spread fairly evenly: A 966, B 1,037, C 1,109,
D 888.

## Changing the questions

Because nothing indexes the records, a pack can rebuild the whole area:

1. Encode each question as a record (wrap, pack, pad to 3 bytes, header).
2. Write each category's records back to back, then a `%` marker.
3. Point the five start-table entries at the categories.

Categories can hold any number of questions and can sit anywhere in the
ROM, since the start table holds a bank for each and the byte reader (`58E1`)
moves on to the next bank at the end of a page. The space available is the
current area (`9B637-FE61E`, about 400 KB, about 4,000 questions at the
current average size), plus `19E1` bytes after it to the end of the ROM. Other
free runs add up to about 43 KB in all, the largest `1B65` bytes at `7A49B`.
More questions than that would need a larger ROM image, which changes how
every bank number maps to the file, so it is not a simple patch.

The category pictures stay as they are, so a pack keeps the five themes unless
it also redraws them.

**Open questions before a pack ships:**

- Whether the BIOS or game checks a cartridge checksum.
- Which boot path restores the saved positions, and what an old save does
  with a new pack (likely a reset to each category's start, see above, unless
  the saved position happens to land on a `#` byte).
- How an 8-line question with long answers fits on the screen (scrolling,
  or the answers move down); the safe limit for new questions.
- Whether any of the game's PCM voice clips belong to particular questions.
  The ones heard so far (right, wrong) are generic.

## How this was found

1. `gc-cli dump --fixture quiz-wiz-question --region cpu` showed the question
   and answers as ASCII at RAM `0243`, with `00` between strings and the answer
   letter at `0242`.
2. `gc-cli trace --fixture quiz-wiz-menu` with the fixture's taps and
   `--until-write 241-244` stopped in the record reader at `5815`, reading bank
   `CD`, offset `1638` (file `9B638`).
3. The routines around it (`57A0-58FE`) gave the record header, the 6-bit
   packing, the two character tables and the end-of-category handling.
   Walking the records from the first gave five chains of 800.
4. The bytes of the five chain starts, searched in the ROM, found the start
   table at `9B628`, and its reader at `40BE`.
