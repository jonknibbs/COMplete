//! Checking for a newer release: once a day at startup, when the player has
//! agreed to it, and from Help > Check for updates. A check asks GitHub for
//! the repository's latest release and reads its version from the redirect,
//! so nothing but that version is fetched, and nothing is ever downloaded or
//! installed: a newer version is offered with a link to its release page.
//!
//! The question whether to check is asked once: on the welcome guide's last
//! step for a new player, or in a small window for anyone else.

use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;

use crate::about::{APP_NAME, VERSION};
use crate::theme::{self, space};
use crate::toast::{ToastKind, Toasts};
use crate::version::Version;

/// The GitHub repository releases are published in.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Seconds between automatic checks.
const DAY: u64 = 24 * 60 * 60;
/// How long a check may take, all told.
const TIMEOUT: Duration = Duration::from_secs(15);

/// What the settings file keeps for the update check.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct UpdateSettings {
    /// Whether to check once a day at startup; `None` until the player has
    /// been asked.
    pub check: Option<bool>,
    /// When the last automatic check started, in seconds since 1970.
    pub last_check: Option<u64>,
    /// A newer version the player chose to skip: not offered again.
    pub skipped: Option<Version>,
}

impl UpdateSettings {
    /// Reads one settings line; `None` for a name that is not the update
    /// check's.
    pub(crate) fn read(
        &mut self,
        name: &str,
        value: &str,
        line_no: usize,
    ) -> Option<Result<(), String>> {
        let value = value.trim();
        let invalid = || format!("line {line_no} has an invalid {name}");
        let result = match name {
            "update_check" => match value {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            }
            .map(|check| self.check = Some(check))
            .ok_or_else(|| format!("line {line_no} must be true or false")),
            "update_last_check" => value
                .parse()
                .map(|seconds| self.last_check = Some(seconds))
                .map_err(|_| invalid()),
            "update_skipped" => Version::parse(value)
                .map(|version| self.skipped = Some(version))
                .ok_or_else(invalid),
            _ => return None,
        };
        Some(result)
    }

    /// Writes the lines `read` reads, leaving out what is unset.
    pub(crate) fn serialize(&self, out: &mut String) {
        if let Some(check) = self.check {
            out.push_str(&format!("update_check={check}\n"));
        }
        if let Some(seconds) = self.last_check {
            out.push_str(&format!("update_last_check={seconds}\n"));
        }
        if let Some(version) = self.skipped {
            out.push_str(&format!("update_skipped={version}\n"));
        }
    }

    /// Whether the check at startup is due: the player agreed to it, and a
    /// day has passed since the last one (or the clock went back).
    fn due(&self, now: u64) -> bool {
        self.check == Some(true)
            && self
                .last_check
                .is_none_or(|last| last > now || now - last >= DAY)
    }
}

/// Why a check found no version.
#[derive(Debug)]
enum CheckError {
    /// No answer from github.com (offline, a timeout, a TLS failure).
    Unreachable(String),
    /// GitHub answered without naming a release (none yet, an error page).
    NoRelease(String),
}

impl CheckError {
    /// What went wrong, for the log.
    fn detail(&self) -> &str {
        match self {
            Self::Unreachable(detail) | Self::NoRelease(detail) => detail,
        }
    }
}

/// A check running on its own thread.
struct Pending {
    answer: mpsc::Receiver<Result<Version, CheckError>>,
    /// Asked for from the menu: the result is always reported.
    manual: bool,
}

#[derive(Default)]
pub(crate) struct UpdateCheck {
    pending: Option<Pending>,
    /// A newer release, offered until the player answers.
    offer: Option<Version>,
}

impl UpdateCheck {
    /// At startup: starts the daily check when it is due. Returns whether
    /// the settings changed (the time of this check), to be saved.
    pub(crate) fn on_startup(
        &mut self,
        ctx: &egui::Context,
        settings: &mut UpdateSettings,
    ) -> bool {
        let now = now();
        if !settings.due(now) {
            return false;
        }
        settings.last_check = Some(now);
        self.start(ctx, false);
        true
    }

    /// Starts a check, unless one is running; a check from the menu then
    /// takes over the running one, so its result is reported.
    pub(crate) fn start(&mut self, ctx: &egui::Context, manual: bool) {
        if let Some(pending) = &mut self.pending {
            pending.manual |= manual;
            return;
        }
        let (send, answer) = mpsc::channel();
        let failed = send.clone();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("update-check".to_owned())
            .spawn(move || {
                let _ = send.send(fetch_latest());
                ctx.request_repaint();
            });
        if let Err(error) = spawned {
            let _ = failed.send(Err(CheckError::Unreachable(format!(
                "could not start the check ({error})"
            ))));
        }
        self.pending = Some(Pending { answer, manual });
    }

    /// Takes a finished check's result, and shows the question and the
    /// offer. `can_ask`: no other dialog (the welcome guide) is open.
    /// Returns whether the player changed a setting, to be saved.
    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        settings: &mut UpdateSettings,
        toasts: &mut Toasts,
        can_ask: bool,
    ) -> bool {
        self.poll(settings.skipped, toasts);
        let mut changed = false;
        if settings.check.is_none() && can_ask {
            changed |= self.show_question(ctx, settings);
        }
        if let Some(version) = self.offer {
            changed |= self.show_offer(ctx, version, settings);
        }
        changed
    }

    fn poll(&mut self, skipped: Option<Version>, toasts: &mut Toasts) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match pending.answer.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(CheckError::Unreachable("the check stopped".to_owned()))
            }
        };
        let manual = pending.manual;
        self.pending = None;
        self.receive(result, manual, skipped, toasts);
    }

    /// Acts on a check's result: a newer version is offered (from the menu
    /// even when skipped); the menu's check also reports the rest.
    fn receive(
        &mut self,
        result: Result<Version, CheckError>,
        manual: bool,
        skipped: Option<Version>,
        toasts: &mut Toasts,
    ) {
        match result {
            Ok(latest) if latest > Version::current() => {
                if manual || skipped.is_none_or(|skipped| latest > skipped) {
                    self.offer = Some(latest);
                }
            }
            Ok(_) if manual => toasts.push(
                ToastKind::Ok,
                format!("{APP_NAME} {VERSION} is the latest version."),
            ),
            Ok(_) => {}
            Err(error) => {
                eprintln!("Update check failed: {}", error.detail());
                if manual {
                    toasts.push(
                        ToastKind::Warn,
                        match error {
                            CheckError::Unreachable(_) => {
                                "Could not check for updates: github.com could not be reached."
                            }
                            CheckError::NoRelease(_) => {
                                "Could not check for updates: GitHub did not name a release."
                            }
                        },
                    );
                }
            }
        }
    }

    /// Asks once whether to check every day. Returns whether it was answered.
    fn show_question(&mut self, ctx: &egui::Context, settings: &mut UpdateSettings) -> bool {
        let mut answer = None;
        notice_window("Check for updates?", ctx, |ui| {
            ui.label(format!(
                "Should {APP_NAME} check once a day for a new version? It asks github.com \
                 for the number of the latest release, and nothing is downloaded or \
                 installed."
            ));
            ui.weak("Preferences > General changes this later.");
            ui.add_space(space::S);
            ui.horizontal(|ui| {
                if primary_button(ui, "Check once a day").clicked() {
                    answer = Some(true);
                }
                if ui.button("Don't check").clicked() {
                    answer = Some(false);
                }
            });
        });
        let Some(check) = answer else {
            return false;
        };
        settings.check = Some(check);
        if check {
            settings.last_check = Some(now());
            self.start(ctx, false);
        }
        true
    }

    /// Offers a newer version. Returns whether it was skipped.
    fn show_offer(
        &mut self,
        ctx: &egui::Context,
        version: Version,
        settings: &mut UpdateSettings,
    ) -> bool {
        let mut skip = false;
        let mut close = false;
        notice_window("Update available", ctx, |ui| {
            ui.label(format!(
                "{APP_NAME} {version} is available. You have {VERSION}."
            ));
            ui.add_space(space::S);
            ui.horizontal(|ui| {
                if primary_button(ui, "View release")
                    .on_hover_text("Opens the release page, with its changes and downloads")
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(release_page(version)));
                    close = true;
                }
                if ui
                    .button("Skip this version")
                    .on_hover_text("Not offered again; Help > Check for updates still finds it")
                    .clicked()
                {
                    skip = true;
                }
                if ui.button("Later").clicked() {
                    close = true;
                }
            });
        });
        if skip {
            settings.skipped = Some(version);
        }
        if skip || close {
            self.offer = None;
        }
        skip
    }

    /// The version offered, while the offer shows.
    #[cfg(test)]
    pub(crate) fn offer(&self) -> Option<Version> {
        self.offer
    }

    /// Offers `version` as if a check had found it.
    #[cfg(test)]
    pub(crate) fn set_offer(&mut self, version: Version) {
        self.offer = Some(version);
    }
}

/// A small window in the bottom-right corner, above the status bar, where
/// the library and the game screen leave room.
fn notice_window(title: &str, ctx: &egui::Context, add: impl FnOnce(&mut egui::Ui)) {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .default_width(340.0)
        .anchor(egui::Align2::RIGHT_BOTTOM, [-space::L, -space::XL * 2.0])
        .show(ctx, add);
}

fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let tokens = theme::tokens(ui);
    ui.add(
        egui::Button::new(egui::RichText::new(label).color(tokens.on_accent)).fill(tokens.accent),
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn release_page(version: Version) -> String {
    format!("{REPOSITORY}/releases/tag/v{version}")
}

/// Asks GitHub for the latest release. `/releases/latest` redirects to the
/// newest published release (not a draft or pre-release); the redirect is
/// not followed, and its body not read.
fn fetch_latest() -> Result<Version, CheckError> {
    use ureq::tls::{TlsConfig, TlsProvider};
    #[expect(
        deprecated,
        reason = "ring lacks post-quantum key exchange, which reading a public version \
                  number does not need; aws-lc-rs would need CMake and NASM on Windows"
    )]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let agent = ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(crypto)
                .build(),
        )
        .timeout_global(Some(TIMEOUT))
        // With no redirects allowed, ureq 3 returns the redirect itself
        // rather than an error (`max_redirects_do_error`). The ignored test
        // `asks_github_for_the_latest_release` checks this against GitHub.
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(format!("{APP_NAME}/{VERSION}"))
        .build()
        .new_agent();
    let response = agent
        .get(format!("{REPOSITORY}/releases/latest"))
        .call()
        .map_err(|error| CheckError::Unreachable(error.to_string()))?;
    let status = response.status();
    if !status.is_redirection() {
        return Err(CheckError::NoRelease(format!("GitHub answered {status}")));
    }
    response
        .headers()
        .get("location")
        .and_then(|location| location.to_str().ok())
        .and_then(version_from_location)
        .ok_or_else(|| CheckError::NoRelease("the redirect named no release".to_owned()))
}

/// The version in a redirect to a release page of this repository
/// (`<repository>/releases/tag/v<version>`); `None` for anything else.
fn version_from_location(location: &str) -> Option<Version> {
    let tag = location
        .strip_prefix(REPOSITORY)?
        .strip_prefix("/releases/tag/v")?;
    Version::parse(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn reads_the_version_from_a_release_redirect_only() {
        assert_eq!(
            version_from_location(&format!("{REPOSITORY}/releases/tag/v1.2.3")),
            Some(version("1.2.3"))
        );
        for location in [
            String::new(),
            format!("{REPOSITORY}/releases"),
            format!("{REPOSITORY}/releases/tag/1.2.3"),
            format!("{REPOSITORY}/releases/tag/v1.2"),
            format!("{REPOSITORY}/releases/tag/v1.2.3/extra"),
            format!("{REPOSITORY}/releases/tag/v1.2.3?x=1"),
            format!("{REPOSITORY}/releases/tag/v{}", "9".repeat(5000)),
            "https://example.com/owner/repo/releases/tag/v1.2.3".to_owned(),
            "/releases/tag/v1.2.3".to_owned(),
        ] {
            assert_eq!(version_from_location(&location), None, "{location:?}");
        }
    }

    /// The one test that uses the network: run it by hand with
    /// `cargo test -p gc-desktop -- --ignored asks_github`.
    #[test]
    #[ignore = "uses the network"]
    fn asks_github_for_the_latest_release() {
        let latest = fetch_latest().unwrap();
        assert!(latest >= version("0.2.3"), "{latest}");
    }

    #[test]
    fn checks_once_a_day_only_when_agreed() {
        let now = 1_800_000_000;
        let agreed = |last_check| UpdateSettings {
            check: Some(true),
            last_check,
            skipped: None,
        };
        assert!(agreed(None).due(now));
        assert!(agreed(Some(now - DAY)).due(now));
        assert!(!agreed(Some(now - DAY + 1)).due(now));
        assert!(agreed(Some(now + 60)).due(now), "the clock went back");
        for check in [None, Some(false)] {
            let settings = UpdateSettings {
                check,
                ..UpdateSettings::default()
            };
            assert!(!settings.due(now), "{check:?}");
        }
    }

    #[test]
    fn offers_a_newer_version_unless_skipped() {
        let current = Version::current();
        let newer = Version {
            minor: current.minor + 1,
            ..current
        };
        let newest = Version {
            major: current.major + 1,
            ..current
        };
        let mut toasts = Toasts::default();
        let offered =
            |result: Result<Version, CheckError>, manual, skipped, toasts: &mut Toasts| {
                let mut check = UpdateCheck::default();
                check.receive(result, manual, skipped, toasts);
                check.offer
            };
        assert_eq!(offered(Ok(newer), false, None, &mut toasts), Some(newer));
        assert_eq!(offered(Ok(newer), false, Some(newer), &mut toasts), None);
        assert_eq!(
            offered(Ok(newest), false, Some(newer), &mut toasts),
            Some(newest),
            "a version past the skipped one is offered"
        );
        assert_eq!(
            offered(Ok(newer), true, Some(newer), &mut toasts),
            Some(newer),
            "the menu's check offers a skipped version"
        );
        assert_eq!(toasts.latest(), None, "an offer is not a toast");

        // This version or older: offered never, reported only from the menu.
        assert_eq!(offered(Ok(current), false, None, &mut toasts), None);
        assert_eq!(toasts.latest(), None);
        assert_eq!(offered(Ok(current), true, None, &mut toasts), None);
        assert_eq!(
            toasts.latest(),
            Some((
                ToastKind::Ok,
                &*format!("{APP_NAME} {VERSION} is the latest version.")
            ))
        );
        toasts.clear();

        // A failure: quiet at startup, reported from the menu.
        let down = || Err(CheckError::Unreachable("down".to_owned()));
        assert_eq!(offered(down(), false, None, &mut toasts), None);
        assert_eq!(toasts.latest(), None);
        offered(down(), true, None, &mut toasts);
        let (kind, text) = toasts.latest().unwrap();
        assert!(kind == ToastKind::Warn && text.contains("could not be reached"));
        offered(
            Err(CheckError::NoRelease("404".to_owned())),
            true,
            None,
            &mut toasts,
        );
        let (kind, text) = toasts.latest().unwrap();
        assert!(kind == ToastKind::Warn && text.contains("did not name a release"));
    }

    #[test]
    fn settings_lines_round_trip_and_bad_values_are_refused() {
        let settings = UpdateSettings {
            check: Some(false),
            last_check: Some(1_800_000_000),
            skipped: Some(version("0.3.1")),
        };
        let mut text = String::new();
        settings.serialize(&mut text);
        let mut read = UpdateSettings::default();
        for (index, line) in text.lines().enumerate() {
            let (name, value) = line.split_once('=').unwrap();
            assert_eq!(read.read(name, value, index + 1), Some(Ok(())));
        }
        assert_eq!(read, settings);

        let mut empty = String::new();
        UpdateSettings::default().serialize(&mut empty);
        assert_eq!(empty, "", "unset values are left out");

        let mut read = UpdateSettings::default();
        assert_eq!(read.read("volume", "3", 1), None, "not ours");
        for (name, value) in [
            ("update_check", "yes"),
            ("update_last_check", "-1"),
            ("update_last_check", "99999999999999999999999"),
            ("update_last_check", ""),
            ("update_skipped", "v1.0.0"),
            ("update_skipped", "1.0"),
        ] {
            let result = read.read(name, value, 7).unwrap();
            assert!(result.unwrap_err().contains("line 7"), "{name}={value}");
        }
        assert_eq!(read, UpdateSettings::default(), "nothing was taken");
    }
}
