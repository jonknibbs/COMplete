# Two consoles in one desktop window: research

Status: in progress (branch `feature/local-link-play`). Follows `link-play-research.md`, whose
steps 1-4 are done: the in-process cable (`gc_host::link::cable`), `gc-cli link`, the network
link and lockstep.

Goal: play a link game on one PC without a second emulator: Tools > Link play gets a third
choice beside Host and Join, **Play both here**, which boots a second console joined to the
first by the in-process cable. Each player has their own screen and controller.

## 1. What can be reused

| Need | Exists | Where |
|---|---|---|
| Cable between two `Uart`s, with delay | yes | `gc_host::link::cable::Cable` |
| Running two consoles in slices with exchanges | yes, in the CLI only | `gc-cli/src/cmd/link.rs` `run_frame_linked`, `Console` |
| Same result as the network lockstep | yes, proven | link-play-research 5.2 |
| A frame that stops partway for the link | yes | `System::run_frame_linked` |
| A second OS window drawn by the app | yes | `ctx.show_viewport_immediate` (graphics viewer, memory viewer, colourizer) |
| Per-pad input | no: `Gamepads::buttons` merges every pad | `gamepad.rs:487` |
| Second battery RAM file | no: one file per app | `battery.rs` |

The CLI's two-console stepper is the core of the feature. It moves to `gc-host` (for
example `gc_host::link::pair::LinkedPair`, owning both `System`s' link timing and the
`Cable`) so the CLI and the desktop run the same code, as the project's "one way to do a
thing" rule asks. `gc-cli link`'s output must stay byte-identical after the move.

## 2. Speed

Measured on this PC, `gc-cli link --fixture fighters-megamix-mode --frames 1800 --delay-ms 6`
(no sheet), 30 s of game time:

| Slice (cycles) | Wall time | Speed |
|---|---|---|
| 512 | 6.4 s | 4.7x real time |
| 2048 | 5.3 s | 5.7x |
| 8192 | 5.1 s | 5.9x |

So the 512-cycle slice costs about 20% over running the two consoles unsliced, and the pair
runs comfortably at full speed with room for presentation, colour packs and fast-forward
(about 2x at most). In one process there is no network, so the cable delay can be as short as
one slice: the default can be 1 ms or less, well inside every game's tolerance (section 4.1
of the research; Fighters MegaMix needs 6 ms or less).

## 3. Design

### 3.1 Where it lives

- `gc_host::link::pair`: the stepper moved from the CLI. `LinkedPair::run_frame(&mut a, &mut b)`
  runs both to A's next vblank, exchanging every slice. B's frames end at their own vblank,
  out of phase with A (the CLI test `linked_frames_end_at_a_s_vblank_with_b_out_of_phase`
  already covers this).
- `gc-desktop/src/local_link.rs`: a `LocalLink` struct holding console B (its `System`, cart,
  battery, presenter, texture) and the `LinkedPair`. It is a new `Connection::Local` variant in
  `link_play_window.rs`, so `DesktopApp` gets **no new field**. `emulate_frame` already asks
  `link_play.run_frame(system)` first; for a local link that call steps both consoles.
- Closing Link play, or Host/Join, ends the local link and drops console B.

### 3.2 Console B

- **Cart**: the same cart as A by default (both slots, A's patches and A's colour pack), with
  a cart picker in the Link play window for games that need a different cart in B.
- **BIOS**: A's.
- **Battery RAM**: its own file beside A's (`battery-2.bin`), so the two never write over each
  other. The BIOS stores the owner's name there, which some games may show to the other player.
- **Boot**: like A, with the same auto-launch, so both reach the game's menu.
- **Patches and cheats**: A's built-in patches for the cart (Monopoly needs
  `monopoly/compete-menu` on both consoles). Cheats are A's only.

### 3.3 Screens

Side by side in the main window (chosen 2026-12-09): A on the left, B on the right, each
scaled to half the screen area with the same picture adjustment, filter and colour pack.
The screen layout code (`screen_frame.rs`, `presentation.rs`, `ui.rs`) learns to lay out two
screens; B gets its own texture and presenter, owned by `LocalLink`. Fullscreen shows both.
A second-window layout could be added later as an option.

### 3.4 Input

- **Selected screen**: clicking a screen selects it, and a thin outline marks it. The keyboard
  plays the selected console.
- **Controllers**: the first pad plays A and the second plays B. `Gamepads` gains a per-pad
  `buttons(pad, bindings)`; with one pad or none, things work as now. A split keyboard
  (two key sets) could come later.
- **Stylus**: the mouse touches whichever screen it is over.

### 3.5 Sound

There is one audio output. By default it plays A, with an option to play B or mix both
(averaging the two sample streams before they are queued).

### 3.6 What waits for later

- **Save states and rewind**: a state of A alone would break the link. For a first version,
  states and rewind are disabled while the local link is on. Later, a pair state could hold
  both machines and the cable's in-flight events. That would also make link fixtures possible
  in the desktop.
- **Debugger and tool windows**: these show A only.
- **A second-window layout** for B, as an option beside side by side.

## 4. Tests

- Moving the stepper: `gc-cli link` summaries (byte counts, frame CRCs) are unchanged for the
  runs in link-play-research 4.1/4.2.
- `gc-desktop/src/tests/link_play.rs`: a local link with a test cart that sends bytes; both
  consoles' end states equal `gc-cli link --delay-ms N` for the same input.
- Per-pad input: a unit test that pad 2's buttons reach B only.
- Battery: B's file is separate, and closing the link saves it.

## 5. Steps

1. Move the stepper into `gc_host::link::pair`; the CLI uses it with output unchanged.
2. Add `LocalLink`, with console B booting the same cart and drawn beside A. The keyboard
   plays the selected screen. Sound plays A only. States and rewind are off.
3. Give each controller its own console.
4. Add B's cart picker and the sound choice (A, B or mix).
5. Later: pair save states, and a side-by-side layout.

## 6. Decisions

1. B's screen: side by side in the main window (user, 2026-12-09).
2. Keyboard: plays the selected screen; split keyboard later if wanted.

## Alternative considered: a second desktop process

Tools > Link play could instead start a second `gc-desktop` and join it over localhost in
lockstep, which already works. It was rejected for these reasons:

- Both processes would read every controller, because gilrs sees every pad in each process.
- Both would write the same settings and battery files.
- Pausing, closing and crashes would have to be coordinated across processes.
- It saves little code, because the cable and stepper already exist in-process.
