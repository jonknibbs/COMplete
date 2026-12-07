# Williams 6809 arcade timing reference (for the Game.com *Williams Arcade Classics* port)

Research notes, 2026-12-07. Goal: make the Game.com port "play like the arcade" at 60 fps.
Sources fetched into `target/agents/arcade-research/src/` (git-ignored scratch):
- MAME driver: <https://github.com/mamedev/mame/tree/master/src/mame/williams> (`williams.cpp`, `williams_m.cpp`, `williamsblitter.cpp`)
- Original Williams 6809 source, released by historicalsource:
  <https://github.com/historicalsource/defender>, <https://github.com/historicalsource/stargate>,
  <https://github.com/historicalsource/robotron>, <https://github.com/historicalsource/joust>,
  <https://github.com/historicalsource/sinistar>

Confidence tags: **[src]** read directly in the original source or the MAME driver; **[derived]** my
arithmetic from the source (check in MAME before relying on it); **[web]** secondary web source;
**[?]** uncertain.

---

## 1. Common hardware (all five games)

| Item | Value | Source |
|---|---|---|
| Master clock | 12 MHz | [src] `williams.cpp`: `MASTER_CLOCK = XTAL(12'000'000)` |
| Main CPU | Motorola **MC6809E at 1 MHz** (12 MHz / 3 / 4) | [src] `MC6809E(config, m_maincpu, MASTER_CLOCK/3/4)` |
| Sound CPU | M6808 at 3.579545 MHz XTAL (/4 internal = 894.886 kHz) | [src] `williams.cpp` |
| Pixel clock | 8 MHz (12 MHz x 2/3) | [src] `set_raw(MASTER_CLOCK*2/3, 512, 6, 298, 260, 7, 247)` |
| Line | 512 pixel clocks = 64 us, 15.625 kHz | [derived] |
| Frame | 260 lines -> **60.096 Hz** (16.64 ms; ~16,640 CPU cycles per frame) | [derived] |
| Visible area (MAME) | x 6..297, y 7..246 = **292 x 240** (Stargate/Robotron/Joust/Sinistar) | [src] |
| Defender visible area | x 12..303, y 7..246 = **292 x 240** | [src] `defender(): set_visarea(12, 304-1, 7, 247-1)` |
| Video RAM | $0000-$97FF, 4 bpp, 2 pixels per byte, organised in columns of 256 bytes: 152 columns x 256 lines = 304 x 256 addressable | [web] <https://computerarcheology.com/Arcade/Defender/Hardware.html> |
| Palette | 16 colours from 256 (BBGGGRRR) | [src] `williams.cpp` header |
| Sinistar orientation | **ROT270** (vertical monitor): the play view is 240 wide x 292 tall | [src] `GAME(... sinistar ... ROT270 ...)` |
| Blitter | Joust, Robotron, Sinistar: SC1 "special chip" at $CA00-$CA07. **Defender and Stargate have none** (CPU draws everything). | [src] `williams.cpp`: "CA00-CA07 blitter (Stargate and Defender do not have blitter)" |
| Blitter speed | MAME charges `4 + 2*(accesses+3)` clocks at 4 MHz in fast mode (`4*(accesses+2)` in slow mode, used for RAM->RAM), i.e. ~0.5 us per byte access, roughly 1 us per byte copied (read + write); the CPU is halted while it runs | [src] `williamsblitter.cpp control_w` ([?] exact real-chip timing is MAME's estimate) |

### Interrupts (identical on all five)
- **CB1 = VA11 ("4 ms" IRQ)**: video address bit 5 toggles every 32 lines, so the PIA edge fires every 64 lines
  = 4.096 ms, at lines **0, $40, $80, $C0** (0, 64, 128, 192): 4 IRQs per frame. [src] MAME `va11_callback`;
  Robotron `RRF.ASM`: `*CB1 IRQ 4 MS (0,$40,$80,$C0)`; Sinistar `MESSEQU1.SRC` same comment.
- **CA1 = COUNT240**: line 240 ("16 MS"), once per frame. [src] `count240_callback`, `RRF.ASM`: `*CA1 IRQ 240 (16 MS) (LINE 240)`.
- The CPU can read the beam position at $CB00 (`VERTCT`, 6 bits = line/4). [src]

### The shared "Vid Kidz / Williams executive" model
All five use a cooperative process scheduler. Each process does a little work, then `NAP n` /
`SLEEP n` = "sleep n x 16 ms" (one exec tick per frame). [src] Defender `DEFA7.SRC`: `*SLEEP *A=SLEEP TIME X 16MSEC`;
Robotron `RRS22.ASM` same text; Sinistar `NAPV ... NAP TIMER (~16ms)`.
The IRQ handlers race the beam: in the 4 ms IRQ the code erases/redraws objects only in the half
of the screen the beam is not currently scanning (no double buffering). This is why everything is
nominally **60 Hz** and why per-object update rates are expressed as sleep counts in frames.

**Implication for the port:** an arcade-accurate 60 fps port needs (a) ship/player physics at 60 Hz,
(b) the exec tick at 60 Hz (one tick per frame), and (c) per-process sleep counts unchanged. A port
that runs its main loop at 30 Hz must double every per-tick velocity/accel and halve every NAP count.

---

## 2. Defender (1980/81, Williams; Larry DeMar/Eugene Jarvis)

- Hardware: no blitter; CPU draws. 292x240 visible; scanner at top, playfield below. [src]/[web]
  (Parallax forum: "292 x 240 ... 32-pixel scanner, 206-pixel playfield, 2-pixel divider", hedged "IIRC":
  <https://forums.parallax.com/discussion/comment/685950>) [web,?]
- **IRQ work (60 Hz, fixed, independent of load)** [src `DEFA7.SRC` `IRQ`]:
  - Upper-half IRQ (VERTCT >= 128): `SNDSEQ`, **`PLAYER` (ship physics)**, `STOUT` (stars), `OPROC`/`PRDISP` for the top half, `SHELL`.
  - Lower-half IRQ: `INC TIMER` (exec tick), colour RAM, coin switches, `BGOUT` (terrain), `PRDISP`/`OPROC` for the bottom half, **`VELO` (adds OXV/OYV to every object's position)**.
  - So both the player and all velocity-driven objects move once per frame at 60 Hz in the interrupt.
- **Exec loop** (`EXEC`, DEFA7.SRC ~line 3046): waits for `TIMER != 0` -> at most one pass per frame; AI
  processes (landers, baiters, etc.) `NAP n` frames. **Overload handling**: tracks `OVCNT`; if behind,
  cuts stars to 3 (`STRCNT`) and if still behind "**OVERLOAD WIPE OUT A GUY**" = hyperspaces an enemy off
  screen. So the arcade does **not slow down**; it sheds work instead. [src]
- Units [src + derived]: world X is 16-bit with **32 units per pixel** (Stargate source: `SUBD #2*32 TWO PIXELS`);
  world = 65536/32 = **2048 pixels wide** (about 7 screens of 292). Screen check `OX16-BGL < 150*64` (150 byte columns = 300 px).
- **Ship X physics** (per frame, in IRQ) [src DEFA7 `PLAYER`; derived numbers]:
  - Damping: `v -= v/64` every frame.
  - Thrust: `+3` units/frame (`PLADIR = $0300` added to the 24-bit velocity at byte 1).
  - Terminal velocity with thrust held: 3*64 = **192 units/frame = 6 px/frame = ~360 px/s** [derived];
    hard clamp at `$0100` = 256 units = 8 px/frame (480 px/s) [src] (the clamp is not reached by thrust alone [derived,?]).
  - Time constant ~64 frames (~1 s) to reach ~63 % of top speed. [derived]
  - Reversal: the ship slides across the screen by `BGDELT = $40` units (2 px) per frame while the view re-centres. [src]
- **Ship Y**: velocity starts at 1 line/frame (`$100`), accelerates `8/256` line per frame each frame to max **2 lines/frame** (`$200`), i.e. 60 -> 120 lines/s; stops instantly on release. Limits YMIN..238. [src]
- UFO (baiter) process `NAP 6` (AI re-think every 6 frames; motion via VELO every frame). [src DEFB6]
- Enemy shot velocity: `(target dx +-16 random) * 4` units, plus sometimes the player's velocity x4. [src DEFB6 `SHOOT`]

## 3. Stargate / Defender II (1981, Vid Kidz)

- Same engine as Defender, now on the newer board revision (same 1 MHz 6809E, 292x240, **no blitter**). [src]
- Exec loop identical (`RA37.SRC` `EXEC0` waits on TIMER, same OVCNT overload code). [src]
- Ship physics identical code: `v -= v/64`, thrust `$300`, clamp `$0100` (8 px/frame). [src `RA37.SRC` ~1572-1660]
- Units confirmed: `LMA12.SRC`: `SUBD #2*32  TWO PIXELS PER..LESS THAN PLAYER`. [src]
- Some enemies use variable sleep times (`MCHSLP NEW SLEEP TIME`). [src BPS15]

## 4. Robotron: 2084 (1982, Vid Kidz)

- SC1 blitter; 292x240. [src]
- **IRQ** (`RRS22.ASM IRQV`): two halves per frame keyed on `VERTCT >= 128`; each half `INC TIMER`
  (so TIMER counts **2 per frame**), redraws objects in the other half (`OPRC0`/`OPRC80` -> `OBJOUT` blits),
  and in the upper half calls `PLAYER` (player motion) and `OPRC80`, which also **adds velocity to the
  "fast" object list (OPTR: sparks, shells, etc.) once per frame**. [src]
- **Exec loop**: `EXEC0 LDA TIMER / CMPA #2 / BLO EXEC0` -> runs **at most once per frame**;
  `OVCNT = (OVCNT + TIMER*8)/2` is a running load average (16 = on time). Spawning of enforcer sparks
  and enforcer drops is suppressed when `OVCNT >= 17` ("OUT OF REAL TIME ??"). [src RRS22, RRC11]
  So when overloaded, AI processes slow (fewer exec ticks per second), while the player and the
  velocity-list objects keep moving at 60 Hz in the IRQ. [derived]
- **Player** (`PLAYRV`, RRG23.ASM, called from IRQ once per frame) [src]:
  - Table `PITAB`: dx = +-$0080 in 8.8 byte units = **1 pixel/frame** horizontally (X is in bytes = 2 px),
    dy = **1 line/frame** vertically. Diagonals are 1+1 (no normalisation). => 60 px/s and 60 lines/s.
  - Walk animation advances every 2 frames (PLAIMC 0..1).
  - Play area: X bytes 7..$8F (= px 14..286), Y lines 24..234. [src RRF.ASM `XMIN/XMAX/YMIN/YMAX`]
- **Lasers** (`LSPROC`, exec process, `NAP 1`): a new shot when the fire direction is held at the 2nd
  tick, then every 8 ticks; max **4 lasers** (`LCNT < 4`). Laser speed **3 bytes = 6 px per tick
  horizontally, 6 lines per tick vertically** (exec tick = 1 frame when not overloaded). [src RRG23]
- **Grunts** (`ROBOT`, RRP8.ASM): one process for all grunts, `NAP 4` (runs every 4 frames). Each grunt
  has a countdown set to `RANDU(ROBSPD)` and steps when it expires; step = **2 bytes (4 px) in X and
  4 lines in Y toward the player**. ROBSPD starts from the per-wave table `BOZOTB`
  (wave 1: ROBSPD 30, max 15; wave 4+: 15 -> 7) and shrinks over time (game exec every 15 ticks) and
  by x0.875 on each grunt killed, down to RMXSPD. [src RRG23 `GEXEC`, `ROBKIL`; ?: RANDU range assumed 1..n]
  => wave-1 grunt: one 4-px hop roughly every 4 x ~15 = ~60 frames on average, speeding to every ~4 x 4 frames.
- Brains, enforcers, tanks: variable sleep periods from tables (`BRNSPD VARIABLE SLEEP PERIOD`, RRB10;
  `TNKSPD`). Exec routine `GEXEC NAP 15`; `GAMTIM` counts 150 ticks = "1/4 SEC CTS" (sic). [src]
- Slowdown on real hardware: a forum post (AtariAge, secondhand) says Robotron "moves as many as
  possible, then moves the rest in the next frame" when there are many enemies (fetch blocked, from the
  search summary: <https://forums.atariage.com/topic/268517-williams-blitting-and-a-non-emulated-multi-game-cab/>) [web,?].
  This matches the source: AI processes lag behind, but the player stays at 60 Hz.

## 5. Joust (1982, Williams; John Newcomer)

- SC1 blitter; 292x240; screen X wraps at -10..292 (`ELEFT`/`ERIGHT`), ceiling Y $20, floor $DF. [src JOUSTRV4]
- **Different scheme from the Vid Kidz games: double-buffered DMA lists.** The foreground exec builds a
  blit list into one of two tables (`DTBL1`/`DTBL2`); the 4 ms IRQ executes that list quadrant by quadrant
  (4 quadrants = 64-line bands) only where the beam is not ("BEAM INTERFERENCE"). The exec waits until the
  next table is free (`EXEINT TST ,X / BNE EXEINT`) -> the game loop is locked to the display at **<= 60 Hz**;
  if one pass takes longer than a frame, the game runs at a lower rate (slowdown) [derived].
  Secondary (low-priority) processes run only while time remains in the frame (`[PDTBL]` check). [src SYSTEM.SRC]
- Nap unit = one exec pass (= 1 frame when on time). Switches debounced "every 1/60 sec". [src]
- **Player update every pass**: `PLYTIM FCB 1`. **Enemies**: `EMYTIM` = 1 normally, but **2 (half rate,
  30 Hz) on the first waves until the bridge is destroyed** ("SLOW DOWN THE ENEMY ONLY!"); killing the
  pterodactyl resets it to 1. [src JOUSTRV4 lines ~958, 2205, 4722, 6290, 5601]
- X speed table `FLYX` (fraction of a pixel per update, 8.8): $0000, $0040, $0080, $0100, $0200 =
  **0, 0.25, 0.5, 1, 2 px per update**; `MAXVX EQU 8` (index 8 = 2 px/frame = 120 px/s, ~2.4 s to cross the screen). [src]
- Gravity: `GRAV = 4` (initial), added to PVELY each update, +4 more when the wings are up; `MAXVY $1000`
  (falling) / `MINVY $0400` (rising) caps. [src; units 1/256 line per frame assumed, ?]
- Running states have frame-hold counts (`STATE WAIT,...` 8/4/2/1 frames per stride at speeds 2/4/6/8). [src JOUSTRV4 ~7163]

## 6. Sinistar (1982/83, Williams; Noah Falstein, Sam Dicker, R.J. Mical, Richard Witt)

- SC1 blitter with window clip; vertical monitor (ROT270): the view is 240 wide x 292 tall. [src MAME]
- IRQ (`SAM/IRQ.SRC`): moves the star field by the scroll delta, then **`INC ESTATE` "tick display"** once per frame. [src]
- Exec (`SAM/EXEC.SRC`): draws the object list behind the beam; `ESTATE` = -1 list drawn, 0 normal,
  1 catching up, **>1 overload**. On overload `VRLOAD` flashed the background white; the production
  "Rich fixes" (`WITT/RICHFIXE.SRC`) NOP the colour store to "Eliminate overload flash", so overload just
  slows the game. [src]
- **Task lists by frequency** (`SAM/EXECJNK.SRC`): each exec tick increments `TCLOCK`; the number of
  trailing zero bits picks the list: TASK1 every tick, TASK2 every 2nd, TASK4 every 4th, TASK8, TASK16...
  Backlogged lists are caught up first. So per-object update rates differ by type (e.g. `New_Sleep Task4`,
  speed tables documented as "nano-pixels/16msec, which on tasklist 16 comes out to pixels per second"). [src WITT/TABLES.SRC]
- Player ship: rotation toward the joystick angle and acceleration toward `unit vector x max` each exec
  tick (`EXECJNK`, L component x4, S component x8 because S is in bytes). Velocities stored "in half pixels
  per 16 ms" for some objects (`SAMOFFSE.SRC OSLVEL/OSSVEL`). [src; exact top speed in px/s not derived, ?]
- Real-hardware slowdown: the source has explicit overload handling (above). No web source found that
  quantifies arcade Sinistar slowdown. [?]

---

## 7. Scaling to the Game.com LCD (200 x 160)

| Game | Arcade view | Scale to 200x160 | 1 arcade px/frame becomes |
|---|---|---|---|
| Defender / Stargate | 292 x 240 | x 0.685 horizontal, x 0.667 vertical | ~0.68 LCD px/frame horizontally |
| Robotron | 292 x 240 (play area ~272 x 210) | x 0.685 / x 0.667 | player ~0.68 px/frame (~41 px/s) |
| Joust | 292 x 240 | x 0.685 / x 0.667 | 2 px/frame max -> ~1.37 LCD px/frame |
| Sinistar | 240 x 292 (portrait) | x 0.833 / x 0.548 if squeezed, or a cropped window | - |

If the Game.com version shows a cropped window rather than a scaled screen, use the ratio of the visible
world width instead (e.g. Defender at 1:1 pixels shows 200/292 = 68 % of the arcade view width) [derived]. To
"feel" like the arcade, the useful invariant is time to cross the view: Defender at full speed crosses
292 px in ~0.8 s (6 px/frame); Robotron's player crosses the arena (~272 px) in ~4.5 s; Joust's bird crosses 292
px in ~2.4 s. [derived]

---

## 8. Williams Arcade's Greatest Hits / Williams Arcade Classics and the Game.com cart

- *Williams Arcade Classics* (MS-DOS 1995, Windows 1996), *Williams Arcade's Greatest Hits* (PS1 Apr 1996,
  SNES Oct 1996, Genesis 1996, Saturn Dec 1996), Dreamcast 2000. **Developer: Digital Eclipse**; they had the
  original source and built a "compiler that emulated the arcade hardware" (6809 + chipset); lead programmer
  **Jeff Vavasour**; sounds were pre-extracted as samples. [web] <https://en.wikipedia.org/wiki/Williams_Arcade_Classics>
- **Game.com: *Williams Arcade Classics*, Tiger Electronics, 1997.** Games: **Defender, Defender II (Stargate), Joust,
  Robotron: 2084, Sinistar** (no Bubbles). [web] Wikipedia (above); RetroGamesReview lists the developer as
  **Digital Eclipse Software, Inc.** / publisher Tiger <https://www.retrogamesreview.co.uk/2022/06/williams-arcade-classics-tiger-game-com-review.html> [web]
  (Wikipedia does not name the Game.com developer; whether it reuses DE's 6809 translation on the SM8521 is unknown [?];
  the reported slowdown suggests a rewrite or a translation that does not hold 60 Hz.)
- Reported quality:
  - AllGame (Brett Alan Weiss), 3/5: accurate for a B&W handheld but animation "**choppy**", **slowdown in both Defender games**,
    "hit-and-miss". [web, via Wikipedia]
  - RetroGamesReview (2022), ~2/10: Defender "random slowdown", Defender II "poor frame rate", Robotron struggles with many
    sprites (sometimes cannot shoot), Joust controls unresponsive, Sinistar stiff, sound effects delayed after kills; each game
    has difficulty/lives/bonus options. [web]
  - GamesFirst (1999), 4/5: Defender games "pretty close to the originals, sans color, with the same sound"; Robotron's dual
    movement/fire praised; Joust and Sinistar the weakest. <https://gamesfirst.com/articles/1999/williams-arcade-classics-on-gamecom/> [web]
  - No source gives the Game.com version's actual frame rate; measure it in our emulator (`gc-cli profile`, vblank waits per
    game loop) — that is the job of the game-analyst agent.

## 9. Open questions / to verify
- Defender terminal velocity (192 vs clamp 256 units/frame): confirm by RAM-watching PLAXV in MAME (`defender`, hold thrust).
- Robotron `RANDU` range (1..n vs 0..n-1) for the grunt hop interval.
- Joust gravity and velocity units (1/256 line per frame assumed).
- Sinistar player top speed in px/s.
- Whether the Game.com port uses Digital Eclipse's code or a Tiger in-house rewrite (check the cart's credits/strings).
