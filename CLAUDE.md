# COMplete

Rust emulator workspace in `emulator/`; ROMs and BIOS in `Roms/` (used by default, no `--roms` needed).
The repo is published as github.com/jonknibbs/COMplete (MIT): no ROMs, BIOS dumps or personal paths in
tracked files. `emulator/demo/` holds the studio's open BIOS and demo cart; with no ROM folder configured,
`check` runs only `open_bios = true` scenarios and `smoke` skips, so a fresh clone and CI stay green.
The homebrew studio (assembler, ROM packer, engine, editor) is a separate repo in
`../Game.com development tooling` (github.com/jonknibbs/gamecom-studio); it uses `gc-core` from
here as a git dependency pinned to a tag (`v0.1.0`), so keep the API it uses public (listed in
`docs/architecture.md` section 2.2) and tag a new release when the studio needs a change.
The colour packs (`.gcpack`, specs, `tools/colourize`, per-game colour plans) are another repo,
`../COMplete-colour-packs` (or the older local name `../Game.com colour packs`). Pack work happens there,
and so do the per-game colour scenarios: they are in that repo's `tests/scenarios/`, and its `tools/check.py`
runs them through `gc-cli check --dir`. Only five colour scenarios stay here, to test the colour pipeline:
`bios-colour`, `bios-colour-launch`, `batman-colour`, `lights-out-colour` and `mkt-colour`. The last three
load packs from its `packs/` folder (or `$GC_COLOUR_PACKS`) and are skipped when it is missing. Add new
colour scenarios to the packs repo, not here.

## Testing games (keep it token-cheap)

Build once, then call the binary directly (from `emulator/`):

```
cargo build --release -q -p gc-cli
./target/release/gc-cli check                 # all scenarios, one line each
./target/release/gc-cli check <name>          # one scenario
./target/release/gc-cli check --bless         # record new hashes (only after viewing the PNG)
```

- Quickest full check: `tools/quickcheck.sh` (build + check + smoke; prints nothing on success,
  skips if no sources changed; `--force` to rerun, and exits 3 if the lock or `gc-cli` makes it
  skip). A Stop hook runs it automatically at the end of each turn and reports failures back, so don't re-run check/smoke just to confirm a pass. Runs are
  serialized by a lock (`target/.quickcheck-lock`); if `gc-cli` is busy, the run skips and retries
  next turn instead of reporting a build failure. It also runs `cargo check --workspace --all-targets`,
  so a broken desktop or test build is reported too. It skips scenarios marked `slow = true` (Batman,
  Sonic Jam and Williams high refresh: deep fixture chains or high CPU speed); `--force`
  and fullcheck run them.
- Before each commit, run `tools/fullcheck.sh` (quickcheck + the workspace tests in release +
  clippy with `-D warnings`, and clippy on the `fuzz/` crate; one line per stage). Tests run under
  `cargo nextest` (all binaries share one pool, so the stage takes as long as the slowest test); it
  falls back to `cargo test` if nextest is missing. Keep each ROM test well under ~20 s: split long ones so they run in parallel.
  With a ROM folder present it sets `GC_REQUIRE_ROMS=1`, so a ROM test that would skip (missing or renamed
  dump) fails; ROM tests report skips through `skip()` in `gc-core/tests/common/roms.rs`. It also runs
  `check --fixtures` when a crate it builds on (all but `gc-desktop`) or `tests/fixtures` changed since
  its last pass
  (stamp `target/.fixtures-stamp`).
- `.github/workflows/ci.yml` runs on each push to `main` and on pull requests: clippy, tests, the open-BIOS
  `check`, MSRV (1.89), the 30 s fuzz run and `cargo audit`. It does not replace fullcheck, and the ROM
  scenarios stay local.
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
  to `target/check/fixtures.png`; view that before `check --fixtures --bless`. Blessing records only the
  hash: an `[end]` table's `ram` and `not_blank` checks must pass first. A new fixture needs
  an `[end]` (bless it after checking the sheet). See `tests/fixtures/` for the existing ones (one per cart state, named
  `<cart>-<state>`); `batman-hr-*` run with high refresh and are slow to build at 6x CPU.
- To profile a game's routines (cycles, blits, RAM written outside interrupts), use the
  `routine_profile` example in `gc-enhance` (usage in its header).
- The link-port UART has a scripted host: `run --link-send FRAME:HEX` queues bytes for the console and
  prints what it sent; scenarios use `link_send` and the `link_sent` check. `run --modem` /
  `modem = true` attach a Hayes modem with the mock online service (Game.com Internet cart).
  In Git Bash, build link bytes that contain CR with Python, not `$(printf ...)`: the CRs get lost.
- Two consoles over a Compete.com cable: `gc-cli link --fixture F [--delay-ms MS] [--press-a/--press-b ..]
  --sheet x.png --log x.txt` (A|B pairs on the sheet; `--log` lists every byte and line change). Stagger
  A's and B's choices by a few frames: identical consoles pressing together deadlock. Outcomes can
  depend on the consoles' relative phase (`--phase-b CYCLES`), so judge a delay over several phases,
  not one run. Results and the per-game menu paths are in `emulator/docs/link-play-research.md` 4.1.
  `--tcp` joins them through the network link code over localhost instead (protocol in 5.1);
  `--tcp --lockstep --delay-ms N` must end in the same states as `--delay-ms N` (5.2).
  `--adapter` wires A to the hardware adapter's logic (`gc-link`) on a simulated board (5.3).
- To enter text on a cart's on-screen keyboard, use `run --type 'FRAME:text\n'` / scenario `type`
  instead of tap lists (needs a profile in `gc-host/src/typing/profiles.rs`). New profile: find each
  cell's key by tapping it (watch `modem: console sent` or the screen), then get detection CRCs with
  `run --probe X,Y,W,H`.
- Subagents (`.claude/agents/`: code-reviewer, project-reviewer, smoke-triage, mame-parity, cart-surveyor, game-analyst, hw-reference,
  plan-keeper) run gc-cli through `tools/agent-cli.sh <args>`, which runs a private copy of the
  binary so it never blocks a build of `gc-cli`. Use it too for any long run started in the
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

## Keep the code clean as you go

Clean-up is part of each change, not a later project. The design review
(`emulator/docs/design-security-review.md`) found the desktop had grown to 47% of the code around one
large `DesktopApp`, because each feature added a few fields to it. These rules stop that recurring:

- **No new fields on `DesktopApp`.** A new window or feature gets its own state struct in its own module,
  and `DesktopApp` holds one field for it. The feature's code is methods on that struct, taking what it
  needs from the app (`&mut System`, the settings) as arguments. Don't add `impl DesktopApp` blocks that
  reach into other features' fields. When a change touches code that already does this, move what it
  touches into the owning struct.
- **Size limits.** Keep source files under ~1,000 lines and functions under ~100. A change that pushes a
  file or function past either limit splits it in the same change; don't make an already oversized one
  bigger. Splits follow responsibilities (a struct per concern), not just line counts. Clippy's
  `too_many_lines` is a workspace lint, so fullcheck fails on a function over 100 lines; a long
  dispatch table that reads best whole takes `#[expect(clippy::too_many_lines, reason = "...")]`.
- **Core rules stay.** `gc-core` names no game and takes no third-party crate. `GameComBus` gets no `pub`
  fields. Frontends don't use `bus_mut()`/`cpu_mut()` outside tests; add a narrow `System` method instead.
- **One way to do a thing.** Before adding a helper, look for an existing one and reuse or extend it. When
  two features need the same technique, share it rather than copy it.
- **Untrusted input.** Code that reads a file the user opens (carts, states, patches, packs, cheats,
  images) checks the size before reading the whole file. It uses checked arithmetic on offsets and lengths
  from the file, returns an error rather than panicking, and has a unit test with truncated and corrupt
  input.
- **Leave it tidy.** Remove dead code, stale comments and unused settings in the same change that makes
  them dead. When a change makes a doc in `emulator/docs/` wrong, fix the doc in that change.

The code-reviewer agent checks these rules. Run it on the pending diff before every large commit (a new
feature, a core change, a refactor, or more than a few files), not only at the end of a PLAN item. Fix each
broken rule it reports before committing, or say why it stays.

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
