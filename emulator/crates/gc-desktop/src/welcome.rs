//! The first-run welcome: three short steps that get a new
//! player from nothing to playing: the BIOS, the folder with their games,
//! and the controls. It opens once, for a new settings file; Help >
//! Welcome guide opens it again. Its last step also asks whether to check
//! for updates (see `update_check`).

use eframe::egui;

use crate::DesktopApp;
use crate::controls::Control;
use crate::hotkeys::Hotkey;
use crate::library::LibraryAction;
use crate::theme::{self, space};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Step {
    #[default]
    Bios,
    Games,
    Controls,
}

impl Step {
    const ALL: [Step; 3] = [Step::Bios, Step::Games, Step::Controls];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&step| step == self).unwrap_or(0)
    }

    fn title(self) -> &'static str {
        match self {
            Step::Bios => "The BIOS",
            Step::Games => "Your games",
            Step::Controls => "Controls",
        }
    }
}

#[derive(Default)]
pub(crate) struct Welcome {
    pub(crate) open: bool,
    pub(crate) step: Step,
    /// The last step's "Check for updates" tickbox, applied when the guide
    /// finishes there.
    pub(crate) check_for_updates: bool,
}

/// What the player asked for on a step.
enum Request {
    Back,
    Next,
    Finish,
    ChooseBiosFiles,
    ChooseBiosFolder,
    UseOpenBios,
    ChooseGamesFolder,
    OpenControls,
    OpenShortcuts,
}

/// The console controls the Controls step lists, in the order a player
/// meets them.
const MAIN_CONTROLS: [(&str, &[Control]); 6] = [
    (
        "Direction pad",
        &[Control::Up, Control::Down, Control::Left, Control::Right],
    ),
    ("A and B", &[Control::A, Control::B]),
    ("C and D", &[Control::C, Control::D]),
    ("Menu", &[Control::Menu]),
    ("Pause", &[Control::Pause]),
    ("Sound", &[Control::Sound]),
];

/// What the Controls step shows: the keys for each of the console's main
/// buttons and the controllers connected.
pub(crate) struct ControlsSummary {
    keys: Vec<(&'static str, String)>,
    pads: Vec<String>,
}

impl ControlsSummary {
    pub(crate) fn of(input: &crate::app_state::Input) -> Self {
        let keys = MAIN_CONTROLS
            .iter()
            .map(|(name, controls)| {
                let keys: Vec<&str> = controls
                    .iter()
                    .map(|&control| input.controls.bindings.key(control).name())
                    .collect();
                (*name, keys.join("  "))
            })
            .collect();
        Self {
            keys,
            pads: input.gamepads.connected(),
        }
    }
}

impl DesktopApp {
    /// Opens the welcome at its first step.
    pub(crate) fn open_welcome(&mut self) {
        self.welcome.open = true;
        self.welcome.step = Step::Bios;
        if self.session.system.is_some() {
            // From an earlier try: the BIOS in use is fine.
            self.session.bios_problem = None;
        }
        self.welcome.check_for_updates = self.settings.updates.check.unwrap_or(true);
    }

    /// The guide takes the game's input, so the game waits until it closes;
    /// but not in network link play, where the other player would wait too.
    pub(crate) fn guide_holds_game(&self) -> bool {
        self.welcome.open && !self.link_play.remote()
    }

    /// Closes the welcome for good: it does not open by itself again.
    /// `answered`: the player left with "Start playing", just below the
    /// update tickbox, which then counts as their answer. Leaving any other
    /// way (Skip, or a button that opens another window) leaves the
    /// question to be asked on its own.
    fn finish_welcome(&mut self, answered: bool) {
        self.welcome.open = false;
        let mut changed = false;
        if answered {
            let check = Some(self.welcome.check_for_updates);
            changed = self.settings.updates.check != check;
            self.settings.updates.check = check;
        }
        // A games folder chosen in the guide may fill the home screen, which
        // then replaces the "no cartridge yet" prompt queued at startup.
        if self
            .session
            .carts
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.message.is_none())
        {
            self.session.carts.prompt = None;
            self.open_home_or_prompt();
        }
        if !self.settings.welcome_done || changed {
            self.settings.welcome_done = true;
            self.save_settings();
        }
    }

    /// The welcome dialog, while open; `controls` is what its Controls step
    /// shows.
    pub(crate) fn show_welcome(&mut self, ctx: &egui::Context, controls: &ControlsSummary) {
        if !self.welcome.open {
            return;
        }
        let step = self.welcome.step;
        if step == Step::Games && self.library.folder != self.settings.games_folder() {
            self.rescan_library();
        }
        let mut request = None;
        let mut check_for_updates = self.welcome.check_for_updates;
        egui::Modal::new(egui::Id::new("welcome")).show(ctx, |ui| {
            let tokens = theme::tokens(ui);
            ui.set_width(460.0);
            ui.label(
                egui::RichText::new(format!(
                    "Welcome to {}  ·  Step {} of {}",
                    crate::about::APP_NAME,
                    step.index() + 1,
                    Step::ALL.len()
                ))
                .color(tokens.text_weak),
            );
            ui.heading(step.title());
            ui.add_space(space::M);
            match step {
                Step::Bios => self.welcome_bios(ui, tokens, &mut request),
                Step::Games => self.welcome_games(ui, tokens, &mut request),
                Step::Controls => {
                    welcome_controls(ui, tokens, &mut request, controls);
                    ui.add_space(space::M);
                    ui.checkbox(&mut check_for_updates, "Check for updates once a day")
                        .on_hover_text(
                            "Asks github.com for the latest version number; nothing is \
                             downloaded or installed. Preferences > General changes this.",
                        );
                }
            }
            ui.add_space(space::L);
            ui.separator();
            ui.horizontal(|ui| {
                if step != Step::Controls
                    && ui
                        .button("Skip")
                        .on_hover_text("Close this guide; Help > Welcome guide opens it again")
                        .clicked()
                {
                    request = Some(Request::Finish);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let last = step == Step::Controls;
                    let label = if last { "Start playing" } else { "Next" };
                    let primary =
                        egui::Button::new(egui::RichText::new(label).color(tokens.on_accent))
                            .fill(tokens.accent);
                    if ui.add(primary).clicked() {
                        request = Some(if last { Request::Finish } else { Request::Next });
                    }
                    if step != Step::Bios && ui.button("Back").clicked() {
                        request = Some(Request::Back);
                    }
                });
            });
        });
        self.welcome.check_for_updates = check_for_updates;
        let index = step.index();
        match request {
            Some(Request::Back) => self.welcome.step = Step::ALL[index.saturating_sub(1)],
            Some(Request::Next) => {
                self.welcome.step = Step::ALL[(index + 1).min(Step::ALL.len() - 1)];
            }
            Some(Request::Finish) => self.finish_welcome(step == Step::Controls),
            Some(Request::ChooseBiosFiles) => self.load_bios_dialog(),
            Some(Request::ChooseBiosFolder) => self.load_bios_folder_dialog(),
            Some(Request::UseOpenBios) => self.choose_open_bios(),
            Some(Request::ChooseGamesFolder) => {
                self.apply_library_action(LibraryAction::ChooseFolder);
            }
            Some(Request::OpenControls) => {
                self.finish_welcome(false);
                self.set_controls_open(true, ctx);
            }
            Some(Request::OpenShortcuts) => {
                self.finish_welcome(false);
                self.hotkeys.open = true;
            }
            None => {}
        }
        if request.is_some() {
            ctx.request_repaint();
        }
    }

    fn welcome_bios(
        &self,
        ui: &mut egui::Ui,
        tokens: &theme::Tokens,
        request: &mut Option<Request>,
    ) {
        if self.session.system.is_none() {
            ui.label(
                "The BIOS files you chose could not be loaded. Choose them again, or use the \
                 open BIOS that comes with COMplete.",
            );
        } else {
            ui.label(
                egui::RichText::new(format!(
                    "{}  The BIOS is loaded and ready.",
                    egui_phosphor::regular::CHECK_CIRCLE
                ))
                .color(tokens.ok),
            );
            ui.add_space(space::S);
            if self.settings.uses_open_bios() {
                ui.label(
                    "COMplete comes with its own open BIOS, the console's built-in software, \
                     so there is nothing to set up. If you have the two BIOS files from your \
                     own Game.com, you can use them instead, now or later under File > BIOS. \
                     Save states load only with the BIOS they were made with.",
                );
            } else {
                if let Some((internal, _)) = &self.settings.bios
                    && let Some(folder) = internal.parent()
                {
                    ui.label(
                        egui::RichText::new(format!("From {}", folder.display()))
                            .color(tokens.text_weak),
                    );
                }
                ui.label("To use another BIOS later, choose File > BIOS.");
                return;
            }
        }
        if let Some(problem) = &self.session.bios_problem {
            ui.add_space(space::S);
            ui.label(egui::RichText::new(problem).color(tokens.text_weak));
        }
        ui.add_space(space::M);
        ui.horizontal(|ui| {
            if self.session.system.is_none() && ui.button("Use the open BIOS").clicked() {
                *request = Some(Request::UseOpenBios);
            }
            if ui
                .button("Choose BIOS files…")
                .on_hover_text("Pick the internal BIOS, then the external one (two dialogs)")
                .clicked()
            {
                *request = Some(Request::ChooseBiosFiles);
            }
            if ui
                .button("Choose a folder…")
                .on_hover_text("A folder that holds both BIOS images")
                .clicked()
            {
                *request = Some(Request::ChooseBiosFolder);
            }
        });
    }

    fn welcome_games(
        &self,
        ui: &mut egui::Ui,
        tokens: &theme::Tokens,
        request: &mut Option<Request>,
    ) {
        ui.label(format!(
            "Choose the folder your cartridge files (.tgc) are in. They show up in the game \
             library (File > Game library, {}), ready to play.",
            Hotkey::Library.keys()
        ));
        ui.add_space(space::M);
        match &self.library.folder {
            Some(folder) => {
                ui.label(egui::RichText::new(folder.display().to_string()).strong());
                let count = self.library.entries.len();
                let found = match count {
                    0 => "No cartridges found here yet".to_owned(),
                    1 => "1 cartridge found".to_owned(),
                    n => format!("{n} cartridges found"),
                };
                let colour = if count == 0 { tokens.warn } else { tokens.ok };
                ui.label(egui::RichText::new(found).color(colour));
            }
            None => {
                ui.label(egui::RichText::new("No folder chosen yet").color(tokens.text_weak));
            }
        }
        ui.add_space(space::S);
        if ui
            .button("Choose folder…")
            .on_hover_text("The folder your .tgc files are in (not its subfolders)")
            .clicked()
        {
            *request = Some(Request::ChooseGamesFolder);
        }
    }
}

fn welcome_controls(
    ui: &mut egui::Ui,
    tokens: &theme::Tokens,
    request: &mut Option<Request>,
    controls: &ControlsSummary,
) {
    ui.label("The console's buttons are on your keyboard:");
    ui.add_space(space::S);
    egui::Grid::new("welcome_keys")
        .num_columns(2)
        .spacing([space::XL, space::XS])
        .show(ui, |ui| {
            for (name, keys) in &controls.keys {
                ui.label(*name);
                ui.monospace(keys);
                ui.end_row();
            }
        });
    ui.add_space(space::M);
    ui.label("Click or drag on the game screen to use its touch screen.");
    ui.label(
        egui::RichText::new(match controls.pads.first() {
            Some(name) => format!(
                "{}  {name} is connected and ready.",
                egui_phosphor::regular::GAME_CONTROLLER
            ),
            None => "A game controller works too; plug one in at any time.".to_owned(),
        })
        .color(tokens.text_weak),
    );
    ui.add_space(space::M);
    ui.horizontal(|ui| {
        if ui
            .button("Change controls…")
            .on_hover_text("Closes this guide and opens Input > Controls")
            .clicked()
        {
            *request = Some(Request::OpenControls);
        }
        if ui
            .button("All keyboard shortcuts…")
            .on_hover_text("Closes this guide and opens Help > Keyboard shortcuts")
            .clicked()
        {
            *request = Some(Request::OpenShortcuts);
        }
    });
}
