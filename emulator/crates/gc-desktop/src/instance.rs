//! One running window. The first instance holds a lock on `instance.lock`
//! beside the settings; a later one (a double-clicked `.tgc`, say) appends
//! what it was asked to open to `open-requests.txt` and exits, and the first
//! instance opens it and comes to the front. Two windows would otherwise
//! write the same settings, battery RAM and library files.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LOCK_NAME: &str = "instance.lock";
const REQUESTS_NAME: &str = "open-requests.txt";
/// How often the first instance looks for requests.
const POLL: Duration = Duration::from_millis(250);
/// How long a later instance waits for the running one to take its request.
const HANDOVER_WAIT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    /// Come to the front.
    Focus,
    /// Open this cartridge, then come to the front.
    Open(PathBuf),
}

/// The running instance's claim, released when the process ends.
pub(crate) struct Instance {
    _lock: File,
    requests: PathBuf,
}

/// What `claim` found.
pub(crate) enum Claim {
    /// This is the only instance.
    First(Instance),
    /// Another instance runs and was handed the request.
    Handed,
    /// The lock could not be used; carry on as a separate window.
    Unavailable(String),
}

/// Claims the instance lock in `dir`, or hands `cart` (or a request to come
/// to the front) to the instance that holds it.
pub(crate) fn claim(dir: &Path, cart: Option<&Path>) -> Claim {
    let requests = dir.join(REQUESTS_NAME);
    let lock = fs::create_dir_all(dir).and_then(|()| {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK_NAME))
    });
    let lock = match lock {
        Ok(lock) => lock,
        Err(error) => return Claim::Unavailable(format!("instance lock: {error}")),
    };
    match lock.try_lock() {
        Ok(()) => {
            // Requests left by a run that ended before reading them are stale.
            let _ = fs::remove_file(&requests);
            Claim::First(Instance {
                _lock: lock,
                requests,
            })
        }
        Err(fs::TryLockError::WouldBlock) => {
            let request = match cart {
                Some(cart) => Request::Open(std::path::absolute(cart).unwrap_or(cart.to_owned())),
                None => Request::Focus,
            };
            if let Err(error) = send(&requests, &request) {
                return Claim::Unavailable(format!("handing over to the running window: {error}"));
            }
            // The running window takes requests within a frame or so. One
            // that is closing never will: once its lock is free, start as
            // the window ourselves (the cartridge is on our command line).
            let deadline = std::time::Instant::now() + HANDOVER_WAIT;
            while std::time::Instant::now() < deadline {
                if !requests.exists() {
                    return Claim::Handed;
                }
                std::thread::sleep(POLL / 5);
                if lock.try_lock().is_ok() {
                    let _ = fs::remove_file(&requests);
                    return Claim::First(Instance {
                        _lock: lock,
                        requests,
                    });
                }
            }
            // Still running but busy: it takes the request when it can.
            Claim::Handed
        }
        Err(fs::TryLockError::Error(error)) => Claim::Unavailable(format!("instance lock: {error}")),
    }
}

/// Appends one request line.
fn send(requests: &Path, request: &Request) -> std::io::Result<()> {
    let line = match request {
        Request::Focus => "focus\n".to_owned(),
        Request::Open(path) => match path.to_str() {
            Some(path) if !path.contains(['\n', '\r']) => format!("open {path}\n"),
            _ => return Err(std::io::Error::other("the path cannot be passed on")),
        },
    };
    let mut file = OpenOptions::new().create(true).append(true).open(requests)?;
    file.write_all(line.as_bytes())
}

impl Instance {
    /// The requests sent since the last call, oldest first.
    pub(crate) fn take_requests(&self) -> Vec<Request> {
        take(&self.requests)
    }

    /// Watches for requests on a thread of its own and wakes the UI when one
    /// arrives, so they are seen even while the window is idle.
    pub(crate) fn watch(&self, ctx: eframe::egui::Context) {
        let requests = self.requests.clone();
        let _ = std::thread::Builder::new()
            .name("instance-requests".to_owned())
            .spawn(move || {
                loop {
                    std::thread::sleep(POLL);
                    if requests.exists() {
                        ctx.request_repaint();
                    }
                }
            });
    }
}

/// Reads and removes the requests file. It is renamed first, so a request
/// appended meanwhile starts a new file instead of being lost.
fn take(requests: &Path) -> Vec<Request> {
    // Checked every frame, so the usual case is one cheap lookup.
    if !requests.exists() {
        return Vec::new();
    }
    let reading = requests.with_extension("reading");
    if fs::rename(requests, &reading).is_err() {
        return Vec::new();
    }
    let text = crate::app_state::read_config_text(&reading).unwrap_or_default();
    let _ = fs::remove_file(&reading);
    text.lines()
        .filter_map(|line| match line.split_once(' ') {
            Some(("open", path)) if !path.is_empty() => Some(Request::Open(PathBuf::from(path))),
            _ if line == "focus" => Some(Request::Focus),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_instance_hands_its_cartridge_to_the_first() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};
        let dir = std::env::temp_dir().join(format!("gamecom-instance-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let Claim::First(first) = claim(&dir, None) else {
            panic!("the first claim gets the lock");
        };
        assert!(first.take_requests().is_empty());
        // The running window takes requests as they come.
        let (sent, received) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let running = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    for request in first.take_requests() {
                        sent.send(request).unwrap();
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                first
            })
        };
        let cart = dir.join("Some Game.tgc");
        assert!(matches!(claim(&dir, Some(&cart)), Claim::Handed));
        assert!(matches!(claim(&dir, None), Claim::Handed));
        assert_eq!(received.recv().unwrap(), Request::Open(cart));
        assert_eq!(received.recv().unwrap(), Request::Focus);
        stop.store(true, Ordering::Relaxed);
        let first = running.join().unwrap();

        // A window that is closing takes nothing: once its lock is free,
        // the later start becomes the window itself.
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        assert!(matches!(claim(&dir, Some(&dir.join("b.tgc"))), Claim::First(_)));
        closing.join().unwrap();
        assert!(!dir.join(REQUESTS_NAME).exists(), "its own request is not left behind");
        fs::remove_dir_all(dir).unwrap();
    }
}
