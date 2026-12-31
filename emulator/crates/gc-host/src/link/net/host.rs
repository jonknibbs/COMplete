//! The hosting end's wait for the other player: it listens on a port and
//! takes the first connection that says hello as a link-play peer.

use std::io;
use std::net::{SocketAddr, TcpListener};

use super::super::protocol::LinkMode;
use super::NetLink;

/// Most connections a host hears out at once while it waits for a hello.
const MAX_GREETING: usize = 8;

/// Waits for the other end to connect.
#[derive(Debug)]
pub struct NetHost {
    listener: TcpListener,
    mode: LinkMode,
    /// Connections that have not said hello yet.
    greeting: Vec<NetLink>,
    /// Why the last connection turned away was.
    refused: Option<String>,
}

impl NetHost {
    /// Listens on `addr`, for example `0.0.0.0:7457`, to host a link in
    /// `mode`.
    pub fn listen(addr: &str, mode: LinkMode) -> io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        Ok(NetHost {
            listener,
            mode,
            greeting: Vec::new(),
            refused: None,
        })
    }

    /// The address actually bound (port 0 picks a free port).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The link, once a link-play peer has connected and said hello. Call it
    /// often. Anything else that connects (a port scanner, a browser, another
    /// version) is turned away without ending the wait.
    pub fn accept(&mut self) -> io::Result<Option<NetLink>> {
        while self.greeting.len() < MAX_GREETING {
            match self.listener.accept() {
                // The listener's non-blocking flag may carry over; NetLink sets
                // it again either way.
                Ok((stream, _)) => match NetLink::host(stream, self.mode) {
                    Ok(link) => self.greeting.push(link),
                    Err(e) => self.refused = Some(e.to_string()),
                },
                Err(e) => match e.kind() {
                    io::ErrorKind::WouldBlock => break,
                    // It connected and left again before this call.
                    io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::Interrupted => {}
                    _ => return Err(e),
                },
            }
        }
        let mut joined = None;
        for mut link in std::mem::take(&mut self.greeting) {
            link.poll();
            if let Some(why) = link.closed() {
                self.refused = Some(why.to_owned());
            } else if !link.decoder.greeted() {
                self.greeting.push(link);
            } else if joined.is_none() {
                joined = Some(link);
            }
        }
        if joined.is_some() {
            self.greeting.clear();
        }
        Ok(joined)
    }

    /// Why the last connection that was turned away was, if any.
    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{accept, quiet_joiner};
    use super::*;
    use std::io::Write;
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    /// Calls `accept`, which must not find a peer, until `done`.
    fn accept_nobody(host: &mut NetHost, done: impl Fn(&NetHost) -> bool) {
        let start = Instant::now();
        while !done(host) {
            assert!(host.accept().unwrap().is_none());
            assert!(start.elapsed() < Duration::from_secs(2), "{:?}", host.refused());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_peer_that_is_not_link_play_is_turned_away_and_the_host_waits_on() {
        let mut host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime).unwrap();
        let mut stranger = TcpStream::connect(host.local_addr().unwrap()).unwrap();
        stranger.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        accept_nobody(&mut host, |host| host.refused().is_some());
        assert_eq!(
            host.refused(),
            Some("the other end is not a Game.com link-play peer")
        );
        let _joiner = quiet_joiner(&host);
        assert!(accept(&mut host).closed().is_none());
    }

    #[test]
    fn a_silent_connection_neither_takes_the_players_place_nor_stays() {
        let mut host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime).unwrap();
        let _silent = TcpStream::connect(host.local_addr().unwrap()).unwrap();
        accept_nobody(&mut host, |host| host.greeting.len() == 1);
        host.greeting[0].hello_timeout = Duration::from_millis(20);
        accept_nobody(&mut host, |host| host.greeting.is_empty());
        assert!(host.refused().unwrap().contains("did not answer"));

        // A player is let in while another silent connection waits.
        let _silent = TcpStream::connect(host.local_addr().unwrap()).unwrap();
        accept_nobody(&mut host, |host| host.greeting.len() == 1);
        let player = quiet_joiner(&host);
        let link = accept(&mut host);
        assert_eq!(link.peer(), player.local_addr().ok());
    }
}
