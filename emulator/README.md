# COMplete

A Rust emulator for the Tiger Game.com and its Sharp SM8521 CPU. The current
goal is instruction-level compatibility with MAME so CPU traces can be compared.
The repository does not include BIOS dumps or cartridge ROMs. The desktop app
has the open BIOS built in; for the command line, provide your own dumps or use
the open BIOS and demo cart in [demo/](demo/README.md).

COMplete is not affiliated with or endorsed by Tiger Electronics or Hasbro;
"Game.com" is their trademark, used only to name the hardware emulated.

## Requirements

- Rust 1.89 or later and Cargo (edition 2024; CI checks 1.89).
- For the command line and the ROM tests, a Game.com internal BIOS image (4 KiB) and
  external BIOS image (256 KiB). The desktop app has the open BIOS built in.
- Optional `.tgc` cartridge images in `Roms/` or another directory.
- On Linux, building the desktop app needs `libudev-dev`, `libasound2-dev` and
  `pkg-config` (for example `sudo apt install libudev-dev libasound2-dev pkg-config`),
  for game controllers (`gilrs`) and audio (`cpal`).

Set `GC_ROM_DIR` to the directory containing the BIOS images, or put them in a
`Roms` folder beside `emulator/`. BIOS selection prefers known-good CRCs when
more than one image of a matching size is present.

```sh
export GC_ROM_DIR="$PWD/../Roms"                  # PowerShell: $env:GC_ROM_DIR = (Resolve-Path ../Roms).Path
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p gc-cli -- bios
```

No dumps? [demo/](demo/README.md) holds the COMplete open BIOS and a demo cart from the
homebrew studio, written without any Tiger code (A on the BIOS's menu starts the cart):
`cargo run -p gc-cli -- --roms demo run --cart demo/carts/demo.tgc --frames 1000 --press 300:a:8 --screenshot demo.png`.

ROM-backed integration tests are skipped when the required BIOS or cartridge
images are absent. With the known images, they check the main-menu framebuffer
and that the BIOS enters cartridge code for representative ROM layouts.

## Command line

Run commands from this directory. `GC_ROM_DIR` can also be supplied with the
global `--roms <directory>` option.

```text
cargo run -p gc-cli -- bios
cargo run -p gc-cli -- scan
cargo run -p gc-cli -- info "../Roms/Lights Out (1997) (71-735).tgc"
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 1200
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 1800 --tap 1200:30:40:60 --screenshot lights-out.ppm
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 1200 --sheet boot.png --every 150
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 1800 --tap 1200:30:40:60 --audio lights-out.wav
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 600 --save-state lights-out.gcs
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --load-state lights-out.gcs --frames 600 --save-state lights-out-next.gcs
cargo run -p gc-cli -- audio-profile --cart "../Roms/Sonic Jam (1998) (71-734).tgc" --frames 2000 --from-frame 1200 --tap 1200:30:40:60
cargo run -p gc-cli -- state lights-out.gcs
cargo run -p gc-cli -- trace --steps 100000 --from-frame 100 --out trace.txt
cargo run -p gc-cli -- dump --region vram --offset 0 --count 8192 --out vram.bin
cargo run -p gc-cli -- dump --region cpu --offset 2A40 --count 64 --frames 1200
cargo run -p gc-cli -- patches
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 2000 --patch lights-out/no-flicker
cargo run -p gc-cli -- run --cart "../Roms/Lights Out (1997) (71-735).tgc" --frames 3000 --colour-pack "../../COMplete-colour-packs/packs/lights-out.gcpack" --tap 1200:30:40:60 --tap 1900:100:103:60 --tap 2501:180:151:20 --tap 2621:18:18:25 --tap 2696:68:18:25 --tap 2771:118:18:25 --screenshot lights-out.ppm
cargo run -p gc-cli -- run --frames 1200 --bios-colour --screenshot bios-menu.ppm
cargo run -p gc-cli -- cheats
cargo run -p gc-cli -- question-pack build "../Roms/Quiz Wiz - Cyber Trivia (1997) (71-524).tgc" crates/gc-host/tests/data/quiz-wiz-sample.txt -o quiz-wiz.bps
cargo run -p gc-cli -- run --cart "../Roms/Batman and Robin (1997) (71-709).tgc" --load-state batman.gcs --frames 3000 --cheat batman-and-robin/no-damage
```

`patches [CART]` lists the built-in cartridge patches, and `info` shows those
available for a cartridge. Every command that starts a machine accepts
`--patch ID` (repeatable) and `--no-patch ID` (for patches that are on by
default). Patches are applied in memory only; the ROM file is never changed.
A patch is refused if the cartridge CRC or the expected bytes do not match.
Display-only patches, such as `lights-out/no-flicker`, leave the cartridge
CRC unchanged. ROM-edit patches change it, so their save states are separate.

New patches of the same kind (ROM edits with the bytes they expect, display
holds) can be written as TOML definition files and loaded with
`--patch-defs FILE` (repeatable; `patches --patch-defs FILE` lists them).
They are then enabled with `--patch ID` like built-in patches. The format is
documented in `crates/gc-host/src/patch_defs.rs`, and
`tests/scenarios/patch-defs/lights-out-slow-title.toml` is an example:

```toml
[[patch]]
id = "lights-out/slow-title"
game = "Lights Out"
name = "Slower title animation"
cart_crc = 0x496EFA62      # CRC32 and size of the unpatched cartridge file
cart_size = 0x8000

[[patch.rom_edit]]
offset = 0x0317            # file offset
original = "78 00 02"      # bytes expected there; the patch is refused otherwise
patched = "78 00 04"
```

Patch ids must not reuse a built-in id. Files hold offsets and bytes only:
share patches, never ROMs.
Games are coloured by colour packs (`.gcpack` files, through `--colour-pack`
or the desktop Colourizer), Lights Out included; see Colourizing cartridges below.
`cheats [CART]` lists the built-in RAM-freeze cheats; `--cheat ID`
(repeatable) enables one for the run. Cheats are not stored in save states.
Enable Sonic Jam's experimental `sonic-jam/high-refresh-movement` patch with
`--patch sonic-jam/high-refresh-movement`. While the patched cartridge is
inserted, CPU speed is automatically overridden to 8× in both the desktop
and CLI. Disabling the patch, replacing the cartridge with an unpatched one,
or ejecting it restores the configured speed (1× by default); the override
does not overwrite the saved speed preference. Vblank, timers and sound remain
at real time. It uses elapsed machine time
for Sonic's movement substeps and paces player/scene animation clocks and the
object dispatcher at native cadence. Springs retain their original launch
forces and gravity, with substepped displacement rather than accelerated arcs.
Drawing remains frequent. It remains
a prototype rather than a verified full-game same-speed enhancement.
It uses the physics patch's movement model whether or not that
patch is also enabled; with both enabled, high-refresh replaces the physics
patch's page-flip pacing. Both modes give the spin dash a 30 px/loop momentum
boost (twice normal running speed), with gentler rolling friction instead
of the original animation's short nudge. See
[docs/sonic-jam-performance-plan.md](docs/sonic-jam-performance-plan.md).

Batman and Robin's experimental `batman-and-robin/high-refresh` patch
(`--patch batman-and-robin/high-refresh`) works the same way at 6× CPU. Game
logic keeps the game's own rate of about 21 updates per second. The renderer
also runs on the vblanks in between, with the camera, Batman and enemy
positions interpolated, so motion is drawn at about 60 fps at the original
game speed. The picture lags the game by one update. See
[docs/batman-and-robin-design.md](docs/batman-and-robin-design.md).

Williams Arcade Classics has six experimental patches, all off by default.
`williams-arcade-classics/defender-high-refresh` (Defender and Defender II, 4×
CPU), `joust-high-refresh` (3×) and `sinistar-high-refresh` (5×) keep each
game's own logic rate and draw extra frames between its updates.
`williams-arcade-classics/robotron-timed-walk` (3× CPU) is a ROM patch that
lets Robotron's player step only on shot ticks, so walking speed no longer
follows the CPU speed. `robotron-high-refresh` (4×, no ROM edits) walks the
same way and shows the player, shots and robots gliding between the game's
8 px grid cells, with an extra playfield draw each vblank.
`robotron-hud-skip` redraws Robotron's HUD only when lives or score change
(and twice a second), cutting each render's cost by about 60% early on; it walks
as the timed walk does, and high refresh includes it. See
[docs/williams-arcade-classics-design.md](docs/williams-arcade-classics-design.md).

`run` and `trace` accept `--overclock MULT` (`2`, `1.5x`, or `250%`, from 1×
to 8×). It speeds up only the CPU; vblank, timers, and sound stay at real
time. Every command that starts a machine also accepts `--dma-timing`, which
gives DMA transfers an estimated hardware duration (1.0 machine cycle per
pixel) instead of completing them instantly as MAME does. Graphics-heavy games
such as Batman and Robin then run at the speed seen on real hardware; the
desktop enables it by default (**Emulation → Speed → Real-hardware DMA timing**).
Interrupt requests latch until the CPU can take them, as on the SM8521;
`--mame-irq` drops requests that arrive while interrupts are masked, as MAME
does, which loses timer interrupts and runs some games too fast.
`--blit-irq-loss` (experimental) goes the other way for blits: a blit started
with interrupts masked keeps one request per masked timer for its estimated
hardware time and drops the rest, as the hardware latch does. Fighters
MegaMix's round timer then matches hardware; its default-on patch
`fighters-megamix/hardware-round-timer` turns the model on for that cart.
Save states store none of these settings.
`--direct-launch` (from power-on) has the BIOS launch the slot 1 cartridge
straight after its start-up, as the desktop's Boot into game does. With the
original BIOS its Cartridge application starts at frame 67 instead of about
65 frames after a `--tap`, so a run reaches the game some 1,200 frames
sooner. With the COMplete open BIOS (`--roms demo`) the game runs by frame
250.

`run` supports scripted controller input (`--press FRAME:BUTTON[:FRAMES]`),
stylus input (`--tap FRAME:X:Y[:FRAMES]`, screen pixels), breakpoints, and
screenshots (PNG when the file ends in `.png`, otherwise PPM). `--sheet FILE.png`
tiles frames sampled every `--every N` frames (default `--frames / 16`, plus the
final frame, at most 64) into one native-resolution PNG, `--cols` wide. `run --bios-colour` (or the older `--bios-color`) optionally colours every screen the BIOS
draws (boot intro, main menu, built-in applications and dialogs, cartridge
loading and the two-cartridge chooser) when both BIOS CRCs match the
supported pair. Frames drawn after the BIOS launches a cartridge are never
BIOS-coloured; an unsupported BIOS is reported on stderr. The desktop has the
independent, remembered **Preferences → Video → BIOS colour** setting, off by default. It
affects presentation only and does not change emulation; the setting is not
saved in states. See [docs/bios-colour-plan.md](docs/bios-colour-plan.md).
`run --dump-frames FILE [--dump-from N]` appends every frame's
raw 200×160 pen buffer (32,000 bytes per frame) after frame N, for frame-exact
timing comparisons with `tools/refvideo`. `run --record FILE` writes the displayed frames
(after `--dump-from`) as raw 200×160 RGBA, with BIOS colour and colour packs
applied, for encoding video: `ffmpeg -f rawvideo -pix_fmt rgba -s 200x160 -r 59.732155 -i FILE`. Both `run` and `trace` accept `--load-state FILE` and
`--save-state FILE`; the BIOS and cartridge images (including their slots)
must match the state. State files contain no ROM data. `run --frames N` counts
vblank boundaries after the starting state, so the first frame can be partial.
Scripted input frame numbers and `trace --from-frame` are relative to that
starting frame; scripted input replaces the input restored from the state.
`state FILE` validates a state and prints its machine identity and saved
position. `trace` supports the same scripted input along with write watches
and instruction-level output. Use `gc-cli --help` and
`gc-cli <command> --help` for the complete option list.

`dump` reads `cpu`, `ram`, `vram`, `ext`, `internal`, `kernel`, `cart1`, or
`cart2` after an optional `--frames` run or `--load-state`. Offsets are
hexadecimal byte offsets within the selected region; `cpu` addresses are the
CPU-visible 16-bit address space. With `--out`, the command writes raw bytes;
otherwise it prints a hex listing. Dumps are limited to 1 MiB per command.
Pass `--cart` and/or `--cart2` to inspect inserted cartridge slots.

`run --audio FILE` records 48 kHz, mono, signed 16-bit PCM WAV, using emulated
time rather than host execution speed. Recording includes BIOS audio and stops
at the requested frame or debugger stop. Without this option the CLI does not
buffer audio. WAV capture also works after loading a state, including a partial
first sample. This is useful for comparing timing patches without needing an
audio device. Add `--audio-speaker` to record what the desktop app plays instead
of the raw mixer PCM: the de-popped speaker signal after AC coupling.

The desktop's Preferences → Audio → Sound style picks the host sound options below in
one go, from Preferences → Audio or the Audio menu: **Original** (the sound chip as the
console makes it: all of them off, samples muted while music plays, Accurate output), **Enhanced** (the default: Smooth sample starts, Smooth note edges, samples
mixed with music, Band-limited, Smooth samples, Stereo width 50 and Clean output; Smooth music waves stays
off because some games rely on the stepped sound) or **Custom**, which starts from the
style in use and lets each option be set. None of them touches machine state, save
states or the raw mixer PCM. Settings files from before the styles existed keep any
sound options they changed, as Custom.

Many digitised sounds start far from the DAC's resting level (the boot jingle
jumps from centre to full scale in two samples), so they pop, as on hardware.
The desktop's Smooth sample starts option absorbs
the jump over a sample's first few milliseconds and lets the level settle over about
85 ms, slowly enough that the speaker's AC coupling removes it without a thump. (A short
fade-in is not enough: the coupling's own time constant is about 2 ms.) It changes only
host playback, never machine state.
`--hard-sample-starts` turns it off for `--audio-speaker` recordings.

The desktop's Output choice is a host output stage after the
emulator. It never changes machine state, save states or the raw mixer PCM:

- **Accurate** (Original's): the speaker signal with only DC removed. Loud mixes
  clip, as before.
- **Speaker**: the console speaker's response, measured from recordings of a
  real console (a first-order roll-off from about 2.2 kHz), then a soft
  limiter.
- **Clean** (Enhanced's): a gentle 10 kHz low-pass to soften step edges, then a soft
  limiter, so peaks round off instead of clipping.

`--audio-output accurate|speaker|clean` selects the same stage for
`--audio-speaker` recordings.

The console plays one digitised sample at a time, so in many games a new
voice or effect cuts the one playing off mid-word. The Custom style's **Let
cut-off samples finish** option (experimental, off in Enhanced) keeps
decoding a sample the BIOS player stopped and plays the rest of it under the
new one, in the speaker signal only. It follows the BIOS player (service 33);
an explicit stop or pause (service 34) ends the leftovers, at most three play
at once, and games with their own sample player are not covered. Duke Nukem
3D's and Fighters MegaMix's "Music and sounds together" patches
(`duke-nukem-3d/music-under-samples`, `fighters-megamix/music-under-samples`)
turn it on for those games, together with keeping their music playing under
voices and effects (Duke's also plays the one sound the game skips while
another plays). `mortal-kombat-trilogy/overlapping-sounds` turns it on for
MKT, and starts the announcer's "Finish him/her" and round-won lines on the
knockout hit instead of after it. `--overlap-samples` turns it on
for `--audio-speaker` recordings.

The enhanced rendering options render the speaker signal from the four sound
sources kept apart, never touching machine state, save states or the raw mixer
PCM:

- **Band-limited**: renders at 192 kHz and filters down to 48 kHz, so high
  notes and sharp edges stop aliasing (0.25 ms delay).
- **Smooth samples**: plays digitised sound along a Catmull-Rom curve through
  its values instead of a staircase.
- **Smooth music waves** (experimental): SG0/SG1 glide between their 32 wave
  steps.
- **Stereo width**: SG0 to the left and SG1 to the right; noise and digitised
  sound stay centred.

The CLI flags are `--band-limited`, `--interpolate-samples`, `--smooth-waves`
and `--stereo-width N` (a stereo WAV), all with `--audio-speaker`.

`audio-profile --cart FILE` (or `--fixture NAME`, to start deep in a game) observes sound-register writes and reports channel
activity, time-constant and attenuation ranges, direct-DAC value diversity, and
SGDA write intervals and the most frequent writer locations (of SGDA, of the
tone periods and of wave RAM, which locate a game's sound drivers). For each writer it
also summarizes the mapped `rr2` pointer observed at write time. `--from-frame`
excludes startup activity from the measurements without skipping execution, so
scripted `--press` and `--tap` inputs can reach gameplay and sound scenes. Write
timestamps have CPU-instruction granularity; ROM offsets use the bank mapping
at the write instruction. The command reports statistics only and does not
extract or save audio data.

### Headless testing

Games can be tested without the desktop app, with compact output that is cheap
to read for both people and AI assistants. Without `--roms` or `GC_ROM_DIR`, the
CLI uses the repository's `Roms` folder. Build once and call the binary directly:

```sh
cargo build --release -q -p gc-cli
./target/release/gc-cli check                    # every scenario
./target/release/gc-cli check sonic-jam-level1   # one scenario
./target/release/gc-cli check --bless            # record current hashes
```

(`./target/release/gc-cli` works as written in PowerShell, Git Bash, Linux and
macOS.) Without a ROM folder, `check` runs only the `open_bios` scenarios: the
homebrew studio's demo cart booting on the COMplete open BIOS, and the open
BIOS's keyboard typing tests ([demo/](demo/README.md)). It says how many it
skipped; `smoke` is skipped. The check scripts, fixtures and
profiling workflow are described in [docs/testing.md](docs/testing.md).

**Scenarios.** Each file in [tests/scenarios](tests/scenarios/README.md) is one
scripted run: a cartridge (or none, for the BIOS), optional save state, patches,
cheats, scripted `press`/`tap` input, and `[[check]]` checkpoints at chosen
frames. A checkpoint can assert:

| key         | passes when                                                    |
|-------------|----------------------------------------------------------------|
| `hash`      | the CRC32 of the pen framebuffer matches (written by `--bless`) |
| `ram`       | CPU-addressed bytes hold the given values, e.g. `["E1=05"]`     |
| `not_blank` | the screen is not a single pen                                  |
| `moving`    | the screen changed within the last N frames (catches freezes)   |

A run also fails if the CPU stops early (unknown opcode, watch, breakpoint).
`check` prints one line per scenario and sets exit code 1 on any failure:

```
PASS sonic-jam-level1  3400f 3 checks 3.8s
FAIL bios-boot  @300 hash 46C1DC53 != 46C1DC50 -> target/check/bios-boot_300.png
```

Each failing checkpoint saves a PNG of that frame to `target/check/` (`--out DIR`
to change). Hashes pin exact pixels, so `--bless` is the step that declares the
current output correct: look at the image before blessing a changed hash.
Unknown keys in a scenario are reported as errors rather than ignored.

**Fixtures.** A fixture (`tests/fixtures/<name>.toml`) is a named boot script
whose end state is built on first use and cached in `target/fixtures/`, so
scenarios and runs can start at, say, Sonic Jam level 1 instead of power-on:
`fixture = "sonic-jam-level1"` in a scenario, or `--fixture sonic-jam-level1`
on `run`, `trace`, `dump` and the other commands that take `--load-state`.
The timing flags `--overclock`, `--dma-timing`, `--mame-irq` and `--blit-irq-loss` apply on top of
a fixture's state.
States are never committed, and the cache key includes the source of the
emulation, so changing it regenerates them from the script. Details are in the
[scenario README](tests/scenarios/README.md#fixtures).

**All carts at once.** `smoke` boots every distinct cartridge in the ROM folder
in parallel (about 30 s for the full set) with a default script: tap the
cartridge icon at frame 1200, then press A every 300 frames from 2100. Each cart
gets a status: `OK`, `STATIC` (screen unchanged for the last 600 frames, often
a menu waiting for the stylus), `BLANK`, `STOP` (CPU stopped early) or `ERR`.
`--bless` records the rows in `tests/smoke-baseline.tsv`. After that, `smoke`
prints only carts whose status, distinct-frame count, final picture hash, sound
hash or enhanced sound hash changed, plus one summary line, and exits with code 1 if any did. A baseline cart that gets no
row in the run (its ROM is gone or it failed to load) is reported as `MISSING`
and counts as a change:

```
23 carts (19 OK, 4 STATIC), 0 changed vs baseline, in 33.1s
```

`--all` prints every row, and `--sheet FILE.png` tiles every cart's final frame
into one image. `--frames`, `--press` and `--tap` change the script; the
baseline remembers the settings it was recorded with and is not compared
against a run with different ones.

**Seeing a run.** `run --sheet FILE.png --every N` tiles frames sampled every N
frames (default `--frames / 16`, plus the final frame, up to 64) into one
native-resolution PNG and prints which frames it holds, row-major. It is the
quickest way to find the frame numbers for new checkpoints or input scripts:

```sh
./target/release/gc-cli run --cart "../Roms/Sonic Jam (1998) (71-734).tgc" --frames 3400 \
  --tap 1200:30:40:60 --press 2150:a:10 --press 2450:a:10 --press 2650:a:10 \
  --press 3100:right:300 --sheet sonic.png --every 300
```

`--screenshot` also writes PNG when the file name ends in `.png`. Both writers
need no extra dependencies (`gc_host::png`).

## Desktop app

```powershell
cargo run -p gc-desktop
cargo run -p gc-desktop -- --cart "../Roms/Lights Out (1997) (71-735).tgc"
```

The app starts with the open BIOS if you chose it, else BIOS images from `GC_ROM_DIR`, else the BIOS files used
last time, else the COMplete open BIOS built into it. **File → BIOS** chooses the
internal and external BIOS files, or goes back to the open BIOS. When the files used
last time no longer load, a BIOS panel says why, with buttons to choose files, a
folder that holds both, or the open BIOS. It displays the 200×160 screen and provides
keyboard, mouse and gamepad controller input. The left mouse button held over
the screen drives the stylus, and a gamepad's right stick can move a stylus
cursor instead.

By default the window shows only the menu bar, the screen and the status bar.
The menus are **File** (the game library, cartridges, save states, the BIOS and
Preferences), **Emulation** (run control, reset, rewind, launching, speed,
patches, cheats and pausing in the background), **Video** (fullscreen, scaling,
filter, picture, LCD effects, device frame, the touch grid, colour packs and
palette), **Audio** (mute and volume), **Input** (controls and keyboard typing), **Tools** (the Colourizer,
link-port devices and Developer mode) and **Help** (About, the Welcome guide,
and Keyboard shortcuts). Shortcuts are shown beside their commands, and menu
items and the main controls have tooltips; a control with a shortcut names its key
in its tooltip. The **Audio** label shows `!` for an audio error, and the
**Emulation** label shows the CPU multiplier when it is not at stock speed.

**File → Preferences** (Ctrl+,) holds every setting on seven pages: General,
Video, Audio, Input, Paths, Enhancements and Advanced. Changes apply and are
saved at once. The search box (Ctrl+F) finds a setting on any page by its
words, and **Restore defaults** puts the page shown back as it was at first
(custom palettes, key bindings, patches and the BIOS files are kept). The
menus keep only the most-used settings; **More video settings…**, **More
audio settings…** and **Emulation → Startup and more…** open the page with
the rest. The theme, smooth transitions, BIOS colour, sample smoothing, the
audio output and the startup options are only in Preferences.

**Tools → Developer mode** (saved as `developer_mode=` in `desktop.txt`) shows
the debugger panel with register values, disassembly, stepping, reset,
pause/run, and breakpoints; the cartridge slot panel; the run controls; and the
Memory, Graphics and CPU Profiler windows. Turning it off closes those windows
and clears breakpoints, write watches and profiling. F10 steps only in
Developer mode.

**Emulation → Pause in background** (`pause_in_background=`, off by default)
pauses once none of the app's windows has had focus for a quarter of a second.
It resumes when you come back only if it did the pausing, so a pause you chose
stays. While paused, the screen is dimmed under a card that says how to resume
(a small corner card in Developer mode). The overlay is drawn on the main
window only.

**Video → Fullscreen** (F11 or Alt+Enter) is borderless, and Esc leaves it. In
fullscreen the cursor hides after two seconds without motion. The menu and
status bars come over the picture for two seconds on entry, and whenever the
mouse reaches the top or bottom edge of the display. **Video → Scaling** offers
Fit, Integer (whole device pixels) and Stretch, saved as `scaling=`. The main
window's size, position and maximised state are kept in `window.ron` beside the
settings.

**Preferences → General → Theme** chooses follow system (the default), dark, or light; the
choice is saved as `theme=` in `desktop.txt`. **Help → About** shows the
version, the build commit, and the licences of the bundled fonts and icons.
**Help → What's new** lists the changes in each version (from `CHANGELOG.md`) and
opens once after an update. **Help → Check for updates** looks for a newer release.
The app asks before its daily check; see the root README for what a check sends.

An IPS or BPS file next to a cartridge with the same name (`Game.ips` beside
`Game.tgc`) is a soft patch: a translation, hack or fix applied in memory; the
cartridge file is not changed. **Preferences → General → Patch files** decides
what happens to it: Apply (the default), Ask first (shows the file's name and
CRC32 and waits for an answer, remembered until the app closes) or Ignore. It
is saved as `sibling_patches=`. While a patched cartridge is inserted, the
status bar names the patch file.

The screen's look is set under **Video**; none of these change screenshots,
recordings or save-state previews, which stay exact:

- **Filter** (`screen_filter=`): **Pixels** (the default, nearest neighbour),
  **Sharp bilinear** (whole-number scale up to 8x, then linear), **Soft**
  (bilinear) and **Smooth edges** (Scale2x).
- **Picture** (`brightness=`, `contrast=`, `gamma=`): sliders and a Reset,
  applied after the palette and colour pack. Brightness is -50 to 50, contrast
  50 to 150 %, and gamma 0.50 to 2.00 (stored as 50 to 200).
- **LCD effects**: **Pixel grid** (`lcd_grid=true`, off by default) draws dark
  lines between pixels from 3x up. **Ghosting** (`lcd_ghosting=off|subtle|hardware`,
  off by default) makes pixels lighten and darken over time. **Ghosting like the
  real LCD** (`hardware`) uses the fitted response; **Subtle ghosting** (`subtle`)
  is a fainter trail.
- **Device frame** (`device_frame=true`, off by default) draws a handheld shell
  around the screen. The stylus still maps to the picture. The frame is dropped
  when the window is too small for it.
- **Smooth transitions** (`transitions=false` turns it off; on by default)
  fades between palettes, colours, picture settings, resets and state loads,
  and eases the screen into a new scaling mode or frame.
- **Frame pacing**: **Sync to display** (`display_sync=false` turns it off; on
  by default) shows every frame for the same number of refreshes on a display
  within 1% of 60, 120 or 240 Hz, so scrolling never hitches. The game and its
  sound then run up to 1% off real speed (0.45% fast at 60 or 120 Hz). Other
  refresh rates keep real-time pacing; the status bar's FPS tooltip says when
  sync is in effect. **Frame blending** (`frame_blending=true`, off by default)
  is for displays sync cannot match, such as 144 Hz: each refresh shows a mix
  of the last two frames by how far it lies between them, so motion is even,
  one frame later. It does not apply while sync is in effect.

Select **Tools → Developer mode → Memory...** to open the memory visualizer in a separate
window. Its **Hex** tab shows live hex/ASCII data for CPU-visible memory, RAM,
VRAM, extended RAM, BIOS, or either inserted cartridge. Use the address field
or **PC**, **SP**, and **Regs** to jump; the CPU view also shows the MMU bank
mappings. Select a byte to view it as a byte, big-endian word, or pointer.
Changed bytes are briefly highlighted.

The **Heat map** tab shows 4 KiB at a time, with 64 bytes per row and address
labels. **Recent changes** highlights bytes whose values differ between
samples; colors fade as emulation advances and remain visible while paused.
This is not a write trace: writes that leave the same value or changes that
revert between samples are not shown. **Byte values** displays `00` as black
and `FF` as white. Use the page buttons or address field to navigate, hover
for an address and value, and click a cell to inspect it in Hex. CPU-visible
VRAM reads as zero; choose the VRAM region to inspect its actual contents.

**VRAM pixels** decodes either 8 KiB display page in the Game.com's
column-major 2-bit format, with the LCD palette or grayscale. Choose a start
offset and dimensions; click a pixel to inspect its VRAM byte in the Hex tab.
The **Search** tab finds byte or big-endian word values and narrows candidates
as changed, unchanged, increased, or decreased.

Editing is enabled only while paused, and only for writable RAM, VRAM, or
extended RAM—not ROM or hardware registers. Select a byte to add a named write
watch or breakpoint; watch lists are saved per cartridge configuration and
installed as debugger write watches. Memory reads are side-effect-free.
Keyboard and gamepad game controls operate in the main window.

### Colourizing cartridges

Select **Tools → Colourize...** to colour the inserted cartridge. The
Colourizer opens in its own window. It shows the game screen enlarged; paint on
it with the active colour, and the colour attaches to the ROM artwork that
pixel was drawn from. The colour then follows that sprite or tile wherever the
game draws it, for example as Sonic moves or the level scrolls.

How painting works:

- Each colour set has five shades, darkest to lightest, like the LCD. The
  game's own shading, flashing and fades still show.
- **Paint shades** limits which LCD shades a stroke touches. By default the
  lightest is excluded, so **Fill** colours a sprite without the sky behind it.
- **Paint CPU-drawn pixels** colours text and HUD digits by the routine that
  drew them.
- **Show uncoloured** highlights artwork not yet coloured (magenta) and pixels
  of unknown origin (grey).
- Hover over a pixel to see where it came from.
- **Pause game** gives a still frame to paint on.
- Pixels drawn before the window opened have unknown origin until the game
  redraws them.

Saving and reuse:

- **Save** writes `colour-packs/<CRC>.gcpack` next to the desktop settings.
  It is loaded automatically whenever that cartridge is inserted.
- **Colourize this cartridge** turns the pack on or off for that cartridge.
- **Video → Colour packs** turns all packs on or off.
- These choices, and packs saved elsewhere with **Save As...** or **Open...**,
  are remembered in the desktop settings.
- Unsaved edits are kept in a `.draft` file every 30 seconds and when the
  window or app closes. They are recovered the next time.

Ready-made packs for every cartridge are kept in their own repository,
[COMplete-colour-packs](https://github.com/jonknibbs/COMplete-colour-packs)
(packs, screenshots and the `colourize` tool that builds packs from specs).
Their maps follow each game's artwork, so they are not part of the emulator,
which works fully without them. To use them, download the zip from that
repository's
[releases](https://github.com/jonknibbs/COMplete-colour-packs/releases) and
unzip it into the `colour-packs` folder next to the desktop settings: each pack
is named `<CRC>.gcpack` and loads whenever its cartridge is inserted. A single
pack can also be loaded with **Open...** in the Colourizer. `gc-cli run
--blit-log FILE` and `--origin-at X,Y` help when colouring a game.

Packs contain no ROM data: they hold colours, ROM offsets and per-pixel maps
of which ramp colours each pixel of the artwork. The format is described
in [docs/colour-pack-plan.md](docs/colour-pack-plan.md). The CLI applies a pack
with `run --colour-pack FILE --screenshot shot.png`. `run --tags tags.png`
writes the frame's colour provenance as a false-colour image and prints
coverage and the most common origins.

### Cheats

The **Emulation → Cheats** menu lists optional RAM-freeze cheats for the
inserted cartridges. The emulator includes these built-in cheats, each verified
only for the listed image (how they work, how each was found and how to add one:
[docs/cheats.md](docs/cheats.md)):

| Id | Cartridge (CRC32) | Effect |
|---|---|---|
| `batman-and-robin/no-damage` | Batman and Robin (`B336E530`) | Freezes health at `02C0` at full (`14`), so Batman takes no damage |
| `batman-and-robin/infinite-lives` | Batman and Robin (`B336E530`) | Freezes lives at `02C1` at `03`; Batman still takes damage and dies |
| `castlevania-sotn/no-damage` | CastleVania SOTN prototype (`EEC4E8E3`) | Freezes Alucard's HP at `0273` at 100 (`64`) |
| `duke-nukem-3d/no-damage` | Duke Nukem 3D (`884568D1`) | Freezes the health digits at `0208`–`020A` at 100 (`000001`) |
| `fighters-megamix/no-damage` | Fighters MegaMix (`061E943F`) | Freezes player 1's health at `0233` at full (`40`) |
| `mortal-kombat-trilogy/no-damage` | Mortal Kombat Trilogy (`72893A77`) | Freezes player 1's health at `0272` at full (`3F`) |
| `lost-world/no-damage` | The Lost World (`B422C5F8`) | Freezes the damage taken at `0214` at `00` (a life is lost at 100) |
| `resident-evil-2/no-damage` | Resident Evil 2 (`4F09457D`) | Freezes health at `0238` at 100 (`64`) |
| `sonic-jam/infinite-lives` | Sonic Jam (`8B4A63F9`) | Freezes lives at `0210` at `03` |
| `centipede/infinite-lives` | Centipede (`1A041FF0`) | Freezes lives at `00D8` at `03` |
| `frogger/infinite-lives` | Frogger (`10E4C5CD`) | Freezes lives at `020B` at `03` |
| `williams-arcade-classics/joust-robotron-lives` | Williams Arcade Classics (`F894065D`) | Freezes lives at `00C6` at `03`; for Joust and Robotron only |
| `williams-arcade-classics/defender-lives` | Williams Arcade Classics (`F894065D`) | Freezes lives at `00DB` at `03`; for Defender and Defender II only |
| `williams-arcade-classics/sinistar-lives` | Williams Arcade Classics (`F894065D`) | Freezes lives at `00D5` at `03`; for Sinistar only |

The fighting games' cheats protect player 1 only. A cheat applies to every game
on its cartridge, so on Williams Arcade Classics turn on only the one for the
game being played: the others' addresses hold other data there.

Other cheats are not bundled: addresses and values must be verified for the
exact cartridge before adding them. Cheats start disabled
each time the app opens. The CLI enables built-in cheats with
`--cheat ID` on any command that starts a machine (`run`, `trace`, `dump`,
...), also on top of a `--fixture`, and `gc-cli cheats [CART]` lists them.
`--cheats-file FILE` adds the definitions in a file of the format below, to try
an address without rebuilding.

To add definitions, create `cheats.txt` in the configuration directory shown
in **Emulation → Cheats** (on Windows, `%APPDATA%\COMplete\cheats.txt`).
Its definitions are listed after the built-in ones and cannot reuse a built-in id.
Add one line per cheat, then choose **Reload cheats**. Lines beginning with `#`
are comments. The format is:

```text
# id|unpatched CRC32|cartridge size|RAM address|byte values|display name
example/lives|1234ABCD|8000|E123|09|Example infinite lives
example/digits|1234ABCD|8000|E200|000001|Example three-digit counter
```

This example is illustrative, not a working cheat. Numeric fields are
hexadecimal without `0x`; CRC32 must have eight digits, and size is the
original cartridge file size. The value is one byte (two digits) or up to 16
bytes, frozen at the address and the ones after it (`000001` above holds
`E200`, `E201` and `E202` at `00`, `00` and `01`). The **Emulation → Cheats** menu shows each
inserted cartridge's original CRC32 and size in hexadecimal, even if a ROM patch
is enabled. A patch may still change whether a cheat works. IDs must be unique
and contain only letters, digits, `-`, `_`, or `/`. Supported addresses are
`0080`–`03FF` (on-chip RAM outside registers) and `E000`–`FFFF` (extended RAM);
a cheat's bytes stay within one of them.
Use the memory visualizer's search, or `gc-cli ram-trace` (with `--vblank`
for games that draw to one page), to investigate values; do not assume an
address works for a different cartridge version.

Enabled cheats enforce their bytes when a CPU step begins with its PC mapped to
the matching cartridge, including single-stepping. An interrupt may redirect
execution after that check; otherwise cheats do not run during BIOS or RAM code.
They cannot guarantee a value remains fixed during BIOS calls or inside a
single instruction. They do not write ROM files or hardware registers.
Conflicting enabled cheats for the same cartridge and byte are
rejected. Reset and save-state loads retain the current cheat toggles, but the
toggles themselves are not stored in save states. Reloading definitions
successfully disables all cheats; a malformed file leaves the previous
definitions and enabled cheats intact and shows an error. Cheats can change
saved game data or game behavior, so use them with care.

The console's 8 KiB of extended RAM is battery-backed: the BIOS keeps the
high-score table, phone book and calendar there. The desktop app keeps it
across power-cycles and between sessions in `battery-ram.bin` beside the
settings file, saving it on power-cycles, every 10 seconds while it changes
and at exit. When a BIOS finds its data at power-on it asks whether to keep
it (**DATA FOUND.. PRESS A TO KEEP / PRESS B TO CLEAR** in the original). Every
start of the app is a power-on, so the app answers A in frames it never shows.
To be asked instead, such as to clear the data, tick **Preferences → General →
Ask to keep saved data at power-on**; auto-launch and Boot into game still
answer A, after about a second. The question also shows while consoles are
linked, or with breakpoints or write watches set. Loading a save state replaces the RAM with the
state's, for every game. A load that replaces newer data first
copies it to a dated file in the `battery-ram-copies` folder, which keeps 100
(the first of each day the longest); to go back, close the app and copy that file over `battery-ram.bin`.
(Rewinding makes no copy.) A save that fails is shown on screen and
tried again. Delete the file for a cold start. The command-line tools always
cold-boot, so their runs are repeatable. If `battery-ram.bin` is the wrong size,
it is renamed to `battery-ram.bin.bad` before the next save. If it cannot be
read, or cannot be renamed, the desktop does not save battery RAM for that
session, so the data is not overwritten.

Select **Tools → Web Link PC...** to play the PC at the other end of the link
cable for the Tiger Web Link cartridge. Start the cartridge and press Start so
it shows LINKING..., then **Connect**. From the window you can send a text
message (up to 75 characters, shown at the top of the Game.com screen), fetch
the BIOS high-score records, save one to a 64-byte `.bin` file, and send a saved
record back to replace the record with the same name. The window opens a hello
by itself when the cartridge needs one. The traffic log shows every byte. The
cable is unplugged while the window is closed and whenever the machine is reset,
rewound or loaded from a state. The protocol is
described in `crates/gc-host/src/link/web_link.rs`; `gc-cli run --link-send` sends
raw bytes from the command line.

Select **Tools → Modem...** to plug a Hayes modem into the link port for the
Game.com Internet cartridge. The cartridge is a dial-up terminal: it sends
`atz` and `atdt<number>`, then shows an 80×24 ANSI terminal (about 32×18 of it
at a time; the arrow buttons pan). Every number reaches a built-in mock online
service: log in with any name and password, then read and send mail (sent mail
gets an automatic reply; the mailbox holds 50 messages), browse a few text web
pages, read news, or log off.
Nothing goes to the real internet. To dial, choose **Connect To Delphi**, enter
any number and tap **Connect**. The window shows the line state, a log of the
AT commands, results and text, and the mailbox, and can hang up. The modem and
the Web Link PC share the cable, so opening one unplugs the other; the call
drops when the machine is reset, rewound or loaded. From the command line,
`gc-cli run --modem` (or `modem = true` in a scenario) attaches the same modem
and service. The modem is in `crates/gc-host/src/link/modem.rs`, the service in
`crates/gc-host/src/link/online_service.rs`.

Select **Tools → Developer mode → Graphics...** to open the graphics viewer in another window.
The Game.com has no hardware sprite table: the viewer shows its two bitmap VRAM
pages, raw memory images, and the DMA transfers games use to draw graphics.

- **VRAM pages** displays both 200×160 pages side by side, including the
  off-screen page, at 1×–4× zoom. It identifies the selected LCD page and
  offers the LCD palette or grayscale. Optional CPU and DMA overlays mark
  pixels written in the selected frame: a CPU byte write marks all four
  packed pixels, even if the value did not change; DMA marks only pixels
  actually written after transparency. A selected blit's yellow bounding box
  can include gaps when a transfer wraps or has an unusual stride.
- **Graphics browser** reads VRAM, extended RAM, kernel ROM, or either
  cartridge without side effects. Select an 8 KiB VRAM/RAM page or 16 KiB ROM
  bank and a hexadecimal offset within it, dimensions of 1–256 pixels per
  axis, and column-major or row-major packing. The stride, first pixel within
  a byte, source directions, and bank wrapping can also be adjusted. Use
  **Focus image keys** and the arrow keys to step the address (left/right) or
  width (up/down). Clicking a pixel opens its physical byte in the memory
  visualizer. Out-of-region pixels are red and cannot be exported.
- **DMA blit log** lists the selected frame's transfers, including source and
  destination addresses, size, strides, palette, transparency, directions,
  and the PC that armed DMA if it was observed. Thumbnails capture the
  palette-mapped pixels at transfer time in DMA coordinates, which can appear
  transposed relative to the LCD. Select a transfer to outline its destination
  on the VRAM pages or open its source in the browser; the browser reads the
  *current* memory, which may have changed since the transfer.

Choose the last completed or in-progress frame; the first capture can be
partial. **Freeze frame** retains its log, overlays, LCD palette, and a VRAM
snapshot while the machine continues running. Resume live to follow new
frames. Each frame keeps at most 16 Mi pixels of blit previews; if that limit
is reached the viewer reports omitted previews but still records transfer
details and write overlays. Page, browser, and selected-blit PNG exports use
the LCD pen colors regardless of the grayscale/overlay display settings;
transparent blit pixels remain transparent.

Tracing is allocated only while the graphics window is open. Closing it
discards the log; reset, power-on, BIOS replacement, and successful state loads
clear live and frozen captures. Graphics diagnostics are not part of save
states and do not alter emulated timing, memory, or the framebuffer.

### Speed

The **Emulation → Speed** menu has a CPU overclock slider from 1× to 8× in
0.25× steps, plus a reset to stock. Only the CPU runs faster; vblank, timers,
and sound stay at real time, so CPU-bound games can draw more frames without
speeding up their music. Some games may still run faster if they time themselves
by main loop iterations.

**Real-hardware DMA timing** (on by default) makes each graphics transfer
take an estimated hardware time instead of finishing instantly. Without it,
graphics-heavy games such as Batman and Robin run about twice as fast as on a
real console. A higher CPU speed also shortens transfers. Both settings are
saved in `desktop.txt` and are not stored in save states.

The **Preferences → Enhancements → Disable BIOS auto power-off** option (on by
default) keeps the emulated console on when it is left idle: in the BIOS menu,
in games that use the BIOS inactivity timer (including Lights Out), and in
homebrew that counts idle time itself and then calls the BIOS power-off
routine, if it checks for that routine first. It does not
disable normal CPU halts or Windows sleep. It
holds the countdown with the open BIOS and the known internal and external BIOS ROMs, and
hides the power-off routine from homebrew only with the known ROMs; other BIOS versions are
left unchanged. The **Power** key (P) still switches the
console off, and wakes it again at the BIOS start-up. While it is off, the
screen says which key switches it on.
This setting is saved in `desktop.txt`, not in save states.

### Audio

Desktop sound is enabled by default. The **Audio** menu provides
**Mute** and a volume slider (initially 50%); **Restart audio device** is on the
Audio page of Preferences, and in the menu too while there is an audio error. These
controls affect host playback only, not the Game.com's Sound button or emulated
timing, and are kept in the desktop settings. Playback requires a default device
supporting 48 kHz f32/i16/u16 output; failures and buffer overruns appear in the
Audio menu and on its Preferences page.
Pausing, stepping, resetting, changing cartridges, and loading states clear old
playback data. When playback runs dry, the last value fades out over about
1 ms instead of repeating stale audio or dropping with a click, and playback
waits for 25 ms of sound before starting again (playback also restarts that
way after a pause), so high emulation speeds do not crackle.
Desktop playback uses a click-suppressed speaker signal. Entering or leaving
direct DAC mode, and the BIOS's fast SGDA anti-pop ramps (single-code steps
every 24-255 CPU cycles; sample streams write no faster than every ~626 cycles),
are absorbed into an offset that relaxes back to zero over about 85 ms. An
approximate 80 Hz high-pass filter then removes remaining DC. Sample content is
unchanged; only the ramp and mode-switch steps that produced a pop at the start
and end of each sample are hidden.
The filter is a host playback approximation, not a measured speaker model;
CLI WAV captures retain the unfiltered raw core output.

SG0 and SG1 are signed 4-bit, 32-step wavetable channels; SGDA supplies direct
8-bit DAC output for digitised sound (speech and samples). SG2 noise is **experimental**: its timing and
attenuation follow Sharp's manual, but its deterministic 15-bit LFSR sequence
is an approximation because the manual does not specify feedback taps or reset
behavior. Audio is not yet validated against hardware recordings. The existing
CPU/timer timing limitations can affect speech pitch and pacing.

Save-state format is now version 6 and includes audio phases, noise state,
the partial PCM sample, any outstanding timed-DMA bus time, the interrupt
nesting depth and whether the BIOS or the cartridge owns the display (used by
BIOS colour). Version 2 to 5
states still load; states before version 6 load with an unknown display owner. Version 1 states are rejected explicitly because they
cannot restore audio continuity. Host playback queues, mute, and volume are not
saved; loading a state clears queued output.
The host-only speaker filter and click-suppression offset restart on a state
load, assuming a settled speaker in the restored DAC mode.

### Game library

**File → Game library** (Ctrl+L) replaces the game screen with a home screen of
the `.tgc` cartridges in the library folder. **Change folder…** picks the folder,
saved as `library_folder=` in `desktop.txt`. Without one, the library uses the
folder of the startup or most recent cartridge. Press Ctrl+L again, or **Back to
game**, to return to the game.

Each cartridge shows its picture, its title (from the compatibility list, else
the file name), an icon when it is in the compatibility list (hover for notes),
an icon when it has a colour pack, when it was last played, and its play time.
Switch between grid and list views, search by name, and sort by title, last
played or play time. The filters show favourites, cartridges in the
compatibility list, and cartridges with a colour pack. A star marks a favourite.

Double-click a cartridge to boot into it. Emulation pauses while the library is
open and resumes when you go back. Starting a cartridge closes the library, and
keyboard, gamepad and stylus input do not reach the console while it is showing. With no
cartridge to load at startup, the library takes the place of the cartridge
prompt when its folder has cartridges. The prompt still appears for a load error
or an empty folder.

Play time counts emulated frames with the cartridge in slot 1, not the time
spent in boot into game. Favourites, last-played times and play times are kept in
`library.txt` beside the settings, keyed by each file's CRC32.

Pictures are kept in a `library` folder beside the settings. A background thread
takes a thumbnail of each cartridge that has none: it boots the cartridge on its
own machine and keeps the screen shown longest in the 30 seconds after it first
draws, which is usually the title. Thumbnails are stored in
`library/thumbnails/`. The thread pauses while the library is closed, and a
cartridge that never draws is not tried again. Right-click a cartridge for box
art: choose a PNG (shrunk to fit 640 px), use the current game screen (for the
cartridge in slot 1), remove it, or take the thumbnail again. Box art is stored in
`library/covers/`. Only PNG is supported, up to 4096 px on each side.

### Cartridges

On first launch (a new settings file) the welcome guide opens first: the BIOS,
the games folder and the controls, in three steps. **Help → Welcome guide** opens
it again. Once it closes, and once a BIOS is available, the app asks for a cartridge:
**Choose cartridge…**, one of the recently used cartridges, or **Start without
cartridge** (BIOS only). Cancelling the prompt also boots the BIOS without a
cartridge. When the library folder has cartridges, the game library is shown
instead (see above). On later launches the last selected cartridges are inserted into
their respective slots and the machine boots automatically. If either file is
missing, unreadable, or its CRC32
no longer matches, the app explains why and shows the prompt instead.

A cartridge given on the command line (`gc-desktop FILE` or
`gc-desktop --cart FILE`) is inserted into slot 1 instead of the remembered
one and does not replace it. The remembered slot 2 cartridge is still inserted
when auto-load is enabled.

The **File** menu opens a cartridge into slot 1 (**Open cartridge…**, Ctrl+O),
inserts one into slot 2, lists recent cartridges, and ejects either slot. Two
startup settings are on the **General** page of Preferences:

- **Auto-load last cartridge at startup** (on by default) restores both slots.
  When off, the startup prompt is shown every time.
- What a boot with slot 1 filled leads to:
  - **Start on the BIOS menu** (the default). The BIOS plays its intro and
    waits on its menu, as the console does.
  - **Auto-launch cartridge**. The app selects the Cartridge icon once the
    BIOS menu is reached, retrying a few times until cartridge code runs, so
    the remembered game starts without a click.
  - **Boot straight into the game**. Every such boot is a Boot into game
    (below): no intro and no menu. A reset still stops at the BIOS menu.

**Emulation → Patches** lists the built-in patches for the inserted
cartridges, with a description on hover. The choices are saved in
`desktop.txt` and reapplied whenever that game is loaded. Display-only patches
(for example **Hide board redraw flicker** for Lights Out) take effect
immediately. This includes the opt-in **Colour the puzzle screen** patch
for verified Lights Out gameplay. Patches that edit ROM bytes power-cycle
the machine. Patches are applied in memory only; the ROM file is never changed.
Patch definition files (see above) placed in a `patches` folder in the
configuration directory (on Windows, `%APPDATA%\COMplete\patches\*.toml`)
are loaded at startup and listed with the built-in patches, marked
**(from file)**. If any file is invalid, none are loaded and the menu says why.

Loading a cartridge into slot 1 through the menu, the prompt, or by dropping a
file on the window makes it the remembered cartridge and adds it to the recent
list. Slot 2 inserts remember that slot's cartridge and update the recent list.
Ejecting keeps the remembered cartridges; **Start without cartridge** forgets
both slots. Inserting or ejecting a
cartridge restarts the machine.

In Developer mode, the panel above the status bar shows both slots: header
title, file name, size, and CRC32, or **Empty**, with per-slot **Insert…** and
**Eject** buttons. The BIOS launches slot 1. The panel follows cartridge
changes, BIOS reloads, resets, and save-state loads, and warns when a save state
needs a different cartridge layout than the one inserted.

To launch a cartridge manually, wait for the BIOS main menu, then select
**Emulation → Launch cartridge** (disabled while slot 1 is empty), or **Launch
cart** in the Developer mode run controls. This holds the stylus on the
Cartridge icon for one emulated second; selecting it before the main menu
appears will not launch the game. Alternatively, press and hold the Cartridge
icon with the mouse for about a second. A brief click can be missed because
the BIOS polls the touch grid infrequently; the A key alone is not a reliable
way to launch a cartridge.

To skip the BIOS intro and menu, select **Emulation → Boot into game**. It
restarts the console and has the BIOS launch the slot 1 cartridge as soon as
its start-up is done, as if the Cartridge icon had been touched the moment
the menu came up. What is left (the start-up and the BIOS cartridge
animation, about 5 emulated seconds instead of 25) is fast-forwarded
silently, and play resumes at normal speed from the cartridge's first frame.
The BIOS still does the whole launch itself, so the game starts as it does
after a launch from the menu. With two cartridges that can both run, the
BIOS shows its chooser and waits for the pick.

The COMplete open BIOS has settings for this (**Start with** the cartridge in
slot 1, and no start-up intro), and Boot into game switches both on for that
one boot: the game runs by frame 250. Your own settings are back as soon as
the game has started. With any other BIOS the app fast-forwards through the
intro and selects Cartridge on the menu.

To see which stylus cell a pointer selects, choose **Video → Show touch grid**
or press **F3**. The overlay highlights the pointer cell and the cell currently
being pressed, and does not change the emulated display.

### Keyboard typing

Carts with an on-screen keyboard can be typed on with the PC keyboard. Press
**F8** or choose **Input → Keyboard typing**; the status bar shows **⌨ Typing**
while it is on. Typed and pasted text is entered by tapping the cart's own
keys: the keyboard is opened, switched to capitals or symbols, and closed as
needed, two to four characters a second depending on the cart (text queues
while it catches up).
While typing is on, keys that produce text (including Enter, Space and
Backspace) no longer press console buttons and Backspace does not rewind; the
arrow keys and function keys work as usual. A character the cart has no key
for is skipped with a note in the status bar.

Supported so far:

- **Game.com Internet**: the terminal keyboard (with caps lock and the
  symbols page) and the phone number keypad.
- **Wheel of Fortune** and **Wheel of Fortune 2**: letter guesses and solving
  on the puzzle board (lower case types capitals; spaces are skipped, as the
  board does). Text typed while the wheel spins waits for it to stop.
- **Jeopardy!**: the sign-in name and answers. Typing during a clue buzzes in;
  answers are typed in capitals (the game ignores case) and the game adds
  "What is" and the "?" itself.
- **Quiz Wiz**: A-D pick an answer and Enter confirms it.
- **BIOS Phone Book** (while editing a record, after NEW or EDIT) with caps
  lock and the shift key for symbols; Enter moves to the next line.
- **BIOS Calculator**: digits, `. + - * / % =` (also `x` and Enter), and
  `c` for C/AC.
- **COMplete open BIOS**: your name in Settings (Enter saves it), the Terminal
  (typing shows its keyboard if it is hidden; Enter is Return; the BIOS ignores
  text until you dial with A), a Board post
  (Enter sends it), and the Calculator: digits, `. + - * / =` (also `x` and
  Enter), `c` for C, `e` for CE, `~` for +/- and Backspace for DEL.

No on-screen keyboard was found in the other carts' setup and menu screens
(Monopoly, Scrabble and Tiger Casino use touch menus; high scores are kept by
the BIOS without names; Tiger Web Link's text comes from the PC). Scrabble's
blank-tile letter picker has not been checked.

Profiles live in
`crates/gc-host/src/typing/profiles.rs`; `gc-cli run --probe X,Y,W,H` prints the
screen-region CRCs they use to recognise each keyboard.

The status bar, at its right-hand end, includes an FPS monitor. **Emu** is the number of
emulated Game.com frames per second (target 59.73, also shown as a percentage)
and **UI** is the number of window repaints per second. Both values are
averaged over half a second.

Next to it, an input indicator shows what the console sees this frame: a
D-pad, the A-D buttons, Menu/Pause/Sound and a miniature touch grid. Held
buttons and the touched stylus cell light up; hover over it to list them.

At the left-hand end, the status bar shows the cartridge's name (from its file
name) and short-lived icons that appear only while they apply: Paused,
Rewinding, Fast (fast-forward, with its speed, or boot into game), Slow (slow
motion, with its speed) and the overclock.

**Game speed.** Hold `` ` `` (the key above Tab) or a controller's right
trigger to fast-forward, or tick **Emulation → Fast-forward** to keep it on.
F1 or the left trigger switches slow motion on and off (a trigger bound to a
console button in Input → Controls presses that button instead). F12 pauses
and runs one frame at each press; hold it to keep stepping.
Fast-forward runs at 2×, 3×, 4× (the default) or 8× and is silent; slow
motion runs at ½× (the default) or ¼× and plays its sound at the slower
speed. Choose the speeds in **Emulation → Speed** or Preferences > General
(`fast_forward=` and `slow_motion=` in `desktop.txt`, in percent). The
machine itself runs as always, so save states and rewind work as usual; a
computer too slow for the chosen speed fast-forwards as fast as it can.
Speed changes and frame advance are off while linked to another machine
(Play here, with every console in one window, allows them). This is not the
CPU speed slider in the same menu, which overclocks the console.

Results of things you do, such as a save or load state, a rewind, or a cheat or
patch change, and errors you can recover from, appear as toasts in the bottom-right
corner of the free space, not on the status bar. A toast fades after 3, 5 or 8
seconds, depending on its kind. Toasts take no mouse input, and errors are the
last to be pushed out when there are too many.

Default controls:

| Game.com input | Desktop input |
|---|---|
| Direction pad | Arrow keys |
| A / B / C / D | Z / X / A / S |
| Menu / Pause / Sound / Power | Enter / Space / M / P |
| Stylus | Hold left mouse button on the screen |
| Show touch grid | F3 |
| Keyboard typing on/off | F8 |
| Run or pause | F5 |
| Fast-forward (while held; keyboard typing off) | ` |
| Slow motion on/off | F1 |
| Pause and advance one frame | F12 |
| Single-step (Developer mode) | F10 |
| Reset | F2 |
| Save/load selected state slot | F6 / F9 |
| Open the Colourizer | F7 |
| Fullscreen on/off (Esc leaves) | F11 or Alt+Enter |

Default gamepad controls. The layout goes by button position, so Xbox,
PlayStation and Switch pads play alike:

| Game.com input | Default gamepad input |
|---|---|
| Direction pad | D-pad or left stick |
| A / B / C / D | Bottom / right / left / top face buttons |
| Menu / Pause / Sound / Power | Select (View, Share or −) / Start (Menu, Options or +) / LB / unbound |
| Stylus | Right stick moves a cursor; RB, R1, R or pressing the right stick taps |
| Fast-forward (while held) | Right trigger (RT, R2 or ZR) |
| Slow motion on/off | Left trigger (LT, L2 or ZL) |

The stylus cursor hides three seconds after the stick or tap button was last
used. A tap while it is hidden only shows it. A mouse press takes precedence
over a pad tap. Pads press only while the window is focused and the game is
shown.

Select **Input → Controls...** to view or change any Game.com button. Each
control has a Key column and a Controller column. Click the cell you want, then
press the replacement key or pad button; Escape cancels. Assigning a key or
button already in use swaps the two bindings. **Unassign** clears a cell, and
**Restore defaults** resets all bindings. A row lights up while its key or
button is held. Controller bindings are kept in `gamepad.txt`, beside
`controls.txt`. Tab is reserved for interface navigation, and F2, F3, F5, and
F10 are reserved for debugger and display shortcuts; F6 and F9 are reserved for
save states, F7 opens the Colourizer, and F11 is reserved for fullscreen. The
backtick key, F1 and F12 are reserved for fast-forward, slow motion and frame
advance.
Bindings use single logical keys, not modifier keys or combinations.

The **Separate controls for** checkbox in the Controls window (it names the
game) gives the inserted cartridge its own key and controller bindings. Ticking it starts the game's
profile from the bindings in use, and unticking it deletes the profile. A
profile is kept in `profiles/<CRC32>/` beside `controls.txt`, keyed by the CRC-32
of the unpatched cartridge file, so ROM patches keep it. The profile switches
on when the cartridge is inserted and off when it is ejected.

**Help → Keyboard shortcuts** lists every shortcut and the console controls as
bound now. **Save printable page…** writes the same list as an HTML page and
opens it in the browser.

The **File → State slot** submenu selects one of nine per-game slots. F6 saves to the
selected slot and F9 loads it; **Save state as…** and **Load state…** provide
file dialogs. **File → Save states…** opens a window with the same nine slots as
cards, each showing its thumbnail, the time it was saved, and Save and Load
buttons. The card that F6 and F9 use is highlighted. The window is available
once a BIOS is loaded. Slot files are stored under a `states` directory alongside the
keyboard settings, grouped by cartridge title and CRC (and both cartridge slots
when two are inserted). Patched ROMs have separate slots.
Desktop saves also write a screenshot sidecar (`slot1.gcs.png`, for example),
including the save date/time. The **State slot** submenu displays the selected slot's
screenshot and local date/time with its UTC offset. Screenshots use the current
display colours, without debugger overlays. Keep the sidecar with its state when
moving files; older or CLI-created states still load normally and show the file
date with no screenshot. Screenshot write failures are reported separately from
successful machine-state saves. States require the same
BIOS images and cartridge layout when loaded. Saving to a slot whose state was made
with another BIOS first moves that state to `slot1-bios-XXXXXXXX.gcs` (the external
BIOS's CRC-32, and `_1`, `_2` and so on for more) in the same folder; load it with
**Load state…** once that BIOS is in use. Loading restores the emulated
framebuffer and machine state while keeping the current pause/run and debugger
settings.

Changes are saved immediately and restored on the next launch. On Windows,
the settings file is `%APPDATA%\COMplete\controls.txt`; on macOS it
is `~/Library/Application Support/COMplete/controls.txt`; on Linux
it is `$XDG_CONFIG_HOME/complete-gamecom/controls.txt`, or
`~/.config/complete-gamecom/controls.txt` if `XDG_CONFIG_HOME` is unset or
not absolute. The controller bindings are in `gamepad.txt` in the same folder,
and each game with its own bindings has a `profiles/<CRC32>` folder there. A
settings folder under an earlier name (`Game.comPLETE` or `Game.com Emulator`;
`gamecomplete` or `gamecom-emulator` on Linux) is moved to the new name on first launch.
The BIOS paths, remembered cartridges (path and CRC32 per slot), recent cartridges,
the library folder, and cartridge settings are stored in `desktop.txt` in the same
directory. The main window's size, position and maximised state are stored in
`window.ron` there. The library's favourites and play log are in `library.txt`, and
its pictures in the `library` folder. These files are written to a temporary file
first, so a failed write keeps the previous file.
A settings file that cannot be read is copied to `<file>.bad` (for example
`desktop.txt.bad`) before the next save writes defaults over it.
`desktop.txt` is read line by line: a line that cannot be read keeps only its
own setting at the default, is named in the error, and the file is copied
aside first (to `desktop.txt.bad`, or `.bad2` and so on when an earlier copy
differs). Settings this version does not know (from a newer version, say) are
kept and written back unchanged.
The app displays an error if settings cannot be read or saved.

With `portable.txt` next to the exe (as in the portable zip), all of these
files are kept in a `settings` folder beside the exe instead. Release builds on
Windows open no console window: what the app would print goes to
`logs/gc-desktop.log` in the settings folder, and the log of the run before is
kept as `gc-desktop.old.log`. If the app crashes, it saves a report (the error,
a backtrace and the end of the log) to `crashes/crash-<time>.txt` there and
offers to open that folder. Opening a cartridge while the app runs (a
double-clicked `.tgc`, say) hands it to the running window instead of starting
another; **Preferences → General → Open cartridges in the running window**
turns that off from the next start.

### Packaging

`tools/package.sh` builds the app with the `dist` profile (release with
link-time optimisation, and without the debug info that windows-gnu builds
embed in the exe) and packages it for the platform it runs on, in
`target/package/`:

| Platform | File | Contents |
|---|---|---|
| Windows | `COMplete-<version>-windows-x64.zip` | `COMplete.exe`, portable |
| Linux | `COMplete-<version>-linux-x64.tar.gz` | `COMplete`, portable |
| Linux on 64-bit ARM (Raspberry Pi) | `COMplete-<version>-linux-arm64.tar.gz` | `COMplete`, portable |
| macOS | `COMplete-<version>-macos-universal.zip` | `COMplete.app` (Apple Silicon and Intel, ad-hoc signed) |

Each also holds `README.txt`, `CHANGELOG.txt` (the repository's `CHANGELOG.md`),
`licences/COMplete-MIT.txt` and the third-party licences
(fonts, icons and the MAME-derived code in `THIRD-PARTY-NOTICES.md`), and the open BIOS's notices
(`licences/COMplete-open-BIOS-notices.txt`); the Windows and Linux
packages hold `portable.txt`, so settings stay beside the app. The macOS app keeps them in
`~/Library/Application Support/COMplete`; it is not notarized, so on first launch players
allow it under System Settings > Privacy & Security > Open Anyway (before macOS 15,
right-click > Open also works). There is no installer. The script then starts the packaged
app once with `--exit-after-start`, which quits after the first frame, and prints the
cold-start time from its log (from stderr on Linux and macOS, where release builds write no
log file; about 0.4 s to the first frame on the development machine). On Linux without a display it runs the check under `xvfb-run`.

Releases are built by `.github/workflows/release.yml`: pushing a tag `v<version>` (matching
`Cargo.toml`) runs `package.sh` on Windows (GNU toolchain), Ubuntu 22.04 (x64 and arm64) and macOS and puts
the four packages on a draft release to check and publish by hand, with a `SHA256SUMS` file and
a build provenance attestation covering them (checking a download is in `SECURITY.md`). The Windows runner skips
the start check (no usable OpenGL), so start that zip once before publishing. The arm64
start check runs with Mesa held to the Raspberry Pi's OpenGL 3.1 and OpenGL ES 3.1. Running the
workflow by hand builds the packages as artifacts only.

The release notes are the version's section of `CHANGELOG.md` (`tools/changelog-notes.sh`
prints it), and a version without one fails the workflow. Each pull request that players
would notice adds a line under `## Unreleased`. Before the release commit, which bumps the
version, the `changelog-keeper` agent checks every merged pull request since the last tag
has its entry, renames that heading to `## <version> - <date>` and starts a new, empty
Unreleased. The desktop app embeds the
changelog for Help > What's new (`gc-desktop/src/whats_new.rs`), and a unit test fails
while the Cargo.toml version has no section. A window that does not fit its screen at startup (a
small or high-DPI one) is maximised; fullscreen uses the monitor the window is
on.

Game keyboard, gamepad and stylus input are disabled while the welcome guide, the
controls window or the cartridge prompt is open, and while the game library is showing. Emulation
continues unless paused, except that the library pauses it. Keyboard input and debugger shortcuts
are also disabled while an interface widget has keyboard focus; click outside
it or press Escape to return to the game.

## Project notes

- A plain-language introduction to how the Game.com works inside is in
  [docs/game-com-hardware-guide.md](docs/game-com-hardware-guide.md).
- The full implementation reference is in
  [docs/technical-reference.md](docs/technical-reference.md).
- The core and hardware model are summarized in [docs/hardware.md](docs/hardware.md).
- Compatibility decisions and known limitations are in
  [docs/mame-compat.md](docs/mame-compat.md).
- The Lights Out ROM analysis and title-animation experiment are in
  [docs/lights-out-design.md](docs/lights-out-design.md).
- The Batman and Robin cartridge analysis is in
  [docs/batman-and-robin-design.md](docs/batman-and-robin-design.md).
- The Sonic Jam performance analysis is in
  [docs/sonic-jam-design.md](docs/sonic-jam-design.md); the isolated-renderer
  experiment is in [docs/sonic-jam-performance-plan.md](docs/sonic-jam-performance-plan.md).
- The CastleVania prototype's frame pacing, and what a 60 fps patch needs, are in
  [docs/castlevania-design.md](docs/castlevania-design.md); the Indy 500 pacing analysis is in
  [docs/indy-500-design.md](docs/indy-500-design.md).
- The Williams Arcade Classics analysis, per-game notes and the 60 fps patches are in
  [docs/williams-arcade-classics-design.md](docs/williams-arcade-classics-design.md).
- The cartridge survey with fingerprints and repeatable boot-probe observations
  for the other distinct cartridge images is in
  [docs/cartridge-survey.md](docs/cartridge-survey.md).
- Real-hardware reference videos, the `refvideo` comparison tool, and the
  measured boot, menu and game timing and animation-speed comparison are in
  [docs/hardware-reference-videos.md](docs/hardware-reference-videos.md).
- The desktop app's visual style guide (theme colours, type, spacing, icons)
  is in [docs/ux-design.md](docs/ux-design.md).
- How the workspace is built (crates, the core API, enhancements, the desktop's
  structure, verification) is in [docs/architecture.md](docs/architecture.md).
- The testing and investigation tools (check scripts, scenarios and fixtures,
  blessing, profiling, the link port, modem, two-console play, typing and the
  reference videos) are in [docs/testing.md](docs/testing.md).
- The BIOS's routines and data are mapped in [docs/bios-map.md](docs/bios-map.md).
- Matching the MiSTer/Pocket FPGA core is planned in
  [docs/fpga-alignment-plan.md](docs/fpga-alignment-plan.md).
- Frogger's timing and its vblank gate are in [docs/frogger-design.md](docs/frogger-design.md),
  and the Sonic Jam physics patch plan is in
  [docs/sonic-jam-physics-plan.md](docs/sonic-jam-physics-plan.md).
- Link play: the research and per-game menu paths are in
  [docs/link-play-research.md](docs/link-play-research.md), two consoles in one window
  in [docs/local-link-play.md](docs/local-link-play.md), and online play for
  homebrew in [docs/online-plan.md](docs/online-plan.md).
