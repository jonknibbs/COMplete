//! Where the BIOS comes from: the COMplete open BIOS built into the app, or
//! the console's own from files the player chooses; which to start with, and
//! what the window shows when the chosen files do not load.

use std::path::{Path, PathBuf};

use eframe::egui;
use gc_core::Bios;

use crate::toast::ToastKind;
use crate::{DesktopApp, explain};

/// The COMplete open BIOS (`demo/README.md`), used until the player chooses
/// another.
pub(crate) fn open_bios() -> Bios {
    Bios::from_bytes(
        include_bytes!("../../../demo/open-internal.bin"),
        include_bytes!("../../../demo/open-kernel.bin"),
    )
    .expect("the built-in BIOS images have the right sizes")
}

/// Loads the BIOS from `$GC_ROM_DIR`, or else the repository's `Roms` folder
/// (see [`gc_core::bios::default_rom_dir`]).
pub(crate) fn load_bios_from_env() -> Result<(Bios, (PathBuf, PathBuf)), String> {
    // Startup only comes here with a folder; File > BIOS > Load from GC_ROM_DIR may not.
    let Some(path) = gc_core::bios::default_rom_dir() else {
        return Err(format!(
            "{} is not set. Choose the BIOS files, or a folder that holds both.",
            gc_core::bios::ROM_DIR_ENV
        ));
    };
    Bios::find_paths_in_dir(&path)
        .and_then(|(internal, external)| {
            Bios::load(&internal, &external).map(|bios| (bios, (internal, external)))
        })
        .map_err(|error| format!("Could not load the BIOS: {}", explain::bios(&error, None)))
}

impl DesktopApp {
    /// Loads the BIOS to start with: the open BIOS if the player chose it,
    /// else `GC_ROM_DIR` (or the repository's `Roms` folder), else the files
    /// last used, else the open BIOS. Files the player chose that no longer
    /// load are reported, not replaced: their save states need that BIOS.
    pub(crate) fn load_startup_bios(&mut self) {
        if self.settings.open_bios {
            self.install_open_bios();
            return;
        }
        let env_error = match gc_core::bios::default_rom_dir() {
            Some(dir) => match load_bios_from_env() {
                Ok((bios, paths)) => {
                    let from = if std::env::var_os(gc_core::bios::ROM_DIR_ENV).is_some() {
                        "GC_ROM_DIR".to_owned()
                    } else {
                        dir.display().to_string()
                    };
                    self.install_bios(bios, Some(paths), &format!("BIOS loaded from {from}"));
                    return;
                }
                Err(error) => Some(error),
            },
            None => None,
        };
        self.load_last_bios(env_error);
    }

    /// Loads the files last used, or the open BIOS when there are none.
    /// `env_error`: why the default folder gave no BIOS.
    pub(crate) fn load_last_bios(&mut self, env_error: Option<String>) {
        let Some((internal, external)) = self.settings.bios.clone() else {
            if let Some(error) = env_error {
                eprintln!("{error} Using the open BIOS.");
            }
            self.install_open_bios();
            return;
        };
        match Bios::load(&internal, &external) {
            Ok(bios) => self.install_bios(
                bios,
                Some((internal, external)),
                "BIOS loaded from the last used files",
            ),
            Err(error) => {
                let error = format!(
                    "Could not load the last used BIOS: {}",
                    explain::bios(&error, Some((&internal, &external)))
                );
                let message = match env_error {
                    Some(env) => format!("{env} {error}"),
                    None => error,
                };
                self.session.status.clone_from(&message);
                self.session.bios_problem = Some(message);
            }
        }
    }

    fn install_open_bios(&mut self) {
        self.install_bios(open_bios(), None, "Started with the COMplete open BIOS");
    }

    /// File > BIOS > Use the open BIOS: switches to it, now and from now on.
    pub(crate) fn choose_open_bios(&mut self) {
        self.settings.open_bios = true;
        self.save_settings();
        self.install_bios(open_bios(), None, "Open BIOS loaded; machine reset");
    }

    pub(crate) fn load_bios_dialog(&mut self) {
        let Some(internal) = rfd::FileDialog::new()
            .set_title("Select the 4 KiB internal BIOS")
            .add_filter("BIOS ROM", &["bin", "rom"])
            .pick_file()
        else {
            return;
        };
        let Some(kernel) = rfd::FileDialog::new()
            .set_title("Select the 256 KiB external BIOS")
            .add_filter("BIOS ROM", &["bin", "rom"])
            .pick_file()
        else {
            return;
        };
        match Bios::load(&internal, &kernel) {
            Ok(bios) => {
                self.install_bios(bios, Some((internal, kernel)), "BIOS loaded; machine reset")
            }
            Err(error) => self.bios_failed(format!(
                "Could not load the BIOS: {}",
                explain::bios(&error, Some((&internal, &kernel)))
            )),
        }
    }

    pub(crate) fn load_bios_from_env(&mut self) {
        match load_bios_from_env() {
            Ok((bios, paths)) => self.install_bios(bios, Some(paths), "BIOS loaded; machine reset"),
            Err(error) => self.bios_failed(error),
        }
    }

    /// Asks for a folder and loads the two BIOS files found in it by size.
    pub(crate) fn load_bios_folder_dialog(&mut self) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Choose the folder with the BIOS files")
            .pick_folder()
        {
            self.load_bios_folder(&dir);
        }
    }

    pub(crate) fn load_bios_folder(&mut self, dir: &Path) {
        let found = Bios::find_paths_in_dir(dir).and_then(|(internal, external)| {
            Bios::load(&internal, &external).map(|bios| (bios, (internal, external)))
        });
        match found {
            Ok((bios, paths)) => self.install_bios(
                bios,
                Some(paths),
                &format!("BIOS loaded from {}", dir.display()),
            ),
            Err(error) => {
                let reason = explain::bios(&error, None);
                self.bios_failed(format!("Could not load the BIOS: {reason}"))
            }
        }
    }

    /// Reports a BIOS that could not be loaded; the BIOS panel and the
    /// welcome guide show why too.
    fn bios_failed(&mut self, message: String) {
        self.session.bios_problem = Some(message.clone());
        self.notify(ToastKind::Error, message);
    }

    /// The main window without a BIOS: why there is none, and the ways to
    /// get one.
    pub(crate) fn show_bios_needed(&mut self, ui: &mut egui::Ui) {
        use crate::theme::space;
        let tokens = crate::theme::tokens(ui);
        let mut choose_files = false;
        let mut choose_folder = false;
        let mut use_open = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.25).max(space::XL));
            ui.set_max_width(440.0);
            ui.heading("BIOS needed");
            ui.add_space(space::M);
            ui.label(
                "The BIOS files you chose could not be loaded. Choose them again (the 4 KiB \
                 internal ROM and the 256 KiB external ROM), or use the open BIOS that comes \
                 with the emulator. Save states made with your files need those files.",
            );
            if let Some(problem) = &self.session.bios_problem {
                ui.add_space(space::S);
                ui.label(egui::RichText::new(problem).color(tokens.text_weak));
            }
            ui.add_space(space::L);
            let primary = egui::Button::new(
                egui::RichText::new("Choose BIOS files…").color(tokens.on_accent),
            )
            .fill(tokens.accent);
            choose_files = ui
                .add(primary)
                .on_hover_text("Pick the internal BIOS, then the external one (two dialogs)")
                .clicked();
            ui.add_space(space::S);
            choose_folder = ui
                .button("Choose a folder…")
                .on_hover_text("A folder that holds both BIOS images")
                .clicked();
            ui.add_space(space::S);
            use_open = ui.button("Use the open BIOS").clicked();
        });
        if choose_files {
            self.load_bios_dialog();
        }
        if choose_folder {
            self.load_bios_folder_dialog();
        }
        if use_open {
            self.choose_open_bios();
        }
    }
}
