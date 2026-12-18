# Duke Nukem 3D ROM design: sound driver notes

These notes describe the sound driver of the supplied Game.com *Duke Nukem 3D*
cartridge as observed in this emulator. They cover two user-visible problems:
**(a)** the music stops while sound effects play, and **(b)** a voice clip is
cut off when a sound effect fires. They are a reverse-engineered working
model, not recovered source code. Addresses, bank numbers and bytes are
hexadecimal. `20:4811` means CPU address `4811` with cart bank `20` mapped (cart
offset `0x40811`). `k05:435B` means kernel bank 5 mapped at `4000`.

## Summary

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
  (experimental; it carries the music-resume edits and turns on the
  `dac-mix` enhancement). The `duke-level1-sound` fixture and the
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
     `dac-mix` audio hook: on real hardware, or in the emulator without the
     hook, they would mute every sample whose start overlaps a note.

## Identity and evidence

| Property | Value |
|---|---|
| File | `Duke Nukem 3D (1997) (71-712).tgc` (not included) |
| Size | 2,097,152 bytes |
| Cartridge CRC32 | `884568D1` |
| BIOS | external `E235A589`; sample step table at kernel `0x56D4` (CPU `36D4`) |

Evidence came from the `duke-level1` fixture (frame 4150, first gameplay
frame of L.A. Meltdown) and from power-on runs replaying the same inputs with
an IPS file (`--patch-file`), because a save state refuses a patched image.
Scratch output is in `target/agents/game-analyst/` (not tracked): `t1.txt`
(stock trace, frames 4150-4614), `t2.txt` (priority patch), `snd_*.csv`
(vblank RAM traces), `samples/sample_XX.wav` (decoded IDs), `spec.png`
(spectrograms), and `prio.ips`, `fix.ips`, `music.ips`, `all.ips` with the
generator `mkips.py`.

## Addressing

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

## Driver map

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

### Selected RAM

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

## 1. Sound IDs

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

## 2. Priority and the overwrite point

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

## 3. The music pauses during samples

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

## Patch candidates

Ranked by value over risk. All offsets are cart offsets in bank `20`; the
original bytes are given first. Each was applied with an IPS file and run from
power-on through the `duke-level1` inputs to frame 5050 (`all_sheet.png`:
menus, intro and gameplay unchanged).

### 1. Voice priority gate (fixes the cut-off; real-hardware safe)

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

### 2. Restore the tone channels after a sample (game bug; real-hardware safe)

| Offset | Original | New |
|---|---|---|
| `0x409F6` (`20:49F6`) | `A8 00` (bset r0,#0) | `A8 01` (bset r1,#0) |
| `0x409FB` (`20:49FB`) | `A9 00` (bset r0,#1) | `A9 01` (bset r1,#1) |

With it, idle vblanks with `SGC=88` fell from 32 to 9 (`snd_fix.csv` versus
`snd_stock.csv`). The rest of a held note returns as soon as the sample ends,
instead of at the next note-on. Its volume comes back on the next envelope
tick. Risk: low. This is exactly what the wave streamer's stop code does.

### 3. Music under samples (needs the emulator audio hook)

Built in as `duke-nukem-3d/music-under-samples`, which names the `dac-mix`
enhancement (the hook) and carries patch 2's edits, so it works on its own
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

- On real hardware, and in the emulator without the `dac-mix` hook, `SGC`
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

### Conditions for the audio hook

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
  by `dac-mix`; no attenuation):** when bit 7 and bit 3 of `SGC`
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

## Other timing notes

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

## Reproduce the checks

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

## Open questions

- Confirm the voice/effect split by listening to `samples/sample_XX.wav` and
  find the callers of `02`, `04`, `0F`, `12`, `14` and `16` (menus or other
  episodes).
- Check whether real hardware really mutes the DAC whenever a tone bit is set
  (MAME, the MiSTer core and this emulator agree; there is no recording).
- Patch 3 is marked experimental because it is emulator-only and the voice
  table is unconfirmed by ear. Its cost is measured (see patch 3).
