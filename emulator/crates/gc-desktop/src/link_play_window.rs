//! Tools > Link play: a Compete.com link cable to another emulator over the
//! network (`gc_host::link::net`, `docs/link-play-research.md` step 3). One
//! player hosts on a port, the other joins by address; the consoles then
//! exchange link bytes and handshake changes as on a cable, with the
//! network's latency.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;
use gc_core::System;
use gc_core::system::{CPU_HZ, StopReason};
use gc_host::link::net::{NetHost, NetLink};

/// The port offered for hosting.
const DEFAULT_PORT: u16 = 7457;

/// How long joining waits for the host to answer.
const JOIN_TIMEOUT: Duration = Duration::from_secs(5);

/// CPU cycles between network exchanges: about 1 ms, so the link adds at
/// most a millisecond to the network's latency.
const SLICE_CYCLES: u64 = CPU_HZ / 1000;

enum Connection {
    Idle,
    Hosting(NetHost),
    /// A background thread is connecting to the address.
    Joining(Receiver<Result<TcpStream, String>>),
    Connected(Box<NetLink>),
}

pub(crate) struct LinkPlayWindow {
    pub(crate) open: bool,
    port: String,
    address: String,
    connection: Connection,
    /// The last thing that went wrong, or how the last link ended.
    notice: Option<String>,
    rect: Option<egui::Rect>,
    /// Whether a link turned on the console's wire log, which must be
    /// stopped once the link ends.
    recording: bool,
}

impl Default for LinkPlayWindow {
    fn default() -> Self {
        LinkPlayWindow {
            open: false,
            port: DEFAULT_PORT.to_string(),
            address: String::new(),
            connection: Connection::Idle,
            notice: None,
            rect: None,
            recording: false,
        }
    }
}

impl LinkPlayWindow {
    /// Whether a link is up; frames then run through [`Self::run_frame`].
    pub(crate) fn connected(&self) -> bool {
        matches!(self.connection, Connection::Connected(_))
    }

    /// Runs one frame with the link exchanged about every millisecond, or
    /// `None` when no link is up.
    pub(crate) fn run_frame(&mut self, system: &mut System) -> Option<StopReason> {
        let Connection::Connected(link) = &mut self.connection else {
            if std::mem::take(&mut self.recording) {
                system.link_mut().stop_wire();
            }
            return None;
        };
        self.recording = true;
        // Lines and the wire log in place before the first slice, even on a
        // machine that was just reset, loaded or replaced.
        link.exchange(system.link_mut());
        Some(system.run_frame_sliced(SLICE_CYCLES, &mut |uart| link.exchange(uart)))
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
            Connection::Idle => return,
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
            Connection::Connected(link) => match link.closed() {
                Some(why) => {
                    let why = format!("Link ended: {why}");
                    return self.fail(why);
                }
                None => return,
            },
        };
        self.connection = next;
        self.notice = None;
    }

    fn fail(&mut self, why: String) {
        self.connection = Connection::Idle;
        self.notice = Some(why);
    }

    fn host(&mut self) {
        let Ok(port) = self.port.trim().parse::<u16>() else {
            return self.fail("The port must be a number from 0 to 65535".into());
        };
        match NetHost::listen(&format!("0.0.0.0:{port}")) {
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

    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            self.rect = None;
            return;
        }
        self.poll();
        if !matches!(self.connection, Connection::Idle | Connection::Connected(_)) {
            // Keep polling while waiting for the other player.
            ctx.request_repaint_after(Duration::from_millis(50));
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
            "A link cable to another player's emulator over the network. Both players \
             insert the same game and pick its two-player link mode once connected.",
        );
        ui.weak(
            "Some games give up on a slow link: Mortal Kombat Trilogy needs a round trip \
             under about 70 ms, Scrabble about 30 ms. Joust and Jeopardy! work at any distance.",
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
            Connection::Connected(link) => {
                let status = status_lines(link);
                ui.horizontal(|ui| {
                    ui.colored_label(crate::theme::tokens(ui).ok, "●");
                    ui.label(&status[0]);
                });
                for line in &status[1..] {
                    ui.label(line);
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
    }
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

/// The peer and round trip first, then the byte counts.
fn status_lines(link: &NetLink) -> [String; 2] {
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
    [format!("Linked to {peer}, {rtt}"), counts]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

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

    #[test]
    fn one_player_hosts_the_other_joins_and_either_can_end_it() {
        let mut windows = [LinkPlayWindow::default(), LinkPlayWindow::default()];
        windows[0].port = "0".into();
        windows[0].host();
        let Connection::Hosting(host) = &windows[0].connection else {
            panic!("not hosting: {:?}", windows[0].notice);
        };
        windows[1].address = format!("127.0.0.1:{}", host.local_addr().unwrap().port());
        windows[1].join();
        poll_until(&mut windows, |w| w[0].connected() && w[1].connected());

        let bios = || {
            gc_core::Bios::from_bytes(
                &[0; gc_core::bios::INTERNAL_SIZE],
                &[0; gc_core::bios::KERNEL_SIZE],
            )
            .unwrap()
        };
        let mut systems = [System::new(bios()), System::new(bios())];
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
