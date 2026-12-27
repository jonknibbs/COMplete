# Quiz Wiz question storage

These notes describe how the Game.com *Quiz Wiz - Cyber Trivia* cartridge
stores its questions, worked out in this emulator by tracing the decode into
RAM. `gc-cli question-pack` uses them to build new questions into a patch
(see "Building a pack"). Addresses, banks and bytes are hexadecimal.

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
CD`, `F8 = 1628` and stores the starts at `$0210`-`$021E`. The current
positions (`$C1`-`$D3`) come from the game's save slot in the console's
battery-backed RAM, found by header ID `2351` (the call at `405D`; `4D7D`
copies the slot to `$C0`-`$DF`). Only when there is no slot yet does the game
make one and fill the positions from the table (`$C4` bit 2 chooses). The slot
is written only when the player leaves through the game's Exit dialog (`41C7`).
After that, a player gets new questions in the next session, and a save made
with the original cartridge is also used with a pack. Switching off during the
first game leaves the slot's positions at zero, so every category starts from
its first question.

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
resets to the start of that category. One that does land on a `#` inside other
data is dangerous: the reader takes the next two bytes as the length and counts
it down by 3 until it is exactly 0, so a garbage length overruns the text buffer
and may never end.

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
question and its answers are all laid out in 21-character lines. Where a word wraps, the space is dropped, so the stored text reads
`the gameof basketball?` for "the game / of basketball?". A line that ends
before its last column is padded with spaces (`Which team has the   longest
current      sellout`). A pack tool has to do this
wrapping. The existing questions run from 1 to 8 lines (most 3-5), the answers
from 1 to 5 (almost all 1). Records average 101 bytes; the largest is 205.

**On the screen** (`592A`-`5A04`), the question and each answer take their number
of lines rounded up to an even number of rows, and a short question gets two more
rows as a gap. There is no scrolling. Not counting that gap, no original question
takes more than 16 rows, so an 8-line question leaves room for four answers of
up to two lines. The longest question with its answers is 265 characters in the
buffer at `0243`, counting line padding and the five string ends.

The correct answers are spread fairly evenly: A 966, B 1,037, C 1,109,
D 888.

## Building a pack

A pack is a text file of questions. The format is described in
`gc_host::question_pack`, with an example in
`crates/gc-host/tests/data/quiz-wiz-sample.txt`:

```text
[Sports]
Q: Which country won the men's football World Cup in Qatar in 2022?
A: France
B: Croatia
C: Argentina
D: Morocco
Answer: C
```

```
gc-cli question-pack build "Quiz Wiz.tgc" questions.txt -o "Quiz Wiz.bps"
gc-cli question-pack export "Quiz Wiz.tgc" -o original.txt    # for your own use only
```

The BPS patch holds the new questions and none of the original ones, so it can be
shared. Named like the cartridge and put beside it, the desktop applies it by
itself; `gc-cli run --patch-file` takes it too. The game asks the questions in
the order of the file. The build:

1. Wraps and packs each question. It lists every question that has a character
   the game lacks, or that breaks the limits above (16 rows, 265 characters).
2. Clears the space of the categories the pack covers and writes the new
   records there, each category followed by a `%`. Categories that are not in
   the file keep their questions.
3. Points the start table at the new categories.
4. Keeps every `#` byte off the places where the original records began, apart
   from records of the same category, by adding filler to the record before. So
   a save from the original cartridge starts a category from its first new
   question or carries on at one of its records.

A category can hold any number of questions. The space for all five is about
412 KB: some 4,000 questions of the original average size. More would need
a larger ROM image, which changes how every bank number maps to the file. The
category pictures stay as they are, so a pack keeps the five themes unless it
also redraws them.

Checked in the emulator with the original BIOS: neither the BIOS nor the game
refuses a changed cartridge, a pack goes back to its first question after its last,
and an old save works (`crates/gc-host/tests/quiz_wiz_pack.rs`).

**Still open:**

- A save made with one version of a pack, then used with another. Step 4 only
  covers the original's positions. About 0.4% of the packed bytes are a `#`, so
  the risk is small, but a published pack should not be changed
  without checking it against the version before.
- Whether any of the game's PCM voice clips belong to particular questions.
  The ones heard so far (right, wrong) are generic.
- A pack has not been run on real hardware.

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
