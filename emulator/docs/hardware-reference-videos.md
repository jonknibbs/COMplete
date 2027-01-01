# Real-hardware reference videos

This document covers the footage of a real Game.com and how to use it to check
the emulator's accuracy. The footage lets us compare emulator output with what
the console actually displays, and gives a few timing anchors.

- The videos live in `<repo>/reference/`, which git ignores. They are about
  150 MB of third-party YouTube content and must not be committed.
- The tooling is [tools/refvideo/refvideo.py](../tools/refvideo/refvideo.py).
- The keyframe definitions and calibrated LCD corners are in
  [tools/refvideo/manifest.json](../tools/refvideo/manifest.json). This file is
  tracked, so the calibration work survives even if the videos are re-fetched.
- Generated output goes to `reference/extracted/`. It is also ignored, and you
  can regenerate it at any time.

## Video catalogue

All eight clips are browser screen captures of YouTube videos, not direct
recordings: seven Classic Game Room reviews and one Yahweasel Longplays
camera recording (`batmand_&_robin.mp4`). They are 1072×1032 and nominally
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
| `batmand_&_robin.mp4` | Batman and Robin, one continuous head-on shot: truck and sun-emblem street, two scrolls right to a chain-link gate; HUD readable | `bat-*` |
| `duke_nukem_3d.mp4` | Duke Nukem 3D, CGR review fetched with yt-dlp (1920×1080, 29.97 fps). Level 1 start 61–85 s; Space Port bar and fights 167–256 s, from two fixed camera positions. The LCD's slow response smears each redraw over about 5 video frames | `duke-*` |

The manifest has 34 keyframes. Each one records:

- `t` (seconds), and `avg`, the number of frames averaged.
- `quad`, the LCD corners in video pixels, in the order TL, TR, BR, BL.
- An optional `mask` of LCD-pixel rectangles that compare ignores, such as the
  seek bar, glare or a hand.
- A text `note` describing what is on screen.
- An optional `emulator.frames` hint: the BIOS frame that shows the same screen.

`lw2-title` is filmed at a steep angle, so its corners are only approximate.

The Batman clip hides the top of the glass under the YouTube header, so its
quad was not taken from the glass edges. It was fitted, with square pixels, to
the static HUD of an emulator gameplay frame: the lives `03` and the score
digits land on LCD x 24–35 and 120–181 in both. The YouTube controls darken
rows 145–160 from about 5 s, so every `bat-*` keyframe masks the bottom rows.

## Toolkit

You need Python 3.9 or later with `opencv-python` and `numpy`. ffmpeg is not
required. Run these commands from anywhere in the repository:

```powershell
$t = "emulator\tools\refvideo\refvideo.py"
python $t fetch https://www.youtube.com/watch?v=ID sonic_jam --start 1:30 --end 2:10 --content "Zone 1"
python $t fetch --missing             # re-download every manifest video that has a url
python $t sheet fighters_megamix --text   # scene list only (no image)
python $t sheet fighters_megamix         # rectified scene sheet, ~1500 tokens -> reference/extracted/sheets
python $t sheet resident_evil_2 --start 12 --end 16 --scan 0.04  # zoom in on one stretch
python $t sheet boot_up --raw            # unrectified frames, for picking corners
python $t grid boot_up 13.0 --quad 268,228,835,226,858,680,265,682   # pick or verify corners
python $t extract                     # rectify all keyframes (or: --id boot-menu)
python $t check                       # montage of every keyframe -> reference/extracted/check.png
python $t check boot- --scale 1       # one video's keyframes at native size
python $t compare boot-menu shot.ppm --diff diff.png
python $t calibrate boot-menu shot.ppm --write
python $t activity fighters_megamix --quad fmm-stage1-a --start 20 --end 36 --csv fmm.csv
```

### fetch

`fetch URL NAME` downloads a video with yt-dlp into `reference/NAME.mp4` and
adds it to the manifest, with its `url`, its `section` and the uploader and
title as `source`. It needs `python -m pip install yt-dlp imageio-ffmpeg`, plus
Node or Deno on PATH, which yt-dlp uses to answer YouTube's JavaScript
challenges. The ffmpeg binary that imageio-ffmpeg provides is copied to
`reference/.bin/`, so you do not need a system ffmpeg.

- `--start`/`--end` (seconds or `M:SS`) download only that section. The cut is
  frame-accurate because the section is re-encoded.
- Only H.264 video is chosen, at most `--height` (1080) lines, because every
  OpenCV build can decode it. `--audio` keeps the soundtrack as well.
- The URL can be a search, for example `"ytsearch1:game.com sonic jam gameplay"`.
  The manifest stores the resolved video URL.
- `fetch --missing` downloads every manifest video that has a `url` but no
  local file, so `reference/` can be rebuilt from the manifest. The eight
  original screen captures have no `url`.

A fetched video has no keyframes, so `sheet` shows the whole frame until you
add keyframes with corners. Use `sheet NAME --text` to find the scenes, then
`grid NAME T` to pick the corners.

The footage is third-party content. Keep it in the git-ignored `reference/`
folder and never commit it.

### sheet

`sheet` is the cheap way to see what a video shows. It samples the video every
`--scan` seconds (0.1 by default). Each sample is rectified with the quad of the
video's nearest keyframe, so camera shots without a keyframe come out skewed.
The command then keeps a frame only when it differs from the last kept one by
more than `--min-change` (mean luma change, 0.04 by default), so a static screen
costs one tile however long it lasts. When there are too many scenes, it raises
the threshold until they fit `--budget` (about 1500 image tokens by default).
The sheet never exceeds 1568 px on either side, so it is not downscaled when
read. `--scale 0.5` gives a 100×80 overview with four times as many tiles.

It prints one line per scene (time range, mean luma and any keyframes inside),
then the sheet's size and approximate token cost. `--text` prints only the list.
Read the list first, then view the sheet, or zoom in with `--start`/`--end`.
The rectified samples are cached in `reference/extracted/cache/`, so rerunning
with a different budget or threshold is instant.

`--raw` makes a sheet of whole browser frames, for videos or shots that do not
have corners yet.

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
on a mismatch, so you can use it in scripts. `--diff` writes a native 600×160
image (about 130 tokens) of reference, emulator and difference. When a
compare passes, you do not need to look at it.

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
| Lost World intro | Lost World | `--tap 1200:30:40:60`, `--press F:a:4` for F = 2200, 2400, 2600, 2800, 3000 (10-frame presses with `--blit-irq-loss`) | Area map 2605, Humvee 2804, AREA 1 typing 3115 (2026-12-19) |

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

The emulator now has an optional response model, a display option in
`gc-desktop` (Video > LCD effects > Ghosting, `lcd_ghosting=hardware`; `subtle`
is a fainter version). Each pixel eases toward the game's value with an
exponential response, in `crates/gc-desktop/src/presentation.rs`. Screenshots,
recordings and CRCs stay exact. The constants were fitted to the boot logo to
white to menu change in `boot_up.mp4`:

- Lightening time constant: 70 ms.
- Darkening time constant: 200 ms. Lightening is faster than darkening.
- Fit residual 43, against about 10,700 with no response and about 2,150 for
  the best single time constant.
- The fit predicts a trail about 3 px long at 40 px/s, which is consistent with
  the Batman footage.
- `subtle` halves both constants (35 ms and 100 ms).

### Timing and animation speed comparison

Each scene below was reached with the input scripts in the capture workflow
table and timed frame by frame on both sides. Real seconds are converted at
59.73 frames per second. The last column repeats the emulator measurement with
`gc-cli run --dma-timing`. Most of these emulator figures predate the latched
interrupts and the 5 MHz timer clock; see the follow-up sections below for
current values.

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

#### Batman and Robin scroll (`batmand_&_robin.mp4`, quad `bat-truck-a`)

The clip has two scrolls right while Batman walks: 7.70–9.78 s and
11.43–12.09 s. LCD ghosting smears the scene too much for phase correlation,
which reports only about a third of the shift, so the sun emblem was tracked
by template matching on the rectified frames instead. The emulator was
measured from the documented frame-3700 gameplay state (see
[batman-and-robin-design.md](batman-and-robin-design.md#reproduce-the-checks)),
advanced with Right held 8 of every 10 frames and A tapped every 30 frames
for 3,770 frames past the state, which reaches an unobstructed scroll. From
there, Right was held for 240 frames and `activity --motion --roi 0 30 200 100`
was run on the dump.

| Measure | Real | Instant DMA | DMA timing (1.5 cycles/pixel) | DMA timing (1.0 cycle/pixel) |
|---|---|---|---|---|
| Scroll speed (px/s) | **38.4** (80 px in 2.08 s; second scroll ~40) | 65.7 | **31.2** | ~36-40† |
| Scroll per update (px) | — | 1.90 | 1.89 | 1.89 |
| Vblanks per update | ~2.9 (from 38.4 px/s at 1.89 px) | 1.75 | **3.68** (3 or 4) | 2.83-3.16† |
| Speed relative to hardware | 1 | 1.71× | 0.81× | 0.93-1.04× |

† From scenes with two or three enemies; see
[Follow-up: Batman DMA refit](#follow-up-batman-dma-refit).

- Both emulator modes scroll the same 1.9 px per update, so the game advances
  a fixed step per update, and the real update rate is about 20 per second.
- DMA timing was fitted to about 3 vblanks per update with Batman standing in
  the first scene. While scrolling, the same cost gives 3.68, so it is about
  20% too slow there. Scrolling redraws more of the background per update, so
  the blit load is heavier; a flat per-pixel cost over-charges it.
- The real scene (truck and sun emblem, score 17,750) is later than the
  scene the emulator measurement scrolls through, so their blit loads are
  not identical. Scripted play dies before reaching the truck, so no keyframe
  has an `emulator.frames` hint yet, and the first-scene frame scores 0.21
  against `bat-truck-a` (a negative control).
- `bat-gate-a` is taken mid-scroll and shows the LCD ghosting clearly: the
  emblem trails by several pixels at about 40 px/s.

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

### Follow-up: latched interrupts and DMA recalibration

The biggest cause of the fast timing was interrupt handling, not instruction
cycle counts. The datasheet confirms the 5.5296 MHz CPU clock, the timer
prescalers and sampled instruction timings. Its `IR0`/`IR1` registers are
request latches, and the BIOS Timer1 handler never clears `IR1`, so the
hardware must hold a request until it is accepted and clear it then. The
emulator, following MAME, dropped any request that could not be taken at
once. Games mask everything but DMA during each blit (kernel `34AE`) and
inside interrupt handlers, so about 30% of Timer1 interrupts were lost.
Timer1 drives PCM streaming. Game clocks gated on sound, such as Fighters
MegaMix's round timer (`$0259` waits for the ISR to clear `$015C`), ran
ahead.

Requests now latch by default (`--mame-irq` restores the old behaviour). The
DMA cost was refitted with latching to 1.5 cycles per pixel: Batman and
Robin's mean update interval from one gameplay state is 2.92 vblanks at 1.4
and 3.11 at 1.6, against 3 on hardware. Measured from save states taken just
before each scene, with the desktop defaults (latched interrupts and DMA
timing):

| Measure | Real | MAME interrupts | MAME + DMA timing* | Latched + DMA 1.5 |
|---|---|---|---|---|
| FMM round timer (frames/tick) | ~55 (46–62) | 33 | 104 | 59 |
| Lost World typing (frames/char) | 8–10 | 4 | 5 | 6 |
| Batman update interval (vblanks) | 3 | 1.5 | 3 | 3 |
| Boot, first sphere to menu (frames) | 421 | 416 | 431 | 373 |
| Robotron text hold (frames) | 28 | 13–14 | 13–14 | 12–15 |

\* At 2.0 cycles per pixel (the old setting) for FMM and Batman, and at 1.5 for the
other rows.

FMM and Batman now match together, which no DMA cost did before. Problems
remain:

- Lost World typing and the RE2 drop steps want about 5 cycles per pixel
  (8–9 frames per character and 10–11-frame steps at 5.0). That would make
  Batman about 30% and FMM about 2× too slow. No per-pixel plus
  per-transfer model fits all four: Lost World (about 1,080 pixels per
  transfer, mostly overwrite mode `03`) and Batman (about 1,290, mostly
  transparent `02` by count but `03` by pixels) have similar transfer
  shapes. The remaining difference is likely elsewhere, for example
  cartridge ROM or VRAM wait states on CPU accesses.
- The boot sequence total is now 373 frames against 421. Phase by phase,
  latching moves the merged-sphere hold (18 against 31.8) and logo hold
  (100 against 108) toward hardware, but the starburst-to-TIGER and
  TIGER-to-logo phases (88–103 against 110–120) get shorter.

These figures were measured when DMA timing delayed the completion interrupt.
That model froze Batman and Robin after long play: a full-screen blit held
Timer1 requests back long enough that the next one nested inside the game's
non-re-entrant Timer1 handler and corrupted a software timer (see
[technical reference §6.2](technical-reference.md#62-dma)). DMA time is now
charged as bus contention instead, with the same 1.5 cycles per pixel. The
Batman rate still matches (about 50 updates in 150 vblanks); the other rows
have not been re-measured.
- The first boot speech segment is now about 2.8 s, rather than 3.65 s.
  This has not been measured on hardware.
- The Robotron text hold is unchanged and needs separate analysis.

Interrupt entry cost was also tested as an explanation. Adding up to tens of
cycles per accepted interrupt changed boot phases erratically and did not
affect Lost World typing, so it was not adopted.

### Follow-up: Batman DMA refit

The 1.5 cycles per pixel fit used Batman's first gameplay scene, but the
recording shows a later scene with enemies. Sprites add 20,000-32,000 pixels
per update to the first scene's 86,000, and at 1.5 the scenes with enemies ran
3.4-3.9 vblanks per update, against 2.82-2.94 on hardware. The cost is now
1.0 cycle per pixel. Scenes with two or three enemies then run 2.83-3.16
vblanks per update, and the first scene runs 2.52. Details, including the blit
loads per scene, are in
[batman-and-robin-design.md](batman-and-robin-design.md#fitting-the-dma-cost).

The FMM round timer was re-measured with contention-charged DMA. From a state
at the start of round 1 (Cartridge icon tapped at frame 1200, A for 10 frames
at 1600, 1900, 2200, 2500, 2800 and 3100, saved at 3250; no fight input),
the timer ROI changed every 43.5 frames on average over 2,400 frames at 1.5
cycles per pixel, 41.8 at 1.2 and 37.6 at 1.0, against about 55 on hardware.
Long runs of 21-22-frame ticks appear at every cost, while hardware never
ticks faster than 46 frames, so FMM's remaining error is not a DMA-cost
problem. The earlier figure of 59 frames per tick was measured with the
delayed-interrupt model.

Lowering the cost makes Lost World typing and the RE2 drop steps, which
already ran fast, slightly faster again. They have not been re-measured.

Contention is no longer charged inside interrupt handlers: slowing them made
Batman's PCM handler starve the game tick on the hero-select route and end in
a BIOS power-off. With handlers exempt, the first scene runs 59 updates in 150
vblanks (2.54 per update) and the three-enemy scene 95 in 300 (3.16), so the
1.0 fit stands.

### Follow-up: timer clock and music speed

Batman and Robin's music played far too fast and too high. The audio track of
`batmand_&_robin.mp4` was extracted with ffmpeg and compared with WAV output
from `gc-cli run --audio` over the same title and gameplay music. Note tick
was taken from the autocorrelation of the onset envelope, and pitch from
matching spectral peaks of the melody and of the BIOS boot chord.

| Model | Note tick | Pitch against hardware |
|---|---:|---:|
| Hardware recording | 0.123 s | 1 |
| Timer selections 1-7 at half the divisor in CPU cycles, SG step `(n - 1) / 2` CPU cycles | 0.0556 s | about 2.2× high |
| Full divisors and `(n - 1)` steps in CPU cycles | 0.111 s | about 1.11× high (boot chord 11% sharp) |
| Full divisors and `(n - 1)` steps of a 5 MHz peripheral clock (current) | **0.123 s** | 0.4-1.1% sharp |

The music is clocked by Timer1 selection 1 and the tones by SG0/SG1, so
both errors had the same cause. The remaining uniform 1.106 ratio is exactly
5.5296 MHz / 5 MHz, which is consistent with the timers and sound generators
running from a 10 MHz clock divided by two rather than from the CPU clock.
The emulator now uses that clock (see
[technical reference §6.1](technical-reference.md#61-timers-and-clock-timer)).
The remaining ~1% is within the video's speed tolerance.

This also changes other timer-paced behaviour:

- Batman and Robin's game loop is capped by a Timer1-driven software timer,
  so it now runs about 21 updates per second with either DMA model (54 in 150
  vblanks in the first scene; 104 with instant DMA and 101 with DMA timing in
  300 vblanks in the three-enemy scene), against about 20 on hardware. The
  DMA cost (still 1.0 cycle per pixel) is no longer constrained by Batman.
- The FMM round timer, from a new round-1 state (Cartridge icon at frame
  1200; A for 10 frames at 1600, 1900, ..., 3700; saved at 3750), ticks every
  47.3 frames on average with DMA timing (45-52) and a median of 49 with
  instant DMA (46-53), against about 55 (46-62) on hardware. The fast
  21-22-frame ticks are gone.
- The first boot speech segment takes about 3.09 s (it was about 2.8 s).
  Lights Out's title animation flips about 10.2 times per second (20.3 with
  `lights-out/fast-title`).
- Lost World typing, the RE2 drop steps, the Robotron holds and the boot
  phases have not been re-measured. (Lost World typing was re-measured later:
  see "Follow-up: Lost World typing re-measured".)

### Follow-up: why the FMM round timer runs fast (2026-12-19)

Re-measured with the contention DMA model and the 5 MHz timer clock, the FMM
round timer still ticks every 47.6 frames (45-53) with DMA timing, from the
title-screen route above, against about 55 (46-62) on hardware: about 13%
fast. The game's animation runs at the same pace, because the main loop runs
about 8 times per timer tick. The `music-under-samples` and `music-resume`
patches don't change it (49.2 frames, 44-55).

**How the timer counts (confirmed).** The elapsed counter is `$0259`
(written at `21:6BDB`), and the round timer always reads 45 minus it. It steps
when software-timer slot 4 expires. The game keeps eight slots of 3 bytes at
`$0150` (a flag, then a 16-bit count). The 200 Hz Timer1 tick (`20:5419`)
decrements every count once every 10 ticks (`$B4`), and clears a slot's flag
when its count reaches zero (`20:54BA`). The round logic then reloads slot 4
at `21:6B88` (`movw rr0,#$0010; movw $015D,rr0`; flag `$015C` = 1). One timer
second is therefore 16 x 10 = 160 ticks = 0.80 s = 47.8 frames. The emulator's
tick (`$0112`) runs at 199.7 Hz, which matches that exactly.

**It doesn't depend on CPU speed.** From the `fighters-megamix-fight` fixture,
the median tick is 47-48 frames at 1x, 2x and 4x overclock and with either DMA
model. CPU cycle counts and the DMA cost can't cause the 13%. To read 55
frames, the hardware's 200 Hz tick must run at about 174 Hz.

**Likely cause (not yet proven): Timer1 requests lost during blits.** During
a fight, the 200 Hz tick comes from the 24 kHz sample streamer (`20:539E`),
which runs the tick once every 120 Timer1 interrupts. The kernel's blit
routine (`34AE`) masks every interrupt except DMA while a transfer runs, and
an interrupt latch holds only one request. At 24 kHz a request arrives every
230 or so CPU cycles, while a large FMM blit takes thousands, so on hardware
every request after the first during a blit is lost. The current model charges
DMA time as bus contention after the transfer, so interrupts are never masked
during it and nothing is lost. The earlier delayed-completion model held
interrupts masked during each blit and gave FMM 59 frames per tick (at 1.5
cycles per pixel), close to hardware. It was dropped because it froze Batman
and Robin (see "Follow-up: latched interrupts and DMA recalibration"). The
explanation also fits the spread: hardware ranges from 46 frames (quiet
moments) to 62 (busy fighting with sound), while the emulator stays at 45-53.
If it is right:

- On hardware, FMM's samples (voices, hits) would play slightly slower and
  lower during busy frames, because the sample pointer only moves on serviced
  interrupts. The emulator plays them at the exact rate.
- A possible model: while DMA time is outstanding, drop Timer1 requests
  beyond the one already latched, without delaying the DMA interrupt (the
  delay is what froze Batman). It is now built as an opt-in; see below.

**The blit interrupt-loss model (opt-in).** A trace of a fight confirms the
kernel routine: `34B0 di`, save `IE0`/`IE1`, `IE0 = #$80`, `clr IE1`, start the
transfer, `34C3 halt`, then restore `IE1`, `IE0` and `PS1`. In the emulator,
transfers run when the CPU halts and finish at once, so that halt lasts two
cycles. `System::set_blit_irq_loss` (CLI `--blit-irq-loss`, scenario and
fixture key `blit_irq_loss`, off by default) opens a window at each blit
started with lines masked. It lasts `BLIT_MASK_CYCLES_PER_KILOPIXEL` (300)
machine cycles per 1,000 pixels, and in it each masked timer line (Timer0,
Timer1, clock timer) passes its first request and drops the rest. One-off
events such as the UART's are not gated: on hardware they stay latched. Back-to-back blits each pass one more. Nothing is
delayed, so handler phase is unchanged; the window is not shortened by the
overclock, so game clocks stay at real time.

At the contention cost of 1.0 cycle per pixel the windows chain: FMM's fight
blits about 4.6 million pixels a second from ROM alone, so the window would
cover most of the time, and the round timer ran at 202 frames per tick. The
window cost was swept from the `fighters-megamix-fight` fixture (each run
plays a different fight, so the busy share varies):

| Cycles per 1,000 px | First 10 ticks, mean | Quiet ticks | Busy ticks |
|---|---|---|---|
| off | 49 | 46-48 | 47-53 |
| 200 | 52 | 46-48 | 50-57 |
| 300 | 59 | 47-48 | 54-68 |
| 500 | over 100 | 47 | 84-137 |
| hardware (first round) | ~57 | ~46 | 53-65 |

At 300 the quiet ticks stay at 47 frames and busy fighting stretches them, the
pattern of the hardware recording. The 200 Hz tick (`$0112`) runs at 177 Hz
over 30 s of fighting, against 201 without the model and the 174 Hz that 55
frames per tick implies. Page flips rise (25 to 33 a second over 30 s, as
fewer Timer1 handlers run), but flips swing with each fight's path and are not
a reliable measure here (cartridge survey). Timer1 is taken more often in
total, because dropped requests make each sample play longer.

With the model off, profiles of FMM and Batman (`batman-level1`,
`batman-museum`) are identical to before, and smoke is unchanged. With it on,
Batman's profiles are still identical: its Timer1 comes about once every
12,000 cycles, longer than any window. Turned on for every cart, the model
changes 17 of 23 smoke carts (many by a frame or two from the boot sequence;
Lost World draws 174 distinct frames against 155, Williams 282 against 345)
with no crashes or garbage in the final frames.

A triage of those 17 carts (smoke's input, with and without the model) found
13 harmless shifts of a few frames or a different gameplay path. FMM, RE2 and
Lost World change in plausibly hardware-like ways: timer-counted waits run
longer, so RE2 ignores an A press on its title and Lost World can miss a short
press. Wheel of Fortune skips its title letters ("WHEEL OF FORTUNE", 10 steps
of 18 frames after the legal screen) and goes straight to HOW MANY
CONTESTANTS?. That turned out to be a BIOS race, not the model: the
system-call gate is not re-entrant, and when the auto-power-off timer expires
on a tick that lands inside it, the game's "get event" call runs service `52`
and returns a stray input event. Without the model the same skip happens when
the launch tap starts at frame 1230 or 1250 instead of 1200 (see
wheel-of-fortune-design.md, "Title animation and a BIOS race"). The boot reaches the menu one frame later (447 against 446,
421 on hardware), and the RE2 drop steps are unchanged (11.8 frames, 10.6 on
hardware). Lost World typing is unchanged too (8.83 frames per character;
see the next section).

It stays off by default for other carts: it does not move the boot, the RE2
drop steps or Lost World typing. For FMM it is on by default through the
`fighters-megamix/hardware-round-timer` patch, which names the `blit-irq-loss`
enhancement (no ROM edits). Save states (version 16) keep an open window. With
the patch the title takes A from about frame 4250 rather than 4100, so the FMM
fixtures press later; from the new `fighters-megamix-fight` fixture the first
nine ticks are quiet (63 then 47-49 frames) and the fighting that follows
gives 55-70, against 46-53 with the patch off.

The scratch measurements came from `--dump-frames` with the timer ROI (x
91-109, y 13-23), `ram-trace --vblank --addresses 0000-03FF` (`$0259`, `$015C`,
`$0112`), and `trace --until-write 15C --log-writes`. In `trace`,
`--from-frame` counts from the fixture's start.

### Follow-up: Lost World typing re-measured (2026-12-19)

The intro route above had drifted since the timer-clock fix. The caption that
appears around frame 2605 is the area map after character select, drawn all
at once. The typed "AREA 1 STEGOSAURUS" comes after the Humvee screen, just
before gameplay, and needs a fifth A press (frame 3000) to reach. Each
character is a change of 40-70 pixels at y 113-142, so the steps can be timed
from `run --dump-frames`.

| Run | Frames per character (13 characters) |
|---|---|
| Hardware (`the_lost_world_2.mp4`) | ~8-10 |
| Emulator, model off (typing from frame 3115) | 8.83 (gaps 8-9) |
| Emulator, `--blit-irq-loss`, three press schedules | 8.83 each |

The typing is timer-paced and now matches hardware. The earlier 4-6 frames
per character were measured before the timer-clock fix. With
`--blit-irq-loss` the route's 4-frame presses are missed (the title waits
longer), so those runs used 10-frame presses every 150-200 frames; the typing
rate is the same wherever the scene falls.

### Follow-up: would a lower contention cost help? (2026-12-19)

The blit interrupt-loss model fits FMM at 0.3 cycles per pixel, while
contention charges 1.0, so a lower contention cost was considered. The two
remaining gaps against hardware run slow, and a lower cost cannot close
either:

| Measure | Hardware | Instant DMA (cost 0) | DMA timing (cost 1.0) |
|---|---|---|---|
| Boot, first sphere to menu (frames, cold boot, no cart) | ~421 | 426 | 434 |
| RE2 drop steps (frames) | 10.6 | 11-12 | 11-12 |

The RE2 steps are timer-paced and do not depend on the cost. The boot gains at
most 8 frames, since even instant DMA gives 426. The remaining error lies
elsewhere (memory or VRAM wait states, or the cycle table), so the contention
cost stays at 1.0: lowering it would improve no hardware measurement
noticeably and would change Castlevania's and Duke's recommended speeds and
the DMA-timing scenarios without data to fit against.

The boot was timed from `run --frames 700 --dump-frames` (first non-blank
frame to the frame after the last white one); the RE2 steps from frame
changes after `--tap 1200:30:40:60`.

### Follow-up: DMA cost by transfer mode (2026-12-17, not adopted)

Two games that CPU and DMA time alone hold back run fast at the flat cost of
1.0 cycle per pixel. Their hardware rates come from recordings:

- **Centipede:** about 19.9 loops per second, from the frame-to-frame update
  spectrum and the centipede's speed. Almost all its blits are overwrite mode
  (about 36,600 pixels per loop, 0.6% transparent).
- **Sonic Jam:** about 7 loops per second, from the update spectrum. Its TIME
  counter takes 0.843 s per game second in two recordings. It draws about
  110,000 pixels per loop, 71% of them in transparent sprite blits.

A transparent pixel has to be merged into its packed destination byte, as the
MiSTer core models, so a separate cost for each mode was tried:

| Overwrite / transparent (cycles per pixel) | Sonic loops/s | Sonic TIME tick | Centipede loops/s | Batman updates/s |
|---|---:|---:|---:|---:|
| Hardware | about 7 | 0.843 s | 19.9 | about 20 |
| 1.0 / 1.0 (current) | 9.9 | 0.804 s | 21.8 | 21.3 |
| 1.0 / 3.0 | 7.7 | 0.856 s | 21.8 | 20.7 |
| 1.5 / 2.5 | 7.9 | 0.838 s | 20.6 | 20.7 |
| 2.0 / 3.0 | 7.3 | 0.817 s | 19.1 | 20.7 |

1.5 / 2.5 fits these three best, but it breaks Lost World, which matches
hardware at the flat cost. Level 1 (with the no-damage cheat) runs about 12
loops per second on hardware, 12.8 at the flat cost and 10.1 at 1.5 / 2.5. Lost
World draws about half Sonic's transparent pixels per loop, but tolerates only
about a seventh of the extra DMA time Sonic needs. No cost per mode fits all of
them, so transparent blits are not why Sonic is slower on hardware, and the
flat 1.0 stays.

Two other explanations were ruled out for Sonic and Centipede. Their code runs
from the same regions (about 65% cartridge, 26-31% kernel). Sonic touches only
about 10 external data bytes per 1,000 cycles, so a wait state on each access
would need about 36 cycles to matter.

## Suggested follow-up

1. Done in part: interrupt requests now latch, the timers and sound run from
   a 5 MHz peripheral clock (see "Follow-up: timer clock and music speed"),
   and the DMA cost is fitted to Batman's scenes with enemies. Batman's update
   rate and music now match hardware. FMM ticks run about 13% fast, probably
   because hardware loses Timer1 requests during blits (see "Follow-up: why
   the FMM round timer runs fast"). Lost World typing now matches hardware
   (8.83 frames per character). The RE2 drop steps (11.8 against 10.6) and
   boot phases may still need a further model, such as memory and VRAM
   wait states, or a check of the SM85 cycle table on real silicon.
2. Find a longer real-hardware menu recording to confirm whether the menu icons
   animate. If they don't, fix the BIOS menu.
3. Check the RE2 insert sequence, where the normal cart should reappear for
   about 19 frames between the white cart and the wipe, and the boot
   merged-sphere and logo holds.
4. Implement the two-slot cartridge chooser using `cartsel-dual-slot` as the
   visual target.
5. Done: an optional LCD ghosting filter is in `gc-desktop` (see "LCD response
   and ghosting" above). Compare it against more footage before changing the
   constants.
6. Cross-check the mid-shade brightness with other real-hardware photos.
7. As cartridges boot further, add `emulator.frames` hints, plus `--press` and
   `--tap` scripts, to the game keyframes so `compare` can cover them. Use
   `calibrate` only once a screen is known to be correct.
