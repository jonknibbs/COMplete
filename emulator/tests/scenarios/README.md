# Scenarios

Each `*.toml` file here is one headless test run by `gc-cli check`:

```
gc-cli check                    # every scenario, one line each
gc-cli check sonic-jam-level1   # one scenario
gc-cli check --bless            # record current framebuffer hashes
gc-cli check --skip-slow        # all but `slow = true` scenarios (what quickcheck runs)
```

Scenarios run in parallel, longest first, using the longest time each has
taken before (kept in `target/check-times-scenarios.tsv`); lines still print
in name order.

A failing checkpoint writes `target/check/<scenario>_<frame>.png`.

## Format

```toml
description = "What this covers."
fixture = "sonic-jam-level1"           # start from tests/fixtures/<name>.toml (see below)
cart = "8B4A63F9"                      # Sonic Jam: CRC32 of a cart in the ROM dir, or a file
                                       # name there (the demo cart); omit for BIOS only.
                                       # `gc-cli scan` lists each cart's CRC32
open_bios = true                       # run on demo/ (open BIOS; carts in carts/) instead of
                                       # the ROM dir: needs no dumps (no fixture)
cart2 = "0E018F6A"                     # Quiz Wiz, slot 2 (optional)
load_state = "states/x.gcs"            # relative to this file (optional)
colour_pack = "x.gcpack"               # colour cartridge frames with a pack from the colour packs folder (optional)
frames = 3400                          # default: the last check's frame
press = ["2150:a:10"]                  # FRAME:BUTTON[:FRAMES[:EVERY:COUNT]], as `run --press`
                                       # (EVERY:COUNT repeats it COUNT times, EVERY frames apart)
tap = ["1200:30:40:60"]                # FRAME:X:Y[:FRAMES], as `run --tap`
type = ['1110:Hi\n']                   # FRAME:TEXT on the cart's on-screen keyboard, as `run --type`
                                       # (\n Enter, \b Backspace, \t Tab; text that cannot be typed fails)
link_send = ["60:01 FE"]               # FRAME:HEX bytes the link-port host sends, as `run --link-send`
modem = true                           # attach the Hayes modem and mock online service, as `run --modem`
patches = []                           # patch ids to enable (`gc-cli patches`)
no_patches = []                        # default-on patch ids to disable
patch_defs = ["patch-defs/x.toml"]     # patch definition files, relative to this file
                                       # (as `run --patch-defs`); their ids can go in `patches`
cheats = []
overclock = "1"
dma_timing = false
mame_irq = false
direct_launch = true                   # the BIOS launches slot 1 straight after its start-up,
                                       # as `run --direct-launch` (no `tap` on the menu needed);
                                       # from power-on only: not with `fixture` or `load_state`
blit_irq_loss = false                  # experimental: blits drop masked interrupt requests (run --blit-irq-loss)
bios_colour = false                     # present with BIOS colour (affects rgba_hash); bios_color also accepted
slow = true                            # left out of quickcheck (`check --skip-slow`); fullcheck runs it.
                                       # For scenarios costing a minute or more with cold fixtures

[[check]]
frame = 2700          # frames from start (or from the loaded state), >= 1
hash = "61168A80"     # CRC32 of the pen framebuffer; written by --bless
rgba_hash = "0"       # CRC32 of the presented RGBA frame, colour patches
                      # included; --bless only updates it where present
ram = ["E1=05"]       # CPU address = byte, hex
not_blank = true      # screen is not a single pen
moving = 10           # screen changed within the last 10 frames
link_sent = "02 FD"   # every byte the console has sent on the link port so far ("" = none)
```

### Colour packs

The shipped colour packs live in their own repository. A `colour_pack` names a
file in its `packs` folder: `$GC_COLOUR_PACKS` if set, otherwise
the `packs` folder of [COMplete-colour-packs](https://github.com/jonknibbs/COMplete-colour-packs) cloned beside this
repository (as `COMplete-colour-packs` or `Game.com colour packs`). Without that folder,
`check` skips every scenario that names a pack and says how many it skipped; a
pack scenario named on the command line fails with the reason instead.

The per-game colour scenarios are in that repository's `tests/scenarios/`; only
the few that test the emulator's colour pipeline (`bios-colour*`, `batman-colour`,
`lights-out-colour`, `mkt-colour`) are here. `check --dir DIR` runs the
scenarios in another folder instead of this one (names on the command line are
looked up there too); the pack repository's `tools/check.py` uses it. Their
`fixture`s still come from `tests/fixtures` here, so renaming a fixture that
those scenarios use breaks them.

### Without BIOS dumps

When no ROM folder is configured (no `Roms` folder, `GC_ROM_DIR` or `--roms`), `check` runs only
the `open_bios = true` scenarios and says how many others it skipped; `smoke`
says it skipped. That keeps a fresh clone and CI green. A configured folder
without a BIOS is an error, not a skip, so a typo cannot pass unnoticed.
`open-bios-demo` boots the homebrew studio's demo cart on the COMplete open BIOS
([demo/](../../demo/README.md)), through the BIOS's menu. The four
`open-bios-*-typing` scenarios type into the open BIOS's name editor, Terminal,
Board and Calculator.

## Fixtures

A fixture is a named boot script in `tests/fixtures/<name>.toml`. It takes
these keys only: `description`, `fixture` (another fixture to build on),
`cart`, `cart2`, `frames` (required), `press`, `tap`, `type`,
`patches`, `no_patches`, `cheats`, `overclock`, `dma_timing`, `mame_irq`,
`blit_irq_loss`, `poke` and `[end]` (below); and no `[[check]]` tables. `poke =
["3500:00C8=0A"]` (`FRAME:ADDR=VALUE`, hex address and value) writes a byte
as the CPU would, once, before that frame runs: for starting deep in a game
where no route or cheat gets there, such as setting Batman and Robin's stage
number while its stage card shows. A scenario with `fixture = "<name>"` starts from the fixture's
end state, so its frame numbers and input count from there; the machine keys
(`cart`, `cart2`, `load_state`, `patches`, `no_patches`, `patch_defs`,
`overclock`, `dma_timing`, `mame_irq`, `blit_irq_loss`) then come from the fixture
and may not be repeated. `cheats` may be given: cheats are not saved in
states, so they are added to the fixture's for the scenario's run.

A fixture can describe its end state in an `[end]` table:

```toml
[end]
hash = "61168A80"     # CRC32 of the pen framebuffer; written by --fixtures --bless
ram = ["E1=05"]       # CPU address = byte, hex (optional)
not_blank = true      # (optional)
```

`gc-cli check --fixtures [names]` builds and restores every fixture (or the
named ones), including fixtures no scenario uses, and checks each restored
state against its `[end]` table; a fixture with no `[end]` fails. It writes the
end frames to `target/check/fixtures.png` (8 per row, in the order of the
printed lines), so look at that sheet before `check --fixtures --bless`
records new hashes. Blessing writes only the hash, and refuses while the
table's `ram` or `not_blank` checks fail. A fixture whose `type` text could
not be entered fails to build instead of caching a wrong state. `[end]` is
not part of the cache key, so blessing it does not rebuild the states.
Ordinary scenario runs do not check `[end]`.

The state is built on first use and cached in `target/fixtures/`. It is never
committed (it is a dump of copyrighted game memory). The cache key covers the
fixture chain's text and the source it runs on: all of `gc-core`, `gc-enhance`
and `gc-host` except their tests, and the gc-cli files and
manifests listed in `crates/gc-cli/src/source_hash.rs`. A change to any of them regenerates it, so a stale
state cannot hide a boot regression; a change to anything else keeps it. The
last four states of each fixture are kept, so going back to another branch
rebuilds nothing. `gc-cli run --fixture <name>` (and
every other command taking `--load-state`) starts from the same state.

Hashes pin exact pixels, so blessing is the step that says "this output is
correct": look at the PNG (`gc-cli run ... --screenshot x.png` or `--sheet`)
before blessing a changed hash. `--bless` writes nothing for a scenario that
fails any other way (a `ram`, `link_sent`, `not_blank` or `moving` check, a
frame not reached, an emulator stop), so a broken run cannot pin its pixels.
A check that asserts nothing (only `frame`) fails until `--bless` records its
hash.
