# Mortal Kombat Trilogy ROM design notes: sound driver

These notes describe the Game.com *Mortal Kombat Trilogy* cartridge as
observed in this emulator, to plan the overlapping-sounds patch (the
`sample-overlap` enhancement; Duke's and Fighters MegaMix's "Music and sounds
together" patches turn the same overlap on).
They are a reverse-engineered working model, not recovered source code.
Addresses, banks and bytes are hexadecimal. Where a role is inferred rather
than shown, it says so.

## Summary

- **Driver.** Every sound goes through one request routine, `20:5936`
  (`r5` = ID). It looks the ID up in a 26-entry table (`20:5963`), calls
  BIOS service `33` (play_sample) and starts the cart's own copy of the BIOS
  ADPCM streamer (`20:5CA9`, Timer1 handler `20:5B6C`). Samples are 4-bit
  ADPCM at 8 kHz, one at a time. There is no tone music.
- **The streamer matches the BIOS.** The cart's decoder `20:5B6E-5BE8` is
  the BIOS streamer `k:357F-35F9` byte for byte, apart from relocated jump
  targets and the end-of-sample call. It uses the same registers (bank `38`,
  `$A8`, `$B0`) and the BIOS step table (`k:36D4`, file `0x56D4`), so the
  emulator's ghost decoder fits it exactly.
- **No priority.** As in Duke, service `33` stops a busy sample
  (`k05:4362 call $2398`) and the new one replaces it. In a 8,700-frame
  arcade run, 30 of 140 sample starts cut a busy sample, mostly the hit
  sound `06` cutting `08` or `09`.
- **Only two busy tests**, both through service `4F`:
  1. `20:4668`: two **pending announcer lines** ("Finish him"/"Finish her",
     and the round-won line `0B`) wait until the current sample ends. They
     are queued as bits of `$02CD` and retried on every main-loop pass. In
     practice they start 0.31 s late, when the KO hit sound ends.
  2. `23:6E55`: the **title screen** plays `19` after `18` ends, and again
     whenever the streamer goes idle (a looping title sound).
- **Built** as `mortal-kombat-trilogy/overlapping-sounds` (see [Patch candidates](#patch-candidates)):
  file `0x00668` `49 5E 60` → `FC FF FF`, so the pending lines play at once
  over the KO hit. Keep `23:6E55` as it is: making it "always idle" would
  restart `19` on every loop pass.
- **Stops.** All explicit stops go through service `34` (`r0=4`):
  pause, sound and menu keys, and two scene changes. Nothing else silences
  or plays samples, so ghosts end correctly.

## Identity

| Property | Value |
|---|---|
| File | `Mortal Kombat Trilogy (1997) (71-711).tgc` (not included) |
| Size | 1,835,008 bytes (1792 KiB) |
| CRC32 | `72893A77` |
| Header | normalised `0x40000` (file `0x00000`), title `mortalkom`, id `0914`, entry `20:4020` |
| Existing cheat | `mortal-kombat-trilogy/no-damage` (`$0272` = player 1 health) |
| Fixtures | `mkt-menu`, `mkt-select`, `mkt-street`, `mkt-pit`, `mkt-sewer` |
| BIOS | external `E235A589`; step table at kernel `0x56D4` (CPU `36D4`) |

**Offsets.** The image is 1.75 MiB, which the emulator loads at `0x40000`
of a 2 MiB space (`cart.rs`). Bank numbers, `profile`'s `cart1:` names,
`disasm` offsets and the sample table use the normalised offset
(`bank * 2000 + (pc - window)`). **Patch files and `rom_edit` offsets use the
file offset, which is the normalised offset minus `0x40000`.** So `20:4668`
is normalised `0x40668` and file `0x00668`.

Windows: bank `20` at `4000` (MMU2) always; `22` and `23` at `6000` (MMU3);
`21`, `24` and `27` at `8000` (MMU4). The sample data is in banks `40`-`4D`
(normalised `0x80000-0x9A0E0`).

## Main loop and pacing (brief)

- The main pass is in bank `20` (`20:4634-47FC`): link-port and sound-queue
  work, the pending announcer lines (`4657-4692`), then the fight update
  (`20:46A1` onwards; the per-update routine `cart1:046000`, `23:6000`, ran
  844 times for 843 page flips in the profile below).
- The CPU never idles: 1,200 frames of `mkt-street` with input ran 99.7% of
  the time, halted 0.3%. It polls events through service `2F` (3,237 calls),
  draws with service `1D` (25.9% inclusive) and flipped 805 times (40.1/s
  here, 1 vblank per update usually, 246 late).
- The game is **paced by its fight clock**, not by the CPU
  ([cartridge-survey.md](cartridge-survey.md): the clock reads the same at 1x
  and 4x), so overclocking does not speed it up.
- Busy-waits in the sound path are short: the start ramp (`20:5CE2-5CED`,
  128 DAC steps with interrupts off) and the end ramp (`20:5D27`). The
  ramped start `20:5DFF` has a `decw` delay from `F000`, but nothing calls it
  (the request path jumps past it to `20:5E2F`).

## Sound driver

### Driver map

| Routine | What it does |
|---|---|
| `20:5936` | **Request**, `r5` = ID. If `$FC` bit 6 is clear (normal play) or `$FD` bit 2 is set, go to `594A`. Otherwise (inferred: link mode) queue it in `$02BD` if that is free (`FF`), else drop it |
| `20:5925` | Play the queued `$02BD` (`FF` = none), called from the main loop `20:465C` only when `$FC` bit 6 is set |
| `20:594A` | `$02A9 = r5` (last ID); `rr4 = 3*ID`; `r1:rr2` = 24-bit address from the table `20:5963`; `call 5DF9` (service `33`); `r0=5; jmp 5E2F` (start) |
| `20:5DF9` | Service `33` stub (`pushw rr6; mov r7,#33; jmp 20F1`), the only one in the cart. Called only from `20:595B` |
| `k05:435B` | Service `33`: **if `$A8` bit 0 is set, `call k02:2398` (stop)** at `k05:4362`; then loads bank `38`'s `rr2, r4, rr6, r8` from the sample address (`r1:rr2` of the caller) |
| `20:5E2F` | Sound control: `r0` bit 0 set → `jmp 5CA9` (start); else service `34` (`5E35`) |
| `20:5CA9` | Start: save the Timer1 vector into bank `38` `r9/rr10`, `$0102 = 5B6C`, `TM1D=D0`, `TM1C=80` (24 kHz, every third IRQ outputs: 8 kHz), `$AC=3`, `$AD=28`, `$B0=80`, `$BC` bit 6. Unless `$BC` bit 5 (sound off): if `SGC & 88 == 0`, ramp `SGDA` 00→7F with `SGC=88` (unless `$F8` bit 0); `SGC=88`. `bset $A8,#0` |
| `20:5B6C` | Timer1 handler: `bclr $B1,#5` (the only addition to the BIOS code; its reader was not found), then the decoder `5B6E-5BE8`: every third IRQ writes `SGDA=$B0`, decodes the next nibble with `k:36D4`; at the end (`r4==r8`, `rr2>=rr6`) `call 5CFA` and post event `A0` |
| `20:5BE9` | Common 200 Hz tick (`$0112++`, software timers at `$0150`); same layout as Duke's `488C` |
| `20:5CFA` | End of sample: `TM1` back to `18/81`, restore `$0102`/`$A6`, clear `$A8` bits 0-2 and `$BC` bit 6; if `SGC & 07 == 0` (always: no music) ramp `SGDA` to 0 (`5D27`) and `clr SGC` (`5D1E`); `bclr $F8,#0` |
| `20:5E35` | Service `34` stub (stop with `r0=4`) |
| `20:5E60` | Service `4F` stub (test_busy: `k:2403 bbc $A8,#0`; carry **set when idle**, `r0` unchanged) |

#### Selected RAM

| Address | Meaning |
|---|---|
| `$A8` | bit 0 sample busy, bit 2 nibble phase, bit 5 set around the pause stop |
| `$BC` | bit 5 sound off (no `SGC`), bit 6 streamer active |
| `$B0` | next DAC level |
| `$0102`, `$A6` | Timer1 handler vector and bank |
| `$02A9` | last requested ID (a cheap way to log requests: `trace --log-writes --until-write 2A9`) |
| `$02BD` | link-mode queued ID (`FF` = none) |
| `$02CD` | pending announcer lines: bit 1 "Finish him/her", bit 2 round-won line `0B` |
| `$02A6` | bit 5: the loser takes "Finish him" (`15`) rather than "Finish her" (`12`) |
| `$02DC` | bits 4/5: low-health sound `0F` already played for player 1/2 |
| `$0272`, `$0273` | player 1 and player 2 health (`0F` plays at `<= 0F`) |

### 1. Sound IDs

The table at `20:5963` (file `0x01963`, normalised `0x41963`) holds 26
three-byte big-endian normalised cart addresses, sorted by length. Each
sample starts with a 3-byte big-endian length that counts the header (the
next sample starts at `start + length`), followed by ADPCM bytes, low nibble
first. "Voiced" is the share of loud 32 ms frames with a clear pitch, and F0
the median pitch, from decoding all 26 (`decode.py`). **The class has not been
confirmed by listening**; the contexts come from the screen at the request.

| ID | Normalised | Bytes | Seconds | Voiced / F0 | Request site | Context and class |
|---|---|---:|---:|---|---|---|
| 00 | 080000 | 69 | 0.02 | - | `23:6FFB`, sound test | menu click (main menu A) |
| 01 | 080045 | 709 | 0.18 | 100% / 333 Hz | `22:65EF` | fight; short yell (alternative of `02`) |
| 02 | 08030A | 770 | 0.19 | 80% / 333 Hz | `22:65EB` | fight; short yell |
| 03 | 08060C | 771 | 0.19 | 60% / 400 Hz | `22:69EE` | fight |
| 04 | 08090F | 804 | 0.20 | 16% | `22:69CD` | fight (alternative of `08`), not seen |
| 05 | 080C33 | 898 | 0.22 | 16% | sound test only | - |
| 06 | 080FB5 | 1239 | 0.31 | noise | `20:4ECA`, `20:4F36` (one per player) | **hit impact**; 87 of 140 requests |
| 07 | 08148C | 1517 | 0.38 | 81% / 381 Hz | `23:7A32` | after a lost match, before select |
| 08 | 081A79 | 1621 | 0.40 | 100% / 333 Hz | `22:69D1` | fight; attack yell, often in the same frame as `06` |
| 09 | 0820CE | 2145 | 0.54 | noise | `22:632C` | fight (whoosh or jump, inferred) |
| 0A | 08292F | 2502 | 0.63 | 86% / 250 Hz | none found | - |
| 0B | 0832F5 | 3250 | 0.81 | 13% / 92 Hz | `20:468D` (pending `$02CD` bit 2) | **round won by KO** (announcer or scream) |
| 0C | 083FA7 | 3282 | 0.82 | 13% | none found | - |
| 0D | 084C79 | 3529 | 0.88 | 52% / 320 Hz | `23:7357` **and** `23:7DCB`, same frame | fighter chosen |
| 0E | 085A42 | 3845 | 0.96 | noise | `20:41FB` | **"Fight!"** (on screen at the same time) |
| 0F | 086947 | 3927 | 0.98 | 86% / 348 Hz | `21:9E4B`, `21:9E6F` | health down to `0F` ("DANGER" on screen), once per player |
| 10 | 08789E | 4990 | 1.25 | 2% | `23:6515` (`$02B6` bit 4) | not seen |
| 11 | 088C1C | 5009 | 1.25 | 5% / 75 Hz | `23:651B` (`$02B6` bit 2) | match lost ("Noob Saibot wins" on screen); deep laugh or line |
| 12 | 089FAD | 5039 | 1.26 | 21% / 111 Hz | `20:4683` (pending bit 1) | **"Finish her"** (seen against Mileena) |
| 13 | 08B35C | 5534 | 1.38 | 2% | none found | - |
| 14 | 08C8FA | 5591 | 1.40 | 23% / 154 Hz | none found | - |
| 15 | 08DED1 | 6121 | 1.53 | 34% / 114 Hz | `20:467A` (pending bit 1) | **"Finish him"** (seen against Rayden) |
| 16 | 08F6BA | 6648 | 1.66 | 17% / 75 Hz | none found | - |
| 17 | 0910B2 | 8067 | 2.02 | 8% / 93 Hz | `23:7445` | **"Choose your destiny"** screen |
| 18 | 093035 | 9288 | 2.32 | 92% / 276 Hz | `23:6E2F` | title logo |
| 19 | 09547D | 17676 | 4.42 | 15% / 95 Hz | `23:6E5A`, loop | title, after `18` |

The Options screen has a sound test (`27:90EB`): left/right picks `$02D8`
0-9, A plays it through `27:912D`. That is the only site for `05`. Under the
pattern search, `0A`, `0C`, `13`, `14` and `16` have no request site.

Requests observed (`trace --log-writes --until-write 2A9`), from power-on:
`18` at frame 1680, `19` at 1819, `00` at 2600 (menu). From `mkt-select`
with the `mkt-pit` input, to frame 11472: 140 requests: `06` ×87, `01` ×14,
`08` ×12, `09` ×8, `03` ×4, `0E` ×4, `0D` ×3, `02`, `07` and `17` ×2, `0F`
and `11` ×1.

### 2. The streamer against the BIOS decoder

`cmp.py` compares the cart's handler from `dec $AC` (`20:5B6E`) to the
kernel's (`k:357F`), 123 bytes. 16 bytes differ, all of them operands of
absolute jumps and one call:

```
20:5B91 jmp $5B97 / k:35A1 jmp $35A8   (+25EF, likewise 5BAD, 5BC3, 5BC9, 5BD4, 5BE2, 5BE7)
20:5BCB call $5CFA / k:35DC call $2398 (end of sample: the cart's own end routine)
```

The opcodes, the nibble order (`@rr2` low nibble first, then `(rr2)+` and
`swap`), the MMU3 window wrap (`r2` back to `60`, `r4++`), the step table
`movw rr0,$36D4(rr12)` (delta, next context), the clamps and the registers
are identical. The rate is the BIOS's (`TM1D=D0`, `TM1C=80`, every third
IRQ). So `system/sample_overlap.rs` reads MKT's state correctly; its
`runs_bios_code` check passes because the cut happens inside service `33`.
Confirmed in a run: with the edit below, `--overlap-samples` changed the
speaker output only from the first cut onwards (frame 3000, `0D` cutting
`0D`).

### 3. Cut-offs

In the `mkt-pit` run above, the kernel stop `k02:2398` ran 32 times. Two of
those were the service `34` stop at `23:76D5`. The other 30 were cuts by
service `33` (new sample cuts old, time played of the old one's length):

```
frame 3000  0D cuts 0D after 0.00 s of 0.88   (same frame, 52,162 cycles apart)
frame 3878  06 cuts 09 after 0.20 s of 0.54
frame 4002  03 cuts 08 after 0.00 s of 0.40   (4,413 cycles apart)
frame 4719  06 cuts 08 after 0.02 s of 0.40
frame 4779  06 cuts 06 after 0.00 s of 0.31   (5,296 cycles apart)
frame 5557  06 cuts 0F after 0.52 s of 0.98
...         08 -> 06 in the same frame: 8 times, about 26,600 cycles apart
```

**Same-sound doubles.** Four of the 30 cuts are the same sound requested
twice within a few milliseconds: `06` → `06` three times (about 5,400 cycles,
1 ms: the two players' hit checks `20:4ECC` and `20:4F38` both fire) and
`0D` → `0D` at character select (`23:7359` and `23:7DDE`, about 9 ms). On a
stock console the second start replaces the first, so one sound is heard.
With overlap the ghost of the first plays in near-unison under the second:
louder (about twice the amplitude) and comb-filtered. Candidate 2, now
built, keeps no ghost for these.

### 4. Busy tests

Service `4F` has one stub (`20:5E60`) and two callers. No cart code reads
`$A8` bit 0 directly. The only cart read of `$A8` is `20:5C23 btst
$A8,#$90`, in the 200 Hz tick, and it tests other bits. The pattern search
covered every cart code bank (`20`-`27`; profiles show no code elsewhere).

#### `20:4668`: pending announcer lines (defer until idle)

```
20:465F  38 80 02 CD   mov r0, $02CD
20:4663  55 06 00      and r0, #$06          ; bit 1 finish line, bit 2 round-won line
20:4666  D6 2A         br z, $4692           ; nothing pending
20:4668  49 5E 60      call $5E60            ; service 4F: carry set when idle
20:466B  DF 25         br nc, $4692          ; busy: leave it pending, try next pass
20:466D  39 80 02 CD   mov $02CD, r0         ; r0 = $02CD & 06
20:4671  81 00 13      bbc r0, #1, $4687
20:4674..              clear bit 1; r5 = 15, or 12 if $02A6 bit 5 is clear
20:4687..              clear bit 2; r5 = 0B
20:468F  49 59 36      call $5936
```

| Site | Normalised | File | Original |
|---|---|---|---|
| `20:4668` | `0x40668` | `0x00668` | `49 5E 60` |

The bits are set when a fighter is knocked out: bit 1 at `20:5039` (final
round: "Finish him/her", skipped when `$FD` bit 5 is set, which is the
shorter finishing time), bit 2 at `20:4FBD` (a round won). The KO blow's own
hit sound `06` is then always busy, so the line waits out its 0.31 s. Vblank
trace of `$02CD` (`mkt-street`, player 2 health frozen low):

```
frame 3978  $02CD=04   (KO hit 06 requested at 3977)
frame 3997  $02CD=00   (0B starts at 3996)
frame 4259  $02CD=02   (finish line pending)
frame 4278  $02CD=00   (15 starts at 4277)
frame 5373  $02CD=02 -> 5392 00   (12 against Mileena)
```

Each wait was 19 frames. If more hits follow within 0.31 s of each other,
the line waits until there is a gap. The `mov $02CD,r0` after the call also
clears `$02CD`'s other bits. That is stock behaviour, and only bits 1 and 2
were seen set in fights. Bit 0 gates the pause and menu keys (`23:61CD`).

#### `23:6E55`: title sound loop (keep)

```
23:6E2F  C5 18 / 49 59 36     play 18 (title logo)
23:6E4C..6E52                 delay (7059, rr2=50)
23:6E55  49 5E 60    call $5E60          ; idle?
23:6E58  DF 05       br nc, $6E5F
23:6E5A  C5 19       mov r5, #$19
23:6E5C  49 59 36    call $5936          ; play 19 whenever the streamer is idle
23:6E5F  49 79 B3    call $79B3          ; events (service 2F)
23:6E62..6E71        leave on A (event 8B) or when the timer $0162 reaches 0; else loop to 6E55
```

| Site | Normalised | File | Original |
|---|---|---|---|
| `23:6E55` | `0x46E55` | `0x06E55` | `49 5E 60` |

The loop ran 3,816 times in a trace window of 971,000 instructions (about
65 frames). It sequences the title: `19` follows `18` without cutting it, and
`19` repeats if the title stays up long enough. Forcing "idle" would request
`19` on every pass (about every 1,400 cycles), so it would restart constantly
and overlap would stack three ghosts of it. **Keep it.**

### 5. Other ways sound stops or plays

- **Natural end**: `20:5CFA`, called by the streamer itself. Ghosts carry
  on to their own end, as intended.
- **Service `34` (`r0=4`, stop; `20:5E2F` → `5E35`)**: `23:61B0` (event
  `88`, link mode), `23:61D4` (event `89`, Sound key), `23:61E9` (event `88`,
  Menu), `23:6200` (event `8A`, Pause), `23:6EF5` and `23:76D5` (scene
  changes; `76D5` ran at frames 3400 and 8400, between "Choose your destiny"
  and the fight). All reach `k02:23D5` with `r0 & 3 == 0`, which
  `sample_overlap` treats as a stop, so ghosts end there.
- **Sound off** (`$BC` bit 5): the Sound key stops the sample through
  service `34` first. Afterwards `5CA9` leaves `SGC` alone, so the DAC is not
  heard and `sample_cut` makes no ghost.
- **No other player.** The cart writes `SGDA` only in the streamer
  (`20:5B7D`), the start ramp (`20:5CE6`), the end ramp (`20:5D42`) and the
  unused ramped start (`20:5E0C`). Service `33` has one caller. The Timer1
  vector is only ever set to `5B6C` (`20:5CBC`). Over the `mkt-pit` run, `SGC`
  was written only by `20:5CE8`/`5CF2` (start), `20:5D1E` (end) and
  `k02:23B9` (kernel stop).
- **Scene changes without a stop** (a sample still playing when a fight ends
  and the tower or select screen comes up) leave the ghost to finish. The
  longest sample is 4.42 s (`19`), well under the 32 KiB ghost cap.

Nothing would leave a ghost playing longer than its own sample.

### Patch candidates

#### 1. Overlapping sounds (emulator only; built)

The built-in patch `mortal-kombat-trilogy/overlapping-sounds` names the `sample-overlap` enhancement (`cart_crc: 0x7289_3A77`,
`cart_size: 0x1C_0000`), with one ROM edit:

| Offset (file) | Original | New |
|---|---|---|
| `0x00668` (`20:4668`) | `49 5E 60` (call `5E60`, test_busy: carry set when idle) | `FC FF FF` (setc; nop; nop) |

- The pending "Finish him/her" (`15`/`12`) and the round-won line (`0B`)
  then play on the main-loop pass after the KO, over the KO hit sound. With
  overlap, the hit finishes underneath them. The flags are still cleared when
  the line is requested, so a line is requested once, as before.
- In stock the line is not lost, only delayed (0.31 s, or longer during a
  run of hits). The gain is timing, close to the arcade, where the announcer
  does not wait for effects.
- `23:6E55` is left alone (section 4). No other edit is needed: there is no
  other skip or wait, and no priority patch to conflict with.
- **Verified** with this file as `--patch-defs` from power-on (patched images
  refuse save states). The run went through the title, menu, select and
  "Choose your destiny" to the Street fight, and won two rounds and the
  match (`patch_sheet.png`). Requests: stock `3960:06 3979:0B ...
  4730:06 4749:15`; patched `3960:06 3960:0B ... 4425:06 4425:15` (same
  frame). With `run --overlap-samples --audio-speaker --audio` the WAV had
  sound (39 of 75 one-second windows above RMS 200, peak RMS 11,447; stock
  38). It differed from the same patched run without overlap only from the
  first cut onwards.

```toml
[[patch]]
id = "mkt-test/announcer-now"
game = "Mortal Kombat Trilogy"
name = "Play pending announcer lines at once (analysis test)"
cart_crc = 0x72893A77
cart_size = 0x1C0000
experimental = true

[[patch.rom_edit]]
offset = 0x0668
original = "49 5E 60"
patched = "FC FF FF"
```

Risk: low. The game's state is unchanged apart from the line starting
earlier. Without the `sample-overlap` enhancement (which a patch file cannot
name) the line would cut the KO hit short, which is why the built-in patch
carries the enhancement, as Duke's does. The ROM test
`fighting_game_overlapping_sounds_patches_apply_and_turn_overlap_on` checks
that it applies and turns overlap on.

#### 2. Do not double a sound that restarts itself (emulator side; built)

The same-sound doubles in section 3 make the hit `06` and the select sound
`0D` louder and hollow under overlap. This is a host-only refinement for
`system/sample_overlap.rs`, so it applies to every game. Skip the ghost when
the new sample is the one being cut and less than about 20 ms of it has
played. At `k05:4362` the new sample's 24-bit address is still in the
caller's `r1:rr2`; service `33` pushed them at `k05:435B` and works on copies.
Its end (address plus the 3-byte length at that address) can be compared with
the cut's end (bank `38` `r8:rr6`). A ROM-side version (drop a same-ID
request at `20:594A` while that ID has just started) would need a free RAM
byte for the start time and changes the stock game, so the host check is
preferred.

Built as `restarts_sample` in `system/sample_overlap.rs` (within 80 bytes,
20 ms, of the start; unit test
`a_request_for_the_sample_just_started_is_a_restart`). Replaying the arcade
run above from the `mkt-select` fixture, it caught `0D` → `0D` 28 bytes in
and `06` → `06` 1 byte in. Seven later `06` re-hits (1,063 to 1,238 bytes
in) still left ghosts, as they should. Duke's cuts all follow a different
sound or a later re-hit, so it is unchanged.

#### Not recommended

- Forcing `23:6E55` idle (section 4).
- A priority gate like Duke's: the cart has no long voice that effects cut.
  The longest cut-off line seen was `0F` (low-health sound) after 0.52 s of
  0.98 s. Overlap already handles that.

### Reproduce

From `emulator/` (G = `target/agents/game-analyst/mkt`; scratch files are not
tracked: `cmp.py`, `table.py`, `decode.py`, `samples/id_XX.wav`,
`mkt-overlap.toml`, `cheats.txt`, the `w*.txt` logs and the sheets).

```
# request log and kernel stops over the arcade run
PIT=$(grep -o '"[0-9]*:[a-z]*:[0-9]*"' tests/fixtures/mkt-pit.toml | tr -d '"' | sed 's/^/--press /')
tools/agent-cli.sh trace --fixture mkt-select $PIT --log-writes --until-write 2A9 \
  --steps 300000000 -o $G/w2a9_pit.txt
tools/agent-cli.sh trace --fixture mkt-select $PIT --log-writes --until-write A8 \
  --steps 120000000 -o $G/wa8_pit.txt        # grep " 239D " for stops
# decoder comparison and sample decode
python -I $G/cmp.py "../Roms/Mortal Kombat Trilogy (1997) (71-711).tgc" \
  "../Roms/Game.com External BIOS (1997) (71-516) [!].bin"
# KO lines: cheats.txt holds
#   mkt-test/p2-low|72893A77|1C0000|0273|01|P2 health low (analysis)
IN='--tap 1200:30:40:60 --press 2200:a:5 --press 2600:a:5 --press 3000:a:5
    --press 3400:a:5 --press 3950:right:3:40:100 --press 3955:a:3:12:330
    --press 3961:b:3:12:330'
CH="--cheats-file $G/cheats.txt --cheat mortal-kombat-trilogy/no-damage --cheat mkt-test/p2-low"
tools/agent-cli.sh trace --cart "../Roms/Mortal Kombat Trilogy (1997) (71-711).tgc" $IN $CH \
  --patch-defs $G/mkt-overlap.toml --patch mkt-test/announcer-now \
  --log-writes --until-write 2A9 --steps 60000000 -o $G/patch_po.txt
tools/agent-cli.sh run --cart "../Roms/Mortal Kombat Trilogy (1997) (71-711).tgc" $IN $CH \
  --patch-defs $G/mkt-overlap.toml --patch mkt-test/announcer-now --frames 4500 \
  --overlap-samples --audio-speaker --audio $G/patch_overlap.wav
```

### Open questions

- Listen to `samples/id_XX.wav` to confirm the classes, especially `0B`
  (round-won announcer or the loser's scream), `0D`, `11` and `07`.
- Find the requests for `0A`, `0C`, `13`, `14` and `16`, if any (for example,
  an ID computed at run time, or endings).
- `$FC` bit 6 (queue mode) is inferred to be link play (VS Kombat over the
  cable) from its use beside the P3 link bits; this was not run.
- The reader of `$B1` bit 5, which the handler clears on every Timer1 IRQ,
  was not found. It does not affect decoding.
