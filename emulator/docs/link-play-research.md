# Link play between machines: research

Status: research (branch `research/link-play`). Steps 1 (the handshake lines, section 3),
2 (two linked consoles, `gc-cli link`, results in section 4.1), 3 (link play over the
network, protocol in section 5.1) and 4 (lockstep, section 5.2) are implemented. Step 5 (a
hardware adapter, section 5.3) has its logic written and tested against the emulator; the
board firmware is parked (2026-12-09) as a future nice-to-have, and emulator-to-emulator
link play is the goal for now. For play over the internet, option D (both consoles on both
machines, inputs over the network) is proposed and parked: it needs no game patches.
Link play for more than two consoles, over a ring of cables, is for homebrew (section 7,
plan item 50): the emulator models the ring, and a homebrew ring demo plays on up to four
consoles.

Goal: two-player Compete.com games between two machines: emulator to emulator, over a
network, and ideally real console to real console (or real console to emulator) through
a small adapter on the link port.

## 1. What the hardware does

**The cable.** Compete.com is a plain crossover serial cable between the two link ports.
Per the Analogue Pocket core (`src/fpga/pocket/pocket_link.sv`, which has Mortal Kombat
Trilogy two-player confirmed on hardware):

| Console A | Console B | Upstream name |
|---|---|---|
| TXD | RXD | data |
| RXD | TXD | data |
| P3.0 (out) | P3.2 (in) | DTR → CTS |
| P3.1 (out) | P3.3 (in) | RTS → DSR |

With no cable, RXD, CTS and DSR read high. MKT's handshake after the opponent search depends
on these two line pairings, so they have to be carried, not just the bytes.

**The UART.** It is the SM8521 UART (`gc-core/src/uart.rs`): 8 data bits, optional parity, 1 or 2
stop bits, clocked by timer 0. Every Compete.com game sets it up through the BIOS:

| Service | Kernel | What it does |
|---|---|---|
| 3C | `3CC7` → `4792` | Init: baud from the 8-entry table at `47BE` (TM0D + prescaler), `URTC` from r0 bits 3-5 |
| 3D | `3CFA` | Open the rings: RX `$A0/$A2`, TX `$AE/$011E`, buffers at `0180+`, UART interrupt on |
| 3E | `3D04` | Reset the TX ring |
| 3F | `3CD2` | Queue a byte to send |
| 40 | `3CF0` | Take a received byte; **carry set if none** (never blocks) |
| 41 | `3D76` | Write P3 bits 0-1 (DTR, RTS) from r0 |
| 42 | `3D83` | Read P3 bits 2-3 (CTS, DSR) into r0 |

The UART interrupt handler (`3D0E`) fills and drains the rings and posts event `A5` to the
game on a parity, framing or overrun error. The fastest BIOS rate (the one MKT and Joust
use) gives a 44.8 µs bit, about 22 kbaud, so roughly 0.45 ms per byte; the table's first
entry, which Jeopardy! uses, is about 9600 baud (10417). These rates are twice the Pocket
core's (section 4.4). All timing above the byte level (timeouts,
retries, how often each side talks) is the game's own code, polling service 40.

## 2. Which carts link

Found by scanning for the BIOS UART stubs and link strings in every cart:

| Cart | Evidence | Kind of game |
|---|---|---|
| Fighters MegaMix | "1P VS 2P", "wait for player 2", "connection error" | real-time fighter |
| Mortal Kombat Trilogy | Uses services 3C-42; confirmed linking on Pocket | real-time fighter |
| Williams Arcade Classics | "Awaiting player 1's", "Lost connection", "compete.com cable required" | real-time arcade |
| Jeopardy! | "COMPETE.COM CABLE NEEDED" | turn-based quiz (buzzer) |
| Monopoly | "COMPETE.COM CABLE REQUIRED", "CONNECTION SUCCESSFUL" | turn-based |
| Scrabble | "LINK DISCONNECTED", "LINKAGE ERROR" | turn-based |

Game.com Internet (modem) and Tiger Web Link (PC) also use the port, but they are not
console-to-console and already have host peers.

A fan site reports that Pocket Pro units are unreliable at two-player link play except with
Williams Arcade Classics. That suggests some games are sensitive to timing on the cable;
section 4 explains why that matters.

## 3. What the emulator has today

- The UART is modelled per byte: `Uart::send_to_console` queues bytes from the host and
  `take_sent` collects what the console sent. `LinkPeer`/`LinkPort` in `gc-host::link` drive
  it between frames (modem, Web Link PC).
- **The handshake lines** (done, step 1): `Uart::handshake()` gives the console's DTR/RTS
  (P3.0/P3.1, from P3 and P3C) and `Uart::set_far_handshake()` sets the far end's, which the
  console reads on P3.2/P3.3, high with no cable. Before this, P3 read back the latch (0
  after the BIOS writes `73`). The modem peer now holds both lines low; with no modem the
  Internet cart shows "modem no response" (scenario `internet-no-modem`). BIOS Solitaire's
  deal changed with it (it sums on-chip RAM, P3 included, for its seed).
- Peers run once per frame, so a byte the console sends reaches a peer up to one frame
  (16.7 ms) late. That is fine for the modem and Web Link. Two consoles and the network
  peer need it finer, so they run the frame with `System::run_frame_linked`, which
  stops wherever the link asks (sections 4 and 5).

## 4. The core problem: latency

The Pocket core carries the raw line levels over the cable with about 11-27 µs of delay,
well inside half a bit. Over a network the delay is 1-100 ms, a hundred to a thousand bits.
So tunnelling line levels across a network cannot work. What can be carried is **events**:
"a byte arrived", "DTR went high". Whether a game survives that depends on its protocol:

- **Turn-based games** (Monopoly, Scrabble, Jeopardy!) probably exchange a few bytes per
  move and wait with long or no timeouts. These are the most likely to work over the
  internet as they are, on both emulators and real hardware.
- **Real-time games** (MKT, Fighters MegaMix, Williams) probably swap input every frame
  or two in lockstep. If each side waits for the other's byte before running the next
  frame, added latency only slows the game down (every frame waits one round trip, so
  30 ms of round trip means about 20 fps). If a side gives up after a few frames, the link
  drops. The fact that Williams works on the flaky Pocket Pro suggests it is the most
  tolerant of the three.

**This is the main unknown, and it is cheap to measure in the emulator** (step 2 below):
link two emulated consoles in one process, add an adjustable delay, and see at what delay
each game slows, desyncs or reports a lost connection. Section 4.1 has the results.

### 4.1 Measured tolerance (step 2)

`gc-cli link` runs two consoles joined by an emulated cable (`gc_host::link::cable`). Each
console's UART keeps a wire log of its bytes (as each starts to go out) and its DTR/RTS
changes, in order. The consoles run in 512-cycle slices (about 0.09 ms, a fifth of a byte), and every event
reaches the other side `--delay-ms` later, one way. A handshake level is held for at least
one slice, so short strobes survive, and a byte reaching a receiver that is off is lost, as
on a wire. B starts part of a frame out of phase with A (`--phase`), because two real
consoles never share a frame phase.

Each game was taken to its two-player mode. Because the outcome can depend on the two
consoles' relative phase, the limits below come from 8 phases spread over 90 ms, and the
players' choices are a few frames apart, as they would be with two people.

The table was measured with the UART at the Pocket core's rate, half today's (section 4.4).
At today's rate (2026-12-16) Fighters MegaMix and Scrabble were run again with the same
scripts at both rates: their limits did not move (Fighters MegaMix 7/8 at 6 ms, 6/8 at
8 ms, 0/8 from 10 ms; Scrabble's tap script was as flaky at both). Their limits come from
the handshake round trips, not the byte time. Jeopardy! now gets past sign-in to the board
at every phase up to 200 ms. Joust's speeds are today's. MKT and Monopoly were not measured
again: the scripts used for them were not kept.

| Game | Link mode | Traffic | Reliable up to (one way) | Past the limit |
|---|---|---|---|---|
| Mortal Kombat Trilogy | VS KOMBAT | ~10 bytes a frame; A (first to search) is master | **33 ms** (8/8); 36 ms 2/8; 40-75 ms 1/8; 85 ms 0/8 | The console that confirms its fighter last starts the fight `delay` earlier than the other. Past ~35 ms the in-fight exchange cannot absorb that: garbage on screen, then "COMMUNICATION ERROR / 2 players mode ends", back to the menu |
| Williams Arcade Classics (Joust) | 2 PLAYERS | ~10 bytes a frame; the later console is master | **no limit found** (200 ms still links in 11/12 phases) | It slows instead: 14-16 screen updates/s at 0 ms, 8.5-9.4 at 16 ms, 4.7-5.2 at 100 ms, 2.3-2.6 at 300 ms (A-B) |
| Jeopardy! | OPTIONS > NUMBER OF PLAYERS: 2 | ~50-75 bytes in 25 s | **at least 500 ms** to connect (all phases tried); through sign-in to the board at **200 ms** (8/8) | Not found. Sign-in needs the UART's real rate (section 4.4) |
| Scrabble | PLAYERS: tap the game.com icon next to Player 2, then OK | ~20 bytes/s; 5-byte packets after RTS/DTR handshakes | **14 ms** (8/8); 18 ms 6/8; 24-33 ms 4/8; 50 ms 0/8 | B shows "YOU ARE PLAYER TWO", A never confirms, B times out to the title |
| Fighters MegaMix | VS MODE > 1P VS 2P; then 2P must move off the `?` slot it starts on before pressing A (section 4.2) | 5A A5 + 4 bytes / AA 16 + 3 bytes about once a frame, DTR/RTS handshake per packet | **6 ms** (8/8); 8 ms 6/8; 9-10 ms 0/8; 11 ms 1/8 | Slows as the delay grows. Past the limit a packet times out and is dropped with the key or cursor move it carried, so the consoles disagree: one goes on to STAGE TYPE, the other stays on fighter select |
| Monopoly | **hidden in the retail cart** (section 4.3): patch `monopoly/compete-menu` on both, then START > COMPETE.COM | 6-byte packets about once a frame: the host's key and state, the other's key; DTR/RTS handshake per packet | **24 ms** (8/8, with presses held 20 frames); 33 ms stays in sync but is too slow to play; 50 ms 2-3/8 desync | Short presses are lost first (a 6-frame tap: 7/8 at 8 ms, 4/8 at 16 ms, 0/8 from 24 ms). At 50 ms one console can take a key the other never gets and move to another screen; at 66 ms both fall out to the BIOS menu (section 4.3) |

Findings:

- **Two game families.** MKT and Scrabble give up after a timeout. Joust waits as long as
  it takes and slows down. Jeopardy! is turn-based and quiet, so latency barely matters.
- **Internet play as-is:** Joust and Jeopardy! from anywhere. MKT needs about 70 ms round
  trip or less (same region). Scrabble needs about 30 ms round trip (LAN or same city). For
  those two, emulator lockstep (option A) hides the delay; on hardware, an adapter would have
  to answer their handshakes locally.
- **Role races.** Both MKT and Joust decide who is master when both search. If both consoles
  search at nearly the same moment, both can claim it and the link deadlocks (Joust: about 1
  start in 12, at any delay). Likewise, if both players confirm in the same frame, both
  consoles make the same choice. Real players just try again; a link-play feature should
  never start the two machines from identical states at the same instant.
- **Early bytes are lost.** A's first search probes go out before B has turned its
  receiver on. That is also true on hardware, and it is why the role race exists.
- **Fighters MegaMix is the least tolerant.** It needs a one-way delay of about 6 ms or
  less: a LAN in real time, and a lockstep cable delay of 6 ms or less (the desktop's
  default, 6 ms, was lowered from 12 ms for it). The failures are sharp: every phase
  fails from 9 ms. (One phase also failed at 0 ms and one at 4 ms; there the script's
  single press was lost, see "Lost keys" in section 4.2.)

### 4.2 Fighters MegaMix (step 2 follow-up)

Fighters MegaMix links and plays. The earlier report that it "stalls at fighter select" came
from the test script, not the link: 2P's cursor starts on the bottom-right `?` slot, and
the four `?` slots are hidden fighters that are locked until unlocked by play. The game
refuses a confirm on a locked slot, on hardware too, so 2P pressing A without moving first
does nothing and the game waits for ever. With 2P moved to a real fighter (five taps of
Left reach Sanman) and both pressing A, both consoles go on to STAGE TYPE, START and a fight
whose round timers, moves and hits agree on both screens.

```
gc-cli link --fixture fighters-megamix-mode --frames 1800 \
  --press-a 10:down:4 --press-a 60:a:4 --press-a 120:down:4 --press-a 160:a:4 \
  --press-b 14:down:4 --press-b 66:a:4 --press-b 126:down:4 --press-b 168:a:4 \
  --press-a 306:a:4 --press-b 300:left:3:20:5 --press-b 420:a:4 \
  --press-a 560:a:4 --press-a 700:a:4 --press-b 712:a:4 --press-a 900:a:4 --press-b 910:a:4 \
  --sheet fmm.png --every 100
```

How the link works, from the code (bank `$23` holds the fighter-select loop, bank `$25` the
exchange, both at `6000`):

- **Roles.** `$FA` bit 0 is set while linked, bit 1 on 2P. The consoles settle the roles
  themselves, so which console is 1P depends on their phase (with `--phase 900000` B is
  1P and the script above drives the wrong cursors).
- **Exchange.** Each packet, 1P raises DTR and waits for 2P's DTR (P3 bit 2), sends
  `5A A5`, then its cursor (`$F3`), its key (`$0208`) and `$0247`, `$028A`. 2P answers
  `AA`, its cursor, its key and two more bytes; 1P stores them in `$F4`, `$0278`, `$027D`
  and `$028B`. Both then strobe RTS. The game sends through the BIOS UART services, as MKT
  does.
- **Timeouts.** 1P polls for each byte of the reply in a loop of 266 cycles a pass: up to
  640 passes (about 31 ms) for the `AA` and 384 (about 18.5 ms) for each byte after it. A
  reply later than that is dropped, with the key in it. This, with the round trip of every
  handshake line, is what sets the 6-8 ms limit.
- **Keys.** Each console applies the other's keys to the other's cursor and sends its own
  cursor every packet, so a lost packet loses a move. Codes: `85` Left, `86` Right, `8B` A,
  and `A0` after a move.
- **Confirm.** 1P's A sets `$0251` bit 6, 2P's sets `$0277` bit 0 (`6EE9`), unless the
  cursor is on a locked `?` slot (`6393` sets `$0285` bit 7 from the unlock bits) or 2P is
  on 1P's fighter. When both are set the game goes on.
- **Lost keys.** While 1P waits for 2P's DTR it calls the BIOS key read and drops the
  result (`6D7B`), so a press that the BIOS queues during that wait is lost. This happens
  on hardware too; a press at one frame in eight tried was lost this way.

### 4.3 Monopoly: a link mode left switched off

Monopoly has a complete two-console mode that the retail cart never enters. Its game state
is `$E8`, dispatched through a table at `744F` in bank `$22` (code in bank `$20`, at
`4000`). State `0x38` is a menu, **ONE game.com** or **COMPETE.COM**, with pictures of one
console and of two linked ones (bank `$27`, `6000`). COMPETE.COM checks the cable on P3
bits 2 and 3, shows "waiting .....", then "CONNECTION SUCCESSFUL" or "COMPETE.COM CABLE
REQUIRED"; ONE game.com starts the normal game (state `0x10`, HOW MANY PLAYERS). Nothing in
the cart sets state `0x38`: the title's START sets `0x10` directly (cart offset `0x404DC`),
so the menu, the cable check and the link game behind them are unreachable. That is why
earlier searches found the strings but no way in.

Two bytes turn it on, and a third edit fixes a race in the connection handshake (below).
All three are the built-in patch `monopoly/compete-menu` (experimental, off by default; both
consoles need it, e.g. `gc-cli link --cart ... --patch monopoly/compete-menu`):

| Cart offset | Was | Now | Effect |
|---|---|---|---|
| `0x404DD` | `10` | `38` | START opens the ONE game.com / COMPETE.COM menu |
| `0x4E144` | `0F` | `10` | After CONNECTION SUCCESSFUL, go to HOW MANY PLAYERS (the original goes to state `0x0F`, the intro and title, and START then waits for ever) |
| `0x4E2C4`-`0x4E2D8` | 21 bytes | reordered | The cable check reads the lines before it counts its wait down, so two consoles choosing COMPETE.COM together don't both become receivers |

With both, two linked consoles choosing COMPETE.COM connect, show HOW MANY PLAYERS
together, and stay on the same screen from then on: either player's presses move both
games (B's A chose 2 players and HUMAN on both screens; A's Down moved both cursors).

How the link game works (`4CA3`-`4DCD` in bank `$20`):

- **Roles.** The connection sets `$D2` bit 0 on both and `$CF` bit 3 on one console, which
  becomes the receiver. The other is the host.
- **Packets.** About once a frame the host sends `A6`, its key or touch code (`$C2`),
  `$E9`, a flags byte (bits from `$D2`, `$D0` and `$CF`) and a checksum of the four, with a
  DTR/RTS handshake around them. The receiver checks the sum and copies the host's key into
  its own `$C2` when it is not zero, and the host's `$E9` and flags. The receiver sends its
  own key five times and a checksum. So both consoles run the same game from the same
  input, and whoever's turn it is presses.
- **Timeouts.** Each byte and line wait has a timeout (`4DF8`).

**Delay tolerance.** Each run starts from the patched title, connects, sets up two human
players with names, rolls the dice on A and presses BUY on B (about 90 s of play), at 8
phases of B spread over 90 ms. Grading uses RAM, not the screen, because the dice depend
on timing and so differ from phase to phase. A run is in sync when both consoles' player
records (`$0200`-`$026F`, 0x11 bytes a player) match, except one byte per player
(`$0206 + 0x11k`) that differs between the consoles by design. It has played when player
one's position (`$0209`) is off GO. The grid was run twice, once with 6-frame presses and
taps and once with them held for 20 frames:

| One-way delay | 6-frame inputs | 20-frame inputs |
|---|---|---|
| 0 ms | 8 ok | - |
| 8 ms | 7 ok, 1 stuck | 8 ok |
| 16 ms | 4 ok, 4 stuck | 8 ok |
| 24 ms | 8 stuck | 8 ok |
| 33 ms | 8 stuck | 8 stuck |
| 50 ms | 5 stuck, 3 desync | 6 stuck, 2 desync |
| 66 ms | 8 stuck (BIOS menu) | 8 stuck (BIOS menu) |

- **Stuck runs below 50 ms are not link failures.** Both consoles stay on the same screen
  with the same records. Up to 24 ms the game misses short presses while it waits for the
  link (a 6-frame tap on END never registers), and holding inputs longer fixes it. At
  33 ms it still keeps in sync, but it answers so slowly (about 1.5-2 screen changes a
  second) that a fixed script loses its place; a person would find it sluggish but
  playable.
- **50 ms desyncs.** One console takes a key the other never gets, for example A moves on
  to the player-type screen (state `0x11`) while B stays on HOW MANY PLAYERS (`0x10`).
- **66 ms.** Within a few seconds of HOW MANY PLAYERS both consoles leave the cart for the
  BIOS menu.
- **Lockstep's 6 ms default** is well inside the limit, so the desktop's default suits
  Monopoly as it is. Real-time play over the internet needs about 50 ms round trip or
  less.

**The connection handshake** (bank `$27`, `6000`-`6160`, sub-state `$DD`, timer `$E4`). The
cable takes each console's DTR (P3.0) to the other's CTS (P3.2) and RTS (P3.1) to DSR (P3.3).

1. Choosing COMPETE.COM sets `$DD=5` and `$E4=$20`. Each frame (`62C4`) the console checks
   the lines. DSR low means no cable: COMPETE.COM CABLE REQUIRED. CTS low means the other
   console is already waiting, so this one drops its DTR and connects as the **host** (`611A`:
   `$D2` bit 0 set, `$CF` bit 3 clear). It sends the `A6` packets.
2. When `$E4` runs out first, the console drops its DTR and waits (`$DD=4`, `$E4=$FF`). When
   its CTS goes low (the other console answered as in step 1), it connects as the
   **receiver** (`60E8`: `$CF` bit 3 set).

**The race, and the fix.** The cart's check (`62C4`) counts `$E4` down *before* it reads the
lines, so on the frame its wait runs out a console drops DTR without looking. When both
waits run out within a frame of each other, the second console misses the first one's DTR
drop, drops its own, and on the next frame each sees the other's DTR low: both become
receivers. Both show CONNECTION SUCCESSFUL, but neither sends a packet, and in the
`gc-cli link` run both later dropped back to the BIOS menu. Traced before the fix, on two
consoles started from the title: B choosing at frame 99 and A at 100 both time out in frame
122 and both end with `$CF=28`. The UART's rate plays no part (the build from before
4.4 fails the same way), and whether two choices collide depends on the sub-frame phase, not
only on the frame of the taps.

The patch reorders the check in its own 21 bytes: DSR low returns "no cable", CTS low
drops DTR and returns "host", and only then does the countdown run. The console whose wait
runs out second now sees the first one's DTR drop and becomes the host. B choosing at frames
96-104 against A's 100 now connects every time, with exactly one receiver, and the same-frame
`gc-cli link` run connects at 0 and 6 ms of cable delay. What remains is a window as wide as
the cable delay: at 16 ms the same-frame run still collides, while staggered choices connect
at 33 ms. A real cable has no delay, and the desktop's lockstep default is 6 ms. The test
`monopoly_consoles_choosing_together_connect` runs the frame 99/100 case.

**Test.** `monopoly_consoles_play_one_game` (`gc-host/tests/link_games.rs`) runs two consoles
from the patched title over a zero-delay cable. A (the receiver) sets up the game alone and
rolls, B (the host) answers PAY 10% OR $200, and both must end with player one on Income Tax,
past the PAY prompt (game state `0x29`), with the same player records and the same screen.
The dice follow the inputs' timing to the frame: holding three presses 4 frames instead of 6
moved player one to square 5 instead.

Open: whether the mode was cut because it fails on hardware (the BIOS-menu exit at 66 ms
suggests the timeouts are tight), what state `0x0F` was meant to do after a connection,
and a full linked game to the end.

### 4.4 Jeopardy! sign-in and the UART's rate

Up to 2026-12-16 the emulated UART ran at the Pocket core's rate, a bit of timer 0's compare
period times 64. At that rate Jeopardy! connected and reached PLEASE SIGN IN, but the first
console to press END showed LINKAGE ERROR. This happened at every phase and whatever the gap
between the two players, from 6 frames to 6 seconds, with no cable delay. The two consoles
then fell back to the title on their own.

How the sign-in fails at that rate (B is the console waiting for A's packet):

- **Packets.** Each message is `E4`, a command, a data byte and a status byte, sent through
  the BIOS UART services (section 1). END sends `E4 0C <contestant> B3`, with the contestant
  from `$02B3`. The other console answers `E4 FF 0C B1`. The sender retries about every 15
  frames, 8 times, then shows LINKAGE ERROR. Other commands seen: `0A`, `0B` (connecting),
  `0D` (a name letter). `C7`, a single byte about once a second, keeps the link alive.
- **Receiving** (`75DA`-`775x`). The game polls service 40 up to 40 times (`r7 = $28`,
  `dbnz` at `75E9`), about 400 CPU cycles a poll. `E4` resets the count in `$FA`, and each
  byte goes into `$F0`-`$F4` (index `$FB`). While a packet is partly in (`$FA` not 0) the
  loop keeps polling. If the 40 polls run out first, `$FA` is cleared (`75EB`) and the
  packet is lost.
- **The arithmetic.** At the table's first rate (timer 0 reload `0F`) a byte takes about
  10,600 CPU cycles at x 64. The three bytes after the first then need about 31,000
  cycles; the 40 polls (about 500 cycles each, more when a byte is taken) last about
  18,700. B receives every byte (no overruns) and throws every packet away, so it never
  answers.

At x 32, half the bit, a byte takes about 5,300 cycles. Traced on B, the fourth byte is
taken 15,500 cycles after the first, with 8 of the 40 polls (about 3,200 cycles) to spare.
The loop would allow a bit of up to about x 38. At x 32 both consoles acknowledge each other's sign-in, exchange names (`0D`), and show
the same contestants and board. A shipped two-player mode that can never get past sign-in is
unlikely, so the emulator now uses x 32 (`uart.rs`, `BIT_PER_COMPARE`; `mame-compat.md`).
The BIOS table's plain rates then read as about 9600, 4800, 2400 and 1200 baud. A logic
analyser on a real console's link port would settle it. The other link games play at both
rates. Faster bytes mostly tighten their exchanges: linked Joust runs at 14-16 screen
updates a second with no delay, against 7-8 at the old rate. Section 4.1 says which delay limits were
measured again; those that were did not move.

The test `jeopardy_consoles_acknowledge_each_other_s_sign_in` (`gc-host/tests/link_games.rs`)
runs this sign-in on two consoles and fails at x 64.

## 5. Options

### A. Emulator to emulator, lockstep (emulator only)

Both emulators run the same number of CPU cycles per slice (say 1 ms, or a scanline) and
swap line events at each slice boundary. To each emulated console the cable looks perfect
(at most one slice of delay), so **every game works regardless of its protocol**. The cost
is that each emulator waits for the other every slice, so the frame rate is limited by the
round trip: fine on a LAN, poor over the internet unless slices are batched per frame
(about 16 ms of emulated delay; games that tolerate that then run at full speed). This is
the netplay model most emulators use for link cables. It cannot include a real console.

### B. Event tunnel with real-time clocks (works with real hardware)

Each end runs on its own clock and sends events as they happen: bytes, line changes and
the baud setting. The receiving end replays them into its console's UART and P3 pins.
One protocol serves every pairing:

```
emulator  <-- TCP/UDP -->  emulator
emulator  <-- TCP/UDP -->  adapter  <-- link port -->  real Game.com
real Game.com <-- link port --> adapter <-- internet --> adapter <-- link port --> real Game.com
```

It works for any game whose protocol tolerates the network's latency (section 4). Games that
don't tolerate it could get per-game help later, such as the adapter answering keep-alive
bytes locally, but only once their protocols are known.

### 5.1 The event protocol (step 3)

`gc_link::protocol` defines it (a `no_std` crate with no dependencies, so adapter firmware
can use it too) and `gc_host::link::net` implements it over TCP. Each end first sends the
4-byte hello `47 43 4C 03` ("GCL", version 3). An end that receives a different hello closes
the connection. After the hello, every message is a type byte and its fields (at most 10
bytes in all, so the decoder takes one byte at a time and needs no buffer):

| Type | Fields | Meaning |
|---|---|---|
| `01` | 1 byte | The console started sending this byte (it arrives one byte time later) |
| `02` | 1 byte: bit 0 DTR, bit 1 RTS (1 = high) | The console's handshake outputs changed to these levels |
| `03` | u32 LE | Ping: the time in ms on the sender's clock |
| `04` | u32 LE | Pong: the ping's time, echoed |
| `05` | u8 kind, u32 LE slice, u32 LE delay | The host's mode: kind 0 real time, 1 lockstep (section 5.2). Sent once, by the host only |
| `06` | none | Lockstep: the end of the sender's next slice |
| `07` | u32 LE baud, u8 flags: bit 0 parity, bit 1 odd, bit 2 two stop bits | The console's UART format, sent before the first byte it frames and when it changes. Emulators ignore it; an adapter sets its UART from it |

An unknown type closes the connection, so a new message needs a new version. An end answers
at most one ping per exchange, and it cuts off a peer that sends more events than a console
could or stops reading (256 KiB unsent). Each end sends
its lines first, and sends them again whenever they change, including after a reset or state
load. The receiving end replays the events in order between slices of about 1 ms. Bytes go
into the console's UART, a byte that arrives while the receiver is off is lost, and a line
change is held for at least one slice, so short strobes still arrive. The joining end waits
for the host's mode (`05`) before it plugs its console in. In real time there is no clock or
baud sync: the network's latency is the cable's, and both ends run at their own speed, as two
real consoles do. A hardware adapter needs only the real-time messages (`01`-`05`, `07`).

The desktop's Tools > Link play window hosts on a port (7457 by default) or joins an address.
The host takes a connection as the other player only once its hello has arrived, and turns away
one that sends anything else, or nothing for 10 seconds. Each emulator pings every second,
paused or not; an adapter only answers. After 3 seconds without a word from the other end the
window says so; after 60 the link ends. Two cases can end a link that is only idle: up to
version 0.2.8 a paused emulator stops pinging, and so may one whose window the system does not
draw (hidden, on Linux with Wayland).
`gc-cli link --tcp` runs the two-console test through a localhost socket: Joust links and plays
the same as over the in-process cable.

### 5.2 Lockstep (step 4)

In lockstep both ends exchange every `slice` CPU cycles of link time (512 in the desktop and
by default in `gc-cli link`). At each exchange an end sends what its console did in that slice,
then a Tick (`06`). It replays the other end's slice from `delay` exchanges earlier, and if
that slice has not arrived yet it waits: `System::run_frame_linked` returns with the frame
unfinished, and the next call carries on. Each console therefore sees exactly the in-process
cable with a delay of `slice * delay` cycles, whatever the network does.
`gc-cli link --tcp --lockstep --delay-ms N` ends in machine states identical to
`--delay-ms N` (checked for MKT at 20, 33 and 60 ms and Joust at 100 ms), and a unit test
compares the two exchange by exchange. The section 4.1 limits therefore hold exactly in
lockstep.

What the network changes is the speed. An end can run `delay` exchanges ahead of what it has
heard, so a game should run at full speed while the one-way network delay (plus jitter) is
under the cable delay, and slow down beyond that instead of breaking. The desktop runs each
frame in one burst, so in lockstep one end often reaches a point where it needs the other's
next burst. It waits up to 8 ms inside the frame, then leaves the frame unfinished until the
next update. The frame keeps its deadline, so a short wait is caught up; after more than 4
frames (the other player paused) it starts afresh. On localhost, two desktop ends paced at
60 fps keep full speed at every delay from 1 ms up (a 0 ms delay needs a round trip per slice
and crawls, so the window offers 1-500 ms). The desktop's default is a 6 ms cable delay,
which every measured game tolerates (Fighters MegaMix, the least tolerant, needs 6 ms or less;
section 4.2). Speed over a real network is not measured yet. Pausing
one emulator pauses the other. Exchanges are batched: an end serves its socket about once a
millisecond of link time, or when it has to wait. A jump in the machine's cycle count (a
state load) is not counted as link time, so loading a later state does not make the other end
emulate the gap.

Lockstep needs both ends to be emulators, because a real console cannot wait. A hardware
adapter therefore speaks real time.

### 5.3 The hardware adapter (step 5)

An adapter is a Wi-Fi microcontroller on a real console's link port. It joins (or hosts) a
link-play session like an emulator does, but in real time only. Its logic is
`gc_link::adapter::Adapter`, which is `no_std` and allocation-free; the firmware supplies a
`Board` with four jobs:

- `send(bytes)`: write to the network socket.
- `set_format(format)`: set the UART's baud, parity and stop bits.
- `write_console(byte)`: transmit a byte to the console.
- `set_console_inputs(lines)`: drive the console's DTR/RTS inputs (P3.2/P3.3).

In the other direction the firmware reports, in the order they happened, each byte its UART
receives from the console (`console_byte`) and each change of the console's handshake outputs
(`console_lines`, which drops repeats), and passes everything from the socket to `receive`.
An adapter sends its lines first, as every end does. It closes the session if the host asks
for lockstep, if both ends host, or if the peer breaks the protocol.

The UART format comes from the peer: an emulator sends a Format message (`07`) before the
first byte of each new format, worked out from the console's URTC and timer 0 settings. MKT
and Joust use 22321 baud 8N1 (the 5 MHz peripheral clock / (7 * 32): timer 0 reloading at
7), which is not a standard rate, so the board needs a fractional baud divider (the RP2040 and ESP32 both
have one). Against a real console on both ends no Format arrives; there the adapter has to
measure the console's start bits instead (open).

The adapter reports a byte once the UART has received all of it, one byte time after the
console started it, while an emulator reports it when it starts. Over a network that byte
time (about 0.45 ms at 22321 baud) is small beside the latency.

`gc-cli link --adapter` tests this logic against the emulator: console A stands in for a
real console, wired to a simulated board that runs `Adapter` on A's UART and joins B (an
emulator hosting in real time) over a localhost socket, as
section 5's option C would do with a USB serial adapter. Joust and MKT end the same as with
`--tcp`; the summary line gives the adapter's UART format and counts bytes that arrived in a
different format from the one set (none so far). The `link` fuzz target feeds arbitrary
bytes to a joining adapter.

Parked (2026-12-09), a future nice-to-have: the board firmware (an RP2040 Pico W is the
likely choice, with embassy) and the electrical questions in section 6.

### C. Local real-hardware link to an emulator

A USB serial adapter with level shifting, wired to the link port, connects a real console
to the emulator on the same desk with about 1 ms of latency. This is the cheapest way to
test against real hardware, and it is the same code as B with a serial device instead of a
socket.

### D. Both consoles on both machines, inputs over the network (emulator only)

Status: proposed and parked (2026-12-09), not built.

**Why lockstep is slow over the internet.** Lockstep (5.2) is always correct, but an end can
only run `delay` ahead of what it has heard, so its speed is about **cable delay / one-way
latency** once the latency exceeds the delay. The cable delay is capped by each game's
tolerance (4.1), so the games that need lockstep most are the ones it slows most. Estimates
at 40 ms one way, not yet measured over a real network:

| Game | Largest safe cable delay | Speed at 40 ms one way |
|---|---|---|
| Fighters MegaMix | 6 ms | ~15% |
| Scrabble | 14 ms | ~35% |
| Monopoly | 24 ms | ~60% |
| Mortal Kombat Trilogy | 33 ms | ~80% |
| Joust, Jeopardy! | 200 ms or more | full speed |

The delay sits on the cable, which is the one place these games cannot take it.

**The idea.** Treat the two consoles and the cable as one machine. Each end emulates **both**
consoles, joined by the in-process cable (`gc_host::link::clock`, as Play here does), and
the network carries only each player's input: keys and stylus, a few bytes a frame. This is
the usual netplay model for one deterministic machine; RetroArch does the same for Game Boy
link play with its TGB Dual core, which emulates both Game Boys.

- **Every link game works unpatched.** The cable delay is one slice (about 0.09 ms), inside
  every measured tolerance.
- **Latency becomes input delay.** With an input delay of `N` frames, an end runs at full
  speed while the one-way latency plus jitter stays under `N` frames: 3 frames (50 ms) covers
  about 40 ms one way. Games tolerate any input delay; it only makes the controls feel slower.
- **Rollback can come later**: predict the other player's input (repeat the last one), run
  on, and when the real input differs, load the pair's state from that frame and run again.
  That trades input delay for re-emulation.

**What is already there.**

- The stepper and the in-process cable (`gc_host::link::clock`, `cable`).
- `System::twin`, so both ends can start from the same machine.
- Save states (`gc-core/src/savestate.rs`).
- Determinism: TCP lockstep ends in machine states identical to the in-process cable (5.2),
  and a twin stays equal to its original as both run.
- Speed: the pair runs at 4.7-5.9x real time (`local-link-play.md` section 2). Input delay
  alone needs 1x; rollback of `k` frames needs up to `k + 1` frames emulated per frame shown,
  plus a pair save state every frame (cost not measured; rewind snapshots only every 120
  frames).

**What it needs.**

- **Pair save states**: both machines, the cable's in-flight events and the pair clock
  (already on the list in `local-link-play.md` 3.6). The joining end starts from the host's,
  and rollback restores them.
- **An input protocol**: per frame, the frame number and the player's keys and stylus state.
  Its own hello and version, since it replaces the cable events of 5.1 for this mode.
- **When an input applies.** B's frames end out of phase with A's (`LinkClock`), so both ends
  must apply each player's input at the same point: for example, both players' inputs for
  pair frame `n` are set at the start of A's frame `n`, and B's console sees its player's keys
  from there.
- **Same machine on both ends**: check the cart, BIOS and patch hashes and the settings that
  change emulation (CPU speed, DMA timing) at connect.
- **Desync detection**: send a hash of the pair's state every second or so, and stop (or
  resend the host's state) on a mismatch.
- **Presentation**: each end shows its own player's console and, if wanted, the other's
  screen too, as Play here does. Sound follows the local player's console.

**Limits.** Both ends must be emulators, as in A. Each end emulates two consoles, which the
measured speed allows.

**Patching the games instead.** For a real console (option B with an adapter) the games
themselves would have to change, because a real console cannot emulate its opponent:

1. *Raise the timeouts* (for example Fighters MegaMix's 640- and 384-pass reply loops in bank
   `$25`, 4.2). A game then slows down past its limit instead of dropping the link, as Joust
   does. That suits the turn-based games (Scrabble, Monopoly). The fighters swap one packet a
   frame with DTR/RTS handshakes around it, about two round trips a packet, so at 40 ms one
   way they would run at about 5 packets a second: linked, but not playable.
2. *Rewrite the exchange* to send each input several frames ahead. Monopoly already runs both
   consoles from shared input (4.3) and Fighters MegaMix swaps keys and cursors (4.2), so this
   may be possible, but it is a large hand-written patch per game, and MKT's model is not known.

So patches belong to real hardware only, starting with timeout patches for Scrabble and
Monopoly. Option D needs none.

### Recommendation

Build B's protocol and use it for everything, adding A's lockstep as an emulator-only mode
for games that turn out to need it. Order the work so that each step answers the next
step's question:

1. **Model the handshake lines in gc-core** (P3.2/P3.3 inputs, high when unplugged). Done;
   see section 3. What each link cart shows with no cable is left to step 2, which needs a
   fixture at each cart's two-player menu anyway.
2. **Two consoles in one process**: done, `gc-cli link` (section 4.1). Fighters MegaMix
   works (section 4.2). Monopoly's link mode is in the cart but switched off; the
   `monopoly/compete-menu` patch turns it on (section 4.3).
3. **Network peer in gc-host**: done (section 5.1). `NetLink` speaks the event protocol over
   TCP, and the desktop has a Tools > Link play window (host / join). Not yet tried between two
   real machines over the internet.
4. **Lockstep mode**: done (section 5.2). The host picks lockstep (the desktop's default) and a
   cable delay; the result is exactly the in-process cable at that delay.
5. **Hardware adapter**: firmware for a Wi-Fi microcontroller (for example an RP2040 Pico W or
   an ESP32) that sits on the link port, is told the baud, and speaks the same event protocol.
   The logic is done and tested against the emulator (section 5.3); the firmware is parked.
6. **Two consoles in one desktop window**: Tools > Link play > Play here (`local-link-play.md`),
   since 2026-12-21 up to four.
7. **Input netplay on a pair** (option D): pair save states first, then the input protocol with
   a fixed input delay, then desync hashes. Rollback only if the input delay feels too slow.
   This becomes the internet mode for every link game; lockstep stays for LAN and for the
   cable-level tests.
8. **Timeout patches for real hardware**, only once the adapter is picked up again: Scrabble
   and Monopoly first (option D, "Patching the games instead").
9. **More than two consoles** (homebrew only): a ring of cables, modelled in the emulator
   first and proved with homebrew test ROMs (section 7).

## 6. Open questions for real hardware

- **Connector and pad map.** zwenergy's game.link (an open DIY Compete.com cable, GPL-3.0)
  gives the original cable's wiring by plug pad, U1-U9, without signal names:

  | End A | End B |
  |---|---|
  | U1 | U8 |
  | U3 | U3 |
  | U5 | U6 |
  | U6 | U5 |
  | U7 | U9 |
  | U8 | U1 |
  | U9 | U7 |

  U2 and U4 are not connected. U3 is the only pad wired straight through, so it is
  almost certainly ground. The three crossed pairs (U1/U8, U5/U6, U7/U9) are the three
  crossings of section 1: TXD/RXD, DTR/CTS and RTS/DSR. Which pair is which, and which pad
  of each pair is the output, is still unknown. A crossover cable does not need to know,
  because it is symmetric, but a ring (section 7) and an adapter do. The probe ROM in
  section 7.4 settles it.
- **Voltages.** The logic level (3.3 V or 5 V?) still needs measuring on a real console
  before an adapter is wired. The Pocket core says a Pocket cannot link to a real
  Game.com, so electrical compatibility is not a given. A level shifter on each line is the
  safe default for an adapter. A ring of real consoles needs none, because every console
  uses the same level.
- **Connector source.** game.link's plug (a 4-layer PCB, ENIG, 1.0 mm, soldered to Ethernet
  cable, in a printed shell) is the easiest source of plugs. Cutting a real Compete.com cable
  in half is the fallback. Its files are GPL-3.0, so they are used as published and never
  copied into this repository; a ring box (section 7.1) is our own design that only plugs
  into it.
- **Baud detection.** The adapter has to transmit at the console's rate. An emulator peer
  sends the rate (Format, section 5.3). Between two real consoles each adapter has to measure
  its console's start bits (the BIOS table has only 8 entries).
- **Homebrew.** For new games written with the studio, link play can be designed around
  latency from the start (turn-based, or a delay-based input exchange). These would work on
  real hardware over the internet with the adapter, whatever the commercial games do.

## 7. More than two consoles: a ring

Status: phase 1 (the emulator ring, 7.5) and phase 2 (the ring demo ROM and its tests, 7.4
and 7.6) done; the pin probe ROM (7.4) and a real ring are next. Plan item 50.

Nothing like this existed in 1997. The goal is three or four real consoles playing one
homebrew game, so every part of the design must be buildable: a cable anyone can make, a
protocol that runs on the console's own UART, and
nothing the emulator can do that hardware cannot. The emulator comes first, so the
protocol and the test ROMs are proved before anyone builds a cable.

Retail games are not a goal. Their protocols assume one partner (master and slave roles,
a handshake per packet with that partner, packets that carry "my key and yours"), so a
third console would need its link code rewritten. Monopoly, which is turn-based and
already keeps several player records, is the least unlikely candidate, and only after a
homebrew ring works.

### 7.1 Wiring

Each console has one link port with one TXD and one RXD, so a party line (all TXD pins
joined) is out: two outputs would fight. A ring needs no extra electronics. Console *i*
drives console *i+1*, and the last drives the first:

```
console i:  TXD → RXD of console i+1   (the last console wraps to the first)
            DTR → CTS of console i+1
            RTS → DSR of console i+1
            GND → common ground for every console
```

Every output drives exactly one input, as in the original cable, and all consoles share a
logic level, so it needs no level shifting. With two consoles the ring is exactly the
original crossover cable, so a two-port ring must still link MKT or Joust. That is the
first test of a built ring, in the emulator and on hardware.

The practical build is a passive **ring box**: one game.link plug per console (section 6),
each on an Ethernet cable ending in an RJ45 plug, into a box with N RJ45 sockets wired as
above. An empty socket would break the ring, so each socket has a jumper or switch that
joins its in-lines to its out-lines when no console is plugged in. One box then serves
2, 3 or 4 players. The plug's pad directions (section 6) must be known before the box can
be wired, because a ring, unlike a crossover, is not symmetric.

Never wire the ring to a PC's RS-232 port (±12 V). A PC or adapter needs a USB-UART at the
console's logic level.

### 7.2 What each console can see

Each console hears only its upstream neighbour, and its DTR and RTS reach only its
downstream neighbour. So:

- **The handshake lines are local.** They can say "a console is plugged in upstream" (CTS
  or DSR low), but they cannot carry a global ready signal. The protocol runs on bytes.
- **Everything is store-and-forward.** A byte for a console two hops away is received and
  sent again by the console in between.
- **Forward in the UART interrupt, not the game loop.** Service 40 never blocks, and a
  game that polls it once a frame adds up to a frame per hop. The BIOS UART handler
  (`3D0E`) already fills the receive ring in the interrupt, so a ROM that needs low latency
  should forward from its own handler (or poll many times a frame). Then a hop costs about
  one byte time plus a little handler time.

### 7.3 The protocol

First sketched here, then built and proved by the ring demo (7.4, 7.6); the details below
are as built. It runs at the BIOS rate table's fastest entry (index 5), 8N1, which the
emulator's UART model makes about 22 kbaud: 0.45 ms a byte, about 37 bytes a frame on each
link. Every packet is 5 bytes, the last a checksum (bytes 0-3 added up, XOR `5A`):

| Packet | Bytes |
|---|---|
| HELLO | `F0`, id (word), hops, sum |
| INPUT | `E0` + seat, the frame it is for (low byte), pad, the sender's state hash, sum |

A receiver that finds a bad checksum counts it and looks for the next type byte from the
packet's second byte on.

1. **Discovery.** Each console sends a hello with a random id. A console forwards every
   hello that is not its own. When its own hello comes back, it has seen every id in the
   ring: their count is the number of players, and the order of the ids gives each console
   its seat (the lowest id is seat 0, which also picks the game and starts it). A hello that
   never returns means the ring is open: show "check the cable".
   As built: the id comes from the tick count and a count of main-loop passes when the
   player presses A. A hello carries a hop count that each forwarder increments, so when a
   console's own hello comes back, hops + 1 is the ring's size. It resends its hello every
   half second until then, and plays once it has also seen size - 1 other ids. Consoles
   that haven't joined yet still forward and note every hello, so the order in which players
   press A doesn't matter. Two consoles with the same id would both take the other's hello
   for their own; emulated twins pressing A on the very same frame do that, so tests press
   on different frames.
2. **Play, in lockstep with a fixed input delay.** Each frame, each console sends its input
   for frame *f + D* tagged with its seat. A console forwards every input that is not its
   own, so each input crosses N-1 links. Each link carries N-1 small packets a frame
   (about 9-12 bytes with four players): well inside the budget. A console runs frame *f*
   once it holds every seat's input for *f*, and waits otherwise, so all consoles stay in
   step whatever the hop latency. D is chosen so that waits are rare: with forwarding in
   the interrupt, a four-console ring's worst path is three hops, about 2 ms, so D = 1
   should be enough.
   As built: D = 4, and forwarding happens in the main loop, not the interrupt. The UART
   interrupt only moves bytes between the UART and two 128-byte rings; the main loop
   parses and forwards whenever it isn't drawing, which is most of each frame, since it
   waits for vblank in a loop that polls the link. Four players' INPUTs fill 15 of a link's
   37 bytes a frame. A console that runs ahead of its inputs waits, and each tick that
   passes with a frame still owed counts as a wait.
3. **Checks.** A checksum per packet, a sequence number per seat, and a hash of the game
   state every second or so, so a desync is reported rather than played through.
   As built: the frame byte is the sequence number (a seat's inputs arrive in order, so a
   slot only needs the frame's low byte), and every INPUT carries a hash of the sender's
   state D frames before the frame it is for, compared with ours as the frame runs.

### 7.4 Test ROMs

Homebrew, built with the studio, our own code under MIT. They must run on the open BIOS
as well as on the retail BIOS.

1. **Pin probe** (still to do; one console, a meter or logic analyser on the plug's pads).
   It steps through: DTR low, DTR high, RTS low, RTS high, then a slow repeating byte on
   TXD, and shows each step on screen. The pad that moves in each step is that output, and
   its partner (section 6) is the matching input. It also gives the logic level. This is
   what the ring box and the adapter need.
2. **Ring discovery** and **N-player demo** (done, as one cart): the **ring demo**, studio
   `examples/asm/ring/ring.s`, built into COMplete's `demo/carts/ring.tgc`. Press A to
   join; it shows how many consoles it has found and the ring's size, then seats every
   player and runs a lockstep game in which each player moves a sprite, with the frame
   number and counters for waits, bad checksums and desyncs. It shows no round-trip time
   yet. It drives the UART itself (its registers, Timer0 as the baud clock, and its own
   UART handler), so it needs no BIOS link services and runs on the console's BIOS and on
   the open BIOSes. Getting there showed that the studio's small open BIOS entered the UART
   handler the wrong way: the console's BIOS calls it on the interrupted register bank,
   and the handler returns with `ret` (the open BIOS's `docs/bios-spec.md`, 3.5). The
   studio's BIOS now does the same. Since 2026-12-23 `demo/` holds the full COMplete open
   BIOS instead, whose menu starts the cart, and the ring demo runs on it too.

### 7.5 What the emulator has (phase 1, done)

- **The cable is a ring.** `gc_host::link::cable::Cable` joins as many consoles as the
  first exchange passes, and routes TXD, DTR and RTS from console *i* to console *i+1*,
  the last to the first. With two consoles that is the crossover cable, so there is one
  model, not two. A ring of two gives exactly the old cable's results: `gc-host`'s link
  ROM tests pass, and a 1,200-frame Fighters MegaMix run and a 600-frame MKT run with a
  20 ms delay give byte-identical summaries and wire logs (10,397 and 8,440 events)
  before and after the change. An empty socket with its bypass jumper is electrically a
  smaller ring, so it is not modelled separately.
- **The clock steps N consoles.** `gc_host::link::clock::LinkClock` (formerly
  `pair::PairClock`) runs every console to the first one's next vblank, exchanging every
  slice. Each console starts `PHASE` cycles (about 0.4 frame) after the one before, so a
  ring of four sits at phases 0, 0.4, 0.8 and 0.2 frame, never all in step.
- **`gc-cli link --consoles 3` or `4`** runs a ring: `--delay-ms` is per hop, `--phase`
  (`--phase-b` still works) is the step between consoles, `--press-c`/`--press-d` and
  `--tap-c`/`--tap-d` script C and D, the sheet shows A|B|C(|D) groups and the log names
  the sender. `--tcp` and `--adapter` stay two-console.
- **Phase 2, done:** the ring demo's ROM tests (7.6).
- The desktop's Play here (item 45) links two, three or four consoles in one window, in a
  2x2 grid with a controller each (`local-link-play.md` 3.7, 2026-12-21). The headless runs
  are what prove the protocol.

Nothing in the ring should depend on the emulator: no instant hops, no shared clock that
real consoles lack. Testing with a per-hop delay and the phase offsets keeps it honest.

### 7.6 Results (phase 2)

`gc-host`'s `tests/link_ring.rs` runs the ring demo on the open BIOS in `demo/` (so it needs
no dumps). The first console presses A on the BIOS's menu at frame 300 and runs alone to
frame 760, with the cart waiting for A, before the others are made from it and the cable
goes in. Each console joins on its own frame and walks its player in its own direction.
After 700 frames, every console must be playing, in a seat of its own, with the ring's
size right, no bad packets and no desyncs, within D frames of the others, and with every
player in the same place on every screen:

| Consoles | Delay a hop | Phase step | Result |
|---|---|---|---|
| 2, 3, 4 | 0 | 37,000 cycles | In step; no waits after start-up |
| 4 | 10 ms | 37,000 | In step; no waits after start-up |
| 3 | 5 ms | 0 and 80,000 | In step; no waits after start-up |
| 4 | 30 ms | 37,000 | In step, but three 30 ms hops are more than D covers, so the ring waits for its inputs and runs at about 0.8 of full speed |

Waits only come at the start, while the last players are still joining. A wider sweep (2-4
consoles, 0-45 ms a hop, phase steps of 0 to 61,000 cycles; 60 runs) lost no byte and saw no
bad packet or desync. Up to 15 ms a hop every ring keeps full speed. Four consoles at 45 ms
run at about 0.55 of it, three at about 0.8.

Two things the tests found in the cart. Drawing a line of text takes most of a frame, and a
slow ring dirtied its counters every tick, so for several frames running the console
drained nothing and its 128-byte receive ring overflowed. It now handles the link between
characters and between ticks, and redraws the counters at most every 16 ticks. And a lost
byte is fatal: the packet it was in never arrives, and lockstep waits for it for ever. A
resend request would recover; on a real cable, a byte lost to noise needs one. Under the
console's BIOS (`gc-cli link --consoles 4`, the cart launched from the menu) four consoles
give the same result. The studio's test (`crates/gcs/tests/ring.rs`) checks one console
under either BIOS: it joins, and its HELLOs carry its id.

Next: two real consoles (7.7), the pin probe (7.4), then a ring box and four. A larger D,
or one the consoles agree from their measured round trip, would keep a slow ring (over the
network, say) at full speed.

### 7.7 Real hardware (not yet tried)

The ring demo has run only in the emulator. What should carry over and what may not:

- **Two consoles is the first test.** A ring of two is the Compete.com cable, so it needs
  only two flash carts with `ring.tgc`. The cart drives the UART itself (registers, Timer0,
  its own handler) and needs nothing from the BIOS for the link, and under the console's
  BIOS in the emulator it behaves as under the open BIOS. It is also the best check of the
  emulator's UART model against hardware.
- **Three or four need the pin probe and a ring box** (7.1, 7.4). The plug's pad directions
  must be known before a ring can be wired, since a ring is not symmetric.
- **A lost byte is fatal** (7.6): the emulator never loses one, a real cable may. A resend
  request should come before a four-console ring is tried.
- **The UART model.** Both ends use the same rate setting (about 22 kbaud in our model), so
  the rate should match, but errors in the model would show as BAD counts or a frozen game.
- **Interrupt timing under load.** A slow frame once overflowed the 128-byte receive ring
  in the emulator (7.6); hardware timing may sit closer to that edge.

### 7.8 Input latency

The demo feels slow to respond: about 6-7 frames (100-115 ms) from press to screen, by
reading the code (not measured), against 2-3 for a one-console game. Most of it is D = 4,
which also holds back the player's own sprite; the rest is drawing to the back page and
flipping at vblank (about a frame), sampling the pad once a tick (up to a frame) and the
frontend's present (about a frame). The ring needs far less: no waits up to 15 ms a hop
(7.6). Fixes, cheapest first:

1. **D = 2 (or 1).** One line in `ring.s`; rerun `tests/link_ring.rs` across hop delays
   and phases. Slow links start waiting sooner.
2. **D agreed at discovery.** Each console times its own HELLO's trip round the ring and
   the ring takes the smallest D that covers the slowest: 1-2 frames locally, more over a
   network, without stalls.
3. **Rollback.** Run local input at once, predict the others' pads as unchanged, and rewind
   and replay when real input differs. The game state is four 12-byte objects, so a copy a
   frame and a few frames' replay are cheap even on this CPU. The own sprite moves on the
   frame of the press; remote ones may snap. The biggest win, mostly for network rings.

If WAIT keeps climbing during play in the desktop, the ring is stalling instead, which is
a different fault.

## Sources

- Analogue Pocket Game.com core: `pocket_link.sv`, `sim/link_game_tb.sv`, README "Link cable"
  (github.com/jakesjews/Analogue_Pocket_GameCom).
- game.link, an open-source DIY Compete.com cable: plug PCB, shell and the original cable's
  pad map (github.com/zwenergy/game.link, GPL-3.0; pinout credited to Xiden).
- Kernel disassembly (`gc-cli disasm kernel`), `docs/bios-map.md` link-port services.
- Fighters MegaMix US manual (Sega Retro); diskman.com Game.com fan site (Pocket Pro link
  reliability); Jeopardy! listing on gamesdatabase.org (1-2 players via Compete.com).
