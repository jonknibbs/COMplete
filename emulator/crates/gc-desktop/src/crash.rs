//! The crash handler: when the app panics it saves a report (what failed,
//! where, a backtrace and the end of the log) in `crashes/` beside the
//! settings, then offers to open that folder. A panic on another thread
//! (audio, say) is reported too, without the dialog, as the app may go on.

use std::cell::Cell;
use std::fs;
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::about::APP_NAME;

pub(crate) const DIR_NAME: &str = "crashes";

/// No dialogs: nobody is there to answer them (the package script's start
/// check). Reports are still saved.
static QUIET: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// This thread catches its panics and carries on (see `expecting_panics`).
    static EXPECTED: Cell<bool> = const { Cell::new(false) };
}

/// Shows no dialogs from now on.
pub(crate) fn set_quiet() {
    QUIET.store(true, Ordering::Relaxed);
}

/// Whether dialogs are off (`set_quiet`).
pub(crate) fn quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

/// Runs `work`, which catches its own panics: those are not crashes, so no
/// report is saved for them (the default message still reaches the log).
pub(crate) fn expecting_panics<T>(work: impl FnOnce() -> T) -> T {
    let before = EXPECTED.replace(true);
    let result = work();
    EXPECTED.set(before);
    result
}

/// Installs the handler; reports go to `dir`. The default handler still
/// runs first, so the message also reaches stderr (and the log).
pub(crate) fn install(dir: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        if EXPECTED.get() {
            return;
        }
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("unnamed").to_owned();
        let text = report(
            &message(info),
            &info.location().map(ToString::to_string).unwrap_or_default(),
            &thread,
            &std::backtrace::Backtrace::force_capture().to_string(),
            crate::app_log::tail(40).as_deref(),
        );
        let saved = save(&dir, &text);
        // `eprintln!` would panic again if the log cannot be written.
        let _ = match &saved {
            Ok(path) => writeln!(std::io::stderr(), "Crash report saved to {}", path.display()),
            Err(error) => writeln!(std::io::stderr(), "Could not save the crash report: {error}"),
        };
        if thread == "main" && !quiet() {
            tell_the_user(saved.as_deref().ok());
        }
    }));
}

/// The panic's message, whatever its payload type.
fn message(info: &PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".to_owned())
}

/// The text of a crash report.
pub(crate) fn report(
    message: &str,
    location: &str,
    thread: &str,
    backtrace: &str,
    log_tail: Option<&str>,
) -> String {
    let mut text = format!(
        "{APP_NAME} crash report\n\n{}\
         Thread: {thread}\nError: {message}\nAt: {location}\n\nBacktrace:\n{backtrace}\n",
        crate::app_log::header()
    );
    if let Some(log) = log_tail {
        text.push_str("\nEnd of the log:\n");
        text.push_str(log);
        text.push('\n');
    }
    text
}

/// Writes `text` to a new `crash-<time>.txt` in `dir`.
pub(crate) fn save(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut path = dir.join(format!("crash-{stamp}.txt"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("crash-{stamp}-{n}.txt"));
        n += 1;
    }
    fs::write(&path, text)?;
    Ok(path)
}

/// Says the app has stopped and offers to show the report.
fn tell_the_user(report: Option<&Path>) {
    let dialog = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(format!("{APP_NAME} has stopped"));
    let Some(report) = report else {
        dialog
            .set_description(format!(
                "{APP_NAME} ran into a problem and has to close. A crash report \
                 could not be saved."
            ))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
        return;
    };
    let open = dialog
        .set_description(format!(
            "{APP_NAME} ran into a problem and has to close.\n\nA crash report was \
             saved as {}.\n\nOpen its folder?",
            report.display()
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    if open == rfd::MessageDialogResult::Yes {
        show_in_folder(report);
    }
}

/// Opens the folder that holds `file`, with the file selected where the
/// system file manager can do that.
pub(crate) fn show_in_folder(file: &Path) {
    #[cfg(windows)]
    let result = {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(file);
        std::process::Command::new("explorer").arg(select).spawn()
    };
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg("-R").arg(file).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let result = std::process::Command::new("xdg-open")
        .arg(file.parent().unwrap_or(file))
        .spawn();
    if let Err(error) = result {
        eprintln!("Could not open the folder of {}: {error}", file.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_names_the_error_and_is_saved_under_a_new_name_each_time() {
        let text = report(
            "index out of bounds",
            "src/ui.rs:10:5",
            "main",
            "0: gc_desktop::main",
            Some("last log line"),
        );
        for part in [
            "crash report",
            "build ",
            "Thread: main",
            "Error: index out of bounds",
            "At: src/ui.rs:10:5",
            "0: gc_desktop::main",
            "End of the log:\nlast log line",
        ] {
            assert!(text.contains(part), "{part:?} missing from:\n{text}");
        }
        let dir = std::env::temp_dir().join(format!("gamecom-crash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let first = save(&dir, &text).unwrap();
        let second = save(&dir, &text).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&second).unwrap(), text);
        fs::remove_dir_all(dir).unwrap();
    }
}
