# Link play between machines: research

Status: research (branch `research/link-play`). Steps 1 (the handshake lines, section 3),
2 (two linked consoles, `gc-cli link`, results in section 4.1), 3 (link play over the
network, protocol in section 5.1) and 4 (lockstep, section 5.2) are implemented; step 5 of
section 5 is not.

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
game on a parity, framing or overrun error. The fastest BIOS rate gives an 89.6 µs bit,
about 11 kbaud, so roughly 1 ms per byte. All timing above the byte level (timeouts,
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
changes, in order. The consoles run in 512-cycle slices (about one bit), and every event
reaches the other side `--delay-ms` later, one way. A handshake level is held for at least
one slice, so short strobes survive, and a byte reaching a receiver that is off is lost, as
on a wire. B starts part of a frame out of phase with A (`--phase-b`), because two real
consoles never share a frame phase.

Each game was taken to its two-player mode. Because the outcome can depend on the two
consoles' relative phase, the limits below come from 8 phases spread over 90 ms, and the
players' choices are a few frames apart, as they would be with two people.

| Game | Link mode | Traffic | Reliable up to (one way) | Past the limit |
|---|---|---|---|---|
| Mortal Kombat Trilogy | VS KOMBAT | ~10 bytes a frame; A (first to search) is master | **33 ms** (8/8); 36 ms 2/8; 40-75 ms 1/8; 85 ms 0/8 | The console that confirms its fighter last starts the fight `delay` earlier than the other. Past ~35 ms the in-fight exchange cannot absorb that: garbage on screen, then "COMMUNICATION ERROR / 2 players mode ends", back to the menu |
| Williams Arcade Classics (Joust) | 2 PLAYERS | ~10 bytes a frame; the later console is master | **no limit found** (200 ms still links in 11/12 phases) | It slows instead: 8.6 screen updates/s at 0-16 ms, 4.6 at 100 ms, 2.5 at 300 ms |
| Jeopardy! | OPTIONS > NUMBER OF PLAYERS: 2 | ~50-75 bytes in 25 s | **at least 500 ms** to connect (all phases tried) | Not found. What happens after player select at long delays (some runs reach the board without one) still needs a longer scripted game |
| Scrabble | PLAYERS: tap the game.com icon next to Player 2, then OK | ~20 bytes/s; 5-byte packets after RTS/DTR handshakes | **14 ms** (8/8); 18 ms 6/8; 24-33 ms 4/8; 50 ms 0/8 | B shows "YOU ARE PLAYER TWO", A never confirms, B times out to the title |
| Fighters MegaMix | VS MODE > 1P VS 2P | 5A A5 + 4 bytes / AA 16 + 3 bytes a frame, DTR strobed per packet | **does not work even at 0 ms** | Connects ("wait.." then both on fighter select, cursor moves shown on both), but selecting a fighter stalls the exchange. Not the slice length (16 cycles fails too), handshake strobes, byte timing or overruns. Open |
| Monopoly | not found | - | - | No menu text, cable detection or icon found yet; the code that opens the UART (service 3D, three call sites) has to be read |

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

`gc_host::link::protocol` defines it and `gc_host::link::net` implements it over TCP. Each
end first sends the 4-byte hello `47 43 4C 02` ("GCL", version 2). An end that receives a
different hello closes the connection. After the hello, every message is a type byte and its
fields:

| Type | Fields | Meaning |
|---|---|---|
| `01` | 1 byte | The console started sending this byte (it arrives one byte time later) |
| `02` | 1 byte: bit 0 DTR, bit 1 RTS (1 = high) | The console's handshake outputs changed to these levels |
| `03` | u32 LE | Ping: the time in ms on the sender's clock |
| `04` | u32 LE | Pong: the ping's time, echoed |
| `05` | u8 kind, u32 LE slice, u32 LE delay | The host's mode: kind 0 real time, 1 lockstep (section 5.2). Sent once, by the host only |
| `06` | none | Lockstep: the end of the sender's next slice |

An unknown type closes the connection, so a new message needs a new version. An end answers
at most one ping per exchange, and it cuts off a peer that sends more events than a console
could or stops reading (256 KiB unsent). Each end sends
its lines first, and sends them again whenever they change, including after a reset or state
load. The receiving end replays the events in order between slices of about 1 ms. Bytes go
into the console's UART, a byte that arrives while the receiver is off is lost, and a line
change is held for at least one slice, so short strobes still arrive. The joining end waits
for the host's mode (`05`) before it plugs its console in. In real time there is no clock or
baud sync: the network's latency is the cable's, and both ends run at their own speed, as two
real consoles do. A hardware adapter needs only the real-time messages (`01`-`05`).

The desktop's Tools > Link play window hosts on a port (7457 by default) or joins an address.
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
and crawls, so the window offers 1-500 ms). The desktop's default is a 12 ms cable delay,
which every measured game tolerates. Speed over a real network is not measured yet. Pausing
one emulator pauses the other. Exchanges are batched: an end serves its socket about once a
millisecond of link time, or when it has to wait. A jump in the machine's cycle count (a
state load) is not counted as link time, so loading a later state does not make the other end
emulate the gap.

Lockstep needs both ends to be emulators, because a real console cannot wait. A hardware
adapter therefore speaks real time.

### C. Local real-hardware link to an emulator

A USB serial adapter with level shifting, wired to the link port, connects a real console
to the emulator on the same desk with about 1 ms of latency. This is the cheapest way to
test against real hardware, and it is the same code as B with a serial device instead of a
socket.

### Recommendation

Build B's protocol and use it for everything, adding A's lockstep as an emulator-only mode
for games that turn out to need it. Order the work so that each step answers the next
step's question:

1. **Model the handshake lines in gc-core** (P3.2/P3.3 inputs, high when unplugged). Done;
   see section 3. What each link cart shows with no cable is left to step 2, which needs a
   fixture at each cart's two-player menu anyway.
2. **Two consoles in one process**: done, `gc-cli link` (section 4.1). Open: Fighters
   MegaMix stalls at fighter select and Monopoly's link mode is not found yet.
3. **Network peer in gc-host**: done (section 5.1). `NetLink` speaks the event protocol over
   TCP, and the desktop has a Tools > Link play window (host / join). Not yet tried between two
   real machines over the internet.
4. **Lockstep mode**: done (section 5.2). The host picks lockstep (the desktop's default) and a
   cable delay; the result is exactly the in-process cable at that delay.
5. **Hardware adapter**: firmware for a Wi-Fi microcontroller (for example an RP2040 Pico W or
   an ESP32) that sits on the link port, measures or is told the baud, and speaks the same
   event protocol. Prototype it first as option C against the emulator.

## 6. Open questions for real hardware

- **Connector and voltages.** The link port's pinout and logic level (3.3 V or 5 V?) need
  measuring on a real console before an adapter is wired. The Pocket core says a Pocket
  cannot link to a real Game.com, so electrical compatibility is not a given. A level
  shifter on each line is the safe default.
- **Connector source.** A real Compete.com cable (cut in half) is the easiest source of plugs.
  Otherwise the connector needs identifying.
- **Baud detection.** The adapter has to transmit at the console's rate. It can measure the
  console's own start bits, or the emulator/peer can send the rate (the BIOS table has only
  8 entries).
- **Homebrew.** For new games written with the studio, link play can be designed around
  latency from the start (turn-based, or a delay-based input exchange). These would work on
  real hardware over the internet with the adapter, whatever the commercial games do.

## Sources

- Analogue Pocket Game.com core: `pocket_link.sv`, `sim/link_game_tb.sv`, README "Link cable"
  (github.com/jakesjews/Analogue_Pocket_GameCom).
- Kernel disassembly (`gc-cli disasm kernel`), `docs/bios-map.md` link-port services.
- Fighters MegaMix US manual (Sega Retro); diskman.com Game.com fan site (Pocket Pro link
  reliability); Jeopardy! listing on gamesdatabase.org (1-2 players via Compete.com).
