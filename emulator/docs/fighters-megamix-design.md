# Fighters MegaMix ROM design notes: sound driver

These notes describe the Game.com *Fighters MegaMix* cartridge as observed in
this emulator. They were written to plan its overlapping-sounds and
music-under-samples patches, which became "Music and sounds together"
(`fighters-megamix/music-under-samples`, as Duke's). They are a reverse-engineered working
model, not recovered source. Addresses, banks and bytes are hexadecimal.
`20:5C0A` means CPU address `5C0A` with cart bank `20` mapped; `k05:435B`
means kernel bank 5. Where a role is inferred rather than shown, it says so.

## Summary

- Every game sample goes through one request routine, `20:5C0A` (ID in `r5`),
  and from there through BIOS service `33`. There is no priority or queue: a
  request while a sample is busy cuts it off at `k05:4362`. With no input, 15
  of the 24 requests in the first 1,200 frames of the `fighters-megamix-fight`
  fixture cut a busy sample. Most are fight sounds: an attack sound (`02`) and
  the hit sound (`00`/`01`) it triggers often arrive in the same frame, so the
  attack sound is stopped within microseconds and never heard.
- The game tests "sample busy" in four places. **None of them skips a sound
  effect.** The only test_busy (service `4F`) call, `21:70F1`, is how the game
  loops ID `0C` (the 4-second "you lose" jingle) on the continue screen: it is
  polled about 7 times a frame and starts `0C` again whenever the player is
  idle. The three `$A8` bit 0 tests are in the music code.
- **The overlap needs no ROM edits of its own.** Making `21:70F1` always
  play restarts `0C` 21,190 times in 15 seconds (tested). It is part of the
  "Music and sounds together" patch (patch candidate 2).
- Every deliberate stop goes through service `34` with `r0 & 3 == 0` (round
  transitions, the continue screen ending, and the Sound, Pause and Menu system
  events), so ghosts end with them. Nothing else plays samples or silences
  them.

## Identity

| Property | Value |
|---|---|
| File | `Fighters MegaMix (1998) (71-739).tgc` (not included) |
| Size | 2,097,152 bytes |
| CRC32 | `061E943F` |
| Header | file `040000`, title `fightmega`, id `0426`, entry `20:4020` |
| Existing cheat | `fighters-megamix/no-damage` (player 1 health `$0233`, `40` = full) |
| Fixtures | `fighters-megamix-title`, `-mode` (MODE SELECT), `-fight` (Akira vs Bahn, stage 1, round 1 starting) |
| BIOS | external; sample step table at kernel `0x56D4` (CPU `36D4`) |

Bank `20` sits at CPU `4000` (MMU2) throughout, and holds the sound driver, the
BIOS-service stubs (`20:5AB8`-`5BB7`: `pushw rr6; mov r7,#n; jmp 20F1`) and
the main loop. Fight and round logic runs from banks `21` and `23` at `6000`
(MMU3). The sound table is read with MMU4 = `22` at `8000`. File offset =
`bank * 2000 + (pc - window)`: `21:70F1` is file `0430F1`, which `profile`
prints as `cart1:0430F1`.

## Main loop and pacing (brief)

- The fight pass loops back to `20:4174` (`jmp $4174` at `20:43A1`). Near its
  end it calls `20:4769` (link-play sound mirroring, below) and `20:5324`
  (start pending music, below).
- Profile, 600 frames of the fight fixture (`prof.txt`): 320 page flips
  (31.9/s); vblanks per update `1:103 2:185 3:19 4+:12`, usually 2 (about 30
  updates/s, 22-23 measured in [cartridge-survey.md](cartridge-survey.md)). The
  CPU halts only 0.1% of the time; the idle time is a kernel delay loop inside
  `get_event` (`k:0A41A`, `dbnz r1` at `445D`). Interrupts take 42.4%, nearly
  all of it the Timer1 sample streamer `20:539E` at 24 kHz.
- The fight is paced by its fight clock, not the CPU (cartridge-survey), so the
  sound work below does not interact with overclocking.
- The fight clock is software-timer slot 4 (`$015C`, count 16 loaded at
  `21:6B88`, decremented at 20 Hz by the 200 Hz tick `5419`), so one round
  second is 0.80 s. Hardware takes about 0.92 s, probably because Timer1
  requests are lost during blits; see
  [hardware-reference-videos.md](hardware-reference-videos.md#follow-up-why-the-fmm-round-timer-runs-fast-2026-12-19).
  The default-on patch `fighters-megamix/hardware-round-timer` (no ROM edits)
  turns on the core's blit interrupt-loss model for this cart through the
  `blit-irq-loss` enhancement. From the `fighters-megamix-fight` fixture,
  quiet ticks stay at 47 frames and busy fighting stretches them to 55-70
  (46-53 without it; 46-62 on hardware). The title then takes A from about
  frame 4250 instead of 4100, so the FMM fixtures press later. That
  later title is not checked against hardware: the reference recording
  (`fighters_megamix.mp4`) shows only the stage 1 fight.

## Sound driver

This is the same Tiger driver revision as Duke Nukem 3D's (see
[duke-nukem-3d-design.md](duke-nukem-3d-design.md#sound-driver)), moved: the
cart's sample streamer, start and end routines, music sequencer and the
end-of-sample `SGC` bug are all there at new addresses. The streamer is the
BIOS decoder copied (it uses the kernel step table at `36D4` and register bank
`PS0=38`), so `sample-overlap`'s BIOS-based decoding matches it.

### Driver map

| Routine | What it does |
|---|---|
| `20:5C0A` | **The request.** `push MMU4; MMU4=22`; unless `$FA` bit 1 (link slave), `bset $F8,#0`; `$F9 = r5` (the ID); `rr4 = 9D27 + 3*ID`; `r1:rr2` = 24-bit sample address; `call 5AC5` (service `33`); `r0=5; call 5AFB` (the cart's start `54DA`); pop; ret |
| `20:5AC5` | service `33` stub (play sample). Its only caller is `5C23` |
| `20:5ACB` / `20:5AFB` | sound control (Duke's `4804`): `5ACB` first ramps the DAC up and spins `decw` from `F000` when `r0 & 3 == 1` (no caller uses that); `5AFB`: `r0` bit 0 set → `jmp 54DA` (start), else service `34` (`5B01`) |
| `20:5B2C` | service `4F` stub (test_busy: carry set when idle). Its only caller is `21:70F1` |
| `k05:435B` | service `33`: `bbc $A8,#0,$4365` / `4362: call $2398`, the cut point |
| `20:54DA` | start: saves the Timer1 vector, installs `539E`, `TM1D=D0`, `TM1C=80` (24 kHz), `bset $BC,#6`, `$AC=3`, `$AD=28`, `$B0=80`. Unless `$BC` bit 5 (sound off): DAC ramp 0→7F only if `SGC & 88 == 0` and `$F8` bit 0 clear (so never after `5C0A`), then `SGC=88` (`5526`); `bset $A8,#0` |
| `20:539E` | Timer1 handler while a sample plays (Duke's `4811`): output every 3rd IRQ (8 kHz), decode with the kernel table; at the end calls `552E`; every 40 outputs jumps into the 200 Hz tick `5419` |
| `20:552E` | end of sample: Timer1 back to `18/81`, vector restored, `$A8 &= F8`, `$BC` bit 6 cleared; if music is active `SGC = (SGC & 80) \| 08` with the same bug as Duke (`555C bset r0,#0`, `5561 bset r0,#1` should be `r1`), else `clr SGC`; `bclr $F8,#0`. Only caller: the streamer (`53FB`) |
| `20:5419` | 200 Hz tick (idle Timer1 handler): `$0112++`, timers, then the music tick `55A9` only if music is on and **`$A8` bit 0 is clear** (`54CA`) |
| `20:5324` | start pending music (`$0242` = track): returns if **`$A8` bit 0** or music channel 0 is on, unless `$F6` bit 7 forces it; then `57EC`/`5882` start channels 0 and 1 |
| `20:59B7` | stop music: `$0169=0`; if **`$A8` bit 0**, `SGC &= FC` (the sample keeps playing), else `clr SGC` |
| `20:59CD` / `20:59E8` | hand Timer1 to the kernel's handler and back, around the system dialog service `78` |

#### Selected RAM

| Address | Meaning |
|---|---|
| `$A8` | bit 0 sample busy, bit 2 nibble phase, bit 5 set around system events |
| `$BC` | bit 5 sound off (Sound key), bit 6 streamer active |
| `$F8` | bit 0: "a sample was requested" (set by `5C0A`, cleared by the end routine and by `21:6F55`/`6F7F`/`6F9E`, `20:414F`/`4308`/`439F`); it suppresses the start's DAC ramp and is what the link master sends |
| `$F9` | last requested ID |
| `$FA` | link play (inferred): bit 0 linked, bit 1 slave; tested by the UART exchange at `20:4CEC`, cleared at `20:4F37` |
| `$0169` | music flags (as Duke) |
| `$0233` / `$0237` | player 1 / player 2 health (`40` full) |
| `$0242` | pending music track for `5324` |

### 1. Sound IDs

The table at cart `0x45D27` (bank `22`, CPU `9D27`) holds 14 3-byte
big-endian cart addresses (`00`-`0D`). Each sample is a 3-byte length then that
many bytes of 4-bit codes (2 outputs per byte at 8 kHz). The samples fill
`0D0000`-`0E13C9`. Lengths are from decoding all 14 (`decode.py`, WAVs in
`samples/`); the class comes from the spectrogram (`samples/spec.png`), the
call sites and when they fire in runs. **Not confirmed by listening.**

| ID | Cart | Bytes | Seconds | Spectrogram | Class | Request sites |
|---|---|---:|---:|---|---|---|
| 00 | 0D0000 | 2212 | 0.55 | noise burst | hit sound (struck fighter's state `1C`, `20`, `2A`-`2C`) | `21:7EEA` (from `21:7EC1`) |
| 01 | 0D08A4 | 2404 | 0.60 | noise | hit sound (state `1E`, `22`-`28`) | `21:7EF0` |
| 02 | 0D1208 | 1361 | 0.34 | noise | attack sound (`$CB` / `$DF` in `1C`-`2C`; one per A press in a test run) | `20:4761` (from `20:4753` and `20:4765`) |
| 03 | 0D1759 | 3925 | 0.98 | steady harmonic | menu confirm chime (each A in the menus) | `21:7897`, `21:78D7`, `23:6355`, `23:6929` |
| 04 | 0D26AE | 684 | 0.17 | short tone | menu cursor (inferred) | `23:68A5` |
| 05 | 0D295A | 5071 | 1.27 | voice | round intro, first line | `21:6D9E` (`$023E` bit 1, once) |
| 06 | 0D3D29 | 5233 | 1.31 | voice | round intro, second line | `21:6DCD` (`$0289` bit 2, once) |
| 07 | 0D519A | 4807 | 1.20 | voice | round intro, third line ("Fight"?) | `21:6DEB` (`$0289` bit 3, once) |
| 08 | 0D6461 | 5746 | 1.44 | voice | announcer (when `$022C == 12`) | `21:71DD` |
| 09 | 0D7AD3 | 6165 | 1.54 | voice | "Perfect" (round won at full health, `$0237 == 40`; "PERFECT" on screen) | `21:6F7C` |
| 0A | 0D92E8 | 4368 | 1.09 | voice | round end otherwise (K.O.?) | `21:6F9B` |
| 0B | 0DA3F8 | 11801 | 2.95 | noise, crowd-like | "YOU WIN" | `21:6F52` (`$F9=0B` at `6F31`) |
| 0C | 0DD211 | 15985 | 4.00 | rhythmic bursts | "YOU LOSE" / continue screen, **looped** | `21:70F8` (test_busy-gated), `21:6F52` (`$F9=0C` at `6F26`, link play only) |
| 0D | 0E1082 | 836 | 0.21 | silent (codes `00`/`02`) | silent primer, once at start-up | `20:40E2` |

`21:6F52` plays `$F9` once at the end of a match only in link play: in 1P mode
`6F19-6F22` set `$0289` bit 1 first, so `6F47` skips it, and the 1P "you lose"
sound comes from the `70F1` loop instead. `20:4769` is the link slave's copy
of the request: when `$FA` bits 0 and 1 are set and the master has sent a
request (`$F8` bit 0, ID in `$F9`), it calls `5C0A`. It is a request, not a
busy test.

Power-on run with the fixture's inputs (`w5.txt`): `0D` at frame 1504, `03` at
each menu A (4100-4600), `05`/`06`/`07` at 4746/4821/4967, then the fight.

### 2. Priority and the overwrite point

There is no priority, queue or busy check on the `5C0A` path; every request
reaches service `33`, which stops a busy sample at `k05:4362` (`call $2398`)
before loading the new one. In the stock fight fixture with no input
(`w6.txt` Timer1-vector writes merged with `w7.txt` `$F9` writes; `STOP` is the
kernel stop's write at `k02:23AA`, `end` the end routine's at `5543`):

```
5139:id02 start   5152:id01 STOP start   5165:id01 STOP start   5201:end
5202:id02 start   5202:id01 STOP start                          ; 02 heard for microseconds
5406:id02 start   5406:id00 STOP start   5419:id00 STOP start
5562:id02 start   5562:id00 STOP start   5564:id09 STOP start   ; "Perfect" cuts the last hit
5714:id05 start   5788:id06 STOP start   5934:id07 start        ; 05's last 2 frames
```

15 of 24 requests cut a busy sample (with A/B pressed every 12 frames, 5 of 39
did; an attack sound every 36 frames rarely overlaps). The cuts are of three
kinds: attack sound `02` cut in the same frame by the hit it caused; a hit cut
by the next hit 13 frames later; and the round-end voice `09` cutting a hit.
Trace excerpt (frame 5152):

```
476994560  7EF0: 49 5C 0A  call $5C0A   R=035D3366CB01...     ; r5=01
476995324  435F: 80 A8 03  bbc $A8, #0, $4365                 ; busy
476995330  4362: 49 23 98  call $2398                          ; cut
```

### 3. Busy tests

Every test of the sample-busy state in code (searched over banks `20`-`26` for
`bbc`/`bbs`/`btst`/`mov` on `$A8` and for the `4F` stub and its callers):

| Where | File offset | Original bytes | What it does when busy | For overlap |
|---|---|---|---|---|
| `21:70F1` | `0x430F1` | `49 5B 2C` (`call $5B2C`, test_busy), then `70F4: DF 05` (`br nc,$70FB`) | skips starting ID `0C` | **Keep.** It is the loop, not a skip (below) |
| `20:5327` | `0x41327` | `88 A8 37` (`bbs $A8,#0,$5361`) | defers the pending music track until the sample ends (`5324` is called every fight pass from `20:4399`, and from `23:60E8`, `6314`, `6F64`, `7583`) | Keep: music, not a sound effect, and it starts by itself once the real sample ends. A ghost does not hold it back |
| `20:54CA` | `0x414CA` | `88 A8 03` (`bbs $A8,#0,$54D0`) | freezes the music sequencer during a sample (in the Timer1 IRQ) | Not an overlap matter (Duke's "music under samples", below) |
| `20:59BF` | `0x419BF` | `88 A8 05` (`bbs $A8,#0,$59C7`) | music stop keeps `SGC` bits 7/3 so the sample goes on | Keep |

No code busy-waits for a sample to end: there is no loop on test_busy or on
`$A8`, and no Duke-style `0D` "play and wait" routine. The `5ACB` ramp-and-delay
path (`20:5AD5`-`5AF7`, about 61k `decw` passes) only runs for `r0 & 3 == 1`,
and its only caller (`23:7EF7`) passes `r0 = 4`.

**Why `21:70F1` must stay.** `70F1` is the continue-screen handler's first
instruction (reached through `jmp $70F1` at `21:7013`). The loop polls it
about 7 times per frame (616 executions in 106 frames, trace `t3`); whenever
the player is idle it requests `0C` again. In the stock run `0C` starts at
frames 7153, 7393, 7633 and 7873: exactly 240 frames apart, the clip's 4.00 s.
As a counter-test, `always0c.toml` replaced the call with `FC FF FF` (`setc;
nop; nop`), as Duke's patch does at `21:67EE`. From power-on with the
fixture's inputs, `0C` was then requested 21,190 times (frames 7153-10076),
up to 8 times a frame, each cutting the one before: with overlap that would
stack three ghosts of the same jingle a few milliseconds apart. Not proposed.

### 4. Other stops and sample paths

- **All samples go through `5C0A`.** `5AC5` (service `33`) has one caller
  (`5C23`); the other `C7 33` bytes in the ROM are inside sample data
  (`0DAA1B`, `0DC7A0`), and nothing calls the kernel's `233F` directly. There
  is no wave-RAM streamer (Duke's `4E36`) and no BIOS click sample (Duke's
  `50DF`).
- **Deliberate stops all use service `34`** with `r0 & 3 == 0`, which
  `sample_overlap` treats as a stop:
  - `20:403E-4040` (`r0=4`, after stopping the music; leaving the fight),
  - `21:7149-714B` (`r0=0C`; round transitions and the continue screen
    ending; one fired at frame 5713, before the round 2 intro),
  - `21:72BE-72DE` and `23:7EF5-7F18` (`r0=4`; the system key events `88`,
    `89` and `8A`, which Duke's notes identify as including the Sound key
    (`89`) and Pause (`8A`)). These then hand Timer1 to the kernel (`59CD`)
    around service `78`, and give it back (`59E8`).
- `59CD` installs the idle tick without clearing `$A8`, which would silence a
  sample without a stop; all three callers (`20:4053`, `21:7321`,
  `23:7F33`) come after a service `34` stop, so no ghost is left behind.
- The end routine `552E` is reached only from the streamer's own end of data.
- With sound off (`$BC` bit 5) the start leaves `SGC` bit 7 clear, so a cut
  sample is not heard and `sample_cut` makes no ghost.
- Longest sample: `0C`, 15,985 bytes (4.0 s), inside the ghost cap of 32 KiB.
  It is never cut in practice: the loop waits for idle, and in link play the
  continue-screen stop (`714B`) or a system event ends it through service `34`.

### Patch candidates

#### 1. Overlapping sounds (emulator only; built, part of patch 2)

Overlap needs no ROM edits here: the `music-and-samples` enhancement that
`fighters-megamix/music-under-samples` names turns it on.

- `21:70F1` is deliberately left alone (section 3).
- There is no voice priority patch for this game, so no hook point needs
  claiming. A future priority gate would hook `20:5C0A`-`5C21` (for example
  the `MMU4` write `0x41C0C` `58 22 28`).
- The biggest audible gain: attack sound `02`, which the stock game stops in
  the same frame whenever a hit lands, is heard under the hit.

Verified with the equivalent host option (`--overlap-samples`; a patch
definition file cannot name an enhancement):

- Fight fixture, 1,200 frames, no input (`ov0.wav` vs `st0.wav`, both
  `--audio-speaker`): same final framebuffer (`8211AC8C`), so the game is
  unchanged. Overall RMS 5362 vs 5120; 46 of 199 100-ms blocks differ, all
  starting at the cut frames above (5149-5227, 5316-5370, 5406-5436,
  5465-5525, 5561-5591, 5788).
- Same with A/B and Right pressed for 1,300 frames (`ov.wav`, `ov.png`): the
  fight continues (health 42 → 17 on the sheet), framebuffer `A859C152` in
  both runs, 17 of 217 blocks differ, and silent blocks are the same (5 vs 5).

#### 2. Music under samples and the tone-restore bug (built)

The music side of Duke's patches 2 and 3 applies to this driver at these
addresses. They are built as `fighters-megamix/music-resume` (the two
register fixes, real-hardware safe) and `fighters-megamix/music-under-samples`
("Music and sounds together": all four, with the `music-and-samples`
enhancement, which also turns on overlap, candidate 1):

| Offset | Original | Duke equivalent |
|---|---|---|
| `0x4155C` (`20:555C`) | `A8 00` (bset r0,#0) | patch 2: `A8 01` |
| `0x41561` (`20:5561`) | `A9 00` (bset r0,#1) | patch 2: `A9 01` |
| `0x414CA` (`20:54CA`) | `88 A8 03` | patch 3: `FF FF FF` |
| `0x41526` (`20:5526`) | `58 88 40` (mov SGC,#88) | patch 3: `56 88 40`; `5519`/`551C` are in the ramp, skipped after `5C0A` |

Fighters MegaMix also plays sound effects on the tone channels between
samples (cartridge-survey, "Tone and DAC levels"), so `SGC` tone bits during a
sample may belong to a sound effect, not the music. In practice, from the
fight fixture's route with A and Right pressed through frame 6800, a sample
was playing in 1,405 of 1,801 vblanks after frame 5000. Stock had the tone
channels off in all of them; patched, they were on in 1,093 (the rest are
rests between notes), and every idle vblank had them on. The fight runs a
little differently (the music tick now runs during samples, as with Duke's
patch), but both runs reach round 2 normally.

### Reproduce

From `emulator/` (G = `target/agents/game-analyst/fmm`; scratch only):

```
# requests ($F9 writes, pc 5C14 = a request) and sample starts/ends/cuts
tools/agent-cli.sh trace --fixture fighters-megamix-fight --steps 15000000 \
  --until-write F9 --log-writes -o $G/w7.txt
tools/agent-cli.sh trace --fixture fighters-megamix-fight --steps 15000000 \
  --until-write 0102 --log-writes -o $G/w6.txt     # 54ED start, 5543 end, 23AA cut/stop
# the continue-screen loop (--from-frame and --press count from the fixture)
tools/agent-cli.sh trace --fixture fighters-megamix-fight --from-frame 2380 \
  --steps 31000000 -o $G/t3.txt                    # grep " 70F1: 49 5B 2C"
# counter-test of 70F1 from power-on
tools/agent-cli.sh trace --cart "../Roms/Fighters MegaMix (1998) (71-739).tgc" \
  --patch-defs $G/always0c.toml --patch fighters-megamix/test-always-0c \
  --tap 1200:30:40:60 --press 4100:a:5 --press 4220:a:5 --press 4400:a:5 \
  --press 4600:a:5 --steps 125000000 --until-write F9 --log-writes -o $G/w5.txt
# overlap audio
tools/agent-cli.sh run --fixture fighters-megamix-fight --frames 1200 \
  --audio-speaker --overlap-samples --audio $G/ov0.wav
python -I $G/decode.py "<cart>" "<external BIOS>" $G/samples   # WAVs of 00-0D
```

### Open questions

- Confirm the ID classes by listening to `samples/sXX.wav`, especially
  `05`-`08` and `0A`, and whether `00`/`01` are hit versus block.
- Whether `02`'s callers `20:4753`/`4765` are player 1 and player 2 (`$CB`
  and `$DF`).
- Link play was not run. The slave replays the master's requests (`20:4769`),
  so each console cuts and overlaps on its own; nothing there tests busy.
