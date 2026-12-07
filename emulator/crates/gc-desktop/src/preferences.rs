//! File > Preferences: every setting on one of seven pages. The widgets are
//! the menus' own (see `setting_widgets`), so changes apply at once and are
//! saved as they are made.

use eframe::egui;

use crate::DesktopApp;
use crate::library::LibraryAction;
use crate::menus::{Requests, ToolbarRequest};
use crate::theme::{self, space};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    General,
    Video,
    Audio,
    Input,
    Paths,
    Enhancements,
    Advanced,
}

impl Page {
    pub(crate) const ALL: [Page; 7] = [
        Page::General,
        Page::Video,
        Page::Audio,
        Page::Input,
        Page::Paths,
        Page::Enhancements,
        Page::Advanced,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Video => "Video",
            Page::Audio => "Audio",
            Page::Input => "Input",
            Page::Paths => "Paths",
            Page::Enhancements => "Enhancements",
            Page::Advanced => "Advanced",
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        use egui_phosphor::regular as icon;
        match self {
            Page::General => icon::GEAR_SIX,
            Page::Video => icon::MONITOR,
            Page::Audio => icon::SPEAKER_HIGH,
            Page::Input => icon::GAME_CONTROLLER,
            Page::Paths => icon::FOLDER_OPEN,
            Page::Enhancements => icon::ROCKET_LAUNCH,
            Page::Advanced => icon::WRENCH,
        }
    }
}

/// Width of the page list on the left.
const PAGE_LIST_WIDTH: f32 = 150.0;

#[derive(Default)]
pub(crate) struct Preferences {
    pub(crate) open: bool,
    pub(crate) page: Page,
}

/// A titled group of settings on a page.
fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(space::M);
    ui.label(egui::RichText::new(title).strong());
    ui.add_space(space::S);
    ui.indent(title, add);
}

impl DesktopApp {
    pub(crate) fn open_preferences(&mut self, page: Option<Page>) {
        self.preferences.open = true;
        if let Some(page) = page {
            self.preferences.page = page;
        }
    }

    /// The Preferences window, while open.
    pub(crate) fn show_preferences(&mut self, ctx: &egui::Context) {
        if !self.preferences.open {
            return;
        }
        let mut open = true;
        let mut requests = Requests::new();
        egui::Window::new("Preferences")
            .open(&mut open)
            .default_size([660.0, 480.0])
            .min_size([520.0, 320.0])
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(PAGE_LIST_WIDTH);
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                            ui.spacing_mut().button_padding.y = space::S;
                            for page in Page::ALL {
                                let text = format!("{}  {}", page.icon(), page.label());
                                let chosen = self.preferences.page == page;
                                if ui.selectable_label(chosen, text).clicked() {
                                    self.preferences.page = page;
                                }
                            }
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(ui, |ui| self.preferences_page(ui, &mut requests));
                    });
                });
            });
        self.preferences.open &= open;
        for request in requests {
            self.apply_toolbar_request(ctx, request);
        }
    }

    fn preferences_page(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let page = self.preferences.page;
        ui.heading(page.label());
        match page {
            Page::General => {
                section(ui, "Theme", |ui| {
                    self.theme_setting(ui, requests);
                });
                section(ui, "Startup", |ui| {
                    self.auto_load_setting(ui, requests);
                    self.auto_launch_setting(ui, requests);
                });
                section(ui, "Window", |ui| {
                    self.pause_in_background_setting(ui, requests);
                });
            }
            Page::Video => {
                section(ui, "Scaling", |ui| {
                    self.scaling_setting(ui, requests);
                });
                section(ui, "Filter", |ui| {
                    self.filter_setting(ui, requests);
                });
                section(ui, "Picture", |ui| {
                    self.picture_setting(ui, requests);
                });
                section(ui, "LCD effects", |ui| {
                    self.lcd_grid_setting(ui, requests);
                    self.ghosting_setting(ui, requests);
                });
                section(ui, "Screen", |ui| {
                    self.device_frame_setting(ui, requests);
                    self.transitions_setting(ui, requests);
                    self.touch_grid_setting(ui, requests);
                });
                section(ui, "Colour", |ui| {
                    self.bios_colour_setting(ui, requests);
                    self.colour_packs_setting(ui, requests);
                });
                section(ui, "Palette", |ui| {
                    self.palette_setting(ui, requests);
                });
            }
            Page::Audio => {
                section(ui, "Sound", |ui| {
                    self.mute_setting(ui, requests);
                    self.volume_setting(ui, requests);
                    self.smooth_samples_setting(ui, requests);
                });
                section(ui, "Output", |ui| {
                    self.audio_output_setting(ui, requests);
                });
            }
            Page::Input => {
                section(ui, "Console controls", |ui| {
                    ui.label("Keys and controller buttons, for all games or this one.");
                    self.controls_button(ui, requests);
                });
                section(ui, "Typing", |ui| {
                    self.keyboard_typing_setting(ui, requests);
                });
            }
            Page::Paths => self.paths_page(ui, requests),
            Page::Enhancements => {
                section(ui, "CPU", |ui| {
                    self.cpu_speed_setting(ui, requests);
                    self.dma_timing_setting(ui, requests);
                });
                section(ui, "BIOS", |ui| {
                    self.auto_power_off_setting(ui, requests);
                });
                ui.add_space(space::M);
                ui.label(
                    egui::RichText::new(
                        "Patches and cheats belong to each cartridge: see Emulation > \
                         Patches and Emulation > Cheats.",
                    )
                    .color(theme::tokens(ui).text_weak),
                );
            }
            Page::Advanced => {
                section(ui, "Developer", |ui| {
                    self.developer_mode_setting(ui, requests);
                });
            }
        }
    }

    /// Where the BIOS and the games are.
    fn paths_page(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let weak = theme::tokens(ui).text_weak;
        let bios = self.settings.bios.clone();
        let loaded = self.system.is_some();
        section(ui, "BIOS", |ui| {
            match &bios {
                Some((internal, external)) => {
                    ui.label(format!("Internal: {}", internal.display()));
                    ui.label(format!("External: {}", external.display()));
                }
                None => {
                    let text = if loaded { "Loaded" } else { "Not loaded yet" };
                    ui.label(egui::RichText::new(text).color(weak));
                }
            }
            if ui
                .button("Choose BIOS files…")
                .on_hover_text("Pick the internal BIOS, then the external one (two dialogs)")
                .clicked()
            {
                requests.push(ToolbarRequest::LoadBiosDialog);
            }
        });
        let games = self.library_folder();
        let mut choose_games = false;
        section(ui, "Games", |ui| {
            match &games {
                Some(folder) => ui.label(folder.display().to_string()),
                None => ui.label(egui::RichText::new("No folder chosen yet").color(weak)),
            };
            choose_games = ui
                .button("Choose folder…")
                .on_hover_text("The folder your .tgc files are in (not its subfolders)")
                .clicked();
        });
        if choose_games {
            self.apply_library_action(LibraryAction::ChooseFolder);
        }
    }
}
