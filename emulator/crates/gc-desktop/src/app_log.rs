//! The log file. Release builds on Windows have no console window
//! (`windows_subsystem = "windows"`), so everything the app writes to stderr
//! goes to `logs/gc-desktop.log` beside the settings instead. The log of the
//! run before is kept as `gc-desktop.old.log`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use crate::about::APP_NAME;

pub(crate) const DIR_NAME: &str = "logs";
#[cfg_attr(not(all(windows, not(debug_assertions))), allow(dead_code))]
const FILE_NAME: &str = "gc-desktop.log";
#[cfg_attr(not(all(windows, not(debug_assertions))), allow(dead_code))]
const OLD_FILE_NAME: &str = "gc-desktop.old.log";

/// When `main` started, for the startup time.
static STARTED: OnceLock<Instant> = OnceLock::new();
/// The log file in use, if stderr goes to one.
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Notes the time `main` started.
pub(crate) fn mark_start() {
    STARTED.get_or_init(Instant::now);
}

/// Milliseconds since `mark_start`.
pub(crate) fn since_start_ms() -> u128 {
    STARTED.get_or_init(Instant::now).elapsed().as_millis()
}

/// The log file stderr goes to, if any.
pub(crate) fn path() -> Option<&'static Path> {
    LOG_PATH.get().map(PathBuf::as_path)
}

/// The first lines of a log: what ran, and where.
pub(crate) fn header() -> String {
    format!(
        "{APP_NAME} {} (build {}) on {} {}, started {}\n",
        env!("CARGO_PKG_VERSION"),
        env!("GC_BUILD_HASH"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
    )
}

/// Starts a new log in `dir`, keeping the previous one as the old log
/// (only release builds on Windows use a log file).
#[cfg_attr(not(all(windows, not(debug_assertions))), allow(dead_code))]
pub(crate) fn open(dir: &Path) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    if path.exists() {
        // The old log is only a convenience: a failure here must not stop
        // the new one.
        let _ = fs::rename(&path, dir.join(OLD_FILE_NAME));
    }
    let mut file = File::create(&path)?;
    file.write_all(header().as_bytes())?;
    Ok((file, path))
}

/// Sends stderr to a new log in `dir` when there is no console to show it
/// (release builds on Windows). Elsewhere stderr is left alone.
pub(crate) fn redirect_stderr(dir: &Path) {
    #[cfg(all(windows, not(debug_assertions)))]
    #[allow(unsafe_code, reason = "Win32 has no safe call to replace the stderr handle")]
    {
        use std::os::windows::io::IntoRawHandle;
        unsafe extern "system" {
            fn SetStdHandle(std_handle: u32, handle: *mut core::ffi::c_void) -> i32;
        }
        const STD_ERROR_HANDLE: u32 = -12i32 as u32;
        let Ok((mut file, path)) = open(dir) else {
            return;
        };
        // Through a pipe: a thread copies it into the file and ignores write
        // errors, as `eprintln!` panics when a write fails (a full disk, a
        // pulled USB stick), which a file handle would let happen.
        let Ok((mut reader, writer)) = io::pipe() else {
            return;
        };
        let copier = std::thread::Builder::new()
            .name("log".to_owned())
            .spawn(move || {
                use std::io::Read;
                let mut buffer = [0u8; 4096];
                while let Ok(count @ 1..) = reader.read(&mut buffer) {
                    let _ = file.write_all(&buffer[..count]);
                }
            });
        if copier.is_err() {
            return;
        }
        // The pipe's write end stays open for the life of the process: Rust's
        // stderr looks the handle up on each write.
        let handle = writer.into_raw_handle();
        // SAFETY: `handle` is a valid, open pipe handle that is never closed.
        if unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) } != 0 {
            let _ = LOG_PATH.set(path);
        }
    }
    #[cfg(not(all(windows, not(debug_assertions))))]
    let _ = dir;
}

/// The last `lines` lines of the log, for a crash report.
pub(crate) fn tail(lines: usize) -> Option<String> {
    let text = fs::read_to_string(path()?).ok()?;
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    Some(all[start..].join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_log_starts_with_the_header_and_keeps_the_last_one() {
        let dir = std::env::temp_dir().join(format!("gamecom-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mut first, path) = open(&dir).unwrap();
        writeln!(first, "first run").unwrap();
        drop(first);
        let (_, again) = open(&dir).unwrap();
        assert_eq!(path, again);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(APP_NAME) && text.contains("build "), "{text}");
        assert!(!text.contains("first run"));
        let old = fs::read_to_string(dir.join(OLD_FILE_NAME)).unwrap();
        assert!(old.contains("first run"));
        fs::remove_dir_all(dir).unwrap();
    }
}
