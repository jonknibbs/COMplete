# Demo: an open BIOS and a demo cart

With these files the emulator runs without the console's BIOS dumps. A fresh
clone can boot something, and `gc-cli check` always has a scenario to run
([`open-bios-demo`](../tests/scenarios/open-bios-demo.toml)).

| File | What |
|---|---|
| `open-internal.bin` | The open BIOS's 4 KiB internal ROM |
| `open-kernel.bin` | The open BIOS's 256 KiB kernel |
| `SHA256SUMS` | The two images' checksums, as the release publishes them |
| `THIRD-PARTY-NOTICES` | The notices for the BIOS's start-up voice |
| `carts/demo.tgc` | The homebrew studio's demo project (`examples/demo`): a room with a hero to walk around and an old man to talk to |

The cart is kept in `carts/`, so `--roms demo` holds only the BIOS images.

The BIOS is the [COMplete open BIOS](https://github.com/jonknibbs/COMplete-open-bios),
release v1.3.1. It is a clean-room replacement for the console's BIOS, MIT-licensed
like the rest of this repository, with no Tiger code, art or sound. It does what the
console's BIOS does: the start-up, a menu for both slots, the services carts call,
saved games and settings, and some built-in apps. So it runs commercial cartridges
as well as homebrew, though for exact behaviour you still want your own dumps. Its
start-up voice was synthesised with Flite from CMU's ARCTIC recordings (see
`THIRD-PARTY-NOTICES`). The demo cart comes from the COMplete homebrew studio (the
Game.com development tooling), also MIT-licensed.

At power-on the BIOS checks battery RAM (blank in the emulator, so it formats it
without asking) and plays its start-up. Its menu is up by frame 300. **A** (or a
tap on the cart's picture) starts the cart: its start screen shows, and the game
draws its first frame about 300 frames after the press.

## Running it

```sh
cargo run -p gc-cli -- --roms demo run --cart demo/carts/demo.tgc --frames 1100 --press 300:a:8 --press 900:right:60 --sheet demo.png --every 100
```

In the desktop app, choose **File → BIOS → Load BIOS…** and pick
`open-internal.bin`, then `open-kernel.bin`. Then open `carts/demo.tgc`.

## Updating

The BIOS images come only from the BIOS's GitHub releases, never from a local build:

```sh
gh release download vX.Y.Z -R jonknibbs/COMplete-open-bios -D demo --clobber -p open-internal.bin -p open-kernel.bin -p SHA256SUMS -p THIRD-PARTY-NOTICES
(cd demo && sha256sum -c SHA256SUMS)
```

The demo cart, from the studio's repository:

```sh
gcs studio build examples/demo    # writes examples/demo/build/demo.tgc
```

Then view a contact sheet and re-bless the scenario
(`gc-cli check open-bios-demo --bless`), and remake the main README's contact
sheet and GIF if they changed (`docs/screenshots/README.md`). `demo.tgc` was
built from studio commit `d82d900`.
