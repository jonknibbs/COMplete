# Game.com cartridge survey

This is a first-pass survey of the distinct cartridge images in `Roms\`, made
alongside the deeper, game-specific analysis in
[`lights-out-design.md`](lights-out-design.md). It records image identities and
repeatable emulator observations. It is not a full reverse engineering of every
game, a hardware compatibility claim, or a recommendation to patch any ROM.
For a deeper analysis of the first surveyed cartridge, see
[`batman-and-robin-design.md`](batman-and-robin-design.md). Sonic Jam's
frame-rate limits and 60 Hz options are analyzed in
[`sonic-jam-design.md`](sonic-jam-design.md).
For Joust, Defender II, and Sinistar timing and 60 Hz investigation, see
[`williams-arcade-classics-design.md`](williams-arcade-classics-design.md).

## Scope and method

The survey covers all 22 `.tgc` cartridges other than Lights Out. BIOS `.bin`
files are not cartridges and are excluded. `Sonic Jam (USA).tgc` is omitted
because it is byte-for-byte identical to `Sonic Jam (1998) (71-734).tgc`
(same size and SHA-256).

Image size, header ID, and CRC32 are from `gc-cli scan`; SHA-256 was calculated
from each original file. The boot probe used the known-good BIOS images found
in the ROM directory (internal CRC32 `A0CEC361`, kernel CRC32 `E235A589`) and,
for each cartridge, ran:

```powershell
gc-cli --roms ..\Roms run --cart "..\Roms\<cartridge>.tgc" `
    --frames 2000 --tap 1200:30:40:60
```

The stylus input is held at screen coordinate `(30, 40)` from relative frame
1200 for 60 frames. Every run completed with `stopped: Done`. Final CPU cycle
counts varied slightly because instructions can cross vblank boundaries. The
framebuffer CRC32 and final PC below are observations of the emulator at the
end of that run, not descriptions of the displayed scene or proof of
playability. PCs are not bank-qualified.

## Image identities

| Cartridge | Size | Header ID | CRC32 | SHA-256 |
|---|---:|---:|---|---|
| Batman and Robin | 2 MiB | `0A31` | `B336E530` | `30B889C30EDE7F5994D96CF6A4CCCBB5BC2B78864758F0A3ED5147555C768C47` |
| CastleVania - Symphony of the Night (Prototype) | 2 MiB | `0448` | `EEC4E8E3` | `52ED8D82BC838D5D6AD0616E118996906347E4FFAE0C34C9DE4D813EAD9A8FB7` |
| Centipede | 256 KiB | `1A21` | `1A041FF0` | `90A493B173FF308672303EAB16734AC0142134E9D317AE777903030E90C9EC71` |
| Duke Nukem 3D | 2 MiB | `1B2B` | `884568D1` | `FAF6912C5094477FA83A19864F43EB2ACD5929166D8B9267689D6661F5CEB5BD` |
| Fighters MegaMix | 2 MiB | `0426` | `061E943F` | `517666F1A8B0A02E1F97E9EF1C6ED78875D444327BEF4F22E2464D3E47ED1055` |
| Frogger | 1 MiB | `1A18` | `10E4C5CD` | `BC0EE809CCC03F4217051BE774723EBD48B11BEBE1AC3DF937C14C717FA71324` |
| Game.com Internet | 256 KiB | `0313` | `7E721A84` | `B14A3C88296EFD2CE3ED30CA527EF7B3723E901A36632B1B6997C043064A08C6` |
| Henry | 1 MiB | `0932` | `75D3C8D8` | `36E80CACDCA8BAF3A377AB63F6D2D9BF2A9BBD012065A875A1B1C61DB54FC648` |
| Indy 500 | 1 MiB | `1152` | `845ED281` | `58CC3A3A4C33FEC49BB9260AE83650A6D22B1004B4767A61307D197F6E423D5A` |
| Jeopardy! | 1 MiB | `2371` | `8C512912` | `BD0C586BB833FCF689E516F22E3B408E3B510ACC34FDE7D926D6AD7F8E7DD128` |
| Lost World, The - Jurassic Park | 2 MiB | `0A42` | `B422C5F8` | `8BA2C0395E0905EBEA0D4F5A04532EC53D97EA375EBE7857E733FA087305E171` |
| Monopoly | 2 MiB | `3105` | `D6A65A07` | `9816AB1E5D06F99C2B027BD3E9991C7CDA8BF2DC3AEAFD0B2C5573EBB76F2AE0` |
| Mortal Kombat Trilogy | 1792 KiB | `0914` | `72893A77` | `9EEA16B915FEC0C33A51D2CB1A5C4EB8DAC744410067FA7357744DFE9203C5BD` |
| Quiz Wiz - Cyber Trivia | 1 MiB | `2351` | `0E018F6A` | `A27BE383F58F055EDE7028EE2E385ABD0D3764F4210B5EE57496650F1614B8FF` |
| Resident Evil 2 | 1792 KiB | `1B3A` | `4F09457D` | `7AA5428B350C52B61D842A9386460CFA90BE9771F0267FDBDEA540A0E7A5B51B` |
| Scrabble | 2 MiB | `3114` | `4D4AD909` | `3C559B1818D9EA5030C864F813339C59E00F439F54DF1AB6E01EE6E4AFC5C8FF` |
| Sonic Jam | 2 MiB | `0432` | `8B4A63F9` | `72EC035F7225AD962639DBC07A9AD712D1E94A07C30EA7714FC5D772B3F06ABE` |
| Tiger Casino | 1792 KiB | `3011` | `BA698142` | `AE604E45CFE8FF7F20F9EB4C3C1DD888BAA7F81AB01EE3263F8A84BF7488CB34` |
| Tiger Web Link | 256 KiB | `0000` | `4C13E65B` | `50CF190D108197E857AFF4484A43C1DE417B9F3C0CEAFD0210846D46E2A31347` |
| Wheel of Fortune | 512 KiB | `2343` | `048347A0` | `B5ABF503ACCCE033B84F38DD2D2D6CB363B2AE9F09904C5035C1A3904B7EF4F2` |
| Wheel of Fortune 2 | 512 KiB | `2344` | `B91E2E32` | `599EE41FEBCBC56BFA62881FD91E494AA1338CD782008E39EB32FE41F3E87A78` |
| Williams Arcade Classics | 1 MiB | `1A15` | `F894065D` | `53C07D5D086D0A4A435907271880FAE5C718A8BDF8A7B95552C89FBCF49B53F2` |

## Common boot-probe results

Each row is the final state after 2,000 frames with the input and BIOS described
above. The screen CRC is useful for repeating this exact emulator check; it is
not a visual comparison against hardware.

| Cartridge | Final PC | Framebuffer CRC32 |
|---|---:|---|
| Batman and Robin | `41F9` | `EF5D5D2B` |
| CastleVania - Symphony of the Night (Prototype) | `6442` | `863E3D8F` |
| Centipede | `4B80` | `F484414F` |
| Duke Nukem 3D | `36D2` | `0728841B` |
| Fighters MegaMix | `5B72` | `8F06E37B` |
| Frogger | `4BC0` | `E928E9E4` |
| Game.com Internet | `5C99` | `C186038E` |
| Henry | `36CF` | `ADBBA7CB` |
| Indy 500 | `4465` | `8B2BC6B2` |
| Jeopardy! | `6100` | `46A72C9E` |
| Lost World, The - Jurassic Park | `470A` | `EA8A00F8` |
| Monopoly | `4411` | `B25F42E4` |
| Mortal Kombat Trilogy | `6E62` | `034873DF` |
| Quiz Wiz - Cyber Trivia | `5FA3` | `A3DFCD0D` |
| Resident Evil 2 | `62AA` | `6B3DF80A` |
| Scrabble | `70B8` | `53587F90` |
| Sonic Jam | `46FF` | `FBB05F43` |
| Tiger Casino | `5900` | `BAC91390` |
| Tiger Web Link | `5BF8` | `F181534D` |
| Wheel of Fortune | `2148` | `BD618768` |
| Wheel of Fortune 2 | `213E` | `BD618768` |
| Williams Arcade Classics | `2145` | `61707966` |

The matching Wheel of Fortune framebuffer CRCs at this checkpoint are an
observation only; they do not establish that the ROMs or their game behavior
are identical.

## Limits and next analysis

The Lights Out document's addresses, state layout, timer observations, and
experimental patch are specific to its ROM. Reusing its offsets or timer
change on another cartridge would be unsafe.

The CPU address alone does not identify a cartridge byte: each 8 KiB MMU
window can map a different bank, and the cartridge slot also matters. A raw
disassembly at file offset `0x20` is therefore not a general way to find the
launch code. The current CLI's trace output does not include pre-instruction
MMU values or the selected cartridge slot, so a title-specific analysis needs
bank-qualified tracing before identifying routines or proposing patches.
Similarly, the fixed boot probe above does not test each game's controls,
gameplay loop, frame pacing, audio, saves, or endings.

For a full per-game design and patching note, repeat the Lights Out workflow
for one identified revision at a time: capture its image and BIOS identities,
record bank-qualified execution and input scenarios, locate the actual
animation or gameplay update loop, and compare before/after behavior. No
general refresh-rate patch has been established for these cartridges.

## Sound-source audit (first pass)

The new `gc-cli audio-profile` command watches every sound-register write,
accounts for active generator time and direct-DAC write intervals, and reports
the code location and `rr2` pointer mapping at each DAC write site. It does not
save PCM or dump ROM bytes. For the table below, each image was cold-booted,
launched with `--tap 1200:30:40:60`, and measured over frames 1200-2000:

```powershell
cargo run -p gc-cli -- --roms ..\Roms audio-profile `
    --cart "..\Roms\<cartridge>.tgc" --frames 2000 --from-frame 1200 `
    --tap 1200:30:40:60
```

The 13.39-second window is a repeatable startup/initial-gameplay probe, not a
representative recording of every game mode. `SG0/SG1` columns are the
approximate share of measured machine cycles with that generator enabled and
its time constant valid. DAC counts include kernel/BIOS and cartridge writes;
the listed dominant writer is its mapped code location, not necessarily the
only source of a game's sound. `—` means no valid enabled tone period was
observed in this window. All 22 distinct cartridges from the image survey are
listed; the duplicate Sonic Jam image and Lights Out are excluded as above.

| Cartridge | SG0 / SG1 active | SGDA writes | Dominant writer code |
|---|---:|---:|---|
| Batman and Robin | — / — | 60,408 | Cart1 + `0x041764` |
| CastleVania - Symphony of the Night (Prototype) | 15.26% / 52.22% | 17,574 | Kernel + `0x00558E` |
| Centipede | 15.03% / 15.11% | 17,609 | Kernel + `0x00558E` |
| Duke Nukem 3D | 7.30% / 7.30% | 23,815 | Kernel + `0x00558E` |
| Fighters MegaMix | 34.01% / 33.29% | 19,241 | Kernel + `0x00558E` |
| Frogger | — / — | 17,521 | Kernel + `0x00558E` |
| Game.com Internet | — / — | 17,521 | Kernel + `0x00558E` |
| Henry | — / — | 68,360 | Cart1 + `0x10179F` |
| Indy 500 | — / — | 56,086 | Cart1 + `0x101C8F` |
| Jeopardy! | 36.01% / 40.89% | 17,575 | Kernel + `0x00558E` |
| Lost World - Jurassic Park | 18.37% / 43.20% | 27,610 | Kernel + `0x00558E` |
| Monopoly | 23.07% / 21.41% | 17,586 | Kernel + `0x00558E` |
| Mortal Kombat Trilogy | — / — | 68,205 | Cart1 + `0x041B7D` |
| Quiz Wiz - Cyber Trivia | — / — | 62,632 | Cart1 + `0x101FAA` |
| Resident Evil 2 | — / — | 51,234 | Cart1 + `0x04134E` |
| Scrabble | 15.01% / 15.09% | 17,574 | Kernel + `0x00558E` |
| Sonic Jam | 67.11% / 63.12% | 17,565 | Kernel + `0x00558E` |
| Tiger Casino | 32.02% / 32.02% | 34,013 | Kernel + `0x00558E` |
| Tiger Web Link | 66.38% / 66.38% | 17,587 | Kernel + `0x00558E` |
| Wheel of Fortune | — / — | 61,602 | Cart1 + `0x081DFD` |
| Wheel of Fortune 2 | — / — | 61,603 | Cart1 + `0x081CCC` |
| Williams Arcade Classics | — / — | 65,581 | Kernel + `0x00558E` |

### Findings

- The chip is the real resolution ceiling for wavetable sound: SG0/SG1 are
  4-bit, 32-step tables; SG2 is noise. SGDA is an 8-bit direct DAC. The
  emulator's 48 kHz, 16-bit mono stream is only the host output format and
  cannot restore detail absent from the source or chip.
- In the measured scenes, 11 of 22 games enabled at least one wavetable
  channel. None enabled SG2 with a valid period. This does not rule out other
  channels or content in scenes that were not reached.
- The first pass measured direct DAC streams at a median write interval of
  831-832 CPU cycles (about 6.65 kHz). That was before timers moved to the
  fitted 5 MHz peripheral clock (commit `8797355`, 2026-11-22). The same probe
  now gives 690 CPU cycles, which is 625 peripheral cycles: exactly 8,000 Hz.
  The second pass below uses the current timing.
- Mortal Kombat Trilogy's dominant cart writer is at `Cart1+0x041B7D`. Its
  disassembly selects between `@rr2` and `(rr2)+` reads, then uses `swap` and
  shifts before writing SGDA. At this site, consecutive DAC writes use the
  same `rr2` address 25,144 times and the next byte 25,143 times, with no other
  pointer movement. The pointer spans `Cart1+0x093038..0x09926F`. This is strong
  evidence of two 4-bit codes per byte. The third pass showed these codes are
  ADPCM steps, not samples (see below). That writer emits 256 distinct DAC
  codes in the measured window.
- Resident Evil 2 has a similar cart-side writer at `Cart1+0x04134E`. Its
  pointer spans `Cart1+0x0E4ABD..0x0E8C0B`; same-address and next-byte
  transitions were 16,719 and 16,718, with no other movement. It emits 180
  distinct DAC codes (`0x3C..0xFF`). Like MKT's, these are 4-bit ADPCM codes
  decoded to 8-bit levels (third pass), not packed 4-bit samples.
- The kernel writer at `Kernel+0x00558E` appears in all profiles, and several
  games contain closely matching cart-side playback routines. Whole-window
  DAC value diversity therefore mixes BIOS and game sources. The per-writer
  pointer and output-code statistics are more useful than the aggregate count.
- These two traced sample loops showed two 4-bit codes per byte. The third
  pass (below) found what the codes are: ADPCM steps decoded to 8-bit levels,
  not 4-bit samples. So the stored sound is compressed 8-bit audio, not
  4-bit audio, and the conclusion first drawn here (that these streams hold
  only 4 bits of detail per sample) was wrong.

## Sound-source audit (second pass: in-game scenes)

The first pass only measured startup. The second starts from each fixture's
end state (`tests/fixtures/`), which reaches menus, levels, fights and races,
and measures 1200 frames (20.1 s) with no further input:

```sh
gc-cli audio-profile --fixture <name> --frames 1200
```

The table lists the busiest scene for each cart. `SG0 / SG1` is the share of
cycles with that generator on and a valid period; the rate is the median
direct-DAC write interval.

| Cartridge (fixture) | SG0 / SG1 active | Direct SGDA writes | DAC rate | Source |
|---|---:|---:|---:|---|
| Batman and Robin (`batman-level1`) | 98.5% / 98.5% | 1,562 | — | Wavetable streaming (below) |
| CastleVania (`castlevania-entrance`) | 85.8% / 81.7% | 11,903 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Centipede (`centipede-classic-play`) | 15.2% / — | 8,997 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Duke Nukem 3D (`duke-level1`) | 45.7% / 22.7% | 79,652 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Fighters MegaMix (`fighters-megamix-fight`) | 27.7% / 36.5% | 98,832 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Frogger (`frogger-gate-play`) | 62.3% / 4.8% | 7,414 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Henry (`henry-menu`) | — / — | 162,731 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Indy 500 (`indy-500-race`) | 88.2% / 88.2% | 15,433 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Lost World (`lost-world-level1`) | 53.4% / 54.6% | 89,443 | 9.8 kHz | 8-bit PCM, one byte per sample |
| Monopoly (`monopoly-board`) | 73.6% / 65.7% | 15 | — | |
| Mortal Kombat Trilogy (`mkt-street`) | — / — | 67,753 | 8.0 kHz | 4-bit ADPCM (third pass) |
| Quiz Wiz (`quiz-wiz-question`) | — / — | 4,000 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Resident Evil 2 (`re2-intro`) | — / — | 8,471 | 8.0 kHz | 4-bit ADPCM (third pass) |
| Sonic Jam (`sonic-jam-level1`) | 98.6% / 88.8% | 1 | — | |
| Tiger Casino (`tiger-casino-menu`) | 99.4% / 97.0% | 2 | — | |
| Williams: Defender (`williams-defender-play`) | 68.3% / — | 38,715 | 8.0 kHz |  4-bit ADPCM (third pass) |
| Williams: Joust (`williams-joust-play`) | 47.8% / 47.8% | 2,294 | — | Wavetable streaming (below) |
| Williams: Robotron (`williams-robotron-play`) | — / — | 84,302 | 8.0 kHz |  4-bit ADPCM (third pass) |

Scenes that made no sound-register writes at all in 1200 frames, because
they wait for input: every Scrabble and Wheel of Fortune (1 and 2) fixture,
`jeopardy-board`, `quiz-wiz-menu`, the Tiger Casino tables, `internet-menu`,
`web-link-linking`, `mkt-select`, `indy-500-menu`, `re2-title`,
`centipede-menu`, `fighters-megamix-mode` and the CastleVania title and menu.

### Findings

- **8 kHz is the common rate.** Nearly every direct-DAC stream runs at a
  625-peripheral-cycle timer period (8,000 Hz). Lost World uses 510
  (9,804 Hz).
- **Lost World stores 8-bit PCM.** Its writer at `Cart1+0x0416E5` reads
  `mov r0,(rr2)+` and writes `r0` straight to SGDA, stepping `MMU3` to the
  next bank when `rr2` leaves the 8 KiB window. `rr2` advanced by one byte on
  89,373 of 89,413 writes, and the stream used 228 distinct codes. This is the
  first title found with one full byte per sample (Quiz Wiz's startup sound
  is the other, third pass). The rest store 4-bit
  ADPCM (third pass), which also decodes to 8-bit levels.
- **Batman and Joust stream sound through the wavetables.** The same driver is
  in both (`Cart1+0x041E3F` in Batman, `Cart1+0x100C75` in Williams). On each
  timer tick it writes `SGC`, one SGDA byte, then 32 bytes from ROM into SG0
  and SG1 wave RAM (`SG0W0..SG1W14`), with both generators on the same period
  (`0x278`). The wave RAM holds a moving window of 4-bit samples, not a fixed
  instrument. Two consequences: the emulator's result depends on when the
  wave RAM writes land relative to each generator's step position, and the
  "wavetable smoothing" idea in item 27 would blur this audio, so it must stay
  off for these carts.
- **SG2 stayed silent.** No fixture enabled SG2 with a valid period, so there
  is still no game data for checking the noise generator.
- **Wavetable-only scenes.** CastleVania's corridor, level 1 and lower room,
  Sonic Jam level 1, Monopoly and Tiger Casino play almost entirely through
  SG0/SG1, so their sound is note data played on the two tone generators.
  These are the candidates for the "wavetable sources" study in item 26.

## Sound-source audit (third pass: sample decoders)

The second pass found 8 kHz direct-DAC streams in most carts but not how they
are stored. Each dominant writer was read in the disassembler, and its `rr2`
movement taken from the second-pass profiles. Measured 2026-12-16.

**One decoder.** The BIOS has a sample player at `Kernel+0x00558E`, and almost
every cart carries a byte-identical copy (only branch targets differ). Found in
every cart image except Game.com Internet. It runs from the timer interrupt
and acts on every third tick (`$AC` counts down from 3), giving 8,000 Hz:

1. Write the current level (`$B0`) to SGDA.
2. Take the next 4-bit code: a flag (`$A8` bit 2) alternates between the high
   nibble of the next byte (`(rr2)+`, `swap`) and the low nibble of the same
   byte (`@rr2`). When `rr2` passes `$7FFF` it wraps to `$6000` and the
   bank in `MMU3` moves on by one.
3. Decode it: the code's low bit is the sign, its other three bits a magnitude.
   The magnitude, ORed with a step-size context, indexes a 128-byte table of
   word entries at CPU `$36D4` (`Kernel+0x0056D4`; bank 1 maps the BIOS while
   these play, so cart copies use the BIOS table too). Each entry holds a step
   and the next context. The step is added to or subtracted from `$B0`,
   clamped to `0x00..0xFF`.

The table has 8 contexts of 8 magnitudes. Large magnitudes move the context
up, to larger steps; small ones move it down. This is adaptive DPCM: 4 bits
per sample, decoding to 8-bit levels. Its values are not reproduced here.

**Who uses it.** The dominant writer of every 8 kHz stream measured in the
second pass is this decoder, either the BIOS copy or the cart's own. In each,
`rr2` stays on a byte for one write and steps for the next, about 50/50:

| Cartridge (fixture) | Writer | Writes | `rr2` same / +1 / other |
|---|---|---:|---|
| CastleVania (`castlevania-entrance`) | `Cart1+0x040D27` | 11,892 | 5,946 / 5,940 / 5 |
| Centipede (`centipede-classic-play`) | `Cart1+0x040B9C` | 8,874 | 4,437 / 4,436 / 0 |
| Duke Nukem 3D (`duke-level1`) | `Cart1+0x040820` | 76,757 | 38,376 / 38,360 / 20 |
| Fighters MegaMix (`fighters-megamix-fight`) | `Cart1+0x0413AD` | 93,502 | 46,746 / 46,736 / 19 |
| Frogger (`frogger-gate-play`) | `Cart1+0x040BDA` | 7,412 | 3,706 / 3,705 / 0 |
| Henry (`henry-menu`) | `Cart1+0x10179F` | 160,638 | 80,318 / 80,311 / 8 |
| Indy 500 (`indy-500-race`) | `Cart1+0x101C8F` | 15,172 | 7,586 / 7,584 / 1 |
| Quiz Wiz (`quiz-wiz-question`) | `Kernel+0x00558E` | 3,190 | 1,595 / 1,590 / 4 |
| Williams: Defender (`williams-defender-play`) | `Kernel+0x00558E` | 56,800 | 28,400 / 28,393 / 6 |
| Williams: Robotron (`williams-robotron-play`) | `Kernel+0x00558E` | 83,248 | 41,624 / 41,620 / 3 |

MKT (`Cart1+0x041B7D`), RE2 (`Cart1+0x04134E`), Batman's one SGDA byte per
tick (`Cart1+0x041764`) and the Wheel of Fortune writers (`Cart1+0x081DFD`,
`Cart1+0x081CCC`) are the same decoder.

**Raw 8-bit PCM.** Two writers send one ROM byte per sample straight to SGDA:
Lost World's (second pass) and Quiz Wiz's startup sound at `Cart1+0x101FAA`
(`mov r0,(rr2)+`, `mov SGDA,r0`; 14,487 of 14,493 writes stepped `rr2` by one
byte in the first-pass startup window). Sonic Jam's Timer 1 player
(`20:5D68` = `Cart1+0x041D68`, `docs/sonic-jam-design.md`) is a third: it reads
`(rr2)+` and writes the byte to SGDA on every other tick, at 9.8 kHz like Lost
World. It plays only on events such as a jump (`sonic-jam-level1` made one
SGDA write with no input). From `sonic-jam-jump`, which ends just after A is
pressed, 1200 frames give 3,024 writes from `Cart1+0x041D7F`, `rr2` +1 on
2,946 of them, under SG0/SG1 music.

**Quiz, game-show, word, board and casino scenes.** Their earlier fixtures all wait
for input, so sixteen fixtures now end just after the input that starts a sound,
and were measured the same way (1200 frames, no further input):

| Fixture | Scene | Writer | Writes | Source |
|---|---|---|---:|---|
| `quiz-wiz-right` | Right answer: animation and voice | `Cart1+0x101FAA` | 15,671 | 8-bit PCM |
| `quiz-wiz-wrong` | Wrong answer: animation and voice | `Cart1+0x101FAA` | 10,965 | 8-bit PCM |
| `jeopardy-clue` | Clue, computer player buzzes in, CORRECT! | `Cart1+0x1017C2` | 24,408 | 4-bit ADPCM |
| `tiger-casino-trex-spin` | T-Rex Slots reels spinning and stopping | `Cart1+0x04199A` | 23,202 | 4-bit ADPCM |
| `tiger-casino-blackjack-deal` | Black Jack deal | `Cart1+0x04199A` | 6,024 | 4-bit ADPCM |
| `wheel-of-fortune-spin` | Wheel spin, lands on $300 | `Cart1+0x081DFD` | 9,945 | 4-bit ADPCM |
| `wheel-of-fortune-letter` | B called, two revealed | `Cart1+0x081DFD` | 9,968 | 4-bit ADPCM |
| `wheel-of-fortune-2-spin` | Wheel spin, lands on FREE SPIN | `Cart1+0x081CCC` | 11,518 | 4-bit ADPCM |
| `wheel-of-fortune-2-letter` | B called (a miss), computer player spins and calls S | `Cart1+0x081CCC` | 16,054 | 4-bit ADPCM |
| `scrabble-word-submit` | LIFT submitted and scored | `Cart1+0x0415BC` | 25,051 | 4-bit ADPCM |
| `monopoly-roll` | Dice roll, car moves to Income Tax | `Cart1+0x04191D` | 6,839 | 4-bit ADPCM, with SG0/SG1 music |
| `monopoly-pay-tax` | PAYING TAX $200 animation | `Cart1+0x04191D` | 12,660 | 4-bit ADPCM, with SG0/SG1 music |
| `tiger-casino-fruit-spin` | Slots O'Fruit reels spinning and stopping | `Cart1+0x04199A` | 21,998 | 4-bit ADPCM |
| `tiger-casino-poker-deal` | Video Poker deal | `Cart1+0x04199A` | 8,680 | 4-bit ADPCM |
| `tiger-casino-war-deal` | Video War deal, You Lose! | `Cart1+0x04199A` | 11,784 | 4-bit ADPCM |
| `tiger-casino-roulette-spin` | Roulette spin, lands on 21 | `Cart1+0x04199A` | 51,723 | 4-bit ADPCM |

Quiz Wiz's voice clips are its 8-bit PCM player, the same one as its startup
sound (`rr2` +1 on every write). The others use their copies of the ADPCM
decoder. Monopoly plays its music on SG0/SG1 (about 60-70% of cycles) under
the samples; none of the other fifteen used SG0 or SG1, and none of the
sixteen used SG2. Scrabble's sound is all
around the submitted word: by `scrabble-first-word`'s end (CONTINUE?) it is
over, which is why that fixture measured silent.

### Findings

- **No direct-DAC stream holds 4-bit samples.** Every stream measured is
  either 4-bit ADPCM decoding to 8-bit levels, or 8-bit PCM. The first pass's
  "packed 4-bit samples" reading of MKT and RE2 is corrected above.
- **The emulator already outputs the decoded signal.** The decoder runs as game
  code, so SGDA receives decoded 8-bit levels at 8 kHz. Upsampling and
  filtering in item 27 should work on that stream; nothing is gained by
  decoding the ROM data on the host.
- **ADPCM error is in the source.** Adaptive step sizes make the decoded wave
  overshoot and lag on fast edges (slope overload) and add small steps on
  quiet passages (granular noise). That is how the games sounded on hardware;
  any de-noising is an enhancement, off by default.
- **Coverage:** every game in the survey now has a fixture in a scene that
  plays sound. The two utility carts, Game.com Internet and Tiger Web Link,
  have none (their fixtures measured silent), and Lights Out is outside the
  survey. SG2 has still not been seen in use, so the noise generator remains
  unchecked against game data.

The fourth pass (below) compares the output with recordings of a real
console.

## Sound-source audit (fourth pass: hardware recordings)

Method (2026-12-19): the soundtracks of the real-hardware videos in
`reference/` (see [hardware-reference-videos.md](hardware-reference-videos.md))
were compared with the emulator's raw mix (`gc-cli run --audio`) for the same
sounds. The videos were filmed with a camera, so their sound is the console's
speaker heard through a microphone and an AAC encoder, not a line-out capture.
The analysis scripts were scratch work; the method is reproducible from the
description here.

- **Speaker frequency response.** Two independent pairs give the same
  answer. The BIOS boot speech (`boot_up.mp4` 7.2-14.5 s, aligned by envelope
  cross-correlation with the emulator's first 7.3 s; all DAC) and Batman and
  Robin's level 1 music (`reference/batman-tempo/hw_level1.wav` against
  `emu_level1.wav`; all wavetable). Third-octave long-term spectra, hardware
  over emulator, normalised at 1 kHz:

  | Band | 100 Hz | 250 Hz | 500 Hz | 1.6 kHz | 2 kHz | 3.2 kHz | 4 kHz | 5 kHz | 6.3 kHz | 8 kHz | 10 kHz | 12.7 kHz | 16 kHz |
  |---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
  | Boot speech | +1.4 | +1.8 | +0.4 | -0.6 | -1.9 | -4.4 | -5.9 | -7.5 | -9.4 | -11.0 | -12.5 | -14.1 | -18.3 |
  | Batman music | +0.7 | +1.9 | -4.3 | -1.6 | +0.8 | -5.0 | -8.3 | -7.3 | -10.7 | -14.4 | -15.2 | (codec) | |

  Flat within about 3 dB from 100 Hz to 1.6 kHz, then about 6 dB per octave:
  a first-order low-pass near 2.2 kHz (the boot speech fits 2.3-2.6 kHz, the
  quieter Batman music about 1.8 kHz). There is no sign of the 400 Hz
  high-pass the Speaker profile used to guess. The Speaker output profile now
  uses this response (`gc_host::audio_output`). Below 100 Hz the recordings
  are room noise; the host's 80 Hz AC coupling is kept. Whether the roll-off is
  the speaker or an RC filter before it (which would also reach the headphone
  jack) needs a headphone capture.
- **Tone and DAC levels.** Fighters MegaMix alternates DAC sound with SG0/SG1
  sound effects within seconds. Classified by spectral flatness (150-3000 Hz;
  tones below 0.02, DAC streams above 0.15, which separates the emulator's own
  windows by their SGC mode), the tone windows are 8.2 dB louder than nearby
  DAC windows on hardware and 2.5 dB in the emulator (after the measured
  speaker filter): tones about 6 dB, twice, louder against the DAC on
  hardware. Lost World's two videos give +3.9 and +6.5 dB against +1.2 dB in
  the emulator, but the emulator run caught too little PCM to rely on. The
  hint that the hardware weights tones about twice as heavily against the DAC
  is not firm enough to rescale the core mixer: a phone microphone's gain
  control and the different scenes leave several dB of doubt. The mixer keeps
  the manual's nominal scale.
- **Clipping.** Loud tone mixes exceed the mixer's range (Batman and Robin
  clips 1,010 samples in 1,200 frames in Accurate). Whether the hardware's
  analog stage clips there cannot be told from a speaker recording; the
  Speaker and Clean profiles round such peaks off with their soft limiter.
- **SG2 noise.** No game in the survey enables SG2, so there is nothing to
  calibrate it against; it stays experimental. The MiSTer core, from its own
  hardware capture, steps it every `n + 1` peripheral cycles
  ([fpga-alignment-plan.md](fpga-alignment-plan.md)).
- **Write timing.** Sound register writes land at the start of their
  instruction, at most one instruction (2-4 µs) early, and as a constant
  offset per writer, so there is no jitter to model
  ([technical-reference.md](technical-reference.md) 6.5).

### Music drivers

`audio-profile` now lists the code that writes the tone periods and wave RAM.
Run on a music scene of each game, then with the period writer's bytes
compared across the cart images (a search for its `SG0TH`/`SG0TL` store,
`b8 46 b9 47`, then the 128 bytes before it):

| Driver | Carts | Writers (Cart1 offset, SG0 and SG1) |
|---|---|---|
| Tiger music driver, 1997 revision (91% alike with the later one) | Batman and Robin, Lost World, Sonic Jam, Tiger Web Link | Batman `041BF0`/`041C80`, Lost World `04143C`/`0414CB`, Sonic Jam `041AD6`/`041B65` |
| Tiger music driver, later revision (95-96% alike with each other) | CastleVania, Centipede, Duke Nukem 3D, Fighters MegaMix, Frogger, Jeopardy!, Monopoly, Resident Evil 2, Scrabble, Tiger Casino | Duke `040CB4`/`040D46`, FMM `04182B`/`0418C1`, Monopoly `041D92`/`041E28`, CastleVania `0411A1`/`041237` |
| Engine tone written every frame | Indy 500 | `103771`-`10377F` (13,215 writes in 15 s) |
| Wave RAM streaming (second pass) | Batman and Robin (sound effects), Williams Arcade Classics | Batman `041E52`..., Williams `100C75` |
| No tone music | Game.com Internet, Henry, Lights Out, MKT, Quiz Wiz, Wheel of Fortune 1 and 2 | DAC only, or silent |

So one sequencer plays the music of 15 of the 24 cart images. It sets each
channel's period (12 bits) and a 4-bit volume (only 0-15 of the 5-bit range
is ever used); in Batman and Robin its note tick is Timer1's. Its note data is therefore a real note-event source, a higher-level
description than the generated waveform. A re-synthesis mode does not need
the data format decoded: logging the driver's writes to the period and volume
registers while a game runs yields channel, pitch, volume and duration for
every note, without reading or keeping ROM data. That is the route for item
27's optional re-synthesis; it has not been built.

## CPU load and frame pacing (first pass)

`gc-cli profile --all-carts --frames 600` profiles every distinct cartridge
from a cold boot with the `smoke` default input (tap the cartridge at frame
1200, then press A every 300 frames). It counts vblanks 2400-3000 and prints
one row per cartridge. It reports a page flip when LCDC bit 6 differs from the
previous vblank, which is one game update for games that double-buffer. A
single cartridge's full report (`profile --cart X`) prints the same flip line
with a histogram of vblanks per update.

Almost every title shows 99-100% "running", because the BIOS and most games
busy-wait (poll events or timers) instead of halting. The running share alone
cannot tell idle from overloaded games. The flip rate does: repeating the run
at `--overclock 2` shows which games are limited by the CPU.

| Cartridge | flips/s 1x | usual pace 1x | flips/s 2x | Reading |
|---|---:|---:|---:|---|
| Batman and Robin | 35.6 | 1 | 30.2 | Different scenes at 1x and 2x; gameplay pacing is in `batman-and-robin-design.md` |
| Centipede | 16.1 | 2 | 50.5 | CPU-bound |
| Frogger | 15.8 | 2 | 40.5 | CPU-bound (see `frogger-design.md`) |
| Monopoly | 27.4 | 2 | 45.1 | CPU-bound |
| Mortal Kombat Trilogy | 20.7 | 2 | 20.0 | Paced at about 20 updates/s |
| Resident Evil 2 | 17.7 | 3 | 17.7 | Paced (every third vblank) |
| Scrabble | 6.0 | 7 | 6.0 | Paced |
| Sonic Jam | 5.6 | 5 | 11.9 | CPU-bound (see `sonic-jam-design.md`) |
| Tiger Casino | 10.2 | 6 | 10.2 | Paced |
| Williams Arcade Classics | 16.1 | 3 | 14.8 | Mixed; see `williams-arcade-classics-design.md` |
| CastleVania - Symphony of the Night | 11.2 | 4 | 7.5 | Different scenes; needs a fixed save state |

Titles not listed showed no or very few page flips in this window (menus,
static screens, or single-buffered drawing): Duke Nukem 3D, Fighters MegaMix,
Game.com Internet, Henry, Indy 500, Jeopardy!, Lights Out, The Lost World,
Quiz Wiz, Tiger Web Link, and both Wheel of Fortune titles.

Limits: the cold-boot window reaches different scenes at different speeds, so
rows that change scene between 1x and 2x are not comparable. Confirm a
candidate by profiling from a fixture or save state at both speeds before
writing a patch. A CPU-bound game that speeds up when overclocked also plays
faster unless its movement is time-based, which is why overclocking needs the
per-game database to flag such titles.

## Frame pacing in gameplay (second pass)

The titles the first pass could not read were measured from gameplay: a
fixture, or a save state taken at 1x once play had started, then run the
same way at 1x, 2x and 4x (some at 1.5x too). Double-buffered games were
compared by page flips (`profile --load-state S --overclock N`). Single-buffered
ones were compared by the calls of their per-update routine in the profile, or
by how long something on screen takes: a wheel spin, a timer count, the
cursor blink. Comparing screen changes per second from `run --dump-frames`
helped too, but runs that wander down different random paths make it noisy.

| Cartridge | Scene measured | Result | Class |
|---|---|---|---|
| CastleVania - Symphony of the Night | First stage, walking right | 16.7-17.0 flips/s at 1x, 1.5x, 2x and 4x | Paced |
| Duke Nukem 3D | First level, under attack | Per-update routine `cart1:040389` called 169 times in 600 frames at 1x, 172 at 2x | Paced |
| Fighters MegaMix | 1P fight, stage 1 | 22.2 flips/s at 1x and 4x, 23.3 at 2x; fight clock identical | Paced |
| Game.com Internet | Dialling the mock service | Same timeline at 1x and 4x; cursor blinks 2.0/s at every speed | Paced |
| Henry | Game board, first turns (fixture `henry-board`) | Tile and clue animations step every 9 frames at 1x, 2x and 4x | Paced |
| Indy 500 | Race, accelerating | 10.2 flips/s (every sixth vblank) at 1x, 2x and 4x | Paced |
| Jeopardy! | Clue left to time out | Identical screen sequence and change rate at 1x, 2x and 4x | Paced |
| The Lost World | First trail stage | 28.6 flips/s at 1x, 44.1 at 1.5x, 53.8 at 2x; the player is worn down sooner | CPU-bound |
| Mortal Kombat Trilogy | Street fight (fixture `mkt-street`) | Fight clock reads the same at the same frame at 1x and 4x | Paced |
| Quiz Wiz | First question | Timer counts down at the same rate at 1x and 4x | Paced |
| Tiger Web Link | Linking animation | 5.4, 10.7 and 21.2 screen changes/s at 1x, 2x and 4x | CPU-bound |
| Wheel of Fortune (1 and 2) | Spin | The spin settles at the same frame at 1x and 4x; where it stops is random | Paced |

Henry looked unresponsive at first: on each turn the game waits for a tap on
HENRY (the top-right panel), which shows and speaks the clue; only then do the
tiles take taps. Its touch table at `6B7E` maps the BIOS's 16-pixel touch
cells (13 across) to tiles `01`-`10`, HENRY `11` and EXIT `12`.

Page flips are a poor measure for the fighting games: the fixtures run
without input, so the fights take different paths at each speed and the flip
count swings (MKT's street fight: 17.7 to 29.9 flips/s). Their fight clocks
are the reliable measure.

The Lost World at 3x and 4x reached other scenes (a death, the vehicle screen)
within the window, so those rows were left out. In Duke Nukem 3D the screen
changes less often at higher speeds (19.7/s at 1x, 12.6/s at 4x) because fewer
half-drawn frames are caught, not because the game updates less often.

## Recommended CPU speeds (DMA timing)

A recommended speed is the lowest CPU speed at which a paced game keeps its
own pace in demanding gameplay. Only paced games get one: overclocking a
CPU-bound game makes it play faster than on hardware. The measurements use
DMA timing (`--dma-timing`, the desktop's default), because bus contention is
what pushes a paced game below its pace. Each gameplay fixture was profiled
for 600 frames at 1x, 1.25x, 1.5x, 2x, 3x and 4x:

```
gc-cli profile --fixture F --frames 600 --dma-timing --overclock X
```

| Cartridge | Fixture | 1x | 1.25x | 1.5x and up | Recommended |
|---|---|---:|---:|---:|---|
| CastleVania | `castlevania-level1` | 13.1 flips/s | 16.6 | 16.9-17.0 | 1.5x |
| CastleVania | `castlevania-corridor` | 16.9 | 16.9 | 16.9-17.0 | |
| Duke Nukem 3D | `duke-level1` | 156 updates | 174 | 175-177 | 2x (1.5x holds this idle scene; a fight needs 2x, see [duke-nukem-3d-design.md](duke-nukem-3d-design.md)) |
| Duke Nukem 3D | `duke-shrapnel-city` | 204 updates | 204 | 204 | |
| Batman and Robin | `batman-level1` | 21.3 flips/s | 21.3 | 21.3-21.4 | stock |
| Indy 500 | `indy-500-race` | 10.0 | 10.1 | 10.1-10.2 | stock |
| Resident Evil 2 | `re2-intro` | 3.7 | 3.7 | 3.7 | stock |
| Scrabble | `scrabble-first-word` | 8.5 | 8.5 | 8.5 | stock |
| Tiger Casino | `tiger-casino-slots`, `-poker` | 2.1, 10.3 | same | same | stock |

Duke Nukem 3D's rows were measured before its steady-speed patch, which now
sets 2x whatever `--overclock` says; repeat them from the `duke-level1-stock`
fixture, which leaves the patch off.
Duke Nukem 3D draws in place, so its column counts calls of the per-update
routine `cart1:040389` in the 600 frames instead of flips. Both recommended
games are paced by a timer, so the extra speed restores their pace without making them
faster than intended. Mortal Kombat Trilogy and Fighters MegaMix are paced by
their fight clocks (above); their flip counts are too noisy to show whether
an overclock helps, so they keep stock speed.
