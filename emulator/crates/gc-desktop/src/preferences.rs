//! File > Preferences: every setting on one of seven pages. The widgets are
//! the menus' own (see `setting_widgets`), so changes apply at once and are
//! saved as they are made. Each page can be put back to its defaults.

use eframe::egui;

use crate::DesktopApp;
use crate::OVERCLOCK_STOCK;
use crate::app_state::SettingsContext;
use crate::menus::{Requests, ToolbarRequest};
use crate::settings::DesktopSettings;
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
    /// The search box: when not blank, matching settings from every page
    /// show in place of the page.
    pub(crate) search: String,
}

/// Draws one setting (or a few that belong together) into the window.
pub(crate) type Show = fn(&mut SettingsContext<'_>, &mut egui::Ui, &mut Requests);

/// One row of the window: where it lives, the words search matches
/// (besides the page and section names), and how it is drawn.
pub(crate) struct Entry {
    pub(crate) page: Page,
    pub(crate) section: &'static str,
    terms: &'static str,
    pub(crate) show: Show,
}

const fn entry(page: Page, section: &'static str, terms: &'static str, show: Show) -> Entry {
    Entry {
        page,
        section,
        terms,
        show,
    }
}

/// Every setting in the window, in page order.
pub(crate) const ENTRIES: &[Entry] = &[
    entry(
        Page::General,
        "Theme",
        "theme dark light follow system appearance colours mode",
        |app, ui, r| {
            app.theme_setting(ui, r);
        },
    ),
    entry(
        Page::General,
        "Startup",
        "auto-load last cartridge startup prompt",
        |app, ui, r| {
            app.auto_load_setting(ui, r);
        },
    ),
    entry(
        Page::General,
        "Startup",
        "auto-launch cartridge bios menu select automatically",
        |app, ui, r| {
            app.auto_launch_setting(ui, r);
        },
    ),
    entry(
        Page::General,
        "Patch files",
        "sibling patch files bps ips beside next to cartridge same name apply ask first ignore hack translation",
        |app, ui, r| {
            app.sibling_patches_setting(ui, r);
        },
    ),
    entry(
        Page::General,
        "Window",
        "pause in background inactive focus",
        |app, ui, r| {
            app.pause_in_background_setting(ui, r);
        },
    ),
    entry(
        Page::General,
        "Window",
        "open cartridges running window single instance one several windows tgc double-click start",
        |app, ui, r| {
            app.single_window_setting(ui, r);
        },
    ),
    entry(
        Page::General,
        "Updates",
        "check for updates once a day daily new version release internet network github",
        |app, ui, r| {
            app.update_check_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Scaling",
        "scaling fit integer stretch size window",
        |app, ui, r| {
            app.scaling_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Filter",
        "filter pixels sharp bilinear soft smooth edges scaled",
        |app, ui, r| {
            app.filter_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Picture",
        "picture brightness contrast gamma shades reset",
        |app, ui, r| {
            app.picture_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "LCD effects",
        "lcd pixel grid lines",
        |app, ui, r| {
            app.lcd_grid_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "LCD effects",
        "lcd ghosting subtle real blur motion trails",
        |app, ui, r| {
            app.ghosting_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Screen",
        "device frame handheld bezel",
        |app, ui, r| {
            app.device_frame_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Screen",
        "smooth transitions fade crossfade animation",
        |app, ui, r| {
            app.transitions_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Screen",
        "show touch grid stylus overlay f3",
        |app, ui, r| {
            app.touch_grid_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Frame pacing",
        "sync to display refresh rate vsync 60 120 240 hz judder stutter smooth scrolling",
        |app, ui, r| {
            app.display_sync_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Frame pacing",
        "frame blending 144 hz judder interpolate motion",
        |app, ui, r| {
            app.frame_blending_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Colour",
        "bios colour color logo menu",
        |app, ui, r| {
            app.bios_colour_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Colour",
        "colour packs color colourize cartridges",
        |app, ui, r| {
            app.colour_packs_setting(ui, r);
        },
    ),
    entry(
        Page::Video,
        "Palette",
        "palette shades colours color edit palettes lcd greyscale grayscale paper pea soup backlit blue amber red night inverted",
        |app, ui, r| {
            app.palette_setting(ui, r);
        },
    ),
    entry(Page::Audio, "Sound", "mute silence sound", |app, ui, r| {
        app.mute_setting(ui, r);
    }),
    entry(Page::Audio, "Sound", "volume loud sound", |app, ui, r| {
        app.volume_setting(ui, r);
    }),
    entry(
        Page::Audio,
        "Sound",
        "smooth sample starts pop click digitised",
        |app, ui, r| {
            app.smooth_samples_setting(ui, r);
        },
    ),
    entry(
        Page::Audio,
        "Sound",
        "smooth note edges removes the faint pop click between music notes in some games",
        |app, ui, r| {
            app.smooth_notes_setting(ui, r);
        },
    ),
    entry(
        Page::Audio,
        "Sample playback",
        "sample playback digitised sound voices effects mixed with muted while music plays channels dac defender",
        |app, ui, r| {
            app.sample_mixing_setting(ui, r);
        },
    ),
    entry(
        Page::Audio,
        "Enhanced sound",
        "enhanced sound band limited aliasing interpolate smooth samples music waves experimental stereo width headphones these change only what you hear game save states unaffected",
        |app, ui, r| {
            app.audio_render_setting(ui, r);
        },
    ),
    entry(
        Page::Audio,
        "Output",
        "output accurate speaker clean headphones device restart audio sg2 noise experimental unverified feedback circuit",
        |app, ui, r| {
            app.audio_output_setting(ui, r);
        },
    ),
    entry(
        Page::Input,
        "Console controls",
        "controls keys keyboard bindings controller gamepad buttons remap",
        |app, ui, r| {
            ui.label("Keys and controller buttons, for all games or this one.");
            app.controls_button(ui, r);
        },
    ),
    entry(
        Page::Input,
        "Typing",
        "keyboard typing on-screen keyboard text f8",
        |app, ui, r| {
            app.keyboard_typing_setting(ui, r);
        },
    ),
    entry(
        Page::Paths,
        "BIOS",
        "bios files folder internal external kernel choose",
        |c, ui, r| c.bios_paths(ui, r),
    ),
    entry(
        Page::Paths,
        "Games",
        "games folder library cartridges roms tgc choose",
        |c, ui, r| c.games_path(ui, r),
    ),
    entry(
        Page::Enhancements,
        "CPU",
        "cpu speed overclock faster fps stock reset",
        |app, ui, r| {
            app.cpu_speed_setting(ui, r);
        },
    ),
    entry(
        Page::Enhancements,
        "CPU",
        "dma timing real hardware graphics transfers speed",
        |app, ui, r| {
            app.dma_timing_setting(ui, r);
        },
    ),
    entry(
        Page::Enhancements,
        "BIOS",
        "disable bios auto power-off sleep inactivity",
        |app, ui, r| {
            app.auto_power_off_setting(ui, r);
        },
    ),
    entry(
        Page::Enhancements,
        "Patches and cheats",
        "patches cheats cartridge per game emulation",
        |_, ui, _| {
            ui.label(
                egui::RichText::new(
                    "Patches and cheats belong to each cartridge: see Emulation > \
                     Patches and Emulation > Cheats.",
                )
                .color(theme::tokens(ui).text_weak),
            );
        },
    ),
    entry(
        Page::Advanced,
        "Developer",
        "developer mode debugger memory graphics profiler",
        |app, ui, r| {
            app.developer_mode_setting(ui, r);
        },
    ),
];

impl Entry {
    /// Whether every word of `query` (lower case) is in the entry's page,
    /// section or terms.
    pub(crate) fn matches(&self, query: &str) -> bool {
        // Hyphens count as spaces, so "power-off" and "power off" both match.
        let haystack = format!("{} {} {}", self.page.label(), self.section, self.terms)
            .to_lowercase()
            .replace('-', " ");
        query
            .split(|c: char| c.is_whitespace() || c == '-')
            .filter(|word| !word.is_empty())
            .all(|word| haystack.contains(word))
    }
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
            self.preferences.search.clear();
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
                        self.page_list(ui);
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(ui, |ui| self.preferences_content(ui, &mut requests));
                    });
                });
            });
        self.preferences.open &= open;
        for request in requests {
            self.apply_toolbar_request(ctx, request);
        }
    }

    /// The search box and the pages; while searching no page is chosen,
    /// and choosing one ends the search.
    fn page_list(&mut self, ui: &mut egui::Ui) {
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut self.preferences.search)
                    .id(egui::Id::new(SEARCH_ID))
                    .hint_text(format!(
                        "{}  Search",
                        egui_phosphor::regular::MAGNIFYING_GLASS
                    ))
                    .desired_width(PAGE_LIST_WIDTH),
            )
            .on_hover_text("Find a setting on any page (Ctrl+F)");
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            search.request_focus();
        }
        ui.add_space(space::S);
        let searching = !self.preferences.search.trim().is_empty();
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            ui.spacing_mut().button_padding.y = space::S;
            for page in Page::ALL {
                let text = format!("{}  {}", page.icon(), page.label());
                let chosen = !searching && self.preferences.page == page;
                if ui.selectable_label(chosen, text).clicked() {
                    self.preferences.page = page;
                    self.preferences.search.clear();
                }
            }
        });
    }

    /// The chosen page, or the search results from every page.
    fn preferences_content(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let query = self.preferences.search.trim().to_lowercase();
        let entries: Vec<&Entry> = if query.is_empty() {
            let page = self.preferences.page;
            ui.horizontal(|ui| {
                ui.heading(page.label());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.restore_defaults_button(ui, page, requests);
                });
            });
            ENTRIES.iter().filter(|entry| entry.page == page).collect()
        } else {
            ui.heading("Search results");
            ENTRIES
                .iter()
                .filter(|entry| entry.matches(&query))
                .collect()
        };
        if entries.is_empty() {
            ui.add_space(space::M);
            ui.label(
                egui::RichText::new("No settings match the search.")
                    .color(theme::tokens(ui).text_weak),
            );
            return;
        }
        // Consecutive entries of one section share its heading; results
        // name their page too.
        let mut index = 0;
        while index < entries.len() {
            let first = entries[index];
            let group: Vec<&Entry> = entries[index..]
                .iter()
                .take_while(|entry| entry.page == first.page && entry.section == first.section)
                .copied()
                .collect();
            index += group.len();
            let title = if query.is_empty() {
                first.section.to_owned()
            } else {
                format!("{}  ›  {}", first.page.label(), first.section)
            };
            section(ui, &title, |ui| {
                for entry in group {
                    (entry.show)(&mut self.settings_ctx(), ui, requests);
                }
            });
        }
    }

    /// "Restore defaults" for a page, greyed out while it has nothing to restore.
    fn restore_defaults_button(&mut self, ui: &mut egui::Ui, page: Page, requests: &mut Requests) {
        let hint = match page {
            Page::Input => {
                "Put this page back as it was at first (the Controls window resets keys)"
            }
            Page::Paths => {
                "Show the startup cartridge's folder in the library again (the BIOS files stay)"
            }
            _ => "Put every setting on this page back as it was at first",
        };
        if ui
            .add_enabled(
                !self.page_is_default(page),
                egui::Button::new("Restore defaults"),
            )
            .on_hover_text(hint)
            .on_disabled_hover_text("Every setting on this page is at its default")
            .clicked()
        {
            self.restore_page_defaults(page, requests);
            self.notify(
                crate::ToastKind::Ok,
                format!("{} settings restored to their defaults", page.label()),
            );
        }
    }

    /// Whether every setting on `page` that "Restore defaults" covers is at
    /// its default.
    pub(crate) fn page_is_default(&self, page: Page) -> bool {
        let d = DesktopSettings::default();
        let s = &*self.settings;
        match page {
            Page::General => {
                s.theme == d.theme
                    && s.auto_load == d.auto_load
                    && s.auto_launch == d.auto_launch
                    && s.pause_in_background == d.pause_in_background
                    && s.single_window == d.single_window
                    && s.sibling_patches == d.sibling_patches
            }
            Page::Video => {
                s.scaling == d.scaling
                    && s.screen_filter == d.screen_filter
                    && s.picture == d.picture
                    && s.lcd_grid == d.lcd_grid
                    && s.lcd_ghosting == d.lcd_ghosting
                    && s.device_frame == d.device_frame
                    && s.transitions == d.transitions
                    && s.display_sync == d.display_sync
                    && s.frame_blending == d.frame_blending
                    && s.show_touch_grid == d.show_touch_grid
                    && s.bios_colour == d.bios_colour
                    && s.colour_packs == d.colour_packs
                    && s.palette == d.palette
            }
            Page::Audio => {
                s.muted == d.muted
                    && s.volume == d.volume
                    && s.smooth_sample_starts == d.smooth_sample_starts
                    && s.smooth_note_edges == d.smooth_note_edges
                    && s.mix_samples_with_music == d.mix_samples_with_music
                    && s.audio_profile == d.audio_profile
                    && s.audio_render == d.audio_render
            }
            Page::Input => s.keyboard_typing == d.keyboard_typing,
            Page::Paths => s.library_folder == d.library_folder,
            Page::Enhancements => {
                s.overclock == d.overclock
                    && s.dma_timing == d.dma_timing
                    && s.disable_auto_power_off == d.disable_auto_power_off
            }
            Page::Advanced => s.developer_mode == d.developer_mode,
        }
    }

    /// Puts `page`'s settings back to their defaults, through the same
    /// requests the widgets use so each applies at once. Custom palettes,
    /// key bindings, patches, the BIOS files and the answer to whether to
    /// check for updates are kept.
    pub(crate) fn restore_page_defaults(&mut self, page: Page, requests: &mut Requests) {
        let d = DesktopSettings::default();
        match page {
            Page::General => {
                requests.push(ToolbarRequest::SetTheme(d.theme));
                let s = &mut *self.settings;
                s.auto_load = d.auto_load;
                s.auto_launch = d.auto_launch;
                s.pause_in_background = d.pause_in_background;
                s.single_window = d.single_window;
                s.sibling_patches = d.sibling_patches;
                if !d.auto_launch {
                    self.session.carts.auto_launch = None;
                    self.session.carts.fast_launch = false;
                }
            }
            Page::Video => {
                let s = &mut *self.settings;
                s.scaling = d.scaling;
                s.screen_filter = d.screen_filter;
                s.picture = d.picture;
                s.lcd_grid = d.lcd_grid;
                s.lcd_ghosting = d.lcd_ghosting;
                s.device_frame = d.device_frame;
                s.transitions = d.transitions;
                s.display_sync = d.display_sync;
                s.frame_blending = d.frame_blending;
                s.show_touch_grid = d.show_touch_grid;
                s.bios_colour = d.bios_colour;
                s.colour_packs = d.colour_packs;
                s.palette = d.palette;
                requests.push(ToolbarRequest::PaletteChanged);
            }
            Page::Audio => {
                self.session.audio.muted = d.muted;
                self.session.audio.volume = f32::from(d.volume) / 100.0;
                self.settings.muted = d.muted;
                self.settings.volume = d.volume;
                requests.push(ToolbarRequest::SetSmoothSampleStarts(
                    d.smooth_sample_starts,
                ));
                requests.push(ToolbarRequest::SetSmoothNoteEdges(d.smooth_note_edges));
                requests.push(ToolbarRequest::SetMixSamplesWithMusic(
                    d.mix_samples_with_music,
                ));
                requests.push(ToolbarRequest::SetAudioProfile(d.audio_profile));
                requests.push(ToolbarRequest::SetAudioRender(d.audio_render));
            }
            Page::Input => {
                if self.settings.keyboard_typing != d.keyboard_typing {
                    requests.push(ToolbarRequest::ToggleKeyboardTyping);
                }
            }
            Page::Paths => {
                self.settings.library_folder = d.library_folder;
                requests.push(ToolbarRequest::GamesFolderChanged);
            }
            Page::Enhancements => {
                requests.push(ToolbarRequest::SetOverclock(OVERCLOCK_STOCK));
                requests.push(ToolbarRequest::SetDmaTiming(d.dma_timing));
                requests.push(ToolbarRequest::SetAutoPowerOffDisabled(
                    d.disable_auto_power_off,
                ));
            }
            Page::Advanced => requests.push(ToolbarRequest::SetDeveloperMode(d.developer_mode)),
        }
        requests.push(ToolbarRequest::SaveSettings);
    }
}

impl SettingsContext<'_> {
    /// Where the BIOS files are, and a way to choose others.
    fn bios_paths(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let weak = theme::tokens(ui).text_weak;
        match &self.settings.bios {
            Some((internal, external)) => {
                ui.label(format!("Internal: {}", internal.display()));
                ui.label(format!("External: {}", external.display()));
            }
            None => {
                let text = if self.session.system.is_some() {
                    "Loaded"
                } else {
                    "Not loaded yet"
                };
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
    }

    /// The games folder the library shows, and a way to choose another.
    fn games_path(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        match self.settings.games_folder() {
            Some(folder) => ui.label(folder.display().to_string()),
            None => ui.label(
                egui::RichText::new("No folder chosen yet").color(theme::tokens(ui).text_weak),
            ),
        };
        if ui
            .button("Choose folder…")
            .on_hover_text("The folder your .tgc files are in (not its subfolders)")
            .clicked()
        {
            requests.push(ToolbarRequest::ChooseGamesFolder);
        }
    }
}

/// The search box's id, so tests and Ctrl+F can find it.
pub(crate) const SEARCH_ID: &str = "preferences_search";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_settings_and_entries_are_in_page_order() {
        for page in Page::ALL {
            assert!(ENTRIES.iter().any(|entry| entry.page == page), "{page:?}");
        }
        let order = |page| Page::ALL.iter().position(|p| *p == page).unwrap();
        assert!(
            ENTRIES
                .windows(2)
                .all(|pair| order(pair[0].page) <= order(pair[1].page))
        );
    }

    #[test]
    fn search_needs_every_word_in_any_case() {
        let volume = ENTRIES
            .iter()
            .find(|entry| entry.terms.starts_with("volume"))
            .unwrap();
        assert!(volume.matches("audio volume"));
        assert!(volume.matches("sound"));
        assert!(!volume.matches("volume gamma"));
        let power = ENTRIES
            .iter()
            .find(|entry| entry.terms.contains("power-off"))
            .unwrap();
        assert!(power.matches("power off") && power.matches("power-off"));
    }
}
