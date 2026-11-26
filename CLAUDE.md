# Game.com Recomp

Rust emulator workspace in `emulator/`; ROMs and BIOS in `Roms/` (used by default, no `--roms` needed).

## Testing games (keep it token-cheap)

Build once, then call the binary directly (from `emulator/`):

```
cargo build --release -q -p gc-cli
./target/release/gc-cli.exe check                 # all scenarios, one line each
./target/release/gc-cli.exe check <name>          # one scenario
./target/release/gc-cli.exe check --bless         # record new hashes (only after viewing the PNG)
```

- After CPU, timing, memory or video changes, run `gc-cli smoke` (all carts, ~15 s): it prints
  only carts that changed vs `tests/smoke-baseline.tsv`. Investigate with `smoke --sheet x.png`;
  `smoke --bless` only once the change is confirmed intended.
- To test a game behaviour, add or extend a scenario in `emulator/tests/scenarios/*.toml`
  (format in its README.md). Do NOT write throwaway `examples/*_tmp.rs` programs.
- To start deep in a game, use a fixture (`tests/fixtures/<name>.toml`, a boot script whose state is
  cached): `fixture = "<name>"` in a scenario, or `gc-cli run --fixture <name> ...`. Add a fixture
  rather than repeating long boot input. Existing: `sonic-jam-level1`.
- A failing check writes `target/check/<scenario>_<frame>.png`; view that PNG only on failure.
- To see what happens over a run, use one contact sheet instead of many screenshots or dumps:
  `gc-cli run --cart "../Roms/<cart>.tgc" --frames N --sheet out.png --every K [--press ..] [--tap ..]`.
  Images are cheap (a 200x160 frame is ~43 tokens); never upscale them.
- Prefer `--screenshot x.png`, `dump`, `ram-trace` with tight ranges over full `trace` output;
  when a trace is needed, write it with `-o` and grep it rather than printing it.
- Pipe cargo output through `tail`/`grep` and build with `-q`.
