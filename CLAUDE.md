# Game.comPLETE

Rust emulator workspace in `emulator/`; ROMs and BIOS in `Roms/` (used by default, no `--roms` needed).
The homebrew studio (assembler, ROM packer, engine, editor) is a separate repo in
`../Game.com development tooling`; it uses `gc-core` from here as a path dependency, so keep
`gc_core::cpu::{decode, disasm, format_instr}` public.

## Testing games (keep it token-cheap)

Build once, then call the binary directly (from `emulator/`):

```
cargo build --release -q -p gc-cli
./target/release/gc-cli.exe check                 # all scenarios, one line each
./target/release/gc-cli.exe check <name>          # one scenario
./target/release/gc-cli.exe check --bless         # record new hashes (only after viewing the PNG)
```

- Quickest full check: `tools/quickcheck.sh` (build + check + smoke; prints nothing on success,
  skips if no sources changed; `--force` to rerun, and exits 3 if the lock or `gc-cli.exe` makes it
  skip). A Stop hook runs it automatically at the end of each turn and reports failures back, so don't re-run check/smoke just to confirm a pass. Runs are
  serialized by a lock (`target/.quickcheck-lock`); if `gc-cli.exe` is busy, the run skips and retries
  next turn instead of reporting a build failure. It also runs `cargo check --workspace --all-targets`,
  so a broken desktop or test build is reported too. It skips scenarios marked `slow = true` (Batman,
  Sonic Jam high refresh and the Monopoly board: deep fixture chains or high CPU speed); `--force`
  and fullcheck run them.
- Before each commit, run `tools/fullcheck.sh` (quickcheck + the workspace tests in release +
  clippy with `-D warnings`; one line per stage). Tests run under `cargo nextest` (all binaries
  share one pool, so the stage takes as long as the slowest test); it falls back to `cargo test`
  if nextest is missing. Keep each ROM test well under ~20 s: split long ones so they run in parallel.
- After CPU, timing, memory or video changes, run `gc-cli smoke` (all carts, ~15 s): it prints
  only carts that changed vs `tests/smoke-baseline.tsv`. Investigate with `smoke --sheet x.png`;
  `smoke --bless` only once the change is confirmed intended.
- To test a game behaviour, add or extend a scenario in `emulator/tests/scenarios/*.toml`
  (format in its README.md). Do NOT write throwaway `examples/*_tmp.rs` programs.
- To start deep in a game, use a fixture (`tests/fixtures/<name>.toml`, a boot script whose state is
  cached): `fixture = "<name>"` in a scenario, or `gc-cli run --fixture <name> ...`. Add a fixture
  rather than repeating long boot input. `check --fixtures` builds and restores every fixture, including
  ones no scenario uses, and checks each end state against the fixture's `[end]` table; run it after
  core changes (about 7 min cold, mostly `batman-hr-*`; instant once cached). It writes the end frames
  to `target/check/fixtures.png`; view that before `check --fixtures --bless`. A new fixture needs
  an `[end]` (bless it after checking the sheet). See `tests/fixtures/` for the existing ones (one per cart state, named
  `<cart>-<state>`); `batman-hr-*` run with high refresh and are slow to build at 6x CPU.
- To profile a game's routines (cycles, blits, RAM written outside interrupts), use the
  `routine_profile` example in `gc-enhance` (usage in its header).
- The link-port UART has a scripted host: `run --link-send FRAME:HEX` queues bytes for the console and
  prints what it sent; scenarios use `link_send` and the `link_sent` check. `run --modem` /
  `modem = true` attach a Hayes modem with the mock online service (Game.com Internet cart).
  In Git Bash, build link bytes that contain CR with Python, not `$(printf ...)`: the CRs get lost.
- To enter text on a cart's on-screen keyboard, use `run --type 'FRAME:text\n'` / scenario `type`
  instead of tap lists (needs a profile in `gc-host/src/typing/profiles.rs`). New profile: find each
  cell's key by tapping it (watch `modem: console sent` or the screen), then get detection CRCs with
  `run --probe X,Y,W,H`.
- Subagents (`.claude/agents/`: code-reviewer, project-reviewer, smoke-triage, mame-parity, cart-surveyor, game-analyst, hw-reference,
  plan-keeper) run gc-cli through `tools/agent-cli.sh <args>`, which runs a private copy of the
  binary so it never blocks a build of `gc-cli.exe`. Use it too for any long run started in the
  background. Agents write scratch output to `target/agents/<agent>/`, never bless and never commit.
- A failing check writes `target/check/<scenario>_<frame>.png`; view that PNG only on failure.
- To see what happens over a run, use one contact sheet instead of many screenshots or dumps:
  `gc-cli run --cart "../Roms/<cart>.tgc" --frames N --sheet out.png --every K [--press ..] [--tap ..]`.
  Images are cheap (a 200x160 frame is ~43 tokens); never upscale them.
- Prefer `--screenshot x.png`, `dump`, `ram-trace` with tight ranges over full `trace` output;
  when a trace is needed, write it with `-o` and grep it rather than printing it.
- Pipe cargo output through `tail`/`grep` and build with `-q`.
- To see where a game spends CPU time: `gc-cli profile --cart X.tgc|--fixture F --frames N
  [--skip N] [--top N] [--folded out.folded]` (routines by self/inclusive cycles, named syscalls,
  interrupts, hot instructions). Loads `<cart>.sym` from `gcs asm` automatically; `--symbols` adds more.
  The desktop has the same view live under Tools > CPU Profiler.

### Profiling when testing changes

The profile is deterministic (same state and input, same report), so any difference between two
runs is real. `smoke` says *which* carts changed; a profile says *why*. Use it as follows:

- **Core changes** (CPU, timing, DMA, interrupts, overclock): before changing anything, save a
  baseline on a fixture the change affects: `profile --fixture F --frames 300 --top 10 -o before.txt`.
  Rerun after the change and `diff` the two files instead of printing both. Shifts in running,
  interrupt or halted share, or in a routine's share, show whether timing moved where intended and
  nowhere else. Do this before blessing a smoke change.
- **Enhancements and patches** that hook, skip or replace game code: compare profiles to confirm
  the targeted routine's calls and cycles changed as planned and no other routines moved.
- **Homebrew features**: check the frame budget (running per frame, frames that never halted) and
  that new routines appear by their `.sym` names at the expected cost.
- **Changes to the profiler, or to `System::step`**: run `cargo test -p gc-core --test profiler`.
  It checks that profiling leaves emulation byte-identical and that every cycle is charged to a routine.

## When to use agents

Use these project agents (`.claude/agents/`) without being asked in these cases:

- quickcheck/smoke reports changed carts after a core change: run **smoke-triage** before blessing.
- A CPU or peripheral behaviour is in doubt: run **mame-parity**, one question per run (several can
  run in parallel).
- Before each big commit (new feature, core change, or more than a few files): run
  **code-reviewer** on the pending diff, naming the files that belong to the change, alongside
  `tools/fullcheck.sh`. Fix or explain its `bug` findings before committing.
- After a feature lands and is committed: run **plan-keeper** to update PLAN.md and the docs.
- Starting enhancement work on a game with no `emulator/docs/<game>-design.md`: run **game-analyst** first.

**cart-surveyor**, **hw-reference** and **project-reviewer** (whole-project health review; updates `docs/architecture-review.md` when asked) run only when the user asks.

## Real-hardware reference videos (keep it token-cheap)

Videos are in `reference/` (git-ignored); the tool is `emulator/tools/refvideo/refvideo.py` (docs:
`emulator/docs/hardware-reference-videos.md`).

- New footage: `refvideo.py fetch <youtube-url> <name> --start M:SS --end M:SS` downloads just that
  section and adds it to the manifest; `fetch --missing` rebuilds `reference/` from the manifest URLs.
- Run `refvideo.py sheet <video> --text` first: a one-line-per-scene list for about 300 tokens.
- Only then view `sheet <video>`, a rectified LCD scene sheet of about 1500 tokens. Narrow it with
  `--start/--end`, or use `--scale 0.5` for an overview. Do not grab raw video frames.
- Check the emulator against a keyframe with `compare <id> shot.png`. Look at its `--diff` image
  only when the compare fails.
