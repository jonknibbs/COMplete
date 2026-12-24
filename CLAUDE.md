# COMplete

Rust emulator workspace in `emulator/`; ROMs and BIOS in `Roms/` (used by default, no `--roms` needed).

- **Public repo** (github.com/jonknibbs/COMplete, MIT): no ROMs, BIOS dumps or personal paths in tracked
  files. `emulator/demo/` holds the COMplete open BIOS (a release's images) and the studio's demo cart. With no ROM folder, `check` runs
  only `open_bios = true` scenarios and `smoke` skips, so a fresh clone and CI stay green.
- **Homebrew studio** (assembler, ROM packer, engine, editor): `../Game.com development tooling`
  (github.com/jonknibbs/gamecom-studio). It uses `gc-core` as a git dependency pinned to a tag, so keep
  the API it uses public (`docs/architecture.md` 2.2) and tag a new release when the studio needs a change.
- **Colour packs** (`.gcpack`, specs, `tools/colourize`, per-game plans and colour scenarios):
  `../COMplete-colour-packs` (older local name `../Game.com colour packs`). Only the colour-pipeline
  scenarios (`*-colour*` in `tests/scenarios/`) stay here; add new colour scenarios there.

## Testing (keep it token-cheap)

Detail for everything below is in `emulator/docs/testing.md`. From `emulator/`:

```
cargo build --release -q -p gc-cli
./target/release/gc-cli check [<name>]        # all scenarios or one, one line each
./target/release/gc-cli check --bless         # record new hashes (only after viewing the PNG)
```

- **quickcheck** (`tools/quickcheck.sh`: build, check, smoke, `cargo check` on all targets) runs from a
  Stop hook at the end of each turn and reports failures, so don't re-run it just to confirm a pass.
  `--force` reruns it, including `slow = true` scenarios.
- **fullcheck** (`tools/fullcheck.sh`: quickcheck, release tests, clippy `-D warnings`, and
  `check --fixtures` when needed) runs before each commit. Keep each ROM test well under ~20 s.
- **smoke** (`gc-cli smoke`) after CPU, timing, memory or video changes: it prints only carts that
  changed. Investigate with `--sheet`; `--bless` only once the change is confirmed intended.
- **Never bless** a scenario, fixture or smoke change without viewing its image first. A failing check
  writes `target/check/<scenario>_<frame>.png`; view it only on failure. A smoke change marked
  `sound only` has no image to view: compare recordings from both builds instead (testing.md 2, Smoke).
- **Test game behaviour** with a scenario in `tests/scenarios/*.toml` (format in its README), not
  throwaway `examples/*_tmp.rs` programs. To start deep in a game, use or add a fixture
  (`tests/fixtures/<cart>-<state>.toml`, which needs an `[end]` table). Run `check --fixtures` after core changes.
- **Look cheaply**: one contact sheet (`run --frames N --sheet out.png --every K`) instead of many
  screenshots; tight `dump`/`ram-trace` ranges over full `trace`; write traces with `-o` and grep them;
  pipe cargo output through `tail`/`grep`.
- **Profile core changes**: before a CPU, timing, DMA or interrupt change, save
  `profile --fixture F --frames 300 --top 10 -o before.txt`, rerun it afterwards and `diff`. The profile is
  deterministic, so every difference is real. Do this before blessing a smoke change. Patches and
  homebrew work use the same tool (testing.md 4.2).
- **Specialised tools**, all in testing.md: the link-port host and modem (`--link-send`, `--modem`),
  two consoles over a cable (`gc-cli link`), on-screen keyboard text (`--type`), and real-hardware
  reference videos (`tools/refvideo/refvideo.py`: always `sheet --text` before the image sheet).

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
  New identifiers spell it `colour` (third-party APIs such as egui's `color` stay as they are).
- **One way to do a thing.** Before adding a helper, look for an existing one and reuse or extend it. When
  two features need the same technique, share it rather than copy it.
- **Untrusted input.** Code that reads a file the user opens (carts, states, patches, packs, cheats,
  images) checks the size before reading the whole file. It uses checked arithmetic on offsets and lengths
  from the file, returns an error rather than panicking, and has a unit test with truncated and corrupt
  input.
- **Leave it tidy.** Remove dead code, stale comments and unused settings in the same change that makes
  them dead. When a change makes a doc in `emulator/docs/` wrong, fix the doc in that change.

## Agents

Project agents are in `.claude/agents/`. They run gc-cli through `tools/agent-cli.sh <args>`, a private
copy of the binary that never blocks a build (use it too for any long background run). They write
scratch output to `target/agents/<agent>/`, and never bless or commit.

Use these without being asked:

- **code-reviewer**: before each big commit (new feature, core change, refactor, or more than a few
  files), on the pending diff, naming the change's files, alongside fullcheck. It checks the rules above.
  Fix or explain each `bug` finding and broken rule before committing.
- **smoke-triage**: when quickcheck or smoke reports changed carts after a core change, before blessing.
- **mame-parity**: when a CPU or peripheral behaviour is in doubt, one question per run (runs can go in
  parallel).
- **plan-keeper**: after a feature lands and is committed, to update PLAN.md and the docs.
- **changelog-keeper**: when preparing a release, before the release commit, to check `CHANGELOG.md`
  covers every player-visible change since the last tag and to turn Unreleased into the new version.
- **game-analyst**: first, when starting enhancement work on a game with no `emulator/docs/<game>-design.md`.

Only when the user asks: **cart-surveyor**, **hw-reference**, and **project-reviewer** (whole-project
review; updates `docs/architecture-review.md` when asked).
