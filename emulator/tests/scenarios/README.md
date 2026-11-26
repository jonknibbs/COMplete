# Scenarios

Each `*.toml` file here is one headless test run by `gc-cli check`:

```
gc-cli check                    # every scenario, one line each
gc-cli check sonic-jam-level1   # one scenario
gc-cli check --bless            # record current framebuffer hashes
```

A failing checkpoint writes `target/check/<scenario>_<frame>.png`.

## Format

```toml
description = "What this covers."
cart = "Sonic Jam (1998) (71-734).tgc"  # in the ROM dir; omit for BIOS only
load_state = "states/x.gcs"            # relative to this file (optional)
frames = 3400                          # default: the last check's frame
press = ["2150:a:10"]                  # FRAME:BUTTON[:FRAMES], as `run --press`
tap = ["1200:30:40:60"]                # FRAME:X:Y[:FRAMES], as `run --tap`
patches = []                           # patch ids to enable (`gc-cli patches`)
no_patches = []                        # default-on patch ids to disable
cheats = []
overclock = "1"
dma_timing = false
mame_irq = false

[[check]]
frame = 2700          # frames from start (or from the loaded state), >= 1
hash = "61168A80"     # CRC32 of the pen framebuffer; written by --bless
ram = ["E1=05"]       # CPU address = byte, hex
not_blank = true      # screen is not a single pen
moving = 10           # screen changed within the last 10 frames
```

Hashes pin exact pixels, so blessing is the step that says "this output is
correct": look at the PNG (`gc-cli run ... --screenshot x.png` or `--sheet`)
before blessing a changed hash.
