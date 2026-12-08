# Demo: an open BIOS and a demo cart

With these files the emulator runs a real cartridge without the console's BIOS
dumps. A fresh clone can boot something, and `gc-cli check` always has a
scenario to run ([`open-bios-demo`](../tests/scenarios/open-bios-demo.toml)).

| File | What |
|---|---|
| `open-internal.bin` | The open BIOS's 4 KiB internal ROM |
| `open-kernel.bin` | The open BIOS's 256 KiB kernel |
| `carts/demo.tgc` | The homebrew studio's demo project (`examples/demo`): a room with a hero to walk around and an old man to talk to |

The cart is kept in `carts/`, so `--roms demo` holds only the BIOS images.

Both come from the COMplete homebrew studio (the Game.com development tooling)
and are MIT-licensed like the rest of this repository. The open BIOS is a small
clean-room BIOS. It was written from the cart interface documented in
[`docs/bios-map.md`](../docs/bios-map.md) and contains no Tiger code or data.
It boots straight into the cart in slot 1. It has no menu and no built-in apps,
so it runs studio games and carts written to the same contract, not commercial
cartridges. For those, use your own dumps.

## Running it

```sh
cargo run -p gc-cli -- --roms demo run --cart demo/carts/demo.tgc --frames 600 --press 200:right:60 --sheet demo.png --every 75
```

In the desktop app, choose **File → BIOS → Load BIOS…** and pick
`open-internal.bin`, then `open-kernel.bin`. Then open `carts/demo.tgc`.

## Rebuilding

From the studio's repository:

```sh
gcs bios out/bios                 # writes open-internal.bin and open-kernel.bin
gcs studio build examples/demo    # writes examples/demo/build/demo.tgc
```

Copy them here and re-bless the scenario
(`gc-cli check open-bios-demo --bless`, after viewing a contact sheet).
These copies were built from studio commit `d82d900`.
