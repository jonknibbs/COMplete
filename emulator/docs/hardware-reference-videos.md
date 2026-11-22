# Real-hardware reference videos

This document covers the footage of a real Game.com and how to use it to check
the emulator's accuracy. The footage lets us compare emulator output with what
the console actually displays, and gives a few timing anchors.

- The videos live in `<repo>/reference/`, which git ignores. They are about
  155 MB of third-party YouTube content and must not be committed.
- The tooling is [tools/refvideo/refvideo.py](../tools/refvideo/refvideo.py).
- The keyframe definitions and calibrated LCD corners are in
  [tools/refvideo/manifest.json](../tools/refvideo/manifest.json). This file is
  tracked, so the calibration work survives even if the videos are re-fetched.
- Generated output goes to `reference/extracted/`. It is also ignored, and you
  can regenerate it at any time.

## Video catalogue

All seven clips are browser screen captures of Classic Game Room reviews on
YouTube, not direct recordings. They are 1072×1032 and nominally
29.3–29.9 fps, with a **variable frame rate**: frame gaps range from 16.7 to
41.7 ms, and Robotron has one 441 ms gap. The clips contain YouTube and browser
interface elements, camera cuts, zooms, hands and glare.

| File | Content | Keyframes |
|---|---|---|
| `boot_up.mp4` | Power-on BIOS intro, then the main menu (0–7.2 s is a paused still) | `boot-*` |
| `cart_select.mp4` | Two carts inserted: the BIOS **two-slot cartridge chooser** (Lights Out and RE2), then the RE2 intro | `cartsel-*` |
| `resident_evil_2.mp4` | RE2 title, street scene, death splats, YOU DIED | `re2-*` |
| `fighters_megamix.mp4` | Stage 1, Pai vs Bark; the LCD is zoomed from 20 to 36 s and both timers are readable | `fmm-*` |
| `the_lost_world_1.mp4` | Jungle, cliff and cave gameplay with the HUD | `lw1-*` |
| `the_lost_world_2.mp4` | Title, HARDING/TEMBO select, Area 1 map, Humvee, stegosaurus card, Humvee chase | `lw2-*` |
| `williams_arcade_robotron.mp4` | Robotron gameplay, PLAYER 1 WAVE 03, concentric-rectangle transition | `wac-*` |

The manifest has 28 keyframes. Each one records:

- `t` (seconds), and `avg`, the number of frames averaged.
- `quad`, the LCD corners in video pixels, in the order TL, TR, BR, BL.
- An optional `mask` of LCD-pixel rectangles that compare ignores, such as the
  seek bar, glare or a hand.
- A text `note` describing what is on screen.
- An optional `emulator.frames` hint: the BIOS frame that shows the same screen.

`lw2-title` is filmed at a steep angle, so its corners are only approximate.

## Toolkit

You need Python 3.9 or later with `opencv-python` and `numpy`. ffmpeg is not
required. Run these commands from anywhere in the repository:

```powershell
$t = "emulator\tools\refvideo\refvideo.py"
python $t sheet                       # contact sheets per video -> reference/extracted/sheets
python $t grid boot_up 13.0 --quad 268,228,835,226,858,680,265,682   # pick or verify corners
python $t extract                     # rectify all keyframes (or: --id boot-menu)
python $t check                       # montage of every keyframe -> reference/extracted/check.png
python $t compare boot-menu shot.ppm --diff diff.png
python $t calibrate boot-menu shot.ppm --write
python $t activity fighters_megamix --quad fmm-stage1-a --start 20 --end 36 --csv fmm.csv
```

### extract

For each keyframe, `extract` averages `avg` frames and warps the LCD quad to
800×640. It applies a 5×5 median filter, which removes the touch-screen
spacer-dot grid and camera noise. It then area-downsamples to 200×160 and
normalises the 1st–99th percentile to 0–1.

It writes three images per keyframe:

- `<id>.png`: the comparison input.
- `<id>_x4.png`: the rectified colour frame at 4×.
- `<id>_q.png`: a 4-shade k-means preview.

The per-keyframe shade levels go to `levels.json`. These levels depend on the
camera, so treat them as rough.

### compare

`compare` blurs both images (σ = 1.2 LCD pixels by default) to absorb the camera
softness, then searches scale (0.92–1.08) and offset (±8 pixels) for the best
masked normalised cross-correlation (NCC). The screenshot can be a `gc-cli` PPM
or any PNG. The default pass threshold is 0.6, and the command exits with code 1
on a mismatch, so you can use it in scripts. `--diff` writes a side-by-side
image of reference, emulator and difference.

### calibrate

`calibrate` hill-climbs the four corners to maximise NCC against an emulator
screenshot that you know shows the same screen. `--write` updates the quad in
the manifest in place and keeps the hand formatting. Use `--same-shot` to update
every keyframe in that video that shares the old quad, or `--apply ID...` to
name them.

Only calibrate against screens the emulator already renders correctly, such as
static BIOS screens. Otherwise you are fitting the corners to an emulator bug.

### activity

`activity` reports the per-frame mean luma and change inside the LCD, in either
a video or an emulator frame dump (`--emu DUMP --emu-from N`). Use it to time
animations and fades.

- `--roi X0 Y0 X1 Y1` restricts the analysis to a rectangle in LCD pixels
  (0–199, 0–159), for example a timer digit. This is far more robust than
  whole-screen change, which camera noise dominates.
- `--motion` adds the scroll velocity measured by phase correlation, in pixels
  per second.
- Consecutive frames above `--threshold` are merged into events, and the
  command prints the median and mean interval between events in milliseconds
  and in 59.73 Hz frames. For emulator dumps the default threshold is 0, so
  any pixel change counts.
- `--csv` writes `time_s,mean_luma,mean_abs_change,dx,dy` per frame.

### timeline and dumpsheet

`timeline` matches every video frame in a window against every frame of an
emulator dump, by NCC, and fits a monotonic path. It prints the emulator frame
that each video frame best matches and the overall speed ratio. `--align
VIDEO_S EMU_FRAME` overrides the automatic anchor. `--plot` writes a graph.

The fit is unreliable when consecutive frames are nearly identical, as in the
RE2 cart drop, and NCC cannot match uniform frames (white or black). In those
cases, time events by hand with `activity --roi` or by eye with `dumpsheet`.

`dumpsheet DUMP --emu-from N` makes a labelled contact sheet of an emulator
dump, either `--every K` frames or a list of `--frames`.

### Emulator capture workflow

Each `gc-cli run` boots from scratch, so `--frames N` is an absolute BIOS frame
number:

```powershell
cd emulator
cargo build --release -p gc-cli
$env:GC_ROM_DIR = (Resolve-Path ..\Roms).Path
.\target\release\gc-cli.exe run --frames 440 --screenshot $env:TEMP\f440.ppm
python tools\refvideo\refvideo.py compare boot-tiger-gamecom $env:TEMP\f440.ppm --diff $env:TEMP\d.png
```

For timing work, dump every frame instead of taking a screenshot.
`--dump-frames FILE` appends each 200×160 framebuffer (one byte per pixel,
pen 0–3, 32,000 bytes per frame) after every frame. `--dump-from N` skips
frames up to N, so record *i* is frame N + *i* + 1. Dumps are large, about
1.9 MB per emulated second, so keep them in `%TEMP%`.

```powershell
.\target\release\gc-cli.exe run --cart "..\Roms\Resident Evil 2 (1998) (71-745).tgc" `
    --frames 2000 --tap 1200:30:40:60 --dump-frames $env:TEMP\re2.raw --dump-from 1200
python tools\refvideo\refvideo.py dumpsheet $env:TEMP\re2.raw --emu-from 1200 --every 20
python tools\refvideo\refvideo.py activity --emu $env:TEMP\re2.raw --emu-from 1200 --roi 60 40 140 120
```

The input scripts used to reach each scene measured below are:

| Scene | Cart | Script (`gc-cli run` arguments) | Scene frames |
|---|---|---|---|
| Boot and menu | none | `--frames 700` | sphere 2, menu 487 |
| RE2 cart insert | Resident Evil 2 | `--tap 1200:30:40:60` | drop 1261, slot 1319 |
| FMM round 1 | Fighters MegaMix | `--tap 1200:30:40:60`, `--press F:a:4` for F = 2700, 2800 … 3600 | ROUND 1 ~3141, timer from 3347 |
| Robotron wave intro | Williams Arcade Classics | `--tap 1200:30:40:60 --press 2000:right:4 --press 2080:right:4 --press 2200:a:4 --press 2500:a:4` | WAVE 01 2525, play 2640 |
| Lost World intro | Lost World | `--tap 1200:30:40:60`, `--press F:a:4` for F = 2200, 2400, 2600, 2800 | Humvee 2603, AREA 1 typing 2879 |

The scene frames apply without `--dma-timing`. With it, everything shifts
later and fixed-frame presses can land on a different screen.

### Validation

These scores were measured with the current BIOS and manifest:

| Keyframe | Emulator screenshot | NCC | Result |
|---|---|---|---|
| boot-tiger-gamecom | BIOS frame 440 | 0.937 | Match |
| boot-tiger | BIOS frame 240 | 0.938 | Match |
| boot-menu | BIOS frame 600 | 0.719 | Match (icons animate, see below) |
| boot-menu | BIOS frame 440 (logo) | 0.002 | Negative control |
| re2-street | BIOS frame 600 (menu) | −0.063 | Negative control |
| fmm-stage1-a | BIOS frame 600 (menu) | −0.008 | Negative control |

The `boot-menu` shot is framed differently from the earlier boot keyframes.
With the shared quad it scored 0.36. After `calibrate` it scores 0.72.

## Findings

### Boot timeline

Real times come from the continuous shot in `boot_up.mp4`. Emulator frames come
from a full frame dump of a cold boot. Real durations are converted at
59.73 frames per second.

| Phase | Real (video s) | Real frames | Emulator frames | `--dma-timing` |
|---|---|---|---|---|
| First sphere → spheres merge | 7.52 → 8.25 | 43.8 | 52 | — |
| Merged sphere held | 8.25 → 8.78 | 31.8 | **12** | — |
| Starburst → TIGER complete | | 110 | 105 | — |
| TIGER → game.com | | 64 | 58 | — |
| game.com assembly | | 55.7 | 58 | — |
| Logo held | | ~108 | **134** | 134 |
| White screen → menu | 14.74 → 14.84 | ~6–8 | 7 | 8 |
| **First sphere → menu** | 7.52 → 14.84 | **~421** | **426** | ~450 |

- **Overall timing matches** within about 1% at default settings. The phases
  inside it do not: the merged-sphere hold is far too short, and the logo hold
  is about 26 frames too long. The two errors largely cancel out.
- **White frame.** Real hardware also fades the logo to white before the menu,
  so the emulator's white frames 480–486 are correct. An earlier version of
  this document said otherwise. On hardware the menu then appears with low
  contrast that settles over about 0.4 s, which is probably LCD response
  rather than a fade.
- **HANDOFF frame numbers.** The handoff gives frame 300 for the Tiger logo and
  frame 1200 for the menu. Those are safe sampling points, not event times. The
  menu is already up by frame 487.

### Menu shade levels (tentative)

On the main menu the emulator draws three shades: pens 1, 2 and 4. I aligned the
emulator frame to the reference and took the real luma under each pen:

| Pen | Emulator RGB | Real luma (median, normalised) |
|---|---|---|
| 1 (dark) | `0F4F2F` | 0.15 |
| 2 (mid) | `6F8F4F` | 0.52 |
| 4 (light) | `DFFF8F` | 0.78 |

Normalised between the darkest and lightest shade, the emulator's mid shade is
at about 0.40, while the real LCD's is at about 0.58. The mid-tones on the real
unit look lighter, which is why the menu circles appear washed out in the video.

Camera gamma and YouTube compression affect these numbers, so this is not proof
of a palette error. However, it is a consistent direction worth checking
against other sources before changing `PENS` or `lcd_palette` in
`gc-core/src/system.rs`.

### Menu icons animate in the emulator but not on hardware

In the emulator, all six menu icons swing in lock-step from frame 499. They
step every 7 frames through the pose cycle 0, 1, 2, 3, 4, 3, 2, 1, 0, 5, which
is 70 frames or 1.17 s, and the +/- marks blink. With `--dma-timing` the step is
about 7.8 frames.

On hardware, the icons look static in both menu shots (`boot_up` 14.9–15.8 s
and `cart_select` 5.4–6.0 s):

- Zoomed crops of the calendar icon never tilt.
- Frame-to-frame differences stay at or below 4.5 grey levels at a real
  contrast of about 27. An emulator pose step would show about 10.
- The variance map over the whole window is flat.

The real icons are in a different pose from emulator frame 600, which explains
most of the `boot-menu` residual. Do not "fix" it by calibrating further.

The observation windows are only 0.6–0.9 s long, so the animation could still
start after an idle delay, or play only on the selected icon. Treat this as a
likely discrepancy and find a longer real-hardware menu recording before
changing the BIOS timing.

### Two-slot cartridge chooser

With carts in both slots, choosing CARTRIDGE opens a BIOS screen showing both
cart icons, LIGHTS OUT on the left and RESIDENT EVIL 2 on the right. The player
then picks one with the stylus. The emulator currently models only one cart, and
its cart-2 probe fails.

`cartsel-dual-slot` is the visual target for implementing slot 2. The icons are
probably drawn from each cartridge's header icon data, but this has not been
verified.

### LCD response and ghosting

The real LCD responds slowly. A digit change blends across about one to two
video frames, which is about 33–66 ms. Moving sprites leave visible trails,
which you can see in the Fighters MegaMix fights and the Robotron transition.

The emulator shows each frame exactly, with no persistence. A simple
exponential blend in the frontend, using a time constant of tens of
milliseconds, would approximate the real look. It should stay a display option
so that screenshots and CRCs remain exact.

### Timing and animation speed comparison

Each scene below was reached with the input scripts in the capture workflow
table and timed frame by frame on both sides. Real seconds are converted at
59.73 frames per second. The last column repeats the emulator measurement with
`gc-cli run --dma-timing`.

#### RE2 cartridge insert (`cart_select.mp4`, quad `cartsel-re2-intro`)

Real events were found by matching an ROI against the emulator's own cart
poses.

| Segment | Real | Emulator | `--dma-timing` |
|---|---|---|---|
| Cart drop step | ~10.6 f (8.10, 8.33, 8.53, 8.64, 8.81 s) | 9 f | ~10 f |
| Landed in slot, held | 39 f | **14 f** | 14 f |
| Slot → white cart | 38.5 f | 41 f | — |
| Normal cart between white cart and wipe | ~19 f | **absent** | — |
| First drop step → wipe | 159 f | **111 f** | — |

The emulator's white cart (frames 1360–1376) goes straight into the wipe.
Hardware shows the normal cart again for about 19 frames first.

#### Fighters MegaMix round timer (`fighters_megamix.mp4`, quad `fmm-stage1-a`)

The round timer and the elapsed timer always sum to 45, so they tick together.
The real ones digit was classified with the emulator's own digit glyphs. Real
tick onsets were 20.9, 21.36, 22.45, 23.33, 24.30, 25.20, 25.97, 26.97, 27.93
and 28.93 s, then a camera move, then 33.71, 34.67 and 35.65 s.

| Measure | Real | Emulator | `--dma-timing` |
|---|---|---|---|
| Mean frames per tick | **~55** (46–62) | **40.9** in round 1, 32.3 in round 2 | **~100** (77–110) |
| Fastest tick | 46 f | 21 f | 77 f |

- In the emulator, the timer ROI is x 91–109, y 13–23.
- The game loop alternates between 7–8 frames and 2–3 frames per update. A
  timer tick is about 8 loop iterations, so the tick length depends on scene
  load. Light scenes hit 21–22 frames per tick, which never happens on
  hardware.
- At default settings, FMM runs between 35% and 2.6× too fast. With DMA timing
  it runs about 1.8× too slow. The real cost lies between the two models.

#### Robotron wave intro (`williams_arcade_robotron.mp4`, quad `wac-robotron-wave`)

| Segment | Real | Emulator |
|---|---|---|
| PLAYER 1 WAVE text alone | ~28 f | **13 f** |
| Rectangles expand to full screen | ~36 f | ~44 f |
| Full screen → gameplay | ~37 f | **56 f** |

The emulator fills the centre white (frames 2592–2639) before gameplay. The
real clip shows no white collapse, but it may be edited there.

Gameplay update rate is inconclusive. Real spectral peaks are at 3.5–4.7 Hz
and 8.5 Hz, while the emulator peaks at 8.5–8.9 Hz with a game loop of about
7 frames.

#### The Lost World intro (`the_lost_world_2.mp4`)

| Measure | Real | Emulator | `--dma-timing` |
|---|---|---|---|
| AREA 1 STEGOSAURUS typing | **~8–10 f/char** | **4 f/char** | 5 f/char |
| AREA screen duration | ~90 f | ~79 f | ~84 f |
| Stego info bar step | — | ~8 f | ~9 f |
| Humvee caption | Alternates HUMVEE / HUMVEE CARGO CARRIER about every 1 s | Static for 200–1,300 f | Static |

- Real typing onsets were ARE 13.22, AREA 13.42, "1" 13.52, S 13.62, ST 13.82,
  STE 14.02, STEG 14.12, STEGO 14.25, STEGOS 14.42 and STEGOSA 14.48 s, then a
  cut to gameplay at 14.65 s.
- The screen time is close, so it is timer-driven. Drawing each character is
  CPU-bound and runs about twice as fast.
- The Humvee caption alternation may be caused by the player pressing
  left/right, so it is unconfirmed.

#### Conclusions

1. **Timer- and vblank-paced durations match.** These include boot as a whole,
   screen holds and the Lost World AREA screen.
2. **CPU-bound work runs too fast in the emulator.** Examples are the
   merged-sphere hold, RE2 landing hold, Robotron text hold, Lost World typing
   and the FMM game loop. They run 1.5–3× too fast.
3. **`--dma-timing` is not the whole answer.** The desktop enables it by
   default. It brings RE2 drop steps close
   to hardware and helps typing a little. It does not change the holds, and it
   makes FMM about 1.8× too slow. Its fixed 2,000 cycles per kilopixel was
   tuned on Batman and Robin. The real cost probably depends on more than pixel
   count, such as transfer mode or bus contention.
4. **Some phases are too slow in the emulator.** These are the sphere bounce,
   the logo hold and the Robotron expansion and play-in. A uniform CPU slowdown
   cannot fix them, so they point at specific timers or wait loops.
5. **Where to investigate.** Memory, ROM and VRAM wait states (none are
   modelled), and the per-instruction cycle table. `gc-core` takes cycle counts
   from MAME `sm85ops.h`, which have not been verified on silicon. Then
   recalibrate DMA cost against FMM's 55 frames per tick and RE2's 10.6-frame
   drop step together, not Batman alone.

#### Caveats

- The videos have a variable frame rate around 30 fps. Event times are
  accurate to about one video frame, or about ±2 emulator frames.
- The videos assume YouTube played at 1×.
- LCD ghosting smears transitions over one to two video frames.
- Some real sequences may differ because of player input or video edits.
- The menu observation windows are short.
- Not measured yet: the Lost World Humvee chase scroll speed. Use `activity
  the_lost_world_2 --quad lw2-humvee-chase --start 15.5 --end 37 --motion` and
  the same on an emulator dump.

### Other observations

- **Touch-screen spacer dots.** The resistive touch layer shows a regular grid
  of bright dots across the whole LCD. They come from the glass, not the image,
  and the median filter removes them.
- **Robotron HUD.** The HUD has two lines: `PLAYER1 ☺=02 PLAYER2 ☺=00` and
  `SCORE: 5000 SCORE: 0`. Between waves, a `PLAYER 1 / WAVE 03` screen appears
  over the faded play field, then a concentric-rectangle wipe.
- **RE2 intro.** A dithered arch-and-corridor scene leads into a dim
  "RESIDENT EVIL 2" title, which fades in on a dark background.

## Suggested follow-up

1. Model memory and VRAM wait states, or check the SM85 cycle table on real
   silicon. Then recalibrate the DMA cost so that the FMM timer gives about 55
   frames per tick, the RE2 drop steps take about 10.6 frames and Lost World
   types about 9 frames per character, all with one setting. See "Timing and
   animation speed comparison".
2. Find a longer real-hardware menu recording to confirm whether the menu icons
   animate. If they don't, fix the BIOS menu.
3. Check the RE2 insert sequence, where the normal cart should reappear for
   about 19 frames between the white cart and the wipe, and the boot
   merged-sphere and logo holds.
4. Implement the two-slot cartridge chooser using `cartsel-dual-slot` as the
   visual target.
5. Add an optional LCD persistence or ghosting filter to `gc-desktop`.
6. Cross-check the mid-shade brightness with other real-hardware photos.
7. As cartridges boot further, add `emulator.frames` hints, plus `--press` and
   `--tap` scripts, to the game keyframes so `compare` can cover them. Use
   `calibrate` only once a screen is known to be correct.
