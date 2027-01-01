# Sonic Jam ROM design, performance, and 60 Hz notes

These notes describe the supplied Game.com *Sonic Jam* cartridge as observed in
this emulator, with a focus on what limits its frame rate and what it would
take to present gameplay at 60 Hz. They are a reverse-engineered working model,
not recovered source code or a verified hardware specification. Addresses,
bank numbers, and bytes are hexadecimal unless otherwise stated. No ROM
modification is recommended here. For movement physics (speed, jump, and
gravity variables and a plan for a physics patch), see
[sonic-jam-physics-plan.md](sonic-jam-physics-plan.md). For the current
high-refresh and isolated-renderer investigation, see
[sonic-jam-performance-plan.md](sonic-jam-performance-plan.md). For optional
display-only colours, see the pack repository's `docs/sonic-jam-colour-plan.md`.

## Summary

- Gameplay is **CPU-bound, not frame-capped**. During a gameplay sample the CPU
  was halted for only 0.15% of cycles, no vblank (LCDC) interrupt was taken,
  and the display page is flipped by BIOS service `57` (kernel `05:5B60`,
  `xor LCDC,#40`) as soon as each game loop finishes. There is no vblank wait
  or timer cap to remove.
- The game loop costs about 0.41–0.73 million CPU cycles, i.e. 4–8 modeled
  vblanks. Holding Right, the page flipped 10.45 times per second; idle, 11.76
  times per second. A 60 Hz loop would have to fit in about 92,600 cycles,
  roughly one sixth of the current median.
- **Game logic advances once per loop.** With an emulated faster CPU, Sonic's
  position, the scroll, and a per-loop animation counter all advance faster in
  real time. Overclocking alone therefore makes the game run faster, not just
  smoother; at a locked 60 loops per second it would run about 5.7 times as
  fast as at the native clock.
- All drawing is done by DMA: 173–235 blits and 100–122 thousand pixels per
  loop (three to four full screens), including a full-screen clear and a
  background redrawn from 16×16 tiles every loop. These numbers use instant
  DMA, so real hardware is likely to be slower. With `--dma-timing` (2 cycles
  per pixel at the time, fitted to Batman and Robin; now 1.5) each loop would
  take roughly 200–245 thousand cycles longer, about 7–8 loops per second.
  Hardware recordings show about 7. At the current 1.0 cycle per pixel the
  emulator ran 9.9; see
  [hardware-reference-videos.md](hardware-reference-videos.md#follow-up-dma-cost-by-transfer-mode-2026-12-17-not-adopted).
- The Timer 1 interrupt, a PCM sample streamer, consumes about 12% of all
  cycles (~440 interrupts per loop). Suppressing it raised the flip rate by
  about 18%, far short of 60 Hz.
- An experimental, non-interpolated high-refresh movement patch now advances
  Sonic's hooked movement in machine-time fixed-point substeps, keeps logical
  velocity separate from displacement, and paces his animation. Opening-scene
  controls and tested spring arcs now approach the physics reference in both
  DMA modes. Scene animation clocks and the object dispatcher are paced at
  native cadence independently of drawing.
  It is not yet a verified full-game same-speed fix. See
  [the renderer investigation](sonic-jam-performance-plan.md) and
  [Paths to 60 Hz](#paths-to-60-hz).

## Identity and evidence

The findings apply to
`Sonic Jam (1998) (71-734).tgc` (not included; use your own dump).
`Sonic Jam (USA).tgc` is byte-for-byte identical.

| Property | Value |
|---|---|
| Size | 2,097,152 bytes |
| Header title / ID | `Sonic Jam` / `0432` |
| Header location in image | `040000` |
| Header entry bank / address | `20:4020` |
| Cartridge CRC32 | `8B4A63F9` |
| Cartridge SHA-256 | `72EC035F7225AD962639DBC07A9AD712D1E94A07C30EA7714FC5D772B3F06ABE` |
| Internal / external BIOS CRC32 | `A0CEC361` / `E235A589` |

The modeled CPU rate is 5,529,600 Hz, with approximately 59.732155 vblanks per
second (about 92,573 cycles per vblank). Refer to the
[hardware model](hardware.md) and [compatibility notes](mame-compat.md) for
emulator limitations. In particular, DMA has no modeled duration, sound is
incomplete, and nothing here establishes timing on physical hardware.

The measurements below that go beyond the CLI came from a temporary,
out-of-tree probe linked against `gc_core`. It stepped `System` directly,
recorded the MMU bank for every executed PC, watched writes to `LCDC` (`0030`),
logged DMA register blocks, and maintained a shadow call stack from decoded
call and return instructions to attribute cycles. The probe is not part of the
repository; the [reproduce script](#reproduce-the-checks) covers the
CLI-observable results.

## Addressing and observed dispatch

The 2 MiB image is mapped at cartridge bank `20` and up. For CPU windows
`4000`/`6000`, file offset = `(bank << 13) + (pc - window start)`. For example,
`20:4C13` is file offset `040C13` and `24:601E` is `04801E`. Use the CLI's
disassembler with an explicit base:

```text
gc-cli disasm "Sonic Jam (1998) (71-734).tgc" --offset 40C13 --base 4C13 --count 60
```

The header entry `20:4020` dispatches on `r2` with `dbnz r2`:

| `r2` | Observed static path |
|---|---|
| `01` | Restores bank `MMU3` from `$C6` and jumps through `@$0208`, a resume pointer. A helper at `402D` advances a script pointer in `$C4` and stores the next target in `$0208`, so the game appears to use a coroutine-style script runner. |
| `02` | Calls `57D1`, `5F47`, `5F36`, `42BF`, and conditionally `4123`. |
| `03` | Calls `4123`. |
| `FF` | Initialization at `406F`. |
| other | Returns `r0=3`. |

During gameplay, kernel code at `02:261C` calls the cartridge's per-loop work.
Cartridge BIOS service stubs use the usual
`pushw rr6; mov r7,#service; jmp 20F1` pattern. The ones that matter here are:

| Stub | Service | Role observed |
|---|---|---|
| `20:54E2` | `1D` | Called before each DMA blit by `20:4C13` and elsewhere; 105 calls per loop. |
| `20:5506` / `20:550C` | `28` / `29` | Selected by `25:602C` from `$94`, the current display page, at the start of each loop; presumably sets the draw page. |
| `20:55BD` | `57` | Page flip: kernel `05:5B60` toggles `LCDC` bit 6 and records the page in `$94` and `$0206`. It does not wait for vblank. |

### Per-loop call tree

Inclusive share of all cycles in a 600-frame sample while holding Right, from
the probe. Percentages include everything called, including interrupts that
arrived during the routine.

| Routine | Inclusive | Calls/loop | Notes |
|---|---:|---:|---|
| `K02:261C` | 99.4% | 1 | Kernel loop calling the cartridge. |
| `20:4CCA` → `25:6000` | 69.1% | 1 | Main gameplay frame routine. |
| `20:4C64` | 53.4% | 1 | Maps bank `24`; calls `601E`, `61E4`, `6494`, `6245`, `6525`, `6307`, `6B1C`, `66C6`, `6717`, `20:4F55`, and `20:4E0D`. |
| `24:601E` | 23.2% | 1 | Level-tile renderer. It walks the level layout, subtracts the camera word `$FA`, and blits 16×16 tiles. All 62 calls per loop to `20:4C13` come from here. |
| `20:54E2` (service `1D`) | 18.3% | 105 | Kernel work reached through the stub. |
| `23:64EA` | 17.2% | 1 | |
| `24:6245` | 13.6% | 1 | |
| `20:4C13` | 13.1% | 62 | DMA wrapper: calls service `1D`, programs `DMC`, halts until the DMA interrupt, and restores `IE0`/`IE1`. |
| Timer 1 interrupt (`1012`) | 12.4% | 440 | `20:5D68`: streams raw 8-bit PCM bytes to `SGDA` (one byte per sample, every other tick; `cartridge-survey.md` third pass). |
| `24:6494` | 10.8% | 1 | |
| `20:4C9A` | 8.9% | 1 | Calls `24:67D6` and conditionally `25:6E71`. |
| `20:4466` | 5.2% | 5 | |
| `20:4CB9` | 4.1% | 1 | Calls `24:6216`, `24:6657`, and `20:4FBD`. |
| `20:4D5A` | 4.1% | 1 | |

No routine dominates, so speeding up one helper cannot close a 5.7× gap.

### Selected RAM

| Address | Observation |
|---|---|
| `$94` | Current display page, written by the flip service. |
| `$027A` | Increments by one per game loop (one per page flip). |
| `$020E` | In-game seconds; advanced from `0A` to `14` over 600 vblanks. |
| `$FC`–`$FD` | Big-endian word that rises with Sonic's horizontal progress. |
| `$D0`–`$D1`, `$F8`–`$F9` | Words that trail `$FC`–`$FD`; camera candidates. |
| `$FA`–`$FB` | Subtracted by the tile renderer; a camera coordinate. |
| `$02C4` | High byte advances by a fixed amount per loop; animation or phase counter. |

These roles are inferred from value changes and a few instructions; treat
them as leads, not definitions.

## Repeatable input and screen checkpoints

All frame numbers count from power-on. The input sequence is: tap `(30, 40)` at
frame 1200 for 60 frames, then press A for 10 frames at frames 2150, 2450, and
2650. Each checkpoint below runs the same inputs up to that frame.

| Frame | Framebuffer CRC32 | Screen |
|---:|---|---|
| 1700 | `E5C9FB2B` | Legal and trademark text. |
| 2100 | `CCA72294` | Title screen, "GAMESTART". |
| 2400 | `D3E2CBA0` | "GAME SELECT" with the Sonic 3 card. |
| 2600 | `8F2952C7` | "CHARACTER SELECT" with Sonic. |
| 3100 | `090FAE73` | Gameplay; HUD shows score, time, rings, and lives. The state saved here (PC `6586`) is the gameplay sample used below. |
| 4000 | `1BFDFB84` | Gameplay, later in the same idle run. |

The frame-3100 checkpoint is not currently reproducible from the documented
inputs in this worktree: a fresh run produced framebuffer CRC `BBBE544C` at PC
`4C46`, rather than `090FAE73` at `6586`. The resulting screen is gameplay, but
the mismatch is unresolved; treat the listed checkpoint and its save state as
historical reference data until it is reconciled.

## Timing observations

### Native clock

| Measurement | Holding Right (probe) | Idle (CLI trace) |
|---|---:|---:|
| Interval | frames 3100–3700 | frames 3100–3700 |
| Page flips | 105 | 118 |
| Flips per second | 10.45 | 11.76 |
| Vblanks between flips | 4×12, 5×41, 6×20, 7×26, 8×5 | 5×107, 6×10 |
| Cycles between flips | 409,380 min / 501,989 median / 731,915 max | 470,253 mean |
| CPU halted | 0.15% | |
| Interrupts taken | Timer 1: 46,173; clock timer: 9; LCDC: 0 | |

Every page change came from kernel `05:5B60`. The framebuffer CRC changed on
exactly the 105 vblanks after a flip, so no frames are drawn between flips.

### DMA load

From the probe's capture of the DMA registers at each completed transfer, over
104 complete loops while holding Right:

- 173–235 blits per loop, moving 100,290–122,386 pixels per loop.
- Each loop begins with a full-screen clear (`DMC=83`, 160×200 in DMA
  coordinates), followed by background tiles of 16×16 from cartridge banks
  (`DMC=82`), then sprites.
- Most graphics are drawn twice: a colour pass with palette `E4` from bank *n*,
  and a pass with palette `00` from bank *n+1*. The second pass draws
  colour 0 wherever the companion image is non-zero, so colour 0 can be opaque
  in sprites.

Because the emulator's DMA takes no CPU time, these figures understate the real
cost of a loop if hardware DMA stalls the CPU. The real hardware may therefore
run below 10–12 flips per second. Comparing against a capture of the physical
console would resolve this.

### Emulated overclock

The probe emulated a faster CPU by executing extra `Cpu::step` calls for each
`System::step`. Timers, the PCM interrupt rate, audio, and vblank timing stayed
at real time. This approximates the decoupled clock that the
overclocking core now implements. All runs start from the frame-3100 state and
hold Right for 600 vblanks. Faster runs reach different parts of the level, so
the workloads diverge.

| CPU multiple | Flips/s | Vblank gaps between flips |
|---:|---:|---|
| 1× | 10.45 | 4–8 |
| 1× without Timer 1 (PCM off) | 12.34 | 4×34, 5×75, 6×14 |
| 2× | 24.29 | |
| 3× | 38.33 | |
| 5× | 65.61 | 0×64, 1×589, 2×5 |
| 6× | 80.54 | |
| 7× | 92.09 | 0×325, 1×599: every vblank had at least one flip |
| 8× | 105.63 | 0×461, 1×599 |
| 10× | 135.29 | 0×759, 1×599 |

A gap of 0 means two or more flips within one vblank, so only the last one
is displayed. The in-game seconds counter `$020E` advanced by 10 at 1×, 12 at
2× and 3×, and 13 at 6×, so it is mostly but not entirely tied to real time.

### Game speed depends on the loop rate

Sampled from the same frame-3100 state while holding Right:

| Run | `$FC`–`$FD` at frames 3120 / 3150 / 3180 / 3210 | `$02C4` high byte at frames 3120 / 3210 / 3330 |
|---|---|---|
| 1× | `0071` / `00A4` / `00EA` / `012D` | `B4` / `D4` / `F4` |
| 3× | `00BD` / `012E` / `01C4` / `0379` | `C4` / `24` (wrapped) / `BE` |

Sonic covers several times the distance at 3× in the same real time, and the
per-loop counter advances faster. Movement, scrolling, and animation are
applied per loop with fixed deltas and are not scaled by elapsed time.

## Paths to 60 Hz

| Approach | 60 Hz? | Game speed | Effort and risk |
|---|---|---|---|
| Remove a frame cap | No | — | No cap exists to remove. |
| Silence PCM (Timer 1) | No: about 12 flips/s | Unchanged per loop | Small patch or emulator option; loses sampled audio. |
| Emulator overclock only | Unlocked: 60+ flips/s at high multipliers | Too fast | Timers and display remain real-time, but game state advances once per loop. |
| Fixed pacing at five vblanks per loop | No: 11.95 Hz, steady | About 1.14× the holding-Right average | Modest overclock plus pacing; steadier cadence, no additional motion samples. |
| High-refresh machine-time movement substeps (prototype) | 60+ flips/s in opening samples; scene-dependent | Sonic's short ground/animation samples and spring arcs approach the physics reference in both DMA modes; full-game differences remain | Keeps velocity separate from displacement, paces player/scene animation clocks and object updates, and preserves native spring forces without interpolation. Full-game timing and level compatibility still need validation. |
| Isolated renderer replay, no interpolation | Not by itself: repeats the same state | Native | Replaying draw passes separately does not create intermediate motion. The renderer work supports a future split, but is not itself a smoothness fix; see [sonic-jam-performance-plan.md](sonic-jam-performance-plan.md). |

The current next step is to extend the substep experiment beyond Sonic's
movement hooks. Validate timer, object, animation, collision, and transition
behavior across longer runs and more scenes before treating it as speed
preserving. Do not enable whole-game overclock by default.

## Reproduce the checks

Run from the `emulator` directory. The script verifies the ROM's SHA-256,
checks the screen checkpoints, saves the gameplay state in a unique temporary
directory, traces `LCDC` writes from that state, and leaves the original image
untouched. The BIOS directory must contain the two BIOS revisions listed above;
`bios` prints the selected CRCs. Build a release CLI first if needed.

```powershell
$ErrorActionPreference = 'Stop'
$romDir = (Resolve-Path '..\Roms').Path
$cart = Join-Path $romDir 'Sonic Jam (1998) (71-734).tgc'
$expected = '72EC035F7225AD962639DBC07A9AD712D1E94A07C30EA7714FC5D772B3F06ABE'
if ((Get-FileHash -LiteralPath $cart -Algorithm SHA256).Hash -ne $expected) {
    throw 'Cartridge SHA-256 does not match the analyzed revision.'
}
$cli = '.\target\release\gc-cli.exe'
& $cli --roms $romDir bios
if ($LASTEXITCODE -ne 0) { throw 'BIOS selection failed.' }
$dir = Join-Path $env:TEMP ('sonic-analysis-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$game = Join-Path $dir 'game.gcs'
$inputs = @(
    @{ Frame = 1200; Args = @('--tap', '1200:30:40:60') },
    @{ Frame = 2150; Args = @('--press', '2150:a:10') },
    @{ Frame = 2450; Args = @('--press', '2450:a:10') },
    @{ Frame = 2650; Args = @('--press', '2650:a:10') }
)

foreach ($check in @(
    @{ Frames = 1700; Crc = 'E5C9FB2B' }, @{ Frames = 2100; Crc = 'CCA72294' },
    @{ Frames = 2400; Crc = 'D3E2CBA0' }, @{ Frames = 2600; Crc = '8F2952C7' },
    @{ Frames = 3100; Crc = '090FAE73' }, @{ Frames = 4000; Crc = '1BFDFB84' }
)) {
    $n = $check.Frames
    $runArgs = @('--roms', $romDir, 'run', '--cart', $cart, '--frames', $n)
    foreach ($i in $inputs) { if ($i.Frame -lt $n) { $runArgs += $i.Args } }
    if ($n -eq 3100) { $runArgs += @('--save-state', $game) }
    $out = & $cli @runArgs
    if ($LASTEXITCODE -ne 0) { throw "Run to frame $n failed." }
    $crc = ($out | Select-String 'framebuffer crc32 ([0-9A-F]{8})').Matches[0].Groups[1].Value
    if ($crc -ne $check.Crc) { throw "Frame ${n}: CRC $crc, expected $($check.Crc)" }
    'frame {0}: {1} ok' -f $n, $crc
}

$log = Join-Path $dir 'game-lcdc.log'
& $cli --roms $romDir trace --cart $cart --load-state $game `
    --steps 20000000 --until-write 30 --log-writes --out $log
if ($LASTEXITCODE -ne 0) { throw 'Trace failed.' }
$writes = @(foreach ($line in (Get-Content -LiteralPath $log)) {
    if ($line -match '^\s*(\d+)\s+frame\s+(\d+)\s+pc\s+5B60\s+\[0030\]\s+<-\s+(F0|B0)') {
        [pscustomobject]@{ Cycle = [long]$Matches[1]; Frame = [int]$Matches[2] }
    }
})
if ($writes.Count -eq 0 -or $writes[-1].Frame -lt 3700) {
    throw 'Trace did not reach frame 3700.'
}
$hits = @($writes | Where-Object { $_.Frame -ge 3100 -and $_.Frame -lt 3700 })
$gaps = @(for ($i = 1; $i -lt $hits.Count; $i++) { $hits[$i].Cycle - $hits[$i - 1].Cycle })
$mean = ($gaps | Measure-Object -Average).Average
$vblanks = @(for ($i = 1; $i -lt $hits.Count; $i++) { $hits[$i].Frame - $hits[$i - 1].Frame }) |
    Group-Object | Sort-Object { [int]$_.Name } | ForEach-Object { "$($_.Name)x$($_.Count)" }
'idle gameplay: {0} flips, {1:N0} cycles/gap, {2:N3}/s, vblank gaps {3}' -f `
    $hits.Count, $mean, (5529600 / $mean), ($vblanks -join ' ')
Write-Host "States and logs: $dir"
```

Expected final line: `idle gameplay: 118 flips, 470,253 cycles/gap,
11.759/s, vblank gaps 5x107 6x10`. The trace has no button input, so it
measures idle gameplay; the holding-Right, profiling, DMA, and overclock
figures above need the probe described earlier. The CLI log shows the
unqualified PC `5B60`; that it is kernel bank `05` comes from the probe.

## Patching status and remaining work

- No frame cap exists, so there is no single constant to patch for 60 Hz.
- Not yet done: comparing these rates with a capture of the physical console;
  modeling DMA duration; mapping the object table; separating logic from
  rendering in `25:6000`; and checking the other selectable games and
  characters. Only the Sonic 3 path with Sonic was tested.

## Cheat

Lives are at `0210` (`03` at the start). The built-in cheat
`sonic-jam/infinite-lives` freezes it; scenario
`tests/scenarios/sonic-jam-infinite-lives.toml` waits out the 10-minute limit
in Sonic 3 level 1 and keeps three lives. See [cheats.md](cheats.md).
