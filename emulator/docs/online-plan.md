# Online play for homebrew games: plan

Status: plan (branch `research/online`, 2026-12-09). Nothing is built yet.

Goal: games made with the studio (`gamecom-studio`) can go online through the link port, on
the emulator and on a real Game.com. First **echoes** (other players drawn as ghosts in the
same room, live or recorded) and **chat**; later, more MMO-like play. Commercial carts are not
affected.

The work spans three places: this repo (the protocol, the gateway in the emulator, tests), the
studio repo (the engine, the compiler, the editor, the server) and an adapter on the link port
for real hardware (the parked firmware of `link-play-research.md` 5.3, picked up again).

## 1. The constraint

A Game.com's only way out is the link port: the UART (`gc-core/src/uart.rs`) and two
handshake lines each way (`link-play-research.md` section 1). At the BIOS's fastest rate,
about 11 kbaud, that is **about 1,100 bytes a second each way, 18 a frame**. The Game.com
Internet cart went online the same way, through a Hayes modem.

So:

- **The console is a thin client.** It never speaks TCP or TLS. A **gateway** on the other end
  of the link port holds the internet connection and passes compact messages through.
- **The server decides.** The emulator has cheats and memory editing, so the console only says
  what the player intends ("here I am", "say phrase 12"), and the server checks it.
- **Games fit the pipe.** A few updates a second, only what is on the player's screen. Fast
  real-time action is out; echoes, chat and slow-paced shared worlds fit.

```
[Game.com cart] --UART--> [gateway] ==HTTPS / WebSocket==> [server]
                           |- emulator: OnlineGateway, a LinkPeer in gc-host
                           `- real console: an ESP32 adapter on the link port
```

## 2. Echoes

Other players are drawn as ghosts in the scene: no collision, no hit scripts, drawn through
the actor's palette (APAL/DMPL) with every pen light grey, blinking if wanted.

- **Cheap on the link.** One echo is about 5 bytes (x, y, facing, animation frame). At 5
  updates a second that is 25 B/s, so 6 echoes take about 150 B/s. The console moves each
  echo smoothly between updates.
- **Cheap on the console.** About 4-6 echoes a scene: each takes one of the engine's 15 actor
  slots and its drawing time.
- **Live and recorded look the same to the console.** The console streams its own position to
  the gateway and draws the echo positions it gets back. Whether those are other players in the
  room now, or a recording of someone who walked through it yesterday (as in Dark Souls), is
  the server's choice alone. Recording happens there, so the cart needs no RAM for it.
  Recorded echoes also make a quiet server feel lived in.
- **No authority problem.** Echoes don't change the game, so cheating gains nothing; the server
  only checks that positions are plausible.
- **Later:** notes left on the ground from phrases (as in Souls), emotes.

## 3. Chat

- **Bandwidth is trivial**: a 32-character message is about 35 bytes. A second or two of delay
  is fine, so chat works over plain HTTP, polled every second or two.
- **Input.** The engine reads the stylus as a 13x10 grid of cells (`engine.md`, Input), enough
  for A-Z, 0-9, punctuation, space, delete and send in three or four rows. The text box and
  font exist; the text box shows about 4 lines of chat over the scene.
- **Rooms.** Each scene is a room by default, with an optional global channel. The server keeps
  the last 20 or so messages, shown on joining. Names are chosen once, unique, and filtered.
  The server passes only characters the cart's font has.
- **How free the text is** is the real decision:

| Kind | What it needs | Moderation |
|---|---|---|
| Preset phrases ("Hello!", "Follow me") | A menu; 1-2 bytes a message | None |
| Phrase builder ("Beware ___ ahead", from word lists) | Menus and word tables | Almost none |
| Free text | The keyboard, a word filter, rate limits, mute, block and report, admin tools | Ongoing |

Phrases come first: the same message path with no moderation burden. Free text is a per-game
option once the server has its filter and report tools. A public free-text chat is a
user-to-user service; in the UK the Online Safety Act applies to small ones too (a risk
assessment, ways to report and remove content), so check Ofcom's current guidance before
opening one. Phrases largely avoid this.

## 4. Hosting

The console's link (about 1 KB/s) is always the bottleneck, so the server's speed hardly
matters. What matters is whether it can hold connections open:

- **Shared web hosting** (PHP and the like): enough for recorded echoes (upload a path on
  leaving a room, download a few on entering: two requests a room) and for chat (polling).
- **A VPS or any host that runs a program**: needed for live echoes over WebSocket. One small
  Rust server handles hundreds of players.

The server's API is designed so recorded echoes and chat need only HTTP: launch on shared
hosting, add live echoes on a VPS. Open: which kind of host is available.

## 5. Real hardware

An **ESP32** adapter on the link port is the gateway for a real console (better HTTPS and
WebSocket libraries than a Pico W), with a Wi-Fi setup page it serves on first boot. It runs
the same gateway logic as the emulator (`gc-link`, section 6), so the console side, the
protocol and the server are identical. Open questions are those of `link-play-research.md`
section 6: the link port's pinout and voltage, a Compete.com plug, and the baud that runs
reliably on a real console.

## 6. The emulator

No changes are expected in `gc-core`: the UART, the handshake lines, timer 0's baud and
overruns are modelled, and `LinkPort` already handles reset, rewind and state load for every
peer. The new work:

1. **`gc-link`: the protocol and the gateway's logic** (`no_std`, no dependencies), a new
   `online` module:
   - link layer: frames with a CRC, sequence numbers, acknowledgements and retransmission, and
     credits so the gateway never sends faster than the console reads (a byte the console
     misses, for example while a DMA blit holds off its interrupt, is an overrun);
   - session: hello with the cart's program id and version, the gateway's status;
   - messages: own position, echo positions, chat lines and phrase ids, notes;
   - the gateway's state machine without any I/O, as `gc_link::adapter` is for link play, so
     the emulator and the ESP32 run the same code;
   - a fuzz target for the decoder in `fuzz/`.
2. **`gc_host::link::online`: `OnlineGateway`**, a `LinkPeer` built like `ModemPeer`. It holds
   both handshake lines low (the cart can tell a gateway is there) and drops the console's
   session on `unplug()`, so the cart says hello again. Behind it, a `Backend` trait, as the
   modem has `Remote`:
   - `LocalBackend`: in process, deterministic, stepped once a frame. Recorded echoes from a
     file, scripted chat, bots. For scenarios, the studio's offline Play and demos;
   - `NetBackend`: the server over HTTPS and WebSocket, on its own thread with channels, so
     emulation never waits on the network. Its client crates (with `rustls`) go behind a Cargo
     feature of `gc-host`. Replies are untrusted input: size limits, checked parsing, tests
     with truncated and corrupt data.
3. **`gc-cli`**:
   - `run --online local` and a scenario key `online = "local"`, as `modem = true`;
   - checks like `link_sent` (`online_sent`) and injection from the fake server (a chat line
     at frame N, an echo walking a path);
   - a **loopback peer** that echoes bytes, for measuring a UART driver (phase 0);
   - a typing profile for the engine's keyboard, found by the engine's signature rather than
     a cart, since every studio game has the same keyboard.
4. **`gc-desktop`**: an Online window under Tools, in its own module with its own state struct
   (one field on `DesktopApp`): server address, status, traffic, a debug view of messages, the
   account linked with a pairing code. The token goes in the system's credential store or a
   file of its own, not plain settings. Today the modem, Web Link and Link play windows each
   drive their own peer; a single owner of the port makes plugging in one unplug the others.
5. **Release**: list the gateway's public API in `architecture.md` 2.2 and tag `v0.2.0` for the
   studio. Fix this doc as things land.

## 7. The studio

- **Engine**: its own UART driver (the open BIOS has no UART services, and studio games drive
  the hardware themselves), interrupt-driven with rings, in a net bank of its own like the
  motion and text banks. A table of remote entities (about 8 bytes each). Script events:
  connect and its status, send, on message. Echo actors. The chat log overlay, the phrase
  menu, then the keyboard.
- **Timer 0 clash.** Sample effects use timer 0 (`engine.md`, Sound), which is also the UART's
  baud clock. Either samples are off while online, or they move. Phase 0 settles it.
- **Editor**: per scene, Show echoes and how many; per game, chat as phrases or free text, its
  rooms, the phrase list, the server address.
- **Example**: the top-down example (`examples/quest`) gains echoes and chat.
- **Server**: Rust, in the studio repo at first (later it can read the project's world data to
  check moves). Recorded echoes and chat over HTTP, then live echoes over WebSocket, rooms and
  history, SQLite, rate limits, the filter, report and block, admin tools.

## 8. Phases

| Phase | Work | Where | Done when |
|---|---|---|---|
| 0. Measure | Loopback peer; a test ROM with an interrupt-driven UART driver under the engine's drawing; overruns and CPU cost at each baud; the timer 0 clash; a mame-parity check of UART interrupts against DMA | here, studio | A baud is chosen and recorded here |
| 1. Protocol | `gc-link` `online`: framing, session, messages, gateway logic; fuzzed | here | Round trips and corruption tests pass |
| 2. Gateway | `OnlineGateway` with `LocalBackend`; CLI flags and scenario checks; the Online window | here | A scenario: a test ROM sends a chat line and sees an echo |
| 3. Engine and editor | Net bank, echo actors, phrase chat, then the keyboard; editor settings; the top-down example | studio | The example shows echoes and chat with `LocalBackend` under both BIOSes |
| 4. Server | Recorded echoes and chat over HTTP; `NetBackend`; then live echoes over WebSocket | studio, here | Two emulators on two machines see each other through a hosted server |
| 5. Hosting | TLS, account pairing, moderation and admin tools, privacy, deployment | server | A public test server |
| 6. Hardware | ESP32 firmware on `gc-link`, Wi-Fi setup page, the link port's pinout and voltage | adapter | A real console joins the same room as an emulator |
| Later | Notes on the ground, emotes, free-text chat, shared world state | all | |

Phases 0-3 need no server and no internet.

## 9. Open questions

- Which host: shared web hosting or one that runs a program (section 4)?
- The baud a real console runs reliably, and the link port's pinout and voltage (section 5).
- Whether the UART interrupt is held off by DMA blits, as timer 0 is (phase 0).
