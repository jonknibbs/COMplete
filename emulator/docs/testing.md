# Testing and investigation tools

Detail behind the short workflow in the repo's `CLAUDE.md`. Commands run from `emulator/`, using
`./target/release/gc-cli` (build with `cargo build --release -q -p gc-cli`).

## 1. Check scripts

### 1.1 quickcheck (`tools/quickcheck.sh`)

- Builds, runs `check` and `smoke`, and runs `cargo check --workspace --all-targets`, so a broken
  desktop or test build is reported too. Prints nothing on success.
- Skips if no sources changed since its last pass; `--force` reruns it.
- Skips scenarios marked `slow = true` (Batman, Sonic Jam and Williams high refresh: deep fixture
  chains or high CPU speed). `--force` and fullcheck run them.
- A Stop hook runs it at the end of each Claude turn and reports failures back.
- `tools/paths.sh` finds the folders for quickcheck, fullcheck and `agent-cli.sh`: it exports
  `GC_ROM_DIR` and `GC_COLOUR_PACKS` from the checkout's own location when they are not set. If either
  names a folder that does not exist, the scripts stop with one message. With a ROM folder present,
  skipping the ROM scenarios or smoke is a failure. In a git worktree, which has no `Roms`, set
  `GC_ROM_DIR` yourself.
- Runs are serialized by a lock (`target/.quickcheck-lock`). If the lock is held or `gc-cli` is busy,
  the run skips (exit code 3) and the hook retries next turn instead of reporting a build failure.

### 1.2 fullcheck (`tools/fullcheck.sh`)

Run before each commit. One line per stage:

1. quickcheck;
2. the workspace tests in release, under `cargo nextest` (falls back to `cargo test` if nextest is
   missing). All test binaries share one pool, so the stage takes as long as the slowest test: keep
   each ROM test well under ~20 s and split long ones so they run in parallel;
3. clippy with `-D warnings` on the workspace, and clippy on the `fuzz/` crate;
4. `check --fixtures`, only when a crate it builds on (all but `gc-desktop`) or `tests/fixtures`
   changed since its last pass (stamp `target/.fixtures-stamp`).

Stages 3 and 4 run beside the others, and their results print at the end. The fixtures start first,
from a private copy of gc-cli: rebuilding them takes as long as the longest chain, which uses one
thread. gc-cli locks each fixture while it builds it (`target/fixtures/<name>.lock`), so quickcheck's
scenarios wait for a fixture this stage has started, and the other way round.

With a ROM folder present it sets `GC_REQUIRE_ROMS=1`, so a ROM test that would skip (missing or
renamed dump) fails instead. ROM tests report skips through `skip()` in `gc-core/tests/common/roms.rs`.

### 1.3 CI (`.github/workflows/ci.yml`)

Runs on each push to `main` and on pull requests: clippy, tests, the open-BIOS `check`, the MSRV
build (see `rust-version` in `Cargo.toml`), a 30 s fuzz run and `cargo audit` (weekly too). The audit
fails on an advisory or a yanked crate in `Cargo.lock` or a fresh `fuzz/Cargo.lock`; ignored
advisories, each with its reason, are in `.cargo/audit.toml`. Third-party actions are pinned to commit
SHAs: to update one, replace the SHA and its version comment together. It has no ROMs, so it does not
replace fullcheck.

## 2. Scenarios, fixtures and smoke

- **Scenarios** (`tests/scenarios/*.toml`, format in its `README.md`) are how game behaviour is
  tested. A failing check writes `target/check/<scenario>_<frame>.png`.
- **Fixtures** (`tests/fixtures/<cart>-<state>.toml`) are boot scripts whose end state is cached. Use
  `fixture = "<name>"` in a scenario or `gc-cli run --fixture <name> ...`.
  - `check --fixtures` builds and restores every fixture, including ones no scenario uses, and checks
    each end state against the fixture's `[end]` table. Run it after core changes: about 3 min cold,
    mostly the `batman-hr-*` chain (high refresh at 6x CPU), instant once cached. The cache key covers
    the source they depend on (`crates/gc-cli/src/source_hash.rs`), so other gc-cli changes keep them.
  - It writes the end frames to `target/check/fixtures.png`. View that before
    `check --fixtures --bless`. Blessing records only the hash; the `[end]` table's `ram` and
    `not_blank` checks must pass first.
  - A new fixture needs an `[end]` table, blessed after checking the sheet.
- **Colour scenarios.** Only five stay here, to test the colour pipeline: `bios-colour`,
  `bios-colour-launch`, `batman-colour`, `lights-out-colour` and `mkt-colour`. The last three load
  packs from `../COMplete-colour-packs/packs/` (or `$GC_COLOUR_PACKS`) and skip when it is missing.
  Per-game colour scenarios live in that repo's `tests/scenarios/`; its `tools/check.py` runs them
  through `gc-cli check --dir`.
- **Smoke** (`gc-cli smoke`, all carts, ~30 s) prints only carts whose picture or sound changed
  against `tests/smoke-baseline.tsv`. Investigate with `smoke --sheet x.png`; `smoke --bless` only
  once the change is confirmed intended.
  - The `sound` column is a CRC-32 of the raw mix of every frame run: the emulated sound.
  - The `enhanced` column is a CRC-32 of the speaker signal with the desktop's Enhanced style, from the
    same run. Mixing samples with music is left off, because it would change the raw mix too. The
    output stage, that option and the other sound options have unit tests only.
  - `sound only` marks a cart whose picture is unchanged, so a sheet shows nothing. Record it with
    `run --cart X.tgc --frames 4000 --audio x.wav` from both builds (with smoke's input, README
    "All carts at once") and compare the two.
  - `enhanced sound only` means the emulated sound is unchanged as well. Record it the same way, adding
    `--audio-speaker --band-limited --interpolate-samples --smooth-note-edges --stereo-width 50`. Leave
    `--audio-output` at its default: `clean`, which the Enhanced style plays through, filters the sound
    and can hide a tiny difference.

## 3. Looking at a run cheaply

- One contact sheet beats many screenshots:
  `gc-cli run --cart "../Roms/<cart>.tgc" --frames N --sheet out.png --every K [--press ..] [--tap ..]`.
  A 200x160 frame costs about 43 tokens; never upscale.
- Prefer `--screenshot x.png`, `dump` and `ram-trace` with tight ranges over a full `trace`. When a
  trace is needed, write it with `-o` and grep it.

## 4. Profiling

### 4.1 Tools

- `gc-cli profile --cart X.tgc|--fixture F --frames N [--skip N] [--top N] [--folded out.folded]`
  lists routines by self and inclusive cycles, named syscalls, interrupts and hot instructions. It
  loads `<cart>.sym` from `gcs asm` automatically; `--symbols` adds more. The desktop has the same
  view live under Tools > CPU Profiler.
- The `routine_profile` example in `gc-enhance` (usage in its header) measures a game's routines:
  cycles, blits, and RAM written outside interrupts.

- `gc-cli bench --cart X.tgc|--fixture F [--frames 300] [--runs 5]` times the emulator itself on
  this computer: ms per frame with the Original and the Enhanced sound (section 4.3).

### 4.2 Using profiles to test changes

The profile is deterministic (same state and input, same report), so any difference between two runs
is real. `smoke` says *which* carts changed; a profile says *why*.

- **Core changes** (CPU, timing, DMA, interrupts, overclock): before changing anything, save a
  baseline on a fixture the change affects: `profile --fixture F --frames 300 --top 10 -o before.txt`.
  Rerun after the change and `diff` the two files. Shifts in running, interrupt or halted share, or in
  a routine's share, show whether timing moved where intended and nowhere else. Do this before
  blessing a smoke change.
- **Enhancements and patches** that hook, skip or replace game code: confirm the targeted routine's
  calls and cycles changed as planned and no other routine moved.
- **Homebrew features**: check the frame budget (running per frame, frames that never halted) and
  that new routines appear by their `.sym` names at the expected cost.
- **Changes to the profiler or to `System::step`**: run `cargo test -p gc-core --test profiler`. It
  checks that profiling leaves emulation byte-identical and that every cycle is charged to a routine.

### 4.3 Timing the emulator

`bench` gives different numbers on every computer and run, so nothing checks it automatically. To see
what a change does to speed, save results from the old build and compare the new one on the same scene:

```
gc-cli bench --fixture duke-level1 --save before.tsv
gc-cli bench --fixture duke-level1 --against before.tsv
```

- Compare the best runs: other programs can only slow a run down. If best and median are far apart,
  the computer was busy; close programs or raise `--runs`.
- Don't run it beside a build or a check. Treat a change under about 5% as noise unless it repeats.
- It times emulation only, not drawing the window or the sound output stage.

## 5. Link port, modem and typing

- **Scripted link host.** `run --link-send FRAME:HEX` queues bytes for the console and prints what
  the console sent; scenarios use `link_send` and the `link_sent` check. In Git Bash, build bytes that
  contain CR with Python, not `$(printf ...)`: the CRs get lost.
- **Modem.** `run --modem` / scenario `modem = true` attach a Hayes modem with the mock online
  service (Game.com Internet cart).
- **Two consoles** over a Compete.com cable:
  `gc-cli link --fixture F [--delay-ms MS] [--press-a/--press-b ..] --sheet x.png --log x.txt`.
  The sheet shows A|B pairs; `--log` lists every byte and line change.
  - Stagger A's and B's choices by a few frames: identical consoles pressing together deadlock.
  - Outcomes can depend on the consoles' relative phase (`--phase CYCLES`), so judge a delay over
    several phases, not one run.
  - `--tcp` joins them through the network link code over localhost; `--tcp --lockstep --delay-ms N`
    must end in the same states as `--delay-ms N`. `--adapter` wires A to the hardware adapter's
    logic (`gc-link`) on a simulated board.
  - `--consoles 3` or `4` makes the cable a ring (link-play-research section 7): each console reaches
    only the next, D's reaches A, and `--delay-ms` is per hop. Each console starts `--phase` cycles
    after the one before; `--press-c`/`--press-d` script C and D, and the sheet shows A|B|C groups.
    Retail games are two-player only, so a ring is for homebrew built for it, such as the studio's
    ring demo, `demo/carts/ring.tgc`, which needs no dumps:
    `gc-cli --roms demo link --cart demo/carts/ring.tgc --consoles 4 --frames 1300 --press 300:a:8
    --press-a 700:a:4 --press-b 707:a:4 --press-c 714:a:4 --press-d 721:a:4 --sheet ring.png
    --every 100`. The first A starts the cart from the open BIOS's menu. Then press A on
    each console on its own frame (`--press` presses on all of them at once, and twins that join
    on the same frame pick the same id). Its ROM tests are `gc-host`'s `tests/link_ring.rs`.
  - Results, per-game menu paths and the protocol are in `link-play-research.md` (4.1, 5.1-5.3,
    and 7 for the ring).
- **On-screen keyboards.** `run --type 'FRAME:text\n'` / scenario `type` enter text instead of tap
  lists; each keyboard needs a profile in `gc-host/src/typing/profiles.rs`: one per cart, plus the
  BIOS apps and the COMplete open BIOS's keyboards (tested by the `open-bios-*-typing` scenarios, no
  dumps needed). To make one, find each cell's
  key by tapping it (watch `modem: console sent` or the screen), then get detection CRCs with
  `run --probe X,Y,W,H`.

## 6. Real-hardware reference videos

Full docs in `hardware-reference-videos.md`. Videos live in `reference/` (git-ignored); the tool is
`tools/refvideo/refvideo.py`.

- `fetch <youtube-url> <name> --start M:SS --end M:SS` downloads just that section and adds it to the
  manifest; `fetch --missing` rebuilds `reference/` from the manifest.
- `sheet <video> --text` first: one line per scene, about 300 tokens.
- Only then `sheet <video>`: a rectified LCD scene sheet, about 1500 tokens. Narrow it with
  `--start/--end` or `--scale 0.5`. Never grab raw video frames.
- `compare <id> shot.png` checks the emulator against a keyframe; look at its `--diff` image only when
  the compare fails.
