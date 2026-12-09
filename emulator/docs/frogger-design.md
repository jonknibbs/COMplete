# Frogger ROM timing notes and the vblank gate

These notes describe the supplied Game.com *Frogger* cartridge as observed in
this emulator. They are a reverse-engineered working model. Addresses, banks
and bytes are hexadecimal. The only ROM modification described is the
optional, experimental `frogger/vblank-gate` patch.

## Identity

| Property | Value |
|---|---|
| File | `Frogger (1999) (71-756).tgc` |
| Size | 1,048,576 bytes |
| Header title / ID | `froggmega` / `1A18` |
| Header location / entry | `040000` / `20:402F` |
| Cartridge CRC32 | `10E4C5CD` |

The cartridge is 1 MiB, so for a cartridge bank `file_offset =
((MMU << 13) & 0xFFFFF) + (CPU_address - window_start)`. In gameplay the main
loop runs from `MMU3 = 23` (window `6000`), file offset `046000`.

## Main loop

```text
23:6019: call $4108      ; per-pass work
         call $6D2A      ; state check: mi -> 603D, nz -> 6034 (death, level end, ...)
         call $6AA6
         call $6C0A
         call $7271
         call $75BA
23:602F: call $4553      ; if $036D == 0, kernel function 57: xor LCDC,#$40 (page flip)
23:6032: br $6019
```

Nothing in the loop waits for vblank or for a timer. Each pass is one game
update (object movement, the time bar) followed by a page flip, so game speed
is set entirely by CPU and DMA cost. Measured in level 1 with the frog idle,
over 600 vblanks:

| Setup | Flips | Notes |
|---|---|---|
| 1×, instant DMA | 968 | about 1.6 updates per vblank; the game plays ~1.6× fast |
| 1×, DMA timing | 580 | about 58/s, but uneven: some vblanks get two updates, others none |
| 4×, instant DMA | — | the time bar runs out about 4.6× sooner than at 1× |

The time bar confirms one update per flip: with instant DMA it ran out after
about 800 vblanks ungated and about 1260 gated (ratio 1.58, against a flip
ratio of 1.61).

The game never enables the LCDC (vblank) interrupt in gameplay (`IE0 = 00`
outside its DMA waits, which enable only bit 7 and clear only `IR0.7`), so the
LCDC request bit `IR0.0` stays latched at every vblank and nothing else
clears it. This is the same situation as Batman and Robin.

## The `frogger/vblank-gate` patch

Two edits:

| File offset | CPU address | Original | Patched |
|---|---|---|---|
| `04602F` | `23:602F` | `49 45 53` `call $4553` | `49 7F 00` `call $7F00` |
| `047F00` | `23:7F00` | `FF` × 8 (padding) | stub below |

```text
7F00: 80 12 FD   bbc IR0,#0,$7F00   ; wait for the latched vblank request
7F03: A0 12      bclr IR0,#0
7F05: 98 45 53   jmp $4553          ; the original flip call
```

Bank `23` ends in 927 bytes of `FF` padding from `7C61`; the stub uses
`7F00-7F07`. Only the gameplay loop's flip goes through the stub; menus and
the between-life screens are unchanged.

The wait sits just before the flip, so each update is shown starting at a
vblank. If an update takes longer than a vblank, the bit is already set and
the loop continues at once, so a slow pass costs one vblank rather than two.

### Speed

With the gate there is at most one update per vblank (59.7/s):

| Setup, gated | Flips / 600 vblanks |
|---|---|
| 1×, instant DMA | 600 |
| 1×, DMA timing | 586 (14 passes overran a vblank) |
| 1.25×, DMA timing | 600 |
| 1.5×, DMA timing | 600 |

The patch sets `overclock: Some(150)`, so the CPU runs at 1.5× while it is
enabled (the desktop speed slider is locked, as with Sonic Jam high refresh),
leaving headroom for busier levels than the one measured. Vblank, timers and
sound stay at real time.

Because stock speed with DMA timing is already about 58 updates per second,
the gated game plays at essentially the same speed (about 3% faster) but
evenly, one update per displayed frame. With instant DMA the gate instead
slows the game from about 97 to 60 updates per second. There is no hardware
recording of Frogger yet to confirm the real console's rate.

The scenario `tests/scenarios/frogger-vblank-gate.toml` (fixture
`frogger-gate-play`) covers the frog hopping, scoring and being hit under the
patch.

## Cheat

Lives are at `020B` (`03` at the start). The built-in cheat
`frogger/infinite-lives` freezes it; scenario
`tests/scenarios/frogger-infinite-lives.toml` covers it. See
[cheats.md](cheats.md).
