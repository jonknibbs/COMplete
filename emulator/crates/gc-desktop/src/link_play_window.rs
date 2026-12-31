//! Tools > Link play: a Compete.com link cable to another emulator over the
//! network (`gc_host::link::net`, `docs/link-play-research.md` steps 3-4).
//! One player hosts on a port, the other joins by address; the consoles then
//! exchange link bytes and handshake changes as on a cable. The host chooses
//! real time (the network's latency is the cable's) or lockstep (a fixed
//! cable delay; the game slows down when the network is slower).
//! Play here instead links one to three more consoles on this computer
//! (`crate::local_link`), drawn beside the first.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;
use gc_core::System;
use gc_core::system::{CPU_HZ, StopReason};
use gc_host::link::net::{NetHost, NetLink};
use gc_host::link::protocol::LinkMode;

use crate::gamepad::PLAYERS;
use crate::local_link::{LocalLink, MAX_CONSOLES, place_name};

/// The port offered for hosting.
const DEFAULT_PORT: u16 = 7457;

/// How long joining waits for the host to answer.
const JOIN_TIMEOUT: Duration = Duration::from_secs(5);

/// CPU cycles between lockstep exchanges (about 0.09 ms, a fifth of a byte at
/// the fastest BIOS rate), as `gc-cli link` measured the games with.
const LOCKSTEP_SLICE: u32 = 512;

/// The lockstep cable delay offered: short enough for every link game
/// measured (Fighters MegaMix desyncs past about 6 ms).
const DEFAULT_DELAY_MS: u32 = 6;

/// The shortest lockstep delay offered: with none, every slice would wait
/// for a round trip.
const MIN_DELAY_MS: u32 = 1;

/// The longest lockstep delay offered.
const MAX_DELAY_MS: u32 = 500;

/// How long a frame waits for the other player before it is left
/// unfinished until the next update. Each emulator runs a frame in one
/// burst, so in lockstep one often waits for the other's next burst; a
/// short wait keeps both at full speed without stalling the window.
const WAIT_BUDGET: Duration = Duration::from_millis(8);

/// How long the other player's game may be silent before the window says so.
/// It pings every second, even while paused.
const QUIET_AFTER: Duration = Duration::from_secs(3);

enum Connection {
    Idle,
    Hosting(NetHost),
    /// A background thread is connecting to the address.
    Joining(Receiver<Result<TcpStream, String>>),
    Connected(Box<NetLink>),
    /// More consoles on this computer.
    Local(Box<LocalLink>),
}

pub(crate) struct LinkPlayWindow {
    pub(crate) open: bool,
    port: String,
    address: String,
    /// Hosting in lockstep rather than real time.
    lockstep: bool,
    /// The lockstep cable delay.
    delay_ms: u32,
    connection: Connection,
    /// The last thing that went wrong, or how the last link ended.
    notice: Option<String>,
    rect: Option<egui::Rect>,
    /// Whether a link turned on the console's wire log, which must be
    /// stopped once the link ends.
    recording: bool,
    /// Play here was clicked: the other consoles start at the next
    /// [`Self::show`], which has the first to copy.
    start_local: bool,
    /// How many consoles Play here links, the first included.
    pub(crate) local_consoles: usize,
}

impl Default for LinkPlayWindow {
    fn default() -> Self {
        LinkPlayWindow {
            open: false,
            port: DEFAULT_PORT.to_string(),
            address: String::new(),
            lockstep: true,
            delay_ms: DEFAULT_DELAY_MS,
            connection: Connection::Idle,
            notice: None,
            rect: None,
            recording: false,
            start_local: false,
            local_consoles: 2,
        }
    }
}

impl LinkPlayWindow {
    /// Whether a link is up; frames then run through [`Self::run_frame`].
    pub(crate) fn connected(&self) -> bool {
        matches!(self.connection, Connection::Connected(_) | Connection::Local(_))
    }

    /// Whether the link is to another machine, which must stay in step.
    pub(crate) fn remote(&self) -> bool {
        matches!(self.connection, Connection::Connected(_))
    }

    /// The other consoles, while playing here.
    pub(crate) fn local_mut(&mut self) -> Option<&mut LocalLink> {
        match &mut self.connection {
            Connection::Local(local) => Some(local),
            _ => None,
        }
    }

    /// Splits the held buttons between the consoles while playing here
    /// (see [`LocalLink::route_buttons`]); otherwise the first gets them all.
    pub(crate) fn route_buttons(&mut self, keyboard: u16, pads: [u16; PLAYERS]) -> u16 {
        match self.local_mut() {
            Some(local) => local.route_buttons(keyboard, pads),
            None => pads.iter().fold(keyboard, |all, &held| all | held),
        }
    }

    /// Runs one frame with the link exchanging inside it, or `None` when no
    /// link is up. In lockstep the frame may stop early to wait for the
    /// other player; the next call carries on with it.
    pub(crate) fn run_frame(&mut self, system: &mut System) -> Option<StopReason> {
        if let Connection::Local(local) = &self.connection
            && !local.same_machine(system)
        {
            self.end("The first console's cartridge or BIOS changed, so the others were unplugged");
        }
        let link = match &mut self.connection {
            Connection::Connected(link) => link,
            Connection::Local(local) => {
                self.recording = true;
                return Some(local.run_frame(system));
            }
            _ => {
                if std::mem::take(&mut self.recording) {
                    system.link_mut().stop_wire();
                }
                return None;
            }
        };
        self.recording = true;
        let started = Instant::now();
        loop {
            let reason = system.run_frame_linked(&mut |uart, now| link.step(uart, now));
            let waited = started.elapsed();
            if !link.waiting() || waited >= WAIT_BUDGET {
                return Some(reason);
            }
            // Wakes when the other player's slice arrives. At most a
            // millisecond at a time, so a send the socket could not take
            // whole is retried by the next step.
            link.wait_for_data((WAIT_BUDGET - waited).min(Duration::from_millis(1)));
        }
    }

    /// Whether the last frame stopped early to wait for the other player:
    /// the next [`Self::run_frame`] carries on with it.
    pub(crate) fn waiting(&self) -> bool {
        matches!(&self.connection, Connection::Connected(link) if link.waiting())
    }

    /// The mode a hosted link runs in.
    fn mode(&self) -> LinkMode {
        if !self.lockstep {
            return LinkMode::RealTime;
        }
        let cycles = u64::from(self.delay_ms.clamp(MIN_DELAY_MS, MAX_DELAY_MS)) * CPU_HZ / 1000;
        LinkMode::Lockstep {
            slice: LOCKSTEP_SLICE,
            delay: cycles.div_ceil(u64::from(LOCKSTEP_SLICE)) as u32,
        }
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.end("Disconnected");
        self.notice = None;
        self.rect = None;
    }

    /// Drops the link or stops waiting for one.
    fn end(&mut self, why: &str) {
        if let Connection::Connected(link) = &mut self.connection {
            link.disconnect();
        }
        if !matches!(self.connection, Connection::Idle) {
            self.notice = Some(why.to_owned());
        }
        self.connection = Connection::Idle;
    }

    /// Takes a waiting player, a finished join, or the end of the link.
    fn poll(&mut self) {
        let next = match &mut self.connection {
            Connection::Idle | Connection::Local(_) => return,
            Connection::Hosting(host) => match host.accept() {
                Ok(Some(link)) => Connection::Connected(Box::new(link)),
                Ok(None) => return,
                Err(e) => return self.fail(format!("Hosting failed: {e}")),
            },
            Connection::Joining(result) => match result.try_recv() {
                Ok(Ok(stream)) => match NetLink::new(stream) {
                    Ok(link) => Connection::Connected(Box::new(link)),
                    Err(e) => return self.fail(format!("Joining failed: {e}")),
                },
                Ok(Err(e)) => return self.fail(e),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => return self.fail("Joining failed".into()),
            },
            Connection::Connected(link) => {
                // Answer pings and read what arrived even while paused.
                link.poll();
                let Some(why) = link.closed() else {
                    return;
                };
                let why = format!("Link ended: {why}");
                return self.fail(why);
            }
        };
        self.connection = next;
        self.notice = None;
    }

    /// Starts the other consoles as twins of `system`.
    fn start_local_link(&mut self, system: Option<&mut System>) {
        let Some(system) = system else {
            return self.fail("Start a game first: the other consoles copy it".into());
        };
        match LocalLink::start(system, self.local_consoles) {
            Ok(local) => {
                self.connection = Connection::Local(Box::new(local));
                self.notice = None;
            }
            Err(e) => self.fail(e),
        }
    }

    fn fail(&mut self, why: String) {
        self.connection = Connection::Idle;
        self.notice = Some(why);
    }

    /// Hosts for players on other computers.
    fn host(&mut self) {
        self.host_on("0.0.0.0");
    }

    /// Hosts on one of this computer's addresses. The tests use loopback:
    /// listening anywhere else makes Windows Firewall ask about each new
    /// test binary.
    fn host_on(&mut self, ip: &str) {
        let Ok(port) = self.port.trim().parse::<u16>() else {
            return self.fail("The port must be a number from 0 to 65535".into());
        };
        match NetHost::listen(&format!("{ip}:{port}"), self.mode()) {
            Ok(host) => {
                self.connection = Connection::Hosting(host);
                self.notice = None;
            }
            Err(e) => self.fail(format!("Could not host on port {port}: {e}")),
        }
    }

    fn join(&mut self) {
        let address = self.address.trim().to_owned();
        let target = if address.contains(':') {
            address
        } else {
            format!("{address}:{DEFAULT_PORT}")
        };
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(connect(&target));
        });
        self.connection = Connection::Joining(receive);
        self.notice = None;
    }

    pub(crate) fn blocks_pointer(&self, ctx: &egui::Context) -> bool {
        self.open
            && self.rect.is_some_and(|rect| {
                ctx.input(|input| {
                    input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| rect.contains(pos))
                })
            })
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, system: Option<&mut System>) {
        if !self.open {
            self.rect = None;
            return;
        }
        if std::mem::take(&mut self.start_local) {
            self.start_local_link(system);
        }
        self.poll();
        match self.connection {
            // Keep polling while waiting for the other player.
            Connection::Hosting(_) | Connection::Joining(_) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            // A paused console draws nothing by itself, but the other
            // player's pings still need answers.
            Connection::Connected(_) => ctx.request_repaint_after(Duration::from_millis(100)),
            Connection::Idle | Connection::Local(_) => {}
        }
        let mut open = self.open;
        self.rect = egui::Window::new("Link play")
            .open(&mut open)
            .default_width(380.0)
            .show(ctx, |ui| self.ui(ui))
            .map(|response| response.response.rect);
        if !open {
            self.close();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "A link cable to another player's emulator over the network, or to more \
             consoles beside this one. Every console plays the same game; pick its link \
             mode once connected.",
        );
        ui.weak(
            "In real time some games give up on a slow link: Mortal Kombat Trilogy needs a \
             round trip under about 70 ms, Scrabble about 30 ms. Lockstep fixes the cable's \
             delay instead, and the game slows down when the network is slower than that.",
        );
        ui.separator();
        match &self.connection {
            Connection::Idle => self.idle_ui(ui),
            Connection::Hosting(host) => {
                let port = host.local_addr().map_or(0, |addr| addr.port());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!(
                        "Waiting on port {port}: the other player joins with this \
                         computer's address and that port."
                    ));
                });
                if let Some(why) = host.refused() {
                    ui.weak(format!("Turned a connection away: {why}."));
                }
                if ui.button("Stop hosting").clicked() {
                    self.end("Stopped hosting");
                }
            }
            Connection::Joining(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Connecting to {}…", self.address.trim()));
                });
                if ui.button("Cancel").clicked() {
                    self.end("Cancelled");
                }
            }
            Connection::Local(local) => {
                let consoles = local.consoles();
                let keyboard = place_name(local.selected(), consoles);
                ui.horizontal(|ui| {
                    ui.colored_label(crate::theme::tokens(ui).ok, "●");
                    ui.label(local_status(consoles));
                });
                ui.label(format!(
                    "The keyboard plays the {keyboard} screen: click a screen to choose. \
                     {}",
                    controllers_text(consoles)
                ));
                if ui.button("Unplug").clicked() {
                    self.end("Unplugged the other consoles");
                }
            }
            Connection::Connected(link) => {
                let status = status_lines(link);
                ui.horizontal(|ui| {
                    ui.colored_label(crate::theme::tokens(ui).ok, "●");
                    ui.label(&status[0]);
                });
                for line in &status[1..] {
                    ui.label(line);
                }
                if let Some(warning) = quiet_warning(link.silent_for()) {
                    ui.colored_label(ui.visuals().warn_fg_color, warning);
                }
                if ui.button("Disconnect").clicked() {
                    self.end("Disconnected");
                }
            }
        }
        if let Some(notice) = &self.notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice);
        }
    }

    fn idle_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.lockstep, "Lockstep").on_hover_text(
                "Both emulators keep in step, so every game links; the joining player \
                 gets the host's choice",
            );
            ui.add_enabled(
                self.lockstep,
                egui::DragValue::new(&mut self.delay_ms)
                    .range(MIN_DELAY_MS..=MAX_DELAY_MS)
                    .suffix(" ms cable delay"),
            )
            .on_hover_text(
                "Keep it above the network's one-way delay, or the game slows down. \
                 Mortal Kombat Trilogy links up to about 33 ms, Scrabble 14 ms",
            );
        });
        ui.horizontal(|ui| {
            ui.label("Port");
            ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(60.0));
            if ui
                .button("Host")
                .on_hover_text("Wait for the other player to join this computer")
                .clicked()
            {
                self.host();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Address");
            ui.add(
                egui::TextEdit::singleline(&mut self.address)
                    .hint_text("host or host:port")
                    .desired_width(180.0),
            );
            if ui
                .add_enabled(!self.address.trim().is_empty(), egui::Button::new("Join"))
                .on_hover_text("Connect to a player who is hosting")
                .clicked()
            {
                self.join();
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .button("Play here")
                .on_hover_text(
                    "Start more consoles beside this one, as it is now, joined by link \
                     cables: a player each on one computer",
                )
                .clicked()
            {
                self.start_local = true;
            }
            ui.add(
                egui::DragValue::new(&mut self.local_consoles)
                    .range(2..=MAX_CONSOLES)
                    .suffix(" consoles"),
            )
            .on_hover_text(
                "Two is the Compete.com cable, for any link game. Three or four make a \
                 ring, for homebrew made for it; retail games link two only",
            );
        });
    }
}

/// The first line of the status while playing here.
fn local_status(consoles: usize) -> String {
    let count = ["Two", "Three", "Four"][consoles.clamp(2, MAX_CONSOLES) - 2];
    format!("{count} consoles linked on this computer")
}

/// Which controller plays which console while playing here.
fn controllers_text(consoles: usize) -> String {
    if consoles == 2 {
        return "The first controller plays the left console and the others the right.".into();
    }
    let places: Vec<&str> = (0..consoles).map(|n| place_name(n, consoles)).collect();
    format!(
        "Controllers play the consoles in order: {}, then {}; any more play the last.",
        places[..consoles - 1].join(", "),
        places[consoles - 1]
    )
}

/// Connects to `target` (`host:port`), trying each address it resolves to.
fn connect(target: &str) -> Result<TcpStream, String> {
    let addresses: Vec<SocketAddr> = target
        .to_socket_addrs()
        .map_err(|e| format!("Could not find {target}: {e}"))?
        .collect();
    let mut last = format!("Could not find {target}");
    for address in addresses {
        match TcpStream::connect_timeout(&address, JOIN_TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = format!("Could not connect to {address}: {e}"),
        }
    }
    Err(last)
}

/// Says that the other player's game has gone quiet, once it has.
fn quiet_warning(silent: Duration) -> Option<String> {
    (silent >= QUIET_AFTER).then(|| {
        format!(
            "The other player's game has not responded for {} s. The link ends after a \
             minute, or press Disconnect.",
            silent.as_secs()
        )
    })
}

/// The peer and round trip first, then the mode and the byte counts.
fn status_lines(link: &NetLink) -> [String; 3] {
    let peer = link
        .peer()
        .map_or("the other player".to_owned(), |addr| addr.to_string());
    let rtt = link.rtt().map_or("measuring round trip".to_owned(), |rtt| {
        format!("round trip {:.0} ms", rtt.as_secs_f64() * 1000.0)
    });
    let stats = link.stats();
    let mut counts = format!(
        "Sent {} bytes, received {}",
        stats.bytes_sent, stats.bytes_received
    );
    if stats.dropped > 0 {
        counts += &format!(" ({} arrived with the receiver off)", stats.dropped);
    }
    let mode = match link.mode() {
        None => "Waiting for the host's settings…".to_owned(),
        Some(LinkMode::RealTime) => "Real time: the cable's delay is the network's".to_owned(),
        Some(LinkMode::Lockstep { slice, delay }) => {
            let ms = f64::from(slice) * f64::from(delay) * 1000.0 / CPU_HZ as f64;
            let waiting = if link.waiting() {
                "; waiting for the other player"
            } else {
                ""
            };
            format!("Lockstep, {ms:.0} ms cable delay{waiting}")
        }
    };
    [format!("Linked to {peer}, {rtt}"), mode, counts]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll_until(windows: &mut [LinkPlayWindow; 2], done: impl Fn(&[LinkPlayWindow; 2]) -> bool) {
        let start = Instant::now();
        while !done(windows) {
            assert!(start.elapsed() < Duration::from_secs(5), "timed out");
            for window in windows.iter_mut() {
                window.poll();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Two windows linked over localhost, the first hosting.
    fn linked(lockstep: bool, delay_ms: u32) -> [LinkPlayWindow; 2] {
        let mut windows = [LinkPlayWindow::default(), LinkPlayWindow::default()];
        windows[0].port = "0".into();
        windows[0].lockstep = lockstep;
        windows[0].delay_ms = delay_ms;
        windows[0].host_on("127.0.0.1");
        let Connection::Hosting(host) = &windows[0].connection else {
            panic!("not hosting: {:?}", windows[0].notice);
        };
        windows[1].address = format!("127.0.0.1:{}", host.local_addr().unwrap().port());
        windows[1].join();
        poll_until(&mut windows, |w| w[0].connected() && w[1].connected());
        windows
    }

    fn zero_bios_system() -> System {
        System::new(
            gc_core::Bios::from_bytes(
                &[0; gc_core::bios::INTERNAL_SIZE],
                &[0; gc_core::bios::KERNEL_SIZE],
            )
            .unwrap(),
        )
    }

    #[test]
    fn playing_both_here_runs_frames_through_the_second_console_until_unplugged() {
        let mut window = LinkPlayWindow::default();
        window.start_local_link(None);
        assert!(!window.connected(), "nothing to copy without a game");
        let mut system = zero_bios_system();
        window.start_local_link(Some(&mut system));
        assert!(window.connected() && window.local_mut().is_some());
        assert_eq!(window.run_frame(&mut system), Some(StopReason::Done));
        assert_eq!(system.frame(), 1);
        window.end("Unplugged");
        assert_eq!(window.run_frame(&mut system), None);
        assert_eq!(window.route_buttons(1, [2, 4, 8, 16]), 31);
    }

    #[test]
    fn playing_here_links_as_many_consoles_as_chosen() {
        let mut window = LinkPlayWindow {
            local_consoles: 4,
            ..Default::default()
        };
        let mut system = zero_bios_system();
        window.start_local_link(Some(&mut system));
        assert_eq!(window.local_mut().map(|local| local.consoles()), Some(4));
        assert_eq!(window.run_frame(&mut system), Some(StopReason::Done));
        assert_eq!(local_status(4), "Four consoles linked on this computer");
        assert!(!controllers_text(3).contains("bottom right"));
        assert!(controllers_text(4).ends_with("then bottom right; any more play the last."));
    }

    #[test]
    fn in_lockstep_each_waits_for_the_other_and_both_get_there() {
        let mut windows = linked(true, DEFAULT_DELAY_MS);
        let mut systems = [zero_bios_system(), zero_bios_system()];
        // Only the host runs: it soon waits for the joining player.
        for _ in 0..3 {
            windows[0].run_frame(&mut systems[0]);
        }
        assert!(
            systems[0].frame() < 3,
            "ran ahead to frame {}",
            systems[0].frame()
        );
        let start = Instant::now();
        while systems.iter().any(|s| s.frame() < 30) {
            assert!(start.elapsed() < Duration::from_secs(10), "stuck");
            for (window, system) in windows.iter_mut().zip(systems.iter_mut()) {
                if system.frame() < 30 {
                    window.run_frame(system);
                }
            }
        }
        let status = status_lines(match &windows[1].connection {
            Connection::Connected(link) => link,
            _ => panic!("not connected"),
        });
        assert!(status[1].starts_with("Lockstep, 6 ms"), "{}", status[1]);
    }

    /// How long each end takes to run `frames` frames, each on its own
    /// thread and paced as the desktop paces them at 60 fps (a waiting
    /// frame keeps its deadline and carries on at the next update, about a
    /// millisecond later). Both keep running until both are done, since
    /// each needs the other; `None` if an end is not done in ten seconds.
    fn time_for(delay_ms: u32, frames: u64) -> [Option<Duration>; 2] {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let windows = linked(true, delay_ms);
        let finished = Arc::new(AtomicUsize::new(0));
        let period = Duration::from_secs_f64(1.0 / 60.0);
        let ends = windows.map(|mut window| {
            let finished = Arc::clone(&finished);
            std::thread::spawn(move || {
                let mut system = zero_bios_system();
                let start = Instant::now();
                let mut deadline = start;
                let mut took = None;
                while finished.load(Ordering::SeqCst) < 2
                    && start.elapsed() < Duration::from_secs(10)
                {
                    if Instant::now() >= deadline {
                        window.run_frame(&mut system);
                        if !window.waiting() {
                            deadline += period;
                        }
                    }
                    if took.is_none() && system.frame() >= frames {
                        took = Some(start.elapsed());
                        finished.fetch_add(1, Ordering::SeqCst);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                took
            })
        });
        ends.map(|end| end.join().unwrap())
    }

    #[test]
    fn lockstep_on_a_fast_network_runs_both_ends_at_full_speed() {
        // 60 frames take a second at full speed; a crawl (as with no delay
        // at all) takes several. Slack for a loaded machine.
        for delay in [MIN_DELAY_MS, DEFAULT_DELAY_MS] {
            let took = time_for(delay, 60);
            assert!(
                took.iter()
                    .all(|t| t.is_some_and(|t| t < Duration::from_millis(2500))),
                "delay {delay} ms: {took:?}"
            );
        }
    }

    #[test]
    fn one_player_hosts_the_other_joins_and_either_can_end_it() {
        let mut windows = linked(false, DEFAULT_DELAY_MS);
        let mut systems = [zero_bios_system(), zero_bios_system()];
        for (window, system) in windows.iter_mut().zip(systems.iter_mut()) {
            assert_eq!(window.run_frame(system), Some(StopReason::Done));
            assert_eq!(system.frame(), 1);
        }

        windows[0].end("Disconnected");
        assert!(!windows[0].connected());
        assert_eq!(
            windows[0].run_frame(&mut systems[0]),
            None,
            "plain frames again"
        );
        let start = Instant::now();
        while windows[1].connected() {
            assert!(start.elapsed() < Duration::from_secs(5), "B never noticed");
            windows[1].run_frame(&mut systems[1]);
            windows[1].poll();
        }
        assert!(
            windows[1]
                .notice
                .as_ref()
                .unwrap()
                .starts_with("Link ended")
        );
    }

    #[test]
    fn a_connected_window_keeps_polling_while_the_game_is_paused() {
        let mut windows = linked(true, DEFAULT_DELAY_MS);
        windows[0].open = true;
        let ctx = egui::Context::default();
        let mut repaint_delay = || {
            let output = ctx.run(egui::RawInput::default(), |ctx| windows[0].show(ctx, None));
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        // The first passes repaint at once while the window fades in.
        let settled = (0..200).map(|_| repaint_delay()).find(|delay| !delay.is_zero());
        let delay = settled.expect("the window settles");
        assert!(delay <= Duration::from_millis(100), "{delay:?}");
    }

    #[test]
    fn a_quiet_player_is_pointed_out_after_a_few_missed_pings() {
        assert_eq!(quiet_warning(Duration::from_millis(1500)), None);
        let warning = quiet_warning(Duration::from_secs(12)).unwrap();
        assert!(warning.contains("12 s"), "{warning}");
    }

    #[test]
    fn a_bad_port_or_address_is_reported() {
        let mut window = LinkPlayWindow {
            port: "70000".into(),
            ..Default::default()
        };
        window.host();
        assert!(window.notice.as_ref().unwrap().contains("port"));
        // Nothing listens on port 1: refused at once, no DNS needed.
        window.address = "127.0.0.1:1".into();
        window.join();
        let start = Instant::now();
        while matches!(window.connection, Connection::Joining(_)) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "join never finished"
            );
            window.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!window.connected());
        assert!(window.notice.as_ref().unwrap().contains("127.0.0.1:1"));
    }
}
