# Link play between machines: research

Status: research (branch `research/link-play`). Step 1 (the handshake lines, section 3) is
implemented; steps 2-5 of section 5 are not.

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
  (16.7 ms) late. That is fine for the modem and Web Link, but two consoles need it to be
  finer or at least known (section 4).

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
each game slows, desyncs or reports a lost connection.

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
2. **Two consoles in one process** (`gc-cli run --link2` or a scenario option): two `System`s,
   bytes and line changes delivered at instruction-slice granularity, with an adjustable
   `--link-delay MS`. Get each of the six games to its two-player mode (one fixture per
   cart) and record per game: does it connect, what bytes per frame, and at what delay it
   slows, desyncs or drops. This decides everything after it.
3. **Network peer in gc-host**: a `LinkPeer` that speaks the event protocol over TCP (or
   UDP with sequence numbers), plus a desktop "Link play" window (host / join). Desktop state
   goes in its own module, per the clean-code rules.
4. **Lockstep mode** for whichever games step 2 shows need it.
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
