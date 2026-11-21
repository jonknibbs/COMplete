# Batman and Robin ROM design and timing notes

These notes describe the supplied Game.com *Batman and Robin* cartridge as
observed in this emulator. They are a reverse-engineered working model, not
recovered source code or a verified hardware specification. Addresses, bank
numbers, and bytes are hexadecimal unless otherwise stated. Gameplay and patch
analysis remain incomplete; no ROM modification is recommended here.

## Summary

- The BIOS header points to cartridge bank `20`, CPU address `402F`. In a
  traced boot, the entry was reached with `r2=3` and then `r2=0`; static
  disassembly also shows an `r2=1` path. The default path returns zero.
- In the tested sequence, A opens the title menu, A selects Start, A selects
  the initial hero, and a touch at `(82, 135)` selects Start on the equipment
  screen. Holding Right in gameplay changed the displayed scene.
- During one idle gameplay sample, the LCD display-page bit changed 117 times
  in 300 modeled vblanks, approximately 23.3 changes per second between the
  first and last observed changes. This is not a measurement of simulation
  updates, unique animation frames, or physical LCD refresh.
- Two BIOS service wrappers were the last cartridge instructions before those
  sampled gameplay page changes. The main cartridge path also polls input and
  checks timer state, but no particular wait has yet been proven to be a safe
  frame-rate patch.

## Identity and evidence

The findings apply to
[`Batman and Robin (1997) (71-709).tgc`](<../../Roms/Batman and Robin (1997) (71-709).tgc>).

| Property | Value |
|---|---|
| Size | 2,097,152 bytes |
| Header title / ID | `Batman` / `0A31` |
| Header location in image | `040000` |
| Header entry bank / address | `20:402F` |
| Cartridge CRC32 | `B336E530` |
| Cartridge SHA-256 | `30B889C30EDE7F5994D96CF6A4CCCBB5BC2B78864758F0A3ED5147555C768C47` |
| Internal / external BIOS CRC32 | `A0CEC361` / `E235A589` |

The header parser labels its entry fields tentative, but this particular entry
was independently observed in a bank-qualified trace. The modeled CPU rate is
5,529,600 Hz, with approximately 59.732155 vblanks per second. Refer to the
[hardware model](hardware.md) and [compatibility notes](mame-compat.md) for
emulator limitations. In particular, sound is incomplete and the touch-grid
mapping is tentative; neither timing nor compatibility with physical
hardware is established by these observations.

## Addressing and observed dispatch

This image is the full 2 MiB cartridge size, so in the modeled cartridge
window its normalized offset is also its original file offset:

```text
file_offset = (MMU_value << 13) + (CPU_address - window_start)
```

For example, `MMU2=20`, CPU `402F` is file offset `04002F`, and
`MMU3=2A`, CPU `6000` is offset `054000`. This calculation applies only
when the bank actually maps this cartridge in the relevant window. BIOS
banks, the selected cartridge slot, and instructions spanning windows must be
handled separately. Do not copy this formula unchanged to the 1.75 MiB images:
their loader placement differs.

The initial BIOS-menu probe held the Cartridge icon from frame 1200 through
1259. A temporary `gc-core` probe recorded the mapping before each instruction
and excluded steps that took an interrupt before executing the instruction:

| Frame | Entry | `r2` |
|---:|---|---:|
| 1258 | `20:402F` | `03` |
| 1552 | `20:402F` | `00` |

Those frame numbers describe one boot and input sequence, not guaranteed
deadlines. The entry compares `r2` with zero, one, and two:

```text
20:402F entry
  r2=0 -> 20:406D
  r2=1 -> 20:40CF
  r2=2 -> 20:4042
  otherwise -> return r0=0
```

Static disassembly establishes the branches; it does not by itself establish
the meaning of every mode. In the scripted menu-to-game run, `20:40CF` was
repeatedly executed, but no further `20:402F` entry was observed between
frames 1800 and 3700. The game therefore must not be described as necessarily
re-entering the header entry on every loop iteration.

### Selected routines and state

These addresses use `MMU2=20` unless the table specifies another window.
Interpretations are limited to what was observed in the tested run or read
directly from the disassembly.

| Location | Original file offset | Observation |
|---|---:|---|
| `20:402F` | `04002F` | `r2`-based entry dispatch |
| `20:406D` | `04006D` | Mode-zero initialization path; configures banks and calls BIOS wrappers |
| `20:40CF` | `0400CF` | Repeated path in the tested title/menu/game sequence; calls `2A:6000` with `MMU3=2A` |
| `20:411B` | `04011B` | Selects banks and an indirect target using state and lookup data |
| `20:4143` | `040143` | Reads input and updates bit fields at `C2` and `C3` |
| `20:41F7` | `0401F7` | Checks a three-byte-indexed entry beginning at `0150`; on one path invokes timer service `31` and updates several counters/flags |
| `20:4B76` | `040B76` | Compares values at `02B0`, `02B8`, and `02BA` against fields addressed by `rr10`; returns carry according to the comparisons |
| `20:5073` | `041073` | BIOS input-service wrapper, service `2F` |
| `20:507F` | `04107F` | BIOS timer-service wrapper, service `31` |
| `20:5132` / `20:5139` | `041132` / `041139` | BIOS service `54` / `55` wrappers |
| `20:58F6` | `0418F6` | Decrement-and-branch loop using `rr0`; seen during the sampled title interval |
| `2A:6000` | `054000` | Called from `20:40D9` after setting `MMU3=2A`; branches on state flags |
| `2A:6628` | `054628` | Secondary `r2` dispatcher, reached from the cartridge's `20:40C7` path |

The `20:4B76` comparisons resemble bounds tests, but the roles of the
coordinates and objects have not been independently verified. Similarly,
individual bits in `C2`, `C3`, `C0`, and `D0` should not yet be treated as a
complete gameplay-state map. The busy loop at `20:58F6` is not established as
the gameplay frame limiter; its nearby code also accesses sound registers.

## Repeatable input and screen checkpoints

Starting from cold boot, use these inputs:

1. Hold the BIOS Cartridge icon at `(30, 40)` for frames 1200-1259.
2. Hold A for frames 2100-2159, 2800-2859, and 3000-3059.
3. Hold the stylus at `(82, 135)` for frames 3300-3359.

Frame numbers are relative to the cold start. In the observed sequence, the
first A opens the animated title's menu, the second selects Start, the third
selects the initial hero, and the touch activates Start on the equipment
screen. Different emulator or BIOS behavior could require different timing.

| Frame | Observed screen / checkpoint | Framebuffer CRC32 |
|---:|---|---|
| 1600 | Batman and Robin logo | `EFE1EEF8` |
| 2000 | Animated bat signal / title background | `EF5D5D2B` |
| 2100 | Title background, just before first A | `BC89259F` |
| 2700 | Start / Options / Exit menu | `E34D539D` |
| 2900 | Hero-selection screen | `7EDB58F6` |
| 3200 | Equipment / Start screen | `8BEEDFB0` |
| 3500 | Transition, blank light screen | `DAE893CB` |
| 3700 | First gameplay scene | `8F5541BD` |
| 3800 | First gameplay scene | `8EBEDB38` |
| 4000 | Gameplay, no further input | `D157EBEB` |

As a control experiment, holding Right for frames 3800-3919 changes the
frame-4000 framebuffer CRC to `AA4C7D15`; the character is visibly displaced
in the captured scene. This is a useful input regression, not a complete
control or gameplay test.

## Page and loop timing observations

Using the above cold-boot sequence, two separate save states were made: title
at frame 1800 and gameplay at frame 3700. With no further input, the probe
counted changes to LCDC bit `40`, and compared framebuffer CRCs at each
vblank. Each interval is start-inclusive, end-exclusive.

| Interval | Page-bit changes | Mean gap, CPU cycles | Rate between first and last | Vblanks with changed framebuffer CRC |
|---|---:|---:|---:|---:|
| Title, frames 1800-2099 | 6 | 3,509,027 | 1.576/s | 6 |
| Gameplay, frames 3700-3999 | 117 | 237,153 | 23.317/s | 98 |

In the gameplay sample, the smallest and largest gaps between consecutive
changes were 199,440 and 289,911 modeled cycles. There were 99 distinct
framebuffer CRC values including the starting framebuffer; CRC collisions
are possible, and different CRCs are not necessarily different simulation
states. The title result is based on only six changes and is especially
scenario-dependent. A page selection, a presented image, a gameplay update,
and physical LCD refresh are different quantities.

In the 300-frame gameplay sample, the instrumented pre-instruction trace
counted 2,301 executions each of `20:40CF`, `20:4143`, and `20:41F7`.
These counts exclude steps where an interrupt was taken before instruction
execution. They indicate frequent execution of those paths, not 2,301 game
updates. `20:4B76` was reached 28,344 times in the same window, so the
comparison routine is worth profiling, but the count alone does not establish
whether it is a bottleneck.

Every sampled gameplay page change was written by kernel bank `02` at CPU
`2AE3` or `2AEA`. The most recent cartridge instruction before each was the
`jmp 20F1` at `20:5136` or `20:513D`, respectively; the associated wrappers
select BIOS service `54` or `55`. This is evidence for the observed call path,
not proof that these are the only paths that can change pages in other modes.
The existing CLI write log does not include bank mappings, so the kernel
mapping and preceding cartridge instructions were checked separately with
the probe.

## Reproduce the checks

Run from the `emulator` directory. The script verifies the ROM's SHA-256,
creates new states and logs in a unique temporary directory, and leaves the
original image untouched. The BIOS directory must contain the two BIOS
revisions listed above; `bios` prints the selected CRCs. Build a release CLI
first if needed.

```powershell
$ErrorActionPreference = 'Stop'
$romDir = (Resolve-Path '..\Roms').Path
$cart = Join-Path $romDir 'Batman and Robin (1997) (71-709).tgc'
$expected = '30B889C30EDE7F5994D96CF6A4CCCBB5BC2B78864758F0A3ED5147555C768C47'
if ((Get-FileHash -LiteralPath $cart -Algorithm SHA256).Hash -ne $expected) {
    throw 'Cartridge SHA-256 does not match the analyzed revision.'
}
$cli = '.\target\release\gc-cli.exe'
& $cli --roms $romDir bios
if ($LASTEXITCODE -ne 0) { throw 'BIOS selection failed.' }
$dir = Join-Path $env:TEMP ('batman-analysis-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$title = Join-Path $dir 'title.gcs'
$game = Join-Path $dir 'game.gcs'

& $cli --roms $romDir run --cart $cart --frames 1800 `
    --tap 1200:30:40:60 --save-state $title
if ($LASTEXITCODE -ne 0) { throw 'Title state creation failed.' }
& $cli --roms $romDir run --cart $cart --frames 3700 `
    --tap 1200:30:40:60 --press 2100:a:60 --press 2800:a:60 `
    --press 3000:a:60 --tap 3300:82:135:60 --save-state $game
if ($LASTEXITCODE -ne 0) { throw 'Gameplay state creation failed.' }

foreach ($test in @(
    @{ Name = 'title'; State = $title; Start = 1800; End = 2100 },
    @{ Name = 'game'; State = $game; Start = 3700; End = 4000 }
)) {
    $log = Join-Path $dir ($test.Name + '-lcdc.log')
    & $cli --roms $romDir trace --cart $cart --load-state $test.State `
        --steps 10000000 --until-write 30 --log-writes --out $log
    if ($LASTEXITCODE -ne 0) { throw "Trace failed: $($test.Name)" }
    $writes = @(foreach ($line in (Get-Content -LiteralPath $log)) {
        if ($line -match '^\s*(\d+)\s+frame\s+(\d+)\s+pc\s+(2AE3|2AEA)\s+\[0030\]\s+<-\s+(F0|B0)') {
            [pscustomobject]@{
                Cycle = [long]$Matches[1]; Frame = [int]$Matches[2]
                Value = $Matches[4]
            }
        }
    })
    if ($writes.Count -eq 0 -or $writes[-1].Frame -lt $test.End) {
        throw "Trace did not demonstrate coverage beyond frame $($test.End)."
    }
    $hits = @($writes | Where-Object {
        $_.Frame -ge $test.Start -and $_.Frame -lt $test.End
    })
    if ($hits.Count -lt 2) { throw "Too few page writes: $($test.Name)" }
    $gaps = @(for ($i = 1; $i -lt $hits.Count; $i++) {
        if ($hits[$i].Value -eq $hits[$i - 1].Value) {
            throw "Page writes did not alternate: $($test.Name)"
        }
        $hits[$i].Cycle - $hits[$i - 1].Cycle
    })
    $mean = ($gaps | Measure-Object -Average).Average
    '{0}: {1} writes, {2:N0} cycles/gap, {3:N3}/s' -f `
        $test.Name, $hits.Count, $mean, (5529600 / $mean)
}
Write-Host "States and logs: $dir"
```

The trace command runs a fixed number of instructions, not a fixed number of
frames. Its `--log-writes` mode ignores the normal trace frame filters, so the
script explicitly filters by frame and checks that the log extends beyond the
measurement interval. The bank-unqualified CLI PCs alone cannot establish
which kernel or cartridge bank executed.

## Patching status and remaining work

No patch has been validated for this game. Before proposing one, trace the
timers and state transitions that actually govern gameplay updates, profile
rendering and DMA separately from page selection, and test active movement,
combat, scrolling, pause, transitions, and multiple scenes. A shorter wait
could accelerate gameplay rather than add intermediate frames; patches must
be verified against the exact ROM hash and tested for sound and hardware
compatibility. Never apply the Lights Out patch offsets to this image.
